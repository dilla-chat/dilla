package chat.dilla.gallery

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import chat.dilla.components.LocalCopied
import chat.dilla.components.MessageField
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Newest
import chat.dilla.conversation.News
import chat.dilla.conversation.NewsPlace
import chat.dilla.conversation.Older
import chat.dilla.conversation.Outdated
import chat.dilla.conversation.Pin
import chat.dilla.conversation.PinRemoved
import chat.dilla.conversation.Pinned
import chat.dilla.conversation.Place
import chat.dilla.conversation.SaveResult
import chat.dilla.conversation.StartAt
import chat.dilla.conversation.ThreadRow
import chat.dilla.conversation.ThreadStart
import chat.dilla.conversation.ThreadsScreen
import chat.dilla.conversation.ThreadsState
import chat.dilla.conversation.Typing
import chat.dilla.conversation.TypingLine
import chat.dilla.conversation.WhyGap
import chat.dilla.design.Colors
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.gallery.Fixture
import chat.dilla.gallery.Written.link
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.gallery.Written.theirs
import chat.dilla.gallery.Written.unsent
import chat.dilla.gallery.Written.yours
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.Change
import chat.dilla.model.ChangeOffer
import chat.dilla.model.ChangeStep
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Editing
import chat.dilla.model.Emoji
import chat.dilla.model.EmojiGroup
import chat.dilla.model.EmojiPickerAction
import chat.dilla.model.EmojiPickerState
import chat.dilla.model.EmojiTab
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.LinkPreview
import chat.dilla.model.Loadable
import chat.dilla.model.Media
import chat.dilla.model.MediaKind
import chat.dilla.model.MediaStep
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.OpenedParts
import chat.dilla.model.Person
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.Presence
import chat.dilla.model.Reaction
import chat.dilla.model.Reactor
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.conversation.WhyFailed
import chat.dilla.model.textOf
import chat.dilla.model.Block
import chat.dilla.model.Suggestion
import chat.dilla.model.ThreadChip
import chat.dilla.model.TrustStop
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import chat.dilla.model.excerpt
import chat.dilla.model.holds

private val ada = Cast.ada.person()
private val mira = Cast.mira.person()
private val bjorn = Cast.bjorn.person(Presence.Idle)
private val lin = Cast.lin.person()
private val sam = Cast.sam.person()

private val today = ConversationRow.Day("today", "Today")
private fun rows(vararg messages: MessageRow) = messages.map { ConversationRow.Message(it) }
private val general = Place.Channel(Cast.Channels.general, Cast.midgard.name, members = 5)

private val raid = message("raid", bjorn, "19:52", text(Cast.Messages.raidTonight))
private val shields = message("shields", ada, "19:54", text(Cast.Messages.shields))
private val theMap = message("map", mira, "20:11", text(Span.Mention(idOf(Cast.ada.id), Cast.ada.name, you = true), Span.Plain(" the map from saturday is in "), Span.ChannelLink(idOf("loot"), Cast.Channels.loot), Span.Plain(", the one with the coffee stain")))
private val packed = message("packed", mira, "20:11", text(Cast.Messages.packingList), startsGroup = false).copy(thread = ThreadChip(2, "20:14"))
private val bridge = message("bridge", ada, "20:15", text(Cast.Messages.atTheBridge), marks = setOf(MessageMark.Sending), actions = unsent)
private val key = message("key", lin, "21:40", text(Cast.Messages.whoHasTheKey))
private val chest = message("chest", bjorn, "21:41", text(Cast.Messages.inTheChest))
private val lunchbox = message("lunchbox", mira, "21:44", text(Cast.Messages.lunchbox))
private val noKey = message("nokey", lin, "21:45", text(Cast.Messages.noKey))
private val reactions = listOf(Reaction(Emoji.Sign("👍", Cast.Reactions.thumbsUp), 3, yours = true), Reaction(Emoji.Sign("🎉", Cast.Reactions.party), 1, yours = false))

/** The conversation of the board `Channel`. */
internal val channel = ConversationState(
    idOf("room-1"),
    general.copy(members = 4),
    Content.Rows(listOf(today) + rows(raid.copy(reactions = reactions), shields) + ConversationRow.New + rows(theMap, packed, bridge)),
    FieldState.Open("", FieldPlace.Channel(Cast.Channels.general)), typing = Typing.One(Cast.bjorn.name),
)

private val horn = FileCard.File("horn", Cast.Files.horn, "0:42 · 310 KB", FileState.Ready, Media(MediaKind.Sound, MediaStep.Stopped))
private val picturesOfLin = (0..3).map { FileCard.Picture("saturday$it", PictureRef("saturday$it"), PictureState.Ready) }
/** The second of the [pictures], large. */
private fun viewer(pictures: List<FileCard>, save: SaveResult? = null) = states.with(today, *rows(message("pictures", lin, "20:21", text(Cast.Messages.fourPictures)).copy(files = pictures)).toTypedArray())
    .copy(sheet = ConversationSheet.Viewer("pictures", pictures[1].id, "today 20:21", save))
private val states = channel.copy(place = general, typing = null)
private fun ConversationState.with(vararg rows: ConversationRow, older: Older = Older.None, startAt: StartAt = StartAt.Newest) = copy(content = Content.Rows(rows.toList(), older, startAt))
private val loot = states.copy(id = idOf("room-2"), place = general.copy(name = Cast.Channels.loot), field = FieldState.Open("", FieldPlace.Channel(Cast.Channels.loot)))
    .with(today, *rows(message("which", lin, "20:01", text(Cast.Messages.whichChest)), message("behind", bjorn, "20:09", text(Cast.Messages.behindTheTroll))).toTypedArray())
private val calls = channel.copy(callBar = CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), time = null, CallBarState.Connected))

private val shortMap = theMap.copy(body = text(Span.Mention(idOf(Cast.ada.id), Cast.ada.name, you = true), Span.Plain(" the map from saturday is in "), Span.ChannelLink(idOf("loot"), Cast.Channels.loot)))
private val list = message("list", mira, "20:11", text(Cast.Messages.packingList))
private val justCame = states.with(today, *rows(raid, shields).toTypedArray(), ConversationRow.New, ConversationRow.Message(shortMap))
private val withNew = states.with(today, *rows(raid, shields).toTypedArray(), ConversationRow.New, ConversationRow.Message(list))
private val inContrast = states.with(today, *rows(raid, shields, shortMap.copy(thread = ThreadChip(2, "20:14"))).toTypedArray())

private fun dm(with: Person, about: String) = channel.copy(id = with.id, place = Place.Dm(with, about), field = FieldState.Open("", FieldPlace.Person(with.name)), typing = null)
private val retry = message("retry", mira, "19:58", text(Cast.Messages.sealedCommand))
private val standup = message("standup", ada, "20:07", text(Cast.Messages.afterStandup))
private val outbox = message("outbox", mira, "20:12", text(Cast.Messages.outbox))
private val sendMap = message("send", mira, "20:12", text(Cast.Messages.sendTheMap), startsGroup = false)
/** The conversation of the board `DM`. */
private val miraDm = dm(mira, "@${mira.handle} · online").with(today, *rows(retry, standup).toTypedArray(), ConversationRow.New, *rows(outbox, sendMap).toTypedArray())

