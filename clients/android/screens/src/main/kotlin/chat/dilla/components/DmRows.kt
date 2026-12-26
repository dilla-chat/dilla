package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.time
import chat.dilla.design.withoutIsolates
import chat.dilla.design.written
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.model.Mark
import chat.dilla.model.Person
import chat.dilla.model.Presence
import kotlin.math.min

/**
 * A conversation with one person or a group, as one stop. A tap opens it, a long press its sheet, and a swipe to the left marks it as read;
 * a reader has both as actions of the row.
 */
@Composable
fun DmRowView(row: DmRow, onOpen: () -> Unit, onActions: () -> Unit, onRead: () -> Unit, modifier: Modifier = Modifier) {
    val large = Dilla.look.stacks
    val mark = if (row.muted && row.mark is Mark.New) Mark.None else row.mark
    val isUnread = mark != Mark.None
    val call = row.callTime?.let { Words.g1InACallTime(it) }
    val last = when (val preview = row.preview) {
        is DmPreview.FromThem -> written(null, preview.text)
        is DmPreview.FromYou -> written(Words.workspaceGroupYou(), preview.text)
        is DmPreview.FromMember -> written(preview.name, preview.text)
        DmPreview.NoMessages -> Words.g1NoMessagesYet()
    }
    val presence = row.people.singleOrNull()?.presence
    val said = listOfNotNull(
        row.title, mark.spoken(), if (call == null) last.withoutIsolates() else Words.k3DmDuringInACallWithYou(), row.time.ifEmpty { null },
        presence?.takeIf { it != Presence.Offline }?.word(), Words.cMuted().takeIf { row.muted },
    ).joinToString(" · ")
    val (openSheet, markRead) = Words.s413ConversationActions() to Words.shellChannelsMarkRead()
    SwipeToRead(isUnread, markRead, onRead, modifier) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = Sizes.dmRow).then(if (large) Modifier.lineBelow(Dilla.colors.hairline) else Modifier)
                .combinedClickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onLongClickLabel = openSheet, onLongClick = onActions, onClick = onOpen).semantics {
                    contentDescription = said
                    customActions = listOfNotNull(
                        CustomAccessibilityAction(openSheet) { onActions(); true },
                        CustomAccessibilityAction(markRead) { onRead(); true }.takeIf { isUnread },
                    )
                }.padding(horizontal = Sizes.marginRow, vertical = if (large) Sizes.largestRowPadding else Sizes.listPadding),
            Arrangement.spacedBy(Sizes.dmRowGap), if (large) Alignment.Top else Alignment.CenterVertically,
        ) {
            Faces(row.people, inCall = call != null)
            Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.dmRowLineGap)) {
                val beside: @Composable () -> Unit = {
                    if (row.muted) DillaText(
                        Words.cMuted(), Type.tabLabel, Modifier.border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusTag)).padding(horizontal = Sizes.tagPaddingHorizontal).unspoken(), Dilla.colors.textQuiet,
                    )
                    UnreadPill(mark)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap), verticalAlignment = Alignment.CenterVertically) {
                    DillaText(row.title, Type.row.copy(weight = BOLD), Modifier.weight(1f).unspoken(), if (row.muted) Colors.textStrong else Colors.text, TextAlign.Left, Shortening.Name, maxLines = 1)
                    if (!large && row.time.isNotEmpty()) DillaText(row.time, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
                }
                if (large) Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap), verticalAlignment = Alignment.CenterVertically) {
                    if (row.time.isNotEmpty()) DillaText(row.time, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet)
                    beside()
                }
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap), verticalAlignment = Alignment.CenterVertically) {
                    DillaText(call ?: last, Type.interfaceLarge, Modifier.weight(1f).unspoken(), if (call != null) Colors.liveText else if (isUnread) Colors.text else Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
                    if (!large) beside()
                }
            }
        }
    }
}

@Composable
private fun UnreadPill(mark: Mark) {
    val (text, ground) = when (mark) {
        Mark.None -> return
        is Mark.New -> "${mark.n}" to Colors.accent
        is Mark.Mention -> "@${mark.n}" to Colors.warn
    }
    Box(Modifier.sizeIn(minWidth = Sizes.unreadCount, minHeight = Sizes.unreadCount).background(ground, CircleShape).atLeastAsWideAsHigh().padding(horizontal = Sizes.unreadCountPadding), Alignment.Center) {
        DillaText(text, Type.extraSmall.copy(weight = BOLD), Modifier.unspoken(), Colors.inkOnAccent)
    }
}

/** One person with how they are, or the first two of a group. */
@Composable
private fun Faces(people: List<Person>, inCall: Boolean) {
    val one = people.singleOrNull()
    if (one != null) Box {
        Avatar(one, Sizes.avatarDmRow, speaking = inCall)
        if (!inCall) StatusDot(one.presence, Sizes.dmRowStatusDot, Modifier.align(Alignment.BottomEnd).offset(Sizes.statusDotOffset, Sizes.statusDotOffset))
    } else Box(Modifier.size(Sizes.avatarDmRow)) {
        people.firstOrNull()?.let { Avatar(it, Sizes.avatarDmRow * GROUP_FIRST) }
        people.getOrNull(1)?.let { Box(Modifier.align(Alignment.BottomEnd).background(Colors.ground, CircleShape).padding(Sizes.statusDotEdge)) { Avatar(it, Sizes.avatarDmRow / 2) } }
    }
}
/** 30 of 44, as drawn. */
private const val GROUP_FIRST = 0.68f

/** How somebody is, on their picture: none while they are offline. The words stand beside it or are said. */
@Composable
internal fun StatusDot(presence: Presence, size: Dp, modifier: Modifier = Modifier) {
    val color = when (presence) { Presence.Online -> Colors.live; Presence.Idle -> Colors.warn; Presence.DoNotDisturb -> Colors.danger; Presence.Offline -> return }
    Dot(color, size - Sizes.statusDotEdge * 2, modifier.background(Colors.ground, CircleShape).padding(Sizes.statusDotEdge))
}

@Composable
internal fun Presence.word(): String = when (this) {
    Presence.Online -> Words.presenceOnline()
    Presence.Idle -> Words.presenceIdle()
    Presence.DoNotDisturb -> Words.presenceDnd()
    Presence.Offline -> Words.presenceOffline()
}
