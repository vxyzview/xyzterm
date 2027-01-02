package com.xyzterm.terminal.blood

/**
 * Applies terminal modifier semantics to one Unicode code point.
 *
 * Control mappings follow the classic terminal conventions (including the shifted number aliases, Ctrl+/ = US and
 * Ctrl+8 = DEL). Alt is encoded as an ESC prefix.
 */
internal fun transformTerminalCodePoint(
    codePoint: Int,
    ctrl: Boolean,
    alt: Boolean,
    shift: Boolean,
): String {
    var cp = if (shift) Character.toUpperCase(codePoint) else codePoint
    if (ctrl) {
        cp =
            when {
                cp in 'a'.code..'z'.code -> cp - 'a'.code + 1
                cp in 'A'.code..'Z'.code -> cp - 'A'.code + 1
                cp == ' '.code || cp == '@'.code || cp == '2'.code -> 0
                cp == '['.code || cp == '3'.code -> 27
                cp == '\\'.code || cp == '4'.code -> 28
                cp == ']'.code || cp == '5'.code -> 29
                cp == '^'.code || cp == '6'.code -> 30
                cp == '_'.code || cp == '7'.code || cp == '/'.code -> 31
                cp == '8'.code || cp == '?'.code -> 127
                else -> cp and 0x1f
            }
    }
    val text = String(Character.toChars(cp))
    return if (alt) "\u001b$text" else text
}
