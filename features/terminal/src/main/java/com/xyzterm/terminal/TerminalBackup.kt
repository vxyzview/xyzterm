package com.xyzterm.terminal

import android.os.StatFs
import android.os.storage.StorageManager
import android.util.Log
import androidx.core.net.toUri
import androidx.documentfile.provider.DocumentFile
import com.xyzterm.DocumentProvider
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.exec.ShellUtils
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.file.child
import com.xyzterm.file.createFileIfNot
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.localDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.settings.language.setAppLanguage
import com.xyzterm.utils.application
import com.xyzterm.utils.getTempDir
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.attribute.BasicFileAttributes
import java.util.Locale
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Archive layouts understood by [TerminalBackup.restore]. */
internal enum class BackupLayout {
    /** Old format: the archive root is the sandbox; there is no user home. */
    V1_ROOT,
    /** Current format: top-level `sandbox/` and `home/` directories. */
    V2_SANDBOX_HOME,
}

/**
 * Detect the archive layout from its top-level entry names. Kept pure so it can be unit-tested without touching the
 * filesystem.
 */
internal fun detectBackupLayout(entries: List<String>): BackupLayout =
    if (
        entries.any { it == "sandbox" || it.startsWith("sandbox/") } &&
            entries.any { it == "home" || it.startsWith("home/") }
    ) {
        BackupLayout.V2_SANDBOX_HOME
    } else {
        BackupLayout.V1_ROOT
    }

/**
 * Links inside backup metadata are read by host-side File APIs, so guest-absolute targets must not be followed there
 * even though tawcroot would contain them.
 */
internal fun isUnsafeBackupLink(
    guestPath: String,
    target: String,
): Boolean = guestPath.startsWith("backup-meta-") || !isSafeLinkTarget(guestPath, target)

/** What a restore archive is, decided (and validated) before anything is swapped. */
internal enum class RestoreKind {
    /** Home, settings and the package manifest only: the rootfs stays. */
    LIGHT,
    /** Old format: the archive root is the rootfs. */
    V1_ROOTFS,
    /** Current format: top-level `sandbox/` and `home/`. */
    V2_SANDBOX_HOME,
    /** Not a terminal backup: refuse, never swap something unrelated in. */
    NOT_A_BACKUP,
}

/**
 * Classifies a staged archive. Every layout but [RestoreKind.V1_ROOTFS] must name itself; V1 is the old format and is
 * only believed when the archive root really is a rootfs, otherwise restoring an unrelated tar (a home-only tree, an
 * empty one) would replace the installed rootfs with it.
 */
internal fun classifyRestore(
    topLevelEntries: List<String>,
    isRootfsAtRoot: Boolean,
    sandboxEntryIsDirectory: Boolean,
    homeEntryIsDirectory: Boolean,
    sandboxEntryExists: Boolean,
    hasPackageManifest: Boolean,
): RestoreKind =
    when {
        // Light archives carry no sandbox at all. They must never be mistaken
        // for V1 (which would replace the rootfs with the staging directory).
        !isRootfsAtRoot && homeEntryIsDirectory && !sandboxEntryExists && hasPackageManifest -> RestoreKind.LIGHT
        !isRootfsAtRoot &&
            detectBackupLayout(topLevelEntries) == BackupLayout.V2_SANDBOX_HOME &&
            sandboxEntryIsDirectory &&
            homeEntryIsDirectory -> RestoreKind.V2_SANDBOX_HOME
        isRootfsAtRoot -> RestoreKind.V1_ROOTFS
        else -> RestoreKind.NOT_A_BACKUP
    }

/** True only for a real directory — a symlink to one must never be swapped in as a rootfs. */
internal fun isRealDirectory(file: File): Boolean = Files.isDirectory(file.toPath(), LinkOption.NOFOLLOW_LINKS)

