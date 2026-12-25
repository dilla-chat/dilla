// Through `buildscript` and not `plugins`: only the plugins themselves are in Gradle's cache, not their markers.
buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:8.13.0")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.0.21")
    }
}

val m0Out: String? = System.getenv("M0_OUT")
allprojects {
    if (m0Out != null) layout.buildDirectory = file("$m0Out/gradle/$name")
}
