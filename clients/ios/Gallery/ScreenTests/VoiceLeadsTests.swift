@testable import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing

/// The voice pages' buttons that lead to a page the app does not have yet are not drawn until it offers them (`offers`): a press
/// on one would do nothing. What the banner or the menu says stays.
@MainActor @Suite(.serialized) struct VoiceLeadsTests {
  private let lounge = RemoteId("lounge")
  private let ada = VoicePerson(person: Person(Cast.ada), you: true), bjorn = VoicePerson(person: Person(Cast.bjorn))

  private func preview(_ door: Door, _ offers: Set<VoiceLead>) async -> [String] {
    let state = VoicePreviewState(id: lounge, room: Cast.Rooms.lounge, server: Cast.midgard.name, people: [bjorn], door: door, offers: offers)
    return await Hosted(VoicePreviewState.screen(Played<VoicePreviewState, PreviewAction>(state))).stops.map(\.label)
  }

  private func room(banner: RoomBanner? = nil, sheet: RoomSheet? = nil, _ offers: Set<VoiceLead>) async -> [String] {
    let state = RoomState(
      id: lounge, room: Cast.Rooms.lounge, server: Cast.midgard.name, people: [bjorn, ada], ping: 24, sheet: sheet, banner: banner,
      paused: banner == .pausedSafetyNumber(name: Cast.mira.name), offers: offers)
    return await Hosted(RoomState.screen(Played<RoomState, RoomAction>(state))).stops.map(\.label)
  }

  /// The call's end takes whoever hears the screen to why, once the heading that says it is there: also when the room opens ended.
  @Test func theEndTakesTheReaderToWhy() async throws {
    let live = RoomState(id: lounge, room: Cast.Rooms.lounge, server: Cast.midgard.name, people: [bjorn, ada], ping: 24)
    let reader = Reader(), model = Played<RoomState, RoomAction>(live)
    let page = await Hosted(RoomState.screen(model), reader: reader)
    #expect(reader.moves.isEmpty, "a live room moves nobody")
    model.state.end = .lost
    await page.settle(frames: 30)
    let why = try page.stop(Words.jTheConnectionWasLost())
    #expect(reader.moves.last.map { $0 === why.element } == true, "\(reader.moves.map { $0?.accessibilityLabel })")
    var ended = live
    ended.end = .closed
    let opened = Reader(), again = await Hosted(RoomState.screen(Played<RoomState, RoomAction>(ended)), reader: opened)
    await again.settle(frames: 30)
    #expect(opened.moves.last.map { $0 === (try? again.stop(Words.voiceRoomThisCallHasEnded()))?.element } == true, "\(opened.moves.map { $0?.accessibilityLabel })")
  }

  @Test func theButtonsWithoutTheirPageAreNotDrawn() async {
    for offered in [false, true] {
      let offers: Set<VoiceLead> = offered ? Set(VoiceLead.allCases) : []
      let changed = await preview(.heldBack(.personChanged(name: Cast.mira.name)), offers)
      #expect(changed.contains("Compare") == offered, "the preview's changed number, offered: \(offered): \(changed)")
      let blocked = await preview(.networkBlocks(instance: Cast.midgard.host), offers)
      #expect(blocked.contains("Contact the host") == offered, "a network that blocks calls: \(blocked)")
      #expect(blocked.contains("Try again"), "\(blocked)")
      let moved = await room(banner: .moved(back: Cast.Rooms.afk), offers)
      #expect(moved.contains { $0.hasPrefix("Back to") && $0.contains(Cast.Rooms.afk) } == offered, "moved by a moderator: \(moved)")
      let paused = await room(banner: .pausedSafetyNumber(name: Cast.mira.name), offers)
      #expect(paused.contains("Compare") == offered, "paused for a changed number: \(paused)")
      let menu = await room(sheet: .personMenu(person: bjorn, volume: 100, mutedForMe: false), offers)
      for row in ["Profile", "Message", "Block"] { #expect(menu.contains(row) == offered, "the person menu's \(row): \(menu)") }
      #expect(menu.contains("Mute for me"), "\(menu)")
    }
  }
}
