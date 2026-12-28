plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val out: String = System.getenv("PROBE_OUT")

android {
    namespace = "probe"
    compileSdk = 36
    defaultConfig {
        applicationId = "chat.dilla.probe"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        versionName = "0"
    }
    buildTypes {
        // Release code; `run-as`, which puts the store into the app's folder, needs a debuggable app.
        create("measure") {
            initWith(getByName("release"))
            isDebuggable = true
            signingConfig = signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    // Both bindings, stripped, and their generated Kotlin: this probe's and M0's.
    sourceSets.getByName("main") {
        jniLibs.srcDir("$out/jniLibs")
        kotlin.srcDir("$out/gen")
    }
    packaging { jniLibs.keepDebugSymbols += "**/*.so" }
}

dependencies { implementation("net.java.dev.jna:jna:5.19.1@aar") }
