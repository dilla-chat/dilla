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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.DASH
import chat.dilla.components.DayLine
import chat.dilla.components.MessageView
import chat.dilla.components.NewMessagesLine
import chat.dilla.components.Once
import chat.dilla.components.RemovedInPlace
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SharedByLine
import chat.dilla.components.Sign
import chat.dilla.components.Spinner
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.WordButton
import chat.dilla.components.betweenGroups
import chat.dilla.components.dashed
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.FIRST_ROWS
import chat.dilla.components.isNearTheFirst
import chat.dilla.components.rememberStill
import chat.dilla.components.rows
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
import chat.dilla.design.style
import chat.dilla.design.stepped
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.dropWhile
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

private enum class RowKind { Replies, FirstMissing, Day, New, Message, MissedCall, Beginning, Older, NotOnThisPhone, GettingEarlier, SharedBy, Gap }
/** What a list keeps of a row: it has to fit into a saved state. */
internal val ConversationRow.key: Any get() = when (this) {
    is ConversationRow.Day -> RowKind.Day to id
    ConversationRow.New -> RowKind.New
    is ConversationRow.Message -> RowKind.Message to message.id
    is ConversationRow.MissedCall -> RowKind.MissedCall to id
    ConversationRow.Beginning -> RowKind.Beginning
    is ConversationRow.Replies -> RowKind.Replies
    ConversationRow.FirstMissing -> RowKind.FirstMissing
    is ConversationRow.NotOnThisPhone -> RowKind.NotOnThisPhone
    ConversationRow.GettingEarlier -> RowKind.GettingEarlier
    is ConversationRow.SharedBy -> RowKind.SharedBy to id
    is ConversationRow.Gap -> RowKind.Gap to id
}

/**
 * The newest is at the bottom, and the list is laid from there: so nothing moves when older ones come at its other end, nor when the keyboard takes room.
 * The first place is the newest row, in the list and in all numbers here. Whoever is at the bottom sees what comes there; whoever has gone up stays where they are.
 * [given]: the rows of the [content]. [hold] keeps them there also while something comes and goes below the list.
 */
