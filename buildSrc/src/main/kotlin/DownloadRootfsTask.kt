import java.io.File
import java.io.FileOutputStream
import java.net.URI
import java.nio.file.FileVisitResult
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.attribute.BasicFileAttributes
import java.nio.file.attribute.PosixFilePermission
import java.nio.file.attribute.PosixFilePermissions
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction

/** Package data that a terminal shell never reads; see the rootfs lean-up in the task below. */
private val TRIMMABLE =
    listOf(
        "usr/share/doc",
        "usr/share/info",
        // Man pages are pruned separately by pruneManPages(): the ones named by a
        // maintainer script's update-alternatives call stay, the rest go.
        // The shell runs with LANG=C.UTF-8 by default; translated messages are opt-in via apt.
        "usr/share/locale",
    )

/**
 * Builds the vanilla Debian base rootfs tree for arm64 with the official `debootstrap` tool, fetched from the official
 * Debian mirror, and ships the extracted tree as a zip + manifest so the app never runs tar or the sandbox engine on
 * first launch.
 *
 * The suite is a floating alias (`stable`) by default, so local builds get the latest Debian stable. Release and PR
 * workflows pass `-Pxyzterm.debianSnapshot=<timestamp>` to pin snapshot.debian.org, which makes the bundled rootfs
 * reproducible. The pinned snapshot is only used to bootstrap the tree: the packaged guest's apt sources are
 * rewritten to the official deb.debian.org mirror for the release codename (including `-updates`, `-backports` and
 * `-security`), so apt inside the terminal follows Debian and can upgrade past the build date. The extra packages are
 * Debian's `starship`, `ca-certificates` and `nano`.
 *
 * Only debootstrap's first (foreign) stage runs: it downloads and extracts the base .debs without executing any target
 * binaries, so it works for every architecture on any build host. debootstrap itself insists on running as root even
 * for the foreign stage, so the task invokes it through passwordless `sudo` when the build user is not root (GitHub
 * Actions runners qualify) and hands the tree back to the build user afterwards. The dpkg database that the second
 * stage would create is generated from the extracted packages instead (see [registerDpkgDatabase]); maintainer scripts
 * are copied into place but not run. On the device, `dpkg --configure -a` finishes the setup natively if wanted.
 */
@CacheableTask
abstract class DownloadRootfsTask : DefaultTask() {
    @get:Input abstract val debianSuite: Property<String>

    @get:Input abstract val debianMirror: Property<String>

    @get:Input abstract val debianSnapshot: Property<String>

    @get:Internal abstract val stagingDir: DirectoryProperty

    @get:OutputDirectory abstract val arm64AssetsDir: DirectoryProperty

    @TaskAction
    fun download() {
        val suite = debianSuite.get()
        val mirror = debianMirror.get().trimEnd('/')
        val snapshot = debianSnapshot.get().trim()
        logger.lifecycle(
            "rootfs: suite=$suite mirror=$mirror" +
                if (snapshot.isEmpty()) " (latest stable)" else " (snapshot $snapshot)",
        )
        val workDir = stagingDir.get().asFile
        workDir.deleteRecursively()
        workDir.mkdirs()
        val debootstrap = installDebootstrap(mirror, workDir)
        val verifyGpg = hasGpgv()
        val sudo = needsSudo()

        buildAbi(
            "arm64",
            "arm64",
            debootstrap,
            verifyGpg,
            sudo,
            suite,
            mirror,
            workDir,
            arm64AssetsDir.get().asFile,
        )
    }

