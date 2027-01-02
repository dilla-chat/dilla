import ScreenModels

// The engine's voice records as the screens draw them (task 11 a, b and d). clients/phone-core/cases/voice.json holds what both phones
// make of them.
extension Translate {
  /// The one sign a person carries besides speaking: a moderator's mute, then a deafen (a deafened person is muted too), then a mute,
  /// then idle.
  public static func voicePerson(_ view: VoicePersonView, on instance: String) -> VoicePerson {
    let mark: VoiceMark = view.mutedByModerator ? .mutedByModerator : view.deafened ? .deafened : view.muted ? .muted : view.idle ? .idle : .none
    return VoicePerson(person: person(view.person, on: instance), you: view.isYou, speaking: view.speaking, voice: mark)
  }

  public static func voiceRow(_ view: VoiceRowView, on instance: String) -> VoiceRow {
    VoiceRow(id: RemoteId(host(instance), view.channelId), name: view.name, people: view.people.map { voicePerson($0, on: instance) }, count: Int(view.count), isAfk: view.isAfk)
  }

  public static func preview(_ view: VoicePreviewView, on instance: String) -> VoicePreviewState {
    let door: Door = switch view.door {
    case .open(let leaves, let failed): .open(leaves: leaves, failed: failed)
    case .joining: .joining
    case .full(let here, let max): .full(here: Int(here), max: Int(max))
    case .heldBack(let stop): .heldBack(trustStop(stop))
    case .networkBlocks(let instance): .networkBlocks(instance: instance)
    case .gone: .gone
    }
    return VoicePreviewState(
      id: RemoteId(host(instance), view.channelId), room: view.room, server: view.server, people: view.people?.map { voicePerson($0, on: instance) }, door: door)
  }

  static func trustStop(_ stop: VoiceTrustStop) -> TrustStop {
    switch stop {
    case .personChanged(let name): .personChanged(name: name)
    case .unknownDevice: .unknownDevice
    case .otherIdentity: .otherIdentity
    case .nothingToCompare: .nothingToCompare
    case .leafFailed: .leafFailed
    }
  }

  /// The room as the engine has it, with the phone's own: where the sound goes, and the sheet that lies over it.
  public static func room(_ view: RoomView, on instance: String, output: OutputKind, sheet: RoomSheet? = nil) -> RoomState {
    let mic: Mic = switch view.dock.mic {
    case .on: .on
    case .muted: .muted
    case .off: .off
    case .mutedByModerator: .mutedByModerator
    }
    let banner: RoomBanner? = view.banner.map {
      switch $0 {
      case .weak(let ping): .weak(ping: Int(ping))
      case .rejoining: .rejoining
      case .moved(let back): .moved(back: back)
      case .mutedByModerator: .mutedByModerator
      case .noMicrophone: .noMicrophone
      case .microphoneBlocked: .microphoneBlocked
      case .pausedSafetyNumber(let name): .pausedSafetyNumber(name: name)
      case .pausedUncheckedDevice: .pausedUncheckedDevice
      case .onHoldForPhoneCall: .onHoldForPhoneCall
      }
    }
    let end: RoomEnd? = view.end.map {
      switch $0 {
      case .lost: .lost
      case .over: .over
      case .closed: .closed
      case .takenOver(let device): .takenOver(device: device)
      case .disconnected: .disconnected
      case .removed: .removed
      }
    }
    return RoomState(
      id: RemoteId(host(instance), view.channelId), room: view.room, server: view.server, people: view.people.map { voicePerson($0, on: instance) },
      ping: view.ping.map { Int($0) }, connected: view.connected,
      dock: DockState(mic: mic, deafened: view.dock.deafened, output: output, deafenedByModerator: view.dock.deafenedByModerator),
      sheet: end == nil ? sheet : nil, banner: banner, end: end, paused: view.paused)
  }

  /// The call's bar on Home and in a conversation: rejoining wins, then any microphone but on is muted; none once the call is over.
  public static func callBar(_ view: RoomView) -> CallBar? {
    guard view.end == nil, view.phase != .ended else { return nil }
    let state: CallBar.State = view.phase == .rejoining ? .rejoining : view.dock.mic == .on ? .connected : .muted
    return CallBar(place: .room(name: view.room, server: view.server), state: state)
  }

  /// Whether the system's call shows muted: any microphone but on, and a deafened person.
  public static func systemMuted(_ dock: DockView) -> Bool { dock.mic != .on || dock.deafened }
}
