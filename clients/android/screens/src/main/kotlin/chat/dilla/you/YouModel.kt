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
    val codesLeft: Int,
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
data class SignInSettingsState(val password: Boolean, val factors: List<Factor>, val codesLeft: Int, val codesOf: Int, val sheet: SignInSheet? = null)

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
