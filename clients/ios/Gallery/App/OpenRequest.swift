import DillaUI
import Foundation

/// What the gallery is asked to open: `-id Main -text 2 -contrast on -motion reduced -frame 360x640 -walk 2` at the start, or
/// the same as JSON on the desk while it runs. What is left out follows the system.
struct OpenRequest: Hashable, Codable {
  var id: String?
  var text: Double?
  var contrast: Bool?
  var reducedMotion: Bool?
  var frame: CGSize?
  var walk: Int?
  /// For the audit of cut texts, see `hasLooseLines`.
  var looseLines: Bool?
  /// Of a page that is longer than the screen: 1 is what one sees first, 2 what lies below that. For pictures.
  var part: Int?
  /// As if a screen reader ran: some pages have more for someone who listens.
  var isReadOut: Bool?
  /// Tells two openings of one id apart, for a test that waits for the second.
  var turn: String?
}

extension OpenRequest {
  init(arguments: [String]) {
    var values: [String: String] = [:]
    for (name, value) in zip(arguments, arguments.dropFirst()) where name.hasPrefix("-") { values[String(name.dropFirst())] = value }
    self.init(values)
  }

  private init(_ values: [String: String]) {
    id = values["id"]
    text = values["text"].flatMap(Double.init)
    contrast = ["on": true, "off": false][values["contrast"] ?? ""]
    reducedMotion = ["reduced": true, "full": false][values["motion"] ?? ""]
    let sides = (values["frame"] ?? "").split(separator: "x").compactMap { Double($0) }
    frame = sides.count == 2 ? CGSize(width: sides[0], height: sides[1]) : nil
    walk = values["walk"].flatMap(Int.init)
    part = values["part"].flatMap(Int.init)
  }

  func look(_ system: LookSettings) -> LookSettings {
    LookSettings(textFactor: text ?? system.textFactor, contrast: contrast ?? system.contrast, reducedMotion: reducedMotion ?? system.reducedMotion)
  }
}
