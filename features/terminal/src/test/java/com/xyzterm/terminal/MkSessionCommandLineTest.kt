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

    @Test
    fun `the guest command line is quoted for both shells`() {
        // sandbox.sh hands "$*" to the guest shell: the line must arrive as
        // one argument, with its own quoting intact. Verified with a real
        // sh + sandbox.sh stand-in: argc=1, arg=['echo' 'hello world'].
        assertEquals(
            "'/bin/sandbox' ''\\''echo'\\'' '\\''hello world'\\'''",
            MkSession.launcherCommandLine("/bin/sandbox", "echo", arrayOf("hello world")),
        )
    }
}
