package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.design.stepped
import chat.dilla.design.style
import chat.dilla.home.ServerCount
import chat.dilla.home.ServerHead
import chat.dilla.model.Mark
import chat.dilla.model.Person
import kotlin.math.min

/** The line under a bar, a header or a row, inside of its height. */
internal fun Modifier.lineBelow(color: Color): Modifier = drawBehind { drawRect(color, Offset(0f, size.height - 1.dp.toPx()), Size(size.width, 1.dp.toPx())) }
internal fun Modifier.lineAbove(color: Color): Modifier = drawBehind { drawRect(color, size = Size(size.width, 1.dp.toPx())) }

@Composable
fun BackButton(onClick: () -> Unit, modifier: Modifier = Modifier, name: String = Words.factorBack()) =
    SignButton(name, onClick, modifier) { DillaText("←", Type.heading.copy(weight = Type.body.weight), Modifier.unspoken(), Dilla.colors.accentSign) }

/** A split window, or a phone on its side: the header and the bar of a call leave more of it to what is between them. The keyboard does not make one. */
@Composable
internal fun isLowWindow(): Boolean = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() } < Sizes.lowWindow

/** An action at the right of a header. A header has room for two. [isMarked]: something is new there, which the [name] says as well. */
class HeaderAction(val name: String, val icon: Int, val isMarked: Boolean = false, val onClick: () -> Unit)

/**
 * The header of every screen but Home. [sign]: the "#" of a channel. [person]: whose conversation it is, with how they are. [backName]: where the way back leads, for a reader. Under the title stands a
 * sentence, [sub], or names, [about]: a sentence is never cut, names end in "…" after two lines. With large letters the title needs the room, and only a reader has the names.
 * [saidAbout]: the names without their signs. [handle]: with large letters it stands under the name, in the place of the picture, since two people can have one name. [onTitle]: what a tap on the title
 * does, if anything. [call]: the call that goes on, while the person writes. [aboutColor]: of a line that says something live.
 * [isConversation]: the header of a conversation, in round 5's sizes and faces (conversation-header-height, Type.headerTitle and headerLine); the other pages keep theirs.
 */
@Composable
fun PhoneHeader(title: String, onBack: () -> Unit, modifier: Modifier = Modifier, sub: String? = null, about: String? = null, sign: String = "", person: Person? = null, actions: List<HeaderAction> = emptyList(), backName: String? = null, saidAbout: String? = about, handle: String? = null, onTitle: (() -> Unit)? = null, call: (@Composable () -> Unit)? = null, aboutColor: Color? = null, isConversation: Boolean = false) = Row(
    modifier.fillMaxWidth().heightIn(min = if (Dilla.look.stacks) (if (handle == null) Sizes.largestHeader else Sizes.largestHeaderOfTwoLines) else if (isLowWindow()) Sizes.touchTarget else if (isConversation) stepped(Sizes.conversationHeaderHeight, Sizes.conversationHeaderHeightSmallest, Sizes.conversationHeaderHeightLarge) else Sizes.header).barOfPage().lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.headerPadding).semantics { isTraversalGroup = true },
    verticalAlignment = Alignment.CenterVertically,
) {
    BackButton(onBack, name = backName ?: Words.factorBack())
    if (person != null && !Dilla.look.stacks) Box(Modifier.padding(end = Sizes.avatarNameGap)) {
        Avatar(person, Sizes.avatarHeader)
        StatusDot(person.presence, Sizes.headerStatusDot + Sizes.statusDotEdge * 2, Modifier.align(Alignment.BottomEnd).offset(Sizes.statusDotEdge, Sizes.statusDotEdge))
    }
    val titleType = if (isConversation) Type.headerTitle else Type.row.copy(weight = BOLD)
    val signType = if (isConversation) Type.headerTitle.copy(weight = Type.row.weight) else Type.row
    val lineType = if (isConversation) Type.headerLine else Type.extraSmall
    val press = if (onTitle == null) Modifier else Modifier.heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onTitle)
    if (isLowWindow() && !Dilla.look.stacks) Row(Modifier.weight(1f).then(press).semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.CenterVertically) {
        if (sign.isNotEmpty()) DillaText(sign, signType, Modifier.unspoken(), Dilla.colors.textQuiet)
        DillaText(title, titleType, Modifier.weight(1f, fill = false), Colors.text, shorten = Shortening.Header, maxLines = 1)
        val beside = listOfNotNull(sub, about).joinToString(" · ")
        if (beside.isNotEmpty()) DillaText(" · $beside", lineType, Modifier.weight(1f, fill = false).semantics { text = AnnotatedString(plain(listOfNotNull(sub, saidAbout).joinToString(" · "))) }, Dilla.colors.textQuiet, shorten = Shortening.About, maxLines = 1)
    } else Column(Modifier.weight(1f).then(press).padding(vertical = Sizes.headerPadding).semantics(mergeDescendants = true) { heading() }, Arrangement.Center) {
        val large = Dilla.look.stacks
        Box {
            Row {
                if (sign.isNotEmpty()) DillaText(sign, signType, Modifier.unspoken(), Dilla.colors.textQuiet)
                DillaText(title, titleType, Modifier.weight(1f, fill = false), Colors.text, shorten = Shortening.Header)
            }
            if (large && saidAbout != null) Said(listOf(saidAbout))
        }
        if (large && handle != null) DillaText(handle, lineType, Modifier.unspoken(), Colors.textStrong, shorten = Shortening.Handle)
        if (sub != null) DillaText(sub, lineType, color = Dilla.colors.textQuiet)
        if (about != null && !large) DillaText(about, lineType, if (saidAbout == null || saidAbout == about) Modifier else Modifier.semantics { text = AnnotatedString(plain(saidAbout)) }, color = aboutColor ?: Dilla.colors.textQuiet, shorten = Shortening.About)
    }
    call?.invoke()
    for (action in actions) SignButton(action.name, action.onClick) {
        Box(Modifier.fillMaxSize(), Alignment.Center) {
            Sign(action.icon, if (Dilla.look.stacks) Sizes.largestHeaderIcon else Sizes.headerIcon, Colors.textStrong)
            if (action.isMarked) Dot(Colors.accent, Sizes.headerDot, Modifier.align(Alignment.TopEnd).padding(top = Sizes.headerDotInset - Sizes.headerDotEdge, end = Sizes.headerDotInset - Sizes.headerDotEdge).background(Colors.ground, CircleShape).padding(Sizes.headerDotEdge))
        }
    }
}

