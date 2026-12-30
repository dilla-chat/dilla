package chat.dilla.gallery

import chat.dilla.home.TabMarks
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Secret
import chat.dilla.model.Trust
import chat.dilla.signin.KeyHelper
import chat.dilla.you.AboutAction
import chat.dilla.you.AboutScreen
import chat.dilla.you.AboutState
import chat.dilla.you.Animations
import chat.dilla.you.AppearanceAction
import chat.dilla.you.AppearanceScreen
import chat.dilla.you.AppearanceState
import chat.dilla.you.BackupUse
import chat.dilla.you.ConfirmState
import chat.dilla.you.Device
import chat.dilla.you.DeviceSeen
import chat.dilla.you.DevicesAction
import chat.dilla.you.DevicesScreen
import chat.dilla.you.DevicesSheet
import chat.dilla.you.DevicesState
import chat.dilla.you.DiagnosticsAction
import chat.dilla.you.DiagnosticsScreen
import chat.dilla.you.DiagnosticsState
import chat.dilla.you.Factor
import chat.dilla.you.KeyAskAction
import chat.dilla.you.KeyAskScreen
import chat.dilla.you.KeyAskState
import chat.dilla.you.LastError
import chat.dilla.you.NotificationSettingsAction
import chat.dilla.you.NotificationSettingsScreen
import chat.dilla.you.NotificationSettingsState
import chat.dilla.you.NotifyGroup
import chat.dilla.you.NotifySummary
import chat.dilla.you.PersonTrust
import chat.dilla.you.PrivacyAction
import chat.dilla.you.PrivacyScreen
import chat.dilla.you.PrivacyState
import chat.dilla.you.ProfileAction
import chat.dilla.you.ProfileField
import chat.dilla.you.ProfileScreen
import chat.dilla.you.ProfileState
import chat.dilla.you.SafetyNumbersAction
import chat.dilla.you.SafetyNumbersScreen
import chat.dilla.you.SafetyNumbersState
import chat.dilla.you.Saving
import chat.dilla.you.SignInAction
import chat.dilla.you.SignInSettingsScreen
import chat.dilla.you.SignInSettingsState
import chat.dilla.you.SignInSheet
import chat.dilla.you.StorageAction
import chat.dilla.you.StorageScreen
import chat.dilla.you.StorageState
import chat.dilla.you.Used
import chat.dilla.you.VoiceSetting
import chat.dilla.you.VoiceSettingsAction
import chat.dilla.you.VoiceSettingsScreen
import chat.dilla.you.VoiceSettingsState
import chat.dilla.you.YouScreen
import chat.dilla.you.YouState

private val ada = Cast.ada.person()
internal val youTab = YouState(
    ada, Cast.Hosts.midgard, codesLeft = 8, codesOf = 10, devices = 2, NotifySummary.DirectAndCalls, Cast.Sizes.used, blocked = 2,
    TabMarks(messages = Mark.New(2), activity = Mark.Mention(3)),
)

internal val profile = ProfileState(ada, Cast.ada.name, Cast.Profiles.adaStatus, Cast.Profiles.adaBio, Saving.Idle)
/** Saving fails here, so that what was typed is seen to stay. */
private fun afterOn(state: ProfileState, action: ProfileAction): ProfileState = when (action) {
    is ProfileAction.Edit -> when (action.field) {
        ProfileField.DisplayName -> state.copy(displayName = action.text, saving = Saving.Idle)
        ProfileField.Status -> state.copy(status = action.text, saving = Saving.Idle)
        ProfileField.Bio -> state.copy(bio = action.text, saving = Saving.Idle)
    }
    ProfileAction.Save -> state.copy(saving = Saving.Failed)
    else -> state
}

