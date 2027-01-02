package com.xyzterm.terminal.virtualkeys

import android.view.View
import android.widget.Button
import com.xyzterm.terminal.blood.TerminalSession

/** Named extra-key tokens as the bytes a terminal expects. */
internal fun virtualKeySequence(token: String): String =
    when (token) {
        "UP" -> "\u001B[A"
        "DOWN" -> "\u001B[B"
        "LEFT" -> "\u001B[D"
        "RIGHT" -> "\u001B[C"
        "ENTER" -> "\u000D"
        "PGUP" -> "\u001B[5~"
        "PGDN" -> "\u001B[6~"
        "TAB" -> "\u0009"
        "HOME" -> "\u001B[H"
        "END" -> "\u001B[F"
        "ESC" -> "\u001B"
        "BKSP" -> "\u007F"
        "DEL" -> "\u001B[3~"
        "INS" -> "\u001B[2~"
        "SPACE" -> " "
        "F1" -> "\u001BOP"
        "F2" -> "\u001BOQ"
        "F3" -> "\u001BOR"
        "F4" -> "\u001BOS"
        "F5" -> "\u001B[15~"
        "F6" -> "\u001B[17~"
        "F7" -> "\u001B[18~"
        "F8" -> "\u001B[19~"
        "F9" -> "\u001B[20~"
        "F10" -> "\u001B[21~"
        "F11" -> "\u001B[23~"
        "F12" -> "\u001B[24~"
        else -> token
    }

/**
 * Ctrl turns one printable key into its control code (Ctrl+C -> 0x03), Shift uppercases it and Alt prefixes ESC.
 * Multi-character sequences (arrows, the ESC family) are already complete and stay unchanged.
 */
internal fun applyVirtualKeyModifiers(text: String, ctrl: Boolean, shift: Boolean, alt: Boolean): String {
    if (text.length != 1) return text
    var out = if (shift) text.uppercase() else text
    if (ctrl) {
        val upper = out[0].uppercaseChar()
        if (upper in '@'..'_') out = (upper.code and 0x1f).toChar().toString()
    }
    return if (alt) "\u001B$out" else out
}

/**
 * Expands one extra key or a macro ("CTRL c d") into terminal bytes. Modifier tokens apply to the next key only, like a
 * sticky modifier; the keys of a macro are sent one after another. A plain key is never split on spaces - only a macro
 * is a space-separated sequence.
 */
internal fun virtualKeyBytes(
    key: String,
    isMacro: Boolean = false,
    ctrl: Boolean = false,
    alt: Boolean = false,
    shift: Boolean = false,
): String {
    var nextCtrl = ctrl
    var nextAlt = alt
    var nextShift = shift
    val tokens = if (isMacro) key.split(' ') else listOf(key)
    return tokens.joinToString("") { token ->
        when (token) {
            "CTRL" -> {
                nextCtrl = true
                ""
            }
            "ALT" -> {
                nextAlt = true
                ""
            }
            "SHIFT" -> {
                nextShift = true
                ""
            }
            else -> {
                val bytes = applyVirtualKeyModifiers(virtualKeySequence(token), nextCtrl, nextShift, nextAlt)
                nextCtrl = false
                nextAlt = false
                nextShift = false
                bytes
            }
        }
    }
}

class VirtualKeysListener(private val sessionProvider: () -> TerminalSession?) : VirtualKeysView.IVirtualKeysView {
    constructor(session: TerminalSession) : this({ session })

    override fun onVirtualKeyButtonClick(view: View?, buttonInfo: VirtualKeyButton?, button: Button?) {
        // Auto-repeat calls this from a ScheduledExecutor (VirtualKeysView):
        // reading the sticky modifiers mutates the buttons and writes to the
        // session, so the work belongs on the view's main thread.
        if (view == null) {
            handleClick(null, buttonInfo)
        } else {
            view.post { handleClick(view, buttonInfo) }
        }
    }

    private fun handleClick(view: View?, buttonInfo: VirtualKeyButton?) {
        val key = buttonInfo?.key ?: return
        // The key row is a child of the VirtualKeysView that owns the sticky modifier state. Reading through
        // readSpecialButton(autoSetInActive) consumes the modifiers exactly like the terminal view does for a
        // hardware key press.
        val keys = view?.parent as? VirtualKeysView
        val ctrl = keys?.readSpecialButton(SpecialButton.CTRL, true) == true
        val alt = keys?.readSpecialButton(SpecialButton.ALT, true) == true
        val shift = keys?.readSpecialButton(SpecialButton.SHIFT, true) == true

        val session = sessionProvider() ?: return
        session.write(virtualKeyBytes(key, buttonInfo.isMacro, ctrl, alt, shift))
    }

    override fun performVirtualKeyButtonHapticFeedback(
        view: View?,
        buttonInfo: VirtualKeyButton?,
        button: Button?,
    ): Boolean {
        return false
    }
}
