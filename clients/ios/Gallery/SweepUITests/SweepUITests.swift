import DillaUI
import ScreenFixtures
import XCTest

/// Runs over every id of every family that has fixtures, so a new family is swept without a line here. Each id is opened once in
/// each look, moved from its top to its end, and everything that is wrong with it is reported together.
/// TEST_RUNNER_FAMILY=home (a raw value of Family) sweeps one family alone.
@MainActor final class SweepUITests: XCTestCase {
  private let app = XCUIApplication()

  /// The issues of the system's audit that are meant, by id and kind. Each has its reason. A text that the design lets end in
  /// "…" is not listed here: its component says so with `mayShorten()`.
  private let excused: [(id: String, kind: XCUIAccessibilityAuditType, why: String)] = []

  private var families: [Family] {
    let only = ProcessInfo.processInfo.environment["FAMILY"]
    let found = Family.allCases.filter { !Fixtures.of($0).isEmpty && (only == nil || only == $0.rawValue) }
    if let only, found.isEmpty { XCTFail("no family with fixtures is called \(only)") }
    return found
  }

  override func setUp() async throws { continueAfterFailure = true }
  override func tearDown() async throws { try? FileManager.default.removeItem(at: desk) }

  // MARK: The sweep

  /// Opens; has names, sizes and an order; nothing lies on a control; and a tap works where a control is.
  func testEveryScreenAsItIs() throws {
    sweep(.normal, OpenRequest(), [.sufficientElementDescription, .trait, .hitRegion]) { entry, found in
      XCTAssertEqual(found.tooSmall + found.unnamed + found.covered + found.issues, [], entry.id)
      if !entry.spoken.isEmpty { XCTAssertEqual(found.order.spoken, entry.spoken, entry.id) }
    }
  }

  func testNoTextIsCutAtTheLargestSize() throws {
    sweep(.large, OpenRequest(text: 3.1), .textClipped) { entry, found in XCTAssertEqual(found.issues + found.tooSmall + found.beyondTheSides, [], entry.id) }
  }

  func testNothingLeavesTheSmallPhone() throws {
    sweep(.small, OpenRequest(frame: smallPhone), []) { entry, found in XCTAssertEqual(found.beyondTheSides + found.tooSmall, [], entry.id) }
  }

  func testNothingLeavesTheSmallPhoneAtTheLargestText() throws {
    sweep(.small, OpenRequest(text: 3.1, frame: smallPhone), .textClipped) { entry, found in XCTAssertEqual(found.beyondTheSides + found.tooSmall + found.issues, [], entry.id) }
  }

  // MARK: The sweep itself, on pages that are wrong on purpose

  func testTheSweepFindsWhatIsWrong() throws {
    start()
    XCTAssertFalse(try look("probe-cut", .textClipped).issues.isEmpty, "a cut text")
    XCTAssertEqual(try look("probe-small").tooSmall, ["Small: 30 x 30"])
    XCTAssertEqual(try look("probe-unnamed").unnamed.count, 1)
    XCTAssertEqual(try look("probe-wide", [], OpenRequest(frame: smallPhone)).beyondTheSides.count, 1)
    XCTAssertEqual(try look("probe-order").order.spoken, ["Second", "First"])
    XCTAssertFalse(try look("probe-untouchable", .hitRegion).issues.isEmpty, "a frame that does not take a tap")
    XCTAssertEqual(try look("probe-under").covered, ["Below under Above"])
    XCTAssertEqual(try look("probe-end").tooSmall, ["Tiny: 30 x 30"], "a page that opens at its end")
    XCTAssertFalse(try look("probe-fixed", .textClipped).issues.isEmpty, "a text cut by its height, without …")
    XCTAssertEqual(try look("probe-field").unnamed.count, 1, "an empty field with a placeholder and no label: the system's audit lets it pass")
    XCTAssertThrowsError(try look("probe-nothing"))
  }

