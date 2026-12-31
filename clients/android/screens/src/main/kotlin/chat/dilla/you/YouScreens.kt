package chat.dilla.you

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BottomSheet
import chat.dilla.components.ButtonKind
import chat.dilla.components.CheckRow
import chat.dilla.components.CodeField
import chat.dilla.components.DillaButton
import chat.dilla.components.FieldError
import chat.dilla.components.FieldKind
import chat.dilla.components.GroupLabel
import chat.dilla.components.Hint
import chat.dilla.components.LabelledField
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Question
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.Sign
import chat.dilla.components.StatusDot
import chat.dilla.components.SwitchRow
import chat.dilla.components.TabBar
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.WordButton
import chat.dilla.components.lineBelow
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.components.word
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.SecretPage
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.home.HomeTab
import chat.dilla.home.TabsState
import chat.dilla.signin.KeyEntry
import chat.dilla.signin.KeyProblem
import chat.dilla.signin.isWholeKey

/** A page of settings: its header, and what scrolls under it. [bottom] stays at the bottom. */
@Composable
private fun SettingsPage(title: String, onBack: () -> Unit, bottom: (@Composable ColumnScope.() -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        PhoneHeader(title, onBack)
        // With nothing under it, what scrolls ends above the line for gestures.
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).then(if (bottom == null) Modifier.navigationBarsPadding() else Modifier), content = content)
        if (bottom != null) Column(Modifier.navigationBarsPadding().padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap), content = bottom)
    }

/** A quiet line under a group, that says what follows. */
@Composable
private fun Note(text: String) = DillaText(text, Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap), Dilla.colors.textQuiet)

/**
 * A row that is read as one, with a button of its own at its end (under it with the largest letters): Remove, Rename, Unblock, Compare. [second]: a line
 * under the name, in [secondColor]. [lead]: a sign or a face before it.
 */
@Composable
internal fun ButtonRow(
    title: String, second: String?, button: String?, secondColor: androidx.compose.ui.graphics.Color? = null, lead: (@Composable () -> Unit)? = null, buttonDanger: Boolean = false,
    value: String? = null, onButton: () -> Unit,
) {
    val large = Dilla.look.stacks
    // What it is and its [value] are one stop; the button is the next.
    val texts: @Composable (Modifier) -> Unit = { modifier ->
        Row(modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
                DillaText(title, Type.row, color = Colors.text, shorten = Shortening.Name)
                if (second != null) DillaText(second, Type.`interface`, color = secondColor ?: Dilla.colors.textQuiet)
            }
            if (value != null) DillaText(value, Type.`interface`, color = Dilla.colors.textQuiet)
        }
    }
    // Named with its row ("Remove · Ada’s MacBook"), not a row of "Remove".
    val press: @Composable () -> Unit = { if (button != null) WordButton(button, onButton, color = if (buttonDanger) Colors.danger else Dilla.colors.accentSign, name = "$button · ${isolated(title)}") }
    if (large) Column(Modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.rowGap), verticalAlignment = Alignment.CenterVertically) { lead?.invoke(); texts(Modifier.weight(1f)) }
        press()
    } else Row(
        Modifier.fillMaxWidth().heightIn(min = if (second == null) Sizes.settingsRow else Sizes.settingsRowTwoLines).lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow),
        Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically,
    ) {
        lead?.invoke()
        texts(Modifier.weight(1f))
        press()
    }
}

@Composable
private fun DeviceSign() = Sign(Icons.devicePhone, Sizes.rowSign, Dilla.colors.decoration)

// You

