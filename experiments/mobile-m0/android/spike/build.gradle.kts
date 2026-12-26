plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val m0Lib = providers.gradleProperty("m0.lib").get()

android {
    namespace = "chat.dilla.m0"
    compileSdk = 36
    defaultConfig {
        applicationId = "chat.dilla.m0"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        // The commit the numbers belong to; with "+" when what the app is made of differs from it.
        fun git(vararg args: String) = providers.exec { commandLine("git", "-C", rootDir.path, *args) }
            .standardOutput.asText.get().trim()
        val changed = git("status", "--porcelain", "--", ".", "../crates/m0-core-ffi", "../Cargo.lock", "../../../core")
        val commit = git("rev-parse", "--short", "HEAD") + if (changed.isEmpty()) "" else "+"
        buildConfigField("String", "COMMIT", "\"$commit\"")
        versionName = commit // Android tells it of the installed app: scripts/emulator-b.mjs.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    buildFeatures { buildConfig = true }
    buildTypes {
        // Release code; `run-as`, which puts the store into the app's folder, needs a debuggable app.
        create("measure") {
            initWith(getByName("release"))
            isDebuggable = true
            versionNameSuffix = "-measure"
            signingConfig = signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    // Made by scripts/build-android.sh, stripped already.
    sourceSets.getByName("main").jniLibs.srcDir(project(":core").layout.buildDirectory.dir("jniLibs/$m0Lib"))
    // Trust in the certificate that scripts/tls-front.mjs made, and in no other.
    if (providers.gradleProperty("m0.tls").isPresent) sourceSets.getByName("measure").res.srcDir("${System.getenv("M0_OUT")}/state/tls/res")
    packaging { jniLibs.keepDebugSymbols += "**/*.so" }
}

dependencies {
    // On Android the jar has no library JNA could load; the aar has one for each processor.
    implementation(project(":core")) { exclude(group = "net.java.dev.jna") }
    implementation(project(":client")) { exclude(group = "net.java.dev.jna") }
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:1.9.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
}
