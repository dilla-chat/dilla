package chat.dilla.gallery

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import chat.dilla.components.Attachments
import chat.dilla.components.ChannelRow
import chat.dilla.components.DmRowView
import chat.dilla.components.MessageField
import chat.dilla.components.MessageView
import chat.dilla.design.Sizes
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.HomeRow
import chat.dilla.home.LastMessage
import chat.dilla.model.Editing
import chat.dilla.model.Emoji
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.Host
import chat.dilla.model.Link
import chat.dilla.model.LinkPreview
import chat.dilla.model.Mark
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.Opened
import chat.dilla.model.OpenedParts
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.Reaction
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.ThreadChip
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import chat.dilla.model.Written
import chat.dilla.model.excerpt
import chat.dilla.model.uploadFailed
import java.io.File
import java.util.jar.JarFile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** What a message does with what is in it, whatever somebody has sent. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class MessageTest : OnStage() {
    @Before fun aReaderRuns() = screenReaderOn(RuntimeEnvironment.getApplication())

    private fun link(at: Int) = checkNotNull(Link.of("good.example/$at"))
    private fun links(count: Int) = MessageBody.Text((1..count).flatMap { listOf(Span.Link(link(it)), Span.Plain(" ")) })
    private val everything = packing.copy(actions = MessageActionKind.entries)
    /**
     * Round 5 (R5-1-group-measured, R5-A-own-messages): the avatar stands in a rail of its own, and the name and the body hang 58 from the
     * edge at the normal text size, nothing ever under the avatar; your own messages have the sign "›" in the rail and the name "You", and
     * no avatar; a reply quote stands under the name.
     */
    /** Round 5: a quote of your own message names you "You", in the accent, and is said so; another's by their name. */
    @Test fun aQuoteOfYourOwnMessageSaysYou() {
        val yours = packing.copy(id = "yours", replyTo = ReplyLine.To(Cast.ada.name, excerptOf("mine"), mine = true))
        val theirs = packing.copy(id = "theirs", replyTo = ReplyLine.To(Cast.lin.name, excerptOf("hers")))
        show { Column { MessageView(yours, {}); MessageView(theirs, {}) } }
        val you = compose.onAllNodes(hasText("You"), useUnmergedTree = true).fetchSemanticsNodes()
        assertEquals("“You” in the quote", 1, you.size)
        assertTrue("never your name there", compose.onAllNodes(hasText(Cast.ada.name), useUnmergedTree = true).fetchSemanticsNodes().isEmpty())
        assertTrue("another's by their name", compose.onAllNodes(hasText(Cast.lin.name), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty())
        assertTrue("${stops().map { it.speech() }}", stops().any { stop -> stop.speech().any { "reply to You: mine" in it } })
    }

    @Test fun aMessageHangsFromItsRail() {
        val own = packing.copy(id = "own", author = Cast.ada.person(), own = true, time = "20:12", body = MessageBody.Text(listOf(Span.Plain("mine"))))
        val answer = packing.copy(id = "answer", time = "20:13", body = MessageBody.Text(listOf(Span.Plain("theirs"))), replyTo = ReplyLine.To("Ada", excerptOf("mine")))
        show { Column { MessageView(packing, {}); MessageView(own, {}); MessageView(answer, {}) } }
        fun drawn(words: String) = compose.onAllNodes(hasText(words), useUnmergedTree = true).fetchSemanticsNodes().filter { it.boundsInRoot.height > 0 }.map { it.boundsInRoot }
        val density = compose.onRoot().fetchSemanticsNode().layoutInfo.density.density
        assertEquals("the body hangs 58 from the edge", 58f * density, drawn("theirs").single().left, density)
        assertEquals("and the name with it", 58f * density, drawn(Cast.mira.name).first().left, density)
        assertTrue("the avatar is in the rail", drawn("MI").first().right <= 58f * density)
        assertEquals("your own: the sign in the rail", 1, drawn("›").size)
        assertEquals("and “You” in place of your name", 1, drawn("You").size)
        assertTrue("and no avatar of yours", drawn("AD").isEmpty())
        assertTrue("the quote stands under the name", drawn("mine").last().top > drawn(Cast.mira.name).last().top)
    }

    /**
     * A message this app cannot show stands where every message does: its head and its words at the left of the column, as the next message of
     * the group (on the iPhone it once stood in the middle, as wide as its words).
     */
    @Test fun aMessageThatCannotBeShownStandsAtTheLeft() {
        val unknown = packing.copy(id = "unknown", body = MessageBody.Text(emptyList()))
        val known = packing.copy(id = "known", time = "20:12", body = MessageBody.Text(listOf(Span.Plain("hello"))))
        val next = packing.copy(id = "next", startsGroup = false, time = "20:13", body = MessageBody.Text(listOf(Span.Plain("again"))))
        show { Column { MessageView(unknown, {}); MessageView(known, {}); MessageView(next, {}) } }
        fun drawn(words: String) = compose.onAllNodes(hasText(words), useUnmergedTree = true).fetchSemanticsNodes().filter { it.boundsInRoot.height > 0 }.map { it.boundsInRoot.left }
        val words = drawn("hello").single()
        assertEquals("its words where a message's words stand", words, drawn("something this app cannot show").single(), 1f)
        assertEquals("and where the next one of the group has them", words, drawn("again").single(), 1f)
        val (its, theirs) = drawn(Cast.mira.name)
        assertEquals("its name where a message's name stands", theirs, its, 1f)
    }

    /** The stops in the order in which a reader comes to them. */
    private fun read(): List<String> = checkNotNull(Shown(Page("message", 1f, "message"), nodes(), stops(), opening = false, atStart = true).readAloud()).map { it.second }

    @Test fun aMessageWithTwoHundredLinksIsReadLinkByLink() {
        val sent = mutableListOf<MessageAction>()
        val reactions = (1..40).map { Reaction(Emoji.Sign("$it", "sign $it"), 1, yours = false) }
        show { LazyColumn { item { MessageView(everything.copy(body = links(200), reactions = reactions, opened = Opened(reactions = true), thread = ThreadChip(2, "20:14")), { sent += it }) } } }
        // What is out of sight Android does not ask for.
        for (stop in stops().filterNot { it.boundsInRoot.isEmpty }) assertNotNull("${stop.speech()}", stop.asAndroidAsks())
        val message = stops().first()
        assertEquals("the message keeps what the sheet has", listOf("Message actions") + actionsOf(message).drop(1).take(MessageActionKind.entries.size) + "Who reacted", actionsOf(message))
        val parts = (1..200).map { "good.example/$it" } + (1..40).map { "Sign $it, 1 reaction" } + "More emoji" + "2 replies · last 20:14"
        assertEquals("and the rest are stops after it, from the top down", parts, said().drop(1))
        val on = read()
        assertEquals("a reader comes to them in this order", listOf(message.speech().joinToString(" · ")) + parts.take(on.size - 1), on)
        stops().first { it.speech() == listOf("good.example/7") }.config[SemanticsActions.OnClick].action?.let { compose.runOnUiThread { it() } }
        assertEquals(listOf<MessageAction>(MessageAction.OpenLink(link(7))), sent)
    }

    @Test fun upToTwelvePartsAreActionsOfTheMessage() {
        assertEquals(12, Sizes.messagePartsAsActions)
        for (count in listOf(12, 13)) {
            show { MessageView(everything.copy(body = links(count)), {}, Modifier.testTag("$count")) }
            val stop = stops().last { "Mira, 20:11" in it.speech() }
            assertNotNull(stop.asAndroidAsks())
            assertEquals("$count links", if (count == 12) (1..12).map { "good.example/$it" } else emptyList<String>(), actionsOf(stop).drop(1 + MessageActionKind.entries.size))
        }
        assertEquals("the same address twice is one", listOf("good.example/1"), run {
            show { MessageView(packing.copy(actions = emptyList(), body = MessageBody.Text(List(20) { Span.Link(link(1)) })), {}) }
            actionsOf(stops().last())
        })
    }

    @Test fun holdingAReactionOpensOneThing() {
        val sent = mutableListOf<MessageAction>()
        val up = Emoji.Sign("👍", "thumbs up")
        val message = everything.copy(body = MessageBody.Text(listOf(Span.Link(link(1)))), reactions = listOf(Reaction(up, 1, yours = false)))
        show { MessageView(message, { sent += it }, Modifier.testTag("message")) }
        val chip = hasContentDescription("Thumbs up, 1 reaction")
        compose.onNode(chip, useUnmergedTree = true).performTouchInput { longClick() }
        assertEquals(listOf<MessageAction>(MessageAction.WhoReacted(up)), sent)
        sent.clear()
        compose.onNode(chip, useUnmergedTree = true).performTouchInput { click() }
        compose.onNodeWithTag("message").performTouchInput { longClick(center) }
        assertEquals("a tap on it, and then a press beside it", listOf(MessageAction.React(up), MessageAction.OpenActions), sent)
    }

    @Test fun whatWasShownStaysShownWhileTheConversationIsOpen() {
        val hidden = packing.copy(id = "hidden", body = MessageBody.Text(listOf(Span.Spoiler("a hat"), Span.Plain(" and "), Span.Spoiler("a horn"))), reactions = (1..10).map { Reaction(Emoji.Sign("$it", "sign $it"), 1, yours = false) })
        val rows = listOf(hidden) + (1..60).map { packing.copy(id = "$it") }
        // As a conversation holds it: not in the row, which goes when it scrolls away.
        var opened by mutableStateOf(OpenedParts())
        show { LazyColumn(Modifier.fillMaxSize().testTag("list")) { items(rows, { it.id }) { row -> MessageView(row.copy(opened = opened[row.id]), { opened = opened.after(row.id, it) }) } } }
        fun first() = stops().first().speech().joinToString(" · ")
        assertEquals("Mira, 20:11 · Hidden text. Tap to show and Hidden text. Tap to show · ${(1..8).joinToString(" · ") { "Sign $it, 1 reaction" }} · 2 more", first())
        stops().first().does().first { it.label == "Hidden text. Tap to show" }.press()
        assertEquals("one of the two", listOf("Hidden text. Tap to show"), actionsOf(stops().first()).filter { "Hidden" in it })
        stops().first().does().first { it.label == "2 more" }.press()
        val shown = first()
        assertTrue(shown, shown.startsWith("Mira, 20:11 · a hat and Hidden text. Tap to show"))
        compose.onNodeWithTag("list").performScrollToIndex(60)
        assertTrue("it is gone", nodes().none { "a hat" in it.speech().joinToString() })
        compose.onNodeWithTag("list").performScrollToIndex(0)
        assertEquals("after going away and coming back", shown, first())
        assertEquals(10, shown.split(" · ").count { it.startsWith("Sign") })
        assertEquals("another text in it is hidden again", Opened(reactions = true), opened.edited("hidden")["hidden"])
        opened = OpenedParts()
        compose.waitForIdle()
        assertTrue("and so is all of it once the conversation was left", "a hat" !in first())
    }

    @Test fun twoPeopleOfOneNameAreTwo() {
        val sent = mutableListOf<MessageAction>()
        show { MessageView(packing.copy(actions = emptyList(), body = MessageBody.Text(listOf(Span.Mention(idOf("one"), "Sam", you = false), Span.Mention(idOf("other"), "Sam", you = false), Span.ChannelLink(idOf("a"), "loot"), Span.ChannelLink(idOf("b"), "loot")))), { sent += it }) }
        for (action in stops().first().does()) action.press()
        assertEquals(listOf(MessageAction.OpenPerson(idOf("one")), MessageAction.OpenPerson(idOf("other")), MessageAction.OpenChannel(idOf("a")), MessageAction.OpenChannel(idOf("b"))), sent)
    }

    @Test fun filesAreActionsOfTheirMessage() {
        val sent = mutableListOf<MessageAction>()
        val files = listOf(
            FileCard.Picture("one", PictureRef("one"), PictureState.Ready), FileCard.Picture("two", PictureRef("two"), PictureState.Loading), FileCard.Picture("three", PictureRef("three"), PictureState.Waits("14 MB")),
            FileCard.File("plan", "plan.pdf", "1.2 MB", FileState.Ready), FileCard.File("old", "old.png", "2 MB", FileState.Gone), FileCard.Upload("up", "up.mov", null, UploadStep.Failed("E_NETWORK"), kind = UploadKind.Video),
        )
        val preview = LinkPreview(link(1), "A bridge", "And its troll.", picture = null)
        show { MessageView(packing.copy(actions = emptyList(), files = files, preview = preview), { sent += it }) }
        val parts = listOf("picture, 1 of 3", "picture, 2 of 3 · loading", "picture, 3 of 3 · 14 MB · tap to load", "plan.pdf · Save", "up.mov · Retry", "Remove up.mov", "good.example · A bridge · And its troll.")
        assertEquals("one stop, which says them", listOf(listOf("Mira, 20:11", Cast.Messages.shortList) + parts.take(3) + listOf("plan.pdf · 1.2 MB", "old.png · This file is no longer available.", "up.mov · failed (E_NETWORK)") + parts.last()).map { it.joinToString(" · ") }, stops().map { it.speech().joinToString(" · ") })
        assertEquals(parts, actionsOf(stops().single()))
        val drawn = listOf(MessageAction.OpenPicture("one"), MessageAction.OpenPicture("two"), MessageAction.LoadPicture("three"), MessageAction.SaveFile("plan"), MessageAction.RetryFile("up"), MessageAction.RemoveFile("up"), MessageAction.OpenPreview)
        for (action in stops().single().does()) action.press()
        assertEquals(drawn, sent)
        sent.clear()
        for (name in parts) compose.onNode(hasContentDescription(name), useUnmergedTree = true).performTouchInput { click() }
        assertEquals("and a finger does the same", drawn, sent)
    }

    /** Wherever a line of a message stands, one without a text is named by what it holds. */
    @Test fun aMessageWithoutATextIsNamedByWhatItHolds() {
        val pictures = Excerpt.Holds(Enclosed.Picture, 2)
        val nothing = MessageBody.Text(emptyList())
        assertEquals(listOf(pictures, pictures, excerptOf("rope"), Excerpt.Hidden, Excerpt.Blocked, null), listOf(
            nothing.excerpt(holds = pictures), MessageBody.Text(listOf(Span.Plain(" \n"))).excerpt(holds = pictures), MessageBody.Text(listOf(Span.Plain("rope"))).excerpt(holds = pictures),
            MessageBody.Text(listOf(Span.Spoiler("a hat"))).excerpt(holds = pictures), MessageBody.Blocked(shown = null).excerpt(holds = pictures), nothing.excerpt(),
        ))
        for ((line, words) in listOf(Excerpt.Holds(Enclosed.Picture) to "a picture", pictures to "2 pictures", Excerpt.Holds(Enclosed.Gif) to "GIF", Excerpt.Holds(Enclosed.File) to "a file", Excerpt.Holds(Enclosed.File, 3) to "3 files", Excerpt.Holds(Enclosed.Poll) to "a poll")) show {
            Column {
                MessageView(packing.copy(replyTo = ReplyLine.To("vex", line)), {})
                ChannelRow(HomeRow.Channel(idOf("c"), "general", LastMessage("vex", line), Mark.None), {}, {}, {})
                DmRowView(DmRow(idOf("d"), listOf(Cast.sam.person()), "Sam", DmPreview.FromThem(line), "", Mark.None, muted = false, callTime = null), {}, {}, {})
            }
        }.also { assertEquals(words, 3, stops().count { stop -> stop.speech().any { words in it } }) }
    }

    @Test fun aQuoteTellsNothingOfWhatIsHidden() {
        val spoiler = MessageBody.Text(listOf(Span.Plain("it drops "), Span.Spoiler("a hat")))
        val blocked = MessageBody.Blocked(shown = null)
        assertEquals(listOf(Excerpt.Hidden, excerptOf("it drops a hat"), Excerpt.Blocked, excerptOf("gold"), null), listOf(spoiler.excerpt(), spoiler.excerpt(Opened(hidden = setOf(1))), blocked.excerpt(), MessageBody.Blocked(MessageBody.Text(listOf(Span.Plain("gold")))).excerpt(), MessageBody.Deleted().excerpt()))
        show {
            Column {
                for (body in listOf(spoiler, blocked)) {
                    val line = checkNotNull(body.excerpt())
                    MessageView(packing.copy(replyTo = ReplyLine.To("vex", line)), {})
                    ChannelRow(HomeRow.Channel(idOf("c"), "general", LastMessage("vex", line), Mark.None), {}, {}, {})
                    DmRowView(DmRow(idOf("g"), listOf(Cast.sam.person(), Cast.lin.person()), "Sam, Lin", DmPreview.FromMember("vex", line), "", Mark.None, muted = false, callTime = null), {}, {}, {})
                }
                MessageView(everything.copy(author = Cast.vex.person(), body = blocked), {}, Modifier.height(80.dp))
            }
        }
        val list = Cast.Messages.shortList
        assertEquals(
            listOf(
                "Mira, 20:11 · $list · reply to vex: Hidden text", "general, channel · vex: Hidden text", "Sam, Lin · vex: Hidden text",
                "Mira, 20:11 · $list · the original message is from someone you blocked", "general, channel · Blocked message", "Sam, Lin · Blocked message", "Blocked message — show",
            ),
            stops().map { it.speech().joinToString(" · ") },
        )
        val drawn = layouts().map { it.layoutInput.text.text }
        assertTrue("$drawn", drawn.none { "hat" in it } && drawn.count { "vex" in it } == 3 && "the original message is from someone you blocked" in drawn)
        assertEquals("to a reader it is a button like any other", emptyList<String>(), actionsOf(hasText("Blocked message — show")))
    }

    @Test fun whatCannotBeSentIsNotSentByAQuickTapEither() {
        val start = FieldState.Open("agreed", FieldPlace.Thread)
        val photo = start.copy(text = "", files = listOf(FileCard.Upload("map", "map.jpg", PictureRef("map"), UploadStep.Ready("2 MB"), kind = UploadKind.Picture)))
        // The app has not shown yet that the first was taken.
        for (state in listOf(start, photo)) {
            val sent = mutableListOf<FieldAction>()
            show { MessageField(state, { if (it is FieldAction.Send) sent += it }) }
            repeat(2) { compose.onNode(hasContentDescription("Send")).performTouchInput { click() } }
            assertEquals(listOf(FieldAction.Send(Written(state.text, state.text.length))), sent)
            activity.close()
        }
        val tooLong = start.copy(left = -1)
        assertEquals("what is too long is given back", listOf("agreed"), fieldAfter(tooLong, FieldAction.Send(Written("agreed", 6))).returned.map { it.text })
    }

    /** Slow mode holds back the sending, not the writing: who has just sent something writes the next one, with the keyboard up. */
    @Test fun slowModeOnlyHoldsBackTheSending() {
        var state by mutableStateOf(FieldState.Open("agreed", FieldPlace.Thread))
        val sent = mutableListOf<String>()
        show { MessageField(state, { action -> if (action is FieldAction.Send && state.canSend) { sent += state.text; state = fieldAfter(state, action).copy(slowFor = "0:42") } else state = fieldAfter(state, action) }) }
        fun field() = compose.onNode(hasSetTextAction())
        fun send() = compose.onNode(hasContentDescription("Send"))
        fun waits() = said().filter { "Slow mode is on" in it }
        field().performClick()
        send().performTouchInput { click() }
        assertEquals(listOf("agreed"), sent)
        assertEquals(listOf("Slow mode is on. You can send again in 0:42."), waits())
        assertTrue("the person is still in the field", field().fetchSemanticsNode().config[SemanticsProperties.Focused])
        field().performTextInput("and one more")
        assertEquals("and one more", state.text)
        send().assertIsNotEnabled()
        assertEquals("nor is a tap that came too late", listOf("and one more"), fieldAfter(state, FieldAction.Send(Written("and one more", 12))).returned.map { it.text })
        // It runs down without a word of its own, or a reader would say it every second.
        state = state.copy(slowFor = "0:41")
        compose.waitForIdle()
        assertEquals(listOf("Slow mode is on. You can send again in 0:41."), waits())
        assertTrue(nodes().none { SemanticsProperties.LiveRegion in it.config })
        // To change a message is not to send one.
        state = state.copy(editing = Editing.Open)
        compose.waitForIdle()
        assertEquals(emptyList<String>(), waits())
        send().assertIsEnabled()
        state = state.copy(editing = null, slowFor = null)
        send().performTouchInput { click() }
        assertEquals(listOf("agreed", "and one more"), sent)
    }

    @Test fun aNameStandsOutWhereItIsAndNowhereElse() {
        show { MessageField(FieldState.Open("", FieldPlace.Thread).copy(reply = ReplyLine.To("to", excerptOf("agreed"))), {}) }
        val strip = layouts().map { it.layoutInput.text }.single { it.text.startsWith("Replying") }
        assertEquals(listOf("to"), strip.spanStyles.filter { it.item.fontWeight != null }.map { strip.text.substring(it.start, it.end) }.map { it.trim('\u2068', '\u2069') })
        assertTrue("$strip", strip.spanStyles.single().start > "Replying to".length)
        assertTrue(compose.onAllNodes(hasText("Replying to to")).fetchSemanticsNodes().isNotEmpty())
    }

    /**
     * Every state and action that there is, with a secret in place of each text: no line of a log and no report of a crash may show one, be it a
     * message, a password or only a name. A new type is among them by itself.
     */
    @Test fun whatIsPrintedHoldsNoTextOfAnybody() {
        val secret = "the troll is in the lunchbox"
        val made = printedTypes().flatMap { filled(it, secret) }
        assertTrue("${made.size} kinds", made.size >= 150)
        assertEquals(emptyList<String>(), made.map { "$it" }.filter { "troll" in it || "lunchbox" in it })
        val message = everything.copy(body = MessageBody.Text(filled(Span::class.java, secret).map { it as Span }), files = filled(FileCard::class.java, secret).map { it as FileCard })
        assertTrue("$message", "troll" !in "$message" && "Spoiler(${secret.length})" in "$message" && "Person(id=${message.author.id}, " in "$message")
    }
    /** The types of the models, from where they were compiled to. */
    private fun printedTypes(): List<Class<*>> {
        val one = MessageRow::class.java.name.replace('.', '/') + ".class"
        val at = checkNotNull(checkNotNull(javaClass.classLoader).getResource(one)).toString().removeSuffix(one)
        val files = if (at.startsWith("jar:")) JarFile(at.removePrefix("jar:file:").removeSuffix("!/")).use { jar -> jar.entries().toList().map { it.name } }
        else File(at.removePrefix("file:")).run { walk().filter { it.isFile }.map { it.relativeTo(this).path }.toList() }
        val models = Regex("chat/dilla/(model|[a-z]+)/([A-Za-z]+)(\\$[A-Za-z]+)*\\.class")
        // Beside each model lie its screens, whose classes are made by the compiler and hold a state, not a text of their own.
        val names = files.filter { models.matches(it) && !it.startsWith("chat/dilla/components/") && !it.startsWith("chat/dilla/design/") }.map { it.removeSuffix(".class").replace('/', '.') }
        return names.map { Class.forName(it, false, javaClass.classLoader) }.filter { type -> !type.isInterface && !type.isEnum && !type.isAnonymousClass && type.simpleName !in setOf("Companion", "WhenMappings", "Secret", "Link", "Host") && type.declaredMethods.any { it.name == "toString" && it.parameterCount == 0 } }
    }
    /** One of each kind of [type], with [text] wherever a text goes. An interface has its kinds inside it. */
    private fun filled(type: Class<*>, text: String): List<Any> = when {
        type == String::class.java -> listOf(text)
        type == Int::class.javaPrimitiveType || type == Integer::class.java -> listOf(1)
        type == Float::class.javaPrimitiveType -> listOf(1f)
        type == Boolean::class.javaPrimitiveType -> listOf(false)
        type == List::class.java -> listOf(emptyList<Any>())
        type == Set::class.java -> listOf(emptySet<Any>())
        type == Map::class.java -> listOf(emptyMap<Any, Any>())
        type == Any::class.java -> listOf(1)
        type.isEnum -> listOf(checkNotNull(type.enumConstants).first())
        // Its id is opaque.
        type == PictureRef::class.java -> listOf(PictureRef("picture"))
        type.isInterface -> type.declaredClasses.filter { type.isAssignableFrom(it) }.flatMap { filled(it, text) }
        else -> type.declaredFields.firstOrNull { it.name == "INSTANCE" }?.let { listOf(it.get(null)) } ?: run {
            // A link and a host are texts to Java: the way to one that takes it is hidden, and has a mark behind the others.
            val build = type.declaredConstructors.filterNot { it.parameterTypes.any { each -> each == Int::class.javaPrimitiveType && it.isSynthetic } }.maxBy { it.parameterCount }
            build.isAccessible = true
            val names = type.declaredFields.filterNot { java.lang.reflect.Modifier.isStatic(it.modifiers) }.map { it.name }
            val given = build.parameterTypes.mapIndexed { at, each -> if (each.simpleName == "DefaultConstructorMarker") null else if (names.getOrNull(at) in setOf("to", "link")) "good.example/$text".replace(' ', '-') else if (names.getOrNull(at) == "host") text.replace(' ', '-') else if (each == String::class.java && names.getOrNull(at) in setOf("id", "instanceId", "file") || type == UploadStep.Failed::class.java) "id" else filled(each, text).first() }
            listOf(build.newInstance(*given.toTypedArray()))
        }
    }

    /** A text of somebody else is no code. */
    @Test fun aFileThatFailedShowsOnlyOurOwnCodes() {
        for ((code, says) in listOf("E_NETWORK" to "failed (E_NETWORK)", "call 0900 123" to "failed")) {
            show { Attachments(listOf(FileCard.Upload("up", "up.mov", null, UploadStep.Failed(code), kind = UploadKind.Video)), {}) }
            assertTrue("${said()}", said().any { says in it } && said().none { "0900" in it })
            activity.close()
        }
    }

    /** `isCleaned` comes from the engine; the sentence is shown only when it is true of every picture. */
    @Test fun hiddenDetailsAreOnlySaidToBeRemovedWhereTheyAre() {
        fun photo(id: String, isCleaned: Boolean) = FileCard.Upload(id, "$id.jpg", PictureRef(id), UploadStep.Ready("2 MB"), isCleaned, kind = UploadKind.Picture)
        for ((files, says) in listOf(listOf(photo("a", true)) to true, listOf(photo("b", false)) to false, listOf(photo("c", true), photo("d", false)) to false, listOf(FileCard.Upload("e", "e.pdf", null, UploadStep.Ready("2 MB"), kind = UploadKind.File)) to false)) {
            show { MessageField(FieldState.Open("", FieldPlace.Person("Mira"), files = files), {}) }
            assertEquals("$files", says, compose.onAllNodes(hasText("hidden details", substring = true)).fetchSemanticsNodes().isNotEmpty())
            // Another page would stand beside this one.
            activity.close()
        }
    }

    /**
     * A video, or a photo whose preview has not come, counts as much as a photo with one: while any that will be sent is not known to be cleaned,
     * nothing is said. One that is too large will not be sent, and does not count.
     */
    @Test fun aVideoOrAPhotoWithoutItsPreviewCountsToo() {
        fun photo(id: String, isCleaned: Boolean) = FileCard.Upload(id, "$id.jpg", PictureRef(id), UploadStep.Ready("2 MB"), isCleaned, kind = UploadKind.Picture)
        fun video(id: String, isCleaned: Boolean) = FileCard.Upload(id, "$id.mov", null, UploadStep.Ready("20 MB"), isCleaned, kind = UploadKind.Video)
        fun bare(id: String, isCleaned: Boolean) = FileCard.Upload(id, "$id.jpg", null, UploadStep.Uploading(0.1f), isCleaned, kind = UploadKind.Picture)
        for ((files, says) in listOf(
            listOf(photo("a", true), video("v", false)) to false, listOf(bare("b", false)) to false, listOf(photo("c", true), bare("d", false)) to false,
            listOf(photo("e", true), video("w", true), bare("f", true)) to true,
            // What will not be sent does not count: the line stands beside a video that is too large (E-2.1).
            listOf(photo("g", true), video("x", false).copy(step = UploadStep.TooLarge())) to true,
            listOf(video("y", false).copy(step = UploadStep.TooLarge())) to false,
        )) {
            show { MessageField(FieldState.Open("", FieldPlace.Person("Mira"), files = files), {}) }
            assertEquals("$files", says, compose.onAllNodes(hasText("hidden details", substring = true)).fetchSemanticsNodes().isNotEmpty())
            activity.close()
        }
    }

    /** Such a file never goes, however often it is tried. */
    @Test fun aFileThatIsTooLargeIsNotTriedAgain() {
        val host = checkNotNull(Host.of(Cast.Hosts.midgard))
        assertEquals(listOf(UploadStep.TooLarge(), UploadStep.TooLarge(host), UploadStep.Failed("E_ATTACHMENT_READ")), listOf("E_ATTACHMENT_TOO_LARGE", "E_TOO_LARGE", "E_ATTACHMENT_READ").map { uploadFailed(it, host) })
        for ((code, says) in listOf("E_ATTACHMENT_TOO_LARGE" to "Over 25 MB", "E_TOO_LARGE" to "This file is larger than chat.midgard.example allows.")) {
            show { Attachments(listOf(FileCard.Upload("up", "up.mov", null, uploadFailed(code, host), kind = UploadKind.Video)), {}) }
            assertTrue("${said()}", said().any { says in it } && (says == "Over 25 MB" || said().none { "25" in it }))
            assertTrue("${said()}", nodes().none { node -> "retry" in "${node.speech()} ${node.config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label }}" })
            activity.close()
        }
    }
}
