package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupLayoutTest {
    @Test
    fun `sandbox and home root means current layout`() {
        assertEquals(BackupLayout.V2_SANDBOX_HOME, detectBackupLayout(listOf("sandbox", "home")))
    }

    @Test
    fun `sandbox child entry also means current layout`() {
        assertEquals(BackupLayout.V2_SANDBOX_HOME, detectBackupLayout(listOf("sandbox/etc", "home")))
    }

    @Test
    fun `top level sandbox without home is the old layout`() {
        assertEquals(BackupLayout.V1_ROOT, detectBackupLayout(listOf("sandbox", "etc", "usr")))
    }

    @Test
    fun `file named sandbox without home is the old layout`() {
        assertEquals(BackupLayout.V1_ROOT, detectBackupLayout(listOf("sandbox")))
    }

    @Test
    fun `home without sandbox is the old layout`() {
        assertEquals(BackupLayout.V1_ROOT, detectBackupLayout(listOf("home", "etc")))
    }

    @Test
    fun `archive without sandbox entry is the old layout`() {
        assertEquals(BackupLayout.V1_ROOT, detectBackupLayout(listOf("etc", "usr", "home")))
    }

    @Test
    fun `empty archive is the old layout`() {
        assertEquals(BackupLayout.V1_ROOT, detectBackupLayout(emptyList()))
    }

    @Test
    fun `home with entries is still detected as current layout`() {
        assertEquals(BackupLayout.V2_SANDBOX_HOME, detectBackupLayout(listOf("sandbox", "home/user")))
    }

    @Test
    fun `metadata symlinks are never followed by host side restore code`() {
        assertTrue(isUnsafeBackupLink("backup-meta-x/settings.json", "/sdcard/settings.json"))
        assertTrue(isUnsafeBackupLink("backup-meta-x", "/etc"))
        assertFalse(isUnsafeBackupLink("sandbox/usr/lib/x", "/dev/null"))
        assertFalse(isUnsafeBackupLink("sandbox/usr/bin", "../lib"))
    }

    @Test
    fun `an unrelated archive is not a backup`() {
        // No rootfs at the root, no home tree: restoring it as V1 would replace
        // the installed rootfs with nothing.
        assertEquals(
            RestoreKind.NOT_A_BACKUP,
            classifyRestore(
                topLevelEntries = emptyList(),
                isRootfsAtRoot = false,
                sandboxEntryIsDirectory = false,
                homeEntryIsDirectory = false,
                sandboxEntryExists = false,
                hasPackageManifest = false,
            ),
        )
    }

    @Test
    fun `a home-only archive without the manifest is not a backup`() {
        assertEquals(
            RestoreKind.NOT_A_BACKUP,
            classifyRestore(
                topLevelEntries = listOf("home", "home/user"),
                isRootfsAtRoot = false,
                sandboxEntryIsDirectory = false,
                homeEntryIsDirectory = true,
                sandboxEntryExists = false,
                hasPackageManifest = false,
            ),
        )
    }

    @Test
    fun `a current archive whose sandbox is a file is not a backup`() {
        assertEquals(
            RestoreKind.NOT_A_BACKUP,
            classifyRestore(
                topLevelEntries = listOf("sandbox", "home"),
                isRootfsAtRoot = false,
                sandboxEntryIsDirectory = false,
                homeEntryIsDirectory = true,
                sandboxEntryExists = true,
                hasPackageManifest = false,
            ),
        )
    }

    @Test
    fun `the old layout is accepted only when it really is a rootfs`() {
        assertEquals(
            RestoreKind.V1_ROOTFS,
            classifyRestore(
                topLevelEntries = listOf("bin", "etc", "home"),
                isRootfsAtRoot = true,
                sandboxEntryIsDirectory = false,
                homeEntryIsDirectory = true,
                sandboxEntryExists = false,
                hasPackageManifest = false,
            ),
        )
    }

    @Test
    fun `a light archive restores only the home`() {
        assertEquals(
            RestoreKind.LIGHT,
            classifyRestore(
                topLevelEntries = listOf("home", "backup-meta-x"),
                isRootfsAtRoot = false,
                sandboxEntryIsDirectory = false,
                homeEntryIsDirectory = true,
                sandboxEntryExists = false,
                hasPackageManifest = true,
            ),
        )
    }

    @Test
    fun `a current archive restores sandbox and home`() {
        assertEquals(
            RestoreKind.V2_SANDBOX_HOME,
            classifyRestore(
                topLevelEntries = listOf("sandbox", "home"),
                isRootfsAtRoot = false,
                sandboxEntryIsDirectory = true,
                homeEntryIsDirectory = true,
                sandboxEntryExists = true,
                hasPackageManifest = false,
            ),
        )
    }

    @Test
    fun `symlink named sandbox is not a real directory`() {
        val root = Files.createTempDirectory("backup-layout").toFile()
        try {
            val real = File(root, "real")
            assertTrue(real.mkdir())
            val link = File(root, "sandbox")
            Files.createSymbolicLink(link.toPath(), real.toPath())
            assertTrue(isRealDirectory(real))
            assertFalse(isRealDirectory(link))
        } finally {
            root.deleteRecursively()
        }
    }
}
