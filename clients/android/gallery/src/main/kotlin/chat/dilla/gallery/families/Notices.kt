package chat.dilla.gallery

import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.model.Mic
import chat.dilla.model.Notice
import chat.dilla.notices.ExplainerAction
import chat.dilla.notices.ExplainerOver
import chat.dilla.notices.ExplainerState
import chat.dilla.notices.Need
import chat.dilla.notices.WholeScreen
import chat.dilla.notices.WholeScreenAction
import chat.dilla.notices.WholeScreenState
import chat.dilla.notices.WholeScreenView
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomScreen
import chat.dilla.voice.VoicePreviewScreen

/** The microphone refused for good: the room says so with its banner, and the way to the settings (J2). */
internal val micBlocked = roomOfFive.copy(banner = RoomBanner.MicrophoneBlocked, dock = roomOfFive.dock.copy(mic = Mic.Off))

private fun afterOn(state: WholeScreenState, action: WholeScreenAction): WholeScreenState = when (action) {
    WholeScreenAction.Clear -> state.copy(ask = true)
    WholeScreenAction.CloseQuestion, WholeScreenAction.ClearForGood -> state.copy(ask = false)
    else -> state
}
private fun whole(id: String, screen: WholeScreen) = fixture(id, WholeScreenState(screen, hostContact = true), next = ::afterOn) { shown, send -> WholeScreenView(shown, send) }
private fun explainer(id: String, state: ExplainerState, behind: @androidx.compose.runtime.Composable () -> Unit) =
    fixture<ExplainerState, ExplainerAction>(id, state) { shown, send -> ExplainerOver(shown, send, behind) }

internal val failedSave = channel.copy(notice = Notice.CouldNotSave)
internal val failedAction = main.copy(line = Notice.ActionFailed(Cast.Technical.error))

private val built = listOf(
    explainer("A-9.1", ExplainerState(Need.Microphone(Cast.Rooms.lounge))) { VoicePreviewScreen(preview) {} },
    fixture<chat.dilla.voice.RoomState, chat.dilla.voice.RoomAction>("A-9.2", micBlocked) { shown, send -> RoomScreen(shown, send) },
    explainer("AN5-2.3", ExplainerState(Need.Headset)) { RoomScreen(roomOfFive) {} },
    whole("41-4.1", WholeScreen.AppTooOld(Cast.Hosts.midgard, updateReady = false)),
    whole("41-4.2", WholeScreen.InstanceTooOld(Cast.Hosts.midgard)),
    whole("44-1.1", WholeScreen.SignedOut(Cast.Hosts.midgard)),
    fixture<ConversationState, ConversationAction>("44-6.1", failedSave) { shown, send -> ConversationScreen(shown) { _, action -> send(action) } },
    whole("N-1.1", WholeScreen.Starting),
    whole("N-1.2", WholeScreen.CouldNotStart(Cast.Technical.startError, nothingWritten = true)),
    whole("N-2.1", WholeScreen.DataUnreadable(Cast.Hosts.midgard)),
    fixture<HomeState, HomeAction>("N-2.2", failedAction) { shown, send -> HomeScreen(shown, send) },
)

/**
 * Explainers and whole-screen messages. Later, with what needs them: the notifications explainer (A-8.1) with notifications on the phone; the home network
 * on Android (44-3.*, AN5-1.3) when the app targets Android 17, the first to ask; calls over the lock screen (AN5-2.1) with calls (M4); a phone without a
 * push service (AN5-3.1) with push.
 */
internal val notices = Built(
    fixtures = built,
    later = Catalogue.of(Family.SystemMessages).map { it.id }.toSet() - built.map { it.id }.toSet(),
)
