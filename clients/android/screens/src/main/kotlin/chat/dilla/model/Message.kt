package chat.dilla.model


// A message as a conversation, a thread and a report show it, and the field that it is written in.

/**
 * A message. [startsGroup]: its author and [time] are drawn; the ones that follow within a few minutes share them, and a screen reader
 * hears them with each. [actions]: what this person may do with it, in the order in which the sheet lists it.
 */
data class MessageRow(
    val id: String,
    val author: Person,
    val own: Boolean,
    val time: String,
    val startsGroup: Boolean,
    val body: MessageBody,
    val replyTo: ReplyLine? = null,
    val files: List<FileCard> = emptyList(),
    val preview: LinkPreview? = null,
    val reactions: List<Reaction> = emptyList(),
    val thread: ThreadChip? = null,
    val marks: Set<MessageMark> = emptySet(),
    val actions: List<MessageActionKind> = emptyList(),
)

sealed interface MessageBody {
    data class Text(val spans: List<Span>) : MessageBody
    data object Deleted : MessageBody
    /** This device has no key for it. */
    data object Unreadable : MessageBody
    /** Of somebody this person has blocked. [shown] is there only once they asked for it. */
    data class Blocked(val shown: Text?) : MessageBody
}

/** A piece of a message's text. */
sealed interface Span {
    data class Plain(val text: String) : Span
    data class Mention(val name: String, val you: Boolean) : Span
    data class ChannelLink(val name: String) : Span
    data class Link(val to: chat.dilla.model.Link) : Span
    data class Spoiler(val text: String) : Span
    data class Code(val text: String) : Span
    /** One of the server's own. */
    data class Emoji(val picture: PictureRef, val name: String) : Span
}

/** What a message answers, or what is about to be answered. */
sealed interface ReplyLine {
    data class To(val author: String, val text: String) : ReplyLine
    data object Deleted : ReplyLine
}

sealed interface MessageMark {
    data object Edited : MessageMark
    data object Pinned : MessageMark
    data object Sending : MessageMark
    /** Written without a connection. It goes out by itself. */
    data object Waiting : MessageMark
    data object NotSent : MessageMark
    /** From before this person came: a member has handed it on. */
    data class SharedBy(val name: String) : MessageMark
}

/** [React] stands first where reactions are allowed: then a chip can be tapped and the sheet begins with a row of emoji. */
enum class MessageActionKind { React, Reply, ReplyInThread, CopyText, MarkUnread, Pin, Edit, Retry, Discard, Delete, Report, Block }

/** [name] is what a screen reader says, in small letters. */
sealed interface Emoji {
    val name: String
    data class Sign(val text: String, override val name: String) : Emoji
    /** One of the server's own. */
    data class Own(val picture: PictureRef, override val name: String) : Emoji
}
data class Reaction(val emoji: Emoji, val count: Int, val yours: Boolean)
data class ThreadChip(val replies: Int, val last: String)

/** What hangs on a message, or in the tray above the field. A size is finished short text. */
sealed interface FileCard {
    val id: String
    data class Picture(override val id: String, val picture: PictureRef, val state: PictureState) : FileCard
    /** [about]: its size, or how long it plays and its size. */
    data class File(override val id: String, val name: String, val about: String, val state: FileState) : FileCard
    /** On its way out. [picture] is null for what is no picture. */
    data class Upload(override val id: String, val name: String, val picture: PictureRef?, val step: UploadStep) : FileCard
}
sealed interface PictureState {
    data object Ready : PictureState
    data object Loading : PictureState
    /** Large, and on mobile data: it comes when it is asked for. */
    data class Waits(val size: String) : PictureState
    /** The phone had no room to keep it. */
    data object NotSaved : PictureState
}
enum class FileState { Ready, CannotPlay, TooLarge, Gone }
sealed interface UploadStep {
    /** [part] from 0 to 1. */
    data class Uploading(val part: Float) : UploadStep
    data object Paused : UploadStep
    data object Waiting : UploadStep
    data class Failed(val code: String) : UploadStep
    data object TooLarge : UploadStep
    data class Ready(val size: String) : UploadStep
}

