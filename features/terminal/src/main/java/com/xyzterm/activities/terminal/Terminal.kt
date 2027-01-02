@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.activities.terminal

import android.Manifest
import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.view.ContextMenu
import android.view.KeyEvent
import android.view.Menu
import android.view.MenuItem
import android.view.View
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.lifecycleScope
import com.termux.terminal.TerminalSession
import com.termux.view.TerminalView
import com.xyzterm.UpdateManager
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.commands.ActionContext
import com.xyzterm.commands.KeyCombination
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.components.SetupPrimaryAction
import com.xyzterm.components.SetupShell
import com.xyzterm.components.SetupStateHero
import com.xyzterm.components.compose.m3.XyzDialogTone
import com.xyzterm.exec.TerminalCommand
import com.xyzterm.exec.isTerminalInstalled
import com.xyzterm.exec.pendingCommand
import com.xyzterm.file.FilePermission
import com.xyzterm.file.sandboxDir
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.InstallCopyingScreen
import com.xyzterm.terminal.InstallFailure
import com.xyzterm.terminal.InstallSuccessScreen
import com.xyzterm.terminal.RootfsInstaller
import com.xyzterm.terminal.SessionService
import com.xyzterm.terminal.SetupFlow
import com.xyzterm.terminal.TerminalBackEnd
import com.xyzterm.terminal.TerminalScreen
import com.xyzterm.terminal.changeSession
import com.xyzterm.terminal.fullScrollbackBounds
import com.xyzterm.terminal.gamepadBytes
import com.xyzterm.terminal.installFailureFor
import com.xyzterm.terminal.isValidDeepLinkCommand
import com.xyzterm.terminal.isValidSessionName
import com.xyzterm.terminal.pickRootfsAsset
import com.xyzterm.terminal.rootfsAssetForAbi
import com.xyzterm.terminal.terminalTextUri
import com.xyzterm.terminal.terminalView
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.AppDialogHost
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.toast
import java.io.File
import java.lang.ref.WeakReference
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

enum class InstallStage {
    /** First frames only: we don't know yet whether a rootfs is already installed, so show nothing. */
    Checking,
    Copying,
    Ready,
    UnsupportedCpu,
    Failed,
}

/**
 * Pure transition used by the first-run host; Retry clears failed.
 *
 * [checking] is true until the on-disk "already installed?" probe has answered. Without it the very first composition
 * had every flag false and fell through to [InstallStage.Copying], so every cold start (and every activity recreate)
 * flashed the install screen for as long as the probe took, even on a fully installed device.
 */
internal fun nextInstallStage(
    installed: Boolean,
    supported: Boolean,
    failed: Boolean,
    checking: Boolean = false,
): InstallStage =
    when {
        failed -> InstallStage.Failed
        !supported -> InstallStage.UnsupportedCpu
        checking -> InstallStage.Checking
        installed -> InstallStage.Ready
        else -> InstallStage.Copying
    }

/**
 * A returning user with an installed rootfs and a previously acknowledged success screen goes straight to the shell. A
 * first install keeps the success screen until the user taps Open terminal; a missing rootfs always installs again.
 */
internal fun shouldOpenTerminalDirectly(alreadyInstalled: Boolean, shownSuccess: Boolean): Boolean =
    alreadyInstalled && shownSuccess

class Terminal : AppCompatActivity() {
    var sessionBinder by mutableStateOf<WeakReference<SessionService.SessionBinder>?>(null)
    var isBound = false
    // bindService() registers the ServiceConnection immediately, even before
    // onServiceConnected fires: track the request separately so onStop can
    // always unbind (and never leak this activity through the connection).
    private var bindRequested = false

