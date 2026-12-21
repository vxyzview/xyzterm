package com.xyzterm

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The containment check is the security boundary of the exported DocumentProvider. */
class DocumentProviderContainmentTest {
    @Test
    fun `descendants are contained and sibling prefixes are not`() {
        val root = Files.createTempDirectory("home").toFile()
        try {
            assertTrue(isContained(root, root))
            assertTrue(isContained(root, File(root, "a/b")))
            assertFalse(isContained(root, File(root.parentFile, "${root.name}XYZ")))
            assertFalse(isContained(root, File("/data/local/x")))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `dot dot is resolved before the check`() {
        val root = Files.createTempDirectory("home").toFile()
        try {
            assertFalse(isContained(root, File(root, "../elsewhere")))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `a symlink pointing out is not contained`() {
        val root = Files.createTempDirectory("home").toFile()
        val outside = Files.createTempDirectory("outside").toFile()
        try {
            Files.createSymbolicLink(File(root, "link").toPath(), outside.toPath())
            assertFalse(isContained(root, File(root, "link/secret")))
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }
}
