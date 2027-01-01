package com.xyzterm.terminal

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ContainerConfigTest {

    private fun tempRoot(): File = Files.createTempDirectory("rootfs").toFile().also { File(it, "etc").mkdirs() }

    @Test
    fun rewritesTheStockSnapshotSourcesToOfficialDebianSuites() {
        val root = tempRoot()
        try {
            File(root, "etc/os-release").writeText("VERSION_CODENAME=trixie\n")
            File(root, "etc/apt").mkdirs()
            File(root, "etc/apt/sources.list")
                .writeText("deb https://snapshot.debian.org/archive/debian/20261224T000000Z stable main\n")

            RootfsInstaller.ensureContainerConfig(root)

            assertEquals(
                "deb https://deb.debian.org/debian trixie main contrib non-free non-free-firmware\n" +
                    "deb https://deb.debian.org/debian trixie-updates main contrib non-free non-free-firmware\n" +
                    "deb https://deb.debian.org/debian trixie-backports main contrib non-free non-free-firmware\n" +
                    "deb https://security.debian.org/debian-security trixie-security " +
                    "main contrib non-free non-free-firmware\n",
                File(root, "etc/apt/sources.list").readText(),
            )
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun leavesCustomAptSourcesUntouched() {
        val root = tempRoot()
        try {
            File(root, "etc/os-release").writeText("VERSION_CODENAME=trixie\n")
            File(root, "etc/apt").mkdirs()
            val custom =
                "deb https://deb.debian.org/debian trixie main\n" +
                    "deb https://snapshot.debian.org/archive/debian/20261224T000000Z stable main\n"
            File(root, "etc/apt/sources.list").writeText(custom)

            RootfsInstaller.ensureContainerConfig(root)

            assertEquals(custom, File(root, "etc/apt/sources.list").readText())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun healsTmpAndResolverWithoutTouchingHosts() {
        val root = tempRoot()
        try {
            RootfsInstaller.ensureContainerConfig(root)
            assertTrue(File(root, "tmp").isDirectory)
            // Spawn-time healing is limited to what tracks the device: no hosts/hostname churn.
            assertFalse(File(root, "etc/hosts").exists())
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
    fun replacesAPlantedTmpSymlinkInsteadOfFollowingIt() {
        val root = tempRoot()
        val outside = Files.createTempDirectory("outside").toFile()
        try {
            Files.createSymbolicLink(File(root, "tmp").toPath(), outside.toPath())
            RootfsInstaller.ensureContainerConfig(root)
            assertFalse(Files.isSymbolicLink(File(root, "tmp").toPath()))
            assertTrue(File(root, "tmp").isDirectory)
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }

    @Test
    fun healsTheBindTargetsAfterARestore() {
        val root = tempRoot()
        try {
            // A restore replaces the sandbox with an archive that excludes the bound host dirs;
            // without these xyzroot has no guest directory to bind the host tree into.
            RootfsInstaller.ensureContainerConfig(root)
            assertTrue(File(root, "dev").isDirectory)
            assertTrue(File(root, "proc").isDirectory)
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun skipsBindTargetsWhoseHostPathIsMissing() {
        val root = tempRoot()
        try {
            RootfsInstaller.ensureBindMountPoints(root, listOf("/nonexistent-xyzterm-mount"))
            assertFalse(File(root, "nonexistent-xyzterm-mount").exists())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun aPlantedSymlinkIsNotFollowedForABindTarget() {
        val root = tempRoot()
        val hostMount = Files.createTempDirectory("host").toFile().resolve("binds/evil").apply { mkdirs() }
        val outside = Files.createTempDirectory("outside").toFile()
        try {
            // The guest plants a link where the mount's parent should be; mkdirs must not run through it.
            val target = File(root, hostMount.absolutePath.trimStart('/'))
            target.parentFile!!.parentFile!!.mkdirs()
            Files.createSymbolicLink(target.parentFile!!.toPath(), outside.toPath())
            RootfsInstaller.ensureBindMountPoints(root, listOf(hostMount.absolutePath))
            assertFalse(File(outside, "evil").exists())
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }

    @Test
    fun aDanglingPasswdSymlinkIsNotWrittenThrough() {
        val root = tempRoot()
        val outside = Files.createTempDirectory("outside").toFile()
        try {
            File(root, "usr/share/base-passwd").mkdirs()
            File(root, "usr/share/base-passwd/passwd.master").writeText("root:x:0:0:root:/root:/bin/bash\n")
            File(root, "usr/share/base-passwd/group.master").writeText("root:x:0:\n")
            File(root, "etc").mkdirs()
            Files.createSymbolicLink(File(root, "etc/passwd").toPath(), File(outside, "passwd").toPath())
            RootfsInstaller.ensureContainerConfig(root)
            assertFalse(File(outside, "passwd").exists())
        } finally {
            root.deleteRecursively()
            outside.deleteRecursively()
        }
    }

    @Test
    fun seedsBaseUsersOnlyWhenMissing() {
        val root = tempRoot()
        try {
            File(root, "usr/share/base-passwd").mkdirs()
            File(root, "usr/share/base-passwd/passwd.master").writeText("root:x:0:0:root:/root:/bin/bash\n")
            File(root, "usr/share/base-passwd/group.master").writeText("root:x:0:\n")

            RootfsInstaller.ensureContainerConfig(root)
            assertEquals("root:x:0:0:root:/root:/bin/bash\n", File(root, "etc/passwd").readText())
            assertEquals("root:x:0:\n", File(root, "etc/group").readText())

            // An existing file may hold the user's own accounts: never overwritten.
            val custom = "root:x:0:0:root:/root:/bin/sh\nme:x:1000:1000::/home/me:/bin/bash\n"
            File(root, "etc/passwd").writeText(custom)
            RootfsInstaller.ensureContainerConfig(root)
            assertEquals(custom, File(root, "etc/passwd").readText())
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
