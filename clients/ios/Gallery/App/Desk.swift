import DillaUI
import Foundation
import QuartzCore

/// The folder where the gallery and what drives it leave each other small files: `ask` holds a request in JSON, `drawn` the id
/// that is on the screen (and the request's turn, if it has one), `look` how it is drawn,
/// `more` whether the page goes on below, or that it is not built. The app's documents, or the folder in
/// GALLERY_DESK: on a simulator an app and a test see the same disk.
@MainActor final class Desk {
  private let folder: URL
  private var watch: (any DispatchSourceFileSystemObject)?

  init() {
    folder = ProcessInfo.processInfo.environment["GALLERY_DESK"].map { URL(filePath: $0, directoryHint: .isDirectory) } ?? .documentsDirectory
    for name in ["drawn", "look", "more"] { try? FileManager.default.removeItem(at: folder.appending(path: name)) }
  }

  func write(_ request: OpenRequest, _ look: LookSettings, more: String) {
    let words = "text=\(look.textFactor) contrast=\(look.contrast ? "on" : "off") motion=\(look.reducedMotion ? "reduced" : "full")"
    try? Data(words.utf8).write(to: folder.appending(path: "look"), options: .atomic)
    try? Data(more.utf8).write(to: folder.appending(path: "more"), options: .atomic)
    // Last: who sees it finds the look too.
    try? Data([request.id ?? "", request.turn].compactMap(\.self).joined(separator: "\n").utf8).write(to: folder.appending(path: "drawn"), options: .atomic)
  }

  /// Calls `open` with every new request that is laid on the desk.
  func listen(_ open: @escaping @MainActor (OpenRequest) -> Void) {
    let ask = folder.appending(path: "ask")
    let opened = Darwin.open(folder.path, O_EVTONLY)
    guard opened >= 0 else { return }
    let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: opened, eventMask: .write, queue: .main)
    source.setEventHandler {
      MainActor.assumeIsolated {
        guard let request = try? JSONDecoder().decode(OpenRequest.self, from: Data(contentsOf: ask)) else { return }
        try? FileManager.default.removeItem(at: ask)
        open(request)
      }
    }
    source.setCancelHandler { close(opened) }
    source.resume()
    watch = source
  }
}

/// Waits until the display has shown a few frames, so that what was laid out is really on the screen.
@MainActor final class Frames {
  private var left: Int
  private var link: CADisplayLink?
  private var done: CheckedContinuation<Void, Never>?

  private init(_ count: Int) { left = count }

  static func wait(_ count: Int) async {
    let frames = Frames(count)
    await withCheckedContinuation { done in
      frames.done = done
      frames.link = CADisplayLink(target: frames, selector: #selector(frames.tick))
      frames.link?.add(to: .main, forMode: .common)
    }
  }

  @objc private func tick() {
    left -= 1
    guard left <= 0 else { return }
    link?.invalidate()
    link = nil
    done?.resume()
    done = nil
  }
}
