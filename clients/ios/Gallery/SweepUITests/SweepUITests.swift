import DillaUI
import ScreenFixtures
import XCTest

/// Runs over every id of every family that has fixtures, so a new family is swept without a line here. Each id is opened once in
/// each look, moved from its top to its end, and everything that is wrong with it is reported together.
/// TEST_RUNNER_FAMILY=home,voice (raw values of Family) sweeps these alone. TEST_RUNNER_PART=2/5 takes the second fifth of what is
/// left, for machines that share the work.
@MainActor final class SweepUITests: XCTestCase {
  private let app = XCUIApplication()

  /// The issues of the system's audit that are meant, by id and kind. Each has its reason. A text that the design lets end in
  /// "…" is not listed here: its component says so with `mayShorten()`.
  private let excused: [(id: String, kind: XCUIAccessibilityAuditType, why: String)] = []

  /// Cut texts that the audit reports without saying which element it means: how many it finds on a page, in one look. Each was
  /// looked at. One more, or one less, fails: then somebody has to look again.
  private let nameless = ["Main", "C-1.2", "410-1.1"].map { Nameless(id: $0, look: "small", count: 2, why: "the preview of general and the long channel name, each on one line") }
  private struct Nameless { let id: String, look: String, count: Int, why: String }

  private var families: [Family] {
    let only = ProcessInfo.processInfo.environment["FAMILY"]
    let built = Family.allCases.filter { !Fixtures.of($0).isEmpty }
    guard let only else { return built }
    let names = only.split(separator: ",").map(String.init), unknown = names.filter { name in !built.contains { $0.rawValue == name } }
    if names.isEmpty || !unknown.isEmpty { XCTFail("no family with fixtures is called \(unknown.joined(separator: " or "))") }
    return built.filter { names.contains($0.rawValue) }
  }

  /// Every n-th page, so that each part has its share of the slow ones.
  private func part<Item>(of all: [Item]) -> [Item] {
    guard let part = ProcessInfo.processInfo.environment["PART"] else { return all }
    let numbers = part.split(separator: "/").compactMap { Int($0) }
    guard numbers.count == 2, numbers[0] >= 1, numbers[0] <= numbers[1] else {
      XCTFail("a part is written like 2/5, not \(part)")
      return []
    }
    return all.enumerated().filter { $0.offset % numbers[1] == numbers[0] - 1 }.map(\.element)
  }

  override func setUp() async throws { continueAfterFailure = true }
  override func tearDown() async throws { try? FileManager.default.removeItem(at: desk) }

  // MARK: The sweep

  /// Each of the four looks for everything that can be wrong; they differ in how the phone is set and in what the system's audit adds.
  func testEveryScreenAsItIs() {
    sweep(.normal, OpenRequest(), [.sufficientElementDescription, .trait, .hitRegion]) { entry, found in
      if !entry.spoken.isEmpty { XCTAssertEqual(found.order.spoken, entry.spoken, entry.id) }
    }
  }

  func testNoTextIsCutAtTheLargestSize() { sweep(.large, OpenRequest(text: 3.1, looseLines: true), .textClipped) }

  func testNothingLeavesTheSmallPhone() { sweep(.small, OpenRequest(frame: smallPhone, looseLines: true), .textClipped) }

  func testNothingLeavesTheSmallPhoneAtTheLargestText() { sweep(.small, OpenRequest(text: 3.1, frame: smallPhone, looseLines: true), .textClipped) }

  // MARK: The sweep itself, on pages that are wrong on purpose

  func testTheSweepFindsWhatIsWrong() throws {
    start()
    XCTAssertFalse(try look("probe-cut", .textClipped).issues.isEmpty, "a cut text")
    XCTAssertFalse(try look("probe-cut", .textClipped, OpenRequest(text: 3.1, looseLines: true)).issues.isEmpty, "a cut text at the largest size")
    XCTAssertEqual(try look("probe-small").tooSmall, ["Small: 30 x 30"])
    XCTAssertEqual(try look("probe-unnamed").unnamed.count, 1)
    XCTAssertEqual(try look("probe-wide", [], OpenRequest(frame: smallPhone)).beyondTheSides.count, 1)
    XCTAssertEqual(try look("probe-order").order.spoken, ["Second", "First"])
    XCTAssertFalse(try look("probe-untouchable", .hitRegion).issues.isEmpty, "a frame that does not take a tap")
    XCTAssertEqual(try look("probe-under").covered, ["Below under Above"])
    XCTAssertEqual(try look("probe-last").covered, ["Row 30 under Bar"], "a list whose last row stays under a bar")
    XCTAssertEqual(try look("probe-away").covered, ["Below the edge off the screen"], "a button that nothing brings onto the screen")
    XCTAssertEqual(try look("probe-sheet").gone, ["Sheet"], "a sheet that a pull closes: the rest would be looked at on the page behind it")
    XCTAssertThrowsError(try look("probe-stuck"), "a list that no finger reaches")
    XCTAssertEqual(try look("probe-end").tooSmall, ["Tiny: 30 x 30"], "a page that opens at its end")
    XCTAssertFalse(try look("probe-fixed", .textClipped).issues.isEmpty, "a text cut by its height, without …")
    XCTAssertFalse(try look("probe-fixed", .textClipped, OpenRequest(text: 3.1, looseLines: true)).issues.isEmpty, "a text cut by its height at the largest size")
    XCTAssertEqual(try look("probe-field").unnamed.count, 1, "an empty field with a placeholder and no label: the system's audit lets it pass")
    XCTAssertThrowsError(try look("probe-nothing"))
  }

