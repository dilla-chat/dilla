package chat.dilla.model

/**
 * A refusal in the instance's own form, with the code that it gave. There is no other way to one than [of], so that neither a fault of a server nor the
 * page of a proxy is ever taken for a no: a key would be called over while its account may exist.
 */
@JvmInline
value class Refusal private constructor(val code: String) {
    override fun toString() = "Refusal(${code.length})"

    companion object {
        /** Null for every answer that is no refusal of the instance itself. [code]: from the instance's form of an error, null where the answer has not that form. */
        fun of(status: Int, code: String?): Refusal? = if (status in REFUSALS && status != TOO_MANY && code != null && CODE.matches(code)) Refusal(code) else null
    }
}
private val REFUSALS = 400..499
/** Has an answer of its own, [chat.dilla.join.AccountAnswer.TooManyTries], and says nothing about the account. */
private const val TOO_MANY = 429
private val CODE = Regex("E_[A-Z][A-Z0-9_]*")
