package chat.dilla.gallery

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performTextReplacement
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.SecretPages
import chat.dilla.model.Secret
import chat.dilla.you.ConfirmState
import chat.dilla.you.DevicesAction
import chat.dilla.you.DevicesScreen
import chat.dilla.you.KeyAskAction
import chat.dilla.you.KeyAskScreen
import chat.dilla.you.KeyAskState
import chat.dilla.you.SignInAction
import chat.dilla.you.SignInSettingsScreen
import chat.dilla.you.SignInSheet
import chat.dilla.you.YouAction
import chat.dilla.you.YouPage
import chat.dilla.you.YouScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** You, and the settings of the account: who one is, how one signs in, the devices, signing out. */
class YouTest : OnPhone(you) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(said: String): SemanticsNode = stops().first { it.speech().firstOrNull() == said }
    private val asked = mutableListOf<Any>()

    @Test fun youSaysWhatEachRowHas() = show({ YouScreen(youTab) { asked += it } }) {
        for (row in listOf("Profile", "Sign-in · 8 of 10 codes left", "Devices & sync · 2 devices", "Notifications · Direct messages, calls", "Voice & audio", "Appearance", "Storage · 412 MB", "Privacy · 2 blocked", "Safety numbers", "About, host and diagnostics")) {
            assertTrue("$row in ${speech()}", speech().any { it == row })
        }
        assertTrue("${speech()}", says("Status: online. Change status") && says("Ada · @ada · chat.midgard.example"))
        stops().first { it.speech().joinToString(" · ") == "Devices & sync · 2 devices" }.press()
        stop("Sign out").press()
        stop("Delete account").press()
        assertEquals(listOf<Any>(YouAction.Open(YouPage.Devices), YouAction.SignOut, YouAction.DeleteAccount), asked)
    }

    /** Signing out needs the 52 characters: until they are all there it cannot be done, also by a stray tap. The page is kept from captures. */
    @Test fun signOutWaitsForAllFiftyTwo() {
        var state by mutableStateOf(signOut)
        val covered = mutableListOf<Boolean>()
        show({ CompositionLocalProvider(LocalSecretPages provides remember { SecretPages { covered += it } }) { KeyAskScreen(state) { asked += it } } }) {
            assertTrue("${speech()}", says("This device is removed from your account and its data here is cleared.") && says("22 of 52 characters"))
            assertTrue(isOff("Sign out"))
            compose.runOnIdle { state = state.copy(key = Secret(Cast.Secrets.recoveryKey.dropLast(1))) }
            assertTrue(isOff("Sign out"))
            compose.runOnIdle { state = state.copy(key = Secret(Cast.Secrets.recoveryKey)) }
            compose.waitForIdle()
            assertTrue(!isOff("Sign out"))
            button("Sign out").fetchSemanticsNode().press()
            assertEquals(listOf<Any>(KeyAskAction.Go), asked.filter { it == KeyAskAction.Go })
            assertEquals(listOf(true), covered)
        }
    }

    /** Removing another device does nothing by itself: it opens the page that asks for the key, which names the device and what follows. */
    @Test fun removingADeviceAsksForTheKeyFirst() {
        show({ DevicesScreen(devices) { asked += it } }) {
            assertTrue("${speech()}", says("Removing a device signs it out everywhere and needs your recovery key."))
            // The device reads as a row, and Remove is a button of its own after it.
            val all = stops()
            val row = all.indexOfFirst { it.speech().joinToString(" · ") == "Ada’s MacBook · active now" }
            assertTrue("${speech()}", row >= 0 && all[row + 1].speech() == listOf("Remove · Ada’s MacBook"))
            all[row + 1].press()
            assertEquals(listOf<Any>(DevicesAction.Remove(macBook.id)), asked)
        }
        asked.clear()
        show({ KeyAskScreen(KeyAskState(macBook, Secret(""), signOut.helpers, problem = null, busy = false)) { asked += it } }) {
            assertTrue("${speech()}", says("Remove Ada’s MacBook?") && says("Removing a device signs it out everywhere and needs your recovery key.") && isOff("Remove"))
        }
    }

    /** Removing a second factor says what is lost first, and the last one cannot go. */
    @Test fun removingAFactorSaysWhatIsLost() {
        show({ SignInSettingsScreen(signInSettings.copy(sheet = SignInSheet.RemoveFactor(app, isLast = false))) { asked += it } }) {
            assertTrue("${speech()}", says("Remove the authenticator app?") && says("You can no longer sign in on a new device with it. Devices that are already set up keep working."))
            button("Remove").fetchSemanticsNode().press()
            assertEquals(listOf<Any>(SignInAction.RemoveForGood(app.id)), asked)
        }
        asked.clear()
        show({ SignInSettingsScreen(signInSettings.copy(factors = listOf(phoneKey), sheet = SignInSheet.RemoveFactor(phoneKey, isLast = true))) { asked += it } }) {
            assertTrue("${speech()}", says("Remove Ada’s phone?") && says("This is your only second factor. Add another one before you remove it.") && speech().none { it == "Remove" })
        }
    }

    /** Before any change to sign-in: the password, kept from captures, and what went wrong. */
    @Test fun aChangeAsksToConfirmItIsYou() {
        val covered = mutableListOf<Boolean>()
        fun confirm(state: ConfirmState) = signInSettings.copy(sheet = SignInSheet.Confirm(state))
        show({ CompositionLocalProvider(LocalSecretPages provides remember { SecretPages { covered += it } }) { SignInSettingsScreen(confirm(ConfirmState(Secret(""), wrong = false, tookTooLong = false, busy = false))) { asked += it } } }) {
            assertTrue("${speech()}", says("Confirm it is you") && says("Type your password to change how you sign in.") && says("Use a code or a passkey") && isOff("Continue"))
            assertEquals(listOf(true), covered)
        }
        show({ SignInSettingsScreen(confirm(ConfirmState(Secret(Cast.Secrets.password), wrong = true, tookTooLong = false, busy = false))) {} }) { assertTrue("${speech()}", says("That password did not work.")) }
        show({ SignInSettingsScreen(confirm(ConfirmState(Secret(""), wrong = false, tookTooLong = true, busy = false))) {} }) { assertTrue("${speech()}", says("That took too long. Confirm it is you again.")) }
        // The rows themselves change nothing: each asks first.
        asked.clear()
        show({ SignInSettingsScreen(signInSettings) { asked += it } }) {
            assertTrue("${speech()}", says("Any change here first asks you to confirm it is you."))
            val all = stops()
            val row = all.indexOfFirst { it.speech().joinToString(" · ") == "Authenticator app" }
            assertTrue("${speech()}", row >= 0 && all[row + 1].speech() == listOf("Remove · Authenticator app"))
            all[row + 1].press()
            assertEquals(listOf<Any>(SignInAction.Remove(app.id)), asked)
        }
    }

    /** A save that fails keeps what was typed, and says so. */
    @Test fun whatWasTypedInAProfileSurvivesASaveThatFails() = gallery("id" to "M-1.1") {
        compose.onNode(hasSetTextAction() and hasText("Display name", substring = true)).performTextReplacement("Ada of the bridge")
        button("Save").fetchSemanticsNode().press()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Dilla could not save this."))
        val field = compose.onNode(hasSetTextAction() and hasText("Display name", substring = true)).fetchSemanticsNode()
        assertEquals("Ada of the bridge", field.config.getOrNull(SemanticsProperties.EditableText)?.text)
        assertTrue("${speech()}", says("Name, status and bio are stored readable by the host, unlike messages."))
    }

    /** Sync is the person's: it says how it is, and changes only when they change it. */
    @Test fun syncSaysOnOrOff() = gallery("id" to "M-1.3") {
        assertTrue("${speech()}", says("Sync · Read marks, blocks and settings follow you to your other devices.") && says("On"))
        stops().first { it.speech().joinToString(" · ").startsWith("Sync · Read") }.press()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Off"))
    }

    /** Before the factors have come, nothing is said of how many codes are left: no "0 of 10". */
    @Test fun noCountBeforeItCame() {
        show({ YouScreen(youTab.copy(codesLeft = null)) {} }) { assertTrue("${speech()}", speech().any { it == "Sign-in" } && !says("codes left")) }
        show({ SignInSettingsScreen(signInSettings.copy(codesLeft = null)) {} }) { assertTrue("${speech()}", speech().any { it == "Backup codes" } && !says(" left")) }
    }
}

