package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.key.key
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.BannerBlock
import chat.dilla.components.CallBarView
import chat.dilla.components.CategoryRow
import chat.dilla.components.ChannelRow
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.HomeHeader
import chat.dilla.components.LoadingRows
import chat.dilla.components.TabBar
import chat.dilla.components.VoiceRow
import chat.dilla.components.stacks
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.Sizes
import chat.dilla.design.Words
import chat.dilla.model.BannerKind

/** The channels of one server. */
@Composable
fun HomeScreen(state: HomeState, send: (HomeAction) -> Unit) = Column(
    Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)),
) {
    if (state.connection != null) ConnectionLineView(state.connection)
    HomeHeader(state.server, loading = state.rows == HomeRows.Loading, onServers = { send(HomeAction.OpenServers) }, onSearch = { send(HomeAction.Search) })
    val banner = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    // One banner at a time: a notice says why the list did not come.
    val failed = state.rows == HomeRows.Failed
    if (state.notice != null || failed) BannerBlock(
        state.notice?.kind ?: BannerKind.Error, state.notice?.words() ?: Words.shellBannerUnreachable(), banner,
        button = Words.j1TryAgain().takeIf { failed }, onButton = { send(HomeAction.TryAgain) },
    )
    Box(Modifier.weight(1f).clipToBounds().semantics { isTraversalGroup = true }) {
        when (val rows = state.rows) {
            HomeRows.Loading -> LoadingRows(Modifier.padding(top = Sizes.listPadding))
            HomeRows.Failed -> Unit
            is HomeRows.Ready -> Rows(rows.rows, isCurrent = state.connection == null, send)
        }
    }
    if (state.callBar != null) CallBarView(state.callBar, { send(HomeAction.OnCall(it)) })
    TabBar(TabsState(HomeTab.Home, state.tabs)) { send(HomeAction.Tab(it)) }
}

@Composable
private fun HomeNotice.words(): String = when (this) {
    HomeNotice.AppTooOld -> Words.shellBannerClientTooOld()
    HomeNotice.InstanceTooOld -> Words.shellBannerInstanceTooOld()
}

@Composable
private fun Rows(rows: List<HomeRow>, isCurrent: Boolean, send: (HomeAction) -> Unit) {
    // With large text the rows go from edge to edge, and lines part them.
    val sides = if (Dilla.look.stacks) PaddingValues() else PaddingValues(Sizes.listPadding)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = sides) {
        items(rows, key = { it.id }, contentType = { it::class }) { row ->
            when (row) {
                is HomeRow.Channel -> ChannelRow(row, { send(HomeAction.OpenChannel(row.id)) }, { send(HomeAction.ChannelActions(row.id)) }, { send(HomeAction.MarkRead(row.id)) })
                is HomeRow.Voice -> VoiceRow(row, isCurrent, { send(HomeAction.OpenVoice(row.id)) }, { send(HomeAction.ChannelActions(row.id)) })
                is HomeRow.Category -> CategoryRow(row, { send(HomeAction.ToggleCategory(row.id)) })
            }
        }
    }
}