    private fun buildAbi(
        abi: String,
        debianArch: String,
        debootstrap: Pair<File, File>,
        verifyGpg: Boolean,
        sudo: Boolean,
        suite: String,
        mirror: String,
        workDir: File,
        assets: File,
    ) {
        val staging = File(workDir, abi)
        staging.mkdirs()
        val tree = File(staging, "tree")
        // debootstrap refuses to run as a non-root user even for --foreign, so
        // go through sudo when needed (passwordless on GitHub Actions runners).
        val command =
            mutableListOf<String>().apply {
                if (sudo) add("sudo")
                addAll(listOf("env", "DEBOOTSTRAP_DIR=${debootstrap.second.absolutePath}"))
                // minbase: only required packages plus apt. The default variant also
                // ships "important" ones (systemd, udev, iproute2, cron, ...) that do
                // nothing inside the sandbox and cost ~46 MiB per ABI.
                // Included on top: starship (used when the user brings a starship
                // config), ca-certificates (apt over HTTPS; standard priority, so no
                // variant ships it) and nano ($EDITOR).
                addAll(
                    listOf(
                        "sh",
                        debootstrap.first.absolutePath,
                        "--foreign",
                        "--arch=$debianArch",
                        "--variant=minbase",
                        "--include=starship,ca-certificates,nano",
                    ),
                )
            }
        // Without gpgv on the build host debootstrap cannot verify the signed
        // Release file; the mirror is still fetched over HTTPS.
        if (!verifyGpg) command.add("--no-check-gpg")
        command.addAll(listOf(suite, tree.absolutePath, mirror))
        runChecked(command, null)
        if (sudo) {
            // The tree is root-owned now; hand it back so packaging can read it.
            val owner = "${runChecked(listOf("id", "-u"), null).trim()}:${runChecked(listOf("id", "-g"), null).trim()}"
            runChecked(listOf("sudo", "chown", "-R", owner, tree.absolutePath), null)
        }

        val osRelease = File(tree, "etc/os-release")
        check(osRelease.isFile && "debian" in osRelease.readText().lowercase()) {
            "debootstrap for $debianArch did not produce a Debian tree"
        }

        configureAptSources(tree, suite)
        registerDpkgDatabase(tree, staging)
        pruneManPages(tree)
        generateCaBundle(tree)
        installSetupScript(tree)

        // Build residue that must not ship: debootstrap's own log dir and the
        // apt caches (the .deb archives were consumed above).
        File(tree, "debootstrap").deleteRecursively()
        File(tree, "var/lib/apt/lists").deleteRecursively()
        File(tree, "var/lib/apt/lists").mkdirs()

        // ~half of a full image is data the shell never needs. Drop it before
        // packaging so the APK and every update download stay smaller.
        TRIMMABLE.forEach { File(tree, it).deleteRecursively() }
        // Some helpers ship with restrictive modes; give the build
        // user access so they can be packaged. Runtime modes come from the manifest.
        Files.walkFileTree(
            tree.toPath(),
            object : SimpleFileVisitor<Path>() {
                override fun preVisitDirectory(dir: Path, attrs: BasicFileAttributes): FileVisitResult {
                    grantBuildUser(dir)
                    return FileVisitResult.CONTINUE
                }

                override fun visitFile(file: Path, attrs: BasicFileAttributes): FileVisitResult {
                    grantBuildUser(file)
                    return FileVisitResult.CONTINUE
                }
            },
        )

        assets.mkdirs()
        val manifest = StringBuilder("B\t0\n")
        var totalBytes = 0L
        var entryCount = 0
        val zip = File(assets, "rootfs-$abi.zip")
        ZipOutputStream(FileOutputStream(zip)).use { out ->
            Files.walk(tree.toPath()).use { paths ->
                // Sorted so the manifest and zip entry order do not depend on the
                // filesystem's directory order (the build is advertised as reproducible).
                paths.sorted().iterator().let { it ->
                    while (it.hasNext()) {
                        val path = it.next()
                        val rel = tree.toPath().relativize(path).toString().replace(File.separatorChar, '/')
                        if (rel.isEmpty()) continue
                        val kind =
                            when {
                                Files.isSymbolicLink(path) -> "l"
                                Files.isDirectory(path) -> "d"
                                Files.isRegularFile(path) -> "f"
                                else -> continue
                            }
                        val mode = posixMode(path)
                        val target = if (kind == "l") Files.readSymbolicLink(path).toString() else null
                        val size = if (kind == "f") Files.size(path) else 0L
                        totalBytes += size
                        when (kind) {
                            "d" -> manifest.append("D\t").append(rel).append('\t').append(mode)
                            "l" ->
                                manifest.append("L\t").append(rel).append('\t').append(mode).append('\t').append(target)
                            else ->
                                manifest.append("F\t").append(rel).append('\t').append(mode).append('\t').append(size)
                        }
                        manifest.append('\n')
                        entryCount++

                        if (kind == "f") {
                            val entry = ZipEntry(rel)
                            entry.time = 0L
                            out.putNextEntry(entry)
                            Files.newInputStream(path).use { input -> input.copyTo(out) }
                            out.closeEntry()
                        }
                    }
                }
            }
        }
        val body = manifest.toString().substringAfter('\n')
        File(assets, "rootfs-$abi.tsv").writeText("B\t$totalBytes\n$body")
        logger.lifecycle("rootfs $abi: $entryCount entries, $totalBytes bytes")
        File(assets, "archm-$abi.bin").delete()
        File(assets, "archm-$abi.bin.part").delete()
    }

