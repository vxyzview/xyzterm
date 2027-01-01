package com.xyzterm.terminal

import android.annotation.SuppressLint
import android.content.Context
import android.os.SystemClock
import android.os.Trace
import android.system.Os
import com.xyzterm.exec.guestDirectoryMounts
import com.xyzterm.file.child
import com.xyzterm.file.deleteSafely
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption
import java.util.zip.ZipInputStream
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal data class RootfsEntry(
    val path: String,
    val type: String,
    val mode: Int,
    val size: Long,
    val target: String?,
)

internal data class RootfsManifest(val bytes: Long, val entries: List<RootfsEntry>)

/** Hand-rolled TSV parse: no reflection, so R8 cannot break first launch. */
internal fun parseRootfsManifest(text: String): RootfsManifest {
    var bytes = 0L
    val entries = mutableListOf<RootfsEntry>()
    text.lineSequence().forEach { line ->
        val parts = line.split('\t')
        when (parts.firstOrNull()) {
            "B" -> bytes = parts.getOrNull(1)?.toLongOrNull() ?: 0L
            "D",
            "L",
            "F" -> {
                val path = parts.getOrNull(1) ?: return@forEach
                val type = parts[0].lowercase()
                val mode = parts.getOrNull(2)?.toIntOrNull() ?: 0
                val size = if (type == "f") parts.getOrNull(3)?.toLongOrNull() ?: 0L else 0L
                val target = if (type == "l") parts.getOrNull(3) else null
                entries += RootfsEntry(path, type, mode, size, target)
            }
        }
    }
    return RootfsManifest(bytes, entries)
}

/** Rejects absolute paths and any `..` segment before they touch the filesystem. */
internal fun isSafeEntryPath(path: String): Boolean = !path.startsWith("/") && path.split('/').none { it == ".." }

/**
 * A link target is safe only if it stays inside the rootfs. Relative targets resolve from the link's own directory;
 * absolute targets are guest paths and resolve from the root (xyzroot re-roots them on the guest side).
 */
internal fun isSafeLinkTarget(linkPath: String, target: String): Boolean {
    val base = if (target.startsWith("/")) "" else File(linkPath).parent.orEmpty()
    val segments = mutableListOf<String>()
    (base + "/" + target.trimStart('/')).split('/').forEach { part ->
        when {
            part.isEmpty() || part == "." -> Unit
            part == ".." -> {
                if (segments.isEmpty()) return false
                segments.removeAt(segments.lastIndex)
            }
            else -> segments += part
        }
    }
    return true
}

/**
 * Copies a rootfs that was already unpacked at build time. No tar, no ptrace overhead on the device — just files,
 * directories and symlinks.
 */
object RootfsInstaller {
    fun isAvailable(context: Context, asset: RootfsAsset): Boolean {
        val files = context.assets.list("terminal")?.toSet().orEmpty()
        return "rootfs-${asset.abi}.zip" in files && "rootfs-${asset.abi}.tsv" in files
    }

    @SuppressLint("UnclosedTrace")
    suspend fun install(
        context: Context,
        asset: RootfsAsset,
        root: File,
        onProgress: suspend (copied: Long, total: Long) -> Unit,
    ) =
        withContext(Dispatchers.IO) {
            // Named trace section so macrobenchmark can measure the real first-launch cost.
            Trace.beginSection("rootfs_install")
            try {
                installInternal(context, asset, root, onProgress)
            } finally {
                Trace.endSection()
            }
        }

