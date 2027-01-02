package com.xyzterm.terminal

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.SystemClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.inputmethod.InputMethodManager
import androidx.compose.runtime.mutableStateMapOf
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.net.toUri
import androidx.lifecycle.lifecycleScope
import com.termux.terminal.TerminalEmulator
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import com.termux.view.TerminalViewClient
import com.xyzterm.DefaultScope
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.compose.m3.XyzDialogTone
import com.xyzterm.file.child
import com.xyzterm.file.localDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.drawables
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.settings.terminal.TerminalCursorStyle
import com.xyzterm.terminal.virtualkeys.SpecialButton
import com.xyzterm.utils.XyzNotifications
import com.xyzterm.utils.dialog
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.dpToPx
import com.xyzterm.utils.openUrl
import com.xyzterm.utils.toast
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val URL_REGEX = Regex("""https?://[^\s"'<>]+|www\.[^\s"'<>]+""")

private const val BELL_CHANNEL_ID = "terminal_bell"
private const val BELL_NOTIFICATION_ID = 2
private const val BELL_NOTIFY_THROTTLE_MS = 5_000L
private const val FINISHED_CHANNEL_ID = "terminal_finished"
private const val FINISHED_NOTIFICATION_ID = 3
private const val CLIPBOARD_TEXT_LIMIT = 200_000
private const val PERSIST_DELAY_MS = 350L
@Volatile private var suppressFinishedFeedbackUntil = 0L

/** Mutes end-of-session toasts/notifications while a bulk close (backup) tears shells down. */
internal fun suppressFinishedFeedbackFor(millis: Long) {
    suppressFinishedFeedbackUntil = SystemClock.uptimeMillis() + millis
}

/** Live OSC 0/2 title and shell working directory, keyed by session so early title changes are not lost. */
object TerminalLiveState {
    val titles = mutableStateMapOf<TerminalSession, String>()
    val cwds = mutableStateMapOf<TerminalSession, String>()
}

/** /proc reports the host path; translate xyzroot bind paths back into guest paths. */
private fun guestCwd(hostPath: String): String =
    guestCwdPath(
        hostPath = hostPath,
        sandboxRootPath = localDir().child("sandbox").path,
        homePath = sandboxHomeDir().path,
        localPath = localDir().path,
    )

/** Pure path mapping shared with tests; all four paths may be symlink aliases of each other. */
internal fun guestCwdPath(
    hostPath: String,
    sandboxRootPath: String,
    homePath: String,
    localPath: String,
): String {
    val canonicalHost = canonicalPath(hostPath)
    val sandboxRoot = canonicalPath(sandboxRootPath)
    if (canonicalHost == sandboxRoot || canonicalHost.startsWith("$sandboxRoot/")) {
        return canonicalHost.removePrefix(sandboxRoot).ifEmpty { "/" }
    }
    val home = canonicalPath(homePath)
    if (canonicalHost == home || canonicalHost.startsWith("$home/")) {
        return "/home" + canonicalHost.removePrefix(home)
    }
    val local = canonicalPath(localPath)
    if (canonicalHost == local || canonicalHost.startsWith("$local/")) {
        return canonicalHost.removePrefix(local).ifEmpty { "/" }
    }
    return hostPath
}

private fun canonicalPath(path: String): String = runCatching {
    File(path).canonicalPath
}
    .getOrDefault(path)
    .trimEnd('/')

/**
 * The guest's working directory, given the pid of the process the terminal spawned (the xyzroot engine, which becomes
 * the guest in place). The shell and its foreground program are descendants - follow the single-child chain down and
 * read that process's cwd. A fork (background jobs) is ambiguous: stop and use the last unambiguous process.
 */
internal fun guestProcessCwd(
    startPid: Int,
    childrenOf: (Int) -> List<Int>,
    cwdOf: (Int) -> String?,
    maxDepth: Int = 8,
): String? {
    var pid = startPid
    repeat(maxDepth) {
        val child = childrenOf(pid).singleOrNull() ?: return cwdOf(pid)
        pid = child
    }
    return cwdOf(pid)
}

