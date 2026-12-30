package chat.dilla.people

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BannerBlock
import chat.dilla.components.BottomSheet
import chat.dilla.components.ButtonKind
import chat.dilla.components.CentredPage
import chat.dilla.components.CheckRow
import chat.dilla.components.DillaButton
import chat.dilla.components.GroupLabel
import chat.dilla.components.MemberRow
import chat.dilla.components.PickRow
import chat.dilla.components.PresenceShape
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SheetTitle
import chat.dilla.components.Sign
import chat.dilla.components.Spinner
import chat.dilla.components.StatusDot
import chat.dilla.components.SwitchRow
import chat.dilla.components.Tag
import chat.dilla.components.TagView
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.itemOfList
import chat.dilla.components.lineAbove
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rows
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.components.word
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.avatarGround
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Trust
import chat.dilla.model.excerpt
import chat.dilla.model.holds
import chat.dilla.model.instanceColor

/** Who is in the server of the channel. A tap, or a long press, on somebody opens their profile over the list. */
@Composable
fun MembersScreen(state: MembersState, send: (MembersAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { PeopleSheetView(sheet) { send(MembersAction.OnProfile(it)) } } }) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        val (channel, server) = isolated(state.channel) to isolated(state.server)
        PhoneHeader(channel, server) { send(MembersAction.Back) }
        when (val groups = state.groups) {
            Loadable.Loading -> CentredPage { Loading() }
            Loadable.Failed -> BannerBlock(
                BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(MembersAction.TryAgain) },
            )
            is Loadable.Ready -> Members(groups.value, send)
        }
    }
}

@Composable
private fun PhoneHeader(channel: String, server: String, onBack: () -> Unit) =
    chat.dilla.components.PhoneHeader(Words.layoutHeaderMembers(), onBack, about = "# $channel · $server", saidAbout = "$channel · $server")

@Composable
private fun Loading() = Row(horizontalArrangement = Arrangement.spacedBy(Sizes.messageAvatarGap), verticalAlignment = Alignment.CenterVertically) {
    Spinner()
    DillaText(Words.membersLoading(), Type.`interface`, color = Dilla.colors.textQuiet)
}

/** A row of the list: the title of a group, or somebody in it. */
private sealed interface Line {
    data class Title(val title: GroupTitle, val count: Int, val at: Int) : Line
    data class Somebody(val member: Member) : Line
}

@Composable
private fun Members(groups: List<MemberGroup>, send: (MembersAction) -> Unit) {
    val lines = remember(groups) {
        groups.filter { it.members.isNotEmpty() }.flatMapIndexed { at, group -> listOfNotNull(Line.Title(group.title, group.members.size, at).takeIf { group.title != GroupTitle.Unknown }) + group.members.map { Line.Somebody(it) } }
            .once { line -> when (line) { is Line.Title -> line.at; is Line.Somebody -> line.member.person.id.key } }
    }
    val people = lines.rows.count { it is Line.Somebody }
    LazyColumn(Modifier.fillMaxSize().listOfItems(people)) {
        rows(lines) { _, line ->
            when (line) {
                is Line.Title -> GroupLabel("${line.title.word()} · ${line.count}")
                is Line.Somebody -> {
                    val person = line.member.person
                    val at = lines.rows.subList(0, lines.rows.indexOf(line)).count { it is Line.Somebody }
                    MemberRow(person, { send(MembersAction.Open(person.id)) }, { send(MembersAction.Actions(person.id)) }, Modifier.itemOfList(at), isOwner = line.member.isOwner, isYou = line.member.isYou)
                }
            }
        }
    }
}

@Composable
private fun GroupTitle.word(): String = when (this) {
    is GroupTitle.Role -> name
    GroupTitle.Online -> Words.presenceOnline()
    GroupTitle.Offline -> Words.presenceOffline()
    GroupTitle.Bots -> Words.layoutMembersBots()
    // It has no heading.
    GroupTitle.Unknown -> ""
}

