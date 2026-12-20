package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Test

class MkSessionCommandLineTest {
    @Test
    fun `quotes each word and joins them`() {
        assertEquals(
            "'/bin/sandbox' 'ssh' 'user@host'",
            MkSession.sandboxCommandLine("/bin/sandbox", "ssh", "user@host"),
        )
    }

    @Test
    fun `an embedded single quote survives the shell`() {
        assertEquals("'echo' 'it'\\''s'", MkSession.sandboxCommandLine("echo", "it's"))
    }
}
