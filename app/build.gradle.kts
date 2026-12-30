import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.android.baselineprofile)
}

// One number to bump per release; each ABI flavor gets a stable offset from it.
// Fresh v1.0.0 lineage: arm64 uses BASE_VERSION_CODE + 1, arm + 2 and x86 + 3.
// Pre-1.0.0 builds repeat these versionCodes, so uninstall those before installing.
private val BASE_VERSION_CODE = 1

android {
    namespace = "com.xyzterm.app"
    compileSdk = 37
    // Compose 1.13 (BOM 2026.12.00) requires compiling against API 37.1+.
    compileSdkMinor = 2
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "com.xyzterm.app"
        minSdk = 29
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        targetSdk = 37

        // versioning
        versionCode = BASE_VERSION_CODE
        versionName = "1.0.0"
        vectorDrawables { useSupportLibrary = true }
    }

    buildFeatures {
        viewBinding = true
        compose = false
        buildConfig = true
        resValues = true
    }

    // One APK per ABI: arm64-v8a, armeabi-v7a and x86 each ship only their own rootfs.
    flavorDimensions += "abi"
    productFlavors {
        create("arm64") {
            dimension = "abi"
            versionCode = BASE_VERSION_CODE + 1
            ndk { abiFilters += "arm64-v8a" }
        }
        create("arm") {
            dimension = "abi"
            versionCode = BASE_VERSION_CODE + 2
            ndk { abiFilters += "armeabi-v7a" }
        }
        create("x86") {
            dimension = "abi"
            versionCode = BASE_VERSION_CODE + 3
            ndk { abiFilters += "x86" }
        }
    }

    lint {
        // The app ships arm64-v8a, armeabi-v7a and x86 only; x86_64 ChromeOS translation is not supported.
        disable += "ChromeOsAbiSupport"
    }

    sourceSets {
        getByName("arm64") { assets.directories.add("src/arm64/assets") }
        getByName("arm") { assets.directories.add("src/arm/assets") }
        getByName("x86") { assets.directories.add("src/x86/assets") }
    }

    androidResources {
        // The rootfs is already a compressed zip and the manifest is tiny text.
        // Letting the APK deflate the zip again doubles first-launch
        // decompression work for no size win.
        noCompress.addAll(listOf("zip", "tsv"))
    }

    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_25
        targetCompatibility = JavaVersion.VERSION_25
    }

    packaging { jniLibs { useLegacyPackaging = true } }

    signingConfigs {
        create("release") {
            val isGitHubActions = System.getenv("GITHUB_ACTIONS") == "true"

            val propertiesFilePath =
                if (isGitHubActions) {
                    "/tmp/signing.properties"
                } else {
                    "signing.properties"
                }

            val propertiesFile = File(propertiesFilePath)
            if (propertiesFile.exists()) {
                val properties = Properties()
                properties.load(propertiesFile.inputStream())
                keyAlias = properties["keyAlias"] as String?
                keyPassword = properties["keyPassword"] as String?
                storeFile =
                    if (isGitHubActions) {
                        File("/tmp/xyzterm.keystore")
                    } else {
                        (properties["storeFile"] as String?)?.let { File(it) }
                    }

                storePassword = properties["storePassword"] as String?
            } else {
                println("Signing properties file not found at $propertiesFilePath")
            }
        }
        getByName("debug") {
            storeFile = file(layout.buildDirectory.dir("../testkey.keystore"))
            storePassword = "testkey"
            keyAlias = "testkey"
            keyPassword = "testkey"
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            isCrunchPngs = true

            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")

            signingConfig = signingConfigs.getByName("release")
        }

        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-DEBUG"
            resValue("string", "app_name", "xyzterm-Debug")
        }
    }
}

kotlin { jvmToolchain(25) }

dependencies {
    implementation(libs.androidx.profileinstaller)
    coreLibraryDesugaring(libs.desugar)

    implementation(project(":core:main"))
    implementation(project(":core:resources"))
    implementation(libs.androidx.appcompat)
    implementation(project(":features:terminal"))
    baselineProfile(project(":baselineprofile"))

    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.androidx.runner)
}

// The app resolves features:terminal's patched terminal-emulator AAR directly in
// its data-binding/resource tasks, so make sure the repack task has run first.
tasks.configureEach {
    if (!name.startsWith("clean")) {
        dependsOn(":features:terminal:patchTermuxEmulator")
    }
}
