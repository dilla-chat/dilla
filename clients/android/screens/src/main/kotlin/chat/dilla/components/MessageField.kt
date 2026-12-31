package chat.dilla.components

import android.content.res.Configuration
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
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.key.onPreInterceptKeyBeforeSoftKeyboard
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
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
import chat.dilla.design.at
import chat.dilla.design.stepped
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.model.BannerKind
import chat.dilla.model.Editing
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Person
import chat.dilla.model.ReplyLine
import chat.dilla.model.Suggestion
import chat.dilla.model.TrustStop
import kotlin.math.max
import kotlin.math.min

/** Where a message is written: with what it answers, what goes with it, and what may be meant above. When nothing can be written, the reason stands in its place. */
@Composable
fun MessageField(state: FieldState, onAction: (FieldAction) -> Unit, modifier: Modifier = Modifier) {
    val writing = rememberWriting(state, onAction)
    Column(modifier.fillMaxWidth().semantics { isTraversalGroup = true }) {
        val suggestions = writing?.suggestions.orEmpty()
        if (suggestions.isNotEmpty()) Suggestions(suggestions, writing?.mark(), Modifier.padding(start = Sizes.composerPadding, end = Sizes.composerPadding, bottom = Sizes.composerGap)) { writing?.pick(it) }
        AboveField(state, onAction)
        FieldItself(state, writing, onAction)
    }
}

/** The last line, which is always whole: the field and its two buttons, or the reason why there is none. [isShort]: what the keys do is not said. [isWhySaid]: the page says already what it waits for. */
@Composable
internal fun FieldItself(state: FieldState, writing: Writing?, onAction: (FieldAction) -> Unit, isShort: Boolean = false, isWhySaid: Boolean = false) {
    if (state is FieldState.Closed) FieldNotice(if (isWhySaid && state.reason == FieldClosed.WaitsForUpdate) Words.s43YouCanWriteHereAgain() else state.reason.words(), Modifier)
    else if (state is FieldState.Open && writing != null) {
        if (isShort || !hasKeyboard()) FieldRow(state, writing, onAction, isShort)
        // Where a field of many lines has to be lower, the line below it stays whole.
        else Layout({ FieldRow(state, writing, onAction, isShort); KeysHint() }) { (field, hint), room ->
            val below = hint.measure(room.copy(minHeight = 0))
            val itself = field.measure(room.copy(minHeight = 0, maxHeight = if (room.hasBoundedHeight) (room.maxHeight - below.height).coerceAtLeast(0) else room.maxHeight))
            layout(itself.width, itself.height + below.height) { itself.place(0, 0); below.place(0, itself.height) }
        }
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
        TrustStop.LeafFailed -> Words.privacyLeafFailed()
    }
    FieldClosed.WaitsForUpdate -> Words.s43WaitingForAnUpdate()
    is FieldClosed.HasLeft -> Words.g3SomeoneLeftNameHasLeftYouCan(isolated(name))
    FieldClosed.WaitsToBeLetIn -> Words.s42WaitingYouCanWriteHereAgain()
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

/** What belongs to the message and stands over the field. [isShort]: the page has little room, and the files show small. */
@Composable
internal fun AboveField(state: FieldState, onAction: (FieldAction) -> Unit, modifier: Modifier = Modifier, isShort: Boolean = false, saysOut: Boolean = true) = Column(modifier.fillMaxWidth()) {
    // [saysOut]: false where the page itself says it, as R5-3-waiting-to-be-let-back-in.
    if (saysOut && state is FieldState.Closed && state.reason == FieldClosed.WaitsToBeLetIn)
        BannerBlock(BannerKind.News, Words.s42WaitingThisPhoneIsWaitingTo(), Modifier.padding(start = Sizes.marginBanner, end = Sizes.marginBanner, bottom = Sizes.composerGap), second = Words.s42WaitingItRejoinsByItselfNobody(), isBusy = true)
    if (state !is FieldState.Open) return@Column
    val side = Modifier.padding(horizontal = Sizes.composerPadding)
    val above = when (val editing = state.editing) {
        Editing.Open -> Words.e1EditingYourMessage()
        Editing.Saving -> Words.shellMessageSaving()
        is Editing.Failed -> didNotWork(editing.code, unknown = Words.eChangeNotSaved()) { Words.eChangeNotSavedCode(it) }
        null -> (state.reply as? ReplyLine.To)?.let { Words.shellComposerReplying(isolated(it.named())) }
    }
    if (above != null) ReplyStrip(above, if (state.editing != null) Words.adminCancel() else Words.shellComposerReplyCancel(), side.padding(bottom = Sizes.composerGap), state.editing) { onAction(FieldAction.Cancel(state.writing)) }
    if (state.files.isNotEmpty()) Tray(state.files, state.mostFiles, state.filesAreFull, isShort, { onAction(FieldAction.RetryFile(it)) }, { onAction(FieldAction.RemoveFile(it)) }, side.padding(bottom = Sizes.chipGap))
    if (state.fetchesPreview) FetchingPreview(side.padding(bottom = Sizes.composerGap)) { onAction(FieldAction.RemovePreview) }
    val left = state.left
    if (left != null) DillaText(
        if (left < 0) Words.e1NCharactersTooMany(-left) else Words.e1NCharactersLeft(left), Type.extraSmall, Modifier.fillMaxWidth().padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.rowPreviewGap),
        if (left < 0) Colors.danger else Dilla.colors.textQuiet, TextAlign.End,
    )
    if (state.waits) FieldNotice(Words.slowWait(state.slowFor.orEmpty()), Modifier)
}