/** Direct children of [pid] from /proc (same uid, so readable); empty when the process is gone. */
private fun childPids(pid: Int): List<Int> = runCatching {
    File("/proc/$pid/task/$pid/children").readText().trim().split(' ').filter { it.isNotEmpty() }.map { it.toInt() }
}
    .getOrDefault(emptyList())

private fun procCwd(pid: Int): String? = runCatching { File("/proc/$pid/cwd").canonicalPath }.getOrNull()

/**
 * Pastes [text] into [emulator], asking first when it holds more than one line: a multi-line paste can run commands the
 * user never read. Shared by every paste path (clipboard callback, Ctrl+Shift+V, the command palette).
 */
internal fun pasteConfirmed(emulator: TerminalEmulator, text: String) {
    if (text.isEmpty()) return
    val activity = Terminal.instance
    if (activity != null && text.trimEnd().contains('\n')) {
        dialogRes(
            activity = activity,
            title = strings.paste.getString(),
            msg = strings.paste_multiline_warning.getString(),
            okRes = strings.paste,
            icon = XyzIcons.Clipboard,
            tone = XyzDialogTone.Secondary,
            codeBlock = if (text.length > 2000) text.take(2000) + "…" else text,
            onOk = { emulator.paste(text) },
            onCancel = {},
        )
    } else {
        emulator.paste(text)
    }
}

/** Pastes the clipboard into [emulator], reading oversized content URIs off the main thread. */
internal fun pasteFromClipboard(emulator: TerminalEmulator, context: Context) {
    val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
    val item = clipboard.primaryClip?.getItemAt(0) ?: return
    val text = item.text?.toString()
    if (!text.isNullOrEmpty()) {
        pasteConfirmed(emulator, text)
        return
    }
    val uri = item.uri ?: return
    ioScope.launch {
        val pasted =
            runCatching {
                context.contentResolver.openInputStream(uri)?.bufferedReader()?.use { it.readText() }
            }
                .getOrNull() ?: return@launch
        withContext(Dispatchers.Main) {
            val current = terminalView.get()?.mEmulator ?: return@withContext
            pasteConfirmed(current, pasted)
        }
    }
}

/**
 * A full scrollback easily exceeds the ~1 MB binder transaction limit, so copy and share hand around a FileProvider URI
 * backed by one cache file instead of a String.
 */
internal suspend fun terminalTextUri(
    context: Context,
    text: String,
): Uri? =
    withContext(Dispatchers.IO) {
        val dir = File(context.cacheDir, "terminal-text").apply { mkdirs() }
        // Only prune stale files: an in-flight share or earlier clipboard item must
        // keep pointing at the text it was created with.
        val cutoff = System.currentTimeMillis() - 60 * 60 * 1000L
        dir.listFiles()?.forEach { file -> if (file.lastModified() < cutoff) file.delete() }
        runCatching {
            val file = File.createTempFile("scrollback-", ".txt", dir)
            file.writeText(text)
            FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
        }
            .getOrNull()
    }

/** Off-main scope for /proc reads and clipboard streams; never block the UI thread on I/O. */
private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

/** Incremented on every copy: a slow large-copy write must not replace a newer clipboard entry. */
@Volatile private var clipboardCopyGeneration = 0L

class TerminalBackEnd : TerminalViewClient, TerminalSessionClient {
    private var lastCwdPollAt = 0L
    private val cwdPollInFlight = AtomicBoolean(false)

