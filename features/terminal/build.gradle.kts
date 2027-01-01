import java.io.File
import java.util.zip.ZipInputStream

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.compose)
}

val patchedTermuxClasses = layout.buildDirectory.file("patched/terminal-emulator/classes.jar")
val patchedTermuxJni = layout.buildDirectory.dir("patched/terminal-emulator/jni")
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
        jniLibs.srcDir(patchedTermuxJni.get().asFile)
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

// Termux terminal-emulator v0.118.3 ships a 4 KB-aligned libtermux.so. Rebuild
// the vendored JNI source with 16 KB ELF alignment and repack the AAR on the fly
// so the shipped native library is compatible with 16 KB page-size devices.
val termuxJniLibsDir = layout.buildDirectory.dir("termuxJniLibs")
val buildTermuxJni =
    tasks.register<Exec>("buildTermuxJni") {
        group = "build"
        description = "Builds libtermux.so for arm64-v8a with 16 KB segment alignment."
        val ndkDirectory = androidComponents.sdkComponents.ndkDirectory.get().asFile
        val outputDir = termuxJniLibsDir.get().asFile
        val source = layout.projectDirectory.file("src/main/jni/termux.c").asFile
        val toolchain = File(ndkDirectory, "toolchains/llvm/prebuilt/linux-x86_64/bin").absolutePath
        val abis = listOf("arm64-v8a" to "aarch64-linux-android29-clang")
        inputs.file(source)
        outputs.dir(outputDir)
        val commands =
            "set -e\n" +
                abis.joinToString("\n") { (abi, compiler) ->
                    val output = File(outputDir, "$abi/libtermux.so")
                    "mkdir -p \"${output.parentFile.absolutePath}\" && \"$toolchain/$compiler\" " +
                        "-shared -fPIC -Os -std=c11 -Wall -Wextra -Werror -fno-stack-protector " +
                        "-Wl,--gc-sections -Wl,-z,max-page-size=16384 " +
                        "-o \"${output.absolutePath}\" \"${source.absolutePath}\" -lm -ldl"
                }
        commandLine(
            "sh",
            "-c",
            commands,
        )
    }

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

val termuxEmulatorAar =
    configurations.create("termuxEmulatorAar") {
        isCanBeConsumed = false
        isCanBeResolved = true
    }

val patchTermuxEmulator =
    tasks.register<PatchTermuxEmulatorTask>("patchTermuxEmulator") {
        group = "build"
        description = "Extracts terminal-emulator classes and replaces libtermux.so with the 16 KB-aligned build."
        dependsOn(buildTermuxJni)
        inputAars.from(termuxEmulatorAar)
        termuxJniLibs.set(termuxJniLibsDir)
        outputClassesJar.set(patchedTermuxClasses)
        outputJniDir.set(patchedTermuxJni)
    }

tasks.named("preBuild") { dependsOn(patchTermuxEmulator) }
tasks.named("preBuild") { dependsOn(buildBloodTerminal) }
tasks.withType<org.gradle.api.tasks.compile.JavaCompile>().configureEach { dependsOn(patchTermuxEmulator) }
tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
    dependsOn(patchTermuxEmulator)
}
tasks.matching { it.name.contains("JniLibFolders") }.configureEach { dependsOn(patchTermuxEmulator) }

dependencies {
    add("termuxEmulatorAar", libs.termux.terminal.emulator.get())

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

    implementation(libs.termux.terminal.view) {
        exclude(group = "com.github.termux.termux-app", module = "terminal-emulator")
    }
    implementation(files(patchedTermuxClasses).builtBy(patchTermuxEmulator))

    testImplementation(libs.junit)
}

abstract class PatchTermuxEmulatorTask : DefaultTask() {
    @get:InputFiles abstract val inputAars: ConfigurableFileCollection

    @get:InputDirectory abstract val termuxJniLibs: DirectoryProperty

    @get:OutputFile abstract val outputClassesJar: RegularFileProperty

    @get:OutputDirectory abstract val outputJniDir: DirectoryProperty

    @TaskAction
    fun patch() {
        val input = inputAars.files.single()
        val classesJar = outputClassesJar.get().asFile
        classesJar.parentFile.mkdirs()
        val jniDir = outputJniDir.get().asFile
        if (jniDir.exists()) {
            jniDir.deleteRecursively()
        }
        jniDir.mkdirs()
        ZipInputStream(input.inputStream()).use { zin ->
            var entry = zin.nextEntry
            while (entry != null) {
                if (entry.name == "classes.jar") {
                    classesJar.outputStream().use { out -> zin.copyTo(out) }
                }
                zin.closeEntry()
                entry = zin.nextEntry
            }
        }
        listOf("arm64-v8a").forEach { abi ->
            val replacement = termuxJniLibs.get().file("$abi/libtermux.so").asFile
            val destination = File(jniDir, "$abi/libtermux.so")
            destination.parentFile.mkdirs()
            replacement.inputStream().use { inputStream ->
                destination.outputStream().use { outputStream -> inputStream.copyTo(outputStream) }
            }
        }
    }
}
