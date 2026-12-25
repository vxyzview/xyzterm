package com.xyzterm.utils

import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.os.Build

/** Reads package metadata using the API 33 flags overload, with the legacy overload only below Android 13. */
fun PackageManager.getPackageInfoCompat(packageName: String, flags: Int): PackageInfo =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(flags.toLong()))
    } else {
        getPackageInfoLegacy(packageName, flags)
    }

@Suppress("DEPRECATION")
private fun PackageManager.getPackageInfoLegacy(packageName: String, flags: Int): PackageInfo =
    getPackageInfo(packageName, flags)

/** Reads archive metadata using the API 33 flags overload, with the legacy overload only below Android 13. */
fun PackageManager.getPackageArchiveInfoCompat(archiveFilePath: String, flags: Int): PackageInfo? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        getPackageArchiveInfo(archiveFilePath, PackageManager.PackageInfoFlags.of(flags.toLong()))
    } else {
        getPackageArchiveInfoLegacy(archiveFilePath, flags)
    }

@Suppress("DEPRECATION")
private fun PackageManager.getPackageArchiveInfoLegacy(archiveFilePath: String, flags: Int): PackageInfo? =
    getPackageArchiveInfo(archiveFilePath, flags)
