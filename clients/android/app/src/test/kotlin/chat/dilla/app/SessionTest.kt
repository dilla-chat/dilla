package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionTest {
    private val engine = FakeEngine()

    @Test fun theClientRunsOnlyWhileTheAppIsSeen() {
        val session = Session(engine, engine, { listOf(byteArrayOf(1), byteArrayOf(2)) }, Memory(engine.instance), waitMs = 2)
        session.start()
        assertTrue(session.seen.value)
        waitFor { runCatching { session.client() }.isSuccess }
        session.stop()
        assertFalse(session.seen.value)
        waitFor { engine.client.stopped }
        assertEquals("E_STOPPED", runCatching { session.client() }.exceptionOrNull()?.code)
        session.start()
        session.stop()
        waitFor { engine.client.calls.count { it == "stop" } == 2 }
        // The roots are read anew and handed over before every start.
        assertEquals(listOf("roots 2", "start", "roots 2", "start"), engine.calls.toList())
    }

    @Test fun withoutAnAccountNothingStarts() {
        val session = Session(engine, engine, { emptyList() }, Memory(), waitMs = 2)
        session.start()
        waitFor { session.changes.value > 0 }
        assertEquals(listOf("roots 0"), engine.calls.toList())
    }

    @Test fun eachChangeOfTheClientIsOneMore() {
        val session = started(engine)
        val before = session.changes.value
        engine.client.changed = true
        waitFor { session.changes.value > before }
        session.stop()
    }

    @Test fun aForgottenAccountIsNotOpenedAgain() {
        val memory = Memory(engine.instance)
        val session = Session(engine, engine, { emptyList() }, memory, waitMs = 2)
        session.start()
        waitFor { runCatching { session.client() }.isSuccess }
        session.forget()
        waitFor { engine.client.stopped }
        assertNull(memory.instance)
    }

    @Test fun whetherThePhoneWasAddedIsAskedUntilTheClientKnows() {
        val session = Session(engine, engine, { emptyList() }, Memory(), waitMs = 2)
        session.start()
        engine.client.status = engine.client.status.copy(phase = Phase.Loading)
        val asking = Thread { Thread.sleep(50); engine.client.status = engine.client.status.copy(phase = Phase.Ready) }.apply { start() }
        assertTrue(session.isAdded(engine.instance))
        asking.join()
        assertEquals(engine.instance, session.instance)
        assertFalse(engine.client.stopped)
        engine.client.status = engine.client.status.copy(phase = Phase.NoAccount)
        assertFalse(session.isAdded(engine.instance))
        assertTrue(engine.client.stopped)
    }

    @Test fun aTurnOfThePhoneKeepsTheClient() {
        val session = started(engine)
        // The activity stops and starts again for a new configuration: the client stays, and is not started twice.
        session.stop(changingConfigurations = true)
        assertTrue(session.seen.value)
        // The start after the turn is done once the session has told the pages of it.
        val before = session.changes.value
        session.start()
        waitFor { session.changes.value > before }
        assertFalse(engine.client.stopped)
        assertEquals(listOf("roots 1", "start"), engine.calls.toList())
        session.stop()
        waitFor { engine.client.stopped }
    }

    @Test fun theInstancesAreReadOncePerStartAndNotPerChange() {
        val session = started(engine)
        val read = engine.instancesRead
        assertEquals("chat.example.org", session.host)
        repeat(3) { val before = session.changes.value; engine.client.changed = true; waitFor { session.changes.value > before } }
        assertEquals(read, engine.instancesRead)
        session.stop()
    }

    @Test fun whileACallLivesTheClientRunsOnOutOfSight() {
        val session = started(engine)
        session.callStarted()
        session.stop()
        assertFalse(session.seen.value)
        // The stop waits behind nothing: give it the time it would take.
        val before = session.changes.value
        engine.client.changed = true
        waitFor { session.changes.value > before }
        assertFalse("the call keeps the client", engine.client.stopped)
        // The call's end out of sight stops it, as the stop would have.
        session.callEnded()
        waitFor { engine.client.stopped }
    }

    @Test fun aCallThatEndsInSightLeavesTheClientRunning() {
        val session = started(engine)
        session.callStarted()
        session.callEnded()
        val before = session.changes.value
        engine.client.changed = true
        waitFor { session.changes.value > before }
        assertFalse(engine.client.stopped)
        session.stop()
        waitFor { engine.client.stopped }
    }

    @Test fun aClientThatStopsByItselfIsAChangeToo() {
        val session = started(engine)
        val before = session.changes.value
        // The engine stops in the same change that ends a call: the wait for a change answers with the stop.
        engine.client.stopped = true
        waitFor { session.changes.value > before }
        session.stop()
    }

    @Test fun theClientsStopIsAChangeTooSoACallSeesItsRoomGo() {
        val session = started(engine)
        val before = session.changes.value
        session.stop()
        waitFor { engine.client.stopped && session.changes.value > before }
    }
}
