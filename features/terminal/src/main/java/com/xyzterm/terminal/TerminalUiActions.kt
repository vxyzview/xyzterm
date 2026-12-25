package com.xyzterm.terminal

/**
 * Bridges global [com.xyzterm.commands.Command] actions to the live terminal composition (where state such as the
 * scrollback search bar lives). The handlers are installed while [com.xyzterm.terminal.TerminalScreen] is composed and
 * cleared when it leaves.
 */
object TerminalUiActions {
    @Volatile var openScrollbackSearch: (() -> Unit)? = null
}
