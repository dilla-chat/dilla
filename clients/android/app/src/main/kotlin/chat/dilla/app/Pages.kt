package chat.dilla.app

import chat.dilla.model.Secret
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Where the app is. A sign-in's pages hold its flow, which no saved state keeps: after the process was ended the app starts anew. [address] is the
 * instance's, as the flow gave it; [handle] the name typed at sign-in. [backupCode]: one that is used with the recovery key, in memory only.
 */
sealed interface Page {
    /** It shows what the running client has. */
    val needsClient: Boolean get() = this is Home || this is Dms || this is Conversation
    data object Start : Page
    data class SignIn(val flow: SignInFlow, val address: String) : Page { override fun toString() = "SignIn(${address.length})" }
    data class Code(val flow: SignInFlow, val address: String, val handle: String, val wrongBackupCode: Boolean = false) : Page {
        override fun toString() = "Code(${address.length}, ${handle.length}, $wrongBackupCode)"
    }
    data class AddDevice(val flow: SignInFlow, val address: String, val handle: String, val backupCode: Secret?) : Page {
        override fun toString() = "AddDevice(${address.length}, ${handle.length}, $backupCode)"
    }
    data object Home : Page
    data object Dms : Page
    data class Conversation(val id: String) : Page
}

/** The pages as a stack: back goes to the one below; Home and the messages are where a signed-in app begins, with nothing below. */
class Navigator(first: Page) {
    private val pages = MutableStateFlow(listOf(first))
    val stack: StateFlow<List<Page>> = pages
    val top: Page get() = pages.value.last()
    fun go(page: Page) { pages.value = pages.value + page }
    /** In the place of everything: after signing in, or between the tabs. */
    fun reset(page: Page) { pages.value = listOf(page) }
    /** Whether there was one below to go back to. */
    fun back(): Boolean = (pages.value.size > 1).also { if (it) pages.value = pages.value.dropLast(1) }
    /** Back to the last page that is [which], in the place of the pages above it; nothing changes where there is none. */
    fun backTo(which: (Page) -> Boolean, instead: (Page) -> Page = { it }) {
        val at = pages.value.indexOfLast(which)
        if (at >= 0) pages.value = pages.value.take(at) + instead(pages.value[at])
    }
}
