package chat.dilla.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.home.ActivityPlace
import chat.dilla.home.ActivityRow
import chat.dilla.home.Addressed
import chat.dilla.home.What

/** What somebody did, as one stop that leads there. [isNew]: with a dot. After a missed call stands a button of its own. */
@Composable
internal fun ActivityEntry(row: ActivityRow.Entry, isNew: Boolean, onOpen: () -> Unit, onCallBack: () -> Unit, modifier: Modifier = Modifier) {
    val large = Dilla.look.stacks
    val name = row.person?.name ?: Words.mentionUnknownUser()
    val lead = when ((row.what as? What.Mentioned)?.how) {
        Addressed.ByName -> Words.g4ActivityMentionedYou()
        Addressed.Reply -> Words.g4RepliedToYou()
        Addressed.Everyone -> Words.g4MentionedEveryone()
        Addressed.Unknown, null -> Words.g4WroteToYou()
    }
    val text = when (val what = row.what) {
        is What.Mentioned -> "$lead ${what.excerpt.writtenBy(null)}"
        is What.Wrote -> what.excerpt.writtenBy(null)
        What.MissedCall -> Words.g4ActivityMissedCall()
        What.Deleted -> Words.searchUnavailable()
    }
    val (where, spoken) = when (val place = row.place) {
        is ActivityPlace.Channel -> isolated(place.server).let { Pair("#${isolated(place.name)} · $it", "${isolated(place.name)} · $it") }
        is ActivityPlace.Group -> isolated(place.name).let { Pair(it, it) }
        ActivityPlace.Direct -> Words.activityDm().let { Pair(it, it) }
    }
    val said = listOfNotNull(Words.activityUnread().takeIf { isNew }, isolated(name), spoken, text, row.time).joinToString(" · ")
    val quiet = Dilla.colors.textQuiet
    Activity(isNew, Modifier.lineBelow(Dilla.colors.hairline), below = if (row.what == What.MissedCall) ({ SmallButton(Words.androidCallBack(), onCallBack) }) else null, modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = said }) {
        val time: @Composable () -> Unit = { DillaText(row.time, Type.extraSmall, Modifier.unspoken(), quiet) }
        val named: @Composable (Modifier) -> Unit = { DillaText(name, Type.body.copy(weight = if (isNew) BOLD else SEMI_BOLD), it.unspoken(), if (isNew) Colors.text else Colors.textStrong, TextAlign.Left, Shortening.Name, maxLines = 1) }
        if (large) {
            named(Modifier)
            DillaText(where, Type.extraSmall, Modifier.unspoken(), quiet)
            time()
        } else Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
            named(Modifier.alignByBaseline().atMost(NAME))
            DillaText(where, Type.extraSmall, Modifier.weight(1f).alignByBaseline().unspoken(), quiet, shorten = Shortening.Preview, maxLines = 1)
            Box(Modifier.alignByBaseline()) { time() }
        }
        val ink = if (!isNew) quiet else if (row.what == What.MissedCall) Colors.danger else if (row.what == What.Deleted) quiet else Dilla.colors.textBody
        val first = if (isNew && row.what is What.Mentioned) listOf(AnnotatedString.Range(SpanStyle(Colors.warn, fontWeight = FontWeight.SemiBold), 0, lead.length)) else emptyList()
        DillaText(text, Type.interfaceLarge, Modifier.unspoken(), ink, marks = { first })
    }
}

/** It leads nowhere, and a swipe to the left takes it away. A reader has that as an action. */
@Composable
internal fun ActivityGone(row: ActivityRow.Gone, isNew: Boolean, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val away = Words.shellBannerDismiss()
    val text = row.channel?.let { Words.cYouCanNoLongerSee(isolated(it)) } ?: Words.g4NoLongerSeeThatChannel()
    val said = listOfNotNull(Words.activityUnread().takeIf { isNew }, text).joinToString(" · ")
    SwipeToRead(enabled = true, away, onDismiss) {
        Activity(isNew, Modifier.lineBelow(Dilla.colors.hairline), below = null, modifier.semantics(mergeDescendants = true) {
            spokenName = said
            customActions = listOf(CustomAccessibilityAction(away) { onDismiss(); true })
        }) { DillaText(text, Type.interfaceLarge, Modifier.unspoken(), Dilla.colors.textQuiet) }
    }
}

/** The dot stands beside the first line, and what has none begins where the others do. [below]: a button, at the right, and with large text under the text. */
@Composable
private fun Activity(isNew: Boolean, modifier: Modifier, below: (@Composable () -> Unit)?, press: Modifier, content: @Composable () -> Unit) {
    val large = Dilla.look.stacks
    val frame: @Composable (Modifier) -> Unit = { width ->
        Row(width.then(press).heightIn(min = Sizes.touchTarget).padding(start = Sizes.marginRow, top = Sizes.activityRowPaddingVertical, end = Sizes.marginRow, bottom = Sizes.activityRowPaddingVertical), Arrangement.spacedBy(Sizes.memberRowGap)) {
            Box(Modifier.width(Sizes.activityDot).padding(top = Sizes.activityDotTop)) { if (isNew) Dot(Colors.accent, Sizes.activityDot) }
            Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.rowPreviewGap)) { content() }
        }
    }
    if (below == null) Box(modifier.fillMaxWidth()) { frame(Modifier.fillMaxWidth()) }
    else if (large) Column(modifier.fillMaxWidth()) { frame(Modifier.fillMaxWidth()); Box(Modifier.padding(start = Sizes.marginRow + Sizes.activityDot + Sizes.memberRowGap, bottom = Sizes.activityRowPaddingVertical)) { below() } }
    else Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) { frame(Modifier.weight(1f)); Box(Modifier.padding(end = Sizes.marginRow)) { below() } }
}

/** The part of a first line that a name takes at most. */
internal const val NAME = 0.6f