    /**
     * OSC 7 is not exposed by the pinned emulator; poll /proc for the same live view. The /proc read runs on
     * [Dispatchers.IO] (this is called from the output hot path on the main thread), and only one poll is ever in
     * flight so a burst of output cannot queue up reads.
     */
    private fun refreshCwd(session: TerminalSession) {
        val now = SystemClock.elapsedRealtime()
        if (now - lastCwdPollAt < 500L) return
        if (!cwdPollInFlight.compareAndSet(false, true)) return
        lastCwdPollAt = now
        ioScope.launch {
            try {
                val cwd = guestProcessCwd(session.pid, ::childPids, ::procCwd)?.let { guestCwd(it) } ?: return@launch
                withContext(Dispatchers.Main) {
                    // The session may have finished while the /proc read was in
                    // flight: never put a dead TerminalSession back into the
                    // process-wide map (onSessionFinished already removed it).
                    if (session.isRunning) {
                        TerminalLiveState.cwds[session] = cwd
                    } else {
                        TerminalLiveState.cwds.remove(session)
                    }
                }
            } catch (_: Exception) {
                // The shell may have exited between the poll and the read; the stale value is fine.
            } finally {
                cwdPollInFlight.set(false)
            }
        }
    }

    override fun onTextChanged(changedSession: TerminalSession) {
        val view = terminalView.get()
        // Output is processed on the main thread for every session, but only the
        // attached one is on screen: a background session (apt in another tab)
        // must not force a full redraw of the visible one on every chunk.
        if (view?.mTermSession === changedSession) view.onScreenUpdated()
        // A plain `cd` does not change the title, so refresh on output too.
        if (Terminal.visibleSession === changedSession) refreshCwd(changedSession)
    }

    override fun onTitleChanged(changedSession: TerminalSession) {
        // OSC 0/2 reaches us through the pinned emulator's title callback.
        if (!changedSession.isRunning) return
        val title = changedSession.getTitle().orEmpty()
        if (title.isBlank()) {
            TerminalLiveState.titles.remove(changedSession)
        } else {
            TerminalLiveState.titles[changedSession] = title
        }
        if (Terminal.visibleSession === changedSession) refreshCwd(changedSession)
    }

    override fun onSessionFinished(finishedSession: TerminalSession) {
        TerminalLiveState.titles.remove(finishedSession)
        TerminalLiveState.cwds.remove(finishedSession)
        if (Terminal.visibleSession === finishedSession) Terminal.visibleSession = null
        SessionService.instance?.notifySessionStateChanged()
        if (SystemClock.uptimeMillis() <= suppressFinishedFeedbackUntil) return
        val status = finishedSession.getExitStatus()
        val message =
            when {
                status == 0 -> strings.session_ended.getString()
                status < 0 -> strings.session_ended_signal.getFilledString(-status)
                else -> strings.session_ended_code.getFilledString(status)
            }
        toast(message)
        if (Settings.command_finished_notifications) notifyFinishedInBackground(finishedSession, status)
    }

    override fun onCopyTextToClipboard(session: TerminalSession, text: String) {
        val context = terminalView.get()?.context ?: return
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        val generation = ++clipboardCopyGeneration
        // Small selections stay real text so other apps can paste them normally;
        // only oversized scrollback needs the URI workaround.
        if (text.length <= CLIPBOARD_TEXT_LIMIT) {
            clipboard.setPrimaryClip(ClipData.newPlainText("Terminal", text))
            return
        }
        ioScope.launch {
            val uri = terminalTextUri(context, text) ?: return@launch
            if (clipboardCopyGeneration != generation) return@launch
            withContext(Dispatchers.Main) {
                if (clipboardCopyGeneration == generation) {
                    clipboard.setPrimaryClip(ClipData.newUri(context.contentResolver, "Terminal", uri))
                }
            }
        }
    }

    override fun onPasteTextFromClipboard(session: TerminalSession?) {
        val view = terminalView.get() ?: return
        val emulator = view.mEmulator ?: return
        pasteFromClipboard(emulator, view.context)
    }

    override fun onBell(session: TerminalSession) {
        bellPulse = true
        vibrateBell()
        notifyBellInBackground(session)
    }

    private fun vibrateBell() {
        if (!Settings.bell_vibration) return
        val context = terminalView.get()?.context ?: return
        val vibrator = context.getSystemService(Vibrator::class.java) ?: return
        try {
            vibrator.vibrate(VibrationEffect.createOneShot(30, VibrationEffect.DEFAULT_AMPLITUDE))
        } catch (e: Exception) {}
    }

