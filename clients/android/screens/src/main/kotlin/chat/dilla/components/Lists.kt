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

/** The [rows] to draw, in the [list] that has the modifier [touch]. */
internal class Still<T>(val rows: List<T>, val list: LazyListState, val touch: Modifier)

/**
 * For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press opens the row that it began on.
 * Whoever is at the top, or no further from it than the [edge] within the first row, sees what comes there. Whoever has gone down stays where they are.
 * [isBelow]: the first row is none of them but stands before them, such as who is typing. It comes and goes, and only whoever is at the very start sees that.
 */
@Composable
internal fun <T> rememberStill(now: List<T>, list: LazyListState = rememberLazyListState(), edge: Dp = Dp.Infinity, isBelow: (T) -> Boolean = { false }, id: (T) -> Any): Still<T> {
    var isTouched by remember { mutableStateOf(false) }
    val drawn = remember { Drawn(now) }
    val near = with(LocalDensity.current) { if (edge == Dp.Infinity) Int.MAX_VALUE else edge.roundToPx() }
    if (!isTouched) {
        val before = drawn.rows
        val (hadBelow, hasBelow) = listOf(before, now).map { rows -> if (rows.firstOrNull()?.let(isBelow) == true) 1 else 0 }
        val isNew = before.getOrNull(hadBelow)?.let(id) != now.getOrNull(hasBelow)?.let(id)
        val moved = isNew || hadBelow != hasBelow
        drawn.rows = now
        // By itself the list would keep the row that was the first in its place, and what came above it out of sight.
        if (moved) SideEffect {
            Snapshot.withoutReadObservation {
                val (first, hidden) = list.firstVisibleItemIndex to list.firstVisibleItemScrollOffset
                if (first < hadBelow || first == 0 && hidden == 0) list.requestScrollToItem(0, if (hadBelow == hasBelow) hidden else 0)
                // Not quite at the start: what is new comes into sight, and what only stands below moves nothing.
                else if (isNew && first == hadBelow && hidden <= near) list.requestScrollToItem(hasBelow, hidden)
            }
        }
    }
    return Still(drawn.rows, list, Modifier.pointerInput(Unit) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, PointerEventPass.Initial)
            isTouched = true
            // After the rows have had it: the press is over then.
            try { while (awaitPointerEvent(PointerEventPass.Final).changes.any { it.pressed }) Unit } finally { isTouched = false }
        }
    })
}
private class Drawn<T>(var rows: List<T>)
