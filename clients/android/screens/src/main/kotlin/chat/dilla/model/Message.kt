package chat.dilla.model


// A message as a conversation, a thread and a report show it, and the field that it is written in. What prints one of these, such as a
// log line or the report of a crash, prints only what kind it is and how long ([printed]).

/**
 * A message. [startsGroup]: its author and [time] are drawn; the ones that follow within a few minutes share them, and a screen reader
 * hears them with each. [actions]: what this person may do with it, in the order in which the sheet lists it. [opened]: what they have
 * opened in it, which the conversation holds ([OpenedParts]). [changes]: what of this person's is not with the others yet, the oldest first; the message itself
 * shows what everybody has.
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
    val opened: Opened = Opened(),
    val changes: List<Change> = emptyList(),
) {
    /** Those that stand under it. One that was not sent has a row of its own, and one that was deleted has nothing left to change. */
    val shownChanges: List<Change> get() = when {
        MessageMark.NotSent in marks -> emptyList()
        body is MessageBody.Deleted -> changes.filter { it.what == MessageActionKind.Edit && it.step == ChangeStep.Failed && it.text != null }.map { if (it.offers == ChangeOffer.Nothing) it else it.copy(offers = ChangeOffer.Discard) }
        else -> changes
    }
    override fun toString() = printed(author, own, time, startsGroup, body, replyTo, files, preview, reactions, thread, marks, actions, opened, changes, id = id)
}

/** [hidden]: the hidden texts, by their place among the spans. [reactions]: all of them, where not all have room. */
data class Opened(val hidden: Set<Int> = emptySet(), val blocked: Boolean = false, val reactions: Boolean = false)

/**
 * What a person has opened in the messages of a conversation, by the id of the message. The conversation holds it and not the row, which goes when it
 * scrolls away: what was opened stays open under a thread or a sheet and further up, and is hidden again once they have left.
 */
data class OpenedParts(private val of: Map<String, Opened> = emptyMap()) {
    operator fun get(message: String): Opened = of[message] ?: Opened()
    fun after(message: String, action: MessageAction): OpenedParts {
        val before = this[message]
        val now = when (action) {
            is MessageAction.ShowHidden -> before.copy(hidden = before.hidden + action.at)
            MessageAction.ShowBlocked -> before.copy(blocked = true)
            MessageAction.ShowReactions -> before.copy(reactions = true)
            else -> return this
        }
        return OpenedParts(of + (message to now))
    }
    /** Another text has other places in it, so what was hidden there is hidden again, and a blocked author's words too; all the reactions stay open (as the iPhone). */
    fun edited(message: String): OpenedParts = OpenedParts(of + (message to this[message].copy(hidden = emptySet(), blocked = false)))
}

sealed interface MessageBody {
    /**
     * [spans]: the words in a row. [blocks]: the same as the desktop's markdown reads them, where the message has them (round 5): code blocks,
     * quotes, headings, lists and tables, each of its own; then [spans] are all their words, for an excerpt and for what can be pressed.
     */
    data class Text(val spans: List<Span>, val blocks: List<Block>? = null) : MessageBody
    /** Not [isChecked]: this device could not check who removed it. */
    data class Deleted(val isChecked: Boolean = true) : MessageBody
    /** This device has no key for it. */
    data object Unreadable : MessageBody
    /** Of somebody this person has blocked. [shown] is there only once they asked for it. */
    data class Blocked(val shown: Text?) : MessageBody
}

/** A piece of a message's text. People and channels lead by their [Mention.id], never by the name: two can be called the same. */
sealed interface Span {
    data class Plain(val text: String) : Span { override fun toString() = printed(text) }
    data class Mention(val id: RemoteId, val name: String, val you: Boolean) : Span { override fun toString() = printed(name) }
    data class ChannelLink(val id: RemoteId, val name: String) : Span { override fun toString() = printed(name) }
    /** [shown]: what is drawn of a long address (round 5: the first 39 characters and "…", the host whole); [to] is what it opens, and what is copied. */
    data class Link(val to: chat.dilla.model.Link, val shown: String? = null) : Span { override fun toString() = "Link($to, ${shown?.length})" }
    /** Words in bold, italic or struck through. */
    data class Styled(val text: String, val strong: Boolean = false, val em: Boolean = false, val strike: Boolean = false) : Span { override fun toString() = printed(text, strong, em, strike) }
    /** The desktop's third ink: the host in brackets after a link's own words, "(git.midgard.example)". */
    data class Muted(val text: String) : Span { override fun toString() = printed(text) }
    /** [secret]: the spoiler's number in the message, where the engine gives one: its parts in other blocks are the same secret. */
    data class Spoiler(val text: String, val secret: Int? = null) : Span { override fun toString() = printed(text) }
    data class Code(val text: String) : Span { override fun toString() = printed(text) }
    /** One of the server's own. */
    data class Emoji(val picture: PictureRef, val name: String) : Span { override fun toString() = printed(name) }
}