/** The talk with Sam of the boards R5-A and R5-B: your own messages beside theirs, in groups. */
private val withSam = Cast.Messages.run {
    listOf(
        message("still-on", sam, "19:58", text(stillOn)), message("cart", sam, "19:58", text(bringTheCart), startsGroup = false),
        message("north-gate", ada, "20:02", text(northGate)), message("and-the-map", sam, "20:03", text(andTheMap)),
        message("in-my-bag", ada, "20:05", text(inMyBag)), message("coffee", ada, "20:05", text(coffeeStain), startsGroup = false),
    )
}
private val nine = message("nine", sam, "20:06", text(Cast.Messages.makeItNine), replyTo = ReplyLine.To(ada.name, excerptOf(Cast.Messages.northGate), mine = true))
private val samDm = dm(sam, "@${sam.handle} · online")
private val ownMessages = samDm.with(today, *rows(*withSam.toTypedArray(), nine).toTypedArray())
private val topWithSam = samDm.with(
    ConversationRow.Day("monday", Cast.days[1]), *rows(message("key", sam, "21:40", text(Cast.Messages.whoHasTheKey)), message("chest", ada, "21:41", text(Cast.Messages.inTheChest))).toTypedArray(),
    today, *rows(*withSam.toTypedArray()).toTypedArray(),
)

/** Who wrote what, of the boards R5-1-conversation: a shared message of Monday, a group of two, your own, and a reply that quotes. */
private val whoWroteWhat = shields.let { yours -> Cast.Messages.run {
    val question = message("raid", bjorn, "19:52", text(raidQuestion))
    states.with(
        // "Shared by" under the run, as the app sets it from the engine's sharedBelow.
        ConversationRow.Day("monday", Cast.days[1]), *rows(chest.copy(marks = setOf(MessageMark.SharedBy(mira.name)))).toTypedArray(), ConversationRow.SharedBy("shared", mira.name),
        today, *rows(
            question, message("troll", bjorn, "19:52", text(lastTimeTroll), startsGroup = false), yours,
            message("packing", mira, "20:11", text(packingList), replyTo = ReplyLine.To(bjorn.name, excerptOf(raidQuestion))), message("stain", mira, "20:11", text(mapWithTheStain), startsGroup = false),
        ).toTypedArray(),
    )
} }
/** R5-1-direct-conversation: the rail tells the two people apart. */
private val directWithMira = Cast.Messages.run {
    dm(mira, "@${mira.handle} · online").with(today, *rows(
        retry, message("second-try", mira, "19:58", text(failsOnTheSecondTry), startsGroup = false), standup,
        message("thank-you", mira, "20:12", text(thankYouSendTheMap), replyTo = ReplyLine.To(ada.name, excerptOf(afterStandup), mine = true)),
        message("here", ada, "20:14", text(hereItIs)), message("route", ada, "20:14", text(routeForThursday), startsGroup = false),
    ).toTypedArray())
}
/** R5-1-channel-all-parts: the conversation of the first design, redrawn; your last message waits for the connection. */
private val allParts = channel.copy(place = general, content = Content.Rows(listOf(today) + rows(raid.copy(reactions = reactions), shields) + ConversationRow.New
    + rows(theMap, packed, bridge.copy(marks = setOf(MessageMark.Waiting)))))
/** R5-1-group-measured: the message group with its nine measures. */
private val measured = shields.let { yours -> Cast.Messages.run {
    states.with(today, *rows(
        message("raid", bjorn, "19:52", text(raidQuestion)), message("troll", bjorn, "19:52", text(trollTookEverything), startsGroup = false), yours,
        message("packing", mira, "20:11", text(shortList), replyTo = ReplyLine.To(bjorn.name, excerptOf(raidQuestion))),
    ).toTypedArray(), ConversationRow.Message(message("mat", lin, "Mon 21:41", text(keyUnderTheMat), marks = setOf(MessageMark.SharedBy(mira.name)))), ConversationRow.SharedBy("shared", mira.name))
} }
/** R5-2-reply-quotes: a long quote on one line, a deleted original, a long name, and the strip of what is answered over the field. */
private val replyQuotes = Cast.Messages.run {
    states.with(today, *rows(
        message("packing", mira, "20:11", text(packingList), replyTo = ReplyLine.To(bjorn.name, excerptOf(raidTonight))),
        message("agreed", lin, "20:12", text(agreed), replyTo = ReplyLine.Deleted),
        message("fine", sam, "20:14", text(eightIsFine), replyTo = ReplyLine.To(Cast.kariNordmann.name, excerptOf(comingOnSaturday))),
    ).toTypedArray()).copy(field = FieldState.Open(shields, FieldPlace.Channel(Cast.Channels.general)).copy(reply = ReplyLine.To(bjorn.name, excerptOf(raidQuestion))))
}

/** The messages of the board R5-C-markdown: inline code, a bare link the engine shortened, a code block, a worded link with its host. */
internal val markdown = Cast.Markdown.run {
    // The board draws the short address only: what it opens goes on.
    val change = Span.Link(link("https://${change.removeSuffix("…")}pull/42"), change)
    // The board's code, as it is indented there.
    val code = listOf(0 to 0, 1 to 1, 2 to 2, 3 to 3, 4 to 2, 4 to 1, 5 to 1, 4 to 0).joinToString("\n") { (line, depth) -> "    ".repeat(depth) + Cast.retryCode[line] }
    listOf(
        message("retry-lives", bjorn, "19:52", textOf(listOf(
            Block.Paragraph(listOf(Span.Plain("$retryLivesIn "), Span.Code(file), Span.Plain("$changeIsHere "), change)),
            Block.Paragraph(listOf(Span.Plain("$andTheDocs "), Span.Link(link("https://$docs"), docs))),
        ))),
        message("gives-up", mira, "20:11", textOf(listOf(Block.Paragraph(listOf(Span.Plain(givesUp))), Block.Code(code, language)))),
        message("got-it", ada, "20:15", textOf(listOf(Block.Paragraph(listOf(
            Span.Plain("$gotIt "), Span.Code(maxTries), Span.Plain(" $isTwoThere "), Span.Link(link("https://git.midgard.example/raids/bridge-troll/wiki/notes"), patchNotes), Span.Muted(" $patchHost"),
        ))))),
    )
}

private fun preview(address: String, title: String, text: String, picture: PictureRef?) = LinkPreview(link(address), title, text, picture)
private fun linkTo(address: String) = text(Span.Link(link(address)))

private fun ConversationState.changed(id: String, change: MessageRow.() -> MessageRow): ConversationState =
    (content as? Content.Rows)?.let { content -> copy(content = content.copy(rows = content.rows.map { if (it is ConversationRow.Message && it.message.id == id) it.copy(message = it.message.change()) else it })) } ?: this
