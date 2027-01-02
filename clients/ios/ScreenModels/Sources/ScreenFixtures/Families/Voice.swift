import ScreenModels

// Voice channels (task 11): before joining, the first version's room, its banners, ends and sheets, and the call elsewhere in the app.
// Watching a share is not in the first version: its pages are to come (`Fixtures.toCome`).
extension Fixtures {
  /// The pages of watching a share, and the banners of a share: they come with watching (v1 has no share).
  static let voiceToCome: Set<String> = [
    "VoiceRoom:stage=share", "VoiceRoom:stage=two", "VoiceRoom:stage=sharecam", "VoiceRoom:stage=cam",
    "VoiceRoom:banner=sharing", "VoiceRoom:banner=started", "VoiceRoom:banner=data", "VoiceRoom:banner=left", "VoiceRoom:banner=ended",
    // Its second line speaks of the picture, which v1 has none of: on the design list.
    "VoiceRoom:banner=weak",
    "VoiceRoom:pic=ok", "VoiceRoom:pic=starting", "VoiceRoom:pic=nosound", "VoiceRoom:pic=upright",
    "RoomStarted", "RoomData", "RoomWatch", "RoomTwo", "RoomShareCam", "RoomCam", "RoomWeak", "RoomRejoin", "RoomLeft", "RoomEnded", "HomePip",
    "RoomWide:zoom=1", "RoomWide:zoom=2", "RoomWide:chat=off", "RoomWide:controls=on", "RoomWide:controls=off", "RoomWide:mic=on", "RoomWide:mic=off", "RoomWideZoom",
    "L-1.1", "L-1.2", "L-2.1",
  ]

  static let voice: [Fixture] = [
    preview("VoicePreview", [mira(speaking: true), sam(sharing: true), bjorn(.muted)]),
    preview("J-1.1", []),
    preview("J-1.2", nil, .full(here: 12, max: 12)),
    preview("J-2.1", [mira(), bjorn(.muted)], .heldBack(.personChanged(name: Cast.mira.name))),
    preview("J-2.2", [mira(), bjorn(.muted)], .networkBlocks(instance: Cast.midgard.host)),
    room("VoiceRoom:people=1", [ada]),
    room("VoiceRoom:people=2", [mira(speaking: true), ada]),
    room("VoiceRoom:people=3", [mira(speaking: true), bjorn(.muted), ada]),
    room("VoiceRoom:people=4", four),
    room("VoiceRoom:people=5", five),
    room("VoiceRoom:people=14", fourteen),
    room("Room1", [ada]),
    room("Room2", [mira(speaking: true), ada]),
    room("Room5", five),
    room("Room14", fourteen),
    room("RoomV1", five),
    room("VoiceRoom:tools=none", five),
    room("410-2.2", [mira(speaking: true), sam(sharing: true), bjorn(.muted), ada]),
    room("VoiceRoom:stage=none", four),
    room("VoiceRoom:selfcam=off", four),
    room("VoiceRoom:sheet=none", four),
    room("VoiceRoom:banner=none", four),
    room("VoiceRoom:ended=none", four),
    room("VoiceRoom:sheet=output", four, sheet: .outputs(outputs)),
    room("RoomOutput", four, sheet: .outputs(outputs)),
    room("VoiceRoom:sheet=person", four, sheet: .personMenu(person: bjorn(.muted), volume: 100, mutedForMe: false)),
    room("RoomPerson", four, sheet: .personMenu(person: bjorn(.muted), volume: 100, mutedForMe: false)),
    room("VoiceRoom:banner=rejoin", four, banner: .rejoining),
    room("VoiceRoom:banner=moved", moved, in: Cast.Rooms.afk, banner: .moved(back: Cast.Rooms.lounge)),
    room("RoomMoved", moved, in: Cast.Rooms.afk, banner: .moved(back: Cast.Rooms.lounge)),
    room("VoiceRoom:banner=modmuted", four, banner: .mutedByModerator),
    room("J-3.1", four, banner: .mutedByModerator),
    room("VoiceRoom:banner=nomic", four, banner: .noMicrophone),
    room("J-3.2", four, banner: .noMicrophone),
    room("VoiceRoom:banner=micblocked", four, banner: .microphoneBlocked),
    room("VoiceRoom:banner=paused", four, banner: .pausedSafetyNumber(name: Cast.mira.name), paused: true),
    room("J-3.3", four, banner: .pausedSafetyNumber(name: Cast.mira.name), paused: true),
    room("VoiceRoom:banner=unchecked", four, banner: .pausedUncheckedDevice, paused: true),
    room("J-4.1", four, banner: .pausedUncheckedDevice, paused: true),
    room("VoiceRoom:banner=phonecall", four, banner: .onHoldForPhoneCall, paused: true),
    room("J-4.2", four, banner: .onHoldForPhoneCall, paused: true),
    room("VoiceRoom:ended=lost", four, end: .lost),
    room("J-4.3", four, end: .lost),
    room("VoiceRoom:ended=closed", four, end: .closed),
    room("J-5.1", four, end: .closed),
    room("VoiceRoom:ended=takenover", four, end: .takenOver(device: Cast.Devices.laptop)),
    room("J-5.2", four, end: .takenOver(device: Cast.Devices.laptop)),
    room("VoiceRoom:ended=disconnected", four, end: .disconnected),
    room("J-5.3", four, end: .disconnected),
    room("VoiceRoom:ended=removed", four, end: .removed),
    Fixture("HomeVoice", inVoice, next: onHome(inVoiceRows)),
    Fixture("J-6.3", lostCall, next: onHome(lostRows)),
    Fixture("ChannelVoice", with(Fixtures.channel) { $0.callBar = bar }, sends: InConversation.self),
    Fixture("J-6.2", Fixtures.writingInACall, sends: InConversation.self),
  ]

