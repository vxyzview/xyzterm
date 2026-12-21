package com.xyzterm.terminal

import java.io.ByteArrayInputStream
import java.util.zip.GZIPInputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TarArchiveTest {
    /** A minimal ustar header block, checksum included. */
    private fun header(
        name: String,
        type: Char = '0',
        size: Int = 0,
        link: String = "",
        prefix: String = "",
        sizeField: ByteArray? = null,
    ): ByteArray {
        val block = ByteArray(512)
        name.toByteArray().copyInto(block, 0, 0, minOf(100, name.length))
        octal(block, 100, 8, 0b110100100)
        octal(block, 108, 8, 0)
        octal(block, 116, 8, 0)
        octal(block, 124, 12, size.toLong())
        sizeField?.copyInto(block, 124)
        octal(block, 136, 12, 0)
        block[156] = type.code.toByte()
        link.toByteArray().copyInto(block, 157, 0, minOf(100, link.length))
        "ustar".toByteArray().copyInto(block, 257)
        block[262] = 0
        "00".toByteArray().copyInto(block, 263)
        prefix.toByteArray().copyInto(block, 345, 0, minOf(155, prefix.length))
        for (i in 148..155) block[i] = ' '.code.toByte()
        var sum = 0
        for (b in block) sum += b.toInt() and 0xFF
        val check = "%06o".format(sum) + "\u0000 "
        check.toByteArray().copyInto(block, 148)
        return block
    }

    private fun octal(block: ByteArray, offset: Int, length: Int, value: Long) {
        val text = "%0${length - 1}o".format(value)
        text.toByteArray().copyInto(block, offset)
    }

    private fun entry(
        name: String,
        type: Char = '0',
        link: String = "",
        data: String = "",
        prefix: String = "",
        sizeField: ByteArray? = null,
    ): ByteArray {
        val body = data.toByteArray()
        val padding = ByteArray((512 - body.size % 512) % 512)
        return header(name, type, body.size, link, prefix, sizeField) + body + padding
    }

    private fun tar(vararg entries: ByteArray): ByteArray = entries.reduce(ByteArray::plus) + ByteArray(1024)

    private fun members(bytes: ByteArray): List<TarMember>? = readTarMembers(ByteArrayInputStream(bytes))

    private fun resourceMembers(name: String): List<TarMember>? =
        javaClass.getResourceAsStream("/tar/$name")!!.use { raw ->
            GZIPInputStream(raw).use { readTarMembers(it) }
        }

    @Test
    fun `a real gnu tar archive parses and is safe`() {
        val members = resourceMembers("gnu.tar.gz")!!
        assertTrue(members.any { it.name.endsWith("/file.txt") && it.name.length > 100 })
        // A literal file name that looks like a link: only the header knows it is not one.
        assertTrue(members.any { it.name == "./x -> y" && it.type == '0' })
        assertTrue(members.any { it.type == '2' && it.linkName == "/usr/lib/python3/dist-packages" })
        assertTrue(members.any { it.type == '1' && it.linkName != null })
        assertNull(unsafeArchiveReason(members))
    }

    @Test
    fun `a real pax tar archive parses and is safe`() {
        val members = resourceMembers("pax.tar.gz")!!
        assertTrue(members.any { it.name.endsWith("/file.txt") && it.name.length > 100 })
        assertTrue(members.any { it.name == "./x -> y" && it.type == '0' })
        assertNull(unsafeArchiveReason(members))
    }

    @Test
    fun `a member written through a link is rejected`() {
        // tar creates "a -> b" as a symlink, then writes a member whose parent is that link.
        assertEquals(
            "backup writes through a link",
            unsafeArchiveReason(
                members(
                    tar(
                        entry("a -> b", type = '2', link = "/target"),
                        entry("a -> b/x"),
                    ),
                )!!,
            ),
        )
        // Overwriting the link itself: extractors that do not unlink first write to its target.
        assertEquals(
            "backup writes through a link",
            unsafeArchiveReason(
                members(
                    tar(
                        entry("a", type = '2', link = "/target"),
                        entry("a"),
                    ),
                )!!,
            ),
        )
    }

    @Test
    fun `member names must stay inside the extraction root`() {
        assertEquals(
            "backup contains unsafe member names",
            unsafeArchiveReason(members(tar(entry("sandbox/../../shared_prefs/x.xml")))!!),
        )
        assertEquals(
            "backup contains unsafe member names",
            unsafeArchiveReason(members(tar(entry("/data/local/x")))!!),
        )
    }

    @Test
    fun `an absolute link with nothing under it is allowed`() {
        assertNull(
            unsafeArchiveReason(
                members(
                    tar(
                        entry("sandbox/etc/mtab", type = '2', link = "/proc/mounts"),
                        entry("sandbox/etc/passwd"),
                    ),
                )!!,
            ),
        )
    }

    @Test
    fun `hard links must not escape or point at a link`() {
        assertEquals(
            "backup contains unsafe hard links",
            unsafeArchiveReason(members(tar(entry("sandbox/x", type = '1', link = "/sdcard/secret")))!!),
        )
        assertEquals(
            "backup contains unsafe hard links",
            unsafeArchiveReason(
                members(
                    tar(
                        entry("a", type = '2', link = "/sdcard"),
                        entry("b", type = '1', link = "a/file"),
                    ),
                )!!,
            ),
        )
    }

    @Test
    fun `a prefix field is joined to the name`() {
        val parsed = members(tar(entry("short", prefix = "deep/dir")))!!
        assertEquals("deep/dir/short", parsed.single().name)
    }

    @Test
    fun `a GNU long name entry renames the next member`() {
        val longName = "sandbox/" + "x".repeat(200)
        val parsed =
            members(tar(entry("././@LongLink", type = 'L', data = "$longName\u0000"), entry("sandbox/truncated")))!!
        assertEquals(longName, parsed.single().name)
    }

    @Test
    fun `a PAX path record renames the next member`() {
        val longName = "sandbox/" + "y".repeat(200)
        val record = "path=$longName\n"
        val pax = "${record.length + record.length.toString().length + 1} $record"
        val parsed = members(tar(entry("PaxHeader", type = 'x', data = pax), entry("sandbox/truncated")))!!
        assertEquals(longName, parsed.single().name)
    }

    @Test
    fun `base-256 sizes are read`() {
        // GNU tar writes huge sizes as base-256: high bit set, big-endian value.
        val sizeField =
            ByteArray(12).apply {
                this[0] = 0x80.toByte()
                this[10] = 0x01
                this[11] = 0x2c
            }
        val members = members(tar(entry("big", data = "z".repeat(300), sizeField = sizeField)))!!
        assertEquals(1, members.size)
    }

    @Test
    fun `a malformed archive reads as null`() {
        val bad = tar(entry("a")).also { it[0] = 'X'.code.toByte() }
        assertNull(members(bad))
        assertNull(members(ByteArray(300)))
        assertNull(members(ByteArray(0)))
    }
}
