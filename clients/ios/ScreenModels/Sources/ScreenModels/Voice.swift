// A voice channel before joining it and inside it (task 11, parts a, b and d; clients/phone-engine/SURFACE.md, Voice v1). The first
// version's room (`RoomV1`): no chat, sounds, share or camera, so no stage and no banner of a share.

/// A voice channel before joining it. `people`: nil until the voice list has come, and then nothing is said of who is here. Opening it
/// sends nothing.
public struct VoicePreviewState: Equatable, Sendable, Discreet {
  public let id: RemoteId
  public let room: String
  public let server: String
  public let people: [VoicePerson]?
  public let door: Door
  public var offers: Set<VoiceLead>

  public init(id: RemoteId, room: String, server: String, people: [VoicePerson]?, door: Door, offers: Set<VoiceLead> = []) {
    (self.id, self.room, self.server, self.people, self.door, self.offers) = (id, room.plain, server.plain, people, door, offers)
  }
}

/// A button of the voice pages that leads to a page the app does not have yet: it is drawn only where the state offers it, and
/// each is offered once its page is there. Until then what it stands by (a banner's words, the menu) is drawn without it.
public enum VoiceLead: Equatable, Hashable, Sendable, CaseIterable {
  /// A changed safety number compared: the preview's held-back banner, the room's paused one.
  case compare
  /// The host of a network that blocks calls.
  case contactHost
  /// Back to the room a moderator moved the person from.
  case goBack
  /// The person menu's Profile, Message and Block.
  case profile, message, block
}

/// Whether the person can join, and if not, why.
public enum Door: Equatable, Sendable, Discreet {
  /// `leaves`: the call that joining ends first, by its place. `failed`: the last try did not work.
  case open(leaves: String? = nil, failed: Bool = false)
  case joining
  /// `here` of `max` are in it.
  case full(here: Int, max: Int)
  /// A person's number changed (`personChanged`), or a device failed the check (any other): joining waits.
  case heldBack(TrustStop)
  /// Calls do not get through on this network to `instance`.
  case networkBlocks(instance: String)
  /// The channel is gone, or the person can no longer see it.
  case gone

  /// Join can be pressed, or is under way.
  public var isOpen: Bool { if case .open = self { true } else { self == .joining } }
}

public enum PreviewAction: Equatable, Sendable { case back, join, compare, tryAgain, contactHost }

/// Inside a voice channel. `people` as the room draws them, the person among them; the person's own face takes its microphone and
/// headset from `dock`. `connected`: the media is in. `ping`: in milliseconds, nil until one is measured. `end`: the call is over for
/// this phone, and the room gives way to why. `paused`: nothing is sent or played (a changed safety number, an unchecked device, a
/// phone call), the room's own and not its banner's.
public struct RoomState: Equatable, Sendable, Discreet {
  public let id: RemoteId
  public let room: String
  public let server: String
  public var people: [VoicePerson]
  public var ping: Int?
  public var connected: Bool
  public var dock: DockState
  public var sheet: RoomSheet?
  public var banner: RoomBanner?
  public var end: RoomEnd?
  public var paused: Bool
  public var offers: Set<VoiceLead>

  public init(
    id: RemoteId, room: String, server: String, people: [VoicePerson], ping: Int? = nil, connected: Bool = true, dock: DockState = DockState(),
    sheet: RoomSheet? = nil, banner: RoomBanner? = nil, end: RoomEnd? = nil, paused: Bool = false, offers: Set<VoiceLead> = []
  ) {
    (self.id, self.room, self.server, self.people, self.ping, self.connected) = (id, room.plain, server.plain, people, ping, connected)
    (self.dock, self.sheet, self.banner, self.end, self.paused, self.offers) = (dock, sheet, banner, end, paused, offers)
  }

  /// The people as drawn: one's own face with the dock's microphone and headset, so the two never differ.
  public var drawn: [VoicePerson] {
    people.map { person in
      guard person.you else { return person }
      let voice: VoiceMark =
        dock.mic == .mutedByModerator ? .mutedByModerator : dock.deafened ? .deafened : dock.mic != .on ? .muted : person.voice == .idle ? .idle : .none
      return VoicePerson(person: person.person, you: true, speaking: person.speaking, voice: voice, sharing: person.sharing)
    }
  }

