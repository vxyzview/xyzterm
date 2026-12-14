plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.ktfmt)
}

android {
    namespace = "com.xyzterm.terminal"
    compileSdk = 37
    // Compose 1.13 (BOM 2026.12.00) requires compiling against API 37.1+.
    compileSdkMinor = 2
    ndkVersion = "30.0.16248370"

    defaultConfig {
        minSdk = 26
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildFeatures {
        viewBinding = true
        compose = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }
    kotlin { jvmToolchain(21) }
}

// Always track the latest Debian stable: the "stable" suite alias is resolved
// against the official mirror at build time, so no release is pinned here and
// the Gradle build cache is deliberately not used (it would freeze the suite).
private val DEBIAN_SUITE = "stable"
private val DEBIAN_MIRROR = "https://deb.debian.org/debian"

val downloadRootfs =
    tasks.register<DownloadRootfsTask>("downloadRootfs") {
        group = "build"
        description = "Bootstraps a vanilla Debian base rootfs per ABI into the app assets."
        debianSuite.set(DEBIAN_SUITE)
        debianMirror.set(DEBIAN_MIRROR)
        stagingDir.set(layout.buildDirectory.dir("rootfs"))
        armAssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/arm/assets/terminal"))
        arm64AssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/arm64/assets/terminal"))
        x86AssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/x86/assets/terminal"))
        x86_64AssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/x86_64/assets/terminal"))
    }

tasks.named("preBuild") { dependsOn(downloadRootfs) }

dependencies {
    implementation(project(":core:main"))
    implementation(project(":core:components"))
    implementation(project(":core:resources"))
    implementation(project(":features:terminal:proot"))
    implementation(project(":features:terminal:link2symlink"))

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

    implementation("com.github.termux.termux-app:terminal-view:v0.118.3")
    implementation("com.github.termux.termux-app:terminal-emulator:v0.118.3")

    testImplementation(libs.junit)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.androidx.runner)
}
