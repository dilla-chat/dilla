// Empty until spike b: the Kotlin client that spike's check drives. OkHttp is here already so that one task does all of
// M0's downloads for Android.
plugins {
    id("org.jetbrains.kotlin.jvm")
}

kotlin { compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 } }
java { targetCompatibility = JavaVersion.VERSION_17 }

dependencies {
    implementation(project(":core"))
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
}