@Composable
private fun FieldRow(state: FieldState.Open, writing: Writing, onAction: (FieldAction) -> Unit, isShort: Boolean) {
    val large = Dilla.look.stacks
    // Round 5: the field's least height goes with the text size (message-field-height), its words in the phone's own face (Type.messageField).
    val high = if (large) Sizes.largestField else stepped(Sizes.messageFieldHeight, Sizes.messageFieldHeightSmallest, Sizes.messageFieldHeightLarge)
    // One line of the phone's own face fills it no higher than that, also at the largest text.
    val around = minOf(Sizes.composerPaddingVertical, ((high.value - Type.messageField.at(Dilla.look.textFactor).line) / 2).coerceAtLeast(0f).dp)
    // By what stands here, which the app may not have shown yet.
    val canSend = state.copy(text = writing.typing.value.text).canSend
    val hasKeyboard = hasKeyboard()
    // What stands beside the field stays at its last line.
    Row(Modifier.fillMaxWidth().padding(start = if (state.place == FieldPlace.Thread) Sizes.composerPadding else Sizes.composerPadding - Sizes.composerGap, end = Sizes.composerPadding, bottom = if (hasKeyboard && !isShort) Sizes.rowPreviewGap else Sizes.composerPadding), Arrangement.spacedBy(Sizes.composerGap), Alignment.Bottom) {
        // An answer in a thread takes no files.
        if (state.place != FieldPlace.Thread) SignButton(Words.dAChannelAttachAPhotoOrFile(), { onAction(FieldAction.Attach) }, Modifier.height(high)) {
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
            state.text, {}, Modifier.weight(1f).focusRequester(writing.focus).onPreInterceptKeyBeforeSoftKeyboard { writing.takes(it, isBefore = true) }.onPreviewKeyEvent { writing.takes(it, isBefore = false) }, busy = state.editing == Editing.Saving, isSecret = false, Type.messageField, tooLong, name = null, state = if (hasKeyboard) Words.e1KeyboardConnectedEnterSends() else null, content = null, keyboard, onDone = null,
            lines = if (large) Sizes.largestMessageFieldMaxLines else Sizes.messageFieldMaxLines,
            written = writing.typing, onWritten = writing::typed,
        ) { isFocused, inner ->
            Box {
                // The label of the field, also once something stands in it.
                Box(Modifier.matchParentSize().semantics { text = AnnotatedString(plain(label)) })
                FieldBox(isFocused, tooLong != null, high, around, inner, before = { DillaText("›", Type.field.copy(weight = BOLD), Modifier.unspoken(), Colors.accent) }) {
                    // With large text a long name would make the empty field three lines high.
                    if (writing.typing.value.text.isEmpty()) DillaText(if (large) Words.dmCallMessage() else label, Type.messageField, Modifier.unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Name, maxLines = 1)
                }
            }
        }
        val send = if (large) Sizes.largestSend else Sizes.touchTarget
        val name = Words.shellComposerSend()
        Box(
            Modifier.size(send).background(if (canSend) Colors.accent else Colors.surfaceHigh, RoundedCornerShape(Sizes.radiusButton))
                .clickable(null, Touch.filled(Sizes.radiusButton), enabled = canSend, role = Role.Button) { writing.send() }.semantics { spokenName = name },
            Alignment.Center,
        ) { Sign(Icons.send, if (large) Sizes.largestRowSign else Sizes.rowSign, if (canSend) Colors.inkOnAccent else Dilla.colors.textQuiet) }
    }
}
/** What the keys of a connected keyboard do, below the field. */
@Composable
private fun KeysHint() = DillaText(Words.e1KeyboardConnectedEnterSendsShiftEnterMakes(), Type.extraSmall, Modifier.padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.composerPadding), Dilla.colors.textQuiet)
/** Of its own, or connected: one with letters, which is not folded away. */
@Composable
private fun hasKeyboard(): Boolean = LocalConfiguration.current.run { keyboard == Configuration.KEYBOARD_QWERTY && hardKeyboardHidden == Configuration.HARDKEYBOARDHIDDEN_NO }
/** Which name the keys of a keyboard would take, once there is a reason to show it. */
@Composable
internal fun Writing.mark(): Int? = marked.takeIf { usesKeys || hasKeyboard() }

