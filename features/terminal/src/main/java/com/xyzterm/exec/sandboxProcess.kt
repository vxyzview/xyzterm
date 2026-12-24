package com.xyzterm.exec

import android.annotation.SuppressLint
import android.util.Log
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.file.localBinDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.RootfsInstaller
import com.xyzterm.utils.application
import java.io.File
import java.io.IOException
import java.io.OutputStreamWriter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

data class Binding(val outside: String, val inside: String? = null)

/**
 * Adds one tawcroot `-b SRC:DST` pair. tawcroot opens every bind source as a directory, so missing paths and
 * non-directories are skipped instead of making the engine exit at startup.
 */
private fun MutableList<String>.bind(outside: String, inside: String? = null) {
    if (!File(outside).isDirectory) return
    add("-b")
    add("$outside:${inside ?: outside}")
}

fun List<Binding>.attachTo(list: MutableList<String>, excludeMounts: List<String> = listOf<String>()) {
    forEach {
        if (!excludeMounts.contains(it.outside)) {
            list.bind(it.outside, it.inside)
        }
    }
}

/**
 * System binds are rebuilt only when the sandbox-mode setting flips: the paths are fixed at boot, and attachTo()
 * re-checks existence at spawn time anyway, so a path unmounted mid-process is still skipped correctly.
 */
@Volatile private var cachedSandboxFlag: Boolean? = null

@Volatile private var cachedSystemBindings: List<Binding> = emptyList()

private fun systemBindings(): List<Binding> {
    val flag = Settings.sandbox
    if (cachedSandboxFlag == flag) return cachedSystemBindings
    val built = buildSystemBindings()
    synchronized(sandboxProcessLock) {
        if (cachedSandboxFlag != flag) {
            // Bindings first, then the flag: a reader that sees the new flag is guaranteed to
            // see the matching bindings (two independent volatile writes have no such order).
            cachedSystemBindings = built
            cachedSandboxFlag = flag
        }
    }
    return cachedSystemBindings
}

private val sandboxProcessLock = Any()

private fun buildSystemBindings(): List<Binding> {
    fun MutableList<Binding>.bind(outside: String, inside: String? = null) {
        if (File(outside).isDirectory) {
            add(Binding(outside, inside))
        }
    }

    val list = mutableListOf<Binding>()

    with(list) {
        bind(sandboxHomeDir().absolutePath, "/home")
        // One storage entry in the guest: /sdcard. /storage
        // exposed every volume and a second route to the same files.
        bind("/sdcard")
        // Sandbox mode deliberately does not expose raw /data: the guest reaches
        // its own files through the app-private dir binding below, while other
        // apps' private dirs (and /data/adb on rooted devices) stay invisible.
        // Failsafe (non-sandbox) mode keeps the legacy full-/data binding.
        if (!Settings.sandbox) {
            bind("/data")
        }
        bind(application!!.filesDir.parentFile!!.absolutePath)
        bind("/dev")
        bind("/proc")
        bind("/system")
        bind("/sys")
        bind("/system_ext")
        bind("/product")
        bind("/odm")
        bind("/apex")
        bind("/vendor")
        // File binds (the individual /linkerconfig/*.txt files, /property_contexts)
        // are not supported by tawcroot: every bind source must be a directory.
        // Binding the whole /linkerconfig directory keeps the files reachable.
        bind("/linkerconfig")
    }
    return list.toList()
}

/**
 * Guest directory targets of [getDefaultBindings]. tawcroot's bind destinations do not need to exist in the rootfs, but
 * creating them keeps the guest tree browsable on the host and matches what the guest expects to find.
 */
internal fun guestDirectoryMounts(): List<String> =
    listOf(
        "/sdcard",
        "/dev",
        "/proc",
        "/sys",
        "/system",
        "/system_ext",
        "/vendor",
        "/product",
        "/odm",
        "/apex",
        "/data",
        "/linkerconfig",
    )

fun getDefaultBindings(): List<Binding> {
    val list = systemBindings().toMutableList()

    // User-defined binds come last: built-in mounts keep priority, and any entry
    // shadowing an existing guest target (or duplicating another user entry) is
    // skipped rather than stacked.
    val bound = list.map { it.inside ?: it.outside }.toMutableSet()
    UserBindings.decode(Settings.custom_bindings).forEach { binding ->
        if (bound.add(binding.inside ?: binding.outside)) {
            list.add(binding)
        }
    }

    return list
}

/**
 * Maps a guest working directory to its host directory: a bind destination resolves to the bind's source, anything else
 * to the rootfs tree. Falls back to the rootfs root when the path does not exist or would escape the tree.
 */
