package chat.dilla.app

import android.Manifest
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import chat.dilla.screens.R as Words

/**
 * The walk through the real screens against the walk's test host (clients/android/scripts/live.sh starts it, and runs these one at a time).
 * What the host made, a throwaway account's secrets among it, is in a file of the shell's that live.sh pushes and takes away again; it is read
 * through the shell and printed nowhere. live.sh has the peer answer once the phone's message has reached it (clients/phone-engine/WALK.md).
 */
@RunWith(AndroidJUnit4::class)
class Walk {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext
    private fun word(id: Int, vararg args: Any) = context.getString(id, *args)
    /** What may not be printed: the walk's secrets, and the groups of the recovery key, as the page shows them one by one. */
    private var secrets = emptyList<String>()

    /** First: address, name, password, code, recovery key; Home shows the server, the channel reads and writes, and the DM is there. */
    @Test fun aPhoneIsAddedAndReadsAndWrites() {
        val world = World.read().also { secrets = it.secrets }
        until(hasText(word(Words.string.a1_start_instance_address)))
        fields()[1].performTextInput(world.address)
        press(word(Words.string.perm_connect))

        until(hasText(word(Words.string.onboarding_identity_username)))
        fields()[0].performTextInput(world.username)
        fields()[1].performTextInput(world.password)
        press(word(Words.string.a5_continue))

        until(hasText(word(Words.string.signin_totp_title)))
        fields()[0].performTextInput(world.code)
        press(word(Words.string.signin_totp_submit))

        until(hasText(word(Words.string.signin_key_title)), WAIT)
        fields()[0].performTextInput(world.recoveryKey)
        press(word(Words.string.signin_key_submit))

        readsAndWrites(world)
        // The DM, from the messages tab.
        compose.activityRule.scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        until(hasText(world.channel, substring = true))
        compose.onAllNodes(hasContentDescription(word(Words.string.search_group), substring = true) and hasClickAction()).onFirst().tap()
        // The conversation's row, by its last message: Home's voice row names the peer too.
        val conversation = says(world.peer) and says(world.dmText) and hasClickAction()
        until(conversation, WAIT)
        compose.onAllNodes(conversation).onFirst().tap()
        until(hasText(world.dmText, substring = true), WAIT)
    }

    /** Second, after live.sh has ended the app: it opens at Home without a sign-in, and the conversation is still there. */
    @Test fun afterARestartHomeComesWithoutASignIn() {
        val world = World.read().also { secrets = it.secrets }
        until(hasText(world.channel, substring = true), WAIT)
        compose.onAllNodes(hasText(world.channel, substring = true) and hasClickAction()).onFirst().tap()
        until(hasText(world.sentBefore, substring = true), WAIT)
    }

    /** Third, after live.sh has ended the app again: a call in the voice channel the peer is in, from Home and back to it. */
    @Test fun aVoiceCallFromHomeAndBack() {
        val world = World.read().also { secrets = it.secrets }
        // Asked at the first Join, by the system's own dialogs: given here instead.
        for (permission in listOf(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS)) {
            InstrumentationRegistry.getInstrumentation().uiAutomation.grantRuntimePermission(context.packageName, permission)
        }

        // Home's row of the channel, with the peer in it.
        val row = says(world.voice) and says(world.peer) and hasClickAction()
        until(row, WAIT)
        compose.onAllNodes(row).onFirst().tap()
        // The door: who is there, and nothing of a call yet.
        val join = hasText(word(Words.string.callStage_preview_join)) and hasClickAction()
        until(join, WAIT)
        until(says(world.peer))
        assertTrue("no call before Join", !inACall(state = null) && !VoiceCallService.isShowing(context))
        compose.onAllNodes(join).onFirst().tap()

        // The room: the peer speaks, its tone coming through the instance.
        val peerSpeaks = hasContentDescription(world.peer) and stands(Words.string.voice_room_speaking)
        until(peerSpeaks, WAIT)
        eventually("the notification and Telecom's call") { VoiceCallService.isShowing(context) && inACall() }

        // Mute and unmute, on the dock and from the notification: each shows what the other did.
        press(button(Words.string.android_mute))
        until(stands(Words.string.voice_room_you_muted))
        until(button(Words.string.voice_room_unmute))
        notification(Words.string.c_unmute)
        until(button(Words.string.android_mute))
        until(stands(Words.string.voice_room_you))
        notification(Words.string.android_mute)
        until(button(Words.string.voice_room_unmute))
        until(stands(Words.string.voice_room_you_muted))
        press(button(Words.string.voice_room_unmute))
        until(button(Words.string.android_mute))
        notification(Words.string.android_mute)
        until(button(Words.string.voice_room_unmute))
        press(button(Words.string.voice_room_unmute))
        until(button(Words.string.android_mute))

        // Back: the call goes on, and its bar leads back to the room.
        compose.activityRule.scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        val bar = says(word(Words.string.j3_home_during_voice_connected_in_room_return, world.voice)) and hasClickAction()
        until(bar, WAIT)
        press(bar)
        until(peerSpeaks, WAIT)

        press(button(Words.string.android_leave))
        until(row, WAIT)
        eventually("the notification and Telecom's call gone") { !VoiceCallService.isShowing(context) && !inACall(state = null) }
        until(row)
        assertTrue("no bar is left", compose.onAllNodes(bar).fetchSemanticsNodes().isEmpty())
    }