    private suspend fun installInternal(
        context: Context,
        asset: RootfsAsset,
        root: File,
        onProgress: suspend (copied: Long, total: Long) -> Unit,
    ) {
        val manifestName = "terminal/rootfs-${asset.abi}.tsv"
        val zipName = "terminal/rootfs-${asset.abi}.zip"
        val manifest = context.assets.open(manifestName).use { parseRootfsManifest(it.reader().readText()) }

        // A lost marker must not destroy a working userspace: recreate it
        // instead. Only a clearly incomplete tree is replaced.
        val marker = File(root.parentFile, ".terminal_setup_ok_DO_NOT_REMOVE")
        if (isInstallComplete(root, manifest)) {
            marker.createNewFile()
            writeContainerConfig(root)
            onProgress(manifest.bytes, manifest.bytes)
            return
        }
        // deleteSafely: a partially installed rootfs may hold links out; never
        // delete their targets. A marker means this tree was fully installed once: heal it in
        // place (the copy below overwrites every manifest file) instead of destroying apt state
        // and user config.
        if (shouldReplaceRootfs(root, marker)) {
            if (root.exists()) root.deleteSafely()
        }
        root.mkdirs()

        val modes = manifest.entries.filter { isSafeEntryPath(it.path) }.associate { it.path to it.mode }
        val sizes =
            manifest.entries.filter { it.type == "f" && isSafeEntryPath(it.path) }.associate { it.path to it.size }
        // Android creates dirs with 0700; dpkg compares them to the
        // package's 0755, so apply the archived modes to every directory.
        manifest.entries
            .filter { it.type == "d" && isSafeEntryPath(it.path) }
            .forEach { entry ->
                val dir = File(root, entry.path)
                if (!prepareHostWrite(dir, root)) return@forEach
                dir.mkdirs()
                if (entry.mode != 0) {
                    try {
                        Os.chmod(dir.absolutePath, entry.mode)
                    } catch (e: Exception) {}
                }
            }
        try {
            Os.chmod(root.absolutePath, 493)
        } catch (e: Exception) {}

        // Files first: a malicious symlink must never redirect a later write outside the rootfs.
        // The zip stream is sequential, the writes are not: a small pool of writers overlaps each
        // file's open/write/close latency, with a byte budget so memory stays bounded.
        var lastEmit = 0L
        var lastParent: String? = null
        // One buffer for all entries: copyTo allocated 64 KB per file, ~7k times.
        val copyBuffer = ByteArray(64 * 1024)
        val copy =
            copyRootfsEntries(
                writers = 2,
                budgetMiB = 32,
                chmod = { file, mode ->
                    try {
                        Os.chmod(file.absolutePath, mode)
                    } catch (e: Exception) {}
                },
                onCopied = { copied ->
                    val now = SystemClock.elapsedRealtime()
                    if (now - lastEmit >= 250L) {
                        lastEmit = now
                        onProgress(copied, manifest.bytes)
                    }
                },
            ) { emit ->
                context.assets.open(zipName).use { raw ->
                    ZipInputStream(raw.buffered()).use { zip ->
                        var entry = zip.nextEntry
                        while (entry != null) {
                            val name = entry.name
                            if (isSafeEntryPath(name)) {
                                val target = File(root, name)
                                // Never write or chmod through a link the guest planted.
                                if (prepareHostWrite(target, root)) {
                                    // Entries walk in tree order, so parents repeat consecutively; only
                                    // mkdir on change.
                                    val parent = target.parentFile
                                    if (parent != null && parent.absolutePath != lastParent) {
                                        parent.mkdirs()
                                        lastParent = parent.absolutePath
                                    }
                                    val mode = modes[name] ?: 0
                                    val threshold = LARGE_ROOTFS_ENTRY_BYTES.toInt()
                                    val head = zip.readEntryUpTo(threshold + 1, copyBuffer)
                                    if (head.size > threshold) {
                                        val done = CompletableDeferred<Unit>()
                                        emit(
                                            RootfsWrite(
                                                target = target,
                                                data = ByteArray(0),
                                                mode = mode,
                                                permits = 0,
                                                stream = { out ->
                                                    out.write(head)
                                                    var read = zip.read(copyBuffer)
                                                    while (read != -1) {
                                                        out.write(copyBuffer, 0, read)
                                                        read = zip.read(copyBuffer)
                                                    }
                                                },
                                                byteCount = sizes[name] ?: head.size.toLong(),
                                                done = done,
                                            ),
                                        )
                                        done.await()
                                    } else {
                                        emit(
                                            RootfsWrite(
                                                target = target,
                                                data = head,
                                                mode = mode,
                                                permits = (head.size + PERMIT_BYTES - 1) / PERMIT_BYTES,
                                            ),
                                        )
                                    }
                                }
                            }
                            zip.closeEntry()
                            entry = zip.nextEntry
                        }
                    }
                }
            }
        // Every writer finished before the links below are made.
        copy.error?.let { throw it }

        onProgress(manifest.bytes, manifest.bytes)
        manifest.entries
            .filter { it.type == "l" }
            .forEach { entry ->
                val target = entry.target
                if (target == null || !isSafeEntryPath(entry.path) || !isSafeLinkTarget(entry.path, target)) {
                    return@forEach
                }
                try {
                    Os.symlink(target, File(root, entry.path).absolutePath)
                } catch (e: Exception) {}
            }
        writeContainerConfig(root)
        marker.createNewFile()
    }

    /**
     * Whether an incomplete install replaces the existing tree. A marker means this tree was fully installed once, so
     * it is healed in place instead of deleted: the zip copy overwrites every manifest file.
     */
    internal fun shouldReplaceRootfs(root: File, marker: File): Boolean = root.exists() && !marker.exists()