/** A part of a message as the desktop's markdown reads it (round 5). */
sealed interface Block {
    data class Paragraph(val spans: List<Span>) : Block
    /** A fenced block: no wrapping, no colours, scrolled sideways, with its [language] as written and a way to copy it. */
    data class Code(val text: String, val language: String?) : Block { override fun toString() = printed(text, language) }
    data class Quote(val spans: List<Span>) : Block
    /** [level]: 1 to 3. */
    data class Heading(val level: Int, val spans: List<Span>) : Block
    /** [start]: the first number of an [ordered] list. An item's [Item.nested] list is one level deep, as on the desktop. */
    data class Items(val ordered: Boolean, val start: Int, val items: List<Item>) : Block
    data class Table(val head: List<List<Span>>, val rows: List<List<List<Span>>>) : Block
}
data class Item(val spans: List<Span>, val nested: Block.Items? = null)

/** The pieces that [hidden] opened, and every other part of the same spoilers: one number is one secret, wherever it stands (as on the iPhone). */
fun List<Span>.openedOf(hidden: Set<Int>): Set<Int> {
    val secrets = hidden.mapNotNull { (getOrNull(it) as? Span.Spoiler)?.secret }.toSet()
    return hidden + indices.filter { (this[it] as? Span.Spoiler)?.secret?.let { secret -> secret in secrets } == true }
}

/** A text of [blocks], with all their words in a row in the order they are drawn: a code block's are its own. */
fun textOf(blocks: List<Block>): MessageBody.Text = MessageBody.Text(blocks.flatMap { it.words() }, blocks)
private fun Block.words(): List<Span> = when (this) {
    is Block.Paragraph -> spans
    is Block.Code -> emptyList()
    is Block.Quote -> spans
    is Block.Heading -> spans
    is Block.Items -> items.flatMap { it.spans + it.nested?.words().orEmpty() }
    is Block.Table -> (head + rows.flatten()).flatten()
}

/**
 * A line of a message for another place, such as a quote or a row of a list. What is hidden there, or was written by a blocked person, is
 * not in it: so it can be neither drawn nor said there. The way to one with a text is [excerpt], from the body of a message: whoever fills
 * the screens cannot make it of a raw text, where nothing says what is hidden.
 */
sealed interface Excerpt {
    @ConsistentCopyVisibility
    data class Text internal constructor(val text: String) : Excerpt { override fun toString() = printed(text) }
    /** Something in it is hidden, so nothing of it stands here. */
    data object Hidden : Excerpt
    data object Blocked : Excerpt
    /** There is no text: what it holds is named in its place. [count] of them. */
    data class Holds(val what: Enclosed, val count: Int = 1) : Excerpt
}
/** Pictures and other files together are files. Other: what a newer Dilla sends and this one cannot name. */
enum class Enclosed { Picture, Gif, File, Poll, Other }

/**
 * [opened]: once a person has opened all that is hidden in it, it stands here as well. [holds]: what the message has besides a text. Null where there is
 * nothing to show of it. The whole message is needed: of one that was cut nobody can say what was hidden in it.
 */