    /** A text or a spoken name that has [part] in it. */
    private fun says(part: String) = hasText(part, substring = true) or hasContentDescription(part, substring = true)
    private fun button(id: Int) = hasContentDescription(word(id)) and hasClickAction()
    private fun stands(id: Int) = SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, word(id))
    private fun press(matcher: SemanticsMatcher) {
        until(matcher)
        compose.onAllNodes(matcher).onFirst().tap()
    }

    /** The call's notification's action of that word, pressed as the shade presses it, once it is there. */
    private fun notification(id: Int) {
        eventually("the notification's ${word(id)}") { VoiceCallService.actionOf(context, word(id)) != null }
        checkNotNull(VoiceCallService.actionOf(context, word(id))).send()
    }

    private fun inACall(state: String? = "ACTIVE"): Boolean {
        val pipe = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("dumpsys telecom")
        return telecomHolds(ParcelFileDescriptor.AutoCloseInputStream(pipe).use { it.readBytes().decodeToString() }, context.packageName, state)
    }

    private fun eventually(what: String, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + STEP
        while (!condition()) {
            if (SystemClock.elapsedRealtime() > deadline) throw AssertionError("waited $STEP ms for $what")
            SystemClock.sleep(200)
        }
    }

    private fun readsAndWrites(world: World) {
        until(hasText(world.server, substring = true), WAIT)
        // Home is there: live.sh has the peer write now, as a device added later holds nothing from before it.
        InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("touch $HOME_MARK").close()
        until(hasText(world.channel, substring = true), WAIT)
        compose.onAllNodes(hasText(world.channel, substring = true) and hasClickAction()).onFirst().tap()
        until(hasText(world.channelText, substring = true), WAIT)
        fields()[0].performTextInput(world.sentBefore)
        compose.onAllNodes(hasContentDescription(word(Words.string.shell_composer_send)) and hasClickAction()).onFirst().tap()
        // The peer's answer: the phone's message reached it, and its own reaches the open page.
        until(hasText(world.answer, substring = true), WAIT)
    }

    private fun fields() = compose.onAllNodes(hasSetTextAction())
    /** Its click itself, not a touch where it is: the keyboard may stand over it. */
    private fun SemanticsNodeInteraction.tap() = performSemanticsAction(SemanticsActions.OnClick)
    private fun press(label: String) = compose.onAllNodes(hasText(label, substring = true) and hasClickAction()).onFirst().tap()
    /**
     * Until [matcher] is on the screen; else a picture of it for live.sh (a page with a secret shows black), and what is on it in the failure,
     * every secret of the walk and every part of one taken out first.
     */
    private fun until(matcher: SemanticsMatcher, ms: Long = STEP) {
        try {
            compose.waitUntil(ms) { compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty() }
        } catch (late: ComposeTimeoutException) {
            InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("screencap -p $PICTURE").close()
            Thread.sleep(2_000)
            // A field's text goes whole, however the key was typed into it; live.sh masks what is printed once more (scripts/phone-walk-mask.mjs).
            val tree = compose.onRoot(useUnmergedTree = false).printToString().lines().filterNot { "EditableText" in it || "InputText" in it }.joinToString("\n")
            val shown = secrets.sortedByDescending { it.length }.fold(tree) { text, secret -> text.replace(secret, "•") }
            throw AssertionError("not on the screen after $ms ms: ${matcher.description}\n$shown", late)
        }
    }

    private companion object {
        const val STEP = 15_000L
        const val WAIT = 60_000L
        const val PICTURE = "/data/local/tmp/dilla-walk-failed.png"
        const val HOME_MARK = "/data/local/tmp/dilla-walk-home"
    }
}

/** What live.sh put together from the walk's host: see clients/phone-engine/WALK.md and live.sh. */
private class World(json: JSONObject) {
    val address: String = json.getString("address")
    val username: String = json.getString("username")
    val password: String = json.getString("password")
    val recoveryKey: String = json.getString("recoveryKey")
    /** Fetched last, just before this test began. */
    val code: String = json.getString("code")
    val server: String = json.getString("serverName")
    val channel: String = json.getString("channelName")
    val peer: String = json.getString("peerName")
    val voice: String = json.getString("voiceName")
    val channelText: String = json.getString("channelText")
    val dmText: String = json.getString("dmText")
    /** The same in both tests, so that the second one finds what the first one wrote. */
    val sentBefore: String = json.getString("phoneText")
    val answer: String = json.getString("answer")
    val secrets: List<String> = listOf(password, code, recoveryKey) + recoveryKey.split(' ', '-').filter { it.length >= 3 } +
        recoveryKey.filter { it.isLetterOrDigit() }.chunked(4)

    companion object {
        private const val FILE = "/data/local/tmp/dilla-walk.json"
        fun read(): World {
            val pipe = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("cat $FILE")
            val text = ParcelFileDescriptor.AutoCloseInputStream(pipe).use { it.readBytes().decodeToString() }
            return World(JSONObject(text))
        }
    }
}
