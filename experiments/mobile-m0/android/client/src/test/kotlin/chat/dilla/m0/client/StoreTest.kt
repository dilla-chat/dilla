package chat.dilla.m0.client

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import java.util.concurrent.CountDownLatch

/** The store and its key, on a phone that never talks to a server. */
class StoreTest {
    private fun phone() = Phone("http://127.0.0.1:1")

    /** A store with something in it: an enrolment that never got its identity. */
    private suspend fun Phone.begun(): Phone {
        core { it.enrolBegin(ByteArray(16)) }
        assertEquals(3uL, me().phase)
        return this
    }

    @Test fun aPhoneWithoutAStoreHasNothingToGoOnWith(): Unit = runBlocking {
        val phone = phone()
        assertEquals(DillaError("E_NOT_SIGNED_IN"), failure { phone.client.resumeSignIn() })
        assertEquals(DillaError("E_NOT_SIGNED_IN"), failure { phone.client.renewSession() })
        assertTrue(phone.isNew)
        phone.begun()
        assertEquals(DillaError("E_NOT_SIGNED_IN"), failure { phone.client.renewSession() })
        assertEquals(0, phone.wire.seen.size)
    }

    @Test fun aMistypedRecoveryKeyCostsNothing(): Unit = runBlocking {
        val phone = phone()
        for (typed in listOf("", "ABCD", "U".repeat(52), "7".repeat(52), "0".repeat(53))) {
            assertEquals(DillaError("E_RECOVERY_KEY_FORM"), failure { phone.signIn(code = "000000", key = typed) })
        }
        assertTrue(phone.wire.seen.isEmpty() && phone.isNew)
        // As people write it, and as it is shown to them.
        assertTrue(SignIn.looksLikeAKey(" abcd-efgh ijkl\u2013" + "mnop ".repeat(9) + "qrs\u2014o\n"))
    }

    /** A password goes nowhere it can be read on the way. */
    @Test fun aServerWithoutTlsIsNeverAsked(): Unit = runBlocking {
        val phone = phone()
        phone.wire.hostile = Wire.refused(500)
        phone.client = phone.started("http://example.invalid")
        assertEquals(DillaError("E_INSECURE"), failure { phone.signIn(code = "000000") })
        val open = DillaClient("http://127.0.0.1:1", phone.data, phone.keys, { throw DillaError("E_NETWORK") })
        assertEquals(DillaError("E_INSECURE"), failure { open.signIn("somebody", "a password", "000000", "0".repeat(52)) })
        assertTrue(phone.wire.seen.isEmpty() && phone.isNew)
    }

    /** The app was ended in the middle of an erase, before or after the key went, or with the file gone too. */
    @Test fun anEraseCutShortIsFinishedAtTheNextOpen(): Unit = runBlocking {
        for (step in 0..3) {
            val phone = phone().begun()
            phone.client.disconnect()
            assertTrue(phone.erasing.createNewFile())
            if (step >= 1) phone.keys.forget()
            if (step >= 2) assertTrue(phone.store.delete())
            if (step >= 3) assertTrue(File(phone.data, "store.db.id").delete())

            phone.restart()
            assertEquals(0uL, phone.me().phase)
            assertFalse(phone.erasing.exists())
            // It was one erase, not one at every open.
            phone.begun().restart()
            assertEquals(3uL, phone.me().phase)
            phone.client.disconnect()
        }
    }

    /** A step of the erase fails: what is there is no store any more, whoever looks. */
    @Test fun anEraseThatFailsIsTriedAgain(): Unit = runBlocking {
        val phone = phone().begun()
        phone.client.disconnect()
        val stuck = object : KeyStore by phone.keys {
            override fun remove(name: String) = throw IllegalStateException("a text with $name")
        }
        phone.client = phone.started(keys = stuck)
        val error = failure { phone.client.startOver() }
        assertEquals(DillaError("E_STORE_ERASE"), error)
        assertFalse(error!!.stackTraceToString().contains("a text with"))
        assertEquals(DillaError("E_STORE_ERASE"), failure { phone.client.resumeSignIn() })
        assertEquals(DillaError("E_STORE_OPEN"), failure { phone.client.core.open() })
        phone.client = phone.started()
        assertEquals(DillaError("E_NOT_SIGNED_IN"), failure { phone.client.resumeSignIn() })
        assertTrue(phone.isNew)
    }

    /** A phone restored from a backup has the store and not its key. Nothing is erased for that unasked: a key store that is
     * locked for a moment looks the same. */
    @Test fun aLostKeyHasAWayOut(): Unit = runBlocking {
        val phone = phone().begun()
        phone.client.disconnect()
        phone.keys.forget()
        repeat(2) {
            val error = failure { phone.signIn(code = "000000") } as DillaError
            assertEquals(DillaError("E_STORE_KEY_LOST"), error)
            assertFalse(error.onlyStartOverHelps) // The next try may find it.
        }
        assertEquals(DillaError("E_STORE_KEY_LOST"), failure { phone.client.resumeSignIn() })
        assertTrue(phone.store.exists() && phone.wire.seen.isEmpty())
        // One that says so itself is no lost key.
        val locked = object : KeyStore by phone.keys { override fun load(name: String) = throw IllegalStateException() }
        assertEquals(DillaError("E_STORE_OPEN"), failure { phone.started(keys = locked).core.open() })
        phone.client.startOver()
        assertEquals(0uL, phone.me().phase)
        phone.client.disconnect()
    }