/** Puts [old] back at [target]; a plain rename fails when target is a non-empty directory. */
internal fun restoreRollback(
    target: File,
    old: File,
): Boolean = runCatching {
    // deleteSafely: the tree may hold links out of the sandbox; deleting
    // through them would destroy their targets.
    if (target.exists() && !target.deleteSafely()) return false
    old.renameTo(target)
}
    .getOrDefault(false)

// One writer at a time: two restores, or a backup and a restore, would tar or
// swap each other's tree.
private val sandboxMutex = Mutex()

private data class SwapResult(
    val error: String?,
    val rollback: File?,
)

/** Creates and prunes terminal environment backups (sandbox + user home). */
object TerminalBackup {
    private const val TAR_TIMEOUT_MINUTES = 10L

    // Paths are relative to localDir(): `sandbox` is the rootfs, `home` is the
    // guest /home and /root (bound from sandboxHomeDir by SandboxEnv). Both are
    // archived together so a restore on a new device keeps the user's files.
    private val EXCLUDES =
        arrayOf(
            "--exclude=sandbox/dev",
            "--exclude=sandbox/sys",
            "--exclude=sandbox/proc",
            "--exclude=sandbox/system",
            "--exclude=sandbox/apex",
            "--exclude=sandbox/vendor",
            "--exclude=sandbox/data",
            "--exclude=sandbox/var/cache",
            "--exclude=sandbox/var/tmp",
            "--exclude=sandbox/lost+found",
            "--exclude=sandbox/storage",
            "--exclude=sandbox/system_ext",
            "--exclude=sandbox/tmp",
            "--exclude=sandbox/sdcard",
            // tawcroot's link store is sibling to the rootfs; only the
            // persistent link objects and version belong in a backup.
            "--exclude=tawcroot/lock",
            "--exclude=tawcroot/intent",
            "--exclude=tawcroot/intent.new",
            "--exclude=tawcroot/version.new",
            "--exclude=tawcroot/tmp",
            "--exclude=tawcroot/work",
        )

    fun backupDir(): File = localDir().child("backups")

    /** Tars the sandbox and user home into [targetFile]. Returns true on success. */
    suspend fun create(targetFile: File, forceLight: Boolean = false): Boolean = sandboxMutex.withLock {
        // The authoritative check: the settings screen's guard races with a
        // session starting, and the service outlives the activity it checks.
        // A light backup only reads home and settings, so it may run beside
        // live sessions (see autoBackup()).
        if (!forceLight && SessionService.instance?.hasActiveWork() == true) return@withLock false
        createUnlocked(targetFile, forceLight)
    }