private fun ConversationState.message(id: String) = (content as? Content.Rows)?.rows?.firstNotNullOfOrNull { row -> (row as? ConversationRow.Message)?.message?.takeIf { it.id == id } }
/** What an app shows after something was done with a message. */
private fun acted(state: ConversationState, id: String, action: MessageAction): ConversationState = when (action) {
    MessageAction.OpenActions -> state.copy(sheet = ConversationSheet.Actions(id, recent))
    MessageAction.MoreEmoji -> state.copy(sheet = ConversationSheet.PickEmoji(id, emojiOfTheServer))
    is MessageAction.WhoReacted -> state.copy(sheet = ConversationSheet.WhoReacted(id, action.emoji))
    is MessageAction.Do -> when (action.kind) {
        MessageActionKind.Delete -> state.copy(sheet = ConversationSheet.AskDelete(id))
        MessageActionKind.Reply -> state.copy(sheet = null).field { copy(reply = state.message(id)?.let { message -> message.body.excerpt(message.opened, message.holds)?.let { ReplyLine.To(message.author.name, it) } }) }
        MessageActionKind.Edit -> state.copy(sheet = null).field { copy(text = (state.message(id)?.body?.excerpt() as? Excerpt.Text)?.text.orEmpty(), reply = null, editing = Editing.Open, writing = writing + 1) }
        else -> state.copy(sheet = null)
    }
    is MessageAction.RetryChange -> state.changed(id) { copy(changes = changes.map { if (it.id == action.id) it.copy(step = ChangeStep.Saving) else it }) }
    is MessageAction.DiscardChange -> state.changed(id) { copy(changes = changes.filterNot { it.id == action.id }) }
    else -> state.copy(sheet = null).changed(id) { copy(opened = OpenedParts(mapOf(id to opened)).after(id, action)[id]) }
}

/** Whether a message is being changed, and its text is not what stands there already. */
private val ConversationState.losesAChange: Boolean
    get() = (field as? FieldState.Open)?.let { open -> (open.editing == Editing.Open || open.editing is Editing.Failed) && (content as? Content.Rows)?.rows.orEmpty().none { ((it as? ConversationRow.Message)?.message?.body?.excerpt() as? Excerpt.Text)?.text == open.text } } == true

private fun afterOn(state: ConversationState, action: ConversationAction): ConversationState = when (action) {
    is ConversationAction.NewsGone, is ConversationAction.OpenNews -> state.copy(news = null)
    // Another number each time, so that the page goes there also if it has been there.
    is ConversationAction.ToMessage -> state.copy(sheet = null, content = (state.content as Content.Rows).run { copy(startAt = StartAt.Message(action.id, ((startAt as? StartAt.Message)?.number ?: 0) + 1)) })
    ConversationAction.CloseSheet, is ConversationAction.SendSmaller -> state.copy(sheet = null)
    is ConversationAction.Delete -> state.copy(sheet = null).changed(action.id) { copy(body = MessageBody.Deleted(), reactions = emptyList(), files = emptyList(), thread = null, actions = emptyList()) }
    ConversationAction.CloseAway -> state.copy(wasAway = false)
    is ConversationAction.ThrowChangeAway -> state.copy(sheet = null).field { fieldAfter(this, FieldAction.Cancel(action.writing)) }
    is ConversationAction.OfEmoji -> state.copy(sheet = (state.sheet as? ConversationSheet.PickEmoji)?.let { sheet ->
        when (val picked = action.action) { is EmojiPickerAction.Search -> sheet.copy(state = sheet.state.copy(query = picked.query)); is EmojiPickerAction.ShowTab -> sheet.copy(state = sheet.state.copy(tab = picked.tab)); is EmojiPickerAction.Pick -> null }
    })
    ConversationAction.Back -> if (state.losesAChange) state.copy(sheet = ConversationSheet.AskThrowAway((state.field as FieldState.Open).writing)) else state
    is ConversationAction.Field -> if (action.action == FieldAction.Attach) state.copy(sheet = ConversationSheet.Attach()) else if (action.action is FieldAction.Cancel && state.losesAChange) state.copy(sheet = ConversationSheet.AskThrowAway((action.action as FieldAction.Cancel).writing)) else (state.field as? FieldState.Open)?.let { state.copy(field = fieldAfter(it, action.action)) } ?: state
    is ConversationAction.Act -> acted(state, action.id, action.action)
    else -> state
}
private fun conversation(id: String, state: ConversationState, sideways: Boolean = false, after: Int = 0) = fixture(id, state, sideways, after, next = ::afterOn) { shown, send -> ConversationScreen(shown) { _, action -> send(action) } }

/** So many messages of every kind that comes often, for scripts/measure.sh. It is in no family, as no board has it. */
internal fun longConversation(count: Int): Fixture {
    val people = listOf(bjorn, ada, mira, lin, sam)
    val texts = listOf(Cast.Messages.packingList, Cast.Messages.agreed, Cast.Messages.whichChest, Cast.Messages.comingTonight, Cast.Messages.behindTheTroll)
    val rows = (0 until count).flatMap { at ->
        // Three in a row are by the same person, as people write.
        val message = message("m$at", people[at / 3 % people.size], "20:11", text(texts[at % texts.size]), startsGroup = at % 3 == 0)
        listOfNotNull(
            if (at % 50 == 0) today.copy(id = "day$at") else null,
            ConversationRow.Message(when {
                at % 11 == 0 -> message.copy(reactions = raid.reactions)
                at % 13 == 0 -> message.copy(body = theMap.body)
                at % 17 == 0 -> message.copy(thread = ThreadChip(2, "20:14"))
                at % 19 == 0 -> message.copy(preview = preview(Cast.Hosts.maps, Cast.Links.mapTitle, Cast.Links.mapText, PictureRef(Cast.Files.map)))
                else -> message
            }),
        )
    }
    return conversation("rows=$count", states.copy(content = Content.Rows(rows, Older.None, StartAt.Newest)))
}

private val emojiOfTheServer get() = EmojiPickerState("", EmojiTab.Server, Cast.midgard.name, listOf(EmojiGroup(EmojiTab.Server, ownEmoji), EmojiGroup(EmojiTab.All, Cast.pickerEmoji.map { Emoji.Sign(it, it) })))

private fun ConversationState.field(change: FieldState.Open.() -> FieldState.Open) = copy(field = (field as FieldState.Open).change())
private val toMira = ReplyLine.To(mira.name, excerptOf(Cast.Messages.sendTheMap))
private val readyPhoto = FileCard.Upload("map", Cast.Files.map, PictureRef(Cast.Files.map), UploadStep.Ready(PHOTO), isCleaned = true, kind = UploadKind.Picture)
private const val PHOTO = "3.1 MB"
/** Someone waits for the map: where the boards of the files begin. */
private val asked = dm(mira, "@${mira.handle} · online").with(today, ConversationRow.Message(sendMap.copy(startsGroup = true)))

/** Everything at once that takes room from the messages: an answer, a name that is being typed, and three files. */
internal val writingAtTheWorst = states.with(today, ConversationRow.Message(list)).field {
    copy(
        text = Cast.Drafts.mention, reply = ReplyLine.To(bjorn.name, excerptOf(Cast.Messages.raidTonight)),
        suggestions = listOf(Suggestion.Someone(mira), Suggestion.Everyone, Suggestion.Someone(Cast.kari.person())),
        files = listOf(
            FileCard.Upload("map", Cast.Files.map, PictureRef(Cast.Files.map), UploadStep.Uploading(0.6f), isCleaned = true, kind = UploadKind.Picture), FileCard.Upload("sunset", Cast.Files.sunset, PictureRef("sunset"), UploadStep.Failed(Cast.Technical.otherError), isCleaned = true, kind = UploadKind.Picture),
            FileCard.Upload("old", Cast.Files.oldMap, PictureRef("old"), UploadStep.Ready("2 MB"), isCleaned = true, kind = UploadKind.Picture),
        ),
    )
}

