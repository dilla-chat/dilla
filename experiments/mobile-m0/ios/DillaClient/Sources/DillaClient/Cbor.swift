// area: the gateway and HTTP
import Foundation

/// One item of the CBOR this protocol speaks: arrays of unsigned integers, bytes, texts and null, and nothing else.
/// Encoding is deterministic, and decoding refuses every other spelling of the same value. Printing one shows no content:
/// it may be a token or a message.
public enum Cbor: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
  case uint(UInt64)
  case bytes(Data)
  case text(String)
  case null
  case array([Cbor])

  static let deepest = 8
  /// A one-byte item takes 32 bytes here, so an answer of small items would grow in memory. No real one comes near this.
  static let most = 1 << 17

  public var description: String { "Cbor" }
  public var debugDescription: String { "Cbor" }
  public var customMirror: Mirror { Mirror(self, children: []) }

  public init(decoding data: Data) throws {
    var reader = Reader(rest: data)
    self = try reader.item(depth: 0)
    guard reader.rest.isEmpty else { throw DillaError.decode }
  }

  public var encoded: Data {
    var out = Data()
    write(to: &out)
    return out
  }

  private func write(to out: inout Data) {
    func head(_ major: UInt8, _ value: UInt64) {
      func put(_ info: UInt8, _ size: Int) {
        out.append(major << 5 | info)
        for shift in stride(from: (size - 1) * 8, through: 0, by: -8) { out.append(UInt8(truncatingIfNeeded: value >> shift)) }
      }
      switch value {
      case 0..<24: out.append(major << 5 | UInt8(value))
      case ...0xff: put(24, 1)
      case ...0xffff: put(25, 2)
      case ...0xffff_ffff: put(26, 4)
      default: put(27, 8)
      }
    }
    switch self {
    case .uint(let value): head(0, value)
    case .bytes(let value):
      head(2, UInt64(value.count))
      out.append(value)
    case .text(let value):
      head(3, UInt64(value.utf8.count))
      out.append(contentsOf: value.utf8)
    case .null: out.append(0xf6)
    case .array(let items):
      head(4, UInt64(items.count))
      for item in items { item.write(to: &out) }
    }
  }

  private struct Reader {
    var rest: Data
    var items = 0

    mutating func take(_ count: UInt64) throws -> Data {
      guard count <= UInt64(rest.count) else { throw DillaError.decode }
      defer { rest = rest.dropFirst(Int(count)) }
      return rest.prefix(Int(count))
    }

    /// The major type and its argument, in the shortest form only.
    mutating func head() throws -> (major: UInt8, value: UInt64) {
      let first = try take(1).first!
      let info = first & 0x1f
      guard info >= 24 else { return (first >> 5, UInt64(info)) }
      guard info <= 27 else { throw DillaError.decode }
      let value = try take(1 << (info - 24)).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
      let least: [UInt64] = [24, 0x100, 0x1_0000, 0x1_0000_0000]
      guard value >= least[Int(info - 24)] else { throw DillaError.decode }
      return (first >> 5, value)
    }

    mutating func item(depth: Int) throws -> Cbor {
      items += 1
      guard items <= Cbor.most else { throw DillaError.decode }
      if rest.first == 0xf6 {
        rest = rest.dropFirst()
        return .null
      }
      let (major, value) = try head()
      switch major {
      case 0: return .uint(value)
      case 2: return .bytes(Data(try take(value)))
      case 3:
        let bytes = try take(value)
        // Decoding repairs what is no UTF-8, so a text that was repaired has other bytes.
        let text = String(decoding: bytes, as: UTF8.self)
        guard text.utf8.elementsEqual(bytes) else { throw DillaError.decode }
        return .text(text)
      case 4:
        // Each item takes a byte or more, so a length nobody sent is refused before anything is made for it.
        guard depth < Cbor.deepest, value <= UInt64(min(rest.count, Cbor.most)) else { throw DillaError.decode }
        return .array(try (0..<value).map { _ in try item(depth: depth + 1) })
      default: throw DillaError.decode
      }
    }
  }
}

/// Reading a decoded value: each answers the value of the kind asked for, or `E_DECODE`.
extension Cbor {
  /// An array of at least `count` elements: a later server may append some.
  func array(_ count: Int) throws -> [Cbor] {
    guard case .array(let items) = self, items.count >= count else { throw DillaError.decode }
    return items
  }

  func uint() throws -> UInt64 {
    guard case .uint(let value) = self else { throw DillaError.decode }
    return value
  }

  func text() throws -> String {
    guard case .text(let value) = self else { throw DillaError.decode }
    return value
  }

  /// Bytes, of exactly `count` when it is given.
  func bytes(_ count: Int? = nil) throws -> Data {
    guard case .bytes(let value) = self, count == nil || value.count == count else { throw DillaError.decode }
    return value
  }
}

extension Data {
  /// Lowercase, as ids stand in a path.
  var hex: String { map { String(format: "%02x", $0) }.joined() }
}
