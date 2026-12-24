package com.xyzterm.exec

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class EngineBindingsTest {
    @Test
    fun bindSpecsAlwaysNameASourceAndADestination() {
        val base = Files.createTempDirectory("engine-bind").toFile()
        try {
            val dir = File(base, "shared").apply { mkdir() }
            val file = File(base, "file").apply { writeText("x") }
            val args = mutableListOf<String>()
            listOf(Binding(dir.absolutePath), Binding(dir.absolutePath, "/mnt/shared"), Binding(file.absolutePath))
                .attachTo(args)

            assertEquals(
                listOf(
                    "-b",
                    "${dir.absolutePath}:${dir.absolutePath}",
                    "-b",
                    "${dir.absolutePath}:/mnt/shared",
                ),
                args,
            )
        } finally {
            base.deleteRecursively()
        }
    }

    @Test
    fun aBindDestinationMapsToItsHostSource() {
        val base = Files.createTempDirectory("engine-cwd").toFile()
        try {
            val root = File(base, "rootfs").apply { mkdir() }
            val home = File(base, "home").apply { mkdir() }
            val bindings = listOf(Binding(home.absolutePath, "/home"))

            assertEquals(home.canonicalFile, guestDirectoryOnHost(root, "/home", bindings))
        } finally {
            base.deleteRecursively()
        }
    }

    @Test
    fun aGuestDirectoryNotCoveredByABindResolvesInsideTheRootfs() {
        val base = Files.createTempDirectory("engine-cwd").toFile()
        try {
            val root = File(base, "rootfs").apply { mkdir() }
            val etc = File(root, "etc").apply { mkdir() }
            val bindings = listOf(Binding("/nonexistent-xyzterm-home", "/home"))

            assertEquals(etc.canonicalFile, guestDirectoryOnHost(root, "/etc", bindings))
        } finally {
            base.deleteRecursively()
        }
    }

    @Test
    fun aMissingOrEscapingWorkingDirectoryFallsBackToTheRootfs() {
        val base = Files.createTempDirectory("engine-cwd").toFile()
        try {
            val root = File(base, "rootfs").apply { mkdir() }
            val bindings = emptyList<Binding>()

            assertEquals(root.canonicalFile, guestDirectoryOnHost(root, "/does-not-exist", bindings))
            assertEquals(root.canonicalFile, guestDirectoryOnHost(root, "/../../..", bindings))
            assertTrue(guestDirectoryOnHost(root, null, bindings) == root)
        } finally {
            base.deleteRecursively()
        }
    }
}
