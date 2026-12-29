package chat.dilla.model

/** Why the instance itself said no to a new account. The engine reads it from the answer: no phone makes one of a status or of a text. */
enum class Refusal { NameTaken, DetailsRefused, InviteInvalid, NoNewAccounts }

/** What the engine's `held()` says of the keys of a sign-up, asked after EVERY answer. It alone decides whether an account may be there. */
enum class Held {
    /** None, or those of an account that is finished. So it proves nothing by itself: `resume()` knows which of the two. */
    Nothing,
    /** Nothing in doubt: no account has them, and no request is on its way that could still make one. */
    Keys,
    /** An account may have them. */
    Unsure,
    /** The account was made, and only this phone can finish it. */
    Unfinished,
}

/**
 * The question whether to forget a sign-up, from [Asked] until nothing of it is left on this phone. Only then the page is left; until then nothing says
 * that it is forgotten. A failure has the question still open, and the person can keep it or try again.
 */
sealed interface Forget {
    data object Asked : Forget
    /** There is no way back. A request on its way was ended before. */
    data object Running : Forget
    data object ConnectionDropped : Forget
    /** The phone's store of keys refused, and nothing was deleted. */
    data object KeyKept : Forget
    data class Failed(val code: String) : Forget { override fun toString() = printed(code) }
}

/** What the engine is called for at a press. It never goes by what the page was drawn with: `held()` is asked first. */
enum class SignUpCall {
    /** The request for the account, with the same keys as ever. */
    Submit,
    /** What became of the account. */
    Resume,
    /** The keys go, and all that is known of them. */
    StartOver,
}
/** For [chat.dilla.join.RecoveryKeyAction.Continue]. An account that may be finished is not asked for once more: its own invite is used up, and the refusal would be a false one. */
fun Held?.toContinue(): SignUpCall = if (this == Held.Keys || this == Held.Unsure) SignUpCall.Submit else SignUpCall.Resume
/** For "Forget", on the page of the key and on Start, once a request on its way has ended. Null: what is held cannot be read, so nothing is done, and it has failed. */
fun Held?.toForget(): SignUpCall? = when (this) {
    null -> null
    // `start_over()` would do nothing to a finished account, and say that all is well.
    Held.Nothing -> SignUpCall.Resume
    Held.Keys, Held.Unsure, Held.Unfinished -> SignUpCall.StartOver
}
