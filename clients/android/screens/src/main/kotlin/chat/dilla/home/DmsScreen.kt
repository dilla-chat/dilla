package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.ActionSheet
import chat.dilla.components.BannerBlock
import chat.dilla.components.CallBarView
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.DmRowView
import chat.dilla.components.EmptyPage
import chat.dilla.components.HeaderAction
import chat.dilla.components.LoadingRows
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.TabBar
import chat.dilla.components.TabHeader
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rememberStill
import chat.dilla.components.rows
import chat.dilla.design.Colors
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable

/** The conversations with people and groups. */
@Composable
fun DmsScreen(state: DmsState, send: (DmsAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { DmSheetView(sheet, send) } }) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        if (state.connection != null) ConnectionLineView(state.connection)
        val count = (state.rows as? Loadable.Ready)?.value?.once { it.id.key }?.rows?.size
        TabHeader(
            Words.g5DirectMessages(), Type.serverName,
            below = when {
                state.rows == Loadable.Loading -> Words.g1LoadingConversations()
                count == null -> null
                state.online == 0 -> Words.shellDmsCount(count)
                else -> Words.g1MessagesNOnlineNConversations(state.online, count)
            },
            isLive = count != null && state.online > 0,
            actions = listOf(HeaderAction(Words.signalSettingsKeyboardSearch(), Icons.search) { send(DmsAction.Search) }, HeaderAction(Words.shellDmsNew(), Icons.compose) { send(DmsAction.New) }),
        )
        if (state.ownTrust != null) Column(Modifier.atMostHalf().verticalScroll(rememberScrollState())) { OwnTrustBanner(state.ownTrust, Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)) { send(DmsAction.OpenDevices) } }
        Conversations(state.rows, send)
        if (state.callBar != null) CallBarView(state.callBar, { send(DmsAction.OnCall(it)) })
        TabBar(TabsState(HomeTab.Messages, state.tabs)) { send(DmsAction.Tab(it)) }
    }
}

@Composable
private fun ColumnScope.Conversations(rows: Loadable<List<DmRow>>, send: (DmsAction) -> Unit) = Box(Modifier.weight(1f).clipToBounds().semantics { isTraversalGroup = true }) {
    when (rows) {
        Loadable.Loading -> LoadingRows(Modifier.padding(top = Sizes.listPadding), pictures = true)
        Loadable.Failed -> BannerBlock(
            BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(DmsAction.TryAgain) },
        )
        is Loadable.Ready -> if (rows.value.isEmpty()) CentredPage {
            EmptyPage(icon = null, Words.shellDmsEmpty(), Words.homeEmptyBody(), button = Words.shellDmsNew(), onButton = { send(DmsAction.New) })
        } else Rows(rows.value, send)
    }
}

@Composable
private fun Rows(rows: List<DmRow>, send: (DmsAction) -> Unit) {
    val still = rememberStill(remember(rows) { rows.once { it.id.key } })
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(still.rows.size), still.list, contentPadding = PaddingValues(vertical = Sizes.rowPreviewGap)) {
        rows(still) { at, row ->
            DmRowView(row, { send(DmsAction.Open(row.id)) }, { send(DmsAction.Actions(row.id)) }, { send(DmsAction.MarkRead(row.id)) }, Modifier.itemOfList(at))
        }
    }
}

@Composable
private fun DmSheetView(sheet: DmSheet, send: (DmsAction) -> Unit) {
    val close = { send(DmsAction.CloseSheet) }
    when (sheet) {
        is DmSheet.Actions -> ActionSheet(Words.s413ConversationActions(), listOfNotNull(
            SheetAction(Words.shellChannelsMarkRead()) { send(DmsAction.MarkRead(sheet.id)) }.takeIf { sheet.isUnread },
            SheetAction(if (sheet.muted) Words.cUnmute() else Words.androidMute()) { send(DmsAction.Mute(sheet.id, !sheet.muted)) },
            SheetAction(Words.c2Notify(), hint = sheet.notify.word(), leadsOn = true) { send(DmsAction.AskNotify(sheet.id)) },
        ), close, above = { About(sheet.title, server = null) })
        is DmSheet.Notify -> NotifySheet(sheet.state, sheet.failed, { send(DmsAction.Notify(sheet.id, it)) }, close)
    }
}
