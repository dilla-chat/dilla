package chat.dilla.signin

import chat.dilla.join.AccountAnswer
import chat.dilla.join.AccountFailure
import chat.dilla.join.failure
import chat.dilla.model.Forget
import chat.dilla.model.Held
import chat.dilla.model.Host
import chat.dilla.model.Progress
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret
import chat.dilla.model.printed
import chat.dilla.model.toForget

// What the screens of signing in show, and what a person can do there. Every failure is a case by name; the screen has the words.
//
// All of this holds for both systems. Where they differ, it says so.
//
// Pressed twice: a button leaves out the second tap of a double tap and no more, and the keyboard's own key ("Go") does not even do that.
// So from the moment that an action which asks the instance was sent, until its answer is there, the view-model ignores the next one of
// these: Connect, SignIn, UsePasskey, UseIdentityProvider, AddSecondFactor, Verify, Add. A code counts once: a second try with it is a
// wrong one.
//
// What is typed: an edit is answered at once, with a state that holds the text. A new value of a field clears the problem with the old
// one, whether it was typed or came from a helper (PasteInvite, Use). Only a wait does not end so: TooManyTries goes when its clock has run out.
//
// The way back: `Back` is the arrow of the page and the phone's own way back, and the host sends it for both. Where a page draws no
// arrow (Start, a second factor to add, "You're in", a sign-in that ran out) nothing leads back. There Android's own way back leaves the
// app, as from any first page, and sends nothing; on the iPhone there is no gesture.

/** An instance that this phone knows. [handle] is without the @, and null where nobody is signed in. */
data class InstanceRow(val id: String, val host: String, val handle: String?) { override fun toString() = printed(host, handle, id = id) }

/**
 * Who has an [invite] can join with it. [checkedHost]: what is being checked, or was: with an invite nobody typed an address. [unfinished]: the app was
 * ended while an account was being made. [inviteHost]: where the invite leads, read from it on this phone; null while it leads nowhere.
 * Whoever reads it gives every spelling of one instance (capitals, `:443`) the same [Host]: here it is compared as it is.
 */
data class StartState(
    val invite: Secret,
    val address: String,
    val instances: List<InstanceRow>,
    val checking: Boolean,
    val problem: StartProblem?,
    val checkedHost: String? = null,
    val unfinished: Unfinished? = null,
    val inviteHost: Host? = null,
    /** The account of this phone was taken off it, and its erase did not finish yet: the engine's code. Said once, until the person goes on. No board draws it yet. */
    val failed: String? = null,
) {
    /**
     * The invite leads to where an account may be already, so it is not used: a second key would take the place of the first. [StartAction.Connect] is
     * ignored then. An address leads to signing in, and an invite to another instance to an account there: both stay open.
     */
    val isRefused: Boolean get() = unfinished is Unfinished.Unknown && inviteHost == unfinished.instance
    override fun toString() = printed(invite, address, instances, checking, problem, checkedHost, unfinished, inviteHost, failed)
}
sealed interface Unfinished {
    /** A recovery key was shown, and for certain no account came of it. */
    data object NoAccount : Unfinished
    /**
     * The instance was asked for the account, and its answer never came: it may exist, and with [isMade] it does and is not finished. Only a certain answer ends
     * this, or the person who forgets it. [asking]: it is asked again. [forget]: the person is asked whether to forget it. [failure]: why the last asking came to nothing, with which it is as
     * unknown as before. While that is a wait with seconds, it is not asked.
     */
    data class Unknown(val instance: Host, val asking: Boolean = false, val forget: Forget? = null, val isMade: Boolean = false, val failure: AccountFailure? = null) : Unfinished { override fun toString() = printed(instance, asking, forget, isMade, failure) }
}
/** What Start says after the app was ended while the key was shown, also in the middle of a request. The engine kept it; no screen did. */
fun Held.atNextStart(instance: Host): Unfinished? = when (this) {
    Held.Nothing -> null
    Held.Keys -> Unfinished.NoAccount
    Held.Unsure -> Unfinished.Unknown(instance)
    Held.Unfinished -> Unfinished.Unknown(instance, isMade = true)
}
/** What [StartAction.AskAgain] does with the page, before the engine's `resume()` is called. */
fun Unfinished.Unknown.asked(): Unfinished.Unknown = copy(asking = true, failure = null)

