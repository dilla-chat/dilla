import DillaUI
import ScreenFixtures
import XCTest

/// Runs over every id of every family that has fixtures, so a new family is swept without a line here. Each id is opened once in
/// each look, moved from its top to its end, and everything that is wrong with it is reported together.
/// TEST_RUNNER_FAMILY=home,voice (raw values of Family) sweeps these alone. TEST_RUNNER_PART=2/5 takes the second fifth of what is
/// left, for machines that share the work. TEST_RUNNER_IDS=D-6.1,Open-1.2 sweeps these alone. TEST_RUNNER_STOPS=<folder> writes there what a reader reads on each page, in order.
@MainActor final class SweepUITests: XCTestCase {
  private let app = XCUIApplication()

  /// The issues of the system's audit that are meant, by id and kind; without an id a text of any page, but no button. Each has its reason. A text that the design lets end in
  /// "…" is not listed here: its component says so with `mayShorten()`.
  private let excused: [(id: String?, kind: XCUIAccessibilityAuditType, text: String?, why: String)] = [
    (nil, .sufficientElementDescription, Cast.midgard.host, "an instance is called by its host, and a person has to see and hear just that"),
    ("K-3-messages:part=cards", .sufficientElementDescription, nil, "a file is called by its name, as somebody gave it"),
    ("K-3-messages:part=field", .textClipped, "Over 25 MB", "it is drawn whole, and goes on in a second line at a larger text"),
    ("K-3-messages:part=field", .sufficientElementDescription, nil, "a file is called by its name, as somebody gave it"),
  ]

  /// Cut texts that the audit reports without saying which element it means: how many it finds on each part of a page, from the top
  /// down, in one look. Each was looked at. One more or one less on any part fails: then somebody has to look again. To find out
  /// which one it is, open the page without `looseLines`: then the audit has its name.
  private let nameless = [("Main", [2, 2]), ("C-1.2", [2]), ("410-1.1", [2]), ("A-7.2", [2]), ("41-3.1", [2])].map { Nameless(id: $0, look: "small", counts: $1, why: "the preview of general and the long channel name, each on one line") } + [
    Nameless(id: "HomeVoice", look: "small", counts: [2, 2, 2], why: "Main's two, the preview of general and the long channel name, on each part: the call bar makes three"),
    Nameless(id: "J-6.3", look: "small", counts: [2, 2, 2], why: "Main's two on each part: the lost call's banner makes three"),
    Nameless(id: "DMs", look: "small", counts: [1], why: "the preview of Mira's message"),
    Nameless(id: "Activity", look: "small", counts: [3, 3], why: "“#general · Midgard Crew”, “#random · Midgard Crew” and “#loot · Midgard Crew”, on a row's first line; the audit fears for it with larger text, where it has a line of its own"),
    Nameless(id: "Activity:state=kinds", look: "small", counts: [4], why: "the same three places, the last of them ends in …, and the “Sam, Lin, Björn” beside the missed call"),
    Nameless(id: "G-1.2", look: "small", counts: [1], why: "the long name of a group"),
    Nameless(id: "K-1-navigation:part=headers", look: "small", counts: [1], why: "the long channel name"),
    Nameless(id: "K-2-rows", look: "small", counts: [2], why: "the preview of general and the long channel name"),
    Nameless(id: "K-2-rows:part=dms", look: "small", counts: [2], why: "a preview and the long name"),
    Nameless(id: "K-2-rows:part=swipes", look: "small", counts: [1], why: "the preview of general"),
    Nameless(id: "K-3-messages:part=cards", look: "small", counts: [1, 1], why: "the text of a preview, which has one line"),
    Nameless(id: "D-6.1", look: "small", counts: [1], why: "the text of a preview, which has one line"),
    Nameless(id: "DM:state=group", look: "small", counts: [1], why: "what the empty field is for, “Message Sam, Lin, Björn”, on its one line as the system's own"),
    Nameless(id: "Open-3.1", look: "small", counts: [2], why: "the long channel name, and what the empty field is for"),
  ]
  private struct Nameless { let id: String, look: String, counts: [Int], why: String }

  /// Pages on which something passes the sides, and why.
  private let passing = ["K-2-rows:part=swipes": "two rows as a finger holds them, in the middle of a swipe"]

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

  private struct Entry { let id: String, looks: [Look], spoken: [String], isListed: Bool }

