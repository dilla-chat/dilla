package chat.dilla.conversation

import chat.dilla.components.AttachFrom
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Emoji
import chat.dilla.model.EmojiPickerAction
import chat.dilla.model.EmojiPickerState
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldState
import chat.dilla.model.Loadable
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageRow
import chat.dilla.model.Notice
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed
import chat.dilla.people.ReportAction
import chat.dilla.people.ReportState

/** A channel, a conversation with people, or a thread. [id]: which one. With another id the page begins anew, and nothing of the one before stays on it: two can have the same name. */
data class ConversationState(
    val id: RemoteId,
    val place: Place,
    val content: Content,
    val field: FieldState,
    val connection: ConnectionLine? = null,
    val callBar: CallBar? = null,
    val typing: Typing? = null,
    val news: News? = null,
    val sheet: ConversationSheet? = null,
    /** This phone was away for so long that messages may be missing. It stands there once, in the first conversation that is opened, until it is closed. */
    val wasAway: Boolean = false,
    /** Somebody was blocked just now, from here: it says so for a while, with the way back. */
    val justBlocked: JustBlocked? = null,
    /** What went wrong just now: a line above the field, or the banner of a save that failed. */
    val notice: Notice? = null,
) {
    /** Without a connection nobody can be seen typing. */
    val seenTyping: Typing? get() = typing.takeIf { connection == null }
}

/** A direct message or a mention that came somewhere else. [title]: of the conversation or of who wrote. It stays for a moment, and says nothing of the text. */
data class News(val id: String, val person: Person, val title: String, val where: NewsPlace, val time: String) { override fun toString() = printed(person, title, where, time, id = id) }
sealed interface NewsPlace {
    data object Dm : NewsPlace
    data class Channel(val name: String, val server: String) : NewsPlace { override fun toString() = printed(name, server) }
}

/** What stands in the header. */
sealed interface Place {
    /** [members] is null until the instance has said it. [newThreads]: how many of its threads have answers of others that are new to this person. */
    data class Channel(val name: String, val server: String, val members: Int?, val newThreads: Int = 0) : Place { override fun toString() = printed(name, server, members, newThreads) }
    /** [about]: how they are, or when they were last seen, as finished short text. */
    data class Dm(val person: Person, val about: String) : Place { override fun toString() = printed(person, about) }
    /** [people]: how many they are, this person among them. */
    data class Group(val title: String, val people: Int) : Place { override fun toString() = printed(title, people) }
    /** What was answered to one message of a [channel]. */
    data class Thread(val channel: String, val server: String) : Place { override fun toString() = printed(channel, server) }
}

sealed interface Content {
    /** Nothing of it is on this phone yet. [slow]: for more than Motion.slowConnectionAfter. */
    data class Loading(val slow: Boolean) : Content
    /** Nothing of it is on this phone, and there is no connection. */
    data object WaitsForConnection : Content
    /** Nothing of a channel shows before the instance is asked, and [instance] and this app do not understand each other. [old]: which of the two has to be updated. */
    data class WaitsForUpdate(val instance: String, val old: Outdated) : Content { override fun toString() = printed(instance, old) }
    /**
     * [rows] from the oldest to the newest. [older]: what is before them. [startAt]: where it opens, which counts only then. Empty rows: nothing was ever
     * written there, or, with [joinedLater], not since this device came. That is so until it is known that nothing was there before.
     */
    data class Rows(val rows: List<ConversationRow>, val older: Older = Older.None, val startAt: StartAt = StartAt.Newest, val joinedLater: Boolean = true) : Content
    /**
     * Nothing of it can be shown, and it is no wait: [why]. With [canRetry] the page offers to try again ([ConversationAction.OpenAgain]). No board
     * draws it yet: v0 shows the error banner over an empty page, on both phones, whatever the [why].
     */
    data class Failed(val why: WhyFailed, val canRetry: Boolean) : Content
}
/** FeedRefused and FeedInvalid: the server's list of removed messages could not be checked, so none is shown, as on the desktop. Open: the page could not be opened, with this code. */
sealed interface WhyFailed {
    data object FeedRefused : WhyFailed
    data object FeedInvalid : WhyFailed
    data class Open(val code: String) : WhyFailed { override fun toString() = printed(code) }
}
/**
 * Offered: there are more, and the page asks for them by itself when the oldest are near. Failed: there are more, and the last try did not bring them. The page
 * says so and asks again, by a tap or when a person comes back to where it says it.
 */
