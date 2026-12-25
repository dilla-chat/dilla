// Java, not Kotlin: the push libraries are built with Kotlin 2.3, which the compiler 2.0.21 cannot read.
plugins {
    id("com.android.application")
}

android {
    // No product's name in it, nor in the id: the push service sees the id, and a scan of apps on the phone sees the classes.
    namespace = "m0.spike.push"
    compileSdk = 36
    defaultConfig {
        applicationId = "m0.spike.push"
        minSdk = 30 // Below Android 11, other apps can read the folder that holds the push address for a moment.
        targetSdk = 35
        versionCode = 1
        versionName = "m0"
    }
    buildTypes {
        release { signingConfig = signingConfigs.getByName("debug") }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // Together they speak Web Push with the Google Play services on the phone, without a library of Google's messaging in the
    // app. The connector brings Tink, Google's open encryption library, which decrypts the body in the app.
    implementation("org.unifiedpush.android:connector:3.3.6")
    implementation("org.unifiedpush.android:embedded-fcm-distributor:3.1.0")
}
