package com.xyzterm.terminal

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.view.View
import android.widget.RemoteViews
import com.termux.terminal.TerminalSession
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings

/**
 * Home-screen terminal controls. A widget cannot host a live terminal or a keyboard (RemoteViews only), so this
 * mirrors the active shell's last lines and sends keys/commands into it; typing full commands happens through the
 * terminal notification's reply field.
 */
class TerminalWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        render(context, appWidgetManager, appWidgetIds)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_RUN_SNIPPET -> runSnippet(context, intent.getIntExtra(EXTRA_INDEX, -1))
            ACTION_SEND_KEY -> sendKey(context, intent.getStringExtra(EXTRA_KEY).orEmpty())
            ACTION_NEW_SESSION -> openApp(context, newSession = true)
            ACTION_OPEN -> openApp(context, newSession = false)
            else -> return
        }
        refresh(context)
    }

    companion object {
        const val ACTION_RUN_SNIPPET = "com.xyzterm.widget.RUN_SNIPPET"
        const val ACTION_SEND_KEY = "com.xyzterm.widget.SEND_KEY"
        const val ACTION_NEW_SESSION = "com.xyzterm.widget.NEW_SESSION"
        const val ACTION_OPEN = "com.xyzterm.widget.OPEN"
        private const val EXTRA_INDEX = "index"
        private const val EXTRA_KEY = "key"

        /** Widget updates are coalesced: shell output can arrive hundreds of times per second. */
        private const val OUTPUT_REFRESH_MS = 800L

        @Volatile private var lastOutputRefresh = 0L

        /** Key label ids paired with the bytes a terminal expects for that key. */
        private val KEYS =
            listOf(
                Triple(R.id.widget_key_enter, "enter", "\r"),
                Triple(R.id.widget_key_tab, "tab", "\t"),
                Triple(R.id.widget_key_up, "up", "\u001b[A"),
                Triple(R.id.widget_key_ctrl_c, "ctrl_c", "\u0003"),
                Triple(R.id.widget_key_esc, "esc", "\u001b"),
            )

        private val SNIPPET_IDS =
            listOf(R.id.widget_snippet_0, R.id.widget_snippet_1, R.id.widget_snippet_2)

        /**
         * The last [maxLines] non-empty rows of the visible screen, which is the live part of the shell.
         * Long lines are clipped so one `ls` cannot blow up the widget.
         */
        internal fun terminalTail(
            session: TerminalSession?,
            maxLines: Int = 4,
        ): String {
            val emulator = session?.emulator ?: return ""
            val screen = emulator.screen
            return screen
                .getSelectedText(0, 0, emulator.mColumns - 1, emulator.mRows - 1)
                .lines()
                .map { it.trimEnd().take(140) }
                .dropLastWhile { it.isEmpty() }
                .takeLast(maxLines)
                .joinToString("\n")
        }

        /** Called on shell output (throttled) so the widget mirrors the session while the app is in the background. */
        fun onSessionOutput() {
            val context = SessionService.instance?.applicationContext ?: return
            // Throttle before touching the widget manager: output arrives
            // hundreds of times per second and the lookup is an IPC.
            val now = SystemClock.elapsedRealtime()
            if (now - lastOutputRefresh < OUTPUT_REFRESH_MS) return
            lastOutputRefresh = now
            val manager = AppWidgetManager.getInstance(context) ?: return
            val ids = manager.getAppWidgetIds(ComponentName(context, TerminalWidgetProvider::class.java))
            if (ids.isNotEmpty()) render(context, manager, ids)
        }

        /** Re-renders every placed widget; cheap enough for resume and snippet edits. */
        fun refresh(context: Context) {
            val manager = AppWidgetManager.getInstance(context) ?: return
            val ids = manager.getAppWidgetIds(ComponentName(context, TerminalWidgetProvider::class.java))
            if (ids.isNotEmpty()) render(context, manager, ids)
        }

        private fun activeSession(): TerminalSession? =
            SessionService.instance?.let { service -> service.getLiveSession(service.currentSession.value) }

        private fun render(
            context: Context,
            manager: AppWidgetManager,
            ids: IntArray,
        ) {
            val session = activeSession()
            val activeName = SessionService.instance?.currentSession?.value?.takeIf { it.isNotBlank() }
            val status = session?.let { activeName } ?: context.getString(strings.widget_no_session)
            val output = terminalTail(session)
            val snippets = SnippetStore.decode(Settings.terminal_snippets)
            ids.forEach { id ->
                val views = RemoteViews(context.packageName, R.layout.widget_terminal)
                views.setTextViewText(R.id.widget_status, status)
                if (output.isEmpty()) {
                    views.setViewVisibility(R.id.widget_output, View.GONE)
                } else {
                    views.setViewVisibility(R.id.widget_output, View.VISIBLE)
                    views.setTextViewText(R.id.widget_output, output)
                }
                KEYS.forEach { (viewId, key, _) ->
                    views.setOnClickPendingIntent(
                        viewId,
                        pending(context, ACTION_SEND_KEY, key, requestCode = viewId),
                    )
                }
                SNIPPET_IDS.forEachIndexed { index, viewId ->
                    val snippet = snippets.getOrNull(index)
                    if (snippet == null) {
                        views.setViewVisibility(viewId, View.GONE)
                    } else {
                        views.setViewVisibility(viewId, View.VISIBLE)
                        views.setTextViewText(viewId, snippet.label)
                        views.setOnClickPendingIntent(
                            viewId,
                            pending(context, ACTION_RUN_SNIPPET, index, requestCode = 100 + index),
                        )
                    }
                }
                views.setOnClickPendingIntent(R.id.widget_open, pending(context, ACTION_OPEN, null, 1))
                views.setOnClickPendingIntent(R.id.widget_new, pending(context, ACTION_NEW_SESSION, null, 2))
                manager.updateAppWidget(id, views)
            }
        }

        private fun pending(
            context: Context,
            action: String,
            extra: Any?,
            requestCode: Int,
        ): PendingIntent =
            PendingIntent.getBroadcast(
                context,
                requestCode,
                Intent(context, TerminalWidgetProvider::class.java).apply {
                    this.action = action
                    when (extra) {
                        is Int -> putExtra(EXTRA_INDEX, extra)
                        is String -> putExtra(EXTRA_KEY, extra)
                    }
                },
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        private fun sendKey(context: Context, key: String) {
            val bytes = KEYS.firstOrNull { it.second == key }?.third ?: return
            val session = activeSession()
            if (session == null) {
                // No live shell to write into: the app has to come up first.
                openApp(context, newSession = false)
                return
            }
            session.write(bytes)
        }

        private fun runSnippet(context: Context, index: Int) {
            val snippet = SnippetStore.decode(Settings.terminal_snippets).getOrNull(index) ?: return
            val session = activeSession()
            if (session == null) {
                // No live shell to write into: the app has to come up first.
                openApp(context, newSession = false)
                return
            }
            // Clipboard reads are restricted in the background, so $CLIP may be empty here.
            val clipboard =
                context
                    .getSystemService(ClipboardManager::class.java)
                    ?.primaryClip
                    ?.getItemAt(0)
                    ?.text
                    ?.toString()
            session.write(SnippetStore.expand(snippet.command, TerminalLiveState.cwds[session], clipboard) + "\n")
        }

        private fun openApp(context: Context, newSession: Boolean) {
            val intent =
                Intent(context, Terminal::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
                    if (newSession) {
                        action = Intent.ACTION_VIEW
                        data = Uri.parse("xyzterm://action/new-session")
                    }
                }
            runCatching { context.startActivity(intent) }
        }
    }
}
