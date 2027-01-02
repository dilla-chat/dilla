import DillaUI
import PhoneClient
import ScreenModels
import SwiftUI

/// The page the session is at. Home and the messages stay as they were left while another page is over them.
struct Root: View {
  let session: Session

  var body: some View {
    switch session.place {
    case .opening: Color.clear
    case .start: StartState.screen(session.start)
    case .signIn:
      SignInState.screen(session.signIn)
        .sheet(isPresented: Binding(get: { session.passkeyPage != nil }, set: { if !$0 { session.passkeyPageClosed() } })) {
          if let page = session.passkeyPage { PasskeyPage(page: page) { session.passkeyPageClosed() }.ignoresSafeArea() }
        }
    case .code: CodeState.screen(session.code)
    case .addDevice: AddDeviceState.screen(session.addDevice)
    case .added: AddedState.screen(session.added)
    case .home, .messages, .conversation, .voicePreview, .room:
      ZStack {
        HomeState.screen(session.home).asOneOf(isShown: session.place == .home)
        DmsState.screen(session.messages).asOneOf(isShown: session.place == .messages)
        if session.place == .conversation, let page = session.conversation { ConversationState.screen(page).id(page.state.id) }
        if session.place == .voicePreview, let page = session.preview { VoicePreviewState.screen(page).id(page.state.id) }
        if session.place == .room, let page = session.room { RoomState.screen(page).id(page.state.id) }
      }
    }
  }
}

extension View {
  /// In sight and touched, or neither and not read.
  fileprivate func asOneOf(isShown: Bool) -> some View { opacity(isShown ? 1 : 0).allowsHitTesting(isShown).accessibilityHidden(!isShown) }
}
