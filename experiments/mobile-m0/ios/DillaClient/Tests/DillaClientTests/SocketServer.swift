import Foundation
import Testing

@testable import m0_client

/// A WebSocket server for one connection on a port of loopback, which sends whatever bytes a test wants.
final class SocketServer: @unchecked Sendable {
  let address: String
  private let lock = NSLock()
  private var connected = false
  private var request = ""
  private var left = false
  var asked: Bool { lock.withLock { connected } }
  /// The client said goodbye, or is gone.
  var isLeft: Bool { lock.withLock { left } }
  var head: String { lock.withLock { request } }

  /// The other side of the connection.
  struct Peer {
    let fd: Int32

    @discardableResult
    func raw(_ bytes: Data) -> Bool {
      #if canImport(Glibc)
        let quiet = Int32(MSG_NOSIGNAL)
      #else
        let quiet = Int32(0)
      #endif
      return bytes.withUnsafeBytes { all in
        var sent = 0
        while sent < all.count {
          let count = Foundation.send(fd, all.baseAddress! + sent, all.count - sent, quiet)
          guard count > 0 else { return false }
          sent += count
        }
        return true
      }
    }

    func header(_ count: Int, first: Bool, fin: Bool, opcode: UInt8 = 2) {
      var head = Data([(fin ? 0x80 : 0) | (first ? opcode : 0)])
      switch count {
      case ..<126: head.append(UInt8(count))
      case ...0xffff: head.append(contentsOf: [126, UInt8(count >> 8), UInt8(count & 0xff)])
      default:
        head.append(127)
        for shift in stride(from: 56, through: 0, by: -8) { head.append(UInt8(truncatingIfNeeded: count >> shift)) }
      }
      raw(head)
    }

    func frame(_ body: Data, first: Bool = true, fin: Bool = true) {
      header(body.count, first: first, fin: fin)
      raw(body)
    }

    func close(_ code: UInt16) {
      header(2, first: true, fin: true, opcode: 8)
      raw(Data([UInt8(code >> 8), UInt8(code & 0xff)]))
    }
  }

  /// `answer`: instead of the upgrade.
  init(answer: String? = nil, _ body: @escaping @Sendable (Peer) -> Void) throws {
    #if canImport(Glibc)
      let stream = Int32(SOCK_STREAM.rawValue)
    #else
      let stream = SOCK_STREAM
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
    address = "ws://127.0.0.1:\(UInt16(bigEndian: at.sin_port))/gateway"
    Thread.detachNewThread { [self] in
      let peer = Peer(fd: accept(fd, nil, nil))
      #if !canImport(Glibc)
        var on: Int32 = 1
        setsockopt(peer.fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
      #endif
      var buffer = [UInt8](repeating: 0, count: 4096)
      var head = ""
      while !head.contains("\r\n\r\n") {
        let count = read(peer.fd, &buffer, buffer.count)
        guard count > 0 else { break }
        head += String(decoding: buffer.prefix(count), as: UTF8.self)
      }
      lock.withLock { (connected, request) = (true, head) }
      let key = head.split(separator: "\r\n").first { $0.lowercased().hasPrefix("sec-websocket-key:") }?.split(separator: " ").last ?? ""
      let accept = Data(Totp.sha1(Array("\(key)258EAFA5-E914-47DA-95CA-C5AB0DC85B11".utf8))).base64EncodedString()
      let upgrade = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: \(accept)\r\nSec-WebSocket-Protocol: dilla.v1\r\n\r\n"
      peer.raw(Data((answer ?? upgrade).utf8))
      if answer == nil { body(peer) }
      while true {
        let count = read(peer.fd, &buffer, buffer.count)
        if count <= 0 || buffer[0] == 0x88 { lock.withLock { left = true } }
        if count <= 0 { break }
      }
      Foundation.close(peer.fd)
      Foundation.close(fd)
    }
  }
}
