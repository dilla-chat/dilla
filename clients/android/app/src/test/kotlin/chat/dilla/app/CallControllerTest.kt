package chat.dilla.app

import android.media.AudioManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * The system's call against a fake engine and a fake Telecom and service (phone voice plan, task A4): every way out ends the call with the
 * microphone closed and the service stopped, one call at a time, a leave beside a join acts at once, and the service never outlives the engine's
 * call. The iPhone's CallTests hold the same rules for CallKit.
 */
class CallControllerTest {
    private val mainThread = Executors.newSingleThreadExecutor { Thread(it, "main") }
    private val main = mainThread.asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val callsThread = Executors.newSingleThreadExecutor { Thread(it, "voice") }
    private val urgentThread = Executors.newSingleThreadExecutor { Thread(it, "voice-now") }
    private val voice = FakeVoice()
    private val system = FakeSystem()
    private val life = FakeLife()
    private val line = VoiceLine(scope, callsThread.asCoroutineDispatcher(), urgentThread.asCoroutineDispatcher()) { voice }
    private val notes = mutableListOf<VoiceNote>()
    private val controller = CallController(system, line, life).also { c -> c.note = { notes += it } }

    @After fun end() {
        scope.cancel()
        listOf(mainThread, callsThread, urgentThread).forEach { it.shutdownNow() }
    }

    private fun <T> onMain(body: suspend () -> T): T = runBlocking(main) { body() }
    private fun settle() = onMain { line.settled() }
    private fun joined(micAllowed: Boolean = true): UUID {
        assertNull(onMain { controller.join(CHANNEL, micAllowed) })
        settle()
        return system.call!!
    }

    @Test fun theNotificationsLeaveEndsTheCallWithTheMicrophoneClosed() {
        joined()
        assertTrue("the microphone is open in the call", voice.microphoneOpen)
        assertTrue(system.serviceRunning)
        onMain { controller.leave() }
        settle()
        assertEquals("the engine leaves once", 1, voice.leaves)
        assertFalse("the microphone is closed", voice.microphoneOpen)
        assertFalse("the service stopped", system.serviceRunning)
        assertFalse("the notification went", system.notificationShown)
        assertEquals(listOf("start true", "connected", "shown On", "ended failed=false report=true"), system.told)
        assertFalse(controller.isLive)
        assertEquals(1, life.ended)
    }

    @Test fun telecomsDisconnectEndsTheCallWithTheMicrophoneClosed() {
        val call = joined()
        onMain { controller.telecomDisconnected(call) }
        settle()
        assertEquals(1, voice.leaves)
        assertFalse(voice.microphoneOpen)
        assertFalse(system.serviceRunning)
        // Telecom ended it: it is not told again.
        assertEquals("ended failed=false report=false", system.told.last())
        assertFalse(controller.isLive)
    }

    @Test fun theTaskSwipedAwayEndsTheCallWithTheMicrophoneClosed() {
        joined()
        onMain { controller.taskRemoved() }
        settle()
        assertEquals(1, voice.leaves)
        assertFalse(voice.microphoneOpen)
        assertFalse(system.serviceRunning)
        assertFalse(controller.isLive)
    }

    @Test fun everyWayOutLeavesOnceEvenWhenAskedTwice() {
        val call = joined()
        onMain {
            controller.leave()
            controller.telecomDisconnected(call)
            controller.taskRemoved()
        }
        settle()
        assertEquals(1, voice.leaves)
        assertEquals(1, system.ends)
    }

    @Test fun aSecondJoinWhileACallLivesIsBusyAndStartsNoSecondService() {
        joined()
        assertEquals("E_CALL_BUSY", onMain { controller.join(CHANNEL, true) })
        settle()
        assertEquals(1, system.starts)
        assertEquals(1, voice.joins)
        assertTrue("the first call goes on", voice.microphoneOpen)
    }

    // The room pressed last wins; a queued move reaches the engine only while its call lives.

    /** A join of [CHANNEL] under way at the engine. */
    private fun joiningUnderWay() {
        voice.joinGate = CountDownLatch(1)
        assertNull(onMain { controller.join(CHANNEL, true) })
        waitFor { voice.channels.size == 1 }
    }

    @Test fun anotherRoomPressedDuringAJoinMovesTheCallThereAfterIt() {
        joiningUnderWay()
        assertNull(onMain { controller.join(OTHER, true) })
        voice.joinGate.countDown()
        settle()
        assertEquals(listOf(CHANNEL, OTHER), voice.channels.toList())
        assertEquals("one call of the system's", 1, system.starts)
        assertTrue(controller.isLive)
        assertTrue(voice.microphoneOpen)
    }