  func testTheSweepPassesWhatIsRight() throws {
    start()
    let right = try look("probe-right", [.textClipped, .sufficientElementDescription, .trait, .hitRegion])
    XCTAssertEqual(right.all, [])
    XCTAssertEqual(try look("probe-on-top", .hitRegion).all, [], "a small button on a large one")
    // Row 20 is called like the one before it: a text may stand on a screen twice.
    let rows = ["Row 1 · 1 new"] + (2...30).map { "Row \($0 == 20 ? 19 : $0)" }
    XCTAssertEqual(right.order.spoken, ["Right"] + rows + ["Sounds · On", "Send"], "a list that builds its rows late")
    let small = try look("probe-right", [], OpenRequest(text: 3.1, frame: smallPhone))
    XCTAssertEqual(small.all, [])
    XCTAssertEqual(try look("probe-shortens", .textClipped).issues, [], "a text that may end in …")
  }

  func testPartsOfAScreenBecomeOneOrder() {
    var order = ReadingOrder()
    for part in [["Top", "A", "B", "A", "Send"], ["Top", "B", "A", "A", "Send"], ["Top", "A", "C", "Send"]] { order.add(part) }
    XCTAssertEqual(order.spoken, ["Top", "A", "B", "A", "A", "C", "Send"])
  }

  // MARK: How

  private let smallPhone = CGSize(width: 360, height: 640)
  private lazy var desk = FileManager.default.temporaryDirectory.appending(path: "desk-\(UUID().uuidString)", directoryHint: .isDirectory)

  private func start() {
    XCTAssertNoThrow(try FileManager.default.createDirectory(at: desk, withIntermediateDirectories: true))
    app.launchEnvironment["GALLERY_DESK"] = desk.path
    app.launch()
  }

  /// What was found on all parts of one id, each thing once.
  private struct Findings {
    var tooSmall: [String] = [], unnamed: [String] = [], beyondTheSides: [String] = [], covered: [String] = [], gone: [String] = [], issues: [String] = []
    /// The most on one part of the page: the same one is found again on the next part.
    var nameless = 0
    var order = ReadingOrder()

    var all: [String] {
      func say(_ what: String, _ found: [String]) -> [String] { found.map { "\(what): \($0)" } }
      return say("too small", tooSmall) + say("no name", unnamed) + say("beyond the sides", beyondTheSides) + say("covered", covered) + say("gone after a pull", gone) + issues
    }
  }

  private func sweep(_ kind: Look, _ request: OpenRequest, _ audits: XCUIAccessibilityAuditType, _ more: (CatalogueEntry, Findings) -> Void = { _, _ in }) {
    start()
    let size = "\(kind.rawValue)\(request.frame != nil && request.text != nil ? "+large" : "")"
    for entry in part(of: families.flatMap(Catalogue.of).filter { $0.looks.contains(kind) }) {
      do {
        let found = try look(entry.id, audits, request)
        XCTAssertEqual(found.all, [], entry.id)
        let noted = nameless.first { $0.id == entry.id && $0.look == size }?.count ?? 0
        XCTAssertEqual(found.nameless, noted, "\(entry.id), \(size): cut texts that the audit does not name")
        more(entry, found)
      } catch {
        XCTFail("\(entry.id): \(error)")
        start() // the others are looked at all the same
      }
    }
  }

  private enum Failure: Error { case notDrawn, notBuilt, empty, endless, stuck, closed }

  /// Opens an id in the running gallery and waits until the app says that it is drawn.
  private func open(_ id: String, _ look: OpenRequest) throws -> XCUIElement {
    var request = look
    request.id = id
    request.turn = UUID().uuidString
    let drawn = desk.appending(path: "drawn"), expected = Data("\(id)\n\(request.turn ?? "")".utf8)
    try JSONEncoder().encode(request).write(to: desk.appending(path: "ask"), options: .atomic)
    let deadline = Date.now.addingTimeInterval(15)
    while (try? Data(contentsOf: drawn)) != expected {
      guard Date.now < deadline else { throw Failure.notDrawn }
      RunLoop.current.run(until: .now.addingTimeInterval(0.02))
    }
    guard !app.descendants(matching: .any)["not built"].exists else { throw Failure.notBuilt }
    return app.descendants(matching: .any)["page"].firstMatch
  }