@Composable
private fun PeopleSheetView(sheet: PeopleSheet, send: (ProfileAction) -> Unit) = when (sheet) {
    is PeopleSheet.Profile -> ProfileSheet(sheet.profile, send)
}

/** About one person. It lies over the page where somebody tapped on them. */
@Composable
fun ProfileSheet(profile: ProfileState, send: (ProfileAction) -> Unit) {
    val person = profile.person
    val id = person.id
    val offers = profile.offers
    BottomSheet(SheetSize.Small, person.name, { send(ProfileAction.Close) }, look = SheetTitle.Unseen) {
        Box(Modifier.fillMaxWidth()) {
            Box(Modifier.wider().height(Sizes.profileBanner).background(avatarGround(person.name)))
            Avatar(person, Sizes.avatarProfile, Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.profileBanner - Sizes.profileAvatarOverlap).border(Sizes.profileAvatarEdge, Colors.surface2, CircleShape).padding(Sizes.profileAvatarEdge))
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = Sizes.sheetRowPadding).padding(top = Sizes.chipGap), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
            Column(Modifier.semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(Sizes.textGapSmall)) {
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                    DillaText(person.name, Type.large, Modifier.weight(1f, fill = false), Colors.text, shorten = Shortening.Name)
                    val owner = Words.layoutProfileOwner()
                    if (profile.isOwner) Sign(Icons.owner, Sizes.serverSwitchIcon, Colors.warn, Modifier.semantics { spokenName = owner })
                    if (person.isBot) TagView(Tag.Bot)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                    val handle = "@${isolated(person.handle)}"
                    if (profile.relation == Relation.Left) DillaText("${Words.hNoLongerInServer(isolated(profile.server))} · $handle", Type.`interface`, color = Dilla.colors.textQuiet)
                    else {
                        val state = person.presence.word().takeIf { !person.isBot }
                        if (state != null) PresenceShape(person.presence)
                        DillaText(listOfNotNull(state, handle).joinToString(" · "), Type.`interface`, color = Dilla.colors.textQuiet)
                    }
                }
            }
            if (!profile.bio.isNullOrBlank()) DillaText(profile.bio, Type.interfaceLarge, color = Dilla.colors.textBody)
            if (profile.roles.isNotEmpty()) Roles(profile.roles, profile.moreRoles)
            val buttons = offers.filter { it in BUTTONS }
            if (buttons.isNotEmpty()) Row(Modifier.fillMaxWidth().padding(vertical = Sizes.chipGap), Arrangement.spacedBy(Sizes.chipGap)) {
                for (offer in buttons) when (offer) {
                    ProfileOffer.Message -> ActionButton(Icons.messages, Words.gMessage(), filled = true) { send(ProfileAction.Message(id)) }
                    ProfileOffer.Call -> ActionButton(Icons.call, Words.callStart()) { send(ProfileAction.Call(id)) }
                    else -> ActionButton(Icons.bellOff, if (profile.muted == true) Words.cUnmute() else Words.androidMute()) { send(ProfileAction.Mute(id, profile.muted != true)) }
                }
            }
        }
        for (offer in offers) when (offer) {
            ProfileOffer.SafetyNumber -> SettingsRow(Words.s46SafetyNumber(), { send(ProfileAction.SafetyNumber(id)) }, second = profile.trust.word())
            ProfileOffer.ReportAMessage -> SettingsRow(Words.h1ReportAMessage(), { send(ProfileAction.ReportAMessage(id)) }, second = Words.h1YouChooseOneOfName(isolated(person.name)), leadsOn = false)
            ProfileOffer.Block -> SettingsRow(Words.blockBlock(), { send(ProfileAction.Block(id)) }, danger = true, leadsOn = false)
            ProfileOffer.Unblock -> SettingsRow(Words.hUnblock(), { send(ProfileAction.Unblock(id)) }, leadsOn = false)
            else -> Unit
        }
    }
}
private val BUTTONS = setOf(ProfileOffer.Message, ProfileOffer.Call, ProfileOffer.Mute)

