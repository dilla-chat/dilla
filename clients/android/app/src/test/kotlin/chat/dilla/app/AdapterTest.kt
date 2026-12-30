package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** The generated records become the app's field for field, and every case of every enum the one of the same name. No library is loaded. */
class AdapterTest {
    private fun same(generated: Enum<*>, mine: Any) = assertEquals(generated.name.replace("_", "").lowercase(), mine.toString().lowercase())

    @Test fun everyPhaseAndConnectionIsTheOneOfItsName() {
        for (phase in chat.dilla.engine.Phase.entries) for (connection in chat.dilla.engine.Connection.entries) {
            val status = chat.dilla.engine.StatusView(phase, "E_X", connection, "u1", "ada").mine()
            same(phase, status.phase)
            same(connection, status.connection)
            assertEquals(listOf("E_X", "u1", "ada"), listOf(status.failure, status.userId, status.username))
        }
    }

    @Test fun homeAndItsChannels() {
        val badge = chat.dilla.engine.Badge(3u, 1u)
        for (kind in chat.dilla.engine.ChannelKind.entries) {
            val home = chat.dilla.engine.HomeView(true, listOf(chat.dilla.engine.ServerView("s1", "Dilla", badge, listOf(chat.dilla.engine.ChannelView("c1", "general", kind, "k1", 7u, true, badge)))), badge).mine()
            assertEquals(HomeView(true, listOf(ServerView("s1", "Dilla", Badge(3, 1), listOf(ChannelView("c1", "general", home.servers[0].channels[0].kind, "k1", 7, true, Badge(3, 1))))), Badge(3, 1)), home)
            same(kind, home.servers[0].channels[0].kind)
        }
    }

    @Test fun theMessagesAndTheirLastLines() {
        val ben = chat.dilla.engine.PersonView("p1", "Ben", "ben", false)
        for (kind in chat.dilla.engine.LineKind.entries) {
            val dms = chat.dilla.engine.DmsView(true, listOf(chat.dilla.engine.DmRowView("d1", false, "Ben", listOf(ben), chat.dilla.engine.LastLine(false, "Ben", "hi", 5, kind), chat.dilla.engine.Badge(0u, 0u)))).mine()
            same(kind, dms.rows[0].last!!.kind)
            assertEquals(PersonView("p1", "Ben", "ben", false), dms.rows[0].people.single())
        }
        for (state in chat.dilla.engine.MessageState.entries) for (reply in chat.dilla.engine.ReplyState.entries) for (group in chat.dilla.engine.GroupState.entries) {
            val message = chat.dilla.engine.MessageView("k1", "m1", 9u, ben, false, false, 100, "hello", state, null, true, true,
                chat.dilla.engine.ReplyView("m0", reply, ben, "before", true), listOf(chat.dilla.engine.ReactionView("👍", 2u, true)), true, false, chat.dilla.engine.Origin.Shared(ben), true, true)
            val view = chat.dilla.engine.ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), group, true,
                listOf(chat.dilla.engine.RowView.Day("d", 50), chat.dilla.engine.RowView.Message(message), chat.dilla.engine.RowView.HistoryGap("g", true)), "k1").mine()
            same(group, view.group)
            assertEquals(RowView.Day("d", 50), view.rows[0])
            val mine = (view.rows[1] as RowView.Message).message
            same(state, mine.state)
            same(reply, mine.reply!!.state)
            assertEquals(Origin.Shared(PersonView("p1", "Ben", "ben", false)), mine.origin)
            assertEquals(RowView.HistoryGap("g", true), view.rows[2])
            assertEquals(listOf(true, true, true), listOf(mine.removalUnchecked, mine.blocked, mine.reply!!.blocked))
            assertEquals(listOf<Any?>("k1", "m1", 9L, 100L, "hello", true, true, ReactionView("👍", 2, true), true), listOf(mine.key, mine.id, mine.seq, mine.atMs, mine.text, mine.edited, mine.startsGroup, mine.reactions.single(), mine.mentionsMe))
        }
    }

    @Test fun everyOrigin() {
        val ben = chat.dilla.engine.PersonView("p1", "Ben", "ben", false)
        fun of(origin: chat.dilla.engine.Origin) = chat.dilla.engine.ConversationView("c1", false, "g", null, null, emptyList(), chat.dilla.engine.GroupState.READY, false,
            listOf(chat.dilla.engine.RowView.Message(chat.dilla.engine.MessageView("k", "m", null, null, false, false, 0, "", chat.dilla.engine.MessageState.SENT, null, false, false, null, emptyList(), false, false, origin, false, false))), null)
            .mine().rows.filterIsInstance<RowView.Message>().single().message.origin
        assertEquals(listOf(Origin.Live, Origin.Archive, Origin.Shared(null)), listOf(of(chat.dilla.engine.Origin.Live), of(chat.dilla.engine.Origin.Archive), of(chat.dilla.engine.Origin.Shared(null))))
        assertEquals(Origin.Shared(PersonView("p1", "Ben", "ben", false)), of(chat.dilla.engine.Origin.Shared(ben)))
    }

    @Test fun aRefusalKeepsItsCodeAndSeconds() {
        val refusal = runCatching { refusing<Unit> { throw chat.dilla.engine.EngineException.Refused("E_RATE_LIMITED", 30u) } }.exceptionOrNull() as EngineException
        assertEquals("E_RATE_LIMITED" to 30L, refusal.code to refusal.seconds)
        val withText = runCatching { refusing<Unit> { throw chat.dilla.engine.EngineException.Refused("E_STORE(a database operation failed)", null) } }.exceptionOrNull() as EngineException
        assertEquals("only the code", "E_STORE", withText.code)
    }
}
