package com.xyzterm.terminal.virtualkeys

import org.junit.Assert.assertEquals
import org.junit.Test

class VirtualKeyBytesTest {
    @Test
    fun `named keys map to terminal sequences`() {
        assertEquals("\u001B[A", virtualKeyBytes("UP"))
        assertEquals("\u0009", virtualKeyBytes("TAB"))
        assertEquals("\u007F", virtualKeyBytes("BKSP"))
    }

    @Test
    fun `plain keys are not split on spaces`() {
        assertEquals("ls -la", virtualKeyBytes("ls -la"))
    }

    @Test
    fun `sticky ctrl turns one key into its control code`() {
        assertEquals("\u0003", virtualKeyBytes("c", ctrl = true))
        assertEquals("\u0004", virtualKeyBytes("d", ctrl = true))
        assertEquals("\u0018", virtualKeyBytes("x", ctrl = true))
        assertEquals("\u001f", virtualKeyBytes("/", ctrl = true))
    }

    @Test
    fun `modifiers do not corrupt arrow sequences`() {
        assertEquals("\u001B[A", virtualKeyBytes("UP", ctrl = true))
    }

    @Test
    fun `macro sends each key and ctrl applies to the next one only`() {
        assertEquals("\u0003d", virtualKeyBytes("CTRL c d", isMacro = true))
    }

    @Test
    fun `alt prefixes escape and shift uppercases`() {
        assertEquals("\u001Bx", virtualKeyBytes("x", alt = true))
        assertEquals("C", virtualKeyBytes("c", shift = true))
    }
}
