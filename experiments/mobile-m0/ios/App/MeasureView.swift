import Foundation
import SwiftUI
import m0_core_ffi

/// Three buttons, one for each step. A driver names the step in the launch arguments instead: `-run open`.
struct MeasureView: View {
  @State private var line = ""
  @State private var busy = false

  var body: some View {
    VStack(spacing: 24) {
      ForEach(Measure.Step.allCases, id: \.self) { step in
        Button(step.rawValue) { start(step) }
          .buttonStyle(.borderedProminent)
          .disabled(busy)
      }
      Text(line).monospacedDigit().multilineTextAlignment(.center)
    }
    .font(.title2)
    .padding()
    .onAppear {
      guard let name = UserDefaults.standard.string(forKey: "run") else { return }
      if let step = Measure.Step(rawValue: name) { start(step) } else { line = "E_RUN" }
    }
  }

  private func start(_ step: Measure.Step) {
    busy = true
    line = "\(step.rawValue) …"
    Task {
      let report = await Measure.run(store: .documentsDirectory.appending(path: "store"), step: step)
      line = Measure.line(report, step)
      busy = false
    }
  }
}

/// Takes the timings of spike a, by the method of `crates/m0-seed/src/measure.rs`, and makes a group. One run does one
/// step and adds it to `measure.json` beside the store's folder:
///  - `open`: from before `M0Core.open` to the answer of `groups()`. Start the app anew for each one.
///  - `pages`: every page of the big channel from the newest to the oldest, then the newest page of each other group.
///  - `selftest`: one `selftestGroupRound`.
/// `starts` counts the finished ones, and `error` holds a code when one failed. The store is the folder `m0-seed` made.
enum Measure {
  enum Step: String, CaseIterable, Sendable { case open, pages, selftest }

  private static let page = 50

  /// Answers the whole report, as it is in `measure.json`.
  static func run(store: URL, step: Step = .open) async -> Data {
    // Off the main thread: every call into the core blocks.
    await Task.detached(priority: .userInitiated) {
      let file = store.deletingLastPathComponent().appending(path: "measure.json")
      var report = (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode(Report.self, from: $0) } ?? Report()
      do {
        switch step {
        case .open: try open(store, &report)
        case .pages: try pages(store, &report)
        case .selftest: try selftest(&report)
        }
      } catch {
        report.error = code(of: error)
      }
      report.starts += 1
      report.fillMeasurements()
      let encoder = JSONEncoder()
      encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
      do {
        let data = try encoder.encode(report)
        try data.write(to: file, options: .atomic) // Whole or not at all: a driver reads it while the app runs.
        return data
      } catch {
        return Data(#"{"error":"E_REPORT"}"#.utf8)
      }
    }.value
  }

  /// What the screen shows for a report.
  static func line(_ data: Data, _ step: Step) -> String {
    guard let report = try? JSONDecoder().decode(Report.self, from: data) else { return "\(step.rawValue): E_REPORT" }
    if let error = report.error { return "\(step.rawValue): \(error)" }
    switch step {
    case .open: return String(format: "open: %.1f ms", report.openMs.last ?? 0)
    case .pages: return String(format: "pages: %d, slowest %.1f ms", report.pages ?? 0, report.pageMs?.max() ?? 0)
    case .selftest:
      guard let round = report.selftest else { return "selftest: E_REPORT" }
      return "created \(round.created), joined \(round.joined), readBack \(round.readBack)"
    }
  }

  private static func open(_ folder: URL, _ report: inout Report) throws {
    let store = try SeededStore(folder)
    let start = ContinuousClock.now
    let core = try store.open()
    let groups = try core.groups()
    let ms = msSince(start)
    try core.shut()
    guard groups.count == store.groups else { throw Refused(code: "E_GROUP_COUNT") }
    report.openMs.append(ms)
    report.openPids.append(ProcessInfo.processInfo.processIdentifier)
  }

  private static func pages(_ folder: URL, _ report: inout Report) throws {
    let store = try SeededStore(folder)
    let core = try store.open()
    let groups = try core.groups()
    var times: [Double] = []
    func read(_ group: Data, before: UInt64) throws -> [TimelineRow] {
      let start = ContinuousClock.now
      let rows = try core.timeline(group: group, beforeSeq: before, limit: UInt32(page))
      times.append(msSince(start))
      guard rows.count == page else { throw Refused(code: "E_PAGE_NOT_FULL") }
      return rows
    }
    var seen = Set<UInt64>()
    var before: UInt64 = 0
    for _ in 0..<(store.bigMessages / page) {
      let rows = try read(store.bigGroup, before: before)
      before = rows[0].seq
      seen.formUnion(rows.map(\.seq))
    }
    guard seen.count == store.bigMessages else { throw Refused(code: "E_MESSAGE_MISSING_OR_TWICE") }
    for group in groups where group.groupId != store.bigGroup { _ = try read(group.groupId, before: 0) }
    report.rssMb = peakRssMb()
    try core.shut()

    // The same as `open`, in a process that has used the library: the difference is what the first use costs.
    let start = ContinuousClock.now
    let again = try store.open()
    _ = try again.groups()
    report.openAgainMs = msSince(start)
    try again.shut()

    report.pageMs = times
    report.pages = times.count
  }

  private static func selftest(_ report: inout Report) throws {
    let round = try selftestGroupRound()
    report.selftest = .init(created: round.created, joined: round.joined, readBack: round.readBack)
  }

  private static func code(of error: Error) -> String {
    switch error {
    case M0Error.Core(let code): code
    case let refused as Refused: refused.code
    default: String(describing: type(of: error)) // The text of any other error may hold data.
    }
  }

  private static func msSince(_ start: ContinuousClock.Instant) -> Double {
    (ContinuousClock.now - start) / .milliseconds(1)
  }

  /// The most memory this process has held.
  private static func peakRssMb() -> Double {
    var usage = rusage()
    getrusage(RUSAGE_SELF, &usage)
    return Double(usage.ru_maxrss) / 1e6 // In bytes on Apple's systems.
  }
}

/// A step that did not do what it must; only the code leaves the app.
private struct Refused: Error { let code: String }

/// What `m0-seed` wrote beside the store.
private struct SeededStore {
  private struct Info: Decodable {
    struct Counts: Decodable {
      let groups: Int
      let big_messages: Int
    }
    let key: String
    let salt: String
    let big_group: String
    let counts: Counts
  }