internal val app = Factor("app", isPasskey = false, name = null)
internal val phoneKey = Factor("passkey", isPasskey = true, name = Cast.Devices.phone)
internal val signInSettings = SignInSettingsState(password = true, listOf(app, phoneKey), codesLeft = 8, codesOf = 10)
private fun afterOn(state: SignInSettingsState, action: SignInAction): SignInSettingsState = when (action) {
    is SignInAction.Remove -> state.factors.firstOrNull { it.id == action.id }?.let { state.copy(sheet = SignInSheet.RemoveFactor(it, isLast = state.factors.size == 1)) } ?: state
    is SignInAction.RemoveForGood, SignInAction.ChangePassword, SignInAction.AddApp, SignInAction.AddPasskey, SignInAction.BackupCodes ->
        state.copy(sheet = SignInSheet.Confirm(ConfirmState(Secret(""), wrong = false, tookTooLong = false, busy = false)))
    is SignInAction.TypePassword -> (state.sheet as? SignInSheet.Confirm)?.let { state.copy(sheet = SignInSheet.Confirm(it.state.copy(password = action.password, wrong = false))) } ?: state
    SignInAction.Confirm -> (state.sheet as? SignInSheet.Confirm)?.let { state.copy(sheet = SignInSheet.Confirm(it.state.copy(wrong = true))) } ?: state
    SignInAction.CloseSheet -> state.copy(sheet = null)
    else -> state
}

internal val ownPhone = Device("phone", Cast.Devices.phone, DeviceSeen.AddedToday)
internal val macBook = Device("mac", Cast.Devices.laptop, DeviceSeen.Now)
internal val oldLaptop = Device("old", Cast.Devices.oldLaptop, DeviceSeen.LongAgo)
internal val devices = DevicesState(ownPhone, listOf(macBook, oldLaptop), sync = true, BackupUse(Cast.Sizes.backupUsed, Cast.Sizes.backupOf))
private fun afterOn(state: DevicesState, action: DevicesAction): DevicesState = when (action) {
    DevicesAction.RenameOwn -> state.copy(sheet = DevicesSheet.Rename(state.own.name))
    is DevicesAction.Rename -> state.copy(sheet = DevicesSheet.Rename(action.name))
    DevicesAction.SaveName -> (state.sheet as? DevicesSheet.Rename)?.let { state.copy(own = state.own.copy(name = it.name), sheet = null) } ?: state
    DevicesAction.CloseSheet -> state.copy(sheet = null)
    is DevicesAction.Sync -> state.copy(sync = action.on)
    else -> state
}

private val helpers = setOf(KeyHelper.Paste, KeyHelper.ScanText, KeyHelper.Passwords)
/** Signing this phone out, with 22 of the 52 typed, as the board has it. */
internal val signOut = KeyAskState(device = null, Secret(Cast.Secrets.recoveryKey.take(TYPED)), helpers, problem = null, busy = false)
private const val TYPED = 22
private fun afterOn(state: KeyAskState, action: KeyAskAction): KeyAskState = when (action) {
    is KeyAskAction.Edit -> state.copy(key = action.key, problem = null)
    else -> state
}