    private suspend fun createUnlocked(targetFile: File, forceLight: Boolean): Boolean =
        withContext(Dispatchers.IO) {
            sandboxHomeDir().mkdirs()
            // A killed run leaves .part/.tmp files and backup-meta dirs that nothing else prunes.
            // Old ones only, and under the mutex: a concurrent run's files are fresh or live.
            val staleBefore = System.currentTimeMillis() - 60 * 60 * 1000L
            backupDir()
                .listFiles { f -> f.name.endsWith(".part") || f.name.endsWith(".tmp") }
                ?.filter { it.lastModified() < staleBefore }
                ?.forEach { it.delete() }
            localDir()
                .listFiles { f -> f.name.startsWith("backup-meta-") }
                ?.filter { it.lastModified() < staleBefore }
                ?.forEach { it.deleteSafely() }
            // Stage settings and keybindings inside the tar's working directory so
            // the archive is self-contained and concurrent backups cannot collide.
            val metaDir = localDir().child("backup-meta-${UUID.randomUUID()}")
            metaDir.mkdirs()
            try {
                File(metaDir, "settings.json")
                    .writeText(
                        BackupSettings.snapshot(BackupSettings.withoutDeviceBoundKeys(Preference.getAll())),
                    )
                val keybindings = application!!.filesDir.resolve("keybindings.json")
                if (keybindings.exists()) {
                    keybindings.copyTo(File(metaDir, "keybindings.json"), overwrite = true)
                }
                // Light backups keep the user's home and a package manifest, not
                // the whole rootfs. Layout detection in restore() relies on the
                // manifest file being inside the staged meta directory.
                val sources =
                    if (forceLight || Settings.backup_mode == "light") {
                        val packages = ShellUtils.runSandbox("dpkg-query", "-W", timeoutSeconds = 30)
                        File(metaDir, "installed-packages.txt")
                            .writeText(
                                if (packages.exitCode == 0 && !packages.timedOut) {
                                    packages.output
                                } else {
                                    "# dpkg-query failed (exit ${packages.exitCode})\n"
                                },
                            )
                        arrayOf("home", metaDir.name)
                    } else {
                        // tawcroot's hardlink store holds the data for every
                        // `tawcroot:link:<token>` symlink in the rootfs, so it
                        // must travel with the sandbox or hardlinked files break.
                        val store = tawcrootStoreDir(localDir().child("sandbox"))
                        val storeSource = if (store.exists()) "tawcroot" else null
                        listOfNotNull("sandbox", "home", storeSource, metaDir.name).toTypedArray()
                    }
                val process =
                    ProcessBuilder("tar", "-czf", targetFile.absolutePath, *EXCLUDES, *sources)
                        .directory(localDir())
                        .redirectErrorStream(true)
                        .start()
                // Drain merged output on a side thread while tar runs; an undrained
                // pipe deadlocks once tar writes more than the 64KB buffer, and a
                // blocking drain here would make the timeout unreachable.
                var createOk = false
                val drain = Thread {
                    try {
                        process.inputStream.bufferedReader().useLines { lines -> lines.forEach { /* drain */ } }
                    } catch (e: Exception) {}
                }
                drain.start()
                val timedOut = !process.waitFor(TAR_TIMEOUT_MINUTES, TimeUnit.MINUTES)
                if (timedOut) {
                    process.destroyForcibly()
                }
                drain.join(5_000)
                if (!timedOut) {
                    createOk = process.exitValue() == 0
                }
                createOk
            } finally {
                // deleteSafely: the guest can plant links in localDir().
                metaDir.deleteSafely()
            }
        }

    /** Backs up the sandbox to a timestamped file in [backupDir], keeping the configured number of each kind. */
    suspend fun autoBackup(): Boolean {
        val phrase =
            when (val state = AutoBackupPassphrase.getState()) {
                is PassphraseState.Ready -> state.phrase
                PassphraseState.NotSet -> null
                // A sealed-but-unreadable passphrase must silently fail, not
                // fall back to an unencrypted archive.
                PassphraseState.Error -> {
                    publishBackupError(strings.backup_error_passphrase.getString())
                    return false
                }
            }
        val dir = backupDir()
        dir.mkdirs()
        // Live sessions keep the sandbox busy for days, so a full backup would
        // never run: back up home and settings only while they are (and in
        // light mode, as configured). The name and pruning follow the archive
        // that is really written, not just the session state.
        val activeSessions = SessionService.instance?.hasActiveWork() == true
        val light = activeSessions || Settings.backup_mode == "light"
        // tar writes a .part and encryption writes a second full copy, so peak
        // usage is roughly three archives. Refuse before creating a truncated
        // one; a full archive is no yardstick for a light one.
        val typicalArchive =
            dir.listFiles { f -> isArchiveName(f.name) && isLightName(f.name) == light }?.maxOfOrNull { it.length() }
                ?: if (light) (10L * 1024 * 1024) else (100L * 1024 * 1024)
        if (allocatableBytes(dir) < typicalArchive * 3) {
            publishBackupError(strings.backup_error_no_space.getString())
            return false
        }
        val suffix = (if (light) ".light" else "") + if (phrase == null) ".tar.gz" else ".tar.gz.enc"
        // Keep the timestamp so pruning still keeps the newest configured number of archives;
        // the UUID makes concurrent/same-millisecond runs non-colliding.
        val unique = "${System.currentTimeMillis()}-${UUID.randomUUID()}"
        val target = File(dir, "terminal-backup-$unique$suffix")
        // Write to a temp name first so an interrupted run never leaves a
        // truncated archive that a later restore would choke on.
        val partial = File(dir, "${target.name}.part")
        if (!create(partial, forceLight = light)) {
            partial.delete()
            publishBackupError(strings.backup_error_create.getString())
            return false
        }
        // A session may have started while tar ran (create()'s check is one
        // moment in time): a full archive of a tree being written is torn.
        if (!light && SessionService.instance?.hasActiveWork() == true) {
            partial.delete()
            publishBackupError(strings.backup_error_sessions.getString())
            return false
        }
        val finished =
            if (phrase == null) {
                partial.renameTo(target)
            } else {
                encryptToTarget(partial, target, phrase)
            }
        if (!finished) {
            partial.delete()
            target.delete()
            publishBackupError(strings.backup_error_finalize.getString())
            return false
        }
        partial.delete()
        prune(dir, light)
        publishBackupSuccess(light)
        copyToSafFolder(target)
        return true
    }

