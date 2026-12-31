package chat.dilla.components

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusTarget
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.IntrinsicMeasurable
import androidx.compose.ui.layout.IntrinsicMeasureScope
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.spokenName
import chat.dilla.design.time
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch

/** Whether a sheet is wanted, and whom it tells that it has gone. */
private class SheetTurn(val isOpen: Boolean, val focus: FocusRequester, val onGone: () -> Unit)
private val LocalSheetTurn = staticCompositionLocalOf<SheetTurn> { error("no SheetOver around this sheet") }
/** Where the bar at the top of the page ends, in pixels from its upper edge: a list of actions leaves that in sight. */
private val LocalBarEnd = staticCompositionLocalOf<MutableIntState?> { null }
/** For the bar at the top of a page. */
@Composable
internal fun Modifier.barOfPage(): Modifier {
    val end = LocalBarEnd.current ?: return this
    return onPlaced { end.intValue = (it.positionInRoot().y + it.size.height).roundToInt() }
}

/**
 * A [page], and over it the [sheet] while there is one. Meanwhile neither a finger, a keyboard nor a screen reader gets to the page; when
 * the sheet goes, the focus is where it was. The sheet that goes is drawn on its way out as it was last.
 */
@Composable
fun SheetOver(sheet: (@Composable () -> Unit)?, modifier: Modifier = Modifier, page: @Composable () -> Unit) {
    val isOpen by rememberUpdatedState(sheet != null)
    val (behind, over) = remember { FocusRequester() to FocusRequester() }
    val kept = remember { Kept() }
    val barEnd = remember { mutableIntStateOf(0) }
    var isThere by remember { mutableStateOf(false) }
    if (sheet != null) {
        kept.sheet = sheet
        if (!isThere) isThere = true
    }
    LaunchedEffect(sheet != null) {
        if (sheet != null) {
            behind.saveFocusedChild()
            over.requestFocus()
        } else if (isThere) behind.restoreFocusedChild()
    }
    Box(modifier.fillMaxSize()) {
        Box(
            Modifier.fillMaxSize().focusRequester(behind).focusProperties { onEnter = { if (isOpen) cancelFocusChange() } }.focusGroup()
                .then(if (sheet == null) Modifier else Modifier.clearAndSetSemantics {}),
        ) { CompositionLocalProvider(LocalBarEnd provides barEnd) { page() } }
        if (isThere) CompositionLocalProvider(LocalSheetTurn provides SheetTurn(sheet != null, over) { isThere = false }, LocalBarEnd provides barEnd) { kept.sheet?.invoke() }
    }
}
private class Kept(var sheet: (@Composable () -> Unit)? = null)

/**
 * A page over the page, inside a [SheetOver], as for a picture. It comes and goes by its light alone. [ground]: what lies behind it, read while it is drawn, so that a finger can take its light away.
 */
@Composable
internal fun PageOver(title: String, onClose: () -> Unit, ground: () -> Color, content: @Composable () -> Unit) {
    val turn = LocalSheetTurn.current
    val isOpen by rememberUpdatedState(turn.isOpen)
    var light by remember { mutableFloatStateOf(FAINT) }
    val time = Dilla.tween<Float>(Motion.dialog)
    BackHandler(turn.isOpen, onClose)
    LaunchedEffect(turn.isOpen) {
        animate(light, if (turn.isOpen) 1f else 0f, animationSpec = time) { now, _ -> light = now }
        if (!turn.isOpen) turn.onGone()
    }
    // As with a sheet: once it leaves it takes no finger any more, and is not read.
    val gone = Modifier.pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { if (!isOpen) it.consume() } } }
        .then(if (turn.isOpen) Modifier else Modifier.clearAndSetSemantics {})
    Box(
        Modifier.fillMaxSize().then(gone).graphicsLayer { alpha = light }.drawBehind { drawRect(ground()) }
            .focusRequester(turn.focus).focusProperties { onExit = { if (isOpen) cancelFocusChange() } }.focusTarget().semantics { paneTitle = title; isTraversalGroup = true },
    ) { content() }
}

/** Small is as high as what it holds. Half can be pulled up to full, and is for a list that scrolls by itself. */
enum class SheetSize { Small, Half, Full }

/** How a sheet shows its title. A reader hears it first in any case. */
enum class SheetTitle { Large, Label, Unseen, /** The content begins with it. */ Within }

