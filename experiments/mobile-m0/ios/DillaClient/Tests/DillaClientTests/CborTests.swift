import Foundation
import Testing

@testable import DillaClient

struct CborTests {
  @Test func everyFrameOfTheVectorsDecodesAndEncodesBackToTheSameBytes() throws {
    let cases = try Vectors.frames("cases")
    #expect(cases.count >= 45)
    for one in cases {
      let bytes = try #require(Data(hex: one["frame"] as? String))
      let frame = try Cbor(decoding: bytes).array(4)
      #expect(frame[3].encoded == Data(hex: one["payload"] as? String), "\(one["name"] ?? "")")
      #expect(try frame[0].uint() == one["op"] as? UInt64)
      #expect(Cbor.array(frame).encoded == bytes, "\(one["name"] ?? "")")
    }
  }

  @Test func theVectorsThatAreNoCborAreRefused() throws {
    let rejects = try Vectors.frames("rejects").filter { $0["code"] as? String == "E_FRAME_CBOR" }
    #expect(rejects.count >= 2)
    for one in rejects { try refuses(try #require(one["frame"] as? String)) }
  }

  @Test(arguments: ["1817", "1900ff", "1a0000ffff", "1b00000000ffffffff", "580100", "780161", "9800"])
  func aNonShortestIntegerIsRefused(hex: String) throws { try refuses(hex) }

  /// The subset has no maps at all, so an unsorted one is refused as a sorted one is.
  @Test(arguments: ["a201000000", "a200000100", "a0"])
  func aMapIsRefusedSortedOrNot(hex: String) throws { try refuses(hex) }

  @Test(arguments: ["0000", "8000", "f6f6", "420102ff"])
  func trailingBytesAreRefused(hex: String) throws { try refuses(hex) }

  /// Cut short, a negative integer, a tag, a float, true, undefined, indefinite lengths, no UTF-8, and lengths nobody sent.
  @Test(arguments: [
    "", "18", "8201", "4201", "6261", "20", "c000", "f90000", "f5", "f7", "5f4100ff", "9f00ff", "1c", "62c328", "61ff",
    "9bffffffffffffffff", "5bffffffffffffffff", "9a7fffffff00",
  ])
  func whatIsNotOfTheSubsetIsRefused(hex: String) throws { try refuses(hex) }

  @Test func arraysNestEightDeepAndNoDeeper() throws {
    #expect(try Cbor(decoding: Data(hex: String(repeating: "81", count: 8) + "00")!).encoded.count == 9)
    try refuses(String(repeating: "81", count: 9) + "00")
    try refuses(String(repeating: "81", count: 100_000))
  }

  @Test func integersKeepTheirValueAtEveryWidth() throws {
    for n: UInt64 in [0, 23, 24, 255, 256, 65535, 65536, 0xffff_ffff, 0x1_0000_0000, .max] {
      #expect(try Cbor(decoding: Cbor.uint(n).encoded) == .uint(n))
    }
  }

  @Test func aTextKeepsItsBytes() throws {
    // A byte order mark, and e with an accent as two code points: neither is dropped nor joined.
    let hex = "66efbbbf65cc81"
    #expect(try Cbor(decoding: Data(hex: hex)!).encoded == Data(hex: hex))
  }

  @Test func aPrintedValueShowsNothingOfIt() {
    let value = Cbor.array([.text("a-secret"), .bytes(Data("a-secret".utf8))])
    var dumped = ""
    dump(value, to: &dumped)
    for shown in ["\(value)", String(reflecting: value), dumped] { #expect(!shown.contains("a-secret")) }
  }

  private func refuses(_ hex: String) throws {
    let bytes = try #require(Data(hex: hex))
    #expect(throws: DillaError(code: "E_DECODE")) { try Cbor(decoding: bytes) }
  }
}

enum Vectors {
  static func frames(_ list: String) throws -> [[String: Any]] {
    let root = try #require(ProcessInfo.processInfo.environment["ROOT"])
    let file = URL(fileURLWithPath: "\(root)/protocol/vectors/frames.json")
    let json = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
    return try #require(json?[list] as? [[String: Any]])
  }
}

extension Data {
  init?(hex: String?) {
    guard let digits = hex.map({ Array($0.utf8) }), digits.count % 2 == 0 else { return nil }
    self.init()
    for i in stride(from: 0, to: digits.count, by: 2) {
      guard let byte = UInt8(String(decoding: digits[i...i + 1], as: UTF8.self), radix: 16) else { return nil }
      append(byte)
    }
  }

  /// Five megabytes of the smallest items: each takes one byte on the wire and many in memory.
  @Test func aFloodOfSmallItemsIsRefused() throws {
    func zeros(_ count: Int) -> Data {
      Data([0x9a] + stride(from: 24, through: 0, by: -8).map { UInt8(truncatingIfNeeded: count >> $0) }) + Data(count: count)
    }
    #expect(throws: DillaError.decode) { try Cbor(decoding: zeros(5 << 20)) }
    // The largest real answer has 512 rows of six.
    #expect(try Cbor(decoding: zeros(100_000)).array(0).count == 100_000)
    #expect(MemoryLayout<Cbor>.stride <= 32)
  }
}
