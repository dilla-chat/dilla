// area: the gateway and HTTP
import Foundation

/// One frame of the gateway: `[op, n, group | null, payload]` (protocol/02 § Gateway frames).
struct Frame: Sendable, Equatable {
  enum Op {
    static let hello: UInt64 = 0, identify: UInt64 = 1, ready: UInt64 = 3, invalidSession: UInt64 = 5, heartbeat: UInt64 = 6
    static let heartbeatAck: UInt64 = 7, reconnect: UInt64 = 8, error: UInt64 = 9, commitAck: UInt64 = 12, accountChanged: UInt64 = 13
    static let handshake: UInt64 = 16, commitNeeded: UInt64 = 17, message: UInt64 = 19, deleted: UInt64 = 21
    static let communityChanged: UInt64 = 54, request: UInt64 = 59, response: UInt64 = 60
    /// What the sync engine is told. The rest is for screens nobody has built.
    static let synced: Set<UInt64> = [accountChanged, handshake, commitNeeded, message, deleted, communityChanged]
  }

  let op: UInt64
  var n: UInt64 = 0
  var group: Data?
  let payload: [Cbor]

  init(_ op: UInt64, group: Data? = nil, _ payload: [Cbor]) {
    (self.op, self.group, self.payload) = (op, group, payload)
  }

  init(decoding data: Data) throws {
    let parts = try Cbor(decoding: data).array(4)
    guard parts.count == 4 else { throw DillaError.decode }
    (op, n, payload) = try (parts[0].uint(), parts[1].uint(), parts[3].array(0))
    group = parts[2] == .null ? nil : try parts[2].bytes(16)
  }

  var encoded: Data { Cbor.array([.uint(op), .uint(n), group.map(Cbor.bytes) ?? .null, .array(payload)]).encoded }

  /// An element of the payload, which a later server may have made longer.
  subscript(_ index: Int) -> Cbor {
    get throws {
      guard index < payload.count else { throw DillaError.decode }
      return payload[index]
    }
  }
}