    suspend fun recordManualBackupSuccess() {
        publishBackupSuccess(light = false)
    }

    private suspend fun publishBackupSuccess(light: Boolean) {
        withContext(Dispatchers.Main.immediate) {
            Settings.last_backup_at = System.currentTimeMillis()
            Settings.last_backup_light = light
            Settings.last_backup_error = ""
        }
    }

    private suspend fun publishBackupError(message: String) {
        withContext(Dispatchers.Main.immediate) { Settings.last_backup_error = message }
    }

    /**
     * Encrypts [partial] into [target] through a temp name: a run killed mid-encryption must not leave a truncated
     * archive under the final name, which pruning would count as the newest and keep.
     */
    internal fun encryptToTarget(
        partial: File,
        target: File,
        passphrase: String,
        encrypt: (File, File, String) -> Unit = { from, to, phrase -> BackupCrypto.encrypt(from, to, phrase) },
    ): Boolean {
        val encrypted = File(target.parentFile, "${target.name}.tmp")
        return runCatching {
                encrypt(partial, encrypted, passphrase)
                encrypted.renameTo(target)
            }
            .getOrDefault(false)
            .also { if (!it) encrypted.delete() }
    }

    /** `.light.` marks a home-only archive, so pruning one kind never deletes the other. */
    private fun isLightName(name: String): Boolean = name.contains(".light.")

    private fun isArchiveName(name: String): Boolean =
        name.startsWith("terminal-backup-") && (name.endsWith(".tar.gz") || name.endsWith(".tar.gz.enc"))

    /** Keeps the newest configured number of archives of the same kind as the one just written. */
    private fun prune(dir: File, light: Boolean) {
        val keep = Settings.auto_backup_keep.coerceIn(1, 20)
        dir.listFiles { f -> isArchiveName(f.name) && isLightName(f.name) == light }
            ?.sortedByDescending { it.lastModified() }
            ?.drop(keep)
            ?.forEach { it.delete() }
    }

