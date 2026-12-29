package chat.dilla.components

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CollectionInfo
import androidx.compose.ui.semantics.CollectionItemInfo
import androidx.compose.ui.semantics.collectionInfo
import androidx.compose.ui.semantics.collectionItemInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp

/** Of a list of rows, how many there are: it draws only those in sight, and a reader would hear no more of them. Each says with [itemOfList] which it is. */
internal fun Modifier.listOfItems(count: Int): Modifier = semantics { collectionInfo = CollectionInfo(rowCount = count, columnCount = 1) }
internal fun Modifier.itemOfList(at: Int): Modifier = semantics { collectionItemInfo = CollectionItemInfo(rowIndex = at, rowSpan = 1, columnIndex = 0, columnSpan = 1) }

/**
 * The rows with each [id] only where it stands first. They come from several instances and lists, and where one comes twice a list would end the app: whatever is given
 * to a list passes through here, or through [rememberStill], which does the same.
 */
internal fun <T> List<T>.once(id: (T) -> Any): List<T> {
    val known = HashSet<Any>(size)
    return if (all { known.add(id(it)) }) this else distinctBy(id)
}

/** The [rows] to draw, in the [list] that has the modifier [touch]. */
internal class Still<T>(val rows: List<T>, val list: LazyListState, val touch: Modifier, val isTouched: Boolean)

/**
 * For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press opens the row that it began on.
 * Whoever is at the top, or no further from it than the [edge] within the first row, sees what comes there. Whoever has gone down stays where they are.
 */
@Composable
internal fun <T> rememberStill(given: List<T>, list: LazyListState = rememberLazyListState(), edge: Dp = Dp.Infinity, id: (T) -> Any): Still<T> {
    val now = remember(given) { given.once(id) }
    var isTouched by remember { mutableStateOf(false) }
    val drawn = remember { Drawn(now) }
    val near = with(LocalDensity.current) { if (edge == Dp.Infinity) Int.MAX_VALUE else edge.roundToPx() }
    if (!isTouched) {
        val before = drawn.rows
        drawn.rows = now
        // By itself the list would keep the highest row in sight in its place: what came above it would be out of sight, and if that row went up the reader would go with it.
        if (before !== now) SideEffect {
            Snapshot.withoutReadObservation {
                if (list.firstVisibleItemIndex > 0 || list.firstVisibleItemScrollOffset > near) list.holdWithout(before, now, id)
                else if (before.firstOrNull()?.let(id) != now.firstOrNull()?.let(id)) list.requestScrollToItem(0, list.firstVisibleItemScrollOffset)
            }
        }
    }
    val touch = Modifier.pointerInput(Unit) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, PointerEventPass.Initial)
            isTouched = true
            // After the rows have had it: the press is over then.
            try { while (awaitPointerEvent(PointerEventPass.Final).changes.any { it.pressed }) Unit } finally { isTouched = false }
        }
    }
    return Still(drawn.rows, list, touch, isTouched)
}
private class Drawn<T>(var rows: List<T>)

/** Where a row in sight has gone up past others: the highest that has not, and is not cut by the upper edge, stays in its place. */
private fun <T> LazyListState.holdWithout(before: List<T>, now: List<T>, id: (T) -> Any) {
    val inSight = layoutInfo.visibleItemsInfo.filter { it.index in before.indices }
    // Mostly rows came above or below them all, and those in sight are as they were. That is seen without a look at every row.
    fun haveMoved(by: Int) = inSight.any { row -> now.getOrNull(row.index + by)?.let(id) != id(before[row.index]) }
    if (!haveMoved(0) || !haveMoved(now.size - before.size)) return
    val places = now.withIndex().associate { (at, row) -> id(row) to at }
    fun hasGoneUp(at: Int): Boolean { val place = places[id(before[at])] ?: return false; return (0 until at).any { (places[id(before[it])] ?: -1) > place } }
    val (gone, rest) = inSight.partition { hasGoneUp(it.index) }
    if (gone.isEmpty()) return
    val stay = rest.filter { id(before[it.index]) in places }
    val held = stay.firstOrNull { it.offset >= 0 } ?: stay.firstOrNull() ?: return
    requestScrollToItem(places.getValue(id(before[held.index])), -held.offset)
}
