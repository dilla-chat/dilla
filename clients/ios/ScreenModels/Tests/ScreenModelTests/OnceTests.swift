import Foundation
import ScreenModels
import Testing

@Suite struct OnceTests {
  private struct Row: Identifiable, Equatable {
    let id: Int
    let word: String
  }

  @Test func eachIdStandsWhereItStoodFirst() {
    let rows = [Row(id: 2, word: "a"), Row(id: 1, word: "b"), Row(id: 2, word: "c"), Row(id: 3, word: "a"), Row(id: 1, word: "b")]
    #expect(rows.eachOnce() == [rows[0], rows[1], rows[3]])
    #expect(rows.eachOnce(by: \.word) == [rows[0], rows[1], rows[2]])
    #expect([Row]().eachOnce().isEmpty)
  }

  @Test func whatAFingerFoundShowsNoOldWords() {
    let now = [Row(id: 9, word: "new"), Row(id: 1, word: "removed"), Row(id: 3, word: "c")]
    #expect(now.still([3, 2, 1]) == [.row(now[2]), .gone(2), .row(now[1])])
  }

  @Test func somebodyPickedWhoComesTwiceHidesNobody() {
    let ada = Person(id: RemoteId("ada"), name: "Ada", handle: "ada", initials: "A")
    let picked = Pickable(person: ada, picked: true)
    #expect(NewDmState(query: "a", people: .ready([picked, picked]), chosen: 2).hidesChosen)
  }

  /// Rows come from several instances and lists, and one that comes twice ends the app or is drawn twice. So every list says in its source that
  /// each comes once: by `eachOnce()` in its first argument or where that name is made, or by a note `// each once: <why>` above it. Places
  /// counted by number cannot come twice.
  @Test func everyListShowsEachOnce() throws {
    let folder = URL(filePath: #filePath).appending(path: "../../../../DillaUI/Sources/DillaUI").standardized
    let files = try #require(FileManager.default.enumerator(at: folder, includingPropertiesForKeys: nil)).compactMap { $0 as? URL }.filter { $0.pathExtension == "swift" }
    #expect(files.count > 40)
    var lists = 0
    for file in files where !file.path().contains("/Generated/") && file.lastPathComponent != "ComponentsScreen.swift" {
      let source = try String(contentsOf: file, encoding: .utf8)
      lists += source.ranges(of: "ForEach(").count
      #expect(Self.unsure(source) == [], "\(file.lastPathComponent)")
    }
    #expect(lists > 30)
  }

  @Test func theCheckFindsAListThatDoesNotSaySo() {
    #expect(Self.unsure("ForEach(rows) { row in }") == ["rows"])
    #expect(Self.unsure("ForEach(state.rows.filter { $0.isNew }, id: \\.id) { }") == ["state.rows.filter { $0.isNew }"])
    #expect(Self.unsure("let all = rows.eachOnce(), other = 1\nForEach(all) { }\nForEach(rows.eachOnce()) { }\nForEach(0..<3, id: \\.self) { }\nForEach(rows.indices, id: \\.self) { }") == [])
    #expect(Self.unsure("let all = rows.eachOnce()\nForEach(other) { }") == ["other"])
    #expect(Self.unsure("// each once: the page has seen to it.\nForEach(people) { }\n\nForEach(people) { }") == ["people"])
  }

  /// The first arguments of the lists of a source that do not say it.
  private static func unsure(_ source: String) -> [String] {
    let lines = source.components(separatedBy: "\n")
    return lines.indices.flatMap { at -> [String] in
      if at > 0, lines[at - 1].contains("// each once: ") || lines[at].contains("// each once: ") { return [] }
      return lines[at].ranges(of: "ForEach(").map { firstArgument(of: lines[at][$0.upperBound...]) }.filter { list in
        let isCounted = list.hasPrefix("[") || list.contains(/\.(?:indices|allCases)(?![A-Za-z])|\.\.[.<]|stride\(/)
        let isMadeSo = lines.contains { line in line.ranges(of: "\(list) = ").contains { line[$0.upperBound...].prefix { $0 != "," }.contains("eachOnce(") } }
        return !isCounted && !list.contains("eachOnce(") && !isMadeSo
      }
    }
  }
  private static func firstArgument(of rest: Substring) -> String {
    var depth = 0
    return String(rest.prefix { sign in
      if "([{".contains(sign) { depth += 1 }
      if ")]}".contains(sign) { depth -= 1 }
      return depth >= 0 && !(depth == 0 && sign == ",")
    })
  }
}
