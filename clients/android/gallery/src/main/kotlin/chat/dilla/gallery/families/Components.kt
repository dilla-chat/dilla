package chat.dilla.gallery

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.components.ActionSheet
import chat.dilla.components.AttachSheet
import chat.dilla.components.Attachments
import chat.dilla.components.BannerBlock
import chat.dilla.components.BottomSheet
import chat.dilla.components.BrandMark
import chat.dilla.components.ButtonKind
import chat.dilla.components.CallBarView
import chat.dilla.components.CategoryRow
import chat.dilla.components.ChannelRow
import chat.dilla.components.CheckRow
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.DayLine
import chat.dilla.components.DeafenButton
import chat.dilla.components.DillaButton
import chat.dilla.components.DmRowView
import chat.dilla.components.Dock
import chat.dilla.components.EmojiPicker
import chat.dilla.components.EmptyPage
import chat.dilla.components.Explainer
import chat.dilla.components.FieldError
import chat.dilla.components.FieldKind
import chat.dilla.components.FloatingPicture
import chat.dilla.components.GroupLabel
import chat.dilla.components.HeaderAction
import chat.dilla.components.HomeHeader
import chat.dilla.components.LabelledField
import chat.dilla.components.LaunchPage
import chat.dilla.components.LeaveButton
import chat.dilla.components.LoadingRows
import chat.dilla.components.MemberRow
import chat.dilla.components.MessageField
import chat.dilla.components.MessageSheet
import chat.dilla.components.MessageText
import chat.dilla.components.MessageView
import chat.dilla.components.MicButton
import chat.dilla.components.NewMessagesLine
import chat.dilla.components.OutputButton
import chat.dilla.components.OutputSheet
import chat.dilla.components.PhoneHeader
import chat.dilla.components.PickRow
import chat.dilla.components.PreviewCard
import chat.dilla.components.Question
import chat.dilla.components.Reactions
import chat.dilla.components.RoomPerson
import chat.dilla.components.ServerList
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SheetTitle
import chat.dilla.components.SliderRow
import chat.dilla.components.StageControls
import chat.dilla.components.StageTile
import chat.dilla.components.StepLine
import chat.dilla.components.StepTitle
import chat.dilla.components.SwitchRow
import chat.dilla.components.TabBar
import chat.dilla.components.Tag
import chat.dilla.components.TagView
import chat.dilla.components.TextButton
import chat.dilla.components.ThreadChipView
import chat.dilla.components.Toast
import chat.dilla.components.ToastButton
import chat.dilla.components.ToastHost
import chat.dilla.components.VoiceRow
import chat.dilla.components.roomAvatar
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.initialsOf
import chat.dilla.design.time
import chat.dilla.gallery.Written.link
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.gallery.Written.unsent
import chat.dilla.gallery.Written.yours
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeTab
import chat.dilla.home.LastMessage
import chat.dilla.home.ServerCount
import chat.dilla.home.ServerHead
import chat.dilla.home.ServerRow
import chat.dilla.home.TabMarks
import chat.dilla.home.TabsState
import chat.dilla.home.VoicePerson
import chat.dilla.model.BannerKind
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.ConnectionLine
import chat.dilla.model.DockState
import chat.dilla.model.Editing
import chat.dilla.model.Emoji
import chat.dilla.model.EmojiGroup
import chat.dilla.model.EmojiPickerAction
import chat.dilla.model.EmojiPickerState
import chat.dilla.model.EmojiTab
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.Link
import chat.dilla.model.LinkPreview
import chat.dilla.model.Mark
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Mic
import chat.dilla.model.OpenedParts
import chat.dilla.model.Output
import chat.dilla.model.OutputKind
import chat.dilla.model.Person
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.Presence
import chat.dilla.model.Reaction
import chat.dilla.model.ReplyLine
import chat.dilla.model.Returned
import chat.dilla.model.ShareFrame
import chat.dilla.model.Span
import chat.dilla.model.StageAction
import chat.dilla.model.StageTileState
import chat.dilla.model.Suggestion
import chat.dilla.model.ThreadChip
import chat.dilla.model.TilePhase
import chat.dilla.model.TrustStop
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import chat.dilla.model.Written
import java.io.File

// The design's boards of components, one section a page. What a board draws comes first; below it stand the states it only names.

private val none: () -> Unit = {}

/** A piece of a page that keeps what a person does to it. */
@Composable
private fun <T> kept(name: String, start: T): Pair<T, (T) -> Unit> {
    val model = keptModel<T, T>(start, name) { _, new -> new }
    val now by model.state.collectAsState()
    return now to model::send
}

/** The ground of a board. */
@Composable
private fun Board(gap: Dp = 0.dp, side: Dp = 0.dp, content: @Composable ColumnScope.() -> Unit) = Column(
    Modifier.fillMaxSize().background(Colors.ground).safeDrawingPadding().verticalScroll(rememberScrollState()).padding(horizontal = side, vertical = 16.dp), Arrangement.spacedBy(gap), content = content,
)

