import AVFoundation
import PhoneClient
import StoreKit
import UIKit

/// A voice call's parts, made once: the engine's calls in order, the audio session, and the system's call, CallKit or, where the
/// storefront has none, the app alone. The room's screens (task I4) call `calls`.
@MainActor final class VoiceStack {
  let calls: CallKitController
  private let audio: AudioSessionController
  private let system: any CallSystem
  private let events: AudioSessionEvents

  init(session: Session, route: CallRoute) {
    let line = VoiceLine { [weak session] in session?.voice }
    audio = AudioSessionController(port: SystemAudioSession(), line: line)
    let callKit = route == .callKit ? CallKitSystem() : nil
    system = callKit ?? NoCallKit()
    calls = CallKitController(
      route: route, system: system, audio: audio, line: line, life: session,
      microphone: { await AVAudioApplication.requestRecordPermission() })
    callKit?.controller = calls
    audio.proximity = { UIDevice.current.isProximityMonitoringEnabled = $0 }
    audio.note = Self.note
    calls.note = Self.note
    events = AudioSessionEvents(audio)
  }

  /// A call's note in the app's one log: its code alone.
  private static func note(_ note: VoiceNote) {
    switch note {
    case .joinFailed: Diag.note(.voiceJoinFailed)
    case .leaveFailed: Diag.note(.voiceLeaveFailed)
    case .sessionFailed: Diag.note(.audioSessionFailed)
    case .interrupted: Diag.note(.audioSessionInterrupted)
    case .routeChanged: Diag.note(.audioRouteChanged)
    }
  }

  /// How calls are made here: by the App Store storefront's country, CallKit where it is unknown.
  static func route() async -> CallRoute { CallRoute(storefront: await Storefront.current?.countryCode) }
}
