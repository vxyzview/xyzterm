package com.xyzterm.terminal

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class RootfsCopyTest {
    private fun tempDir(): File = Files.createTempDirectory("rootfs-copy").toFile().apply { deleteOnExit() }

    @Test
    fun `every entry is written once and counted`() = runBlocking {
        val dir = tempDir()
        val entries = (1..20).map { i -> RootfsWrite(File(dir, "f$i"), ByteArray(i * 100) { b -> b.toByte() }, 0, 1) }
        val result = copyRootfsEntries(2, 4, chmod = { _, _ -> }) { emit -> entries.forEach { emit(it) } }
        assertNull(result.error)
        assertEquals(entries.sumOf { it.data.size.toLong() }, result.copied)
        entries.forEach { assertEquals(it.data.toList(), it.target.readBytes().toList()) }
    }

    @Test
    fun `the mode is applied to files that asked for one`() = runBlocking {
        val dir = tempDir()
        val modes = mutableListOf<Pair<String, Int>>()
        val result =
            copyRootfsEntries(1, 4, chmod = { file, mode -> synchronized(modes) { modes += file.name to mode } }) { emit
                ->
                emit(RootfsWrite(File(dir, "a"), byteArrayOf(1), 493, 0)) // 0755
                emit(RootfsWrite(File(dir, "b"), byteArrayOf(2), 0, 0))
            }
        assertNull(result.error)
        assertEquals(listOf("a" to 493), modes)
    }

    @Test
    fun `an entry larger than the budget does not deadlock`() = runBlocking {
        val dir = tempDir()
        val big = RootfsWrite(File(dir, "big"), ByteArray(100) { 7 }, 0, 99)
        val result =
            kotlinx.coroutines.withTimeout(5_000) { copyRootfsEntries(1, 4, chmod = { _, _ -> }) { emit -> emit(big) } }
        assertNull(result.error)
        assertEquals(100L, result.copied)
    }

    @Test
    fun `a streamed entry is written and counted without buffering`() = runBlocking {
        val dir = tempDir()
        val pending = kotlinx.coroutines.CompletableDeferred<Unit>()
        val target = File(dir, "streamed")
        val payload = byteArrayOf(1, 2, 3, 4, 5)
        val result =
            copyRootfsEntries(1, 4, chmod = { _, _ -> }) { emit ->
                emit(
                    RootfsWrite(
                        target = target,
                        data = ByteArray(0),
                        mode = 0,
                        permits = 0,
                        stream = { out -> out.write(payload) },
                        byteCount = payload.size.toLong(),
                        done = pending,
                    ),
                )
                pending.await()
            }
        assertNull(result.error)
        assertEquals(payload.size.toLong(), result.copied)
        assertEquals(payload.toList(), target.readBytes().toList())
    }

    @Test
    fun `a write failure is reported and does not block the producer`() = runBlocking {
        val dir = tempDir()
        val bad = File(dir, "missing/dir/file")
        val good = File(dir, "good")
        val result =
            copyRootfsEntries(1, 4, chmod = { _, _ -> }) { emit ->
                emit(RootfsWrite(bad, byteArrayOf(1), 0, 0))
                emit(RootfsWrite(good, byteArrayOf(2), 0, 0))
            }
        assertNotNull(result.error)
        // The remaining entries are still consumed, so a producer never deadlocks.
        assertEquals(listOf<Byte>(2), good.readBytes().toList())
    }

    private fun zipStream(name: String, payload: ByteArray): ZipInputStream {
        val bytes =
            ByteArrayOutputStream().use { out ->
                ZipOutputStream(out).use { zip ->
                    zip.putNextEntry(ZipEntry(name))
                    zip.write(payload)
                    zip.closeEntry()
                }
                out.toByteArray()
            }
        return ZipInputStream(ByteArrayInputStream(bytes))
    }

    @Test
    fun `reading up to a limit keeps the rest of the entry in the stream`() {
        val payload = ByteArray(10) { it.toByte() }
        val zip = zipStream("f", payload)
        try {
            assertNotNull(zip.nextEntry)
            assertEquals(listOf<Byte>(0, 1, 2, 3), zip.readEntryUpTo(4, ByteArray(16)).toList())
            assertEquals(listOf<Byte>(4, 5, 6, 7, 8, 9), zip.readBytes().toList())
        } finally {
            zip.close()
        }
    }

    @Test
    fun `reading up to a larger limit returns the whole small entry`() {
        val payload = ByteArray(5) { (it + 1).toByte() }
        val zip = zipStream("f", payload)
        try {
            assertNotNull(zip.nextEntry)
            assertEquals(payload.toList(), zip.readEntryUpTo(16, ByteArray(16)).toList())
        } finally {
            zip.close()
        }
    }
}