/** A page with a sheet over it, and the button that opens it again. */
@Composable
private fun WithSheet(opens: String, page: @Composable () -> Unit = {}, sheet: @Composable (onClose: () -> Unit) -> Unit) {
    val (isOpen, open) = kept("open", true)
    SheetOver(if (isOpen) ({ sheet { open(false) } }) else null) {
        Board(side = 20.dp) {
            page()
            DillaButton(opens, { open(true) }, kind = ButtonKind.Secondary)
        }
    }
}

private val ada = Cast.ada.person()
private val mira = Cast.mira.person()
private val sam = Cast.sam.person(Presence.DoNotDisturb)
private val bjorn = Cast.bjorn.person(Presence.Idle)
private val lin = Cast.lin.person()
private val rota = Cast.rota.person()
private val offline = Cast.lin.person(Presence.Offline)
private val long = Person(idOf("max"), Cast.Profiles.longName, "max", initialsOf(Cast.Profiles.longName), picture = null, isBot = false, Presence.Offline)

private val thumbsUp = Emoji.Sign("👍", Cast.Reactions.thumbsUp)
private val heart = Emoji.Sign("❤", Cast.Reactions.heart)
private val laughing = Emoji.Sign("😂", Cast.Reactions.laughing)
private val party = Emoji.Sign("🎉", Cast.Reactions.party)
private val eyes = Emoji.Sign("👀", Cast.Reactions.eyes)
internal val recent = listOf(thumbsUp, heart, laughing, party, eyes)
internal val ownEmoji = listOf(Cast.Emoji.gg, Cast.Emoji.rip, Cast.Emoji.loot, Cast.Emoji.troll, Cast.Emoji.afk).map { Emoji.Own(PictureRef(it), it) }

private fun channel(id: String, name: String, mark: Mark = Mark.None, last: LastMessage? = null, isPrivate: Boolean = false, muted: Boolean = false, checking: Boolean = false) =
    HomeRow.Channel(idOf(id), name, last, mark, isPrivate, muted = muted, checking = checking)
private val general = channel("general", Cast.Channels.general)
private val unread = channel("unread", Cast.Channels.general, Mark.New(3), LastMessage(Cast.mira.name, excerptOf(Cast.Messages.shortList)))
private val loot = channel("loot", Cast.Channels.loot, Mark.Mention(1), LastMessage(Cast.lin.name, excerptOf("@${Cast.ada.name} ${Cast.Messages.whichChest}")))
private val lounge = HomeRow.Voice(idOf("lounge"), Cast.Rooms.lounge, listOf(VoicePerson(mira, speaking = true), VoicePerson(sam, live = true), VoicePerson(bjorn, microphoneOff = true)))

private val map = text(
    Span.Mention(idOf(Cast.ada.id), Cast.ada.name, you = true), Span.Plain(" the map is in "), Span.ChannelLink(idOf("loot"), Cast.Channels.loot), Span.Plain(", see "), Span.Link(link("${Cast.Hosts.maps}/bridge")), Span.Plain(" and ask "), Span.Mention(idOf(Cast.bjorn.id), Cast.bjorn.name, you = false),
)
internal val packing = message("packing", mira, "20:11", text(Cast.Messages.shortList))

/** The board's, in their order, and between them the states that it does not draw. The iPhone shows the same. */
private val messages = listOf(
    message("raid", bjorn, "19:52", text(Cast.Messages.raidQuestion)),
    message("troll", bjorn, "19:52", text(Cast.Messages.tookEverything), startsGroup = false),
    message("reactions", bjorn, "19:52", text(Cast.Messages.raidTonight)).copy(reactions = listOf(Reaction(thumbsUp, 3, yours = true), Reaction(party, 1, yours = false)), thread = ThreadChip(2, "20:14")),
    message("hello", bjorn, "19:53", text(Cast.Messages.hello), startsGroup = false),
    message("mention", mira, "19:53", text(Span.Mention(idOf(Cast.ada.id), Cast.ada.name, you = true), Span.Plain(" the map from saturday is in "), Span.ChannelLink(idOf("loot"), Cast.Channels.loot)), marks = setOf(MessageMark.Pinned)),
    message("shields", ada, "19:54", text(Cast.Messages.shields), marks = setOf(MessageMark.Edited)),
    message("reply", sam, "19:58", text(Cast.Messages.thursdayItIs), replyTo = ReplyLine.To(Cast.mira.name, excerptOf(Cast.Messages.thursdayWorks))),
    message("lost", rota, "20:00", text(Cast.Messages.rotaIsUp), replyTo = ReplyLine.Deleted),
    message("spoiler", lin, "20:02", text(Span.Spoiler(Cast.Messages.bossDrops), Span.Plain(" "), Span.Emoji(PictureRef(Cast.Emoji.loot), Cast.Emoji.loot), Span.Plain(" "), Span.Emoji(PictureRef(Cast.Emoji.gg), Cast.Emoji.gg))),
    message("shared", Cast.kari.person(), "Mon 18:02", text(Cast.Messages.foundIt), marks = setOf(MessageMark.SharedBy(Cast.mira.name))),
    message("sending", ada, "20:14", text(Cast.Messages.agreed), marks = setOf(MessageMark.Sending), actions = unsent),
    message("bridge", ada, "20:15", text(Cast.Messages.atTheBridge), marks = setOf(MessageMark.Waiting), actions = unsent),
    message("rope", ada, "20:16", text(Cast.Messages.bringTheRope), marks = setOf(MessageMark.NotSent), actions = unsent),
    message("deleted", mira, "20:17", MessageBody.Deleted(), actions = emptyList()),
    message("unreadable", mira, "20:18", MessageBody.Unreadable, actions = emptyList()),
    message("blocked", Cast.vex.person(), "20:19", MessageBody.Blocked(shown = null)),
    message("shown", Cast.vex.person(), "20:20", MessageBody.Blocked(text(Cast.Messages.cheapGold))),
)

