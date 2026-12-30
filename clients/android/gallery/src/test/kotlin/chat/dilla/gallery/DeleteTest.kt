package chat.dilla.gallery

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performTextReplacement
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.SecretPages
import chat.dilla.model.Secret
import chat.dilla.you.DeleteAction
import chat.dilla.you.DeleteScreen
import chat.dilla.you.DeleteWay
import chat.dilla.you.DeletedAction
import chat.dilla.you.DeletedScreen
import chat.dilla.you.YouAction
import chat.dilla.you.YouScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Deleting the account: the first version on the instance's page, the store version in the app, an owner, and after. */
class DeleteTest : OnPhone(you) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(said: String): SemanticsNode = stops().first { it.speech().joinToString(" · ") == said }
    private val asked = mutableListOf<Any>()

    /** What goes and what stays, before anything: as cases, never with a note to the builders. */
    @Test fun theFirstVersionLeadsToTheInstancesPage() = show({ DeleteScreen(deleteFirst) { asked += it } }) {
        for (line in listOf("Delete @ada?", "What goes", "Your account @ada is removed.", "Its devices are removed, this phone included.", "What stays", "The name @ada stays taken.", "It is done on the instance’s own page. You sign in there once more. It cannot be undone.")) {
            assertTrue("$line in ${speech()}", says(line))
        }
        assertTrue("${speech()}", speech().none { "confirmed by the builders" in it.lowercase() })
        stop("Continue on chat.midgard.example").press()
        stop("Cancel").press()
        assertEquals(listOf<Any>(DeleteAction.ContinueOnInstance, DeleteAction.Cancel), asked)
    }

    /** In the app it needs both: the tick that it cannot be undone, and then the password with the code. */
    @Test fun deletingNeedsBothThePasswordAndTheTick() {
        var state by mutableStateOf(deleteInApp)
        show({ DeleteScreen(state) { asked += it } }) {
            assertTrue("${speech()}", says("Delete account · step 1 of 2") && isOff("Continue"))
            compose.runOnIdle { state = deleteInApp.copy(way = DeleteWay.InApp(understood = true)) }
            compose.waitForIdle()
            assertTrue(!isOff("Continue"))
            fun confirm(password: String, code: String) = deleteFirst.copy(way = DeleteWay.Confirm(Secret(password), Secret(code), wrong = false, busy = false))
            for ((password, code) in listOf("" to "", Cast.Secrets.password to "", "" to Cast.Secrets.signInCode, Cast.Secrets.password to "90271")) {
                compose.runOnIdle { state = confirm(password, code) }
                compose.waitForIdle()
                assertTrue("${password.length}, ${code.length}: ${speech()}", says("Delete account · step 2 of 2") && isOff("Delete account for good"))
            }
            compose.runOnIdle { state = confirm(Cast.Secrets.password, Cast.Secrets.signInCode) }
            compose.waitForIdle()
            assertTrue(!isOff("Delete account for good"))
        }
    }

    /** A second tap before the screen changes does nothing; while it goes, nothing is taken back. */
    @Test fun deletingCannotBePressedTwice() = show({ DeleteScreen(deleteConfirm) { asked += it } }) {
        val button = button("Delete account for good").fetchSemanticsNode()
        assertTrue(button.press())
        button.press()
        // Also a tap that comes later than a double tap, while the screen has not changed yet.
        later()
        button.press()
        compose.waitForIdle()
        assertEquals(listOf<Any>(DeleteAction.DeleteForGood), asked.filter { it == DeleteAction.DeleteForGood })
    }

    /** The password and the code are typed on a page kept from captures. */
    @Test fun theConfirmIsKeptFromCaptures() {
        val covered = mutableListOf<Boolean>()
        show({ CompositionLocalProvider(LocalSecretPages provides remember { SecretPages { covered += it } }) { DeleteScreen(deleteConfirm) {} } }) {
            assertTrue("${speech()}", says("Confirm it is you") && says("Type your password to delete this account.") && says("Use a passkey instead"))
            assertEquals(listOf(true), covered)
        }
    }

    /** An owner cannot delete: the server is handed over first, and nothing here deletes. */
    @Test fun anOwnerHandsOverFirst() = show({ DeleteScreen(deleteOwner) { asked += it } }) {
        assertTrue("${speech()}", says("Hand over Midgard Crew first") && says("Midgard Crew · 5 members · you are the owner") && says("Ownership is handed over in the desktop app."))
        assertTrue("${speech()}", speech().none { "Delete account" in it && it != "Delete account" })
        stop("Check again").press()
        assertEquals(listOf<Any>(DeleteAction.CheckAgain), asked)
    }

    @Test fun afterItSaysWhatIsLeft() = show({ DeletedScreen(deleted) { asked += it } }) {
        assertTrue("${speech()}", says("This account is deleted") && says("@ada on chat.midgard.example and its devices are removed. This phone is signed out of it.") && says("Bridge Watch · dilla.bridgewatch.example · @ada_bw"))
        stop("Open · Bridge Watch").press()
        stop("Connect to another instance").press()
        assertEquals(listOf<Any>(DeletedAction.Open(Cast.bridgeWatch.host), DeletedAction.ConnectAnother), asked)
    }

    /** Path 9, the first version: from You to the instance's page, and back in the app, signed out of it. */
    @Test fun pathNineCanBeWalkedByTouch() = gallery("walk" to "9") {
        assertTrue(stop("Delete account").press())
        compose.waitForIdle()
        assertTrue(stop("Continue on chat.midgard.example").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("This account is deleted"))
    }

    /** Path 9, the store version, inside the app: You, the tick, the password and the code, deleted. */
    @Test fun theStoreVersionCanBeWalkedByTouch() {
        var page by mutableStateOf(0)
        var state by mutableStateOf(deleteInApp)
        show({
            when (page) {
                0 -> YouScreen(youTab) { if (it == YouAction.DeleteAccount) page = 1 }
                1 -> DeleteScreen(state) {
                    when (it) {
                        is DeleteAction.Understood -> state = state.copy(way = DeleteWay.InApp(it.ticked))
                        DeleteAction.Next -> state = deleteFirst.copy(way = DeleteWay.Confirm(Secret(""), Secret(""), wrong = false, busy = false))
                        is DeleteAction.TypePassword -> state = state.copy(way = (state.way as DeleteWay.Confirm).copy(password = it.password))
                        is DeleteAction.TypeCode -> state = state.copy(way = (state.way as DeleteWay.Confirm).copy(code = it.code))
                        DeleteAction.DeleteForGood -> page = 2
                        else -> Unit
                    }
                }
                else -> DeletedScreen(deleted) {}
            }
        }) {
            assertTrue(stop("Delete account").press())
            compose.waitForIdle()
            assertTrue(stop("I understand that this cannot be undone").press())
            compose.waitForIdle()
            assertTrue(button("Continue").fetchSemanticsNode().press())
            compose.waitForIdle()
            compose.onNode(androidx.compose.ui.test.hasSetTextAction() and androidx.compose.ui.test.hasText("Password", substring = true)).performTextReplacement(Cast.Secrets.password)
            compose.onAllNodes(androidx.compose.ui.test.hasSetTextAction())[1].performTextReplacement(Cast.Secrets.signInCode)
            compose.waitForIdle()
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            compose.waitForIdle()
            assertTrue("${speech()}", says("This account is deleted"))
        }
    }

    /** A refusal gives the button back: corrected, the press works once more, and once only. */
    @Test fun aRefusalGivesTheButtonBack() {
        var state by mutableStateOf(deleteConfirm)
        show({ DeleteScreen(state) { asked += it } }) {
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            compose.runOnIdle { state = deleteConfirm.copy(way = (deleteConfirm.way as DeleteWay.Confirm).copy(busy = true)) }
            compose.waitForIdle()
            compose.runOnIdle { state = deleteConfirm.copy(way = (deleteConfirm.way as DeleteWay.Confirm).copy(wrong = true)) }
            compose.waitForIdle()
            assertTrue("${speech()}", says("That password did not work."))
            compose.runOnIdle { state = deleteConfirm }
            compose.waitForIdle()
            later()
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            later()
            button("Delete account for good").fetchSemanticsNode().press()
            compose.waitForIdle()
            assertEquals(2, asked.count { it == DeleteAction.DeleteForGood })
        }
    }

    /** A passkey stands in for the password and the code; the last press is still needed. Without an authenticator app there is no code to type. */
    @Test fun aPasskeyStandsInForBoth() {
        val confirm = deleteConfirm.way as DeleteWay.Confirm
        show({ DeleteScreen(deleteConfirm.copy(way = confirm.copy(password = Secret(""), code = Secret(""), passkeyDone = true))) { asked += it } }) {
            assertTrue(!isOff("Delete account for good"))
        }
        show({ DeleteScreen(deleteConfirm.copy(way = confirm.copy(password = Secret(""), code = Secret(""), hasApp = false))) { asked += it } }) {
            assertTrue("${speech()}", isOff("Delete account for good") && !says("Six-digit code") && !says("Password"))
            stops().first { it.speech().firstOrNull()?.contains("passkey") == true }.press()
            assertEquals(listOf<Any>(DeleteAction.UsePasskey), asked)
        }
    }

    /** A second refusal without a busy moment does not kill the button: typing gives it back. Said once, the refusal. */
    @Test fun typingGivesTheButtonBack() {
        val confirm = deleteConfirm.way as DeleteWay.Confirm
        var state by mutableStateOf(deleteConfirm)
        show({ DeleteScreen(state) { asked += it } }) {
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            compose.runOnIdle { state = deleteConfirm.copy(way = confirm.copy(wrong = true)) }
            compose.waitForIdle()
            assertEquals("said once: ${speech()}", 1, stops().count { node -> node.speech().any { "That password did not work." in it } } + parts().count { it.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Error)?.contains("That password did not work.") == true })
            later()
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            // Refused again: nothing changes in the state, so this try is spent until something is typed.
            later()
            button("Delete account for good").fetchSemanticsNode().press()
            compose.waitForIdle()
            assertEquals(2, asked.count { it == DeleteAction.DeleteForGood })
            compose.runOnIdle { state = deleteConfirm.copy(way = confirm.copy(wrong = true, password = Secret(Cast.Secrets.password + "!"))) }
            compose.waitForIdle()
            later()
            assertTrue(button("Delete account for good").fetchSemanticsNode().press())
            compose.waitForIdle()
            assertEquals(3, asked.count { it == DeleteAction.DeleteForGood })
        }
    }
}

