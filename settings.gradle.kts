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

include(":features:terminal:proot")
include(":features:terminal:link2symlink")