  /// The sides of the phone that is asked for: the small one stands in the middle of the large.
  private func bounds(_ look: OpenRequest) -> CGRect {
    let whole = app.windows.firstMatch.frame
    guard let small = look.frame else { return whole }
    return CGRect(x: whole.midX - small.width / 2, y: whole.midY - small.height / 2, width: small.width, height: small.height)
  }

  private func look(_ id: String, _ audits: XCUIAccessibilityAuditType = [], _ request: OpenRequest = OpenRequest()) throws -> Findings {
    let screen = try open(id, request)
    let bounds = bounds(request)
    var found = Findings(), covered: [Int: String] = [:], free: Set<Int> = []
    func add(_ new: [String], to list: inout [String]) { list += new.filter { !list.contains($0) } }
    func check(_ page: Page) throws {
      guard !page.stops.isEmpty else { throw Failure.empty }
      add(page.tooSmall, to: &found.tooSmall)
      add(page.unnamed, to: &found.unnamed)
      add(page.beyondTheSides, to: &found.beyondTheSides)
      guard !audits.isEmpty else { return }
      let (named, nameless) = try issues(id, audits)
      add(named, to: &found.issues)
      found.nameless = max(found.nameless, nameless)
    }
    func place(_ page: Page) {
      let numbers = found.order.add(page.stops.map(\.spoken))
      for (at, reach) in page.reach {
        switch reach {
        case .free: free.insert(numbers[at])
        case .away: if covered[numbers[at]] == nil { covered[numbers[at]] = "\(page.stops[at].name) off the screen" }
        case .under(let cover): covered[numbers[at]] = "\(page.stops[at].name) under \(cover)"
        }
      }
    }

    // Once before the first touch: a pull may close what is on the screen.
    let first = Page(try screen.snapshot(), in: bounds)
    try check(first)
    let all = screen.scrollViews.allElementsBoundByIndex + screen.collectionViews.allElementsBoundByIndex, lists = all.filter { $0.isHittable && first.isFree($0.frame) }
    // One that only comes onto the screen when another is moved is looked at with that one. And one in which nothing is found is
    // hidden from the reader, as the page behind a sheet is.
    let left = all.filter { !lists.contains($0) }.map(\.frame)
    guard !left.contains(where: { bounds.contains(CGPoint(x: $0.midX, y: $0.midY)) && first.isFilled($0) }) else { throw Failure.stuck }
    do {
      for list in lists {
        try move(list, on: screen, in: bounds, from: 0.25, to: 0.85) { page in
          found.gone = first.fixed.subtracting(page.fixed).sorted()
          if !found.gone.isEmpty { throw Failure.closed }
        }
      }
    } catch Failure.closed { return found }
    place(lists.isEmpty ? first : Page(try screen.snapshot(), in: bounds))
    // Every part of the page, down to the end of each list. A row on its way behind a bar is covered on one part and free on the next.
    for list in lists {
      try move(list, on: screen, in: bounds, from: 0.85, to: 0.25) { page in
        try check(page)
        place(page)
      }
    }
    found.covered = covered.filter { !free.contains($0.key) }.sorted { $0.key < $1.key }.map(\.value)
    return found
  }

  private func move(_ list: XCUIElement, on screen: XCUIElement, in bounds: CGRect, from: Double, to: Double, _ look: (Page) throws -> Void) throws {
    var before = Page(try screen.snapshot(), in: bounds).stops
    for _ in 0..<40 {
      // Held at the end, so that it stops there: a fling would pass rows that are never looked at.
      list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: from))
        .press(forDuration: 0, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: to)), withVelocity: .fast, thenHoldForDuration: 0.1)
      let now = Page(try screen.snapshot(), in: bounds)
      if now.stops == before { return }
      try look(now)
      before = now.stops
    }
    throw Failure.endless
  }

  private func issues(_ id: String, _ kinds: XCUIAccessibilityAuditType) throws -> (named: [String], nameless: Int) {
    var issues: [String] = [], nameless = 0
    try app.performAccessibilityAudit(for: kinds) { issue in
      let isExcused = self.excused.contains { $0.id == id && $0.kind == issue.auditType }
        || (issue.auditType == .textClipped && issue.element?.identifier == Shortening.identifier)
      if issue.auditType == .textClipped, issue.element == nil {
        nameless += 1
      } else if !isExcused {
        issues.append("\(issue.compactDescription): \(issue.element?.label ?? "an element that the system does not name")")
      }
      return true // counted here, so that one id does not stop the others
    }
    return (issues, nameless)
  }
}