enum class Older { None, Offered, Loading, Failed }

enum class Outdated { App, Instance }

/** [name]: of who was blocked. */
data class JustBlocked(val id: RemoteId, val name: String) { override fun toString() = printed(name, id = id) }

sealed interface StartAt {
    data object Newest : StartAt
    /** At the line of the new messages, or the newest where there is none. */
    data object New : StartAt
    /** From a search, a pin, a reply or a notification. It is tinted for a moment. With another [number] the page goes there also while it is open; it waits until the row has come. */
    data class Message(val id: String, val number: Int = 0) : StartAt { override fun toString() = printed(id = id) }
}

sealed interface ConversationRow {
    /** The first row of a day. [day] is finished short text. */
    data class Day(val id: String, val day: String) : ConversationRow { override fun toString() = printed(day, id = id) }
    /** Where what is new begins. At most one. */
    data object New : ConversationRow
    data class Message(val message: MessageRow) : ConversationRow
    /** A call that did not ring. */
    data class MissedCall(val id: String, val time: String) : ConversationRow { override fun toString() = printed(time, id = id) }
    /** The oldest row there is. */
    data object Beginning : ConversationRow
    /** The oldest row there is on this phone: what was written before [date], finished short text, is not on it. */
    data class NotOnThisPhone(val date: String) : ConversationRow { override fun toString() = printed(date) }
    /** The oldest row, while somebody else's app is sending what was written before. */
    data object GettingEarlier : ConversationRow
    /** Before the messages that [name] shared, one for each run of them. */
    data class SharedBy(val id: String, val name: String) : ConversationRow { override fun toString() = printed(name, id = id) }
    /** Messages that are not there, one for each run. [why]: only for these two reasons. */
    data class Gap(val id: String, val why: WhyGap) : ConversationRow { override fun toString() = printed(why, id = id) }
    /** In a thread, between the message that started it and its answers: how many there are, also of those that have not come yet. */
    data class Replies(val count: Int) : ConversationRow
    /** In a thread, in the place of the message that started it: this phone does not have it, or may not show it. */
    data object FirstMissing : ConversationRow
}
/** NotShared: whoever shared the rest did not have them, or did not send them. Unchecked: they are here, and the app asks by itself until the messages can be checked. */
enum class WhyGap { NotShared, Unchecked }

sealed interface Typing {
    data class One(val name: String) : Typing { override fun toString() = printed(name) }
    data object Many : Typing
}

/** A row of what is pinned. */
sealed interface Pinned { val id: String }
/** It was there as the list opened and is removed since. It keeps its place until the list is opened again. */
data class PinRemoved(override val id: String, val isChecked: Boolean = true) : Pinned { override fun toString() = printed(id = id) }
/** A message that is pinned. [time]: finished short text with its day. [excerpt] is null where this phone cannot read it. */
data class Pin(override val id: String, val author: Person, val time: String, val excerpt: Excerpt?) : Pinned { override fun toString() = printed(author, time, excerpt, id = id) }

/** [Blocked]: the person has refused it, and only the phone's settings can allow it. */
enum class SaveResult { Saved, Blocked, Failed }

