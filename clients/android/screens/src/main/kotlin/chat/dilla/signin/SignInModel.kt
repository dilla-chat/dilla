package chat.dilla.signin

import chat.dilla.model.Secret

// What the screens of signing in show, and what a person can do there. Every failure is a case by name; the screen has the words.
//
// Pressed twice: a button takes one press until the screen answers, but the keyboard's own key and a second button for the same thing
// do not wait for each other. So while a state is busy, and from the moment that an action which asks the instance was sent, the
// view-model ignores the next one of these: Connect, SignIn, Verify, Add. A code counts once, and a second try with it is a wrong one.
//
// The way back: `Back` is the arrow of the page and the phone's own way back, and the host sends it for both. Where a page draws no
// arrow (Start, a second factor to add, "You're in") nothing leads back: there the phone's own way back leaves the app, as from any
// first page, and sends nothing.
//
// The first edit after a problem clears it: what was wrong is not in the field any more.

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
 * [name] is only what was typed, which with a passkey is nothing. [atProvider]: the page of the identity provider is open.
 * While that or a passkey is waited for there is no [problem]: the page would not show it.
 */
data class SignInState(
    val instance: String,
    val name: String,
    val password: Secret,
    val passkey: PasskeyWay,
    val problem: SignInProblem?,
    val busy: Boolean,
    val atProvider: Boolean = false,
)
sealed interface SignInProblem {
    data object WrongPassword : SignInProblem
    data class TooManyTries(val seconds: Int) : SignInProblem
    data object PasskeyClosed : SignInProblem
    data object PasskeyUnknown : SignInProblem
    /** It is one that the instance knows, but not of the account that is signing in. */
    data object PasskeyOfAnotherAccount : SignInProblem
    /** [handle]: whose account it is, as the instance says. */
    data class NoSecondFactor(val handle: String) : SignInProblem
    data class NoRecoveryData(val handle: String) : SignInProblem
    data object ConnectionDropped : SignInProblem
}
/** [NotPossibleHere] comes on iPhone only. */
enum class PasskeyWay { Offered, Waiting, NotPossibleHere }
enum class SecondFactor { AuthenticatorApp, Passkey }

sealed interface SignInAction {
    data class EditName(val text: String) : SignInAction
    data class EditPassword(val password: Secret) : SignInAction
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

/** [code] is what was typed, of the [kind] that is asked for. Going from one kind to the other starts with an empty field. */
data class CodeState(val instance: String, val handle: String, val kind: CodeKind, val code: Secret, val problem: CodeProblem?, val busy: Boolean)
/** A code of the authenticator app has six digits, a backup code 26 letters and digits. */
enum class CodeKind { Authenticator, Backup }
enum class CodeProblem {
    /**
     * The page stays: the view-model signs in again by itself, with the password that it still has. It takes a wrong code of the
     * authenticator app away, as that one is over. A backup code stays, as a letter of it may be misread.
     */
    Wrong,
    /** Lost while the code was on its way. The code stays, and [CodeAction.Verify] tries again. */
    ConnectionDropped,
}

sealed interface CodeAction {
    /** Of the authenticator app's code digits only, six at most. A backup code comes as it was typed, with its dashes and in either case. */
    data class Edit(val code: Secret) : CodeAction
    data object Verify : CodeAction
    data object UseBackupCode : CodeAction
    data object UseAuthenticatorApp : CodeAction
    data object Back : CodeAction
}

sealed interface AddDeviceState {
    val instance: String
    val handle: String

    /**
     * [key] is what was typed, as it was typed: the screen makes its groups.
     * [helpers] are those that work on this phone; [KeyHelper.Paste] always does. While [adding], the phone may be one of the devices already.
     */
    data class EnterKey(
        override val instance: String, override val handle: String, val key: Secret, val helpers: Set<KeyHelper>, val problem: KeyProblem?, val adding: Boolean,
    ) : AddDeviceState

    /** The sign-in is only good for a while. The key went with it, so there is none here. */
    data class SignInRanOut(override val instance: String, override val handle: String) : AddDeviceState
}
sealed interface KeyProblem {
    /** [wrongGroups] counts from 1 to 13, each once. It is empty where the instance only says that the key is wrong. */
    data class WrongKey(val wrongGroups: List<Int>) : KeyProblem
    data object DamagedData : KeyProblem
    data object TooShort : KeyProblem
    data object BackupCodeTyped : KeyProblem
    data object TooManyDevices : KeyProblem
    /** The key stays, and [AddDeviceAction.Add] tries again. */
    data object ConnectionDropped : KeyProblem
}
enum class KeyHelper { Paste, ScanText, Passwords }

sealed interface AddDeviceAction {
    data class Edit(val key: Secret) : AddDeviceAction
    data class Use(val helper: KeyHelper) : AddDeviceAction
    data object Add : AddDeviceAction
    data object SignInAgain : AddDeviceAction
    data object BackToInstances : AddDeviceAction
    data object Back : AddDeviceAction
}

/** [done] of [total] parts, which are at least one: from the last one on, everything is there. */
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
