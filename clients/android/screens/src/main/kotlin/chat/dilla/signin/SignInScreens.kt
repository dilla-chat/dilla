package chat.dilla.signin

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.AccountUnknown
import chat.dilla.components.BannerBlock
import chat.dilla.components.Brand
import chat.dilla.components.ButtonKind
import chat.dilla.components.Card
import chat.dilla.components.CodeField
import chat.dilla.components.DIGITS
import chat.dilla.components.DillaButton
import chat.dilla.components.Dropped
import chat.dilla.components.FactorChoice
import chat.dilla.components.FieldCount
import chat.dilla.components.FieldError
import chat.dilla.components.FieldKind
import chat.dilla.components.ForgetSignUp
import chat.dilla.components.Gap
import chat.dilla.components.Hint
import chat.dilla.components.LabelledField
import chat.dilla.components.OnboardingPage
import chat.dilla.components.Push
import chat.dilla.components.Restoring
import chat.dilla.components.SectionLine
import chat.dilla.components.SheetOver
import chat.dilla.components.Sign
import chat.dilla.components.SmallButton
import chat.dilla.components.Spinner
import chat.dilla.components.StepLine
import chat.dilla.components.StepTitle
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.WarningCard
import chat.dilla.components.accountIsUnknown
import chat.dilla.components.letterByLetter
import chat.dilla.components.pageTitle
import chat.dilla.components.placeOf
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.SecretPage
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.join.NotMade
import chat.dilla.join.hasToWait
import chat.dilla.model.BannerKind
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret

@Composable
private fun Step(n: Int) {
    Gap(Sizes.formButtonTop)
    StepLine(n, Words.a2Step1SignInStepNOf(n))
}

// A1

@Composable
fun StartScreen(state: StartState, send: (StartAction) -> Unit) {
    val inDoubt = state.unfinished as? Unfinished.Unknown
    SheetOver(inDoubt?.forget?.let { { ForgetSignUp(inDoubt.instance, it, { send(StartAction.KeepSignUp) }, { send(StartAction.ForgetSignUp) }, inDoubt.isMade) } }) { StartPage(state, send) }
}

@Composable
private fun StartPage(state: StartState, send: (StartAction) -> Unit) = OnboardingPage(place = null, onBack = null, "${Words.a1StartYourPeople()} ${Words.a1StartYourInstance()}") {
    val atRest = !state.checking && state.problem == null
    Brand()
    Gap(Sizes.startTitleTop)
    Welcome(withCursor = atRest)
    val under = Modifier.padding(top = Sizes.fieldBelow)
    // No board yet (v0): the error banner with the engine's code, as a failed page has.
    if (state.failed != null) BannerBlock(BannerKind.Error, Words.settingsErrorOther(state.failed), under)
    when (val unfinished = state.unfinished) {
        null -> Unit
        Unfinished.NoAccount -> BannerBlock(BannerKind.Warning, Words.a3NoAccountStartOver(), under)
        is Unfinished.Unknown -> {
            NotMade(unfinished.failure, unfinished.instance, onTryAgain = null, mayExist = true)
            AccountUnknown(unfinished.instance.shown, under, onAskAgain = if (unfinished.asking || unfinished.failure.hasToWait) null else ({ send(StartAction.AskAgain) }), unfinished.isMade)
            TextButton(Words.bootRevokedAction(), { send(StartAction.ForgetDevice) }, Modifier.fillMaxWidth(), quiet = true, enabled = !state.checking)
        }
    }
    // While something is checked or wrong, the page is about that alone.
    if (atRest) DillaText(Words.a1StartConnectToTheDillaAddress(), Type.body, Modifier.padding(top = Sizes.fieldBelow), Dilla.colors.textQuiet)
    Gap(Sizes.formFieldTop)
    val inviteProblem = if (state.isRefused) accountIsUnknown(checkNotNull(state.inviteHost).shown, (state.unfinished as? Unfinished.Unknown)?.isMade == true) else Words.a1CouldNotJoinPasteA().takeIf { state.problem == StartProblem.BadInvite }
    val connect = { if (!state.isRefused) send(StartAction.Connect) }
    LabelledField(
        Words.onboardingConnectInvite(), state.invite.text, { send(StartAction.EditInvite(Secret(it))) }, FieldKind.Invite, busy = state.checking, hint = Words.a1StartHttps(), error = inviteProblem,
        helper = { SmallButton(Words.a1StartPaste(), { send(StartAction.PasteInvite) }, enabled = !state.checking, filled = true) },
    )
    if (inviteProblem != null) FieldError(inviteProblem)
    if (atRest) Hint(Words.a1StartTheQuickestWayInTap(), Modifier.padding(top = Sizes.fieldLabelGap))
    SectionLine(Words.keyboardOr(), Modifier.padding(vertical = Sizes.groupLabelPaddingTop), centred = true)
    val addressProblem = Words.a1CouldNotConnectEnterA().takeIf { state.problem == StartProblem.CouldNotConnect }
    LabelledField(
        Words.a1StartInstanceAddress(), state.address, { send(StartAction.EditAddress(it)) }, FieldKind.Address, busy = state.checking, hint = if (inviteProblem == null) Words.a1StartHttps() else "", error = addressProblem,
        onDone = connect,
    )
    if (addressProblem != null) FieldError(addressProblem)
    Push()
    Gap(Sizes.groupLabelPaddingTop)
    if (atRest || state.instances.isNotEmpty()) {
        SectionLine(Words.a1StartYourInstances())
        Gap(Sizes.fieldLabelGap)
        if (state.instances.isEmpty()) Hint(Words.a1StartAnInstanceYouConnectTo())
        for (instance in state.instances) Instance(instance, enabled = !state.checking) { send(StartAction.Open(instance.id)) }
        Gap(Sizes.groupLabelPaddingTop)
    }
    val checked = state.checkedHost ?: state.address
    DillaButton(if (state.checking) Words.a1CheckingHost(checked) else Words.permConnect(), connect, enabled = !state.isRefused, busy = state.checking, saysBusy = true, arrow = !state.checking)
}

