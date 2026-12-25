package com.xyzterm.commands.global

import android.content.ClipboardManager
import android.content.Intent
import android.view.KeyEvent
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.core.net.toUri
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.commands.ActionContext
import com.xyzterm.commands.GlobalCommand
import com.xyzterm.commands.KeyCombination
import com.xyzterm.icons.Icon
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.TerminalUiActions
import com.xyzterm.terminal.pasteConfirmed
import com.xyzterm.terminal.terminalView
import com.xyzterm.utils.dpToPx

/**
 * Terminal actions exposed to both the command palette and the hardware-keyboard keybinding system. Keeping one list
 * means a new action automatically gets a keybinding row and a palette entry.
 */
object TerminalActionCommands {
    val commands: List<GlobalCommand> =
        listOf(
            NewSessionCommand,
            SearchScrollbackCommand,
            PasteCommand,
            ResetFontSizeCommand,
            ToggleExtraKeysCommand,
            OpenBackupsCommand,
        )
}

private object NewSessionCommand : GlobalCommand() {
    override val id: String = "terminal.new_session"

    override fun getLabel(): String = strings.add_session.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.Default.Add)

    override fun action(context: ActionContext) {
        val activity = context.currentActivity
        val intent =
            Intent(activity, Terminal::class.java).apply {
                action = Intent.ACTION_VIEW
                data = "xyzterm://action/new-session".toUri()
                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            }
        activity.startActivity(intent)
    }

    override val defaultKeybinds: KeyCombination =
        KeyCombination(keyCode = KeyEvent.KEYCODE_T, ctrl = true, shift = true)
}

private object SearchScrollbackCommand : GlobalCommand() {
    override val id: String = "terminal.search_scrollback"

    override fun getLabel(): String = strings.search_scrollback.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.Default.Search)

    override fun isEnabled(): Boolean = TerminalUiActions.openScrollbackSearch != null

    override fun action(context: ActionContext) {
        TerminalUiActions.openScrollbackSearch?.invoke()
    }

    override val defaultKeybinds: KeyCombination =
        KeyCombination(keyCode = KeyEvent.KEYCODE_F, ctrl = true, shift = true)
}

private object PasteCommand : GlobalCommand() {
    override val id: String = "terminal.paste"

    override fun getLabel(): String = strings.paste.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.AutoMirrored.Filled.Send)

    override fun isEnabled(): Boolean = terminalView.get()?.mEmulator != null

    override fun action(context: ActionContext) {
        val view = terminalView.get() ?: return
        val text =
            view.context
                .getSystemService(ClipboardManager::class.java)
                ?.primaryClip
                ?.getItemAt(0)
                ?.text
                ?.toString()
                .orEmpty()
        val emulator = view.mEmulator ?: return
        if (text.isNotEmpty()) pasteConfirmed(emulator, text)
    }
}

private object ResetFontSizeCommand : GlobalCommand() {
    override val id: String = "terminal.reset_font_size"

    override fun getLabel(): String = strings.reset_font_size.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.Default.Refresh)

    override fun isEnabled(): Boolean = terminalView.get() != null

    override fun action(context: ActionContext) {
        Settings.terminal_font_size = 13
        terminalView.get()?.setTextSize(dpToPx(13f, context.currentActivity))
    }
}

private object ToggleExtraKeysCommand : GlobalCommand() {
    override val id: String = "terminal.toggle_extra_keys"

    override fun getLabel(): String = strings.toggle_extra_keys.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.Default.KeyboardArrowUp)

    override fun action(context: ActionContext) {
        Settings.terminal_show_extra_keys = !Settings.terminal_show_extra_keys
    }
}

private object OpenBackupsCommand : GlobalCommand() {
    override val id: String = "terminal.open_backups"

    override fun getLabel(): String = strings.manage_backups.getString()

    override fun getIcon(): Icon = Icon.VectorIcon(Icons.Default.MoreVert)

    override fun action(context: ActionContext) {
        val activity = context.currentActivity
        val intent =
            Intent(activity, SettingsActivity::class.java).apply {
                putExtra("route", SettingsRoutes.TerminalBackups.route)
            }
        activity.startActivity(intent)
    }
}
