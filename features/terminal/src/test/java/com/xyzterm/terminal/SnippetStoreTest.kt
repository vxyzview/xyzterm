package com.xyzterm.terminal

import java.util.Date
import java.util.TimeZone
import org.junit.Assert.assertEquals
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
            assertEquals("cd '/home' && echo 'hi' # '2023-11-14 22:13'", expanded)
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
        assertEquals("cd ''", SnippetStore.expand("cd \$CWD", null, null, date))
    }

    @Test
    fun `expanded values cannot run extra commands`() {
        // The snippet appends a newline and runs: a clipboard with a separator
        // or a newline must stay one argument.
        assertEquals(
            "echo 'x; rm -rf ~'",
            SnippetStore.expand("echo \$CLIP", null, "x; rm -rf ~", date),
        )
        assertEquals("echo 'a\nb'", SnippetStore.expand("echo \$CLIP", null, "a\nb", date))
        // Embedded single quotes are escaped the POSIX way.
        assertEquals("echo 'it'\\''s'", SnippetStore.expand("echo \$CLIP", null, "it's", date))
    }
}