@Composable
private fun Welcome(withCursor: Boolean) = Column(Modifier.pageTitle().semantics(mergeDescendants = true) {}) {
    DillaText(Words.a1StartYourPeople(), Type.welcome, color = Colors.text)
    // The cursor stands after the last letter, also where large text takes a second line. The space at the end is kept for it.
    var end by remember { mutableStateOf(Offset.Unspecified) }
    val cursor = Modifier.drawBehind {
        if (withCursor && end.isSpecified) drawRect(Colors.brand, Offset(end.x + Sizes.fieldGap.toPx(), end.y - Sizes.startCaretHeight.toPx() / 2), Size(Sizes.startCaretWidth.toPx(), Sizes.startCaretHeight.toPx()))
    }
    DillaText(Words.a1StartYourInstance(), Type.welcome, cursor.padding(end = Sizes.fieldGap + Sizes.startCaretWidth), Colors.text) { text ->
        val last = text.lineCount - 1
        end = Offset(text.getLineRight(last), (text.getLineTop(last) + text.getLineBottom(last)) / 2)
    }
}

@Composable
private fun Instance(instance: InstanceRow, enabled: Boolean, onOpen: () -> Unit) = Column(
    Modifier.fillMaxWidth().heightIn(min = Sizes.settingsRowTwoLines).clickable(null, Touch.raised(Sizes.radiusRow), enabled = enabled, role = Role.Button, onClick = onOpen).padding(vertical = Sizes.settingsRowPadding),
    Arrangement.Center,
) {
    DillaText(instance.host, Type.row, color = Colors.text)
    if (instance.handle != null) Hint("@${instance.handle}")
}

// A2

/** One screen for the whole of step 1, and for the two ends it can come to: which of them, the problem and the passkey say. */
@Composable
fun SignInScreen(state: SignInState, send: (SignInAction) -> Unit) = when (state.problem) {
    is SignInProblem.NoRecoveryData -> NoRecoveryData(state, state.problem.handle, send)
    is SignInProblem.NoSecondFactor -> AddSecondFactor(state, state.problem.handle, send)
    else -> OnboardingPage(Words.a2Step1Instances(), { send(SignInAction.Back) }, Words.signinLoginTitle(state.instance)) {
        Step(1)
        val passkeyFailed = when (state.problem) {
            SignInProblem.PasskeyClosed -> Words.a2YouClosedTheSignIn()
            SignInProblem.PasskeyUnknown -> Words.factorSigninPasskeyUnknown(state.instance)
            SignInProblem.PasskeyOfAnotherAccount -> Words.factorSigninPasskeyOtherAccount()
            else -> null
        }
        val byPasskey = state.passkey == PasskeyWay.Waiting || passkeyFailed != null
        StepTitle(Words.signinLoginTitle(state.instance), if (state.atProvider) Words.a2WithYourIdentityProvider() else if (byPasskey) Words.a2WithAPasskey() else Words.signinLoginBody())
        when {
            state.atProvider -> PageIsOpen(state.instance, Words.factorSigninOidcWorking(), { send(SignInAction.OpenPageAgain) }, { send(SignInAction.CancelProvider) })
            state.passkey == PasskeyWay.Waiting -> PageIsOpen(state.instance, Words.factorPasskeyWorking(), { send(SignInAction.OpenPageAgain) }, { send(SignInAction.CancelPasskey) })
            passkeyFailed != null -> PasskeyFailed(if (state.problem == SignInProblem.PasskeyClosed) BannerKind.News else BannerKind.Error, passkeyFailed, send)
            else -> NameAndPassword(state, send)
        }
    }
}

