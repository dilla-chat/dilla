package chat.dilla.you

import chat.dilla.home.HomeTab
import chat.dilla.home.TabMarks
import chat.dilla.model.Person
import chat.dilla.model.Secret
import chat.dilla.model.printed
import chat.dilla.signin.KeyHelper
import chat.dilla.signin.KeyProblem

/**
 * The tab "You": the person, then the settings in four groups, and at the end Sign out and Delete account. Each row says what it has, where the board has it:
 * [codesLeft] of [codesOf] backup codes, [devices], [notify], [storage] as a size ("412 MB"), [blocked] people. Cases and counts, never texts of ours.
 */
data class YouState(
    val me: Person,
    val instance: String,
    /** Null until the factors have come: then nothing is said of the codes. */
    val codesLeft: Int?,
    val codesOf: Int,
    val devices: Int,
    val notify: NotifySummary?,
    val storage: String,
    val blocked: Int,
    val tabs: TabMarks,
) {
    override fun toString() = printed(me, instance, codesLeft, codesOf, devices, notify, storage, blocked, tabs)
}

/** What the row of the notifications says of them. */
enum class NotifySummary { DirectAndCalls }

enum class YouPage { Profile, SignIn, Devices, Notifications, Voice, Appearance, Storage, Privacy, SafetyNumbers, About }

sealed interface YouAction {
    data class Open(val page: YouPage) : YouAction
    /** The chip beside the name: the status sheet (H1). */
    data object Status : YouAction
    data object SignOut : YouAction
    data object DeleteAccount : YouAction
    data class Tab(val tab: HomeTab) : YouAction
}

/** Text fields wait for Save; what was typed stays through a save that fails. */
data class ProfileState(val me: Person, val displayName: String, val status: String, val bio: String, val saving: Saving) {
    override fun toString() = printed(me, displayName, status, bio, saving)
}
enum class Saving { Idle, Busy, Saved, Failed }
enum class ProfileField { DisplayName, Status, Bio }
sealed interface ProfileAction {
    data object Back : ProfileAction
    data object ChangePicture : ProfileAction
    data class Edit(val field: ProfileField, val text: String) : ProfileAction { override fun toString() = printed(field, text) }
    data object Save : ProfileAction
}

/**
 * How the person signs in. [password]: the account has one. [codesLeft] of [codesOf] backup codes. Every change first asks the person to confirm it is them
 * ([SignInSheet.Confirm]); removing a second factor asks first what is lost ([SignInSheet.RemoveFactor]).
 */
data class SignInSettingsState(val password: Boolean, val factors: List<Factor>, val codesLeft: Int?, val codesOf: Int, val sheet: SignInSheet? = null)

/** [name]: what a passkey is called; an authenticator app has a word of ours. */
data class Factor(val id: String, val isPasskey: Boolean, val name: String?) { override fun toString() = printed(isPasskey, name, id = id) }

sealed interface SignInSheet {
    /** [isLast]: it is the only second factor, and stays until there is another. */
    data class RemoveFactor(val factor: Factor, val isLast: Boolean) : SignInSheet
    data class Confirm(val state: ConfirmState) : SignInSheet
}

/** Before any change to how the person signs in. [password] never leaves this sheet, and is gone with it. */
data class ConfirmState(val password: Secret, val wrong: Boolean, val tookTooLong: Boolean, val busy: Boolean)

sealed interface SignInAction {
    data object Back : SignInAction
    data object ChangePassword : SignInAction
    data class Remove(val id: String) : SignInAction { override fun toString() = printed(id = id) }
    /** The person has read what is lost, and removes it. */
    data class RemoveForGood(val id: String) : SignInAction { override fun toString() = printed(id = id) }
    data object AddApp : SignInAction
    data object AddPasskey : SignInAction
    data object BackupCodes : SignInAction
    data class TypePassword(val password: Secret) : SignInAction
    data object Confirm : SignInAction
    data object OtherWay : SignInAction
    data object CloseSheet : SignInAction
}

/** The devices of the account. [sync]: read marks, blocks and settings follow the person; theirs to choose. [backup]: how much of the history backup is used, once the instance has told how much there is. */
data class DevicesState(val own: Device, val others: List<Device>, val sync: Boolean, val backup: BackupUse?, val sheet: DevicesSheet? = null)

