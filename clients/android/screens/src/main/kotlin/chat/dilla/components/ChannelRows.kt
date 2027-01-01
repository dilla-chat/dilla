package chat.dilla.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.home.HomeRow
import chat.dilla.home.VoicePerson
import chat.dilla.model.Mark
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

/**
 * A text channel. A tap opens it, a long press its sheet, and a swipe to the left marks it as read; a screen reader has both as
 * actions of the row. [selected]: its conversation stands beside the list, on a wide screen. [swiped]: as if a finger held it, for a picture of that.
 */
@Composable
fun ChannelRow(row: HomeRow.Channel, onOpen: () -> Unit, onActions: () -> Unit, onRead: () -> Unit, modifier: Modifier = Modifier, selected: Boolean = false, swiped: Boolean = false) {
    val large = Dilla.look.stacks
    // A muted channel counts nothing but mentions, and one that is still checked nothing at all.
    val mark = if (row.checking || row.muted && row.mark is Mark.New) Mark.None else row.mark
    val isUnread = mark != Mark.None
    val preview = row.last?.run { excerpt.writtenBy(author) }
    // What is drawn is heard, and a channel stays one swipe: the last message is the last part.
    val name = listOfNotNull(
        Words.s413NameChannel(row.name), mark.spoken(), Words.chpermPrivateTag().takeIf { row.isPrivate }, Words.c1Slow().takeIf { row.isSlow }, Words.cMuted().takeIf { row.muted }, Words.s41CheckingWithTheServer().takeIf { row.checking }, preview,
    ).joinToString(" · ")
    val (openSheet, markRead) = Words.s413ChannelActions() to Words.shellChannelsMarkRead()
    val color = if (row.muted) Dilla.colors.textQuiet else if (isUnread || selected) Colors.text else Colors.textStrong
    SwipeToRead(isUnread, markRead, onRead, swiped) {
        RowBody(
            modifier.selectedGround(selected).combinedClickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onLongClickLabel = openSheet, onLongClick = onActions, onClick = onOpen).semantics {
                spokenName = name
                customActions = listOfNotNull(
                    CustomAccessibilityAction(openSheet) { onActions(); true },
                    CustomAccessibilityAction(markRead) { onRead(); true }.takeIf { isUnread },
                )
            },
            sign = { DillaText("#", Type.row, Modifier.unspoken(), Dilla.colors.textQuiet) },
            name = {
                Row(Modifier.weight(1f), Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically) {
                    DillaText(row.name, Type.row.copy(weight = if (isUnread || selected) BOLD else Type.row.weight), Modifier.weight(1f, fill = false).unspoken(), color, shorten = Shortening.Name, maxLines = 1)
                    if (row.isSlow) DillaText(
                        Words.c1Slow(), Type.tabLabel, Modifier.border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusTag)).padding(horizontal = Sizes.tagPaddingHorizontal).unspoken(), Dilla.colors.textQuiet,
                    )
                    if (row.isPrivate) Sign(Icons.lock, Sizes.serverSwitchIcon, Dilla.colors.textQuiet)
                }
            },
            beside = if (!row.muted && !isUnread && !row.checking) null else ({
                if (row.muted) DillaText(Words.cMuted(), Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
                if (row.checking) Spinner(color = Colors.text) else MarkChip(mark, large = large)
            }),
            below = preview?.let {
                {
                    DillaText(preview, Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = if (large) Shortening.Preview.lines else 1)
                }
            },
        )
    }
}

/**
 * A voice channel with the people in it. [current]: nothing is known about who is there while there is no connection, so nobody is
 * listed and the count is quiet. A tap anywhere on it opens the channel, and
 * to a reader all of it is one stop.
 */