@Composable
private fun ColumnScope.NameAndPassword(state: SignInState, send: (SignInAction) -> Unit) {
    val wait = (state.problem as? SignInProblem.TooManyTries)?.seconds
    val wrong = Words.signinErrorLoginFailed().takeIf { state.problem == SignInProblem.WrongPassword }
    val signIn = { send(SignInAction.SignIn) }
    Gap(Sizes.formFieldTop)
    LabelledField(Words.onboardingIdentityUsername(), state.name, { send(SignInAction.EditName(it)) }, FieldKind.Username, busy = state.busy)
    Gap(Sizes.fieldBelow)
    LabelledField(Words.onboardingIdentityPassword(), state.password.text, { send(SignInAction.EditPassword(Secret(it))) }, FieldKind.Password, busy = state.busy, error = wrong, onDone = { if (wait == null) signIn() })
    if (wrong != null) FieldError(wrong)
    if (wait != null) TooMany(wait)
    if (state.problem == SignInProblem.ConnectionDropped) Dropped(signIn)
    if (state.problem == SignInProblem.AccountMayExist) AccountUnknown(state.instance, Modifier.padding(top = Sizes.formTitleTop), onAskAgain = null, state.accountIsMade)
    Gap(Sizes.formButtonTop)
    DillaButton(if (wait == null) Words.a5Continue() else Words.a2ContinueInSecondsS(wait), signIn, enabled = wait == null, busy = state.busy, arrow = wait == null)
    // While something is wrong with this way, the page is about that alone. An account that may exist is nothing wrong with it: every way goes on.
    if (state.problem == null || state.problem == SignInProblem.AccountMayExist) {
        Gap(Sizes.formFieldTop)
        SectionLine(Words.a2Step1OtherWays())
        Gap(Sizes.fieldBelow)
        if (state.passkey != PasskeyWay.NotPossibleHere) {
            DillaButton(Words.factorSigninUsePasskey(), { send(SignInAction.UsePasskey) }, kind = ButtonKind.Secondary, enabled = !state.busy, light = true)
            Gap(Sizes.buttonBelow)
        }
        DillaButton(Words.factorSigninOidcSubmit(), { send(SignInAction.UseIdentityProvider) }, kind = ButtonKind.Secondary, enabled = !state.busy, light = true)
        Hint(Words.a2Step1BothOpenInstanceInA(state.instance), Modifier.padding(top = Sizes.rowGap))
    }
    Push()
    if (state.problem == null && !state.accountMayExist) TextButton(Words.a2Step1HaveAnInviteCreateAn(), { send(SignInAction.CreateAccount) }, Modifier.fillMaxWidth(), enabled = !state.busy)
}

@Composable
private fun TooMany(seconds: Int?) = BannerBlock(BannerKind.Warning, if (seconds == null) Words.onboardingErrorRateLimitedNoWait() else Words.signinErrorTooMany(seconds), Modifier.padding(top = Sizes.formTitleTop), counts = true)

@Composable
private fun ColumnScope.PageIsOpen(instance: String, waiting: String, onOpenAgain: () -> Unit, onCancel: () -> Unit) {
    Gap(Sizes.formButtonTop)
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.rowGap), verticalAlignment = Alignment.CenterVertically) {
            Spinner()
            DillaText(waiting, Type.body.copy(weight = Type.micro.weight), Modifier.weight(1f), Colors.text)
        }
        Hint(Words.a2TheSignInPageOf(instance), Modifier.padding(top = Sizes.rowGap))
    }
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.a2OpenTheSignInPage(), onOpenAgain, kind = ButtonKind.Secondary)
    TextButton(Words.adminCancel(), onCancel, Modifier.fillMaxWidth().padding(top = Sizes.rowPreviewGap), quiet = true)
}

