package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.plain
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.Person
import chat.dilla.model.ReplyLine
import chat.dilla.model.Suggestion
import chat.dilla.model.TrustStop
import chat.dilla.model.UploadStep
import kotlin.math.max
import kotlin.math.min

/** Where a message is written: with what it answers, what goes with it, and what may be meant above. When nothing can be written, the reason stands in its place. */
@Composable
fun MessageField(state: FieldState, onAction: (FieldAction) -> Unit, modifier: Modifier = Modifier) {
    when (state) {
        is FieldState.Closed -> FieldNotice(state.reason.words(), modifier)
        is FieldState.Open -> if (state.slowFor != null) FieldNotice(Words.slowWait(state.slowFor), modifier) else OpenField(state, onAction, modifier)
    }
}

@Composable
private fun FieldClosed.words(): String = when (this) {
    is FieldClosed.ReadOnly -> Words.announceReadOnly(isolated(channel))
    is FieldClosed.MayNotWrite -> Words.chpermCannotSend(isolated(channel))
    is FieldClosed.TimedOut -> Words.shellComposerTimedOut(until)
    is FieldClosed.Paused -> when (stop) {
        is TrustStop.PersonChanged -> Words.s46SendingIsPausedUntilYou(isolated(stop.name))
        TrustStop.UnknownDevice -> Words.privacyOwnUnlisted()
        TrustStop.OtherIdentity -> Words.privacyOwnChanged()
        TrustStop.NothingToCompare -> Words.s46SendingIsPausedHereThere()
    }
    FieldClosed.WaitsForUpdate -> Words.s43WaitingForAnUpdate()
}

@Composable
private fun FieldNotice(text: String, modifier: Modifier) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    DillaText(
        text, Type.interfaceLarge,
        modifier.padding(start = Sizes.marginBanner, end = Sizes.marginBanner, bottom = Sizes.composerPadding).fillMaxWidth().background(Colors.ground2, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(Sizes.composerNoticePadding),
        Colors.textStrong,
    )
}

/** Whether there is something to send, and nothing in its way. */
val FieldState.Open.canSend: Boolean
    get() = (text.isNotBlank() || files.isNotEmpty()) && (left ?: 0) >= 0 && files.all { it !is FileCard.Upload || it.step is UploadStep.Ready }

@Composable
private fun OpenField(state: FieldState.Open, onAction: (FieldAction) -> Unit, modifier: Modifier) = Column(modifier.fillMaxWidth().semantics { isTraversalGroup = true }) {
    val side = Modifier.padding(horizontal = Sizes.composerPadding)
    if (state.suggestions.isNotEmpty()) Suggestions(state.suggestions, side.padding(bottom = Sizes.composerGap)) { onAction(FieldAction.Pick(it)) }
    if (state.files.isNotEmpty()) Tray(state.files, { onAction(FieldAction.RetryFile(it)) }, { onAction(FieldAction.RemoveFile(it)) }, side.padding(bottom = Sizes.chipGap))
    if (state.fetchesPreview) FetchingPreview(side.padding(bottom = Sizes.composerGap)) { onAction(FieldAction.RemovePreview) }
    val above = when {
        state.editing -> Words.e1EditingYourMessage()
        state.reply is ReplyLine.To -> Words.shellComposerReplying(isolated(state.reply.author))
        else -> null
    }
    if (above != null) ReplyStrip(above, (state.reply as? ReplyLine.To)?.author?.takeIf { !state.editing }?.let(::plain), if (state.editing) Words.adminCancel() else Words.shellComposerReplyCancel(), side.padding(bottom = Sizes.composerGap)) { onAction(FieldAction.Cancel) }
    val left = state.left
    if (left != null) DillaText(
        if (left < 0) Words.e1NCharactersTooMany(-left) else Words.e1NCharactersLeft(left), Type.extraSmall, Modifier.fillMaxWidth().padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.rowPreviewGap),
        if (left < 0) Colors.danger else Dilla.colors.textQuiet, TextAlign.End,
    )
    FieldRow(state, onAction)
}

