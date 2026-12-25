import ScreenFixtures
import XCTest

/// Runs over every id of every family that has fixtures, so a new family is swept without a line here.
/// TEST_RUNNER_FAMILY=home (a raw value of Family) sweeps one family alone.
@MainActor final class SweepUITests: XCTestCase {
  private let app = XCUIApplication()

  /// The issues of the system's audit that are meant, by id and kind. Each has its reason.
  private let excused: [(id: String, kind: XCUIAccessibilityAuditType, why: String)] = []

  private var families: [Family] {
    let only = ProcessInfo.processInfo.environment["FAMILY"]
    return Family.allCases.filter { !Fixtures.of($0).isEmpty && (only == nil || only == $0.rawValue) }
  }

  override func setUp() async throws { continueAfterFailure = true }
  override func tearDown() async throws { try? FileManager.default.removeItem(at: desk) }

  // MARK: The sweep

  func testEveryIdOfTheFamilyOpens() throws {
    try sweep { entry in
      try open(entry.id)
      XCTAssertFalse(app.descendants(matching: .any)["not built"].exists, "\(entry.id) has no screen")
    }
  }

  func testNoTextIsCutAtTheLargestSize() throws {
    try sweep(.large) { entry in XCTAssertEqual(try cutTexts(entry.id), [], entry.id) }
  }

  func testEveryTargetIsLargeEnough() throws {
    try sweep { entry in XCTAssertEqual(try pages(entry.id).flatMap(\.tooSmall), [], entry.id) }
  }

  func testEveryControlHasAName() throws {
    try sweep { entry in
      XCTAssertEqual(try pages(entry.id).flatMap(\.unnamed), [], entry.id)
      XCTAssertEqual(try audit(entry.id, [.sufficientElementDescription, .trait]), [], entry.id)
    }
  }

  func testNothingLeavesTheSmallPhone() throws {
    try sweep(.small) { entry in XCTAssertEqual(try pages(entry.id, smallPhone).flatMap(\.beyondTheSides), [], entry.id) }
  }

  func testItIsReadInTheOrderOfTheList() throws {
    try sweep { entry in
      guard !entry.spoken.isEmpty else { return }
      XCTAssertEqual(try readingOrder(entry.id), entry.spoken, entry.id)
    }
  }

  // MARK: The sweep itself, on pages that are wrong on purpose

  func testTheSweepFindsWhatIsWrong() throws {
    start()
    XCTAssertFalse(try cutTexts("probe-cut").isEmpty, "a cut text")
    XCTAssertEqual(try pages("probe-small").flatMap(\.tooSmall), ["Small: 30 x 30"])
    XCTAssertEqual(try pages("probe-unnamed").flatMap(\.unnamed).count, 1)
    XCTAssertEqual(try pages("probe-wide", smallPhone).flatMap(\.beyondTheSides).count, 1)
    XCTAssertEqual(try readingOrder("probe-order"), ["Second", "First"])
    try open("probe-nothing")
    XCTAssertTrue(app.descendants(matching: .any)["not built"].exists)
  }

  func testTheSweepPassesWhatIsRight() throws {
    start()
    XCTAssertEqual(try cutTexts("probe-right"), [])
    XCTAssertEqual(try audit("probe-right", [.sufficientElementDescription, .trait]), [])
    let small = try pages("probe-right", OpenRequest(text: 3.1, frame: smallPhone.frame))
    XCTAssertGreaterThan(small.count, 1, "the page is longer than the phone")
    XCTAssertEqual(small.flatMap { $0.tooSmall + $0.unnamed + $0.beyondTheSides }, [])
    XCTAssertEqual(try readingOrder("probe-right"), ["Right", "Row 1 · 1 new"] + (2...30).map { "Row \($0)" } + ["Send"], "a list that builds its rows late")
  }

  // MARK: How

  private lazy var desk = FileManager.default.temporaryDirectory.appending(path: "desk-\(UUID().uuidString)", directoryHint: .isDirectory)