/** What a page tells about itself. Where it is comes from the [link], not from the page. */
data class LinkPreview(val link: Link, val title: String, val text: String?, val picture: PictureRef?)

sealed interface MessageAction {
    /** The sheet with everything that can be done with it. */
    data object OpenActions : MessageAction
    data class Do(val kind: MessageActionKind) : MessageAction
    /** Adds this person's reaction or takes it away. */
    data class React(val emoji: Emoji) : MessageAction
    data object MoreEmoji : MessageAction
    data class WhoReacted(val emoji: Emoji) : MessageAction
    data object OpenThread : MessageAction
    /** To the message that this one answers. */
    data object OpenOriginal : MessageAction
    data class OpenPicture(val file: String) : MessageAction
    data class LoadPicture(val file: String) : MessageAction
    data class SaveFile(val file: String) : MessageAction
    data class RetryFile(val file: String) : MessageAction
    data class RemoveFile(val file: String) : MessageAction
    /** The page that the preview is of. */
    data object OpenPreview : MessageAction
    data class OpenLink(val to: Link) : MessageAction
    data class OpenChannel(val name: String) : MessageAction
    data class OpenPerson(val name: String) : MessageAction
    data object ShowBlocked : MessageAction
}

/** Where the field writes to. */
sealed interface FieldPlace {
    data class Channel(val name: String) : FieldPlace
    data class Person(val name: String) : FieldPlace
    data class Room(val name: String) : FieldPlace
    data object Thread : FieldPlace
}

sealed interface FieldState {
    /**
     * [left]: how many characters may still come, near the limit only; less than 0 are too many. [slowFor]: how long until the next message
     * may go; until then the reason stands in the place of the field, and [text] is kept. [fetchesPreview]: the page of a link is on its way.
     */
    data class Open(
        val text: String,
        val place: FieldPlace,
        val reply: ReplyLine? = null,
        val editing: Boolean = false,
        val files: List<FileCard> = emptyList(),
        val suggestions: List<Suggestion> = emptyList(),
        val left: Int? = null,
        val slowFor: String? = null,
        val fetchesPreview: Boolean = false,
    ) : FieldState
    data class Closed(val reason: FieldClosed) : FieldState
}
sealed interface FieldClosed {
    /** Only some may post there. */
    data class ReadOnly(val channel: String) : FieldClosed
    data class MayNotWrite(val channel: String) : FieldClosed
    data class TimedOut(val until: String) : FieldClosed
    data class Paused(val stop: TrustStop) : FieldClosed
    data object WaitsForUpdate : FieldClosed
}

/** What a typed @, # or : may mean. */
sealed interface Suggestion {
    data class Someone(val person: Person) : Suggestion
    data object Everyone : Suggestion
    data class Channel(val name: String) : Suggestion
    data class OfEmoji(val emoji: Emoji) : Suggestion
}

sealed interface FieldAction {
    data class Edit(val text: String) : FieldAction
    data object Send : FieldAction
    data object Attach : FieldAction
    /** Of the reply or of the edit. */
    data object Cancel : FieldAction
    data class Pick(val suggestion: Suggestion) : FieldAction
    data class RemoveFile(val file: String) : FieldAction
    data class RetryFile(val file: String) : FieldAction
    data object RemovePreview : FieldAction
}

/** The picker shows [groups] of the [tab]; with a [query], what fits it. Without a [server] there is no tab for its own. */
data class EmojiPickerState(val query: String, val tab: EmojiTab, val server: String?, val groups: List<EmojiGroup>)
enum class EmojiTab { Recent, Server, All }
/** [title] is null where the tab says it already. */
data class EmojiGroup(val title: EmojiTab?, val emoji: List<Emoji>)
sealed interface EmojiPickerAction {
    data class Search(val query: String) : EmojiPickerAction
    data class ShowTab(val tab: EmojiTab) : EmojiPickerAction
    data class Pick(val emoji: Emoji) : EmojiPickerAction
}