/** A page on its side with a keyboard that takes half of the smallest phone. The gallery opens none, so its place is only kept free. */
private fun lowConversation(id: String, state: ConversationState) = fixture(id, state, sideways = true, next = ::afterOn) { shown, send ->
    Column {
        Box(Modifier.height(Sizes.lowWindow * LEFT_BY_KEYBOARD).consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom))) { ConversationScreen(shown) { _, action -> send(action) } }
        Box(Modifier.fillMaxSize().background(Colors.surface))
    }
}
private const val LEFT_BY_KEYBOARD = 0.385f
/** With a keyboard that is connected and folded out, as the phone tells it. */
private fun withKeyboard(id: String, state: ConversationState) = fixture(id, state, next = ::afterOn) { shown, send ->
    val phone = LocalConfiguration.current
    CompositionLocalProvider(LocalConfiguration provides remember(phone) { Configuration(phone).apply { keyboard = Configuration.KEYBOARD_QWERTY; hardKeyboardHidden = Configuration.HARDKEYBOARDHIDDEN_NO } }) { ConversationScreen(shown) { _, action -> send(action) } }
}
private val hereItIs = message("here", ada, "20:14", text(Cast.Messages.hereItIs), marks = setOf(MessageMark.Waiting), actions = unsent)
private val leftDm = dm(mira.copy(presence = Presence.Offline), "@${mira.handle}")
/** Someone looks at what was written the day before, and much came since. */
private val longAgo = states.with(ConversationRow.Day("monday", Cast.days[1]), *rows(key, chest, lunchbox, noKey).toTypedArray(), today, *rows(raid, shields, theMap, packed, message("bring", ada, "20:20", text(Cast.Messages.bringTheRope)), message("tonight", sam, "20:24", text(Cast.Messages.comingTonight)), message("yes", lin, "20:25", text(Cast.Messages.agreed)), message("there", bjorn, "20:26", text(Cast.Messages.seeYouThere))).toTypedArray(), startAt = StartAt.Message("nokey"))

private val raided = states.with(today, *rows(raid, shields).toTypedArray())
private fun withPin(actions: List<MessageActionKind>) = actions.flatMap { if (it == MessageActionKind.MarkUnread) listOf(it, MessageActionKind.Pin) else listOf(it) }
/** With the sheet of the message, and all that it offers there. */
private fun ConversationState.held(id: String, actions: List<MessageActionKind>) = changed(id) { copy(actions = actions) }.copy(sheet = ConversationSheet.Actions(id, recent))
/** Twenty that differ, eight of them with room under the message. */
private val twenty: List<Reaction> = run {
    val first = listOf("👍" to 3, "🎉" to 1, "😂" to 2, "🔥" to 4, "👀" to 1, "🛡" to 2, "🧌" to 6, "🗝" to 1)
    val called = recent.associate { (it as Emoji.Sign).text to it.name }
    val people = listOf(Reactor(ada, isYou = true), Reactor(mira, isYou = false), Reactor(bjorn, isYou = false))
    (first + (Cast.pickerEmoji - first.map { it.first }.toSet()).take(12).map { it to 1 }).map { (sign, count) -> Reaction(Emoji.Sign(sign, called[sign] ?: sign), count, yours = sign == "👍", people = if (sign == "👍") people else people.drop(1).take(count)) }
}

private fun withChanges(raid: MessageRow, shields: MessageRow) = states.with(today, *rows(raid, shields, list).toTypedArray())
private val ofParty = Change("party", MessageActionKind.React, ChangeStep.Saving, Emoji.Sign("🎉", Cast.Reactions.party))
private val edit = Change("edit", MessageActionKind.Edit, ChangeStep.Failed, text = Cast.Drafts.shieldsAndRope)
/** Seven of one kind, three of them known by name. */
private val manyTrolls = listOf(
    Reaction(Emoji.Sign("🧌", "🧌"), 7, yours = false, listOf(mira, lin, Cast.kari.person()).map { Reactor(it, isYou = false) }), Reaction(Emoji.Sign("🔥", "🔥"), 4, yours = false),
    reactions[0], Reaction(Emoji.Sign("😂", Cast.Reactions.laughing), 2, yours = false),
)

/** What was answered to the map, as a page of its own. Whoever writes there can not answer into another thread. */
private val stain = message("stain", bjorn, "20:13", text(Cast.Messages.foundTheStain))
private fun thread(vararg rows: ConversationRow, startAt: StartAt = StartAt.Newest) = states.copy(id = idOf("thread-1"), place = Place.Thread(Cast.Channels.general, Cast.midgard.name), field = FieldState.Open("", FieldPlace.Thread))
    .with(*rows.mapIndexed { at, row -> if (row is ConversationRow.Message) row.copy(message = row.message.run { copy(actions = actions - MessageActionKind.ReplyInThread - if (at == 0) setOf(MessageActionKind.MarkUnread) else emptySet()) }) else row }.toTypedArray(), startAt = startAt)
private val turnLeft = message("left", lin, "20:14", text(Cast.Messages.turnLeft))
private fun pins(pins: Loadable<List<Pinned>>) = raided.copy(sheet = ConversationSheet.Pins(pins))
private fun threads(id: String, threads: Loadable<List<ThreadRow>>) = fixture(id, ThreadsState(idOf("room-1"), Cast.Channels.general, Cast.midgard.name, threads)) { state, send -> ThreadsScreen(state, send) }

private val shortList = ConversationRow.Message(list.copy(startsGroup = true))
private val torches = message("torches", sam, "20:31", text(Cast.Messages.bringTheTorches))
private val inThread = rows(stain, turnLeft).toTypedArray()
private fun started(by: Person, time: String, words: String) = ThreadStart.Said(by, time, excerptOf(words))
private val someThreads = listOf(
    ThreadRow("list", started(mira, "20:11", Cast.Messages.packingList), Newest(Newest.By.Named(sam.name), excerptOf(Cast.Messages.complete)), 4, "20:32", unread = 2),
    ThreadRow("raid", started(bjorn, "19:52", Cast.Messages.raidTonight), Newest(Newest.By.You, excerptOf(Cast.Messages.shields)), 3, "19:58", unread = 0),
    ThreadRow("snacks", started(lin, "Mon 18:02", Cast.Messages.whoBringsSnacks), Newest(Newest.By.Named(sam.name), excerptOf(Cast.Messages.asAlways)), 12, Cast.times[0], unread = 0),
    ThreadRow("missing", ThreadStart.Missing, Newest(Newest.By.Named(Cast.kari.name), excerptOf(Cast.Messages.seeThePatchNotes)), 2, Cast.times[2], unread = 0),
    ThreadRow("removed", ThreadStart.Removed(), Newest(Newest.By.Named(lin.name), excerptOf(Cast.Messages.secondKey)), 6, Cast.times.last(), unread = 0),
)
/** What is [before] becomes [then] while one looks at it. */
private fun removed(id: String, before: ConversationState, then: ConversationState) = Fixture(id, after = Motion.toast.ms) {
    var isGone by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) { withFrameNanos {}; isGone = true }
    ConversationScreen(if (isGone) then else before) { _, _ -> }
}
private val pinnedRota = Pin("rota", lin, "today 19:41", excerptOf(Cast.Messages.rotaIsUp))
private val pinnedRules = Pin("rules", mira, "Mon 18:02", excerptOf(Cast.Messages.rules))
private val pinnedMap = Pin("map", bjorn, "today 19:41", excerptOf(Cast.Messages.packingList))
private val overtaken = states.with(today, *rows(
    raid, shields.copy(body = text(Cast.Messages.shieldsAndMap), marks = setOf(MessageMark.Edited), changes = listOf(edit.copy(offers = ChangeOffer.Overtaken))), list,
).toTypedArray())
private val kariNordmann = Cast.kariNordmann.person()
private val otherKariNordmann = Cast.otherKariNordmann.person()

