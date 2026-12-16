package com.xyzterm.terminal

/** [abi] selects the bundled rootfs assets (rootfs-<abi>.zip / .tsv). */
data class RootfsAsset(val abi: String)

val ROOTFS_ARM64 = RootfsAsset(abi = "arm64")
val ROOTFS_ARM = RootfsAsset(abi = "arm")

/** Debian ships a base rootfs for every Android ABI this app supports: arm64 and armhf. */
fun rootfsAssetForAbi(abis: Array<String>): RootfsAsset? =
    when {
        abis.any { it.contains("arm64-v8a") } -> ROOTFS_ARM64
        abis.any { it.contains("armeabi-v7a") } -> ROOTFS_ARM
        else -> null
    }

/** Pick an asset that is actually bundled in this ABI-specific APK. */
fun pickRootfsAsset(preferred: RootfsAsset?, available: Set<String>): RootfsAsset? {
    fun bundled(asset: RootfsAsset) = "rootfs-${asset.abi}.zip" in available
    return when {
        preferred == null -> null
        bundled(preferred) -> preferred
        else -> listOf(ROOTFS_ARM64, ROOTFS_ARM).firstOrNull(::bundled)
    }
}