@Composable
private fun ColumnScope.PasskeyFailed(kind: BannerKind, why: String, send: (SignInAction) -> Unit) {
    BannerBlock(kind, why, Modifier.padding(top = Sizes.formButtonTop))
    Gap(Sizes.fieldBelow)
    DillaButton(Words.factorSigninUsePasskey(), { send(SignInAction.UsePasskey) })
    Gap(Sizes.buttonBelow)
    DillaButton(Words.a2UseUsernameAndPassword(), { send(SignInAction.UsePassword) }, kind = ButtonKind.Secondary)
}

/** An account from before a second factor was asked for. The password was right, so there is no way back from here but to add one. */
@Composable
private fun AddSecondFactor(state: SignInState, handle: String, send: (SignInAction) -> Unit) = OnboardingPage(placeOf(state.instance, handle), onBack = null, Words.factorChooseTitle()) {
    var chosen by rememberSaveable { mutableStateOf(SecondFactor.AuthenticatorApp) }
    Step(2)
    StepTitle(Words.factorChooseTitle(), Words.factorChooseRequired(state.instance))
    Gap(Sizes.pickRowGap)
    FactorChoice(Words.a2YourFingerprintYourFaceOr(), chosen, { chosen = it })
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.a5Continue(), { send(SignInAction.AddSecondFactor(chosen)) }, busy = state.busy, arrow = true)
}

/** The end of the way on this phone: only the device where the account was made can help. */
@Composable
private fun NoRecoveryData(state: SignInState, handle: String, send: (SignInAction) -> Unit) {
    OnboardingPage(placeOf(state.instance, handle), { send(SignInAction.Back) }, Words.a2ThisAccountCantBeAdded()) {
        Step(3)
        StepTitle(Words.a2ThisAccountCantBeAdded(), Words.a2HandleOnInstance("@$handle", state.instance))
        BannerBlock(BannerKind.Warning, Words.signinErrorNoBackup(state.instance), Modifier.padding(top = Sizes.formButtonTop))
        Hint(Words.a2NothingOnThisPhoneCan(), Modifier.padding(top = Sizes.fieldBelow))
        Push()
        Gap(Sizes.formButtonTop)
        DillaButton(Words.a2SignInWithAnotherAccount(), { send(SignInAction.UseAnotherAccount) }, kind = ButtonKind.Secondary)
        TextButton(Words.a2BackToInstances(), { send(SignInAction.BackToInstances) }, Modifier.fillMaxWidth().padding(top = Sizes.rowPreviewGap), quiet = true)
    }
}

@Composable
fun CodeScreen(state: CodeState, send: (CodeAction) -> Unit) = OnboardingPage(
    placeOf(state.instance, state.handle), { send(CodeAction.Back) }, if (state.kind == CodeKind.Backup) Words.factorSigninUseBackup() else Words.signinTotpTitle(),
) {
    SecretPage()
    Step(2)
    when (state.kind) {
        CodeKind.Authenticator -> SixDigits(state, send)
        CodeKind.Backup -> BackupCode(state, send)
    }
}

@Composable
private fun ColumnScope.SixDigits(state: CodeState, send: (CodeAction) -> Unit) {
    StepTitle(Words.signinTotpTitle(), Words.signinTotpBody())
    Gap(Sizes.formFieldTop)
    val canSend = state.code.text.length == DIGITS && state.problem !is CodeProblem.TooManyTries
    val wrong = Words.a2CodeStepThatCodeDidNotWork().takeIf { state.problem == CodeProblem.Wrong }
    CodeField(state.code.text, { send(CodeAction.Edit(Secret(it))) }, { if (canSend) send(CodeAction.Verify) }, busy = state.busy, error = wrong)
    when (state.problem) {
        null -> Hint(Words.a2Step2YourPhoneCanFillThe(), Modifier.padding(top = Sizes.pickRowGap))
        CodeProblem.Wrong -> FieldError(Words.a2CodeStepThatCodeDidNotWork())
        CodeProblem.ConnectionDropped -> {
            Dropped { send(CodeAction.Verify) }
            Hint(Words.a2CodeStepYourDigitsAreStillHere(), Modifier.padding(top = Sizes.pickRowGap))
        }
        is CodeProblem.TooManyTries -> TooMany(state.problem.seconds)
    }
    TextButton(Words.factorSigninUseBackup(), { send(CodeAction.UseBackupCode) }, enabled = !state.busy, align = TextAlign.Start)
    Verify(state, canSend, send)
}

