package chat.dilla.app

import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.Older
import chat.dilla.conversation.Place
import chat.dilla.conversation.WhyFailed
import chat.dilla.home.DmPreview
import chat.dilla.home.DmsAction
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeTab
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Host
import chat.dilla.model.RemoteId
import chat.dilla.model.Link
import chat.dilla.model.Item
import chat.dilla.model.Block
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldState
import chat.dilla.model.Loadable
import chat.dilla.model.Mark
import chat.dilla.model.Progress
import chat.dilla.model.MessageBody
import chat.dilla.model.Opened
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageMark
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.Written
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ListModelsTest {
    private val engine = FakeEngine()
    private val client = engine.client
    private val session = started(engine)
    private val nav = Navigator(Page.Home)
    private fun TestScope.io() = StandardTestDispatcher(testScheduler)
    @After fun end() = session.stop()

    private fun channel(id: String, name: String, kind: ChannelKind = ChannelKind.Text, parent: String? = null, position: Int = 0, unread: Int = 0, mentions: Int = 0) =
        ChannelView(id, name, kind, parent, position, isPrivate = false, Badge(unread, mentions))
    private val dilla = ServerView("s1", "Dilla", Badge(0, 0), listOf(
        channel("c3", "voice", ChannelKind.Voice, parent = "k1", position = 3),
        channel("c1", "general", position = 1, unread = 3),
        channel("k1", "Talk", ChannelKind.Category, position = 2),
        channel("c2", "news", parent = "k1", position = 4, mentions = 1),
        channel("c4", "quiet", parent = "k1", position = 5),
    ))
    private fun names(rows: HomeRows) = (rows as HomeRows.Ready).rows.map {
        when (it) { is HomeRow.Channel -> it.name; is HomeRow.Voice -> "voice:" + it.name; is HomeRow.Category -> "category:${it.name} ${it.shown}/${it.total}"; else -> "other" }
    }

    @Test fun homeShowsNoNumberBeforeTheListWasRead() = runTest {
        client.homeView = HomeView(loaded = false, listOf(dilla), Badge(1, 0))
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(HomeRows.Loading, home.state.value.rows)
        assertNull(home.state.value.server)
    }

    @Test fun homeListsTheChannelsByCategoryAndPosition() = runTest {
        client.homeView = HomeView(loaded = true, listOf(dilla, ServerView("s2", "Other", Badge(5, 2), emptyList())), Badge(4, 0))
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf("general", "category:Talk 3/3", "voice:voice", "news", "quiet"), names(home.state.value.rows))
        assertEquals("Dilla", home.state.value.server?.name)
        assertEquals(2, home.state.value.server?.mentionsElsewhere)
        assertEquals(Mark.New(4), home.state.value.tabs.messages)
        val rows = (home.state.value.rows as HomeRows.Ready).rows
        assertEquals(Mark.New(3), (rows[0] as HomeRow.Channel).mark)
        assertEquals(Mark.Mention(1), (rows[3] as HomeRow.Channel).mark)
        home.send(HomeAction.ToggleCategory(rows[1].id))
        assertEquals(listOf("general", "category:Talk 1/3", "news"), names(home.state.value.rows))
        home.send(HomeAction.OpenServer(rows[0].id.copy(id = "s2")))
        assertEquals("Other", home.state.value.server?.name)
    }

    @Test fun homeReadsAnewWithEveryChange() = runTest {
        client.homeView = HomeView(loaded = true, emptyList(), Badge(0, 0))
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertTrue(home.state.value.rows is HomeRows.NoServer)
        client.homeView = HomeView(loaded = true, listOf(dilla), Badge(0, 0))
        client.status = client.status.copy(connection = Connection.Offline)
        aChange()
        assertEquals("Dilla", home.state.value.server?.name)
        assertEquals(ConnectionLine.Offline, home.state.value.connection)
    }

    @Test fun anAccountThatIsGoneLeadsToStart() = runTest {
        client.status = client.status.copy(phase = Phase.Revoked)
        HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf(Page.Start), nav.stack.value)
        assertNull(session.instance)
    }

    @Test fun aRevocationWhileTheMessagesAreOpenLeadsToStartAndShowsNothing() = runTest {
        client.dmsView = DmsView(loaded = true, listOf(DmRowView("d1", false, "Ben", listOf(person("p1", "Ben")), null, Badge(0, 0))))
        nav.reset(Page.Dms)
        val dms = DmsModel(session, FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertTrue(dms.state.value.rows is Loadable.Ready)
        val before = dms.state.value
        client.status = client.status.copy(phase = Phase.Revoked)
        client.dmsView = DmsView(loaded = true, emptyList())
        aChange()
        assertEquals(listOf(Page.Start), nav.stack.value)
        assertEquals("nothing more is shown", before, dms.state.value)
        assertNull(session.instance)
    }

    @Test fun aSignedOutPhoneShowsNoConversation() = runTest {
        client.status = client.status.copy(phase = Phase.NoAccount)
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, listOf(RowView.Message(message("m1"))), null)
        nav.go(Page.Conversation("c1"))
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf(Page.Start), nav.stack.value)
        assertEquals(Content.Loading(slow = false), model.state.value.content)
        assertNull(session.instance)
    }

    @Test fun homeOpensATextChannelAndTheMessagesTab() = runTest {
        client.homeView = HomeView(loaded = true, listOf(dilla), Badge(0, 0))
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        val row = (home.state.value.rows as HomeRows.Ready).rows.first()
        home.send(HomeAction.OpenChannel(row.id))
        assertEquals(Page.Conversation("c1"), nav.top)
        nav.back()
        home.send(HomeAction.Tab(HomeTab.Messages))
        assertEquals(listOf(Page.Dms), nav.stack.value)
    }

    private fun person(id: String, name: String) = PersonView(id, name, name.lowercase(), isBot = false)

    @Test fun dmsSayWhoWroteLastAndWhat() = runTest {
        client.dmsView = DmsView(loaded = true, listOf(
            DmRowView("d1", false, "Ben Okafor", listOf(person("p1", "Ben Okafor")), LastLine(true, "Ada", "see you", 5, LineKind.Text, DayHint.Older), Badge(0, 0)),
            DmRowView("d2", false, "Cleo", listOf(person("p2", "Cleo")), LastLine(false, "Cleo", "", 6, LineKind.Picture), Badge(2, 0)),
            DmRowView("d3", true, "Ben, Cleo", listOf(person("p1", "Ben"), person("p2", "Cleo")), LastLine(false, "Cleo", "hi", 7, LineKind.Text), Badge(0, 0)),
            DmRowView("d4", false, "Dan", listOf(person("p3", "Dan")), null, Badge(0, 0)),
            DmRowView("d5", false, "Eve", listOf(person("p4", "Eve")), LastLine(false, "Eve", "", 8, LineKind.Blocked), Badge(0, 0)),
            DmRowView("d6", true, "Eve, Ben", listOf(person("p4", "Eve")), LastLine(false, "Eve", "", 9, LineKind.Blocked), Badge(0, 0)),
        ))
        val dms = DmsModel(session, FakeTexts, nav, backgroundScope, io())
        runCurrent()
        val rows = (dms.state.value.rows as Loadable.Ready).value
        assertTrue(rows[0].preview is DmPreview.FromYou)
        assertEquals(DmPreview.FromThem(Excerpt.Holds(Enclosed.Picture)), rows[1].preview)
        assertEquals("Cleo", (rows[2].preview as DmPreview.FromMember).name)
        assertEquals(DmPreview.NoMessages, rows[3].preview)
        assertEquals("of a blocked person nothing is shown", DmPreview.FromThem(Excerpt.Blocked), rows[4].preview)
        assertEquals("not even the name, in a group", DmPreview.FromThem(Excerpt.Blocked), rows[5].preview)
        assertEquals(Mark.New(2), rows[1].mark)
        assertEquals("a week-old message is said by its date, as the engine says which day it was", "Older 5", rows[0].time)
        assertEquals("the phone's offset goes to the engine", 60, client.dmsOffset)
        assertEquals("BO", rows[0].people.single().initials)
        dms.send(DmsAction.Open(rows[1].id))
        assertEquals(Page.Conversation("d2"), nav.top)
    }

    private fun message(key: String, own: Boolean = false, state: MessageState = MessageState.Sent, reply: ReplyView? = null, edited: Boolean = false) =
        MessageView(key, key, 1, person(if (own) "me" else "p1", if (own) "Ada" else "Ben"), own, own, 100, "text $key", listOf(BlockView.Text(listOf(SpanView("text $key")))), state, null, edited, startsGroup = true, reply, emptyList(), false, false)

    @Test fun aConversationHasItsDaysItsNewLineAndItsMarks() = runTest {
        client.conversations["c1"] = ConversationView(
            "c1", isDm = false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.Idle, joinedLater = true,
            listOf(
                RowView.Day("day1", 1000), RowView.Message(message("m1")), RowView.Day("day2", 2000), RowView.Message(message("m2", reply = ReplyView("m1", ReplyState.There, person("p1", "Ben"), "text m1"))),
                RowView.Message(message("m3", own = true, state = MessageState.Sending)), RowView.Message(message("m4", own = true, state = MessageState.Failed, edited = true)),
                RowView.Message(message("m5", state = MessageState.Deleted)),
            ),
            newFromKey = "m2",
        )
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals("open c1", client.calls.first())
        val content = model.state.value.content as Content.Rows
        assertEquals(Older.Offered, content.older)
        val kinds = content.rows.map { row ->
            when (row) {
                is ConversationRow.Day -> "day ${row.day}"
                ConversationRow.New -> "new"
                is ConversationRow.Message -> row.message.id + row.message.marks.joinToString("") { " $it" }
                else -> "other"
            }
        }
        assertEquals(listOf("day d1000", "m1", "day d2000", "new", "m2", "m3 Sending", "m4 NotSent Edited", "m5"), kinds)
        val rows = content.rows.filterIsInstance<ConversationRow.Message>().map { it.message }
        assertEquals("Ben", (rows[1].replyTo as ReplyLine.To).author)
        assertFalse("another's message", (rows[1].replyTo as ReplyLine.To).mine)
        assertTrue(rows[4].body is MessageBody.Deleted)
        assertEquals("t100", rows[0].time)
        assertEquals(Place.Channel("general", "Dilla", null), model.state.value.place)
        model.leave()
        runCurrent()
        assertEquals("close c1", client.calls.last())
    }

    @Test fun whereMessagesCameFromIsShown() = runTest {
        val ben = person("p1", "Ben")
        fun from(key: String, origin: Origin) = RowView.Message(message(key).copy(origin = origin))
        client.conversations["c1"] = ConversationView(
            "c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true,
            listOf(RowView.HistoryGap("g1", unchecked = false), from("m1", Origin.Shared(ben)), RowView.Message(message("m2").copy(origin = Origin.Shared(ben), sharedBelow = ben)), RowView.HistoryGap("g2", unchecked = true),
                from("m3", Origin.Archive), from("m4", Origin.Live)),
            null,
        )
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        val kinds = (model.state.value.content as Content.Rows).rows.map { row ->
            when (row) {
                is ConversationRow.Gap -> "gap ${row.why}"
                is ConversationRow.SharedBy -> "shared by ${row.name}"
                is ConversationRow.Message -> row.message.id + row.message.marks.joinToString("") { " $it" }
                else -> "other"
            }
        }
        // Round 5: one line under the run, where the engine says (sharedBelow).
        assertEquals(listOf("gap NotShared", "m1 SharedBy(3)", "m2 SharedBy(3)", "shared by Ben", "gap Unchecked", "m3 FromArchive", "m4"), kinds)
    }

    @Test fun aBlockedPersonsMessageShowsNothingOfItsText() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true,
            listOf(
                RowView.Message(message("m1").copy(blocked = true)), RowView.Message(message("m2", state = MessageState.Deleted).copy(removalUnchecked = true)),
                RowView.Message(message("m3", reply = ReplyView("m1", ReplyState.There, person("p1", "Ben"), "", blocked = true))),
            ), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        val rows = (model.state.value.content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().map { it.message }
        assertEquals(MessageBody.Blocked(shown = null), rows[0].body)
        assertEquals(MessageBody.Deleted(isChecked = false), rows[1].body)
        assertTrue("nothing of a blocked person's words can be copied", rows[0].actions.isEmpty())
        assertEquals("a blocked row carries no name", "", rows[0].author.name)
        assertEquals("nor a quote of a blocked person", ReplyLine.To("", Excerpt.Blocked), rows[2].replyTo)
    }

    @Test fun whatIsRefusedComesBackToTheField() = runTest {
        client.conversations["d1"] = ConversationView("d1", true, "Ben", null, null, listOf(person("p1", "Ben")), PageState.Ready, Earlier.NoMore, true, emptyList(), null)
        val model = ConversationModel(session, "d1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertTrue(model.state.value.place is Place.Dm)
        assertEquals("the header names the handle, as the iPhone", "@${client.conversations.getValue("d1").people.single().handle}", (model.state.value.place as Place.Dm).about)
        assertEquals("connecting is caught up on, as the iPhone", ConnectionLine.CatchingUp, connectionOf(Connection.Connecting))
        model.send(ConversationAction.Field(FieldAction.Send(Written("hi Ben", 6))))
        runCurrent()
        assertEquals(listOf("d1 hi Ben"), client.sent)
        assertEquals(emptyList<Any>(), (model.state.value.field as FieldState.Open).returned)
        client.sendFails = "E_TOO_LONG"
        model.send(ConversationAction.Field(FieldAction.Send(Written("again", 5))))
        runCurrent()
        assertEquals(listOf("again"), (model.state.value.field as FieldState.Open).returned.map { it.text })
    }

    @Test fun aGroupThatDoesNotLetInClosesTheField() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.NotAMember(rejoin = false), Earlier.NoMore, true, emptyList(), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals(FieldState.Closed(FieldClosed.WaitsToBeLetIn), model.state.value.field)
    }

    /** Until the session has told the pages of one more change, and the test's coroutines have read it. */
    /**
     * One more change of the client, and the page's reading of it: the session's thread hands the change to the test's dispatcher, so the test runs
     * that dispatcher until the page has read the client again (the status is read first), five seconds at most, and then what the reading started.
     */
    private fun TestScope.aChange() {
        val reads = client.statusReads.get()
        val before = session.changes.value
        client.changed = true
        waitFor { session.changes.value > before }
        val until = System.currentTimeMillis() + 5000
        while (client.statusReads.get() == reads) {
            check(System.currentTimeMillis() < until) { "the page did not read the change within 5 s" }
            runCurrent()
            Thread.yield()
        }
        runCurrent()
    }

    @Test fun olderPagesAreTheEnginesAndReadingGoesToIt() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.Idle, true, emptyList(), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals(Older.Offered, (model.state.value.content as Content.Rows).older)
        client.earlierFails = "E_TIMEOUT"
        model.send(ConversationAction.LoadOlder)
        runCurrent()
        aChange()
        assertEquals(Older.Failed, (model.state.value.content as Content.Rows).older)
        client.earlierFails = null
        model.send(ConversationAction.LoadOlder)
        runCurrent()
        aChange()
        assertEquals(Older.Offered, (model.state.value.content as Content.Rows).older)
        client.conversations["c1"] = client.conversations.getValue("c1").copy(earlier = Earlier.NoMore)
        aChange()
        assertEquals(Older.None, (model.state.value.content as Content.Rows).older)
        model.send(ConversationAction.AtNewest(true))
        model.send(ConversationAction.AtNewest(false))
        runCurrent()
        assertEquals(listOf("open c1", "loadEarlier c1", "loadEarlier c1", "markRead c1"), client.calls)
    }

    /** "Copy text" copies the message's text; "copy" of a code block its code alone, as it is drawn. Of a blocked message nothing. */
    @Test fun whatIsCopiedGoesToTheClipboard() = runTest {
        val code = "fn retry() {\n    None\n}"
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, listOf(
            RowView.Message(message("m1").copy(text = "look:\n```rust\n$code\n```", body = listOf(BlockView.Text(listOf(SpanView("look:"))), BlockView.Code(code, "rust")))),
            RowView.Message(message("m2").copy(text = "hidden words", blocked = true)),
        ), null)
        val copied = mutableListOf<String>()
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io(), clipboard = { copied += it })
        runCurrent()
        model.send(ConversationAction.Act("m1", MessageAction.Do(MessageActionKind.CopyText)))
        model.send(ConversationAction.Act("m1", MessageAction.CopyCode(1)))
        model.send(ConversationAction.Act("m1", MessageAction.CopyCode(0)))
        model.send(ConversationAction.Act("m2", MessageAction.Do(MessageActionKind.CopyText)))
        model.send(ConversationAction.Act("gone", MessageAction.Do(MessageActionKind.CopyText)))
        runCurrent()
        // The engine is asked for the text, so the code, copied at once, may come first.
        assertEquals("the engine's text, and the code alone", listOf(code, "look:\n$code"), copied.sortedBy { it.length })
    }

    /** A run that is both a link and a mention is drawn as the link, as the desktop draws a named link's words and as the iPhone does. */
    @Test fun aLinkThatNamesSomebodyIsTheLink() {
        val host = checkNotNull(Host.of("chat.example.org"))
        val spans = bodyOf(host, listOf(BlockView.Text(listOf(SpanView("@Ben", link = "https://x.example/", mention = MentionView.Person("p1", false)))))).spans
        assertEquals(listOf(Span.Link(checkNotNull(Link.of("https://x.example/")), "@Ben")), spans)
    }

    /** "Copy text" copies what the engine says (copyText): a spoiler the person has not opened is not copied, an opened one is. */
    @Test fun anUnopenedSpoilerIsNotCopied() = runTest {
        val body = listOf(BlockView.Text(listOf(SpanView("it was "), SpanView("the butler", spoiler = 0), SpanView(" and "), SpanView("the cook", spoiler = 1))))
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, listOf(
            RowView.Message(message("m1").copy(text = "it was ||the butler|| and ||the cook||", body = body)),
        ), null)
        val copied = mutableListOf<String>()
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io(), clipboard = { copied += it })
        runCurrent()
        model.send(ConversationAction.Act("m1", MessageAction.Do(MessageActionKind.CopyText)))
        runCurrent()
        // The cook's part is the fourth of the message's spans; opening it opens spoiler 1.
        model.send(ConversationAction.Act("m1", MessageAction.ShowHidden(3)))
        model.send(ConversationAction.Act("m1", MessageAction.Do(MessageActionKind.CopyText)))
        runCurrent()
        assertEquals(listOf("it was ||spoiler|| and ||spoiler||", "it was ||spoiler|| and ||the cook||"), copied)
        assertTrue("${client.calls}", "copyText c1 m1 [1]" in client.calls)
    }

    /**
     * What a person opened stays open while the page does, through every reading of it: a spoiler, a blocked author's words, the reactions.
     * Once a message is edited, the places opened in its text close again, of that message only.
     */
    @Test fun whatWasOpenedStaysOpenUntilTheMessageChanges() = runTest {
        fun spoiled(key: String, words: String) = message(key).copy(text = "x ||$words||", body = listOf(BlockView.Text(listOf(SpanView("x "), SpanView(words, spoiler = 0)))))
        fun view(vararg rows: MessageView) = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, rows.map { RowView.Message(it) }, null)
        client.conversations["c1"] = view(spoiled("m1", "the butler"), spoiled("m2", "the cook"), message("m3").copy(blocked = true))
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        fun row(key: String) = (model.state.value.content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single { it.message.id == key }.message
        model.send(ConversationAction.Act("m1", MessageAction.ShowHidden(1)))
        model.send(ConversationAction.Act("m1", MessageAction.ShowReactions))
        model.send(ConversationAction.Act("m2", MessageAction.ShowHidden(1)))
        model.send(ConversationAction.Act("m3", MessageAction.ShowBlocked))
        runCurrent()
        assertEquals(Opened(hidden = setOf(1), reactions = true), row("m1").opened)
        assertTrue("a blocked author's words, once asked for", (row("m3").body as MessageBody.Blocked).shown != null)
        // Another reading of the page, with something new in it.
        client.conversations["c1"] = view(spoiled("m1", "the butler"), spoiled("m2", "the cook"), message("m3").copy(blocked = true), message("m4"))
        aChange()
        assertEquals("through a reading", Opened(hidden = setOf(1), reactions = true), row("m1").opened)
        assertEquals(setOf(1), row("m2").opened.hidden)
        assertTrue((row("m3").body as MessageBody.Blocked).shown != null)
        // m1 is edited: what was hidden in its new text is hidden again; the reactions stay open, and m2 is as it was.
        client.conversations["c1"] = view(spoiled("m1", "the gardener").copy(edited = true), spoiled("m2", "the cook"), message("m3").copy(blocked = true), message("m4"))
        aChange()
        assertEquals(Opened(reactions = true), row("m1").opened)
        assertEquals(setOf(1), row("m2").opened.hidden)
    }

    /** A message that comes while the list stays at the newest is read too: once for each newest message, and not after the list leaves it. */
    @Test fun whatComesWhileAtTheNewestIsMarkedRead() = runTest {
        fun view(vararg rows: MessageView) = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, rows.map { RowView.Message(it) }, null)
        client.conversations["c1"] = view(message("m1"))
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        model.send(ConversationAction.AtNewest(true))
        runCurrent()
        fun reads() = client.calls.count { it == "markRead c1" }
        assertEquals(1, reads())
        client.conversations["c1"] = view(message("m1"), message("m2"))
        aChange()
        assertEquals("the new message is read where it is seen", 2, reads())
        aChange()
        assertEquals("once for each newest message", 2, reads())
        model.send(ConversationAction.AtNewest(false))
        client.conversations["c1"] = view(message("m1"), message("m2"), message("m3"))
        aChange()
        assertEquals("not once the list has left the newest", 2, reads())
    }

    /** An edit that comes while the page shows no rows (loading again, or failed) still closes what was opened in the old words. */
    @Test fun anEditWhileThePageHasNoRowsClosesWhatWasOpened() = runTest {
        fun spoiled(words: String) = message("m1").copy(text = "x ||$words||", body = listOf(BlockView.Text(listOf(SpanView("x "), SpanView(words, spoiler = 0)))))
        fun view(state: PageState, vararg rows: MessageView) = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), state, Earlier.NoMore, true, rows.map { RowView.Message(it) }, null)
        client.conversations["c1"] = view(PageState.Ready, spoiled("the butler"))
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        fun row() = (model.state.value.content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single().message
        model.send(ConversationAction.Act("m1", MessageAction.ShowHidden(1)))
        runCurrent()
        assertEquals(setOf(1), row().opened.hidden)
        // The page loads again, with no rows, and m1 is edited meanwhile.
        client.conversations["c1"] = view(PageState.Joining)
        aChange()
        client.conversations["c1"] = view(PageState.Ready, spoiled("the gardener").copy(edited = true))
        aChange()
        assertEquals("the new words are hidden", emptySet<Int>(), row().opened.hidden)
    }

    /** A blocked author's words, once shown, are hidden again by an edit; all the reactions stay open (as the iPhone). */
    @Test fun anEditHidesABlockedAuthorsWordsAgain() = runTest {
        fun view(state: PageState, vararg rows: MessageView) = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), state, Earlier.NoMore, true, rows.map { RowView.Message(it) }, null)
        client.conversations["c1"] = view(PageState.Ready, message("m1").copy(blocked = true))
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        fun row() = (model.state.value.content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single().message
        model.send(ConversationAction.Act("m1", MessageAction.ShowBlocked))
        model.send(ConversationAction.Act("m1", MessageAction.ShowReactions))
        runCurrent()
        assertTrue("shown once asked for", (row().body as MessageBody.Blocked).shown != null)
        client.conversations["c1"] = view(PageState.Joining)
        aChange()
        client.conversations["c1"] = view(PageState.Ready, message("m1").copy(blocked = true, text = "other words", edited = true))
        aChange()
        assertEquals("hidden again after the edit", null, (row().body as MessageBody.Blocked).shown)
        assertTrue("all the reactions stay open", row().opened.reactions)
    }

    @Test fun aMessagesSpoilerStaysHidden() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true,
            listOf(RowView.Message(message("m1").copy(text = "it was ||the butler||", body = listOf(BlockView.Text(listOf(SpanView("it was "), SpanView("the butler", spoiler = 0))))))), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        val body = (model.state.value.content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single().message.body
        assertEquals("the engine's body is drawn, not the text", MessageBody.Text(listOf(Span.Plain("it was "), Span.Spoiler("the butler", 0)), listOf(Block.Paragraph(listOf(Span.Plain("it was "), Span.Spoiler("the butler", 0))))), body)
    }

    /**
     * The body as the desktop's markdown reads it: each block of its own; a spoiler of several runs is one hidden piece; a link shows the
     * engine's short text and opens the whole address; people and channels lead by their ids; what leads nowhere is text.
     */
    @Test fun aMessagesBodyIsDrawnAsTheDesktopReadsIt() {
        val host = checkNotNull(Host.of("chat.example.org"))
        val runs = listOf(
            SpanView("a "), SpanView("b", strong = true), SpanView("c", em = true, strike = true), SpanView("x()", code = true),
            SpanView("hid", spoiler = 0), SpanView("den", strong = true, spoiler = 0), SpanView(" "), SpanView("more", spoiler = 1),
            SpanView("https://git.example/a/very/long/path/that/is/cut/here", link = "https://git.example/a/very/long/path/that/is/cut/here", shown = "git.example/a/very/long/path/that/is/cut/…"),
            SpanView("docs", link = "https://docs.example/x"), SpanView(" (docs.example)", muted = true),
            SpanView("@Ben", mention = MentionView.Person("p1", false)), SpanView("@Ada", mention = MentionView.Person("me", true)),
            SpanView("@everyone", mention = MentionView.Everyone(true)), SpanView("@here", mention = MentionView.Here(false)), SpanView("@12345678", mention = MentionView.Unknown),
            SpanView("#general", mention = MentionView.Channel("c1")), SpanView("#unknown", mention = MentionView.Channel(null)),
            SpanView(":wave:", emoji = EmojiView("wave", "e1")),
        )
        val message = message("m1").copy(body = listOf(
            BlockView.Text(runs), BlockView.Code("fn main() {}", "rust"), BlockView.Quote(listOf(SpanView("said"))), BlockView.Heading(2, listOf(SpanView("Plan"))),
            BlockView.ListBlock(true, 3, listOf(ListItemView(listOf(SpanView("one")), NestedListView(false, 1, listOf(listOf(SpanView("inner"))))))),
            BlockView.Table(listOf(listOf(SpanView("a"))), listOf(listOf(listOf(SpanView("1"))))),
        ))
        val view = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, listOf(RowView.Message(message)), null)
        val body = (conversationState(host, "c1", view, emptyList(), false, FakeTexts).content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single().message.body
        val first = listOf(
            Span.Plain("a "), Span.Styled("b", strong = true), Span.Styled("c", em = true, strike = true), Span.Code("x()"), Span.Spoiler("hidden", 0), Span.Plain(" "), Span.Spoiler("more", 1),
            Span.Link(checkNotNull(Link.of("https://git.example/a/very/long/path/that/is/cut/here")), "git.example/a/very/long/path/that/is/cut/…"),
            Span.Link(checkNotNull(Link.of("https://docs.example/x")), "docs"), Span.Muted(" (docs.example)"),
            Span.Mention(RemoteId(host, "p1"), "Ben", you = false), Span.Mention(RemoteId(host, "me"), "Ada", you = true),
            Span.Mention(RemoteId(host, ""), "everyone", you = true), Span.Styled("@here", strong = true), Span.Plain("@12345678"), Span.ChannelLink(RemoteId(host, "c1"), "general"), Span.Plain("#unknown"), Span.Plain(":wave:"),
        )
        val blocks = listOf(
            Block.Paragraph(first), Block.Code("fn main() {}", "rust"), Block.Quote(listOf(Span.Plain("said"))), Block.Heading(2, listOf(Span.Plain("Plan"))),
            Block.Items(true, 3, listOf(Item(listOf(Span.Plain("one")), Block.Items(false, 1, listOf(Item(listOf(Span.Plain("inner")))))))),
            Block.Table(listOf(listOf(Span.Plain("a"))), listOf(listOf(listOf(Span.Plain("1"))))),
        )
        val all = first + listOf("said", "Plan", "one", "inner", "a", "1").map { Span.Plain(it) }
        assertEquals("the words in the blocks' order, and the blocks", MessageBody.Text(all, blocks), body)
    }

    /** A quote of this person's own message is theirs (ReplyView.mine), whoever's device wrote it: the screens name it "You". */
    @Test fun aQuoteOfYourOwnMessageIsYours() {
        val host = checkNotNull(Host.of("chat.example.org"))
        val reply = message("m2").copy(reply = ReplyView("m1", ReplyState.There, person("me", "Ada"), "mine", mine = true))
        val view = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, true, listOf(RowView.Message(reply)), null)
        val row = (conversationState(host, "c1", view, emptyList(), false, FakeTexts).content as Content.Rows).rows.filterIsInstance<ConversationRow.Message>().single().message
        assertTrue((row.replyTo as ReplyLine.To).mine)
    }

    @Test fun aPageThatFailedSaysSoAndOffersToTryAgain() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Failed(FailReason.Open, "E_NETWORK", canRetry = true), Earlier.Idle, true, emptyList(), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals("a failure, not \"nothing here yet\"", Content.Failed(WhyFailed.Open("E_NETWORK"), canRetry = true), model.state.value.content)
        model.send(ConversationAction.OpenAgain)
        runCurrent()
        assertEquals(listOf("open c1", "open c1"), client.calls)
        for ((reason, why) in listOf(FailReason.FeedRefused to WhyFailed.FeedRefused, FailReason.FeedInvalid to WhyFailed.FeedInvalid)) {
            client.conversations["c1"] = client.conversations.getValue("c1").copy(state = PageState.Failed(reason, "E_X", canRetry = false))
            aChange()
            assertEquals(Content.Failed(why, canRetry = false), model.state.value.content)
        }
    }

    @Test fun aGroupThatJoinsWaitsAndSaysSoAfterAWhile() = runTest {
        var now = 0L
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Joining, Earlier.Idle, true, emptyList(), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io(), clock = { now })
        runCurrent()
        assertEquals(Content.Loading(slow = false), model.state.value.content)
        now = 6_000
        advanceTimeBy(6_000)
        runCurrent()
        assertEquals(Content.Loading(slow = true), model.state.value.content)
        // With rows it shows them while it joins; an unsupported channel asks for the update.
        client.conversations["c1"] = client.conversations.getValue("c1").copy(rows = listOf(RowView.Message(message("m1"))))
        aChange()
        assertTrue(model.state.value.content is Content.Rows)
        client.conversations["c1"] = client.conversations.getValue("c1").copy(state = PageState.Unsupported)
        aChange()
        assertTrue(model.state.value.content is Content.WaitsForUpdate)
        assertEquals(FieldState.Closed(FieldClosed.WaitsForUpdate), model.state.value.field)
    }

    @Test fun anEmptyPageSaysWhetherThisDeviceJoinedLater() = runTest {
        client.conversations["c1"] = ConversationView("c1", false, "general", "s1", "Dilla", emptyList(), PageState.Ready, Earlier.NoMore, joinedLater = false, emptyList(), null)
        val model = ConversationModel(session, "c1", FakeTexts, nav, backgroundScope, io())
        runCurrent()
        assertEquals(false, (model.state.value.content as Content.Rows).joinedLater)
    }

    @Test fun aPageReadsNoListOfInstancesWithEachChange() = runTest {
        client.homeView = HomeView(loaded = true, emptyList(), Badge(0, 0))
        HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        val read = engine.instancesRead
        repeat(3) { aChange() }
        assertEquals(read, engine.instancesRead)
    }

    private fun restoring(phase: RestorePhase, done: Int, total: Int, gaps: Int = 0, joining: Int = 0) { client.status = client.status.copy(restore = RestoreView(phase, done, total, gaps, joining)) }

    @Test fun homeSaysHowMuchOfTheHistoryIsBackAndThenLetsItGo() = runTest {
        var now = 0L
        session.clock = { now }
        client.homeView = HomeView(loaded = true, emptyList(), Badge(0, 0))
        restoring(RestorePhase.Restoring, 3, 10)
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(Progress(3, 10), home.state.value.restored)
        // The engine names no parts once it is done; the join pass that may follow keeps the card.
        restoring(RestorePhase.Done, 0, 0)
        aChange()
        restoring(RestorePhase.Joining, 0, 0, joining = 4)
        aChange()
        assertEquals(Progress(10, 10, joining = 4), home.state.value.restored)
        restoring(RestorePhase.Done, 0, 0)
        aChange()
        assertEquals("all of it, for a while", Progress(10, 10), home.state.value.restored)
        now = 5_000
        val reads = client.statusReads.get()
        advanceTimeBy(5_001)
        aChange()
        // One reading when the five seconds are over, one for the change: a page that keeps reading would be stopped at the fake's limit.
        assertTrue("a finished restore keeps the page reading: ${client.statusReads.get() - reads} readings", client.statusReads.get() - reads <= 5)
        assertNull(home.state.value.restored)
        assertFalse(home.state.value.hasGaps)
    }

    @Test fun historyThatCouldNotAllComeBackIsSaidOnceUntilClosed() = runTest {
        client.homeView = HomeView(loaded = true, emptyList(), Badge(0, 0))
        restoring(RestorePhase.Done, 8, 10, gaps = 2)
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertTrue(home.state.value.hasGaps)
        home.send(HomeAction.CloseHistory)
        assertFalse(home.state.value.hasGaps)
        aChange()
        assertFalse("closed, it stays closed", home.state.value.hasGaps)
        val again = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertFalse("and on the next page too", again.state.value.hasGaps)
    }

    /** Round 5 (R5-4-no-archive): an account without any history backup is told so once, until the card is closed. */
    @Test fun noHistoryBackupIsSaidOnceUntilClosed() = runTest {
        client.homeView = HomeView(loaded = true, emptyList(), Badge(0, 0))
        restoring(RestorePhase.NoArchive, 0, 0)
        val home = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertTrue(home.state.value.noArchive)
        assertFalse("no gaps of what is not there", home.state.value.hasGaps)
        home.send(HomeAction.CloseHistory)
        assertFalse(home.state.value.noArchive)
        aChange()
        assertFalse("closed, it stays closed", home.state.value.noArchive)
        val again = HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertFalse("and on the next page too", again.state.value.noArchive)
        // A backup that turns up later is restored, and its gaps are still said.
        restoring(RestorePhase.Done, 0, 0, gaps = 1)
        aChange()
        assertTrue(again.state.value.hasGaps)
    }

    @Test fun theMessagesAreReadAgainWhenTheDayTurns() = runTest {
        client.dmsView = DmsView(loaded = true, emptyList())
        var now = java.time.ZonedDateTime.of(2026, 12, 30, 23, 59, 0, 0, java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        val dms = DmsModel(session, FakeTexts, nav, backgroundScope, io(), clock = { now })
        runCurrent()
        val reads = client.dmsReads
        now += 61_000
        advanceTimeBy(61_000)
        runCurrent()
        assertTrue("read again after midnight", client.dmsReads > reads)
    }
}
