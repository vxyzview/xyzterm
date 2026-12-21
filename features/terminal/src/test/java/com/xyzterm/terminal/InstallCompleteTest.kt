package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class InstallCompleteTest {
    @Test
    fun `edited config file with changed size still counts as complete`() {
        val root = Files.createTempDirectory("rootfs-complete").toFile()
        try {
            val config = File(root, "pacman.conf")
            config.writeText("this file is longer than the manifest says")
            val manifest =
                RootfsManifest(
                    bytes = 100,
                    entries = listOf(RootfsEntry("pacman.conf", "f", 0b100000000, 4L, null)),
                )
            assertTrue(RootfsInstaller.isInstallComplete(root, manifest))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `a marked tree is healed in place, never wiped`() {
        val root = Files.createTempDirectory("rootfs-marked").toFile()
        try {
            val marker = File(root.parentFile, ".terminal_setup_ok_test").apply { createNewFile() }
            try {
                // One manifest file is gone, but the marker proves it was installed: keep apt state.
                assertFalse(RootfsInstaller.shouldReplaceRootfs(root, marker))
            } finally {
                marker.delete()
            }
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `an unmarked tree is replaced`() {
        val root = Files.createTempDirectory("rootfs-unmarked").toFile()
        try {
            assertTrue(RootfsInstaller.shouldReplaceRootfs(root, File(root.parentFile, ".missing-marker")))
        } finally {
            root.deleteRecursively()
        }
    }
}
