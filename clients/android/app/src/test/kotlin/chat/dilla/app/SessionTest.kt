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
}
