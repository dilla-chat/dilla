package chat.dilla.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.ActionSheet
import chat.dilla.components.BottomSheet
import chat.dilla.components.FieldError
import chat.dilla.components.PickRow
import chat.dilla.components.Question
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetLine
import chat.dilla.components.SheetSize
import chat.dilla.components.SheetTitle
import chat.dilla.components.didNotWork
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.model.NotifyChoice

/** What was asked for by holding something, and the questions that follow. */
@Composable
internal fun HomeSheetView(sheet: HomeSheet, send: (HomeAction) -> Unit) {
    val close = { send(HomeAction.CloseSheet) }
    when (sheet) {
        is HomeSheet.Channel -> ActionSheet(Words.s413ChannelActions(), listOfNotNull(
            SheetAction(Words.shellChannelsMarkRead()) { send(HomeAction.MarkRead(sheet.id)) }.takeIf { sheet.isUnread },
            SheetAction(if (sheet.muted) Words.cUnmute() else Words.androidMute()) { send(HomeAction.Mute(sheet.id, !sheet.muted)) },
            SheetAction(Words.c2Notify(), hint = sheet.notify.word(), leadsOn = true) { send(HomeAction.AskNotify(sheet.id)) },
            SheetAction(Words.shellPinsOpen()) { send(HomeAction.OpenPins(sheet.id)) },
            SheetAction(Words.messagesLinkCopy()) { send(HomeAction.CopyLink(sheet.id)) },
        ), close, above = { About(sheet.name, sheet.server) })
        is HomeSheet.Server -> ActionSheet(Words.createActions(), listOfNotNull(
            SheetAction(Words.shellChannelsMarkRead()) { send(HomeAction.MarkRead(sheet.id)) }.takeIf { sheet.isUnread },
            SheetAction(if (sheet.muted) Words.cUnmute() else Words.signalSettingsMenuMuteServer()) { send(HomeAction.Mute(sheet.id, !sheet.muted)) },
            SheetAction(Words.c2Notify(), leadsOn = true) { send(HomeAction.AskNotify(sheet.id)) },
            if (sheet.isOwner) null else SheetAction(
                Words.settingsRedesignDangerLeave(isolated(sheet.name)), second = if (sheet.reachable) Words.settingsRedesignDangerLeaveHint() else Words.c3CantBeReached(), danger = true, enabled = sheet.reachable,
            ) { send(HomeAction.AskLeave(sheet.id)) },
        ), close, above = { About(sheet.name, server = null) }, below = if (sheet.isOwner) ({ YouOwn(sheet.name) }) else null)
        is HomeSheet.Notify -> NotifySheet(sheet.state, sheet.failed, { send(HomeAction.Notify(sheet.id, it)) }, close)
        is HomeSheet.Leave -> LeaveSheet(sheet.state, { send(HomeAction.Leave(sheet.id)) }, close)
        is HomeSheet.RemoveInstance -> RemoveSheet(sheet.instance.shown, sheet.state, { send(HomeAction.RemoveInstance(sheet.instance)) }, close)
    }
}

/** What the sheet is about: a channel in its [server], or a server alone. */
@Composable
internal fun About(name: String, server: String?) {
    val said = listOfNotNull(name, server).joinToString(" · ") { isolated(it) }
    Row(Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.chipGap, end = Sizes.sheetRowPadding, bottom = Sizes.fieldGap).semantics(mergeDescendants = true) { spokenName = said }) {
        val label = Type.`interface`
        DillaText(if (server == null) name else "# $name", label.copy(weight = SEMI_BOLD), Modifier.unspoken(), Colors.textStrong)
        if (server != null) DillaText(" · $server", label, Modifier.unspoken(), Dilla.colors.textQuiet)
    }
}

/** The value of the row that leads to the choice. */
@Composable
internal fun NotifyChoice?.word(): String = when (this) {
    null -> Words.notifyChannelDefault()
    NotifyChoice.All -> Words.c2AllMessages()
    NotifyChoice.Mentions -> Words.c2MentionsOnly()
    NotifyChoice.Nothing -> Words.c2Nothing()
}

