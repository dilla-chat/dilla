import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing

/// VoiceOver's two-finger double tap mutes and unmutes the call from any page that shows its bar, wherever the reader is, as it
/// does in the room. Without a call the page does not take it: the system's own (play and pause) is left to it.
@MainActor @Suite(.serialized) struct MagicTapTests {
  private let bar = CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected)

  /// Whether the page took the tap, and what it sent.
  private func tap<State: ScreenState, Action>(_ state: State, _ screen: (Played<State, Action>) -> some View, from label: (String) -> Bool) async throws -> (taken: Bool, sent: [Action]) {
    let model = Played<State, Action>(state), page = await Hosted(screen(model))
    let stop = try #require(page.stops.first { label($0.label) }, "\(page.spoken)")
    let taken = page.magicTap(from: stop)
    return (taken, model.sent)
  }

  @Test func eachPageWithTheCallBarMutesByMagicTap() async throws {
    for inCall in [true, false] {
      var home = Fixtures.atHome
      home.callBar = inCall ? bar : nil
      let homeTap = try await tap(home, HomeState.screen) { $0.hasPrefix("general") }
      #expect(homeTap.sent.contains(.toggleMute) == inCall && homeTap.taken == inCall, "Home, in a call: \(inCall)")
      var dms = Fixtures.conversations
      dms.callBar = inCall ? bar : nil
      let dmsTap = try await tap(dms, DmsState.screen) { $0.hasPrefix("Mira") }
      #expect(dmsTap.sent.contains(.toggleMute) == inCall && dmsTap.taken == inCall, "Messages, in a call: \(inCall)")
      var activity = Fixtures.whatHappened
      activity.callBar = inCall ? bar : nil
      let activityTap = try await tap(activity, ActivityState.screen) { !$0.isEmpty }
      #expect(activityTap.sent.contains(.toggleMute) == inCall && activityTap.taken == inCall, "Activity, in a call: \(inCall)")
      var channel = Fixtures.channel
      channel.callBar = inCall ? bar : nil
      let conversationTap = try await tap(channel, ConversationState.screen) { $0.hasPrefix("Björn") }
      #expect(conversationTap.sent.contains(InConversation(channel.id, .toggleMute)) == inCall && conversationTap.taken == inCall, "a conversation, in a call: \(inCall)")
    }
  }
}