    internal fun isInstallComplete(root: File, manifest: RootfsManifest): Boolean {
        // Only existence matters here. Comparing byte length used to wipe a working
        // rootfs when a user edited a config file and the marker was missing.
        val files = manifest.entries.filter { it.type == "f" && isSafeEntryPath(it.path) }
        // Symlinks are created after the file loop; without this an interruption
        // between the two is mistaken for a finished install.
        val links = manifest.entries.filter { it.type == "l" && isSafeEntryPath(it.path) }
        // Absolute links may resolve outside the sandbox on the host, so check the
        // entry itself rather than following it.
        return files.isNotEmpty() &&
            files.all { File(root, it.path).isFile } &&
            links.all { Files.exists(File(root, it.path).toPath(), LinkOption.NOFOLLOW_LINKS) }
    }

    /** Whether a parent of this file resolves outside [root] (a guest-planted symlink). */
    private fun File.hasParentOutside(root: File): Boolean {
        val parent = parentFile ?: return true
        val rootPath = root.canonicalPath
        val parentPath = parent.canonicalPath
        return parentPath != rootPath && !parentPath.startsWith("$rootPath${File.separator}")
    }

    /**
     * True when [target] may be written: its resolved parent must stay inside [root], and a symlink at the leaf is
     * unlinked first so the write creates a real file instead of following the link.
     */
    internal fun prepareHostWrite(target: File, root: File): Boolean {
        if (target.hasParentOutside(root)) return false
        if (Files.isSymbolicLink(target.toPath())) {
            try {
                Files.delete(target.toPath())
            } catch (e: Exception) {
                return false
            }
        }
        return true
    }

    /** Never write through a symlink planted at a config path: host writes must stay in the rootfs. */
    private fun File.writeGuestConfig(root: File, text: String) {
        if (!prepareHostWrite(this, root)) return
        if (isFile && readText() == text) return
        writeText(text)
    }

    /**
     * Re-assert what must track the device state on every sandbox spawn: /tmp's mode, the base users the unconfigured
     * tree lacks, the current DNS, the Debian apt sources of terminals installed from an older snapshot-pinned rootfs,
     * and the mount points of the external storage bindings. Best effort - a heal must never take the spawn down with
     * it, so a bad guest file or a full disk is logged and the command runs with whatever config exists.
     */
    fun ensureContainerConfig(root: File) {
        if (!root.child("etc").isDirectory) return
        try {
            ensureWritableTmp(root)
            ensureBaseUsers(root)
            ensureDebianAptSources(root)
            refreshResolvConf(root)
            // The full bind list, not just /sdcard: a restore replaces the sandbox with an archive
            // that excludes the bound host directories.
            ensureBindMountPoints(root, guestDirectoryMounts())
        } catch (e: Exception) {
            e.printStackTrace()
        }
    }

    /**
     * Guest directories that the app binds into the sandbox. xyzroot resolves bind destinations by name and does not
     * require the directory to exist in the rootfs, but creating it keeps the host tree browsable and matches what the
     * guest expects to find. A Debian tree has no /sdcard, which hid the phone's storage from the shell.
     */
    @SuppressLint("SdCardPath")
    internal fun ensureBindMountPoints(root: File, mounts: List<String> = listOf("/sdcard")) {
        mounts.forEach { mount ->
            if (!File(mount).exists()) return@forEach
            val target = root.child(mount.trimStart('/'))
            // A guest-planted symlink must not redirect the mkdir outside.
            if (target.hasParentOutside(root)) return@forEach
            target.mkdirs()
        }
    }

    /**
     * The shipped tree is an unconfigured debootstrap: /etc/passwd only appears when setup-base runs, and without it
     * dpkg's own postinsts fail (chown root:root), leaving the base system unconfigured. Seed the users before anything
     * in the guest runs, exactly like setup-base. An existing file is never touched - it may hold the user's own
     * accounts.
     */
    private fun ensureBaseUsers(root: File) {
        listOf("passwd" to "passwd.master", "group" to "group.master").forEach { (target, master) ->
            val file = root.child("etc/$target")
            // exists() follows the last component: a dangling guest link would pass it
            // and the copy below would create the file at its target, outside the rootfs.
            if (Files.isSymbolicLink(file.toPath())) return@forEach
            if (file.exists()) return@forEach
            val source = root.child("usr/share/base-passwd/$master")
            if (!source.isFile) return@forEach
            // A guest-planted symlink must not redirect the copy outside.
            if (file.hasParentOutside(root)) return@forEach
            try {
                source.copyTo(file)
            } catch (e: Exception) {
                e.printStackTrace()
            }
        }
    }

