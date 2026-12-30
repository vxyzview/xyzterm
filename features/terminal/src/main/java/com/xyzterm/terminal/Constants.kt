package com.xyzterm.terminal

/** [abi] selects the bundled rootfs assets (rootfs-<abi>.zip / .tsv). */
data class RootfsAsset(val abi: String)

val ROOTFS_ARM = RootfsAsset(abi = "arm")
val ROOTFS_ARM64 = RootfsAsset(abi = "arm64")
val ROOTFS_X86 = RootfsAsset(abi = "x86")

/** The app ships arm64-v8a, armeabi-v7a and x86 APKs, one rootfs each. */
fun rootfsAssetForAbi(abis: Array<String>): RootfsAsset? =
    when {
        abis.any { it.contains("arm64-v8a") } -> ROOTFS_ARM64
        abis.any { it.contains("armeabi-v7a") } -> ROOTFS_ARM
        abis.any { it == "x86" } -> ROOTFS_X86
        else -> null
    }

/** Pick an asset that is actually bundled in this ABI-specific APK. */
fun pickRootfsAsset(preferred: RootfsAsset?, available: Set<String>): RootfsAsset? {
    fun bundled(asset: RootfsAsset) = "rootfs-${asset.abi}.zip" in available
    return when {
        preferred == null -> null
        bundled(preferred) -> preferred
        // Build.SUPPORTED_ABIS may name a newer ABI than the 32-bit APK that was installed;
        // each APK bundles only one rootfs, so use that one.
        else -> listOf(ROOTFS_ARM64, ROOTFS_ARM, ROOTFS_X86).firstOrNull(::bundled)
    }
}
