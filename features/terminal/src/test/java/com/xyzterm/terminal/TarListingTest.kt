package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TarListingTest {
    private val names =
        listOf(
            "sandbox/etc/passwd",
            "sandbox/var/run",
            "sandbox/bin/bash",
            "sandbox/usr/bin/bash",
        )

    @Test
    fun `links are read from the verbose listing whatever the date format`() {
        val listing =
            """
            -rw-r--r-- 0/0        17 2026-12-19 12:00 sandbox/etc/passwd
            lrwxrwxrwx 0/0         0 2026-12-19 12:00 sandbox/var/run -> /run
            hrw-r--r-- 0/0         0 Dec 19  2025 sandbox/bin/bash link to sandbox/usr/bin/bash
            """
                .trimIndent()
        assertEquals(
            listOf(
                TarLink("sandbox/var/run", "/run", false),
                TarLink("sandbox/bin/bash", "sandbox/usr/bin/bash", true),
            ),
            tarLinks(listing, names),
        )
    }

    @Test
    fun `toybox link lines keep only the member name`() {
        // toybox tar -t prints "name -> target" for links; GNU prints the name only.
        val listing =
            """
            sandbox/var/spool/mail -> ../mail
            sandbox/etc/passwd
            """
                .trimIndent()
        assertEquals(listOf("sandbox/var/spool/mail", "sandbox/etc/passwd"), tarMemberNames(listing))
    }

    @Test
    fun `member names must stay inside the extraction root`() {
        assertEquals(
            "backup contains unsafe member names",
            unsafeArchiveReason(listOf("sandbox/../../shared_prefs/x.xml"), emptyList()),
        )
        assertEquals(
            "backup contains unsafe member names",
            unsafeArchiveReason(listOf("/data/local/x"), emptyList()),
        )
    }

    @Test
    fun `a member written through a link is rejected`() {
        // tar creates "a" as a symlink, then writes a/x through it.
        assertEquals(
            "backup writes through a link",
            unsafeArchiveReason(
                listOf("a", "a/x"),
                listOf(TarLink("a", "/sdcard", false)),
            ),
        )
    }

    @Test
    fun `an absolute link with nothing under it is allowed`() {
        // A normal rootfs: guest-absolute links are meant for proot, and no
        // member is ever written through them.
        assertNull(
            unsafeArchiveReason(
                listOf("sandbox/etc/mtab", "sandbox/etc/passwd"),
                listOf(TarLink("sandbox/etc/mtab", "/proc/mounts", false)),
            ),
        )
    }

    @Test
    fun `hard links must not escape or point at a link`() {
        assertEquals(
            "backup contains unsafe hard links",
            unsafeArchiveReason(
                listOf("sandbox/x"),
                listOf(TarLink("sandbox/x", "/sdcard/secret", true)),
            ),
        )
        assertEquals(
            "backup contains unsafe hard links",
            unsafeArchiveReason(
                listOf("a", "b"),
                listOf(TarLink("a", "/sdcard", false), TarLink("b", "a/file", true)),
            ),
        )
    }
}