@Composable
fun YouScreen(state: YouState, send: (YouAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
        Me(state, send)
        GroupLabel(Words.settingsRedesignNavGroupAccount())
        SettingsRow(Words.profileTitle(), { send(YouAction.Open(YouPage.Profile)) })
        SettingsRow(Words.factorSettingsTitle(), { send(YouAction.Open(YouPage.SignIn)) }, hint = state.codesLeft?.let { Words.mYouNOfTotalCodesLeft(it, state.codesOf) })
        SettingsRow(Words.settingsRedesignNavDevicesSync(), { send(YouAction.Open(YouPage.Devices)) }, hint = Words.devicesCapOther(state.devices))
        GroupLabel(Words.settingsRedesignNavGroupApp())
        SettingsRow(Words.notifyTitle(), { send(YouAction.Open(YouPage.Notifications)) }, hint = state.notify?.let { when (it) { NotifySummary.DirectAndCalls -> Words.mYouDirectMessagesCalls() } })
        SettingsRow(Words.settingsRedesignNavVoiceAudio(), { send(YouAction.Open(YouPage.Voice)) })
        SettingsRow(Words.settingsNavAppearance(), { send(YouAction.Open(YouPage.Appearance)) })
        SettingsRow(Words.mYouStorage(), { send(YouAction.Open(YouPage.Storage)) }, hint = state.storage)
        GroupLabel(Words.settingsRedesignNavGroupPrivacy())
        SettingsRow(Words.settingsNavPrivacy(), { send(YouAction.Open(YouPage.Privacy)) }, hint = Words.mYouNBlocked(state.blocked).takeIf { state.blocked > 0 })
        SettingsRow(Words.settingsRedesignNavSafetyNumbers(), { send(YouAction.Open(YouPage.SafetyNumbers)) })
        GroupLabel(Words.settingsRedesignNavGroupSupport())
        SettingsRow(Words.mYouAboutHostAndDiagnostics(), { send(YouAction.Open(YouPage.About)) })
        // Neither does anything by itself: each opens a page that asks first.
        val each = if (Dilla.look.stacks) Modifier.fillMaxWidth() else Modifier
        val buttons: @Composable (Modifier) -> Unit = { modifier ->
            DillaButton(Words.workspaceSignOut(), { send(YouAction.SignOut) }, modifier, kind = ButtonKind.Secondary)
            DillaButton(Words.mYouDeleteAccount(), { send(YouAction.DeleteAccount) }, modifier, kind = ButtonKind.Danger)
        }
        if (Dilla.look.stacks) Column(Modifier.padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap)) { buttons(each) }
        else Row(Modifier.padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap)) { buttons(Modifier.weight(1f)) }
    }
    TabBar(TabsState(HomeTab.You, state.tabs)) { send(YouAction.Tab(it)) }
}

/** Who one is, with the handle and the instance: one stop. The chip beside it opens the status. */
@Composable
private fun Me(state: YouState, send: (YouAction) -> Unit) = Row(Modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
    val me = state.me
    Avatar(me, Sizes.avatarProfile, Modifier.unspoken())
    Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
        DillaText(me.name, Type.large, color = Colors.text, shorten = Shortening.Name)
        DillaText("@${isolated(me.handle)}", Type.`interface`, color = Dilla.colors.textQuiet, shorten = Shortening.Handle)
        DillaText(state.instance, Type.`interface`, color = Dilla.colors.textQuiet)
    }
    val presence = me.presence.word()
    if (presence != null) {
        val said = Words.mYouStatusStatusChangeStatus(presence)
        val shape = RoundedCornerShape(Sizes.callPill)
        Row(
            Modifier.heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.callPill), role = Role.Button) { send(YouAction.Status) }.semantics { spokenName = said },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(Modifier.heightIn(min = Sizes.callPill).border(1.dp, Dilla.colors.controlEdge, shape).padding(horizontal = Sizes.callPillPadding), Arrangement.spacedBy(Sizes.callLineGap), Alignment.CenterVertically) {
                StatusDot(me.presence, Sizes.connectionDot)
                DillaText(presence, Type.`interface`, Modifier.unspoken(), Colors.text)
            }
        }
    }
}

// M-1.1

@Composable
fun ProfileScreen(state: ProfileState, send: (ProfileAction) -> Unit) = SettingsPage(Words.profileTitle(), { send(ProfileAction.Back) }, bottom = {
    when (state.saving) {
        Saving.Failed -> FieldError(Words.s47DillaCouldNotSaveThis())
        Saving.Saved -> Hint(Words.settingsRedesignRowSaved())
        else -> Unit
    }
    DillaButton(Words.settingsEditingSave(), { send(ProfileAction.Save) }, busy = state.saving == Saving.Busy, saysBusy = true)
}) {
    Row(Modifier.padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
        Avatar(state.me, Sizes.avatarProfile, Modifier.unspoken())
        WordButton(Words.mProfileChangePicture(), { send(ProfileAction.ChangePicture) })
    }
    Column(Modifier.padding(horizontal = Sizes.marginRow), Arrangement.spacedBy(Sizes.fieldBelow)) {
        val busy = state.saving == Saving.Busy
        LabelledField(Words.profileDisplayLabel(), state.displayName, { send(ProfileAction.Edit(ProfileField.DisplayName, it)) }, FieldKind.Text, busy = busy)
        LabelledField(Words.profileStatusLabel(), state.status, { send(ProfileAction.Edit(ProfileField.Status, it)) }, FieldKind.Text, busy = busy)
        LabelledField(Words.profileBioLabel(), state.bio, { send(ProfileAction.Edit(ProfileField.Bio, it)) }, FieldKind.LongText, busy = busy)
        Hint(Words.profileFootnote())
    }
}

