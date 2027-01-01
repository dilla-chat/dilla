import AVFoundation
import PhoneClient
import UIKit

/// AVAudioSession, for AudioSessionController (PhoneClient/Voice.swift).
@MainActor final class SystemAudioSession: AudioSessionPort {
  private var session: AVAudioSession { .sharedInstance() }

  func configureForCall() throws {
    try session.setCategory(.playAndRecord, mode: .voiceChat, options: [.allowBluetoothHFP, .allowBluetoothA2DP])
  }

  func setActive(_ on: Bool) throws { try session.setActive(on, options: on ? [] : .notifyOthersOnDeactivation) }

  var routeIsReceiver: Bool { session.currentRoute.outputs.contains { $0.portType == .builtInReceiver } }
}

/// The audio session's interruptions and route changes, handed to the controller on the main queue.
@MainActor final class AudioSessionEvents {
  private var observers: [any NSObjectProtocol] = []

  init(_ audio: AudioSessionController) {
    let center = NotificationCenter.default
    observers.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak audio] note in
      let info = note.userInfo
      guard let raw = info?[AVAudioSessionInterruptionTypeKey] as? UInt, let kind = AVAudioSession.InterruptionType(rawValue: raw) else { return }
      let began = kind == .began
      let options = AVAudioSession.InterruptionOptions(rawValue: info?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
      let reason = (info?[AVAudioSessionInterruptionReasonKey] as? UInt).flatMap(AVAudioSession.InterruptionReason.init(rawValue:))
      let (shouldResume, suspended) = (options.contains(.shouldResume), reason == .appWasSuspended)
      MainActor.assumeIsolated { audio?.interruption(began: began, shouldResume: shouldResume, appWasSuspended: suspended) }
    })
    observers.append(center.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak audio] _ in
      MainActor.assumeIsolated { audio?.routeChanged() }
    })
  }

  isolated deinit { observers.forEach(NotificationCenter.default.removeObserver) }
}

/// The time the system gives the app to finish once it is out of sight, for the engine's stop after a call ends there.
@MainActor final class SystemBackgroundTime: BackgroundTime {
  private var tasks: [Int: UIBackgroundTaskIdentifier] = [:]

  func begin() -> Int {
    let app = UIApplication.shared
    var task = UIBackgroundTaskIdentifier.invalid
    task = app.beginBackgroundTask { [weak self] in self?.finish(task.rawValue) }
    tasks[task.rawValue] = task
    return task.rawValue
  }

  func end(_ token: Int) { finish(token) }

  private func finish(_ token: Int) {
    guard let task = tasks.removeValue(forKey: token) else { return }
    UIApplication.shared.endBackgroundTask(task)
  }
}
