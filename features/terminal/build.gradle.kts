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

// Pin one immutable Alpine release so the minirootfs and its checksum can never
// come from different versions, and repeat builds can reuse the extracted assets.
private val ALPINE_VERSION = "v3.25"
private val ALPINE_RELEASE = "3.25.0"

val downloadRootfs =
    tasks.register<DownloadRootfsTask>("downloadRootfs") {
        group = "build"
        description = "Downloads the Alpine Linux rootfs and installs the shell packages into the app assets."
        alpineVersion.set(ALPINE_VERSION)
        alpineRelease.set(ALPINE_RELEASE)
        // ca-certificates-bundle, not ca-certificates: its cert bundle is shipped
        // ready-made, because apk post-install scripts cannot run on the build host.
        packages.set(
            listOf(
                "bash",
                "bzip2",
                "ca-certificates-bundle",
                "coreutils",
                "curl",
                "diffutils",
                "ffmpeg",
                "findutils",
                "gawk",
                "git",
                "github-cli",
                "grep",
                "gzip",
                "imagemagick",
                "less",
                "nano",
                "ncurses-terminfo-base",
                "nodejs",
                "npm",
                "openssh-client-default",
                "patch",
                "procps-ng",
                "py3-pip",
                "python3",
                "ripgrep",
                "sed",
                "shadow",
                "starship",
                "tar",
                "tzdata",
                "util-linux",
                "uv",
                "wget",
                "xz",
                "zstd",
            ),
        )
        stagingDir.set(layout.buildDirectory.dir("rootfs"))
        armAssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/arm/assets/terminal"))
        arm64AssetsDir.set(rootProject.layout.projectDirectory.dir("app/src/arm64/assets/terminal"))
        // Reproducible from the pinned Alpine version and package list, so a
        // restored Gradle build cache skips the ~400 MB download and repack.
        outputs.cacheIf { true }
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
