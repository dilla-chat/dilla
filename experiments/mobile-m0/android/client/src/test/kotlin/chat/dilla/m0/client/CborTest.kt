package chat.dilla.m0.client

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.lang.management.ManagementFactory

class CborTest {
    @Test fun everyFrameOfTheVectorsDecodesAndEncodesBackToTheSameBytes() {
        val cases = vectors("cases")
        assertTrue(cases.size >= 45)
        for (one in cases) {
            val name = one["name"].asString
            val frame = Cbor.decode(unhex(one["frame"].asString)).items(4)
            assertEquals(name, one["payload"].asString, frame[3].encoded.hex())
            assertEquals(name, one["op"].asLong.toULong(), frame[0].uint())
            assertEquals(name, one["frame"].asString, Cbor.Items(frame).encoded.hex())
        }
    }

    @Test fun theVectorsThatAreNoCborAreRefused() {
        val rejects = vectors("rejects").filter { it["code"].asString == "E_FRAME_CBOR" }
        assertTrue(rejects.size >= 2)
        rejects.forEach { refuses(it["frame"].asString) }
    }

    @Test fun aNonShortestIntegerIsRefused() =
        refuses("1817", "1900ff", "1a0000ffff", "1b00000000ffffffff", "580100", "780161", "9800")

    /** The subset has no maps at all, so an unsorted one is refused as a sorted one is. */
    @Test fun aMapIsRefusedSortedOrNot() = refuses("a201000000", "a200000100", "a0")

    @Test fun trailingBytesAreRefused() = refuses("0000", "8000", "f6f6", "420102ff")

    /** Cut short, a negative integer, a tag, a float, true, undefined, indefinite lengths, no UTF-8 (a surrogate and a long
     * form among it), and lengths nobody sent. */
    @Test fun whatIsNotOfTheSubsetIsRefused() = refuses(
        "", "18", "8201", "4201", "6261", "20", "c000", "f90000", "f5", "f7", "5f4100ff", "9f00ff", "1c", "62c328", "61ff",
        "63eda080", "62c0af", "9bffffffffffffffff", "5bffffffffffffffff", "5b7fffffffffffffff", "7b0000000100000000", "9a7fffffff00",
    )

    @Test fun arraysNestEightDeepAndNoDeeper() {
        assertEquals(9, Cbor.decode(unhex("81".repeat(8) + "00")).encoded.size)
        refuses("81".repeat(9) + "00", "81".repeat(100_000))
    }

    @Test fun integersKeepTheirValueAtEveryWidth() {
        for (n in listOf(0uL, 23uL, 24uL, 255uL, 256uL, 65535uL, 65536uL, 0xffff_ffffuL, 0x1_0000_0000uL, ULong.MAX_VALUE)) {
            assertEquals(n, Cbor.decode(Cbor.Uint(n).encoded).uint())
        }
    }

    /** A byte order mark, and e with an accent as two code points: neither is dropped nor joined. */
    @Test fun aTextKeepsItsBytes() = assertEquals("66efbbbf65cc81", Cbor.decode(unhex("66efbbbf65cc81")).encoded.hex())

    @Test fun aPrintedValueShowsNothingOfIt() {
        val value = Cbor.of(Cbor.Text("a-secret"), Cbor.Bytes("a-secret".toByteArray()), Cbor.Null)
        assertEquals("Cbor", "$value")
        assertEquals("[Cbor, Cbor, Cbor]", "${value.items()}")
    }

    /** Eight nested lists that each claim all the bytes there are, with nothing in the innermost. */
    @Test fun aHostileLengthAllocatesNothingAheadOfItsBytes() {
        val size = 5 shl 20
        val bytes = ByteArray(size) { 0xff.toByte() }
        for (level in 0 until 8) {
            val claim = size - 5 * (level + 1)
            byteArrayOf(0x9a.toByte(), (claim shr 24).toByte(), (claim shr 16).toByte(), (claim shr 8).toByte(), claim.toByte())
                .copyInto(bytes, 5 * level)
        }
        assertTrue(allocated { refuses(bytes) } < 1 shl 20)
    }

    /** Five million items of one byte would be some hundred megabytes of objects. */
    @Test fun moreItemsThanAnyAnswerHasAreRefusedEarly() {
        val head = unhex("9a004ffff0")
        for (item in listOf(0x00, 0x40, 0x80)) {
            val bytes = head + ByteArray(0x4ffff0) { item.toByte() }
            assertTrue(allocated { refuses(bytes) } < 64 shl 20)
        }
        val most = Cbor.MOST_ITEMS - 1
        assertEquals(most, Cbor.decode(unhex("9a%08x".format(most)) + ByteArray(most)).items().size)
    }

    private fun allocated(body: () -> Unit): Long {
        val threads = ManagementFactory.getThreadMXBean() as com.sun.management.ThreadMXBean
        val before = threads.currentThreadAllocatedBytes
        body()
        return threads.currentThreadAllocatedBytes - before
    }

    private fun refuses(vararg hex: String) = hex.forEach { refuses(unhex(it)) }

    private fun refuses(bytes: ByteArray) {
        val shown = bytes.copyOf(minOf(bytes.size, 12)).hex()
        val error = runCatching { Cbor.decode(bytes) }.exceptionOrNull()
        assertEquals(shown, DillaError("E_DECODE"), error)
        assertFalse(shown, error.toString().contains("cbor", ignoreCase = true))
    }

    private fun vectors(list: String): List<JsonObject> {
        val file = File(System.getenv("ROOT"), "protocol/vectors/frames.json")
        return JsonParser.parseString(file.readText()).asJsonObject.getAsJsonArray(list).map { it.asJsonObject }
    }

    private fun unhex(hex: String) = ByteArray(hex.length / 2) { hex.substring(2 * it, 2 * it + 2).toInt(16).toByte() }
}