fun MessageBody.excerpt(opened: Opened = Opened(), holds: Excerpt.Holds? = null): Excerpt? = when (this) {
    is MessageBody.Text -> if (spans.openedOf(opened.hidden).let { shown -> spans.withIndex().any { (at, span) -> span is Span.Spoiler && at !in shown } }) Excerpt.Hidden else spans.joinToString("") { it.words }.let { if (it.isBlank()) holds else Excerpt.Text(it) }
    is MessageBody.Blocked -> if (shown == null) Excerpt.Blocked else shown.excerpt(opened, holds)
    is MessageBody.Deleted, MessageBody.Unreadable -> null
}
/** What stands for the message where it has no text; null where it is gone or cannot be read. Other: nothing that this app can name. */
val MessageRow.holds: Excerpt.Holds?
    get() = when {
        body is MessageBody.Deleted || body is MessageBody.Unreadable -> null
        files.isEmpty() -> Excerpt.Holds(Enclosed.Other)
        else -> Excerpt.Holds(if (files.all { it is FileCard.Picture }) Enclosed.Picture else Enclosed.File, files.size)
    }
/** Of a newer Dilla: there is something, and nothing of it can be drawn. */
val MessageRow.isUnknown: Boolean get() = files.isEmpty() && preview == null && ((body as? MessageBody.Blocked)?.shown ?: body as? MessageBody.Text)?.let { text ->
    // A code block's words are its own: a message of code alone has them.
    text.spans.all { it.words.isBlank() } && text.blocks.orEmpty().none { it is Block.Code && it.text.isNotBlank() }
} == true

private val Span.words: String
    get() = when (this) {
        is Span.Plain -> text
        is Span.Mention -> "@$name"
        is Span.ChannelLink -> "#$name"
        is Span.Link -> to.shown
        is Span.Spoiler -> text
        is Span.Code -> text
        is Span.Styled -> text
        is Span.Muted -> text
        is Span.Emoji -> ":$name:"
    }

/** What a message answers, or what is about to be answered. */
sealed interface ReplyLine {
    /** [mine]: it answers this person's own message, which the quote names "You" (round 5). */
    data class To(val author: String, val excerpt: Excerpt, val mine: Boolean = false) : ReplyLine { override fun toString() = printed(author, excerpt, mine) }
    data object Deleted : ReplyLine
    /** This device does not have it, which says nothing of whether it is still there. */
    data object Missing : ReplyLine
}

sealed interface MessageMark {
    data object Edited : MessageMark
    data object Pinned : MessageMark
    data object Sending : MessageMark
    /** Written without a connection. It goes out by itself. */
    data object Waiting : MessageMark
    data object NotSent : MessageMark
    /** This person reported it. */
    data object Reported : MessageMark
    /** Restored from the own backup. It is not drawn, and a reader hears it. */
    data object FromArchive : MessageMark
    /** From before this person came: a member has handed it on. */
    data class SharedBy(val name: String) : MessageMark { override fun toString() = printed(name) }
}

/**
 * An edit, a removal, a reaction or a pin of one's own that is on its way or did not arrive. [id] is its own, with which [MessageAction.RetryChange] and
 * [MessageAction.DiscardChange] name it. [emoji]: of a reaction, and [text]: of an edit, as far as the app knows them; two of a kind are told apart by that.
 * [removes]: a reaction was to be taken away, not added. [offers]: what can be done once it has failed.
 */
data class Change(val id: String, val what: MessageActionKind, val step: ChangeStep, val emoji: Emoji? = null, val text: String? = null, val offers: ChangeOffer = ChangeOffer.Retry, val removes: Boolean = false) {
    override fun toString() = printed(what, step, emoji, text, offers, removes, id = id)
}
enum class ChangeStep { Saving, Failed }
/** Nothing newer is ever overwritten by one tap. */
enum class ChangeOffer {
    /** To try it again or to give it up. An edit only while the message reads as it did when that edit was sent. */
    Retry,
    /** To give it up, and to copy its text if there is one: nobody knows whether something else stands there now, as after a new start of the app. */
    Discard,
    /** The same, and the page says why: the message reads otherwise now, which this edit would undo. */
    Overtaken,
    /** Nothing: the field is open with that message, and there it is decided. */
    Nothing,
}

/** Retry and Discard are for a message that was not sent, and never for a change of one. [React] stands first where reactions are allowed: then a chip can be tapped and the sheet begins with a row of emoji. */
enum class MessageActionKind { React, Reply, ReplyInThread, CopyText, MarkUnread, Pin, Unpin, Edit, Retry, Discard, Delete, Report, Block }

