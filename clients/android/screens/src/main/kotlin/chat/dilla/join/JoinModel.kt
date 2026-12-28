package chat.dilla.join

import chat.dilla.model.Host
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret
import chat.dilla.model.printed

// What the screens of joining by an invite and of making an account show, and what a person can do there. Every failure is a case by
// name; the screen has the words. The rules at the head of SignInModel hold here as well: what is pressed twice, what is typed, the way back.
//
// The actions that ask the instance are Connect, Create, Agree, Continue of a factor, Verify and Join. The view-model ignores the next one of these
// until the answer is there: an account would else be made twice.
//
// What a half-filled form does when the phone is turned or stopped: a turned phone keeps all of it, as the view-model does. If the phone
// has ended the app, all of it is gone, as nothing typed here and no key is written to the phone's storage. So an account that was made but not finished
// has to be found again by the core, and never by what a screen kept.
//
// The key, the setup key and the backup codes are shown and not kept: the view-model holds them while their step is open, also behind another app.
//
// [withTerms]: this build of the app has terms to agree to, which make one step more.

/**
 * Step 1. [host]: where the invite leads, read from it on this phone; null while it leads nowhere. The person sees it before anything is sent
 * there. [known]: this phone is at that instance already, so there is nothing to ask. [leadsBack]: false where a link from outside opened the app here.
 */
data class JoinState(
    val invite: Secret,
    val host: Host?,
    val known: Boolean,
    val problem: InviteProblem?,
    val busy: Boolean,
    val leadsBack: Boolean = true,
    val withTerms: Boolean = false,
)
enum class InviteProblem {
    /** Or used up, or unknown. */
    Expired,
    NotAnInvite,
    /** The instance takes no new accounts. */
    NoNewAccounts,
    /** The connection was lost, or the instance does not answer. The invite stays. */
    Failed,
}

sealed interface JoinAction {
    data class Edit(val invite: Secret) : JoinAction
    data object Connect : JoinAction
    data object SignIn : JoinAction
    data object UseAnotherInstance : JoinAction
    data object Back : JoinAction
}

/**
 * Step 2, and with [terms] the one before it. [nameProblem] and [passwordTooShort] can both be there. An edit of the one field takes away what is
 * wrong with that field only. [failure]: the account was not made, for a reason that no field has. All fields stay, and [AccountAction.Create] tries again.
 */
data class AccountState(
    val instance: String,
    val name: String,
    val password: Secret,
    val nameProblem: NameProblem?,
    val passwordTooShort: Boolean,
    val terms: Terms?,
    val failure: AccountFailure?,
    val busy: Boolean,
) {
    override fun toString() = printed(instance, name, password, nameProblem, passwordTooShort, terms, failure, busy)
}
enum class NameProblem {
    Taken,
    /** Too short or too long, or with letters that a name cannot have. */
    AgainstTheRule,
}
sealed interface AccountFailure {
    data object ConnectionDropped : AccountFailure
    /** The view-model counts [seconds] down, and takes this away at 0. */
    data class TooManyTries(val seconds: Int) : AccountFailure
    data class Refused(val code: String) : AccountFailure { override fun toString() = printed(code) }
}
/** Only the build of a store has them. [ticked]: the person agrees; [done]: and has gone on, so the account is next. */
data class Terms(val ticked: Boolean, val done: Boolean)

sealed interface AccountAction {
    data class EditName(val text: String) : AccountAction { override fun toString() = printed(text) }
    data class EditPassword(val password: Secret) : AccountAction
    data object Create : AccountAction
    data object SignIn : AccountAction
    data object ReadAppTerms : AccountAction
    data object ReadInstanceRules : AccountAction
    data class TickTerms(val ticked: Boolean) : AccountAction
    data object Agree : AccountAction
    data object Back : AccountAction
}

/** Step 3. [groups]: the 13 groups of four. There is no way to copy it: what is copied, other apps can read. */
data class RecoveryKeyState(val instance: String, val handle: String, val groups: List<Secret>, val saved: Boolean, val withTerms: Boolean = false) {
    override fun toString() = printed(instance, handle, groups, saved, withTerms)
}
sealed interface RecoveryKeyAction {
    /** By the phone's own page for it. The person chooses the place. */
    data object SaveToFiles : RecoveryKeyAction
    data object Print : RecoveryKeyAction
    data class Tick(val saved: Boolean) : RecoveryKeyAction
    data object Continue : RecoveryKeyAction
}

/** Step 4. Without [passkeyPossible] the app is the one way. */
data class FactorState(val instance: String, val handle: String, val passkeyPossible: Boolean, val busy: Boolean = false, val withTerms: Boolean = false) {
    override fun toString() = printed(instance, handle, passkeyPossible, busy, withTerms)
}
sealed interface FactorAction {
    data class Continue(val factor: SecondFactor) : FactorAction
    /** The account stays without a factor, and this phone without the account. Whoever does it asks first. */
    data object ForgetDevice : FactorAction
}

/**
 * Step 5. [setupKey] as the instance gave it: the screen makes its groups. [digits]: six at most. After a wrong code the view-model takes the
 * digits away, as they are over.
 */
data class AuthenticatorState(
    val instance: String,
    val handle: String,
    val setupKey: Secret,
    val digits: Secret,
    val problem: DigitsProblem?,
    val busy: Boolean,
    val withTerms: Boolean = false,
) {
    override fun toString() = printed(instance, handle, setupKey, digits, problem, busy, withTerms)
}
enum class DigitsProblem { Wrong, ConnectionDropped }

sealed interface AuthenticatorAction {
    data object OpenApp : AuthenticatorAction
    /** To the clipboard as something secret (ClipDescription.EXTRA_IS_SENSITIVE), so that the phone shows no picture of it. */
    data object CopySetupKey : AuthenticatorAction
    data class Edit(val digits: Secret) : AuthenticatorAction
    data object Verify : AuthenticatorAction
    data object Back : AuthenticatorAction
}

/** Step 6. [codes]: ten, each good for one time. */
data class BackupCodesState(val instance: String, val handle: String, val codes: List<Secret>, val saved: Boolean, val withTerms: Boolean = false) {
    override fun toString() = printed(instance, handle, codes, saved, withTerms)
}
sealed interface BackupCodesAction {
    data object SaveToFiles : BackupCodesAction
    /** As [AuthenticatorAction.CopySetupKey]. */
    data object Copy : BackupCodesAction
    data class Tick(val saved: Boolean) : BackupCodesAction
    data object OpenDilla : BackupCodesAction
}

/**
 * An invite that was opened while this phone has an account at its [instance]. The account's name there is [handle], and joining is all that is left to
 * ask. A problem goes with the next edit. With [busy] the answer is on its way.
 */
data class JoinServerState(val invite: Secret, val instance: String, val handle: String, val problem: JoinServerProblem?, val busy: Boolean) {
    override fun toString() = printed(invite, instance, handle, problem, busy)
}
sealed interface JoinServerProblem {
    /** Or used up, or unknown. */
    data object Expired : JoinServerProblem
    data object NotAnInvite : JoinServerProblem
    /** It is one for the instance. */
    data object NotForAServer : JoinServerProblem
    /** The server does not let this account in. */
    data object NotAccepted : JoinServerProblem
    /** The same invite can be tried again. */
    data class Failed(val code: String) : JoinServerProblem { override fun toString() = printed(code) }
}
sealed interface JoinServerAction {
    data class Edit(val invite: Secret) : JoinServerAction
    data object Join : JoinServerAction
    data object Cancel : JoinServerAction
}