    /**
     * Older rootfs builds kept debootstrap's snapshot.debian.org sources.list, which pinned apt to the build date and
     * had no `-updates`/`-backports` suites: `apt upgrade` found nothing and `apt install -t trixie-backports ...`
     * failed with "The value 'trixie-backports' is invalid for APT::Default-Release". Rewrite only the stock
     * single-line snapshot entry to the official Debian suites for the installed codename, so existing terminals follow
     * debian.org while any user-customized sources stay untouched.
     */
    private fun ensureDebianAptSources(root: File) {
        val sources = root.child("etc/apt/sources.list")
        if (Files.isSymbolicLink(sources.toPath()) || !sources.isFile) return
        val text =
            try {
                sources.readText()
            } catch (e: Exception) {
                return
            }
        if (!STOCK_SNAPSHOT_SOURCES.matches(text.trim())) return
        val codename =
            root
                .child("etc/os-release")
                .takeIf { it.isFile }
                ?.let { osRelease ->
                    try {
                        DEBIAN_CODENAME.find(osRelease.readText())?.groupValues?.get(1)
                    } catch (e: Exception) {
                        null
                    }
                } ?: return
        sources.writeGuestConfig(root, debianAptSources(codename))
    }

    /** /tmp must stay a real 1777 directory: package managers need it. */
    private fun ensureWritableTmp(root: File) {
        val tmp = root.child("tmp")
        // A guest-planted symlink must not redirect the chmod to its target on the host.
        if (Files.isSymbolicLink(tmp.toPath())) {
            try {
                Files.delete(tmp.toPath())
            } catch (e: Exception) {}
        }
        tmp.mkdirs()
        if (tmp.isDirectory && !Files.isSymbolicLink(tmp.toPath())) {
            try {
                Os.chmod(tmp.absolutePath, 0b1000000000 or 0b111111111)
            } catch (e: Exception) {}
        }
    }

    private fun refreshResolvConf(root: File) {
        // Only trust a live lookup: offline (or before the network exists) an empty list would
        // clobber a working resolv.conf, so keep the existing one and only seed a fallback if missing.
        val dns = systemDns()
        val resolv = root.child("etc/resolv.conf")
        if (dns.isNotEmpty()) {
            resolv.writeGuestConfig(root, dns.joinToString("\n") { "nameserver $it" } + "\n")
        } else if (!resolv.exists()) {
            resolv.writeGuestConfig(root, "nameserver 8.8.8.8\nnameserver 8.8.4.4\n")
        }
    }

    private fun writeContainerConfig(root: File) {
        root.child("etc").mkdirs()
        ensureWritableTmp(root)
        root.child("etc/hostname").writeGuestConfig(root, "xyz\n")
        refreshResolvConf(root)
        root
            .child("etc/hosts")
            .writeGuestConfig(
                root,
                "127.0.0.1   localhost.localdomain localhost xyz\n\n" +
                    "::1         localhost.localdomain localhost ip6-localhost ip6-loopback\n" +
                    "fe00::0     ip6-localnet\nff00::0     ip6-mcastprefix\n" +
                    "ff02::1     ip6-allnodes\nff02::2     ip6-allrouters\nff02::3     ip6-allhosts\n",
            )
    }
}

// Entries above this size are streamed straight from the zip to disk instead of
// being buffered whole; the install's memory budget stays bounded even if one
// rootfs file grows.
private const val LARGE_ROOTFS_ENTRY_BYTES = 4L * 1024 * 1024

/** The exact sources.list debootstrap wrote for snapshot-pinned rootfs builds. */
private val STOCK_SNAPSHOT_SOURCES = Regex("""deb\s+https?://snapshot\.debian\.org/archive/debian/\S+\s+\S+\s+main""")

private val DEBIAN_CODENAME = Regex("""(?m)^VERSION_CODENAME=["']?([^"'\n]+?)["']?\s*$""")

private fun debianAptSources(codename: String): String =
    listOf(
            "deb https://deb.debian.org/debian $codename main contrib non-free non-free-firmware",
            "deb https://deb.debian.org/debian $codename-updates main contrib non-free non-free-firmware",
            "deb https://deb.debian.org/debian $codename-backports main contrib non-free non-free-firmware",
            "deb https://security.debian.org/debian-security $codename-security main contrib non-free non-free-firmware",
        )
        .joinToString("\n", postfix = "\n")
