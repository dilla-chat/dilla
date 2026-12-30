package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performClick
import chat.dilla.components.SheetOver
import chat.dilla.model.Loadable
import chat.dilla.model.Presence
import chat.dilla.model.Trust
import chat.dilla.people.DmInfoAction
import chat.dilla.people.DmInfoScreen
import chat.dilla.people.DmInfoState
import chat.dilla.people.GroupTitle
import chat.dilla.people.HistorySharing
import chat.dilla.people.Member
import chat.dilla.people.MemberGroup
import chat.dilla.people.MembersAction
import chat.dilla.people.MembersScreen
import chat.dilla.people.MembersState
import chat.dilla.people.PeopleSheet
import chat.dilla.people.ProfileAction
import chat.dilla.people.ProfileOffer
import chat.dilla.people.ProfileState
import chat.dilla.people.Relation
import chat.dilla.people.StatusAction
import chat.dilla.people.StatusChoice
import chat.dilla.people.StatusSheet
import chat.dilla.people.StatusState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Members, a profile, one's own status, and a DM's info. */
class PeopleTest : OnPhone(people) {
    private val sent = mutableListOf<Any>()
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private var shownMembers by mutableStateOf(members)
    private fun members(state: MembersState, test: () -> Unit) {
        sent.clear()
        shownMembers = state
        show({ MembersScreen(shownMembers) { sent += it } }, test = test)
    }
    private fun profile(profile: ProfileState, test: () -> Unit) = members(members.copy(sheet = PeopleSheet.Profile(profile)), test)

    @Test fun everyGroupSaysHowManyAreInIt() = members(members) {
        assertEquals(listOf("Officers · 1", "online · 3", "offline · 2", "bots · 1"), speech().filter { it.matches(Regex(".+ · \\d+")) })
        assertTrue("${speech()}", says("Mira · owner · online · @mira") && says("Ada · online · @ada · you") && says("Rota Bot · bot"))
    }
    /** Of whom nobody knows how they are: at the end, under no heading, and not counted as offline. */
    @Test fun whoIsNotKnownStandsAtTheEndUnderNoHeading() = members(members.copy(groups = Loadable.Ready((members.groups as Loadable.Ready).value + MemberGroup(GroupTitle.Unknown, listOf(Member(Cast.tor.person(Presence.Unknown))))))) {
        val said = speech().filter { it.isNotBlank() }
        assertEquals("$said", listOf("Rota Bot · bot", "Tor · @tor"), said.takeLast(2))
        assertEquals("$said", listOf("Officers · 1", "online · 3", "offline · 2", "bots · 1"), said.filter { it.matches(Regex(".+ · \\d+")) })
    }
    @Test fun aTapOnSomebodyOpensTheirProfile() = members(members) {
        button("Björn").performClick()
        assertEquals(listOf<Any>(MembersAction.Open(bjornsProfile.person.id)), sent)
    }
    @Test fun whileTheyLoadTheListSaysSo() = members(members.copy(groups = Loadable.Loading)) { assertTrue("${speech()}", says("Loading members…")) }
    @Test fun aListThatDidNotComeCanBeAskedForAgain() = members(members.copy(groups = Loadable.Failed)) {
        button("Try again").performClick()
        assertEquals(listOf<Any>(MembersAction.TryAgain), sent)
    }