/** [name] is what a screen reader says, in small letters. */
sealed interface Emoji {
    val name: String
    data class Sign(val text: String, override val name: String) : Emoji { override fun toString() = printed(text, name) }
    /** One of the server's own. */
    data class Own(val picture: PictureRef, override val name: String) : Emoji { override fun toString() = printed(picture, name) }
}
/** [people]: who it was, as far as it is known; the others are only counted. */
data class Reaction(val emoji: Emoji, val count: Int, val yours: Boolean, val people: List<Reactor> = emptyList())
data class Reactor(val person: Person, val isYou: Boolean)
/** [unread]: how many answers of others are new to this person. */
data class ThreadChip(val replies: Int, val last: String, val unread: Int = 0) { override fun toString() = printed(replies, last, unread) }

/** What hangs on a message, or in the tray above the field. A size is finished short text. */
sealed interface FileCard {
    val id: String
    data class Picture(override val id: String, val picture: PictureRef, val state: PictureState) : FileCard
    /** [about]: its size, or how long it plays and its size. [media]: it plays in its place. */
    data class File(override val id: String, val name: String, val about: String, val state: FileState, val media: Media? = null) : FileCard { override fun toString() = printed(name) }
    /**
     * On its way out. [picture]: its preview, null for what is no picture and for a picture whose preview has not come. [kind]: a picture, a video or another
     * file, whether its preview has come or not. [isCleaned] comes from the engine: true only where the place it was taken and other hidden details are known
     * to be removed; the sentence is shown only when it is true of every picture and video in the tray that will be sent (one that is too large
     * will not be, and does not count).
     */
    data class Upload(
        override val id: String, val name: String, val picture: PictureRef?, val step: UploadStep, val isCleaned: Boolean = false,
        /** Given every time, never guessed from the preview: a photo whose preview has not come is a picture all the same. */
        val kind: UploadKind,
    ) : FileCard { override fun toString() = printed(name, kind) }
}
/** A sound or a video that this phone can play. [picture]: what a video shows now, or before it plays; null until there is one. */
data class Media(val kind: MediaKind, val step: MediaStep, val picture: PictureRef? = null)
enum class MediaKind { Sound, Video }
sealed interface MediaStep {
    data object Stopped : MediaStep
    data object Loading : MediaStep
    /** [at]: finished short text, once a second. [part]: how much of it is over, from 0 to 1. */
    data class Playing(val at: String, val part: Float) : MediaStep { override fun toString() = printed(at, part) }
    data class Paused(val at: String, val part: Float) : MediaStep { override fun toString() = printed(at, part) }
}
sealed interface PictureState {
    data object Ready : PictureState
    data object Loading : PictureState
    /** Large, and on mobile data: it comes when it is asked for. */
    data class Waits(val size: String) : PictureState { override fun toString() = printed(size) }
    /** The phone had no room to keep it. */
    data object NotSaved : PictureState
    /** It did not come, with this code. A tap asks for it again. */
    data class Failed(val code: String) : PictureState { override fun toString() = printed(code) }
}
enum class FileState { Ready, CannotPlay, TooLarge, Gone }
/** What an upload is, apart from whether its preview has come. */
enum class UploadKind { Picture, Video, File }

sealed interface UploadStep {
    /** From the phone, and then what must not go with it is taken out. */
    data object Reading : UploadStep
    data object Preparing : UploadStep
    /** [part] from 0 to 1. */
    data class Uploading(val part: Float) : UploadStep
    data object Paused : UploadStep
    data object Waiting : UploadStep
    data class Failed(val code: String) : UploadStep { override fun toString() = printed(code) }
    /** It never goes. [instance]: whose own limit it is over; null for the limit of Dilla. */
    data class TooLarge(val instance: Host? = null) : UploadStep
    data class Ready(val size: String) : UploadStep { override fun toString() = printed(size) }
}

/** What a file that did not go to the [instance] shows, by the [code] of the engine or of the instance: one that is too large is not tried again. */
fun uploadFailed(code: String, instance: Host): UploadStep = when (code) {
    "E_ATTACHMENT_TOO_LARGE" -> UploadStep.TooLarge()
    "E_TOO_LARGE" -> UploadStep.TooLarge(instance)
    else -> UploadStep.Failed(code)
}

