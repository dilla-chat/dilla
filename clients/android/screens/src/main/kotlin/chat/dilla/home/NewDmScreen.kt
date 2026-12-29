package chat.dilla.home

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import chat.dilla.components.BannerBlock
import chat.dilla.components.CentredPage
import chat.dilla.components.DillaButton
import chat.dilla.components.EmptyPage
import chat.dilla.components.FieldError
import chat.dilla.components.LoadingRows
import chat.dilla.components.PersonPick
import chat.dilla.components.PhoneHeader
import chat.dilla.components.SearchField
import chat.dilla.components.didNotWork
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.stacks
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable
import kotlinx.coroutines.flow.first

/** Whom to write to: one opens a conversation, more of them a group. */
@Composable
fun NewDmScreen(state: NewDmState, send: (NewDmAction) -> Unit) = BoxWithConstraints(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    val rows = if (Dilla.look.stacks) LARGE_ROWS else ROWS
    val isLow = maxHeight < Sizes.memberRow * (if (state.failure == null) rows else rows + rows / 3)
    val people = state.people
    val nobody = people is Loadable.Ready && people.value.isEmpty() && state.query.isEmpty() && state.chosen == 0
    val hint = if (people == Loadable.Loading) Words.membersLoading() else Words.shellDmsNewBody().takeUnless { nobody || !state.hasServer }
    val inList = maxHeight < Sizes.memberRow * FEW_ROWS && people is Loadable.Ready
    Column {
        PhoneHeader(Words.shellDmsNew(), { send(NewDmAction.Back) }, sub = hint.takeUnless { inList })
        when {
            !state.hasServer -> CentredPage { EmptyPage(icon = null, Words.shellNoServerTitle(), Words.a4JoinOneWithAnInvite()) }
            nobody -> CentredPage { DillaText(Words.shellDmsAlone(), Type.interfaceLarge, Modifier.fillMaxWidth().padding(Sizes.emptyPadding), Dilla.colors.textQuiet, TextAlign.Center) }
            people == Loadable.Failed -> BannerBlock(
                BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(NewDmAction.TryAgain) },
            )
            people is Loadable.Ready -> People(state, remember(people) { people.value.once { it.person.id } }, hint.takeIf { inList }, isLow, send)
            else -> LoadingRows(Modifier.padding(top = Sizes.listPadding), pictures = true)
        }
    }
}

/**
 * The button stays under the list. Where that would leave no room for the rows, as beside a keyboard, it comes after them, and with even less the [hint] of the header before them.
 * The field stays at the top of the list either way, so that it keeps the keyboard.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ColumnScope.People(state: NewDmState, people: List<Pickable>, hint: String?, isLow: Boolean, send: (NewDmAction) -> Unit) {
    val list = rememberLazyListState()
    // The sentence can make the foot the last row of the list, or higher than it was. Whoever has pressed its button sees both. With large letters there may be no room for that:
    // then the sentence is seen from its beginning, as it says what a second try would do.
    LaunchedEffect(state.failure) {
        if (state.failure == null || !isLow) return@LaunchedEffect
        val last = snapshotFlow { list.layoutInfo.totalItemsCount }.first { it > people.size + 2 } - 1
        list.scrollToItem(last)
        // The field lies over the upper end of the list.
        list.scrollToItem(last, -(list.layoutInfo.visibleItemsInfo.firstOrNull { it.contentType == NewDmAction.Search::class }?.size ?: 0))
    }
    LazyColumn(Modifier.weight(1f).fillMaxWidth().listOfItems(people.size), list) {
        if (hint != null) item(key = "hint", contentType = NewDmAction.Back::class) { DillaText(hint, Type.extraSmall, Modifier.padding(start = Sizes.marginRow, top = Sizes.rowGap, end = Sizes.marginRow), Dilla.colors.textQuiet) }
        stickyHeader(key = "search", contentType = NewDmAction.Search::class) {
            Box(Modifier.background(Colors.ground).padding(start = Sizes.marginRow, top = Sizes.rowGap, end = Sizes.marginRow, bottom = Sizes.chipGap)) {
                SearchField(Words.g2SearchMembers(), state.query, { send(NewDmAction.Search(it)) })
            }
        }
        if (people.isEmpty()) item(key = "nobody", contentType = NewDmAction.TryAgain::class) {
            DillaText(Words.settingsRedesignMembersNoMatch(state.query), Type.interfaceLarge, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap).semantics { liveRegion = LiveRegionMode.Polite }, Dilla.colors.textQuiet)
        }
        itemsIndexed(people, key = { _, it -> it.person.id.key }, contentType = { _, _ -> Pickable::class }) { at, it ->
            PersonPick(it.person, it.picked, { on -> send(NewDmAction.Pick(it.person.id, on)) }, Modifier.itemOfList(at), enabled = !state.opening && (it.picked || !state.isFull))
        }
        if (isLow) {
            item(key = "about", contentType = NewDmState::class) { About(state) }
            item(key = "foot", contentType = NewDmAction.Start::class) { Start(state) { send(NewDmAction.Start) } }
        }
    }
    if (!isLow) { About(state); Start(state) { send(NewDmAction.Start) } }
}
/** So many rows high the page has to be, for the field, the foot and two of them; a sentence in the foot takes a third more. */
private const val ROWS = 7
private const val LARGE_ROWS = 10
/** On its side beside a keyboard: under this the list needs even the room of the line under the title. */
private const val FEW_ROWS = 5

@Composable
private fun About(state: NewDmState) = Column(Modifier.padding(start = Sizes.marginRow, top = Sizes.rowGap, end = Sizes.marginRow), Arrangement.spacedBy(Sizes.rowGap)) {
    if (state.hidesChosen) DillaText(Words.g1NPicked(state.chosen), Type.`interface`, color = Colors.textStrong)
    DillaText(Words.shellDmsGroupLimit(state.most), Type.`interface`, color = Dilla.colors.textQuiet)
}

/** What became of it, and the button. */
@Composable
private fun Start(state: NewDmState, onStart: () -> Unit) = Column(Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap), Arrangement.spacedBy(Sizes.rowGap)) {
    state.failure?.let { FieldError(it.words(isGroup = state.button == NewDmButton.StartGroup)) }
    DillaButton(if (state.button == NewDmButton.StartGroup) Words.shellDmsStartGroup() else Words.shellDmsOpen(), onStart, enabled = state.canStart, busy = state.opening)
}

/** "Try again" stands only where that can help and does no harm. */
@Composable
private fun NewDmFailure.words(isGroup: Boolean): String = when (this) {
    NewDmFailure.NoAnswer -> if (isGroup) Words.g1NoAnswerYet() else Words.shellBannerUnreachable()
    NewDmFailure.CannotReceive -> if (isGroup) Words.g1OneCannotReceive() else Words.g1CannotReceive()
    NewDmFailure.TooMany -> Words.g1TooMany()
    is NewDmFailure.Failed -> didNotWork(code) { Words.shellBannerCommandError(it) }
}
