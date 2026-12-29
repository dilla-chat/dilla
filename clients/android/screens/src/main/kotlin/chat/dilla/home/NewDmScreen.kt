package chat.dilla.home

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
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
import chat.dilla.components.stacks
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable

/** Whom to write to: one opens a conversation, more of them a group. */
@Composable
fun NewDmScreen(state: NewDmState, send: (NewDmAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    val people = state.people
    val nobody = people is Loadable.Ready && people.value.isEmpty() && state.query.isEmpty() && state.chosen == 0
    PhoneHeader(Words.shellDmsNew(), { send(NewDmAction.Back) }, sub = if (people == Loadable.Loading) Words.membersLoading() else Words.shellDmsNewBody().takeUnless { nobody || !state.hasServer })
    when {
        !state.hasServer -> CentredPage { EmptyPage(icon = null, Words.shellNoServerTitle(), Words.a4JoinOneWithAnInvite()) }
        nobody -> CentredPage { DillaText(Words.shellDmsAlone(), Type.interfaceLarge, Modifier.fillMaxWidth().padding(Sizes.emptyPadding), Dilla.colors.textQuiet, TextAlign.Center) }
        people == Loadable.Failed -> BannerBlock(
            BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(NewDmAction.TryAgain) },
        )
        people is Loadable.Ready -> People(state, people.value, send)
        else -> LoadingRows(Modifier.padding(top = Sizes.listPadding), pictures = true)
    }
}

/** The button stays under the list. Where that would leave no room for the rows, as beside a keyboard, it comes after them. The field is in the list either way, so that it keeps the keyboard. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun People(state: NewDmState, people: List<Pickable>, send: (NewDmAction) -> Unit) = BoxWithConstraints {
    val isLow = maxHeight < Sizes.memberRow * (if (Dilla.look.stacks) LARGE_ROWS else ROWS)
    Column {
        LazyColumn(Modifier.weight(1f).fillMaxWidth().listOfItems(people.size)) {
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
            if (isLow) item(key = "foot", contentType = NewDmAction.Start::class) { Foot(state) { send(NewDmAction.Start) } }
        }
        if (!isLow) Foot(state) { send(NewDmAction.Start) }
    }
}
/** So many rows high the page has to be, for the field, the foot and two of them. */
private const val ROWS = 6
private const val LARGE_ROWS = 9

@Composable
private fun Foot(state: NewDmState, onStart: () -> Unit) = Column(Modifier.padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.rowGap), Arrangement.spacedBy(Sizes.rowGap)) {
    DillaText(Words.shellDmsGroupLimit(state.most), Type.`interface`, color = Dilla.colors.textQuiet)
    if (state.failed != null) FieldError(didNotWork(state.failed) { Words.shellBannerCommandError(it) })
    DillaButton(if (state.button == NewDmButton.StartGroup) Words.shellDmsStartGroup() else Words.shellDmsOpen(), onStart, enabled = state.button != NewDmButton.Off, busy = state.opening)
}