// M-1.2 and M-4.3

@Composable
fun SignInSettingsScreen(state: SignInSettingsState, send: (SignInAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { SignInSheetView(sheet, send) } }) {
    SettingsPage(Words.factorSettingsTitle(), { send(SignInAction.Back) }) {
        GroupLabel(Words.onboardingIdentityPassword())
        SettingsRow(Words.onboardingIdentityPassword(), { send(SignInAction.ChangePassword) }, hint = Words.mSignInChange())
        GroupLabel(Words.settingsRedesignSigninGroupFactors())
        // Each reads as a row, and Remove is a button of its own: it asks first.
        for (factor in state.factors) ButtonRow(
            if (factor.isPasskey) factor.name ?: Words.factorChoosePasskey() else Words.factorChooseApp(), Words.factorChoosePasskey().takeIf { factor.isPasskey }, Words.c3Remove(),
        ) { send(SignInAction.Remove(factor.id)) }
        AddRow(Words.factorSettingsTotpAdd()) { send(SignInAction.AddApp) }
        AddRow(Words.factorSettingsPasskeysAdd()) { send(SignInAction.AddPasskey) }
        GroupLabel(Words.factorSettingsCodes())
        SettingsRow(Words.factorSettingsCodes(), { send(SignInAction.BackupCodes) }, hint = state.codesLeft?.let { Words.mSettingsNOfTotalLeft(it, state.codesOf) })
        Note(Words.mSignInAnyChangeHereFirstAsks())
    }
}

/** What adds something: in the colour of a link, with a plus. */
@Composable
private fun AddRow(text: String, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().heightIn(min = Sizes.settingsRow).lineBelow(Dilla.colors.hairline).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onClick)
        .semantics { spokenName = text }.padding(horizontal = Sizes.marginRow),
    Arrangement.spacedBy(Sizes.settingsRowGap), Alignment.CenterVertically,
) {
    DillaText(text, Type.row, Modifier.weight(1f).unspoken(), Dilla.colors.accentSign)
    Sign(Icons.plus, Sizes.serverSwitchIcon, Dilla.colors.decoration)
}

@Composable
private fun SignInSheetView(sheet: SignInSheet, send: (SignInAction) -> Unit) {
    val close = { send(SignInAction.CloseSheet) }
    when (sheet) {
        is SignInSheet.RemoveFactor -> {
            val factor = sheet.factor
            val title = if (factor.isPasskey) Words.soundboardRemoveTitle(isolated(factor.name ?: Words.factorChoosePasskey())) else Words.factorSettingsRemoveTitleTotp()
            // The last one stays: there is nothing to remove, only the way back.
            if (sheet.isLast) BottomSheet(SheetSize.Small, title, close) {
                Column(Modifier.padding(horizontal = Sizes.sheetRowPadding)) {
                    DillaText(Words.factorSettingsOnly(), Type.interfaceLarge, Modifier.padding(bottom = Sizes.sheetPaddingHorizontal), Dilla.colors.textQuiet)
                    DillaButton(Words.adminCancel(), close, kind = ButtonKind.Secondary)
                }
            } else Question(title, Words.factorSettingsRemoveBody(), SheetAction(Words.c3Remove(), danger = true) { send(SignInAction.RemoveForGood(factor.id)) }, close)
        }
        is SignInSheet.Confirm -> ConfirmSheet(sheet.state, send, close)
    }
}