  /// The line under the room's name.
  public var line: RoomLine {
    if end != nil || !connected { return .notConnected }
    if paused { return .paused }
    if banner == .rejoining { return .connecting }
    if case .weak(let ping) = banner { return .weak(ping: ping) }
    return ping.map { .connected(ping: $0) } ?? .connected(ping: nil)
  }

  /// The room can say who comes and goes: connected, not paused and not rejoining.
  public var canTell: Bool { end == nil && connected && !paused && banner != .rejoining }
}

/// The line under the room's name: how the call stands.
public enum RoomLine: Equatable, Sendable {
  case connected(ping: Int?)
  case weak(ping: Int)
  case connecting
  case paused
  case notConnected
}

/// One at a time, under the header: v1's part of the fourteen of the boards.
public enum RoomBanner: Equatable, Sendable, Discreet {
  /// `ping` in milliseconds: the header says it, in the colour of a warning.
  case weak(ping: Int)
  case rejoining
  /// To this room by a moderator. `back`: the room one came from, where one may go back.
  case moved(back: String?)
  case mutedByModerator
  case noMicrophone
  case microphoneBlocked
  /// `name`'s number changed: nothing is sent or played for this phone until it is compared, or they leave.
  case pausedSafetyNumber(name: String)
  case pausedUncheckedDevice
  case onHoldForPhoneCall

  /// A warning, the rest is news.
  public var isWarning: Bool {
    switch self {
    case .weak, .rejoining, .microphoneBlocked, .pausedSafetyNumber, .pausedUncheckedDevice, .onHoldForPhoneCall: true
    case .moved, .mutedByModerator, .noMicrophone: false
    }
  }
}

/// Why the call is over for this phone. `over`: for a reason the engine does not give: nothing is claimed, and nothing offered but Close.
public enum RoomEnd: Equatable, Sendable, Discreet {
  /// The connection dropped: the only end with Rejoin.
  case lost
  case over
  case closed
  /// `device`: where the call goes on, by the name the person gave it.
  case takenOver(device: String)
  case disconnected
  case removed
}

public enum RoomSheet: Equatable, Sendable, Discreet {
  /// Where the sound can go.
  case outputs(OutputState)
  /// Somebody else in the call: how loud they are for this person alone (`volume` in percent, 0 to 200) and whether they are muted for
  /// this person alone. Both only for somebody in this call.
  case personMenu(person: VoicePerson, volume: Int, mutedForMe: Bool)
}

public enum RoomAction: Equatable, Sendable {
  case back
  /// The dock.
  case mic, deafen, outputs, leave
  case pickOutput(String)
  /// The system's own list of where the sound can go (AVRoutePickerView), where the sheet's list has more.
  case moreOutputs
  case openPerson(RemoteId)
  case volume(RemoteId, percent: Int)
  case muteForMe(RemoteId, on: Bool)
  case profile(RemoteId), message(RemoteId), block(RemoteId)
  case closeSheet
  /// What a banner's button does.
  case goBack, openSettings, compare
  /// What the end offers.
  case rejoin, moveBack, close
  /// VoiceOver's Magic Tap: the microphone, wherever the focus is.
  case magicTap
}

/// What the room says by itself between two drawings of it (T-413). Never who speaks, nor anybody else's microphone.
public enum RoomNews: Equatable, Sendable, Discreet {
  case joined(String)
  case left(String)
  case microphone(on: Bool)

  /// Up to so many people the room tells who comes and goes.
  public static let few = 5

  /// What changed from `before` to `now`: who joined or left, by name, while five are here at most before and after and the call can
  /// tell; the first drawing after one that could not tell begins again. One's own microphone only between on and muted, also while
  /// paused, and never while its banner says it is missing or blocked.
  public static func between(_ before: RoomState?, _ now: RoomState) -> [RoomNews] {
    guard let before else { return [] }
    var news: [RoomNews] = []
    if before.canTell, now.canTell, before.people.count <= few, now.people.count <= few {
      let (was, are) = (Set(before.people.map(\.id)), Set(now.people.map(\.id)))
      news += now.people.filter { !$0.you && !was.contains($0.id) }.map { .joined($0.person.name) }
      news += before.people.filter { !$0.you && !are.contains($0.id) }.map { .left($0.person.name) }
    }
    let micSays = now.banner != .noMicrophone && now.banner != .microphoneBlocked
    if micSays, Set([before.dock.mic, now.dock.mic]) == [.on, .muted] { news.append(.microphone(on: now.dock.mic == .on)) }
    return news
  }
}
