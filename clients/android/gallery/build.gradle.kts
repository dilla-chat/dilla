import org.gradle.api.tasks.testing.logging.TestExceptionFormat

// The gallery: an app that opens any screen and state of the design, with invented data. Tests and pictures run against it.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "chat.dilla.gallery"
    compileSdk = 36
    defaultConfig {
        applicationId = "chat.dilla.gallery"
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "gallery"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // An app that can be debugged runs Compose several times slower: scripts/measure.sh wants one that cannot.
    buildTypes.getByName("debug").isDebuggable = !providers.gradleProperty("measured").isPresent
    lint.checkReleaseBuilds = false
    testOptions.unitTests.isIncludeAndroidResources = true
}
// It is for people who build it. There is nothing to release.
androidComponents { beforeVariants(selector().withBuildType("release")) { it.enable = false } }
kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
        allWarningsAsErrors = true
    }
}

// Robolectric would fetch Android's own classes itself and unchecked. So Gradle does, with its digest, and Robolectric is offline.
val androidForTests: Configuration by configurations.creating { isTransitive = false }
val androidForTestsFolder by tasks.registering(Sync::class) {
    from(androidForTests)
    into(layout.buildDirectory.dir("robolectric"))
}
tasks.withType<Test>().configureEach {
    dependsOn(androidForTestsFolder)
    // The tables that the tests of both phones read. A change there alone runs the tests too.
    inputs.dir(rootProject.file("../phone-core/cases")).withPathSensitivity(PathSensitivity.RELATIVE)
    systemProperty("robolectric.offline", "true")
    systemProperty("dilla.family", providers.gradleProperty("family").getOrElse(""))
    systemProperty("robolectric.dependency.dir", layout.buildDirectory.dir("robolectric").get().asFile.path)
    maxHeapSize = "3g"
    testLogging {
        events("passed", "failed", "skipped")
        exceptionFormat = TestExceptionFormat.FULL
    }
}

dependencies {
    implementation(project(":screens"))
    implementation("androidx.activity:activity-compose:1.10.1")
    debugImplementation("androidx.compose.ui:ui-test-manifest:1.10.6")
    testImplementation("androidx.compose.ui:ui-test-junit4:1.10.6")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
    // The one that Robolectric 4.18.1 names for SDK 36.
    androidForTests("org.robolectric:android-all-instrumented:16-robolectric-13921718-2-i7")
}
