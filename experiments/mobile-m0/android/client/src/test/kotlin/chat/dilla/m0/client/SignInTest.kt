package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.ClassRule
import org.junit.Test

/**
 * Against the test host. An assertion shows the values it compared when it fails: what is a secret, a name or an id is
 * therefore compared before it.
 */
class SignInTest {
    companion object {
        @JvmField @ClassRule val world = World("M0_SECRETS")
    }

    private fun phone() = Phone(world.secret("server"), world)

    @Test fun aNewDeviceSignsInWithPasswordCodeAndRecoveryKey(): Unit = runBlocking {
        val phone = phone()
        phone.signIn()

        val me = phone.me()
        assertEquals(2uL, me.phase)
        assertTrue(me.listPublished)
        // The instance's list names this device, and the session is enrolled: a pending one is refused this route.
        assertEquals(1, phone.timesListed())
        phone.http.call("GET", "/v1/accounts/me", token = phone.token(), ok = setOf(200))
        assertEquals(1uL, Cbor.decode(phone.core { it.sealedObjects() }).items(3)[2].uint())

        // All of it is in the store: the program started again is still this device, and only the key opens it.
        phone.restart()
        assertTrue(phone.me().isSameAs(me))
        phone.client.disconnect()
        assertEquals(DillaError("E_STORE_KEY_LOST"), failure { phone.started(keys = MemoryKeys()).core.open() })
    }

    @Test fun aWrongCodeIsACodeAndNothingElse(): Unit = runBlocking {
        val phone = phone()
        val error = failure { phone.signIn(code = world.wrongCode()) }
        assertEquals(DillaError("E_CODE_FAILED"), error)
        val shown = "$error ${error!!.message} ${error.stackTraceToString()}"
        for (secret in listOf("username", "password", "totp_secret", "recovery_key")) assertFalse(shown.contains(world.secret(secret)))
        assertFalse(shown.contains("127.0.0.1"))
        assertTrue(phone.isNew)
    }

    @Test fun aWrongPasswordNeverReachesTheCode(): Unit = runBlocking {
        val phone = phone()
        assertEquals(DillaError("E_LOGIN_FAILED"), failure { phone.signIn(password = "not the password", code = "000000") })
        assertEquals(listOf("POST /v1/auth/password/login"), phone.wire.seen)
        assertTrue(phone.isNew)
    }

    /** Its form is right, so only the account's sealed backup tells. */
    @Test fun aRecoveryKeyOfAnotherAccountLeavesNothingBehind(): Unit = runBlocking {
        val phone = phone()
        assertEquals(DillaError(Origin.CORE, "E_RECOVERY_KEY"), failure { phone.signIn(key = "A".repeat(51) + "0") })
        assertTrue(phone.isNew)
    }