    @Test fun aRoomPressedThenLeaveIsNeverJoined() {
        joiningUnderWay()
        onMain { controller.join(OTHER, true); controller.leave() }
        assertTrue(voice.left.await(5, TimeUnit.SECONDS))
        voice.joinGate.countDown()
        settle()
        assertEquals(listOf(CHANNEL), voice.channels.toList())
        assertEquals(1, voice.leaves)
        assertFalse(voice.microphoneOpen)
        assertFalse(controller.isLive)
    }

    @Test fun aRoomPressedDuringAJoinThatFailsIsNeverJoined() {
        voice.joinFails = "E_NETWORK"
        joiningUnderWay()
        onMain { controller.join(OTHER, true) }
        voice.joinGate.countDown()
        settle()
        assertEquals(listOf(CHANNEL), voice.channels.toList())
        assertFalse(controller.isLive)
        assertFalse(system.serviceRunning)
    }

    @Test fun twoRoomsPressedThenLeaveAreNeverJoined() {
        joiningUnderWay()
        onMain { controller.join(OTHER, true); controller.join(THIRD, true); controller.leave() }
        assertTrue(voice.left.await(5, TimeUnit.SECONDS))
        voice.joinGate.countDown()
        settle()
        assertEquals(listOf(CHANNEL), voice.channels.toList())
    }

    @Test fun ofTwoRoomsPressedOnlyTheLastIsJoined() {
        joiningUnderWay()
        onMain { controller.join(OTHER, true); controller.join(THIRD, true) }
        voice.joinGate.countDown()
        settle()
        assertEquals(listOf(CHANNEL, THIRD), voice.channels.toList())
        assertTrue(controller.isLive)
    }

    @Test fun aJoinTheLeaveOvertakesOnItsWayToTheEngineIsLeftAgain() {
        voice.beforeJoin = { onMain { controller.leave() }; waitFor { voice.leaves == 1 } }
        onMain { controller.join(CHANNEL, true) }
        settle()
        assertEquals("the stale call is left too", 2, voice.leaves)
        assertFalse(voice.microphoneOpen)
        assertFalse(controller.isLive)
    }

    @Test fun aLeaveDuringAnInFlightJoinActsAtOnce() {
        voice.joinGate = CountDownLatch(1)
        assertNull(onMain { controller.join(CHANNEL, true) })
        // The join is under way on the engine's thread; the leave does not wait for it.
        onMain { controller.leave() }
        assertTrue("the leave reached the engine while the join was still under way", voice.left.await(5, TimeUnit.SECONDS))
        assertFalse(voice.microphoneOpen)
        voice.joinGate.countDown()
        settle()
        assertEquals(1, voice.leaves)
        // The join answered E_CANCELLED after the leave: it counts for nothing, the call is not reported connected.
        assertFalse("connected" in system.told)
        assertFalse(system.serviceRunning)
        assertEquals(1, system.ends)
        assertFalse(controller.isLive)
    }

    @Test fun aJoinThatAnswersAfterALeaveCountsForNothing() {
        voice.joinGate = CountDownLatch(1)
        onMain { controller.join(CHANNEL, true) }
        waitFor { voice.channels.size == 1 }
        onMain { controller.leave() }
        voice.left.await(5, TimeUnit.SECONDS)
        voice.joinGate.countDown()
        settle()
        // No put-back of anything, no hold sent, the notification is not drawn again.
        assertEquals(listOf("interrupted false", "join true", "leave"), voice.asked)
        assertFalse(system.told.any { it.startsWith("shown") })
    }

    @Test fun theEnginesEndStopsTheServiceAndTheNotification() {
        val call = joined()
        voice.endsByItself()
        onMain { controller.roomChanged(call, voice.callView()) }
        settle()
        assertFalse(system.serviceRunning)
        assertFalse(system.notificationShown)
        assertEquals("ended failed=false report=true", system.told.last())
        // Nothing is asked of the engine: its call is over.
        assertEquals(0, voice.leaves)
        assertFalse(controller.isLive)
        assertEquals(1, life.ended)
    }

    @Test fun aClientThatStoppedEndsTheServiceToo() {
        val call = joined()
        // The client was stopped under the call (wind_up ends it first): the room is gone.
        onMain { controller.roomChanged(call, null) }
        settle()
        assertFalse(system.serviceRunning)
        assertFalse(controller.isLive)
    }