/** What the message answers, or that it changes one. */
@Composable
private fun ReplyStrip(text: String, cancel: String, modifier: Modifier, editing: Editing?, onCancel: () -> Unit) {
    val shape = RoundedCornerShape(topEnd = Sizes.radiusButton, bottomEnd = Sizes.radiusButton)
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).background(Colors.surface, shape).drawBehind { drawRect(Colors.accent, size = Size(Sizes.previewEdge.toPx(), size.height)) }.padding(start = Sizes.previewEdge + Sizes.fieldPadding),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // Who waits for the change hears what becomes of it.
        val told = Modifier.weight(1f).padding(vertical = Sizes.rowPreviewGap).then(if (editing != null) Modifier.semantics { liveRegion = LiveRegionMode.Polite } else Modifier)
        if (editing is Editing.Failed) DillaText(text, Type.`interface`, told, Colors.danger)
        else DillaText(text, Type.`interface`, told, Colors.textStrong, shorten = Shortening.Preview, maxLines = 1, strong = true)
        if (editing != Editing.Saving) SignButton(cancel, onCancel) { Sign(Icons.close, Sizes.rowIcon, Colors.textStrong) }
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

/** What a typed sign may mean, the likeliest first. [marked]: which one Enter on a connected keyboard takes. */
@Composable
internal fun Suggestions(suggestions: List<Suggestion>, marked: Int?, modifier: Modifier, onPick: (Suggestion) -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    val scroll = rememberScrollState()
    Column(modifier.fillMaxWidth().heightIn(max = Sizes.touchTarget * Sizes.mentionListMaxRows * (if (Dilla.look.stacks) 2 else 1)).background(Colors.surface2, shape).border(1.dp, Dilla.colors.cardEdge, shape).clip(shape).verticalScroll(scroll, enabled = scroll.maxValue > 0)) {
        suggestions.forEachIndexed { at, suggestion ->
            val isMarked = at == marked
            val view = remember { BringIntoViewRequester() }
            if (isMarked) LaunchedEffect(suggestion) { view.bringIntoView() }
            Row(
                Modifier.fillMaxWidth().bringIntoViewRequester(view).then(if (isMarked) Modifier.background(Colors.surfaceHigh).semantics { selected = true } else Modifier).heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button) { onPick(suggestion) }.padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowPreviewGap),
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
                    is Suggestion.Channel -> Column {
                        DillaText("#${isolated(suggestion.name)}", Type.body, color = Colors.text, shorten = Shortening.Name)
                        if (suggestion.about != null) DillaText(isolated(suggestion.about), Type.`interface`, color = Dilla.colors.textQuiet, shorten = Shortening.Name)
                    }
                    is Suggestion.OfEmoji -> {
                        EmojiView(suggestion.emoji, Type.large)
                        DillaText(":${isolated(suggestion.emoji.name)}:", Type.body, color = Colors.text)
                    }
                }
            }
        }
    }
}
