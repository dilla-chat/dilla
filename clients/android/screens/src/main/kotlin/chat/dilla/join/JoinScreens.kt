package chat.dilla.join

import android.view.View
import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.AccountUnknown
import chat.dilla.components.BannerBlock
import chat.dilla.components.BottomSheet
import chat.dilla.components.Brand
import chat.dilla.components.ButtonKind
import chat.dilla.components.Card
import chat.dilla.components.CheckRow
import chat.dilla.components.CodeField
import chat.dilla.components.DIGITS
import chat.dilla.components.DillaButton
import chat.dilla.components.Dropped
import chat.dilla.components.FactorChoice
import chat.dilla.components.FieldError
import chat.dilla.components.FieldKind
import chat.dilla.components.ForgetSignUp
import chat.dilla.components.Gap
import chat.dilla.components.Hint
import chat.dilla.components.LabelledField
import chat.dilla.components.OnboardingPage
import chat.dilla.components.Push
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SmallButton
import chat.dilla.components.StepLine
import chat.dilla.components.StepTitle
import chat.dilla.components.TextButton
import chat.dilla.components.WordButton
import chat.dilla.components.accountIsUnknown
import chat.dilla.components.didNotWork
import chat.dilla.components.letterByLetter
import chat.dilla.components.placeOf
import chat.dilla.components.stacks
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.SecretPage
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.model.BannerKind
import chat.dilla.model.Held
import chat.dilla.model.Host
import chat.dilla.model.Refusal
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret

private const val STEPS = 6

/** [n] is counted without the terms, which come after the first step where there are any. */
@Composable
private fun Step(n: Int, withTerms: Boolean, isTerms: Boolean = false) {
    val more = if (withTerms) 1 else 0
    val at = if (n == 1 || isTerms) n else n + more
    Gap(Sizes.formButtonTop)
    StepLine(at, Words.onboardingStep(at, STEPS + more), STEPS + more)
}

@Composable
private fun SignInInstead(enabled: Boolean, onSignIn: () -> Unit) = TextButton(Words.a3Step1AlreadyHaveAnAccountSign(), onSignIn, Modifier.fillMaxWidth().padding(top = Sizes.buttonBelow), enabled = enabled)

// Step 1

@Composable
fun JoinScreen(state: JoinState, send: (JoinAction) -> Unit) = OnboardingPage(
    if (state.leadsBack) state.host?.shown ?: Words.a2Step1Instances() else null, if (state.leadsBack) ({ send(JoinAction.Back) }) else null, Words.onboardingConnectTitle(),
) {
    if (!state.leadsBack) Brand(withCursor = true)
    Step(1, state.withTerms)
    val host = state.host?.shown
    val wrong = when (state.problem) {
        null, InviteProblem.NoNewAccounts, InviteProblem.Failed -> null
        InviteProblem.AccountMayExist -> state.host?.let { accountIsUnknown(it.shown, state.accountIsMade) }
        InviteProblem.NotAnInvite -> Words.a1CouldNotJoinPasteA()
        InviteProblem.Expired -> Words.onboardingErrorInviteInvalid()
    }
    StepTitle(Words.onboardingConnectTitle(), if (host != null && wrong == null) Words.a3Step1YouOpenedAnInviteCheck() else Words.onboardingConnectBody())
    if (state.keyIsVoid) KeyIsVoid()
    Gap(Sizes.formFieldTop)
    val canConnect = host != null && state.problem == null
    LabelledField(
        Words.onboardingConnectInvite(), state.invite.text, { send(JoinAction.Edit(Secret(it))) }, FieldKind.Invite, busy = state.busy, hint = Words.a1StartHttps(), error = wrong,
        // After a lost connection it is the "Try again" of the banner.
        onDone = { if (canConnect || host != null && state.problem == InviteProblem.Failed) send(JoinAction.Connect) },
    )
    if (wrong != null) FieldError(wrong)
    val isClosed = state.problem == InviteProblem.NoNewAccounts
    if (host != null && !state.known && wrong == null && !isClosed) ConnectTo(host)
    if (isClosed) BannerBlock(BannerKind.Warning, Words.onboardingClosedTitle(isolated(host.orEmpty())), Modifier.padding(top = Sizes.formTitleTop), second = Words.a3AskThePersonWhoInvited())
    if (state.problem == InviteProblem.Failed) Dropped { send(JoinAction.Connect) }
    Push()
    Gap(Sizes.formButtonTop)
    if (isClosed || state.problem == InviteProblem.AccountMayExist) {
        DillaButton(Words.a3Step1AlreadyHaveAnAccountSign(), { send(JoinAction.SignIn) }, kind = ButtonKind.Secondary)
        TextButton(Words.a3UseAnotherInstance(), { send(JoinAction.UseAnotherInstance) }, Modifier.fillMaxWidth().padding(top = Sizes.buttonBelow), quiet = true)
    } else {
        DillaButton(Words.permConnect(), { send(JoinAction.Connect) }, enabled = canConnect, busy = state.busy, arrow = true)
        SignInInstead(enabled = !state.busy) { send(JoinAction.SignIn) }
    }
}