  // MARK: The people

  private static let ada = VoicePerson(person: Person(Cast.ada), you: true)
  private static func mira(speaking: Bool = false) -> VoicePerson { VoicePerson(person: Person(Cast.mira), speaking: speaking) }
  private static func sam(_ mark: VoiceMark = .none, sharing: Bool = false) -> VoicePerson { VoicePerson(person: Person(Cast.sam), voice: mark, sharing: sharing) }
  private static func bjorn(_ mark: VoiceMark = .none) -> VoicePerson { VoicePerson(person: Person(Cast.bjorn), voice: mark) }
  private static func person(_ cast: CastPerson, _ mark: VoiceMark = .none, speaking: Bool = false) -> VoicePerson { VoicePerson(person: Person(cast), speaking: speaking, voice: mark) }

  private static let four = [mira(speaking: true), sam(), bjorn(.muted), ada]
  private static let five = [mira(speaking: true), sam(.idle), bjorn(.muted), person(Cast.lin, .deafened), ada]
  private static let fourteen = [
    mira(speaking: true), sam(), bjorn(.muted), person(Cast.lin, .deafened), person(Cast.kari, .idle), person(Cast.edda), person(Cast.finn, speaking: true),
    person(Cast.greta, .muted), person(Cast.hugo), person(Cast.idun), person(Cast.joar, .muted), person(Cast.liv), person(Cast.nils, .idle), ada,
  ]
  private static let moved = [person(Cast.kari, .idle), ada]

  private static let outputs = OutputState(outputs: [
    Output(id: "speaker", way: .speaker, inUse: true), Output(id: "earpiece", way: .earpiece), Output(id: "earbuds", way: .bluetooth(name: Cast.Devices.earbuds)),
  ])

  // MARK: The pages

  /// The pages as designed, every button drawn: the app offers each only once its page is there (VoiceLead).
  private static let designed = Set(VoiceLead.allCases)

  private static func preview(_ id: String, _ people: [VoicePerson]?, _ door: Door = .open()) -> Fixture {
    Fixture(id, VoicePreviewState(id: idOf("lounge"), room: Cast.Rooms.lounge, server: Cast.midgard.name, people: people, door: door, offers: designed), sends: PreviewAction.self)
  }

  private static func room(
    _ id: String, _ people: [VoicePerson], in room: String = Cast.Rooms.lounge, sheet: RoomSheet? = nil, banner: RoomBanner? = nil, end: RoomEnd? = nil, paused: Bool = false
  ) -> Fixture {
    let state = RoomState(
      id: idOf(room.lowercased()), room: room, server: Cast.midgard.name, people: people, ping: 24, dock: DockState(), sheet: sheet, banner: banner, end: end, paused: paused,
      offers: designed)
    return Fixture(id, state, next: inRoom)
  }

  /// What the room's own buttons do in the gallery: the sheets open and close, the microphone and the headset change. Nothing leaves it.
  private static func inRoom(_ state: RoomState, _ action: RoomAction) -> RoomState {
    // A sheet stays, whatever is pressed in it: the page shows that state. A sweep's pull may close it, as a person's would.
    guard state.sheet == nil else { return state }
    var next = state
    switch action {
    case .outputs: next.sheet = .outputs(outputs)
    case .openPerson(let id): if let person = state.people.first(where: { $0.id == id }) { next.sheet = .personMenu(person: person, volume: 100, mutedForMe: false) }
    case .closeSheet, .pickOutput: next.sheet = nil
    case .mic, .magicTap: next.dock.mic = state.dock.mic == .on ? .muted : state.dock.mic == .muted ? .on : state.dock.mic
    case .deafen: next.dock.deafened.toggle()
    case .volume(_, let percent): if case .personMenu(let person, _, let muted) = state.sheet { next.sheet = .personMenu(person: person, volume: percent, mutedForMe: muted) }
    case .muteForMe(_, let on): if case .personMenu(let person, let volume, _) = state.sheet { next.sheet = .personMenu(person: person, volume: volume, mutedForMe: on) }
    default: break
    }
    return next
  }

  // MARK: The call elsewhere

  private static let bar = CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected)
  /// Home in a call: the person is listed in the room, "you", and counted.
  private static let inVoiceRows: [HomeRow] = channels.map { row in
    guard case .voice(let lounge) = row, lounge.name == Cast.Rooms.lounge else { return row }
    return .voice(VoiceRow(id: lounge.id, name: lounge.name, people: lounge.people + [ada]))
  }
  private static let inVoice = HomeState(server: ServerHead(id: Cast.midgard.at, name: Cast.midgard.name, online: 4, inVoice: 4, mentionsElsewhere: 2), rows: .ready(inVoiceRows), callBar: bar, tabs: marks)
  /// The call was lost while the person read elsewhere: nobody lists them in the room until Rejoin brings the call back.
  private static let lostRows = channels
  private static let lostCall = HomeState(server: head(mentionsElsewhere: 2), rows: .ready(lostRows), callLost: CallLost(room: Cast.Rooms.lounge, dropped: true), tabs: marks)

  private static func with(_ state: ConversationState, _ change: (inout ConversationState) -> Void) -> ConversationState {
    var next = state
    change(&next)
    return next
  }
}