  /// What is on the design's list, but for what is still to come, and the pages that are built but not on it yet: these in every look.
  private func entries(of family: Family) -> [Entry] {
    let listed = Catalogue.of(family).filter { !Fixtures.toCome.contains($0.id) }.map { Entry(id: $0.id, looks: $0.looks, spoken: $0.read, isListed: true) }
    return listed + Fixtures.of(family).map(\.id).filter { id in !listed.contains { $0.id == id } }.map { Entry(id: $0, looks: Look.allCases, spoken: [], isListed: false) }
  }

  private func write(_ spoken: [String], of id: String) {
    guard let folder = ProcessInfo.processInfo.environment["STOPS"] else { return }
    let name = id.replacingOccurrences(of: ":", with: "_").replacingOccurrences(of: "=", with: "_")
    XCTAssertNoThrow(try Data(spoken.joined(separator: "\n").utf8).write(to: URL(fileURLWithPath: folder).appending(path: "\(name).txt")))
  }

  override func setUp() async throws { continueAfterFailure = true }
  override func tearDown() async throws { try? FileManager.default.removeItem(at: desk) }

  // MARK: The sweep

  /// Each of the four looks for everything that can be wrong; they differ in how the phone is set and in what the system's audit adds.
  func testEveryScreenAsItIs() {
    sweep(.normal, OpenRequest(), [.sufficientElementDescription, .trait, .hitRegion]) { entry, found in
      // Whoever builds a listed page has its order written down.
      if entry.isListed { XCTAssertEqual(found.order.spoken, entry.spoken, entry.id) }
      write(found.order.spoken, of: entry.id)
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
    let unheard = try look("probe-unheard")
    XCTAssertEqual(unheard.order.spoken, ["Heard"])
    XCTAssertEqual(unheard.tooSmall, ["Tiny: 30 x 30"], "a finger finds what a reader does not hear")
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
    let row = try look("probe-sideways")
    XCTAssertEqual(row.all, ["too small: Tiny: 30 x 30"], "a row that is moved sideways, wrong at its end")
    XCTAssertEqual(try look("probe-sideways-wide").beyondTheSides, ["Tile 2 is never seen whole"])
    XCTAssertEqual(try look("probe-sideways-still").beyondTheSides, (4...8).map { "Tile \($0) is never seen whole" }, "a row that says it is moved, and is not")
    XCTAssertThrowsError(try look("probe-nothing"))
    XCTAssertEqual(try look("probe-only-list").tooSmall, ["Tiny: 30 x 30"], "a page that is a list and nothing else, wrong at its end")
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
  private lazy var screen = XCUIScreen.main.screenshot().image.size
  private lazy var desk = FileManager.default.temporaryDirectory.appending(path: "desk-\(UUID().uuidString)", directoryHint: .isDirectory)

  private func start() {
    XCTAssertNoThrow(try FileManager.default.createDirectory(at: desk, withIntermediateDirectories: true))
    app.launchEnvironment["GALLERY_DESK"] = desk.path
    app.launch()
  }

  /// What was found on all parts of one id, each thing once.
  private struct Findings {
    var tooSmall: [String] = [], unnamed: [String] = [], beyondTheSides: [String] = [], covered: [String] = [], gone: [String] = [], issues: [String] = []
    /// For each part of the page. One that is on two parts is counted on both.
    var nameless: [Int] = []
    var order = ReadingOrder()

    var all: [String] {
      func say(_ what: String, _ found: [String]) -> [String] { found.map { "\(what): \($0)" } }
      return say("too small", tooSmall) + say("no name", unnamed) + say("beyond the sides", beyondTheSides) + say("covered", covered) + say("gone after a pull", gone) + issues
    }
  }

  private func sweep(_ kind: Look, _ request: OpenRequest, _ audits: XCUIAccessibilityAuditType, _ more: (Entry, Findings) -> Void = { _, _ in }) {
    start()
    let size = "\(kind.rawValue)\(request.frame != nil && request.text != nil ? "+large" : "")"
    let ids = ProcessInfo.processInfo.environment["IDS"]?.split(separator: ",").map(String.init)
    for entry in part(of: families.flatMap(entries).filter { $0.looks.contains(kind) && ids?.contains($0.id) != false }) {
      do {
        let found = try look(entry.id, audits, request)
        XCTAssertEqual(found.all, [], entry.id)
        let noted = nameless.first { $0.id == entry.id && $0.look == size }?.counts ?? found.nameless.map { _ in 0 }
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
    request.isReadOut = true
    let drawn = desk.appending(path: "drawn"), expected = Data("\(id)\n\(request.turn ?? "")".utf8)
    try JSONEncoder().encode(request).write(to: desk.appending(path: "ask"), options: .atomic)
    let deadline = Date.now.addingTimeInterval(15)
    while (try? Data(contentsOf: drawn)) != expected {
      guard Date.now < deadline else { throw Failure.notDrawn }
      RunLoop.current.run(until: .now.addingTimeInterval(0.02))
    }
    guard !app.descendants(matching: .any)["not built"].exists else { throw Failure.notBuilt }
    // Right after the start the window may still be opening, and is smaller than the phone: the sides would then be somewhere else for
    // as long as this page is looked at. A page that the board shows on its side is as wide as the phone is high.
    let width = Fixtures.sideways.contains(id) && look.frame == nil ? max(screen.width, screen.height) : min(screen.width, screen.height)
    while abs(app.windows.firstMatch.frame.width - width) > 1 {
      guard Date.now < deadline else { throw Failure.notDrawn }
      RunLoop.current.run(until: .now.addingTimeInterval(0.02))
    }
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
    var found = Findings(), covered: [Int: String] = [:], free: Set<Int> = [], held: Set<Int> = [], lastHeld: Set<Int> = [], aside: [(number: Int, says: String)] = [], whole: Set<Int> = [], seenRows: Set<Int> = []
    func add(_ new: [String], to list: inout [String]) { list += new.filter { !list.contains($0) } }
    func check(_ page: Page) throws {
      guard !page.stops.isEmpty else { throw Failure.empty }
      add(page.tooSmall, to: &found.tooSmall)
      add(page.unnamed, to: &found.unnamed)
      if passing[id] == nil { add(page.beyondTheSides, to: &found.beyondTheSides) }
      guard !audits.isEmpty else { return }
      let (named, nameless) = try issues(id, audits)
      add(named, to: &found.issues)
      found.nameless.append(nameless)
    }
    func place(_ page: Page) {
      held = []
      let numbers = found.order.add(page.stops.map { ($0.isHeard ? "" : ReadingOrder.unheard) + $0.spoken })
      for (at, stop) in page.stops.enumerated() where stop.isSideways {
        if !aside.contains(where: { $0.number == numbers[at] }) { aside.append((numbers[at], "\(stop.name) is never seen whole")) }
        if stop.frame.minX >= bounds.minX - 0.5 && stop.frame.maxX <= bounds.maxX + 0.5 { whole.insert(numbers[at]) }
      }
      for (at, reach) in page.reach {
        switch reach {
        case .free: free.insert(numbers[at])
        case .away: if covered[numbers[at]] == nil { covered[numbers[at]] = "\(page.stops[at].name) off the screen" }
        case .under(let cover):
          covered[numbers[at]] = "\(page.stops[at].name) under \(cover)"
          if page.stops[at].isInList { held.insert(numbers[at]) }
        }
      }
    }

    /// To the end of each row that is moved sideways, once all of its height is on the screen. Slowly: it would else go on by itself
    /// for more than the drag was, and pass a tile that is then never seen whole.
    func moveRows(on page: Page) throws {
      for (at, frame) in page.sideways.enumerated() where !seenRows.contains(at) && !frame.isEmpty && bounds.insetBy(dx: -0.5, dy: -0.5).contains(frame) {
        seenRows.insert(at)
        let row = screen.scrollViews.matching(identifier: Sideways.identifier).element(boundBy: at)
        var before = page.stops
        func pull() {
          row.coordinate(withNormalizedOffset: CGVector(dx: 0.75, dy: 0.5))
            .press(forDuration: 0, thenDragTo: row.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.5)), withVelocity: .slow, thenHoldForDuration: 0.3)
        }
        for step in 0...20 {
          guard step < 20 else { throw Failure.endless }
          pull()
          let now = Page(try screen.snapshot(), in: bounds)
          if now.rests(at: before) { break }
          try check(now)
          place(now)
          before = now.stops
          // The system's audit of cut texts lets a row go back to its beginning.
          if !audits.isEmpty, Page(try screen.snapshot(), in: bounds).rests(at: now.stops) == false { for _ in 0...step { pull() } }
        }
      }
    }

    // Once before the first touch: a pull may close what is on the screen.
    let first = Page(try screen.snapshot(), in: bounds)
    try check(first)
    // The page may be a list itself.
    let all = (([.scrollView, .collectionView].contains(screen.elementType) ? [screen] : []) + screen.scrollViews.allElementsBoundByIndex + screen.collectionViews.allElementsBoundByIndex).filter { $0.identifier != Sideways.identifier }, lists = all.filter { $0.isHittable && first.isFree($0.frame) && first.isFilled($0.frame) }
    // One that only comes onto the screen when another is moved is looked at with that one. And one in which nothing is found is
    // hidden from the reader, as the page behind a sheet is: a finger there would move the sheet.
    let left = all.filter { !lists.contains($0) }.map(\.frame)
    guard !left.contains(where: { bounds.contains(CGPoint(x: $0.midX, y: $0.midY)) && first.isFilled($0) }) else { throw Failure.stuck }
    do {
      for list in lists {
        try move(list, on: screen, in: bounds, from: 0.25, to: 0.85) { page in
          found.gone = first.fixed.subtracting(page.fixed).sorted()
          if !found.gone.isEmpty { throw Failure.closed }
          return false
        }
      }
    } catch Failure.closed { return found }
    let top = lists.isEmpty ? first : Page(try screen.snapshot(), in: bounds)
    place(top)
    lastHeld = held
    try moveRows(on: top)
    // Every part of the page, down to the end of each list. A row on its way behind a bar is covered on one part and free on the next.
    for list in lists {
      try move(list, on: screen, in: bounds, from: 0.85, to: 0.25, small: !held.subtracting(free).isEmpty) { page in
        try check(page)
        place(page)
        try moveRows(on: page)
        // Between a bar at the top and a button that floats at the bottom, a tall row may pass in one move: then a smaller one.
        // Once: what stays covered after it is covered.
        let isSmall = !held.subtracting(free).subtracting(lastHeld).isEmpty
        lastHeld = held
        return isSmall
      }
    }
    if passing[id] == nil { found.beyondTheSides += aside.filter { !whole.contains($0.number) }.map(\.says) }
    found.covered = covered.filter { !free.contains($0.key) }.sorted { $0.key < $1.key }.map(\.value)
    return found
  }

  /// `look` says whether the next move is to be a smaller one.
  private func move(_ list: XCUIElement, on screen: XCUIElement, in bounds: CGRect, from: Double, to: Double, small: Bool = false, _ look: (Page) throws -> Bool) throws {
    var before = Page(try screen.snapshot(), in: bounds).stops, x = 0.5, isSmall = small
    for _ in 0..<60 {
      // Held at the end, so that it stops there: a fling would pass rows that are never looked at.
      // A smaller one in the middle, away from what floats at an end: a short move there would be its tap.
      let (start, end) = isSmall ? (0.5 + (from - 0.5) / 3, 0.5 + (to - 0.5) / 3) : (from, to)
      list.coordinate(withNormalizedOffset: CGVector(dx: x, dy: start))
        .press(forDuration: 0, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: x, dy: end)), withVelocity: .fast, thenHoldForDuration: 0.3)
      let now = Page(try screen.snapshot(), in: bounds)
      if now.rests(at: before) {
        // A field with more lines than it shows moves these. Beside it the list itself moves, or is at its end.
        if x < 0.5 { return }
        x = 0.02
        continue
      }
      x = 0.5
      isSmall = try look(now)
      before = now.stops
    }
    throw Failure.endless
  }

