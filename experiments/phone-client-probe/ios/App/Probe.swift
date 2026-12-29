import Foundation
import UIKit
import phone_client_probe

/// What app and helper share.
enum Shared {
  static let group = "group.chat.dilla.m0"
  /// Without links: the store refuses one anywhere in its path.
  static let folder = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)!.resolvingSymlinksInPath()
  static func file(_ name: String) -> URL { folder.appending(path: name) }
}

/// The one lock that app and helper hold for as long as the store is open.
final class StoreLock {
  private var file: Int32 = -1

  func take(seconds: Double) -> Bool {
    let end = Date.now.addingTimeInterval(seconds)
    repeat {
      if file < 0 { file = open(Shared.file("store.lock").path, O_CREAT | O_RDWR, 0o600) }
      if file >= 0 && flock(file, LOCK_EX | LOCK_NB) == 0 { return true }
      usleep(5_000)
    } while Date.now < end
    return false
  }

  func free() {
    if file >= 0 { close(file) }
    file = -1
  }

  /// Whether somebody else could take it now.
  static var isFree: Bool {
    let other = StoreLock()
    defer { other.free() }
    return other.take(seconds: 0)
  }
}

/// Starts the client when the app comes to the front and stops it when it leaves, and writes down when what was there. One line of
/// JSON for each event, in `result.jsonl`: numbers and codes only, no text, name or id.
final class Probe: ObservableObject {
  static let shared = Probe()
  @Published private(set) var names: [String] = []
  @Published private(set) var page: [String] = []

  /// Starting, following and stopping, one after the other.
  private let work = DispatchQueue(label: "probe.work", qos: .userInitiated)
  private let side = DispatchQueue(label: "probe.side", qos: .userInitiated)
  private let guarded = NSLock()
  private var leaving = false
  private let lock = StoreLock()
  private var client: PhoneClient?

  private var isLeaving: Bool { guarded.withLock { leaving } }

  // MARK: Coming

  func come(cold: Bool) {
    let began = cold ? Self.processStart() : Date.now
    guarded.withLock { leaving = false }
    work.async { [self] in
      do { try run(began: began, cold: cold) } catch let ProbeError.Refused(code) { note("failed", ["code": code]) } catch { note("failed", ["code": "E_OTHER"]) }
    }
  }

  private func run(began: Date, cold: Bool) throws {
    func since() -> Double { Date.now.timeIntervalSince(began) * 1000 }
    if isLeaving { return }
    guard client == nil else { return note("failed", ["code": "E_ALREADY"]) }
    note("coming", ["cold": cold, "ms": since()])
    Marks.note("work")
    guard lock.take(seconds: 5) else { return note("failed", ["code": "E_LOCKED"]) }
    let keys = Keys()
    // Another account comes with other keys, and with other channels.
    if try keys.take(from: Shared.file("keys.txt")) { UserDefaults.standard.removeObject(forKey: "last") }
    Marks.note("keys")
    let client: PhoneClient
    do { client = try PhoneClient.start(root: Shared.file("reader").path, keys: keys) } catch { lock.free(); throw error }
    self.client = client
    Marks.note("started")
    Marks.write()
    note("started", ["ms": since()])

    var last = UserDefaults.standard.data(forKey: "last"), opened = false
    func openLast() {
      guard let id = last, !opened else { return }
      opened = true
      side.async { [self] in
        do { try client.openChannel(id: id); note("opened", ["ms": since()]) } catch let ProbeError.Refused(code) {
          UserDefaults.standard.removeObject(forKey: "last")
          note("not opened", ["ms": since(), "code": code])
        } catch {}
      }
    }
    openLast()
    if FileManager.default.fileExists(atPath: Shared.file("send").path) { sendUntilLeaving(client) { last } }

    var hasNames = false, hasAll = false, hasPage = false, seen: [Int] = []
    var state: PhoneState? = client.state()
    while !isLeaving {
      if let s = state {
        // The server's own first channel has no message, and nobody writes there. What this phone sent says nothing of a round.
        let texts = s.home.map(\.last).filter { !$0.isEmpty }, others = texts.filter { !$0.hasPrefix(Self.own) }
        // The writer writes in the server's channels alone.
        let rounds = s.home.filter { !$0.server.isEmpty && !$0.last.isEmpty && !$0.last.hasPrefix(Self.own) }.map { Self.round($0.last) }
        if !hasNames && !s.home.isEmpty {
          hasNames = true
          let known = since()
          show(names: s.home.map(\.name)) { self.note("names", ["ms": since(), "known_ms": known, "rows": s.home.count]) }
        }
        // Direct messages come before the server's channels do.
        if !hasAll && s.home.count >= Self.groups {
          hasAll = true
          show(names: s.home.map(\.name)) { self.note("all names", ["ms": since(), "rows": s.home.count]) }
        }
        if last == nil, let first = s.home.first(where: { !$0.last.isEmpty && !$0.server.isEmpty }) {
          last = first.id
          UserDefaults.standard.set(first.id, forKey: "last")
        }
        openLast()
        if !hasPage && !s.open.isEmpty {
          hasPage = true
          let known = since()
          show(page: s.open.map(\.body)) { self.note("page", ["ms": since(), "known_ms": known, "rows": s.open.count, "footprint_mb": Self.footprint()]) }
        }
        let now = [Int(s.connection), texts.count, rounds.min() ?? 0, texts.count - others.count]
        if now != seen { note("state", ["ms": since(), "connection": now[0], "groups": now[1], "least": now[2], "own": now[3]]) }
        seen = now
      }
      state = client.nextState(waitMs: 100)
    }
  }