/** What lies over the conversation. The field keeps what stands in it. A sheet about a message shows it as it is now, and goes with it. */
sealed interface ConversationSheet {
    /** What can be done with the message [id]. [recent]: the first emoji to react with. */
    data class Actions(val id: String, val recent: List<Emoji>) : ConversationSheet { override fun toString() = printed(recent, id = id) }
    /** Whether the message [id] is to be deleted. */
    data class AskDelete(val id: String) : ConversationSheet { override fun toString() = printed(id = id) }
    /** Everybody who reacted to the message [id], at one [emoji] or at the first. */
    data class WhoReacted(val id: String, val emoji: Emoji?) : ConversationSheet { override fun toString() = printed(emoji, id = id) }
    /**
     * Whether a change is to be thrown away. The app asks where somebody goes back, gives the change up or opens another place, and only if the text differs from
     * what the field began with. [writing]: which text of the field it is; it goes when that is over.
     */
    data class AskThrowAway(val writing: Int) : ConversationSheet
    /** Not [cameraIsOpen]: the person has refused it. */
    data class Attach(val cameraIsOpen: Boolean = true) : ConversationSheet
    /** [size] is over what a message takes, finished short text. [smaller]: how large a smaller version would be; null if none can be made. */
    data class TooLarge(val file: String, val name: String, val size: String, val smaller: String?) : ConversationSheet { override fun toString() = printed(name, size) }
    /** The picture or the video [file] of the message [id], large. [time]: of the message, finished short text with its day. [save]: what became of the last try to save it. */
    data class Viewer(val id: String, val file: String, val time: String, val save: SaveResult? = null) : ConversationSheet { override fun toString() = printed(time, save, id = id) }
    /** What is pinned here, as the app orders it. */
    data class Pins(val pins: Loadable<List<Pinned>>) : ConversationSheet { override fun toString() = printed(pins) }
    /** The report of one message, and what became of it. */
    data class Report(val report: ReportState) : ConversationSheet
    /** Every emoji, for a reaction to the message [id]. */
    data class PickEmoji(val id: String, val state: EmojiPickerState) : ConversationSheet { override fun toString() = printed(state, id = id) }
}

sealed interface ConversationAction {
    data object Back : ConversationAction
    /** From the banner of a save that failed. */
    data object OpenStorage : ConversationAction
    data object DismissNotice : ConversationAction
    data object OpenThreads : ConversationAction
    /** Of a channel with its members, or of a person. */
    data object OpenInfo : ConversationAction
    data object Call : ConversationAction
    data class CallBack(val id: String) : ConversationAction
    /** The oldest rows are near. */
    data object LoadOlder : ConversationAction
    /** Of a page that could not be opened ([Content.Failed]). */
    data object OpenAgain : ConversationAction
    /** "Contact the host", where what came did not pass Dilla's check. */
    data object ContactHost : ConversationAction
    /**
     * Whether the person is at the end, where they see what comes. Told once as the list opens, and at each change. While they are not, no row may leave at
     * the other end: they may be reading it.
     */
    data class AtNewest(val isThere: Boolean) : ConversationAction
    data class Act(val id: String, val action: MessageAction) : ConversationAction
    data class Field(val action: FieldAction) : ConversationAction
    /** That this phone was away has been read. */
    data object CloseAway : ConversationAction
    /** The safety numbers of whom the field waits for. */
    data object Compare : ConversationAction
    data class OnReport(val action: ReportAction) : ConversationAction
    data class Unblock(val id: RemoteId) : ConversationAction
    /** That somebody was blocked has been there long enough. */
    data object CloseBlocked : ConversationAction
    /** What has to be updated, on the page of the instance. */
    data object OpenUpdate : ConversationAction
    data object CloseSheet : ConversationAction
    /** In the viewer, to another [file] of the message [id]. */
    data class View(val id: String, val file: String) : ConversationAction { override fun toString() = printed(id = id) }
    /** From what is pinned to the message itself. */
    data class ToMessage(val id: String) : ConversationAction
    /** What is pinned did not come. */
    data object LoadPins : ConversationAction
    /** Asked, and yes. */
    data class Delete(val id: String) : ConversationAction
    /** Asked, and yes: the change goes, and the draft comes back. */
    data class ThrowChangeAway(val writing: Int) : ConversationAction
    data class Attach(val from: AttachFrom) : ConversationAction
    /** The page of the phone's settings where the camera is allowed. */
    data object OpenSettings : ConversationAction
    /** A smaller version of the file in [ConversationSheet.TooLarge]. Closing that sheet leaves the file out. */
    data class SendSmaller(val file: String) : ConversationAction
    data class OfEmoji(val action: EmojiPickerAction) : ConversationAction
    data class OpenNews(val id: String) : ConversationAction
    /** Its time is over, or it was swiped away. */
    data class NewsGone(val id: String) : ConversationAction
    data class OnCall(val action: CallBarAction) : ConversationAction
}
