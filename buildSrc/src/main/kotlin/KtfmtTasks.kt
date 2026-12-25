import org.gradle.api.DefaultTask
import org.gradle.api.GradleException
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.work.DisableCachingByDefault
import org.jetbrains.kotlinx.ktfmt.format.FileType
import org.jetbrains.kotlinx.ktfmt.format.Formatter
import org.jetbrains.kotlinx.ktfmt.format.KotlinCode

/**
 * Minimal in-repo replacement for the ktfmt Gradle plugin.
 *
 * The plugin's latest 0.29.0 release calls the deprecated `Configuration.setVisible(boolean)` API, which Gradle 9
 * reports on every build. These tasks use the same ktfmt formatter/version and the same project settings
 * (`kotlinLangStyle`, max width 120) without that deprecation.
 */
@DisableCachingByDefault(because = "Formatter rewrites source files in place")
abstract class KtfmtFormatTask : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sourceFiles: ConfigurableFileCollection

    @get:Input abstract val maxWidth: Property<Int>

    @TaskAction
    fun formatSources() {
        val options = Formatter.KOTLINLANG_FORMAT.toBuilder().maxWidth(maxWidth.get()).build()
        var changed = 0
        sourceFiles.files.sortedBy { it.absolutePath }.forEach { file ->
            if (!file.isFile || file.extension != "kt") return@forEach
            val code = file.readText()
            val formatted =
                try {
                    Formatter.format(options, KotlinCode.from(code, FileType.REGULAR)).toString()
                } catch (e: Exception) {
                    throw GradleException("ktfmt failed for ${file.path}: ${e.message}", e)
                }
            if (formatted != code) {
                file.writeText(formatted)
                changed++
                logger.lifecycle("ktfmt: formatted ${file.relativeTo(project.rootProject.projectDir)}")
            }
        }
        logger.lifecycle("ktfmt: formatted $changed file(s)")
    }
}

@DisableCachingByDefault(because = "Read-only formatting check")
abstract class KtfmtCheckTask : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sourceFiles: ConfigurableFileCollection

    @get:Input abstract val maxWidth: Property<Int>

    @TaskAction
    fun checkSources() {
        val options = Formatter.KOTLINLANG_FORMAT.toBuilder().maxWidth(maxWidth.get()).build()
        val unformatted = mutableListOf<String>()
        sourceFiles.files.sortedBy { it.absolutePath }.forEach { file ->
            if (!file.isFile || file.extension != "kt") return@forEach
            val code = file.readText()
            val formatted =
                try {
                    Formatter.format(options, KotlinCode.from(code, FileType.REGULAR)).toString()
                } catch (e: Exception) {
                    throw GradleException("ktfmt failed for ${file.path}: ${e.message}", e)
                }
            if (formatted != code) {
                unformatted += file.relativeTo(project.rootProject.projectDir).path
            }
        }
        if (unformatted.isNotEmpty()) {
            unformatted.forEach { logger.error("ktfmt: $it is not formatted") }
            throw GradleException(
                "${unformatted.size} Kotlin file(s) are not formatted. Run ./gradlew ktfmtFormat"
            )
        }
        logger.lifecycle("ktfmt: all Kotlin sources are formatted")
    }
}
