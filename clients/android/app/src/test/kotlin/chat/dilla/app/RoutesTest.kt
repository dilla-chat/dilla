package chat.dilla.app

import chat.dilla.model.Output
import chat.dilla.model.OutputKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.UUID
import java.util.concurrent.Executors

/**
 * A call's audio routes (phone voice plan, task A5) against a fake Telecom: the mapping to the Outputs sheet and the dock, the engine's media
 * reopened on each change of route, BLUETOOTH_CONNECT asked at the first headset pick, and the screen at the ear released on every way a call ends.
 */
class RoutesTest {
    private val earpiece = Endpoint("e", EndpointKind.Earpiece, "Earpiece")
    private val speaker = Endpoint("s", EndpointKind.Speaker, "Speaker")
    private val wired = Endpoint("w", EndpointKind.Wired, "Wired headset")
    private val buds = Endpoint("b", EndpointKind.Bluetooth, "Ada's buds")
    private val car = Endpoint("c", EndpointKind.Bluetooth, "")
    private val streaming = Endpoint("x", EndpointKind.Other, "Cast")

    private class FakePlatform : RoutePlatform {
        val asked = mutableListOf<String>()
        var moves = true
        override suspend fun request(endpoint: Endpoint): Boolean { asked += endpoint.id; return moves }
    }

    private class FakeBluetooth(override var permission: BluetoothPermission = BluetoothPermission.NotAsked, var answer: Boolean? = true) : BluetoothAccess {
        var asked = 0
        override suspend fun ask(): Boolean? {
            asked += 1
            permission = when (answer) { true -> BluetoothPermission.Allowed; false -> BluetoothPermission.Refused; null -> BluetoothPermission.NotAsked }
            return answer
        }
    }

    private class FakeProximity : Proximity {
        var held = false
        var changes = 0
        override fun hold(on: Boolean) { held = on; changes += 1 }
    }

    private val platform = FakePlatform()
    private val bluetooth = FakeBluetooth()
    private val proximity = FakeProximity()
    private var reopened = 0
    private val routes = AudioRoutes(platform, proximity, bluetooth) { reopened += 1 }

    // ---- the mapping ----

    @Test fun theRoutesInTheirOrderWithTheOneInUse() {
        val shown = routesOf(listOf(speaker, buds, earpiece), current = speaker, BluetoothPermission.Allowed)
        assertEquals(
            listOf(Output("s", OutputKind.Speaker, null, true), Output("e", OutputKind.Earpiece, null, false), Output("b", OutputKind.Bluetooth, "Ada's buds", false)),
            shown.outputs,
        )
        assertEquals(OutputKind.Speaker, shown.inUse)
    }

    @Test fun theEarpieceIsHiddenWhileAWiredHeadsetIsThere() {
        val shown = routesOf(listOf(earpiece, speaker, wired), current = wired, BluetoothPermission.Allowed)
        assertEquals(listOf(OutputKind.Speaker, OutputKind.Wired), shown.outputs.map { it.kind })
        assertEquals(OutputKind.Wired, shown.inUse)
    }

    @Test fun onlyBluetoothCarriesTheSystemsNameAndANamelessOneIsWorded() {
        val shown = routesOf(listOf(earpiece, speaker, wired, buds, car), current = null, BluetoothPermission.Allowed)
        assertEquals(listOf(null, null, "Ada's buds", null), shown.outputs.map { it.name })
        assertNull(shown.inUse)
    }

    @Test fun bluetoothIsHiddenOnceItsPermissionWasRefusedAndOfferedBeforeItIsAsked() {
        assertEquals(listOf(OutputKind.Speaker, OutputKind.Earpiece), routesOf(listOf(earpiece, speaker, buds), speaker, BluetoothPermission.Refused).outputs.map { it.kind })
        assertEquals(listOf(OutputKind.Speaker, OutputKind.Earpiece, OutputKind.Bluetooth), routesOf(listOf(earpiece, speaker, buds), speaker, BluetoothPermission.NotAsked).outputs.map { it.kind })
    }

    @Test fun aRouteOfAKindTheAppHasNoWordForIsOfferedByItsNameAlone() {
        assertEquals(listOf(null, "Cast"), routesOf(listOf(speaker, streaming), streaming, BluetoothPermission.Allowed).outputs.map { it.name })
        // Without a name it is listed all the same (the sheet has a word for it): the one in use is never missing.
        val unnamed = streaming.copy(name = "")
        assertEquals(listOf(false to OutputKind.Speaker, true to OutputKind.Other), routesOf(listOf(speaker, unnamed), unnamed, BluetoothPermission.Allowed).outputs.map { it.inUse to it.kind })
    }

    @Test fun aQuestionNobodyAnsweredIsNoRefusal() = runBlocking {
        bluetooth.answer = null
        routes.callStarted()
        routes.available(listOf(speaker, buds))
        assertFalse(routes.pick("b"))
        assertEquals(listOf(OutputKind.Speaker, OutputKind.Bluetooth), routes.state.value.outputs.map { it.kind })
        bluetooth.answer = true
        assertTrue(routes.pick("b"))
        assertEquals(2, bluetooth.asked)
    }

