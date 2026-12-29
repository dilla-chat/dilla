package chat.dilla.conversation

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import chat.dilla.components.DayLine
import chat.dilla.components.MessageView
import chat.dilla.components.NewMessagesLine
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.Sign
import chat.dilla.components.Spinner
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.rememberStill
import chat.dilla.components.shadowed
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.floats
import chat.dilla.design.isolated
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageRow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

private enum class RowKind { Day, New, Message, MissedCall, Beginning, Older, Typing }
/** What a list keeps of a row: it has to fit into a saved state. */
private val ConversationRow.key: Any get() = when (this) {
    is ConversationRow.Day -> RowKind.Day to id
    ConversationRow.New -> RowKind.New
    is ConversationRow.Message -> RowKind.Message to message.id
    is ConversationRow.MissedCall -> RowKind.MissedCall to id
    ConversationRow.Beginning -> RowKind.Beginning
    is TypingRow -> RowKind.Typing
}

/**
 * The newest is at the bottom, and the list is laid from there: so nothing moves when older ones come at its other end, nor when the keyboard takes room.
 * The first place is the newest row, in the list and in all numbers here. Whoever is at the bottom sees what comes there; whoever has gone up stays where they are.
 */
@Composable
internal fun MessageList(place: Place, content: Content.Rows, typing: Typing?, hasNews: Boolean, comesIn: Boolean, send: (ConversationAction) -> Unit) = BoxWithConstraints(Modifier.fillMaxSize().then(fadingIn(comesIn))) {
    val room = with(LocalDensity.current) { maxHeight.roundToPx() }
    val now = remember(content.rows, typing) { (if (typing == null) content.rows else content.rows + TypingRow(typing)).asReversed() }
    // Only the first composition asks where it begins.
    val drawn = remember { DrawnRows(now) }
    val list = rememberSaveable(saver = drawn.saver { startOf(content, now, room) }) { startOf(content, now, room) }
    val still = rememberStill(now, list, edge = Sizes.touchTarget, isBelow = { it is TypingRow }) { it.key }
    val rows = still.rows
    SideEffect { drawn.rows = rows }
    // Of how many messages each row is, and which. The lines between them are none.
    val places = remember(still.rows) { var before = 0; IntArray(rows.size).also { for (at in rows.indices.reversed()) it[at] = if (rows[at] is ConversationRow.Message) before++ else -1 } }
    val count = if (content.older == Older.None) places.count { it >= 0 } else -1
    val found = (content.startAt as? StartAt.Message)?.id
    var isTinted by rememberSaveable { mutableStateOf(found != null) }
    if (isTinted) LaunchedEffect(Unit) { delay(TINT); isTinted = false }
    val tell by rememberUpdatedState(send)
    AskForOlder(list, rows, content.older, send)
    FollowOwn(list, rows)
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(count), list, contentPadding = PaddingValues(top = if (hasNews) Sizes.listPadding + Sizes.fileCard * (if (Dilla.look.stacks) 2 else 1) + Sizes.shadowFloatingBlur else Sizes.listPadding / 2, bottom = Sizes.listPadding / 2), reverseLayout = true) {
        itemsIndexed(rows, key = { _, row -> row.key }, contentType = { _, row -> row::class }) { at, row ->
            when (row) {
                is ConversationRow.Day -> DayLine(row.day)
                ConversationRow.New -> NewMessagesLine()
                is ConversationRow.Message -> {
                    val id = row.message.id
                    val act = remember(id, send) { { action: MessageAction -> send(ConversationAction.Act(id, action)) } }
                    MessageView(row.message, act, Modifier.itemOfList(places[at]).then(if (isTinted && id == found) Modifier.background(Colors.tintFound) else Modifier))
                }
                is ConversationRow.MissedCall -> MissedCall(row.time) { send(ConversationAction.CallBack(row.id)) }
                ConversationRow.Beginning -> Beginning(place)
                is TypingRow -> TypingLine(row.typing)
            }
        }
        if (content.older != Older.None) item(key = RowKind.Older, contentType = Older::class) { if (content.older == Older.NotNow) AskAgain { send(ConversationAction.LoadOlder) } else OlderLine() }
    }
    val edge = with(LocalDensity.current) { Sizes.touchTarget.roundToPx() }
    val isDown by remember(list, rows) { derivedStateOf { list.seenOf(rows).run { row == 0 && hidden <= edge } } }
    LaunchedEffect(isDown) { tell(ConversationAction.AtNewest(isDown)) }
    ToNewest(list, rows, isDown, Modifier.align(Alignment.BottomCenter))
}

