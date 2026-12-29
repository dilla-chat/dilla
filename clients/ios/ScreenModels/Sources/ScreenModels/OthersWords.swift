// What other people have written: names, texts, and the names of their files. Each rule stands here once, for all types and views.

private let firstStrongIsolate: Unicode.Scalar = "\u{2068}", popIsolate: Unicode.Scalar = "\u{2069}"

extension Unicode.Scalar {
  /// All signs that turn letters round. In a text of a person they would turn what stands after it too.
  fileprivate var turns: Bool {
    switch value {
    case 0x061C, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x206F: true
    default: false
    }
  }
  fileprivate var isControl: Bool { properties.generalCategory == .control }

  /// Nobody sees it, or it is a space: in an address it only deceives.
  var isUnseen: Bool {
    switch properties.generalCategory {
    case .control, .format, .lineSeparator, .paragraphSeparator, .spaceSeparator: return true
    default: break
    }
    switch value {
    case 0x034F, 0x115F, 0x1160, 0x180E, 0x206A...0x206F, 0x2800, 0x3164, 0xFFA0, 0xE0000...0xE007F: return true
    default: return properties.isWhitespace
    }
  }
}

extension String {
  /// Without the signs that turn letters and without controls. Letters that run from right to left, and emoji of several parts, stay
  /// whole. What people write is drawn and spoken like this.
  public var plain: String {
    func isHarmful(_ scalar: Unicode.Scalar) -> Bool { scalar.turns || (scalar.isControl && scalar != "\n" && scalar != "\t") }
    guard unicodeScalars.contains(where: isHarmful) else { return self }
    return String(String.UnicodeScalarView(unicodeScalars.filter { !isHarmful($0) }))
  }

  /// To be drawn within a line of ours: it runs in its own direction and does not turn what stands around it. What is spoken is only `plain`.
  public var isolated: String { "\(firstStrongIsolate)\(plain)\(popIsolate)" }

  /// At most so many code points of it, for a line that a long name would push our own words out of.
  public func cut(to most: Int) -> String {
    guard unicodeScalars.count > most else { return self }
    let kept = unicodeScalars.prefix(most).reversed().drop { $0.properties.isWhitespace }.reversed()
    return String(String.UnicodeScalarView(kept)) + "…"
  }

  /// The name of a file, as the desktop's `safe_name` has it: no signs that turn it, no controls, `_` for what divides a path, and at
  /// most 255 bytes. "\u{202E}gnp.exe" would read as a picture otherwise. `unnamed` when nothing is left.
  public func safeName(unnamed: String) -> String {
    let clean = unicodeScalars.filter { !$0.turns && !$0.isControl }.map { $0 == "/" || $0 == "\\" ? "_" : $0 }
    let isSpace = { (scalar: Unicode.Scalar) in scalar.properties.isWhitespace }
    var name = String.UnicodeScalarView(), bytes = 0
    for scalar in clean.drop(while: isSpace).reversed().drop(while: isSpace).reversed() {
      bytes += UTF8.width(scalar)
      if bytes > 255 { break }
      name.append(scalar)
    }
    return name.isEmpty ? unnamed : String(name)
  }
}
