package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.key.key
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.components.BannerBlock
import chat.dilla.components.CallBarView
import chat.dilla.components.CategoryRow
import chat.dilla.components.CentredPage
import chat.dilla.components.ChannelRow
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.DillaButton
import chat.dilla.components.FloatingPicture
import chat.dilla.components.HomeHeader
import chat.dilla.components.LoadingRows
import chat.dilla.components.NoticeLine
import chat.dilla.components.Restoring
import chat.dilla.components.SheetOver
import chat.dilla.components.TabBar
import chat.dilla.components.VoiceRow
import chat.dilla.components.WarningCard
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.placeOf
import chat.dilla.components.rows
import chat.dilla.components.stacks
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.model.BannerKind
import chat.dilla.model.OwnTrust
import chat.dilla.model.StageTileState

/** The channels of one server, under its header the list of the others, and over it all the sheets. */
@Composable
fun HomeScreen(state: HomeState, send: (HomeAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { HomeSheetView(sheet, send) } }) {
    val isOpen = state.servers != null
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        if (state.connection != null) ConnectionLineView(state.connection)
        HomeHeader(
            state.server, loading = state.rows == HomeRows.Loading, failed = state.rows == HomeRows.Failed, onServers = { send(if (isOpen) HomeAction.CloseServers else HomeAction.OpenServers) }, onSearch = { send(HomeAction.Search) }.takeUnless { isOpen },
            isOpen = isOpen, account = (state.rows as? HomeRows.NoServer)?.run { placeOf(instance, handle) },
        )
        Box(Modifier.weight(1f)) {
            Column(if (isOpen) Modifier.clearAndSetSemantics {} else Modifier) { Channels(state, send) }
            if (state.servers != null) ServerMenu(state.servers, isInFront = state.sheet == null, send)
        }
    }
}

@Composable
private fun ColumnScope.Channels(state: HomeState, send: (HomeAction) -> Unit) {
    val banner = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    val history = Modifier.padding(start = Sizes.marginBanner, top = Sizes.listPadding, end = Sizes.marginBanner)
    // One banner at a time, the more severe one: a notice says why the list did not come.
    val failed = state.rows == HomeRows.Failed
    if (state.notice != null || failed) BannerBlock(
        state.notice?.kind ?: BannerKind.Error, state.notice?.words() ?: Words.shellBannerUnreachable(), banner,
        button = Words.j1TryAgain().takeIf { failed }, onButton = { send(HomeAction.TryAgain) },
    ) else if (state.ownTrust != null) Column(Modifier.atMostHalf().verticalScroll(rememberScrollState())) { OwnTrustBanner(state.ownTrust, banner) { send(HomeAction.OpenDevices) } }
    else if (state.removedFrom != null || state.lostChannel != null) BannerBlock(BannerKind.News, state.removedFrom?.let { Words.removedNotice(isolated(it)) } ?: Words.cYouCanNoLongerSee(isolated(state.lostChannel.orEmpty())), banner, button = Words.shellBannerDismiss(), onButton = { send(HomeAction.CloseRemoved) })
    // At most half of the page, as the banners: with the largest letters the list keeps its room.
    if (state.hasGaps) Column(Modifier.atMostHalf().verticalScroll(rememberScrollState())) { WarningCard(Words.restoreGaps(), Words.b3YouCanUseDillaAs(), { send(HomeAction.CloseHistory) }, history) }
    // R5-4-no-archive: news, not a warning, so without the yellow edge.
    else if (state.noArchive) Column(Modifier.atMostHalf().verticalScroll(rememberScrollState())) {
        WarningCard(Words.a4RestoreNoHistoryBackupWasFound(), Words.a4RestoreThisPhoneHasYourMessages(), { send(HomeAction.CloseHistory) }, history, warns = false)
    }
    else if (state.restored != null) Restoring(state.restored, history, short = true)
    Box(Modifier.weight(1f).clipToBounds().semantics { isTraversalGroup = true }) {
        when (val rows = state.rows) {
            HomeRows.Loading -> LoadingRows(Modifier.padding(top = Sizes.listPadding))
            HomeRows.Failed -> Unit
            is HomeRows.NoServer -> NoServer { send(HomeAction.JoinServer) }
            // Another server begins at its top, and not where the last one was left.
            is HomeRows.Ready -> key(state.server?.id) { Rows(rows.rows, isCurrent = state.connection == null, send, below = if (state.small != null) Sizes.floatingPictureHeight + Sizes.floatingPictureMargin * 2 else 0.dp) }
        }
        // What is watched, small, over the list: never over the call's bar or the tabs, which come after this box.
        if (state.small != null) SmallPicture(state.small, send)
    }
    // What went wrong just now: a line above the call's bar and the tabs.
    if (state.line != null) NoticeLine(state.line, { send(HomeAction.DismissLine) })
    if (state.callBar != null) CallBarView(state.callBar, { send(HomeAction.OnCall(it)) })
    // Only a dropped connection is said to be one, and only there is Rejoin: an end the engine does not name is said neutrally, as the room says it.
    else if (state.callLost != null) BannerBlock(
        if (state.callLost.dropped) BannerKind.Warning else BannerKind.News,
        if (state.callLost.dropped) Words.j3YouAreNoLongerIn(isolated(state.callLost.room)) else Words.removedNotice(isolated(state.callLost.room)),
        Modifier.padding(start = Sizes.marginBanner, end = Sizes.marginBanner, bottom = Sizes.bannerMarginTop),
        button = Words.j3Rejoin().takeIf { state.callLost.dropped }, onButton = { send(HomeAction.Rejoin) },
    )
    TabBar(TabsState(HomeTab.Home, state.tabs)) { send(HomeAction.Tab(it)) }
}

