import Foundation
import Synchronization
import Testing

@testable import DillaClient

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

#if canImport(Glibc)
  import Glibc
#else
  import Darwin
#endif

/// One at a time: how soon a flood ends depends on what else the computer does.
@Suite(.serialized) struct HttpTests {
  @Test func aRefusalIsItsCodeAndNoText() throws {
    let limited = Cbor.array([.text("E_RATE_LIMITED"), .text("a text for people"), .uint(1500)])
    let error = Http.refusal(429, limited.encoded)
    #expect(error.code == "E_RATE_LIMITED" && error.status == 429 && error.retryAfterMs == 1500)
    #expect(!"\(error)".contains("people"))
  }

  /// The code of a server that is not honest, or no server of ours at all, may be any text.
  @Test(arguments: [
    Cbor.array([.text("E_X says alice"), .text(""), .null]).encoded, Cbor.array([.text("alice"), .text(""), .null]).encoded,
    Data("<html>alice</html>".utf8), Data(),
  ])
  func whatIsNoCodeIsTheStatus(body: Data) { #expect(Http.refusal(502, body).code == "E_HTTP_502") }

  /// The client acts on its own codes and on the core's. The same word from an instance is another error.
  @Test(arguments: ["E_LIST_RACE", "E_STORE_LOCKED", "E_PANICKED", "E_DEVICE_UNLISTED", "E_UMK_CHANGED"])
  func aCodeOfTheInstanceIsNeverTakenForALocalOne(code: String) {
    let answered = Http.refusal(409, Cbor.array([.text(code), .text(""), .null]).encoded)
    #expect(answered.code == code && answered == DillaError(.instance, code))
    #expect(answered != DillaError(code: code) && answered != DillaError(.core, code))
    #expect(DillaError(code: code) != DillaError(.core, code))
  }

  /// The desktop's rule (dilla-client/src/instances.rs, `canonical_instance`), on the text as it was typed. The third is what is
  /// taken when loopback is allowed: the address in its one spelling, or the code.
  @Test(arguments: [
    // One spelling for one instance.
    ("https://chat.example", "https://chat.example", "https://chat.example"),
    ("HTTPS://Chat.EXAMPLE:443/", "https://chat.example", "https://chat.example"),
    ("https://chat.example:8443/", "https://chat.example:8443", "https://chat.example:8443"),
    ("https://chat.example/Team", "https://chat.example/Team", "https://chat.example/Team"),
    ("https://chat.example/a/b%20c/", "https://chat.example/a/b%20c", "https://chat.example/a/b%20c"),
    // Without TLS, only this computer, and only where that is allowed.
    ("http://127.0.0.1:1", "E_INSECURE", "http://127.0.0.1:1"), ("http://[::1]:1/", "E_INSECURE", "http://[::1]:1"),
    ("http://localhost:80", "E_INSECURE", "http://localhost"),
    ("http://127.0.0.1.example", "E_INSECURE", "E_INSECURE"), ("http://localhost.example", "E_INSECURE", "E_INSECURE"),
    ("http://127.0.0.2", "E_INSECURE", "E_INSECURE"), ("http://192.168.1.2", "E_INSECURE", "E_INSECURE"),
    ("http://example.invalid", "E_INSECURE", "E_INSECURE"), ("ws://127.0.0.1", "E_INSECURE", "E_INSECURE"),
    ("ftp://chat.example", "E_INSECURE", "E_INSECURE"),
    // Nothing that names a person, or asks for something.
    ("http://127.0.0.1@chat.example", "E_ADDRESS", "E_ADDRESS"), ("https://a:b@chat.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/?a", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/?", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/#a", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/#", "E_ADDRESS", "E_ADDRESS"),
    // A path that says one thing and means another.
    ("https://chat.example/a/../b", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/./a", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/a/..", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/%2e%2e/a", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/a%2Fb", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/a%5cb", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/a%00", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/\\a", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/assets/", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/assets", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/assets/a", "E_ADDRESS", "E_ADDRESS"),
    // Whitespace and control characters, wherever they are.
    (" https://chat.example", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/a b", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/\n", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/\u{0}", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/\u{2003}a", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/\u{feff}", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/\u{85}", "E_ADDRESS", "E_ADDRESS"),
    // A name outside ASCII, which every platform turns into another one: no host until the shared core does it.
    ("https://stra\u{df}e.example", "E_ADDRESS", "E_ADDRESS"), ("https://\u{3b1}\u{3c2}.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat\u{200d}.example", "E_ADDRESS", "E_ADDRESS"), ("https://chat\u{ad}.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://\u{ff43}hat.example", "E_ADDRESS", "E_ADDRESS"), ("https://stra%C3%9Fe.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat\u{3002}example", "E_ADDRESS", "E_ADDRESS"), ("https://ch%61t.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://xn--strae-oqa.example", "https://xn--strae-oqa.example", "https://xn--strae-oqa.example"),
    // No host, or one that ends in a dot.
    ("https://", "E_ADDRESS", "E_ADDRESS"), ("https:///a", "E_ADDRESS", "E_ADDRESS"), ("chat.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example./", "E_ADDRESS", "E_ADDRESS"), ("", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/" + String(repeating: "a", count: 2100), "E_ADDRESS", "E_ADDRESS"),
  ])
  func anAddressIsTakenAsTheDesktopTakesIt(typed: String, plain: String, loopback: String) async throws {
    for (allowed, expected) in [(false, plain), (true, loopback)] {
      let taken: String
      do { taken = try Address(typed, allowLoopback: allowed).base } catch let error as DillaError { taken = error.code }
      #expect(taken == expected)

      // And through the client's own door no request leaves for one that is refused.
      guard let server = URL(string: typed), server.absoluteString == typed else { continue }
      let asked = Mutex(0)
      let http = Http(server: server, allowLoopback: allowed) { _, _ in
        asked.withLock { $0 += 1 }
        return (Data(), 200)
      }
      _ = try? await http.call("GET", "/v1/instance")
      #expect(asked.withLock { $0 } == (expected.hasPrefix("E_") ? 0 : 1))
    }
  }

  @Test func aRequestLastsAsLongAsOnTheDesktop() {
    #expect(Http.limits("/v1/instance").seconds == 30 && Http.limits("/v1/users/00/device-list").seconds == 30)
    #expect(Http.limits("/v1/backups/1/0").seconds == 120)
  }

  /// An instance may live under a path, beside others' at the same origin. Neither a password nor a token may reach the root.
  @Test(arguments: [("", ""), ("/", ""), ("/team", "/team"), ("/team/", "/team"), ("/a/b%20c/", "/a/b%20c")])
  func theInstancesOwnPathIsKept(typed: String, kept: String) async throws {
    let asked = Mutex<String?>(nil)
    let http = Http(server: try #require(URL(string: "https://chat.example" + typed))) { request, _ in
      asked.withLock { $0 = request.url?.absoluteString }
      return (Data(), 200)
    }
    try await http.call("GET", "/v1/instance")
    #expect(asked.withLock { $0 } == "https://chat.example\(kept)/v1/instance")
    #expect(try http.gateway().absoluteString == "wss://chat.example\(kept)/gateway")
  }

  @Test func theSocketHasTlsExactlyWhenTheServerHas() throws {
    let local = Http(server: try #require(URL(string: "http://127.0.0.1:8443/team")), allowLoopback: true)
    #expect(try local.gateway().absoluteString == "ws://127.0.0.1:8443/team/gateway")
  }

  @Test func aServerThatIsNotThereIsNoAddressInAText() async throws {
    let http = Http(server: try #require(URL(string: "http://127.0.0.1:1")), allowLoopback: true)
    let error = await #expect(throws: DillaError.self) { try await http.call("GET", "/v1/instance") }
    #expect(error.map { "\($0)" } == "E_NETWORK")
  }

  /// 307 sends the same body again: a server that points elsewhere would hand the password on. No route of the client's
  /// redirects, so where it points and what it says do not matter.
  @Test(arguments: ["301", "302", "303", "307", "308"], [true, false])
  func aRedirectIsNotFollowed(status: String, points: Bool) async throws {
    let there = try Listener(head: "HTTP/1.1 200 OK\r\nContent-Length: 0")
    let to = points ? "\r\nLocation: \(there.address)/v1/x" : ""
    let here = try Listener(head: "HTTP/1.1 \(status) Elsewhere\(to)\r\nContent-Length: 2", body: 2)
    await #expect(throws: DillaError(code: "E_REDIRECT")) {
      try await here.http().call("POST", "/v1/x", Cbor.text("a password").encoded, token: "a token")
    }
    #expect(here.asked && !there.asked)
  }

  /// The body of a redirect is not read. Foundation on Linux reads it all before it says a word (results/b.md), and only
  /// the deadline releases the caller; Apple's must do better, so there this is no known issue.
  @Test(arguments: [true, false]) func aRedirectThatNeverEndsHoldsNobody(points: Bool) async throws {
    let to = points ? "\r\nLocation: /v1/y" : ""
    let server = try Listener(head: "HTTP/1.1 307 Temporary\(to)", body: 64 << 20, every: 0.002)
    let start = ContinuousClock.now
    let error = await #expect(throws: DillaError.self) { try await server.http(seconds: 1).call("GET", "/v1/x") }
    #expect(ContinuousClock.now - start < .seconds(3))
    let sent = server.taken
    #if canImport(FoundationNetworking)
      #expect(error == DillaError(code: "E_TIMEOUT"))  // The one that is known. Another would be the client's own fault.
    #endif
    withKnownIssue {
      #expect(error == DillaError(code: "E_REDIRECT"))
      #expect(sent < 16 << 20)
    } when: {
      #if canImport(FoundationNetworking)
        true
      #else
        false
      #endif
    }
  }

  #if canImport(FoundationNetworking)
    /// Foundation on Linux asks about a redirect when all of it has come. An answer after the request was given up ended the
    /// program once ("Received callback for HTTP redirection, but we're not waiting for it"), too rarely to wait for it here.
    @Test(arguments: [false, true]) func aRedirectIsAnsweredOnlyWhileItIsWaitedFor(givenUp: Bool) throws {
      let url = try #require(URL(string: "http://127.0.0.1:1"))
      let answer = Answer(.init())
      let session = URLSession(configuration: .ephemeral)
      if givenUp { answer.end(.failure(DillaError(.timeout))) }
      let answered = Mutex(false)
      let redirect = try #require(HTTPURLResponse(url: url, statusCode: 307, httpVersion: nil, headerFields: nil))
      answer.urlSession(
        session, task: session.dataTask(with: url), willPerformHTTPRedirection: redirect, newRequest: URLRequest(url: url)
      ) { next in
        answered.withLock { $0 = true }
        #expect(next == nil)
      }
      #expect(answered.withLock { $0 } == !givenUp)
    }
  #endif

  /// A cancellation may come at any moment, also while the request is being made. A guard, not a proof: the moment that ended
  /// the program once was a few instructions long, and no run of this has hit it.
  @Test func aCancellationNeverEndsTheProgram() async throws {
    let http = Http(server: try #require(URL(string: "http://127.0.0.1:1")), allowLoopback: true)
    for _ in 0..<2_000 {
      let running = Atomic(false)
      let wait = Duration.nanoseconds(Int.random(in: 0..<250_000))
      await withTaskGroup(of: Void.self) { group in
        group.addTask {
          running.store(true, ordering: .releasing)
          _ = try? await http.call("GET", "/v1/x")
        }
        while !running.load(ordering: .acquiring) { await Task.yield() }
        let start = ContinuousClock.now
        while ContinuousClock.now - start < wait {}
        group.cancelAll()
      }
    }
  }

  /// The server goes on sending as long as somebody reads. Its length may be missing, or true. It takes a breath between
  /// two pieces, as any network does: Foundation on Linux may never get to a cancellation while there is always more to read.
  @Test(arguments: ["200 OK", "404 Not Found", "502 Bad Gateway"], ["", "\r\nContent-Length: 1073741824"])
  func anAnswerOverTheCeilingIsCutOff(status: String, length: String) async throws {
    let server = try Listener(head: "HTTP/1.1 \(status)\(length)", body: 1 << 30, every: 0.0005)
    await #expect(throws: DillaError(code: "E_TOO_LARGE")) { try await server.http().call("GET", "/v1/x", ok: [200, 404]) }
    let sent = try await server.sentWhenClosed()
    print("cut off after \(sent >> 10) KiB: \(status)\(length.isEmpty ? "" : ", declared")")
    #expect(sent < 16 << 20)
  }

  /// Nothing over the ceiling need arrive for the declared length to be refused. The answer has a type, as every one of the
  /// instance's: without one, or with `text/plain`, Apple's Foundation shows an answer only at its 512th byte or its end, to
  /// guess the type from. A server that stops before that is let go at the deadline.
  @Test func aDeclaredLengthIsEnough() async throws {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/cbor\r\nContent-Length: 1099511627776"
    let server = try Listener(head: head, body: 1, thenHolds: true)
    await #expect(throws: DillaError(code: "E_TOO_LARGE")) { try await server.http(seconds: 5).call("GET", "/v1/x") }
  }

  @Test(arguments: [("200 OK", 5 << 20), ("404 Not Found", 16 << 10)])
  func anAnswerAtTheCeilingArrives(status: String, size: Int) async throws {
    for (body, whole) in [(size, true), (size + 1, false)] {
      let server = try Listener(head: "HTTP/1.1 \(status)\r\nContent-Length: \(body)", body: body)
      let answer = try? await server.http().call("GET", "/v1/x", ok: [200, 404])
      #expect(answer?.body.count == (whole ? body : nil))
    }
  }

  /// One byte now and then: the connection is never idle, and the answer never ends.
  @Test func aRequestEndsThoughBytesKeepComing() async throws {
    let server = try Listener(head: "HTTP/1.1 200 OK\r\nContent-Length: 1000", body: 60, piece: 1, every: 0.2)
    let start = ContinuousClock.now
    await #expect(throws: DillaError(code: "E_TIMEOUT")) { try await server.http(seconds: 2).call("GET", "/v1/x") }
    #expect(ContinuousClock.now - start < .seconds(6))
  }

  @Test func aCancelledRequestEndsAtOnce() async throws {
    let server = try Listener(head: "HTTP/1.1 200 OK\r\nContent-Length: 1000", body: 1, thenHolds: true)
    let http = try server.http()
    let request = Task { try await http.call("GET", "/v1/x") }
    try await eventually(within: .seconds(10)) { server.asked ? true : nil }
    let start = ContinuousClock.now
    request.cancel()
    await #expect(throws: CancellationError.self) { try await request.value }
    #expect(ContinuousClock.now - start < .seconds(2))
  }
}

/// Answers one connection on a port of loopback with `head` and `body` zero bytes, for as long as the other side reads.
private final class Listener: @unchecked Sendable {
  let address: String
  private let lock = NSLock()
  private var connected = false
  private var sent = 0
  private var closed = false
  var asked: Bool { lock.withLock { connected } }
  /// How much the other side took so far.
  var taken: Int { lock.withLock { sent } }

  /// `every`: a piece of `piece` bytes at a time, this many seconds apart. `thenHolds`: keeps the connection until the other side ends it.
  init(head: String, body: Int = 0, piece: Int = 64 << 10, every: Double? = nil, thenHolds: Bool = false) throws {
    #if canImport(Glibc)
      let (stream, quiet) = (Int32(SOCK_STREAM.rawValue), Int32(MSG_NOSIGNAL))
    #else
      let (stream, quiet) = (SOCK_STREAM, Int32(0))
    #endif
    let fd = socket(AF_INET, stream, 0)
    var at = sockaddr_in()
    at.sin_family = sa_family_t(AF_INET)
    at.sin_addr.s_addr = inet_addr("127.0.0.1")
    var size = socklen_t(MemoryLayout<sockaddr_in>.size)
    let ready = withUnsafeMutablePointer(to: &at) {
      $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
        bind(fd, $0, size) == 0 && listen(fd, 4) == 0 && getsockname(fd, $0, &size) == 0
      }
    }
    try #require(ready)
    address = "http://127.0.0.1:\(UInt16(bigEndian: at.sin_port))"
    Thread.detachNewThread { [self] in
      let peer = accept(fd, nil, nil)
      #if !canImport(Glibc)
        var on: Int32 = 1
        setsockopt(peer, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
      #endif
      lock.withLock { connected = true }
      var buffer = [UInt8](repeating: 0, count: 4096)
      _ = read(peer, &buffer, buffer.count)
      let start = Array("\(head)\r\n\r\n".utf8)
      _ = send(peer, start, start.count, quiet)
      let zeros = [UInt8](repeating: 0, count: piece)
      var left = body
      while left > 0 {
        let count = send(peer, zeros, min(left, zeros.count), quiet)
        guard count > 0 else { break }
        left -= count
        lock.withLock { sent += count }
        if let every { Thread.sleep(forTimeInterval: every) }
      }
      if thenHolds { while read(peer, &buffer, buffer.count) > 0 {} }
      close(peer)
      close(fd)
      lock.withLock { closed = true }
    }
  }

  func http(seconds: Double = 30) throws -> Http {
    Http(server: try #require(URL(string: address)), allowLoopback: true, limits: .init(seconds: seconds))
  }

  /// How much the other side took before it ended the connection.
  func sentWhenClosed() async throws -> Int {
    try await eventually(within: .seconds(30)) { lock.withLock { closed ? sent : nil } }
  }
}
