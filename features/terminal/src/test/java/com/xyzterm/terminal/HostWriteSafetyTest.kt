package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HostWriteSafetyTest {
    @Test
    fun `a symlink at the target is removed instead of followed`() {
        val root = Files.createTempDirectory("rootfs-write").toFile()
        val outside = Files.createTempDirectory("outside-write").toFile()
        try {
            val outsideFile = File(outside, "notes.txt").apply { writeText("keep") }
            val target = File(root, "usr/bin/x").apply { parentFile!!.mkdirs() }
            Files.createSymbolicLink(target.toPath(), outsideFile.toPath())

            assertTrue(RootfsInstaller.prepareHostWrite(target, root))
            assertFalse(Files.isSymbolicLink(target.toPath()))
            assertFalse(target.exists())
            assertTrue(outsideFile.exists())
            assertEquals("keep", outsideFile.readText())
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }

    @Test
    fun `a parent symlink outside the root is refused`() {
        val root = Files.createTempDirectory("rootfs-write").toFile()
        val outside = Files.createTempDirectory("outside-write").toFile()
        try {
            Files.createSymbolicLink(File(root, "usr").toPath(), outside.toPath())

            assertFalse(RootfsInstaller.prepareHostWrite(File(root, "usr/x"), root))
            assertFalse(File(outside, "x").exists())
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }
}