  private func sendUntilLeaving(_ client: PhoneClient, to channel: @escaping () -> Data?) {
    DispatchQueue(label: "probe.send").async { [self] in
      var n = 0, refused = 0
      while !isLeaving {
        guard let id = channel() else { usleep(20_000); continue }
        do { _ = try client.sendText(id: id, text: "\(Self.own) \(Date.now.timeIntervalSince1970)"); n += 1 } catch { refused += 1; usleep(20_000) }
      }
      note("sent", ["count": n, "refused": refused])
    }
  }

  /// What the page shows is on the screen when the main thread comes back to `then`.
  private func show(names: [String]? = nil, page: [String]? = nil, then: @escaping () -> Void) {
    DispatchQueue.main.async { [self] in
      if let names { self.names = names }
      if let page { self.page = page }
      CATransaction.flush()
      DispatchQueue.main.async(execute: then)
    }
  }

  // MARK: Leaving

  func leave() {
    let began = Date.now
    var task = UIBackgroundTaskIdentifier.invalid
    task = UIApplication.shared.beginBackgroundTask { [self] in
      note("out of time")
      UIApplication.shared.endBackgroundTask(task)
    }
    guarded.withLock { leaving = true }
    note("leaving", ["dtablesize": Int(getdtablesize()), "threads": Self.threads().count, "client_threads": Self.clientThreads()])
    work.async { [self] in
      defer { DispatchQueue.main.async { UIApplication.shared.endBackgroundTask(task) } }
      guard let client else { return note("left", ["ms": Date.now.timeIntervalSince(began) * 1000, "had": false]) }
      self.client = nil
      let answered: Any
      do { answered = try client.stop() } catch let ProbeError.Refused(code) { answered = code } catch { answered = "E_OTHER" }
      if FileManager.default.fileExists(atPath: Shared.file("ledger").path) { writeLedger() }
      lock.free()
      note("left", ["ms": Date.now.timeIntervalSince(began) * 1000, "stop": answered, "lock_free": StoreLock.isFree, "client_threads": Self.clientThreads()])
      // Two seconds in which nothing should run any more, while iOS still counts the app as running.
      let cpu = Self.cpu()
      Thread.sleep(forTimeInterval: 2)
      if isLeaving { note("quiet", ["cpu_ms": Self.cpu() - cpu, "threads": Self.threads().count, "client_threads": Self.clientThreads()]) }
    }
  }

  /// What the store has, for the comparison: hashes and places only. The store is closed, and the lock still held.
  private func writeLedger() {
    do {
      let lines = try ledger(root: Shared.file("reader").path, keys: Keys())
      try lines.joined(separator: "\n").write(to: Shared.file("ledger.txt"), atomically: true, encoding: .utf8)
      note("ledger", ["lines": lines.count])
    } catch let ProbeError.Refused(code) { note("failed", ["code": code]) } catch { note("failed", ["code": "E_OTHER"]) }
  }

  // MARK: What is measured

  /// What `m0-peer seed-host --phone` makes.
  private static let groups = 50
  private static let own = "from the phone"

  private static func round(_ text: String) -> Int {
    let words = text.split(separator: " ", maxSplits: 2)
    return words.count > 1 && words[0] == "round" ? Int(words[1]) ?? 0 : 0
  }

  private static func processStart() -> Date {
    var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride, name = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&name, 4, &info, &size, nil, 0) == 0 else { return .now }
    let t = info.kp_proc.p_starttime
    return Date(timeIntervalSince1970: Double(t.tv_sec) + Double(t.tv_usec) / 1e6)
  }

  /// The processor time of this process so far, in ms.
  private static func cpu() -> Double {
    var use = rusage()
    getrusage(RUSAGE_SELF, &use)
    func ms(_ t: timeval) -> Double { Double(t.tv_sec) * 1000 + Double(t.tv_usec) / 1000 }
    return ms(use.ru_utime) + ms(use.ru_stime)
  }

  private static func threads() -> [String] {
    var list: thread_act_array_t?, count: mach_msg_type_number_t = 0
    guard task_threads(mach_task_self_, &list, &count) == KERN_SUCCESS, let list else { return [] }
    defer { vm_deallocate(mach_task_self_, vm_address_t(bitPattern: list), vm_size_t(Int(count) * MemoryLayout<thread_t>.stride)) }
    return (0..<Int(count)).map { i in
      defer { mach_port_deallocate(mach_task_self_, list[i]) }
      var name = [CChar](repeating: 0, count: 64)
      if let thread = pthread_from_mach_thread_np(list[i]) { pthread_getname_np(thread, &name, name.count) }
      return String(cString: name)
    }
  }

  /// The client's runtime calls its threads `dilla-client-0`.
  private static func clientThreads() -> Int { threads().filter { $0.hasPrefix("dilla-client") }.count }

  private static func footprint() -> Double {
    var info = task_vm_info_data_t(), count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
    let answer = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) } }
    return answer == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : -1
  }

  private let results = NSLock()
  private func note(_ what: String, _ more: [String: Any] = [:]) {
    let line = more.merging(["what": what, "at": Date.now.timeIntervalSince1970 * 1000, "pid": Int(getpid())]) { $1 }
    guard var data = try? JSONSerialization.data(withJSONObject: line, options: .sortedKeys) else { return }
    data.append(10)
    results.withLock {
      let file = open(Shared.file("result.jsonl").path, O_CREAT | O_APPEND | O_WRONLY, 0o600)
      _ = data.withUnsafeBytes { write(file, $0.baseAddress, $0.count) }
      close(file)
    }
  }
}
