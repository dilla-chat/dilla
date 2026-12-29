package chat.dilla.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.BannerBlock
import chat.dilla.components.CentredPage
import chat.dilla.components.EmptyPage
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Touch
import chat.dilla.components.itemOfList
import chat.dilla.components.lineBelow
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rememberStill
import chat.dilla.components.rows
import chat.dilla.components.spoken
import chat.dilla.components.unspoken
import chat.dilla.components.writtenBy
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
import chat.dilla.model.BannerKind
import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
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

/** An answer brings its thread to the top, but not away from under a finger. */
@Composable
private fun Threads(threads: List<ThreadRow>, send: (ThreadsAction) -> Unit) {
    val still = rememberStill(remember(threads) { threads.once { it.id } })
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(still.rows.size), still.list) {
        rows(still.once) { at, it -> ThreadView(it, { send(ThreadsAction.Open(it.id)) }, Modifier.itemOfList(at)) }
        if (threads.size >= ThreadsState.MOST) item(key = "most", contentType = ThreadsState::class) {
            DillaText(Words.fTheNewestNThreadsAreShown(ThreadsState.MOST), Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap), Dilla.colors.textQuiet)
        }
    }
}

@Composable
private fun ThreadView(thread: ThreadRow, onOpen: () -> Unit, modifier: Modifier) {
    val first = thread.excerpt?.writtenBy(thread.author) ?: Words.threadRootMissing()
    val answers = ThreadChip(thread.replies, thread.last).spoken()
    Column(
        modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).lineBelow(Dilla.colors.hairline).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = "$first · $answers" }
            .padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap),
        Arrangement.spacedBy(Sizes.rowPreviewGap),
    ) {
        if (thread.excerpt == null) DillaText(first, Type.interfaceLarge, Modifier.unspoken(), Dilla.colors.textQuiet)
        else DillaText(first, Type.interfaceLarge, Modifier.unspoken(), if (thread.excerpt is Excerpt.Text) Colors.textStrong else Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
        DillaText(answers, Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
    }
}
