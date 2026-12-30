/// Something that holds words or names of people. Printed, as in a log line or the report of a crash, it tells only what kind it
/// is, its opaque ids, and how long each text is. (`dump` and a debugger look past this.)
public protocol Discreet: CustomStringConvertible, CustomDebugStringConvertible {}

extension Discreet {
  public var description: String { printed(self, named: "\(Self.self)") }
  public var debugDescription: String { description }
}

private func printed(_ whole: Any, named name: String) -> String {
  let parts = Mirror(reflecting: whole).children.map { part in
    let label = part.label.map { $0.hasPrefix(".") ? "" : "\($0): " } ?? ""
    // An unlabelled part of a case is called ".0".
    if let text = part.value as? String { return label + (part.label == "id" ? text : "\(text.count)") }
    return label + (Mirror(reflecting: part.value).displayStyle == .tuple ? printed(part.value, named: "") : String(reflecting: part.value))
  }
  return "\(name)(\(parts.joined(separator: ", ")))"
}
