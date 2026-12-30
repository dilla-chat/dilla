package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.fixedSize
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.style
import chat.dilla.home.ServerCount
import chat.dilla.home.ServerRow
import chat.dilla.model.Mark
import chat.dilla.model.Person
import chat.dilla.model.Presence
import chat.dilla.model.RemoteId
import kotlin.math.min

/** Somebody of a server, with how they are as a shape and as a word. A long press opens the sheet about them. */
@Composable
fun MemberRow(person: Person, onOpen: () -> Unit, onActions: () -> Unit, modifier: Modifier = Modifier, isOwner: Boolean = false, isYou: Boolean = false) {
    val (state, you) = person.presence.word() to Words.voiceRoomYou().takeIf { isYou }
    val handle = "@${isolated(person.handle)}"
    val openSheet = Words.s413MemberActions()
    val said = (if (person.isBot) listOf(person.name, Tag.Bot.spoken()) else listOfNotNull(person.name, Words.layoutProfileOwner().takeIf { isOwner }, state, handle, you)).joinToString(" · ")
    val isOffline = person.presence == Presence.Offline && !person.isBot
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.memberRow).combinedClickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onLongClickLabel = openSheet, onLongClick = onActions, onClick = onOpen).semantics {
                spokenName = said
                customActions = listOf(CustomAccessibilityAction(openSheet) { onActions(); true })
            }
            .padding(horizontal = Sizes.marginRow, vertical = Sizes.chipGap),
        Arrangement.spacedBy(Sizes.memberRowGap), Alignment.CenterVertically,
    ) {
        Avatar(person, Sizes.avatarMember)
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                DillaText(person.name, Type.body, Modifier.weight(1f, fill = false).unspoken(), if (isOffline) Colors.textStrong else Colors.text, TextAlign.Left, Shortening.Name, maxLines = 1)
                if (isOwner) Sign(Icons.owner, Sizes.serverSwitchIcon, Colors.warn)
                if (person.isBot) TagView(Tag.Bot, silent = true)
            }
            if (!person.isBot) Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
                PresenceShape(person.presence)
                DillaText(listOfNotNull(state, handle, you).joinToString(" · "), Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
            }
        }
    }
}

/** Somebody to choose among others. */
@Composable
internal fun PersonPick(person: Person, picked: Boolean, onPick: (Boolean) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val below = listOfNotNull("@${isolated(person.handle)}", person.presence.word()).joinToString(" · ")
    val said = "${person.name} · $below"
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.pickPersonRow).lineBelow(Dilla.colors.hairline).toggleable(picked, null, Touch.raised(Sizes.radiusRow), enabled, role = Role.Checkbox, onValueChange = onPick).semantics { spokenName = said }
            .padding(horizontal = Sizes.marginRow, vertical = Sizes.chipGap),
        Arrangement.spacedBy(Sizes.memberRowGap), Alignment.CenterVertically,
    ) {
        Avatar(person, Sizes.avatarMember)
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(person.name, Type.body, Modifier.unspoken(), if (enabled) Colors.text else Dilla.colors.textQuiet, TextAlign.Left, Shortening.Name, maxLines = 1)
            DillaText(below, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
        }
        CheckBox(picked)
    }
}

/** Full, a ring, a bar, and a thin ring: to be told apart without their colours. */
@Composable
internal fun PresenceShape(presence: Presence) {
    val faint = Dilla.colors.decorationFaint
    Box(Modifier.size(Sizes.memberStatusDot).drawBehind {
        fun ring(color: Color, width: Float) = drawCircle(color, (size.minDimension - width) / 2, style = Stroke(width))
        when (presence) {
            Presence.Online -> drawCircle(Colors.live)
            Presence.Idle -> ring(Colors.warn, Sizes.statusDotEdge.toPx())
            Presence.DoNotDisturb -> drawRoundRect(Colors.danger, Offset(0f, size.height / 3), Size(size.width, size.height / 3), CornerRadius(1.dp.toPx()))
            Presence.Offline -> ring(faint, 1.dp.toPx())
            Presence.Unknown -> Unit
        }
    })
}

/** The servers of this phone, under the header that opened them. [onActions]: the sheet about one of them. */
@Composable
fun ServerList(servers: List<ServerRow>, onOpen: (RemoteId) -> Unit, onActions: (RemoteId) -> Unit, modifier: Modifier = Modifier) = Column(modifier.padding(vertical = Sizes.listPadding).dropdown()) {
    for (server in servers) ServerItem(server, { onOpen(server.id) }, { onActions(server.id) })
}

