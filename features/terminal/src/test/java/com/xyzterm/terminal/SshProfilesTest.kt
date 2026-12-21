package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
    fun `one entry with a missing field keeps the usable entry`() {
        val decoded =
            decodeSshProfiles(
                """[{"name":"old","user":"root","host":"h"},{"name":"ok","user":"u","host":"h2","port":"22"}]""",
            )
        // A missing port defaults to 22; a missing host would make the entry unusable and skip it.
        assertEquals(listOf("old", "ok"), decoded.map { it.name })
        assertEquals("22", decoded.first().port)
    }

    @Test
    fun `a non-object entry does not drop the others`() {
        val decoded = decodeSshProfiles("""[1,null,{"name":"ok","user":"u","host":"h","port":"22"}]""")
        assertEquals(listOf("ok"), decoded.map { it.name })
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

    @Test
    fun `hosts that ssh would read as options or a shell word are rejected`() {
        assertFalse(isValidSshHost("-oProxyCommand=id"))
        assertFalse(isValidSshHost("example.com; id"))
        assertFalse(isValidSshHost("two words"))
        assertTrue(isValidSshHost("example.com"))
        assertTrue(isValidSshHost("fe80::1%wlan0"))
    }

    @Test
    fun `profiles with shell syntax in host, user or port are dropped on decode`() {
        val dollar = 36.toChar()
        val json =
            """[
                {"name":"a","user":"u","host":"h; rm -rf /","port":"22"},
                {"name":"b","user":"u","host":"-oProxyCommand=id","port":"22"},
                {"name":"c","user":"u${dollar}(id)","host":"h","port":"22"},
                {"name":"d","user":"u","host":"h","port":"22; id"},
                {"name":"ok","user":"root","host":"example.com","port":"2222"}
            ]"""
        assertEquals(listOf("ok"), decodeSshProfiles(json).map { it.name })
    }
}