private val pictures = (1..10).map { FileCard.Picture("picture$it", PictureRef("picture$it"), if (it == 3) PictureState.Waits("14 MB") else PictureState.Ready) }
private val plan = FileCard.File("plan", Cast.Files.plan, "1.2 MB", FileState.Ready)
private val bridgeMap = LinkPreview(link(Cast.Hosts.maps), Cast.Links.mapTitle, Cast.Links.mapTextCut, PictureRef(Cast.Files.map))

private fun open(text: String = "", place: FieldPlace = FieldPlace.Channel(Cast.Channels.general)) = FieldState.Open(text, place)
/** What a field shows after an [action], as the client does it. */
internal fun fieldAfter(state: FieldState.Open, action: FieldAction): FieldState.Open = when (action) {
    is FieldAction.Edit -> state.follows(action.written)
    is FieldAction.Send -> {
        val isLate = action.written.writing < state.writing
        when {
            // A change that is on its way, or over: it is never a new message.
            state.editing == Editing.Saving || isLate && state.editing == null -> state
            // The draft from before the change. It is that message still.
            isLate -> if (state.copy(text = action.written.text, editing = null).canSend) state else state.givesBack(action.written)
            else -> state.follows(action.written).let { now ->
                if (now.canSend) now.copy(text = "", reply = null, editing = null, files = emptyList(), writing = if (now.editing != null) now.writing + 1 else now.writing)
                // It is not sent after all, and the field has let go of it.
                else if (action.written.text.isEmpty() || now.editing != null) now
                else now.copy(text = "").givesBack(action.written)
            }
        }
    }
    is FieldAction.Cancel -> if (action.writing != state.writing) state else state.copy(reply = null, editing = null, text = if (state.editing != null) "" else state.text, writing = if (state.editing != null) state.writing + 1 else state.writing)
    is FieldAction.Pick -> state.follows(action.written).copy(suggestions = emptyList())
    is FieldAction.RemoveFile -> state.copy(files = state.files.filter { it.id != action.file })
    FieldAction.RemovePreview -> state.copy(fetchesPreview = false)
    FieldAction.Attach, is FieldAction.RetryFile -> state
}
private fun FieldState.Open.givesBack(written: Written) = copy(returned = returned + Returned(maxOf(written.returned, returned.maxOfOrNull { it.number } ?: 0) + 1, written.text))
/** The field has the words, and the app has them after it. What comes late for a text that is no longer written stays out of the next one. */
private fun FieldState.Open.follows(written: Written) = if (written.writing != writing) this else copy(text = written.text, returned = returned.filter { it.number > written.returned })
/** A field that takes what is typed. */
@Composable
internal fun TypedField(name: String, start: FieldState.Open) {
    val model = keptModel<FieldState.Open, FieldAction>(start, name) { state, action -> fieldAfter(state, action) }
    val state by model.state.collectAsState()
    MessageField(state, model::send)
}

private fun stage(by: String = Cast.sam.name) = StageTileState("sam", by, ShareFrame("stage"), isCamera = false, Cast.Technical.quality, lowered = false, watchers = 3, TilePhase.Live, hasSound = true)

