package com.xyzterm.settings.terminal

import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.ui.res.stringResource
import com.xyzterm.exec.ShellUtils
import com.xyzterm.exec.isTerminalInstalled
import com.xyzterm.file.child
import com.xyzterm.file.sandboxDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.resources.strings
import com.xyzterm.terminal.systemDns
import com.xyzterm.utils.application
import java.io.File

/** Upper bound for every spawned probe; a hung proot must not wedge the screen. */
const val CHECK_TIMEOUT_SECONDS = 15L

/** These checks are intended for troubleshooting terminal issues */
@Composable
fun terminalChecks(): SnapshotStateList<Check> {
    val checkProot = stringResource(strings.check_proot)
    val checkSystemShell = stringResource(strings.check_system_shell)
    val checkStoragePermissions = stringResource(strings.check_storage_permissions)
    val checkLinux = stringResource(strings.check_linux)
    val checkNetworkAccess = stringResource(strings.check_network_access)
    val checkAbnormalities = stringResource(strings.check_abnormalities)

    return remember {
        mutableStateListOf(
            Check(
                label = checkProot,
                run = { printLog ->
                    val libproot = File(application!!.applicationInfo.nativeLibraryDir, "libproot.so")
                    val prootloader = File(application!!.applicationInfo.nativeLibraryDir, "libloader.so")
                    val prootloader32 = File(application!!.applicationInfo.nativeLibraryDir, "libloader32.so")

                    printLog("PRoot exists: ${libproot.exists()}")
                    printLog("PRoot readable: ${libproot.canRead()}")
                    printLog("PRoot Loader exists: ${prootloader.exists()}")
                    printLog("32bit PRoot Loader exists: ${prootloader32.exists()}")
                    // An APK/rootfs ABI mismatch makes every exec fail silently, so
                    // report what each shipped binary actually is.
                    printLog("Supported ABIs: ${Build.SUPPORTED_ABIS.joinToString()}")
                    printLog("PRoot ELF: ${elfDescription(libproot)}")
                    printLog("Loader ELF: ${elfDescription(prootloader)}")
                    printLog("32bit Loader ELF: ${elfDescription(prootloader32)}")

                    // Use the same linker-based launch path as real sessions.
                    val result =
                        try {
                            ShellUtils.runSandbox("true", timeoutSeconds = CHECK_TIMEOUT_SECONDS)
                        } catch (e: Exception) {
                            printLog("Error while running PRoot: ${e.message}")
                            null
                        }
                    if (result != null) {
                        printLog("Exit code: ${result.exitCode}")
                        if (result.error.isNotBlank()) printLog("stderr: ${result.error}")
                    }
                    // Seccomp mode 2 = filters active (proot's fast path); mode 0 = full ptrace fallback, which
                    // makes typing and output noticeably laggier on that device. Diagnostic only, never gating.
                    runCatching {
                        ShellUtils.runSandbox(
                            "sh",
                            "-c",
                            "grep ^Seccomp: /proc/self/status",
                            timeoutSeconds = CHECK_TIMEOUT_SECONDS,
                        )
                    }
                        .getOrNull()
                        ?.let {
                            val seccomp = it.output.lineSequence().firstOrNull { line -> line.isNotBlank() }
                            printLog("Guest seccomp: ${seccomp ?: "unknown"}")
                            // An empty answer means sh/grep never ran; the proot error is on stderr.
                            if (it.output.isBlank() && it.error.isNotBlank()) printLog("stderr: ${it.error}")
                        }
                    libproot.exists() && result?.exitCode == 0 && result.timedOut.not()
                },
            ),
            Check(
                label = checkSystemShell,
                run = { printLog ->
                    val shell = File("/system/bin/sh")
                    printLog("$shell exists: ${shell.exists()}")

                    val shell1 = File("/bin/sh")
                    printLog("$shell1 exists: ${shell1.exists()}")

                    printLog("$shell readable: ${shell.canRead()}")
                    printLog("$shell1 readable: ${shell1.canRead()}")

                    printLog("$shell executable: ${shell.canExecute()}")
                    printLog("$shell1 executable: ${shell1.canExecute()}")

                    var exitcode: Int = 999
                    try {
                        exitcode = Runtime.getRuntime().exec(arrayOf("/system/bin/sh", "-c", "true")).waitFor()
                        printLog("Exit code: $exitcode")
                    } catch (e: Exception) {
                        printLog("Error while running shell: ${e.message}")
                    }

                    // /bin/sh does not exist on most modern Android; only
                    // /system/bin/sh is required for the shell to work.
                    exitcode == 0 && shell.exists() && shell.canRead() && shell.canExecute()
                },
            ),
            Check(
                label = checkStoragePermissions,
                run = { printLog ->
                    val filesDir = application!!.filesDir
                    val totalSpace = filesDir.totalSpace / (1024 * 1024)
                    val freeSpace = filesDir.freeSpace / (1024 * 1024)
                    printLog("Internal Storage - Total: $totalSpace MB, Free: $freeSpace MB")

                    printLog("Files Dir: ${filesDir.absolutePath}")
                    printLog("Files Dir Writable: ${filesDir.canWrite()}")

                    val sandboxHome = sandboxHomeDir()
                    printLog("Sandbox Home: ${sandboxHome.absolutePath}")
                    printLog("Sandbox Home Writable: ${sandboxHome.canWrite()}")

                    if (freeSpace < 500) {
                        printLog("Warning: Low storage space (< 500 MB). Debian might fail to install or update.")
                    }

                    freeSpace > 100 && filesDir.canWrite() && sandboxHome.canWrite()
                },
            ),
            Check(
                label = checkLinux,
                run = { printLog ->
                    if (!isTerminalInstalled()) {
                        printLog("Debian not installed, skipping")
                        return@Check true
                    }

                    val rootfs = sandboxDir()
                    printLog("RootFS path: ${rootfs.absolutePath}")

                    val bash = rootfs.child("bin/bash")
                    printLog("Bash exists: ${bash.exists()}")
                    if (bash.exists()) {
                        printLog("Bash executable: ${bash.canExecute()}")
                        printLog("Bash ELF: ${elfDescription(bash)}")
                    }

                    val dpkg = rootfs.child("usr/bin/dpkg")
                    printLog("dpkg exists: ${dpkg.exists()}")

                    val osRelease = rootfs.child("etc/os-release")
                    if (osRelease.exists()) {
                        printLog("OS Release info:")
                        osRelease.readLines().take(5).forEach { printLog("  $it") }
                    }

                    printLog("Testing Debian execution...")
                    var working = false
                    try {
                        // Route through ShellUtils.runSandbox so stdout/stderr drain
                        // concurrently (the 64KB pipe wedge the ponytail note had to
                        // hand-fix), with the wait bounded by CHECK_TIMEOUT_SECONDS.
                        val result = ShellUtils.runSandbox("true", timeoutSeconds = CHECK_TIMEOUT_SECONDS)
                        printLog("Exit code: ${result.exitCode}")
                        if (result.error.isNotEmpty()) printLog("Stderr: ${result.error}")

                        working = result.exitCode == 0 && !result.timedOut
                    } catch (e: Exception) {
                        printLog("Execution failed: ${e.message}")
                    }

                    if (!working) {
                        // The guest is what the runtime sees, not what the host tree
                        // has: report PATH, apt, passwd and the first-time setup state.
                        runCatching {
                            ShellUtils.runSandbox(
                                "bash",
                                "-c",
                                "echo PATH=\$PATH; ls -l /usr/bin/apt /etc/passwd 2>&1; " +
                                    "head -3 /etc/passwd 2>&1; " +
                                    "test -f /var/lib/dpkg/.xyz-configured && echo setup-base done || echo setup-base NOT done",
                                timeoutSeconds = CHECK_TIMEOUT_SECONDS,
                            )
                        }
                            .getOrNull()
                            ?.let { probe ->
                                probe.output.lines().filter { it.isNotBlank() }.forEach { printLog(it) }
                                if (probe.error.isNotBlank()) printLog("stderr: ${probe.error}")
                            }
                    }

                    working
                },
            ),
            Check(
                label = checkNetworkAccess,
                run = { printLog ->
                    if (!isTerminalInstalled()) {
                        printLog("Debian not installed, skipping network check.")
                        return@Check true
                    }

                    printLog("Checking DNS resolution (google.com)...")
                    printLog("System DNS: ${systemDns().joinToString().ifEmpty { "(none)" }}")
                    try {
                        val dns =
                            ShellUtils.runSandbox(
                                "getent",
                                "hosts",
                                "google.com",
                                timeoutSeconds = CHECK_TIMEOUT_SECONDS,
                            )
                        if (dns.exitCode == 0 && !dns.timedOut) {
                            printLog("DNS resolution works.")
                        } else {
                            printLog("DNS resolution FAILED.")
                            if (dns.timedOut) printLog("Timed out after ${CHECK_TIMEOUT_SECONDS}s")
                            if (dns.error.isNotEmpty()) printLog("Stderr: ${dns.error}")
                            val resolvConf = sandboxDir().child("etc/resolv.conf")
                            if (resolvConf.exists()) {
                                printLog("/etc/resolv.conf exists, content:")
                                resolvConf.readLines().forEach { printLog("  $it") }
                            } else {
                                printLog("/etc/resolv.conf is MISSING!")
                            }
                            printLog("Abnormality: Debian will not have internet access without DNS.")
                        }
                        dns.exitCode == 0 && !dns.timedOut
                    } catch (e: Exception) {
                        printLog("Network check failed: ${e.message}")
                        false
                    }
                },
            ),
            Check(
                label = checkAbnormalities,
                run = { printLog ->
                    if (!isTerminalInstalled()) {
                        printLog("Debian not installed, skipping")
                        return@Check true
                    }
                    var abnormalities = 0

                    try {
                        val touch =
                            ShellUtils.runSandbox(
                                "touch",
                                "/tmp/.test_xed",
                                timeoutSeconds = CHECK_TIMEOUT_SECONDS,
                            )
                        if (touch.exitCode == 0 && !touch.timedOut) {
                            ShellUtils.runSandbox(
                                "rm",
                                "/tmp/.test_xed",
                                timeoutSeconds = CHECK_TIMEOUT_SECONDS,
                            )
                        } else {
                            // touch may itself have failed to run; the message must not claim a
                            // permission problem when the probe never executed.
                            printLog("Abnormality: /tmp is not writable inside sandbox.")
                            printLog("touch exit code: ${touch.exitCode}")
                            if (touch.error.isNotBlank()) printLog("stderr: ${touch.error}")
                            abnormalities++
                        }
                    } catch (e: Exception) {
                        printLog("Error checking /tmp: ${e.message}")
                    }

                    if (abnormalities == 0) {
                        printLog("No major abnormalities detected.")
                    } else {
                        printLog("Found $abnormalities abnormality/ies.")
                    }

                    abnormalities == 0
                },
            ),
        )
    }
}

/** "ELF64 AArch64"-style summary of a file's ELF header, for APK/rootfs ABI mismatch hunts. */
private fun elfDescription(file: File): String {
    if (!file.exists()) return "missing"
    return try {
        val header = ByteArray(20)
        file.inputStream().use { stream ->
            var read = 0
            while (read < header.size) {
                val count = stream.read(header, read, header.size - read)
                if (count <= 0) return "unreadable"
                read += count
            }
        }
        val bits =
            when (header[4].toInt()) {
                1 -> "ELF32"
                2 -> "ELF64"
                else -> "ELF?"
            }
        val machine = (header[18].toInt() and 0xFF) or ((header[19].toInt() and 0xFF) shl 8)
        val arch =
            when (machine) {
                0x28 -> "ARM"
                0xB7 -> "AArch64"
                0x03 -> "x86"
                0x3E -> "x86_64"
                else -> "machine=0x${machine.toString(16)}"
            }
        "$bits $arch"
    } catch (e: Exception) {
        "unreadable"
    }
}