private const val BACKUP_CODE_LENGTH = 26

@Composable
private fun ColumnScope.BackupCode(state: CodeState, send: (CodeAction) -> Unit) {
    StepTitle(Words.factorSigninUseBackup(), Words.a2BackupCodeTypeOneOfTheBackup())
    Gap(Sizes.formFieldTop)
    // With or without the dashes between its groups, it is the same code.
    val canSend = state.code.text.count { it.isLetterOrDigit() } == BACKUP_CODE_LENGTH && state.problem !is CodeProblem.TooManyTries
    val wrong = Words.a2BackupCodeThatBackupCodeDidNot().takeIf { state.problem == CodeProblem.Wrong }
    LabelledField(
        Words.a2BackupCodeBackupCode(), state.code.text, { send(CodeAction.Edit(Secret(it))) }, FieldKind.BackupCode, busy = state.busy, error = wrong, onDone = { if (canSend) send(CodeAction.Verify) },
    )
    // An earlier try of the person's own may have used it. That comes before another one is asked for.
    if (wrong != null) FieldError(wrong, first = Words.a2CodeMayBeUsed().takeIf { state.mayHaveArrived })
    if (state.problem == CodeProblem.ConnectionDropped) Dropped { send(CodeAction.Verify) } else if (state.problem is CodeProblem.TooManyTries) TooMany(state.problem.seconds)
    Hint(Words.a2BackupCodeABackupCodeHas26(), Modifier.padding(top = Sizes.fieldErrorGap))
    TextButton(Words.a2BackupCodeUseYourAuthenticatorAppInstead(), { send(CodeAction.UseAuthenticatorApp) }, enabled = !state.busy, align = TextAlign.Start)
    Verify(state, canSend, send)
}

/** While "Try again" stands in the banner, that is the way on. */
@Composable
private fun ColumnScope.Verify(state: CodeState, canSend: Boolean, send: (CodeAction) -> Unit) {
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.signinTotpSubmit(), { send(CodeAction.Verify) }, enabled = canSend && state.problem != CodeProblem.ConnectionDropped, busy = state.busy, arrow = true)
}

// B1

private const val KEY_LENGTH = 52
private const val GROUP = 4
private const val GROUPS_IN_A_ROW = 4

@Composable
fun AddDeviceScreen(state: AddDeviceState, send: (AddDeviceAction) -> Unit) = when (state) {
    is AddDeviceState.EnterKey -> OnboardingPage(placeOf(state.instance, state.handle), { send(AddDeviceAction.Back) }, Words.signinKeyTitle()) {
        SecretPage()
        Step(3)
        StepTitle(Words.signinKeyTitle(), Words.b1ThisPhoneIsNewEnter())
        KeyForm(state, send)
    }
    // The sign-in is over, so nothing leads back into it.
    is AddDeviceState.SignInRanOut -> OnboardingPage(placeOf(state.instance, state.handle), onBack = null, Words.signinKeyTitle()) {
        Step(3)
        StepTitle(Words.signinKeyTitle(), Words.a2HandleOnInstance("@${state.handle}", state.instance))
        BannerBlock(BannerKind.Warning, Words.enrolExpired(), Modifier.padding(top = Sizes.formButtonTop))
        Hint(Words.b1TheKeyYouTypedWas(), Modifier.padding(top = Sizes.pickRowGap))
        Push()
        Gap(Sizes.formButtonTop)
        DillaButton(Words.bSignInAgain(), { send(AddDeviceAction.SignInAgain) })
    }
}