/** The one that was saved. */
@Composable
private fun KeyIsVoid() = BannerBlock(BannerKind.Warning, Words.a3NoAccountWasMade(), Modifier.padding(top = Sizes.formTitleTop))

/** Before anything is sent there. */
@Composable
private fun ConnectTo(host: String) = Card(Modifier.padding(top = Sizes.formTitleTop)) {
    DillaText(Words.a3Step1NewInstance(), Type.micro.copy(weight = Type.body.weight, capitals = true), color = Dilla.colors.textQuiet)
    DillaText(Words.a3Step1ConnectToInstance(host), Type.row.copy(weight = Type.heading.weight), Modifier.padding(top = Sizes.fieldLabelGap), Colors.text)
    DillaText(Words.a3Step1OnlyContinueIfYouRecognize(), Type.interfaceLarge, Modifier.padding(top = Sizes.fieldErrorGap), Colors.textStrong)
}

// Step 2

@Composable
fun AccountScreen(state: AccountState, send: (AccountAction) -> Unit) {
    val terms = state.terms?.takeIf { !it.done }
    OnboardingPage(state.instance.shown, { send(AccountAction.Back) }, if (terms != null) Words.a3TermsStoreAgreeToTheTerms() else Words.onboardingIdentityTitle()) {
        if (terms != null) AgreeToTerms(state.instance.shown, terms, state.busy, send) else NewAccount(state, send)
    }
}

@Composable
private fun ColumnScope.NewAccount(state: AccountState, send: (AccountAction) -> Unit) {
    Step(2, withTerms = state.terms != null)
    StepTitle(Words.onboardingIdentityTitle(), Words.a3Step2PickAUsernameAndA())
    val name = when (state.nameProblem) {
        null -> null
        NameProblem.Taken -> Words.onboardingErrorUsernameTaken()
        NameProblem.AgainstTheRule -> Words.onboardingErrorUsernameRule()
    }
    val short = Words.onboardingErrorPasswordShort().takeIf { state.passwordTooShort }
    val isWrong = name != null || short != null
    // What is missing is said once a person asks for the account: with nothing typed there is nothing to say.
    val canCreate = state.name.isNotBlank() && state.password.text.isNotEmpty() && !isWrong && state.failure.leavesTheButton
    var asked by remember { mutableStateOf(false) }
    val create = { asked = true; send(AccountAction.Create) }
    // Once the answer is there, whoever asked is in the first field that is wrong, and has it in sight.
    val (nameField, passwordField) = remember { FocusRequester.createRefs() }
    LaunchedEffect(asked, isWrong, state.busy) {
        if (!asked || state.busy || !isWrong) return@LaunchedEffect
        asked = false
        (if (name != null) nameField else passwordField).requestFocus()
    }
    if (state.keyIsVoid) KeyIsVoid()
    Gap(Sizes.formFieldTop)
    LabelledField(Words.onboardingIdentityUsername(), state.name, { send(AccountAction.EditName(it)) }, FieldKind.NewUsername, Modifier.focusRequester(nameField), busy = state.busy, error = name)
    if (name != null) FieldError(name)
    Gap(Sizes.formTitleTop)
    LabelledField(Words.onboardingIdentityPassword(), state.password.text, { send(AccountAction.EditPassword(Secret(it))) }, FieldKind.NewPassword, Modifier.focusRequester(passwordField), busy = state.busy, error = short, onDone = { if (canCreate) create() })
    if (short != null) FieldError(short, waits = true) else Hint(Words.a3Step2AtLeast12CharactersYour(), Modifier.padding(top = Sizes.fieldLabelGap))
    NotMade(state.failure, state.instance, create)
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(if (state.busy) Words.onboardingKeysPreparing() else Words.onboardingIdentitySubmit(), create, enabled = canCreate, busy = state.busy, saysBusy = true, arrow = !state.busy)
    // While something is wrong, the page is about that alone.
    if (!isWrong && state.failure == null) SignInInstead(enabled = !state.busy) { send(AccountAction.SignIn) }
}

