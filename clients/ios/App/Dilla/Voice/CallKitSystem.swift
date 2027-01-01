import AVFoundation
import CallKit
import PhoneClient

/// CallKit itself, for CallKitController (PhoneClient/Voice.swift): a voice channel is an outgoing call with the one generic handle
/// "Dilla voice", never in Recents, no video, no grouping, no holding beyond mute. Nothing of a channel, a server or a person ever
/// reaches the system, a car or a watch: a call is its own UUID and this name.
@MainActor final class CallKitSystem: NSObject, CallSystem, CXProviderDelegate {
  /// The system's name for every call (SURFACE.md: always "Dilla voice"). Not a word of the design's yet: reported as missing.
  private static let name = "Dilla voice"
  weak var controller: CallKitController?
  private let provider: CXProvider
  private let requests = CXCallController()

  override init() {
    let configuration = CXProviderConfiguration()
    configuration.includesCallsInRecents = false
    configuration.supportsVideo = false
    configuration.maximumCallGroups = 1
    configuration.maximumCallsPerCallGroup = 1
    configuration.supportedHandleTypes = [.generic]
    provider = CXProvider(configuration: configuration)
    super.init()
    provider.setDelegate(self, queue: nil)  // nil: the main queue
  }

  func request(_ action: CallAction) async throws {
    let transaction = CXTransaction(action: Self.action(action))
    try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
      requests.request(transaction) { error in
        if let error { done.resume(throwing: error) } else { done.resume() }
      }
    }
  }

  func reportConnected(_ call: UUID) { provider.reportOutgoingCall(with: call, connectedAt: nil) }

  func reportEnded(_ call: UUID, failed: Bool) {
    provider.reportCall(with: call, endedAt: nil, reason: failed ? .failed : .remoteEnded)
  }

  private static func action(_ action: CallAction) -> CXAction {
    switch action {
    case .start(let call):
      let start = CXStartCallAction(call: call, handle: CXHandle(type: .generic, value: name))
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
    update.remoteHandle = CXHandle(type: .generic, value: name)
    update.localizedCallerName = name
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
      self.provider.reportCall(with: call, updated: Self.shown)
      self.provider.reportOutgoingCall(with: call, startedConnectingAt: nil)
      return true
    }
    if taken { action.fulfill() } else { action.fail() }
  }

  nonisolated func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
    let on = action.isMuted
    MainActor.assumeIsolated { controller?.performMute(on) }
    action.fulfill()
  }

  nonisolated func provider(_ provider: CXProvider, perform action: CXSetHeldCallAction) {
    let on = action.isOnHold
    MainActor.assumeIsolated { controller?.performHold(on) }
    action.fulfill()
  }

  nonisolated func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
    MainActor.assumeIsolated { controller?.performEnd() }
    action.fulfill()
  }

  nonisolated func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
    MainActor.assumeIsolated { controller?.didActivate() }
  }

  nonisolated func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
    MainActor.assumeIsolated { controller?.didDeactivate() }
  }
}

/// Where the storefront has no CallKit (China's): nothing is asked of the system, and nothing of it is made.
@MainActor final class NoCallKit: CallSystem {
  func request(_ action: CallAction) async throws {}
  func reportConnected(_ call: UUID) {}
  func reportEnded(_ call: UUID, failed: Bool) {}
}