/** As wide as the sheet with its margins: the banner goes from edge to edge. */
private fun Modifier.wider(): Modifier = layout { measurable, room ->
    val side = Sizes.sheetPaddingHorizontal.roundToPx()
    val inside = measurable.measure(room.copy(minWidth = room.maxWidth + side * 2, maxWidth = room.maxWidth + side * 2))
    layout(room.maxWidth, inside.height) { inside.place(-side, 0) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Roles(roles: List<Role>, more: Int) = FlowRow(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
    for (role in roles) RoleChip(role.name, role.shown())
    if (more > 0) RoleChip("+$more", Dilla.colors.decoration)
}

@Composable
private fun RoleChip(name: String, color: Color) = Row(
    Modifier.heightIn(min = Sizes.profileRole).border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.profileRole / 2)).padding(horizontal = Sizes.chipGap),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    Box(Modifier.padding(start = 1.dp).heightIn(min = Sizes.memberStatusDot).background(color, CircleShape).padding(Sizes.memberStatusDot / 2))
    DillaText(name, Type.extraSmall, color = Dilla.colors.textBody, maxLines = 1)
}

/** The colour that the instance gave, or none. */
@Composable
private fun Role.shown(): Color = instanceColor(color) ?: Dilla.colors.decoration

@Composable
private fun androidx.compose.foundation.layout.RowScope.ActionButton(icon: Int, text: String, filled: Boolean = false, onClick: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    val ink = if (filled) Colors.inkOnAccent else Colors.text
    Column(
        Modifier.weight(1f).heightIn(min = Sizes.profileAction).then(if (filled) Modifier.background(Colors.accent, shape) else Modifier.border(1.dp, Dilla.colors.controlEdge, shape))
            .clickable(null, if (filled) Touch.filled(Sizes.radiusButton) else Touch.raised(Sizes.radiusButton), role = androidx.compose.ui.semantics.Role.Button, onClick = onClick).padding(Sizes.chipGap),
        Arrangement.spacedBy(Sizes.textGapSmall, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Sign(icon, Sizes.serverSwitchIcon, ink)
        DillaText(text, Type.extraSmall.copy(weight = SEMI_BOLD), color = ink, align = TextAlign.Center)
    }
}

@Composable
private fun Trust?.word(): String? = when (this) {
    null -> null
    Trust.FirstSeen -> Words.privacyFirstSeenLabel()
    Trust.NotCompared -> Words.privacyStateNotCompared()
    Trust.Verified -> Words.privacyStateVerified()
    Trust.Changed -> Words.privacyStateChanged()
}

/** The status that the person shows to others. It lies over the page it was opened from. */
@Composable
fun StatusSheet(state: StatusState, send: (StatusAction) -> Unit) = BottomSheet(SheetSize.Small, Words.h1YourStatus(), { send(StatusAction.Close) }) {
    if (state.failed) DillaText(Words.presenceError(), Type.`interface`, Modifier.padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.chipGap), Colors.danger)
    for (choice in StatusChoice.entries) PickRow(
        choice.word(), state.chosen == choice, { send(StatusAction.Choose(choice)) }, inSheet = true,
        second = when (choice) { StatusChoice.DoNotDisturb -> Words.h1NoNotificationReachesThisPhone(); StatusChoice.Invisible -> Words.h1YouLookOfflineToOthers(); else -> null },
    )
}

@Composable
private fun StatusChoice.word(): String = when (this) {
    StatusChoice.Online -> Words.presenceOnline()
    StatusChoice.Idle -> Words.presenceIdle()
    StatusChoice.DoNotDisturb -> Words.presenceDnd()
    StatusChoice.Invisible -> Words.presenceInvisible()
}

