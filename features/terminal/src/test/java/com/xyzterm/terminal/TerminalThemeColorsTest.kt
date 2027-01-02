package com.xyzterm.terminal

import com.xyzterm.terminal.blood.TerminalColorScheme
import com.xyzterm.theme.builtInThemes
import org.junit.Test

class TerminalThemeColorsTest {

    // TerminalColorScheme.updateWith throws IllegalArgumentException for any key that is not
    // foreground/background/cursor/colorN. That throw happens inside applyTerminalColors, so an
    // unsupported key in a built-in theme is a hard crash whenever the theme is applied.
    @Test
    fun builtInThemeTerminalColorsAreValidForTheTerminalLibrary() {
        builtInThemes.forEach { theme ->
            TerminalColorScheme().updateWith(theme.lightTerminalColors)
            TerminalColorScheme().updateWith(theme.darkTerminalColors)
        }
    }
}
