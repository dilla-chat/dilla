package chat.dilla.join

import chat.dilla.model.Host
import chat.dilla.model.Refusal
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret
import chat.dilla.model.printed

// What the screens of joining by an invite and of making an account show, and what a person can do there. Every failure is a case by
// name; the screen has the words. The rules at the head of SignInModel hold here as well: what is pressed twice, what is typed, the way back.
//
// The order is the desktop's. Create makes the keys on this phone and nothing else. The account is made by Continue of the recovery key, once the person
// says that they have kept it: who leaves before that leaves no account.
//
// The answer to that can be lost although the account was made. Lost is every answer that is not the instance's own word ([AccountAnswer.Lost]). From then on it may exist, which is a fact of its own (`mayExist`), apart from the last
// failure: the keys stay on this phone, nothing says that there is no account or that the key is over, and the instance is asked again until it has
// answered for certain about that very account. [after] decides it for the page of the key.
//
// As long as it holds, no new account can be begun on that instance: not from Start (`StartState.isRefused`), not from Join
// (`InviteProblem.AccountMayExist`) and not from the page of signing in (`SignInState.accountMayExist`). An invite link from outside that leads there
// opens Start with the invite filled in, and not Join. Signing in and other instances stay open, and so does to forget the attempt.
//
// The actions that ask the instance are Connect, Continue of the key, Continue of a factor, Verify and Join. The view-model ignores the next one of
// these until the answer is there: an account would else be made twice.
//
// A turned phone keeps all of a half-filled form, as the view-model does. If the phone has ended the app, all of it is gone: nothing typed here and no
// key is written to the phone's storage. What a person meets at the next start is the core's to say, from what it has itself:
//
//   ended at the invite, the terms or the account   Start, as at first
//   at the key, before Continue                     Start with `NoAccount`
//   at the key, after Continue, answer unknown      Start with `Unknown`, until the instance has answered: then the second factor, or `NoAccount`
//   the same, and forgotten on Start                 Start, as at first. Never `NoAccount`: nobody knows that
//   at the second factor or its code                the second factor; its code then comes with a new setup key and `replacesEarlier`
//   at the backup codes                             the second factor is asked for (board M-4.3), then new backup codes with `replacesEarlier`
//
// The key, the setup key and the backup codes are shown and not kept: the view-model holds them while their step is open, also behind another app.
//
// An invite prints as dots and no keyboard learns it, but its pages may be photographed and are among the recent apps: people share invites, and a host
// can end one.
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
    /** The invite was changed here to one that leads to where an account may be already. Start is the page to ask from. */
    AccountMayExist,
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
 * [keyIsVoid]: the person has seen a recovery key, and the instance then said that its account was not made. That key is over, and Create makes a new one.
 */
