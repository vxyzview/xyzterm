package com.xyzterm.terminal

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.RemoteInput

/** Types a command from the terminal notification's reply field into the active session. */
class TerminalInputReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY_TEXT)?.toString() ?: return
        if (text.isBlank()) return
        val service = SessionService.instance ?: return
        val session = service.getLiveSession(service.currentSession.value) ?: return
        session.write(text + "\n")
    }

    companion object {
        const val ACTION_REPLY = "com.xyzterm.terminal.REPLY"
        const val KEY_TEXT = "terminal_input"
    }
}