/** What a page tells about itself. Where it is comes from the [link], not from the page. */
data class LinkPreview(val link: Link, val title: String, val text: String?, val picture: PictureRef?) { override fun toString() = printed(title, text) }

sealed interface MessageAction {
    /** The sheet with everything that can be done with it. */
    data object OpenActions : MessageAction
    data class Do(val kind: MessageActionKind) : MessageAction
    /** Of a [Change] that failed, by its [id]. If that change is not failed any more, nothing happens. */
    data class RetryChange(val id: String) : MessageAction
    data class DiscardChange(val id: String) : MessageAction
    /** "copy" of a code block: its code alone, the [at]th block of the message. */
    data class CopyCode(val at: Int) : MessageAction
    /** The text of an edit goes to the clipboard, and the edit stays. */
    data class CopyChange(val id: String) : MessageAction
    /** Adds this person's reaction or takes it away. */
    data class React(val emoji: Emoji) : MessageAction
    data object MoreEmoji : MessageAction
    /** The sheet with everybody, at one [emoji] or at the first. */
    data class WhoReacted(val emoji: Emoji?) : MessageAction
    data object OpenThread : MessageAction
    /** To the message that this one answers. */
    data object OpenOriginal : MessageAction
    /** A picture, or a video, on a page of its own. */
    data class OpenPicture(val file: String) : MessageAction
    data class LoadPicture(val file: String) : MessageAction
    /** To the photos of the phone, or for what is neither a picture nor a video where the person says. */
    data class SaveFile(val file: String) : MessageAction
    /** With the phone's own sheet. */
    data class ShareFile(val file: String) : MessageAction
    data class Play(val file: String) : MessageAction
    /** It stays where it is, and goes on from there. */
    data class Pause(val file: String) : MessageAction
    data class RetryFile(val file: String) : MessageAction
    data class RemoveFile(val file: String) : MessageAction
    /** The page that the preview is of. */
    data object OpenPreview : MessageAction
    data class OpenLink(val to: Link) : MessageAction
    data class OpenChannel(val id: RemoteId) : MessageAction
    data class OpenPerson(val id: RemoteId) : MessageAction
    /** The hidden text at this place among the spans. */
    data class ShowHidden(val at: Int) : MessageAction
    data object ShowBlocked : MessageAction
    /** All of the reactions. */
    data object ShowReactions : MessageAction
}

/** Where the field writes to. */
sealed interface FieldPlace {
    data class Channel(val name: String) : FieldPlace { override fun toString() = printed(name) }
    data class Person(val name: String) : FieldPlace { override fun toString() = printed(name) }
    data class Room(val name: String) : FieldPlace { override fun toString() = printed(name) }
    data object Thread : FieldPlace
}

/** A message of one's own is changed in the field. */
sealed interface Editing {
    data object Open : Editing
    /** The change is on its way, and its text stays where it is until it has arrived. */
    data object Saving : Editing
    /** It did not arrive. The text is still there, to send it again. */
    data class Failed(val code: String) : Editing { override fun toString() = printed(code) }
}

sealed interface FieldState {
    /**
     * [left]: how many characters may still come, near the limit only; less than 0 are too many. [slowFor]: how long until the next message
     * may go; until then a person can write on, and only the sending waits. A change of an old message is no new one and waits for nothing. [fetchesPreview]: the page of a link is on its way.
     * [text]: what the field begins with. From then on the field knows its own words, and the app never writes over them: it follows [Written]. [writing]: which
     * text it is. With another number another text begins, such as a message that is changed, or the draft after that.
     * [returned]: words that the app gives back. The field puts them before its own, once, and says so.
     * [filesAreFull]: more were picked than a message takes, and those did not come along. [mostFiles]: how many it takes, from the engine.
     */
    data class Open(
        val text: String,
        val place: FieldPlace,
        val reply: ReplyLine? = null,
        val editing: Editing? = null,
        val files: List<FileCard> = emptyList(),
        val suggestions: List<Suggestion> = emptyList(),
        val left: Int? = null,
        val slowFor: String? = null,
        val fetchesPreview: Boolean = false,
        val writing: Int = 0,
        val returned: List<Returned> = emptyList(),
        val filesAreFull: Boolean = false,
        val mostFiles: Int? = null,
    ) : FieldState {
        /** Slow mode holds back what would be sent now. */
        val waits: Boolean get() = slowFor != null && editing == null
        /** Whether there is something to send, and nothing in its way. */
        val canSend: Boolean get() = !waits && editing != Editing.Saving && (text.isNotBlank() || files.isNotEmpty()) && (left ?: 0) >= 0 && files.all { it !is FileCard.Upload || it.step is UploadStep.Ready }
        override fun toString() = printed(text)
    }
    data class Closed(val reason: FieldClosed) : FieldState
}
sealed interface FieldClosed {
    /** Only some may post there. */
    data class ReadOnly(val channel: String) : FieldClosed { override fun toString() = printed(channel) }
    data class MayNotWrite(val channel: String) : FieldClosed { override fun toString() = printed(channel) }
    data class TimedOut(val until: String) : FieldClosed { override fun toString() = printed(until) }
    data class Paused(val stop: TrustStop) : FieldClosed
    data object WaitsForUpdate : FieldClosed
    /** Of the last server that both were in, or their account is gone. */
    data class HasLeft(val name: String) : FieldClosed { override fun toString() = printed(name) }
    /** This phone is out of the conversation, and comes back by itself. */
    data object WaitsToBeLetIn : FieldClosed
}

