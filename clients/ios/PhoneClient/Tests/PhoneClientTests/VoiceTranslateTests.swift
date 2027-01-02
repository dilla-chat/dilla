import Foundation
import PhoneClient
import ScreenFixtures
import ScreenModels
import Testing

/// How the engine's voice records become the screens', compared with `clients/phone-core/cases/voice.json`, which Android reads too.
@Suite struct VoiceTranslateTests {
  private typealias Row = [String: Any]
  private struct Unknown: Error, CustomStringConvertible { let description: String }
  private let instance = Cast.midgard.host
  private let mira = PersonView(id: "11", name: Cast.mira.name, handle: Cast.mira.handle)

  private func rows(_ name: String) throws -> [Row] {
    var folder = URL(filePath: #filePath)
    while folder.lastPathComponent != "clients" { folder.deleteLastPathComponent() }
    let all = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: folder.appending(path: "phone-core/cases/voice.json"))) as? Row)
    return try #require(all[name] as? [Row], "\(name)")
  }

  private func mic(_ word: Any?) throws -> MicView {
    switch word as? String ?? "On" {
    case "On": .on
    case "Muted": .muted
    case "Off": .off
    case "MutedByModerator": .mutedByModerator
    case let other: throw Unknown(description: other)
    }
  }

  private func flag(_ row: Row, _ name: String) -> Bool { row[name] as? Bool == true }

  @Test func theOneSignOfAPerson() throws {
    for row in try rows("people") {
      let view = try #require(row["view"] as? Row)
      let person = Translate.voicePerson(
        VoicePersonView(
          person: mira, isYou: flag(view, "isYou"), speaking: flag(view, "speaking"), muted: flag(view, "muted"), deafened: flag(view, "deafened"),
          mutedByModerator: flag(view, "mutedByModerator"), idle: flag(view, "idle")),
        on: instance)
      #expect("\(person.voice)" == row["mark"] as? String, "\(row)")
      #expect(person.speaking == flag(row, "speaking") && person.you == flag(row, "you"), "\(row)")
    }
  }

  @Test func theCallBar() throws {
    for row in try rows("bar") {
      let phase: CallPhaseView = switch row["phase"] as? String {
      case "Joining": .joining
      case "Live": .live
      case "Rejoining": .rejoining
      case "Ended": .ended
      case let other: throw Unknown(description: other ?? "")
      }
      let end: VoiceEnd? = switch row["end"] as? String {
      case nil: nil
      case "Lost": .lost
      case "Over": .over
      case let other?: throw Unknown(description: other)
      }
      let view = RoomView(channelId: "7", room: Cast.Rooms.lounge, server: Cast.midgard.name, phase: phase, dock: DockView(mic: try mic(row["mic"])), end: end)
      let bar = Translate.callBar(view).map { "\($0.state)" }
      #expect(bar == row["bar"] as? String, "\(row)")
    }
  }

  private func kind(_ word: Any?) throws -> AudioPort.Kind {
    switch word as? String {
    case "mic": .builtInMic
    case "speaker": .speaker
    case "receiver": .receiver
    case "headphones": .headphones
    case "headsetMic": .headsetMic
    case "bluetooth": .bluetoothHFP
    case "bluetoothA2DP": .bluetoothA2DP
    case "bluetoothLE": .bluetoothLE
    case "usb": .usb
    case "car": .car
    case "airPlay": .airPlay
    case let other: throw Unknown(description: "\(other ?? "")")
    }
  }

  /// The room's Outputs sheet from what the system has.
  @Test func whereTheSoundCanGo() throws {
    for row in try rows("outputs") {
      let ports = try (row["ports"] as? [Row] ?? []).enumerated().map { at, port in
        AudioPort(uid: "port\(at)", kind: try kind(port["kind"]), name: port["name"] as? String ?? "")
      }
      let out = AudioPort(uid: "out", kind: try kind(row["out"]), name: row["name"] as? String ?? "")
      let input = (row["in"] as? Int).map { ports[$0] }
      let state = OutputList.of(inputs: ports, route: AudioRoute(out: out, in: input))
      let list: [Row] = try #require(row["list"] as? [Row])
      let expected = try list.map { way -> (Output.Way, Bool) in
        let named = way["name"] as? String ?? ""
        let how: Output.Way =
          switch way["way"] as? String {
          case "speaker": .speaker
          case "earpiece": .earpiece
          case "wired": .wired
          case "bluetooth": .bluetooth(name: named)
          case "other": .other(name: named)
          case let other: throw Unknown(description: "\(other ?? "")")
          }
        return (how, way["inUse"] as? Bool == true)
      }
      #expect(state.outputs.map(\.way) == expected.map(\.0), "\(row)")
      #expect(state.outputs.map(\.inUse) == expected.map(\.1), "\(row)")
      #expect(Set(state.outputs.map(\.id)).count == state.outputs.count, "each once: \(row)")
      #expect(state.more)
    }
  }

  @Test func whatTheSystemsCallShows() throws {
    for row in try rows("systemMuted") {
      let dock = try #require(row["dock"] as? Row)
      let view = DockView(mic: try mic(dock["mic"]), deafened: flag(dock, "deafened"), deafenedByModerator: flag(dock, "deafenedByModerator"))
      #expect(Translate.systemMuted(view) == flag(row, "muted"), "\(row)")
    }
  }

  /// Home lists the voice channels in their places, with their people where the engine has them, and counts who is in voice.
  @Test func voiceChannelsOnHome() {
    let channels = [
      ChannelView(id: "1", name: Cast.Channels.general, kind: .text, position: 1), ChannelView(id: "7", name: Cast.Rooms.lounge, kind: .voice, position: 0),
      ChannelView(id: "8", name: Cast.Rooms.harbour, kind: .voice, position: 2),
    ]
    let home = HomeView(
      loaded: true, servers: [ServerView(id: "2", name: Cast.midgard.name, channels: channels)],
      voiceRows: [VoiceRowView(channelId: "7", serverId: "2", name: Cast.Rooms.lounge, people: [VoicePersonView(person: mira, muted: true)], count: 3)])
    let state = Translate.home(home, status: StatusView(phase: .ready, connection: .online, userId: "10", username: Cast.ada.handle), instance: instance)
    guard case .ready(let rows) = state.rows, rows.count == 3, case .voice(let lounge) = rows[0], case .channel = rows[1], case .voice(let harbour) = rows[2] else {
      Issue.record("\(state.rows)")
      return
    }
    #expect(lounge.count == 3 && lounge.people.map(\.voice) == [.muted] && harbour.count == 0 && harbour.people.isEmpty)
    #expect(state.server?.inVoice == 3)
  }
}