    /** Mirrors auto-backups into a user-picked SAF folder, which survives uninstall and clear-data. */
    private fun copyToSafFolder(archive: File) {
        val uriString = Settings.backup_tree_uri
        if (uriString.isBlank()) return
        val context = application ?: return
        val tree = runCatching { DocumentFile.fromTreeUri(context, uriString.toUri()) }.getOrNull() ?: return
        runCatching {
            tree.findFile(archive.name)?.delete()
            val document = tree.createFile("application/gzip", archive.name) ?: error("cannot create SAF document")
            var complete = false
            try {
                val output = context.contentResolver.openOutputStream(document.uri) ?: error("cannot open SAF output")
                output.use { archive.inputStream().use { input -> input.copyTo(it) } }
                check(document.length() == archive.length()) { "SAF copy size mismatch" }
                complete = true
            } finally {
                // A partial document under the final name would later be restored as if complete.
                if (!complete) {
                    try {
                        document.delete()
                    } catch (_: Exception) {}
                }
            }
        }
            .onFailure { Log.w("TerminalBackup", "SAF mirror failed: ${it.message}") }
        // Prune outside the copy: one failed copy must not stop old mirrors from being pruned.
        runCatching {
            val light = isLightName(archive.name)
            val keep = Settings.auto_backup_keep.coerceIn(1, 20)
            tree
                .listFiles()
                .filter { it.name?.let { name -> isArchiveName(name) && isLightName(name) == light } == true }
                .sortedByDescending { it.lastModified() }
                .drop(keep)
                .forEach { it.delete() }
        }
            .onFailure { Log.w("TerminalBackup", "SAF prune failed: ${it.message}") }
    }

    /**
     * Restores [archive] into the sandbox and, for current archives, the user home. Everything is extracted into a
     * staging directory first; the live directories are only replaced once tar exited 0, so a corrupt backup never
     * destroys the current install.
     *
     * Returns null on success, otherwise a human-readable error string.
     */
    suspend fun restore(archive: File): String? = sandboxMutex.withLock {
        // The authoritative check: see create().
        if (SessionService.instance?.hasActiveWork() == true) {
            return@withLock "sessions are running"
        }
        restoreUnlocked(archive)
    }

