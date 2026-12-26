package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.ClassRule
import org.junit.Test

/** Where a sign-in may end, and what it leaves: on an account of this suite's own. */
class SignInEndingTest {
    companion object {
        @JvmField @ClassRule val world = World("M0_SYNC_SECRETS")
    }

    private fun phone() = Phone(world.secret("server"), world)

    /** Whether nobody holds the store. */
    private suspend fun Phone.isClosed(): Boolean {
        val other = started()
        return (failure { other.core.open() } == null).also { other.disconnect() }
    }

    /** The core would keep it, and OkHttp throws at every request that is to carry it. */
    @Test fun aTokenThatIsNoneIsNeverStored(): Unit = runBlocking {
        for (token in listOf("a\nb", "caf\u00e9", "", "a".repeat(42), "a".repeat(44), "a".repeat(42) + "=")) {
            val wrong = Wire.Fault.Changed { listOf(Cbor.Text(token)) + it.drop(1) }
            val first = phone()
            first.wire.faults.add("/sessions" to wrong)
            assertEquals(DillaError("E_DECODE"), failure { first.signIn() })
            assertTrue(first.isNew)
        }
        val phone = phone()
        phone.wire.faults.add(PUT_LIST to Wire.Fault.AnswerLost)
        assertEquals(DillaError("E_NETWORK"), failure { phone.signIn() })
        phone.wire.faults.add(PUT_LIST to Wire.refused(401))
        phone.wire.faults.add("/sessions" to Wire.Fault.Changed { listOf(Cbor.Text("a\nb")) + it.drop(1) })
        assertEquals(DillaError("E_DECODE"), failure { phone.client.resumeSignIn() })
        // The instance is honest again, and the phone gets in.
        phone.client.resumeSignIn()
        assertEquals(1, phone.timesListed())
    }

    /** The account's list as it is now. */
    private suspend fun listOf(phone: Phone): Wire.Fault {
        val path = "/v1/users/${phone.me().userId!!.hex()}/device-list"
        return Wire.Fault.Answered(200, phone.http.call("GET", path, token = phone.token()).body)
    }

    /**
     * Another device sealed its state and did not get its list up: the instance shows the list from before. In truth this one has
     * the newer list, so what an instance would answer that has not is made up here.
     */
    @Test fun aListAnotherDeviceDidNotGetUpIsSentFirst(): Unit = runBlocking {
        val lists = List(2) { phone().run { signIn(); listOf(this) } }
        val phone = phone()
        phone.wire.faults.add("GET /v1/users/" to lists[0])
        // Its answer is lost, and that decides nothing: the phone's own list stands on it, and is taken.
        phone.wire.faults.add(PUT_LIST to Wire.Fault.AnswerLost)
        phone.signIn()
        assertEquals(1, phone.timesListed())
        assertEquals(2, phone.wire.seen.count { it.startsWith(PUT_LIST) })

        // It never arrives, and neither does the phone's own. That alone erases nothing.
        val stuck = phone()
        stuck.wire.faults.add("GET /v1/users/" to lists[1])
        repeat(2) { stuck.wire.faults.add(PUT_LIST to Wire.refused(503)) }
        assertEquals(DillaError(Origin.INSTANCE, "E_TEST"), failure { stuck.signIn() })
        val me = stuck.me()
        assertEquals(2uL, me.phase)
        // The instance has an older list than the one the phone's stands on. It will never take the phone's.
        repeat(2) {
            stuck.wire.faults.add(PUT_LIST to Wire.refused(409))
            stuck.wire.faults.add("GET /v1/users/" to lists[1])
            val error = failure { stuck.client.resumeSignIn() } as DillaError
            assertEquals(DillaError("E_LIST_RACE"), error)
            assertTrue(error.onlyStartOverHelps)
            assertTrue(stuck.me().isSameAs(me))
        }
        stuck.client.startOver()
        assertTrue(stuck.isNew)
    }

    /** Waiting is not of the same kind: another try may do. */
    @Test fun aFailureThatPassesDoesNotAskToStartOver(): Unit = runBlocking {
        val phone = phone()
        phone.wire.faults.add("POST /v1/auth/password/login" to Wire.refused(503))
        assertFalse((failure { phone.signIn(code = "000000") } as DillaError).onlyStartOverHelps)
    }

