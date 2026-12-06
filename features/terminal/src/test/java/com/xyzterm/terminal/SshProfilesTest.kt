package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SshProfilesTest {
    private val profile = SshProfile(name = "box", user = "root", host = "192.168.1.10", port = "2222")

    @Test
    fun `profiles round trip through json`() {
        assertEquals(listOf(profile), decodeSshProfiles(encodeSshProfiles(listOf(profile))))
    }

    @Test
    fun `malformed json decodes to an empty list`() {
        assertEquals(emptyList<SshProfile>(), decodeSshProfiles("not json"))
    }

    @Test
    fun `entries without a host are skipped and a missing port defaults to 22`() {
        val decoded =
            decodeSshProfiles(
                """[{"name":"a","user":"u","host":"","port":"1"},{"name":"b","user":"u","host":"h","port":""}]""",
            )
        assertEquals(1, decoded.size)
        assertEquals("22", decoded.single().port)
    }

    @Test
    fun `args omit the default port and keep custom ones`() {
        assertEquals(listOf("root@h"), sshArgs(SshProfile("", "root", "h", "22")))
        assertEquals(listOf("-p", "2222", "root@h"), sshArgs(SshProfile("", "root", "h", "2222")))
        assertEquals(listOf("h"), sshArgs(SshProfile("", "", "h", "")))
    }

    @Test
    fun `session id only contains session-name characters`() {
        val id = sshSessionId(SshProfile("", "me", "user@example.com", "22"))
        assertTrue(id, id.matches(Regex("[A-Za-z0-9._-]+")))
    }
}