/** One line. A long name is set as small as a heading before it ends in "…". */
@Composable
private fun ServerName(name: String, modifier: Modifier) = BoxWithConstraints(modifier) {
    val fits = rememberTextMeasurer().measure(name, Type.serverName.style(), maxLines = 1, softWrap = false).size.width <= constraints.maxWidth
    val type = if (fits) Type.serverName else Type.serverName.copy(size = Type.heading.size, line = Type.heading.line, largestSize = Type.heading.largestSize, largestLine = Type.heading.largestLine)
    DillaText(name, type, Modifier.unspoken(), Colors.text, shorten = Shortening.Header)
}

/**
 * The name of the server, which opens the others, who is there, and the search. [isOpen]: the list of the others is there, and the name closes it.
 * [loading]: its channels are on their way, and nobody has counted yet. [failed]: they did not come, and the last count is no longer true. [account]: this phone is in no server, and says whose account it has.
 */
@Composable
fun HomeHeader(server: ServerHead?, loading: Boolean, onServers: () -> Unit, onSearch: (() -> Unit)?, modifier: Modifier = Modifier, isOpen: Boolean = false, account: String? = null, failed: Boolean = false) {
    val large = Dilla.look.stacks
    Row(
        modifier.tabHeader(large),
        Arrangement.spacedBy(Sizes.serverSwitchGap, Alignment.End), if (large) Alignment.Top else Alignment.CenterVertically,
    ) {
        if (server != null) HomeName(
            server.name, server.mentionsElsewhere, if (loading) Words.c1LoadingChannels() else server.writesAs?.let { Words.cAsName(isolated(it)) } ?: if (failed) null else ServerCount(server.online, server.inVoice).words(), isLive = !loading && !failed, isOpen, onServers, Modifier.weight(1f),
        ) else if (account != null) HomeName(Words.settingsRedesignAboutGroupDilla(), 0, account, isLive = false, isOpen, onServers, Modifier.weight(1f))
        // After the name also where both begin at the same height. Without a server there is nothing to search.
        if (account == null && onSearch != null) TabHeaderButton(HeaderAction(Words.signalSettingsKeyboardSearch(), Icons.search, onClick = onSearch), Modifier.semantics { traversalIndex = 1f }, hasEdge = true)
    }
}

