package chat.dilla.components

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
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
import kotlin.reflect.KClass

/** Of a list of rows, how many there are: it draws only those in sight, and a reader would hear no more of them. Each says with [itemOfList] which it is. */
internal fun Modifier.listOfItems(count: Int): Modifier = semantics { collectionInfo = CollectionInfo(rowCount = count, columnCount = 1) }
internal fun Modifier.itemOfList(at: Int): Modifier = semantics { collectionItemInfo = CollectionItemInfo(rowIndex = at, rowSpan = 1, columnIndex = 0, columnSpan = 1) }

/** The [rows] of a list with each [id] only where it stands first, as [once] makes them. */
internal class Once<T> private constructor(val rows: List<T>, val id: (T) -> Any) {
    fun reversed() = Once(rows.asReversed(), id)
    companion object {
        fun <T> of(rows: List<T>, id: (T) -> Any): Once<T> {
            val known = HashSet<Any>(rows.size)
            return Once(if (rows.all { known.add(id(it)) }) rows else rows.distinctBy(id), id)
        }
    }
}
/**
 * Where one [id] comes twice a list would end the app. Each has it once from its model already, in its newest state: this is only a net. The [id] has to fit into a saved state,
 * and in a list of several groups it says which one it is of.
 */
internal fun <T> List<T>.once(id: (T) -> Any): Once<T> = Once.of(this, id)

/** The rows of a list. Nothing else gives a list rows with a key: the check of the sources sees to that. [type]: which rows can be drawn in the place of each other. */
internal fun <T : Any> LazyListScope.rows(rows: Once<T>, type: (T) -> KClass<*> = { it::class }, row: @Composable LazyItemScope.(at: Int, row: T) -> Unit) =
    itemsIndexed(rows.rows, key = { _, it -> rows.id(it) }, contentType = { _, it -> type(it) }, itemContent = row)

/** The rows to draw, [once] as a list takes them, in the [list] that has the modifier [touch]. */
internal class Still<T>(val once: Once<T>, val list: LazyListState, val touch: Modifier, val isTouched: Boolean) {
    val rows: List<T> get() = once.rows
}

/**
 * For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press opens the row that it began on.
 * Whoever is at the top, or no further from it than the [edge] within the first row, sees what comes there. Whoever has gone down stays where they are.
 */
@Composable
internal fun <T> rememberStill(now: Once<T>, list: LazyListState = rememberLazyListState(), edge: Dp = Dp.Infinity): Still<T> {
    val id = now.id
    var isTouched by remember { mutableStateOf(false) }
    val drawn = remember { Drawn(now) }
    val near = with(LocalDensity.current) { if (edge == Dp.Infinity) Int.MAX_VALUE else edge.roundToPx() }
    if (!isTouched) {
        val before = drawn.rows
        drawn.rows = now
        // By itself the list would keep the highest row in sight in its place: what came above it would be out of sight, and if that row went up the reader would go with it.
        if (before !== now) SideEffect {
            Snapshot.withoutReadObservation {
                if (list.firstVisibleItemIndex > 0 || list.firstVisibleItemScrollOffset > near) list.holdWithout(before.rows, now.rows, id)
                else if (before.rows.firstOrNull()?.let(id) != now.rows.firstOrNull()?.let(id)) list.requestScrollToItem(0, list.firstVisibleItemScrollOffset)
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
private class Drawn<T>(var rows: Once<T>)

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
