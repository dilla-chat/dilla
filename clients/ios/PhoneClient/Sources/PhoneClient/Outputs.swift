import ScreenModels

/// A port of the audio session as the system names it (AVAudioSessionPortDescription): its kind and the name it gives.
public struct AudioPort: Equatable, Sendable {
  public enum Kind: Equatable, Sendable {
    case builtInMic, speaker, receiver
    /// A cable: headphones alone, or a headset with its microphone.
    case headphones, headsetMic
    /// A call's Bluetooth (hands-free, with its microphone), and the two that only play.
    case bluetoothHFP, bluetoothA2DP, bluetoothLE
    case usb, car, airPlay, hdmi, lineOut, other
  }

  public let uid: String
  public let kind: Kind
  public let name: String

  public init(uid: String, kind: Kind, name: String) { (self.uid, self.kind, self.name) = (uid, kind, name) }

  /// How the Outputs sheet draws it; nil for the phone's own.
  var way: Output.Way? {
    switch kind {
    case .builtInMic, .speaker, .receiver: nil
    case .headphones, .headsetMic: .wired
    case .bluetoothHFP, .bluetoothA2DP, .bluetoothLE: .bluetooth(name: name)
    case .usb, .car, .airPlay, .hdmi, .lineOut, .other: .other(name: name)
    }
  }
}

/// The route now: where the sound goes, and the port its microphone is, if any.
public struct AudioRoute: Equatable, Sendable {
  public let out: AudioPort
  public let `in`: AudioPort?

  public init(out: AudioPort, in input: AudioPort?) { (self.out, self.in) = (out, input) }
}

/// The room's Outputs sheet from what the system has (clients/phone-core/cases/voice.json, outputs): the speaker, the earpiece
/// unless a cable takes its place, each input but the phone's own microphone (a call's sound follows its microphone), and what
/// the sound goes to now where it is none of those (a speaker that only plays, AirPlay). The system's own picker has the rest.
public enum OutputList {
  public static let speaker = "speaker", earpiece = "earpiece"

  public static func of(inputs: [AudioPort], route: AudioRoute) -> OutputState {
    let out = route.out.kind
    var list = [Output(id: speaker, way: .speaker, inUse: out == .speaker)]
    let cabled = out == .headphones || out == .headsetMic || inputs.contains { $0.kind == .headsetMic }
    if !cabled { list.append(Output(id: earpiece, way: .earpiece, inUse: out == .receiver)) }
    let phones = out == .speaker || out == .receiver
    for port in inputs {
      guard let way = port.way else { continue }
      list.append(Output(id: port.uid, way: way, inUse: !phones && route.in?.uid == port.uid))
    }
    if !phones, !list.contains(where: \.inUse), let way = route.out.way, !list.contains(where: { $0.id == route.out.uid }) {
      list.append(Output(id: route.out.uid, way: way, inUse: true))
    }
    return OutputState(outputs: list, more: true)
  }
}