@Composable
internal fun MessageList(place: Place, content: Content.Rows, given: Once<ConversationRow>, hold: Hold, hasNews: Boolean, comesIn: Boolean, send: (ConversationAction) -> Unit) = BoxWithConstraints(Modifier.fillMaxSize().then(fadingIn(comesIn))) {
    val room = with(LocalDensity.current) { maxHeight.roundToPx() }
    val now = remember(given) { given.reversed() }
    // Only the first composition asks where it begins.
    val drawn = remember { DrawnRows(now.rows) }
    val list = rememberSaveable(saver = drawn.saver { startOf(content, now.rows, room) }) { startOf(content, now.rows, room) }
    val still = rememberStill(now, list, edge = Sizes.touchTarget)
    val rows = still.rows
    SideEffect { drawn.rows = rows }
    // Of how many messages each row is, and which. The lines between them are none.
    val places = remember(still.rows) { var before = 0; IntArray(rows.size).also { for (at in rows.indices.reversed()) it[at] = if (rows[at] is ConversationRow.Message) before++ else -1 } }
    val count = if (content.older == Older.None) places.count { it >= 0 } else -1
    val goal = content.startAt as? StartAt.Message
    val found = goal?.id
    // How often somebody was led somewhere, as far as that is over: they are there, or have given it up, or it never comes. The first drawing is there if the row was.
    var reached by rememberSaveable { mutableStateOf(goal?.number?.takeIf { now.rows.placeOf(goal) >= 0 }) }
    var isTinted by rememberSaveable { mutableStateOf(reached != null) }
    if (isTinted) LaunchedEffect(reached) { delay(TINT); isTinted = false }
    // Whoever was led to a message that is not there any more reads why, for as long as they look at its place.
    var gone by rememberSaveable { mutableStateOf(found?.takeIf { reached != null }) }
    val waits = goal != null && goal.number != reached
    val at = remember(rows, goal, waits) { if (goal == null || !waits) -1 else rows.placeOf(goal) }
    if (at >= 0) LaunchedEffect(goal) {
        // A finger that takes the list meanwhile ends it as well.
        try {
            list.scrollToItem(at, -(room * IN_THE_MIDDLE).toInt())
            isTinted = true
            gone = goal?.id
        } finally { reached = goal?.number }
    } else if (waits && content.older == Older.None) LaunchedEffect(goal) {
        hold.misses()
        reached = goal?.number
    } else if (waits) LaunchedEffect(goal) {
        // Whoever scrolls or writes meanwhile goes on from there, and is not taken away later.
        val before = hold.written
        snapshotFlow { list.isScrollInProgress to hold.written }.dropWhile { (moves, written) -> moves && written == before }.first { (moves, written) -> moves || written != before }
        reached = goal?.number
    }
    val isGone = remember(rows, gone) { gone != null && rows.any { it is ConversationRow.Message && it.message.id == gone && it.message.body is MessageBody.Deleted } }
    if (isGone) LaunchedEffect(gone) {
        val key = RowKind.Message to gone
        val (row, hidden) = list.firstVisibleItemIndex to list.firstVisibleItemScrollOffset
        snapshotFlow { (list.firstVisibleItemIndex != row || list.firstVisibleItemScrollOffset != hidden) && list.layoutInfo.visibleItemsInfo.none { it.key == key } }.first { it }
        gone = null
    }
    SideEffect { hold.leadsToRemoved = isGone }
    DisposableEffect(hold) { onDispose { hold.leadsToRemoved = false } }
    val tell by rememberUpdatedState(send)
    AskForOlder(list, rows, content.older, send)
    if (content.older == Older.Failed) AskOnComingBack(list) { tell(ConversationAction.LoadOlder) }
    FollowOwn(list, rows)
    // Round 5 (R5-B): from the header's line to the first day line or group message-list-top, of which the first row has one line of
    // the body above it already; under the last message message-list-bottom.
    val top = (stepped(Sizes.messageListTop, Sizes.messageListTopSmallest, Sizes.messageListTopLarge) - betweenGroups()).coerceAtLeast(0.dp)
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(count), list, contentPadding = PaddingValues(top = if (hasNews) Sizes.listPadding + Sizes.fileCard * (if (Dilla.look.stacks) 2 else 1) + Sizes.shadowFloatingBlur else top, bottom = Sizes.messageListBottom), reverseLayout = true, verticalArrangement = if (place is Place.Thread) Arrangement.Top else Arrangement.Bottom) {
        rows(still) { at, row ->
            when (row) {
                is ConversationRow.Day -> DayLine(row.day)
                ConversationRow.New -> NewMessagesLine()
                is ConversationRow.Message -> {
                    val id = row.message.id
                    val act = remember(id, send) { { action: MessageAction -> send(ConversationAction.Act(id, action)) } }
                    val view: @Composable (MessageRow, Boolean) -> Unit = { message, isLive -> MessageView(message, if (isLive) act else ({}), Modifier.itemOfList(places[at]).then(if (isTinted && id == found) Modifier.background(Colors.tintFound) else Modifier)) }
                    if (place is Place.Thread) RemovedInPlace(row.message, { it.body is MessageBody.Deleted }, view) else view(row.message, true)
                }
                is ConversationRow.MissedCall -> MissedCall(row.time) { send(ConversationAction.CallBack(row.id)) }
                ConversationRow.Beginning -> Beginning(place)
                is ConversationRow.Replies -> RepliesLine(row.count)
                ConversationRow.FirstMissing -> FirstMissing()
                is ConversationRow.NotOnThisPhone -> NotOnThisPhone(row.date)
                ConversationRow.GettingEarlier -> GettingEarlier()
                is ConversationRow.SharedBy -> SharedByLine(row.name)
                is ConversationRow.Gap -> DillaText(if (row.why == WhyGap.Unchecked) Words.historyUnchecked() else Words.historyGap(), Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.messagePaddingBottom), Dilla.colors.textQuiet)
            }
        }
        if (content.older != Older.None) item(key = RowKind.Older, contentType = Older::class) { if (content.older == Older.Failed) AskAgain { send(ConversationAction.LoadOlder) } else OlderLine() }
    }
    val edge = with(LocalDensity.current) { Sizes.touchTarget.roundToPx() }
    // Down is less than a touch target from the newest row's end. A message of a group is lower than that (round 5): the row before it counts too.
    val newest = remember(list) { IntArray(FIRST_ROWS) }
    val isDown by remember(list, rows) { derivedStateOf { list.isNearTheFirst(edge, newest) } }
    SideEffect { hold.of(list, isDown, still.isTouched) }
    LaunchedEffect(isDown) { tell(ConversationAction.AtNewest(isDown)) }
    ToNewest(list, rows, isDown, Modifier.align(Alignment.BottomCenter))
}
private fun List<ConversationRow>.placeOf(goal: StartAt.Message) = indexOfFirst { it is ConversationRow.Message && it.message.id == goal.id }

/** What stands below the list takes height from it while it is there. At the newest the list goes up and down with it; further up nothing on it moves. */
@Stable
internal class Hold {
    private var list by mutableStateOf<LazyListState?>(null)
    private var isTouched by mutableStateOf(false)
    private var isDown by mutableStateOf(true)
    /** At rest at the newest message. */
    val isAtNewest: Boolean get() = isDown && !isMoving
    private var height: Int? = null
    /** How often something was written or sent here. */
    var written by mutableIntStateOf(0)
        private set
    fun writes() { written++ }
    /** How often a message was not there any more that somebody wanted to go to or chose something for, and how often that was told. */
    var missed by mutableIntStateOf(0)
        private set
    var toldOf by mutableIntStateOf(0)
    fun misses() { missed++ }
    /** Somebody was led to the place of a message that was removed, and still looks at it. */
    var leadsToRemoved by mutableStateOf(false)
    /** What comes or goes meanwhile waits: it would move what is under a finger. */
    val isMoving: Boolean get() = isTouched || list?.isScrollInProgress == true

