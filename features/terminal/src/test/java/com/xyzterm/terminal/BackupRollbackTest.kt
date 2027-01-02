package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupRollbackTest {
    @Test
    fun `failed second swap puts the exact old sandbox back`() {
        val root = Files.createTempDirectory("backup-rollback").toFile()
        try {
            val old = File(root, "sandbox.old")
            assertTrue(old.mkdir())
            File(old, "old-marker").writeText("old")
            val target = File(root, "sandbox")
            assertTrue(target.mkdir())
            File(target, "new-marker").writeText("new")

            val restored = restoreRollback(target, old)

            assertTrue(restored)
            assertTrue(File(target, "old-marker").isFile)
            assertFalse(File(target, "new-marker").exists())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `rollback leftovers are pruned only while the live tree exists`() {
        val root = Files.createTempDirectory("backup-prune").toFile()
        try {
            val target = File(root, "sandbox").apply { mkdir() }
            val old = File(root, "sandbox.old").apply { mkdir() }
            val older = File(root, "sandbox.old-1").apply { mkdir() }
            File(old, "file").writeText("old")
            File(older, "file").writeText("older")

            // Without the live target, a leftover may be the only recoverable copy.
            val orphan = File(root, "home.old").apply { mkdir() }
            TerminalBackup.pruneOldBackups(File(root, "home"))
            assertTrue(orphan.exists())

            TerminalBackup.pruneOldBackups(target)
            assertFalse(old.exists())
            assertFalse(older.exists())
            assertTrue(target.exists())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun `only rollback leftovers older than the cutoff are pruned`() {
        val root = Files.createTempDirectory("backup-prune-age").toFile()
        try {
            val target = File(root, "sandbox").apply { mkdir() }
            val old = File(root, "sandbox.old").apply { mkdir() }
            val fresh = File(root, "sandbox.old-1").apply { mkdir() }
            val cutoff = System.currentTimeMillis() - 60_000L
            assertTrue(old.setLastModified(cutoff - 1_000L))
            assertTrue(fresh.setLastModified(System.currentTimeMillis()))

            TerminalBackup.pruneOldBackups(target, cutoff)

            assertFalse(old.exists())
            assertTrue(fresh.exists())
        } finally {
            root.deleteRecursively()
        }
    }
}
