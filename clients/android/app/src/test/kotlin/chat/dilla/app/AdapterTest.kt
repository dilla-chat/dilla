package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** The generated records become the app's field for field, and every case of every enum the one of the same name. No library is loaded. */
class AdapterTest {
    private fun same(generated: Enum<*>, mine: Any) = assertEquals(generated.name.replace("_", "").lowercase(), mine.toString().lowercase())

    private fun engineSpan(text: String, strong: Boolean = false, em: Boolean = false, strike: Boolean = false, code: Boolean = false, muted: Boolean = false, spoiler: UInt? = null,
        link: String? = null, shown: String? = null, mention: chat.dilla.engine.MentionView? = null, emoji: chat.dilla.engine.EmojiView? = null) =
        chat.dilla.engine.SpanView(text, strong, em, strike, code, muted, spoiler, link, shown, mention, emoji)
    private fun span(text: String, strong: Boolean = false, em: Boolean = false, strike: Boolean = false, code: Boolean = false, muted: Boolean = false, spoiler: Int? = null,
        link: String? = null, shown: String? = null, mention: MentionView? = null, emoji: EmojiView? = null) = SpanView(text, strong, em, strike, code, muted, spoiler, link, shown, mention, emoji)
    /** Every block and every kind of run the engine has, each once. */
    private val engineBody = listOf(
        chat.dilla.engine.BlockView.Text(listOf(engineSpan("hello "), engineSpan("you", spoiler = 0u), engineSpan("b", strong = true, em = true, strike = true), engineSpan("x", code = true),
            engineSpan("git.example/a", link = "https://git.example/a", shown = "git.example/a"), engineSpan(" (git.example)", muted = true),
            engineSpan("@Ben", mention = chat.dilla.engine.MentionView.Person("p1", false)), engineSpan("@everyone", mention = chat.dilla.engine.MentionView.Everyone(true)),
            engineSpan("@here", mention = chat.dilla.engine.MentionView.Here(false)), engineSpan("@12345678", mention = chat.dilla.engine.MentionView.Unknown),
            engineSpan("#unknown", mention = chat.dilla.engine.MentionView.Channel(null)), engineSpan(":wave:", emoji = chat.dilla.engine.EmojiView("wave", "e1")))),
        chat.dilla.engine.BlockView.Code("fn main() {}", "rust"),
        chat.dilla.engine.BlockView.Quote(listOf(engineSpan("said"))),
        chat.dilla.engine.BlockView.Heading(2u, listOf(engineSpan("Plan"))),
        chat.dilla.engine.BlockView.ListBlock(true, 3u, listOf(chat.dilla.engine.ListItemView(listOf(engineSpan("one")),
            chat.dilla.engine.NestedListView(false, 1u, listOf(chat.dilla.engine.CellView(listOf(engineSpan("inner")))))))),
        chat.dilla.engine.BlockView.Table(listOf(chat.dilla.engine.CellView(listOf(engineSpan("a")))), listOf(chat.dilla.engine.TableRowView(listOf(chat.dilla.engine.CellView(listOf(engineSpan("1"))))))),
    )
    private val body = listOf(
        BlockView.Text(listOf(span("hello "), span("you", spoiler = 0), span("b", strong = true, em = true, strike = true), span("x", code = true),
            span("git.example/a", link = "https://git.example/a", shown = "git.example/a"), span(" (git.example)", muted = true),
            span("@Ben", mention = MentionView.Person("p1", false)), span("@everyone", mention = MentionView.Everyone(true)), span("@here", mention = MentionView.Here(false)),
            span("@12345678", mention = MentionView.Unknown), span("#unknown", mention = MentionView.Channel(null)), span(":wave:", emoji = EmojiView("wave", "e1")))),
        BlockView.Code("fn main() {}", "rust"),
        BlockView.Quote(listOf(span("said"))),
        BlockView.Heading(2, listOf(span("Plan"))),
        BlockView.ListBlock(true, 3, listOf(ListItemView(listOf(span("one")), NestedListView(false, 1, listOf(listOf(span("inner"))))))),
        BlockView.Table(listOf(listOf(span("a"))), listOf(listOf(listOf(span("1"))))),
    )