internal fun guestDirectoryOnHost(
    root: File,
    guestPath: String?,
    bindings: List<Binding>,
): File {
    if (guestPath == null || !guestPath.startsWith("/")) return root
    val guest = guestPath.trimEnd('/').ifEmpty { "/" }
    val mount =
        bindings
            .map { binding ->
                (binding.inside ?: binding.outside).trimEnd('/').ifEmpty { "/" } to binding.outside
            }
            .filter { (target, _) -> target == "/" || guest == target || guest.startsWith("$target/") }
            .maxByOrNull { (target, _) -> target.length }
    val base: File
    val candidate: File
    if (mount != null) {
        val (target, source) = mount
        val suffix =
            if (target == "/") {
                guest.trimStart('/')
            } else {
                guest.removePrefix(target).trimStart('/')
            }
        base = File(source)
        candidate = if (suffix.isEmpty()) base else File(base, suffix)
    } else {
        base = root
        candidate = File(root, guest.trimStart('/'))
    }
    val baseCanonical = runCatching { base.canonicalFile }.getOrNull() ?: return root
    val candidateCanonical = runCatching { candidate.canonicalFile }.getOrNull() ?: return root
    if (!candidateCanonical.isDirectory) return root
    if (candidateCanonical != baseCanonical && !candidateCanonical.path.startsWith("${baseCanonical.path}/")) {
        return root
    }
    return candidateCanonical
}

suspend fun sandboxProcess(
    excludeMounts: List<String> = listOf(),
    root: File = sandboxDir(),
    workingDir: String? = null,
    command: List<String>,
): Process =
    withContext(Dispatchers.IO) {
        if (!root.exists()) throw NoSuchFileException(root)

        // Heal the guest config (tmp mode, stale DNS) before every spawn, not only on install.
        RootfsInstaller.ensureContainerConfig(root)

        val bindings = getDefaultBindings().filter { !excludeMounts.contains(it.outside) }

        // tawcroot argv: [-s] -r ROOTFS [-b SRC:DST[:ro]]... -- CMD [ARGS...]
        // -s makes tawcroot a session leader; fake root, hardlink emulation,
        // /dev/shm and SysV IPC are built in.
        val args =
            mutableListOf<String>().apply {
                add("${application!!.applicationInfo.nativeLibraryDir}/libtawcroot.so")
                add("-s")
                add("-r")
                add(root.absolutePath)
                bindings.attachTo(this)
                add("--")
                if (command.isEmpty()) {
                    add("/bin/sh")
                } else {
                    // tawcroot execs CMD directly without a PATH lookup. The guest
                    // shell resolves a bare name against the guest PATH and `exec`
                    // replaces itself, so argv and the exit status are the command's own.
                    add("/bin/sh")
                    add("-c")
                    add("exec \"\$@\"")
                    add("sh")
                    addAll(command)
                }
            }

        if (FeatureRegistry.isEnabled("debug_mode")) {
            Log.i("SANDBOX", args.toList().toString())
        }

        val processBuilder = ProcessBuilder(args)
        // tawcroot has no -w flag: the host cwd inside the rootfs/bind is what
        // the guest sees as its initial working directory.
        processBuilder.directory(guestDirectoryOnHost(root, workingDir, bindings))

        processBuilder.environment().let { env ->
            env.putAll(SandboxEnv.build(application!!))

            env["WKDIR"] = workingDir.orEmpty()

            env["PATH"] =
                "/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:${localBinDir()}:${System.getenv("PATH")}"
        }

        processBuilder.start()
    }

@SuppressLint("SdCardPath")
suspend fun sandboxProcess(
    excludeMounts: List<String> = listOf(),
    root: File = sandboxDir(),
    workingDir: String? = null,
    vararg command: String,
): Process {
    return sandboxProcess(excludeMounts, root, workingDir, command.toMutableList())
}

/** Extension to read all stdout as a single string */
suspend fun Process.readStdout(): String =
    withContext(Dispatchers.IO) {
        try {
            // readText blocks to EOF — an available() pre-check here would
            // return "" whenever the process hasn't flushed yet.
            inputStream.bufferedReader().use { it.readText() }
        } catch (e: IOException) {
            e.printStackTrace()
            if (e.message?.contains("Stream closed") == true) "" else throw e
        }
    }

/** Extension to write to process stdin */
suspend fun Process.writeInput(input: String, flush: Boolean = true) =
    withContext(Dispatchers.IO) {
        // Don't close the process's stdin: a second write would then fail
        // and the shell would see EOF.
        val writer = OutputStreamWriter(outputStream)
        writer.write(input)
        if (flush) writer.flush()
    }

/** Extension to wait for process to finish and return exit code */
suspend fun Process.awaitExit(): Int = withContext(Dispatchers.IO) { waitFor() }

/** Extension to destroy process safely */
fun Process.terminate() {
    if (isAlive) destroy()
}

/** Extension to check if process is alive */
fun Process.isRunning(): Boolean = isAlive
