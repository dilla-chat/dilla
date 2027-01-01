import Foundation
import Testing

import ScreenModels

/// The room's line and what it says by itself, compared with `clients/phone-core/cases/voice.json`, which Android reads too. A word
/// that the table has and this test does not know fails.
@Suite struct VoiceCasesTests {
  private typealias Row = [String: Any]
  private struct Unknown: Error, CustomStringConvertible { let description: String }
  private let host = Host.of("chat.midgard.example")!

  private func rows(_ name: String) throws -> [Row] { try #require(shared("voice")[name] as? [Row], "\(name)") }

  private func mic(_ word: Any?) throws -> Mic {
    switch word as? String ?? "On" {
    case "On": .on
    case "Muted": .muted
    case "Off": .off
    case "MutedByModerator": .mutedByModerator
    case let other: throw Unknown(description: other)
    }
  }

  private func banner(_ value: Any?) throws -> RoomBanner? {
    if value == nil { return nil }
    if let weak = (value as? Row)?["Weak"] as? Int { return .weak(ping: weak) }
    switch value as? String {
    case "Rejoining": return .rejoining
    case "MutedByModerator": return .mutedByModerator
    case "NoMicrophone": return .noMicrophone
    case "MicrophoneBlocked": return .microphoneBlocked
    case "PausedUncheckedDevice": return .pausedUncheckedDevice
    case "OnHoldForPhoneCall": return .onHoldForPhoneCall
    default: throw Unknown(description: "\(value ?? "")")
    }
  }

  private func end(_ value: Any?) throws -> RoomEnd? {
    switch value as? String {
    case nil: nil
    case "Lost": .lost
    case "Over": .over
    case let other?: throw Unknown(description: other)
    }
  }

  private func person(_ name: String) -> VoicePerson {
    VoicePerson(person: Person(id: RemoteId(host, name), name: name, handle: name, initials: "X"), you: name == "you")
  }

  private func room(_ row: Row) throws -> RoomState {
    let cannot = row["cannotTell"] as? Bool == true
    return RoomState(
      id: RemoteId(host, "lounge"), room: "Lounge", server: "Midgard Crew", people: (row["people"] as? [String] ?? []).map(person),
      ping: row["ping"] as? Int, connected: row["connected"] as? Bool ?? true, dock: DockState(mic: try mic(row["mic"])),
      banner: try banner(row["banner"]), end: try end(row["end"]), paused: cannot || row["paused"] as? Bool == true)
  }

  /// What the dock's two switches ask for, from what the dock shows.
  @Test func whatTheDocksSwitchesAsk() throws {
    for row in try rows("toggle") {
      let shown = try #require(row["dock"] as? Row)
      let dock = DockState(
        mic: try mic(shown["mic"]), deafened: shown["deafened"] as? Bool == true, deafenedByModerator: shown["deafenedByModerator"] as? Bool == true)
      let mic: String? = dock.micPress.map { $0 ? "mute" : "unmute" }, headset: String? = dock.headsetPress.map { $0 ? "deafen" : "undeafen" }
      #expect(mic == row["mic"] as? String, "\(row)")
      #expect(headset == row["headset"] as? String, "\(row)")
    }
  }

  @Test func theLineUnderTheRoomsName() throws {
    for row in try rows("line") {
      let line: String = switch try room(row).line {
      case .connected(nil): "connected"
      case .connected: "connectedMs"
      case .weak: "weak"
      case .connecting: "connecting"
      case .paused: "paused"
      case .notConnected: "notConnected"
      }
      #expect(line == row["line"] as? String, "\(row)")
    }
  }

  @Test func whatTheRoomSaysByItself() throws {
    for row in try rows("told") {
      let (before, after) = (try room(try #require(row["before"] as? Row)), try room(try #require(row["after"] as? Row)))
      let told: [String] = RoomNews.between(before, after).map {
        switch $0 {
        case .joined(let name): "joined \(name)"
        case .left(let name): "left \(name)"
        case .microphone(let on): "microphone \(on ? "on" : "muted")"
        }
      }
      let expected = try #require(row["told"] as? [Row]).map { "\($0.first!.key) \($0.first!.value)" }
      #expect(told == expected, "\(row)")
    }
    #expect(RoomNews.between(nil, try room(["people": ["you", "mira"]])).isEmpty, "the first drawing tells nothing")
  }
}