/** Before a change to sign-in. The password is a secret: the page is kept from captures while it is open. */
@Composable
private fun ConfirmSheet(state: ConfirmState, send: (SignInAction) -> Unit, close: () -> Unit) = BottomSheet(SheetSize.Small, Words.factorSettingsStepUpTitle(), close) {
    SecretPage()
    Column(Modifier.padding(horizontal = Sizes.sheetRowPadding), Arrangement.spacedBy(Sizes.chipGap)) {
        DillaText(Words.factorSettingsStepUpBody(), Type.interfaceLarge, color = Dilla.colors.textQuiet)
        val wrong = when {
            state.tookTooLong -> Words.factorSettingsStepUpExpired()
            state.wrong -> Words.settingsPasswordErrorWrong()
            else -> null
        }
        val canGo = state.password.text.isNotEmpty() && !state.busy && !state.tookTooLong
        LabelledField(Words.onboardingIdentityPassword(), state.password.text, { send(SignInAction.TypePassword(chat.dilla.model.Secret(it))) }, FieldKind.Password, busy = state.busy, error = wrong, onDone = { if (canGo) send(SignInAction.Confirm) })
        if (wrong != null) FieldError(wrong)
        DillaButton(Words.a5Continue(), { send(SignInAction.Confirm) }, enabled = canGo, busy = state.busy, saysBusy = true)
        TextButton(Words.mConfirmUseACodeOrA(), { send(SignInAction.OtherWay) }, Modifier.fillMaxWidth(), quiet = true, enabled = !state.busy)
    }
}

// M-1.3

@Composable
fun DevicesScreen(state: DevicesState, send: (DevicesAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { DevicesSheetView(sheet, send) } }) {
    SettingsPage(Words.settingsRedesignNavDevicesSync(), { send(DevicesAction.Back) }) {
        GroupLabel(Words.settingsRedesignDevicesGroupThis())
        ButtonRow(state.own.name, state.own.seen.word(), Words.devicesRename(), lead = { DeviceSign() }) { send(DevicesAction.RenameOwn) }
        GroupLabel(Words.settingsRedesignDevicesGroupOther())
        // Each reads as a row; its Remove only opens the page that asks for the recovery key: nothing is removed by a tap.
        for (device in state.others) ButtonRow(device.name, device.seen.word(), Words.c3Remove(), lead = { DeviceSign() }) { send(DevicesAction.Remove(device.id)) }
        Note(Words.settingsRedesignDevicesOtherNote())
        GroupLabel(Words.settingsRedesignSyncLabel())
        SwitchRow(Words.settingsRedesignSyncLabel(), state.sync, { send(DevicesAction.Sync(it)) }, second = Words.mDevicesReadMarksBlocksAndSettings())
        // How much of it is used is said once the instance has told how much there is.
        val backup = state.backup
        GroupLabel(Words.syncArchive())
        SettingsRow(Words.syncArchive(), { send(DevicesAction.Backup) }, hint = backup?.let { Words.syncArchiveUsage(it.used, it.of) })
    }
}

@Composable
private fun DeviceSeen.word(): String = when (this) {
    DeviceSeen.AddedToday -> Words.mDevicesAddedToday()
    DeviceSeen.Now -> Words.mDevicesActiveNow()
    DeviceSeen.LongAgo -> Words.mDevicesNotUsedFor90Days()
}

@Composable
private fun DevicesSheetView(sheet: DevicesSheet, send: (DevicesAction) -> Unit) = when (sheet) {
    is DevicesSheet.Rename -> BottomSheet(SheetSize.Small, Words.devicesRename(), { send(DevicesAction.CloseSheet) }) {
        Column(Modifier.padding(horizontal = Sizes.sheetRowPadding), Arrangement.spacedBy(Sizes.chipGap)) {
            LabelledField(Words.devicesRenameLabel(), sheet.name, { send(DevicesAction.Rename(it)) }, FieldKind.Text, onDone = { send(DevicesAction.SaveName) })
            Hint(Words.devicesRenameServerReads())
            DillaButton(Words.settingsEditingSave(), { send(DevicesAction.SaveName) }, enabled = sheet.name.isNotBlank())
        }
    }
}

// M-2.1, and removing another device

/**
 * Signing this phone out, or removing another device: what is lost, and the recovery key. The key is a secret, so the page is kept from captures; nothing
 * is done until all 52 are there.
 */
