package com.xyzterm.terminal

import android.app.Activity
import android.content.Context
import com.termux.terminal.TerminalEmulator
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import com.xyzterm.exec.SandboxEnv
import com.xyzterm.exec.TerminalCommand
import com.xyzterm.exec.pendingCommand
import com.xyzterm.file.child
import com.xyzterm.file.localBinDir
import com.xyzterm.file.localDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.settings.Settings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

object MkSession {

    /** POSIX single-quoted words, joined for one `sh -c` string. */
    internal fun sandboxCommandLine(vararg parts: String): String =
        parts.joinToString(" ") { part -> "'" + part.replace("'", "'\\''") + "'" }

    /**
     * The `sh -c` string that runs [exe] with [args] through [sandbox]: two shells parse it (`sh` runs sandbox.sh,
     * which hands `"$*"` to the guest shell), so the guest command line is quoted for the guest shell and the result
     * quoted again for `sh` - it then arrives as one argument with its quoting intact.
     */
    internal fun launcherCommandLine(sandbox: String, exe: String, args: Array<String>): String =
        sandboxCommandLine(sandbox, sandboxCommandLine(exe, *args))

    /** The executable and argv used to start a session: interactive, direct, or sandboxed. */
    internal data class ShellLaunch(val shell: String, val args: Array<String>)

    internal fun shellLaunchFor(command: TerminalCommand?, sandboxSH: String, sandbox: Boolean): ShellLaunch =
        when {
            command == null -> {
                // An empty argument list means an interactive shell (failsafe mode): "sh -c"
                // without a command string exits immediately.
                ShellLaunch("/system/bin/sh", if (sandbox) arrayOf("-c", sandboxSH) else arrayOf())
            }
            // A direct command is an executable, not a shell: pass its arguments unchanged.
            !command.sandbox -> ShellLaunch(command.exe, command.args)
            else ->
                // Two shells parse this: see launcherCommandLine().
                ShellLaunch(
                    "/system/bin/sh",
                    arrayOf("-c", launcherCommandLine(sandboxSH, command.exe, command.args)),
                )
        }

    /** Everything the [TerminalSession] constructor needs, assembled off the main thread. */
    private class Prepared(
        val workingDir: String,
        val processCwd: String,
        val shell: String,
        val args: Array<String>,
        val env: List<String>,
    )

    suspend fun createSession(
        context: Context,
        sessionClient: TerminalSessionClient,
        sessionId: String,
        cwd: String? = null,
        consumePendingCommand: Boolean = true,
    ): Pair<TerminalSession, SessionPwd> {
        val prepared =
            withContext(Dispatchers.IO) { prepareEnvironment(context, sessionId, cwd, consumePendingCommand) }

        return withContext(Dispatchers.Main.immediate) {
            val session =
                TerminalSession(
                    prepared.shell,
                    prepared.processCwd,
                    prepared.args,
                    prepared.env.toTypedArray(),
                    Settings.terminal_scrollback_buffer.coerceIn(
                        TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MIN,
                        TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MAX,
                    ),
                    sessionClient,
                )
            session to prepared.workingDir
        }
    }

    /** All disk I/O and environment assembly; must not run on the main thread. */
    private suspend fun prepareEnvironment(
        context: Context,
        sessionId: String,
        cwd: String?,
        consumePendingCommand: Boolean,
    ): Prepared {
        // Snapshot the one-shot launcher command, but only for the session it names: a
        // cold-start restore spawns saved shells with consumePendingCommand=false, and a
        // "+" session must not steal an SSH command waiting for its own session.
        val command = if (consumePendingCommand && pendingCommand?.id == sessionId) pendingCommand else null
        val workingDir = cwd ?: getPwd(context, command?.workingDir)

        val envMap = SandboxEnv.build(context)
        envMap["WKDIR"] = workingDir
        envMap["PATH"] = "${System.getenv("PATH")}:${localBinDir(context).absolutePath}"

        val env = envMap.map { "${it.key}=${it.value}" }.toMutableList()

        command?.env?.let { env.addAll(it) }

        // Same invariant as one-shot sandbox commands, before the session's tawcroot starts.
        RootfsInstaller.ensureContainerConfig(sandboxDir())
        setupTerminalFiles()

        val sandboxSH = localBinDir(context).child("sandbox")
        val launch = shellLaunchFor(command, sandboxSH.absolutePath, Settings.sandbox)

        if (consumePendingCommand && pendingCommand === command) pendingCommand = null

        return Prepared(
            workingDir = workingDir,
            processCwd = localDir(context).absolutePath,
            shell = launch.shell,
            args = launch.args,
            env = env,
        )
    }
}

fun getPwd(
    context: Context,
    pendingWorkingDir: String? = null,
): String {
    if (pendingWorkingDir != null) {
        return pendingWorkingDir
    }

    // A wrong-typed extra reads as null (Bundle.getString warns instead of throwing),
    // so only a real string is used.
    val intentCwd = if (context is Activity) context.intent.getStringExtra("cwd") else null
    if (intentCwd != null) {
        return intentCwd
    }

    return if (Settings.sandbox) {
        "/home"
    } else {
        sandboxHomeDir(context).absolutePath
    }
}