internal val components = Built(
    fixtures = listOf(
        Fixture("K-1-navigation") {
            Column(Modifier.fillMaxSize().background(Colors.ground), Arrangement.spacedBy(24.dp, Alignment.Bottom)) {
                TabBar(TabsState(HomeTab.Messages, TabMarks(Mark.Mention(12), Mark.None))) {}
                val (tab, open) = kept("tab", HomeTab.Home)
                TabBar(TabsState(tab, TabMarks(Mark.New(2), Mark.New(3))), onTab = open)
            }
        },
        Fixture("K-1-navigation:part=headers") {
            Board(12.dp) {
                PhoneHeader(Cast.Channels.general, none, about = "${Cast.midgard.name} · ${Words.settingsRedesignMembersCountOther(5)}", sign = "#", actions = listOf(HeaderAction(Words.layoutHeaderThreads(), Icons.threads, onClick = none), HeaderAction(Words.dAChannelChannelInfoAndMembers(), Icons.info, onClick = none)))
                PhoneHeader(Cast.mira.name, none, about = "@${Cast.mira.handle} · ${Words.presenceOnline()}", person = mira, actions = listOf(HeaderAction(Words.callStart(), Icons.call, onClick = none), HeaderAction(Words.dEAConversationInfo(), Icons.info, onClick = none)))
                PhoneHeader(Words.notifyTitle(), none)
                PhoneHeader(Cast.Channels.longName, none, about = Cast.midgard.name, sign = "#", actions = listOf(HeaderAction(Words.layoutHeaderThreads(), Icons.threads, onClick = none)))
            }
        },
        Fixture("K-1-navigation:part=servers") {
            val (isOpen, open) = kept("open", true)
            Board {
                HomeHeader(ServerHead(Cast.midgard.at, Cast.midgard.name, online = 4, inVoice = 3, mentionsElsewhere = 2), loading = false, { open(!isOpen) }, none, isOpen = isOpen)
                if (isOpen) ServerList(
                    listOf(
                        ServerRow(idOf("midgard"), Cast.midgard.name, initialsOf(Cast.midgard.name), count = null, Mark.None, isOpen = true),
                        ServerRow(idOf("vanaheim"), Cast.vanaheim.name, initialsOf(Cast.vanaheim.name), count = null, Mark.Mention(2), isOpen = false),
                        ServerRow(Cast.bridgeWatch.at, Cast.bridgeWatch.name, initialsOf(Cast.bridgeWatch.name), ServerCount(online = 1, inVoice = 3), Mark.New(5), isOpen = false),
                    ),
                    { open(false) }, {},
                )
            }
        },
        Fixture("K-1-navigation:part=callbar") {
            Board(12.dp) {
                CallBarView(CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), time = null, CallBarState.Connected), {})
                CallBarView(CallBar(CallPlace.Dm(idOf(Cast.mira.id), Cast.mira.name), time = "02:14", CallBarState.Muted), {})
                CallBarView(CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), time = null, CallBarState.Rejoining), {})
            }
        },
        Fixture("K-1-navigation:part=banners") {
            Board(8.dp, side = 12.dp) {
                ConnectionLineView(ConnectionLine.Offline)
                BannerBlock(BannerKind.News, Words.searchUnavailable())
                BannerBlock(BannerKind.Warning, Words.privacyChangedAlert(Cast.mira.name), button = Words.settingsRedesignSafetyCompare())
                BannerBlock(BannerKind.Error, Words.h2H3ReportTheReportWasNotAccepted(), second = Words.h2H3ReportInstanceRefusedItCode(Cast.Hosts.midgard, Cast.Technical.reportError))
                ConnectionLineView(ConnectionLine.Connecting(Cast.Technical.node))
                ConnectionLineView(ConnectionLine.CatchingUp)
            }
        },
        Fixture("K-2-rows") {
            Board(side = 8.dp) {
                ChannelRow(general, none, none, none)
                ChannelRow(unread, none, none, none)
                ChannelRow(loot, none, none, none)
                ChannelRow(general.copy(id = idOf("selected")), none, none, none, selected = true)
                ChannelRow(channel("officers", Cast.Channels.officers, isPrivate = true), none, none, none)
                ChannelRow(channel("patch", Cast.Channels.patchNotes, muted = true), none, none, none)
                VoiceRow(HomeRow.Voice(idOf("lounge"), Cast.Rooms.lounge, people = emptyList(), count = 3), current = false, none, none)
                ChannelRow(channel("long", Cast.Channels.longName, Mark.New(12)), none, none, none)
                ChannelRow(channel("planning", Cast.Channels.planning, checking = true), none, none, none)
            }
        },
        Fixture("K-2-rows:part=categories") {
            val (folded, fold) = kept("folded", false)
            Board(side = 8.dp) {
                CategoryRow(HomeRow.Category(idOf("raids"), Cast.Categories.raids, folded, shown = 0, total = 1), { fold(!folded) })
                if (!folded) ChannelRow(channel("loot", Cast.Channels.loot), none, none, none)
                CategoryRow(HomeRow.Category(idOf("archive"), Cast.Categories.archive, folded = true, shown = 0, total = 2), none)
                DayLine(Words.d1DayToday())
                NewMessagesLine()
                VoiceRow(lounge.copy(people = lounge.people + VoicePerson(lin, soundOff = true, microphoneOff = true), count = 4), current = true, none, none)
                VoiceRow(HomeRow.Voice(idOf("harbour"), Cast.Rooms.harbour, listOf(VoicePerson(ada, isYou = true))), current = true, none, none)
            }
        },
        Fixture("K-2-rows:part=dms") {
            Board {
                fun row(id: String, person: Person, preview: DmPreview, time: String, mark: Mark = Mark.None, muted: Boolean = false, callTime: String? = null) = DmRow(idOf(id), listOf(person), person.name, preview, time, mark, muted, callTime)
                for (row in listOf(
                    row("mira", mira, DmPreview.FromThem(excerptOf(Cast.Messages.sendTheMap)), "20:14", Mark.New(2)),
                    row("bjorn", bjorn, DmPreview.FromYou(excerptOf(Cast.Messages.atTheBridge)), "18:02"),
                    row("kari", Cast.kari.person(Presence.Offline), DmPreview.FromThem(excerptOf(Cast.Messages.patchNotes)), Cast.times[2], muted = true),
                    DmRow(idOf("group"), listOf(sam, lin, bjorn), "${Cast.sam.name}, ${Cast.lin.name}, ${Cast.bjorn.name}", DmPreview.FromMember(Cast.lin.name, excerptOf(Cast.Messages.whoBringsSnacks)), Cast.times[0], Mark.Mention(1), muted = false, callTime = null),
                    row("call", mira, DmPreview.FromThem(excerptOf(Cast.Messages.sendTheMap)), "now", callTime = "02:14"),
                    row("long", long, DmPreview.NoMessages, ""),
                )) DmRowView(row, none, none, none)
            }
        },
        Fixture("K-2-rows:part=members") {
            Board {
                MemberRow(sam, none, none)
                MemberRow(rota, none, none)
                MemberRow(mira, none, none, isOwner = true)
                MemberRow(bjorn, none, none)
                MemberRow(ada, none, none, isYou = true)
                MemberRow(offline, none, none)
            }
        },
        Fixture("K-2-rows:part=settings") {
            Board {
                GroupLabel(Words.settingsRedesignNavGroupAccount())
                SettingsRow(Words.factorSettingsTitle(), none, hint = Words.mYouNOfTotalCodesLeft(8, 10))
                val (sync, turnSync) = kept("sync", true)
                SwitchRow(Words.settingsRedesignSyncLabel(), sync, turnSync, second = Words.mDevicesReadMarksBlocksAndSettings())
                val (preview, turnPreview) = kept("preview", false)
                SwitchRow(Words.mPrivacyPreviewLinksIWrite(), preview, turnPreview)
                SettingsRow(Words.mYouDeleteAccount(), none, danger = true, leadsOn = false)
            }
        },
        Fixture("K-2-rows:part=choices") {
            Board {
                val (system, choose) = kept("motion", true)
                PickRow(Words.settingsRedesignAppearanceAnimationsSystem(), system, { choose(true) })
                PickRow(Words.settingsRedesignAppearanceAnimationsReduce(), !system, { choose(false) })
                val (saved, save) = kept("saved", true)
                CheckRow(Words.onboardingKeysAcknowledge(), saved, save)
                val (match, confirm) = kept("match", false)
                CheckRow(Words.privacyConfirm(), match, confirm)
                val (volume, turn) = kept("volume", 100)
                SliderRow(Words.callStageMenuVolume(), volume, turn)
            }
        },
        Fixture("K-2-rows:part=fields") {
            Board(14.dp, side = 16.dp) {
                val (name, type) = kept("name", Cast.ada.handle)
                LabelledField(Words.onboardingIdentityUsername(), name, type, FieldKind.Username)
                val (password, typePassword) = kept("password", Cast.Secrets.password)
                LabelledField(Words.onboardingIdentityPassword(), password, typePassword, FieldKind.Password)
                val (address, typeAddress) = kept("address", Cast.Invites.badAddress)
                val wrong = Words.a1CouldNotConnectEnterA()
                Column {
                    LabelledField(Words.a1StartInstanceAddress(), address, typeAddress, FieldKind.Address, error = wrong)
                    FieldError(wrong)
                }
                LabelledField(Words.a1StartInstanceAddress(), Cast.Hosts.bridgeWatch, {}, FieldKind.Address, busy = true)
                LabelledField(Words.a1StartInstanceAddress(), "", {}, FieldKind.Address, hint = Cast.Hosts.midgard)
            }
        },
        Fixture("K-2-rows:part=buttons") {
            Board(8.dp, side = 16.dp) {
                DillaButton(Words.permConnect(), none, arrow = true)
                DillaButton(Words.a3UseAnotherInstance(), none, kind = ButtonKind.Secondary)
                DillaButton(Words.signinKeySubmit(), none, enabled = false, arrow = true)
                DillaButton(Words.bootRevokedAction(), none, kind = ButtonKind.Danger)
                DillaButton(Words.callStagePreviewJoin(), none, kind = ButtonKind.Join)
                TextButton(Words.a3Step1AlreadyHaveAnAccountSign(), none, Modifier.fillMaxWidth())
                DillaButton(Words.a1CheckingHost(Cast.Hosts.midgard), none, busy = true, saysBusy = true)
            }
        },
        Fixture("K-2-rows:part=chips") {
            Board(12.dp, side = 16.dp) {
                Reactions(listOf(Reaction(thumbsUp, 3, yours = true), Reaction(party, 1, yours = false)), canReact = true, {})
                ThreadChipView(ThreadChip(2, "20:14"), none)
                // Inside of a message its texts are one stop; alone it has to be made one.
                MessageText(map.spans, {}, Modifier.semantics(mergeDescendants = true) {})
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { for (tag in Tag.entries) TagView(tag) }
                val (all, showAll) = kept("all", false)
                Reactions((recent + ownEmoji).mapIndexed { at, emoji -> Reaction(emoji, at + 1, yours = at == 6) }, canReact = false, { if (it == MessageAction.ShowReactions) showAll(true) }, all = all)
            }
        },
        Fixture("K-2-rows:part=swipes") {
            Board {
                MessageView(packing, {}, swiped = true)
                Box(Modifier.padding(horizontal = 8.dp)) { ChannelRow(unread, none, none, none, swiped = true) }
            }
        },
        Fixture("K-3-messages") {
            val model = keptModel<OpenedParts, Pair<String, MessageAction>>(OpenedParts(), "opened") { opened, (message, action) -> opened.after(message, action) }
            val opened by model.state.collectAsState()
            Board { for (message in messages) MessageView(message.copy(opened = opened[message.id]), { model.send(message.id to it) }) }
        },
        Fixture("K-3-messages:part=cards") {
            Board(8.dp, side = 16.dp) {
                Attachments(pictures + plan, {})
                PreviewCard(bridgeMap, none)
                Attachments(
                    listOf(
                        FileCard.Picture("loading", PictureRef("loading"), PictureState.Loading), FileCard.Picture("lost", PictureRef("lost"), PictureState.NotSaved),
                        FileCard.File("horn", Cast.Files.horn, "0:42 · 310 KB", FileState.Ready), FileCard.File("video", Cast.Files.video, "18 MB", FileState.CannotPlay), FileCard.File("recording", Cast.Files.recording, "212 MB", FileState.TooLarge),
                        FileCard.File("gone", Cast.Files.oldMap, "2 MB", FileState.Gone), FileCard.Upload("sending", Cast.Files.sunset, PictureRef("sunset"), UploadStep.Uploading(0.5f), isCleaned = true, kind = UploadKind.Picture),
                    ),
                    {},
                )
                PreviewCard(LinkPreview(link(Cast.Hosts.wiki), Cast.Links.guideTitle, Cast.Links.guideText, picture = null), none)
                MessageView(message("links", mira, "20:21", map), {})
                MessageView(message("code", rota, "20:22", text(Span.Plain("${Cast.Messages.sealedCommand} "), Span.Code("/rota"))), {})
            }
        },
        Fixture("K-3-messages:part=field") {
            Board(8.dp) {
                TypedField("empty", open())
                TypedField("typed", open(Cast.Drafts.halfTyped))
                TypedField("reply", open(Cast.Drafts.short).copy(reply = ReplyLine.To(Cast.mira.name, excerptOf(Cast.Messages.sendTheMap))))
                MessageField(open().copy(slowFor = "0:42"), {})
                MessageField(FieldState.Closed(FieldClosed.Paused(TrustStop.PersonChanged(Cast.mira.name))), {})
                TypedField("editing", open(Cast.Messages.shields).copy(editing = Editing.Open))
                TypedField("near", open(Cast.Drafts.nearTheLimit, FieldPlace.Person(Cast.mira.name)).copy(left = 120))
                TypedField("over", open(Cast.Drafts.overTheLimit, FieldPlace.Person(Cast.mira.name)).copy(left = -86))
                TypedField("mention", open(Cast.Drafts.mention).copy(suggestions = listOf(Suggestion.Someone(mira), Suggestion.Everyone, Suggestion.Channel(idOf("place"), Cast.Channels.general), Suggestion.OfEmoji(ownEmoji.first()))))
                TypedField("preview", open(Cast.Links.map, FieldPlace.Thread).copy(fetchesPreview = true))
                TypedField("files", open(Cast.Messages.hereTheyAre, FieldPlace.Room(Cast.Rooms.lounge)).copy(files = listOf(
                    FileCard.Upload("one", Cast.Files.map, PictureRef("map"), UploadStep.Uploading(0.5f), isCleaned = true, kind = UploadKind.Picture), FileCard.Upload("two", Cast.Files.sunset, PictureRef("sunset"), UploadStep.Failed(Cast.Technical.otherError), isCleaned = true, kind = UploadKind.Picture),
                    FileCard.Upload("three", Cast.Files.tooLarge, null, UploadStep.TooLarge(), kind = UploadKind.Video), FileCard.Upload("four", Cast.Files.plan, null, UploadStep.Ready("1.2 MB"), kind = UploadKind.File),
                    FileCard.Upload("five", Cast.Files.horn, null, UploadStep.Paused, kind = UploadKind.File), FileCard.Upload("six", Cast.Files.oldMap, PictureRef("old"), UploadStep.Waiting, isCleaned = true, kind = UploadKind.Picture),
                )))
                MessageField(FieldState.Closed(FieldClosed.ReadOnly(Cast.Channels.announcements)), {})
                MessageField(FieldState.Closed(FieldClosed.MayNotWrite(Cast.Channels.officers)), {})
                MessageField(FieldState.Closed(FieldClosed.TimedOut("20:40")), {})
                MessageField(FieldState.Closed(FieldClosed.WaitsForUpdate), {})
            }
        },
        Fixture("K-3-messages:part=actions") { WithSheet(Words.s413MessageActions(), { MessageView(packing, {}) }) { close -> MessageSheet(packing, recent, {}, close) } },
        Fixture("K-3-messages:part=attach") { WithSheet(Words.dEAAttach()) { close -> AttachSheet({}, close) } },
        Fixture("K-3-messages:part=emoji") {
            WithSheet(Words.shellComposerEmoji()) { close ->
                val model = keptModel<EmojiPickerState, EmojiPickerAction>(EmojiPickerState("", EmojiTab.Server, Cast.midgard.name, listOf(EmojiGroup(null, Cast.pickerEmoji.map { Emoji.Sign(it, it) } + ownEmoji))), "picker") { state, action ->
                    when (action) { is EmojiPickerAction.Search -> state.copy(query = action.query); is EmojiPickerAction.ShowTab -> state.copy(tab = action.tab); is EmojiPickerAction.Pick -> state }
                }
                val state by model.state.collectAsState()
                EmojiPicker(state, model::send, close)
            }
        },
        Fixture("K-4-sheets") { WithSheet(Words.s413ChannelActions()) { close -> ActionSheet(Words.s413ChannelActions(), channelActions(), close, SheetTitle.Large) } },
        Fixture("K-4-sheets:part=half") { WithSheet(Words.layoutHeaderMembers()) { close -> BottomSheet(SheetSize.Half, Words.layoutHeaderMembers(), close) { People() } } },
        Fixture("K-4-sheets:part=full") { WithSheet(Words.joinTitle()) { close -> BottomSheet(SheetSize.Full, Words.joinTitle(), close) { InviteForm() } } },
        Fixture("K-4-sheets:part=question") {
            WithSheet(Words.shellDeleteConfirm()) { close -> Question(Words.shellDeleteTitle(), Words.shellDeleteBody(), SheetAction(Words.shellDeleteConfirm(), danger = true, onClick = close), close) }
        },
        Fixture("K-4-sheets:part=explainer") {
            WithSheet(Words.callStagePreviewJoin()) { close ->
                Explainer(Icons.microphone, Words.a5MicrophoneTalkInLounge(Cast.Rooms.lounge), Words.a5MicrophoneDillaUsesTheMicrophoneOnly(), SheetAction(Words.a5Continue(), onClick = close), SheetAction(Words.a5MicrophoneJoinAndListenOnly(), onClick = close), close)
            }
        },
        Fixture("K-4-sheets:part=toasts") {
            Board {
                // They stay for the picture: here nobody takes them away.
                ToastHost(Toast("other", Words.factorErrorOther(Cast.Technical.error)), none)
                ToastHost(Toast("blocked", Words.blockBlocked(Cast.tor.name), button = ToastButton(Words.hUnblock(), none)), none)
                ToastHost(Toast("lost", Words.j3YouAreNoLongerIn(Cast.Rooms.lounge), isWarning = true, button = ToastButton(Words.j3Rejoin(), none)), none)
            }
        },
        Fixture("K-4-sheets:part=empty") {
            Board {
                EmptyPage(Icons.threads, Words.threadListEmpty(), Words.threadListEmptyHint())
                LoadingRows(pictures = true, count = 1)
                LoadingRows(count = 2)
            }
        },
        Fixture("K-4-sheets:part=step") {
            Board(side = 20.dp) {
                StepLine(3, Words.onboardingStep(3, 6), steps = 6)
                StepTitle(Words.onboardingKeysTitle(), Words.onboardingKeysBody())
            }
        },
        Fixture("K-5-calls") {
            Board(16.dp) {
                FlowRow(Modifier.padding(horizontal = 12.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(16.dp)) {
                    for (mic in Mic.entries) MicButton(mic, {})
                    for (deafened in listOf(false, true)) DeafenButton(deafened, {})
                    for (output in listOf(OutputKind.Speaker, OutputKind.Earpiece, OutputKind.Wired)) OutputButton(output, {})
                    LeaveButton({})
                }
                Dock(DockState(Mic.On, deafened = false, OutputKind.Bluetooth), {})
            }
        },
        Fixture("K-5-calls:part=people") {
            Board(18.dp) {
                val group = if (Dilla.look.textFactor >= 1.5f) 1 else 3
                for (people in listOf(
                    listOf(VoicePerson(ada, isYou = true) to 1, VoicePerson(mira, speaking = true) to 2), listOf(VoicePerson(sam) to 3, VoicePerson(bjorn) to 7, VoicePerson(lin) to 13),
                    listOf(VoicePerson(Cast.kari.person(), microphoneOff = true) to 3, VoicePerson(Cast.tor.person(), soundOff = true) to 7, VoicePerson(Cast.edda.person(), live = true) to 13),
                    listOf(VoicePerson(Cast.finn.person(), microphoneOff = true, live = true) to 3),
                )) for (row in people.chunked(group)) Row(Modifier.fillMaxWidth(), Arrangement.SpaceAround, Alignment.Bottom) { for ((person, count) in row) RoomPerson(person, roomAvatar(count), none) }
            }
        },
        Fixture("K-5-calls:part=stage") {
            Board {
                val (controls, show) = kept("controls", true)
                val (volume, turn) = kept("volume", 80)
                StageTile(stage(), controls, { if (it == StageAction.ToggleControls) show(!controls) })
                StageControls(stage(), volume, { if (it is StageAction.Volume) turn(it.percent) })
                for (tile in listOf(
                    stage(Cast.mira.name).copy(isCamera = true, quality = Cast.Technical.lowerQuality, lowered = true, watchers = 0, hasSound = false), stage(Cast.lin.name).copy(phase = TilePhase.Starting, hasSound = false), stage(Cast.bjorn.name).copy(phase = TilePhase.Paused),
                )) {
                    StageTile(tile, controls = tile.isCamera, {})
                    if (!tile.hasSound) StageControls(tile, 100, {})
                }
            }
        },
        Fixture("K-5-calls:part=output") {
            WithSheet(Words.voiceRoomSoundOutput()) { close ->
                val (used, use) = kept("output", "speaker")
                OutputSheet(listOf("speaker" to OutputKind.Speaker, "ear" to OutputKind.Earpiece, "buds" to OutputKind.Bluetooth, "wire" to OutputKind.Wired).map { (id, kind) -> Output(id, kind, Cast.Devices.earbuds.takeIf { kind == OutputKind.Bluetooth }, id == used) }, use, close)
            }
        },
        Fixture("K-5-calls:part=picture") {
            Board(16.dp, side = 16.dp) {
                FloatingPicture(stage(), none, none)
                FloatingPicture(stage(), none, none, width = Sizes.floatingPictureMinWidth)
                FloatingPicture(stage(Cast.mira.name).copy(isCamera = true), none, none)
                FloatingPicture(stage(Cast.lin.name).copy(phase = TilePhase.Starting), none, none)
            }
        },
        Fixture("K-6-system:part=icon") {
            val name = Words.settingsRedesignAboutGroupDilla()
            Board(24.dp, side = 24.dp) {
                // As three phones cut and tint it.
                Row(Modifier.semantics(mergeDescendants = true) { contentDescription = name }, Arrangement.spacedBy(16.dp)) {
                    BrandMark(84.dp, CircleShape)
                    BrandMark(84.dp, RoundedCornerShape(percent = 30))
                    BrandMark(84.dp, CircleShape, ground = Colors.surfaceHigh, letter = Colors.accent2, caret = Colors.accent2)
                }
            }
        },
        Fixture("K-6-system:part=launch") { LaunchPage(slow = true) },
    ),
)

@Composable
private fun channelActions() = listOf(
    SheetAction(Words.shellChannelsMarkRead(), onClick = none), SheetAction(Words.androidMute(), onClick = none), SheetAction(Words.c2Notify(), hint = Words.notifyChannelDefault(), leadsOn = true, onClick = none),
    SheetAction(Words.shellPinsOpen(), onClick = none), SheetAction(Words.messagesLinkCopy(), onClick = none),
)

@Composable
private fun People() = LazyColumn(contentPadding = PaddingValues(bottom = 8.dp)) {
    items(listOf(mira, bjorn, sam, ada, offline, Cast.kari.person(Presence.Offline), rota), key = { it.id.key }) { MemberRow(it, none, none, isOwner = it == mira, isYou = it == ada) }
}

@Composable
private fun InviteForm() = Column(Modifier.padding(16.dp), Arrangement.spacedBy(14.dp)) {
    val (invite, type) = kept("invite", Cast.Invites.vanaheim)
    LabelledField(Words.joinInviteHint(), invite, type, FieldKind.Invite)
    DillaButton(Words.joinSubmit(), none)
    TextButton(Words.adminCancel(), none, Modifier.fillMaxWidth(), quiet = true)
}
