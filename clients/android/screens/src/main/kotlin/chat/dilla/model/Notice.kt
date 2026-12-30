package chat.dilla.model

/**
 * A small line that says what went wrong, once, above the tabs or above the field and never over it ([ActionFailed], [Unreachable]); or the banner of a save
 * that failed ([CouldNotSave]), with the way to Storage. [code]: the stable code, as "E-1042".
 */
sealed interface Notice {
    data class ActionFailed(val code: String) : Notice { override fun toString() = printed(code) }
    data object Unreachable : Notice
    data object CouldNotSave : Notice
}
