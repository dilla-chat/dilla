package chat.dilla.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.Avatar
import chat.dilla.components.BOLD
import chat.dilla.components.BannerBlock
import chat.dilla.components.BottomSheet
import chat.dilla.components.CentredPage
import chat.dilla.components.RemovedInPlace
import chat.dilla.components.RemovedWords
import chat.dilla.components.SheetSize
import chat.dilla.components.Waiting
import chat.dilla.components.WordButton
import chat.dilla.components.itemOfList
import chat.dilla.components.lineAbove
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.overlapping
import chat.dilla.components.rows
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.components.words
import chat.dilla.components.writtenBy
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.model.BannerKind
import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable

/** What is pinned in a channel or with somebody. That it did not come is not that there is nothing. */
@Composable
internal fun PinsSheet(place: Place, pins: Loadable<List<Pinned>>, send: (ConversationAction) -> Unit) {
    val title = when (place) {
        is Place.Channel -> Words.shellPinsTitle(isolated(place.name))
        is Place.Thread -> Words.shellPinsTitle(isolated(place.channel))
        is Place.Dm -> Words.shellPinsTitleDm(isolated(place.person.name))
        is Place.Group -> Words.shellPinsTitleDm(isolated(place.title))
    }
    val once = remember(pins) { (pins as? Loadable.Ready)?.value.orEmpty().once { it.id } }
    BottomSheet(SheetSize.Half, title, { send(ConversationAction.CloseSheet) }) {
        when (pins) {
            Loadable.Loading -> CentredPage { Waiting(Words.shellPinsLoading()) }
            Loadable.Failed -> BannerBlock(BannerKind.Error, Words.shellPinsFailed(), button = Words.j1TryAgain(), onButton = { send(ConversationAction.LoadPins) })
            is Loadable.Ready ->
                if (pins.value.isEmpty()) CentredPage { DillaText(Words.shellPinsEmpty(), Type.interfaceLarge, Modifier.padding(Sizes.emptyPadding), Dilla.colors.textQuiet) }
                else LazyColumn(Modifier.fillMaxSize().listOfItems(once.rows.size)) {
                    // One type: a row that is removed is the same row.
                    rows(once, type = { Pinned::class }) { at, row ->
                        RemovedInPlace(row, { it is PinRemoved }) { now, isLive ->
                            when (now) {
                                is Pin -> PinRow(now, { if (isLive) send(ConversationAction.ToMessage(now.id)) }, Modifier.itemOfList(at))
                                is PinRemoved -> Box(Modifier.itemOfList(at).fillMaxWidth().lineAbove(Dilla.colors.hairline).semantics(mergeDescendants = true) {}.padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.fieldPadding)) { RemovedWords(Words.shellMessageDeleted()) }
                            }
                        }
                    }
                }
        }
    }
}

/** To a reader it is one stop, and the button the next. Whoever is blocked is not named. */
@Composable
private fun PinRow(pin: Pin, onOpen: () -> Unit, modifier: Modifier) {
    val large = Dilla.look.stacks
    val isBlocked = pin.excerpt == Excerpt.Blocked
    val words = pin.excerpt?.words() ?: Words.d6MessageCannotBeShownHere()
    val said = listOfNotNull(if (isBlocked) pin.time else "${isolated(pin.author.name)}, ${pin.time}", isolated(words)).joinToString(" · ")
    val name: @Composable (Modifier) -> Unit = { at ->
        Row(at, Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
            if (!isBlocked) {
                Avatar(pin.author, Sizes.avatarVoiceRow)
                DillaText(pin.author.name, Type.interfaceLarge.copy(weight = BOLD), Modifier.weight(1f, fill = false).unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1)
            }
            if (!large) DillaText(pin.time, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
        }
    }
    val button: @Composable (Modifier) -> Unit = { WordButton(Words.shellPinsJump(), onOpen, it, type = Type.`interface`) }
    Column(modifier.fillMaxWidth().lineAbove(Dilla.colors.hairline).semantics(mergeDescendants = true) { spokenName = said }.padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.fieldPadding), Arrangement.spacedBy(Sizes.chipGap)) {
        if (large) {
            name(Modifier)
            DillaText(pin.time, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
        } else Row(verticalAlignment = Alignment.CenterVertically) { name(Modifier.weight(1f)); button(Modifier.overlapping(Sizes.fieldPadding)) }
        DillaText(words, Type.body, Modifier.unspoken(), if (pin.excerpt is Excerpt.Text) Dilla.colors.textBody else Dilla.colors.textQuiet)
        if (large) Box(Modifier.offset(x = -Sizes.toastButtonPadding)) { button(Modifier) }
    }
}
