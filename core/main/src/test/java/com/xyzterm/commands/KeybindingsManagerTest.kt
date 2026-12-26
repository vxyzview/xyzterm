package com.xyzterm.commands

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class KeybindingsManagerTest {
    private val oldKey = KeyCombination(38, ctrl = true)
    private val newKey = KeyCombination(39, ctrl = true, shift = true)

    @Test
    fun `a custom bind replaces the command default`() {
        val merged =
            mergeKeybindings(
                defaults = listOf("global.settings" to oldKey, "global.docs" to KeyCombination(131)),
                custom = mapOf("global.settings" to newKey),
            )
        assertEquals("global.settings", merged[newKey])
        assertEquals("global.docs", merged[KeyCombination(131)])
        assertFalse(oldKey in merged)
    }

    @Test
    fun `a custom bind wins a tie with another command default`() {
        val merged =
            mergeKeybindings(
                defaults = listOf("a" to oldKey, "b" to oldKey),
                custom = mapOf("b" to oldKey),
            )
        assertEquals("b", merged[oldKey])
    }

    @Test
    fun `corrupt json parses as an empty map`() {
        assertEquals(emptyMap<String, KeyCombination>(), parseKeybindings("not json"))
    }

    @Test
    fun `keybindings round trip through json`() {
        val bindings = mapOf("global.settings" to newKey)
        assertEquals(bindings, parseKeybindings(encodeKeybindings(bindings)))
    }
}