    /** Closed is closed, also when the sign-in had not opened the store yet: no device is added behind the person's back. */
    @Test fun aSignInEndsWhenTheStoreIsClosed(): Unit = runBlocking {
        for (at in listOf("/v1/auth/password/login", "/v1/auth/totp/verify")) {
            val phone = phone()
            phone.wire.during = Wire.Hook(at) { phone.client.disconnect() }
            assertEquals(DillaError(Origin.CORE, "E_CORE_SHUT"), failure { phone.signIn() })
            assertTrue(phone.wire.seen.none { it.endsWith("/challenge") })
            assertTrue(phone.isNew)
        }
        // And stays closed whatever ends it: a failure, or that the person went back.
        val failed = phone()
        failed.wire.during = Wire.Hook(PUT_LIST) { failed.client.disconnect(); throw DillaError("E_NETWORK") }
        assertEquals(DillaError("E_NETWORK"), failure { failed.signIn() })
        assertTrue(failed.isClosed())

        val left = phone()
        val there = CompletableDeferred<Unit>()
        left.wire.during = Wire.Hook(PUT_LIST) { there.complete(Unit); awaitCancellation() }
        val signIn = launch { left.signIn() }
        there.await()
        left.client.disconnect()
        signIn.cancel()
        signIn.join()
        assertTrue(left.isClosed())
    }

    /** The person went back in the moment the store is made. */
    @Test fun aSignInThatIsCancelledAsItOpensTheStoreLeavesNone(): Unit = runBlocking {
        val phone = phone()
        lateinit var signIn: Job
        val keys = object : KeyStore by phone.keys {
            override fun save(name: String, value: ByteArray) = phone.keys.save(name, value).also { signIn.cancel() }
        }
        phone.client = phone.started(keys = keys)
        var ended: Throwable? = null
        signIn = launch(start = CoroutineStart.LAZY) { ended = failure { phone.signIn() } }
        signIn.join()
        assertTrue(ended is CancellationException)
        assertTrue(phone.isNew)
    }

    /** Another part of the app signed in on the same folder while the first waited for its answer. */
    @Test fun anAccountThatCameMeanwhileIsNotErased(): Unit = runBlocking {
        val phone = phone()
        val second = phone.started()
        val (password, key) = world.secret("password") to world.secret("recovery_key")
        val (one, two) = world.code() to world.code()
        // One of its own requests is the first the hook sees again, so it is taken off before.
        phone.wire.during = Wire.Hook("/v1/auth/totp/verify") {
            second.signIn(world.secret("username"), password, one, key)
            second.disconnect()
        }
        assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { phone.signIn(code = two) })
        assertEquals(2uL, phone.me().phase)
        assertEquals(1, phone.timesListed())
    }

    /** By the phone's clock, which goes on while it sleeps. */
    @Test fun fiveMinutesAreTheClocksOwn(): Unit = runBlocking {
        for ((minutes, code) in listOf(4L to "E_LOGIN_FAILED", 5L to "E_SIGNIN_EXPIRED")) {
            val phone = phone()
            phone.wire.during = Wire.Hook("/challenge") { phone.now += minutes * 60_000_000_000 }
            phone.wire.faults.add("/sessions" to Wire.refused(401))
            assertEquals(DillaError(code), failure { phone.signIn() })
            assertTrue(phone.isNew)
        }
    }

    /** What a call that was cut off tidies away at its end is its own store, and not the one that was opened since. */
    @Test fun aCallThatWasCutOffDoesNotCloseTheNextStore(): Unit = runBlocking {
        val phone = phone()
        phone.signIn()
        val connecting = CompletableDeferred<Job>()
        phone.wire.during = Wire.Hook("/challenge") {
            phone.client.disconnect()
            connecting.complete(launch { phone.client.connect() })
            delay(200) // It gets as far as it can.
        }
        assertEquals(DillaError(Origin.CORE, "E_CORE_SHUT"), failure { phone.client.renewSession() })
        connecting.await().join()
        repeat(3) { assertEquals(1, phone.client.servers().size) }

        // Whoever closes the store while it is waited for has the last word.
        val waiting = CompletableDeferred<Throwable?>()
        phone.client.disconnect()
        phone.wire.during = Wire.Hook("/challenge") {
            launch(start = CoroutineStart.UNDISPATCHED) { waiting.complete(failure { phone.client.connect() }) }
            phone.client.disconnect()
        }
        assertEquals(CoreDispatcher.SHUT, failure { phone.client.renewSession() })
        assertEquals(CoreDispatcher.SHUT, waiting.await())
        assertTrue(phone.isClosed())
    }
}