@Composable
fun VoiceRow(row: HomeRow.Voice, current: Boolean, onOpen: () -> Unit, onActions: () -> Unit, modifier: Modifier = Modifier) {
    val people = if (current) row.people else emptyList()
    val count = row.count
    // The person is in this call: the row stands out, and says so.
    val isIn = people.any { it.isYou }
    val accent = Colors.accent
    val inCall = if (isIn) Modifier.background(Colors.surfaceHigh).drawBehind { drawRect(accent, size = Size(Sizes.activeEdge.toPx(), size.height)) } else Modifier
    val name = (listOf(Words.s413NameVoiceChannelNIn(row.name, count)) + people.map { it.spoken() }).joinToString(" · ")
    val openSheet = Words.s413ChannelActions()
    val color = if (people.isEmpty()) Dilla.colors.textQuiet else Colors.live
    RowBody(
        modifier.then(inCall).combinedClickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onLongClickLabel = openSheet, onLongClick = onActions, onClick = onOpen).semantics {
            spokenName = name
            customActions = listOf(CustomAccessibilityAction(openSheet) { onActions(); true })
        },
        sign = { Sign(if (row.isAfk) Icons.moonAfk else Icons.voice, if (Dilla.look.stacks) Sizes.callEndIcon else Sizes.rowIcon, color) },
        name = { DillaText(row.name, Type.row, Modifier.weight(1f).unspoken(), if (people.isEmpty()) Colors.textStrong else Colors.text, TextAlign.Left, Shortening.Name, maxLines = 1) },
        beside = if (count == 0) null else ({ DillaText(if (isIn) Words.j3HomeDuringNInVoiceYou(count) else Words.layoutSidebarInVoice(count), Type.`interface`, Modifier.unspoken(), if (people.isEmpty()) Dilla.colors.textQuiet else Colors.liveText) }),
        below = null,
        under = if (people.isEmpty()) null else ({ for (person in people) VoicePersonRow(person) }),
    )
}

/** Who is there, with what lasts. Who speaks changes too fast to be told, and that who hears nothing is muted as well goes without saying. */
@Composable
private fun VoicePerson.spoken(): String = listOfNotNull(
    person.name, Words.voiceRoomYou().takeIf { isYou }, Words.j1BeforeJoiningSharingAScreen().takeIf { live },
    if (mutedByModerator) Words.voiceRoomMutedByAModerator() else if (soundOff) Words.voiceRoomDeafened() else if (microphoneOff) Words.voiceRoomMuted() else null,
).joinToString()

/**
 * Someone in a voice channel, as a part of its row, which says it all. There is room for one sign, the one that matters most: who hears
 * nothing is not spoken to, who is muted does not speak.
 */
@Composable
private fun VoicePersonRow(person: VoicePerson) {
    val you = if (person.isYou) Words.workspaceGroupYou() else null
    val sign: (@Composable () -> Unit)? = when {
        person.mutedByModerator -> ({ Sign(Icons.microphoneOff, Sizes.spinner, Colors.danger) })
        person.soundOff -> ({ Sign(Icons.headsetOff, Sizes.spinner, Colors.danger) })
        person.microphoneOff -> ({ Sign(Icons.microphoneOff, Sizes.spinner, Colors.danger) })
        person.live -> ({ TagView(Tag.Live, silent = true) })
        person.speaking -> ({ DillaText(Words.voiceRoomSpeaking(), Type.extraSmall, Modifier.unspoken(), Colors.liveText) })
        you != null -> ({ DillaText(you, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet) })
        else -> null
    }
    val large = Dilla.look.stacks
    Row(
        Modifier.fillMaxWidth().heightIn(min = Sizes.voicePersonRow).padding(start = Sizes.voicePersonIndent, end = Sizes.rowPaddingHorizontal, bottom = if (large && sign != null) Sizes.rowPreviewGap else 0.dp),
        Arrangement.spacedBy(Sizes.voicePersonGap), if (large) Alignment.Top else Alignment.CenterVertically,
    ) {
        Box(if (large) Modifier.heightIn(min = Type.body.largestLine.dp) else Modifier, Alignment.Center) { Avatar(person.person, Sizes.avatarVoiceRow, speaking = person.speaking) }
        Column(Modifier.weight(1f)) {
            DillaText(person.person.name, Type.body, Modifier.unspoken(), if (person.isYou) Colors.text else Colors.textStrong, TextAlign.Left, Shortening.Name, maxLines = 1)
            if (large) sign?.invoke()
        }
        if (!large) sign?.invoke()
    }
}

/** A tap folds a category or opens it. The rows that stay in sight while it is folded are rows of the list like any other. */
@Composable
fun CategoryRow(row: HomeRow.Category, onToggle: () -> Unit, modifier: Modifier = Modifier) {
    val state = if (row.folded) Words.s413CategoryCollapsed() else Words.s413CategoryExpanded()
    val name = if (row.folded && row.shown in 1 until row.total) Words.c1NameShownOfTotalShown(isolated(row.name), row.shown, row.total) else row.name
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onToggle).semantics { stateDescription = state }
            .padding(horizontal = if (Dilla.look.stacks) Sizes.marginRow else Sizes.rowPaddingHorizontal),
        Arrangement.spacedBy(Sizes.categoryGap), Alignment.CenterVertically,
    ) {
        Sign(if (row.folded) Icons.chevronRight else Icons.chevronDown, Sizes.categoryIcon, Dilla.colors.textQuiet)
        DillaText(name, Type.micro.copy(weight = Type.body.weight), color = Dilla.colors.textQuiet)
        Box(Modifier.weight(1f).height(1.dp).background(Dilla.colors.hairline))
    }
}