/** Where a sheet stands: 0 is out of sight, 1 where it opened, and 2, if it has as much, pulled up. */
private class SheetPlace(private val top: Int) {
    var at by mutableFloatStateOf(0f)
        private set
    /** Under 1 only while it fades, which is how it comes and goes with reduced motion. */
    var light by mutableFloatStateOf(1f)
        private set
    /** In pixels, from 0 to 1 and from there to 2. */
    var first = 1f
    var second = 1f
    var isTouched = false
    private var moving: Job? = null
    val isBetween get() = at != floor(at)
    val isUp get() = at > 1f
    val canRise get() = at < top

    /** Follows a finger, [down] in pixels, and gives how much of the way it used. */
    fun follow(down: Float): Float {
        moving?.cancel()
        val step = if (at > 1f || at == 1f && down < 0) second else first
        val before = at
        at = (at - down / step).coerceIn(0f, top.toFloat())
        return (before - at) * step
    }

    /** Where it comes to rest once the finger lets go at this [speed], in pixels a second. */
    fun rest(speed: Float, fast: Float): Float = when {
        speed > fast -> ceil(at) - 1
        speed < -fast -> floor(at) + 1
        else -> at.roundToInt().toFloat()
    }.coerceIn(0f, top.toFloat())

    suspend fun move(to: Float, time: suspend (from: Float, to: Float, draw: (Float) -> Unit) -> Unit) {
        val job = currentCoroutineContext()[Job]
        if (moving !== job) moving?.cancel()
        // Once it is on its way out nothing stops it.
        moving = job.takeIf { to > 0f }
        time(at, to) { at = it }
        at = to
    }

    suspend fun fade(to: Float, time: suspend (from: Float, to: Float, draw: (Float) -> Unit) -> Unit) = time(light, to) { light = it }
    fun hide() { light = FAINT }
}

/**
 * A sheet from the lower edge, inside a [SheetOver]. Pulling it down, a tap beside it and the way back of the phone all ask for [onClose].
 * From when it begins to leave it takes no finger any more: what it asked is answered, or is no question now. A keyboard stays in it: beyond its last button there is nothing. It is no window of its own: its height, what lies behind it and how it moves are the design's.
 * A small one is as high as what it holds, up to a little under the bar of the page, and scrolls if that is not enough. [said]: how its title is read, where that says more.
 */
@Composable
fun BottomSheet(size: SheetSize, title: String, onClose: () -> Unit, modifier: Modifier = Modifier, look: SheetTitle = SheetTitle.Large, said: String = title, content: @Composable () -> Unit) =
    BottomSheet(size, title, onClose, modifier, look, said, above = null, isList = false, content)

/** A small one with a list of rows. [above] stays while they scroll, and where they do not all fit it ends within a row, so that everybody sees that it goes on. */
@Composable
internal fun ListSheet(title: String, onClose: () -> Unit, look: SheetTitle = SheetTitle.Unseen, said: String = title, above: (@Composable () -> Unit)? = null, rows: @Composable () -> Unit) =
    BottomSheet(SheetSize.Small, title, onClose, Modifier, look, said, above, isList = true, rows)

