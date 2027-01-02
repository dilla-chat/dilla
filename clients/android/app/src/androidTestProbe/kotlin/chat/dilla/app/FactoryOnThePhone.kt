package chat.dilla.app

import android.content.pm.ApplicationInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import chat.dilla.engine.voiceFactoryProbe
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The engine's WebRTC on the phone, in the release as R8 shrinks it (releaseTest, -PdillaReleaseTest; an engine built with
 * PHONE_ENGINE_PROBE=1): LiveKit's peer connection factory builds on a thread of the engine's own, through the glue as the
 * app calls it. It crashes the process without JNI_OnLoad (DillaApp loading the library through the system first), fails
 * with an UnsatisfiedLinkError without the library's JNI exports or with R8 stripping livekit.org.webrtc, and answers
 * E_VOICE_NOT_READY before initAndroid. releaseTest keeps, beyond the release's rules, only what the test runner takes from
 * the app (proguard-releasetest-rules.pro: androidx.tracing, kotlin); the engine's and LiveKit's classes are the release's.
 */
@RunWith(AndroidJUnit4::class)
class FactoryOnThePhone {
    @Test fun theWebRtcFactoryBuildsOnAThreadOfTheEngine() {
        val app = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext
        assertTrue("the app's own Application ran", app is DillaApp)
        assertFalse("the release build, not a debuggable one", app.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)
        // R8 ran: an app class that nothing keeps by name is renamed or gone. The name is put together at run time: R8 rewrites
        // a constant one given to Class.forName to the class's new name.
        val navigator = listOf("chat", "dilla", "app", "Navigator").joinToString(".")
        assertTrue("R8 shrank the app", runCatching { Class.forName(navigator) }.isFailure)
        voiceFactoryProbe()
    }
}
