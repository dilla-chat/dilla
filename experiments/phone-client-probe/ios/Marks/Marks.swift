import Foundation

@_silgen_name("probe_loaded") private func loaded() -> Double

/// The steps of a start, in ms since 1970, as one line of JSON in `marks.jsonl` of the app's own Documents. Numbers only.
enum Marks {
  private static let guarded = NSLock()
  private static var all: [String: Double] = [:]

  static func note(_ step: String) {
    let now = Date.now.timeIntervalSince1970 * 1000
    guarded.withLock { if all[step] == nil { all[step] = now } }
  }

  static func write() {
    var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride, name = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&name, 4, &info, &size, nil, 0) == 0 else { return }
    let t = info.kp_proc.p_starttime
    var line = guarded.withLock { all }
    line["process"] = Double(t.tv_sec) * 1000 + Double(t.tv_usec) / 1000
    line["loaded"] = loaded()
    guard var data = try? JSONSerialization.data(withJSONObject: line, options: .sortedKeys) else { return }
    data.append(10)
    try? data.write(to: URL.documentsDirectory.appending(path: "marks.jsonl"), options: .atomic)
  }
}
