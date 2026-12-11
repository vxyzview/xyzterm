plugins {
    alias(libs.plugins.android.library)
}

val rustJniLibsDir = layout.buildDirectory.dir("rustJniLibs").get().asFile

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
    sourceSets.getByName("main").jniLibs.srcDir(rustJniLibsDir)
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
}


val ndkDirectory = androidComponents.sdkComponents.ndkDirectory

val buildRust = tasks.register<Exec>("buildRust") {
    workingDir = rootProject.file("features/terminal/rust")
    commandLine(
        "bash",
        "build-android.sh",
        rustJniLibsDir.absolutePath,
        ndkDirectory.get().asFile.absolutePath,
        "26",
        "proot",
    )
    outputs.dir(rustJniLibsDir)
}

tasks.named("preBuild").configure { dependsOn(buildRust) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.material)
}
