// The phone engine for Android: the Kotlin glue that UniFFI generates, the library for each ABI and LiveKit's Java classes
// (libwebrtc.jar, from the same SHA-256-checked archive as the libwebrtc the library links), all written by
// clients/phone-engine/build-android.sh into PHONE_ENGINE_OUT (by default the folder the script uses). None is in the
// repository. NativeInit (src/main/kotlin) is the one hand-written part.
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
        // An app that shrinks keeps what native code and JNA reach by name.
        consumerProguardFiles("consumer-rules.pro")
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

// The module has no annotations of its own, and extracting them would pull lint, the Kotlin compiler and IntelliJ's core into
// the build, none of them pinned in gradle/verification-metadata.xml.
tasks.matching { it.name.startsWith("extract") && it.name.endsWith("Annotations") }.configureEach { enabled = false }
// Packaging still reads the extraction's list of typedefs: with no annotations it is empty, written by a task of its own before.
for (variant in listOf("Debug", "Release")) {
    val typedefs = layout.buildDirectory.file(
        "intermediates/annotations_typedef_file/${variant.lowercase()}/extract${variant}Annotations/typedefs.txt",
    )
    val empty = tasks.register("emptyTypedefs$variant") {
        outputs.file(typedefs)
        doLast { typedefs.get().asFile.apply { parentFile.mkdirs(); writeText("") } }
    }
    tasks.matching { it.name == "sync${variant}LibJars" }.configureEach { dependsOn(empty) }
}

// Without the script's output there is nothing to build: say so before Kotlin does.
tasks.named("preBuild") {
    doFirst {
        check(file("$built/kotlin/chat/dilla/engine/phone_engine.kt").exists() && file("$built/libs/libwebrtc.jar").exists()) {
            "no engine glue or libwebrtc.jar in $built: run clients/phone-engine/build-android.sh first"
        }
    }
}

dependencies {
    // The generated glue calls the library through JNA; the aar brings JNA's own native part for each ABI.
    api("net.java.dev.jna:jna:5.19.1@aar")
    // LiveKit's livekit.org.webrtc classes, whose natives the library exports (check-engine-so.sh).
    api(files("$built/libs/libwebrtc.jar"))
}