  func testTheSweepPassesWhatIsRight() throws {
    start()
    let right = try look("probe-right", [.textClipped, .sufficientElementDescription, .trait, .hitRegion])
    XCTAssertEqual(right.tooSmall + right.unnamed + right.covered + right.beyondTheSides + right.issues, [])
    // Row 20 is called like the one before it: a text may stand on a screen twice.
    let rows = ["Row 1 · 1 new"] + (2...30).map { "Row \($0 == 20 ? 19 : $0)" }
    XCTAssertEqual(right.order.spoken, ["Right"] + rows + ["Sounds · On", "Send"], "a list that builds its rows late")
    let small = try look("probe-right", [], OpenRequest(text: 3.1, frame: smallPhone))
    XCTAssertEqual(small.tooSmall + small.unnamed + small.covered + small.beyondTheSides, [])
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
    var tooSmall: [String] = [], unnamed: [String] = [], beyondTheSides: [String] = [], covered: [String] = [], issues: [String] = []
    var order = ReadingOrder()
  }

  private func sweep(_ kind: Look, _ request: OpenRequest, _ audits: XCUIAccessibilityAuditType, _ check: (CatalogueEntry, Findings) -> Void) {
    for family in families {
      start()
      for entry in Catalogue.of(family) where entry.looks.contains(kind) {
        do {
          check(entry, try look(entry.id, audits, request))
        } catch {
          XCTFail("\(entry.id): \(error)")
          start() // the others are looked at all the same
        }
      }
    }
  }

  private enum Failure: Error { case notDrawn, notBuilt, empty, endless }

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
    var found = Findings(), covered: Set<String> = [], free: Set<String> = []
    func add(_ new: [String], to list: inout [String]) { list += new.filter { !list.contains($0) } }
    try walk(screen) { stops in
      let page = Page(stops, in: bounds)
      guard !page.stops.isEmpty else { throw Failure.empty }
      add(page.tooSmall, to: &found.tooSmall)
      add(page.unnamed, to: &found.unnamed)
      add(page.beyondTheSides, to: &found.beyondTheSides)
      found.order.add(page.stops.map(\.spoken))
      covered.formUnion(page.covered.covered)
      free.formUnion(page.covered.free)
      if !audits.isEmpty { add(try issues(id, audits), to: &found.issues) }
    }
    found.covered = covered.filter { one in !free.contains { one.hasPrefix("\($0) under ") } }.sorted()
    return found
  }

  /// Shows every part of the page: each list that a finger can reach is moved to its top and then down to its end.
  private func walk(_ screen: XCUIElement, _ look: (XCUIElementSnapshot) throws -> Void) throws {
    let lists = (screen.scrollViews.allElementsBoundByIndex + screen.collectionViews.allElementsBoundByIndex).filter(\.isHittable)
    for list in lists { try move(list, on: screen, from: 0.25, to: 0.85) { _ in } }
    try look(try screen.snapshot())
    for list in lists { try move(list, on: screen, from: 0.85, to: 0.25, look) }
  }

  private func move(_ list: XCUIElement, on screen: XCUIElement, from: Double, to: Double, _ look: (XCUIElementSnapshot) throws -> Void) throws {
    var before = Page(try screen.snapshot(), in: .zero).stops
    for _ in 0..<40 {
      // Held at the end, so that it stops there: a fling would pass rows that are never looked at.
      list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: from))
        .press(forDuration: 0, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: to)), withVelocity: .fast, thenHoldForDuration: 0.1)
      let now = try screen.snapshot(), stops = Page(now, in: .zero).stops
      if stops == before { return }
      try look(now)
      before = stops
    }
    throw Failure.endless
  }

  private func issues(_ id: String, _ kinds: XCUIAccessibilityAuditType) throws -> [String] {
    var issues: [String] = []
    try app.performAccessibilityAudit(for: kinds) { issue in
      let isMeant = self.excused.contains { $0.id == id && $0.kind == issue.auditType }
        || (issue.auditType == .textClipped && issue.element?.identifier == Shortening.identifier)
      if !isMeant { issues.append("\(issue.compactDescription): \(issue.element?.label ?? "")") }
      return true // counted here, so that one id does not stop the others
    }
    return issues
  }
}