@Composable
private fun BottomSheet(size: SheetSize, title: String, onClose: () -> Unit, modifier: Modifier, look: SheetTitle, said: String, above: (@Composable () -> Unit)?, isList: Boolean, content: @Composable () -> Unit) {
    val turn = LocalSheetTurn.current
    val place = remember(size) { SheetPlace(top = if (size == SheetSize.Half) 2 else 1) }
    val close by rememberUpdatedState(onClose)
    val isOpen by rememberUpdatedState(turn.isOpen)
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val still = Dilla.look.reducedMotion
    val (up, down) = Dilla.tween<Float>(Motion.sheetUp) to Dilla.tween<Float>(Motion.sheetDown)
    BackHandler(turn.isOpen) { close() }

    suspend fun move(to: Float) = place.move(to) { from, end, draw -> if (!still) animate(from, end, animationSpec = if (end < from) down else up) { now, _ -> draw(now) } }
    LaunchedEffect(turn.isOpen) {
        if (turn.isOpen) {
            if (still && place.at == 0f) place.hide()
            move(if (size == SheetSize.Half && place.isUp) 2f else 1f)
            if (place.light < 1f) place.fade(1f) { from, to, draw -> animate(from, to, animationSpec = up) { now, _ -> draw(now) } }
        } else {
            if (still) place.fade(0f) { from, to, draw -> animate(from, to, animationSpec = down) { now, _ -> draw(now) } } else move(0f)
            turn.onGone()
        }
    }
    fun letGo(speed: Float) {
        val to = place.rest(speed, with(density) { FAST * this.density })
        scope.launch {
            if (to == 0f) {
                close()
                // Whoever keeps it open gets it back.
                withFrameNanos {}
                if (isOpen) move(1f)
            } else move(to)
        }
    }
    // A list inside moves the sheet with what it has no use for, but only by a finger: a screen reader scrolls the list alone.
    val withLists = remember(place) {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset =
                if (isOpen && place.isTouched && available.y < 0 && place.canRise) Offset(0f, place.follow(available.y)) else Offset.Zero
            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset =
                if (isOpen && place.isTouched && available.y > 0) Offset(0f, place.follow(available.y)) else Offset.Zero
            override suspend fun onPreFling(available: Velocity): Velocity {
                if (!isOpen || !place.isBetween) return Velocity.Zero
                letGo(available.y)
                return available
            }
        }
    }

    val shape = RoundedCornerShape(topStart = Sizes.radiusSheetTop, topEnd = Sizes.radiusSheetTop)
    val (edge, scrim) = Dilla.colors.cardEdge to Dilla.colors.scrim
    val barEnd = LocalBarEnd.current
    val aboveFull = with(density) { WindowInsets.statusBars.getTop(this) + Sizes.sheetFullTopBelowStatus.roundToPx() }
    // Beside a keyboard there is no room to spare for the bar.
    val hasKeyboard = WindowInsets.ime.getBottom(density) > 0
    // Seen before anything inside, and always there: a finger that lay on a button when the sheet began to leave does not press it either.
    val gone = Modifier.pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { if (!isOpen) it.consume() } } }
        .then(if (turn.isOpen) Modifier else Modifier.clearAndSetSemantics {})
    // The finger is followed here and not on the sheet: Compose leaves out a move after which the finger is where it was on what moved with it.
    val pulled = Modifier.draggable(rememberDraggableState { place.follow(it) }, Orientation.Vertical, turn.isOpen, onDragStopped = { letGo(it) })
    Box(modifier.fillMaxSize().then(gone).graphicsLayer { alpha = place.light }.then(pulled)) {
        // no role: it says nothing to a reader, who closes the sheet by the way back or the action of its title.
        Box(Modifier.matchParentSize().drawBehind { drawRect(scrim, alpha = place.at.coerceAtMost(1f)) }.clearAndSetSemantics {}.clickable(null, null, onClick = close))
        Column(
            Modifier.layout { measurable, room ->
                val full = max(0, room.maxHeight - aboveFull)
                val half = room.maxHeight - room.maxHeight * Sizes.sheetHalfTop / WHOLE.toInt()
                val sheet = when (size) {
                    // Under a bar that takes half of a low phone too little of it would be left.
                    SheetSize.Small -> measurable.measure(room.copy(minHeight = 0, maxHeight = if (hasKeyboard) full else (room.maxHeight - (barEnd?.intValue ?: 0) - Sizes.sheetContentGapUnderTopBar.roundToPx()).coerceIn(minOf(half, full), full)))
                    SheetSize.Full -> measurable.measure(room.copy(minHeight = full, maxHeight = full))
                    SheetSize.Half -> (half + (full - half) * (place.at - 1).coerceAtLeast(0f)).roundToInt().let { measurable.measure(room.copy(minHeight = it, maxHeight = it)) }
                }
                place.first = if (size == SheetSize.Half) half.toFloat() else sheet.height.toFloat()
                place.second = (full - half).toFloat().coerceAtLeast(1f)
                layout(room.maxWidth, room.maxHeight) { sheet.place(0, room.maxHeight - (sheet.height * place.at.coerceAtMost(1f)).roundToInt()) }
            }
                .pointerInput(place) { awaitPointerEventScope { while (true) place.isTouched = awaitPointerEvent(PointerEventPass.Initial).changes.any { it.pressed } } }
                .nestedScroll(withLists)
                .shadowed(shape, Sizes.shadowSheetY, Sizes.shadowSheetBlur, Sizes.shadowSheetOpacity)
                .background(edge, shape).padding(top = 1.dp).clip(shape).background(Colors.surface2)
                .focusRequester(turn.focus).focusProperties { onExit = { if (isOpen) cancelFocusChange() } }.focusTarget().semantics { paneTitle = title; isTraversalGroup = true }
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)).padding(horizontal = Sizes.sheetPaddingHorizontal),
        ) {
            SheetHead(title, said, look, onClose = { close() }, if (size == SheetSize.Small) Modifier.leavesRoom() else Modifier) {
                if (size == SheetSize.Half) SheetHandle(place.isUp) { to -> scope.launch { move(to) } }
            }
            if (size == SheetSize.Small) Held(above, isList, Modifier.weight(1f, fill = false), content)
            else Box(Modifier.weight(1f)) { content() }
        }
    }
}
/** Where a fade begins. What is drawn with nothing at all does not exist for a screen reader, and Compose does not tell it when that changes. */
internal const val FAINT = 0.01f
/** In dp a second: from here on a finger throws the sheet rather than lays it down. */
private const val FAST = 600f

