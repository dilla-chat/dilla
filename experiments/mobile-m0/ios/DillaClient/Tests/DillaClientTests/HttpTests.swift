import Foundation
import Testing

@testable import DillaClient

#if canImport(Glibc)
  import Glibc
#endif

struct HttpTests {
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

  @Test func aServerThatIsNotThereIsNoAddressInAText() async throws {
    let http = Http(server: try #require(URL(string: "http://127.0.0.1:1")))
    let error = await #expect(throws: DillaError.self) { try await http.call("GET", "/v1/instance") }
    #expect(error.map { "\($0)" } == "E_NETWORK")
  }

  #if canImport(Glibc)
    /// 307 sends the same body again: a server that points elsewhere would hand the password on.
    @Test func aRedirectIsNotFollowed() async throws {
      let there = try Listener(answer: "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
      let here = try Listener(answer: "HTTP/1.1 307 Temporary\r\nLocation: \(there.address)/v1/x\r\nContent-Length: 0\r\n\r\n")
      let http = Http(server: try #require(URL(string: here.address)))
      await #expect(throws: DillaError(code: "E_HTTP_307")) {
        try await http.call("POST", "/v1/x", Cbor.text("a password").encoded, token: "a token")
      }
      #expect(here.asked && !there.asked)
    }
  #endif
}

#if canImport(Glibc)
  /// Answers the first connection with `answer`, on a port of loopback.
  private final class Listener: @unchecked Sendable {
    let address: String
    private let lock = NSLock()
    private var connections = 0
    var asked: Bool { lock.withLock { connections > 0 } }

    init(answer: String) throws {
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
        lock.withLock { connections += 1 }
        var buffer = [UInt8](repeating: 0, count: 4096)
        _ = read(peer, &buffer, buffer.count)
        _ = answer.withCString { write(peer, $0, strlen($0)) }
        close(peer)
        close(fd)
      }
    }
  }
#endif