/// One connection to the gateway, from `hello` to its end. It carries requests and hands over what the server says unasked. A new
/// connection is a new one of these.
actor Gateway {
  /// The largest answer to a request, and the largest request: 16 MiB of body.
  static let largest = 16 << 20 + 16 << 10
  /// A frame before the server named its own bound, and the most it may name.
  private static let first = 131_584, mostNamed = 4 << 20
  private static let wire: UInt64 = 10
  /// So many frames wait for the sync engine. It does without the next ones, and catches up.
  static let queued = 256

  /// What came for the sync engine, in order. It ends with the connection.
  nonisolated let frames: AsyncStream<Frame>
  /// Says that `unread` has a new deletion. One is kept for all that came since the last look.
  nonisolated let deletions: AsyncStream<Void>
  /// How long to wait before a commit nobody asked this phone for: this, and up to `jitter` more.
  nonisolated let backoff: (ms: UInt64, jitter: UInt64)
  private let feed: AsyncStream<Frame>.Continuation
  private let deleted: AsyncStream<Void>.Continuation
  private let socket: GatewaySocket
  private let bound: Int
  private let beat: Duration
  private let unread: Unread
  private var waiting: [UInt64: (changes: Bool, done: CheckedContinuation<(status: Int, body: Data), any Error>)] = [:]
  /// How many requests there were.
  private(set) var asked: UInt64 = 0
  private var newest: UInt64
  private var unanswered = false
  private var missed = false
  /// Why the connection ended.
  private(set) var ended: DillaError?

  /// Says who this is with `token`, and answers when the server is ready. A server that ends the connection between the two
  /// did not take the session: `E_SESSION_REFUSED`.
  static func open(
    _ socket: GatewaySocket, token: String, unread: Unread = Unread(), within limit: Duration = .seconds(15)
  ) async throws -> Gateway {
    let late = Task {
      try await Task.sleep(for: limit)
      await socket.shut()
    }
    defer { late.cancel() }
    do {
      let hello = try await next(socket)
      guard hello.op == Frame.Op.hello else { throw DillaError.decode }
      let offered = try hello.payload.prefix(3).map { try $0.array(0) }
      guard offered.count == 3, offered[0].contains(.uint(wire)), offered[1].contains(.uint(1)), offered[2].contains(.uint(1))
      else { throw DillaError(.version) }
      let (beat, bound) = try (hello[3].uint(), hello[4].uint())
      let backoff = try (hello[7].uint(), hello[8].uint())

      try await socket.send(Frame(Frame.Op.identify, [.text(token), .uint(wire), .uint(1), .uint(1), .uint(0)]).encoded)
      do {
        let ready = try await next(socket)
        if ready.op == Frame.Op.error {
          // It may close at once behind this, and then only the closing arrives.
          let error = try Http.refusal(0, Cbor.array([ready[1], .null, .null]).encoded)
          throw error.code == "E_UNAUTHENTICATED" ? DillaError(.sessionRefused) : error
        }
        guard ready.op == Frame.Op.ready else { throw DillaError(.sessionRefused) }
        let gateway = Gateway(
          socket, backoff: (min(backoff.0, 60_000), min(backoff.1, 60_000)), bound: Int(min(bound, UInt64(mostNamed))),
          beat: .milliseconds(max(1_000, min(beat / 2, 15_000))), newest: ready.n, unread: unread)
        await gateway.start()
        return gateway
      } catch let error as DillaError where error == DillaError(.network) {
        throw DillaError(.sessionRefused)
      }
    } catch {
      await socket.shut()
      throw error
    }
  }

  private static func next(_ socket: GatewaySocket) async throws -> Frame {
    let data = try await socket.receive()
    guard data.count <= first else { throw DillaError(.tooLarge) }
    return try Frame(decoding: data)
  }

  private init(_ socket: GatewaySocket, backoff: (UInt64, UInt64), bound: Int, beat: Duration, newest: UInt64, unread: Unread) {
    (self.socket, self.backoff, self.bound, self.beat, self.newest) = (socket, backoff, bound, beat, newest)
    self.unread = unread
    (frames, feed) = AsyncStream.makeStream(bufferingPolicy: .bufferingOldest(Gateway.queued))
    (deletions, deleted) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
  }

  private func start() {
    Task {
      do {
        while ended == nil { try took(await socket.receive()) }
      } catch {
        end(error as? DillaError ?? DillaError(.network))
      }
    }
    _ = Task {
      while true {
        try await Task.sleep(for: beat)
        guard ended == nil else { return }
        guard !unanswered else { return end(DillaError(.timeout)) }
        unanswered = true
        post(Frame(Frame.Op.heartbeat, [.uint(newest), .uint(0)]))
      }
    }
  }

  private func took(_ data: Data) throws {
    // The head of a frame of op 60, the one kind that may be large.
    guard data.count <= (data.starts(with: [0x84, 0x18, 0x3c]) ? Gateway.largest : bound) else { throw DillaError(.tooLarge) }
    let frame = try Frame(decoding: data)
    newest = max(newest, frame.n)
    if frame.op == Frame.Op.deleted {
      // From here on the group is not shown: its turn may come long after. The server says it once, so it is kept before the queue
      // can be full, and also when the phone has just left.
      guard let group = frame.group else { throw DillaError.decode }
      let fits = try unread.delete(group, frame[0].uint())
      deleted.yield()
      guard fits else { throw DillaError(.tooLarge) }
    }
    guard ended == nil else { return }
    switch frame.op {
    case Frame.Op.response:
      let (id, status, body) = try (frame[0].uint(), frame[1].uint(), frame[2].bytes())
      waiting.removeValue(forKey: id)?.done.resume(returning: (Int(clamping: status), body))
    case Frame.Op.heartbeatAck: unanswered = false
    case Frame.Op.invalidSession: throw DillaError(.sessionRefused)
    case Frame.Op.reconnect: throw DillaError(.network)
    case let op where Frame.Op.synced.contains(op):
      if case .dropped = feed.yield(frame) {
        missed = true
        unread.markAll()
      }
    default: break
    }
  }

  /// Whether `frames` left something out since the last time somebody asked.
  func hasMissed() -> Bool {
    defer { missed = false }
    return missed
  }

  func close() { end(DillaError(.network)) }

  private func end(_ error: DillaError) {
    guard ended == nil else { return }
    ended = error
    feed.finish()
    deleted.finish()
    // A change may have been made, and nobody will ever say.
    for (_, request) in waiting { request.done.resume(throwing: DillaError(request.changes ? .outcomeUnknown : .network)) }
    waiting = [:]
    Task { await socket.shut() }
  }

  /// Sends a frame nobody answers.
  func post(_ frame: Frame) {
    Task {
      do { try await socket.send(frame.encoded) } catch { end(DillaError(.network)) }
    }
  }

  // MARK: requests

  /// Asks for a route that exists only here (protocol/09 § Socket requests). `key` is what the server knows a repeated change by.
  /// With `patient` a route that is asked too often is asked again after the time the server names, for ten seconds in all.
  @discardableResult
  func call(_ method: String, _ route: String, _ body: Data = Data(), key: Data? = nil, patient: Bool = true) async throws -> Data {
    let key = method == "GET" ? nil : key ?? Data((0..<16).map { _ in UInt8.random(in: .min ... .max) })
    let end = ContinuousClock.now + .seconds(10)
    while true {
      let answer = try await ask(method, route, body, key)
      guard !(200..<300).contains(answer.status) else { return answer.body }
      let refusal = Http.refusal(answer.status, answer.body)
      let wait = Duration.milliseconds(min(refusal.retryAfterMs ?? 1_000, 60_000) + .random(in: 0...250))
      guard answer.status == 429, patient, ContinuousClock.now + wait < end else { throw refusal }
      try await Task.sleep(for: wait)
    }
  }

  private func ask(_ method: String, _ route: String, _ body: Data, _ key: Data?) async throws -> (status: Int, body: Data) {
    guard ended == nil else { throw DillaError(.network) }
    asked += 1
    let id = asked
    let frame = Frame(Frame.Op.request, [.uint(id), .text(method), .text(route), .bytes(body), key.map(Cbor.bytes) ?? .null])
    guard frame.encoded.count <= Gateway.largest else { throw DillaError(.tooLarge) }
    // The server works on one for up to a minute. Whoever is silent for longer is not there.
    let late = Task {
      try await Task.sleep(for: .seconds(75))
      end(DillaError(.timeout))
    }
    defer { late.cancel() }
    return try await withCheckedThrowingContinuation { done in
      waiting[id] = (method != "GET", done)
      post(frame)
    }
  }
}