@Composable
fun KeyAskScreen(state: KeyAskState, send: (KeyAskAction) -> Unit) {
    val device = state.device
    val canGo = isWholeKey(state.key.text) && !state.busy && when (state.problem) {
        null, KeyProblem.DamagedData, KeyProblem.ConnectionDropped -> true
        is KeyProblem.TooManyTries -> state.problem.seconds == null
        else -> false
    }
    val go = if (device == null) Words.workspaceSignOut() else Words.c3Remove()
    SettingsPage(if (device == null) Words.workspaceSignOut() else Words.soundboardRemoveTitle(isolated(device.name)), { send(KeyAskAction.Back) }, bottom = {
        DillaButton(go, { send(KeyAskAction.Go) }, enabled = canGo, busy = state.busy, saysBusy = true, kind = if (device == null) ButtonKind.Main else ButtonKind.Danger)
    }) {
        SecretPage()
        Column(Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap)) {
            DillaText(if (device == null) Words.devicesSignOutBody() else Words.settingsRedesignDevicesOtherNote(), Type.interfaceLarge, color = Colors.text)
            KeyEntry(
                state.key.text, state.problem, state.busy, state.helpers, { send(KeyAskAction.Edit(it)) }, { send(KeyAskAction.KeyLeft) }, { send(KeyAskAction.Use(it)) },
                { if (canGo) send(KeyAskAction.Go) },
            )
        }
    }
}

// Delete, DeleteApp, DeleteOwner, Deleted

/**
 * Deleting the account. Every way says first what goes and what stays, and nothing here deletes by a tap: the first version leads to the instance's own page;
 * the store version needs the tick that it cannot be undone, then the password with the code (or a passkey), on a page kept from captures, and takes
 * "Delete account for good" once; an owner hands the server over first, in the desktop app.
 */
@Composable
fun DeleteScreen(state: DeleteState, send: (DeleteAction) -> Unit) {
    val handle = "@${isolated(state.handle)}"
    val cancel = { send(DeleteAction.Cancel) }
    when (val way = state.way) {
        DeleteWay.InstancePage -> SettingsPage(Words.mYouDeleteAccount(), cancel, bottom = {
            DillaButton(Words.mDeleteContinueOnInstance(state.instance), { send(DeleteAction.ContinueOnInstance) }, kind = ButtonKind.Danger)
            TextButton(Words.adminCancel(), cancel, Modifier.fillMaxWidth(), quiet = true)
        }) {
            DeleteTitle(Words.mDeleteDeleteHandle(handle), Words.mDeleteOnInstance(state.instance))
            Lines(state, handle)
            Note(Words.mDeleteItIsDoneOnThe())
        }
        is DeleteWay.InApp -> SettingsPage(Words.mYouDeleteAccount(), cancel, bottom = {
            CheckRow(Words.mDeleteIUnderstandThatThisCannot(), way.understood, { send(DeleteAction.Understood(it)) }, inForm = true)
            DillaButton(Words.a5Continue(), { send(DeleteAction.Next) }, enabled = way.understood, arrow = true)
            TextButton(Words.adminCancel(), cancel, Modifier.fillMaxWidth(), quiet = true)
        }) {
            StepLine(1)
            DeleteTitle(Words.mDeleteDeleteHandle(handle), Words.mDeleteOnInstance(state.instance))
            Lines(state, handle)
        }
        is DeleteWay.Confirm -> {
            // Taken at once, not at the next drawing: a second tap does nothing, and while it goes nothing is taken back. Each try has its own: after a
            // refusal, or once something is typed again, the button works again, once.
            val once = remember(way.busy, way.wrong, way.password.text, way.code.text, way.passkeyDone) { booleanArrayOf(false) }
            // A passkey stands in for both; without an authenticator app there is no code, and the passkey is the way.
            val canGo = !way.busy && (way.passkeyDone || way.hasApp && way.password.text.isNotEmpty() && way.code.text.length == CODE)
            SettingsPage(Words.mYouDeleteAccount(), { if (!way.busy) cancel() }, bottom = {
                DillaButton(Words.mDeleteDeleteAccountForGood(), { if (canGo && !once[0]) { once[0] = true; send(DeleteAction.DeleteForGood) } }, kind = ButtonKind.Danger, enabled = canGo, busy = way.busy, saysBusy = true)
                TextButton(Words.adminCancel(), cancel, Modifier.fillMaxWidth(), quiet = true, enabled = !way.busy)
            }) {
                SecretPage()
                StepLine(2)
                DeleteTitle(Words.factorSettingsStepUpTitle(), Words.mDeleteTypeYourPasswordToDelete())
                Column(Modifier.padding(horizontal = Sizes.marginRow), Arrangement.spacedBy(Sizes.fieldBelow)) {
                    if (way.hasApp && !way.passkeyDone) {
                        LabelledField(Words.onboardingIdentityPassword(), way.password.text, { send(DeleteAction.TypePassword(chat.dilla.model.Secret(it))) }, FieldKind.Password, busy = way.busy)
                        Hint(Words.signinTotpBody())
                        CodeField(way.code.text, { send(DeleteAction.TypeCode(chat.dilla.model.Secret(it))) }, {}, busy = way.busy)
                    }
                    if (way.wrong) FieldError(Words.settingsPasswordErrorWrong())
                    if (!way.passkeyDone) WordButton(Words.mDeleteUseAPasskeyInstead(), { send(DeleteAction.UsePasskey) })
                }
            }
        }
        is DeleteWay.OwnsServer -> SettingsPage(Words.mYouDeleteAccount(), cancel, bottom = {
            DillaButton(Words.mDeleteCheckAgain(), { send(DeleteAction.CheckAgain) }, kind = ButtonKind.Secondary, busy = way.checking, saysBusy = true)
            TextButton(Words.adminCancel(), cancel, Modifier.fillMaxWidth(), quiet = true)
        }) {
            DeleteTitle(Words.mDeleteHandOverServerFirst(isolated(way.server)), Words.mDeleteYouOwnThisServerAn())
            Column(Modifier.padding(horizontal = Sizes.marginRow).fillMaxWidth().border(1.dp, Dilla.colors.cardEdge, RoundedCornerShape(Sizes.radiusCard)).semantics(mergeDescendants = true) {}.padding(Sizes.rowGap)) {
                DillaText(way.server, Type.row, color = Colors.text, shorten = Shortening.Name)
                DillaText(Words.mDeleteNMembersYouAreThe(way.members), Type.`interface`, color = Dilla.colors.textQuiet)
            }
            Note(Words.mDeleteOwnershipIsHandedOverIn())
        }
    }
}

