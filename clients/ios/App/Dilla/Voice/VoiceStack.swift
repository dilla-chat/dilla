import AVFoundation
import PhoneClient
import StoreKit
import UIKit

/// A voice call's parts, made once: the engine's calls in order, the audio session, and the system's call, CallKit or, where the
/// storefront has none, the app alone. The room's pages call `calls` through the session. The route is the storefront last known, at once
/// and offline; StoreKit's answers change it for the next call.
@MainActor final class VoiceStack {
  let calls: CallKitController
  private let audio: AudioSessionController
  private let system: CallKitSystem
  private let events: AudioSessionEvents
  private let storefront: StorefrontRoute
  private let firstStorefront: FirstAnswer
  private var watching: Task<Void, Never>?
  private let routes = SystemAudioRoutes()

  init(session: Session, remembered: any Remembers = UserDefaults.standard) {
    let line = VoiceLine { [weak session] in session?.voice }
    let storefront = StorefrontRoute(remembered)
    self.storefront = storefront
    firstStorefront = FirstAnswer(known: { storefront.known })
    audio = AudioSessionController(port: SystemAudioSession())
    system = CallKitSystem()
    calls = CallKitController(
      route: storefront.route, system: system, audio: audio, line: line, life: session,
      microphone: { await AVAudioApplication.requestRecordPermission() })
    system.controller = calls
    // The first call, before any storefront was known, waits a while for StoreKit's: a first call from China's never reaches CallKit.
    calls.routeReady = { [firstStorefront] in await firstStorefront.wait() }
    // Calls go without CallKit from now on (at once, or at the end of the call that lives): its provider goes.
    calls.routeTaken = { [system] route in if route == .inApp { system.invalidate() } }
    audio.proximity = { UIDevice.current.isProximityMonitoringEnabled = $0 }
    audio.note = Self.note
    calls.note = Self.note
    events = AudioSessionEvents(audio)
    // The room's pages drive the call, and show where its sound goes; the call keeps the speaker the person picks.
    session.phoneCall = calls
    session.routes = routes
    audio.routesChanged = { [weak session] in session?.routesChanged() }
    routes.chose = { [weak audio] in audio?.chose(speaker: $0) }
    watching = Task { [weak self] in
      self?.storefrontChanged(await Storefront.current?.countryCode)
      for await now in Storefront.updates { self?.storefrontChanged(now.countryCode) }
    }
  }

  isolated deinit { watching?.cancel() }

  /// A storefront StoreKit named: remembered, and the next call goes by it.
  private func storefrontChanged(_ country: String?) {
    storefront.remember(country)
    calls.use(storefront.route)
    firstStorefront.answered()
  }

  /// A call's note in the app's one log: its code alone.
  private static func note(_ note: VoiceNote) {
    switch note {
    case .startRefused: Diag.note(.voiceStartRefused)
    case .joinFailed: Diag.note(.voiceJoinFailed)
    case .muteFailed: Diag.note(.voiceMuteFailed)
    case .leaveFailed: Diag.note(.voiceLeaveFailed)
    case .sessionFailed: Diag.note(.audioSessionFailed)
    case .interrupted: Diag.note(.audioSessionInterrupted)
    case .routeChanged: Diag.note(.audioRouteChanged)
    }
  }
}
