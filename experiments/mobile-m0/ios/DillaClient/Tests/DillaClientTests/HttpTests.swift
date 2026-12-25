import Foundation
import Synchronization
import Testing

@testable import DillaClient

#if canImport(Glibc)
  import Glibc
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

  /// The client acts on its own codes. An instance that sends one is not believed.
  @Test(arguments: ["E_LIST_RACE", "E_SIGNIN_EVICTED", "E_REVOKED", "E_TOO_LARGE", "E_STORE_LOCKED", "E_CORE_STATE", "E_HTTP_200"])
  func aCodeOfTheClientsOwnIsNotTakenFromTheServer(code: String) {
    #expect(Http.refusal(409, Cbor.array([.text(code), .text(""), .null]).encoded).code == "E_HTTP_409")
  }

  /// The desktop's rule (dilla-client/src/instances.rs, canonical_instance), and the gateway's address under it.
  @Test(arguments: [
    ("https://chat.example", "wss://chat.example/gateway", "wss://chat.example/gateway"),
    ("HTTPS://chat.example:8443/", "wss://chat.example:8443/gateway", "wss://chat.example:8443/gateway"),
    ("http://127.0.0.1:1", "E_INSECURE", "ws://127.0.0.1:1/gateway"), ("http://[::1]:1", "E_INSECURE", "ws://[::1]:1/gateway"),
    ("http://localhost", "E_INSECURE", "ws://localhost/gateway"),
    ("http://127.0.0.1.example", "E_INSECURE", "E_INSECURE"), ("http://localhost.example", "E_INSECURE", "E_INSECURE"),
    ("http://127.0.0.2", "E_INSECURE", "E_INSECURE"), ("http://192.168.1.2", "E_INSECURE", "E_INSECURE"),
    ("http://example.invalid", "E_INSECURE", "E_INSECURE"), ("ws://127.0.0.1", "E_INSECURE", "E_INSECURE"),
    ("ftp://chat.example", "E_INSECURE", "E_INSECURE"), ("http://127.0.0.1@chat.example", "E_ADDRESS", "E_ADDRESS"),
    ("https://a:b@chat.example", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example/?a", "E_ADDRESS", "E_ADDRESS"),
    ("https://chat.example/#a", "E_ADDRESS", "E_ADDRESS"), ("https://chat.example./", "E_ADDRESS", "E_ADDRESS"),
  ])
  func onlyHttpsAndOnRequestLoopback(server: String, plain: String, loopback: String) async throws {
    for (allowed, expected) in [(false, plain), (true, loopback)] {
      let asked = Mutex(0)
      let http = Http(server: try #require(URL(string: server)), allowLoopback: allowed) { _, _ in
        asked.withLock { $0 += 1 }
        return (Data(), 200)
      }
      let gateway: String
      do { gateway = try http.gateway().absoluteString } catch let error as DillaError { gateway = error.code }
      #expect(gateway == expected)
      _ = try? await http.call("GET", "/v1/instance")
      #expect(asked.withLock { $0 } == (expected.hasPrefix("E_") ? 0 : 1))
    }
  }

  @Test func aServerThatIsNotThereIsNoAddressInAText() async throws {
    let http = Http(server: try #require(URL(string: "http://127.0.0.1:1")), allowLoopback: true)
    let error = await #expect(throws: DillaError.self) { try await http.call("GET", "/v1/instance") }
    #expect(error.map { "\($0)" } == "E_NETWORK")
  }

  #if canImport(Glibc)
    /// 307 sends the same body again: a server that points elsewhere would hand the password on.
    @Test func aRedirectIsNotFollowed() async throws {
      let there = try Listener(head: "HTTP/1.1 200 OK\r\nContent-Length: 0")
      let here = try Listener(head: "HTTP/1.1 307 Temporary\r\nLocation: \(there.address)/v1/x\r\nContent-Length: 0")
      await #expect(throws: DillaError(code: "E_HTTP_307")) {
        try await here.http().call("POST", "/v1/x", Cbor.text("a password").encoded, token: "a token")
      }
      #expect(here.asked && !there.asked)
    }

    /// The server goes on sending as long as somebody reads. Its length may be missing, or true. It takes a breath between
    /// two pieces, as any network does: Foundation on Linux may never get to a cancellation while there is always more to read.
    @Test(arguments: ["200 OK", "404 Not Found", "502 Bad Gateway"], ["", "\r\nContent-Length: 1073741824"])
    func anAnswerOverTheCeilingIsCutOff(status: String, length: String) async throws {
      let server = try Listener(head: "HTTP/1.1 \(status)\(length)", body: 1 << 30, every: 0.0005)
      await #expect(throws: DillaError(code: "E_TOO_LARGE")) { try await server.http().call("GET", "/v1/x", ok: [200, 404]) }
      let sent = await server.sentWhenClosed()
      print("cut off after \(sent >> 10) KiB: \(status)\(length.isEmpty ? "" : ", declared")")
      #expect(sent < 16 << 20)
    }

    /// Nothing over the ceiling need arrive for the declared length to be refused.
    @Test func aDeclaredLengthIsEnough() async throws {
      let server = try Listener(head: "HTTP/1.1 200 OK\r\nContent-Length: 1099511627776", body: 1, thenHolds: true)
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
      try await Task.sleep(for: .milliseconds(300))
      let start = ContinuousClock.now
      request.cancel()
      await #expect(throws: CancellationError.self) { try await request.value }
      #expect(ContinuousClock.now - start < .seconds(2))
    }
  #endif
}

#if canImport(Glibc)
  /// Answers one connection on a port of loopback with `head` and `body` zero bytes, for as long as the other side reads.
  private final class Listener: @unchecked Sendable {
    let address: String
    private let lock = NSLock()
    private var connected = false
    private var sent = 0
    private var closed = false
    var asked: Bool { lock.withLock { connected } }

    /// `every`: a piece of `piece` bytes at a time, this many seconds apart. `thenHolds`: keeps the connection until the other side ends it.
    init(head: String, body: Int = 0, piece: Int = 64 << 10, every: Double? = nil, thenHolds: Bool = false) throws {
      let fd = socket(AF_INET, Int32(SOCK_STREAM.rawValue), 0)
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
        lock.withLock { connected = true }
        var buffer = [UInt8](repeating: 0, count: 4096)
        _ = read(peer, &buffer, buffer.count)
        let start = Array("\(head)\r\n\r\n".utf8)
        _ = send(peer, start, start.count, Int32(MSG_NOSIGNAL))
        let zeros = [UInt8](repeating: 0, count: piece)
        var left = body
        while left > 0 {
          let count = send(peer, zeros, min(left, zeros.count), Int32(MSG_NOSIGNAL))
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
    func sentWhenClosed() async -> Int {
      while !lock.withLock({ closed }) { try? await Task.sleep(for: .milliseconds(20)) }
      return lock.withLock { sent }
    }
  }
#endif