    // Throttle: a job that rings repeatedly (e.g. `while true; echo -e '\a'`)
    // must not spam notifications.
    private var lastBellNotifyAt = 0L

    private fun notifyBellInBackground(session: TerminalSession) {
        if (Terminal.isForeground && Terminal.visibleSession === session) return
        val now = SystemClock.elapsedRealtime()
        if (now - lastBellNotifyAt < BELL_NOTIFY_THROTTLE_MS) return
        lastBellNotifyAt = now

        // The service outlives the activity and owns the session-name map.
        val service = SessionService.instance ?: return
        val context = service.applicationContext
        val id = service.sessionIdFor(session) ?: return
        if (!isValidSessionName(id)) return

        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        try {
            nm.createNotificationChannel(
                NotificationChannel(
                    BELL_CHANNEL_ID,
                    strings.bell_notification.getString(),
                    NotificationManager.IMPORTANCE_DEFAULT,
                ),
            )
        } catch (e: Exception) {}

        if (
            android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) !=
                    PackageManager.PERMISSION_GRANTED
        ) {
            return
        }

        val intent = Intent(Intent.ACTION_VIEW, "xyzterm://session/${Uri.encode(id)}".toUri())
        val pendingIntent =
            PendingIntent.getActivity(
                context,
                3,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        val notification =
            Notification.Builder(context, BELL_CHANNEL_ID)
                .setSmallIcon(drawables.terminal)
                .setLargeIcon(XyzNotifications.largeIcon(context))
                .setColor(XyzNotifications.accentColor(context))
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setContentTitle(strings.bell_notification.getString())
                .setContentText(id)
                .setContentIntent(pendingIntent)
                .setAutoCancel(true)
                .build()

        try {
            nm.notify(BELL_NOTIFICATION_ID, notification)
        } catch (e: Exception) {}
    }

