import java.io.File

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.compose)
}

val ptyJniLibsDir = layout.buildDirectory.dir("ptyJniLibs")
val bloodJniLibsDir = layout.buildDirectory.dir("bloodJniLibs")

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

    sourceSets.getByName("main") {
        jniLibs.srcDir(ptyJniLibsDir.get().asFile)
        jniLibs.srcDir(bloodJniLibsDir.get().asFile)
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
        description = "Bootstraps the vanilla Debian base rootfs for arm64 into the app assets."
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

val bloodCompiler =
    providers
        .environmentVariable("BLOOD")
        .orElse(providers.gradleProperty("xyzterm.blood"))
        .orElse("blood")
        .get()

val buildBloodTerminal =
    tasks.register<Exec>("buildBloodTerminal") {
        group = "build"
        description = "Builds the Blood terminal emulator library for arm64-v8a."
        workingDir = layout.projectDirectory.dir("blood").asFile
        val ndkDirectory = androidComponents.sdkComponents.ndkDirectory.get().asFile
        val output = bloodJniLibsDir.get().asFile.resolve("arm64-v8a/libxyzterm_blood.so")
        inputs.dir(layout.projectDirectory.dir("blood"))
        outputs.file(output)
        environment("ANDROID_NDK_HOME", ndkDirectory.absolutePath)
        doFirst { output.parentFile.mkdirs() }
        commandLine(
            bloodCompiler,
            "build",
            "xyzterm_blood",
            "--emit",
            "cdylib",
            "--target",
            "android-arm64",
            "-o",
            output.absolutePath,
        )
    }

val bloodTest =
    tasks.register<Exec>("bloodTest") {
        group = "verification"
        description = "Runs the Blood terminal engine tests on the host."
        workingDir = layout.projectDirectory.dir("blood").asFile
        commandLine(bloodCompiler, "test")
    }

// Build the app's own PTY JNI bridge with 16 KB ELF segment alignment.
val buildPtyJni =
    tasks.register<Exec>("buildPtyJni") {
        group = "build"
        description = "Builds libxyzterm_pty.so for arm64-v8a with 16 KB segment alignment."
        val ndkDirectory = androidComponents.sdkComponents.ndkDirectory.get().asFile
        val output = ptyJniLibsDir.get().asFile.resolve("arm64-v8a/libxyzterm_pty.so")
        val source = layout.projectDirectory.file("src/main/jni/xyzterm_pty.c").asFile
        val toolchain = File(ndkDirectory, "toolchains/llvm/prebuilt/linux-x86_64/bin").absolutePath
        inputs.file(source)
        outputs.file(output)
        val command =
            "mkdir -p \"${output.parentFile.absolutePath}\" && " +
                "\"$toolchain/aarch64-linux-android29-clang\" " +
                "-shared -fPIC -Os -std=c11 -Wall -Wextra -Werror -fno-stack-protector " +
                "-Wl,--gc-sections -Wl,-z,max-page-size=16384 " +
                "-o \"${output.absolutePath}\" \"${source.absolutePath}\" -lm -ldl"
        commandLine("sh", "-c", command)
    }

tasks.named("preBuild") { dependsOn(buildBloodTerminal) }
tasks.named("preBuild") { dependsOn(buildPtyJni) }
tasks.matching { it.name.contains("JniLibFolders") }.configureEach {
    dependsOn(buildBloodTerminal)
    dependsOn(buildPtyJni)
}

dependencies {
    implementation(project(":core:main"))
    implementation(project(":core:components"))
    implementation(project(":core:resources"))
    implementation(project(":features:terminal:xyzroot"))

    implementation(libs.androidx.appcompat)
    implementation(libs.androidx.documentfile)
    implementation(libs.gson)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.navigation.compose)

    testImplementation(libs.junit)
}