    @Test fun noRoomYetWhileJoiningEndsNothing() {
        voice.joinGate = CountDownLatch(1)
        onMain { controller.join(CHANNEL, true) }
        // A reading made before the join went through says nothing of the call.
        assertNull(controller.joined)
        onMain { controller.roomChanged(system.call!!, null) }
        assertTrue(system.serviceRunning)
        voice.joinGate.countDown()
        settle()
        assertTrue(system.serviceRunning)
        assertTrue(controller.isLive)
    }

    @Test fun aRefusedStartEndsTheCallWithoutAJoin() {
        system.startFails = true
        assertNull(onMain { controller.join(CHANNEL, true) })
        settle()
        assertEquals(0, voice.joins)
        assertFalse(system.serviceRunning)
        assertEquals(listOf(VoiceNote.StartRefused), notes)
        assertFalse(controller.isLive)
        assertEquals(1, life.ended)
    }

    @Test fun aJoinWhoseCallerIsCancelledDuringTheStartEndsTheCallWithoutARefusal() {
        system.startGate = kotlinx.coroutines.CompletableDeferred()
        val joining = scope.launch { controller.join(CHANNEL, true) }
        waitFor { system.starts == 1 }
        onMain { joining.cancel() }
        settle()
        assertFalse(controller.isLive)
        assertFalse(system.serviceRunning)
        assertEquals(emptyList<VoiceNote>(), notes)
        assertEquals(0, voice.joins)
    }

    @Test fun aJoinThatFailsEndsTheSystemsCall() {
        voice.joinFails = "E_NETWORK"
        onMain { controller.join(CHANNEL, true) }
        settle()
        assertFalse(system.serviceRunning)
        assertEquals("ended failed=true report=true", system.told.last())
        assertEquals(listOf(VoiceNote.JoinFailed), notes)
        assertFalse(controller.isLive)
    }

    @Test fun telecomsInactiveIsTheEnginesHold() {
        val call = joined()
        onMain { controller.telecomInactive(call, true) }
        onMain { controller.telecomInactive(call, false) }
        settle()
        assertEquals(listOf("interrupted false", "join true", "interrupted true", "interrupted false", "route"), voice.asked)
    }

    @Test fun aHoldTelecomLeavesIsLiftedByTheResumeTap() {
        val call = joined()
        // A phone call took the line and ended: Telecom leaves the voice call on hold, and says nothing more.
        onMain { controller.telecomInactive(call, true) }
        settle()
        onMain { controller.resume() }
        settle()
        assertEquals("resume", system.told.last { it == "resume" })
        assertEquals(listOf("interrupted false", "join true", "interrupted true", "interrupted false", "route"), voice.asked)
    }

    @Test fun aResumeTelecomRefusesKeepsTheHold() {
        val call = joined()
        onMain { controller.telecomInactive(call, true) }
        system.resumes = false
        onMain { controller.resume() }
        settle()
        assertEquals(listOf("interrupted false", "join true", "interrupted true"), voice.asked)
        // Nothing to resume without a hold.
        onMain { controller.telecomInactive(call, false) }
        settle()
        val told = system.told.size
        onMain { controller.resume() }
        assertEquals(told, system.told.size)
    }

    @Test fun aHoldDuringTheJoinReachesTheEngineBeforeTheJoinAnswers() {
        // Again and again: the hold lands before the telling that precedes the join, or beside the join, in either order on the
        // engine's threads; whichever the engine hears last says the hold as it is, so the call it starts is held every time.
        repeat(30) {
            voice.joinGate = CountDownLatch(1)
            onMain { controller.join(CHANNEL, true) }
            val call = system.call!!
            onMain { controller.telecomInactive(call, true) }
            // The join is still under way: the engine holds the call it starts.
            waitFor { voice.engineHeld }
            voice.joinGate.countDown()
            settle()
            assertTrue(voice.engineHeld)
            assertFalse("the microphone never opens", voice.microphoneOpen)
            onMain { controller.leave() }
            settle()
        }
    }

    @Test fun aCallThatEndedHeldTellsTheNextJoinNothingOfIt() {
        val call = joined()
        onMain { controller.telecomInactive(call, true) }
        settle()
        // The engine's end of a held call: the hold ends with it, in the engine.
        voice.endsByItself()
        onMain { controller.roomChanged(call, voice.callView()) }
        settle()
        voice.asked.clear()
        joined()
        // The hold as it stands is told before every join, un-held included: a false with no call opens nothing.
        assertEquals(listOf("interrupted false", "join true"), voice.asked)
        assertTrue("the new call's microphone opens", voice.microphoneOpen)
    }

