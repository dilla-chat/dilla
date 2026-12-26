package chat.dilla.home

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.BannerBlock
import chat.dilla.components.CategoryRow
import chat.dilla.components.ChannelRow
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.HomeHeader
import chat.dilla.components.TabBar
import chat.dilla.components.VoiceRow
import chat.dilla.components.stacks
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.Motion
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
            HomeRows.Loading -> LoadingRows()
            HomeRows.Failed -> Unit
            is HomeRows.Ready -> Rows(rows.rows, isCurrent = state.connection == null, send)
        }
    }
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

/** Where the channels will stand. The header says in words that they are on their way. */
@Composable
private fun LoadingRows() {
    val sweep = Dilla.time(Motion.loadingSweep)
    val light = if (sweep == 0) STILL else rememberInfiniteTransition(label = "loading").animateFloat(1f, DIMMED, infiniteRepeatable(tween(sweep / 2, easing = LinearEasing), RepeatMode.Reverse), label = "light")
    Column(Modifier.padding(top = Sizes.listPadding).graphicsLayer { alpha = light.value }) {
        for ((name, preview) in SKELETON) Column(Modifier.fillMaxWidth().height(Sizes.skeletonRow).padding(horizontal = Sizes.marginRow), Arrangement.spacedBy(Sizes.skeletonLineGap, Alignment.CenterVertically)) {
            Box(Modifier.fillMaxWidth(name).height(Sizes.skeletonNameHeight).background(Colors.surfaceHigh, RoundedCornerShape(Sizes.radiusTag)))
            Box(Modifier.fillMaxWidth(preview).height(Sizes.skeletonTextHeight).background(Colors.surface2, RoundedCornerShape(Sizes.radiusTag)))
        }
    }
}
private val STILL = mutableStateOf(1f)
private const val DIMMED = 0.5f
/** How much of the width a name and a preview take, as drawn. */
private val SKELETON = listOf(0.62f to 0.52f, 0.44f to 0.70f, 0.78f to 0.38f, 0.52f to 0.58f, 0.70f to 0.48f, 0.38f to 0.62f, 0.58f to 0.44f, 0.48f to 0.78f)