/** On a phone on its side the keyboard leaves room for one of the two: the title, or the field or button that somebody is at. The title goes then; a reader still has it as the name of the sheet. */
private fun Modifier.leavesRoom(): Modifier = layout { measurable, room ->
    val head = measurable.measure(room)
    val fits = room.maxHeight - head.height >= Sizes.fieldHeight.roundToPx()
    layout(head.width, if (fits) head.height else 0) { if (fits) head.place(0, 0) }
}

/** The short line to pull at, and the title. The title is read first, then what the line can do. */
@Composable
private fun SheetHead(title: String, said: String, look: SheetTitle, onClose: () -> Unit, modifier: Modifier = Modifier, handle: @Composable BoxScope.() -> Unit) = Column(modifier.fillMaxWidth().semantics { isTraversalGroup = true }) {
    val closing = Words.shellLightboxClose()
    val leaves = listOf(CustomAccessibilityAction(closing) { onClose(); true })
    Box(Modifier.fillMaxWidth().semantics { traversalIndex = if (look == SheetTitle.Unseen) 0f else 1f }, Alignment.TopCenter) {
        // A reader only stops at a description that has nothing drawn inside of it.
        if (look == SheetTitle.Unseen) Box(Modifier.matchParentSize().semantics { spokenName = said; heading(); customActions = leaves })
        Box(Modifier.padding(top = Sizes.sheetPaddingTop, bottom = Sizes.sheetTitleGap).size(Sizes.sheetHandleWidth, Sizes.sheetHandleHeight).background(Colors.controlEdge, CircleShape))
        handle()
    }
    val spoken = Modifier.semantics { if (said != title) spokenName = said; heading(); customActions = leaves }
    when (look) {
        SheetTitle.Large -> DillaText(title, Type.large, Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.chipGap, end = Sizes.sheetRowPadding, bottom = Sizes.rowPreviewGap).then(spoken), Colors.text)
        SheetTitle.Label -> DillaText(title, Type.micro.copy(weight = Type.body.weight), Modifier.padding(start = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding, bottom = Sizes.sheetRowPadding).then(spoken), Dilla.colors.textQuiet)
        SheetTitle.Unseen, SheetTitle.Within -> Unit
    }
}

/** What a small sheet holds below its title. [above] stays where it is, unless that would leave the rows next to nothing. */
@Composable
private fun Held(above: (@Composable () -> Unit)?, isList: Boolean, modifier: Modifier, content: @Composable () -> Unit) = BoxWithConstraints(modifier) {
    val scroll = rememberScrollState()
    val edges = remember { RowEdges() }
    var aboveHigh by remember { mutableIntStateOf(0) }
    val stays = above != null && constraints.maxHeight - aboveHigh >= with(LocalDensity.current) { Sizes.sheetAction.roundToPx() } * LEAST_ROWS
    val first: @Composable () -> Unit = { if (above != null) Column(Modifier.onSizeChanged { aboveHigh = it.height }) { above() } }
    Column {
        if (stays) first()
        Box(Modifier.weight(1f, fill = false).scrollMark(scroll).then(if (isList) Modifier.endsWithinARow(edges) else Modifier).verticalScroll(scroll).padding(bottom = Sizes.sheetPaddingBottom)) {
            if (isList) Layout({ if (!stays) first(); content() }, measurePolicy = edges) else Column { content() }
        }
    }
}
private const val LEAST_ROWS = 1.5f

/** Rows one below the other. Asked how high they are, it notes where each ends. */
private class RowEdges : MeasurePolicy {
    private var ends = emptyList<Int>()

