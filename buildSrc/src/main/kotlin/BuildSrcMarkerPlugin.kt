import org.gradle.api.Plugin
import org.gradle.api.Project

/** Descriptor-only marker; buildSrc has no real Gradle plugin. */
class BuildSrcMarkerPlugin : Plugin<Project> {
    override fun apply(project: Project) = Unit
}