/** Who is typing is the lowest row and none of the conversation: this many places of the list come before its newest row. Everything that counts rows counts from there. */
private val List<ConversationRow>.below: Int get() = if (firstOrNull() is TypingRow) 1 else 0
/** The lowest row in sight, counted from the newest, and how much of it is out of sight. */
private class Seen(val row: Int, val hidden: Int)
private fun LazyListState.seenOf(rows: List<ConversationRow>): Seen = (firstVisibleItemIndex - rows.below).let { if (it < 0) Seen(0, 0) else Seen(it, firstVisibleItemScrollOffset) }

/** Which row was where, and not which number: while the page is put away others may come below it. */
private class DrawnRows(var rows: List<ConversationRow>) {
    fun saver(orElse: () -> LazyListState) = Saver<LazyListState, List<Any>>(
        save = { list ->
            val seen = list.seenOf(rows)
            rows.getOrNull(rows.below + seen.row)?.takeIf { seen.row > 0 || seen.hidden > 0 }?.let { arrayListOf(it.key, seen.hidden) } ?: arrayListOf()
        },
        restore = { kept ->
            // At the newest it opens at the newest.
            if (kept.isEmpty()) LazyListState()
            else rows.indexOfFirst { it.key == kept[0] }.takeIf { it >= 0 }?.let { LazyListState(it, kept[1] as Int) } ?: orElse()
        },
    )
}

/** So long is a message tinted that somebody was led to, in milliseconds. */
private const val TINT = 2000L

/** Rows below the first place are laid out from there up: with a room in front of it, a row stands that far above the lower edge. */
private fun startOf(content: Content.Rows, rows: List<ConversationRow>, room: Int): LazyListState {
    val at = when (val start = content.startAt) {
        StartAt.Newest -> -1
        StartAt.New -> rows.indexOfFirst { it == ConversationRow.New }
        is StartAt.Message -> rows.indexOfFirst { it is ConversationRow.Message && it.message.id == start.id }
    }
    if (at < 0) return LazyListState()
    return LazyListState(at, -(room * if (content.startAt == StartAt.New) NEAR_THE_TOP else IN_THE_MIDDLE).toInt())
}
private const val NEAR_THE_TOP = 0.85f
private const val IN_THE_MIDDLE = 0.5f

/** Once for each oldest row, and again after an answer that brought none. */
@Composable
private fun AskForOlder(list: LazyListState, rows: List<ConversationRow>, older: Older, send: (ConversationAction) -> Unit) {
    val now by rememberUpdatedState(send)
    val drawn by rememberUpdatedState(rows)
    if (older == Older.Offered) LaunchedEffect(rows.last().key, rows.size - rows.below) {
        // What was laid out before these rows came says nothing of where they end.
        snapshotFlow { list.layoutInfo.run { totalItemsCount == drawn.size + 1 && (visibleItemsInfo.lastOrNull()?.index ?: 0) >= totalItemsCount - ROWS_BEFORE_THE_END } }.first { it }
        now(ConversationAction.LoadOlder)
    }
}
private const val ROWS_BEFORE_THE_END = 20

/** The first message of [rows], which begin with the newest. */
private fun newestOf(rows: List<ConversationRow>): MessageRow? = rows.firstNotNullOfOrNull { (it as? ConversationRow.Message)?.message }

/** What a person has just sent from here they see, wherever they were. One that was written elsewhere, or that stood there before, moves nobody. */
@Composable
private fun FollowOwn(list: LazyListState, rows: List<ConversationRow>) {
    val waiting = remember(rows) { rows.asSequence().drop(rows.below).map { (it as? ConversationRow.Message)?.message }.takeWhile { it != null && it.own && it.isOnItsWay }.mapNotNull { it?.id }.toList() }
    val before = remember { mutableStateOf(waiting.toSet()) }
    SideEffect {
        val isNew = waiting.firstOrNull()?.let { it !in before.value } == true
        before.value = waiting.toSet()
        if (isNew) list.requestScrollToItem(0)
    }
}

