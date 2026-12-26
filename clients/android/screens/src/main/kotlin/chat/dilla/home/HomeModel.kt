package chat.dilla.home

import chat.dilla.model.Banner
import chat.dilla.model.BannerKind
import chat.dilla.model.CallBar
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Mark
import chat.dilla.model.Person

/** Without a [server] this phone is in none yet, and there are no [rows] to be ready. */
data class HomeState(
    val server: ServerHead?,
    val connection: ConnectionLine?,
    val rows: HomeRows,
    val callBar: CallBar?,
    val tabs: TabMarks,
    val notice: HomeNotice?,
)

/** [mentionsElsewhere]: in the other servers of this phone. */
data class ServerHead(val name: String, val online: Int, val inVoice: Int, val mentionsElsewhere: Int)

sealed interface HomeRows {
    data object Loading : HomeRows
    data object Failed : HomeRows
    data class Ready(val rows: List<HomeRow>) : HomeRows
}

sealed interface HomeRow {
    val id: String

    /** [last]: the last message, for the line below the name. [checking]: what is unread is not known yet, so no count is shown. */
    data class Channel(
        override val id: String,
        val name: String,
        val last: LastMessage?,
        val mark: Mark,
        val isPrivate: Boolean = false,
        val isSlow: Boolean = false,
        val muted: Boolean = false,
        val checking: Boolean = false,
    ) : HomeRow

    /** [count]: how many are there. It can be known before the [people] are, who then are none. */
    data class Voice(override val id: String, val name: String, val people: List<VoicePerson>, val isAfk: Boolean = false, val count: Int = people.size) : HomeRow

    /** Of [total] channels a folded category still shows [shown]: those with something unread. They come after it as rows of their own. */
    data class Category(override val id: String, val name: String, val folded: Boolean, val shown: Int, val total: Int) : HomeRow
}

/** [author] is null where the text says itself who did what. The screen puts the two together, so that neither turns the other's letters round. */
data class LastMessage(val author: String?, val text: String)

/** Someone in a voice channel. The row has room for one sign; which of them comes first is the view's to know. */
data class VoicePerson(
    val person: Person,
    val isYou: Boolean = false,
    val speaking: Boolean = false,
    val live: Boolean = false,
    val microphoneOff: Boolean = false,
    val soundOff: Boolean = false,
)

enum class HomeNotice(override val kind: BannerKind) : Banner {
    /** The instance wants a newer app. */
    AppTooOld(BannerKind.Error),
    /** The app wants a newer instance. */
    InstanceTooOld(BannerKind.Error),
}

enum class HomeTab { Home, Messages, Activity, You }
/** What is unread behind the two tabs that carry a mark. */
data class TabMarks(val messages: Mark, val activity: Mark)
data class TabsState(val active: HomeTab, val marks: TabMarks)

sealed interface TabsAction {
    data class Tab(val tab: HomeTab) : TabsAction
}

sealed interface HomeAction {
    data class OpenChannel(val id: String) : HomeAction
    data class OpenVoice(val id: String) : HomeAction
    data class ToggleCategory(val id: String) : HomeAction
    /** The sheet of a channel, text or voice. */
    data class ChannelActions(val id: String) : HomeAction
    data class MarkRead(val id: String) : HomeAction
    data object OpenServers : HomeAction
    data object Search : HomeAction
    data class Tab(val tab: HomeTab) : HomeAction
    data object TryAgain : HomeAction
}
