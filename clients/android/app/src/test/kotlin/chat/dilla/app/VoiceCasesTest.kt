package chat.dilla.app

import chat.dilla.home.VoiceMark
import chat.dilla.home.VoicePerson
import chat.dilla.home.mark
import chat.dilla.model.DockState
import chat.dilla.model.Mic
import chat.dilla.model.OutputKind
import chat.dilla.model.Person
import chat.dilla.model.Presence
import chat.dilla.model.RemoteId
import chat.dilla.model.Host
import chat.dilla.model.headsetPress
import chat.dilla.model.micPress
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomEnd
import chat.dilla.voice.RoomLine
import chat.dilla.voice.RoomNews
import chat.dilla.voice.RoomState
import chat.dilla.voice.line
import chat.dilla.voice.roomNews
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** What both phones make of the engine's voice records: clients/phone-core/cases/voice.json, which the iPhone's tests read too. A word the table has and this test does not know fails. */
class VoiceCasesTest {
    private val cases = Json(File("../../phone-core/cases/voice.json").readText()).value() as Map<*, *>
    private fun rows(name: String) = (cases[name] as List<*>).map { it as Map<*, *> }.also { assertTrue(name, it.isNotEmpty()) }
    private val host = checkNotNull(Host.of("chat.midgard.example"))

    private fun Map<*, *>.flag(name: String) = this[name] == true
    private fun mic(word: Any?) = Mic.valueOf(word as String? ?: "On")
    private fun micView(word: Any?) = MicView.valueOf(word as String? ?: "On")
    private fun dock(row: Map<*, *>) = DockState(mic(row["mic"]), row.flag("deafened"), OutputKind.Speaker, row.flag("deafenedByModerator"))

    private fun personView(name: String, row: Map<*, *> = emptyMap<String, Any>()) = VoicePersonView(
        PersonView(name, name, name, isBot = false), row.flag("isYou") || name == "you", row.flag("speaking"), row.flag("muted"), row.flag("deafened"), row.flag("mutedByModerator"), row.flag("idle"),
    )

    @Test fun people() {
        for (row in rows("people")) {
            val person = voicePersonOf(host, personView("p", row["view"] as Map<*, *>))
            assertEquals("$row", row["mark"], when (person.mark) { VoiceMark.None -> "none"; VoiceMark.Muted -> "muted"; VoiceMark.Deafened -> "deafened"; VoiceMark.MutedByModerator -> "mutedByModerator"; VoiceMark.Idle -> "idle" })
            assertEquals("$row", row.flag("speaking"), person.speaking)
            assertEquals("$row", row.flag("you"), person.isYou)
        }
    }

    @Test fun bar() {
        for (row in rows("bar")) {
            val end = (row["end"] as String?)?.let { if (it == "Lost") VoiceEnd.Lost else VoiceEnd.Over }
            val view = RoomView("7", "Lounge", "Midgard Crew", CallPhase.valueOf(row["phase"] as String), true, emptyList(), null, DockView(micView(row["mic"])), null, end, false)
            assertEquals("$row", row["bar"], callBarOf(view, dockOf(view.dock, OutputKind.Speaker))?.state?.name?.lowercase())
        }
    }

    private fun banner(value: Any?): RoomBanner? = when {
        value == null -> null
        value is Map<*, *> -> RoomBanner.Weak((value["Weak"] as Number).toInt())
        value == "Rejoining" -> RoomBanner.Rejoining
        value == "MutedByModerator" -> RoomBanner.MutedByModerator
        value == "NoMicrophone" -> RoomBanner.NoMicrophone
        value == "MicrophoneBlocked" -> RoomBanner.MicrophoneBlocked
        value == "PausedUncheckedDevice" -> RoomBanner.PausedUncheckedDevice
        value == "OnHoldForPhoneCall" -> RoomBanner.OnHoldForPhoneCall
        else -> error("$value")
    }

    private fun person(name: String) = VoicePerson(Person(RemoteId(host, name), name, name, "X", null, false, Presence.Unknown), isYou = name == "you")

    private fun room(row: Map<*, *>) = RoomState(
        RemoteId(host, "lounge"), "Lounge", "Midgard Crew", (row["people"] as List<*>? ?: emptyList<Any>()).map { person(it as String) },
        ping = (row["ping"] as Number?)?.toInt(), connected = row["connected"] as Boolean? ?: true, dock = DockState(mic(row["mic"]), false, OutputKind.Speaker),
        banner = banner(row["banner"]), end = (row["end"] as String?)?.let { if (it == "Lost") RoomEnd.Lost else RoomEnd.Over }, paused = row.flag("cannotTell") || row.flag("paused"),
    )

