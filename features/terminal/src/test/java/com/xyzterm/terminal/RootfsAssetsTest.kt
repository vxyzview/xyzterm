package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RootfsAssetsTest {
    @Test
    fun arm64_device_selects_arm64_asset() {
        assertEquals(ROOTFS_ARM64, rootfsAssetForAbi(arrayOf("arm64-v8a", "armeabi-v7a")))
    }

    @Test
    fun armv7_device_selects_arm_asset() {
        assertEquals(ROOTFS_ARM, rootfsAssetForAbi(arrayOf("armeabi-v7a")))
    }

    @Test
    fun unsupported_abi_selects_nothing() {
        assertNull(rootfsAssetForAbi(arrayOf("x86_64", "x86")))
    }

    @Test
    fun abi_specific_apk_uses_its_bundled_asset() {
        assertEquals(ROOTFS_ARM, pickRootfsAsset(ROOTFS_ARM, setOf("rootfs-arm.zip", "rootfs-arm.tsv")))
    }

    @Test
    fun wrong_abi_apk_falls_back_to_the_bundled_asset() {
        assertEquals(ROOTFS_ARM64, pickRootfsAsset(ROOTFS_ARM, setOf("rootfs-arm64.zip")))
    }

    @Test
    fun missing_bundled_asset_fails_closed() {
        assertNull(pickRootfsAsset(ROOTFS_ARM64, setOf("init.sh")))
    }
}
