package chat.dilla.model

/** Why the instance itself said no to a new account. The engine reads it from the answer: no phone makes one of a status or of a text. */
enum class Refusal { NameTaken, DetailsRefused, InviteInvalid, NoNewAccounts }

/** What the engine's `held()` says of the keys of a sign-up, asked after EVERY answer. It alone decides whether an account may be there. */
enum class Held {
    /** None, or those of an account that is finished. */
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