  /// The first look at a long page takes the system's audit long, and it gives up after a while. So each kind has its own time,
  /// and is asked once more. What it finds is never left out.
  private func issues(_ id: String, _ kinds: XCUIAccessibilityAuditType) throws -> (named: [String], nameless: Int) {
    var all: (named: [String], nameless: Int) = ([], 0)
    for kind in [XCUIAccessibilityAuditType.sufficientElementDescription, .trait, .hitRegion, .textClipped] where kinds.contains(kind) {
      var found: (named: [String], nameless: Int)
      do { found = try audit(id, kind) } catch let error as NSError where error.domain == "com.apple.xcode.xctest.accessibilityAudit" && error.code == -56 {
        found = try audit(id, kind)
      }
      all = (all.named + found.named, all.nameless + found.nameless)
    }
    return all
  }

  private func audit(_ id: String, _ kinds: XCUIAccessibilityAuditType) throws -> (named: [String], nameless: Int) {
    var issues: [String] = [], nameless = 0
    try app.performAccessibilityAudit(for: kinds) { issue in
      let isExcused = self.excused.contains { ($0.id == nil || $0.id == id) && $0.kind == issue.auditType && ($0.text == nil || $0.text == issue.element?.label) && ($0.id != nil || issue.element?.elementType == .staticText) }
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