data class Device(val id: String, val name: String, val seen: DeviceSeen) { override fun toString() = printed(name, seen, id = id) }
enum class DeviceSeen { AddedToday, Now, LongAgo }
/** [used] of [of], as sizes ("1.2 GB", "5 GB"). */
data class BackupUse(val used: String, val of: String) { override fun toString() = printed(used, of) }

sealed interface DevicesSheet {
    data class Rename(val name: String) : DevicesSheet { override fun toString() = printed(name) }
}

sealed interface DevicesAction {
    data object Back : DevicesAction
    data object RenameOwn : DevicesAction
    data class Rename(val name: String) : DevicesAction { override fun toString() = printed(name) }
    data object SaveName : DevicesAction
    /** Opens the page that asks for the recovery key: removing a device signs it out everywhere. */
    data class Remove(val id: String) : DevicesAction { override fun toString() = printed(id = id) }
    data class Sync(val on: Boolean) : DevicesAction
    data object Backup : DevicesAction
    data object CloseSheet : DevicesAction
}

/**
 * What asks for the recovery key before it is done: signing this phone out ([device] null), or removing another device. The key is typed or filled by a
 * helper, never by the app; [KeyEntry] is the voice of the field. Nothing happens until all 52 characters are there.
 */
data class KeyAskState(val device: Device?, val key: Secret, val helpers: Set<KeyHelper>, val problem: KeyProblem?, val busy: Boolean)

sealed interface KeyAskAction {
    data object Back : KeyAskAction
    data class Edit(val key: Secret) : KeyAskAction
    data object KeyLeft : KeyAskAction
    data class Use(val helper: KeyHelper) : KeyAskAction
    data object Go : KeyAskAction
}

// The app's settings (part b). Choices save at once; nothing here turns itself on.

data class VoiceSettingsState(val noiseSuppression: Boolean, val callSounds: Boolean, val ring: Boolean)
enum class VoiceSetting { NoiseSuppression, CallSounds, Ring }
sealed interface VoiceSettingsAction {
    data object Back : VoiceSettingsAction
    data class Turn(val setting: VoiceSetting, val on: Boolean) : VoiceSettingsAction
}

enum class Animations { System, Reduce, Full }
data class AppearanceState(val animations: Animations)
sealed interface AppearanceAction {
    data object Back : AppearanceAction
    data class Choose(val animations: Animations) : AppearanceAction
}

/** [previews]: link previews of what the person writes; off until they turn it on, as the page from the link sees this phone. */
data class PrivacyState(val blocked: List<Person>, val previews: Boolean)
sealed interface PrivacyAction {
    data object Back : PrivacyAction
    data class Unblock(val id: chat.dilla.model.RemoteId) : PrivacyAction
    data class Previews(val on: Boolean) : PrivacyAction
}

data class PersonTrust(val person: Person, val trust: chat.dilla.model.Trust)
data class SafetyNumbersState(val people: List<PersonTrust>)
sealed interface SafetyNumbersAction {
    data object Back : SafetyNumbersAction
    data class Compare(val id: chat.dilla.model.RemoteId) : SafetyNumbersAction
}

/** [contact]: the host's address, null where the host has given none. */
data class AboutState(val version: String, val instance: String, val connected: Boolean, val contact: String?) {
    override fun toString() = printed(version, instance, connected, contact)
}
sealed interface AboutAction {
    data object Back : AboutAction
    data object Licences : AboutAction
    data object ContactHost : AboutAction
    data object Diagnostics : AboutAction
}

/**
 * What Dilla keeps on this phone, as sizes ("412 MB"): [total], by instance, and what can be freed. [backupState]: whether old messages come back from the
 * history backup: only once it has saved them. [ask]: the question before something goes; both ask, as nothing tells the phone what the host still keeps.
 */
data class StorageState(val total: String, val instances: List<Used>, val pictures: String, val oldMessages: String, val backup: BackupUse?, val backupState: BackupState, val ask: StorageAsk? = null) {
    override fun toString() = printed(total, instances, pictures, oldMessages, backup, backupState, ask)
}
/** Turned on is not saved: [CatchingUp] while it has not saved all yet, or when it is full; [UpToDate] only when the engine says so. */
enum class BackupState { Off, CatchingUp, UpToDate }
enum class StorageAsk { Pictures, OldMessages }
data class Used(val name: String, val size: String) { override fun toString() = printed(name, size) }
sealed interface StorageAction {
    data object Back : StorageAction
    /** Asks first: what goes may not come back. */
    data class Free(val what: StorageAsk) : StorageAction
    data class FreeForGood(val what: StorageAsk) : StorageAction
    data object CloseSheet : StorageAction
    data object Backup : StorageAction
}