    override fun MeasureScope.measure(measurables: List<Measurable>, constraints: Constraints): MeasureResult {
        val rows = measurables.map { it.measure(constraints.copy(minHeight = 0)) }
        return layout(constraints.constrainWidth(rows.maxOfOrNull { it.width } ?: 0), rows.sumOf { it.height }) { rows.fold(0) { at, row -> row.place(0, at); at + row.height } }
    }
    override fun IntrinsicMeasureScope.maxIntrinsicHeight(measurables: List<IntrinsicMeasurable>, width: Int): Int {
        ends = measurables.runningFold(0) { at, row -> at + row.maxIntrinsicHeight(width) }.drop(1)
        return ends.lastOrNull() ?: 0
    }
    override fun IntrinsicMeasureScope.minIntrinsicHeight(measurables: List<IntrinsicMeasurable>, width: Int): Int = maxIntrinsicHeight(measurables, width)

    /** The lowest place within [room] that lies in the middle of a row, or all of it if only the first row has one. */
    fun within(room: Int): Int = ends.zipWithNext { from, to -> from + (to - from) * Sizes.sheetCutRowShare / WHOLE.toInt() }.lastOrNull { it <= room } ?: room
}
private fun Modifier.endsWithinARow(edges: RowEdges): Modifier = layout { measurable, room ->
    val all = measurable.maxIntrinsicHeight(room.maxWidth)
    val inside = measurable.measure(if (all <= room.maxHeight) room else room.copy(minHeight = 0, maxHeight = edges.within(room.maxHeight)))
    layout(inside.width, inside.height) { inside.place(0, 0) }
}
/** At the right, while there is more below: how much of all is seen, and where in it one is. */
@Composable
private fun Modifier.scrollMark(scroll: ScrollState): Modifier {
    val color = Dilla.colors.controlEdge
    return drawWithContent {
        drawContent()
        if (scroll.canScrollForward) {
            val (wide, gap) = Sizes.sheetScrollMarkWidth.toPx() to Sizes.sheetScrollMarkTop.toPx()
            val part = size.height / (size.height + scroll.maxValue)
            drawRoundRect(color, Offset(size.width - wide, gap + scroll.value * part), Size(wide, (size.height * part - 2 * gap).coerceAtLeast(wide)), CornerRadius(Sizes.sheetScrollMarkRadius.toPx()))
        }
    }
}

/** What a reader has in the place of pulling: how large the sheet is, and the other size. */
@Composable
private fun BoxScope.SheetHandle(isUp: Boolean, onMove: (Float) -> Unit) {
    val (name, now) = Words.s413SheetSize() to if (isUp) Words.s413Full() else Words.s413Half()
    val other = if (isUp) Words.s413Collapse() else Words.s413Expand()
    Box(
        Modifier.matchParentSize().padding(horizontal = Sizes.touchTarget).semantics {
            spokenName = name
            stateDescription = now
            traversalIndex = 1f
            customActions = listOf(CustomAccessibilityAction(other) { onMove(if (isUp) 1f else 2f); true })
        },
    )
}

/**
 * Something that can be done, in a sheet. [hint] stands at its right, [second] below it. [danger]: it cannot be undone, or it is about somebody.
 * [leadsOn]: another page or the phone's own comes next. Not [enabled]: [second] says why.
 */
class SheetAction(val text: String, val hint: String? = null, val second: String? = null, val danger: Boolean = false, val leadsOn: Boolean = false, val enabled: Boolean = true, val onClick: () -> Unit)

/** The one list of what can be done with something. [look]: the title of most says only to a reader what the list is about, and to them always how long it is. */
@Composable
fun ActionSheet(title: String, actions: List<SheetAction>, onClose: () -> Unit, look: SheetTitle = SheetTitle.Unseen, above: (@Composable () -> Unit)? = null, below: (@Composable () -> Unit)? = null) = ListSheet(title, onClose, look, "$title · ${Words.s413SheetNActions(actions.size)}", above) {
    for (action in actions) SheetRow(action)
    below?.invoke()
}

/** A row of a sheet under a line. [press]: what a tap on it does. */
@Composable
internal fun SheetLine(high: Dp, gap: Dp, press: Modifier, content: @Composable RowScope.() -> Unit) {
    val line = Dilla.colors.hairline
    Row(
        Modifier.fillMaxWidth().heightIn(min = high).drawBehind { drawRect(line, size = size.copy(height = 1.dp.toPx())) }.then(press).padding(horizontal = Sizes.sheetRowPadding, vertical = if (Dilla.look.stacks) Sizes.largestRowPadding else Sizes.chipGap),
        Arrangement.spacedBy(gap), Alignment.CenterVertically, content,
    )
}

