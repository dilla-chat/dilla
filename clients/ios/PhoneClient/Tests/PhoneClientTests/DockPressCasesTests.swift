import Foundation
import PhoneClient
import ScreenModels
import Testing

/// The shared table for both phones: `clients/phone-core/cases/voice.json`, press, one test per case.
typealias CaseRow = [String: Any]

enum SharedCases {
  struct Unknown: Error, CustomStringConvertible { let description: String }

  /// The cases of a section, by name: read once, and in the file's order.
  static func cases(_ section: String) -> [(name: String, row: CaseRow)] {
    var folder = URL(filePath: #filePath)
    while folder.lastPathComponent != "clients" { folder.deleteLastPathComponent() }
    guard let data = try? Data(contentsOf: folder.appending(path: "phone-core/cases/voice.json")),
      let all = try? JSONSerialization.jsonObject(with: data) as? CaseRow, let part = all[section] as? CaseRow,
      let cases = part["cases"] as? [CaseRow]
    else { return [] }
    return cases.map { ($0["name"] as? String ?? "", $0) }
  }

  /// Whether a sequence case presses the dock's buttons.
  static func hasPresses(_ row: CaseRow) -> Bool { (row["events"] as? [CaseRow] ?? []).contains { $0["press"] != nil } }
}

@Suite struct DockPressCasesTests {
  static var names: [String] { SharedCases.cases("press").map(\.name) }

  @Test func theTableIsRead() { #expect(Self.names.count >= 12) }

  @Test(arguments: names) func aCase(_ name: String) throws {
    let row = try #require(SharedCases.cases("press").first { $0.name == name }?.row)
    let steps = try #require(row["steps"] as? [CaseRow])
    var presses = DockPresses(room: DockState())
    for (index, step) in steps.enumerated() {
      let at = "step \(index + 1)"
      if let room = step["room"] as? CaseRow {
        presses.read(try dock(room))
      }
      if step["answered"] as? Bool == true { presses.answered(presses.count) }
      if let button = step["press"] as? String {
        let sent = presses.press(button == "microphone" ? .microphone : .headset)?.send
        #expect(sent == (try send(step["sends"])), "\(at): sends")
      }
      // What the dock draws after the step: the press while it is unanswered, the room's once every press is answered.
      if let shows = step["shows"] as? CaseRow {
        let (drawn, want) = (presses.drawn, try dock(shows))
        #expect(drawn.mic == want.mic && drawn.deafened == want.deafened, "\(at): shows \(drawn.mic) \(drawn.deafened), not \(want.mic) \(want.deafened)")
      }
    }
  }

  /// A room in the table's words: a field not named is mic On, false.
  private func dock(_ row: CaseRow) throws -> DockState {
    let mic: Mic =
      switch row["mic"] as? String ?? "On" {
      case "On": .on
      case "Muted": .muted
      case "Off": .off
      case "MutedByModerator": .mutedByModerator
      case let other: throw SharedCases.Unknown(description: other)
      }
    return DockState(mic: mic, deafened: row["deafened"] as? Bool ?? false, deafenedByModerator: row["deafenedByModerator"] as? Bool ?? false)
  }

  private func send(_ word: Any?) throws -> DockPresses.Send? {
    guard let row = word as? CaseRow else { return nil }
    if let on = row["mute"] as? Bool { return .mute(on) }
    if let on = row["deafen"] as? Bool { return .deafen(on) }
    throw SharedCases.Unknown(description: "\(row)")
  }
}