/** Every state of the field, one below the other as on the board. */
@Composable
private fun Fields() = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing).verticalScroll(rememberScrollState()), Arrangement.spacedBy(Sizes.chipGap)) {
    val person = FieldPlace.Person(mira.name)
    TypedField("replying", FieldState.Open(Cast.Drafts.short, person, reply = toMira))
    TypedField("editing", FieldState.Open(Cast.Drafts.shieldsAndRope, person, editing = Editing.Open))
    TypedField("saving", FieldState.Open(Cast.Drafts.shieldsAndRope, person, editing = Editing.Saving))
    TypedField("not saved", FieldState.Open(Cast.Drafts.shieldsAndRope, person, editing = Editing.Failed(Cast.Technical.otherError)))
    TypedField("near", FieldState.Open(Cast.Drafts.nearTheLimit, person, left = 120))
    TypedField("over", FieldState.Open(Cast.Drafts.overTheLimit, person, left = -86))
    TypedField("slow", FieldState.Open("", person, slowFor = "0:42"))
    for (reason in listOf(FieldClosed.ReadOnly(Cast.Channels.announcements), FieldClosed.MayNotWrite(Cast.Channels.general), FieldClosed.TimedOut("21:30"), FieldClosed.Paused(TrustStop.PersonChanged(mira.name)))) MessageField(FieldState.Closed(reason), {})
    TypingLine(Typing.One(mira.name))
    TypedField("one", FieldState.Open("", person))
    TypingLine(Typing.Many)
    TypedField("many", FieldState.Open("", FieldPlace.Channel(Cast.Channels.general)))
}

/** Path 3: from a notification to the message, a reply, and back to Home. The notification is the system's own. */
@Composable
private fun ReplyWalk() {
    var isRead by rememberSaveable { mutableStateOf(false) }
    if (isRead) ConnectedHome() else Shown("reply", states.with(today, *rows(raid, shields, shortMap).toTypedArray(), startAt = StartAt.Message("map")), ::replyAfter) { state, send ->
        ConversationScreen(state) { _, action -> if (action == ConversationAction.Back && !state.losesAChange) isRead = true else send(action) }
    }
}
private fun replyAfter(state: ConversationState, action: ConversationAction): ConversationState {
    val field = state.field as FieldState.Open
    if (action !is ConversationAction.Field || action.action !is FieldAction.Send || field.editing != null || !field.canSend) return afterOn(state, action)
    val rows = (state.content as Content.Rows).rows
    val answer = message("answer${rows.size}", ada, "20:14", text(field.text), replyTo = field.reply, marks = setOf(MessageMark.Sending), actions = unsent)
    return afterOn(state, action).copy(content = Content.Rows(rows + ConversationRow.Message(answer), startAt = StartAt.Newest))
}

/** Path 4: a photo for Mira. The picker is the phone's own, so one button stands for it. */
@Composable
private fun PhotoWalk() = Shown("photo", miraDm, ::photoAfter) { state, send -> ConversationScreen(state) { _, action -> send(action) } }
private fun photoAfter(state: ConversationState, action: ConversationAction): ConversationState = when {
    action is ConversationAction.Attach -> state.copy(sheet = null).field { copy(files = listOf(readyPhoto)) }
    action is ConversationAction.Field && action.action is FieldAction.Send && (state.field as FieldState.Open).canSend -> afterOn(state, action).let { sent ->
        val field = state.field as FieldState.Open
        val files = if (field.files.isEmpty()) emptyList() else listOf(FileCard.Picture("map", PictureRef(Cast.Files.map), PictureState.Ready))
        val photo = message("photo${(sent.content as Content.Rows).rows.size}", ada, "20:14", text(field.text)).copy(files = files, marks = setOf(MessageMark.Sending), actions = unsent)
        sent.copy(content = (sent.content as Content.Rows).run { copy(rows = rows + ConversationRow.Message(photo)) })
    }
    else -> afterOn(state, action)
}

