plugins {
    alias(libs.plugins.android.library)
}

// The proot binary and its loaders are Rust (rust/app, rust/loader-rs):
// rust/android-build.sh cross-builds them with the NDK's clang as the
// linker, and they are packaged as jniLibs. `-PprootNative=rust` selects
// that; the C++ build under src/main/cpp stays the default until it is
// deleted. The Rust targets must be installed:
//   rustup target add aarch64-linux-android armv7-linux-androideabi
val rustNative = providers.gradleProperty("prootNative").map { it == "rust" }.orElse(false)
val rustJniLibs = layout.buildDirectory.dir("rustJniLibs")

android {
    namespace = "com.xyzterm.proot"
    ndkVersion = "30.0.16248370"
    compileSdk = 37
    // Compose 1.13 (BOM 2026.12.00) requires compiling against API 37.1+.
    compileSdkMinor = 2

    defaultConfig {
        minSdk = 26

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        consumerProguardFiles("consumer-rules.pro")
        if (!rustNative.get()) {
            externalNativeBuild {
                cmake {
                    cppFlags("")
                }
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }
    if (rustNative.get()) {
        sourceSets.getByName("main").jniLibs.srcDir(rustJniLibs)
    } else {
        externalNativeBuild {
            cmake {
                path("src/main/cpp/CMakeLists.txt")
                version = "4.1.2"
            }
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
}

if (rustNative.get()) {
    val buildRustProot = tasks.register<Exec>("buildRustProot") {
        description = "Builds the Rust proot and its loaders for the shipped ABIs."
        workingDir = layout.projectDirectory.dir("rust").asFile
        outputs.dir(rustJniLibs)
        doFirst {
            commandLine(
                "./android-build.sh",
                androidComponents.sdkComponents.ndkDirectory.get().asFile.absolutePath,
                rustJniLibs.get().asFile.absolutePath,
                android.defaultConfig.minSdk!!.toString(),
            )
        }
    }
    tasks.named("preBuild") { dependsOn(buildRustProot) }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.material)
}
