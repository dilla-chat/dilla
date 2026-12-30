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

dependencies {
    implementation(project(":screens"))
    implementation(project(":engine"))
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
}
