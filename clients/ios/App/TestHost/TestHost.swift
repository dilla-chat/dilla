import PhoneClient
import StandInEngine
import Foundation

/// What the walk's tests may ask of the app, built into the test host alone and never into the app that ships: a phone that is new
/// (`-asNew`: the engine's folder and every key of the Keychain go), and the stand-in instead of the engine (`-standIn`), with a voice
/// channel where Mira speaks (`-standInVoice`).
/// The phone engine's factory check (clients/phone-engine/src/voice.rs): a C function outside its Swift glue.
@_silgen_name("phone_engine_voice_factory_check") private func phoneEngineVoiceFactoryCheck() -> Bool

enum TestHost {
  /// The stand-in, if asked for; otherwise nil, after making the phone new if that is asked for.
  static func engine(_ keys: Keychain, _ arguments: [String], root: URL) -> (any Engine)? {
    // `-voiceFactoryCheck`: LiveKit's runtime is built and its video encoders listed before anything else. An app linked
    // without libwebrtc's Objective-C categories aborts right here, so the walk's test sees the app gone (task I1).
    if arguments.contains("-voiceFactoryCheck") { precondition(phoneEngineVoiceFactoryCheck(), "the voice factory listed no codec") }
    let isNew = arguments.contains("-asNew")
    if arguments.contains("-standIn") {
      if isNew { try? StandIn.forget(in: keys) }
      let standIn = StandIn(keys: keys)
      if arguments.contains("-standInVoice") {
        standIn.hasVoice = true
        standIn.miraSpeaks(true)
      }
      return standIn
    }
    if isNew {
      try? FileManager.default.removeItem(at: root)
      try? keys.removeAll()
    }
    return nil
  }
}
