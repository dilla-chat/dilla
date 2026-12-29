package chat.dilla.gallery

import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.News
import chat.dilla.conversation.NewsPlace
import chat.dilla.conversation.Older
import chat.dilla.conversation.Place
import chat.dilla.conversation.StartAt
import chat.dilla.conversation.Typing
import chat.dilla.gallery.Written.link
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.gallery.Written.unsent
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Emoji
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.LinkPreview
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.OpenedParts
import chat.dilla.model.Person
import chat.dilla.model.PictureRef
import chat.dilla.model.Presence
import chat.dilla.model.Reaction
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.ThreadChip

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
    general.copy(members = 4),
    Content.Rows(listOf(today) + rows(raid.copy(reactions = reactions), shields) + ConversationRow.New + rows(theMap, packed, bridge)),
    FieldState.Open("", FieldPlace.Channel(Cast.Channels.general)), typing = Typing.One(Cast.bjorn.name),
)

private val states = channel.copy(place = general, typing = null)
private fun ConversationState.with(vararg rows: ConversationRow, older: Older = Older.None, startAt: StartAt = StartAt.Newest) = copy(content = Content.Rows(rows.toList(), older, startAt))
private val loot = states.copy(place = general.copy(name = Cast.Channels.loot), field = FieldState.Open("", FieldPlace.Channel(Cast.Channels.loot)))
    .with(today, *rows(message("which", lin, "20:01", text(Cast.Messages.whichChest)), message("behind", bjorn, "20:09", text(Cast.Messages.behindTheTroll))).toTypedArray())
private val calls = channel.copy(callBar = CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), time = null, CallBarState.Connected))

private val shortMap = theMap.copy(body = text(Span.Mention(idOf(Cast.ada.id), Cast.ada.name, you = true), Span.Plain(" the map from saturday is in "), Span.ChannelLink(idOf("loot"), Cast.Channels.loot)))
private val list = message("list", mira, "20:11", text(Cast.Messages.packingList))
private val justCame = states.with(today, *rows(raid, shields).toTypedArray(), ConversationRow.New, ConversationRow.Message(shortMap))
private val withNew = states.with(today, *rows(raid, shields).toTypedArray(), ConversationRow.New, ConversationRow.Message(list))
private val inContrast = states.with(today, *rows(raid, shields, shortMap.copy(thread = ThreadChip(2, "20:14"))).toTypedArray())

private fun dm(with: Person, about: String) = channel.copy(place = Place.Dm(with, about), field = FieldState.Open("", FieldPlace.Person(with.name)), typing = null)
private val retry = message("retry", mira, "19:58", text(Cast.Messages.sealedCommand))
private val standup = message("standup", ada, "20:07", text(Cast.Messages.afterStandup))
private val outbox = message("outbox", mira, "20:12", text(Cast.Messages.outbox))
private val sendMap = message("send", mira, "20:12", text(Cast.Messages.sendTheMap), startsGroup = false)
/** The conversation of the board `DM`. */
private val miraDm = dm(mira, "@${mira.handle} · online").with(today, *rows(retry, standup).toTypedArray(), ConversationRow.New, *rows(outbox, sendMap).toTypedArray())

private fun preview(address: String, title: String, text: String, picture: PictureRef?) = LinkPreview(link(address), title, text, picture)
private fun linkTo(address: String) = text(Span.Link(link(address)))

private fun afterOn(state: ConversationState, action: ConversationAction): ConversationState = when (action) {
    is ConversationAction.NewsGone, is ConversationAction.OpenNews -> state.copy(news = null)
    is ConversationAction.Field -> (state.field as? FieldState.Open)?.let { state.copy(field = fieldAfter(it, action.action)) } ?: state
    is ConversationAction.Act -> (state.content as? Content.Rows)?.let { content ->
        state.copy(content = content.copy(rows = content.rows.map { if (it is ConversationRow.Message && it.message.id == action.id) it.copy(message = it.message.copy(opened = OpenedParts(mapOf(it.message.id to it.message.opened)).after(it.message.id, action.action)[it.message.id])) else it }))
    } ?: state
    else -> state
}
private fun conversation(id: String, state: ConversationState, sideways: Boolean = false) = fixture(id, state, sideways, next = ::afterOn) { shown, send -> ConversationScreen(shown, send) }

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

/** The conversation and writing. */
internal val conversation = Built(
    fixtures = listOf(
        conversation("Channel:call=none", channel),
        conversation("Channel:call=voice", calls),
        conversation("Channel:messageType=mono", channel),
        conversation("DM:start=none", miraDm),
        conversation("41-1.1", dm(mira.copy(presence = Presence.Offline), "@${mira.handle} · last seen online 20:12").with(today, *rows(retry, standup, outbox, sendMap, message("found", ada, "20:14", text(Cast.Messages.foundIt), marks = setOf(MessageMark.Waiting), actions = unsent)).toTypedArray()).copy(connection = ConnectionLine.Offline)),
        conversation("41-1.2", states.copy(content = Content.WaitsForConnection, connection = ConnectionLine.Offline)),
        conversation("41-2.1", states.copy(content = Content.Loading(slow = true), connection = ConnectionLine.Connecting(Cast.Technical.node))),
        conversation("41-2.2", justCame),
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
            message("deleted", mira, "19:45", MessageBody.Deleted, actions = emptyList()),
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
        conversation("I-3.2", loot.copy(news = News("news", mira, mira.name, NewsPlace.Dm, "now"))),
        conversation("K-4.2", dm(sam, "@${sam.handle} · online").with(today, ConversationRow.Message(message("coming", sam, "18:40", text(Cast.Messages.comingTonight))), ConversationRow.MissedCall("call", "19:02"), ConversationRow.Message(message("tried", sam, "19:03", text(Cast.Messages.triedToCall))))),
        conversation("AN1-1.2", withNew),
        conversation("AN1-1.3", withNew),
        conversation("Channel:state=loading", states.copy(content = Content.Loading(slow = false))),
        conversation("DM:state=group", miraDm.with(today, *rows(message("tonight", sam, "18:40", text(Cast.Messages.comingTonight)), message("agreed", lin, "19:12", text(Cast.Messages.agreed)), message("there", ada, "20:04", text(Cast.Messages.seeYouThere))).toTypedArray())
            .copy(place = Place.Group("${sam.name}, ${lin.name}, ${bjorn.name}", people = 4), field = FieldState.Open("", FieldPlace.Room("${sam.name}, ${lin.name}, ${bjorn.name}")))),
        conversation("States-I-3:where=channel", miraDm.copy(news = News("news", lin, lin.name, NewsPlace.Channel(Cast.Channels.loot, Cast.midgard.name), "now"))),
    ),
    later = setOf("DM:start=actions", "DM:start=attach", "DM:start=replying", "DM:start=photo", "41-3.2", "41-4.3", "44-2.1", "44-2.2", "48-1.1", "D-3.2", "D-4.1", "D-4.2", "D-4.3", "D-5.1", "D-5.2", "D-5.3", "D-6.2", "E-1.1", "E-1.2", "E-1.3", "E-2.1", "E-2.2", "E-2.3", "E-3.2", "F-1.1", "F-1.2", "I-3.1", "AN1-2.1"),
)
