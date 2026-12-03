plugins { `kotlin-dsl` }

// kotlin-dsl applies java-gradle-plugin; declare a marker so :buildSrc:jar has a
// plugin descriptor and Gradle stops warning about a descriptor-less plugin jar.
gradlePlugin {
    plugins {
        create("buildSrcMarker") {
            id = "com.xyzterm.buildsrc"
            implementationClass = "BuildSrcMarkerPlugin"
        }
    }
}

repositories {
    mavenCentral()
    google()
}