/** About a direct message with one person. To report a message one holds it: there is no other way here. */
@Composable
fun DmInfoScreen(state: DmInfoState, send: (DmInfoAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    val person = state.person
    val handle = "@${isolated(person.handle)}"
    chat.dilla.components.PhoneHeader(person.name, { send(DmInfoAction.Back) }, about = handle)
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
        Column(Modifier.fillMaxWidth().padding(Sizes.marginRow).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.textGapSmall), Alignment.CenterHorizontally) {
            Box {
                Avatar(person, Sizes.avatarProfile)
                StatusDot(person.presence, Sizes.avatarMember / 2 + Sizes.statusDotEdge * 2, Modifier.align(Alignment.BottomEnd))
            }
            DillaText(person.name, Type.large, Modifier.padding(top = Sizes.chipGap), Colors.text, TextAlign.Center, Shortening.Name)
            val status = state.status?.takeIf { it.isNotBlank() }?.let { "“${isolated(it)}”" }
            DillaText(listOfNotNull(handle, person.presence.word(), status).joinToString(" · "), Type.`interface`, color = Dilla.colors.textQuiet, align = TextAlign.Center)
        }
        SettingsRow(Words.callStart(), { send(DmInfoAction.Call) })
        SettingsRow(if (state.muted) Words.cUnmute() else Words.androidMute(), { send(DmInfoAction.Mute) })
        SettingsRow(Words.c2Notify(), { send(DmInfoAction.Notify) }, hint = state.notify.word())
        GroupLabel(Words.g3History())
        val history = state.history
        SwitchRow(
            Words.historyDmOptIn(), history != HistorySharing.Off, { send(DmInfoAction.ShareHistory(it)) },
            second = if (history is HistorySharing.OnForYou) "${Words.g3OnForYouNotYet(isolated(history.waitingFor))} ${Words.historyDmOptInHint()}" else Words.historyDmOptInHint(),
        )
        GroupLabel(Words.g3Safety())
        SettingsRow(Words.s46SafetyNumber(), { send(DmInfoAction.SafetyNumber) }, hint = state.trust.word())
        if (state.blocked) SettingsRow(Words.hUnblock(), { send(DmInfoAction.Unblock) }, leadsOn = false)
        else SettingsRow(Words.blockBlock(), { send(DmInfoAction.Block) }, danger = true, leadsOn = false)
        DillaText(Words.g3ToReportSomethingPressAnd(), Type.`interface`, Modifier.padding(Sizes.marginRow), Dilla.colors.textQuiet)
    }
}

@Composable
private fun NotifyChoice?.word(): String = when (this) {
    null -> Words.notifyChannelDefault()
    NotifyChoice.All -> Words.c2AllMessages()
    NotifyChoice.Mentions -> Words.c2MentionsOnly()
    NotifyChoice.Nothing -> Words.c2Nothing()
}

/**
 * Over the conversation where a message was held: what is sent and who reads it, then what became of it. [now]: the message as the conversation has it now, with its newest words;
 * null where it has not loaded it. Removed while it is asked, it says so at once, and none of its words stay.
 */
