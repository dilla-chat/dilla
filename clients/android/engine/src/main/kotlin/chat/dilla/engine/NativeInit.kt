package chat.dilla.engine

import android.content.Context

/**
 * The engine's start on Android (clients/phone-engine/src/android.rs, SURFACE.md "The platform's side"), once per process
 * and before anything else of it runs: the app first loads the library through the system,
 * `System.loadLibrary("phone_engine")`, which runs its JNI_OnLoad (the Java VM for libwebrtc) and ties it to the app's class
 * loader (JNA's own loading, which the generated glue uses, does neither), and then calls [initAndroid] with the
 * application context for the audio stack. Until both ran, a voice call answers E_VOICE_NOT_READY. A second call does
 * nothing.
 */
object NativeInit {
    @JvmStatic
    external fun initAndroid(context: Context)
}