    @Test fun everyPhaseAndConnectionIsTheOneOfItsName() {
        for (phase in chat.dilla.engine.Phase.entries) for (connection in chat.dilla.engine.Connection.entries) {
            val status = chat.dilla.engine.StatusView(phase, "E_X", connection, "u1", "ada", chat.dilla.engine.RestoreView(chat.dilla.engine.RestorePhase.NONE, 0u, 0u, 0u)).mine()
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
            val dms = chat.dilla.engine.DmsView(true, listOf(chat.dilla.engine.DmRowView("d1", false, "Ben", listOf(ben), chat.dilla.engine.LastLine(false, "Ben", "hi", 5, kind, chat.dilla.engine.DayHint.TODAY), chat.dilla.engine.Badge(0u, 0u)))).mine()
            same(kind, dms.rows[0].last!!.kind)
            assertEquals(PersonView("p1", "Ben", "ben", false), dms.rows[0].people.single())
        }
        for (state in chat.dilla.engine.MessageState.entries) for (reply in chat.dilla.engine.ReplyState.entries) for (earlier in chat.dilla.engine.Earlier.entries) {
            val message = chat.dilla.engine.MessageView("k1", "m1", 9u, ben, false, false, 100, "hello ||you||",
                listOf(chat.dilla.engine.TextSpan.Plain("hello "), chat.dilla.engine.TextSpan.Spoiler("you")), engineBody, state, null, true, true,
                chat.dilla.engine.ReplyView("m0", reply, ben, "before", true, true), listOf(chat.dilla.engine.ReactionView("👍", 2u, true)), true, false, chat.dilla.engine.Origin.Shared(ben), ben, true, true)
            val view = chat.dilla.engine.ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), chat.dilla.engine.ConversationState.Ready, earlier, true,
                listOf(chat.dilla.engine.RowView.Day("d", 50), chat.dilla.engine.RowView.Message(message), chat.dilla.engine.RowView.HistoryGap("g", true)), "k1").mine()
            same(earlier, view.earlier)
            assertEquals(RowView.Day("d", 50), view.rows[0])
            val mine = (view.rows[1] as RowView.Message).message
            same(state, mine.state)
            same(reply, mine.reply!!.state)
            assertEquals(body, mine.body)
            assertEquals(Origin.Shared(PersonView("p1", "Ben", "ben", false)), mine.origin)
            assertEquals(PersonView("p1", "Ben", "ben", false), mine.sharedBelow)
            assertEquals(RowView.HistoryGap("g", true), view.rows[2])
            assertEquals(listOf(true, true, true, true), listOf(mine.removalUnchecked, mine.blocked, mine.reply!!.blocked, mine.reply!!.mine))
            assertEquals(listOf<Any?>("k1", "m1", 9L, 100L, "hello ||you||", true, true, ReactionView("👍", 2, true), true), listOf(mine.key, mine.id, mine.seq, mine.atMs, mine.text, mine.edited, mine.startsGroup, mine.reactions.single(), mine.mentionsMe))
        }
    }

    @Test fun everyStateOfAPageAndEveryDayOfALastLine() {
        fun of(state: chat.dilla.engine.ConversationState) = chat.dilla.engine.ConversationView("c1", false, "g", null, null, emptyList(), state, chat.dilla.engine.Earlier.IDLE, false, emptyList(), null).mine().state
        assertEquals(
            listOf(PageState.Ready, PageState.Joining, PageState.NotAMember(true), PageState.Unsupported, PageState.Failed(FailReason.Open, "E_STORE", true)),
            listOf(of(chat.dilla.engine.ConversationState.Ready), of(chat.dilla.engine.ConversationState.Joining), of(chat.dilla.engine.ConversationState.NotAMember(true)),
                of(chat.dilla.engine.ConversationState.Unsupported), of(chat.dilla.engine.ConversationState.Failed(chat.dilla.engine.FailReason.OPEN, "E_STORE(a database operation failed)", true))),
        )
        for (reason in chat.dilla.engine.FailReason.entries) same(reason, (of(chat.dilla.engine.ConversationState.Failed(reason, "E_X", false)) as PageState.Failed).reason)
        for (day in chat.dilla.engine.DayHint.entries) {
            val line = chat.dilla.engine.DmsView(true, listOf(chat.dilla.engine.DmRowView("d1", false, "Ben", emptyList(), chat.dilla.engine.LastLine(false, "Ben", "hi", 5, chat.dilla.engine.LineKind.TEXT, day), chat.dilla.engine.Badge(0u, 0u)))).mine().rows[0].last!!
            same(day, line.day)
        }
    }

    @Test fun everyOrigin() {
        val ben = chat.dilla.engine.PersonView("p1", "Ben", "ben", false)
        fun of(origin: chat.dilla.engine.Origin) = chat.dilla.engine.ConversationView("c1", false, "g", null, null, emptyList(), chat.dilla.engine.ConversationState.Ready, chat.dilla.engine.Earlier.IDLE, false,
            listOf(chat.dilla.engine.RowView.Message(chat.dilla.engine.MessageView("k", "m", null, null, false, false, 0, "", emptyList(), emptyList(), chat.dilla.engine.MessageState.SENT, null, false, false, null, emptyList(), false, false, origin, null, false, false))), null)
            .mine().rows.filterIsInstance<RowView.Message>().single().message.origin
        assertEquals(listOf(Origin.Live, Origin.Archive, Origin.Shared(null)), listOf(of(chat.dilla.engine.Origin.Live), of(chat.dilla.engine.Origin.Archive), of(chat.dilla.engine.Origin.Shared(null))))
        assertEquals(Origin.Shared(PersonView("p1", "Ben", "ben", false)), of(chat.dilla.engine.Origin.Shared(ben)))
    }

    @Test fun theRestoreOfTheHistory() {
        for (phase in chat.dilla.engine.RestorePhase.entries) {
            val restore = chat.dilla.engine.StatusView(chat.dilla.engine.Phase.READY, null, chat.dilla.engine.Connection.ONLINE, null, "ada", chat.dilla.engine.RestoreView(phase, 3u, 10u, 2u)).mine().restore
            same(phase, restore.phase)
            assertEquals(listOf(3, 10, 2), listOf(restore.done, restore.total, restore.gaps))
        }
    }

    @Test fun aRefusalKeepsItsCodeAndSeconds() {
        val refusal = runCatching { refusing<Unit> { throw chat.dilla.engine.EngineException.Refused("E_RATE_LIMITED", 30u) } }.exceptionOrNull() as EngineException
        assertEquals("E_RATE_LIMITED" to 30L, refusal.code to refusal.seconds)
        val withText = runCatching { refusing<Unit> { throw chat.dilla.engine.EngineException.Refused("E_STORE(a database operation failed)", null) } }.exceptionOrNull() as EngineException
        assertEquals("only the code", "E_STORE", withText.code)
    }
}
