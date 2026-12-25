rootProject.name = "xyzterm"

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
        maven("https://jitpack.io")
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        // Check JitPack first for the two GitHub-hosted groups so Maven Central
        // cannot rate-limit or shadow them.
        maven("https://jitpack.io") {
            content {
                includeGroup("com.github.termux.termux-app")
                includeGroup("com.github.anrwatchdog")
            }
        }
        mavenCentral()
    }
}

include(":app", ":core:main", ":core:components", ":core:resources")

include(":baselineprofile")

include(":macrobenchmark")

include(":features:terminal")

include(":features:terminal:tawcroot")

// Opt-in so normal Android builds and unit tests do not pull in Robolectric.
if (providers.gradleProperty("xyzterm.screenshotTests").orNull == "true") {
    include(":screenshot-tests")
}