    /** Two closings at once, and an opening between them: the store that is open at the end is the one the client holds. */
    @Test fun closingTwiceNeverDropsAnOpenStore(): Unit = runBlocking {
        val phone = phone()
        withContext(Dispatchers.Default) {
            List(6) { async { repeat(50) { _ -> if (it % 2 == 0) phone.client.disconnect() else phone.client.core.open() } } }.awaitAll()
        }
        phone.client.disconnect()
        phone.client.disconnect()
        // Nobody holds its lock any more.
        val again = phone.started()
        again.core.open()
        again.disconnect()
    }

    @Test fun oneProgramAtATimeHasTheStore(): Unit = runBlocking {
        val phone = phone()
        phone.client.core.open()
        val second = phone.started()
        assertEquals(DillaError(Origin.CORE, "E_STORE_LOCKED"), failure { second.core.open() })
        phone.client.disconnect()
        second.core.open()
        assertEquals(DillaError(Origin.CORE, "E_CORE_SHUT"), failure { phone.client.core.run { it.identity() } })
        second.disconnect()
    }

    /** Two accounts on one server: neither takes the other's key, and no name of a key says which server it is. */
    @Test fun eachStoreHasItsOwnKey(): Unit = runBlocking {
        val one = phone().begun()
        val two = Phone("http://127.0.0.1:1", keys = one.keys).begun()
        one.client.disconnect()
        two.client.startOver()
        one.restart()
        assertEquals(3uL, one.me().phase)
        one.client.startOver()
        assertTrue(one.isNew && two.isNew)
    }

    /** The core has it by then. */
    @Test fun noCopyOfTheKeyStays(): Unit = runBlocking {
        val seen = mutableListOf<ByteArray>()
        val phone = phone()
        val watched = object : KeyStore by phone.keys {
            override fun load(name: String) = phone.keys.load(name)?.also { seen += it }
            override fun save(name: String, value: ByteArray) = phone.keys.save(name, value).also { seen += value }
        }
        repeat(2) {
            val client = phone.started(keys = watched)
            client.core.open()
            client.disconnect()
        }
        assertEquals(2, seen.size)
        assertTrue(seen.all { copy -> copy.all { it == 0.toByte() } })
    }

    /** Somebody else is at work on it. */
    @Test fun aStoreThatIsOpenElsewhereIsNotErased(): Unit = runBlocking {
        val phone = phone().begun()
        assertEquals(DillaError(Origin.CORE, "E_STORE_LOCKED"), failure { phone.started().startOver() })
        phone.restart()
        assertEquals(3uL, phone.me().phase)
        phone.client.disconnect()
    }

    /** Another erases it at the worst moment, when the key was read and the core has not locked the store yet. */
    @Test fun anEraseNeverComesBetweenAKeyAndItsStore(): Unit = runBlocking {
        val phone = phone()
        val eraser = phone.started()
        var erased = 0
        repeat(20) {
            phone.begun().client.disconnect()
            val read = CountDownLatch(1)
            val watched = object : KeyStore by phone.keys {
                override fun load(name: String) = phone.keys.load(name).also { read.countDown() }
            }
            phone.client = phone.started(keys = watched)
            val opening = async(Dispatchers.IO) { failure { phone.client.core.open() } }
            withContext(Dispatchers.IO) {
                read.await()
                while (opening.isActive) if (failure { eraser.startOver() } == null) erased++
            }
            assertEquals(null, opening.await())
            assertEquals(3uL, phone.me().phase)
            phone.restart()
            assertEquals(3uL, phone.me().phase)
            phone.client.startOver()
        }
        assertEquals(0, erased)
    }

    /** The key hangs on the store and not on the server's address, however somebody typed it. */
    @Test fun anotherSpellingOfTheAddressOpensTheSameStore(): Unit = runBlocking {
        val phone = phone().begun()
        phone.client.disconnect()
        for (server in listOf("HTTP://127.0.0.1:1/", "http://127.0.0.1:1//", "http://localhost:1")) {
            val again = phone.started(server)
            again.core.open()
            assertEquals(3uL, again.core.run { it.identity() }.phase)
            again.disconnect()
        }
    }

    @Test fun nobodyElseReadsTheFolder(): Unit = runBlocking {
        val phone = phone()
        assertTrue(phone.data.delete())
        phone.client.core.open()
        assertEquals("rwx------", PosixFilePermissions.toString(Files.getPosixFilePermissions(phone.data.toPath())))
        assertEquals("rw-------", PosixFilePermissions.toString(Files.getPosixFilePermissions(phone.store.toPath())))
        phone.client.disconnect()
    }
}
