import org.gradle.api.tasks.testing.logging.TestExceptionFormat

// The app: the screens over the engine, a device of a real account on a real server. Until the engine's module is there it runs over an engine of
// its own with nothing in it (EmptyEngine), so that the pages, the navigation, the keys and the lifecycle can be tried.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val bothAbis = listOf("arm64-v8a", "x86_64")
val releaseAbis: List<String> =
    providers.gradleProperty("dillaAbis").map { it.split(',').map(String::trim).filter(String::isNotEmpty) }.getOrElse(bothAbis)

android {
    namespace = "chat.dilla.app"
    compileSdk = 36
    defaultConfig {
        applicationId = "chat.dilla"
        minSdk = 28
        targetSdk = 36
        // A release names its own (.github/workflows/android-release.yml: the tag's version, and X*10^7 + Y*10^5 + Z*10^3 + N).
        versionCode = providers.gradleProperty("dillaVersionCode").map(String::toInt).getOrElse(1)
        versionName = providers.gradleProperty("dillaVersionName").getOrElse("0.0.0-v0")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // No ABIs here: AGP joins defaultConfig's filters to each build type's, and the release names its own (below).
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint.checkReleaseBuilds = false
    // BuildConfig.DEBUG: Diag logs in a debug build alone, fixed when the app is built (check-phone-sources.mjs).
    buildFeatures.buildConfig = true
    // The native libraries stay uncompressed in the APK: the phone maps them from it (the smallest install, Play's layout;
    // build-android.sh links them 16 KB aligned, and scripts/check-android-apk.sh checks both).
    packaging { jniLibs { useLegacyPackaging = false } }
    buildTypes {
        // Only the ABIs the engine is built for (build-android.sh): the libraries JNA brings for others would let a phone
        // install an app whose engine it cannot load. Debug and releaseTest run on the emulator too.
        getByName("debug") { ndk { abiFilters += bothAbis } }
        // Not debuggable, so the app takes no loopback address (MainActivity: FLAG_DEBUGGABLE). Shrunk by R8: the engine's
        // consumer rules (clients/android/engine/consumer-rules.pro) keep what native code and JNA reach by name, LiveKit's
        // livekit.org classes among them (FactoryOnThePhone runs against this shrinking). Signed by android-release.yml,
        // never here.
        // The release: -PdillaAbis (android-release.yml: arm64-v8a, the phones; the alpha ships arm64 only), else both.
        getByName("release") {
            ndk { abiFilters += releaseAbis }
            isDebuggable = false
            isMinifyEnabled = true
            isShrinkResources = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = null
        }
        // The release as R8 makes it, signed with the debug key so that an instrumented test can run against it
        // (-PdillaReleaseTest: FactoryOnThePhone). Never published.
        create("releaseTest") {
            initWith(getByName("release"))
            // The emulator's ABI too, whatever -PdillaAbis says.
            ndk { abiFilters.clear(); abiFilters += bothAbis }
            signingConfig = signingConfigs.getByName("debug")
            matchingFallbacks += "release"
            proguardFile("proguard-releasetest-rules.pro")
            testProguardFiles("proguard-test-rules.pro")
        }
    }
    // -PdillaReleaseTest: the instrumented tests run against releaseTest, with the probe's test (src/androidTestProbe),
    // which needs an engine built with PHONE_ENGINE_PROBE=1 (build-android.sh).
    if (providers.gradleProperty("dillaReleaseTest").isPresent) {
        testBuildType = "releaseTest"
        sourceSets.getByName("androidTest").kotlin.srcDir("src/androidTestProbe/kotlin")
    }
}
kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
        allWarningsAsErrors = true
    }
}
tasks.withType<Test>().configureEach {
    // The shared view-model cases (VoiceCasesTest): a change of them runs the tests again.
    inputs.dir(rootProject.file("../phone-core/cases")).withPathSensitivity(PathSensitivity.RELATIVE)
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
    // A voice call's system side (VoiceCallService.kt): Telecom's self-managed call on minSdk 28, and the CallStyle notification
    // (androidx.core, which it brings). 1.0.1: the last release built against Kotlin 2.0's standard library, which the app compiles with.
    implementation("androidx.core:core-telecom:1.0.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4:1.10.6")
    androidTestImplementation("androidx.test:runner:1.5.0")
    androidTestImplementation("androidx.test.ext:junit:1.1.5")
}
