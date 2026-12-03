plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "com.xyzterm.proot"
    ndkVersion = "30.0.16248370"
    compileSdk {
        version = release(37)
    }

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
    sourceSets.getByName("main").jniLibs.srcDir(layout.buildDirectory.dir("rustJniLibs"))
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
}

val rustJniLibs = layout.buildDirectory.dir("rustJniLibs")

val ndkDirectory = androidComponents.sdkComponents.ndkDirectory

val buildRust by tasks.registering(Exec::class) {
    workingDir = rootProject.file("features/terminal/rust")
    doFirst {
        commandLine(
            "bash",
            "build-android.sh",
            rustJniLibs.get().asFile.absolutePath,
            ndkDirectory.get().asFile.absolutePath,
            "26",
            "proot",
        )
    }
    outputs.dir(rustJniLibs)
}

tasks.named("preBuild").configure { dependsOn(buildRust) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.material)
}