@Composable
private fun SheetRow(action: SheetAction) {
    val large = Dilla.look.stacks
    SheetLine(Sizes.sheetAction, Sizes.settingsRowGap, Modifier.clickable(null, Touch.raised(Sizes.radiusCard), action.enabled, role = Role.Button, onClick = action.onClick)) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(action.text, Type.row, color = if (!action.enabled) Dilla.colors.textQuiet else if (action.danger) Colors.danger else Colors.text)
            if (action.second != null) DillaText(action.second, Type.`interface`, color = Dilla.colors.textQuiet)
            if (action.hint != null && large) DillaText(action.hint, Type.`interface`, color = Dilla.colors.textQuiet)
        }
        if (action.hint != null && !large) DillaText(action.hint, Type.`interface`, color = Dilla.colors.textQuiet, align = TextAlign.End)
        if (action.leadsOn) DillaText("›", Type.`interface`, Modifier.unspoken(), Dilla.colors.faintSign)
    }
}

/** What the desktop asks in a dialog. The [main] answer comes first, and the way out last. */
@Composable
fun Question(title: String, text: String, main: SheetAction, onCancel: () -> Unit) = Question(title, text, main, SheetAction(Words.adminCancel(), onClick = onCancel), onCancel)

/**
 * The [main] answer stands out, and the [other] below it does not. Where the dangerous one is the other, that is on purpose: nobody takes it in passing.
 * [busy]: the main answer was given and is on its way, which its text says; until it is there nobody takes anything back. [otherIsBusy]: the same for the
 * other. [wrong]: what became of it. [tells]: the [text] has changed to say what became of it, and a reader hears it.
 */
@Composable
fun Question(title: String, text: String, main: SheetAction, other: SheetAction?, onClose: () -> Unit, busy: Boolean = false, otherIsBusy: Boolean = false, wrong: String? = null, tells: Boolean = false) = BottomSheet(SheetSize.Small, title, { if (!busy && !otherIsBusy) onClose() }) {
    Column(Modifier.padding(horizontal = Sizes.sheetRowPadding)) {
        DillaText(text, Type.interfaceLarge, Modifier.padding(bottom = Sizes.sheetPaddingHorizontal).then(if (tells) Modifier.semantics { liveRegion = LiveRegionMode.Polite } else Modifier), Dilla.colors.textQuiet)
        if (wrong != null) FieldError(wrong, Modifier.padding(bottom = Sizes.sheetPaddingHorizontal))
        DillaButton(main.text, main.onClick, kind = if (main.danger) ButtonKind.Danger else ButtonKind.Main, enabled = main.enabled, busy = busy, saysBusy = true)
        if (other != null) TextButton(other.text, other.onClick, Modifier.padding(top = Sizes.rowPreviewGap).fillMaxWidth(), quiet = true, enabled = !busy, danger = other.danger, busy = otherIsBusy)
    }
}

/** What a permission is for, before the phone itself asks. [other] goes on without it. */
@Composable
fun Explainer(icon: Int, title: String, text: String, main: SheetAction, other: SheetAction, onClose: () -> Unit) = BottomSheet(SheetSize.Small, title, onClose, look = SheetTitle.Within) {
    Column(Modifier.padding(horizontal = Sizes.sheetPaddingHorizontal, vertical = Sizes.sheetRowPadding).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        Ring(icon, Dilla.colors.accentSign)
        DillaText(title, Type.large, Modifier.padding(top = Sizes.cardPadding).semantics { heading() }, Colors.text, TextAlign.Center)
        DillaText(text, Type.interfaceLarge, Modifier.padding(top = Sizes.fieldGap), Colors.textStrong, TextAlign.Center)
    }
    Column(Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding)) {
        DillaButton(main.text, main.onClick)
        TextButton(other.text, other.onClick, Modifier.padding(top = Sizes.rowPreviewGap).fillMaxWidth(), quiet = true)
    }
}

/** A sign in a ring, over a few words. */
@Composable
internal fun Ring(icon: Int, color: Color, modifier: Modifier = Modifier, edge: Color = Dilla.colors.controlEdge) =
    Box(modifier.size(Sizes.emptyMark).border(1.dp, edge, CircleShape), Alignment.Center) { Sign(icon, Sizes.emptyIcon, color) }
