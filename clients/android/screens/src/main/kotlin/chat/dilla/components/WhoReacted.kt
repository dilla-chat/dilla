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
fun WhoReacted(reactions: List<Reaction>, first: Emoji?, onClose: () -> Unit) {
    val byCount = reactions.sortedWith(compareByDescending<Reaction> { it.emoji == first }.thenByDescending { it.count })
    // They keep the places in which they stood as it opened. What comes later stands behind them.
    val places = remember { byCount.map { it.emoji } }
    val sorted = byCount.sortedBy { reaction -> places.indexOf(reaction.emoji).let { if (it < 0) places.size else it } }
    var looksAt by remember { mutableStateOf(first) }
    // It can be taken back while somebody looks.
    val shown = sorted.firstOrNull { it.emoji == looksAt } ?: sorted.firstOrNull()
    val people = shown?.people.orEmpty().sortedBy { it.isYou }
    ListSheet(Words.d4WhoReacted(), onClose, above = {
        Row(Modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).horizontalScroll(rememberScrollState()).selectableGroup()) {
            for (reaction in sorted) {
                val (isShown, name) = (reaction == shown) to reaction.spoken()
                SheetTab(isShown, { looksAt = reaction.emoji }, Modifier.semantics { spokenName = name }.padding(horizontal = Sizes.fieldPadding)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                        EmojiView(reaction.emoji, Type.interfaceLarge)
                        DillaText("${reaction.count}", Type.interfaceLarge, Modifier.unspoken(), if (isShown) Colors.text else Dilla.colors.textQuiet)
                    }
                }
            }
        }
        val who = shown?.let { who(people, it.count) }
        if (shown != null && who != null) DillaText(Words.shellMessageReactedWith(who, shown.emoji.written()), Type.`interface`, Modifier.padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.messagePaddingTop), Dilla.colors.textQuiet)
    }) {
        for (person in people) SheetLine(Sizes.memberRow, Sizes.memberRowGap, Modifier.semantics(mergeDescendants = true) {}) {
            Avatar(person.person, Sizes.avatarMember)
            DillaText(person.person.name, Type.body, Modifier.weight(1f), Colors.text, shorten = Shortening.Name)
            if (person.isYou) DillaText(Words.voiceRoomYou(), Type.`interface`, color = Dilla.colors.textQuiet)
        }
        // The phone holds no name to show, so there is nothing to tap.
        val others = (shown?.count ?: 0) - people.size
        if (others > 0) SheetLine(Sizes.peopleLeftRow, Sizes.memberRowGap, Modifier) { DillaText(if (people.isEmpty()) Words.d4WhoReactedNPeople(others) else Words.d4WhoReactedAndNMore(others), Type.interfaceLarge, color = Colors.textStrong) }
    }
}

/** Null where nobody of them is known. */
@Composable
private fun who(people: List<Reactor>, count: Int): String? {
    val names = people.mapIndexed { at, person -> if (!person.isYou) isolated(person.person.name) else if (at == 0) Words.shellMessageReactorYou() else Words.voiceRoomYou() }
    return when {
        names.isEmpty() || count < 1 -> null
        names.size < count -> names.take(NAMED).let { "${it.joinToString()} ${Words.d4WhoReactedAndNMore(count - it.size)}" }
        count == 1 -> Words.shellMessageReactorsOne(names[0])
        count == 2 -> Words.shellMessageReactorsTwo(names[0], names[1])
        count == 3 -> Words.shellMessageReactorsThree(names[0], names[1], names[2])
        else -> Words.shellMessageReactorsMany(names[0], names[1], count - 2)
    }
}
private const val NAMED = 3