    private suspend fun restoreUnlocked(archive: File): String? =
        withContext(Dispatchers.IO) {
            // Unique per restore: a fixed name let a failed cleanup mix two archives.
            val staging = getTempDir().child("terminal-restore-staging-${UUID.randomUUID()}")
            // Failed runs can leave read-only trees behind; only old ones are removed.
            val staleBefore = System.currentTimeMillis() - 60 * 60 * 1000L
            getTempDir()
                .listFiles { f -> f.name.startsWith("terminal-restore-staging") }
                ?.filter { it.lastModified() < staleBefore }
                ?.forEach { it.deleteSafely() }
            try {
                staging.mkdirs()

                // The archive is user-supplied: check it before extracting.
                validateArchive(archive)?.let {
                    return@withContext it
                }

                // -z is explicit: some toybox builds don't sniff gzip.
                val process = ProcessBuilder("tar", "-xzf", archive.absolutePath, "-C", staging.absolutePath).start()
                // Drain stderr concurrently; reading after waitFor() deadlocks if
                // tar fills the pipe before exiting.
                var stderr = ""
                val stderrDrain = Thread {
                    stderr = runCatching { process.errorStream.bufferedReader().use { it.readText() } }.getOrDefault("")
                }
                stderrDrain.start()
                val timedOut = !process.waitFor(TAR_TIMEOUT_MINUTES, TimeUnit.MINUTES)
                if (timedOut) {
                    process.destroyForcibly()
                }
                stderrDrain.join(5_000)

                if (timedOut) {
                    return@withContext "tar timed out"
                }

                val code = process.exitValue()
                if (code != 0) {
                    return@withContext (stderr.lineSequence().firstOrNull { it.isNotBlank() }
                        ?: "tar exited with $code")
                }

                // User-supplied archives are a trust boundary: reject symlinks that
                // escape the extracted root. The real rootfs legitimately contains
                // many `..` links and guest-absolute links, so validate the target
                // text the same way the installer does instead of resolving it on
                // the host filesystem. Hard links are made through the host path and
                // are not readable from the listing: a file whose link count exceeds
                // the number of its names inside staging is also linked outside.
                val stagingPath = staging.toPath()
                val seen = HashMap<Any, Int>()
                val expectedLinks = HashMap<Any, Int>()
                val unsafeLink = runCatching {
                    Files.walk(stagingPath).use { paths ->
                        paths.iterator().asSequence().any { path ->
                            val attributes =
                                Files.readAttributes(
                                    path,
                                    BasicFileAttributes::class.java,
                                    LinkOption.NOFOLLOW_LINKS,
                                )
                            if (!attributes.isDirectory && !attributes.isSymbolicLink) {
                                val key = attributes.fileKey()
                                if (key != null) {
                                    seen.merge(key, 1, Int::plus)
                                    val nlink =
                                        runCatching { Files.getAttribute(path, "unix:nlink") as? Int }.getOrNull() ?: 1
                                    expectedLinks[key] = maxOf(expectedLinks[key] ?: 0, nlink)
                                }
                            }
                            val guestPath = stagingPath.relativize(path).toString()
                            if (Files.isSymbolicLink(path)) {
                                // A host-side read of a meta directory would follow an
                                // absolute guest link outside staging. Never allow links
                                // in the metadata tree we later read with File APIs.
                                isUnsafeBackupLink(guestPath, Files.readSymbolicLink(path).toString())
                            } else {
                                false
                            }
                        }
                    }
                }
                    .getOrDefault(true)
                if (unsafeLink || expectedLinks.any { (key, nlink) -> nlink > (seen[key] ?: 0) }) {
                    return@withContext "backup contains unsafe symlinks"
                }

                // A symlink inside the tree was already rejected above; a link *named*
                // sandbox or home can still pass that walk because it resolves inside
                // staging. Reject it at the swap boundary for both V1 and V2 archives.
                val topLevelLinks =
                    listOf("sandbox", "home", "tawcroot").any { name ->
                        val entry = File(staging, name)
                        Files.exists(entry.toPath(), LinkOption.NOFOLLOW_LINKS) && !isRealDirectory(entry)
                    }
                if (topLevelLinks) {
                    return@withContext "backup contains unsafe symlinks"
                }

                val sandboxTarget = localDir().child("sandbox")
                val storeTarget = tawcrootStoreDir(sandboxTarget)
                val stagedSandbox = File(staging, "sandbox")
                val stagedHome = File(staging, "home")
                val stagedStore = File(staging, "tawcroot")
                val stagedStoreExists = Files.exists(stagedStore.toPath(), LinkOption.NOFOLLOW_LINKS)
                val metaDirs =
                    staging
                        .listFiles { file ->
                            file.name.startsWith("backup-meta-") &&
                                Files.isDirectory(file.toPath(), LinkOption.NOFOLLOW_LINKS)
                        }
                        .orEmpty()
                // Read the meta snapshot before a swap can move the staging
                // tree it lives in (the V1 swap renames all of staging).
                val metaDir = metaDirs.firstOrNull()
                val settingsSnapshot =
                    metaDir
                        ?.let { File(it, "settings.json") }
                        ?.takeIf { Files.isRegularFile(it.toPath(), LinkOption.NOFOLLOW_LINKS) }
                        ?.readText()
                val keybindingsSnapshot =
                    metaDir
                        ?.let { File(it, "keybindings.json") }
                        ?.takeIf { Files.isRegularFile(it.toPath(), LinkOption.NOFOLLOW_LINKS) }
                        ?.readText()
                // A session may have started while the archive was extracted
                // (restore()'s check is one moment in time): swapping the
                // rootfs under a live shell strands it on deleted files.
                if (SessionService.instance?.hasActiveWork() == true) {
                    return@withContext "sessions are running"
                }
                // A V1 archive is itself a rootfs, so it can legitimately contain both
                // /sandbox and /home. `bin/bash` at the archive root settles the case.
                val isRootfsAtRoot = File(staging, "bin/bash").isFile
                // The trees this restore replaced; only these are deleted on success below.
                val rollbacks = mutableListOf<File>()
                val restoreKind =
                    classifyRestore(
                        topLevelEntries = staging.list()?.toList().orEmpty(),
                        isRootfsAtRoot = isRootfsAtRoot,
                        sandboxEntryIsDirectory = stagedSandbox.isDirectory,
                        homeEntryIsDirectory = stagedHome.isDirectory,
                        sandboxEntryExists = Files.exists(stagedSandbox.toPath(), LinkOption.NOFOLLOW_LINKS),
                        hasPackageManifest = metaDirs.any { File(it, "installed-packages.txt").isFile },
                    )
                when (restoreKind) {
                    RestoreKind.NOT_A_BACKUP -> return@withContext "not a terminal backup archive"
                    RestoreKind.LIGHT -> {
                        // Home, settings and the package manifest are the whole
                        // payload; the installed rootfs stays untouched.
                        // localDir()/home, not sandboxHomeDir(): that would create the
                        // target first and defeat swapDirectory's recovery of a .old tree.
                        val homeSwap = swapDirectory(stagedHome, localDir().child("home"))
                        homeSwap.error?.let {
                            return@withContext it
                        }
                        homeSwap.rollback?.let { rollbacks += it }
                    }
                    RestoreKind.V1_ROOTFS -> {
                        // Old archives never contained home; leave the user's home alone.
                        val sandboxSwap = swapDirectory(staging, sandboxTarget)
                        sandboxSwap.error?.let {
                            return@withContext it
                        }
                        sandboxSwap.rollback?.let { rollbacks += it }
                    }
                    RestoreKind.V2_SANDBOX_HOME -> {
                        // A V2 archive is trusted on two directory names: make
                        // sure the sandbox really is a rootfs before swapping.
                        if (!File(stagedSandbox, "bin/bash").isFile) {
                            return@withContext "not a terminal backup archive"
                        }
                        val storeSwap =
                            if (stagedStoreExists) {
                                swapDirectory(stagedStore, storeTarget).also { swap ->
                                    swap.error?.let {
                                        return@withContext it
                                    }
                                }
                            } else {
                                null
                            }
                        val sandboxSwap = swapDirectory(stagedSandbox, sandboxTarget)
                        sandboxSwap.error?.let { error ->
                            storeSwap?.let { swap ->
                                val old = swap.rollback
                                if (old != null) restoreRollback(storeTarget, old) else storeTarget.deleteSafely()
                            }
                            return@withContext error
                        }
                        val homeSwap = swapDirectory(stagedHome, localDir().child("home"))
                        homeSwap.error?.let { error ->
                            // The sandbox was already replaced; put the exact old trees back.
                            val rollback = sandboxSwap.rollback
                            if (rollback != null && !restoreRollback(sandboxTarget, rollback)) {
                                return@withContext "restore failed; previous sandbox left at ${rollback.name}: $error"
                            }
                            storeSwap?.let { swap ->
                                val old = swap.rollback
                                if (old != null) restoreRollback(storeTarget, old) else storeTarget.deleteSafely()
                            }
                            return@withContext error
                        }
                        storeSwap?.rollback?.let { rollbacks += it }
                        sandboxSwap.rollback?.let { rollbacks += it }
                        homeSwap.rollback?.let { rollbacks += it }
                    }
                }
                // An archive from before tawcroot (or one without a link store)
                // replaces the rootfs and home; the old store has no referrers
                // left in the restored tree. A light restore leaves the rootfs
                // (and its store) untouched.
                val restoredStore = restoreKind == RestoreKind.V2_SANDBOX_HOME && stagedStoreExists
                if (restoreKind != RestoreKind.LIGHT && !restoredStore) storeTarget.deleteSafely()

                // Newer archives carry a settings/keybindings snapshot. Older ones simply
                // skip this step, so restoring them stays backwards compatible.
                settingsSnapshot?.let { text ->
                    val oldLocale = Locale.forLanguageTag(Settings.current_lang)
                    try {
                        BackupSettings.restore(
                            text,
                            BackupSettings.schemaFromClasses(
                                Preference.preferenceTypes + FeatureRegistry.toggleTypes(),
                            ),
                        ) { key, value ->
                            Preference.put(key, value)
                        }
                        // Toggles are plain preferences, not CachedPreferences, so
                        // put() does not update their in-memory state.
                        FeatureRegistry.syncToggles()
                        // A restored auto_backup/interval must reach JobScheduler too.
                        AutoBackupJobService.reschedule(application!!)
                        // The language and the exposed SAF home are runtime state, not only preferences.
                        withContext(Dispatchers.Main.immediate) {
                            DocumentProvider.setDocumentProviderEnabled(application!!, Settings.expose_home_dir)
                            setAppLanguage(Locale.forLanguageTag(Settings.current_lang), oldLocale)
                        }
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        Log.w("TerminalBackup", "settings restore failed", e)
                    }
                }
                keybindingsSnapshot?.let { text ->
                    if (!KeybindingsManager.replaceKeybindings(text)) {
                        Log.w("TerminalBackup", "keybindings restore failed")
                    }
                }

                // Every swap succeeded, so the restored tree is authoritative. Metadata failures above are logged,
                // not reported as a failed restore: the tree has already been replaced and cannot be rolled back.
                // deleteSafely: the old trees may link outside the sandbox.
                // Only this restore's rollbacks: an older .old may be the last copy left by a failed restore and is
                // not ours to delete.
                rollbacks.forEach { it.deleteSafely() }

                localDir().child(".terminal_setup_ok_DO_NOT_REMOVE").createFileIfNot()
                null
            } catch (e: Exception) {
                e.message ?: "restore failed"
            } finally {
                if (staging.exists()) staging.deleteSafely()
            }
        }