    /** The store is somebody's. What is typed is never taken for theirs, right or wrong, and the server is not asked. */
    @Test fun anEnrolledPhoneTakesNoCredentials(): Unit = runBlocking {
        val phone = phone()
        val username = world.secret("username")
        phone.signIn(user = username.uppercase()) // The server takes it so, and the store holds its own form.
        assertTrue(phone.me().username == username)
        val token = phone.token()
        phone.restart()
        val sent = phone.wire.seen.size

        assertEquals(DillaError("E_OTHER_ACCOUNT"), failure { phone.signIn(user = "somebody", code = "000000") })
        // As a Japanese keyboard may type it: the server folds the width.
        val fullWidth = username.map { it + 0xfee0 }.joinToString("")
        for (user in listOf(username, username.uppercase(), fullWidth)) for (password in listOf("not the password", world.secret("password"))) {
            assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { phone.signIn(user, password, "000000") })
        }
        assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { phone.client.resumeSignIn() })
        assertEquals(sent, phone.wire.seen.size)
        assertTrue(phone.token() == token)

        // Only when asked to, and without a word to the server.
        phone.client.startOver()
        assertTrue(phone.isNew)
        assertEquals(sent, phone.wire.seen.size)
    }

    @Test fun aRenewedSessionIsSignedByTheDeviceKey(): Unit = runBlocking {
        val phone = phone()
        phone.signIn()
        val first = phone.token()
        // Without its token the device has nothing but its key to show.
        phone.core { it.sessionClear() }
        phone.wire.seen.clear()
        phone.client.renewSession()
        val second = phone.token()
        assertTrue(second != first)
        phone.http.call("GET", "/v1/accounts/me", token = second, ok = setOf(200))
        assertTrue(phone.wire.seen.none { it.contains("/v1/auth/") })

        // The same request with one bit of the signature turned is refused: it is the key that counts.
        val device = phone.me().deviceId!!.hex()
        val nonce = Cbor.decode(phone.http.call("POST", "/v1/devices/$device/sessions/challenge", Cbor.of().encoded).body).items(2)[0].bytes(32)
        val body = Cbor.decode(phone.core { it.sessionSign(nonce, 1u) }).items(5).toMutableList()
        body[2] = Cbor.Bytes(body[2].bytes(64).also { it[0] = (it[0].toInt() xor 1).toByte() })
        val forged = failure { phone.http.call("POST", "/v1/devices/$device/sessions", Cbor.Items(body).encoded) }
        assertEquals(DillaError(Origin.INSTANCE, "E_UNAUTHENTICATED"), forged)

        // The instance shows another key for its membership changes: the core says no, and nothing is lost.
        val document = Cbor.decode(phone.http.call("GET", "/v1/instance").body).items(11).toMutableList()
        document[10] = Cbor.Bytes(ByteArray(32) { 7 })
        phone.wire.faults.add("GET /v1/instance" to Wire.Fault.Answered(200, Cbor.Items(document).encoded))
        val changed = failure { phone.client.renewSession() } as DillaError
        assertEquals(Origin.CORE, changed.origin)
        phone.client.renewSession()
    }

    /** Another of the account's sessions may cut this one before the list is up. The key asks for a new one, once. */
    @Test fun aSessionCutBeforeTheListIsUpIsAskedForAgain(): Unit = runBlocking {
        val phone = phone()
        phone.wire.faults.add(PUT_LIST to Wire.refused(401))
        phone.signIn()
        assertEquals(1, phone.timesListed())
    }

    /** All that changes who the phone is would work on the same half-made store. */
    @Test fun nothingElseRunsBesideASignIn(): Unit = runBlocking {
        val phone = phone()
        val beside = mutableListOf<Throwable?>()
        phone.wire.during = Wire.Hook(PUT_LIST) {
            beside += failure { phone.client.renewSession() }
            beside += failure { phone.client.resumeSignIn() }
            beside += failure { phone.client.startOver() }
            beside += failure { phone.signIn(code = "000000") }
            phone.client.disconnect() // Never refused: it is how an app lets go of its store.
        }
        assertEquals(DillaError(Origin.CORE, "E_CORE_SHUT"), failure { phone.signIn() })
        assertEquals(List(4) { DillaError("E_SIGNING_IN") }, beside)
        // The store is closed, as it was asked to be, and holds an identity that the list may name by now.
        val again = phone.started()
        again.resumeSignIn()
        again.disconnect()
        assertEquals(1, phone.timesListed())
    }

    /** The person went back. Before the phone has an identity nothing stays, and after it all of it. */
    @Test fun aCancelledSignInLeavesNothingHalfMade(): Unit = runBlocking {
        for ((at, isNew) in listOf("/v1/auth/totp/verify" to true, "/sessions" to true, "GET /v1/backups/0/0" to true, PUT_LIST to false)) {
            val phone = phone()
            val there = CompletableDeferred<Unit>()
            phone.wire.during = Wire.Hook(at) { there.complete(Unit); awaitCancellation() }
            var ended: Throwable? = null
            val signIn = launch { ended = failure { phone.signIn() } }
            there.await()
            signIn.cancel()
            signIn.join()
            assertTrue(at, ended is CancellationException)
            assertEquals(at, isNew, phone.isNew)
            if (!isNew) {
                assertEquals(DillaError("E_SIGNIN_UNFINISHED"), failure { phone.signIn(code = "000000") })
                phone.client.startOver()
            }
            assertTrue(at, phone.isNew)
        }
    }

    /** The registration came after the assertion's five minutes, or the login itself was not taken. */
    @Test fun aLateAssertionIsAnExpiredOne(): Unit = runBlocking {
        for ((minutes, code) in listOf(4L to "E_LOGIN_FAILED", 5L to "E_SIGNIN_EXPIRED")) {
            val phone = phone()
            var now = 0L
            val signIn = SignIn(phone.http) { now }
            now = minutes * 60_000_000_000
            phone.client.core.open()
            val spent = SignIn.Assertion("no assertion of this server", 0)
            assertEquals(DillaError(code), failure { signIn.enrol(phone.client.core, spent, "somebody", "0".repeat(52)) })
            phone.client.disconnect()
        }
    }

    @Test fun theGatewayOfTheHostSaysHello(): Unit = runBlocking {
        val socket = openSocket(Http(world.secret("server"), true).gateway)
        // [0, 0, null, [[10], …: the frame, op 0, n 0, no group, nine elements, and a list of the one wire version 10.
        assertArrayEquals(byteArrayOf(0x84.toByte(), 0, 0, 0xf6.toByte(), 0x89.toByte(), 0x81.toByte(), 10), socket.receive().copyOf(7))
        socket.shut()
    }

    /** The server had this phone's list, and another device has added one since: the phone is in the newer list, and goes on. */
    @Test fun aNewerListThatNamesThePhoneIsTakenOver(): Unit = runBlocking {
        val late = phone()
        late.wire.faults.add(PUT_LIST to Wire.Fault.AnswerLost)
        assertEquals(DillaError("E_NETWORK"), failure { late.signIn() })
        phone().signIn()
        late.client.resumeSignIn()
        assertEquals(1, late.timesListed())
        assertTrue(late.me().listPublished)
        assertEquals(DillaError("E_ALREADY_SIGNED_IN"), failure { late.client.resumeSignIn() })
    }
}