    @Test fun line() {
        for (row in rows("line")) {
            val said = when (val line = room(row).line) {
                is RoomLine.Connected -> if (line.ping == null) "connected" else "connectedMs"
                is RoomLine.Weak -> "weak"
                RoomLine.Connecting -> "connecting"
                RoomLine.Paused -> "paused"
                RoomLine.NotConnected -> "notConnected"
            }
            assertEquals("$row", row["line"], said)
        }
    }

    @Test fun told() {
        for (row in rows("told")) {
            val told = roomNews(room(row["before"] as Map<*, *>), room(row["after"] as Map<*, *>)).map {
                when (it) {
                    is RoomNews.Joined -> "joined ${it.name}"
                    is RoomNews.Left -> "left ${it.name}"
                    is RoomNews.Microphone -> "microphone ${if (it.on) "on" else "muted"}"
                }
            }
            assertEquals("$row", (row["told"] as List<*>).map { (it as Map<*, *>).entries.single().let { (k, v) -> "$k $v" } }, told)
        }
        assertTrue("the first drawing tells nothing", roomNews(null, room(mapOf("people" to listOf("you", "mira")))).isEmpty())
    }

    @Test fun toggle() {
        for (row in rows("toggle")) {
            val dock = dock(row["dock"] as Map<*, *>)
            assertEquals("$row", row["mic"], dock.micPress?.let { if (it) "mute" else "unmute" })
            assertEquals("$row", row["headset"], dock.headsetPress?.let { if (it) "deafen" else "undeafen" })
        }
    }

    @Test fun systemMuted() {
        for (row in rows("systemMuted")) {
            val dock = row["dock"] as Map<*, *>
            val view = DockView(micView(dock["mic"]), dock.flag("deafened"), dock.flag("deafenedByModerator"))
            assertEquals("$row", row["muted"], systemMuted(view))
        }
    }

    /**
     * The table names the ports as the iPhone's audio session does. Android's Telecom offers endpoints: the speaker and the earpiece of the phone, then the
     * cable, each Bluetooth device and the rest, and says which one is current.
     */
    @Test fun outputs() {
        fun kind(word: String) = when (word) {
            "headphones", "headsetMic" -> EndpointKind.Wired
            "bluetooth", "bluetoothA2DP" -> EndpointKind.Bluetooth
            "usb", "car", "airPlay" -> EndpointKind.Other
            else -> error(word)
        }
        for (row in rows("outputs")) {
            val speaker = Endpoint("speaker", EndpointKind.Speaker, "Speaker")
            val earpiece = Endpoint("earpiece", EndpointKind.Earpiece, "Earpiece")
            val ports = (row["ports"] as List<*>).mapIndexed { at, port -> (port as Map<*, *>).let { Endpoint("port$at", kind(it["kind"] as String), it["name"] as String? ?: "") } }
            val available = mutableListOf(speaker, earpiece).apply { addAll(ports) }
            val current = when (val out = row["out"] as String) {
                "speaker" -> speaker
                "receiver" -> earpiece
                else -> (row["in"] as Number?)?.let { ports[it.toInt()] } ?: Endpoint("out", kind(out), row["name"] as String? ?: "").also { available += it }
            }
            val shown = routesOf(available, current, BluetoothPermission.Allowed)
            val expected = (row["list"] as List<*>).map { it as Map<*, *> }
            assertEquals("$row", expected.map { Triple(it["way"], it["name"], it.flag("inUse")) }, shown.outputs.map { Triple(it.kind.name.lowercase(), it.name, it.inUse) })
        }
    }
}

/** The JSON of the shared tables, as far as they use it: no library of JSON is in the JVM's tests of an Android module. */
internal class Json(private val text: String) {
    private var at = 0
    fun value(): Any? {
        skip()
        return when (text[at]) {
            '{' -> { at++; buildMap { while (!take('}')) { val key = value() as String; check(take(':')); put(key, value()); take(',') } } }
            '[' -> { at++; buildList { while (!take(']')) { add(value()); take(',') } } }
            '"' -> string()
            't' -> { at += 4; true }
            'f' -> { at += 5; false }
            'n' -> { at += 4; null }
            else -> { val from = at; while (text[at] in "-+.eE0123456789") at++; text.substring(from, at).toDouble().let { if (it % 1 == 0.0) it.toInt() else it } }
        }
    }
    private fun string(): String {
        val out = StringBuilder()
        at++
        while (text[at] != '"') {
            if (text[at] == '\\') {
                at++
                when (text[at]) {
                    'n' -> out.append('\n')
                    't' -> out.append('\t')
                    'u' -> { out.append(text.substring(at + 1, at + 5).toInt(16).toChar()); at += 4 }
                    else -> out.append(text[at])
                }
            } else out.append(text[at])
            at++
        }
        at++
        return out.toString()
    }
    private fun skip() { while (text[at].isWhitespace()) at++ }
    private fun take(c: Char): Boolean { skip(); return (text[at] == c).also { if (it) at++ } }
}