/** The conversation and writing. */
internal val conversation = Built(
    fixtures = listOf(
        conversation("Channel:call=none", channel),
        conversation("Channel:call=voice", calls),
        conversation("Channel:messageType=mono", channel),
        conversation("DM:start=none", miraDm),
        conversation("41-1.1", dm(mira.copy(presence = Presence.Offline), "@${mira.handle}").with(today, *rows(retry, standup, outbox, sendMap, message("found", ada, "20:14", text(Cast.Messages.foundIt), marks = setOf(MessageMark.Waiting), actions = unsent)).toTypedArray()).copy(connection = ConnectionLine.Offline)),
        conversation("41-1.2", states.copy(content = Content.WaitsForConnection, connection = ConnectionLine.Offline)),
        conversation("41-2.1", states.copy(content = Content.Loading(slow = true), connection = ConnectionLine.Connecting(Cast.Technical.node))),
        conversation("41-2.2", justCame),
        conversation("41-3.2", states.with(ConversationRow.NotOnThisPhone(Cast.times[3]), ConversationRow.Day("thursday", Cast.days[0]), *rows(key, chest).toTypedArray(), today, ConversationRow.Message(list)).copy(wasAway = true)),
        conversation("41-4.3", states.copy(content = Content.WaitsForUpdate(Cast.midgard.host, Outdated.Instance), field = FieldState.Closed(FieldClosed.WaitsForUpdate))),
        conversation("States-41-4:old=app", states.copy(content = Content.WaitsForUpdate(Cast.midgard.host, Outdated.App), field = FieldState.Closed(FieldClosed.WaitsForUpdate))),
        conversation("D-3.2", states.with(
            ConversationRow.GettingEarlier, ConversationRow.Gap("gap", WhyGap.NotShared), ConversationRow.SharedBy("shared", mira.name), *rows(chest.copy(time = Cast.times[6], marks = setOf(MessageMark.SharedBy(mira.name)))).toTypedArray(), today,
            *rows(
                message("unreadable", mira, "20:01", MessageBody.Unreadable, actions = emptyList()), message("blocked", Cast.vex.person(), "20:02", MessageBody.Blocked(null)),
                message("boss", lin, "20:05", text(Span.Plain("${Cast.Messages.bossDrops} "), Span.Spoiler(Cast.Messages.turnLeft), Span.Plain(" ${Cast.Messages.everyTime}"))), message("spoilers", mira, "20:06", text(Cast.Messages.spoilers)),
            ).toTypedArray(),
        )),
        conversation("States-D-3:message=unchecked", states.with(ConversationRow.Gap("unchecked", WhyGap.Unchecked), today, *rows(raid, message("removed", lin, "19:53", MessageBody.Deleted(isChecked = false), actions = emptyList()), shields).toTypedArray())),
        conversation("I-3.1", loot.with(today, *rows(message("which", lin, "20:01", text(Cast.Messages.whichChest)), message("gone", mira, "20:04", MessageBody.Deleted(), actions = emptyList()), message("behind", bjorn, "20:09", text(Cast.Messages.behindTheTroll))).toTypedArray(), startAt = StartAt.Message("gone"))),
        conversation("48-1.2", states.with(today, *rows(raid, shields, list).toTypedArray()), sideways = true),
        conversation("410-1.2", states.with(*rows(message("short", bjorn, "19:52", text(Cast.Messages.raidQuestion)), shields, shortMap).toTypedArray())),
        conversation("414-1.1", inContrast),
        conversation("414-1.2", inContrast),
        conversation("D-1.1", states.with(ConversationRow.Beginning, ConversationRow.Day("monday", Cast.days[1]), *rows(message("first", mira, "18:02", text(Cast.Messages.first))).toTypedArray(), today, *rows(raid, shields).toTypedArray())),
        conversation("D-1.2", states.copy(content = Content.WaitsForConnection, connection = ConnectionLine.Offline)),
        conversation("D-2.1", states.copy(content = Content.Rows(emptyList(), joinedLater = true))),
        conversation("D-2.2", states.with(ConversationRow.Day("monday", Cast.days[1]), *rows(key, chest, lunchbox, noKey).toTypedArray(), today, *rows(raid, shields, theMap, packed, message("bring", ada, "20:20", text(Cast.Messages.bringTheRope)), message("tonight", sam, "20:24", text(Cast.Messages.comingTonight)), message("yes", lin, "20:25", text(Cast.Messages.agreed)), message("there", bjorn, "20:26", text(Cast.Messages.seeYouThere))).toTypedArray(), older = Older.Loading, startAt = StartAt.Message("nokey"))),
        conversation("D-3.1", states.with(today, *rows(
            message("thursday", mira, "19:40", text(Cast.Messages.thursdayWorks), marks = setOf(MessageMark.Edited)),
            message("rota", lin, "19:41", text(Cast.Messages.rotaIsUp), marks = setOf(MessageMark.Pinned)),
            message("deleted", mira, "19:45", MessageBody.Deleted(), actions = emptyList()),
            message("then", bjorn, "19:52", text(Cast.Messages.thursdayItIs), replyTo = ReplyLine.To(mira.name, excerptOf(Cast.Messages.thursdayWorks))),
            message("agreed", lin, "19:53", text(Cast.Messages.agreed), replyTo = ReplyLine.Deleted),
            message("planning", ada, "20:02", text(Span.Plain("the rota is in "), Span.ChannelLink(idOf("planning"), Cast.Channels.planning)), marks = setOf(MessageMark.Waiting), actions = unsent),
            message("rope", ada, "20:03", text(Cast.Messages.bringTheRope), marks = setOf(MessageMark.NotSent), actions = unsent),
            message("there", ada, "20:04", text(Cast.Messages.seeYouThere), marks = setOf(MessageMark.Sending), actions = unsent),
        ).toTypedArray())),
        conversation("D-6.1", states.with(today, *rows(
            message("bridge-page", mira, "20:11", linkTo(Cast.Links.map)).copy(preview = preview(Cast.Hosts.maps, Cast.Links.mapTitle, Cast.Links.mapText, PictureRef(Cast.Files.map))),
            message("guide", lin, "20:13", linkTo(Cast.Links.guide)).copy(preview = preview("wiki.midgard.example", Cast.Links.guideTitle, Cast.Links.guideText, picture = null)),
        ).toTypedArray()).copy(field = FieldState.Open(Cast.Drafts.shop, FieldPlace.Channel(Cast.Channels.general), fetchesPreview = true))),
        conversation("R5-1-conversation-dark-l", whoWroteWhat),
        conversation("R5-1-conversation-dark-xs", whoWroteWhat),
        conversation("R5-1-conversation-hc-l", whoWroteWhat),
        conversation("R5-1-conversation-hc-xs", whoWroteWhat),
        conversation("R5-1-conversation-dark-xxxl", whoWroteWhat),
        conversation("R5-1-direct-conversation", directWithMira),
        conversation("R5-1-channel-all-parts", allParts),
        conversation("R5-1-group-measured", measured),
        conversation("R5-2-reply-quotes", replyQuotes),
        conversation("R5-1-conversation-hc-xxxl", whoWroteWhat),
        conversation("R5-A-own-messages-l", ownMessages),
        conversation("R5-A-own-messages-xs", ownMessages),
        conversation("R5-A-own-messages-no-colour", ownMessages),
        conversation("R5-B-top-of-a-conversation-l", topWithSam),
        conversation("R5-B-top-of-a-conversation-xs", topWithSam),
        conversation("R5-C-markdown-l", states.with(today, *rows(*markdown.toTypedArray()).toTypedArray())),
        conversation("R5-C-markdown-xs", states.with(today, *rows(*markdown.toTypedArray()).toTypedArray())),
        conversation("R5-3-could-not-be-loaded", states.copy(content = Content.Failed(WhyFailed.Open("E_NETWORK"), canRetry = true))),
        conversation("R5-3-did-not-pass", states.copy(content = Content.Failed(WhyFailed.FeedInvalid, canRetry = false))),
        conversation("R5-3-refused", states.copy(content = Content.Failed(WhyFailed.FeedRefused, canRetry = false))),
        conversation("R5-3-waiting-to-be-let-back-in", states.copy(content = Content.Rows(emptyList()), field = FieldState.Closed(FieldClosed.WaitsToBeLetIn))),
        conversation("D-6.2", pins(Loadable.Ready(listOf(Pin("rota", lin, "today 19:41", excerptOf(Cast.Messages.rotaIsUp)), Pin("rules", mira, "Mon 18:02", excerptOf(Cast.Messages.rules)))))),
        conversation("F-1.1", thread(ConversationRow.Message(shortMap), ConversationRow.Replies(2), *rows(stain, turnLeft).toTypedArray())),
        threads("F-1.2", Loadable.Ready(emptyList())),
        conversation("I-3.2", loot.copy(news = News("news", mira, mira.name, NewsPlace.Dm, "now"))),
        conversation("K-4.2", dm(sam, "@${sam.handle} · online").with(today, ConversationRow.Message(message("coming", sam, "18:40", text(Cast.Messages.comingTonight))), ConversationRow.MissedCall("call", "19:02"), ConversationRow.Message(message("tried", sam, "19:03", text(Cast.Messages.triedToCall))))),
        conversation("AN1-1.2", withNew),
        conversation("AN1-1.3", withNew),
        conversation("DM:state=group", miraDm.with(today, *rows(message("tonight", sam, "18:40", text(Cast.Messages.comingTonight)), message("agreed", lin, "19:12", text(Cast.Messages.agreed)), message("there", ada, "20:04", text(Cast.Messages.seeYouThere))).toTypedArray())
            .copy(id = idOf("room-3"), place = Place.Group("${sam.name}, ${lin.name}, ${bjorn.name}", people = 4), field = FieldState.Open("", FieldPlace.Room("${sam.name}, ${lin.name}, ${bjorn.name}")))),
        conversation("States-I-3:where=channel", miraDm.copy(news = News("news", lin, lin.name, NewsPlace.Channel(Cast.Channels.loot, Cast.midgard.name), "now"))),
        conversation("DM:start=attach", miraDm.copy(sheet = ConversationSheet.Attach())),
        conversation("DM:start=replying", miraDm.field { copy(reply = toMira) }),
        conversation("DM:start=photo", miraDm.field { copy(reply = toMira, files = listOf(readyPhoto)) }),
        Fixture("E-1.1") { Fields() },
        conversation("DM:start=actions", miraDm.held("send", withPin(theirs) - MessageActionKind.ReplyInThread)),
        conversation("D-4.1", raided.held("shields", withPin(yours))),
        conversation("D-4.2", raided.copy(sheet = ConversationSheet.AskDelete("shields"))),
        conversation("D-4.3", miraDm.held("send", withPin(theirs) - MessageActionKind.ReplyInThread)),
        conversation("D-5.1", states.with(today, *rows(raid.copy(reactions = twenty), shields).toTypedArray()).copy(sheet = ConversationSheet.WhoReacted("raid", twenty.first().emoji))),
        conversation("D-5.2", states.with(today, *rows(
            message("pictures", lin, "20:21", text(Cast.Messages.fourPictures)).copy(files = listOf(PictureState.Ready, PictureState.Loading, PictureState.Waits("14 MB"), PictureState.Ready).mapIndexed { at, state -> FileCard.Picture("saturday$at", PictureRef("saturday$at"), state) }),
            message("plan", bjorn, "20:24", text(Cast.Messages.andThePlan)).copy(files = listOf(
                FileCard.File("plan", Cast.Files.planThree, "1.2 MB", FileState.Ready), horn, FileCard.File("video", Cast.Files.video, "18 MB", FileState.CannotPlay),
                FileCard.File("gone", Cast.Files.oldMap, "2 MB", FileState.Gone), FileCard.File("recording", Cast.Files.recording, "1.8 GB", FileState.TooLarge),
            )),
        ).toTypedArray())),
        conversation("D-5.3", viewer(picturesOfLin)),
        conversation("44-2.2", viewer(picturesOfLin, SaveResult.Blocked)),
        conversation("Open2-1.2", viewer(picturesOfLin)),
        conversation("States-D-5:viewer=failed", viewer(picturesOfLin.mapIndexed { at, picture -> if (at == 1) picture.copy(state = PictureState.Failed(Cast.Technical.otherError)) else picture })),
        conversation("States-D-5:media=playing", states.with(today, *rows(message("plan", bjorn, "20:24", text(Cast.Messages.andThePlan)).copy(files = listOf(
            horn.copy(media = Media(MediaKind.Sound, MediaStep.Playing("0:18", 0.43f))), FileCard.File("video", Cast.Files.video, "18 MB", FileState.Ready, Media(MediaKind.Video, MediaStep.Stopped, PictureRef("video"))),
        ))).toTypedArray())),
        conversation("AN1-2.1", states.with(today, *rows(raid, shields).toTypedArray(), ConversationRow.New, ConversationRow.Message(list)).held("list", withPin(theirs))),
        conversation("E-1.2", miraDm.field { copy(text = Cast.Drafts.halfTyped, reply = toMira) }),
        conversation("E-1.3", dm(mira, "@${mira.handle} · online").with(today, ConversationRow.Message(retry)).copy(sheet = ConversationSheet.PickEmoji("retry", emojiOfTheServer))),
        conversation("E-2.1", asked.field { copy(text = Cast.Messages.hereTheyAre, files = listOf(
            FileCard.Upload("map", Cast.Files.map, PictureRef(Cast.Files.map), UploadStep.Uploading(0.6f), isCleaned = true, kind = UploadKind.Picture), FileCard.Upload("sunset", Cast.Files.sunset, PictureRef("sunset"), UploadStep.Failed(Cast.Technical.otherError), isCleaned = true, kind = UploadKind.Picture), FileCard.Upload("video", Cast.Files.tooLarge, null, UploadStep.TooLarge(), kind = UploadKind.Video),
        )) }),
        conversation("E-2.2", asked.copy(sheet = ConversationSheet.TooLarge("video", Cast.Files.tooLarge, "212 MB", "18 MB"))),
        conversation("E-2.3", asked.copy(sheet = ConversationSheet.Attach())),
        conversation("E-3.2", asked.field { copy(files = listOf(readyPhoto)) }),
        conversation("44-2.1", asked.copy(sheet = ConversationSheet.Attach(cameraIsOpen = false))),
        conversation("48-1.1", writingAtTheWorst),
        conversation("Open-1.1", states.with(today, *rows(raid, shields, list).toTypedArray()).copy(typing = Typing.One(bjorn.name))),
        conversation("Open-1.2", longAgo.copy(typing = Typing.Many)),
        conversation("Open-1.3", states.copy(content = Content.Rows(emptyList(), joinedLater = false))),
        conversation("Open-1.4", dm(mira, "@${mira.handle} · online").copy(content = Content.Rows(emptyList(), joinedLater = false))),
        conversation("Open-1.5", states.copy(content = Content.Loading(slow = false))),
        conversation("Open-1.6", longAgo.copy(content = (longAgo.content as Content.Rows).copy(older = Older.Failed))),
        conversation("Open-1.7", leftDm.with(today, *rows(sendMap.copy(startsGroup = true), hereItIs, hereItIs.copy(id = "route", time = "20:15", body = text(Cast.Messages.routeForThursday))).toTypedArray()).copy(connection = ConnectionLine.Offline)),
        conversation("Open-1.8", states.copy(id = idOf("room-4"), place = general.copy(name = Cast.Channels.announcements), field = FieldState.Closed(FieldClosed.ReadOnly(Cast.Channels.announcements)))
            .with(today, *rows(message("moved", lin, "18:30", text(Cast.Messages.raidMoved)), message("torches", lin, "18:31", text(Cast.Messages.bringTorches))).toTypedArray())),
        conversation("Open-1.9", states.with(today, *rows(raid, shields, list).toTypedArray()).copy(field = FieldState.Closed(FieldClosed.TimedOut("21:30")))),
        // Whatever the app still has of how they are, somebody who left shows nothing of it.
        conversation("Open-1.10", dm(mira, "@${mira.handle} · online").with(ConversationRow.Day("saturday", Cast.days[2]), *rows(message("side", mira, "19:58", text(Cast.Messages.otherSide)), message("care", ada, "20:02", text(Cast.Messages.takeCare))).toTypedArray()).copy(field = FieldState.Closed(FieldClosed.HasLeft(mira.name)))),
        conversation("Open-1.11", states.with(ConversationRow.Day("monday", Cast.days[1]), *rows(key, chest).toTypedArray()).copy(field = FieldState.Closed(FieldClosed.WaitsToBeLetIn))),
        conversation("Open-2.6", asked.field { copy(text = Cast.Messages.hereTheyAre, mostFiles = 10, files = listOf(readyPhoto.copy(step = UploadStep.Ready("2.1 MB")), FileCard.Upload("sunset", Cast.Files.sunset, PictureRef("sunset"), UploadStep.Ready("840 KB"), isCleaned = true, kind = UploadKind.Picture))) }),
        conversation("Open-3.1", states.copy(id = idOf("room-5"), place = general.copy(name = Cast.Channels.longName), field = FieldState.Open("", FieldPlace.Channel(Cast.Channels.longName)))
            .with(*rows(message("sunset", lin, "20:21", text(Cast.Messages.bridgeAtSunset)), message("view", ada, "20:24", text(Cast.Messages.whatAView))).toTypedArray())),
        conversation("Open-3.3", states.with(*rows(shields).toTypedArray()).copy(sheet = ConversationSheet.AskDelete("shields"))),
        lowConversation("Open-3.7", states.with(today, *rows(list, raid).toTypedArray()).field { copy(text = Cast.Messages.shields, reply = ReplyLine.To(bjorn.name, excerptOf(Cast.Messages.raidTonight))) }),
        lowConversation("Open-3.8", calls.copy(typing = null).with(today, ConversationRow.Message(list)).field { copy(text = Cast.Drafts.shieldsAndRope, editing = Editing.Open) }),
        conversation("Open-3.9", asked.field { copy(text = "${Cast.Messages.hereItIs}\n${Cast.Messages.routeForThursday}") }),
        conversation("Open2-1.1", states.with(today, *rows(raid, message("gold", Cast.tor.person(), "20:02", text(Cast.Messages.cheapGold)), shields).toTypedArray()).copy(sheet = ConversationSheet.Actions("gold", recent))),
        conversation("Open2-1.3", withChanges(raid.copy(reactions = listOf(reactions[0].copy(yours = false)), changes = listOf(ofParty)), shields.copy(changes = listOf(edit.copy(step = ChangeStep.Saving)))), after = Motion.changeRowAppearsAfter.ms),
        conversation("Open2-1.4", withChanges(raid, shields.copy(changes = listOf(Change("delete", MessageActionKind.Delete, ChangeStep.Failed))))),
        conversation("Open2-1.5", withChanges(raid, shields.copy(changes = listOf(edit, Change("pin", MessageActionKind.Pin, ChangeStep.Failed))))),
        conversation("Open2-1.6", withChanges(raid.copy(reactions = listOf(reactions[0], Reaction(Emoji.Sign("🧌", "🧌"), 6, yours = false)), changes = listOf(ofParty, Change("eyes", MessageActionKind.React, ChangeStep.Failed, Emoji.Sign("👀", Cast.Reactions.eyes)))), shields), after = Motion.changeRowAppearsAfter.ms),
        conversation("Open2-1.7", withChanges(raid, shields).field { copy(text = Cast.Drafts.shieldsAndRope, editing = Editing.Open, writing = 1) }.copy(sheet = ConversationSheet.AskThrowAway(1))),
        conversation("Open2-1.8", raided.changed("raid") { copy(reactions = manyTrolls) }.copy(sheet = ConversationSheet.WhoReacted("raid", manyTrolls[0].emoji))),
        conversation("Open2-1.9", raided.held("shields", withPin(yours))),
        conversation("Open2-1.10", states.with(today, ConversationRow.Message(shields)).held("shields", withPin(yours))),
        threads("Open3-A1-threads", Loadable.Ready(someThreads)),
        conversation("Open3-A2-pins-none", pins(Loadable.Ready(emptyList()))),
        conversation("Open3-A2-pins-loading", pins(Loadable.Loading)),
        conversation("Open3-A2-pins-not-loaded", pins(Loadable.Failed)),
        conversation("Open3-A3-thread-no-replies", thread(shortList, ConversationRow.Replies(0))),
        conversation("Open3-A3-thread-first-missing", thread(ConversationRow.FirstMissing, ConversationRow.Replies(2), *inThread)),
        conversation("Open3-A3-thread-first-removed", thread(ConversationRow.Message(list.copy(startsGroup = true, body = MessageBody.Deleted(), actions = emptyList())), ConversationRow.Replies(2), *inThread)),
        conversation("Open3-A4-unread-in-thread", thread(shortList, ConversationRow.Replies(4), *inThread, ConversationRow.New, *rows(torches, message("complete", mira, "20:32", text(Cast.Messages.complete))).toTypedArray(), startAt = StartAt.New)),
        conversation("Open3-A4-unread-at-message", states.copy(place = general.copy(newThreads = 1)).with(today, *rows(raid.copy(thread = ThreadChip(3, "19:58")), shields, list.copy(startsGroup = true, thread = ThreadChip(4, "20:32", unread = 2))).toTypedArray())),
        removed("Open3-A5-removed-in-pins", pins(Loadable.Ready(listOf(pinnedRota, pinnedMap, pinnedRules))), pins(Loadable.Ready(listOf(pinnedRota, PinRemoved(pinnedMap.id), pinnedRules)))),
        removed("Open3-A5-removed-in-thread", thread(shortList, ConversationRow.Replies(3), *rows(stain, turnLeft, torches).toTypedArray()), thread(shortList, ConversationRow.Replies(2), *rows(stain, turnLeft.copy(body = MessageBody.Deleted(), actions = emptyList()), torches).toTypedArray())),
        conversation("Open3-A6-header-largest-text", states.copy(id = idOf("room-6"), place = general.copy(name = Cast.Channels.planningTheRaid, newThreads = 1), field = FieldState.Open("", FieldPlace.Channel(Cast.Channels.planningTheRaid)))
            .with(*rows(message("sunset", lin, "20:21", text(Cast.Messages.bridgeAtSunset)), message("view", ada, "20:24", text(Cast.Messages.whatAView))).toTypedArray())),
        conversation("Open3-B1-reaction-added-or-removed", states.with(today, *rows(
            raid.copy(reactions = listOf(reactions[0].copy(yours = false)), changes = listOf(ofParty.copy(step = ChangeStep.Failed))), shields,
            list.copy(startsGroup = true, reactions = listOf(Reaction(reactions[0].emoji, 4, yours = true), Reaction(Emoji.Sign("🧌", "🧌"), 2, yours = false)), changes = listOf(Change("thumbs", MessageActionKind.React, ChangeStep.Failed, reactions[0].emoji, removes = true))),
        ).toTypedArray())),
        conversation("Open3-B2-edit-copy-the-text", overtaken),
        Fixture("Open3-B2-edit-copied") { CompositionLocalProvider(LocalCopied provides edit.id) { ConversationScreen(overtaken) { _, _ -> } } },
        conversation("Open3-C1-same-name-one", dm(kariNordmann, "@${kariNordmann.handle} · online").with(*rows(message("coming", kariNordmann, "20:02", text(Cast.Messages.comingOnSaturday)), message("yes", ada, "20:05", text(Cast.Messages.yes))).toTypedArray())),
        conversation("Open3-C1-same-name-two", dm(otherKariNordmann, "@${otherKariNordmann.handle} · online").with(*rows(message("invoice", otherKariNordmann, "18:40", text(Cast.Messages.invoice)), message("thanks", ada, "18:52", text(Cast.Messages.thanks))).toTypedArray())),
        withKeyboard("Open-3.10", asked.field { copy(text = Cast.Messages.hereItIs) }),
        conversation("States-D-3:message=unknown", states.with(today, *rows(
            raid, message("unknown", mira, "20:02", text("")).run { copy(actions = actions - MessageActionKind.CopyText) }, message("missing", lin, "20:03", text(Cast.Messages.agreed), replyTo = ReplyLine.Missing), message("gone", bjorn, "20:04", text(Cast.Messages.seeYouThere), replyTo = ReplyLine.Deleted),
        ).toTypedArray())),
    ),
    walks = listOf(Walk(3) { ReplyWalk() }, Walk(4) { PhotoWalk() }),
    later = emptySet(),
)