@Composable
private fun Modifier.tabHeader(large: Boolean): Modifier = fillMaxWidth().barOfPage().lineBelow(Dilla.colors.hairline).semantics { isTraversalGroup = true }
    .padding(start = Sizes.headerHomePaddingStart, top = if (large) Sizes.listPadding else Sizes.headerHomePaddingTop, end = Sizes.headerHomePaddingEnd, bottom = if (large) Sizes.largestRowPadding else Sizes.headerHomePaddingBottom)

@Composable
private fun TabHeaderButton(action: HeaderAction, modifier: Modifier, hasEdge: Boolean) = SignButton(action.name, action.onClick, modifier) {
    val large = Dilla.look.stacks
    val edge = if (hasEdge) Modifier.border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton)) else Modifier
    Box(Modifier.size(if (large) Sizes.touchTarget else Sizes.searchButton).then(edge), Alignment.Center) { Sign(action.icon, if (large) Sizes.tabIcon else Sizes.searchIcon, Colors.text) }
}

/** The header of the tabs beside Home: what is there, and a line [below] with a dot where that [isLive]. The last of the [actions] has an edge, as on the board. */
@Composable
internal fun TabHeader(title: String, type: TypeToken, below: String?, modifier: Modifier = Modifier, isLive: Boolean = false, actions: List<HeaderAction> = emptyList()) {
    val large = Dilla.look.stacks
    Row(modifier.tabHeader(large), Arrangement.spacedBy(Sizes.fieldGap), if (large) Alignment.Top else Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            DillaText(title, type, Modifier.semantics { heading() }, Colors.text)
            if (below != null) Row(Modifier.padding(top = Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.connectionGap), Alignment.CenterVertically) {
                if (isLive) Dot(Colors.live, Sizes.onlineDot)
                DillaText(below, Type.`interface`, color = Dilla.colors.textQuiet)
            }
        }
        for (action in actions) TabHeaderButton(action, Modifier.semantics { traversalIndex = 1f }, hasEdge = action == actions.last())
    }
}

/** [below]: the line under the name, with a dot that says whether that is [isLive]. */
@Composable
private fun HomeName(shown: String, mentionsElsewhere: Int, below: String?, isLive: Boolean, isOpen: Boolean, onServers: () -> Unit, modifier: Modifier) {
    val large = Dilla.look.stacks
    val name = if (isOpen) Words.c1C3ServerServerCloseTheServerList(shown) else if (mentionsElsewhere == 0) Words.c1HomeServerSwitchServer(shown) else Words.c1HomeServerSwitchServerNMentions(shown, mentionsElsewhere)
    Column(modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onServers).semantics { spokenName = name }) {
        // The open list says itself which server they are in.
        val mark = if (mentionsElsewhere == 0 || isOpen) Mark.None else Mark.Mention(mentionsElsewhere)
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.serverSwitchGap), verticalAlignment = Alignment.CenterVertically) {
            ServerName(shown, Modifier.weight(1f, fill = false))
            if (!large) {
                OpensServers(isOpen)
                MarkChip(mark)
            }
        }
        // A stop of its own: the name of the button says where it leads, not who is there. In the open list the server’s own row says that.
        if (below != null) Row(Modifier.padding(top = Sizes.rowPreviewGap).then(if (isOpen) Modifier.unspoken() else Modifier.semantics(mergeDescendants = true) {}), Arrangement.spacedBy(Sizes.connectionGap), Alignment.CenterVertically) {
            Dot(if (isLive) Colors.live else Dilla.colors.textQuiet, Sizes.onlineDot)
            DillaText(below, Type.`interface`, if (isOpen) Modifier.unspoken() else Modifier, color = Dilla.colors.textQuiet)
        }
        // The name needs all of its line then. That it opens something is still to be seen.
        if (large) Row(Modifier.padding(top = Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.serverSwitchGap), Alignment.CenterVertically) {
            OpensServers(isOpen)
            MarkChip(mark, large = true)
        }
    }
}
@Composable
private fun OpensServers(isOpen: Boolean) {
    val open = if (isOpen) Modifier.background(Colors.tintAccent, CircleShape) else Modifier
    Box(Modifier.size(Sizes.serverSwitchMark).then(open).border(1.dp, if (isOpen) Colors.accent else Dilla.colors.controlEdge, CircleShape), Alignment.Center) {
        Sign(if (isOpen) Icons.chevronUp else Icons.chevronDown, Sizes.serverSwitchIcon, if (isOpen) Dilla.colors.accentSign else Colors.textStrong)
    }
}
