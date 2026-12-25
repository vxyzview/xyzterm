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
        mavenCentral()
        maven("https://jitpack.io")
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