/** Where [StartAction.AskAgain] leads. */
sealed interface AfterAsking {
    /** To the second factor. */
    data object Made : AfterAsking
    /** Start stays, with this. For [Unfinished.NoAccount] the engine's `reset()` goes first, where keys are held. */
    data class Shows(val unfinished: Unfinished) : AfterAsking
}
/**
 * As the page of the key decides (RecoveryKeyState.after), and by the same: [held], what the engine says after this answer. Only that an
 * answer was lost is said here as well: nothing else on Start says that there is no connection. The table of all cases is `askAgain` in `clients/phone-core/cases/after-key.json`.
 */
fun Unfinished.Unknown.after(answer: AccountAnswer, held: Held?): AfterAsking = when {
    answer == AccountAnswer.Made -> AfterAsking.Made
    held == Held.Keys || held == Held.Nothing && answer == AccountAnswer.NoAccount -> AfterAsking.Shows(Unfinished.NoAccount)
    else -> AfterAsking.Shows(copy(asking = false, isMade = if (held == null) isMade else held == Held.Unfinished, failure = answer.failure(mayExist = false)))
}
enum class StartProblem { CouldNotConnect, BadInvite }

sealed interface StartAction {
    data class EditInvite(val invite: Secret) : StartAction
    data object PasteInvite : StartAction
    data class EditAddress(val text: String) : StartAction { override fun toString() = printed(text) }
    data object Connect : StartAction
    /** Whether the account of [Unfinished.Unknown] is there. */
    data object AskAgain : StartAction
    /** Asks first, with [Unfinished.Unknown.forget]. Nothing goes yet. */
    data object ForgetDevice : StartAction
    /**
     * By [toForget], which can fail: see [Forget]. The keys of [Unfinished.Unknown] and all that is known of it go from this phone. [StartState.unfinished] is null after it, now and at every next
     * start, and never [Unfinished.NoAccount]: the account may exist. Only these keys could finish it, and the recovery key opens nothing before that.
     * An answer that comes after it changes nothing, and it does nothing itself once the instance has answered.
     */
    data object ForgetSignUp : StartAction
    data object KeepSignUp : StartAction
    data class Open(val instanceId: String) : StartAction
}

/**
 * [name] is only what was typed, which with a passkey is nothing. [atProvider]: the page of the identity provider is open.
 * While that or a passkey is waited for there is no [problem]: the page would not show it. [accountMayExist]: one was asked for here and the answer
 * was lost, so no other can be begun from this page. [accountIsMade]: it was made for certain, and is not finished. Signing in stays open. A sign-in with the name of that sign-up is the certain answer
 * "made" only if the account has its device or keys, which the instance is asked with the device's own key. Then the sign-up is finished with them, from
 * the second factor on. If the account has others, this is a sign-in as any other, and the sign-up stays. With another name see
 * [SignInProblem.AccountMayExist].
 */
data class SignInState(
    val instance: String,
    val name: String,
    val password: Secret,
    val passkey: PasskeyWay,
    val problem: SignInProblem?,
    val busy: Boolean,
    val atProvider: Boolean = false,
    val accountMayExist: Boolean = false,
    val accountIsMade: Boolean = false,
) {
    override fun toString() = printed(instance, name, password, passkey, problem, busy, atProvider, accountMayExist, accountIsMade)
}
sealed interface SignInProblem {
    data object WrongPassword : SignInProblem
    data class TooManyTries(val seconds: Int) : SignInProblem
    data object PasskeyClosed : SignInProblem
    data object PasskeyUnknown : SignInProblem
    /** It is one that the instance knows, but not of the account that is signing in. */
    data object PasskeyOfAnotherAccount : SignInProblem
    /** [handle]: whose account it is, as the instance says. */
    data class NoSecondFactor(val handle: String) : SignInProblem { override fun toString() = printed(handle) }
    data class NoRecoveryData(val handle: String) : SignInProblem { override fun toString() = printed(handle) }
    data object ConnectionDropped : SignInProblem
    /**
     * Somebody else signs in where an account may exist. Said once, before that sign-in goes on: at [SignInAction.SignIn] when the name is another one,
     * and with a passkey or a provider when the instance has said whose it is. [SignInAction.SignIn] then goes on, on the way that was begun. The sign-up stays
     * with its keys.
     */
    data object AccountMayExist : SignInProblem
}
/** [NotPossibleHere] comes on iPhone only. */
enum class PasskeyWay { Offered, Waiting, NotPossibleHere }