@Composable
private fun ColumnScope.KeyForm(state: AddDeviceState.EnterKey, send: (AddDeviceAction) -> Unit) {
    // Typed or pasted with spaces, dashes or small letters, it is the same key.
    val key = state.key.text.filter { it in '0'..'9' || it in 'A'..'Z' || it in 'a'..'z' }.uppercase()
    val isWhole = key.length == KEY_LENGTH
    val tooMany = state.problem == KeyProblem.TooManyDevices
    val canAdd = isWhole && when (state.problem) {
        null, KeyProblem.DamagedData -> true
        // The same key would only be wrong again.
        is KeyProblem.WrongKey, KeyProblem.TooShort, KeyProblem.BackupCodeTyped -> false
        // "Try again" stands in the banner.
        KeyProblem.TooManyDevices, KeyProblem.ConnectionDropped -> false
        is KeyProblem.TooManyTries -> state.problem.seconds == null
    }
    Gap(Sizes.formButtonTop)
    KeyEntry(
        state.key.text, state.problem, state.adding, state.helpers.takeIf { !tooMany }, { send(AddDeviceAction.Edit(it)) }, { send(AddDeviceAction.KeyLeft) },
        { send(AddDeviceAction.Use(it)) }, { if (canAdd) send(AddDeviceAction.Add) },
    )
    if (state.problem == KeyProblem.ConnectionDropped) Dropped { send(AddDeviceAction.Add) }
    if (state.problem is KeyProblem.TooManyTries) TooMany(state.problem.seconds)
    if (tooMany) {
        // This phone may itself be the last one that fits. That comes before anything about removing one.
        val full = Words.signinErrorDeviceCap(state.instance)
        val maybe = Words.b1PhoneMayBeAdded().takeIf { state.mayHaveArrived }
        BannerBlock(BannerKind.Warning, maybe ?: full, Modifier.padding(top = Sizes.formTitleTop), second = full.takeIf { maybe != null }, button = Words.j1TryAgain(), onButton = { send(AddDeviceAction.Add) })
    }
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(if (state.adding) Words.signinKeyWorking() else Words.signinKeySubmit(), { send(AddDeviceAction.Add) }, enabled = canAdd, busy = state.adding, saysBusy = true, arrow = !state.adding)
    if (tooMany) TextButton(Words.a2BackToInstances(), { send(AddDeviceAction.BackToInstances) }, Modifier.fillMaxWidth().padding(top = Sizes.rowPreviewGap), quiet = true)
}

/**
 * The recovery key as it is typed or filled by a helper: the field with its count, the [helpers] (none where there is nothing to fill in), the 13 groups to
 * compare with the paper, and what is wrong or a quiet hint. Adding this phone, signing out and removing a device ask for it alike.
 */
@Composable
internal fun ColumnScope.KeyEntry(
    text: String, problem: KeyProblem?, busy: Boolean, helpers: Set<KeyHelper>?, onEdit: (Secret) -> Unit, onLeft: () -> Unit, onHelper: (KeyHelper) -> Unit, onDone: () -> Unit,
) {
    // Typed or pasted with spaces, dashes or small letters, it is the same key.
    val key = text.filter { it in '0'..'9' || it in 'A'..'Z' || it in 'a'..'z' }.uppercase()
    val isWhole = key.length == KEY_LENGTH
    val wrongGroups = (problem as? KeyProblem.WrongKey)?.wrongGroups.orEmpty()
    val look = when (wrongGroups.size) { 0 -> null; 1 -> Words.b1LookAtGroup("${wrongGroups.single()}"); else -> Words.b1LookAtGroups(wrongGroups.joinToString()) }
    val wrong = when (problem) {
        is KeyProblem.WrongKey -> Words.signinErrorWrongKey()
        KeyProblem.DamagedData -> Words.s46B1TheRecoveryDataStoredFor()
        KeyProblem.TooShort -> Words.signinErrorKeyLength()
        KeyProblem.BackupCodeTyped -> Words.signInKeyIsBackupCode()
        KeyProblem.TooManyDevices, KeyProblem.ConnectionDropped, is KeyProblem.TooManyTries -> null
        null -> Words.signinErrorKeyLength().takeIf { key.length > KEY_LENGTH }
    }
    val count = Words.signinKeyHint(key.length)
    LabelledField(
        Words.onboardingKeysLabel(), text, { onEdit(Secret(it)) }, FieldKind.Key, busy = busy,
        // Red says that the field is wrong, and for damaged data the words say that the key is right.
        error = wrong.takeIf { problem != KeyProblem.DamagedData },
        spoken = "${Words.onboardingKeysLabel()} · $count", onDone = onDone, onLeft = onLeft,
        count = FieldCount(count, done = isWhole),
    )
    if (helpers != null) Helpers(helpers, busy, onHelper)
    Gap(Sizes.pickRowGap)
    KeyGroups(key, wrongGroups, isTyping = !isWhole && !busy && problem == null)
    if (wrong != null) FieldError(wrong, Modifier.padding(top = Sizes.fieldErrorGap), look) else if (problem == null && !busy) Hint(Words.b1ItIsThe52Characters(), Modifier.padding(top = Sizes.pickRowGap))
}

