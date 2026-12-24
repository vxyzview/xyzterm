package com.xyzterm.terminal

/** [abi] selects the bundled rootfs assets (rootfs-<abi>.zip / .tsv). */
data class RootfsAsset(val abi: String)

val ROOTFS_ARM64 = RootfsAsset(abi = "arm64")

/** tawcroot only supports arm64-v8a (aarch64); there is no 32-bit ARM engine. */
fun rootfsAssetForAbi(abis: Array<String>): RootfsAsset? =
    if (abis.any { it.contains("arm64-v8a") }) ROOTFS_ARM64 else null

/** Pick an asset that is actually bundled in this ABI-specific APK. */
fun pickRootfsAsset(preferred: RootfsAsset?, available: Set<String>): RootfsAsset? {
    fun bundled(asset: RootfsAsset) = "rootfs-${asset.abi}.zip" in available
    return preferred?.takeIf(::bundled)
}
