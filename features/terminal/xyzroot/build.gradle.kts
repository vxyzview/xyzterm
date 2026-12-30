plugins {
    alias(libs.plugins.android.library)
}

// The engine is xyzroot (vendored under engine/xyzroot): a C23 sandbox built
// with the NDK's clang.
//   engine/android-build.sh <NDK dir> <jniLibs dir>
// produces jniLibs/arm64-v8a/libxyzroot.so. The app ships only arm64-v8a.
val xyzrootJniLibs = layout.buildDirectory.dir("jniLibs")

android {
    namespace = "com.xyzterm.xyzroot"
    ndkVersion = "30.0.16248370"
    compileSdk = 37
    // Compose 1.13 (BOM 2026.12.00) requires compiling against API 37.1+.
    compileSdkMinor = 2

    defaultConfig {
        minSdk = 29

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_25
        targetCompatibility = JavaVersion.VERSION_25
    }
}

run {
    val ndkDirectory = androidComponents.sdkComponents.ndkDirectory.get().asFile
    val jniLibsDirectory = xyzrootJniLibs.get().asFile
    val buildXyzroot = tasks.register<Exec>("buildXyzroot") {
        description = "Builds the xyzroot engine for the shipped ABI."
        workingDir = layout.projectDirectory.dir("engine").asFile
        inputs.dir(layout.projectDirectory.dir("engine"))
        commandLine(
            "./android-build.sh",
            ndkDirectory.absolutePath,
            jniLibsDirectory.absolutePath,
        )
        outputs.dir(jniLibsDirectory)
    }
    tasks.named("preBuild") { dependsOn(buildXyzroot) }
    // The Variant API is the only way to add a directory to a SourceSet.
    androidComponents.onVariants { variant ->
        variant.sources.jniLibs?.addStaticSourceDirectory(jniLibsDirectory.absolutePath)
    }
}