/** What opens under the header. It has no shadow: Android draws one so much wider than the board that it darkens the name of the server. */
@Composable
internal fun Modifier.dropdown(): Modifier {
    val shape = RoundedCornerShape(Sizes.radiusDropdown)
    return fillMaxWidth().padding(horizontal = Sizes.dropdownMargin).background(Colors.surface2, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(Sizes.dropdownPadding)
}

/** Who is there. Nobody in a voice channel is not worth a word. */
@Composable
internal fun ServerCount.words(): String = listOfNotNull(Words.layoutSidebarOnline(online), if (inVoice > 0) Words.layoutSidebarInVoice(inVoice) else null).joinToString(" · ")

@Composable
private fun Beside(mark: Mark, word: String?) {
    if (word != null) DillaText(word, Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
    MarkChip(mark)
}

/** [isReachable]: of a server whose instance does not answer, the direct messages are still here. */
@Composable
internal fun ServerItem(server: ServerRow, onOpen: () -> Unit, onActions: () -> Unit, modifier: Modifier = Modifier, isReachable: Boolean = true) {
    val large = Dilla.look.stacks
    val count = if (isReachable) server.count?.words() else Words.c3DirectMessagesStayReadable()
    // What is muted counts nothing but mentions, as a channel does.
    val mark = if (server.muted && server.mark is Mark.New) Mark.None else server.mark
    val word = Words.cMuted().takeIf { server.muted }
    val name = if (server.isOpen) Colors.text else if (server.muted) Dilla.colors.textQuiet else Colors.textStrong
    val said = listOfNotNull(server.name, count, mark.spoken(), word, Words.c1C3ServerOpenNow().takeIf { server.isOpen }).joinToString(" · ")
    val row = RoundedCornerShape(Sizes.radiusCard)
    val openSheet = Words.createActions()
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.dropdownRow).clip(row).then(if (server.isOpen) Modifier.selectedEdge(Colors.accent).background(Colors.surfaceHigh) else Modifier)
            .combinedClickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button, onLongClickLabel = openSheet, onLongClick = onActions, onClick = onOpen).semantics {
                spokenName = said
                customActions = listOf(CustomAccessibilityAction(openSheet) { onActions(); true })
            }.padding(Sizes.dropdownRowPadding),
        Arrangement.spacedBy(Sizes.dropdownRowGap), Alignment.CenterVertically,
    ) {
        val open = server.isOpen
        val tile = if (open) RoundedCornerShape(Sizes.radiusDropdown) else CircleShape
        val gap = Colors.surfaceHigh
        // As if half of the tile were gone: what is behind it is of one colour.
        fun faded(color: Color) = if (isReachable) color else lerp(if (open) Colors.surfaceHigh else Colors.surface2, color, Sizes.unreachableTileOpacity / WHOLE)
        Box(
            Modifier.then(if (!open) Modifier else Modifier.drawBehind {
                fun around(by: Float, color: Color) = drawRoundRect(color, Offset(-by, -by), Size(size.width + 2 * by, size.height + 2 * by), CornerRadius(Sizes.radiusDropdown.toPx() + by))
                around((Sizes.serverTileRingGap + Sizes.serverTileRing).toPx(), Colors.accent)
                around(Sizes.serverTileRingGap.toPx(), gap)
            }).size(Sizes.serverTile).background(faded(if (open) Colors.accent else Colors.hover), tile),
            Alignment.Center,
        ) { DillaText(server.initials, Type.`interface`.copy(weight = BOLD), Modifier.fixedSize().unspoken(), faded(if (open) Colors.inkOnAccent else Colors.textStrong), maxLines = 1) }
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(server.name, Type.body.copy(weight = if (open || mark is Mark.Mention) BOLD else if (mark is Mark.New) SEMI_BOLD else Type.body.weight), Modifier.unspoken(), name, TextAlign.Left, Shortening.Name)
            if (count != null) DillaText(count, Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
            if (large) Beside(mark, word)
        }
        if (!large) Beside(mark, word)
        if (open) Sign(Icons.checkSelected, Sizes.rowIcon, Dilla.colors.accentSign)
    }
}
