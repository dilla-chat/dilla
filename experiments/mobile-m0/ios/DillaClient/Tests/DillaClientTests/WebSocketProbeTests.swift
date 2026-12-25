import Foundation
#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif
import Testing

/// The riskiest question first: Foundation on Linux speaks WebSocket only through a libcurl built with it.
@Test func foundationOpensAWebSocketOnLinux() async throws {
  let server = try #require(URL(string: World.secret("server")))
  var gateway = try #require(URLComponents(url: server, resolvingAgainstBaseURL: false))
  gateway.scheme = "ws"
  gateway.path = "/gateway"
  let task = URLSession(configuration: .ephemeral)
    .webSocketTask(with: try #require(gateway.url), protocols: ["dilla.v1"])
  task.resume()
  guard case .data(let hello) = try await task.receive() else {
    Issue.record("not a binary message")
    return
  }
  task.cancel(with: .normalClosure, reason: nil)
  // [0, 0, null, [[10], …: the frame, op 0, n 0, no group, nine elements, and a list of the one wire version 10.
  #expect(Array(hello.prefix(7)) == [0x84, 0x00, 0x00, 0xf6, 0x89, 0x81, 0x0a])
}