    /**
     * debootstrap points the guest at the mirror it was given, which for pinned builds is a dated snapshot URL with a
     * single `stable` suite: `apt upgrade` would then never find anything and `-t trixie-backports` would fail with
     * "not available in the sources". Replace that stock entry with the official Debian suites for the release
     * codename so updates, security fixes and backports all resolve.
     */
    private fun configureAptSources(tree: File, suite: String) {
        val codename =
            File(tree, "etc/os-release")
                .takeIf { it.isFile }
                ?.let { osRelease ->
                    Regex("""(?m)^VERSION_CODENAME=["']?([^"'\n]+?)["']?\s*$""")
                        .find(osRelease.readText())
                        ?.groupValues
                        ?.get(1)
                } ?: suite
        val sources = File(tree, "etc/apt/sources.list")
        sources.parentFile.mkdirs()
        sources.writeText(
            """
            deb https://deb.debian.org/debian $codename main contrib non-free non-free-firmware
            deb https://deb.debian.org/debian $codename-updates main contrib non-free non-free-firmware
            deb https://deb.debian.org/debian $codename-backports main contrib non-free non-free-firmware
            deb https://security.debian.org/debian-security $codename-security main contrib non-free non-free-firmware
            """
                .trimIndent() + "\n",
        )
    }

    /**
     * Drops man pages nothing at runtime registers through update-alternatives. The pages are already
     * gzipped, so they cost their full size in the APK (~3.3 MiB of the shipped rootfs), and the shell
     * is a terminal, not a manual reader. Pages named as slave targets by a maintainer script are kept
     * so update-alternatives does not warn for every missing slave on each package transaction.
     */
    private fun pruneManPages(tree: File) {
        val manDir = File(tree, "usr/share/man")
        if (!manDir.isDirectory) return
        val referenced = mutableSetOf<String>()
        val infoDir = File(tree, "var/lib/dpkg/info")
        infoDir.listFiles()?.forEach { file ->
            if (!file.isFile || DPKG_SCRIPT_SUFFIXES.none { file.name.endsWith(it) }) return@forEach
            val text = runCatching { file.readText() }.getOrNull() ?: return@forEach
            MAN_PAGE_REFERENCE.findAll(text).forEach { match -> referenced += match.value }
        }
        manDir.walkBottomUp().forEach { entry ->
            when {
                entry.isFile -> {
                    val guestPath = "/" + entry.relativeTo(tree).invariantSeparatorsPath
                    if (guestPath !in referenced) entry.delete()
                }
                entry != manDir && entry.listFiles()?.isEmpty() == true -> entry.delete()
            }
        }
    }

    /**
     * Populates the dpkg database for a foreign-bootstrap tree, the way `dpkg --unpack` would: a status entry and an
     * info directory (file list, conffiles, md5sums, maintainer scripts) per package, constructed from the .debs
     * debootstrap left in the apt cache. Scripts are copied, not run, so package state is "install ok unpacked" until
     * the device configures them.
     */
    private fun registerDpkgDatabase(tree: File, staging: File) {
        val archives = File(tree, "var/cache/apt/archives")
        val debs = archives.listFiles { f -> f.isFile && f.extension == "deb" }?.sortedBy { it.name }.orEmpty()
        check(debs.isNotEmpty()) { "debootstrap left no .deb archives to register" }
        val infoDir = File(tree, "var/lib/dpkg/info").apply { mkdirs() }
        val status = StringBuilder()

        for (deb in debs) {
            val tmp = File(staging, "pkg-${deb.nameWithoutExtension}")
            tmp.deleteRecursively()
            tmp.mkdirs()
            runChecked(listOf("ar", "x", deb.absolutePath), tmp)
            val controlTar = tmp.listFiles().first { it.name.startsWith("control.tar.") }
            val dataTar = tmp.listFiles().first { it.name.startsWith("data.tar.") }
            // debootstrap's first stage extracts only the packages needed to run dpkg; the rest stay cached
            // for its second stage. Extract every remaining data.tar here so the tree is the full base system
            // a completed bootstrap would leave, unpacked the same way.
            runChecked(listOf("tar", "-xf", dataTar.absolutePath, "-C", tree.absolutePath), null)
            val ctrlDir = File(tmp, "control").apply { mkdirs() }
            runChecked(listOf("tar", "-xf", controlTar.absolutePath, "-C", ctrlDir.absolutePath), null)

            val control = File(ctrlDir, "control").readText()
            val pkg =
                Regex("""(?m)^Package:\s*(\S+)""").find(control)?.groupValues?.get(1)
                    ?: error("no Package field in ${deb.name}")
            val lines = control.trimEnd('\n').lines()
            val pkgIndex = lines.indexOfFirst { it.startsWith("Package:") }
            val entry = lines.take(pkgIndex + 1) + "Status: install ok unpacked" + lines.drop(pkgIndex + 1)
            status.append(entry.joinToString("\n")).append("\n\n")

            ctrlDir
                .listFiles()
                .orEmpty()
                .filter { it.isFile && it.name != "control" }
                .forEach {
                    val script = it.copyTo(File(infoDir, "$pkg.${it.name}"), overwrite = true)
                    // copyTo drops the mode, and debconf needs `.config` to be executable.
                    script.setExecutable(it.canExecute(), false)
                }

            val files =
                runChecked(listOf("tar", "-tf", dataTar.absolutePath), null)
                    .lines()
                    .map { it.trim().removePrefix("./").trimEnd('/') }
                    .filter { it.isNotEmpty() && it != "." }
                    .map { "/$it" }
            File(infoDir, "$pkg.list").writeText(files.joinToString("\n") + "\n")

            tmp.deleteRecursively()
            deb.delete()
        }
        File(tree, "var/lib/dpkg/status").writeText(status.toString())
    }