@Composable
private fun StepLine(n: Int) = DillaText(Words.mDeleteDeleteAccountStepNOf(n, STEPS), Type.micro.copy(weight = Type.body.weight), Modifier.padding(start = Sizes.marginRow, top = Sizes.rowGap, end = Sizes.marginRow), Dilla.colors.textQuiet)

@Composable
private fun DeleteTitle(title: String, text: String) = Column(Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap), Arrangement.spacedBy(Sizes.chipGap)) {
    DillaText(title, Type.large, Modifier.semantics { heading() }, Colors.text)
    DillaText(text, Type.`interface`, color = Dilla.colors.textQuiet)
}

/** What goes and what stays, line by line, as the instance says them. */
@Composable
private fun Lines(state: DeleteState, handle: String) {
    val word: @Composable (DeleteLine) -> String = {
        when (it) {
            DeleteLine.AccountRemoved -> Words.mDeleteYourAccountHandleIsRemoved(handle)
            DeleteLine.DevicesRemoved -> Words.mDeleteItsDevicesAreRemovedThis()
            DeleteLine.NameStaysTaken -> Words.mDeleteTheNameHandleStaysTaken(handle)
        }
    }
    for ((label, lines) in listOf(Words.mDeleteWhatGoes() to state.goes, Words.mDeleteWhatStays() to state.stays)) if (lines.isNotEmpty()) {
        GroupLabel(label)
        for (line in lines) {
            val said = word(line)
            // The dash is drawn, not said.
            DillaText("– $said", Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.textGapSmall).semantics { text = androidx.compose.ui.text.AnnotatedString(plain(said)) }, Colors.text)
        }
    }
}

@Composable
fun DeletedScreen(state: DeletedState, send: (DeletedAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
        DeleteTitle(Words.mAfterDeletingThisAccountIsDeleted(), Words.mAfterDeletingHandleOnInstanceAndIts("@${isolated(state.handle)}", state.instance))
        if (state.others.isNotEmpty()) {
            GroupLabel(Words.mAfterDeletingStillOnThisPhone())
            for (other in state.others) ButtonRow(other.name, "${other.host} · @${isolated(other.handle)}", Words.hostReportsFileOpen()) { send(DeletedAction.Open(other.host)) }
        }
    }
    DillaButton(Words.mAfterDeletingConnectToAnotherInstance(), { send(DeletedAction.ConnectAnother) }, Modifier.navigationBarsPadding().padding(Sizes.marginRow), kind = ButtonKind.Secondary, arrow = true)
}

private const val STEPS = 2
private const val CODE = 6
