package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withAnnotation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.fixedSize
import chat.dilla.design.isolated
import chat.dilla.design.style
import chat.dilla.model.BannerKind
import chat.dilla.model.Forget
import chat.dilla.model.Host
import chat.dilla.model.Progress
import chat.dilla.model.SecondFactor
import chat.dilla.model.ownCode

// What the pages of signing in and of making an account share.

/** Where a page belongs: the instance, and once it is known whose account it is. */
internal fun placeOf(instance: Host, handle: String) = placeOf(instance.shown, handle)
internal fun placeOf(instance: String, handle: String) = "${isolated(instance)} · @${isolated(handle)}"
@Composable internal fun ColumnScope.Push() = Spacer(Modifier.weight(1f))
@Composable internal fun Hint(text: String, modifier: Modifier = Modifier) = DillaText(text, Type.`interface`, modifier, Dilla.colors.textQuiet)

/** Where no way leads back, the name of the app stands in the place of the way. */
@Composable
internal fun Brand(withCursor: Boolean = false) = Row(Modifier.heightIn(min = Sizes.touchTarget), Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
    val name = Words.settingsRedesignAboutGroupDilla()
    // The letter belongs to its tile and does not grow out of it.
    val letter = Type.interfaceLarge.copy(weight = Type.heading.weight).style(Colors.avatarInitials).copy(fontSize = with(LocalDensity.current) { Type.interfaceLarge.size.dp.toSp() })
    Box(Modifier.size(Sizes.brandTile).background(Colors.brand, RoundedCornerShape(Sizes.radiusRow)), Alignment.Center) { BasicText(name.take(1), Modifier.fixedSize().unspoken(), letter) }
    DillaText(name, Type.`interface`.copy(weight = Type.heading.weight, tracking = Type.micro.tracking, capitals = true), color = Colors.text)
    // Half of the one that stands after the welcome.
    if (withCursor) Box(Modifier.size(Sizes.startCaretWidth / 2, Sizes.startCaretHeight / 2).background(Colors.brand))
}

/** The connection was lost on the way. What was typed is still there. [onTryAgain]: null where a banner below this one has the button. */
@Composable
internal fun Dropped(onTryAgain: (() -> Unit)?) =
    BannerBlock(BannerKind.Warning, Words.signinErrorNetwork(), Modifier.padding(top = Sizes.formTitleTop), button = Words.j1TryAgain().takeIf { onTryAgain != null }, onButton = onTryAgain ?: {})

@Composable
internal fun accountIsUnknown(instance: String, isMade: Boolean = false): String = if (isMade) Words.a3AccountIsNotFinished() else Words.a3AccountIsUnknown(isolated(instance))

/** Whether an account was made is not known, as the answer was lost, or with [isMade] it was and is not finished. [onAskAgain]: null while the instance is asked, or has to wait. */
@Composable
internal fun AccountUnknown(instance: String, modifier: Modifier, onAskAgain: (() -> Unit)?, isMade: Boolean = false) =
    BannerBlock(BannerKind.Warning, accountIsUnknown(instance, isMade), modifier, button = Words.j1TryAgain().takeIf { onAskAgain != null }, onButton = onAskAgain ?: {})

/**
 * The account may exist, and with [isMade] it does, and then it is lost with this. So Keep is the main answer, and nothing here says that there is no
 * account. The recovery key is not named, as it opens nothing yet: its backup goes to the instance only after the second factor.
 */
@Composable
internal fun ForgetSignUp(instance: Host, forget: Forget, onKeep: () -> Unit, onForget: () -> Unit, isMade: Boolean = false) {
    val runs = forget == Forget.Running
    val forgetIt = if (runs) Words.factorSettingsRemoveBusy() else if (forget == Forget.Asked) Words.bootRevokedConfirmAction() else Words.j1TryAgain()
    Question(
        Words.a3ForgetSignUp(), if (isMade) Words.a3ForgetMadeSignUpText() else Words.a3ForgetSignUpText(),
        SheetAction(Words.a3Keep(), enabled = !runs, onClick = onKeep), SheetAction(forgetIt, danger = true, onClick = onForget), onClose = onKeep, otherIsBusy = runs,
        wrong = when (forget) {
            Forget.Asked, Forget.Running -> null
            Forget.ConnectionDropped -> Words.signinErrorNetwork()
            Forget.KeyKept -> Words.c3KeyWasNotDeleted(isolated(instance.shown))
            is Forget.Failed -> didNotWork(forget.code) { Words.settingsErrorOther(it) }
        },
    )
}