    /**
     * The ca-certificates bundle is normally generated by the package's postinst (`update-ca-certificates`), which
     * cannot run on the build host. Concatenate the shipped Mozilla certs the same way so HTTPS works out of the box;
     * `dpkg --configure -a` on the device remains free to regenerate it.
     */
    private fun generateCaBundle(tree: File) {
        val certsDir = File(tree, "usr/share/ca-certificates")
        val conf = File(tree, "etc/ca-certificates.conf")
        val listed =
            if (conf.isFile) {
                conf.readLines().map { it.trim() }.filter { it.startsWith("mozilla/") }.map { File(certsDir, it) }
            } else {
                emptyList()
            }
        val certs = listed.ifEmpty {
            certsDir.walkTopDown().filter { it.isFile && it.extension == "crt" }.toList()
        }
        if (certs.none { it.isFile }) return
        val bundle = File(tree, "etc/ssl/certs/ca-certificates.crt")
        bundle.parentFile.mkdirs()
        bundle.bufferedWriter().use { out ->
            certs
                .filter { it.isFile }
                .sortedBy { it.name }
                .forEach { cert ->
                    cert.inputStream().use { input -> out.write(input.readBytes().toString(Charsets.UTF_8)) }
                }
        }
    }

    /**
     * Ships the optional `setup-vanilla` command inside the rootfs at /usr/local/bin: the base system stays vanilla,
     * and the user installs the common toolset on demand by running it in the shell.
     */
    private fun installSetupScript(tree: File) {
        val scriptFile = File(tree, "usr/local/bin/setup-vanilla")
        scriptFile.parentFile.mkdirs()
        val input = javaClass.getResourceAsStream("/setup-vanilla.sh") ?: error("setup-vanilla.sh resource missing")
        input.use { stream -> scriptFile.outputStream().use { output -> stream.copyTo(output) } }
        Files.setPosixFilePermissions(scriptFile.toPath(), PosixFilePermissions.fromString("rwxr-xr-x"))
    }

    private fun hasGpgv(): Boolean = probe("command -v gpgv >/dev/null")

    /**
     * debootstrap refuses to run as a non-root user. Returns true when the build should go through passwordless sudo
     * instead (the norm on GitHub Actions runners); fails with guidance when neither applies.
     */
    private fun needsSudo(): Boolean {
        val uid = runCatching { runChecked(listOf("id", "-u"), null).trim() }.getOrNull() ?: return false
        if (uid == "0") return false
        check(probe("command -v sudo >/dev/null && sudo -n true >/dev/null 2>&1")) {
            "debootstrap must run as root, but this build runs as uid $uid without passwordless sudo. " +
                "GitHub Actions runners have passwordless sudo; locally run the build as root or configure it."
        }
        return true
    }

    private fun probe(script: String): Boolean =
        try {
            ProcessBuilder("sh", "-c", script).start().waitFor() == 0
        } catch (e: Exception) {
            false
        }
}