@Composable
fun ReportSheet(state: ReportState, now: MessageRow?, send: (ReportAction) -> Unit) {
    val isGone = now?.body is MessageBody.Deleted
    val message = if (isGone) null else now ?: state.message
    val name = isolated(state.author.name)
    val instance = isolated(state.instance)
    val close = { send(ReportAction.Close) }
    val block = { send(ReportAction.Block(state.author.id)) }
    when (val step = if (isGone && (state.step == ReportStep.Asking || state.step == ReportStep.Sending)) ReportStep.Deleted(blocked = state.author.isBlocked) else state.step) {
        ReportStep.Asking, ReportStep.Sending -> BottomSheet(SheetSize.Small, Words.dEAReportThisMessage(), close) {
            Column(Modifier.padding(horizontal = Sizes.sheetRowPadding), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
                Label(Words.h2H3ReportWhatIsSent())
                if (message != null) Quoted(message, state.channel)
                DillaText(Words.h2H3ReportThisOneMessageAsTor(name, isolated(state.channel)), Type.`interface`, color = Dilla.colors.textBody)
                Label(Words.h2H3ReportWhoReadsIt())
                DillaText(Words.h2H3ReportThePeopleWhoRunInstance(instance, isolated(state.server), name), Type.`interface`, color = Dilla.colors.textBody)
                DillaText(Words.h2H3ReportSendingOpensThisOneMessage(), Type.`interface`, color = Dilla.colors.textQuiet)
            }
            SwitchRow(Words.h2H3ReportAlsoBlockName(name), state.alsoBlock, { send(ReportAction.AlsoBlock(it)) }, second = Words.h2H3ReportNameSMessagesFoldAway(name), enabled = step == ReportStep.Asking)
            Column(Modifier.padding(horizontal = Sizes.sheetRowPadding).padding(top = Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.chipGap)) {
                if (step == ReportStep.Sending) Sending()
                else DillaButton(if (state.alsoBlock) Words.h2H3ReportSendReportAndBlockName(name) else Words.h2H3ReportSendReport(), { send(ReportAction.Send(state.id, state.alsoBlock)) })
                TextButton(Words.adminCancel(), close, Modifier.fillMaxWidth(), quiet = true)
            }
        }
        is ReportStep.Sent -> Result(Words.h2H3ReportReportSent(), Words.h2H3ReportThePeopleWhoRunCan(instance), close) {
            if (step.blocked) {
                val blocked = Words.blockBlocked(name)
                DillaText("$blocked ${Words.h2H3ReportInAVoiceChannelYou(name)}", Type.`interface`, color = Dilla.colors.textBody, marks = { listOf(AnnotatedString.Range(SpanStyle(fontWeight = FontWeight.Bold), 0, blocked.length)) })
            }
            DillaButton(Words.shellModerationDone(), close)
        }
        is ReportStep.Deleted -> Result(Words.h2H3ReportThisMessageWasDeleted(), Words.h2H3ReportItWasDeletedWhileYou(), close) {
            if (!step.blocked) DillaButton(Words.dEABlockName(name), block, kind = ButtonKind.Secondary)
            DillaButton(Words.shellLightboxClose(), close)
        }
        is ReportStep.Refused -> Result(Words.h2H3ReportTheReportWasNotAccepted(), Words.h2H3ReportInstanceRefusedItCodeTry(instance, step.code), close) {
            DillaButton(Words.j1TryAgain(), { send(ReportAction.TryAgain) })
        }
        ReportStep.Offline -> Result(Words.h2H3ReportNotSentNoConnection(), Words.h2H3ReportTheReportWasNotSent(), close) {
            DillaButton(Words.j1TryAgain(), { send(ReportAction.TryAgain) })
        }
        is ReportStep.TooLate -> Result(Words.h2TooLateThisMessageCanNoLonger(), Words.h2TooLateInstanceNoLongerHoldsIt(instance), close) {
            if (!step.blocked) {
                DillaText(Words.h2TooLateYouCanStillBlockName(name), Type.`interface`, color = Colors.text)
                DillaButton(Words.dEABlockName(name), block)
            }
            TextButton(Words.shellLightboxClose(), close, Modifier.fillMaxWidth(), quiet = true)
            DillaText(Words.h2TooLateBlockedPeopleCantRingYou(), Type.extraSmall, Modifier.lineAbove(Dilla.colors.hairline).padding(top = Sizes.rowPreviewGap), Dilla.colors.textQuiet)
        }
    }
}