  private func start() {
    XCTAssertNoThrow(try FileManager.default.createDirectory(at: desk, withIntermediateDirectories: true))
    app.launchEnvironment["GALLERY_DESK"] = desk.path
    app.launch()
  }

  private let smallPhone = OpenRequest(frame: CGSize(width: 360, height: 640))

  private func sweep(_ look: Look = .normal, _ check: (CatalogueEntry) throws -> Void) throws {
    for family in families {
      start()
      for entry in Catalogue.of(family) where entry.looks.contains(look) { try check(entry) }
    }
  }

  /// Opens an id in the running gallery and waits until the app says that it is drawn.
  @discardableResult private func open(_ id: String, _ look: OpenRequest = OpenRequest()) throws -> XCUIElement {
    var request = look
    request.id = id
    request.turn = UUID().uuidString
    let drawn = desk.appending(path: "drawn"), expected = Data("\(id)\n\(request.turn ?? "")".utf8)
    try JSONEncoder().encode(request).write(to: desk.appending(path: "ask"), options: .atomic)
    let deadline = Date.now.addingTimeInterval(15)
    while (try? Data(contentsOf: drawn)) != expected {
      guard Date.now < deadline else { throw NotDrawn(id: id) }
      RunLoop.current.run(until: .now.addingTimeInterval(0.02))
    }
    return app.descendants(matching: .any)["page"].firstMatch
  }

  private struct NotDrawn: Error { let id: String }

  /// The sides of the phone that is asked for: the small one stands in the middle of the large.
  private func bounds(_ look: OpenRequest) -> CGRect {
    let whole = app.windows.firstMatch.frame
    guard let small = look.frame else { return whole }
    return CGRect(x: whole.midX - small.width / 2, y: whole.midY - small.height / 2, width: small.width, height: small.height)
  }

  /// Looks at the page, moves it up and looks again, until it does not move any more.
  private func walk<Found>(_ id: String, _ asked: OpenRequest, _ look: (XCUIElement) throws -> Found) throws -> [Found] {
    let screen = try open(id, asked)
    var found: [Found] = []
    var before = Page(try screen.snapshot(), in: .zero).stops
    for _ in 0..<40 {
      found.append(try look(screen))
      let list = screen.scrollViews.firstMatch.exists ? screen.scrollViews.firstMatch : screen.collectionViews.firstMatch
      guard list.exists else { return found }
      // Held at the end, so that it stops there: a fling would pass rows that are never looked at.
      list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.85))
        .press(forDuration: 0, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25)), withVelocity: .fast, thenHoldForDuration: 0.1)
      let now = Page(try screen.snapshot(), in: .zero).stops
      if now == before { return found }
      before = now
    }
    XCTFail("\(id) has no end")
    return found
  }

  private func pages(_ id: String, _ asked: OpenRequest = OpenRequest()) throws -> [Page] {
    let bounds = bounds(asked)
    return try walk(id, asked) { Page(try $0.snapshot(), in: bounds) }
  }

  private func readingOrder(_ id: String) throws -> [String] {
    var order = ReadingOrder()
    for page in try pages(id) { order.add(page.stops.map(\.spoken)) }
    return order.spoken
  }

  private func cutTexts(_ id: String) throws -> [String] {
    try audit(id, .textClipped, OpenRequest(text: 3.1))
  }

  private func audit(_ id: String, _ kinds: XCUIAccessibilityAuditType, _ asked: OpenRequest = OpenRequest()) throws -> [String] {
    try walk(id, asked) { _ in
      var issues: [String] = []
      try app.performAccessibilityAudit(for: kinds) { issue in
        if !self.excused.contains(where: { $0.id == id && $0.kind == issue.auditType }) { issues.append("\(issue.compactDescription): \(issue.element?.label ?? "")") }
        return true // counted here, so that one id does not stop the others
      }
      return issues
    }.flatMap { $0 }
  }
}
