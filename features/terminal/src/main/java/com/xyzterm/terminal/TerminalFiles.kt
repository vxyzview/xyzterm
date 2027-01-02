package com.xyzterm.terminal

import android.system.Os
import com.xyzterm.file.child
import com.xyzterm.file.createFileIfNot
import com.xyzterm.file.localBinDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.utils.application
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

// ponytail: per process - scripts only change at app update (which restarts
// the process), so the flag skips re-reading+comparing 5 assets on every
// session spawn; the existence check below catches outside deletions cheaply.
// Mutex (not a plain var) because setupTerminalFiles runs on Dispatchers.IO for
// every session - including N parallel restores - and the old non-atomic guard
// let concurrent first-time spawns all pass and double-write the same files.
private val installMutex = Mutex()
private var terminalFilesInstalled = false

private val internalFiles = listOf("init", "sandbox", "utils", "setup-base")

/** Called when the terminal is uninstalled in a live process so the next session reinstalls the scripts. */
suspend fun resetTerminalFiles() = installMutex.withLock { terminalFilesInstalled = false }

private fun scriptsReady(): Boolean = internalFiles.all { name ->
    val file = localBinDir().child(name)
    file.exists() && file.canExecute()
}

suspend fun setupTerminalFiles() {
    // The flag alone is not enough: maintenance code can delete local/bin behind
    // this module's back (it did on app updates), and a stale "installed" leaves
    // bash with a missing --rcfile init. Existence checks are far cheaper than
    // re-reading every asset. Execute permission is checked too: a stale install
    // can leave the scripts non-executable and the shell then fails with
    // "sandbox: Permission denied".
    if (terminalFilesInstalled && scriptsReady()) return
    installMutex.withLock {
        if (terminalFilesInstalled && scriptsReady()) return
        if (sandboxDir().exists().not() || localBinDir().exists().not()) return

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
        }
        if (assetName.endsWith(".sh") && !canExecute()) {
            val changed = runCatching { setExecutable(true, true) }.getOrDefault(false)
            if (!changed) {
                runCatching { Os.chmod(absolutePath, 0b111_000_000) }.onFailure { it.printStackTrace() }
            }
        }
    }
}
