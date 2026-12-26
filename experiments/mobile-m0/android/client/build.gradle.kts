// The Kotlin client of spike b: plain JVM and no class of Android's, so its tests run on this computer.
plugins {
    id("org.jetbrains.kotlin.jvm")
    application
}

kotlin { compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 } }
java { targetCompatibility = JavaVersion.VERSION_17 }

dependencies {
    implementation(project(":core"))
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:1.9.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("com.google.code.gson:gson:2.13.2")
}

// A suite that signs in starts its own test host and account (World.kt), which needs the release m0-peer. CallsTest needs one
// with calls, under a name of its own: a build without them, by another program, puts its m0-peer in the place of this one.
val peerForTest by tasks.registering(Exec::class) {
    outputs.upToDateWhen { false } // cargo knows
    commandLine("bash", "-euc", """
        . "${'$'}0"
        m0calls build --release -p m0-peer --features calls
        cp "${'$'}CARGO_TARGET_DIR/release/m0-peer" "${'$'}M0_OUT/bin/m0-peer-calls.new"
        mv "${'$'}M0_OUT/bin/m0-peer-calls.new" "${'$'}M0_OUT/bin/m0-peer-calls"
    """.trimIndent(), "$rootDir/../scripts/env.sh")
}
val hostLibrary = project(":core").layout.buildDirectory.dir("host")

// The program check-b.mjs talks to: m0gradle :client:installDist
application {
    mainClass = "chat.dilla.m0.client.MainKt"
    applicationDefaultJvmArgs = listOf("-Xmx256m", "-Djna.library.path=${hostLibrary.get().asFile.path}")
}
tasks.installDist { dependsOn(":core:buildForTest") }

tasks.test {
    dependsOn(":core:buildForTest", peerForTest)
    outputs.upToDateWhen { false } // The host and the library are no inputs Gradle knows.
    // The phones' folders, and not in /tmp. Those of the run before go when the next one starts.
    val phones = temporaryDir.resolve("phones")
    doFirst {
        phones.deleteRecursively()
        phones.mkdirs()
    }
    maxHeapSize = "256m" // What a phone may give an app.
    systemProperty("java.io.tmpdir", phones.path)
    systemProperty("jna.library.path", hostLibrary.get().asFile.path)
    testLogging {
        events("passed", "failed", "skipped")
        showStandardStreams = true
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