internal val voiceSettings = VoiceSettingsState(noiseSuppression = true, callSounds = true, ring = true)
private fun afterOn(state: VoiceSettingsState, action: VoiceSettingsAction): VoiceSettingsState = when (action) {
    is VoiceSettingsAction.Turn -> when (action.setting) {
        VoiceSetting.NoiseSuppression -> state.copy(noiseSuppression = action.on)
        VoiceSetting.CallSounds -> state.copy(callSounds = action.on)
        VoiceSetting.Ring -> state.copy(ring = action.on)
    }
    else -> state
}
private fun afterOn(state: AppearanceState, action: AppearanceAction): AppearanceState = if (action is AppearanceAction.Choose) state.copy(animations = action.animations) else state
/** Link previews are off, as they are until the person turns them on. */
internal val privacy = PrivacyState(listOf(Cast.tor.person(), Cast.vex.person()), previews = false)
private fun afterOn(state: PrivacyState, action: PrivacyAction): PrivacyState = when (action) {
    is PrivacyAction.Previews -> state.copy(previews = action.on)
    is PrivacyAction.Unblock -> state.copy(blocked = state.blocked.filter { it.id != action.id })
    else -> state
}
internal val safetyNumbers = SafetyNumbersState(listOf(
    PersonTrust(Cast.mira.person(), Trust.Changed), PersonTrust(Cast.bjorn.person(), Trust.Verified), PersonTrust(Cast.sam.person(), Trust.NotCompared),
    PersonTrust(Cast.lin.person(), Trust.NotCompared), PersonTrust(Cast.kari.person(), Trust.FirstSeen),
))
internal val about = AboutState(Cast.Technical.version, Cast.Hosts.midgard, connected = true, contact = null)
internal val storage = StorageState(Cast.Sizes.used, listOf(Used(Cast.Hosts.midgard, Cast.Sizes.midgardUsed), Used(Cast.Hosts.bridgeWatch, Cast.Sizes.bridgeWatchUsed)), Cast.Sizes.pictures, Cast.Sizes.oldMessages, BackupUse(Cast.Sizes.backupUsed, Cast.Sizes.backupOf))
private fun afterOn(state: StorageState, action: StorageAction): StorageState = when (action) {
    StorageAction.FreeOld -> state.copy(askOld = true)
    StorageAction.CloseSheet, StorageAction.FreeOldForGood -> state.copy(askOld = false)
    else -> state
}
internal val diagnostics = DiagnosticsState(connected = true, delay = DELAY, node = Cast.Technical.node, inVoice = false, listOf(LastError(Cast.Technical.error, "today 19:58"), LastError(Cast.Technical.otherError, "today 20:12")))
private const val DELAY = 24
internal val notifications = NotificationSettingsState(doNotDisturb = true, blockedBySystem = false, listOf(NotifyGroup(Cast.midgard.at, Cast.midgard.name, NotifyChoice.Mentions, everyone = true)), NotifyChoice.All, lockScreenCalls = null)
private fun afterOn(state: NotificationSettingsState, action: NotificationSettingsAction): NotificationSettingsState = when (action) {
    NotificationSettingsAction.TurnOffDoNotDisturb -> state.copy(doNotDisturb = false)
    is NotificationSettingsAction.Server -> state.copy(servers = state.servers.map { if (it.id == action.id) it.copy(choice = action.choice) else it })
    is NotificationSettingsAction.Everyone -> state.copy(servers = state.servers.map { if (it.id == action.id) it.copy(everyone = action.on) else it })
    is NotificationSettingsAction.Direct -> state.copy(direct = action.choice)
    else -> state
}

private val built = listOf(
        fixture("You", youTab) { shown, send -> YouScreen(shown, send) },
        fixture("M-1.1", profile, next = ::afterOn) { shown, send -> ProfileScreen(shown, send) },
        fixture("M-1.2", signInSettings, next = ::afterOn) { shown, send -> SignInSettingsScreen(shown, send) },
        fixture("M-1.3", devices, next = ::afterOn) { shown, send -> DevicesScreen(shown, send) },
        fixture("M-2.1", signOut, next = ::afterOn) { shown, send -> KeyAskScreen(shown, send) },
        fixture("M-4.3", signInSettings.copy(sheet = SignInSheet.Confirm(ConfirmState(Secret(Cast.Secrets.password), wrong = false, tookTooLong = false, busy = false))), next = ::afterOn) { shown, send ->
            SignInSettingsScreen(shown, send)
        },
    fixture("M-2.2", voiceSettings, next = ::afterOn) { shown, send -> VoiceSettingsScreen(shown, send) },
    fixture("M-2.3", AppearanceState(Animations.System), next = ::afterOn) { shown, send -> AppearanceScreen(shown, send) },
    fixture("M-3.1", privacy, next = ::afterOn) { shown, send -> PrivacyScreen(shown, send) },
    fixture<SafetyNumbersState, SafetyNumbersAction>("M-3.2", safetyNumbers) { shown, send -> SafetyNumbersScreen(shown, send) },
    fixture<AboutState, AboutAction>("M-3.3", about) { shown, send -> AboutScreen(shown, send) },
    fixture("M-4.1", storage, next = ::afterOn) { shown, send -> StorageScreen(shown, send) },
    fixture<DiagnosticsState, DiagnosticsAction>("M-4.2", diagnostics) { shown, send -> DiagnosticsScreen(shown, send) },
    fixture("I-2.1", notifications, next = ::afterOn) { shown, send -> NotificationSettingsScreen(shown, send) },
    fixture("I-2.2", notifications.copy(doNotDisturb = false, blockedBySystem = true), next = ::afterOn) { shown, send -> NotificationSettingsScreen(shown, send) },
    fixture("410-2.1", youTab) { shown, send -> YouScreen(shown, send) },
)

/** You, settings, and deleting the account. */
internal val you = Built(
    fixtures = built,
    later = Catalogue.of(Family.You).map { it.id }.toSet() - built.map { it.id }.toSet(),
)