/** Why the last try came to nothing. [onTryAgain]: null where a banner below this one has the button. With [mayExist] nobody knows that no account was made. */
@Composable
internal fun NotMade(failure: AccountFailure?, instance: Host, onTryAgain: (() -> Unit)?, mayExist: Boolean = false) {
    val top = Modifier.padding(top = Sizes.formTitleTop)
    when (failure) {
        null -> Unit
        AccountFailure.ConnectionDropped -> Dropped(onTryAgain)
        is AccountFailure.TooManyTries -> BannerBlock(BannerKind.Warning, if (failure.seconds == null) Words.onboardingErrorRateLimitedNoWait() else Words.onboardingErrorRateLimited(failure.seconds), top, counts = true)
        AccountFailure.DetailsRefused -> BannerBlock(BannerKind.Error, Words.onboardingErrorDetailsRefused(isolated(instance.shown)), top)
        AccountFailure.OtherInstance -> BannerBlock(BannerKind.Error, if (mayExist) Words.a3OtherInstanceForget() else Words.onboardingErrorOtherInstance(), top)
        is AccountFailure.Failed -> BannerBlock(BannerKind.Error, didNotWork(failure.code) { if (mayExist) Words.settingsErrorOther(it) else Words.onboardingErrorOther(it) }, top)
    }
}
internal val AccountFailure?.hasToWait get() = (this as? AccountFailure.TooManyTries)?.seconds != null
/** A lost connection has its own button to try again. */
private val AccountFailure?.leavesTheButton get() = this != AccountFailure.ConnectionDropped && !hasToWait

@Composable
private fun ColumnScope.AgreeToTerms(instance: String, terms: Terms, busy: Boolean, send: (AccountAction) -> Unit) {
    Step(2, withTerms = true, isTerms = true)
    StepTitle(Words.a3TermsStoreAgreeToTheTerms(), Words.a3TermsYouAgreeToThemOnce())
    Gap(Sizes.formFieldTop)
    Column(verticalArrangement = Arrangement.spacedBy(Sizes.rowGap)) {
        ToRead(Words.a3TermsDillasTerms(), Words.a3TermsForTheApp()) { send(AccountAction.ReadAppTerms) }
        ToRead(Words.a3TermsRulesOfInstance(isolated(instance)), Words.a3TermsSetByThePeopleWho()) { send(AccountAction.ReadInstanceRules) }
    }
    Push()
    Gap(Sizes.formButtonTop)
    CheckRow(Words.a3TermsIAgreeToBoth(), terms.ticked, { send(AccountAction.TickTerms(it)) }, inForm = true)
    Gap(Sizes.fieldPadding)
    DillaButton(Words.a5Continue(), { send(AccountAction.Agree) }, enabled = terms.ticked, busy = busy, arrow = true)
}

/** A text that opens on a page of its own. With large text its button stands below its name. */
@Composable
private fun ToRead(title: String, about: String, onRead: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    // Its word stands at the padding of the card, and what the finger has around it goes beyond.
    val beyond = if (Dilla.look.stacks) -Sizes.toastButtonPadding else Sizes.toastButtonPadding
    val read: @Composable () -> Unit = { WordButton("${Words.a3TermsRead()} ›", onRead, Modifier.offset(x = beyond), name = "${Words.a3TermsRead()}, $title") }
    val names: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier.semantics(mergeDescendants = true) {}) {
            DillaText(title, Type.body.copy(weight = SEMI_BOLD), color = Colors.text)
            Hint(about)
        }
    }
    val card = Modifier.fillMaxWidth().heightIn(min = Sizes.settingsRowTwoLines).background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(horizontal = Sizes.fieldBelow, vertical = Sizes.settingsRowPadding)
    if (Dilla.look.stacks) Column(card) { names(Modifier); read() } else Row(card, verticalAlignment = Alignment.CenterVertically) { names(Modifier.weight(1f)); read() }
}