/** A draft that was read late, or a message that could not be sent. [number]: higher than of all before it in this conversation. */
data class Returned(val number: Int, val text: String) { override fun toString() = printed(number, text) }

/** What a typed @, # or : may mean. [typed]: what stands in the field once it is picked, from the sign to the space behind it. */
sealed interface Suggestion {
    val typed: String
    data class Someone(val person: Person) : Suggestion { override val typed get() = "@${person.handle} " }
    data object Everyone : Suggestion { override val typed get() = "@everyone " }
    /** [about]: where it stands among the others, if there are two of the name. */
    data class Channel(val id: RemoteId, val name: String, val about: String? = null) : Suggestion { override val typed get() = "#$name "; override fun toString() = printed(name, about, id = id) }
    /** Two of a server can have the same name; then the app says what to type for each. */
    data class OfEmoji(val emoji: Emoji, override val typed: String = if (emoji is Emoji.Sign) "${emoji.text} " else ":${emoji.name}: ") : Suggestion { override fun toString() = printed(emoji, typed) }
}

/**
 * All that stands in the field. [cursor]: how many characters stand before it, each counted once however many units the phone needs for it; null while a
 * piece of the text is marked. It says which name or emoji is being written. [writing]: of which text, see [FieldState.Open]. [returned]: the highest number
 * among the words given back that are in it.
 */
data class Written(val text: String, val cursor: Int?, val writing: Int = 0, val returned: Int = 0) { override fun toString() = printed(text) }

sealed interface FieldAction {
    /** Something was typed, or only the cursor went elsewhere. */
    data class Edit(val written: Written) : FieldAction
    /**
     * [written] is to be sent, or to be the changed message. The field of a new message is empty from that moment, and what is typed next is the next message.
     * What cannot be sent after all is given back.
     */
    data class Send(val written: Written) : FieldAction
    data object Attach : FieldAction
    /** Of the reply or of the edit. [writing]: which text the field had. */
    data class Cancel(val writing: Int) : FieldAction
    /** The field has put it in already, [at] so many characters from the beginning. */
    data class Pick(val suggestion: Suggestion, val at: Int, val written: Written) : FieldAction
    data class RemoveFile(val file: String) : FieldAction
    data class RetryFile(val file: String) : FieldAction
    data object RemovePreview : FieldAction
}

/** The picker shows [groups] of the [tab]; with a [query], what fits it. Without a [server] there is no tab for its own. */
data class EmojiPickerState(val query: String, val tab: EmojiTab, val server: String?, val groups: List<EmojiGroup>) { override fun toString() = printed(query, tab, server, groups) }
enum class EmojiTab { Recent, Server, All }
/** [title] is null where the tab says it already. */
data class EmojiGroup(val title: EmojiTab?, val emoji: List<Emoji>)
sealed interface EmojiPickerAction {
    data class Search(val query: String) : EmojiPickerAction { override fun toString() = printed(query) }
    data class ShowTab(val tab: EmojiTab) : EmojiPickerAction
    data class Pick(val emoji: Emoji) : EmojiPickerAction
}