/** A sign, a name, what stands at its right, and a line below. With large text that goes under the name, and a line parts the rows. */
@Composable
private fun RowBody(
    modifier: Modifier,
    sign: @Composable () -> Unit,
    name: @Composable RowScope.() -> Unit,
    beside: (@Composable () -> Unit)?,
    below: (@Composable () -> Unit)?,
    under: (@Composable () -> Unit)? = null,
) {
    val large = Dilla.look.stacks
    val (signWidth, gap) = if (large) Sizes.largestRowSign to Sizes.memberRowGap else Sizes.rowSign to Sizes.rowGap
    val shape = if (large) Modifier.lineBelow(Dilla.colors.hairline) else Modifier.clip(RoundedCornerShape(Sizes.radiusRow))
    Column(shape.then(modifier).fillMaxWidth()) {
        val inside = if (large) Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.largestRowPadding) else Modifier.padding(horizontal = Sizes.rowPaddingHorizontal, vertical = Sizes.rowPaddingVertical)
        Column(Modifier.heightIn(min = Sizes.channelRow).then(inside), Arrangement.spacedBy(Sizes.rowPreviewGap, Alignment.CenterVertically)) {
            Row(horizontalArrangement = Arrangement.spacedBy(gap), verticalAlignment = if (large) Alignment.Top else Alignment.CenterVertically) {
                Box(Modifier.width(signWidth).then(if (large) Modifier.heightIn(min = Type.row.largestLine.dp) else Modifier), Alignment.Center) { sign() }
                name()
                if (!large) beside?.invoke()
            }
            val indent = Modifier.padding(start = signWidth + gap)
            if (large && beside != null) Row(indent, Arrangement.spacedBy(gap), Alignment.CenterVertically) { beside() }
            if (below != null) Box(indent) { below() }
        }
        // With large text the people stand under the name, not under the sign.
        if (under != null) Column(if (large) Modifier.padding(start = Sizes.marginRow + signWidth + gap - Sizes.voicePersonIndent, end = Sizes.marginRow - Sizes.rowPaddingHorizontal, bottom = Sizes.listPadding) else Modifier) { under() }
    }
}

/** The ground of the row whose conversation is open, and the edge at its left. */
@Composable
private fun Modifier.selectedGround(selected: Boolean): Modifier =
    if (!selected) this else selectedEdge(Colors.accent).background(Colors.surfaceHigh)

/** The row follows the finger to the left and snaps back. Let go far enough, it is read. */
@Composable
internal fun SwipeToRead(enabled: Boolean, words: String, onRead: () -> Unit, swiped: Boolean = false, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val moved = remember { Animatable(0f) }
    var width by remember { mutableIntStateOf(0) }
    val back = Dilla.tween<Float>(Motion.swipeToReplyBack)
    val drag = rememberDraggableState { by -> scope.launch { moved.snapTo((moved.value + by).coerceIn(-width * Sizes.swipeToRead / WHOLE, 0f)) } }
    val at = if (swiped) -width * Sizes.swipeToRead / WHOLE else moved.value
    Box(
        Modifier.onSizeChanged { width = it.width }.draggable(
            drag, Orientation.Horizontal, enabled,
            onDragStopped = {
                if (moved.value <= -width * Sizes.swipeToRead / WHOLE) onRead()
                moved.animateTo(0f, back)
            },
        ),
    ) {
        if (at < 0f) Box(Modifier.matchParentSize().background(Colors.accent), Alignment.CenterEnd) {
            DillaText(words, Type.`interface`.copy(weight = BOLD), Modifier.fillMaxWidth(Sizes.swipeToRead / WHOLE).unspoken(), Colors.inkOnAccent, TextAlign.Center)
        }
        Box(Modifier.offset { IntOffset(at.roundToInt(), 0) }.background(if (at < 0f) Colors.ground else Color.Transparent)) { content() }
    }
}