  let groups: Int
  let bigMessages: Int
  let bigGroup: Data
  private let path: String
  private let key: Data
  private let salt: Data

  init(_ folder: URL) throws {
    guard let text = try? Data(contentsOf: folder.appending(path: "store.json")) else { throw Refused(code: "E_NO_STORE") }
    guard let info = try? JSONDecoder().decode(Info.self, from: text) else { throw Refused(code: "E_STORE_JSON") }
    path = folder.appending(path: "store.db").path(percentEncoded: false)
    (groups, bigMessages) = (info.counts.groups, info.counts.big_messages)
    (key, salt, bigGroup) = (try Self.bytes(info.key), try Self.bytes(info.salt), try Self.bytes(info.big_group))
  }

  func open() throws -> M0Core {
    try M0Core.open(path: path, key: key, salt: salt, header: .readable, lock: .held)
  }

  private static func bytes(_ hex: String) throws -> Data {
    let digits = hex.compactMap(\.hexDigitValue)
    guard digits.count == hex.count, digits.count.isMultiple(of: 2) else { throw Refused(code: "E_STORE_JSON") }
    return Data(stride(from: 0, to: digits.count, by: 2).map { UInt8(digits[$0] << 4 | digits[$0 + 1]) })
  }
}

/// The numbers and what they were measured on. It names the kind of device, never the device or its owner.
private struct Report: Codable {
  struct Round: Codable {
    let created: UInt32
    let joined: UInt32
    let readBack: UInt32

    enum CodingKeys: String, CodingKey {
      case created, joined
      case readBack = "read_back"
    }
  }

  /// One for each criterion that has numbers, with every field `scripts/record.mjs` reads.
  struct Measurement: Codable {
    let id: String
    let measured: Double
    let unit: String
    let n: Int
    let device, model, system, build, app_build: String
    let simulator: Bool
  }

  var device = Self.isSimulator ? "ios-simulator" : "iphone"
  var model = Self.modelCode()
  var system = ProcessInfo.processInfo.operatingSystemVersionString.replacing("Version", with: "iOS")
  var simulator = Self.isSimulator
  var build = Self.configuration
  var appBuild = Bundle.main.object(forInfoDictionaryKey: "M0Commit") as? String ?? "unknown"
  var openMs: [Double] = []
  var openPids: [Int32] = []
  var openAgainMs: Double?
  var pageMs: [Double]?
  var pages: Int?
  var rssMb: Double?
  var selftest: Round?
  var starts = 0
  var error: String?
  var measurements: [Measurement] = []

  enum CodingKeys: String, CodingKey {
    case device, model, system, simulator, build, pages, selftest, starts, error, measurements
    case appBuild = "app_build"
    case openMs = "open_ms"
    case openPids = "open_pids"
    case openAgainMs = "open_again_ms"
    case pageMs = "page_ms"
    case rssMb = "rss_mb"
  }

  mutating func fillMeasurements() {
    func one(_ id: String, _ measured: Double, _ unit: String, _ n: Int) -> Measurement {
      Measurement(
        id: id, measured: measured, unit: unit, n: n, device: device, model: model, system: system, build: build,
        app_build: appBuild, simulator: simulator)
    }
    measurements = []
    if let slowest = openMs.max() { measurements.append(one("a1", slowest, "ms", openMs.count)) }
    if let times = pageMs, let slowest = times.max() { measurements.append(one("a2", slowest, "ms", times.count)) }
    if let round = selftest { measurements.append(one("a3", Double(min(round.created, round.joined)), "count", 1)) }
  }

  private static var isSimulator: Bool {
    #if targetEnvironment(simulator)
      true
    #else
      false
    #endif
  }

  /// Of the app. The library is release code always (build-ios.sh).
  private static var configuration: String {
    #if DEBUG
      "debug"
    #else
      "release"
    #endif
  }

  /// `iPhone18,1`, say; a simulator answers the one it stands for.
  private static func modelCode() -> String {
    if let simulated = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return simulated }
    var info = utsname()
    uname(&info)
    return withUnsafeBytes(of: &info.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
  }
}
