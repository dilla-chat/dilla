package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Join while the system asks for the microphone: the waiting Join outlives the activity that asked (a turn of the phone). */
class JoinAskTest {
    private val waiting = WaitingJoin()
    private val granted = mutableSetOf<String>()
    private val asked = mutableListOf<List<String>>()
    private val went = mutableListOf<String>()
    private fun activity(name: String) = JoinAsk(waiting, { listOf("microphone", "notifications").filterNot { it in granted } }, { asked += it }, { channel, answer -> went += "$name $channel"; answer(null) })
    private fun JoinAsk.answered(vararg allowed: Pair<String, Boolean>) {
        granted += allowed.filter { it.second }.map { it.first }
        answered()
    }

    @Test fun theActivityMadeAnewTakesUpTheWaitingJoin() {
        var answers = 0
        activity("first").join("lounge") { answers += 1 }
        assertEquals(listOf(listOf("microphone", "notifications")), asked)
        assertEquals(emptyList<String>(), went)
        activity("second").answered("microphone" to true, "notifications" to true)
        assertEquals(listOf("second lounge"), went)
        assertEquals(1, answers)
        activity("second").answered()
        assertEquals("once", listOf("second lounge"), went)
    }

    @Test fun ofTwoPressedWhileAskingTheLastWins() {
        val activity = activity("one")
        activity.join("lounge") {}
        activity.join("harbour") {}
        activity.answered("microphone" to true)
        assertEquals(listOf("one harbour"), went)
    }

    @Test fun whatIsGrantedIsNeverAsked() {
        granted += listOf("microphone", "notifications")
        activity("one").join("lounge") {}
        assertEquals(emptyList<List<String>>(), asked)
        assertEquals(listOf("one lounge"), went)
    }

    /**
     * Closed without a choice, or denied once: the next Join asks again. After two real denials Android itself answers the request at once with no
     * dialog, so the app keeps no count of its own; the room's banner leads to the system's settings.
     */
    @Test fun whatIsNotGrantedIsAskedForAtTheNextJoin() {
        val activity = activity("one")
        activity.join("lounge") {}
        activity.answered("microphone" to false, "notifications" to false)
        activity.join("harbour") {}
        assertEquals(listOf(listOf("microphone", "notifications"), listOf("microphone", "notifications")), asked)
        activity.answered("microphone" to false, "notifications" to false)
        assertEquals(listOf("one lounge", "one harbour"), went)
    }

    @Test fun aGrantForThisTimeOnlyIsAskedForAgainOnceGone() {
        granted += listOf("microphone", "notifications")
        activity("one").join("lounge") {}
        granted -= "microphone"
        activity("one").join("harbour") {}
        assertEquals(listOf(listOf("microphone")), asked)
    }
}