// Step 3

private const val GROUPS_IN_A_ROW = 4

/** No way leads back: this is the one time that the key is shown. The account is made with the way on, and not before. */
@Composable
fun RecoveryKeyScreen(state: RecoveryKeyState, send: (RecoveryKeyAction) -> Unit) = SheetOver(
    state.forget?.let { { ForgetSignUp(state.instance, it, { send(RecoveryKeyAction.KeepSignUp) }, { send(RecoveryKeyAction.ForgetSignUp) }, isMade = state.held == Held.Unfinished) } },
) { RecoveryKeyPage(state, send) }

@Composable
private fun RecoveryKeyPage(state: RecoveryKeyState, send: (RecoveryKeyAction) -> Unit) = OnboardingPage(placeOf(state.instance, state.handle), onBack = null, Words.onboardingKeysTitle()) {
    SecretPage()
    Step(3, state.withTerms)
    StepTitle(Words.onboardingKeysTitle(), Words.onboardingKeysBody())
    Gap(Sizes.formButtonTop)
    Key(state.groups)
    Beside(Words.a3Step3SaveToFiles(), { send(RecoveryKeyAction.SaveToFiles) }, Words.onboardingKeysPrint(), { send(RecoveryKeyAction.Print) })
    Hint(Words.a3Step3DillaNeverKeepsThisKey(), Modifier.padding(top = Sizes.fieldPadding))
    val tryAgain = { send(RecoveryKeyAction.Continue) }
    NotMade(state.failure, state.instance, tryAgain.takeIf { !state.mayExist && !state.busy }, state.mayExist)
    // Said until the instance has answered, whatever went wrong since. Then the way on is in its banner, and the way out below it.
    if (state.mayExist) {
        if (state.failure == null && state.refusal != null) BannerBlock(BannerKind.Error, state.refusal.words(state), Modifier.padding(top = Sizes.formTitleTop))
        AccountUnknown(state.instance.shown, Modifier.padding(top = Sizes.formTitleTop), tryAgain.takeIf { !state.busy && !state.failure.hasToWait }, isMade = state.held == Held.Unfinished)
        TextButton(Words.bootRevokedAction(), { send(RecoveryKeyAction.ForgetDevice) }, Modifier.fillMaxWidth(), quiet = true)
    }
    // No account has these keys, so they go without a question.
    else if (state.failure != null) TextButton(Words.onboardingStartOverConfirm(), { send(RecoveryKeyAction.StartOver) }, Modifier.fillMaxWidth(), enabled = !state.busy, quiet = true)
    // The box is for the key alone. Once the account was asked for, nobody takes it back.
    val isAsked = state.busy || state.failure != null || state.mayExist
    val isMade = state.busy && !state.mayExist && state.failure == null
    Ticked(
        Words.onboardingKeysAcknowledge(), state.saved, { send(RecoveryKeyAction.Tick(it)) }, if (isMade) Words.onboardingKeysSubmitting() else Words.a3Step3ISavedIt(), { send(RecoveryKeyAction.Continue) },
        canTick = !isAsked, canGoOn = state.failure.leavesTheButton && !state.mayExist, busy = state.busy, saysBusy = isMade,
    )
}

/** Why the instance refused, while nobody knows whether the account is there. Not in the words of the pages before, which say what to do in a field that is not here. */
@Composable
private fun Refusal.words(state: RecoveryKeyState): String = when (this) {
    Refusal.NameTaken -> Words.a3NameIsTaken(isolated(state.handle), isolated(state.instance.shown))
    Refusal.DetailsRefused -> Words.a3DetailsNotAccepted(isolated(state.instance.shown))
    Refusal.InviteInvalid -> Words.joinErrorInvalid()
    Refusal.NoNewAccounts -> Words.onboardingClosedTitle(isolated(state.instance.shown))
}

/**
 * The groups are stops of their own. One before them reads all of them out in one go: it lies under them and not around them, as a reader takes what
 * stands in a button for a part of it.
 */
