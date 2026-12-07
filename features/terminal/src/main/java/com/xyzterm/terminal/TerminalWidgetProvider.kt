package com.xyzterm.terminal

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.View
import android.widget.RemoteViews
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings

/**
 * Home-screen terminal controls. A widget cannot host a live terminal or a keyboard, but it can drive the running
 * shell: the configured snippets become one-tap command buttons that are written into the active session, so
 * packages can be installed without opening the app.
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
            ACTION_NEW_SESSION -> openApp(context, newSession = true)
            ACTION_OPEN -> openApp(context, newSession = false)
            else -> return
        }
        refresh(context)
    }

    companion object {
        const val ACTION_RUN_SNIPPET = "com.xyzterm.widget.RUN_SNIPPET"
        const val ACTION_NEW_SESSION = "com.xyzterm.widget.NEW_SESSION"
        const val ACTION_OPEN = "com.xyzterm.widget.OPEN"
        private const val EXTRA_INDEX = "index"

        private val SNIPPET_IDS =
            listOf(R.id.widget_snippet_0, R.id.widget_snippet_1, R.id.widget_snippet_2)

        /** Re-renders every placed widget; cheap enough for resume and snippet edits. */
        fun refresh(context: Context) {
            val manager = AppWidgetManager.getInstance(context) ?: return
            val ids = manager.getAppWidgetIds(ComponentName(context, TerminalWidgetProvider::class.java))
            if (ids.isNotEmpty()) render(context, manager, ids)
        }

        private fun render(
            context: Context,
            manager: AppWidgetManager,
            ids: IntArray,
        ) {
            val active = SessionService.instance?.currentSession?.value?.takeIf { it.isNotBlank() }
            val status = active ?: context.getString(strings.widget_no_session)
            val snippets = SnippetStore.decode(Settings.terminal_snippets)
            ids.forEach { id ->
                val views = RemoteViews(context.packageName, R.layout.widget_terminal)
                views.setTextViewText(R.id.widget_status, status)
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
            index: Int?,
            requestCode: Int,
        ): PendingIntent =
            PendingIntent.getBroadcast(
                context,
                requestCode,
                Intent(context, TerminalWidgetProvider::class.java).apply {
                    this.action = action
                    if (index != null) putExtra(EXTRA_INDEX, index)
                },
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        private fun runSnippet(context: Context, index: Int) {
            val snippet = SnippetStore.decode(Settings.terminal_snippets).getOrNull(index) ?: return
            val session =
                SessionService.instance?.let { service -> service.getLiveSession(service.currentSession.value) }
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
