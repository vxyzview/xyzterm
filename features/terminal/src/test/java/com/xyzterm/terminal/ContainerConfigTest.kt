package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ContainerConfigTest {

    private fun tempRoot(): File =
        Files.createTempDirectory("rootfs").toFile().also { File(it, "etc").mkdirs() }

    @Test
    fun seedsMissingFilesAndKeepsAnExistingResolverWhenOffline() {
        val root = tempRoot()
        try {
            RootfsInstaller.ensureContainerConfig(root)
            assertTrue(File(root, "tmp").isDirectory)
            assertTrue(File(root, "etc/hosts").isFile)
            // No ConnectivityManager in unit tests: fallback resolver only when the file is missing.
            assertEquals("nameserver 8.8.8.8\nnameserver 8.8.4.4\n", File(root, "etc/resolv.conf").readText())

            val custom = "nameserver 9.9.9.9\n"
            File(root, "etc/resolv.conf").writeText(custom)
            RootfsInstaller.ensureContainerConfig(root)
            assertEquals(custom, File(root, "etc/resolv.conf").readText())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun skipsARootfsThatIsNotInstalled() {
        val root = Files.createTempDirectory("rootfs").toFile()
        try {
            RootfsInstaller.ensureContainerConfig(root)
            assertFalse(File(root, "tmp").exists())
            assertFalse(File(root, "etc/hosts").exists())
        } finally {
            root.deleteRecursively()
        }
    }
}
