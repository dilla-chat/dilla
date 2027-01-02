// What the voice room and the call with one person are made of.

/// Off: the phone may not use the microphone at all.
public enum Mic: Equatable, Sendable, CaseIterable { case on, muted, off, mutedByModerator }

public enum OutputKind: Equatable, Sendable, CaseIterable { case speaker, earpiece, headset }

public struct DockState: Equatable, Sendable {
  public var mic: Mic
  public var deafened: Bool
  public var output: OutputKind
  /// A moderator deafened the person: only a moderator can undo it.
  public var deafenedByModerator: Bool

  public init(mic: Mic = .on, deafened: Bool = false, output: OutputKind = .speaker, deafenedByModerator: Bool = false) {
    self.mic = mic
    self.deafened = deafened
    self.output = output
    self.deafenedByModerator = deafenedByModerator
  }

  /// What the Microphone button asks: mute (`true`) or unmute, or nil where it is not the person's to open (no microphone, a
  /// moderator's mute or deafen). Unmuting undeafens too, so a deafened person's asks to unmute (clients/phone-core/cases/voice.json).
  public var micPress: Bool? {
    guard !deafenedByModerator, mic == .on || mic == .muted else { return nil }
    return !(mic == .muted || deafened)
  }

  /// What the Headset button asks: deafen (`true`) or undeafen, or nil under a moderator's deafen.
  public var headsetPress: Bool? { deafenedByModerator ? nil : !deafened }
}

/// Where the sound can come out.
public struct Output: Equatable, Identifiable, Sendable {
  public enum Way: Equatable, Sendable, Discreet {
    case speaker, earpiece
    case bluetooth(name: String)
    case wired
    /// USB, CarPlay, AirPlay and the like, by the name the system gives: no word of ours says what it is.
    case other(name: String)
  }

  public let id: String
  public let way: Way
  public let inUse: Bool

  public init(id: String, way: Way, inUse: Bool = false) {
    self.id = id
    self.way = way
    self.inUse = inUse
  }
}

public struct OutputState: Equatable, Sendable {
  public var outputs: [Output]
  /// The system has a list of its own with more.
  public var more: Bool

  public init(outputs: [Output], more: Bool = false) {
    self.outputs = outputs
    self.more = more
  }
}

public enum TilePhase: Equatable, Sendable, CaseIterable { case starting, live, paused }

/// A shared screen or a camera, large on the stage or small above the app.
public struct StageTileState: Equatable, Identifiable, Sendable, Discreet {
  public let id: String
  public let by: String
  public let picture: PictureRef
  public let isCamera: Bool
  public let quality: String
  /// The connection does not allow more now.
  public let lowered: Bool
  public let watchers: Int
  public let phase: TilePhase
  public let hasSound: Bool

  public init(id: String, by: String, picture: PictureRef, isCamera: Bool = false, quality: String, lowered: Bool = false, watchers: Int = 0, phase: TilePhase = .live, hasSound: Bool = true) {
    self.id = id
    self.by = by.plain
    self.picture = picture
    self.isCamera = isCamera
    self.quality = quality
    self.lowered = lowered
    self.watchers = watchers
    self.phase = phase
    self.hasSound = hasSound
  }
}
