package com.xyzterm.terminal

/** [abi] selects the bundled rootfs assets (rootfs-<abi>.zip / .tsv). */
data class RootfsAsset(val abi: String)

val ROOTFS_ARM64 = RootfsAsset(abi = "arm64")

/** The app ships arm64-v8a only. */
fun rootfsAssetForAbi(abis: Array<String>): RootfsAsset? = if (abis.any { it == "arm64-v8a" }) ROOTFS_ARM64 else null

/** Pick an asset that is actually bundled in this APK. */
fun pickRootfsAsset(preferred: RootfsAsset?, available: Set<String>): RootfsAsset? {
    if (preferred == null) return null
    return listOf(preferred, ROOTFS_ARM64).distinct().firstOrNull { "rootfs-${it.abi}.zip" in available }
}
