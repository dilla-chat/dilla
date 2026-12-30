// The phone engine for Android: the Kotlin glue that UniFFI generates and the library for each ABI, both written by
// clients/phone-engine/build-android.sh into PHONE_ENGINE_OUT (by default the folder the script uses). Neither is in the repository.
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

val built: String = System.getenv("PHONE_ENGINE_OUT") ?: "${System.getProperty("user.home")}/.cache/dg/target-phone-app/android"

android {
    namespace = "chat.dilla.engine"
    compileSdk = 36
    defaultConfig {
        minSdk = 28
        // The platform's own runner: the smoke test needs nothing that is not on the phone already.
        testInstrumentationRunner = "android.test.InstrumentationTestRunner"
    }
    useLibrary("android.test.runner")
    useLibrary("android.test.base")
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets.getByName("main") {
        java.srcDir("$built/kotlin")
        jniLibs.srcDir("$built/jniLibs")
    }
}
// Warnings stay warnings here: the glue is generated, and nobody edits it.
kotlin {
    compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
}

// Without the script's output there is nothing to build: say so before Kotlin does.
tasks.named("preBuild") {
    doFirst {
        check(file("$built/kotlin/chat/dilla/engine/phone_engine.kt").exists()) {
            "no engine glue in $built: run clients/phone-engine/build-android.sh first"
        }
    }
}

dependencies {
    // The generated glue calls the library through JNA; the aar brings JNA's own native part for each ABI.
    api("net.java.dev.jna:jna:5.19.1@aar")
}
