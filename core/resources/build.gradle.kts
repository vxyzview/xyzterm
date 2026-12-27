plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "com.xyzterm.resources"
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
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_25
        targetCompatibility = JavaVersion.VERSION_25
    }
    kotlin { jvmToolchain(25) }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    // The drawable icons reference ?attr/colorControlNormal, defined by appcompat.
    implementation(libs.androidx.appcompat)
    // The shared stroke icon set is built with Compose ImageVector.
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
}