    private fun oldBackups(target: File): List<File> =
        target.parentFile
            ?.listFiles { file -> file.name == "${target.name}.old" || file.name.startsWith("${target.name}.old-") }
            ?.toList()
            .orEmpty()

    /** Moves [source] into [target], keeping the old target as `<name>.old` until every swap succeeds. */
    private fun swapDirectory(source: File, target: File): SwapResult {
        // An interrupted restore can leave an old tree without a live target;
        // recover the newest one first so there is always something to roll back to.
        if (!target.exists()) {
            val backup = oldBackups(target).maxByOrNull { it.lastModified() }
            if (backup != null && !backup.renameTo(target)) {
                return SwapResult("could not recover the previous ${target.name}", null)
            }
        }
        // A previous failed restore may have left a `.old` behind. Use a fresh name
        // instead of deleting it: it may be the only recoverable copy.
        var previous = File(target.parentFile, "${target.name}.old")
        var suffix = 1
        while (previous.exists()) {
            previous = File(target.parentFile, "${target.name}.old-${suffix++}")
        }
        val hadTarget = target.exists()
        if (hadTarget && !target.renameTo(previous)) {
            return SwapResult("could not move the current ${target.name} aside", null)
        }
        if (!source.renameTo(target)) {
            if (hadTarget) previous.renameTo(target)
            return SwapResult("could not move the restored ${target.name} into place", null)
        }
        // Intentionally left for restore() to delete once all swaps succeeded.
        return SwapResult(null, previous.takeIf { hadTarget })
    }

    /**
     * Why [archive] must not be extracted, or null when it is safe. The archive is user-supplied: member names must
     * stay inside the extraction root, and no member may be written through a link extracted before it (tar follows
     * links in archive order). Read from the tar headers themselves: a text listing is ambiguous for names that contain
     * " -> ".
     */
    private fun validateArchive(archive: File): String? {
        val members = readTarMembers(archive) ?: return "could not read the backup"
        return unsafeArchiveReason(members)
    }

    private fun allocatableBytes(dir: File): Long {
        val storage = application?.getSystemService(StorageManager::class.java)
        if (storage != null) {
            val bytes = runCatching {
                storage.getAllocatableBytes(storage.getUuidForPath(dir))
            }
                .getOrNull()
            if (bytes != null) return bytes
        }
        return StatFs(dir.path).availableBytes
    }
}
