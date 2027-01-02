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
    let out = route.outputs.first.map(Self.port) ?? AudioPort(uid: OutputList.speaker, kind: .speaker, name: "")
    return OutputList.of(inputs: (session.availableInputs ?? []).map(Self.port), route: AudioRoute(out: out, in: route.inputs.first.map(Self.port)))
  }

  private static func port(_ port: AVAudioSessionPortDescription) -> AudioPort {
    let kind: AudioPort.Kind =
      switch port.portType {
      case .builtInMic: .builtInMic
      case .builtInSpeaker: .speaker
      case .builtInReceiver: .receiver
      case .headphones: .headphones
      case .headsetMic: .headsetMic
      case .bluetoothHFP: .bluetoothHFP
      case .bluetoothA2DP: .bluetoothA2DP
      case .bluetoothLE: .bluetoothLE
      case .usbAudio: .usb
      case .carAudio: .car
      case .airPlay: .airPlay
      case .HDMI: .hdmi
      case .lineOut: .lineOut
      default: .other
      }
    return AudioPort(uid: port.uid, kind: kind, name: port.portName)
  }

  func choose(_ id: String) {
    chose(id == OutputList.speaker)
    do {
      if id == OutputList.speaker {
        try session.overrideOutputAudioPort(.speaker)
        return
      }
      try session.overrideOutputAudioPort(.none)
      let inputs = session.availableInputs ?? []
      // What only plays (a Bluetooth speaker, AirPlay) has no input: the system's route goes on to it.
      let port = id == OutputList.earpiece ? inputs.first { $0.portType == .builtInMic } : inputs.first { $0.uid == id }
      try session.setPreferredInput(port)
    } catch {
      Diag.note(.audioSessionFailed)
    }
  }

  /// AVRoutePickerView has no call that opens it: its own button is pressed. Where there is none, it says so.
  func more() -> Bool {
    // What the person picks there is theirs: the speaker picked before is not asked for again.
    chose(false)
    picker?.removeFromSuperview()
    picker = nil
    guard let window = UIApplication.shared.connectedScenes.lazy.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return false }
    let picker = AVRoutePickerView(frame: .zero)
    picker.isHidden = true
    window.addSubview(picker)
    guard let button = picker.subviews.first(where: { $0 is UIButton }) as? UIButton else {
      picker.removeFromSuperview()
      Diag.note(.audioSessionFailed)
      return false
    }
    self.picker = picker
    button.sendActions(for: .touchUpInside)
    return true
  }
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
        case .categoryChange, .wakeFromSleep: .reset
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
