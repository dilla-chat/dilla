// The generated Kotlin and JNA on a plain JVM: the app gets the Android library beside it, the test the one of this
// computer.
plugins {
    id("org.jetbrains.kotlin.jvm")
}

val m0Lib = providers.gradleProperty("m0.lib").get()
val m0Out = System.getenv("M0_OUT") ?: error("M0_OUT is not set: source scripts/env.sh")
val hostLibrary = layout.buildDirectory.dir("host")
val smallStore = "$m0Out/state/seed-small"

kotlin {
    compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
    sourceSets.main { kotlin.srcDir("$m0Out/gen/kotlin/$m0Lib") }
}
java { targetCompatibility = JavaVersion.VERSION_17 }

dependencies {
    api("net.java.dev.jna:jna:5.19.1")
    testImplementation("junit:junit:4.13.2")
}

// The library and its Kotlin always come from one build, with `selftest` as in build-android.sh: the Kotlin names every
// function, and JNA refuses a library that lacks one. The library is copied, because other tasks build this crate
// without the feature.
val buildForTest by tasks.registering(Exec::class) {
    outputs.upToDateWhen { false } // cargo knows
    commandLine(
        "bash", "-euc",
        """
        . "$0"
        m0cargo build --release -p m0-core-ffi --features selftest
        mkdir -p "$1"
        cp "${'$'}CARGO_TARGET_DIR/release/libm0_core_ffi.so" "$1/"
        m0cargo run --release -p uniffi-bindgen -- generate --language kotlin --no-format \
          --out-dir "${'$'}M0_OUT/gen/kotlin/m0_core_ffi" "$1/libm0_core_ffi.so"
        [ -e "$2/store.json" ] || m0cargo run --release -p m0-seed -- offline --small --out "$2"
        """.trimIndent(),
        "$rootDir/../scripts/env.sh", hostLibrary.get().asFile.path, smallStore,
    )
}
tasks.compileKotlin { mustRunAfter(buildForTest) }
tasks.test {
    onlyIf("the test is of m0_core_ffi") { m0Lib == "m0_core_ffi" }
    dependsOn(buildForTest)
    inputs.dir(hostLibrary) // Else another library with the same Kotlin counts as tested.
    systemProperty("jna.library.path", hostLibrary.get().asFile.path)
    systemProperty("m0.store", smallStore)
    testLogging { events("passed", "failed", "skipped") }
}
