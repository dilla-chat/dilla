package chat.dilla.home

import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Loadable
import chat.dilla.model.NotifyChoice
import chat.dilla.model.OwnTrust
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/** The conversations at the instance whose server is open, the latest first. Offline they stay as they were. [online]: how many people of them are there now. */
data class DmsState(val rows: Loadable<List<DmRow>>, val online: Int, val connection: ConnectionLine?, val callBar: CallBar?, val tabs: TabMarks, val sheet: DmSheet? = null, val ownTrust: OwnTrust? = null)

/** What a person asked for by holding a conversation. */
sealed interface DmSheet {
    /** [notify] is null where the conversation does as the phone's own setting says. */
    data class Actions(val id: RemoteId, val title: String, val isUnread: Boolean, val muted: Boolean, val notify: NotifyChoice?) : DmSheet { override fun toString() = printed(title, isUnread, muted, notify, id = id) }
    /** [failed]: the last choice could not be kept, with this code. The [state] is what holds. */
    data class Notify(val id: RemoteId, val state: NotifyChoiceState.Conversation, val failed: String? = null) : DmSheet { override fun toString() = printed(state, failed, id = id) }
}

sealed interface DmsAction {
    data object OpenDevices : DmsAction
    data class Open(val id: RemoteId) : DmsAction
    /** The sheet of a conversation. */
    data class Actions(val id: RemoteId) : DmsAction
    data class MarkRead(val id: RemoteId) : DmsAction
    data class Mute(val id: RemoteId, val on: Boolean) : DmsAction
    /** The sheet for how much notifies. */
    data class AskNotify(val id: RemoteId) : DmsAction
    /** Null: as the phone's own setting says. */
    data class Notify(val id: RemoteId, val choice: NotifyChoice?) : DmsAction
    data object CloseSheet : DmsAction
    /** To choose whom to write to. */
    data object New : DmsAction
    data object Search : DmsAction
    data object TryAgain : DmsAction
    data class Tab(val tab: HomeTab) : DmsAction
    data class OnCall(val action: CallBarAction) : DmsAction
}

/**
 * Whom to write to, of the open server: everybody but the person and the bots. [people] are those that [query] finds, all of them without one.
 * [chosen]: how many are ticked, also of those that the search does not show now. A group has room for [most] with the person in it, and is fixed once it is made.
 */
data class NewDmState(
    val query: String,
    val people: Loadable<List<Pickable>>,
    val chosen: Int,
    /** The conversation is being opened. */
    val opening: Boolean = false,
    /** Until somebody else is picked. */
    val failure: NewDmFailure? = null,
    /** Whether the person is in a server at all. */
    val hasServer: Boolean = true,
    val most: Int = 10,
) {
    val isFull: Boolean get() = chosen >= most - 1
    val button: NewDmButton get() = when (chosen) { 0 -> NewDmButton.Off; 1 -> NewDmButton.Message; else -> NewDmButton.StartGroup }
    /** Off while there is nobody, and where the same people would only be refused again. */
    val canStart: Boolean get() = chosen > 0 && failure != NewDmFailure.CannotReceive && failure != NewDmFailure.TooMany
    /** Some of them are out of sight, by the search. */
    val hidesChosen: Boolean get() = people is Loadable.Ready && people.value.count { it.picked } < chosen
    override fun toString() = printed(query, people, chosen, opening, failure, hasServer, most)
}
data class Pickable(val person: Person, val picked: Boolean)
/** Why no conversation is open. Nothing says more than these. */
sealed interface NewDmFailure {
    /** The answer was lost, or the list did not come after it. With one person it is the same conversation again. A group may have been made, and another try makes a second. */
    data object NoAnswer : NewDmFailure
    /** One of them has no account that takes messages. The instance does not say who. */
    data object CannotReceive : NewDmFailure
    /** More people than this instance allows. */
    data object TooMany : NewDmFailure
    data class Failed(val code: String) : NewDmFailure { override fun toString() = printed(code) }
}
enum class NewDmButton { Off, Message, StartGroup }

sealed interface NewDmAction {
    data object Back : NewDmAction
    data class Search(val query: String) : NewDmAction { override fun toString() = printed(query) }
    data class Pick(val id: RemoteId, val on: Boolean) : NewDmAction
    data object Start : NewDmAction
    data object TryAgain : NewDmAction
}
