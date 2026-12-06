package com.xyzterm.terminal

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import com.xyzterm.activities.terminal.Terminal

/** Home-screen widget: one tap opens the terminal. */
class TerminalWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        val open =
            PendingIntent.getActivity(
                context,
                0,
                Intent(context, Terminal::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
                },
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        appWidgetIds.forEach { id ->
            val views = RemoteViews(context.packageName, R.layout.widget_terminal)
            views.setOnClickPendingIntent(R.id.widget_open, open)
            appWidgetManager.updateAppWidget(id, views)
        }
    }
}
