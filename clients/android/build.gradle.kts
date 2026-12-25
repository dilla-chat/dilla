// Through `buildscript` and not `plugins`: a plugin's marker is one more download to pin.
buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:8.13.0")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.0.21")
        classpath("org.jetbrains.kotlin:compose-compiler-gradle-plugin:2.0.21")
    }
}

// With SHELL_OUT set, everything that is built goes there; without it, into the usual build folders.
val out: String? = System.getenv("SHELL_OUT")
allprojects {
    if (out != null) layout.buildDirectory = file("$out/gradle/$name")
}
