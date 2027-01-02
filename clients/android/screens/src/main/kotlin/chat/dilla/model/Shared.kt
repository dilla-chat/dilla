package chat.dilla.model

import androidx.compose.ui.graphics.Color


// What several screens show. An id is an opaque string, and what an instance gave one is a [RemoteId]; a time finished short text.

/**
 * Which server, channel, conversation or person. Each instance picks its own ids, and one that means harm can give something of its own the id of something
 * elsewhere. So whatever leads to one of them, or names it in a state, an action or a sheet, has always both.
 */
data class RemoteId(val instance: Host, val id: String) {
    /** For lists: what they keep of a row has to fit into a saved state. */
    val key: String get() = "${instance.shown} $id"
    override fun toString() = printed(instance, id = id)
}

/** A picture that the app's PictureSource paints. */
data class PictureRef(val id: String)

/** [Unknown]: the engine does not know, as of somebody with whom one shares no server. It is neither drawn nor said. */
enum class Presence { Online, Idle, DoNotDisturb, Offline, Unknown }

/** [handle] is without the @. Without a [picture], [initials] stand on the ground that the name chooses (avatarGround). */
data class Person(
    val id: RemoteId,
    val name: String,
    val handle: String,
    val initials: String,
    val picture: PictureRef?,
    val isBot: Boolean,
    val presence: Presence,
) {
    override fun toString() = printed(name, handle, picture, isBot, presence, id = id)
}

/** The line under the status bar. There is none while all is well. */
sealed interface ConnectionLine {
    data object Offline : ConnectionLine
    data class Connecting(val node: String) : ConnectionLine { override fun toString() = printed(node) }
    data object CatchingUp : ConnectionLine
}

/** From the mildest to the most severe: of several banners only the most severe shows. */
enum class BannerKind { News, Warning, Error }

/** The block under the header. Each family names its own cases by what they mean; the kind gives the colour of the edge. */
interface Banner {
    val kind: BannerKind
}

/** What is unread in a row or behind a tab. */
sealed interface Mark {
    data object None : Mark
    data class New(val n: Int) : Mark
    data class Mention(val n: Int) : Mark
}

/** The call that goes on while another screen is open. [time] is there in a DM call only. */
/** [micLocked]: the microphone is not the person's to switch now (a moderator's mute or deafen, or no microphone). */
data class CallBar(val place: CallPlace, val time: String?, val state: CallBarState, val micLocked: Boolean = false) { override fun toString() = printed(place, time, state, micLocked) }
enum class CallBarState { Connected, Muted, Rejoining }
/** Open leads back to the call. */
enum class CallBarAction { Open, Mute, Unmute, Leave }
sealed interface CallPlace {
    data class Room(val name: String, val server: String) : CallPlace { override fun toString() = printed(name, server) }
    /** [id]: the conversation's, by which the call is known; never by its [title], as two people may have one name. */
    data class Dm(val id: RemoteId, val title: String) : CallPlace { override fun toString() = printed(title, id = id) }
}

/** A list that comes from the instance. */
sealed interface Loadable<out T> {
    data object Loading : Loadable<Nothing>
    data object Failed : Loadable<Nothing>
    data class Ready<T>(val value: T) : Loadable<T>
}

enum class NotifyChoice { All, Mentions, Nothing }

/** What is known about a person's safety number. Where nothing is known, a state holds null: it is not drawn. */
enum class Trust { FirstSeen, NotCompared, Verified, Changed }

/** About the person's own account: a device that no list of theirs names, or one under another identity. Sending is paused where it is. */
enum class OwnTrust { UnknownDevice, OtherIdentity }

/** Why nothing is sent until a person has looked. */
sealed interface TrustStop {
    data class PersonChanged(val name: String) : TrustStop { override fun toString() = printed(name) }
    data object UnknownDevice : TrustStop
    data object OtherIdentity : TrustStop
    data object NothingToCompare : TrustStop
    /** A device in the conversation failed the identity check for another reason, or for one the app does not know. There is nothing to compare. */
    data object LeafFailed : TrustStop
}

/** [done] of [total] parts, which are at least one: from the last one on, everything is there. */
/** [joining]: conversations still to join, once all parts are read. */
data class Progress(val done: Int, val total: Int, val joining: Int = 0)

enum class SecondFactor { AuthenticatorApp, Passkey }

/** A colour as an instance keeps it, of a role for one: red, green and blue in one number, 0 for none. */
fun instanceColor(rgb: Int): Color? = if (rgb == 0) null else Color(rgb or OPAQUE)
private const val OPAQUE = 0xFF000000.toInt()
