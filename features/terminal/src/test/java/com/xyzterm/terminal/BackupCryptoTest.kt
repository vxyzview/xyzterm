package com.xyzterm.terminal

import java.io.File
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupCryptoTest {
    @Test
    fun encrypted_backup_round_trips() {
        val dir =
            File.createTempFile("backup-crypto-", "").apply {
                delete()
                mkdirs()
            }
        val plain = File(dir, "plain.tar.gz").apply { writeBytes(byteArrayOf(1, 2, 3, 4, 5)) }
        val encrypted = File(dir, "backup.tar.gz.enc")
        val restored = File(dir, "restored.tar.gz")

        BackupCrypto.encrypt(plain, encrypted, "correct horse battery staple")
        assertTrue(BackupCrypto.isEncrypted(encrypted))
        BackupCrypto.decrypt(encrypted, restored, "correct horse battery staple")

        assertArrayEquals(plain.readBytes(), restored.readBytes())
        dir.deleteRecursively()
    }

    @Test
    fun legacy_120k_backup_is_still_readable() {
        val dir =
            File.createTempFile("backup-legacy-", "").apply {
                delete()
                mkdirs()
            }
        val salt = ByteArray(16) { it.toByte() }
        val iv = ByteArray(12) { it.toByte() }
        val payload = byteArrayOf(9, 8, 7, 6)
        val spec = javax.crypto.spec.PBEKeySpec("legacy".toCharArray(), salt, 120_000, 256)
        val raw = javax.crypto.SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).encoded
        val cipher =
            Cipher.getInstance("AES/GCM/NoPadding").apply {
                init(Cipher.ENCRYPT_MODE, javax.crypto.spec.SecretKeySpec(raw, "AES"), GCMParameterSpec(128, iv))
            }
        val legacy = File(dir, "legacy.tar.gz.enc")
        legacy.outputStream().use { out ->
            out.write("XYZTERM_ENC1".toByteArray())
            out.write(salt)
            out.write(iv)
            out.write(cipher.doFinal(payload))
        }
        val restored = File(dir, "restored")
        BackupCrypto.decrypt(legacy, restored, "legacy")
        assertArrayEquals(payload, restored.readBytes())
        dir.deleteRecursively()
    }

    @Test
    fun a_wrong_passphrase_fails_instead_of_returning_partial_plaintext() {
        val dir =
            File.createTempFile("backup-wrong-pass-", "").apply {
                delete()
                mkdirs()
            }
        try {
            val plain = File(dir, "plain.tar.gz").apply { writeBytes(byteArrayOf(1, 2, 3, 4, 5)) }
            val encrypted = File(dir, "backup.tar.gz.enc")
            BackupCrypto.encrypt(plain, encrypted, "right")
            // The GCM tag check must fail loudly: a CipherInputStream would return the garbage
            // as if it were the archive.
            val restored = File(dir, "restored.tar.gz")
            try {
                BackupCrypto.decrypt(encrypted, restored, "wrong")
                throw AssertionError("a wrong passphrase must throw")
            } catch (expected: javax.crypto.AEADBadTagException) {
                assertTrue(!restored.exists())
                assertTrue(dir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun a_truncated_backup_fails() {
        val dir =
            File.createTempFile("backup-truncated-", "").apply {
                delete()
                mkdirs()
            }
        try {
            val plain = File(dir, "plain.tar.gz").apply { writeBytes(ByteArray(4096) { it.toByte() }) }
            val encrypted = File(dir, "backup.tar.gz.enc")
            BackupCrypto.encrypt(plain, encrypted, "phrase")
            val cut =
                File(dir, "cut.tar.gz.enc").apply {
                    writeBytes(encrypted.readBytes().copyOf(encrypted.length().toInt() - 8))
                }
            try {
                BackupCrypto.decrypt(cut, File(dir, "restored"), "phrase")
                throw AssertionError("a truncated backup must throw")
            } catch (expected: javax.crypto.AEADBadTagException) {
                assertTrue(!File(dir, "restored").exists())
                assertTrue(dir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun an_interrupted_encryption_leaves_no_archive_under_the_final_name() {
        val dir =
            File.createTempFile("backup-interrupted-", "").apply {
                delete()
                mkdirs()
            }
        try {
            val partial = File(dir, "a.part").apply { writeText("half") }
            val target = File(dir, "terminal-backup-x.tar.gz.enc")
            val ok =
                TerminalBackup.encryptToTarget(partial, target, "phrase") { _, to, _ ->
                    to.writeText("truncated")
                    throw IllegalStateException("killed")
                }
            assertTrue(!ok)
            assertTrue(!target.exists())
            assertTrue(dir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun a_completed_encryption_lands_under_the_final_name() {
        val dir =
            File.createTempFile("backup-completed-", "").apply {
                delete()
                mkdirs()
            }
        try {
            val plain = File(dir, "a.tar.gz").apply { writeBytes(byteArrayOf(7, 8, 9)) }
            val target = File(dir, "terminal-backup-y.tar.gz.enc")
            assertTrue(TerminalBackup.encryptToTarget(plain, target, "phrase"))
            assertTrue(target.isFile)
            assertTrue(BackupCrypto.isEncrypted(target))
        } finally {
            dir.deleteRecursively()
        }
    }
}