    @Test fun aProfileOffersWhatItsBoardHas() = profile(bjornsProfile) {
        for (it in listOf("Björn", "Keeper of the bridge key. Loses it weekly.", "Raider", "Keys", "Snacks", "+7", "Message", "Call", "Mute", "Safety number", "First seen here — not verified", "Report a message…", "You choose one of Björn’s messages.", "Block")) assertTrue("$it in ${speech()}", says(it))
        for ((button, action) in listOf("Message" to ProfileAction.Message(bjornsProfile.person.id), "Mute" to ProfileAction.Mute(bjornsProfile.person.id, true), "Block" to ProfileAction.Block(bjornsProfile.person.id))) {
            sent.clear()
            button(button).performClick()
            assertEquals(listOf<Any>(MembersAction.OnProfile(action)), sent)
        }
    }
    @Test fun yourOwnProfileOffersNoBlock() {
        val you = ProfileState(Cast.ada.person(), Cast.midgard.name, trust = null, relation = Relation.You, muted = false)
        assertEquals(emptyList<ProfileOffer>(), you.offers)
        // Not even a safety number: there is none of oneself.
        profile(you) { assertTrue("${speech()}", listOf("Message", "Call", "Mute", "Safety number", "Report a message…", "Block").none { word -> speech().any { it == word || it.startsWith("$word ·") } }) }
    }
    @Test fun whoIsBlockedCanBeUnblockedThere() = profile(bjornsProfile.copy(relation = Relation.Blocked)) { assertTrue("${speech()}", says("Unblock") && speech().none { it == "Block" }) }
    @Test fun whoHasLeftCanOnlyBeBlocked() = profile(bjornsProfile.copy(relation = Relation.Left, roles = emptyList(), moreRoles = 0)) {
        assertTrue("${speech()}", says("no longer in Midgard Crew · @bjorn") && says("Block") && listOf("Message", "Call", "Mute", "Safety number").none { word -> speech().any { it == word } })
    }
    @Test fun withoutABioTheLineIsLeftOut() = profile(bjornsProfile.copy(bio = null)) {
        val said = speech().filter { it.isNotBlank() }
        assertEquals("$said", "Raider", said[said.indexOf("Björn · idle · @bjorn") + 1])
    }
    /** A bot answers no call, and has no status. */
    @Test fun aBotIsSaidToBeOne() = profile(ProfileState(Cast.rota.person(), Cast.midgard.name, trust = null, relation = Relation.Bot, muted = false)) {
        assertTrue("${speech()}", says("Rota Bot") && says("bot") && !says("online ·") && listOf("Call", "Mute").none { word -> speech().any { it == word } } && says("Message"))
    }
    /** What the engine does not know is not shown as something it knows: no status, and no state of a safety number. */
    @Test fun whatIsNotKnownIsNeitherDrawnNorSaid() {
        profile(bjornsProfile.copy(person = bjornsProfile.person.copy(presence = Presence.Unknown), trust = null)) {
            assertTrue("${speech()}", says("@bjorn") && listOf("offline", "online", "idle", "First seen", "Not compared", "Verified").none { says(it) } && speech().any { it == "Safety number" })
        }
        show({ DmInfoScreen(DmInfoState(idOf("dm-tor"), Cast.tor.person(Presence.Unknown), trust = null)) {} }) {
            assertTrue("${speech()}", speech().any { it == "Tor · @tor" } && listOf("offline", "Not compared", "First seen").none { says(it) } && speech().any { it == "Safety number" })
        }
    }
    /** Where there is no DM with them, there is nothing to mute. */
    @Test fun withoutADmThereIsNoMute() = profile(bjornsProfile.copy(muted = null)) { assertTrue("${speech()}", speech().none { it == "Mute" } && says("Call")) }

    @Test fun aStatusThatWasNotKeptSaysSoAndTheOldStays() {
        var state by mutableStateOf(StatusState(StatusChoice.Online))
        val asked = mutableListOf<StatusAction>()
        show({ SheetOver({ StatusSheet(state) { asked += it } }) {} }) {
            assertTrue("${speech()}", says("No notification reaches this phone") && says("You look offline to others."))
            button("do not disturb").performClick()
            assertEquals(listOf<StatusAction>(StatusAction.Choose(StatusChoice.DoNotDisturb)), asked)
            compose.runOnIdle { state = StatusState(StatusChoice.Online, failed = true) }
            compose.waitForIdle()
            assertTrue("${speech()}", says("Could not change your status. Try again."))
            assertTrue("the old one stays ticked", stops().single { it.speech().firstOrNull() == "online" }.config.getOrNull(SemanticsProperties.Selected) == true)
        }
    }

    @Test fun theHistorySwitchSaysWhoHasNotTurnedItOn() {
        val asked = mutableListOf<DmInfoAction>()
        var state by mutableStateOf(miraInfo)
        show({ DmInfoScreen(state) { asked += it } }) {
            assertTrue("${speech()}", says("On for you. Not yet for Mira. History is shared only if everyone here turns this on.") && says("“feeding the troll”") && says("To report something, press and hold the message."))
            compose.runOnIdle { state = miraInfo.copy(history = HistorySharing.OnForEveryone) }
            compose.waitForIdle()
            assertTrue("${speech()}", !says("Not yet") && says("History is shared only if everyone here turns this on."))
            button("Block").performClick()
            assertEquals(listOf<DmInfoAction>(DmInfoAction.Block), asked)
        }
    }
    @Test fun whatIsSharedByNobodyIsOff() = show({ DmInfoScreen(DmInfoState(idOf("dm-lin"), Cast.lin.person(Presence.Offline), Trust.NotCompared)) {} }) {
        assertTrue("${speech()}", says("Notify · default") && says("Not compared yet") && !says("Not yet for"))
    }
}
