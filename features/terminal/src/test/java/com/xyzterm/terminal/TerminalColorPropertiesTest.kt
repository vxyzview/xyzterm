package com.xyzterm.terminal

import com.termux.terminal.TerminalColorScheme
import com.xyzterm.theme.amber
import org.junit.Test

class TerminalColorPropertiesTest {
    @Test
    fun amber_palettes_only_use_properties_supported_by_the_terminal_emulator() {
        val colorScheme = TerminalColorScheme()

        colorScheme.updateWith(amber.lightTerminalColors)
        colorScheme.updateWith(amber.darkTerminalColors)
    }
}