sealed interface SignInAction {
    data class EditName(val text: String) : SignInAction { override fun toString() = printed(text) }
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

/**
 * [code] is what was typed, of the [kind] that is asked for. Going from one kind to the other starts with an empty field. [unanswered]: the last code that
 * was sent and got no answer of the instance, as it was sent. It stays through every refusal and every edit.
 */
data class CodeState(
    val instance: String,
    val handle: String,
    val kind: CodeKind,
    val code: Secret,
    val problem: CodeProblem?,
    val busy: Boolean,
    val unanswered: Secret? = null,
) {
    /**
     * A backup code works once, and this very one may be used already, by an earlier try of the person's own. It is worked out from what was sent and
     * is no mark that somebody has to take away: one letter out and in again, it is the same code. A code of the app is over after half a minute anyway.
     */
    val mayHaveArrived: Boolean get() = kind == CodeKind.Backup && unanswered != null && unanswered.signs() == code.signs()
    override fun toString() = printed(instance, handle, kind, code, problem, busy, unanswered)
}
/** Neither the dashes, the spaces nor the case of a backup code make it another one. */
private fun Secret.signs() = text.filter { it.isLetterOrDigit() }.uppercase()
/** A code of the authenticator app has six digits, a backup code 26 letters and digits. */
enum class CodeKind { Authenticator, Backup }
sealed interface CodeProblem {
    /**
     * The page stays: the view-model signs in again by itself, with the password that it still has. It takes a wrong code of the
     * authenticator app away, as that one is over. A backup code stays, as a letter of it may be misread.
     */
    data object Wrong : CodeProblem
    /** Lost while the code was on its way. The code stays, and [CodeAction.Verify] tries again. */
    data object ConnectionDropped : CodeProblem
    /** So many wrong ones that the instance takes none for a while. */
    data class TooManyTries(val seconds: Int) : CodeProblem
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
     * [mayHaveArrived]: so it may be after an answer that was lost. That is a fact apart from the last [problem], and only a certain answer of the
     * instance ends it, not an edit. Until then whoever adds the phone asks first whether it is there, also after a new sign-in.
     */
    data class EnterKey(
        override val instance: String,
        override val handle: String,
        val key: Secret,
        val helpers: Set<KeyHelper>,
        val problem: KeyProblem?,
        val adding: Boolean,
        val mayHaveArrived: Boolean = false,
    ) : AddDeviceState {
        override fun toString() = printed(instance, handle, key, helpers, problem, adding, mayHaveArrived)
    }

    /** The sign-in is only good for a while. The key went with it, so there is none here. */
    data class SignInRanOut(override val instance: String, override val handle: String) : AddDeviceState { override fun toString() = printed(instance, handle) }
}
sealed interface KeyProblem {
    /** [wrongGroups] counts from 1 to 13, each once. It is empty where the instance only says that the key is wrong. */
    data class WrongKey(val wrongGroups: List<Int>) : KeyProblem
    /** The key is right. Another device repairs the data, and then the same key works: so [AddDeviceAction.Add] stays possible. */
    data object DamagedData : KeyProblem
    data object TooShort : KeyProblem
    /** Half of a key is as long as a backup code, so this may not come while a person types: only after [AddDeviceAction.Use], many letters at once, or [AddDeviceAction.KeyLeft]. */
    data object BackupCodeTyped : KeyProblem
    data object TooManyDevices : KeyProblem
    /** The key stays, and [AddDeviceAction.Add] tries again. */
    data object ConnectionDropped : KeyProblem
    /**
     * The key stays. The view-model counts [seconds] down, and takes this away at 0 and not before: neither an edit nor [AddDeviceAction.Use] lifts it. Null
     * where the instance does not say how long: then the person may try.
     */
    data class TooManyTries(val seconds: Int?) : KeyProblem
}
enum class KeyHelper { Paste, ScanText, Passwords }

sealed interface AddDeviceAction {
    data class Edit(val key: Secret) : AddDeviceAction
    /** The person has left the field: what is in there is what they mean. */
    data object KeyLeft : AddDeviceAction
    data class Use(val helper: KeyHelper) : AddDeviceAction
    data object Add : AddDeviceAction
    data object SignInAgain : AddDeviceAction
    data object BackToInstances : AddDeviceAction
    data object Back : AddDeviceAction
}

/**
 * [restored]: how much of the history is here. Null where there is none to restore. Once all of it is here, that stays said as long as this step is
 * open; only on Home it goes, after five seconds. [hasGaps]: some of it could not be restored, until the person closes that.
 */
data class AddedState(val instance: String, val handle: String, val deviceName: String, val restored: Progress?, val hasGaps: Boolean = false) { override fun toString() = printed(instance, handle, deviceName, restored, hasGaps) }

sealed interface AddedAction {
    data object OpenDilla : AddedAction
    data object CloseHistory : AddedAction
}