/** Compares two file names by their numeric components (1.0.141 < 1.0.145, unlike a plain string sort). */
internal fun compareVersionNumbers(a: String, b: String): Int {
    val va = Regex("""\d+""").findAll(a).map { it.value.toInt() }.toList()
    val vb = Regex("""\d+""").findAll(b).map { it.value.toInt() }.toList()
    for (i in 0 until minOf(va.size, vb.size)) {
        if (va[i] != vb[i]) return va[i] - vb[i]
    }
    return va.size - vb.size
}

/**
 * Downloads the official debootstrap package (arch-independent shell tooling) from the mirror's pool and unpacks it,
 * returning the script and its DEBOOTSTRAP_DIR. Same pattern as the static apk-tools download this replaces: the build
 * host only needs sh, tar, ar and perl, all standard on the CI image.
 */
private fun installDebootstrap(mirror: String, workDir: File): Pair<File, File> {
    val pool = "$mirror/pool/main/d/debootstrap/"
    val index = URI(pool).toURL().readText()
    val debName =
        Regex("""debootstrap_[0-9][^"<]*_all\.deb""")
            .findAll(index)
            .map { it.value }
            .distinct()
            // Backports sort after their release numerically; never bootstrap with one.
            .filter { !it.contains("~bpo") }
            .maxWithOrNull(Comparator { a, b -> compareVersionNumbers(a, b) })
            ?: error("debootstrap package not found at $pool")
    val debFile = File(workDir, debName)
    URI("$pool$debName").toURL().openStream().use { input ->
        FileOutputStream(debFile).use { output -> input.copyTo(output) }
    }
    val dir = File(workDir, "debootstrap-pkg").apply { mkdirs() }
    runChecked(listOf("ar", "x", debFile.absolutePath), dir)
    val dataTar = dir.listFiles().first { it.name.startsWith("data.tar.") }
    runChecked(listOf("tar", "-xf", dataTar.absolutePath, "-C", dir.absolutePath), null)
    val script = File(dir, "usr/sbin/debootstrap")
    check(script.isFile) { "debootstrap script missing after extraction" }
    return script to File(dir, "usr/share/debootstrap")
}

/** Runs [command] and returns its combined output, failing the build with the tail of the log on error. */
private fun runChecked(command: List<String>, dir: File?): String {
    val process =
        ProcessBuilder(command)
            .apply {
                if (dir != null) directory(dir)
                redirectErrorStream(true)
            }
            .start()
    val output = process.inputStream.bufferedReader().use { it.readText() }
    val code = process.waitFor()
    check(code == 0) {
        "${command.first()} failed (exit $code): ${command.drop(1).joinToString(" ")}\n" + output.takeLast(4000)
    }
    return output
}

private fun grantBuildUser(path: Path) {
    runCatching {
        val permissions = Files.getPosixFilePermissions(path).toMutableSet()
        permissions += PosixFilePermission.OWNER_READ
        permissions += PosixFilePermission.OWNER_WRITE
        // Only directories: these modes ship in the manifest, so +x on files leaks onto the device.
        if (Files.isDirectory(path)) permissions += PosixFilePermission.OWNER_EXECUTE
        Files.setPosixFilePermissions(path, permissions)
    }
}

private fun posixMode(path: Path): Int {
    val permissions = runCatching { Files.getPosixFilePermissions(path) }.getOrNull() ?: return 0
    var mode = 0
    if (PosixFilePermission.OWNER_READ in permissions) mode = mode or 0b100000000
    if (PosixFilePermission.OWNER_WRITE in permissions) mode = mode or 0b010000000
    if (PosixFilePermission.OWNER_EXECUTE in permissions) mode = mode or 0b001000000
    if (PosixFilePermission.GROUP_READ in permissions) mode = mode or 0b000100000
    if (PosixFilePermission.GROUP_WRITE in permissions) mode = mode or 0b000010000
    if (PosixFilePermission.GROUP_EXECUTE in permissions) mode = mode or 0b000001000
    if (PosixFilePermission.OTHERS_READ in permissions) mode = mode or 0b000000100
    if (PosixFilePermission.OTHERS_WRITE in permissions) mode = mode or 0b000000010
    if (PosixFilePermission.OTHERS_EXECUTE in permissions) mode = mode or 0b000000001
    return mode
}

/** Paths update-alternatives / maintainer scripts may register as man page slave links. */
private val MAN_PAGE_REFERENCE = Regex("""/usr/share/man/[A-Za-z0-9._+/-]+""")

/** Maintainer scripts that can carry update-alternatives registrations (.list/.md5sums are not scanned). */
private val DPKG_SCRIPT_SUFFIXES = listOf(".config", ".preinst", ".postinst", ".prerm", ".postrm")
