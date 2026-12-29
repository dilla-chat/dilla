package chat.dilla.gallery

import chat.dilla.model.Link
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span

/** What people have written, for the messages of all families. */
internal object Written {
    fun link(address: String) = checkNotNull(Link.of(address))
    fun text(vararg spans: Span) = MessageBody.Text(spans.toList())
    fun text(words: String) = text(Span.Plain(words))
    val theirs = listOf(MessageActionKind.React, MessageActionKind.Reply, MessageActionKind.ReplyInThread, MessageActionKind.CopyText, MessageActionKind.MarkUnread, MessageActionKind.Report, MessageActionKind.Block)
    val yours = listOf(MessageActionKind.React, MessageActionKind.Reply, MessageActionKind.ReplyInThread, MessageActionKind.CopyText, MessageActionKind.MarkUnread, MessageActionKind.Edit, MessageActionKind.Delete)
    val unsent = listOf(MessageActionKind.CopyText, MessageActionKind.Retry, MessageActionKind.Discard)

    fun message(id: String, author: Person, time: String, body: MessageBody, startsGroup: Boolean = true, marks: Set<MessageMark> = emptySet(), replyTo: ReplyLine? = null, actions: List<MessageActionKind> = if (author.id == idOf(Cast.ada.id)) yours else theirs) =
        MessageRow(id, author, own = author.id == idOf(Cast.ada.id), time, startsGroup, body, replyTo, marks = marks, actions = actions)
}
