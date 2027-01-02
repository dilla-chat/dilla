// The engine's voice records (clients/phone-engine/SURFACE.md, Voice v1, frozen 1 January 2027), by the names UniFFI gives them.

/// Somebody in a voice channel. `speaking`: this device's own only while its microphone sends.
public struct VoicePersonView: Equatable, Sendable {
  public var person: PersonView
  public var isYou: Bool
  public var speaking: Bool
  /// The person's own; a deafened person is muted too.
  public var muted: Bool
  public var deafened: Bool
  public var mutedByModerator: Bool
  public var idle: Bool
  public init(person: PersonView, isYou: Bool = false, speaking: Bool = false, muted: Bool = false, deafened: Bool = false, mutedByModerator: Bool = false, idle: Bool = false) {
    (self.person, self.isYou, self.speaking, self.muted, self.deafened, self.mutedByModerator, self.idle) = (person, isYou, speaking, muted, deafened, mutedByModerator, idle)
  }
}

/// A voice channel with people, for Home. `people` is empty while only the count is known.
public struct VoiceRowView: Equatable, Sendable {
  public var channelId: String
  public var serverId: String
  public var name: String
  public var people: [VoicePersonView]
  public var count: UInt32
  public var isAfk: Bool
  public init(channelId: String, serverId: String, name: String, people: [VoicePersonView] = [], count: UInt32? = nil, isAfk: Bool = false) {
    (self.channelId, self.serverId, self.name, self.people, self.count, self.isAfk) = (channelId, serverId, name, people, count ?? UInt32(people.count), isAfk)
  }
}

public enum VoiceTrustStop: Equatable, Sendable { case personChanged(name: String), unknownDevice, otherIdentity, nothingToCompare, leafFailed }

public enum VoiceDoor: Equatable, Sendable {
  case open(leaves: String?, failed: Bool)
  case joining
  case full(here: UInt32, max: UInt32)
  case heldBack(stop: VoiceTrustStop)
  case networkBlocks(instance: String)
  case gone
}

/// A voice channel before joining it: reading it sends nothing. `people`: nil until the voice list has come.
public struct VoicePreviewView: Equatable, Sendable {
  public var channelId: String
  public var room: String
  public var server: String
  public var people: [VoicePersonView]?
  public var door: VoiceDoor
  public init(channelId: String, room: String, server: String, people: [VoicePersonView]?, door: VoiceDoor) {
    (self.channelId, self.room, self.server, self.people, self.door) = (channelId, room, server, people, door)
  }
}

public enum MicView: Equatable, Sendable { case on, muted, off, mutedByModerator }

/// The dock; the route is the phone's own.
public struct DockView: Equatable, Sendable {
  public var mic: MicView
  public var deafened: Bool
  public var deafenedByModerator: Bool
  public init(mic: MicView = .on, deafened: Bool = false, deafenedByModerator: Bool = false) { (self.mic, self.deafened, self.deafenedByModerator) = (mic, deafened, deafenedByModerator) }
}

public enum VoiceBanner: Equatable, Sendable {
  case weak(ping: UInt32)
  case rejoining
  case moved(back: String?)
  case mutedByModerator, noMicrophone, microphoneBlocked
  case pausedSafetyNumber(name: String)
  case pausedUncheckedDevice, onHoldForPhoneCall
}

public enum VoiceEnd: Equatable, Sendable { case lost, over, closed, takenOver(device: String), disconnected, removed }

public enum CallPhaseView: Equatable, Sendable { case joining, live, rejoining, ended }

/// The room while a call joins, runs, or has just ended (`end` set).
public struct RoomView: Equatable, Sendable {
  public var channelId: String
  public var room: String
  public var server: String
  public var phase: CallPhaseView
  public var connected: Bool
  public var people: [VoicePersonView]
  public var ping: UInt32?
  public var dock: DockView
  public var banner: VoiceBanner?
  public var end: VoiceEnd?
  public var paused: Bool
  public init(
    channelId: String, room: String, server: String, phase: CallPhaseView = .live, connected: Bool = true, people: [VoicePersonView] = [], ping: UInt32? = nil,
    dock: DockView = DockView(), banner: VoiceBanner? = nil, end: VoiceEnd? = nil, paused: Bool = false
  ) {
    (self.channelId, self.room, self.server, self.phase, self.connected, self.people, self.ping) = (channelId, room, server, phase, connected, people, ping)
    (self.dock, self.banner, self.end, self.paused) = (dock, banner, end, paused)
  }
}
