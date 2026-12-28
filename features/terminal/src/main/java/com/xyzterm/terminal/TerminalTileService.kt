package com.xyzterm.terminal

import android.content.Intent
import android.os.Build
import android.service.quicksettings.TileService
import androidx.core.service.quicksettings.PendingIntentActivityWrapper
import androidx.core.service.quicksettings.TileServiceCompat
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.resources.getQuantityString
import com.xyzterm.resources.getString
import com.xyzterm.resources.plurals
import com.xyzterm.resources.strings

/** Quick-settings tile that opens the terminal (restoring the last active session). */
class TerminalTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        val count = SessionService.instance?.sessionList?.size ?: 0
        val summary =
            if (count > 0) {
                plurals.n_running.getQuantityString(count, count)
            } else {
                strings.qs_tile_open_terminal.getString()
            }
        qsTile?.apply {
            state =
                if (count > 0) android.service.quicksettings.Tile.STATE_ACTIVE
                else android.service.quicksettings.Tile.STATE_INACTIVE
            contentDescription = summary
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = summary
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        val intent = Intent(this, Terminal::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        TileServiceCompat.startActivityAndCollapse(
            this,
            PendingIntentActivityWrapper(
                this,
                0,
                intent,
                0,
                false,
            ),
        )
    }
}
