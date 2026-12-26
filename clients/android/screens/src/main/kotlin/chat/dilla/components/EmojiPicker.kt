package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.Emoji
import chat.dilla.model.EmojiPickerAction
import chat.dilla.model.EmojiPickerState
import chat.dilla.model.EmojiTab
import kotlin.math.min

/** Every emoji there is, for a reaction: found by a word, or among the recent ones, the server's own and all. With large text half of the page would hold two rows. */
@Composable
fun EmojiPicker(state: EmojiPickerState, onAction: (EmojiPickerAction) -> Unit, onClose: () -> Unit) = BottomSheet(if (Dilla.look.stacks) SheetSize.Full else SheetSize.Half, Words.shellComposerEmoji(), onClose, look = SheetTitle.Unseen) {
    Column(Modifier.fillMaxSize()) {
        EmojiSearch(state.query) { onAction(EmojiPickerAction.Search(it)) }
        FlowRow(Modifier.padding(horizontal = Sizes.rowGap).selectableGroup(), Arrangement.spacedBy(Sizes.emojiTabGap)) {
            for (tab in EmojiTab.entries) {
                val name = tab.words(state.server) ?: continue
                val isShown = tab == state.tab
                Box(
                    Modifier.sizeIn(minWidth = Sizes.touchTarget, minHeight = Sizes.touchTarget).then(if (isShown) Modifier.drawBehind { drawRect(Colors.accent, Offset(0f, size.height - Sizes.activeEdge.toPx()), Size(size.width, Sizes.activeEdge.toPx())) } else Modifier)
                        .selectable(isShown, null, Touch.raised(Sizes.radiusRow), role = Role.Tab) { onAction(EmojiPickerAction.ShowTab(tab)) },
                    Alignment.Center,
                ) { DillaText(name, if (isShown) Type.`interface`.copy(weight = BOLD) else Type.`interface`, color = if (isShown) Colors.text else Dilla.colors.textQuiet, shorten = Shortening.Name) }
            }
        }
        LazyVerticalGrid(GridCells.Adaptive(Sizes.emojiButton), Modifier.weight(1f).padding(horizontal = Sizes.dropdownPadding), contentPadding = PaddingValues(bottom = Sizes.sheetPaddingBottom)) {
            for (group in state.groups) {
                val title = group.title
                if (title != null) item(span = { GridItemSpan(maxLineSpan) }) { GroupLabel(title.words(state.server).orEmpty(), Modifier.padding(horizontal = 0.dp)) }
                items(group.emoji) { emoji ->
                    // The phone knows what the sign is called in its own language.
                    val name = when (emoji) { is Emoji.Sign -> emoji.text; is Emoji.Own -> emoji.name }
                    Box(
                        Modifier.sizeIn(minWidth = Sizes.emojiButton, minHeight = Sizes.emojiButton).clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button) { onAction(EmojiPickerAction.Pick(emoji)) }.semantics { contentDescription = name },
                        Alignment.Center,
                    ) { EmojiView(emoji, Type.heading) }
                }
            }
        }
    }
}

@Composable
private fun EmojiTab.words(server: String?): String? = when (this) { EmojiTab.Recent -> Words.e2Recent(); EmojiTab.Server -> server; EmojiTab.All -> Words.e2All() }

@Composable
private fun EmojiSearch(query: String, onQuery: (String) -> Unit) {
    val label = Words.e2SearchEmoji()
    val keyboard = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, KeyboardType.Text, ImeAction.Search)
    val focus = LocalFocusManager.current
    Field(query, onQuery, Modifier.padding(horizontal = Sizes.sheetRowPadding).fillMaxWidth(), busy = false, isSecret = false, Type.field, error = null, name = null, state = null, content = null, keyboard, onDone = { focus.clearFocus() }) { isFocused, inner ->
        Box {
            Box(Modifier.matchParentSize().semantics { text = AnnotatedString(label) })
            Row(
                Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused, false).padding(horizontal = Sizes.fieldPadding),
                Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically,
            ) {
                Sign(Icons.search, Sizes.rowIcon, Dilla.colors.textQuiet)
                Box(Modifier.weight(1f).padding(vertical = Sizes.fieldGap)) {
                    if (query.isEmpty()) DillaText(label, Type.field, Modifier.unspoken(), Dilla.colors.textQuiet)
                    inner()
                }
            }
        }
    }
}
