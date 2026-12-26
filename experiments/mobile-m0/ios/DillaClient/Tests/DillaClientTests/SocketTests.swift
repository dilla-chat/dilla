import Foundation
import Testing

@testable import DillaClient

/// The system's WebSocket under `LiveSocket`, against a server that sends what no honest one would. (`foundationOpensAWebSocketOnLinux`
/// and `SyncTests` speak to a real one.)
@Suite(.serialized) struct SocketTests {
  private func socket(_ body: @escaping @Sendable (SocketServer.Peer) -> Void) throws -> LiveSocket {
    try LiveSocket(#require(URL(string: SocketServer(body).address)))
  }

  private func frame(_ bytes: Int) -> Data { Frame(Frame.Op.message, [.bytes(Data(repeating: 7, count: bytes)), .text("end")]).encoded }

  /// Up to the largest body an answer may have. Foundation on Linux cuts a message into pieces of 4 KiB.
  @Test(arguments: [1, 4_000, 4_096, 8_192, 197_120, 16 << 20]) func aFrameArrivesWhole(bytes: Int) async throws {
    let (frame, small) = (frame(bytes), frame(1))
    let socket = try socket {
      $0.frame(frame)
      $0.frame(small)
    }
    let whole = try await socket.receive() == frame
    #expect(whole)
    #expect(try await socket.receive() == small)
    await socket.shut()
  }

  @Test func aFragmentedFrameArrivesWhole() async throws {
    let frame = frame(20_000)
    let socket = try socket { peer in
      let cuts = [0, 1, 2, 5, 9, 700, 19_000, frame.count]
      for (start, end) in zip(cuts, cuts.dropFirst()) { peer.frame(frame[start..<end], first: start == 0, fin: end == frame.count) }
    }
    let whole = try await socket.receive() == frame
    #expect(whole)
    await socket.shut()
  }

  @Test func aMessageWithoutAnEndIsCutOff() async throws {
    let socket = try socket { peer in
      peer.header(1 << 40, first: true, fin: true)
      peer.raw(Data([0x84, 0x18, 0x3c, 0x00, 0xf6, 0x5b, 0, 0, 1, 0, 0, 0, 0, 0]))
      // It takes a breath, as any network does (results/b.md: what Foundation on Linux cannot do).
      while peer.raw(Data(count: 64 << 10)) { Thread.sleep(forTimeInterval: 0.0005) }
    }
    await #expect(throws: DillaError.self) { try await socket.receive() }
    await socket.shut()
  }

  /// Only an answer may be large: whatever else is over the bound the server named itself ends the connection.
  @Test func aFrameOverTheServersBoundEndsTheConnection() async throws {
    let (fits, over) = (frame(20_000 - 12), frame(20_001))
    let socket = try socket { peer in
      peer.raw(Data())
      peer.frame(hello(bound: 20_000))
      peer.frame(Frame(Frame.Op.ready, []).encoded)
      peer.frame(fits)
      peer.frame(over)
    }
    let gateway = try await Gateway.open(socket, token: "a token")
    var count = 0
    for await _ in gateway.frames { count += 1 }
    #expect(count == 1)
    #expect(await gateway.ended == DillaError(code: "E_TOO_LARGE"))
  }

  @Test(arguments: [301, 302, 307, 308]) func aRedirectedSocketIsNotFollowed(status: Int) async throws {
    let elsewhere = try SocketServer { $0.frame(hello(bound: 20_000)) }
    let server = try SocketServer(answer: "HTTP/1.1 \(status) Moved\r\nLocation: \(elsewhere.address)\r\nContent-Length: 0\r\n\r\n") { _ in }
    let socket = try LiveSocket(#require(URL(string: server.address)))
    await #expect(throws: DillaError.self) { try await Gateway.open(socket, token: "a token", within: .seconds(5)) }
    #expect(server.asked && !elsewhere.asked)
    // Nothing of the session is in what the first one was told either.
    #expect(!server.head.contains("a token") && !server.head.lowercased().contains("authorization"))
  }

  /// The server took the token and hung up.
  @Test func aConnectionThatEndsAfterTheTokenIsARefusedSession() async throws {
    let socket = try socket {
      $0.frame(hello(bound: 20_000))
      Thread.sleep(forTimeInterval: 0.2)
      $0.close(4004)
    }
    await #expect(throws: DillaError(code: "E_SESSION_REFUSED")) { try await Gateway.open(socket, token: "a token") }
  }

  /// It says so in a frame first, which may arrive or not.
  @Test(arguments: [("E_UNAUTHENTICATED", DillaError(.sessionRefused)), ("E_TEST", DillaError(.instance, "E_TEST"))])
  func anErrorAfterTheTokenIsTheServersAnswer(code: String, expected: DillaError) async throws {
    let socket = try socket {
      $0.frame(hello(bound: 20_000))
      $0.frame(Frame(Frame.Op.error, [.uint(0), .text(code), .text("detail")]).encoded)
    }
    await #expect(throws: expected) { try await Gateway.open(socket, token: "a token") }
  }

  /// Many small pieces cost far more than their bytes: one of a byte, or of none, counts as 64.
  @Test(arguments: [0, 1]) func aFrameOfCrumbsIsCutOff(bytes: Int) throws {
    var end = CborEnd()
    try end.pass(Data([0x5b, 0, 0, 0, 0, 1, 0, 0, 0]))  // 16 MiB of bytes are to come
    for _ in 1..<Gateway.largest / 64 { try end.pass(Data(count: bytes)) }
    #expect(throws: DillaError(code: "E_TOO_LARGE")) { try end.pass(Data(count: bytes)) }
  }

  /// Foundation answers pings by itself and shows none, so nobody here can count them. They do not stand for an answer, so the
  /// connection ends as if nothing had come. What they cost is in results/b.md.
  @Test(arguments: [0x89, 0x8a], [0.0005, 0]) func aFloodOfPingsIsLetGo(kind: Int, pause: Double) async throws {
    let socket = try socket { peer in
      let many = Data((0..<10_000).flatMap { _ in [UInt8(kind), 0] })
      let end = ContinuousClock.now + .seconds(4)
      while ContinuousClock.now < end, peer.raw(many) {
        if pause > 0 { Thread.sleep(forTimeInterval: pause) }
      }
    }
    let start = ContinuousClock.now
    await #expect(throws: DillaError.self) { try await Gateway.open(socket, token: "a token", within: .seconds(3)) }
    #expect(ContinuousClock.now - start < .seconds(5))
  }

  /// Whoever is offline must not look connected to the others.
  @Test func aShutSocketSaysGoodbye() async throws {
    let server = try SocketServer { $0.frame(Data([0x07])) }
    let socket = try LiveSocket(#require(URL(string: server.address)))
    _ = try await socket.receive()
    let waiting = Task { try await socket.receive() }
    await socket.shut()
    await #expect(throws: DillaError.self) { try await waiting.value }
    try await eventually(within: .seconds(5)) { server.isLeft ? true : nil }
  }

  @Test func aServerThatSaysNothingIsLetGo() async throws {
    let start = ContinuousClock.now
    let socket = try socket { _ in }
    await #expect(throws: DillaError.self) { try await Gateway.open(socket, token: "a token", within: .seconds(1)) }
    #expect(ContinuousClock.now - start < .seconds(5))
  }
}

private func hello(bound: UInt64) -> Data {
  Frame(Frame.Op.hello, [
    .array([.uint(10)]), .array([.uint(1)]), .array([.uint(1)]), .uint(30_000), .uint(bound), .bytes(Data(count: 16)), .uint(1), .uint(1),
    .uint(1),
  ]).encoded
}