/** The rows come in where they belong, once: not when they were there from the start. */
@Composable
private fun fadingIn(comesIn: Boolean): Modifier {
    val time = Dilla.tween<Float>(Motion.messagesAfterWaiting)
    val light = remember { Animatable(if (comesIn && time.durationMillis > 0) 0f else 1f) }
    LaunchedEffect(Unit) { light.animateTo(1f, time) }
    return Modifier.graphicsLayer { alpha = light.value }
}

@Composable
private fun OlderLine() = Row(Modifier.fillMaxWidth().heightIn(min = Sizes.olderLine).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.messageAvatarGap, Alignment.CenterHorizontally), Alignment.CenterVertically) {
    Spinner()
    DillaText(Words.shellLogLoading(), Type.extraSmall, color = Dilla.colors.textQuiet)
}

@Composable
private fun AskAgain(onAsk: () -> Unit) = Box(Modifier.fillMaxWidth(), Alignment.Center) { TextButton(Words.shellLogEarlier(), onAsk) }

/** Shown to whoever has gone up by some rows or by half a page, and at once where something came that they do not see. A reader has it before the messages, as it would come among them. */
@Composable
private fun ToNewest(list: LazyListState, rows: List<ConversationRow>, isDown: Boolean, modifier: Modifier) {
    val newest = newestOf(rows)?.id
    val seen = remember { mutableStateOf(newest) }
    if (isDown) SideEffect { seen.value = newest }
    val isFar by remember(list, rows) { derivedStateOf { list.seenOf(rows).run { row >= ROWS_AWAY || hidden > list.layoutInfo.viewportSize.height / 2 } } }
    // Over the few lines that the keyboard leaves it would hide what one reads.
    val least = with(LocalDensity.current) { (Sizes.touchTarget * 3).roundToPx() }
    val hasRoom by remember(list) { derivedStateOf { list.layoutInfo.viewportSize.height >= least } }
    if (!hasRoom || !isFar && (isDown || seen.value == newest)) return
    val scope = rememberCoroutineScope()
    val shape = RoundedCornerShape(Sizes.touchTarget / 2)
    FlowRow(
        modifier.semantics { isTraversalGroup = true; traversalIndex = -1f }.padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.marginBanner).floats().shadowed(shape, Sizes.shadowLowY, Sizes.shadowLowBlur, Sizes.shadowLowOpacity)
            .background(Colors.surfaceHigh, shape).border(1.dp, Dilla.colors.controlEdge, shape).heightIn(min = Sizes.touchTarget)
            // From far away nobody wants to see all of it go by.
            .clickable(null, Touch.raised(Sizes.touchTarget / 2), role = Role.Button) { scope.launch { list.scrollToItem(0) } }.padding(horizontal = Sizes.marginRow),
        // Side by side, or with large letters one above the other.
        Arrangement.spacedBy(Sizes.chipGap, Alignment.CenterHorizontally), Arrangement.Center, Alignment.CenterVertically,
    ) {
        DillaText(Words.layoutLogOlder(), Type.`interface`, color = Dilla.colors.textQuiet)
        DillaText(Words.layoutLogJump(), Type.`interface`.copy(weight = SEMI_BOLD), color = Dilla.colors.accentSign)
    }
}
private const val ROWS_AWAY = 3

@Composable
private fun Beginning(place: Place) = Column(Modifier.fillMaxWidth().padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.messageAvatarGap)) {
    if (place is Place.Channel) {
        Box(Modifier.size(Sizes.beginningDisc).background(Colors.surfaceHigh, CircleShape), Alignment.Center) { DillaText("#", Type.heading, Modifier.unspoken(), Colors.textStrong) }
        DillaText(Words.shellLogWelcome(isolated(place.name)), Type.large, Modifier.padding(top = Sizes.marginRow).semantics { heading() }, Colors.text)
        DillaText(Words.d1ThisIsWhereTheChannel(), Type.interfaceLarge, Modifier.padding(top = Sizes.messagePaddingBottom), Dilla.colors.textQuiet)
    }
}

@Composable
private fun MissedCall(time: String, onCallBack: () -> Unit) = Row(
    Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.messagePaddingBottom).fillMaxWidth().border(1.dp, Dilla.colors.cardEdge, RoundedCornerShape(Sizes.radiusRow)).padding(horizontal = Sizes.fileCardGap),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    Sign(Icons.call, Sizes.spinner, Dilla.colors.textQuiet)
    DillaText(Words.k4MissedCallTime(time), Type.`interface`, Modifier.weight(1f), Colors.textStrong)
    TextButton(Words.androidCallBack(), onCallBack)
}
