package com.xyzterm.utils

import android.content.pm.PackageManager
import android.os.Build

/**
 * Returns the package that installed [packageName]. `getInstallSourceInfo` exists from Android 11 (API 30); Android 10
 * still needs the deprecated [PackageManager.getInstallerPackageName] fallback.
 */
fun PackageManager.installerPackageNameCompat(packageName: String): String? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        getInstallSourceInfo(packageName).installingPackageName
    } else {
        installerPackageNameLegacy(packageName)
    }

@Suppress("DEPRECATION")
private fun PackageManager.installerPackageNameLegacy(packageName: String): String? =
    getInstallerPackageName(packageName)

fun PackageManager.initiatingPackageNameCompat(packageName: String): String? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        getInstallSourceInfo(packageName).initiatingPackageName
    } else {
        installerPackageNameCompat(packageName)
    }