@Composable
private fun Key(groups: List<Secret>) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    val view = LocalView.current
    val readAloud = Words.readAloudRecoveryKey()
    Box(Modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).semantics { isTraversalGroup = true }) {
        // Nothing for a keyboard to stop at: only a reader has this.
        if (isTouchExplored()) Box(Modifier.matchParentSize().focusProperties { canFocus = false }.clickable(null, null, role = Role.Button) { view.readOut(groups) }.semantics {
            contentDescription = readAloud
            traversalIndex = -1f
        })
        Column(Modifier.padding(horizontal = Sizes.keyPaddingHorizontal, vertical = Sizes.keyPaddingVertical), Arrangement.spacedBy(Sizes.keyLineGap)) {
            for (row in groups.chunked(GROUPS_IN_A_ROW)) Row {
                for (group in row) DillaText(group.text, Type.key, Modifier.weight(1f).semantics { text = letterByLetter(group.text) }, Colors.text, TextAlign.Center, maxLines = 1)
                repeat(GROUPS_IN_A_ROW - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}
/** Whether a screen reader reads out what a finger is on. Someone who steers by voice or by a switch hears nothing of it. */
@Composable
private fun isTouchExplored(): Boolean {
    val context = LocalContext.current
    val manager = remember(context) { context.getSystemService(AccessibilityManager::class.java) }
    var isOn by remember(manager) { mutableStateOf(manager.isTouchExplorationEnabled) }
    DisposableEffect(manager) {
        val listener = AccessibilityManager.TouchExplorationStateChangeListener { isOn = it }
        manager.addTouchExplorationStateChangeListener(listener)
        // It may have changed between the first drawing and here.
        isOn = manager.isTouchExplorationEnabled
        onDispose { manager.removeTouchExplorationStateChangeListener(listener) }
    }
    return isOn
}
/** Once, sign by sign, with a stop after each group. Only a reader that runs hears it. */
@Suppress("DEPRECATION") // What Android names in its place says a text whenever it changes. This is one that was asked for, and stands nowhere.
private fun View.readOut(groups: List<Secret>) = announceForAccessibility(groups.joinToString(". ") { it.text.toList().joinToString(" ") })

/** Two ways to keep what is shown. With large text they stand under each other. */
@Composable
private fun Beside(first: String, onFirst: () -> Unit, second: String, onSecond: () -> Unit) {
    val button: @Composable (String, () -> Unit, Modifier) -> Unit = { name, onClick, modifier -> DillaButton(name, onClick, modifier, ButtonKind.Secondary, light = true) }
    val space = Arrangement.spacedBy(Sizes.buttonGap)
    val top = Modifier.padding(top = Sizes.fieldPadding)
    if (Dilla.look.stacks) Column(top, space) { button(first, onFirst, Modifier); button(second, onSecond, Modifier) }
    else Row(top, space) { button(first, onFirst, Modifier.weight(1f)); button(second, onSecond, Modifier.weight(1f)) }
}

/** The way on waits until the person says that they have kept it. */
@Composable
private fun ColumnScope.Ticked(text: String, ticked: Boolean, onTick: (Boolean) -> Unit, next: String, onNext: () -> Unit, canTick: Boolean = true, canGoOn: Boolean = true, busy: Boolean = false, saysBusy: Boolean = false) {
    Push()
    Gap(Sizes.formButtonTop)
    CheckRow(text, ticked, onTick, inForm = true, enabled = canTick)
    Gap(Sizes.fieldPadding)
    DillaButton(next, onNext, enabled = ticked && canGoOn, busy = busy, saysBusy = saysBusy, arrow = !busy)
}

// Step 4

@Composable
fun FactorScreen(state: FactorState, send: (FactorAction) -> Unit) = SheetOver(
    state.forget?.let { { ForgetSignUp(state.instance, it, { send(FactorAction.KeepSignUp) }, { send(FactorAction.ForgetSignUp) }, isMade = true) } },
) { FactorPage(state, send) }

@Composable
private fun FactorPage(state: FactorState, send: (FactorAction) -> Unit) = OnboardingPage(placeOf(state.instance, state.handle), onBack = null, Words.factorChooseTitle()) {
    var chosen by rememberSaveable { mutableStateOf(SecondFactor.AuthenticatorApp) }
    val factor = if (state.passkeyPossible) chosen else SecondFactor.AuthenticatorApp
    Step(4, state.withTerms)
    StepTitle(Words.factorChooseTitle(), Words.a3Step4RequiredForSigningInOn())
    Gap(Sizes.formFieldTop)
    FactorChoice(Words.a3Step4YourFingerprintYourFaceOr(state.instance.shown), factor, { chosen = it }, state.passkeyPossible)
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.a5Continue(), { send(FactorAction.Continue(factor)) }, busy = state.busy, arrow = true)
    TextButton(Words.bootRevokedAction(), { send(FactorAction.ForgetDevice) }, Modifier.fillMaxWidth().padding(top = Sizes.buttonBelow), enabled = !state.busy)
}

// Step 5

@Composable
fun AuthenticatorScreen(state: AuthenticatorState, send: (AuthenticatorAction) -> Unit) = OnboardingPage(placeOf(state.instance, state.handle), { send(AuthenticatorAction.Back) }, Words.signinTotpTitle()) {
    SecretPage()
    Step(5, state.withTerms)
    val dropped = state.problem == DigitsProblem.ConnectionDropped
    StepTitle(Words.signinTotpTitle(), if (dropped) Words.signinTotpBody() else Words.a3Step5AddDillaToYourAuthenticator())
    // With the digits typed the key is in the app already, and the page is about the connection.
    if (!dropped) {
        if (state.replacesEarlier) BannerBlock(BannerKind.Warning, Words.a3EarlierEntryIsOver(isolated(state.handle), isolated(state.instance.name)), Modifier.padding(top = Sizes.formTitleTop))
        Gap(Sizes.formButtonTop)
        SetupKey(state.setupKey, enabled = !state.busy, send)
        Gap(Sizes.formFieldTop)
        Hint(Words.a3Step5SixDigitsTheAppShows())
        Gap(Sizes.rowGap)
    } else Gap(Sizes.formFieldTop)
    val canVerify = state.digits.text.length == DIGITS && !dropped
    val wrong = Words.a2CodeStepThatCodeDidNotWork().takeIf { state.problem == DigitsProblem.Wrong }
    CodeField(state.digits.text, { send(AuthenticatorAction.Edit(Secret(it))) }, { if (canVerify) send(AuthenticatorAction.Verify) }, busy = state.busy, error = wrong)
    if (wrong != null) FieldError(wrong)
    if (dropped) Dropped { send(AuthenticatorAction.Verify) }
    Hint(if (dropped) Words.a3NothingIsLostYourName() else Words.a3Step5ThisStepWaitsForYou(), Modifier.padding(top = Sizes.pickRowGap))
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.signinTotpSubmit(), { send(AuthenticatorAction.Verify) }, enabled = canVerify, busy = state.busy, arrow = true)
}

private const val GROUP = 4

@Composable
private fun SetupKey(key: Secret, enabled: Boolean, send: (AuthenticatorAction) -> Unit) = Card {
    DillaButton(Words.a3Step5OpenAuthenticatorApp(), { send(AuthenticatorAction.OpenApp) }, kind = ButtonKind.Aside, enabled = enabled, light = true)
    Hint(Words.a3Step5OrAddItByHand(), Modifier.padding(top = Sizes.cardPadding))
    val groups = key.text.filter { it.isLetterOrDigit() }.chunked(GROUP).joinToString(" ")
    val letters: @Composable (Modifier) -> Unit = { modifier ->
        DillaText(groups, Type.body.copy(weight = SEMI_BOLD, tracking = Type.key.tracking), modifier.semantics { text = letterByLetter(groups) }, Colors.text)
    }
    val copy: @Composable () -> Unit = { SmallButton(Words.factorCodesCopy(), { send(AuthenticatorAction.CopySetupKey) }, enabled = enabled) }
    val top = Modifier.padding(top = Sizes.fieldErrorGap)
    if (Dilla.look.stacks) Column(top, Arrangement.spacedBy(Sizes.buttonGap)) { letters(Modifier); copy() }
    else Row(top, Arrangement.spacedBy(Sizes.pickRowGap), Alignment.CenterVertically) { letters(Modifier.weight(1f)); copy() }
}

// Step 6

@Composable
fun BackupCodesScreen(state: BackupCodesState, send: (BackupCodesAction) -> Unit) = OnboardingPage(placeOf(state.instance, state.handle), onBack = null, Words.onboardingDoneTitle()) {
    SecretPage()
    Step(6, state.withTerms)
    StepTitle(Words.onboardingDoneTitle(), Words.onboardingDoneBody())
    if (state.replacesEarlier) BannerBlock(BannerKind.Warning, Words.a3EarlierCodesAreOver(), Modifier.padding(top = Sizes.formTitleTop))
    DillaText(Words.a3Step6EachBackupCodeSignsYou(), Type.interfaceLarge, Modifier.padding(top = Sizes.formButtonTop), Colors.textStrong)
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Column(
        Modifier.padding(top = Sizes.pickRowGap).fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(horizontal = Sizes.cardPadding, vertical = Sizes.fieldPadding),
        Arrangement.spacedBy(Sizes.textGapSmall),
    ) {
        for (code in state.codes) DillaText(code.text, Type.body.copy(weight = SEMI_BOLD), Modifier.semantics { text = letterByLetter(code.text) }, Colors.text)
    }
    Beside(Words.a3Step3SaveToFiles(), { send(BackupCodesAction.SaveToFiles) }, Words.factorCodesCopy(), { send(BackupCodesAction.Copy) })
    Ticked(Words.onboardingDoneCodesAck(), state.saved, { send(BackupCodesAction.Tick(it)) }, Words.onboardingDoneNext(), { send(BackupCodesAction.OpenDilla) })
}

// With an account

/** Over Home, inside a [chat.dilla.components.SheetOver]. */
@Composable
fun JoinServerSheet(state: JoinServerState, send: (JoinServerAction) -> Unit) = BottomSheet(SheetSize.Small, Words.joinTitle(), { send(JoinServerAction.Cancel) }) {
    val wrong = when (state.problem) {
        null -> null
        JoinServerProblem.Expired -> Words.joinErrorInvalid()
        JoinServerProblem.NotAnInvite -> Words.joinErrorMalformed()
        JoinServerProblem.NotForAServer -> Words.joinErrorNotCommunity()
        JoinServerProblem.SignedOut -> null
        JoinServerProblem.NotAccepted -> Words.joinErrorForbidden()
        is JoinServerProblem.Failed -> didNotWork(state.problem.code) { Words.joinErrorOther(it) }
    }
    val isSignedOut = state.problem == JoinServerProblem.SignedOut
    // The same invite gives the same answer, unless something else went wrong.
    val canJoin = state.invite.text.isNotBlank() && (state.problem == null || state.problem is JoinServerProblem.Failed)
    val next = { send(if (isSignedOut) JoinServerAction.SignIn else JoinServerAction.Join) }
    Column(Modifier.padding(start = Sizes.sheetRowPadding, top = Sizes.fieldPadding, end = Sizes.sheetRowPadding)) {
        LabelledField(Words.joinInviteHint(), state.invite.text, { send(JoinServerAction.Edit(Secret(it))) }, FieldKind.Invite, busy = state.busy, error = wrong, onDone = { if (canJoin || isSignedOut) next() })
        if (wrong != null) FieldError(wrong)
        val shape = RoundedCornerShape(Sizes.radiusButton)
        DillaText(
            if (isSignedOut) Words.cSignInToInstanceTo(isolated(state.instance.shown)) else Words.c4YouJoinAsNameOn(isolated(state.handle), isolated(state.instance.shown)), Type.`interface`,
            Modifier.semantics { if (isSignedOut) liveRegion = LiveRegionMode.Polite }.padding(top = Sizes.pickRowGap).fillMaxWidth().border(1.dp, Dilla.colors.cardEdge, shape).padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowGap), Colors.textStrong,
        )
        Gap(Sizes.cardPadding)
        DillaButton(if (isSignedOut) Words.c4SignIn() else if (state.busy) Words.joinJoining() else Words.joinSubmit(), next, enabled = canJoin || isSignedOut, busy = state.busy, saysBusy = true)
        TextButton(Words.adminCancel(), { send(JoinServerAction.Cancel) }, Modifier.padding(top = Sizes.rowPreviewGap).fillMaxWidth(), quiet = true)
    }
}
