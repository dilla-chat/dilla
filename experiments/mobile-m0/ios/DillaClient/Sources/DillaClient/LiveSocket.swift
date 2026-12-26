// area: the gateway and HTTP
import Foundation
#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// The system's own WebSocket. It follows no redirect: the first thing it carries is the session token.
public final class LiveSocket: NSObject, GatewaySocket, URLSessionWebSocketDelegate, @unchecked Sendable {
  private let lock = NSLock()
  // Under the lock:
  private var session: URLSession?
  private var task: URLSessionWebSocketTask?
  private var redirected = false
  private var closed = false
  private var waiting: CheckedContinuation<URLSessionWebSocketTask.Message, any Error>?

  /// Starts to connect. Whether that worked, the first `receive` says.
  public init(_ url: URL) {
    super.init()
    let session = URLSession(configuration: Http.quiet(), delegate: self, delegateQueue: nil)
    let task = session.webSocketTask(with: url, protocols: ["dilla.v1"])
    #if !canImport(FoundationNetworking)
      // On Linux this is only the size of a buffer, and a large one stops everything. There `receive` counts.
      task.maximumMessageSize = Gateway.largest
    #endif
    (self.session, self.task) = (session, task)
    task.resume()
  }

  public func send(_ frame: Data) async throws {
    guard let task = lock.withLock({ task }) else { throw DillaError(.network) }
    do { try await task.send(.data(frame)) } catch { throw reason(task) }
  }

  public func receive() async throws -> Data {
    guard let task = lock.withLock({ task }) else { throw DillaError(.network) }
    #if canImport(FoundationNetworking)
      // Foundation on Linux hands over every piece of a message, 4 KiB or a fragment, as a message of its own, and does not say
      // where one ends. A frame is one CBOR item, so its own bytes do.
      var (frame, end) = (Data(), CborEnd())
      while !end.reached {
        let piece = try await message(task)
        try end.pass(piece)
        frame.append(piece)
      }
      return frame
    #else
      return try await message(task)
    #endif
  }

  private func message(_ task: URLSessionWebSocketTask) async throws -> Data {
    let message = try await withCheckedThrowingContinuation { (done: CheckedContinuation<URLSessionWebSocketTask.Message, any Error>) in
      let (shut, closed) = lock.withLock {
        if self.task != nil { waiting = done }
        return (self.task == nil, self.closed)
      }
      if shut { return done.resume(throwing: DillaError(.network)) }
      // On Linux this call waits for as long as a server never stops sending. Nobody's own thread may stand still for it.
      DispatchQueue.global().async { task.receive { self.answer($0.mapError { _ in self.reason(task) }) } }
      // What came before the closing is handed over at once.
      if closed { giveUp(task) }
    }
    guard case .data(let bytes) = message else { throw DillaError.decode }
    return bytes
  }

  /// Whoever waits is let go once, by a message or by the end. Foundation on Linux does not always say that a connection ended:
  /// not when nobody was waiting then, and not after `cancel`.
  private func answer(_ result: Result<URLSessionWebSocketTask.Message, any Error>) {
    lock.withLock {
      defer { waiting = nil }
      return waiting
    }?.resume(with: result)
  }

  private func giveUp(_ task: URLSessionWebSocketTask) {
    DispatchQueue.global().asyncAfter(deadline: .now() + 0.2) { self.answer(.failure(self.reason(task))) }
  }

  /// 4003 and 4004 are the server's word that it does not take the session (protocol/02 § Close codes). On Linux the code of a
  /// closing does not arrive.
  private func reason(_ task: URLSessionWebSocketTask) -> DillaError {
    if lock.withLock({ redirected }) { return DillaError(.redirect) }
    return DillaError([4003, 4004].contains(task.closeCode.rawValue) ? .sessionRefused : .network)
  }

  public func shut() async {
    let (task, session) = lock.withLock {
      defer { (self.task, self.session) = (nil, nil) }
      return (self.task, self.session)
    }
    guard let task, let session else { return }
    answer(.failure(DillaError(.network)))
    // Each may wait for the connection on Linux.
    DispatchQueue.global().async {
      task.cancel(with: .normalClosure, reason: nil)
      session.finishTasksAndInvalidate()
    }
  }

  // Foundation on Linux wants this one to be there.
  public func urlSession(_ session: URLSession, webSocketTask: URLSessionWebSocketTask, didOpenWithProtocol protocol: String?) {}
  public func urlSession(
    _ session: URLSession, webSocketTask: URLSessionWebSocketTask, didCloseWith closeCode: URLSessionWebSocketTask.CloseCode,
    reason: Data?
  ) { ended(webSocketTask) }

  public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
    if let task = task as? URLSessionWebSocketTask { ended(task) }
  }

  private func ended(_ task: URLSessionWebSocketTask) {
    lock.withLock { closed = true }
    giveUp(task)
  }

  public func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) {
    lock.withLock { redirected = true }
    completionHandler(nil)
  }
}

/// Finds where one CBOR item ends in bytes that come in pieces, without making anything of them.
struct CborEnd {
  private(set) var reached = false
  /// What came so far. Many small pieces cost far more than their bytes, so each counts as 64 at least.
  private var cost = 0
  /// How many items each open array still waits for.
  private var open: [UInt64] = []
  /// What is left of a string.
  private var string: UInt64 = 0
  /// A length on its way: the major type, the bytes still to come, the value so far.
  private var length: (major: UInt8, left: Int, value: UInt64)?

  /// Refuses what goes on after the end: a frame is a message of its own.
  mutating func pass(_ piece: Data) throws {
    cost += max(piece.count, 64)
    guard cost <= Gateway.largest else { throw DillaError(.tooLarge) }
    var rest = piece[...]
    while let byte = rest.first {
      guard !reached else { throw DillaError.decode }
      if string > 0 {
        let step = Int(min(string, UInt64(rest.count)))
        rest = rest.dropFirst(step)
        string -= UInt64(step)
        if string == 0 { ended() }
        continue
      }
      rest = rest.dropFirst()
      if var now = length {
        now.value = now.value << 8 | UInt64(byte)
        now.left -= 1
        length = now.left > 0 ? now : nil
        if now.left == 0 { try begins(now.major, now.value) }
      } else if byte == 0xf6 {
        ended()
      } else if byte & 0x1f < 24 {
        try begins(byte >> 5, UInt64(byte & 0x1f))
      } else {
        guard byte & 0x1f <= 27 else { throw DillaError.decode }
        length = (byte >> 5, 1 << (byte & 0x1f - 24), 0)
      }
    }
  }

  private mutating func begins(_ major: UInt8, _ value: UInt64) throws {
    switch major {
    case 0: ended()
    case 2, 3: if value == 0 { ended() } else { string = value }
    case 4 where value == 0: ended()
    case 4 where open.count < Cbor.deepest: open.append(value)
    default: throw DillaError.decode
    }
  }

  private mutating func ended() {
    while let left = open.last {
      guard left == 1 else { return open[open.count - 1] = left - 1 }
      open.removeLast()
    }
    reached = true
  }
}