@Composable
private fun NoServer(onJoin: () -> Unit) = CentredPage {
    Column(Modifier.fillMaxWidth().padding(horizontal = Sizes.emptyPadding, vertical = Sizes.listPadding), horizontalAlignment = Alignment.CenterHorizontally) {
        DillaText(Words.shellNoServerTitle(), Type.medium, Modifier.semantics { heading() }, Colors.text, TextAlign.Center)
        DillaText(Words.a4JoinOneWithAnInvite(), Type.interfaceLarge, Modifier.padding(top = Sizes.fieldGap), Dilla.colors.textQuiet, TextAlign.Center)
        DillaButton(Words.joinTitle(), onJoin, Modifier.padding(top = Sizes.formButtonTop))
        DillaText(Words.a4NewServerInTheDesktopApp(), Type.`interface`, Modifier.padding(top = Sizes.fieldBelow), Dilla.colors.textQuiet, TextAlign.Center)
    }
}

@Composable
private fun HomeNotice.words(): String = when (this) {
    HomeNotice.AppTooOld -> Words.shellBannerClientTooOld()
    HomeNotice.InstanceTooOld -> Words.shellBannerInstanceTooOld()
}

@Composable
private fun Rows(rows: List<HomeRow>, isCurrent: Boolean, send: (HomeAction) -> Unit, below: Dp = 0.dp) {
    val once = remember(rows) { rows.once { it.id.key } }
    // With large text the rows go from edge to edge, and lines part them.
    // The last rows can be brought out from under the small picture.
    val sides = if (Dilla.look.stacks) PaddingValues(bottom = below) else PaddingValues(start = Sizes.listPadding, top = Sizes.listPadding, end = Sizes.listPadding, bottom = Sizes.listPadding + below)
    LazyColumn(Modifier.fillMaxSize().listOfItems(once.rows.size), contentPadding = sides) {
        rows(once) { at, row ->
            val item = Modifier.itemOfList(at)
            when (row) {
                is HomeRow.Channel -> ChannelRow(row, { send(HomeAction.OpenChannel(row.id)) }, { send(HomeAction.ChannelActions(row.id)) }, { send(HomeAction.MarkRead(row.id)) }, item)
                is HomeRow.Voice -> VoiceRow(row, isCurrent, { send(HomeAction.OpenVoice(row.id)) }, { send(HomeAction.ChannelActions(row.id)) }, item)
                is HomeRow.Category -> CategoryRow(row, { send(HomeAction.ToggleCategory(row.id)) }, item)
            }
        }
    }
}

/** About the person's own account: until the device is removed, on Home and on Messages. It is long: with large letters it takes at most half of the room, and scrolls. */
@Composable
internal fun OwnTrustBanner(own: OwnTrust, modifier: Modifier, onOpen: () -> Unit) =
    BannerBlock(BannerKind.Warning, if (own == OwnTrust.UnknownDevice) Words.privacyOwnUnlisted() else Words.privacyOwnChanged(), modifier, button = Words.privacyOwnAction(), onButton = onOpen)

/** No higher than half of what is left below it: the rest stays for the list. */
internal fun Modifier.atMostHalf(): Modifier = layout { measurable, room ->
    val inside = measurable.measure(room.copy(minHeight = 0, maxHeight = room.maxHeight / HALF))
    layout(inside.width, inside.height) { inside.place(0, 0) }
}
private const val HALF = 2

/** As wide as the board has it where there is room; smaller where the list is low or narrow. */
@Composable
private fun BoxScope.SmallPicture(small: StageTileState, send: (HomeAction) -> Unit) = BoxWithConstraints(Modifier.matchParentSize().padding(Sizes.floatingPictureMargin)) {
    // At most half as wide as the list, and a third as high: a row is always whole above it somewhere as the list is scrolled.
    val width = minOf(Sizes.floatingPictureWidth, maxWidth / 2, maxHeight / 3 * (Sizes.floatingPictureWidth / Sizes.floatingPictureHeight))
    FloatingPicture(small, { send(HomeAction.OpenStage) }, { send(HomeAction.StopWatching) }, Modifier.align(Alignment.BottomEnd), width)
}

