package chat.dilla.signin

// What the screens of signing in show, and what a person can do there. Every failure is a case by name; the screen has the words.

/** An instance that this phone knows. [handle] is without the @, and null where nobody is signed in. */
data class InstanceRow(val id: String, val host: String, val handle: String?)

/** [checkedHost]: what is being checked, or was: with an invite nobody typed an address. */
data class StartState(
    val invite: String,
    val address: String,
    val instances: List<InstanceRow>,
    val checking: Boolean,
    val problem: StartProblem?,
    val checkedHost: String? = null,
)
enum class StartProblem { CouldNotConnect, BadInvite }

sealed interface StartAction {
    data class EditInvite(val text: String) : StartAction
    data object PasteInvite : StartAction
    data class EditAddress(val text: String) : StartAction
    data object Connect : StartAction
    data class Open(val instanceId: String) : StartAction
}

/**
 * [handle]: whose account it is, once the instance has said so. [name] is only what was typed, which with a passkey is nothing.
 * [atProvider]: the page of the identity provider is open.
 */
data class SignInState(
    val instance: String,
    val name: String,
    val password: String,
    val passkey: PasskeyWay,
    val problem: SignInProblem?,
    val busy: Boolean,
    val handle: String? = null,
    val atProvider: Boolean = false,
)
sealed interface SignInProblem {
    data object WrongPassword : SignInProblem
    data class TooManyTries(val seconds: Int) : SignInProblem
    data object PasskeyClosed : SignInProblem
    data object PasskeyUnknown : SignInProblem
    data object NoSecondFactor : SignInProblem
    data object NoRecoveryData : SignInProblem
    data object ConnectionDropped : SignInProblem
}
/** [NotPossibleHere] comes on iPhone only. */
enum class PasskeyWay { Offered, Waiting, NotPossibleHere }
enum class SecondFactor { AuthenticatorApp, Passkey }

sealed interface SignInAction {
    data class EditName(val text: String) : SignInAction
    data class EditPassword(val text: String) : SignInAction
    data object SignIn : SignInAction
    data object UsePasskey : SignInAction
    data object UseIdentityProvider : SignInAction
    data object OpenPageAgain : SignInAction
    data object CancelPasskey : SignInAction
    data object CancelProvider : SignInAction
    data object UsePassword : SignInAction
    data class AddSecondFactor(val factor: SecondFactor) : SignInAction
    data object CreateAccount : SignInAction
    data object UseAnotherAccount : SignInAction
    data object BackToInstances : SignInAction
    data object Back : SignInAction
}

/** [dropped]: the connection was lost while the code was on its way. The digits stay, and [CodeAction.Verify] tries again. */
data class CodeState(val instance: String, val handle: String, val digits: String, val wrong: Boolean, val busy: Boolean, val dropped: Boolean = false)

sealed interface CodeAction {
    /** Digits only, six at most. */
    data class Edit(val digits: String) : CodeAction
    data object Verify : CodeAction
    data object UseBackupCode : CodeAction
    data object Back : CodeAction
}

/** [key] is what was typed, as it was typed: the screen makes its groups. */
data class AddDeviceState(val instance: String, val handle: String, val key: String, val helpers: Set<KeyHelper>, val problem: KeyProblem?, val adding: Boolean)
sealed interface KeyProblem {
    /** [wrongGroups] counts from 1. It is empty where the instance only says that the key is wrong. */
    data class WrongKey(val wrongGroups: List<Int>) : KeyProblem
    data object DamagedData : KeyProblem
    data object TooShort : KeyProblem
    data object BackupCodeTyped : KeyProblem
    data object TooManyDevices : KeyProblem
    data object SignInRanOut : KeyProblem
    /** The key stays, and [AddDeviceAction.Add] tries again. */
    data object ConnectionDropped : KeyProblem
}
enum class KeyHelper { Paste, ScanText, Passwords }

sealed interface AddDeviceAction {
    data class Edit(val key: String) : AddDeviceAction
    data class Use(val helper: KeyHelper) : AddDeviceAction
    data object Add : AddDeviceAction
    data object SignInAgain : AddDeviceAction
    data object BackToInstances : AddDeviceAction
    data object Back : AddDeviceAction
}

data class Progress(val done: Int, val total: Int)

/**
 * [restored]: how much of the history is here. Null where there is none to restore, or nothing more to say about it: once all of
 * it is here, the view-model takes it away after five seconds. [hasGaps]: some of it could not be restored, until the person closes that.
 */
data class AddedState(val instance: String, val handle: String, val deviceName: String, val restored: Progress?, val hasGaps: Boolean = false)

sealed interface AddedAction {
    data object OpenDilla : AddedAction
    data object CloseHistory : AddedAction
}