/** What the host may be sent, and nothing about anybody: no handle, no server, no device. [delay] in milliseconds. [node]: the instance's node, as it names itself. */
data class DiagnosticsState(val connected: Boolean, val delay: Int?, val node: String?, val inVoice: Boolean, val errors: List<LastError>) {
    override fun toString() = printed(connected, delay, node, inVoice, errors)
}
data class LastError(val code: String, val time: String) { override fun toString() = printed(code, time) }
sealed interface DiagnosticsAction {
    data object Back : DiagnosticsAction
    data object Copy : DiagnosticsAction
}

/** Calls over the lock screen come with M4: until then nothing here is about them. */
data class NotificationSettingsState(val doNotDisturb: Boolean, val blockedBySystem: Boolean, val servers: List<NotifyGroup>, val direct: chat.dilla.model.NotifyChoice)
data class NotifyGroup(val id: chat.dilla.model.RemoteId, val server: String, val choice: chat.dilla.model.NotifyChoice, val everyone: Boolean) { override fun toString() = printed(server, choice, everyone, id = id) }
sealed interface NotificationSettingsAction {
    data object Back : NotificationSettingsAction
    data object TurnOffDoNotDisturb : NotificationSettingsAction
    data object SystemSettings : NotificationSettingsAction
    data class Server(val id: chat.dilla.model.RemoteId, val choice: chat.dilla.model.NotifyChoice) : NotificationSettingsAction
    data class Everyone(val id: chat.dilla.model.RemoteId, val on: Boolean) : NotificationSettingsAction
    data class Direct(val choice: chat.dilla.model.NotifyChoice) : NotificationSettingsAction
}

// Deleting the account (part c). Nothing here deletes by a tap: each way asks, says what is lost, and the secret is typed on a page kept from captures.

/** A line of what goes and what stays. The boards draw them, each to be confirmed by the builders: cases, so that a line can be changed in one place. */
enum class DeleteLine { AccountRemoved, DevicesRemoved, NameStaysTaken }

/** [handle] without the @. [goes] and [stays] as the instance says them. */
data class DeleteState(val handle: String, val instance: String, val goes: List<DeleteLine>, val stays: List<DeleteLine>, val way: DeleteWay) {
    override fun toString() = printed(handle, instance, goes, stays, way)
}

sealed interface DeleteWay {
    /** The first version: it is done on the instance's own page, and the app ends at the button that opens it. */
    data object InstancePage : DeleteWay
    /** The store version, step 1: what goes and what stays, and that it cannot be undone, ticked. */
    data class InApp(val understood: Boolean) : DeleteWay
    /**
     * Step 2: the password and the code of the authenticator app, or a passkey in place of both ([passkeyDone]). Both are secrets, gone with the page.
     * [hasApp]: the account has an authenticator app; without one there is no code, and the passkey is the way.
     */
    data class Confirm(val password: Secret, val code: Secret, val wrong: Boolean, val busy: Boolean, val hasApp: Boolean = true, val passkeyDone: Boolean = false) : DeleteWay
    /** An account that owns a server cannot be deleted: it is handed over first, in the desktop app. */
    data class OwnsServer(val server: String, val members: Int, val checking: Boolean) : DeleteWay { override fun toString() = printed(server, members, checking) }
}

sealed interface DeleteAction {
    data object Cancel : DeleteAction
    data object ContinueOnInstance : DeleteAction
    data class Understood(val ticked: Boolean) : DeleteAction
    data object Next : DeleteAction
    data class TypePassword(val password: Secret) : DeleteAction
    data class TypeCode(val code: Secret) : DeleteAction
    data object UsePasskey : DeleteAction
    data object DeleteForGood : DeleteAction
    data object CheckAgain : DeleteAction
}

/** After: the account is gone, this phone is signed out of it, and what is left on it. */
data class DeletedState(val handle: String, val instance: String, val others: List<OtherInstance>) { override fun toString() = printed(handle, instance, others) }
data class OtherInstance(val name: String, val host: String, val handle: String) { override fun toString() = printed(name, host, handle) }
sealed interface DeletedAction {
    data class Open(val host: String) : DeletedAction { override fun toString() = printed(host) }
    data object ConnectAnother : DeletedAction
}
