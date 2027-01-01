import AVFoundation
import AVKit
import PhoneClient
import ScreenModels
import UIKit

/// AVAudioSession, for AudioSessionController (PhoneClient/Voice.swift).
@MainActor final class SystemAudioSession: AudioSessionPort {
  private var session: AVAudioSession { .sharedInstance() }

  func configureForCall() throws {
    try session.setCategory(.playAndRecord, mode: .voiceChat, options: [.allowBluetoothHFP, .allowBluetoothA2DP])
  }

  func setActive(_ on: Bool) throws { try session.setActive(on, options: on ? [] : .notifyOthersOnDeactivation) }

  var routeIsReceiver: Bool { session.currentRoute.outputs.contains { $0.portType == .builtInReceiver } }

  var routeIsSpeaker: Bool { session.currentRoute.outputs.contains { $0.portType == .builtInSpeaker } }

  func setSpeaker(_ on: Bool) throws { try session.overrideOutputAudioPort(on ? .speaker : .none) }
}

/// Where the call's sound goes, for the room's Outputs sheet: the speaker, the earpiece while no wired headset takes its place, and
/// each headset the system offers as an input (a call's sound follows its microphone). The system's own picker has the rest.
@MainActor final class SystemAudioRoutes: AudioRoutes {
  private var session: AVAudioSession { .sharedInstance() }
  /// The system's picker, kept while its menu is open.
  private var picker: AVRoutePickerView?
  /// Told what the person picked: the speaker (`true`) or another, for the call to keep it.
  var chose: @MainActor (_ speaker: Bool) -> Void = { _ in }

  var current: OutputKind {
    switch session.currentRoute.outputs.first?.portType {
    case .builtInReceiver: .earpiece
    case .builtInSpeaker, nil: .speaker
    default: .headset
    }
  }

  func outputs() -> OutputState {
    let route = session.currentRoute
    let out = route.outputs.first?.portType
    let headsets = (session.availableInputs ?? []).filter { $0.portType != .builtInMic }
    var outputs = [Output(id: Self.speaker, way: .speaker, inUse: out == .builtInSpeaker)]
    if !headsets.contains(where: { $0.portType == .headsetMic }) { outputs.append(Output(id: Self.earpiece, way: .earpiece, inUse: out == .builtInReceiver)) }
    for port in headsets {
      let inUse = out != .builtInSpeaker && out != .builtInReceiver && route.inputs.contains { $0.uid == port.uid }
      outputs.append(Output(id: port.uid, way: port.portType == .headsetMic ? .wired : .bluetooth(name: port.portName), inUse: inUse))
    }
    return OutputState(outputs: outputs, more: true)
  }

  func choose(_ id: String) {
    chose(id == Self.speaker)
    do {
      if id == Self.speaker {
        try session.overrideOutputAudioPort(.speaker)
        return
      }
      try session.overrideOutputAudioPort(.none)
      let inputs = session.availableInputs ?? []
      let port = id == Self.earpiece ? inputs.first { $0.portType == .builtInMic } : inputs.first { $0.uid == id }
      try session.setPreferredInput(port)
    } catch {
      Diag.note(.audioSessionFailed)
    }
  }

  func more() {
    picker?.removeFromSuperview()
    guard let window = UIApplication.shared.connectedScenes.lazy.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return }
    let picker = AVRoutePickerView(frame: .zero)
    picker.isHidden = true
    window.addSubview(picker)
    self.picker = picker
    (picker.subviews.first { $0 is UIButton } as? UIButton)?.sendActions(for: .touchUpInside)
  }

  private static let speaker = "speaker", earpiece = "earpiece"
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
    observers.append(center.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak audio] note in
      let reason = (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init(rawValue:))
      let why: RouteChange =
        switch reason {
        case .newDeviceAvailable: .newDevice
        case .oldDeviceUnavailable: .deviceGone
        default: .other
        }
      MainActor.assumeIsolated { audio?.routeChanged(why) }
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
