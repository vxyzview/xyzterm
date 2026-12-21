package com.xyzterm.exec

import android.annotation.SuppressLint
import android.util.Log
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.file.child
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.localBinDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.RootfsInstaller
import com.xyzterm.utils.application
import com.xyzterm.utils.getTempDir
import java.io.File
import java.io.IOException
import java.io.OutputStreamWriter
import kotlin.random.Random
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** App-lifetime scope that reaps per-spawn proot tmp dirs; replaces GlobalScope. */
private val reaperScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

data class Binding(val outside: String, val inside: String? = null)

private fun MutableList<String>.bind(outside: String, inside: String? = null) {
    if (File(outside).exists()) {
        add("-b")
        add("$outside${if (inside != null){":$inside"}else{""}}")
    }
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
        if (File(outside).exists()) {
            add(Binding(outside, inside))
        }
    }

    val list = mutableListOf<Binding>()

    with(list) {
        bind(sandboxHomeDir().absolutePath, "/home")
        // One storage entry in the guest, as the old proot: /sdcard. /storage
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
        bind("/dev/urandom", "/dev/random")
        bind("/system_ext")
        bind("/product")
        bind("/odm")
        bind("/apex")
        bind("/vendor")
        bind("/linkerconfig/ld.config.txt")
        bind("/linkerconfig/com.android.art/ld.config.txt")
        bind("/plat_property_contexts", "/property_contexts")
        bind("${getTempDir().absolutePath}", "/dev/shm")
    }
    return list.toList()
}

/**
 * Guest directory targets of [getDefaultBindings]: the Rust proot has no glue to create a missing bind target, so they
 * must exist in the rootfs before a spawn. File bindings are left out on purpose - their parents come with these
 * directories. /data is always healed: in sandbox mode it is never bound, so the directory stays empty and exposes
 * nothing.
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

        val randomInt = Random.nextInt()
        val tmpDir = getTempDir().child("$randomInt-sandbox")
        // ponytail: exists()+mkdirs() is a TOCTOU; mkdirs() on its own returns
        // true if the dir already existed or was created, false only on real failure.
        if (!tmpDir.mkdirs()) {
            throw IOException("failed to create proot tmp dir: ${tmpDir.absolutePath}")
        }

        val linker = if (File("/system/bin/linker64").exists()) "/system/bin/linker64" else "/system/bin/linker"

        val args =
            mutableListOf<String>().apply {
                add("${application!!.applicationInfo.nativeLibraryDir}/libproot.so")
                add("--kill-on-exit")

                if (workingDir != null) {
                    add("-w")
                    add(workingDir)
                }

                getDefaultBindings().attachTo(this, excludeMounts)

                bind(tmpDir.absolutePath)

                add("-0")
                add("--link2symlink")
                add("--sysvipc")
                add("-L")

                add("-r")
                add(root.absolutePath)
                addAll(command)
            }

        if (FeatureRegistry.isEnabled("debug_mode")) {
            Log.i("SANDBOX", args.toList().toString())
        }

        val processBuilder = ProcessBuilder(linker, *args.toTypedArray())

        processBuilder.environment().let { env ->
            env.putAll(SandboxEnv.build(application!!, tmpDir.absolutePath))

            env["WKDIR"] = workingDir.orEmpty()

            env["PATH"] =
                "/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:${localBinDir()}:${System.getenv("PATH")}"
        }

        val process =
            try {
                processBuilder.start()
            } catch (e: Exception) {
                // No process will reap the tmp dir: remove it here.
                tmpDir.deleteSafely()
                throw e
            }

        // The per-invocation PROOT_TMP_DIR binding is never reused; reap it once
        // the process is gone instead of leaking one temp dir per spawn.
        reaperScope.launch {
            try {
                process.waitFor()
            } catch (e: Exception) {}
            tmpDir.deleteSafely()
        }

        return@withContext process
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
