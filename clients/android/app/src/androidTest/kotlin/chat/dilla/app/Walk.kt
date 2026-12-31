package chat.dilla.app

import android.os.ParcelFileDescriptor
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
        until(hasText(world.peer, substring = true), WAIT)
        compose.onAllNodes(hasText(world.peer, substring = true) and hasClickAction()).onFirst().tap()
        until(hasText(world.dmText, substring = true), WAIT)
    }

    /** Second, after live.sh has ended the app: it opens at Home without a sign-in, and the conversation is still there. */
    @Test fun afterARestartHomeComesWithoutASignIn() {
        val world = World.read().also { secrets = it.secrets }
        until(hasText(world.channel, substring = true), WAIT)
        compose.onAllNodes(hasText(world.channel, substring = true) and hasClickAction()).onFirst().tap()
        until(hasText(world.sentBefore, substring = true), WAIT)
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
