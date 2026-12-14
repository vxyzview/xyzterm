package com.xyzterm.terminal

import com.xyzterm.file.child
import com.xyzterm.file.createFileIfNot
import com.xyzterm.file.localBinDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.utils.application
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

// ponytail: one-shot per process — scripts only change at app update (which
// restarts the process), so re-reading+comparing 5 assets on every session
// spawn is pure waste. Reset to false if manual file deletion ever matters.
// Mutex (not a plain var) because setupTerminalFiles runs on Dispatchers.IO for
// every session — including N parallel restores — and the old non-atomic guard
// let concurrent first-time spawns all pass and double-write the same files.
private val installMutex = Mutex()
private var terminalFilesInstalled = false

/** Called when the terminal is uninstalled in a live process so the next session reinstalls the scripts. */
suspend fun resetTerminalFiles() = installMutex.withLock { terminalFilesInstalled = false }

suspend fun setupTerminalFiles() {
    if (terminalFilesInstalled) return
    installMutex.withLock {
        if (terminalFilesInstalled) return
        if (sandboxDir().exists().not() || localBinDir().exists().not()) return

        val internalFiles = listOf("init", "sandbox", "utils", "setup-base", "starship.toml")
        internalFiles.forEach { setupAssetFile(it) }

        terminalFilesInstalled = true
    }
}

/**
 * Installs a bundled script into [localBinDir], rewriting it when the shipped copy changed (app update) so script fixes
 * reach existing installs instead of only fresh ones. Exec bit is set here — the one-time chmod in sandbox.sh predates
 * rewrites and would leave updated scripts non-executable.
 */
fun setupAssetFile(fileName: String) {
    val assetName = if (fileName.substringAfterLast('/').contains('.')) fileName else "$fileName.sh"
    val assetContent = application!!.assets.open("terminal/$assetName").bufferedReader().use { it.readText() }

    with(localBinDir().child(fileName)) {
        parentFile?.mkdir()
        if (!exists() || readText() != assetContent) {
            createFileIfNot()
            writeText(assetContent)
            if (assetName.endsWith(".sh")) {
                runCatching { setExecutable(true) }.onFailure { it.printStackTrace() }
            }
        }
    }
}
