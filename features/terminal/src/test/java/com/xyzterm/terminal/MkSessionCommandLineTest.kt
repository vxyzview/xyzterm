package com.xyzterm.terminal

import com.xyzterm.exec.TerminalCommand
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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

    @Test
    fun `sandboxed commands stay quoted for both shells`() {
        val launch =
            MkSession.shellLaunchFor(
                TerminalCommand(exe = "echo", args = arrayOf("hello world"), id = "x"),
                "/bin/sandbox",
                sandbox = true,
            )
        assertEquals("/system/bin/sh", launch.shell)
        assertArrayEquals(
            arrayOf("-c", MkSession.launcherCommandLine("/bin/sandbox", "echo", arrayOf("hello world"))),
            launch.args,
        )
    }

    @Test
    fun `non-sandbox commands receive their arguments unchanged`() {
        val launch =
            MkSession.shellLaunchFor(
                TerminalCommand(sandbox = false, exe = "ssh", args = arrayOf("user@host"), id = "ssh"),
                "/bin/sandbox",
                sandbox = true,
            )
        assertEquals("ssh", launch.shell)
        assertArrayEquals(arrayOf("user@host"), launch.args)
    }

    @Test
    fun `interactive sessions use the sandbox only when enabled`() {
        val sandboxed = MkSession.shellLaunchFor(null, "/bin/sandbox", sandbox = true)
        assertEquals("/system/bin/sh", sandboxed.shell)
        assertArrayEquals(arrayOf("-c", "/bin/sandbox"), sandboxed.args)

        val failsafe = MkSession.shellLaunchFor(null, "/bin/sandbox", sandbox = false)
        assertEquals("/system/bin/sh", failsafe.shell)
        assertTrue(failsafe.args.isEmpty())
    }
}