/** What became of a report: a title, what it means, and what can be done now. */
@Composable
private fun Result(title: String, text: String, onClose: () -> Unit, after: @Composable () -> Unit) = BottomSheet(SheetSize.Small, title, onClose) {
    Column(Modifier.padding(horizontal = Sizes.sheetRowPadding), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
        DillaText(text, Type.`interface`, Modifier.liveText(), Dilla.colors.textBody)
        after()
    }
}
/** The step that it came to is told, as the sheet changes under the person. */
private fun Modifier.liveText(): Modifier = semantics { liveRegion = LiveRegionMode.Polite }

@Composable
private fun Label(text: String) = DillaText(text, Type.micro.copy(weight = Type.body.weight), Modifier.padding(top = Sizes.chipGap).semantics { heading() }, Dilla.colors.textQuiet)

/** The message as it is sent: who, when, where, and its words. */
@Composable
private fun Quoted(message: MessageRow, channel: String) = Column(
    Modifier.fillMaxWidth().border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton)).padding(Sizes.fieldPadding).semantics(mergeDescendants = true) {},
    Arrangement.spacedBy(Sizes.textGapSmall),
) {
    Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
        Avatar(message.author, Sizes.avatarMessage)
        DillaText(message.author.name, Type.interfaceLarge.copy(weight = SEMI_BOLD), Modifier.weight(1f, fill = false), Colors.text, shorten = Shortening.Name, maxLines = 1)
        DillaText("${message.time} · #${isolated(channel)}", Type.extraSmall, color = Dilla.colors.textQuiet)
    }
    message.body.excerpt(message.opened, message.holds)?.let { DillaText(it.words(), Type.interfaceLarge, color = Colors.text) }
}

@Composable
private fun Sending() = Row(
    Modifier.fillMaxWidth().heightIn(min = Sizes.button).border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton)).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
    Arrangement.spacedBy(Sizes.buttonGap, Alignment.CenterHorizontally), Alignment.CenterVertically,
) {
    Spinner()
    DillaText(Words.h2H3ReportSending(), Type.row.copy(weight = SEMI_BOLD), color = Colors.textStrong)
}

/** Twelve blocks to compare by eye, and the tick before it can be marked. Four in a row at every size of the text. */
@Composable
fun CompareScreen(state: CompareState, send: (CompareAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    val person = state.person
    chat.dilla.components.PhoneHeader(Words.s46SafetyNumber(), { send(CompareAction.Back) }, about = "${isolated(person.name)} · @${isolated(person.handle)}")
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
        DillaText(Words.s46MiraSeesTheSame12(isolated(person.name)), Type.interfaceLarge, color = Dilla.colors.textBody)
        Column(
            Modifier.fillMaxWidth().border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton)).padding(vertical = Sizes.safetyNumberPaddingVertical, horizontal = Sizes.safetyNumberPaddingHorizontal),
            Arrangement.spacedBy(Sizes.safetyNumberLineGap),
        ) {
            for (row in state.blocks.chunked(IN_A_ROW)) Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.safetyNumberBlockGap)) {
                // With the largest letters the key's own would not leave room for four: they take those of the interface, which grow a little less.
                for (block in row) DillaText(block, if (Dilla.look.stacks) Type.interfaceLarge.copy(weight = SEMI_BOLD) else Type.key, Modifier.weight(1f), Colors.text, TextAlign.Center, maxLines = 1)
            }
        }
        DillaButton(Words.privacyCopy(), { send(CompareAction.Copy(state.blocks.joinToString(" "))) }, kind = ButtonKind.Secondary)
    }
    Column(Modifier.padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap)) {
        // A tick belongs to the key it was given for, and without twelve blocks there is nothing to tick.
        CheckRow(Words.privacyConfirm(), state.ticked == state.key, { send(CompareAction.Tick(if (it) state.key else null)) }, inForm = true, enabled = state.blocks.size == CompareState.BLOCKS)
        DillaButton(Words.privacyVerify(), { send(CompareAction.Verify(state.key)) }, enabled = state.canVerify)
    }
}
private const val IN_A_ROW = 4