    @Test fun aBluetoothNamePrintsAsItsLength() {
        assertFalse("Ada" in buds.toString())
    }

    // ---- the routes of a call ----

    @Test fun eachChangeOfTheCurrentRouteReopensTheMediaOnce() {
        routes.callStarted()
        routes.available(listOf(earpiece, speaker))
        routes.current(earpiece)
        assertEquals("the route the call starts on is no change", 0, reopened)
        routes.current(speaker)
        assertEquals(1, reopened)
        routes.current(speaker)
        assertEquals("the same route again is no change", 1, reopened)
        routes.current(earpiece)
        assertEquals(2, reopened)
        assertEquals(OutputKind.Earpiece, routes.state.value.inUse)
    }

    @Test fun thePersonsPickIsAskedOfTelecom() = runBlocking {
        routes.callStarted()
        routes.available(listOf(earpiece, speaker))
        routes.current(earpiece)
        assertTrue(routes.pick("s"))
        assertEquals(listOf("s"), platform.asked)
        assertFalse("a route Telecom does not offer", routes.pick("nothing"))
    }

    @Test fun aHeadsetsFirstPickAsksForBluetoothAndMovesWhenAllowed() = runBlocking {
        routes.callStarted()
        routes.available(listOf(earpiece, speaker, buds))
        assertTrue(routes.pick("b"))
        assertEquals(1, bluetooth.asked)
        assertEquals(listOf("b"), platform.asked)
        // Asked once: the next pick moves at once.
        routes.pick("b")
        assertEquals(1, bluetooth.asked)
    }

    @Test fun aRefusedBluetoothPermissionMovesNothingAndHidesTheHeadset() = runBlocking {
        bluetooth.answer = false
        routes.callStarted()
        routes.available(listOf(earpiece, speaker, buds))
        assertFalse(routes.pick("b"))
        assertEquals(emptyList<String>(), platform.asked)
        assertEquals(listOf(OutputKind.Speaker, OutputKind.Earpiece), routes.state.value.outputs.map { it.kind })
        // Not asked again.
        assertFalse(routes.pick("b"))
        assertEquals(1, bluetooth.asked)
    }

    @Test fun nothingOfARouteIsShownOrAskedWithoutACall() = runBlocking {
        routes.available(listOf(earpiece, speaker))
        routes.current(earpiece)
        assertEquals(Routes(), routes.state.value)
        assertFalse(routes.pick("s"))
        assertFalse(proximity.held)
    }

    @Test fun theScreenGoesOffAtTheEarOnlyOnTheEarpiece() {
        routes.callStarted()
        routes.available(listOf(earpiece, speaker))
        routes.current(earpiece)
        assertTrue(proximity.held)
        routes.current(speaker)
        assertFalse(proximity.held)
        routes.current(earpiece)
        assertTrue(proximity.held)
        routes.callEnded()
        assertFalse(proximity.held)
        assertEquals(Routes(), routes.state.value)
    }

    // ---- every way a call ends releases the screen ----

    private val mainThread = Executors.newSingleThreadExecutor { Thread(it, "main") }
    private val main = mainThread.asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val callsThread = Executors.newSingleThreadExecutor()
    private val urgentThread = Executors.newSingleThreadExecutor()

    @After fun end() {
        scope.cancel()
        listOf(mainThread, callsThread, urgentThread).forEach { it.shutdownNow() }
    }

    /** A call at the ear through CallController, ended by [end]: the screen comes back. */
    private fun endedAtTheEar(end: (CallController, UUID, FakeVoice) -> Unit) {
        val voice = FakeVoice()
        val system = FakeSystem()
        val line = VoiceLine(scope, callsThread.asCoroutineDispatcher(), urgentThread.asCoroutineDispatcher()) { voice }
        val controller = CallController(system, line, object : CallLife {
            override fun callStarted() = routes.callStarted()
            override fun callEnded() = routes.callEnded()
        })
        runBlocking(main) { controller.join("0123456789abcdef0123456789abcdef", true); line.settled() }
        runBlocking(main) { routes.available(listOf(earpiece, speaker)); routes.current(earpiece) }
        assertTrue(proximity.held)
        runBlocking(main) { end(controller, system.call!!, voice); line.settled() }
        assertFalse(controller.isLive)
        assertFalse("the screen is not left off", proximity.held)
    }

    @Test fun theNotificationsLeaveReleasesTheScreen() = endedAtTheEar { c, _, _ -> c.leave() }
    @Test fun telecomsDisconnectReleasesTheScreen() = endedAtTheEar { c, call, _ -> c.telecomDisconnected(call) }
    @Test fun theTaskRemovedReleasesTheScreen() = endedAtTheEar { c, _, _ -> c.taskRemoved() }
    @Test fun theEnginesEndReleasesTheScreen() = endedAtTheEar { c, call, voice -> voice.endsByItself(); c.roomChanged(call, voice.callView()) }
    @Test fun aStoppedClientReleasesTheScreen() = endedAtTheEar { c, call, _ -> c.roomChanged(call, null) }
}