/** It stays open after a choice, so that a person sees what was chosen. */
@Composable
internal fun NotifySheet(state: NotifyChoiceState, failed: String?, onChoose: (NotifyChoice?) -> Unit, onClose: () -> Unit) = BottomSheet(SheetSize.Small, Words.c2Notify(), onClose, look = SheetTitle.Unseen) {
    val name = when (state) { is NotifyChoiceState.Channel -> state.name; is NotifyChoiceState.Server -> state.name; is NotifyChoiceState.Conversation -> state.title }
    val drawn = if (state is NotifyChoiceState.Channel) "# $name" else name
    DillaText(drawn, Type.large, Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.chipGap, end = Sizes.sheetRowPadding, bottom = Sizes.fieldGap).semantics { spokenName = plain(name); heading() }, Colors.text)
    if (failed != null) FieldError(didNotWork(failed) { Words.settingsErrorOther(it) }, Modifier.padding(start = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding, bottom = Sizes.fieldGap))
    if (state is NotifyChoiceState.Channel) {
        val server = isolated(state.server)
        val asServer = when (state.serverChoice) {
            NotifyChoice.All -> Words.c2ServerIsSetToAll(server)
            NotifyChoice.Mentions -> Words.c2MidgardCrewIsSetTo(server)
            NotifyChoice.Nothing -> Words.c2ServerIsSetToNothing(server)
        }
        PickRow(Words.signalSettingsMenuNotifyDefault(), state.choice == null, { onChoose(null) }, second = asServer, inSheet = true)
    }
    // What the phone's own setting says, in the words of the choices.
    if (state is NotifyChoiceState.Conversation) PickRow(Words.signalSettingsMenuNotifyDefault(), state.choice == null, { onChoose(null) }, second = state.phoneChoice.word(), inSheet = true)
    PickRow(Words.signalSettingsMenuNotifyAll(), state.choice == NotifyChoice.All, { onChoose(NotifyChoice.All) }, inSheet = true)
    PickRow(Words.signalSettingsMenuNotifyMentions(), state.choice == NotifyChoice.Mentions, { onChoose(NotifyChoice.Mentions) }, inSheet = true)
    PickRow(Words.signalSettingsMenuNotifyNothing(), state.choice == NotifyChoice.Nothing, { onChoose(NotifyChoice.Nothing) }, inSheet = true)
}

@Composable
private fun whatAnOwnerDoes() = "${Words.c2HandItToAnotherMember()} ${Words.c2BothAreDoneInThe()}"

/** In the place of leaving. The two sentences are one stop, and nothing to press. */
@Composable
private fun YouOwn(server: String) = SheetLine(Sizes.sheetAction, Sizes.settingsRowGap, Modifier.semantics(mergeDescendants = true) {}) {
    Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
        DillaText(Words.c2YouOwnServer(isolated(server)), Type.interfaceLarge, color = Colors.text)
        DillaText(whatAnOwnerDoes(), Type.`interface`, color = Dilla.colors.textQuiet)
    }
}

@Composable
private fun RemoveSheet(host: String, state: RemoveState, onRemove: () -> Unit, onClose: () -> Unit) = Question(
    Words.c3RemoveThisInstance(), Words.c3WhatThisPhoneHolds(isolated(host)),
    SheetAction(if (state == RemoveState.Removing) Words.factorSettingsRemoveBusy() else Words.c3Remove(), danger = true, onClick = onRemove), SheetAction(Words.adminCancel(), onClick = onClose), onClose,
    busy = state == RemoveState.Removing,
    wrong = when (state) {
        RemoveState.Asked, RemoveState.Removing -> null
        RemoveState.KeyKept -> Words.c3KeyWasNotDeleted(isolated(host))
        RemoveState.Unfinished -> Words.c3RemovalIsNotFinished()
    },
)

/** One question for all of it: another sheet in its place would take a reader away from where they are. */
@Composable
private fun LeaveSheet(state: LeaveState, onLeave: () -> Unit, onClose: () -> Unit) {
    val server = isolated(state.server)
    val isOwner = state is LeaveState.Owner
    val noAnswer = state is LeaveState.NoAnswer
    val leave = if (noAnswer) Words.j1TryAgain() else if (state is LeaveState.Leaving) Words.cLeaving() else Words.androidLeave()
    Question(
        if (isOwner) Words.c2YouOwnServer(server) else Words.adminLeaveTitle(server), if (isOwner) whatAnOwnerDoes() else if (noAnswer) Words.c2NoAnswerYet() else Words.adminLeaveBody(server),
        if (isOwner) SheetAction(Words.i1Ok(), onClick = onClose) else SheetAction(leave, danger = !noAnswer, onClick = onLeave),
        if (isOwner) null else SheetAction(if (noAnswer) Words.shellLightboxClose() else Words.adminCancel(), onClick = onClose), onClose,
        busy = state is LeaveState.Leaving, wrong = (state as? LeaveState.Failed)?.let { didNotWork(it.code) { code -> Words.adminLeaveErrorOther(code) } }, tells = noAnswer,
    )
}
