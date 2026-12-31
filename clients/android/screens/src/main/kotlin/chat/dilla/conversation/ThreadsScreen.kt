package chat.dilla.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontStyle
import chat.dilla.components.Avatar
import chat.dilla.components.BOLD
import chat.dilla.components.BannerBlock
import chat.dilla.components.CentredPage
import chat.dilla.components.EmptyPage
import chat.dilla.components.MarkChip
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Touch
import chat.dilla.components.itemOfList
import chat.dilla.components.lineBelow
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rememberOrder
import chat.dilla.components.rememberStill
import chat.dilla.components.removedWords
import chat.dilla.components.rows
import chat.dilla.components.spoken
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.style
import chat.dilla.model.BannerKind
import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.Mark
import chat.dilla.model.ThreadChip

/** The threads of a channel. */
@Composable
fun ThreadsScreen(state: ThreadsState, send: (ThreadsAction) -> Unit) = key(state.id) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        val (channel, server) = isolated(state.channel) to isolated(state.server)
        PhoneHeader(Words.layoutHeaderThreads(), { send(ThreadsAction.Back) }, about = "# $channel · $server", saidAbout = "$channel · $server", backName = Words.dAChannelBackToServer("#$channel"))
        when (val threads = state.threads) {
            Loadable.Loading -> CentredPage { OlderLine() }
            Loadable.Failed -> BannerBlock(
                BannerKind.Error, Words.shellBannerUnreachable(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(ThreadsAction.TryAgain) },
            )
            is Loadable.Ready -> if (threads.value.isEmpty()) CentredPage { EmptyPage(Icons.threads, Words.threadListEmpty(), Words.threadListEmptyHint()) } else Threads(threads.value, send)
        }
    }
}

/** No row changes its place while one looks at them. */
@Composable
private fun Threads(threads: List<ThreadRow>, send: (ThreadsAction) -> Unit) {
    val still = rememberStill(rememberOrder(remember(threads) { threads.once { it.id } }))
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(still.rows.size), still.list) {
        rows(still) { at, it -> ThreadView(it, { send(ThreadsAction.Open(it.id)) }, Modifier.itemOfList(at)) }
        if (threads.size >= ThreadsState.MOST) item(key = "most", contentType = ThreadsState::class) {
            DillaText(Words.fTheNewestNThreadsAreShown(ThreadsState.MOST), Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap), Dilla.colors.textQuiet)
        }
    }
}

/** One stop. Whoever is blocked is not named. */
@Composable
private fun ThreadView(thread: ThreadRow, onOpen: () -> Unit, modifier: Modifier) {
    val first = thread.first
    val unread = thread.unread ?: 0
    val mark = if (unread > 0) Mark.New(unread) else Mark.None
    val chip = ThreadChip(thread.replies, thread.last)
    val answers = if (thread.replies == 0) Words.threadNoReplies() else "${Words.threadSummaryOther(thread.replies)} · ${Words.threadSummaryLast(thread.last)}"
    val newest = thread.newest?.takeIf { thread.replies > 0 }
    val by = newest?.run { if (excerpt == Excerpt.Blocked) null else when (by) { Newest.By.You -> Words.workspaceGroupYou(); is Newest.By.Named -> isolated(by.name) } }
    val start = when (first) {
        is ThreadStart.Said -> listOfNotNull(if (first.excerpt == Excerpt.Blocked) first.time else "${isolated(first.author.name)}, ${first.time}", isolated(first.excerpt.words()))
        ThreadStart.Missing -> listOf(Words.threadRootMissing())
        is ThreadStart.Removed -> listOf(removedWords(first.isChecked))
    }
    val said = (start + listOfNotNull(
        newest?.run { "${Words.fThreadsRowNewestReply()}${if (by == null) ": " else ", $by: "}${isolated(excerpt.words())}" }, if (thread.replies == 0) answers else chip.spoken(), mark.spoken(),
    )).joinToString(" · ")
    Column(
        modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = said }.padding(horizontal = Sizes.marginRow, vertical = Sizes.fieldPadding),
    ) {
        if (first is ThreadStart.Said) {
            ThreadHead(first, mark)
            DillaText(first.excerpt.words(), Type.body, Modifier.padding(top = Sizes.messagePaddingBottom).unspoken(), if (first.excerpt !is Excerpt.Text) Dilla.colors.textQuiet else if (unread > 0) Colors.text else Colors.textStrong, shorten = Shortening.Preview)
        } else Row(Modifier.heightIn(min = Sizes.avatarMessage), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
            BasicText(start.single(), Modifier.weight(1f).unspoken(), Type.interfaceLarge.style(Dilla.colors.textQuiet).copy(fontStyle = FontStyle.Italic))
            MarkChip(mark, large = Dilla.look.stacks)
        }
        if (newest != null) {
            val words = newest.excerpt.words()
            val quiet = Dilla.colors.textQuiet
            DillaText(if (by == null) words else "$by: ${isolated(words)}", Type.`interface`, Modifier.padding(top = Sizes.messagePaddingBottom).unspoken(), quiet, shorten = Shortening.Header, marks = { drawn -> listOf(AnnotatedString.Range(SpanStyle(Colors.textStrong), 0, if (by == null) 0 else (by.length + 1).coerceAtMost(drawn.length))) })
        }
        DillaText(answers, Type.extraSmall, Modifier.padding(top = Sizes.rowPreviewGap).unspoken(), Dilla.colors.textQuiet)
    }
}
/** With large letters the time and what is new have a line of their own. */
@Composable
private fun ThreadHead(first: ThreadStart.Said, mark: Mark) {
    val large = Dilla.look.stacks
    val isBlocked = first.excerpt == Excerpt.Blocked
    val time: @Composable () -> Unit = { DillaText(first.time, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet) }
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
        if (!isBlocked) Avatar(first.author, if (large) Sizes.avatarDmRow else Sizes.avatarMessage)
        Row(Modifier.weight(1f), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
            if (!isBlocked) DillaText(first.author.name, Type.interfaceLarge.copy(weight = BOLD), Modifier.weight(1f, fill = false).unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1)
            if (!large) time()
        }
        if (!large) MarkChip(mark)
    }
    if (large) Row(Modifier.padding(top = Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) { time(); MarkChip(mark, large = true) }
}
