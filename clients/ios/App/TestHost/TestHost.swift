import PhoneClient
import StandInEngine
import Foundation

/// What the walk's tests may ask of the app, built into the test host alone and never into the app that ships: a phone that is new
/// (`-asNew`: the engine's folder and every key of the Keychain go), and the stand-in instead of the engine (`-standIn`).
enum TestHost {
  /// The stand-in, if asked for; otherwise nil, after making the phone new if that is asked for.
  static func engine(_ keys: Keychain, _ arguments: [String], root: URL) -> (any Engine)? {
    let isNew = arguments.contains("-asNew")
    if arguments.contains("-standIn") {
      if isNew { try? StandIn.forget(in: keys) }
      return StandIn(keys: keys)
    }
    if isNew {
      try? FileManager.default.removeItem(at: root)
      try? keys.removeAll()
    }
    return nil
  }
}
