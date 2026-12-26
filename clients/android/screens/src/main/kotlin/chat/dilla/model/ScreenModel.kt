package chat.dilla.model

import kotlinx.coroutines.flow.StateFlow

/** What a screen shows ([S], immutable) and what a person can do there ([A]). The client implements it, and the gallery's fixtures. */
interface ScreenModel<S, A> {
    val state: StateFlow<S>
    fun send(action: A)
}
