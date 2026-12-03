plugins {
    alias(libs.plugins.android.library)
}

val rustJniLibsDir = layout.buildDirectory.dir("rustJniLibs").get().asFile

android {
    namespace = "com.xyzterm.proot"
    ndkVersion = "31.0.16996043"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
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
