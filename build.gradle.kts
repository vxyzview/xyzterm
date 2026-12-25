// AGP pulls these into the buildscript classpath, where subproject resolution
// rules do not apply. Force the patched versions there as well.
buildscript {
    configurations.configureEach {
        resolutionStrategy {
            force("com.google.guava:guava:33.8.0-jre")
            force("org.bouncycastle:bcprov-jdk18on:1.87")
            force("org.bouncycastle:bcpkix-jdk18on:1.87")
            force("org.apache.commons:commons-lang3:3.22.0")
        }
    }
}

plugins {
    alias(libs.plugins.android.baselineprofile) apply false
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.kotlin.parcelize) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.jvm) apply false
    alias(libs.plugins.roborazzi) apply false
}

val ktfmtSources =
    fileTree(".") {
        include(
            "app/src/**/*.kt",
            "core/main/src/**/*.kt",
            "core/components/src/**/*.kt",
            "core/resources/src/**/*.kt",
            "features/terminal/src/**/*.kt",
            "screenshot-tests/src/**/*.kt",
        )
    }

// The ktfmt Gradle plugin (0.29.0, latest) is avoided because it calls the
// deprecated Configuration.setVisible API. These JavaExec tasks run the exact
// same ktfmt formatter (0.65.1) and read max_line_length=120 from .editorconfig.
val ktfmtConfiguration =
    configurations.create("ktfmt") {
        isCanBeConsumed = false
        isCanBeResolved = true
        attributes {
            attribute(
                org.gradle.api.attributes.Bundling.BUNDLING_ATTRIBUTE,
                objects.named(org.gradle.api.attributes.Bundling.SHADOWED),
            )
        }
    }

dependencies { add("ktfmt", "org.jetbrains.kotlinx:ktfmt:0.65.1") }

tasks.register<JavaExec>("ktfmtFormat") {
    group = "formatting"
    description = "Formats Kotlin sources with ktfmt."
    classpath = ktfmtConfiguration
    mainClass.set("org.jetbrains.kotlinx.ktfmt.cli.Main")
    args =
        listOf("--kotlinlang-style", "--enable-editorconfig", "--quiet") +
            ktfmtSources.files.sortedBy { it.absolutePath }.map { it.absolutePath }
}

tasks.register<JavaExec>("ktfmtCheck") {
    group = "formatting"
    description = "Checks Kotlin formatting with ktfmt."
    classpath = ktfmtConfiguration
    mainClass.set("org.jetbrains.kotlinx.ktfmt.cli.Main")
    args =
        listOf("--kotlinlang-style", "--enable-editorconfig", "--dry-run", "--set-exit-if-changed", "--quiet") +
            ktfmtSources.files.sortedBy { it.absolutePath }.map { it.absolutePath }
}

subprojects {
    // GHSA: force commons-lang3 past the Uncontrolled Recursion CVE (< 3.18.0).
    // Transitive (no direct reference); re-check with Dependabot after bumping.
    configurations.configureEach {
        resolutionStrategy {
            force("org.apache.commons:commons-lang3:3.22.0")
            // Transitive build-time deps pinned below patched versions:
            // GHSA-xxph-c9ww-hj94, GHSA-qp49-qgx5-5m26, GHSA-9pwp-9qqc-pr26,
            // GHSA-9rm7-3qhh-h2mc.
            force("com.google.guava:guava:33.8.0-jre")
            force("org.bouncycastle:bcprov-jdk18on:1.87")
            force("com.squareup.wire:wire-runtime:7.2.2")
        }
    }

    // Compose compiler reports flag unstable parameters and non-skippable
    // composables; the files land in <module>/build/compose_reports.
    plugins.withId(rootProject.libs.plugins.kotlin.compose.get().pluginId) {
        configure<org.jetbrains.kotlin.compose.compiler.gradle.ComposeCompilerGradlePluginExtension> {
            reportsDestination.set(layout.buildDirectory.dir("compose_reports"))
            metricsDestination.set(layout.buildDirectory.dir("compose_metrics"))
        }
    }

    // Keep the baseline warning-free: a new Kotlin or Android lint warning
    // fails CI instead of silently accumulating.
    tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
        compilerOptions.allWarningsAsErrors.set(true)
    }
    plugins.withId("com.android.application") {
        extensions.configure<com.android.build.api.dsl.ApplicationExtension> { lint { warningsAsErrors = true } }
    }
    plugins.withId("com.android.library") {
        extensions.configure<com.android.build.api.dsl.LibraryExtension> { lint { warningsAsErrors = true } }
    }
}
