package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Join while the system asks for the microphone: the waiting Join outlives the activity that asked (a turn of the phone). */
class JoinAskTest {
    private val waiting = WaitingJoin()
    private val granted = mutableSetOf<String>()
    private val refusals = object : Refusals { override var refused = emptySet<String>() }
    private val asked = mutableListOf<List<String>>()
    private val went = mutableListOf<String>()
    private fun activity(name: String) = JoinAsk(waiting, listOf("microphone", "notifications"), { it in granted }, refusals, { asked += it }, { channel, answer -> went += "$name $channel"; answer(null) })
    private fun JoinAsk.answered(vararg allowed: Pair<String, Boolean>) {
        granted += allowed.filter { it.second }.map { it.first }
        answered(mapOf(*allowed))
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

    @Test fun whatWasRefusedIsNotAskedAgain() {
        val activity = activity("one")
        activity.join("lounge") {}
        activity.answered("microphone" to true, "notifications" to false)
        activity.join("harbour") {}
        assertEquals(1, asked.size)
        assertEquals(listOf("one lounge", "one harbour"), went)
    }

    @Test fun aRefusalAnsweredToANewProcessIsKeptToo() {
        activity("one").answered("microphone" to false)
        activity("one").join("lounge") {}
        assertEquals(listOf(listOf("notifications")), asked)
    }

    @Test fun aGrantForThisTimeOnlyIsAskedForAgainOnceGone() {
        refusals.refused = setOf("microphone")
        granted += listOf("microphone", "notifications")
        activity("one").join("lounge") {}
        // Allowed in the settings meanwhile, and then "ask every time": the system expects the question.
        granted -= "microphone"
        activity("one").join("harbour") {}
        assertEquals(listOf(listOf("microphone")), asked)
    }
}
