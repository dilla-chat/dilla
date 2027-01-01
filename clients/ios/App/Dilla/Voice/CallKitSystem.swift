import AVFoundation
import CallKit
import DillaUI
import PhoneClient

/// CallKit itself, for CallKitController (PhoneClient/Voice.swift): a voice channel is an outgoing call with the one generic handle
/// "Dilla voice", never in Recents, no video, no grouping, no holding beyond mute. Nothing of a channel, a server or a person ever
/// reaches the system, a car or a watch: a call is its own UUID and this name. The provider is made at the first request, so where
/// the storefront has no CallKit nothing of it is ever made.
@MainActor final class CallKitSystem: NSObject, CallSystem, CXProviderDelegate {
  /// The system's name for every call (SURFACE.md: always "Dilla voice"), the design's word, the same Android gives Telecom.
  private static let name = Words.callsystemDillaVoice()
  weak var controller: CallKitController?
  private var made: CXProvider?
  private let requests = CXCallController()

  private var provider: CXProvider {
    if let made { return made }
    let configuration = CXProviderConfiguration()
    configuration.includesCallsInRecents = false
    configuration.supportsVideo = false
    configuration.maximumCallGroups = 1
    configuration.maximumCallsPerCallGroup = 1
    configuration.supportedHandleTypes = [.generic]
    let provider = CXProvider(configuration: configuration)
    provider.setDelegate(self, queue: nil)  // nil: the main queue
    made = provider
    return provider
  }

  /// The storefront has no CallKit now: the provider goes.
  func invalidate() {
    made?.invalidate()
    made = nil
  }

  func request(_ action: CallAction) async throws {
    _ = provider
    let transaction = CXTransaction(action: Self.action(action))
    try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
      requests.request(transaction) { error in
        if let error { done.resume(throwing: error) } else { done.resume() }
      }
    }
  }

  func reportConnected(_ call: UUID) { made?.reportOutgoingCall(with: call, connectedAt: nil) }

  func reportEnded(_ call: UUID, failed: Bool) {
    made?.reportCall(with: call, endedAt: nil, reason: failed ? .failed : .remoteEnded)
  }

  private static func action(_ action: CallAction) -> CXAction {
    switch action {
    case .start(let call):
      let start = CXStartCallAction(call: call, handle: CXHandle(type: .generic, value: Self.name))
      start.isVideo = false
      return start
    case .mute(let call, let on): return CXSetMutedCallAction(call: call, muted: on)
    case .hold(let call, let on): return CXSetHeldCallAction(call: call, onHold: on)
    case .end(let call): return CXEndCallAction(call: call)
    }
  }

  /// What the lock screen shows of the call: the generic name, and nothing it cannot do.
  private static var shown: CXCallUpdate {
    let update = CXCallUpdate()
    update.remoteHandle = CXHandle(type: .generic, value: Self.name)
    update.localizedCallerName = Self.name
    update.hasVideo = false
    update.supportsHolding = false
    update.supportsGrouping = false
    update.supportsUngrouping = false
    update.supportsDTMF = false
    return update
  }

  // MARK: CXProviderDelegate, on the main queue

  nonisolated func providerDidReset(_ provider: CXProvider) { MainActor.assumeIsolated { controller?.providerReset() } }

  nonisolated func provider(_ provider: CXProvider, perform action: CXStartCallAction) {
    let call = action.callUUID
    let taken = MainActor.assumeIsolated { () -> Bool in
      guard controller?.performStart(call) == true else { return false }
      self.made?.reportCall(with: call, updated: Self.shown)
      self.made?.reportOutgoingCall(with: call, startedConnectingAt: nil)
      return true
    }
    if taken { action.fulfill() } else { action.fail() }
  }

  // An action for an earlier call (CallKit answers in its own time) is failed: it never reaches the call of now.

  nonisolated func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
    let (call, on) = (action.callUUID, action.isMuted)
    let taken = MainActor.assumeIsolated { controller?.performMute(call, on) ?? false }
    if taken { action.fulfill() } else { action.fail() }
  }

  nonisolated func provider(_ provider: CXProvider, perform action: CXSetHeldCallAction) {
    let (call, on) = (action.callUUID, action.isOnHold)
    let taken = MainActor.assumeIsolated { controller?.performHold(call, on) ?? false }
    if taken { action.fulfill() } else { action.fail() }
  }

  nonisolated func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
    let call = action.callUUID
    let taken = MainActor.assumeIsolated { controller?.performEnd(call) ?? false }
    if taken { action.fulfill() } else { action.fail() }
  }

  /// CallKit gave up on an action: the engine leaves, and the system is told the call ended.
  nonisolated func provider(_ provider: CXProvider, timedOutPerforming action: CXAction) {
    MainActor.assumeIsolated { controller?.timedOut() }
  }

  nonisolated func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
    MainActor.assumeIsolated { controller?.didActivate() }
  }

  nonisolated func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
    MainActor.assumeIsolated { controller?.didDeactivate() }
  }
}
