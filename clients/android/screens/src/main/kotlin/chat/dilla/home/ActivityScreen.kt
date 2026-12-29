package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import chat.dilla.components.ActivityEntry
import chat.dilla.components.ActivityGone
import chat.dilla.components.BannerBlock
import chat.dilla.components.CallBarView
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.EmptyPage
import chat.dilla.components.GroupLabel
import chat.dilla.components.LoadingRows
import chat.dilla.components.TabBar
import chat.dilla.components.TabHeader
import chat.dilla.components.TextButton
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rememberStill
import chat.dilla.design.Colors
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable

/** Mentions, direct messages that are not read, and missed calls. */
@Composable
fun ActivityScreen(state: ActivityState, send: (ActivityAction) -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        if (state.connection != null) ConnectionLineView(state.connection)
        TabHeader(Words.activityTitle(), Type.heading, Words.g4ActivityMentionsUnreadDirectMessagesAnd())
        Box(Modifier.weight(1f).clipToBounds().semantics { isTraversalGroup = true }) {
            when (val fresh = state.fresh) {
                Loadable.Loading -> Words.g4LoadingActivity().let { loading -> Box(Modifier.semantics(mergeDescendants = true) { spokenName = loading }) { LoadingRows(Modifier.padding(top = Sizes.listPadding), pictures = true) } }
                Loadable.Failed -> BannerBlock(
                    BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(ActivityAction.TryAgain) },
                )
                is Loadable.Ready -> if (fresh.value.isEmpty() && state.earlier.isEmpty() && state.older == Older.None) CentredPage {
                    EmptyPage(Icons.bell, Words.activityEmptyTitle(), Words.g4MentionsDirectMessagesAndMissed())
                } else Rows(fresh.value, state.earlier, state.older, send)
            }
        }
        if (state.callBar != null) CallBarView(state.callBar, { send(ActivityAction.OnCall(it)) })
        TabBar(TabsState(HomeTab.Activity, state.tabs)) { send(ActivityAction.Tab(it)) }
    }

/** What there is one of in the list. */
private enum class Fixed { New, Earlier, Older }

/** What stands in the list, from the top down. */
private sealed interface Line {
    val key: String

    /** [new]: how many are new, or null over the earlier ones. */
    data class Label(val new: Int?) : Line { override val key get() = (if (new == null) Fixed.Earlier else Fixed.New).name }
    /** [at]: which row of all of them. */
    data class Row(val row: ActivityRow, val isNew: Boolean, val at: Int) : Line { override val key get() = row.id.key }
    data class More(val isLoading: Boolean) : Line { override val key get() = Fixed.Older.name }
}

@Composable
private fun Rows(new: List<ActivityRow>, old: List<ActivityRow>, older: Older, send: (ActivityAction) -> Unit) {
    // What is new is not among the earlier ones as well, and counts once.
    val fresh = new.once { it.id }
    val earlier = (fresh + old).once { it.id }.drop(fresh.size)
    val lines = buildList {
        if (fresh.isNotEmpty()) add(Line.Label(fresh.size))
        fresh.forEachIndexed { at, row -> add(Line.Row(row, isNew = true, at)) }
        if (earlier.isNotEmpty()) add(Line.Label(null))
        earlier.forEachIndexed { at, row -> add(Line.Row(row, isNew = false, fresh.size + at)) }
        if (older != Older.None) add(Line.More(older == Older.Loading))
    }
    // The label over them stays the first, so what is new is told from the rows.
    val still = rememberStill(lines) { it.key }
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(still.rows.count { it is Line.Row }), still.list) {
        items(still.rows, key = { it.key }, contentType = { it::class }) { line ->
            when (line) {
                is Line.Label -> GroupLabel(if (line.new == null) Words.g4ActivityEarlier() else Words.g4ActivityNewN(line.new))
                is Line.Row -> when (val row = line.row) {
                    is ActivityRow.Entry -> ActivityEntry(row, line.isNew, { send(ActivityAction.Open(row.id)) }, { send(ActivityAction.CallBack(row.id)) }, Modifier.itemOfList(line.at))
                    is ActivityRow.Gone -> ActivityGone(row, line.isNew, { send(ActivityAction.Dismiss(row.id)) }, Modifier.itemOfList(line.at))
                }
                is Line.More -> TextButton(Words.g4ActivityShowOlder(), { send(ActivityAction.ShowOlder) }, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowPreviewGap), enabled = !line.isLoading, align = TextAlign.Start)
            }
        }
    }
}