data class AccountState(
    val instance: Host,
    val name: String,
    val password: Secret,
    val nameProblem: NameProblem?,
    val passwordTooShort: Boolean,
    val terms: Terms?,
    val failure: AccountFailure?,
    val busy: Boolean,
    val keyIsVoid: Boolean = false,
) {
    override fun toString() = printed(instance, name, password, nameProblem, passwordTooShort, terms, failure, busy, keyIsVoid)
}
enum class NameProblem {
    Taken,
    /** Too short or too long, or with letters that a name cannot have. */
    AgainstTheRule,
}
sealed interface AccountFailure {
    /** Nothing of this try reached the instance. */
    data object ConnectionDropped : AccountFailure
    /** The view-model counts [seconds] down, and takes this away at 0 and not before: an edit does not lift it. Null where the instance does not say how long: then the person may try. */
    data class TooManyTries(val seconds: Int?) : AccountFailure
    /** The instance did not take the name or the password, and does not say which. */
    data object DetailsRefused : AccountFailure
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

/**
 * Step 3. [groups]: the 13 groups of four. There is no way to copy it: what is copied, other apps can read. There is no account yet; [busy]: it is being
 * made, or with [mayExist] asked for, and then there is no [failure]. [mayExist]: an answer was lost, so the account may be there. [failure]: why the last
 * try came to nothing, and no more than that: a connection or too many tries. [RecoveryKeyAction.Continue] tries again, and never makes a second account:
 * it sets [busy] and takes [failure] away, and leaves the rest. [refusal]: what the instance refused last, known until the key is over; the page shows it
 * while [mayExist] holds, and the page after it has it for its field. [asking]: that refusal is being checked. [forgetting]: the person is asked whether to
 * forget the sign-up.
 */
data class RecoveryKeyState(
    val instance: Host,
    val handle: String,
    val groups: List<Secret>,
    val saved: Boolean,
    val busy: Boolean = false,
    val failure: AccountFailure? = null,
    val withTerms: Boolean = false,
    val mayExist: Boolean = false,
    val refusal: Refusal? = null,
    val asking: Boolean = false,
    val forgetting: Boolean = false,
) {
    override fun toString() = printed(instance, handle, groups, saved, busy, failure, withTerms, mayExist, refusal, asking, forgetting)
}

/** What came of [RecoveryKeyAction.Continue], or of the question of [AfterKey.Asks]: that has any answer but [Refused], as the engine says [Lost] where it cannot settle it. */
sealed interface AccountAnswer {
    data object Made : AccountAnswer
    /**
     * The engine asked with this phone's own keys and has proof: this account was not made, and no earlier request can still arrive. A refusal, a
     * timeout, a 404 or an instance that cannot be reached is no proof.
     */
    data object NotMade : AccountAnswer
    /** Nothing reached the instance, for certain. */
    data object NotSent : AccountAnswer
    /**
     * It was sent, and what came back is not the instance's own word: nothing, half of an answer, a fault of a server (5xx), the page of a proxy, or
     * something that cannot be read, also where it says that all went well. The account may have been made behind it. Whatever is in doubt is this.
     */
    data object Lost : AccountAnswer
    data class TooManyTries(val seconds: Int?) : AccountAnswer
    /** The instance itself said no: the name is taken, the invite is used up, the details are refused. It ends no key, see [after]; what it said is shown once the key is over. Without a [Refusal] it is [Lost]. */
    data class Refused(val by: Refusal) : AccountAnswer
}
sealed interface AfterKey {
    data class Stays(val state: RecoveryKeyState) : AfterKey
    /** The page stays, and the instance is asked at once whether this account is there. That answer goes through [after] too. The refusal is in [state]. */
    data class Asks(val state: RecoveryKeyState) : AfterKey
    /** To the second factor. */
    data object Made : AfterKey
    /**
     * For certain there is no account. Back to the account with [AccountState.keyIsVoid] and what [RecoveryKeyState.refusal] says, or to the invite if that was
     * refused. The key is thrown away, also where only the name was taken: another name gets another key.
     */
    data object KeyIsVoid : AfterKey
}
/**
 * The one place that decides whether a key is over: only the engine's proof that this very account was not made ends it, or the person who forgets the
 * sign-up after a question that says what is lost. No refusal does, not even of the first request: the name may be taken, and the invite used up, by this
 * account. So whoever is refused asks, once: a refusal while asking settles nothing, and is taken for a lost answer, or it would ask for ever.
 *
 * [RecoveryKeyState.mayExist] begins with a lost answer, and with a check that came to nothing for whatever reason. While the first refusal is still being
 * checked it is not there yet: most checks end within seconds, and need no alarm. `clients/phone-core/cases/after-key.json` has every case, for both phones.
 */
fun RecoveryKeyState.after(answer: AccountAnswer): AfterKey {
    val kept = copy(busy = false, asking = false, mayExist = mayExist || asking)
    return when (answer) {
        AccountAnswer.Made -> AfterKey.Made
        AccountAnswer.NotMade -> AfterKey.KeyIsVoid
        AccountAnswer.NotSent -> AfterKey.Stays(kept.copy(failure = AccountFailure.ConnectionDropped))
        AccountAnswer.Lost -> AfterKey.Stays(kept.copy(failure = null, mayExist = true))
        is AccountAnswer.TooManyTries -> AfterKey.Stays(kept.copy(failure = AccountFailure.TooManyTries(answer.seconds)))
        is AccountAnswer.Refused ->
            if (asking) AfterKey.Stays(kept.copy(failure = null, refusal = answer.by))
            else AfterKey.Asks(copy(busy = true, asking = true, failure = null, refusal = answer.by))
    }
}
sealed interface RecoveryKeyAction {
    /** By the phone's own page for it. The person chooses the place. */
    data object SaveToFiles : RecoveryKeyAction
    data object Print : RecoveryKeyAction
    data class Tick(val saved: Boolean) : RecoveryKeyAction
    /** Makes the account. */
    data object Continue : RecoveryKeyAction
    /** Asks first, with [RecoveryKeyState.forgetting]. Nothing goes yet. */
    data object ForgetDevice : RecoveryKeyAction
    /** As [chat.dilla.signin.StartAction.ForgetSignUp], and leads to Start. */
    data object ForgetSignUp : RecoveryKeyAction
    data object KeepSignUp : RecoveryKeyAction
}

/** Step 4. From here on the account is there. Without [passkeyPossible] the app is the one way. [forgetting]: the person is asked whether to forget it here. */
data class FactorState(val instance: Host, val handle: String, val passkeyPossible: Boolean, val busy: Boolean = false, val withTerms: Boolean = false, val forgetting: Boolean = false) {
    override fun toString() = printed(instance, handle, passkeyPossible, busy, withTerms, forgetting)
}
sealed interface FactorAction {
    data class Continue(val factor: SecondFactor) : FactorAction
    /** Asks first, with [FactorState.forgetting]. Nothing goes yet. */
    data object ForgetDevice : FactorAction
    /** The account stays without a factor, and this phone without the account. */
    data object ForgetSignUp : FactorAction
    data object KeepSignUp : FactorAction
}

/**
 * Step 5. [setupKey] as the instance gave it: the screen makes its groups. [digits]: six at most. After a wrong code the view-model takes the
 * digits away, as they are over. [replacesEarlier]: an earlier setup key was shown for this account, and this one has taken its place.
 */
data class AuthenticatorState(
    val instance: Host,
    val handle: String,
    val setupKey: Secret,
    val digits: Secret,
    val problem: DigitsProblem?,
    val busy: Boolean,
    val withTerms: Boolean = false,
    val replacesEarlier: Boolean = false,
) {
    override fun toString() = printed(instance, handle, setupKey, digits, problem, busy, withTerms, replacesEarlier)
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

/** Step 6. [codes]: ten, each good for one time. [replacesEarlier]: others were shown before, and no longer work. */
data class BackupCodesState(val instance: Host, val handle: String, val codes: List<Secret>, val saved: Boolean, val withTerms: Boolean = false, val replacesEarlier: Boolean = false) {
    override fun toString() = printed(instance, handle, codes, saved, withTerms, replacesEarlier)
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
data class JoinServerState(val invite: Secret, val instance: Host, val handle: String, val problem: JoinServerProblem?, val busy: Boolean) {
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
    /** This phone is no longer signed in there. It is not about the invite, so an edit does not lift it. After signing in the person is back here, with the same invite. */
    data object SignedOut : JoinServerProblem
    /** The same invite can be tried again. */
    data class Failed(val code: String) : JoinServerProblem { override fun toString() = printed(code) }
}
sealed interface JoinServerAction {
    data class Edit(val invite: Secret) : JoinServerAction
    data object Join : JoinServerAction
    data object SignIn : JoinServerAction
    data object Cancel : JoinServerAction
}