    private fun notifyFinishedInBackground(session: TerminalSession, status: Int) {
        if (Terminal.isForeground && Terminal.visibleSession === session) return
        val service = SessionService.instance ?: return
        val context = service.applicationContext
        val id = service.sessionIdFor(session) ?: return
        if (!isValidSessionName(id)) return
        if (
            android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) !=
                    PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        try {
            nm.createNotificationChannel(
                NotificationChannel(
                    FINISHED_CHANNEL_ID,
                    strings.command_finished.getString(),
                    NotificationManager.IMPORTANCE_DEFAULT,
                ),
            )
        } catch (e: Exception) {}
        val pendingIntent =
            PendingIntent.getActivity(
                context,
                4,
                Intent(Intent.ACTION_VIEW, "xyzterm://session/${Uri.encode(id)}".toUri()),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        val body = "$id · exit $status"
        val notification =
            Notification.Builder(context, FINISHED_CHANNEL_ID)
                .setSmallIcon(drawables.terminal)
                .setLargeIcon(XyzNotifications.largeIcon(context))
                .setColor(XyzNotifications.accentColor(context))
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setContentTitle(strings.command_finished.getString())
                .setContentText(body)
                .setStyle(
                    Notification.BigTextStyle().setBigContentTitle(strings.command_finished.getString()).bigText(body),
                )
                .setContentIntent(pendingIntent)
                .setAutoCancel(true)
                .build()
        try {
            nm.notify(FINISHED_NOTIFICATION_ID, notification)
        } catch (e: Exception) {}
    }

    override fun onColorsChanged(session: TerminalSession) {}

    override fun onTerminalCursorStateChange(state: Boolean) {}

    // override fun setTerminalShellPid(session: TerminalSession, pid: Int) {}

    override fun getTerminalCursorStyle(): Int {
        return when (Settings.terminal_cursor_style) {
            TerminalCursorStyle.BAR.value -> TerminalEmulator.TERMINAL_CURSOR_STYLE_BAR
            TerminalCursorStyle.UNDERLINE.value -> TerminalEmulator.TERMINAL_CURSOR_STYLE_UNDERLINE
            else -> TerminalEmulator.TERMINAL_CURSOR_STYLE_BLOCK
        }
    }

    override fun logError(tag: String?, message: String?) {
        Log.e(tag.toString(), message.toString())
    }

    override fun logWarn(tag: String?, message: String?) {
        Log.w(tag.toString(), message.toString())
    }

    override fun logInfo(tag: String?, message: String?) {
        Log.i(tag.toString(), message.toString())
    }

    override fun logDebug(tag: String?, message: String?) {
        Log.d(tag.toString(), message.toString())
    }

    override fun logVerbose(tag: String?, message: String?) {
        Log.v(tag.toString(), message.toString())
    }

    override fun logStackTraceWithMessage(tag: String?, message: String?, e: Exception?) {
        Log.e(tag.toString(), message.toString())
        e?.printStackTrace()
    }

    override fun logStackTrace(tag: String?, e: Exception?) {
        e?.printStackTrace()
    }

    override fun onScale(scale: Float): Float {
        val view = terminalView.get() ?: return 1f
        // Settings stores the size in dp; convert like every other call site.
        // Returning 1f resets the view's cumulative factor, making `scale` a
        // per-gesture increment applied to the float accumulator below (int
        // round-trips through Settings would stall small pinches).
        val stored = Settings.terminal_font_size
        // Resync when the size changed elsewhere (the settings slider) since our
        // last write; a pending debounced write is not an external change.
        if (fontSizeDp < 0f || (persistJob?.isActive != true && stored != lastPersistedSize)) {
            fontSizeDp = stored.toFloat()
            lastPersistedSize = stored
        }
        val newSize = (fontSizeDp * scale).coerceIn(10f, 20f)
        if (newSize == fontSizeDp) return 1f
        fontSizeDp = newSize
        // setTextSize re-lays out the whole terminal; only pay that when the
        // rounded pixel size actually changed.
        val px = dpToPx(newSize, view.context)
        if (px != lastAppliedPx) {
            lastAppliedPx = px
            view.setTextSize(px)
        }
        // Writing SharedPreferences on every pinch frame made the gesture
        // stutter, so persist once the pinch settles instead.
        persistJob?.cancel()
        persistJob = DefaultScope.launch {
            delay(PERSIST_DELAY_MS)
            val finalSize = fontSizeDp.roundToInt()
            Settings.terminal_font_size = finalSize
            lastPersistedSize = finalSize
        }
        return 1f
    }

    private var fontSizeDp = -1f
    private var lastAppliedPx = -1
    private var lastPersistedSize = -1
    private var persistJob: Job? = null

    override fun onSingleTapUp(e: MotionEvent) {
        val view = terminalView.get()
        val emulator = view?.mEmulator
        if (view != null && emulator != null) {
            val (column, row) = view.getColumnAndRow(e, true).let { it[0] to it[1] }
            // getWordAtLocation follows line-wrap metadata, so a URL broken across
            // visual rows is returned as one word instead of a partial fragment.
            val word = emulator.getScreen().getWordAtLocation(column, row)
            val url = URL_REGEX.find(word)?.value?.trimEnd('.', ',', ';', ':', '!', '?', ')', ']', '}')
            // A wrapped URL is absent from the tapped visual row; otherwise
            // require the tap to land on the URL, not just in the same word.
            val line = emulator.getScreen().getSelectedText(0, row, emulator.mColumns - 1, row)
            val onUrl =
                url?.let { candidate ->
                    val start = line.indexOf(candidate)
                    start < 0 || column in start..(start + candidate.length - 1)
                } ?: false
            if (url != null && onUrl) {
                openUrlPrompt(url)
                return
            }
        }
        showSoftInput()
    }

    private fun openUrlPrompt(url: String) {
        val activity = Terminal.instance ?: return
        val target = if (url.startsWith("www.")) "https://$url" else url
        // The URL is the dialog body, not the title: a long one in the title
        // could not be scrolled and squeezed the buttons off the card. The
        // body already scrolls, so the whole URL stays reachable.
        dialog(
            activity = activity,
            title = strings.open_url_msg.getString(),
            msg = url,
            okText = strings.open.getString(),
            icon = XyzIcons.Link,
            tone = XyzDialogTone.Tertiary,
            monospace = true,
            onOk = { activity.openUrl(target) },
            onCancel = {},
        )
    }

    override fun shouldBackButtonBeMappedToEscape(): Boolean {
        return false
    }

    override fun shouldEnforceCharBasedInput(): Boolean {
        return true
    }

    override fun shouldUseCtrlSpaceWorkaround(): Boolean {
        return true
    }

    override fun isTerminalViewSelected(): Boolean {
        return true
    }

    override fun copyModeChanged(copyMode: Boolean) {}

    override fun onKeyDown(keyCode: Int, e: KeyEvent, session: TerminalSession): Boolean {
        // Clipboard keybindings (toggleable in terminal settings). The pinned
        // terminal-view v0.118.3 has no shouldSupportClipboardKeybindings() client
        // hook, so Ctrl+Shift+C / Ctrl+Shift+V are handled here instead.
        if (Settings.terminal_clipboard_keybindings && e.isCtrlPressed && e.isShiftPressed) {
            val view = terminalView.get()
            when (keyCode) {
                KeyEvent.KEYCODE_V -> {
                    val emulator = view?.mEmulator
                    if (emulator != null) pasteFromClipboard(emulator, view.context)
                    return true
                }
                KeyEvent.KEYCODE_C -> {
                    val selected = view?.selectedText
                    if (!selected.isNullOrEmpty()) {
                        val context = view.context
                        context
                            .getSystemService(ClipboardManager::class.java)
                            ?.setPrimaryClip(ClipData.newPlainText("Terminal", selected))
                        return true
                    }
                }
            }
        }

        if (keyCode == KeyEvent.KEYCODE_ENTER && !session.isRunning) {
            val activity = Terminal.instance ?: return false
            val sessionBinder = activity.sessionBinder?.get() ?: return false
            sessionBinder.terminateSession(sessionBinder.getService().currentSession.value)
            if (sessionBinder.getService().sessionList.isEmpty()) {
                activity.finish()
            } else {
                activity.lifecycleScope.launch {
                    activity.changeSession(sessionBinder.getService().sessionList.first())
                }
            }
            return true
        }
        return false
    }

    override fun onKeyUp(keyCode: Int, e: KeyEvent): Boolean {
        return false
    }

    override fun onLongPress(event: MotionEvent): Boolean {
        return false
    }

    // keys
    override fun readControlKey(): Boolean {
        val state = virtualKeysView.get()?.readSpecialButton(SpecialButton.CTRL, true)
        return state != null && state
    }

    override fun readAltKey(): Boolean {
        val state = virtualKeysView.get()?.readSpecialButton(SpecialButton.ALT, true)
        return state != null && state
    }

    override fun readShiftKey(): Boolean {
        val state = virtualKeysView.get()?.readSpecialButton(SpecialButton.SHIFT, true)
        return state != null && state
    }

    override fun readFnKey(): Boolean {
        val state = virtualKeysView.get()?.readSpecialButton(SpecialButton.FN, true)
        return state != null && state
    }

    override fun onCodePoint(codePoint: Int, ctrlDown: Boolean, session: TerminalSession): Boolean {
        return false
    }

    override fun onEmulatorSet() {
        setTerminalCursorBlinkingState(true)
        Terminal.instance?.flushPendingPrefill()
    }

    private fun setTerminalCursorBlinkingState(start: Boolean) {
        if (terminalView.get()?.mEmulator != null) {
            terminalView.get()?.setTerminalCursorBlinkerState(start, true)
        }
    }

    private fun showSoftInput() {
        val view = terminalView.get() ?: return
        view.requestFocus()
        view.context.getSystemService(InputMethodManager::class.java)?.showSoftInput(view, 0)
    }
}
