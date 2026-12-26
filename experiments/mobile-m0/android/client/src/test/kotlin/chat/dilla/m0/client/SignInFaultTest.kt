package chat.dilla.m0.client

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.ClassRule
import org.junit.Test

/** What a server says, or does not say, while a phone signs in: on an account of this suite's own. */
class SignInFaultTest {
    companion object {
        @JvmField @ClassRule val world = World("M0_UNFINISHED_SECRETS")
    }

    private fun phone() = Phone(world.secret("server"), world)

    /** The server took the device list and its answer was lost: the device is listed, and goes on from its store. */
    @Test fun anAnswerLostAfterTheEnrolmentIsMadeUpFor(): Unit = runBlocking {
        val phone = phone()
        phone.wire.faults.add(PUT_LIST to Wire.Fault.AnswerLost)
        assertEquals(DillaError("E_NETWORK"), failure { phone.signIn() })
        assertEquals(2uL, phone.me().phase)
        assertTrue(!phone.me().listPublished)

        // Nobody's password finishes it: that would look as if it had been checked.
        val sent = phone.wire.seen.size
        assertEquals(DillaError("E_SIGNIN_UNFINISHED"), failure { phone.signIn(code = "000000") })
        assertEquals(DillaError("E_OTHER_ACCOUNT"), failure { phone.signIn(user = "somebody", code = "000000") })
        assertEquals(sent, phone.wire.seen.size)

        phone.restart()
        phone.client.resumeSignIn()
        assertTrue(phone.me().listPublished)
        assertEquals(1, phone.timesListed())
        assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { phone.client.resumeSignIn() })
    }

    /** Whatever the instance answers, in whatever words, a stored identity stays: it may be on the instance's list already. */
    @Test fun noAnswerOfTheInstanceErasesTheStore(): Unit = runBlocking {
        for (cutShortAt in listOf(PUT_LIST, PUT_STATE)) {
            val phone = phone()
            phone.wire.faults.add(cutShortAt to Wire.Fault.AnswerLost)
            assertEquals(DillaError("E_NETWORK"), failure { phone.signIn() })
            val before = phone.me()
            suspend fun fails(expected: DillaError?, call: suspend () -> Unit) {
                val error = failure(call) as? DillaError
                if (expected != null) assertEquals(expected, error) else assertEquals(Origin.INSTANCE, error?.origin)
                assertTrue("$error", phone.me().isSameAs(before))
            }

            for (code in listOf("E_LIST_RACE", "E_SIGNIN_EVICTED", "E_PANICKED", "E_DEVICE_UNLISTED", "E_UMK_CHANGED", "E_CORE_SHUT")) {
                for (status in listOf(400, 403, 409, 410, 500)) {
                    phone.wire.hostile = Wire.refused(status, code)
                    fails(DillaError(Origin.INSTANCE, code)) { phone.client.resumeSignIn() }
                    fails(DillaError(Origin.INSTANCE, code)) { phone.client.renewSession() }
                }
                // To this one the client asks for a challenge, and is refused that as well.
                phone.wire.hostile = Wire.refused(401, code)
                fails(null) { phone.client.resumeSignIn() }
            }
            phone.wire.hostile = null

            if (cutShortAt == PUT_LIST) {
                val evicted = List(3) { (if (it == 0) PUT_LIST else "/sessions") to Wire.refused(401) }
                val another = Cbor.of(Cbor.Uint(9u), Cbor.Bytes(ByteArray(0)), Cbor.Bytes(ByteArray(0)), Cbor.Bytes(ByteArray(0))).encoded
                val raced = listOf(PUT_LIST to Wire.refused(409), "GET /v1/users/" to Wire.Fault.Answered(200, another))
                for ((faults, code) in listOf(evicted to "E_SIGNIN_EVICTED", raced to "E_LIST_RACE")) {
                    for (call in listOf(phone.client::resumeSignIn, phone.client::renewSession)) {
                        phone.wire.faults.clear() // The first eviction took the session with it, and the second sends no list.
                        phone.wire.faults.addAll(faults)
                        fails(DillaError(code)) { call() }
                    }
                }
            } else {
                phone.wire.faults.addAll(List(2) { "/sessions" to Wire.refused(401) })
                fails(DillaError("E_REVOKED")) {
                    val error = failure { phone.client.renewSession() } as DillaError
                    assertFalse(error.onlyStartOverHelps) // It is the instance's word, against a store that is whole.
                    throw error
                }
            }
            // The instance is itself again, and nothing was lost.
            phone.wire.faults.clear()
            phone.client.resumeSignIn()
            assertEquals(1, phone.timesListed())
        }
    }

    /** Another device changed the list meanwhile, or this one was put out, in the sign-in itself: its list is signed on an old
     * one and can never be published, so the phone is new again. */
    @Test fun aSignInThatLostTheRaceStartsOver(): Unit = runBlocking {
        for ((statuses, code) in listOf(listOf(409) to "E_LIST_RACE", listOf(401, 401) to "E_SIGNIN_EVICTED")) {
            val phone = phone()
            phone.wire.faults.addAll(statuses.map { PUT_LIST to Wire.refused(it) })
            assertEquals(DillaError(code), failure { phone.signIn() })
            assertTrue(code, phone.isNew)
        }
    }

    /** The server's word for the same thing is not the client's finding. */
    @Test fun aRaceTheInstanceOnlySpeaksOfErasesNothing(): Unit = runBlocking {
        val phone = phone()
        phone.wire.faults.add(PUT_LIST to Wire.refused(500, "E_LIST_RACE"))
        val error = failure { phone.signIn() }
        assertEquals(DillaError(Origin.INSTANCE, "E_LIST_RACE"), error)
        assertNotEquals(DillaError("E_LIST_RACE"), error)
        assertEquals(2uL, phone.me().phase)
        phone.client.startOver()
        assertTrue(phone.isNew)
    }

    /** An operator took the account's second factor: the device is added, and its state goes up when there is one again. */
    @Test fun anAccountThatOwesAFactorIsSignedInAllTheSame(): Unit = runBlocking {
        val phone = phone()
        phone.wire.faults.add(PUT_STATE to Wire.refused(403, "E_FACTOR_REQUIRED"))
        phone.signIn()
        assertEquals(1, phone.timesListed())
        assertEquals(DillaError("E_SIGNIN_UNFINISHED"), failure { phone.signIn(code = "000000") })
        phone.client.resumeSignIn()
        assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { phone.signIn(code = "000000") })
    }

    /** A server may refuse every step in turn, or answer it with nonsense. */
    @Test fun nonsenseIsNeverMoreThanACode(): Unit = runBlocking {
        val answers = listOf(ByteArray(0), Cbor.Null.encoded, Cbor.of().encoded, Cbor.Items(List(12) { Cbor.Uint(9u) }).encoded, Cbor.Items(List(12) { Cbor.Bytes(ByteArray(3)) }).encoded)
        for (step in listOf("/login", "/verify", "/instance", "/challenge", "/sessions", "/v1/backups/0/0", "/v1/backups/1/0", "/device-list")) for (body in answers) {
            val phone = phone()
            phone.wire.faults.add(step to Wire.Fault.Answered(200, body))
            val error = failure { phone.signIn() }
            assertTrue("$step: $error", error is DillaError)
            assertTrue(step, phone.isNew)
        }
    }

    /** The server got this phone's list twice, and another device came between: the sign-in erases what lost a race, and this did not. */
    @Test fun aSignInFindsItselfInANewerList(): Unit = runBlocking {
        val phone = phone()
        phone.wire.during = Wire.Hook(PUT_LIST) {
            val me = phone.me()
            phone.http.call("PUT", "/v1/users/${me.userId!!.hex()}/device-list", phone.core { it.deviceListBody() }, phone.token())
            phone().signIn()
        }
        phone.signIn()
        assertEquals(1, phone.timesListed())
    }
}