    @Test fun aHoldToldJustAfterTheEnginesEndIsNotTheNextCallsHold() {
        val call = joined()
        // The engine ended the call; Telecom's hold lands before roomChanged has run: the engine keeps it for the next call.
        voice.endsByItself()
        onMain { controller.telecomInactive(call, true) }
        settle()
        assertTrue(voice.engineHeld)
        onMain { controller.roomChanged(call, voice.callView()) }
        settle()
        joined()
        assertFalse("the next call starts un-held", voice.engineHeld)
        assertTrue(voice.microphoneOpen)
    }

    @Test fun aJoinThePanickedEngineRefusesLeavesBeforeTheSystemsCallEnds() {
        joined()
        var asked = emptyList<String>()
        system.beforeEnded = { asked = voice.asked.toList() }
        voice.joinPanics = true
        onMain { controller.join(OTHER, true) }
        settle()
        assertFalse(controller.isLive)
        assertTrue("$asked", asked.lastIndexOf("leave") > asked.indexOfLast { it.startsWith("join") })
    }

    @Test fun aHoldToldJustAfterAFailedJoinIsNotTheNextCallsHold() {
        voice.joinFails = "E_NETWORK"
        // The join has failed in the engine, and Telecom's hold lands before its answer reaches the controller (still joining).
        voice.afterLeave = { onMain { controller.telecomInactive(system.call!!, true) }; waitFor { voice.engineHeld } }
        onMain { controller.join(CHANNEL, true) }
        settle()
        assertFalse(controller.isLive)
        assertTrue(voice.engineHeld)
        voice.joinFails = null
        voice.afterLeave = null
        joined()
        assertFalse("the next call starts un-held", voice.engineHeld)
        assertTrue(voice.microphoneOpen)
    }

    @Test fun aCallTelecomHoldsAsItIsAddedAfterAHeldCallIsToldHeldBeforeItsJoin() {
        val first = joined()
        onMain { controller.telecomInactive(first, true) }
        voice.endsByItself()
        onMain { controller.roomChanged(first, voice.callView()) }
        settle()
        voice.asked.clear()
        // Telecom makes the new call inactive while adding it, before the join.
        system.onStart = { call -> controller.telecomInactive(call, true) }
        onMain { controller.join(CHANNEL, true) }
        settle()
        assertEquals(listOf("interrupted true", "join true"), voice.asked)
        assertFalse(voice.microphoneOpen)
    }

    @Test fun aHoldDuringTheJoinAfterAHeldCallIsStillTold() {
        val call = joined()
        onMain { controller.telecomInactive(call, true) }
        settle()
        onMain { controller.leave() }
        settle()
        voice.asked.clear()
        // The next call: Telecom holds it while its join runs (nothing of the last call's hold is remembered).
        voice.joinGate = CountDownLatch(1)
        onMain { controller.join(CHANNEL, true) }
        val next = system.call!!
        onMain { controller.telecomInactive(next, true) }
        voice.joinGate.countDown()
        settle()
        assertEquals("interrupted true", voice.asked.last { it.startsWith("interrupted") })
        assertTrue(voice.engineHeld)
        assertFalse(voice.microphoneOpen)
    }

    @Test fun aJoinWhoseRoomIsGoneWhenReadEndsTheCall() {
        voice.roomGoneAfterJoin = true
        onMain { controller.join(CHANNEL, true) }
        settle()
        assertFalse(controller.isLive)
        assertFalse(system.serviceRunning)
    }

    @Test fun aCallHeldDuringItsJoinIsNotMadeActiveWhenTheJoinAnswers() {
        voice.joinGate = CountDownLatch(1)
        onMain { controller.join(CHANNEL, true) }
        val call = system.call!!
        // A carrier call answered while the join is under way: Telecom holds ours.
        onMain { controller.telecomInactive(call, true) }
        voice.joinGate.countDown()
        settle()
        assertTrue(controller.joined != null)
        assertFalse("Telecom is not asked to make it active over the carrier call", "connected" in system.told)
        // Telecom gives it back itself: no setActive is asked of it either.
        onMain { controller.telecomInactive(call, false) }
        settle()
        assertFalse("connected" in system.told)
    }

