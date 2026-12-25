package com.xyzterm.terminal

import android.app.PendingIntent
import android.content.Intent
import android.service.quicksettings.TileService
import androidx.core.service.quicksettings.PendingIntentActivityWrapper
import androidx.core.service.quicksettings.TileServiceCompat
import com.xyzterm.activities.terminal.Terminal

/** Quick-settings tile that opens the terminal (restoring the last active session). */
class TerminalTileService : TileService() {
    override fun onClick() {
        super.onClick()
        val intent = Intent(this, Terminal::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        TileServiceCompat.startActivityAndCollapse(
            this,
            PendingIntentActivityWrapper(
                this,
                0,
                intent,
                PendingIntent.FLAG_IMMUTABLE,
                false,
            ),
        )
    }
}
