package com.xyzterm.terminal.blood

import org.junit.Assert.assertEquals
import org.junit.Test

class TerminalKeyInputTest {
    @Test
    fun `ctrl letters map to control codes`() {
        assertEquals("\u0003", transformTerminalCodePoint('c'.code, ctrl = true, alt = false, shift = false))
        assertEquals("\u0018", transformTerminalCodePoint('x'.code, ctrl = true, alt = false, shift = false))
        assertEquals("\u0003", transformTerminalCodePoint('C'.code, ctrl = true, alt = false, shift = false))
    }

    @Test
    fun `ctrl shifted aliases follow terminal conventions`() {
        assertEquals("\u0000", transformTerminalCodePoint(' '.code, ctrl = true, alt = false, shift = false))
        assertEquals("\u001b", transformTerminalCodePoint('3'.code, ctrl = true, alt = false, shift = false))
        assertEquals("\u001f", transformTerminalCodePoint('/'.code, ctrl = true, alt = false, shift = false))
        assertEquals("\u007f", transformTerminalCodePoint('8'.code, ctrl = true, alt = false, shift = false))
    }

    @Test
    fun `shift and alt compose with ctrl`() {
        assertEquals("\u0018", transformTerminalCodePoint('x'.code, ctrl = true, alt = false, shift = true))
        assertEquals("\u001bx", transformTerminalCodePoint('x'.code, ctrl = false, alt = true, shift = false))
        assertEquals("\u001b\u0003", transformTerminalCodePoint('c'.code, ctrl = true, alt = true, shift = false))
    }
}