    @Test fun resumeOnlyWhereTheLineIsFree() {
        assertTrue(lineIsFree(AudioManager.MODE_NORMAL))
        assertTrue("our own held call's mode", lineIsFree(AudioManager.MODE_IN_COMMUNICATION))
        for (mode in listOf(AudioManager.MODE_RINGTONE, AudioManager.MODE_IN_CALL, AudioManager.MODE_CALL_SCREENING,
            AudioManager.MODE_CALL_REDIRECT, AudioManager.MODE_COMMUNICATION_REDIRECT, AudioManager.MODE_INVALID, AudioManager.MODE_CURRENT, 99))
            assertFalse("mode $mode", lineIsFree(mode))
    }

    @Test fun aHoldDuringTheJoinIsKeptOnceJoined() {
        voice.joinGate = CountDownLatch(1)
        onMain { controller.join(CHANNEL, true) }
        val call = system.call!!
        onMain { controller.telecomInactive(call, true) }
        voice.joinGate.countDown()
        settle()
        assertTrue(voice.engineHeld)
        assertFalse(voice.microphoneOpen)
        assertEquals("interrupted true", voice.asked.last { it.startsWith("interrupted") })
        // Telecom gives the call back: the media opens again.
        onMain { controller.telecomInactive(call, false) }
        settle()
        assertEquals(listOf("interrupted false", "route"), voice.asked.takeLast(2))
        assertFalse(voice.engineHeld)
    }

    @Test fun anActionForAnotherCallIsForNothing() {
        joined()
        val other = UUID.randomUUID()
        onMain {
            controller.telecomDisconnected(other)
            controller.telecomInactive(other, true)
            controller.telecomMuted(other, true)
        }
        settle()
        assertEquals(listOf("interrupted false", "join true"), voice.asked)
        assertTrue(system.serviceRunning)
    }

    @Test fun aMuteReachesTheEngineAndTheNotificationShowsWhatItTook() {
        val call = joined()
        onMain { controller.setMuted(true) }
        settle()
        assertEquals("mute true", voice.asked.last())
        assertEquals("shown Muted", system.told.last())
        onMain { controller.telecomMuted(call, false) }
        settle()
        assertEquals("mute false", voice.asked.last())
        assertEquals("shown On", system.told.last())
    }

    @Test fun aMuteTheEngineRefusesIsShownAsTheEngineHasIt() {
        joined()
        voice.muteFails = "E_TIMEOUT"
        onMain { controller.setMuted(true) }
        settle()
        // The notification never says muted while the microphone is open.
        assertEquals("shown On", system.told.last())
        assertEquals(listOf(VoiceNote.MuteFailed), notes)
    }

    @Test fun listenOnlyJoinsWithTheMicrophoneOff() {
        joined(micAllowed = false)
        assertEquals(listOf("interrupted false", "join false"), voice.asked.take(2))
        assertEquals(listOf("start false", "connected", "shown Off"), system.told)
        assertFalse(voice.microphoneOpen)
    }

    @Test fun theSessionIsToldWhileTheCallLives() {
        joined()
        assertEquals(1, life.started)
        assertEquals(0, life.ended)
        onMain { controller.leave() }
        settle()
        assertEquals(1, life.ended)
    }

    @Test fun aRouteChangeReopensTheMediaOnlyWhenJoinedAndNotHeld() {
        onMain { controller.routeChanged() }
        val call = joined()
        onMain { controller.routeChanged() }
        onMain { controller.telecomInactive(call, true) }
        onMain { controller.routeChanged() }
        settle()
        assertEquals(listOf("interrupted false", "join true", "route", "interrupted true"), voice.asked)
    }

    @Test fun aNewCallAfterTheLastOneEnded() {
        joined()
        onMain { controller.leave() }
        settle()
        assertNull(onMain { controller.join(OTHER, true) })
        settle()
        assertEquals(2, system.starts)
        assertTrue(voice.microphoneOpen)
    }

    @Test fun aLeaveWithoutACallDoesNothing() {
        onMain { scope.launch { controller.leave() }.join() }
        settle()
        assertEquals(emptyList<String>(), voice.asked)
        assertEquals(emptyList<String>(), system.told)
    }

    private companion object {
        const val CHANNEL = "0123456789abcdef0123456789abcdef"
        const val OTHER = "fedcba9876543210fedcba9876543210"
        const val THIRD = "00112233445566778899aabbccddeeff"
    }
}
