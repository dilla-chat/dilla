/// What this phone says on a page: the list's stops, but for the few places where it says something else.
extension CatalogueEntry {
  public var heard: [String] {
    switch id {
    // The phone says itself how a switch stands.
    case "K-2-rows:part=choices": return read.map { ["I saved my recovery key somewhere safe": "\($0) · On", "Yes, all 12 blocks match": "\($0) · Off"][$0] ?? $0 }
    // The list still has the notice alone; since the rule that one may write on in slow mode the field stands below it.
    case "K-3-messages:part=field":
      guard let notice = read.firstIndex(where: { $0.hasPrefix("Slow mode") }), read[notice + 1] != read[0] else { return read }
      return Array(read[...notice]) + ["Attach a photo or file", "Message #general", "Send"] + read[(notice + 1)...]
    default: return read
    }
  }
}
