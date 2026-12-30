import org.gradle.api.tasks.testing.logging.TestExceptionFormat

// The app: the screens over the engine, a device of a real account on a real server. Until the engine's module is there it runs over an engine of
// its own with nothing in it (EmptyEngine), so that the pages, the navigation, the keys and the lifecycle can be tried.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "chat.dilla.app"
    compileSdk = 36
    defaultConfig {
        applicationId = "chat.dilla"
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.0.0-v0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint.checkReleaseBuilds = false
}
kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
        allWarningsAsErrors = true
    }
}
tasks.withType<Test>().configureEach {
    testLogging {
        events("passed", "failed", "skipped")
        exceptionFormat = TestExceptionFormat.FULL
    }
}

// The runner and Espresso ask for older parts than the Compose test library brings; only the newer ones are pinned.
configurations.matching { it.name.contains("AndroidTest") }.configureEach { resolutionStrategy.force("androidx.test:monitor:1.8.0", "androidx.test.espresso:espresso-idling-resource:3.7.0") }

dependencies {
    implementation(project(":screens"))
    implementation(project(":engine"))
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4:1.10.6")
    androidTestImplementation("androidx.test:runner:1.5.0")
    androidTestImplementation("androidx.test.ext:junit:1.1.5")
}
