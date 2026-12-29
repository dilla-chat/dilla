package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.home.Hit
import chat.dilla.home.HitAuthor
import chat.dilla.home.HitPlace
import chat.dilla.model.Excerpt
import chat.dilla.model.matches

/** One of a few to choose, side by side. Where they do not fit, they take another line. */
@Composable
internal fun <T> Filters(choices: List<T>, chosen: T, word: @Composable (T) -> String, onChoose: (T) -> Unit, modifier: Modifier = Modifier) = FlowRow(modifier.selectableGroup(), Arrangement.spacedBy(Sizes.chipGap)) {
    for (choice in choices) {
        val isChosen = choice == chosen
        val shape = RoundedCornerShape(Sizes.searchChip / 2)
        Box(Modifier.heightIn(min = Sizes.touchTarget).selectable(isChosen, null, Touch.raised(Sizes.searchChip / 2), role = Role.RadioButton) { onChoose(choice) }, Alignment.Center) {
            Box(Modifier.heightIn(min = Sizes.searchChip).background(if (isChosen) Colors.tintAccent else Colors.ground, shape).border(1.dp, if (isChosen) Colors.accent else Dilla.colors.controlEdge, shape).padding(horizontal = Sizes.fieldPadding), Alignment.Center) {
                DillaText(word(choice), if (isChosen) Type.`interface`.copy(weight = SEMI_BOLD) else Type.`interface`, color = if (isChosen) Colors.accent2 else Colors.textStrong)
            }
        }
    }
}

/** A channel or a person that was found, with what is [beside] it. [before]: a sign in front of the name, which is not read. */
@Composable
internal fun FoundRow(name: String, beside: String, query: String, onOpen: () -> Unit, modifier: Modifier = Modifier, before: String = "") {
    val said = "${isolated(name)} · ${isolated(beside)}"
    val large = Dilla.look.stacks
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.foundRow).lineBelow(Dilla.colors.hairline).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = said }.padding(horizontal = Sizes.marginRow, vertical = Sizes.fieldGap),
        Arrangement.spacedBy(Sizes.foundRowGap), Alignment.CenterVertically,
    ) {
        val called: @Composable (Modifier) -> Unit = { at ->
            Row(at) {
                if (before.isNotEmpty()) DillaText(before, Type.body, Modifier.unspoken(), Dilla.colors.textQuiet)
                Found(name, query, Type.body, Modifier.weight(1f, fill = false), Colors.text, Shortening.Name)
            }
        }
        val more: @Composable (Modifier, TextAlign) -> Unit = { at, align -> DillaText(beside, Type.`interface`, at.unspoken(), Dilla.colors.textQuiet, align, Shortening.Name, maxLines = 1) }
        if (large) Column(Modifier.weight(1f)) { called(Modifier); more(Modifier, TextAlign.Left) }
        else {
            called(Modifier.weight(1f))
            more(Modifier.atMost(FOUND_BESIDE), TextAlign.Right)
        }
        DillaText("›", Type.`interface`, Modifier.unspoken(), Dilla.colors.decoration)
    }
}
private const val FOUND_BESIDE = 0.46f

/** A message that was found. Without its words it is not there any more, and leads nowhere. */
@Composable
internal fun HitRow(hit: Hit, query: String, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    val large = Dilla.look.stacks
    val quiet = Dilla.colors.textQuiet
    val author = when (hit.author) { HitAuthor.You -> Words.workspaceGroupYou(); is HitAuthor.Named -> hit.author.name; HitAuthor.Unknown -> Words.mentionUnknownUser() }
    val text = hit.excerpt?.words()
    val gone = Words.searchUnavailable()
    val place = when (hit.place) { is HitPlace.Channel -> hit.place.name; HitPlace.Direct -> Words.activityDm(); is HitPlace.Group -> hit.place.name }
    val said = listOf(isolated(author), isolated(place), isolated(text ?: gone), hit.time).joinToString(" · ")
    val press = if (text == null) Modifier else Modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen)
    Column(
        modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).lineBelow(Dilla.colors.hairline).then(press).semantics(mergeDescendants = true) { spokenName = said }.padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap),
        Arrangement.spacedBy(Sizes.rowPreviewGap),
    ) {
        val name: @Composable (Modifier) -> Unit = { DillaText(author, Type.`interface`.copy(weight = BOLD), it.unspoken(), Colors.text, TextAlign.Left, Shortening.Name, maxLines = 1) }
        val where = if (hit.place is HitPlace.Channel) "#${isolated(place)}" else place
        val time: @Composable (Modifier) -> Unit = { DillaText(hit.time, Type.`interface`, it.unspoken(), quiet) }
        if (large) {
            name(Modifier)
            DillaText(where, Type.`interface`, Modifier.unspoken(), quiet)
            time(Modifier)
        } else Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
            name(Modifier.atMost(NAME))
            DillaText(where, Type.`interface`, Modifier.weight(1f).unspoken(), quiet, shorten = Shortening.Preview, maxLines = 1)
            time(Modifier)
        }
        if (hit.excerpt !is Excerpt.Text) DillaText(text ?: gone, Type.interfaceLarge, Modifier.unspoken(), quiet) else Found(hit.excerpt.text, query, Type.interfaceLarge, Modifier, Colors.textStrong)
    }
}

/** What somebody wrote, and in it what the [query] found. */
@Composable
private fun Found(text: String, query: String, type: TypeToken, modifier: Modifier, color: Color, shorten: Shortening? = null) {
    val look = SpanStyle(Colors.text, background = Colors.tintFound, textDecoration = if (Dilla.look.contrast) TextDecoration.Underline else null)
    DillaText(text, type, modifier.unspoken(), color, TextAlign.Left, shorten, marks = { shown -> matches(shown, query).map { AnnotatedString.Range(look, it.first, it.last + 1) } })
}