    val serviceConnection =
        object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                val binder = service as SessionService.SessionBinder
                sessionBinder = WeakReference(binder)
                isBound = true
                // Restore saved sessions from previous runs before handling the
                // intent, so the screen picks the last active session instead of
                // a fresh "main". The shells themselves spawn off the main thread
                // (restoreSessions); Compose snapshot state (sessionList/
                // currentSession) is only mutated on the main thread.
                if (binder.getService().sessionList.isEmpty()) {
                    binder.restoreSessions(this@Terminal)
                }
                handleIntent(intent)
            }

            override fun onServiceDisconnected(name: ComponentName?) {
                isBound = false
                sessionBinder = null
            }
        }

    override fun onStart() {
        super.onStart()
        ContextCompat.startForegroundService(this, Intent(this, SessionService::class.java))

        Intent(this, SessionService::class.java).also { intent ->
            if (!bindRequested) {
                bindRequested = bindService(intent, serviceConnection, BIND_AUTO_CREATE)
            }
        }

        // Auto-update check (throttled to once per day inside).
        UpdateManager.checkForUpdates(this)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        // Each newly delivered deep link needs its own confirmation; re-drives of
        // the same intent (AndroidView factory) must not re-prompt.
        confirmedDeepLink = null
        // A launcher command set while this activity already exists: the view
        // factory that consumes pendingCommand only runs for a fresh view, so
        // run it here instead of losing it (and executing it later by accident).
        val command = pendingCommand
        if (command != null && terminalView.get()?.mTermSession != null) {
            runPendingCommand(command)
        }
        handleIntent(intent)
    }

    /** Opens the session for [command] now that a view is attached; the command is one-shot. */
    private fun runPendingCommand(command: TerminalCommand) {
        val binder = sessionBinder?.get() ?: return
        // Replacing a finished session with the same id adds no new session row.
        if (binder.getSession(command.id) == null && !hasSessionRoom()) {
            pendingCommand = null
            toast(strings.session_limit_reached)
            return
        }
        lifecycleScope.launch(Dispatchers.Main) {
            try {
                // A finished shell stays in the map until the user closes it, but a
                // launcher command must reattach to a live shell or spawn a fresh one.
                if (binder.getSession(command.id)?.isRunning != true) {
                    binder.createSession(command.id, TerminalBackEnd(), this@Terminal)
                }
                changeSession(command.id)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                // A full disk or a broken rootfs must show an error, not kill the app.
                toast(e.message ?: strings.error.getString())
            } finally {
                // Never leave it behind for a later view creation to run.
                if (pendingCommand === command) pendingCommand = null
            }
        }
    }

    override fun onCreateContextMenu(menu: ContextMenu, v: View, menuInfo: ContextMenu.ContextMenuInfo?) {
        super.onCreateContextMenu(menu, v, menuInfo)
        if (v !is TerminalView) return
        menu.add(Menu.NONE, 1, Menu.NONE, strings.copy_all.getString()).setOnMenuItemClickListener { _: MenuItem ->
            copyAllTerminalText(v)
            true
        }
        menu.add(Menu.NONE, 2, Menu.NONE, strings.share.getString()).setOnMenuItemClickListener { _: MenuItem ->
            shareTerminalText(v)
            true
        }
    }

    override fun onContextMenuClosed(menu: Menu) {
        terminalView.get()?.onContextMenuClosed(menu)
        super.onContextMenuClosed(menu)
    }

    private fun terminalTextForMenu(view: TerminalView): String? {
        val emulator = view.mEmulator ?: return null
        val screen = emulator.getScreen()
        val bounds = fullScrollbackBounds(screen.getActiveTranscriptRows(), emulator.mColumns, emulator.mRows)
        return screen.getSelectedText(bounds[0], bounds[1], bounds[2], bounds[3])
    }

    private fun copyAllTerminalText(view: TerminalView) {
        val text = terminalTextForMenu(view) ?: return
        view.mTermSession?.onCopyTextToClipboard(text)
    }

    private fun shareTerminalText(view: TerminalView) {
        val text = terminalTextForMenu(view)?.takeIf { it.isNotBlank() } ?: return
        lifecycleScope.launch {
            val uri = terminalTextUri(this@Terminal, text) ?: return@launch
            val intent =
                Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    // Many text/plain targets still read EXTRA_TEXT only.
                    if (text.length <= 200_000) putExtra(Intent.EXTRA_TEXT, text)
                    putExtra(Intent.EXTRA_STREAM, uri)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            startActivity(
                Intent.createChooser(intent, strings.share.getString()).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
            )
        }
    }

    override fun onResume() {
        super.onResume()
        instance = this
        isForeground = true
    }

    override fun onDestroy() {
        if (instance === this) {
            instance = null
            visibleSession = null
        }
        if (bindRequested) {
            unbindService(serviceConnection)
            bindRequested = false
        }
        isForeground = false
        super.onDestroy()
    }

    fun handleIntent(intent: Intent) {
        handleIntent(intent, deferUntilRestored = true)
    }

    private fun handleIntent(
        intent: Intent,
        deferUntilRestored: Boolean,
    ) {
        this.intent = intent

        val binder = sessionBinder?.get() ?: return
        // Service still restoring saved sessions: defer deep-link / SEND / cwd
        // handling until restore lands, so a raced intent no longer creates a
        // duplicate fresh session (deep link) or writes into an empty session
        // map (SEND/cwd, silently dropped). Do not defer again from the callback:
        // once the active shell is published, restorePending can remain true while
        // remaining saved shells are built, and re-registering would recurse
        // forever because onRestored runs immediately after activePublished.
        if (deferUntilRestored && binder.getService().restorePending) {
            binder.getService().onRestored { handleIntent(intent, deferUntilRestored = false) }
            return
        }

        val link = intent.data
        if (link?.scheme == "xyzterm") {
            // Keep the URI: the AndroidView factory re-drives handleIntent once a
            // view exists, and pendingPrefill is one-shot so re-handling cannot
            // write the command twice.
            handleDeepLink(link)
            return
        }

        // A wrong-typed extra reads as null (Bundle.getString warns instead of throwing).
        val pwd = intent.getStringExtra("cwd") ?: return
        terminalView.get() ?: return

        val dirName = File(pwd).name
        val existing = binder.getSessionInfoByPwd(pwd)
        if (existing != null) {
            lifecycleScope.launch(Dispatchers.Main) { this@Terminal.changeSession(existing.id) }
            return
        }
        // The id is the folder's base name, and createSession reuses an existing session with the
        // same id: a different folder named "src" must not show the other "src" session's shell.
        val baseId = dirName.takeIf { isValidSessionName(it) } ?: "session"
        val sessionId =
            if (binder.getSession(baseId) == null) {
                baseId
            } else {
                "$baseId-${pwd.hashCode().toUInt().toString(36)}"
            }
        // No shell attached yet: attachOrCreateSession creates one at this cwd
        // (getPwd reads the intent), so creating a second one here would leave a
        // stray session behind and attach the wrong one.
        if (terminalView.get()?.mTermSession == null) {
            binder.getService().currentSession.value = sessionId
            return
        }
        if (!hasSessionRoom()) {
            toast(strings.session_limit_reached)
            return
        }

        lifecycleScope.launch(Dispatchers.Main) {
            try {
                val info = binder.createSession(sessionId, TerminalBackEnd(), this@Terminal)
                this@Terminal.changeSession(info.id)
                setIntent(intent)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                toast(e.message ?: strings.error.getString())
            }
        }
    }

    /** Externally triggered session creation is capped so another app cannot spawn shells without bound. */
    private fun hasSessionRoom(): Boolean {
        val service = sessionBinder?.get()?.getService() ?: return false
        return service.sessionList.size < SessionService.MAX_SESSIONS
    }

    /**
     * Handles xyzterm:// URIs: xyzterm://session/<name> switches to (or creates) a named session.
     * xyzterm://action/<name> runs a launcher-shortcut action (new-session, settings).
     * xyzterm://session/<name>?cmd=<text> prefills input; the user presses Enter to run it.
     */
    private fun handleDeepLink(uri: Uri) {
        val binder = sessionBinder?.get() ?: return
        when (uri.host) {
            "action" -> {
                // One-shot: a service rebind re-runs handleIntent with the same
                // Intent, and creating another session each time would be wrong.
                val action = uri.lastPathSegment
                intent.data = null
                when (action) {
                    "new-session" ->
                        lifecycleScope.launch(Dispatchers.Main) {
                            try {
                                if (!hasSessionRoom()) {
                                    toast(strings.session_limit_reached)
                                    return@launch
                                }
                                val info = binder.createNumberedSession(TerminalBackEnd(), this@Terminal)
                                this@Terminal.changeSession(info.id)
                            } catch (e: kotlinx.coroutines.CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                toast(e.message ?: strings.error.getString())
                            }
                        }

                    "settings" -> startActivity(Intent(this, SettingsActivity::class.java))
                }
            }

            "session" -> {
                val name = uri.lastPathSegment?.trim().orEmpty()
                // ponytail: deep-link session name is attacker-controlled; reject traversal
                // and special segments before they become a session id.
                if (!isValidSessionName(name)) return
                val command = uri.getQueryParameter("cmd")?.takeIf { isValidDeepLinkCommand(it) }
                // ponytail: internal notifications never carry cmd, so a cmd link is
                // always external. Require explicit approval before typing anything.
                if (command != null && confirmedDeepLink != uri.toString()) {
                    confirmedDeepLink = uri.toString()
                    dialogRes(
                        activity = this@Terminal,
                        title = strings.deep_link_command_title.getString(),
                        msg = strings.deep_link_command_prefix.getString(),
                        icon = XyzIcons.Warning,
                        tone = XyzDialogTone.Warning,
                        codeBlock = command,
                        codeBlockTone = XyzDialogTone.Warning,
                        extraContent = {
                            androidx.compose.material3.Text(
                                text = strings.deep_link_command_suffix.getString(),
                                style = androidx.compose.material3.MaterialTheme.typography.bodyMedium,
                                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(top = 12.dp),
                            )
                        },
                        onOk = {
                            pendingPrefill = name to command
                            flushPendingPrefill()
                        },
                        // dialogRes only renders Cancel when onCancel is non-null.
                        onCancel = {},
                        cancelable = false,
                    )
                }
                lifecycleScope.launch(Dispatchers.Main) {
                    try {
                        val service = binder.getService()
                        val needsCreate =
                            name !in service.sessionList || (command != null && !service.isSessionLive(name))
                        if (needsCreate) {
                            if (name !in service.sessionList && !hasSessionRoom()) {
                                toast(strings.session_limit_reached)
                                return@launch
                            }
                            binder.createSession(name, TerminalBackEnd(), this@Terminal)
                        }
                        this@Terminal.changeSession(name)
                        // Covers a session whose emulator was already set; onEmulatorSet covers a cold one.
                        flushPendingPrefill()
                    } catch (e: kotlinx.coroutines.CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        toast(e.message ?: strings.error.getString())
                    }
                }
            }
        // Prefilled text is never executed automatically; no "run" host exists.
        }
    }

    /** Writes a pending command once the target session actually has a shell process. */
    fun flushPendingPrefill() {
        val (sessionId, command) = pendingPrefill ?: return
        val view = terminalView.get() ?: return
        // TerminalSession.write() is a no-op until the shell exists; keep the
        // command pending so onEmulatorSet can retry instead of losing it.
        if (view.mEmulator == null) return
        val session = view.mTermSession ?: return
        val service = sessionBinder?.get()?.getService() ?: return
        if (service.sessionIdFor(session) != sessionId) return
        // Prefill only: no newline means the shell waits for the user's Enter.
        session.write(command)
        pendingPrefill = null
    }

    override fun onStop() {
        super.onStop()
        isForeground = false
        if (bindRequested) {
            unbindService(serviceConnection)
            bindRequested = false
        }
        isBound = false
    }

    fun notificationPermissionNeeded(): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED

    companion object {
        private var activityRef = WeakReference<Terminal?>(null)
        var instance: Terminal?
            get() = activityRef.get()
            private set(value) {
                activityRef = WeakReference(value)
            }

        /** True while the terminal UI is visible; gates bell notifications. */
        var isForeground = false

        /** The session attached to the view; only this session's bell is suppressed in-app. */
        var visibleSession: TerminalSession? = null

        /** One-shot command text to write when its target session's emulator becomes ready. */
        var pendingPrefill: Pair<String, String>? = null

        /** URI of the deep link already confirmed, so re-driven intents don't stack dialogs. */
        private var confirmedDeepLink: String? = null
    }

    @OptIn(DelicateCoroutinesApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        instance = this

        setContent {
            XyzTheme {
                AppDialogHost()

                Surface {
                    if (sessionBinder == null) {
                        SetupShell(step = 1) {
                            SetupStateHero(
                                icon = XyzIcons.Power,
                                title = stringResource(strings.service_connection_title),
                                message = stringResource(strings.service_connection_error),
                                tone = com.xyzterm.components.OnboardingColors.Card,
                                onTone = com.xyzterm.components.OnboardingColors.Accent,
                            ) {
                                SetupPrimaryAction(text = stringResource(strings.retry), onClick = { recreate() })
                            }
                        }
                    } else {
                        SetupFlow(this@Terminal) { TerminalScreenHost(this@Terminal) }
                    }
                }
            }
        }
    }

    private fun writeToShell(text: String) {
        val binder = sessionBinder?.get() ?: return
        val service = binder.getService()
        val id = service.currentSession.value
        if (id.isEmpty()) return
        binder.getSession(id)?.write(text)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (terminalView.get()?.isFocused == true && Settings.gamepad_input) {
            val bytes = gamepadBytes(event.keyCode)
            if (bytes != null && (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)) {
                // Consume both halves so the terminal view never sees a partial
                // gamepad press (auto-repeat included).
                if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
                    writeToShell(bytes)
                }
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        // Runtime keybinding dispatch. Hooked at activity level: the native
        // TerminalView consumes hardware keys in its own dispatch path, so
        // Compose-level onPreviewKeyEvent would never see them. Only exact
        // matches fire, and auto-repeat is ignored.
        if (event != null && event.repeatCount == 0 && terminalView.get()?.isFocused == true) {
            // Alt+1..9 jumps to the Nth session in drawer order. Intercepted here
            // because TerminalView consumes hardware keys before Compose sees them.
            if (
                event.isAltPressed &&
                    !event.isCtrlPressed &&
                    !event.isMetaPressed &&
                    keyCode in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9
            ) {
                val index = keyCode - KeyEvent.KEYCODE_1
                val id = sessionBinder?.get()?.getService()?.sessionList?.getOrNull(index)
                if (id != null) {
                    lifecycleScope.launch { changeSession(id) }
                    return true
                }
            }
            val command = KeybindingsManager.findCommandForKey(KeyCombination.fromEvent(event))
            if (command != null && command.isEnabled() && command.isSupported()) {
                command.performCommand(ActionContext(this))
                return true
            }
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        FilePermission.onRequestPermissionsResult(requestCode, grantResults, lifecycleScope, this)
    }

    @OptIn(DelicateCoroutinesApi::class)
    @Composable
    fun TerminalScreenHost(context: Context) {
        var downloadedBytes by remember { mutableLongStateOf(0L) }
        var totalBytes by remember { mutableLongStateOf(0L) }
        var supported by remember { mutableStateOf(true) }
        var installed by remember { mutableStateOf(false) }
        var failed by remember { mutableStateOf(false) }
        var errorMessage by remember { mutableStateOf("") }
        var retryKey by remember { mutableIntStateOf(0) }
        var openTerminal by rememberSaveable { mutableStateOf(false) }
        var canvasFullscreen by rememberSaveable { mutableStateOf(false) }
        // Only the first run is "checking"; a Retry goes straight back to the progress UI.
        var checking by remember { mutableStateOf(true) }

        LaunchedEffect(retryKey) {
            failed = false
            errorMessage = ""
            downloadedBytes = 0L
            totalBytes = 0L
            installed = false
            val alreadyInstalled = withContext(Dispatchers.IO) { isTerminalInstalled() }
            if (alreadyInstalled) {
                installed = true
                openTerminal = shouldOpenTerminalDirectly(alreadyInstalled, Settings.shown_success)
            }
            checking = false
            if (alreadyInstalled) return@LaunchedEffect

            val preferred = rootfsAssetForAbi(Build.SUPPORTED_ABIS)
            if (preferred == null) {
                supported = false
                return@LaunchedEffect
            }
            // The arm64-v8a APK ships one rootfs; pick the one bundled in this APK.
            val available = context.assets.list("terminal")?.toSet().orEmpty()
            val asset = pickRootfsAsset(preferred, available)
            if (asset == null) {
                failed = true
                errorMessage = strings.install_failed_missing_asset.getString()
                return@LaunchedEffect
            }

            try {
                if (!RootfsInstaller.isAvailable(context, asset)) {
                    throw IllegalStateException("Bundled rootfs is missing from this APK")
                }
                withContext(Dispatchers.IO) {
                    RootfsInstaller.install(context, asset, sandboxDir()) { copied, total ->
                        withContext(Dispatchers.Main) {
                            downloadedBytes = copied
                            totalBytes = total
                        }
                    }
                }
                // The extracted tree and marker are already in place.
                installed = true
                openTerminal = false
            } catch (e: Exception) {
                e.printStackTrace()
                failed = true
                errorMessage =
                    when (installFailureFor(e.message)) {
                        InstallFailure.NoSpace -> strings.install_failed_no_space.getString()
                        InstallFailure.MissingAsset -> strings.install_failed_missing_asset.getString()
                        InstallFailure.Other -> strings.install_failed_other.getString()
                    }
            }
        }

        val stage =
            nextInstallStage(
                installed = installed,
                supported = supported,
                failed = failed,
                checking = checking,
            )

        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            val context = LocalContext.current
            val activity = context as? Activity

            DisposableEffect(Settings.terminal_keep_screen_on) {
                if (Settings.terminal_keep_screen_on) {
                    activity?.window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
                onDispose { activity?.window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
            }

            DisposableEffect(Settings.fullscreen, canvasFullscreen) {
                // The app-level setting hides the status bar; canvas fullscreen hides
                // both system bars so the terminal can use the whole display in either
                // orientation. Swipe from the edge to show transient system bars.
                activity?.window?.let { window ->
                    val controller = WindowInsetsControllerCompat(window, window.decorView)
                    controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                    when {
                        canvasFullscreen -> controller.hide(WindowInsetsCompat.Type.systemBars())
                        Settings.fullscreen -> {
                            controller.show(WindowInsetsCompat.Type.navigationBars())
                            controller.hide(WindowInsetsCompat.Type.statusBars())
                        }
                        else -> controller.show(WindowInsetsCompat.Type.systemBars())
                    }
                }
                onDispose {}
            }

            when (stage) {
                // Nothing to draw: the probe answers within a frame or two, and the Surface behind us
                // already has the right background, so this never reads as a screen.
                InstallStage.Checking -> Unit

                InstallStage.UnsupportedCpu -> {
                    SetupShell(step = 3) {
                        SetupStateHero(
                            icon = XyzIcons.Cpu,
                            title = stringResource(strings.unsupported_cpu),
                            message = stringResource(strings.unsupported_cpu_desc),
                            tone = com.xyzterm.components.OnboardingColors.ErrorContainer,
                            onTone = com.xyzterm.components.OnboardingColors.OnErrorContainer,
                        ) {
                            SetupPrimaryAction(text = stringResource(strings.ok), onClick = { finishAffinity() })
                        }
                    }
                }

                InstallStage.Ready ->
                    if (openTerminal) {
                        TerminalScreen(
                            terminalActivity = this@Terminal,
                            fullscreen = canvasFullscreen,
                            onFullscreenChange = { canvasFullscreen = it },
                        )
                    } else {
                        InstallSuccessScreen(
                            onOpenTerminal = {
                                Settings.shown_success = true
                                openTerminal = true
                            },
                        )
                    }

                InstallStage.Failed -> {
                    SetupShell(step = 3) {
                        SetupStateHero(
                            icon = XyzIcons.Storage,
                            title = stringResource(strings.setup_could_not_finish),
                            message = errorMessage.ifBlank { stringResource(strings.install_failed_other) },
                            tone = com.xyzterm.components.OnboardingColors.ErrorContainer,
                            onTone = com.xyzterm.components.OnboardingColors.OnErrorContainer,
                        ) {
                            SetupPrimaryAction(text = stringResource(strings.retry), onClick = { retryKey++ })
                        }
                    }
                }

                InstallStage.Copying -> {
                    val progress =
                        if (totalBytes > 0) {
                            (downloadedBytes.toFloat() / totalBytes).coerceIn(0f, 1f)
                        } else {
                            null
                        }
                    InstallCopyingScreen(progress = progress)
                }
            }
        }
    }
}
