package com.xyzterm.terminal

import java.util.Date
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SnippetStoreTest {
    private val date = Date(1_700_000_000_000L)

    @Test
    fun `variables expand at insertion time`() {
        // $DATE formats in the device timezone; pin it so the assertion is not machine-dependent.
        val previous = TimeZone.getDefault()
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
        try {
            val expanded = SnippetStore.expand("cd \$CWD && echo \$CLIP # \$DATE", "/home", "hi", date)
            assertEquals("cd /home && echo hi # 2023-11-14 22:13", expanded)
        } finally {
            TimeZone.setDefault(previous)
        }
    }

    @Test
    fun `unknown variables stay untouched`() {
        assertEquals("echo \$HOME", SnippetStore.expand("echo \$HOME", "/", null, date))
    }

    @Test
    fun `missing values expand to empty text`() {
        assertEquals("cd ", SnippetStore.expand("cd \$CWD", null, null, date))
    }

    @Test
    fun `control characters in values cannot inject a command`() {
        assertEquals("echo ab", SnippetStore.expand("echo \$CLIP", "/", "a\nb", date))
        assertEquals("echo /homex", SnippetStore.expand("echo \$CWD", "/home\nx", null, date))
    }

    @Test
    fun `a clipboard containing the date marker is not rewritten`() {
        val previous = TimeZone.getDefault()
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
        try {
            assertEquals(
                "echo \$DATE # 2023-11-14 22:13",
                SnippetStore.expand("echo \$CLIP # \$DATE", "/", "\$DATE", date),
            )
        } finally {
            TimeZone.setDefault(previous)
        }
    }

    @Test
    fun `only plain expanded values are auto-run`() {
        assertTrue(SnippetStore.isSafeToAutoRun("/home/user/project", "ls"))
        // Anything the shell parses stops the auto-enter: the user reviews first.
        assertFalse(SnippetStore.isSafeToAutoRun("/home", "x; rm -rf ~"))
        assertFalse(SnippetStore.isSafeToAutoRun("/home", "a\nb"))
        assertFalse(SnippetStore.isSafeToAutoRun("/home/my dir", null))
        assertFalse(SnippetStore.isSafeToAutoRun("it's", null))
        assertFalse(SnippetStore.isSafeToAutoRun(null, "\$(reboot)"))
    }

    @Test
    fun `a marker inserted by cwd is not expanded again`() {
        assertEquals("cd /home/\$CLIP", SnippetStore.expand("cd \$CWD", "/home/\$CLIP", "x", date))
    }

    @Test
    fun `unused clipboard and cwd values do not block auto-run`() {
        assertTrue(SnippetStore.canAutoRun("pwd", "/home/my dir", "hello world"))
    }

    @Test
    fun `referenced unsafe values block auto-run`() {
        assertFalse(SnippetStore.canAutoRun("cd \$CWD", "/home/my dir", null))
        assertFalse(SnippetStore.canAutoRun("echo \$CLIP", "/home", "a b"))
        assertFalse(SnippetStore.canAutoRun("echo \$CLIP", "/home", null))
        assertFalse(SnippetStore.canAutoRun("cd \$CWD", "/", null))
    }

    @Test
    fun `referenced safe values allow auto-run`() {
        assertTrue(SnippetStore.canAutoRun("cd \$CWD", "/home/user", null))
        assertTrue(SnippetStore.canAutoRun("echo \$CLIP", "/home", "token"))
    }
}
