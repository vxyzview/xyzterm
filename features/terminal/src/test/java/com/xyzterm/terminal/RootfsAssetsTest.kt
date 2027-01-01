package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RootfsAssetsTest {
    @Test
    fun arm64_device_selects_arm64_asset() {
        assertEquals(ROOTFS_ARM64, rootfsAssetForAbi(arrayOf("arm64-v8a")))
    }

    @Test
    fun unsupported_abi_selects_nothing() {
        assertNull(rootfsAssetForAbi(arrayOf("armeabi-v7a", "armeabi")))
        assertNull(rootfsAssetForAbi(arrayOf("x86_64", "x86")))
        assertNull(rootfsAssetForAbi(arrayOf("x86_64", "riscv64")))
    }

    @Test
    fun abi_specific_apk_uses_its_bundled_asset() {
        assertEquals(ROOTFS_ARM64, pickRootfsAsset(ROOTFS_ARM64, setOf("rootfs-arm64.zip", "rootfs-arm64.tsv")))
    }

    @Test
    fun missing_bundled_asset_fails_closed() {
        assertNull(pickRootfsAsset(null, setOf("rootfs-arm64.zip", "rootfs-arm64.tsv")))
        assertNull(pickRootfsAsset(ROOTFS_ARM64, setOf("init.sh")))
    }
}
