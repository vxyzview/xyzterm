package com.xyzterm.terminal

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.TileService
import com.xyzterm.activities.terminal.Terminal

/** Quick-settings tile that opens the terminal (restoring the last active session). */
class TerminalTileService : TileService() {
    override fun onClick() {
        super.onClick()
        val intent = Intent(this, Terminal::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE))
        } else {
            // The PendingIntent overload is only available on Android 14+.
            @Suppress("DEPRECATION")
            @SuppressLint("StartActivityAndCollapseDeprecated")
            startActivityAndCollapse(intent)
        }
    }
}