    fun of(list: LazyListState, isDown: Boolean, isTouched: Boolean) {
        this.list = list
        this.isDown = isDown
        this.isTouched = isTouched
    }
    /** Told before the list is laid out in what is left, so that both happen in one frame. */
    fun becomes(height: Int) {
        val more = height - (this.height ?: height)
        this.height = height
        if (more != 0 && !isDown) Snapshot.withoutReadObservation { list?.run { requestScrollToItem(firstVisibleItemIndex, firstVisibleItemScrollOffset + more) } }
    }
}

/** Which row was where, and not which number: while the page is put away others may come below it. */
private class DrawnRows(var rows: List<ConversationRow>) {
    fun saver(orElse: () -> LazyListState) = Saver<LazyListState, List<Any>>(
        save = { list ->
            val (row, hidden) = list.firstVisibleItemIndex to list.firstVisibleItemScrollOffset
            rows.getOrNull(row)?.takeIf { row > 0 || hidden > 0 }?.let { arrayListOf(it.key, hidden) } ?: arrayListOf()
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
        is StartAt.Message -> rows.placeOf(start)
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
    if (older == Older.Offered) LaunchedEffect(rows.last().key, rows.size) {
        // What was laid out before these rows came says nothing of where they end.
        snapshotFlow { list.layoutInfo.run { totalItemsCount == drawn.size + 1 && (visibleItemsInfo.lastOrNull()?.index ?: 0) >= totalItemsCount - ROWS_BEFORE_THE_END } }.first { it }
        now(ConversationAction.LoadOlder)
    }
}
private const val ROWS_BEFORE_THE_END = 20

/** Once the row that says what did not come has been out of sight, coming back to it is asking again. */
@Composable
private fun AskOnComingBack(list: LazyListState, onAsk: () -> Unit) {
    val ask by rememberUpdatedState(onAsk)
    LaunchedEffect(Unit) {
        val isSeen = snapshotFlow { list.layoutInfo.visibleItemsInfo }.filter { it.isNotEmpty() }.map { it.last().key == RowKind.Older }
        isSeen.first { !it }
        isSeen.first { it }
        ask()
    }
}

/** The first message of [rows], which begin with the newest. */
private fun newestOf(rows: List<ConversationRow>): MessageRow? = rows.firstNotNullOfOrNull { (it as? ConversationRow.Message)?.message }

/** What a person has just sent from here they see, wherever they were. One that was written elsewhere, or that stood there before, moves nobody. */
@Composable
private fun FollowOwn(list: LazyListState, rows: List<ConversationRow>) {
    val waiting = remember(rows) { rows.asSequence().map { (it as? ConversationRow.Message)?.message }.takeWhile { it != null && it.own && it.isOnItsWay }.mapNotNull { it?.id }.toList() }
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
internal fun OlderLine(modifier: Modifier = Modifier) = Row(modifier.fillMaxWidth().heightIn(min = Sizes.olderLine).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.messageAvatarGap, Alignment.CenterHorizontally), Alignment.CenterVertically) {
    Spinner()
    DillaText(Words.shellLogLoading(), Type.extraSmall, color = Dilla.colors.textQuiet)
}

@Composable
private fun AskAgain(onAsk: () -> Unit) = FlowRow(
    Modifier.fillMaxWidth().padding(start = Sizes.marginRow, end = Sizes.marginRow - Sizes.toastButtonPadding), Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically,
) {
    DillaText(Words.d1OlderMessagesOlderMessagesCouldNotBe(), Type.`interface`, Modifier.weight(1f), Colors.textStrong)
    WordButton(Words.j1TryAgain(), onAsk)
}

/** Shown to whoever has gone up by some rows or by half a page, and at once where something came that they do not see. A reader has it before the messages, as it would come among them. */
@Composable
private fun ToNewest(list: LazyListState, rows: List<ConversationRow>, isDown: Boolean, modifier: Modifier) {
    val newest = newestOf(rows)?.id
    val seen = remember { mutableStateOf(newest) }
    if (isDown) SideEffect { seen.value = newest }
    val isFar by remember(list, rows) { derivedStateOf { list.firstVisibleItemIndex >= ROWS_AWAY || list.firstVisibleItemScrollOffset > list.layoutInfo.viewportSize.height / 2 } }
    // Over the few lines that the keyboard leaves it would hide what one reads.
    val least = with(LocalDensity.current) { (Sizes.touchTarget * if (Dilla.look.stacks) 6 else 3).roundToPx() }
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

/** Above the first message. [isAll]: nobody has written there yet, and all of it is one stop. */
@Composable
internal fun Beginning(place: Place, modifier: Modifier = Modifier, isAll: Boolean = false) = Column(
    modifier.fillMaxWidth().then(if (isAll) Modifier.semantics(mergeDescendants = true) {} else Modifier).padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.messageAvatarGap),
) {
    val title = when (place) { is Place.Channel -> Words.shellLogWelcome(isolated(place.name)); is Place.Dm -> isolated(place.person.name); is Place.Group -> isolated(place.title); is Place.Thread -> Words.threadTitle() }
    if (place is Place.Channel) Box(Modifier.size(Sizes.beginningDisc).background(Colors.surfaceHigh, CircleShape), Alignment.Center) { DillaText("#", Type.heading, Modifier.unspoken(), Colors.textStrong) }
    if (place is Place.Dm) Avatar(place.person, Sizes.beginningDisc)
    DillaText(title, Type.large, Modifier.padding(top = Sizes.marginRow).semantics { heading() }, Colors.text)
    if (place is Place.Dm) DillaText("@${isolated(place.person.handle)}", Type.`interface`, Modifier.padding(top = Sizes.textGapSmall), Dilla.colors.textQuiet)
    DillaText(if (place is Place.Channel) Words.d1ThisIsWhereTheChannel() else Words.shellLogWelcomeDmBody(), Type.interfaceLarge, Modifier.padding(top = if (place is Place.Channel) Sizes.messagePaddingBottom else Sizes.fieldGap), Dilla.colors.textQuiet)
    if (isAll && place is Place.Channel) BasicText(Words.shellLogEmptyMade(), Modifier.padding(top = Sizes.fieldGap), Type.`interface`.style(Dilla.colors.textQuiet).copy(fontStyle = FontStyle.Italic))
}

/** One stop. It leads nowhere: the backup is in the settings of a device that still has them. */
@Composable
private fun NotOnThisPhone(date: String) = Column(
    Modifier.fillMaxWidth().padding(start = Sizes.marginBanner, top = Sizes.rowPreviewGap, end = Sizes.marginBanner, bottom = Sizes.listPadding).dashed(DASH, Dilla.colors.controlEdge, Sizes.radiusButton).semantics(mergeDescendants = true) {}.padding(Sizes.fieldPadding),
) {
    DillaText(Words.s42MessagesBeforeDateAreNot(date), Type.`interface`.copy(weight = SEMI_BOLD), color = Colors.textStrong)
    DillaText(Words.s42TheyComeOnlyFromYour(), Type.`interface`, color = Dilla.colors.textQuiet)
}

@Composable
private fun GettingEarlier() = Row(
    Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}.padding(start = Sizes.marginRow, top = Sizes.listPadding, end = Sizes.marginRow), Arrangement.spacedBy(Sizes.messageAvatarGap), Alignment.CenterVertically,
) {
    Spinner()
    DillaText(Words.historyLoading(), Type.extraSmall, color = Dilla.colors.textQuiet)
}

/** What was answered begins here. */
@Composable
private fun RepliesLine(count: Int) = Row(
    Modifier.fillMaxWidth().padding(start = Sizes.marginRow, top = Sizes.messagePaddingTop, end = Sizes.marginRow, bottom = Sizes.rowPreviewGap).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically,
) {
    DillaText(if (count == 0) Words.threadNoReplies() else Words.threadSummaryOther(count), Type.extraSmall, color = Dilla.colors.textQuiet)
    Box(Modifier.weight(1f).height(1.dp).background(Dilla.colors.hairline))
}

@Composable
private fun FirstMissing() = Box(
    Modifier.fillMaxWidth().padding(start = Sizes.marginRow, top = Sizes.messagePaddingTop, end = Sizes.marginRow, bottom = Sizes.messagePaddingBottom).dashed(DASH, Dilla.colors.controlEdge, Sizes.radiusButton).padding(Sizes.fieldPadding),
) { DillaText(Words.threadRootMissing(), Type.interfaceLarge, color = Colors.textStrong) }

@Composable
private fun MissedCall(time: String, onCallBack: () -> Unit) = Row(
    Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.messagePaddingBottom).fillMaxWidth().border(1.dp, Dilla.colors.cardEdge, RoundedCornerShape(Sizes.radiusRow)).padding(horizontal = Sizes.fileCardGap),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    Sign(Icons.call, Sizes.spinner, Dilla.colors.textQuiet)
    DillaText(Words.k4MissedCallTime(time), Type.`interface`, Modifier.weight(1f), Colors.textStrong)
    TextButton(Words.androidCallBack(), onCallBack)
}
