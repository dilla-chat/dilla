package chat.dilla.app

import chat.dilla.model.Output
import chat.dilla.model.OutputKind
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * A call's audio routes (phone voice plan, task A5): Telecom's endpoints as the Outputs sheet and the dock show them, the person's pick asked
 * of Telecom, the engine's media reopened on every change of route, and the screen turned off at the ear. Telecom itself is behind
 * VoiceCallService.kt ([RoutePlatform]); everything here is tested on the JVM. A Bluetooth device's name is shown inside the app alone: it
 * reaches no notification, no Telecom attribute and no log, and prints as its length.
 */

/** An audio route as Telecom offers it (CallEndpointCompat): [id] is Telecom's own for it, [name] the system's. */
data class Endpoint(val id: String, val kind: EndpointKind, val name: String) { override fun toString() = "Endpoint(id=$id, $kind, ${name.length})" }

enum class EndpointKind { Earpiece, Speaker, Wired, Bluetooth, Other }

/** BLUETOOTH_CONNECT (Android 12 and later): asked at the first pick of a headset; before Android 12 there is nothing to ask ([Allowed]). */
enum class BluetoothPermission { NotAsked, Allowed, Refused }

/** What the Outputs sheet (RoomSheet.Outputs) and the dock (DockState.output) are drawn from; [inUse] null before Telecom has said. */
data class Routes(val outputs: List<Output> = emptyList(), val inUse: OutputKind? = null)

/**
 * The routes the person may pick (the shared `outputs` cases of clients/phone-core/cases/voice.json): the speaker, the earpiece, then each other
 * route Telecom offers in its order. The earpiece is hidden while a wired headset is there (the phone sends the earpiece's sound to the cable).
 * Bluetooth is hidden once its permission was refused. A Bluetooth device and a route of a kind the app has no word for (a cast, say) are named as
 * the system names them; such a route without a name is not offered, and a Bluetooth device without one is worded by the app ([Output.name] null).
 *
 * The cases name the iPhone's ports. Telecom's endpoint types stand for them: TYPE_EARPIECE is "receiver", TYPE_SPEAKER "speaker",
 * TYPE_WIRED_HEADSET "headphones"/"headsetMic", TYPE_BLUETOOTH "bluetooth"/"a2dp", and every other type ("usb", "carPlay", "airPlay": streaming
 * or unknown here) is [EndpointKind.Other].
 */
fun routesOf(available: List<Endpoint>, current: Endpoint?, bluetooth: BluetoothPermission): Routes {
    val wired = available.any { it.kind == EndpointKind.Wired }
    val shown = available.filter { route ->
        when (route.kind) {
            EndpointKind.Earpiece -> !wired
            EndpointKind.Bluetooth -> bluetooth != BluetoothPermission.Refused
            EndpointKind.Speaker, EndpointKind.Wired -> true
            EndpointKind.Other -> route.name.isNotBlank()
        }
    }.sortedBy { if (it.kind == EndpointKind.Speaker) 0 else if (it.kind == EndpointKind.Earpiece) 1 else 2 }
    val outputs = shown.map { route ->
        val kind = kindOf(route.kind)
        val named = (kind == OutputKind.Bluetooth || kind == OutputKind.Other) && route.name.isNotBlank()
        Output(route.id, kind, route.name.takeIf { named }, inUse = route.id == current?.id)
    }
    return Routes(outputs, current?.let { kindOf(it.kind) })
}

private fun kindOf(kind: EndpointKind): OutputKind = when (kind) {
    EndpointKind.Earpiece -> OutputKind.Earpiece
    EndpointKind.Speaker -> OutputKind.Speaker
    EndpointKind.Wired -> OutputKind.Wired
    EndpointKind.Bluetooth -> OutputKind.Bluetooth
    EndpointKind.Other -> OutputKind.Other
}

/** Telecom's side of the routes (VoiceCallService.kt): asks it to move the call's sound to [endpoint]; whether it did. */
fun interface RoutePlatform {
    suspend fun request(endpoint: Endpoint): Boolean
}

/** The screen off at the ear: the proximity wake lock held (true) or released (false). */
fun interface Proximity {
    fun hold(on: Boolean)
}

/** BLUETOOTH_CONNECT as the phone has it now, and the question put to the person: whether it was allowed, null where nothing was answered. */
interface BluetoothAccess {
    val permission: BluetoothPermission
    suspend fun ask(): Boolean?
}

/**
 * The routes of the call that lives. Telecom's endpoints come in through [available] and [current] (from the service, for its own call only);
 * the room picks through [pick]. Each change of the current route after the first reopens the engine's media ([routeChanged]:
 * CallController.routeChanged, which the engine hears once joined and not held). Used from the main thread alone.
 */
class AudioRoutes(
    private val platform: RoutePlatform,
    private val proximity: Proximity,
    private val bluetooth: BluetoothAccess,
    private val routeChanged: () -> Unit,
) {
    private val shown = MutableStateFlow(Routes())
    val state: StateFlow<Routes> = shown
    private var live = false
    private var endpoints: List<Endpoint> = emptyList()
    private var now: Endpoint? = null
    private var held = false

    fun callStarted() {
        live = true
        endpoints = emptyList()
        now = null
        show()
    }

    /** Every way a call ends comes here (CallLife.callEnded): nothing of its routes stays, and the screen is never left off. */
    fun callEnded() {
        live = false
        endpoints = emptyList()
        now = null
        show()
    }

    fun available(routes: List<Endpoint>) {
        if (!live) return
        endpoints = routes
        show()
    }

    fun current(route: Endpoint) {
        if (!live) return
        val before = now
        now = route
        show()
        if (before != null && before.id != route.id) routeChanged()
    }

    /**
     * The person's pick in the Outputs sheet, by its [Output.id]. A headset's first pick asks for BLUETOOTH_CONNECT; refused, the headset is no
     * longer offered and nothing moves. Answers whether Telecom moved the sound.
     */
    suspend fun pick(outputId: String): Boolean {
        val route = endpoints.firstOrNull { it.id == outputId } ?: return false
        if (route.kind == EndpointKind.Bluetooth) {
            when (bluetooth.permission) {
                BluetoothPermission.Refused -> return false
                BluetoothPermission.NotAsked -> {
                    val allowed = bluetooth.ask()
                    show()
                    if (allowed != true || !live) return false
                }
                BluetoothPermission.Allowed -> Unit
            }
        }
        return live && platform.request(route)
    }

    private fun show() {
        shown.value = if (live) routesOf(endpoints, now, bluetooth.permission) else Routes()
        val atTheEar = live && now?.kind == EndpointKind.Earpiece
        if (atTheEar != held) {
            held = atTheEar
            proximity.hold(atTheEar)
        }
    }
}
