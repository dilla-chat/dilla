import ScreenModels

/// The dock's presses against the rooms the engine shows: what each press sends, and what the dock draws
/// (clients/phone-core/cases/voice.json, press). What the presses leave is kept until a room would answer both buttons the same.
/// While the last press is unanswered the dock draws what the presses leave and a press is read from it, so a second press turns
/// the first around; once it is answered, the room's: a tap follows the dock drawn.
public struct DockPresses: Sendable {
  public enum Button: Sendable { case microphone, headset }
  /// The one engine call a press sends.
  public enum Send: Equatable, Sendable {
    case mute(Bool)
    case deafen(Bool)
  }

  /// The last room's dock.
  public private(set) var room: DockState
  private var kept: DockState?
  /// The last press's number, and whether it is answered.
  private var last: Int
  private var lastAnswered = true

  /// `after`: the number the presses count on from, so a press of a room before is never taken for one of this room's.
  public init(room: DockState, after: Int = 0) { (self.room, last) = (room, after) }

  /// The number the last press took.
  public var count: Int { last }

  private var unanswered: DockState? { lastAnswered ? nil : kept }

  /// What the dock draws: the room's, with the switches the presses leave while the last is unanswered, as the room will show
  /// them (deafened is muted, as the engine says it). A switch that is not the person's (a moderator's, no microphone) is the room's.
  public var drawn: DockState {
    guard let pressed = unanswered else { return room }
    var dock = room
    if room.micPress != nil { dock.mic = pressed.deafened && pressed.mic == .on ? .muted : pressed.mic }
    if room.headsetPress != nil { dock.deafened = pressed.deafened }
    return dock
  }

  /// A press: the engine call it sends and its number, or nil where the button is not the person's (no microphone, a moderator's
  /// mute or deafen).
  public mutating func press(_ button: Button) -> (send: Send, press: Int)? {
    // The kept press holds the person's own microphone under a deafen, so an undeafen goes back to it.
    var dock = unanswered ?? room
    let send: Send
    switch button {
    case .microphone:
      guard room.micPress != nil, let muted = dock.micPress else { return nil }
      (dock.mic, dock.deafened) = (muted ? .muted : .on, muted && dock.deafened)
      send = .mute(muted)
    case .headset:
      guard room.headsetPress != nil, let on = dock.headsetPress else { return nil }
      dock.deafened = on
      send = .deafen(on)
    }
    kept = dock
    last += 1
    lastAnswered = false
    return (send, last)
  }

  /// The switches changed outside the dock (the lock screen): the room the engine shows next is drawn, and the presses waiting are
  /// forgotten, as they no longer say what the person last asked. The calls they sent still reach the engine in order.
  public mutating func changedOutside() { (kept, lastAnswered) = (nil, true) }

  /// The call has taken the press (every call sent for it has returned). Only the last press's answer counts.
  public mutating func answered(_ press: Int) { if press == last { lastAnswered = true } }

  /// A room read.
  public mutating func read(_ shown: DockState) {
    room = shown
    guard let kept else { return }
    // What the switches ask, compared, not the fields: the engine shows a deafened person muted.
    if lastAnswered || kept.micPress == shown.micPress && kept.headsetPress == shown.headsetPress
      || shown.micPress == nil && shown.headsetPress == nil
    {
      self.kept = nil
    }
  }
}
