package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Join while the system asks for the microphone: the waiting Join outlives the activity that asked (a turn of the phone). */
class JoinAskTest {
    private val waiting = WaitingJoin()
    private var missing = listOf("microphone")
    private val asked = mutableListOf<List<String>>()
    private val went = mutableListOf<String>()
    private fun activity(name: String) = JoinAsk(waiting, { missing }, { asked += it }, { channel, answer -> went += "$name $channel"; answer(null) })

    @Test fun theActivityMadeAnewTakesUpTheWaitingJoin() {
        var answers = 0
        activity("first").join("lounge") { answers += 1 }
        assertEquals(listOf(listOf("microphone")), asked)
        assertEquals(emptyList<String>(), went)
        activity("second").answered()
        assertEquals(listOf("second lounge"), went)
        assertEquals(1, answers)
        activity("second").answered()
        assertEquals("once", listOf("second lounge"), went)
    }

    @Test fun ofTwoPressedWhileAskingTheLastWins() {
        val activity = activity("one")
        activity.join("lounge") {}
        activity.join("harbour") {}
        activity.answered()
        assertEquals(listOf("one harbour"), went)
    }

    @Test fun withNothingToAskItGoesAtOnce() {
        missing = emptyList()
        activity("one").join("lounge") {}
        assertEquals(emptyList<List<String>>(), asked)
        assertEquals(listOf("one lounge"), went)
    }
}
