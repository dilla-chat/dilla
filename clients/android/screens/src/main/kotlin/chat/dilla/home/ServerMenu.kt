package chat.dilla.home

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import chat.dilla.components.DASH
import chat.dilla.components.ServerItem
import chat.dilla.components.Touch
import chat.dilla.components.dashed
import chat.dilla.components.dropdown
import chat.dilla.components.itemOfList
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.placeOf
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import kotlin.math.max

/** The servers of this phone, under the header, and what lies below them out of reach. A tap beside the list and the way back of the phone close it. */
@Composable
internal fun ServerMenu(state: ServersState, isInFront: Boolean, send: (HomeAction) -> Unit) = Box(Modifier.fillMaxSize().semantics { isTraversalGroup = true }) {
    val close = { send(HomeAction.CloseServers) }
    BackHandler(isInFront) { close() }
    // no role: it says nothing to a reader, who closes the list by the header or the way back.
    Box(Modifier.matchParentSize().background(Dilla.colors.scrim).clearAndSetSemantics {}.clickable(null, null, onClick = close))
    val title = Words.c1C3ServerYourServers()
    // It begins over the edge of the header, unless that is as low as with large text.
    val raised = if (Dilla.look.stacks) Modifier else Modifier.offset(y = -Sizes.dropdownOverlap)
    val groups = remember(state) { state.groups.once { it.instance }.map { it.copy(servers = it.servers.once { server -> server.id }) } }
    val isNamed = groups.size > 1
    val clear = Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom)).padding(bottom = Sizes.dropdownMargin)
    LazyColumn(clear.then(raised).semantics { paneTitle = title }.listOfItems(groups.sumOf { it.servers.size }).dropdown()) {
        var before = 0
        for (group in groups) {
            val first = before
            before += group.servers.size
            if (isNamed) item(group.instance.shown, contentType = InstanceGroup::class) { InstanceLine(group) { send(HomeAction.AskRemoveInstance(group.instance)) } }
            itemsIndexed(group.servers, { _, it -> it.id.key }, { _, _ -> ServerRow::class }) { at, server ->
                ServerItem(server, { send(HomeAction.OpenServer(server.id)) }, { send(HomeAction.ServerActions(server.id)) }, Modifier.itemOfList(first + at), isReachable = group.reachable)
            }
        }
        item {
            Column {
                Box(Modifier.padding(Sizes.listPadding).fillMaxWidth().height(1.dp).background(Dilla.colors.cardEdge))
                AddRow(Words.joinTitle(), Words.c1C3ServerByInvite(), isRound = true) { send(HomeAction.JoinServer) }
                AddRow(Words.c1C3ServerAddAnInstance(), Words.c1C3ServerSignIn(), isRound = false) { send(HomeAction.AddInstance) }
                DillaText(Words.c1C3ServerANewServerIsMade(), Type.`interface`, Modifier.padding(start = Sizes.dropdownRowPadding, top = Sizes.listPadding, end = Sizes.dropdownRowPadding, bottom = Sizes.rowPreviewGap), Dilla.colors.textQuiet)
            }
        }
    }
}

/** Whose servers come next, and as whom this phone is there. The two are one stop. Held, or by its action, it asks whether to remove the instance. */
@Composable
private fun InstanceLine(group: InstanceGroup, onRemove: () -> Unit) {
    val held by rememberUpdatedState(onRemove)
    // no role: it is a heading, and a reader has the same as an action.
    Column(Modifier.pointerInput(Unit) { detectTapGestures(onLongPress = { held() }) }.padding(horizontal = Sizes.dropdownRowPadding)) {
        val removeIt = Words.c3Remove()
        val place = placeOf(group.instance, group.handle)
        val quiet = Dilla.colors.textQuiet
        val line = Dilla.colors.cardEdge
        val label = Type.micro.copy(weight = Type.body.weight)
        Layout(
            {
                DillaText(group.instance.shown, label, Modifier.unspoken(), quiet)
                DillaText("@${group.handle}", label.copy(capitals = false, tracking = 0f), Modifier.unspoken(), quiet)
                Box(Modifier.background(line))
            },
            Modifier.fillMaxWidth().semantics(mergeDescendants = true) { spokenName = place; heading(); customActions = listOf(CustomAccessibilityAction(removeIt) { onRemove(); true }) },
        ) { (host, handle, rule), room ->
            // Neither name is ever cut: where they do not fit beside each other, the handle goes below.
            val gap = Sizes.dropdownLineGap.roundToPx()
            val loose = room.copy(minWidth = 0, minHeight = 0)
            val who = handle.measure(loose)
            val where = host.measure(loose)
            val rest = room.maxWidth - where.width - who.width - 2 * gap
            val least = Sizes.dropdownInstance.roundToPx()
            if (rest < 0) {
                val high = max(least, where.height + who.height)
                layout(room.maxWidth, high) { where.place(0, (high - where.height - who.height) / 2); who.place(0, (high + where.height - who.height) / 2) }
            } else {
                val between = rule.measure(Constraints.fixed(rest, 1.dp.roundToPx()))
                val high = max(least, max(where.height, who.height))
                layout(room.maxWidth, high) {
                    where.place(0, (high - where.height) / 2)
                    between.place(where.width + gap, high / 2)
                    who.place(room.maxWidth - who.width, (high - who.height) / 2)
                }
            }
        }
        if (!group.reachable) DillaText(group.lastSeen?.let { Words.c3CantBeReachedRightNow(it) } ?: Words.c3CantBeReached(), Type.`interface`, Modifier.padding(bottom = Sizes.rowPreviewGap), Colors.warn)
    }
}

/** One more server or instance. [hint]: by which way. */
@Composable
private fun AddRow(text: String, hint: String, isRound: Boolean, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().heightIn(min = Sizes.dropdownAdd).clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button, onClick = onClick).padding(horizontal = Sizes.dropdownRowPadding, vertical = Sizes.rowPreviewGap),
    Arrangement.spacedBy(Sizes.dropdownRowGap), Alignment.CenterVertically,
) {
    val large = Dilla.look.stacks
    val tile = if (large) Sizes.touchTarget else Sizes.serverTile
    Box(Modifier.size(tile).dashed(DASH, Dilla.colors.controlEdge, if (isRound) tile / 2 else Sizes.radiusDropdown), Alignment.Center) {
        DillaText("+", Type.large.copy(weight = Type.body.weight), Modifier.unspoken(), Colors.textStrong)
    }
    Column(Modifier.weight(1f)) {
        DillaText(text, Type.body, color = Colors.text)
        if (large) DillaText(hint, Type.`interface`, color = Dilla.colors.textQuiet)
    }
    if (!large) DillaText(hint, Type.`interface`, color = Dilla.colors.textQuiet)
}
