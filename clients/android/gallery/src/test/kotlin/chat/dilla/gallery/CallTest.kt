package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasText
import chat.dilla.call.CallAction
import chat.dilla.call.CallPhase
import chat.dilla.call.CallScreen
import chat.dilla.call.CallState
import chat.dilla.conversation.ConversationAction
import chat.dilla.model.CallBarAction
import chat.dilla.model.Mic
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Our own screen of a DM call, and the conversation beside it. */
class CallTest : OnPhone(call) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(said: String): SemanticsNode = stops().first { it.speech().firstOrNull() == said }
    private fun drawn(text: String) = compose.onAllNodes(hasText(text), useUnmergedTree = true).fetchSemanticsNodes().filter { it.boundsInRoot.height > 0 }
    private val asked = mutableListOf<Any>()
    private var shown by mutableStateOf(callWithMira)
    private fun call(state: CallState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) {
        asked.clear()
        shown = state
        show({ CallScreen(shown) { asked += it } }, width, height, text, test = test)
    }

    /** Mute at the bottom left and End at the bottom right, to be found without looking, in every phase that has them and at every size. */
    @Test fun endIsWhereTheDesignPutsItInEveryPhase() {
        val sizes = listOf(Triple(412, 915, 1f), Triple(360, 640, 1f), Triple(412, 915, 2f), Triple(360, 640, 2f))
        for (state in listOf(callWithMira, callWithMira.copy(phase = CallPhase.Ringing), callWithMira.copy(dock = callWithMira.dock.copy(mic = Mic.Off)))) for ((width, height, text) in sizes) call(state, width, height, text) {
            val where = "${state.phase} at $width x $height, $text"
            val end = stop("End").boundsInRoot
            val mute = stops().first { it.speech().firstOrNull() in setOf("Mute", "Mic off") }.boundsInRoot
            val others = listOf("Sound output: Earpiece. Change", "Message").map { stop(it).boundsInRoot }
            assertTrue("$where: End after all", stops().last { it.speech().isNotEmpty() }.speech().first() == "End")
            assertTrue("$where: End at the right $end", (others + mute).all { end.right >= it.right - 1 })
            assertTrue("$where: End at the bottom $end", (others + mute).all { end.bottom >= it.bottom - 1 } && end.bottom > height * 0.6f * content.resources.displayMetrics.density)
            assertTrue("$where: Mute at the left $mute", (others + end).all { mute.left <= it.left + 1 })
        }
    }

    @Test fun endingCannotBePressedTwice() = call(callWithMira) {
        val end = stop("End")
        assertTrue(end.press())
        end.press()
        compose.waitForIdle()
        assertEquals(listOf<Any>(CallAction.End), asked)
    }

    /** At the largest text the four are two rows of two, and each keeps its word. */
    @Test fun fourButtonsBecomeTwoRowsAtTheLargestText() = call(callWithMira, text = 2f) {
        val buttons = listOf("Mute", "Sound output: Earpiece. Change", "Message", "End").map { stop(it).boundsInRoot }
        assertEquals("two rows", 2, buttons.map { it.top.toInt() / 10 }.distinct().size)
        assertTrue("two in each: $buttons", buttons[0].top == buttons[1].top && buttons[2].top == buttons[3].top && buttons[2].top > buttons[0].bottom - 1)
        for (word in listOf("Mute", "Earpiece", "Message", "End")) assertTrue(word, drawn(word).isNotEmpty())
    }

    @Test fun everyEndSaysWhatHappened() {
        for ((phase, words) in listOf(
            CallPhase.Ended("00:42") to listOf("Call ended · 00:42"),
            CallPhase.NoAnswer to listOf("No answer.", "Call again"),
            CallPhase.Declined to listOf("Mira declined.", "Call again"),
            CallPhase.NotRung to listOf("Mira not rung: called too recently."),
            CallPhase.Offline to listOf("Mira’s devices are offline. Nothing rang.", "Call again"),
        )) call(callWithMira.copy(phase = phase)) {
            for (word in words + "Back to the conversation") assertTrue("$phase: $word in ${speech()}", says(word))
            assertTrue("$phase: ${speech()}", speech().none { it == "End" || it == "Mute" || it == "Call again" && "Call again" !in words })
            stop("Back to the conversation").press()
            if ("Call again" in words) stop("Call again").press()
            compose.waitForIdle()
            assertEquals(listOfNotNull(CallAction.BackToConversation, CallAction.CallAgain.takeIf { "Call again" in words }), asked)
        }
    }

    /** The conversation beside the call: the bar above the field, a tap on it back to the call, and the header says so. */
    @Test fun readingTheConversationKeepsTheCallBar() = gallery("id" to "DMInCall") {
        assertTrue("${speech()}", says("Mira · in a call with you") && says("Voice connected, call with Mira. Return to the call"))
        assertTrue("no second way to call: ${speech()}", speech().none { it == "Call Mira" })
    }
    @Test fun theBarLeadsBackToTheCall() = gallery("walk" to "6") {
        assertTrue(stop("Message").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Voice connected, call with Mira. Return to the call"))
        assertTrue(stop("Voice connected, call with Mira. Return to the call").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Mira · speaking"))
    }

    /** The time goes on, but a reader is not told each second: it is there when the reader comes to it. */
    @Test fun theTimeIsNotSpokenEverySecond() = call(callWithMira) {
        val live = parts().filter { SemanticsProperties.LiveRegion in it.config }
        compose.runOnIdle { shown = callWithMira.copy(phase = CallPhase.Live("00:43", speaking = true)) }
        compose.waitForIdle()
        val after = parts().filter { SemanticsProperties.LiveRegion in it.config }
        assertTrue("$live / $after", (live + after).none { node -> node.speech().any { "00:4" in it } })
        assertTrue("${speech()}", says("Voice connected · 00:43"))
    }

    /** The microphone was never allowed: the call goes on, listening only, and says so, with the way to the settings. */
    @Test fun aBlockedMicrophoneSaysWhatTheOtherHears() = call(callWithMira.copy(phase = CallPhase.Live("00:05", speaking = false), dock = callWithMira.dock.copy(mic = Mic.Off))) {
        assertTrue("${speech()}", says("The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk.") && says("Mira · hears nothing from you"))
        stop("Settings").press()
        stop("Mic off").press()
        compose.waitForIdle()
        assertEquals(listOf<Any>(CallAction.OpenSettings, CallAction.OpenSettings), asked)
    }

    /** Path 6 from our screen: speak, mute and unmute, end, and back to the conversation. */
    @Test fun pathSixCanBeWalkedByTouch() = gallery("walk" to "6") {
        assertTrue("${speech()}", says("Mira · speaking") && says("Voice connected · 00:42"))
        assertTrue(stop("Mute").press())
        compose.waitForIdle()
        assertTrue(stop("Unmute").press())
        compose.waitForIdle()
        assertTrue(stop("Sound output: Earpiece. Change").press())
        compose.waitForIdle()
        assertTrue(stops().first { it.speech().firstOrNull()?.startsWith("Speaker") == true }.press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Sound output: Speaker. Change"))
        assertTrue(stop("End").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Call ended · 00:42"))
        assertTrue(stop("Back to the conversation").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Message Mira") && !says("call with Mira"))
    }

    /** A call is known by its conversation, never by a name: another Mira's conversation is not the one in the call, and keeps its way to call. */
    @Test fun anotherOfTheSameNameIsNotInTheCall() {
        val otherMira = duringTheCall.place.let { it as chat.dilla.conversation.Place.Dm }.person.copy(id = idOf("mira-2"), handle = "mira.k")
        val other = duringTheCall.copy(id = otherMira.id, place = chat.dilla.conversation.Place.Dm(otherMira, "@mira.k · online"))
        show({ chat.dilla.conversation.ConversationScreen(other) { _, _ -> } }) {
            assertTrue("${speech()}", !says("in a call with you") && speech().any { it == "Call Mira" } && says("Mira · @mira.k · online"))
        }
        show({ chat.dilla.conversation.ConversationScreen(duringTheCall) { _, _ -> } }) { assertTrue("${speech()}", says("Mira · in a call with you")) }
        // A call whose title is not the name shown is found by its conversation all the same.
        val titled = duringTheCall.copy(callBar = duringTheCall.callBar!!.copy(place = chat.dilla.model.CallPlace.Dm(duringTheCall.id, "Mira K.")))
        show({ chat.dilla.conversation.ConversationScreen(titled) { _, _ -> } }) { assertTrue("${speech()}", says("Mira · in a call with you")) }
    }

    /** A microphone the phone does not have is not a blocked one: it says so with the voice room's words, and offers no settings. */
    @Test fun aMissingMicrophoneIsNotABlockedOne() = call(callWithMira.copy(phase = CallPhase.Live("00:05", speaking = false), dock = callWithMira.dock.copy(mic = Mic.Off), micMissing = true)) {
        assertTrue("${speech()}", says("No microphone found. You can listen.") && !says("blocked") && speech().none { it == "Settings" } && says("Mira · hears nothing from you"))
        // The dock's microphone is no button then: it says what the banner says.
        assertTrue("${speech()}", speech().none { it == "Mic off" } && stops().any { it.speech().firstOrNull() == "No microphone found. You can listen." && SemanticsProperties.Disabled in it.config })
    }
}

