// The screens of the app: values, words, components and views. It holds no fixture and calls nothing.
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "chat.dilla.screens"
    compileSdk = 36
    defaultConfig { minSdk = 28 }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
        allWarningsAsErrors = true
    }
}

dependencies {
    api("androidx.compose.runtime:runtime:1.10.6")
    api("androidx.compose.ui:ui:1.10.6")
    api("androidx.compose.foundation:foundation:1.10.6")
    api("androidx.compose.animation:animation:1.10.6")
    implementation("androidx.activity:activity-compose:1.10.1")
}