@Composable
private fun FieldRow(state: FieldState.Open, onAction: (FieldAction) -> Unit) {
    val large = Dilla.look.stacks
    val high = if (large) Sizes.largestField else Sizes.messageField
    // What stands beside the field stays at its last line.
    Row(Modifier.fillMaxWidth().padding(start = Sizes.composerPadding - Sizes.composerGap, end = Sizes.composerPadding, bottom = Sizes.composerPadding), Arrangement.spacedBy(Sizes.composerGap), Alignment.Bottom) {
        SignButton(Words.dAChannelAttachAPhotoOrFile(), { onAction(FieldAction.Attach) }, Modifier.height(high)) {
            DillaText("+", Type.heading.copy(weight = Type.body.weight), Modifier.padding(start = Sizes.composerGap).unspoken(), Colors.textStrong)
        }
        val label = when (val place = state.place) {
            is FieldPlace.Channel -> Words.shellComposerLabel(isolated(place.name))
            is FieldPlace.Person -> Words.shellDmPlaceholder(isolated(place.name))
            is FieldPlace.Room -> Words.roomChatAfterMessageRoom(isolated(place.name))
            FieldPlace.Thread -> Words.threadComposer()
        }
        val tooLong = state.left?.takeIf { it < 0 }?.let { Words.e1NCharactersTooMany(-it) }
        val keyboard = KeyboardOptions(KeyboardCapitalization.Sentences, autoCorrectEnabled = true, KeyboardType.Text, ImeAction.Default)
        Field(
            state.text, { onAction(FieldAction.Edit(it)) }, Modifier.weight(1f), busy = false, isSecret = false, Type.field, tooLong, name = null, state = null, content = null, keyboard, onDone = null,
            lines = if (large) MOST_LINES_LARGE else Sizes.messageFieldMaxLines,
        ) { isFocused, inner ->
            Box {
                // The label of the field, also once something stands in it.
                Box(Modifier.matchParentSize().semantics { text = AnnotatedString(plain(label)) })
                Row(
                    Modifier.fillMaxWidth().heightIn(min = high).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused, tooLong != null).padding(horizontal = Sizes.fieldPadding),
                    Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically,
                ) {
                    DillaText("›", Type.field.copy(weight = BOLD), Modifier.unspoken(), Colors.accent)
                    Box(Modifier.weight(1f).padding(vertical = Sizes.composerPaddingVertical)) {
                        // With large text a long name would make the empty field three lines high.
                        if (state.text.isEmpty()) DillaText(if (large) Words.dmCallMessage() else label, Type.field, Modifier.unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Name, maxLines = 1)
                        inner()
                    }
                }
            }
        }
        val send = if (large) Sizes.largestSend else Sizes.touchTarget
        val name = Words.shellComposerSend()
        Box(
            Modifier.size(send).background(if (state.canSend) Colors.accent else Colors.surfaceHigh, RoundedCornerShape(Sizes.radiusButton))
                .clickable(null, Touch.filled(Sizes.radiusButton), enabled = state.canSend, role = Role.Button) { onAction(FieldAction.Send) }.semantics { spokenName = name },
            Alignment.Center,
        ) { Sign(Icons.send, if (large) Sizes.largestRowSign else Sizes.rowSign, if (state.canSend) Colors.inkOnAccent else Dilla.colors.textQuiet) }
    }
}
private const val MOST_LINES_LARGE = 3

/** What the message answers, or that it changes one. */
@Composable
private fun ReplyStrip(text: String, author: String?, cancel: String, modifier: Modifier, onCancel: () -> Unit) {
    val shape = RoundedCornerShape(topEnd = Sizes.radiusButton, bottomEnd = Sizes.radiusButton)
    Row(
        modifier.fillMaxWidth().background(Colors.surface, shape).drawBehind { drawRect(Colors.accent, size = Size(Sizes.previewEdge.toPx(), size.height)) }.padding(start = Sizes.previewEdge + Sizes.fieldPadding),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DillaText(text, Type.`interface`, Modifier.weight(1f).padding(vertical = Sizes.rowPreviewGap), Colors.textStrong, shorten = Shortening.Preview, maxLines = 1, strong = author)
        SignButton(cancel, onCancel) { Sign(Icons.close, Sizes.rowIcon, Colors.textStrong) }
    }
}

@Composable
private fun FetchingPreview(modifier: Modifier, onRemove: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    Row(modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(start = Sizes.fieldPadding), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
        Spinner()
        DillaText(Words.d6GettingAPreview(), Type.`interface`, Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, Dilla.colors.textQuiet)
        SignButton(Words.previewsDismiss(), onRemove) { Sign(Icons.close, Sizes.rowIcon, Colors.textStrong) }
    }
}

/** What a typed sign may mean, the likeliest nearest to the field's top edge. */
@Composable
private fun Suggestions(suggestions: List<Suggestion>, modifier: Modifier, onPick: (Suggestion) -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    val scroll = rememberScrollState()
    Column(modifier.fillMaxWidth().heightIn(max = Sizes.touchTarget * Sizes.mentionListMaxRows * (if (Dilla.look.stacks) 2 else 1)).background(Colors.surface2, shape).border(1.dp, Dilla.colors.cardEdge, shape).clip(shape).verticalScroll(scroll, enabled = scroll.maxValue > 0)) {
        for (suggestion in suggestions) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button) { onPick(suggestion) }.padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowPreviewGap),
                Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically,
            ) {
                when (suggestion) {
                    is Suggestion.Someone -> {
                        Avatar(suggestion.person, Sizes.avatarMessage)
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
                            DillaText(suggestion.person.name, Type.body, color = Colors.text, shorten = Shortening.Name)
                            DillaText("@${isolated(suggestion.person.handle)}", Type.`interface`, color = Dilla.colors.textQuiet)
                        }
                    }
                    Suggestion.Everyone -> DillaText(Words.shellComposerMentionEveryone(), Type.body, color = Colors.text)
                    is Suggestion.Channel -> DillaText("#${isolated(suggestion.name)}", Type.body, color = Colors.text, shorten = Shortening.Name)
                    is Suggestion.OfEmoji -> {
                        EmojiView(suggestion.emoji, Type.large)
                        DillaText(":${isolated(suggestion.emoji.name)}:", Type.body, color = Colors.text)
                    }
                }
            }
        }
    }
}