/** Whether [text] holds a whole key. */
internal fun isWholeKey(text: String) = text.count { it in '0'..'9' || it in 'A'..'Z' || it in 'a'..'z' } == KEY_LENGTH

/** Each fills the field in its own way. With large text they stand under each other. */
@Composable
private fun Helpers(helpers: Set<KeyHelper>, busy: Boolean, onHelper: (KeyHelper) -> Unit) {
    val shown = KeyHelper.entries.filter { it in helpers }
    val button: @Composable (KeyHelper, Modifier) -> Unit = { helper, modifier ->
        val name = when (helper) { KeyHelper.Paste -> Words.a1StartPaste(); KeyHelper.ScanText -> Words.b1ScanText(); KeyHelper.Passwords -> Words.b1Passwords() }
        SmallButton(name, { onHelper(helper) }, modifier, enabled = !busy)
    }
    val space = Arrangement.spacedBy(Sizes.buttonGap)
    if (Dilla.look.stacks) Column(Modifier.padding(top = Sizes.buttonBelow), space) { for (helper in shown) button(helper, Modifier.fillMaxWidth()) }
    else Row(Modifier.padding(top = Sizes.buttonBelow), space) { for (helper in shown) button(helper, Modifier.weight(1f)) }
}

/** The key in 13 groups of four, to compare with the paper. What is missing shows as dots. */
@Composable
private fun KeyGroups(key: String, wrong: List<Int>, isTyping: Boolean) = Column(verticalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
    for (row in (0 until KEY_LENGTH / GROUP).chunked(GROUPS_IN_A_ROW)) Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
        for (at in row) KeyGroup(key.drop(at * GROUP).take(GROUP), isWrong = at + 1 in wrong, isNext = isTyping && at == key.length / GROUP, Modifier.weight(1f))
        repeat(GROUPS_IN_A_ROW - row.size) { Spacer(Modifier.weight(1f)) }
    }
}
@Composable
private fun KeyGroup(letters: String, isWrong: Boolean, isNext: Boolean, modifier: Modifier) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    val (edge, tint) = when {
        isWrong -> Colors.danger to Colors.tintDanger
        isNext -> Colors.accent to Colors.tintAccent
        letters.isEmpty() -> Dilla.colors.cardEdge to Colors.surface
        else -> Dilla.colors.controlEdge to Colors.surface
    }
    val said = letterByLetter(letters)
    Box(modifier.heightIn(min = Sizes.keyGroupCell).background(Colors.surface, shape).background(tint, shape).border(1.dp, edge, shape), Alignment.Center) {
        val spoken = if (letters.isEmpty()) Modifier.unspoken() else Modifier.semantics { text = said }
        DillaText(letters.padEnd(GROUP, '·'), Type.key, spoken, if (letters.isEmpty()) Dilla.colors.textQuiet else Colors.text, maxLines = 1)
    }
}

// B3

@Composable
fun AddedScreen(state: AddedState, send: (AddedAction) -> Unit) = OnboardingPage(placeOf(state.instance, state.handle), onBack = null, Words.onboardingDoneTitle()) {
    Step(4)
    StepTitle(Words.onboardingDoneTitle(), Words.signinDoneBody())
    Gap(Sizes.formFieldTop)
    if (state.hasGaps) {
        WarningCard(Words.restoreGaps(), Words.b3YouCanUseDillaAs(), { send(AddedAction.CloseHistory) })
        Gap(Sizes.pickRowGap)
    } else if (state.restored != null) {
        Restoring(state.restored)
        Gap(Sizes.pickRowGap)
    }
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.pickRowGap), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(Sizes.avatarMember).background(Colors.surfaceHigh, RoundedCornerShape(Sizes.radiusCard)), Alignment.Center) { Sign(Icons.devicePhone, Sizes.searchIcon, Colors.textStrong) }
            Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.tabIconGap)) {
                DillaText(state.deviceName, Type.body, color = Colors.text)
                Hint(Words.b3RenameItLaterInDevices())
            }
        }
    }
    Push()
    Gap(Sizes.formButtonTop)
    DillaButton(Words.onboardingDoneNext(), { send(AddedAction.OpenDilla) }, arrow = true)
}
