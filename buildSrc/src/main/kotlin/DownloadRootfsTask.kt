import java.io.File
import java.io.FileOutputStream
import java.net.URI
import java.nio.file.Files
import java.nio.file.attribute.BasicFileAttributes
import java.nio.file.SimpleFileVisitor
import java.nio.file.FileVisitResult
import java.nio.file.Path
import java.nio.file.attribute.PosixFilePermission
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction

/** Package data that a terminal shell never reads; see the rootfs lean-up in the task below. */
private val TRIMMABLE =
    listOf(
        "usr/share/man",
        "usr/share/doc",
        "usr/share/info",
    )

/**
 * Downloads the Alpine Linux mini root filesystem, installs the shell packages into it with apk, and ships the
 * extracted tree as a zip + manifest so the app never runs tar or proot on first launch.
 *
 * Packages are installed with `--no-scripts`: the post-install scripts are target-arch binaries that cannot run on
 * the build host. Keep that in mind when adding packages whose trigger matters (ca-certificates-bundle ships the
 * ready-made cert bundle for exactly this reason).
 */
abstract class DownloadRootfsTask : DefaultTask() {
    @get:Input abstract val alpineVersion: Property<String>

    @get:Input abstract val alpineRelease: Property<String>

    @get:Input abstract val packages: ListProperty<String>

    @get:Internal abstract val stagingDir: DirectoryProperty

    @get:OutputDirectory abstract val armAssetsDir: DirectoryProperty

    @get:OutputDirectory abstract val arm64AssetsDir: DirectoryProperty

    @TaskAction
    fun download() {
        val dirs = mapOf("arm" to armAssetsDir.get().asFile, "arm64" to arm64AssetsDir.get().asFile)
        val version = alpineVersion.get()
        val release = alpineRelease.get()
        val base = "https://dl-cdn.alpinelinux.org/alpine/$version"
        val workDir = stagingDir.get().asFile
        workDir.deleteRecursively()
        workDir.mkdirs()
        val apk = installApkTools(base, alpineArchFor(System.getProperty("os.arch")), workDir)

        // Both ABIs are independent downloads + installs and this task dominates
        // build time, so run them in parallel and propagate the first failure.
        val failure = AtomicReference<Throwable?>(null)
        val threads =
            mapOf("arm" to "armv7", "arm64" to "aarch64")
                .map { (abi, alpineArch) ->
                    Thread {
                            try {
                                buildAbi(abi, alpineArch, apk, base, release, workDir, dirs.getValue(abi))
                            } catch (t: Throwable) {
                                failure.compareAndSet(null, t)
                            }
                        }
                        .apply { start() }
                }
        threads.forEach { it.join() }
        failure.get()?.let { throw it }
    }

    private fun buildAbi(
        abi: String,
        alpineArch: String,
        apk: File,
        base: String,
        release: String,
        workDir: File,
        assets: File,
    ) {
        val staging = File(workDir, abi)
        staging.mkdirs()
        val remote = "alpine-minirootfs-$release-$alpineArch.tar.gz"
        val minirootfs = File(staging, remote)
        URI("$base/releases/$alpineArch/$remote").toURL().openStream().use { input ->
            FileOutputStream(minirootfs).use { output -> input.copyTo(output) }
        }
        val expected =
            URI("$base/releases/$alpineArch/$remote.sha256")
                .toURL()
                .readText()
                .trim()
                .split(Regex("\\s+"))
                .first()
        check(sha256(minirootfs) == expected) { "SHA-256 mismatch for $remote" }

        val tree = File(staging, "tree")
        tree.mkdirs()
        val extract =
            ProcessBuilder("tar", "-xzf", minirootfs.absolutePath, "-C", tree.absolutePath)
                .redirectErrorStream(true)
                .start()
        check(extract.waitFor() == 0) { "Failed to extract $remote" }

        val install =
            ProcessBuilder(
                apk.absolutePath,
                "--root",
                tree.absolutePath,
                "--arch",
                alpineArch,
                "--keys-dir",
                File(tree, "etc/apk/keys").absolutePath,
                "--repository",
                "$base/main",
                "--repository",
                "$base/community",
                "--no-scripts",
                "--no-cache",
                "add",
            )
                .apply { command().addAll(packages.get()) }
                .redirectErrorStream(true)
                .start()
        val installLog = install.inputStream.bufferedReader().use { it.readText() }
        check(install.waitFor() == 0) { "apk add failed for $abi:\n$installLog" }

        // ~half of a full image is data the shell never needs. Drop it before
        // packaging so the APK and every update download stay smaller.
        TRIMMABLE.forEach { File(tree, it).deleteRecursively() }
        // Some Alpine helpers ship with restrictive modes; give the build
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
                paths.iterator().let { it ->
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
                            "l" -> manifest.append("L\t").append(rel).append('\t').append(mode).append('\t')
                                .append(target)
                            else -> manifest.append("F\t").append(rel).append('\t').append(mode).append('\t')
                                .append(size)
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
}

/** Maps the JVM host architecture to the Alpine repository name used for apk-tools-static. */
internal fun alpineArchFor(jvmArch: String): String =
    when (jvmArch.lowercase()) {
        "amd64",
        "x86_64" -> "x86_64"
        "aarch64",
        "arm64" -> "aarch64"
        "x86" -> "x86"
        else -> error("unsupported build host architecture: $jvmArch")
    }

/** Compares two apk file names by their numeric components (3.0.9 < 3.0.11, unlike a plain string sort). */
internal fun compareApkVersions(a: String, b: String): Int {
    val va = Regex("""\d+""").findAll(a).map { it.value.toInt() }.toList()
    val vb = Regex("""\d+""").findAll(b).map { it.value.toInt() }.toList()
    for (i in 0 until minOf(va.size, vb.size)) {
        if (va[i] != vb[i]) return va[i] - vb[i]
    }
    return va.size - vb.size
}

/** Downloads and unpacks the static apk build for [hostArch], returning the apk.static binary. */
private fun installApkTools(
    base: String,
    hostArch: String,
    workDir: File,
): File {
    val index = URI("$base/main/$hostArch/").toURL().readText()
    val apkPackage =
        Regex("""apk-tools-static-[0-9][^"<]*\.apk""")
            .findAll(index)
            .map { it.value }
            .maxWithOrNull(Comparator { a, b -> compareApkVersions(a, b) })
            ?: error("apk-tools-static not found for $hostArch")
    val apkFile = File(workDir, apkPackage)
    URI("$base/main/$hostArch/$apkPackage").toURL().openStream().use { input ->
        FileOutputStream(apkFile).use { output -> input.copyTo(output) }
    }
    val extract =
        ProcessBuilder("tar", "-xzf", apkFile.absolutePath, "-C", workDir.absolutePath)
            .redirectErrorStream(true)
            .start()
    check(extract.waitFor() == 0) { "Failed to extract $apkPackage" }
    return File(workDir, "sbin/apk.static").also { check(it.isFile) { "apk.static missing after extraction" } }
}

private fun grantBuildUser(path: Path) {
    runCatching {
        val permissions = Files.getPosixFilePermissions(path).toMutableSet()
        permissions += PosixFilePermission.OWNER_READ
        permissions += PosixFilePermission.OWNER_WRITE
        permissions += PosixFilePermission.OWNER_EXECUTE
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

private fun sha256(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    file.inputStream().use { input ->
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val read = input.read(buffer)
            if (read < 0) break
            digest.update(buffer, 0, read)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}
