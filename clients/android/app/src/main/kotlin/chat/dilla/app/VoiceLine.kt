package chat.dilla.app

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.withContext

/**
 * The engine's voice calls in the order they were asked for, each after the one before it has answered, on a thread of their own ([calls]):
 * a join blocks until the media is in, and nothing of the rest of the app waits behind it. A leave does not wait ([sendNow], on [urgent]).
 * The iPhone's VoiceLine, call for call. Used from [scope]'s own thread alone (the main thread): [voice] is read there, and `then` runs there.
 */
class VoiceLine(
    private val scope: CoroutineScope,
    private val calls: CoroutineDispatcher,
    private val urgent: CoroutineDispatcher,
    private val voice: () -> VoiceCalls?,
) {
    private var last: Deferred<Boolean>? = null

    /** Makes [body] after every call asked for before it, then [then] with whether it went through (false without a client). */
    fun send(body: (VoiceCalls) -> Unit, then: suspend (Boolean) -> Unit = {}): Deferred<Boolean> {
        val previous = last
        val task = scope.async {
            previous?.await()
            make(body, voice(), calls, then)
        }
        last = task
        return task
    }

    /** Makes [body] at once, beside a call under way; what is asked after it waits for it too. */
    fun sendNow(body: (VoiceCalls) -> Unit, then: suspend (Boolean) -> Unit = {}): Deferred<Boolean> {
        val previous = last
        val task = scope.async { make(body, voice(), urgent, then) }
        last = scope.async {
            previous?.await()
            task.await()
        }
        return task
    }

    private suspend fun make(body: (VoiceCalls) -> Unit, client: VoiceCalls?, on: CoroutineDispatcher, then: suspend (Boolean) -> Unit): Boolean {
        // A refusal is the engine's code, and nothing of it is kept: whether the call went through is all the caller hears.
        val done = client != null && try { withContext(on) { body(client) }; true } catch (refused: EngineException) { false } catch (failed: RuntimeException) { false }
        then(done)
        return done
    }

    /** Once every call asked for so far, and what followed each, has run. */
    suspend fun settled() {
        while (true) {
            val task = last ?: return
            task.await()
            if (task === last) return
        }
    }
}
