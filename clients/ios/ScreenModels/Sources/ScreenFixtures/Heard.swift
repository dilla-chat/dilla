/// What this phone says on a page: the list's stops, but for the few places where it says something else.
extension CatalogueEntry {
  public var heard: [String] {
    switch id {
    // The phone says itself how a switch stands.
    case "K-2-rows:part=choices": return read.map { ["I saved my recovery key somewhere safe": "\($0) · On", "Yes, all 12 blocks match": "\($0) · Off"][$0] ?? $0 }
    case "RecoveryKey": return read.map { $0 == "I saved my recovery key somewhere safe" ? "\($0) · Off" : $0 }
    // The card is the one of "Added", where the list has a name and its detail.
    case "A-7.2": return read.map { $0 == "Restoring your history, 3 of 10" ? "Restoring your history · 3 of 10" : $0 }
    default: return read
    }
  }
}
