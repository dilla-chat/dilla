package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.text.BasicText
import chat.dilla.design.style
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import chat.dilla.design.stepped
import chat.dilla.model.Block
import chat.dilla.model.MessageAction
import chat.dilla.model.Span
import kotlinx.coroutines.delay

/**
 * A message as the desktop's markdown reads it (round 5, R5-C-markdown): its paragraphs, quotes, headings, lists and tables as text in
 * the body's column, a code block as a block of its own. The spoilers are numbered across all of them, as the message's words are.
 */
@Composable
internal fun MessageBlocks(blocks: List<Block>, onAction: (MessageAction) -> Unit, ink: Color, opened: Set<Int>, isOne: Boolean) = Column {
    var from = 0
    for ((at, block) in blocks.withIndex()) {
        val first = from
        when (block) {
            is Block.Paragraph -> { MessageText(block.spans, onAction, color = ink, opened = opened, isOne = isOne, from = first); from += block.spans.size }
            is Block.Heading -> { MessageText(block.spans, onAction, color = Colors.text, opened = opened, isOne = isOne, from = first, type = Type.messageBody.copy(weight = HEADING_WEIGHT)); from += block.spans.size }
            is Block.Quote -> {
                QuoteBar { MessageText(block.spans, onAction, color = Dilla.colors.textQuiet, opened = opened, isOne = isOne, from = first) }
                from += block.spans.size
            }
            is Block.Items -> from = bullets(block, onAction, ink, opened, isOne, first)
            is Block.Table -> Column(verticalArrangement = Arrangement.spacedBy(Sizes.textGapSmall)) {
                for (row in listOf(block.head) + block.rows) Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
                    for (cell in row) { val start = from; MessageText(cell, onAction, Modifier.weight(1f), color = if (row === block.head) Colors.text else ink, opened = opened, isOne = isOne, from = start); from += cell.size }
                }
            }
            is Block.Code -> CodeBlock(block, onCopy = { onAction(MessageAction.CopyCode(at)) })
        }
    }
}

/** A list, one level deep, with its numbers or its dots. Answers where the spoilers' numbers go on. */
@Composable
private fun bullets(list: Block.Items, onAction: (MessageAction) -> Unit, ink: Color, opened: Set<Int>, isOne: Boolean, first: Int): Int {
    var from = first
    Column {
        for ((n, item) in list.items.withIndex()) {
            Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
                DillaText(if (list.ordered) "${list.start + n}." else "•", Type.messageBody, Modifier.unspoken(), Dilla.colors.textQuiet)
                Column {
                    val start = from
                    MessageText(item.spans, onAction, color = ink, opened = opened, isOne = isOne, from = start)
                    from += item.spans.size
                    item.nested?.let { from = bullets(it, onAction, ink, opened, isOne, from) }
                }
            }
        }
    }
    return from
}

@Composable
private fun QuoteBar(content: @Composable () -> Unit) = Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(Sizes.quoteBarGap)) {
    Box(Modifier.width(Sizes.quoteBar).fillMaxHeight().background(Dilla.colors.controlEdge))
    content()
}

/**
 * A code block (round 5): on the surface with a hairline-2 border; a top row with its language at the left and "copy" at the right, which
 * copies the code alone and says "copied" for two seconds; the code below it in JetBrains Mono, not wrapped, scrolled sideways, its right
 * edge fading. A reader hears "Code, {language}, {n} lines" and the code.
 */
@Composable
private fun CodeBlock(code: Block.Code, onCopy: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.codeBlockRadius)
    val lines = code.text.lines().size
    val spoken = if (code.language.isNullOrBlank()) Words.d2CodeCodeNLines(lines) else Words.d2CodeCodeLanguageNLines(code.language, lines)
    var copied by remember { mutableStateOf(false) }
    if (copied) LaunchedEffect(Unit) { delay(COPIED_MS); copied = false }
    val ground = Colors.surface
    val fade = Sizes.codeFade
    Column(
        Modifier.padding(top = stepped(Sizes.codeBlockAbove, Sizes.codeBlockAboveSmallest, Sizes.codeBlockAboveLarge)).fillMaxWidth()
            .border(1.dp, Dilla.colors.cardEdge, shape).background(ground, shape),
    ) {
        Row(Modifier.fillMaxWidth().heightIn(min = stepped(Sizes.codeBlockHead, Sizes.codeBlockHeadSmallest, Sizes.codeBlockHeadLarge)).padding(start = Sizes.codeBlockPaddingSide), verticalAlignment = Alignment.CenterVertically) {
            DillaText(code.language.orEmpty(), Type.codeLanguage, Modifier.weight(1f).semantics { spokenName = spoken }, Dilla.colors.textQuiet, maxLines = 1)
            if (copied) DillaText(Words.d2ChangeRowCopied(), Type.codeCopy, Modifier.padding(horizontal = Sizes.codeBlockPaddingSide), Dilla.colors.textBody)
            else {
                val name = Words.d2CodeCopyTheCode()
                Box(
                    Modifier.heightIn(min = maxOf(Sizes.codeCopyTarget, Sizes.touchTarget)).widthIn(min = maxOf(Sizes.codeCopyTarget, Sizes.touchTarget)).clickable(role = Role.Button) { copied = true; onCopy() }.semantics { spokenName = name }
                        .padding(horizontal = Sizes.codeBlockPaddingSide),
                    Alignment.Center,
                ) { DillaText(Words.d2CodeCopy(), Type.codeCopy, Modifier.unspoken(), Dilla.colors.accentSign) }
            }
        }
        Box(
            Modifier.fillMaxWidth().drawWithContent {
                drawContent()
                val width = fade.toPx()
                drawRect(Brush.horizontalGradient(listOf(Color.Transparent, ground), startX = size.width - width, endX = size.width), Offset(size.width - width, 0f), Size(width, size.height))
            },
        ) {
            Box(Modifier.horizontalScroll(rememberScrollState()).padding(start = Sizes.codeBlockPaddingSide, end = Sizes.codeBlockPaddingSide + fade, top = stepped(Sizes.codeBlockPaddingTop, Sizes.codeBlockPaddingTopSmallest, Sizes.codeBlockPaddingTopLarge), bottom = stepped(Sizes.codeBlockPaddingTop, Sizes.codeBlockPaddingTopSmallest, Sizes.codeBlockPaddingTopLarge))) {
                BasicText(code.text, style = Type.code.style(Dilla.colors.textBody), softWrap = false)
            }
        }
    }
}

private const val HEADING_WEIGHT = 700
private const val COPIED_MS = 2000L