/** That something failed, with its code in [words]. One that is not our own is a text of somebody else, and is not shown: it says what is [unknown] instead. */
@Composable
internal fun didNotWork(code: String, unknown: String = Words.privateResultFailed(), words: @Composable (String) -> String): String = ownCode(code)?.let { words(it) } ?: unknown

/** The two ways to prove at a new device who it is. [passkey]: what the page says of that way. */
@Composable
internal fun FactorChoice(passkey: String, chosen: SecondFactor, onChoose: (SecondFactor) -> Unit, passkeyPossible: Boolean = true) = Column(Modifier.selectableGroup(), Arrangement.spacedBy(Sizes.pickRowGap)) {
    ChoiceCard(Words.factorChooseApp(), Words.a3Step4ASixDigitCodeThat(), chosen == SecondFactor.AuthenticatorApp, { onChoose(SecondFactor.AuthenticatorApp) })
    if (passkeyPossible) ChoiceCard(Words.factorChoosePasskey(), passkey, chosen == SecondFactor.Passkey, { onChoose(SecondFactor.Passkey) })
}

/** What a reader says of a part of a key or a code: "0123" is no number. */
internal fun letterByLetter(letters: String): AnnotatedString = buildAnnotatedString { withAnnotation(VerbatimTtsAnnotation(letters)) { append(letters) } }

/** How much of the history is here already. [short]: over a list, which can be used meanwhile. */
@Composable
internal fun Restoring(progress: Progress, modifier: Modifier = Modifier, short: Boolean = false) = Card(modifier, if (short) PaddingValues(Sizes.fieldBelow, Sizes.fieldPadding) else PaddingValues(Sizes.cardPadding)) {
    val isJoining = progress.joining > 0
    val isDone = !isJoining && progress.done >= progress.total
    val counted = if (isJoining) Words.a4RestoreNConversationsToGo(progress.joining) else Words.d5NOfTotal(progress.done, progress.total)
    val title = if (short) Type.interfaceLarge.copy(weight = SEMI_BOLD) else Type.body.copy(weight = Type.heading.weight)
    Column(Modifier.semantics(mergeDescendants = true) { if (isDone) liveRegion = LiveRegionMode.Polite }) {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.rowGap), verticalAlignment = Alignment.CenterVertically) {
            DillaText(if (isDone) Words.restoreDone() else Words.restoreTitle(), title, Modifier.weight(1f), Colors.text)
            if (!Dilla.look.stacks) Hint(counted)
        }
        if (Dilla.look.stacks) Hint(counted)
    }
    // A finger that looks for the bar gets the height of a target. That lies under the words above and below, which come first where both are.
    val above = if (short) Sizes.rowGap else Sizes.pickRowGap
    val part = if (progress.total == 0) 1f else progress.done.toFloat() / progress.total
    val name = Words.b1HistoryRestored()
    // On a page of its own, and once it is full, it says nothing that the words above it do not. Without the merge Compose leaves it out of what is swiped through.
    // While joining, all parts are read and the bar is full: it says nothing of the joining.
    val spoken = if (isDone || isJoining || !short) Modifier else Modifier.semantics(mergeDescendants = true) { contentDescription = name; progressBarRangeInfo = ProgressBarRangeInfo(part, 0f..1f) }
    Box(Modifier.padding(top = above).zIndex(-1f).overlapping((Sizes.touchTarget - Sizes.sliderTrack) / 2).fillMaxWidth().height(Sizes.touchTarget).then(spoken), Alignment.CenterStart) {
        Box(Modifier.fillMaxWidth().height(Sizes.sliderTrack).background(Dilla.colors.cardEdge, CircleShape)) {
            Box(Modifier.fillMaxWidth(part).height(Sizes.sliderTrack).background(Colors.accent, CircleShape))
        }
    }
    if (!isDone && !short) {
        Gap(Sizes.pickRowGap)
        DillaText(Words.b3YouCanStartNowOlder(), Type.interfaceLarge, color = Colors.textStrong)
    }
}
