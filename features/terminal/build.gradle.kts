plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "com.xyzterm.terminal"
    compileSdk = 37
    // Compose 1.13 (BOM 2026.12.00) requires compiling against API 37.1+.
    compileSdkMinor = 2
    ndkVersion = "30.0.16248370"

    defaultConfig {
        minSdk = 29
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildFeatures {
        viewBinding = true
        compose = true
    }

    lint {
        // Termux terminal-emulator v0.118.3 (latest stable) ships a 4 KB-aligned
        // libtermux.so; there is no newer stable release to align it ourselves.
        disable += "Aligned16KB"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_25
        targetCompatibility = JavaVersion.VERSION_25
    }
    kotlin { jvmToolchain(25) }
}

// Local builds track Debian's latest stable suite. Release and PR workflows pass
// -Pxyzterm.debianSnapshot=<timestamp> to pin snapshot.debian.org and make the
// bundled rootfs reproducible; the task is only cacheable for a pinned snapshot.
private val DEBIAN_SUITE = "stable"
private val DEBIAN_MIRROR = "https://deb.debian.org/debian"
private val DEBIAN_SNAPSHOT_ARCHIVE = "https://snapshot.debian.org/archive/debian"

val pinnedDebianSnapshot = providers.gradleProperty("xyzterm.debianSnapshot").orElse("").get()
val resolvedDebianMirror =
    if (pinnedDebianSnapshot.isBlank()) DEBIAN_MIRROR else "$DEBIAN_SNAPSHOT_ARCHIVE/$pinnedDebianSnapshot"

val downloadRootfs =
    tasks.register<DownloadRootfsTask>("downloadRootfs") {
        group = "build"
        description = "Bootstraps a vanilla Debian arm64 base rootfs into the app assets."
        debianSuite.set(DEBIAN_SUITE)
        debianMirror.set(resolvedDebianMirror)
        debianSnapshot.set(pinnedDebianSnapshot)
        stagingDir.set(layout.buildDirectory.dir("rootfs"))
        arm64AssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/arm64/assets/terminal"))
        outputs.cacheIf("cache only pinned Debian snapshots") { task ->
            (task as DownloadRootfsTask).debianSnapshot.get().isNotBlank()
        }
    }

tasks.named("preBuild") { dependsOn(downloadRootfs) }

dependencies {
    implementation(project(":core:main"))
    implementation(project(":core:components"))
    implementation(project(":core:resources"))
    implementation(project(":features:terminal:tawcroot"))

    implementation(libs.androidx.appcompat)
    implementation(libs.androidx.documentfile)
    implementation(libs.gson)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.compose.material.icons.core)

    implementation(libs.termux.terminal.view)
    implementation(libs.termux.terminal.emulator)

    testImplementation(libs.junit)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.androidx.runner)
}
