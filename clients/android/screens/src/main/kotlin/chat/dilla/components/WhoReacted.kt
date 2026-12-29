package chat.dilla.components

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.model.Emoji
import chat.dilla.model.Reaction
import chat.dilla.model.Reactor

/** Who reacted to a message, one emoji after the other. [first]: the one that was held, which stands first; the others go by how many they are. */
@Composable
fun WhoReacted(reactions: List<Reaction>, first: Emoji?, onClose: () -> Unit) = BottomSheet(SheetSize.Small, Words.d4WhoReacted(), onClose, look = SheetTitle.Unseen) {
    val byCount = reactions.sortedWith(compareByDescending<Reaction> { it.emoji == first }.thenByDescending { it.count })
    // They keep the places in which they stood as it opened. What comes later stands behind them.
    val places = remember { byCount.map { it.emoji } }
    val sorted = byCount.sortedBy { reaction -> places.indexOf(reaction.emoji).let { if (it < 0) places.size else it } }
    var looksAt by remember { mutableStateOf(first) }
    // It can be taken back while somebody looks.
    val shown = sorted.firstOrNull { it.emoji == looksAt } ?: sorted.firstOrNull() ?: return@BottomSheet
    Row(Modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).horizontalScroll(rememberScrollState()).selectableGroup()) {
        for (reaction in sorted) {
            val (isShown, name) = (reaction.emoji == shown.emoji) to reaction.spoken()
            SheetTab(isShown, { looksAt = reaction.emoji }, Modifier.semantics { spokenName = name }.padding(horizontal = Sizes.fieldPadding)) {
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                    EmojiView(reaction.emoji, Type.interfaceLarge)
                    DillaText("${reaction.count}", Type.interfaceLarge, Modifier.unspoken(), if (isShown) Colors.text else Dilla.colors.textQuiet)
                }
            }
        }
    }
    val people = shown.people.sortedBy { it.isYou }
    val emoji = when (val emoji = shown.emoji) { is Emoji.Sign -> emoji.text; is Emoji.Own -> ":${emoji.name}:" }
    val who = who(people, shown.count)
    if (who != null) DillaText(Words.shellMessageReactedWith(who, emoji), Type.`interface`, Modifier.padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.messagePaddingTop), Dilla.colors.textQuiet)
    for (person in people) SheetLine(Sizes.memberRow, Sizes.memberRowGap, Modifier.semantics(mergeDescendants = true) {}) {
        Avatar(person.person, Sizes.avatarMember)
        DillaText(person.person.name, Type.body, Modifier.weight(1f), Colors.text, shorten = Shortening.Name)
        if (person.isYou) DillaText(Words.voiceRoomYou(), Type.`interface`, color = Dilla.colors.textQuiet)
    }
    val others = shown.count - people.size
    if (others > 0) SheetLine(Sizes.memberRow, Sizes.memberRowGap, Modifier) { DillaText(Words.chpermAccessMore(others), Type.body, color = Dilla.colors.textQuiet) }
}

/** Null where too few of them are known for a sentence that is true. */
@Composable
private fun who(people: List<Reactor>, count: Int): String? {
    val names = people.mapIndexed { at, person -> if (!person.isYou) isolated(person.person.name) else if (at == 0) Words.shellMessageReactorYou() else Words.voiceRoomYou() }
    return when {
        names.size < minOf(count, 2) || count < 1 -> null
        count == 1 -> Words.shellMessageReactorsOne(names[0])
        count == 2 -> Words.shellMessageReactorsTwo(names[0], names[1])
        count == 3 -> if (names.size == 3) Words.shellMessageReactorsThree(names[0], names[1], names[2]) else null
        else -> Words.shellMessageReactorsMany(names[0], names[1], count - 2)
    }
}
