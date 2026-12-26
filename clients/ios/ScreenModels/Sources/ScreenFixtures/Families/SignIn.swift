import ScreenModels

extension Fixtures {
  static let signIn: [Fixture] = start + password + code + key + done + main + tabs

  // MARK: Which instance?

  private static let instance = Cast.midgard.host
  private static let handle = Cast.ada.handle

  private static let start: [Fixture] = [
    Fixture("Start", StartState(address: instance), next: typing),
    Fixture("A-1.1", StartState(address: instance, checking: true), next: typing),
    Fixture("A-1.2", StartState(address: Cast.Invites.badAddress, problem: .couldNotConnect), next: typing),
    Fixture("A-1.3", StartState(invite: Cast.Invites.bad, problem: .badInvite), next: typing),
  ]

  private static func typing(_ state: StartState, _ action: StartAction) -> StartState {
    var next = state
    switch action {
    case .editInvite(let text): next.invite = text
    case .editAddress(let text): next.address = text
    case .pasteInvite: next.invite = Cast.Invites.raid
    case .connect, .open: break
    }
    return next
  }

  // MARK: Name and password, or a passkey

  private static let password: [Fixture] = [
    Fixture("SignIn", signedOut(), next: typing),
    Fixture("A-2.1", signedOut(problem: .wrongPassword), next: typing),
    Fixture("A-2.2", signedOut(problem: .tooManyTries(seconds: 42)), next: typing),
    Fixture("A-2.3", signedOut(passkey: .waiting), next: typing),
    Fixture("A-3.2", signedOut(problem: .passkeyClosed), next: typing),
    Fixture("A-3.3", signedOut(problem: .noSecondFactor), next: typing),
    Fixture("A-4.1", signedOut(problem: .noRecoveryData), next: typing),
  ]

  private static func signedOut(passkey: PasskeyWay = .offered, problem: SignInProblem? = nil) -> SignInState {
    SignInState(instance: instance, name: handle, password: Cast.Secrets.password, passkey: passkey, problem: problem)
  }

  private static func typing(_ state: SignInState, _ action: SignInAction) -> SignInState {
    var next = state
    switch action {
    case .editName(let text): next.name = text
    case .editPassword(let text): next.password = text
    case .usePasskey, .openPageAgain: next.passkey = .waiting; next.problem = nil
    case .cancelPasskey: next.passkey = .offered; next.problem = .passkeyClosed
    case .usePassword: next.problem = nil
    default: break
    }
    return next
  }

  // MARK: The code

  private static let code: [Fixture] = [Fixture("SignInCode", CodeState(instance: instance, handle: handle)) { (state: CodeState, action: CodeAction) in
    var next = state
    if case .edit(let digits) = action { next.digits = digits }
    return next
  }]

  // MARK: The recovery key

  private static let key: [Fixture] = [
    Fixture("AddDevice", adding(String(Cast.Secrets.recoveryKey.prefix(22))), next: typing),
    Fixture("B-1.1", adding(oneWrongLetter, problem: .wrongKey(wrongGroups: [6])), next: typing),
    Fixture("B-1.2", adding(Cast.Secrets.recoveryKey, busy: true), next: typing),
    Fixture("44-5.3", adding(Cast.Secrets.recoveryKey, problem: .damagedData), next: typing),
  ]

  /// The sixth group reads MNPO where the key has MNPQ.
  private static let oneWrongLetter: String = {
    var letters = Array(Cast.Secrets.recoveryKey)
    letters[23] = "O"
    return String(letters)
  }()

  private static func adding(_ key: String, problem: KeyProblem? = nil, busy: Bool = false) -> AddDeviceState {
    AddDeviceState(instance: instance, handle: handle, key: key, problem: problem, adding: busy)
  }

  private static func typing(_ state: AddDeviceState, _ action: AddDeviceAction) -> AddDeviceState {
    var next = state
    switch action {
    case .edit(let key): next.key = key; next.problem = nil
    case .use: next.key = Cast.Secrets.recoveryKey; next.problem = nil
    default: break
    }
    return next
  }

  // MARK: Done

  private static let done: [Fixture] = [
    Fixture("Added", AddedState(instance: instance, handle: handle, deviceName: Cast.Devices.phone, restored: Progress(done: 3, total: 10)), sends: AddedAction.self),
  ]

  // MARK: The first look at Home

  private static let marks = TabMarks(messages: .new(2), activity: .mention(3))

  private static let main: [Fixture] = [
    Fixture("Main", HomeState(server: head(mentionsElsewhere: 2), rows: .ready(channels), tabs: marks), next: folding(channels)),
    Fixture("C-1.1", HomeState(server: head(), rows: .loading, tabs: marks), next: folding([])),
    Fixture("C-1.2", HomeState(server: head(mentionsElsewhere: 2), connection: .offline, rows: .ready(offline), tabs: marks), next: folding(offline)),
    Fixture("410-1.1", HomeState(server: head(), rows: .ready(fewer.filter { if case .category = $0 { false } else { true } })), next: folding([])),
  ]

  private static func head(mentionsElsewhere: Int = 0) -> ServerHead {
    ServerHead(name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: mentionsElsewhere)
  }

  private static let lounge = HomeRow.voice(VoiceRow(id: "lounge", name: Cast.Rooms.lounge, people: [
    VoicePerson(person: person(Cast.mira), speaking: true), VoicePerson(person: person(Cast.sam), sharing: true), VoicePerson(person: person(Cast.bjorn), voice: .muted),
  ]))
  private static let general = HomeRow.channel(ChannelRow(id: "general", name: Cast.Channels.general, preview: "\(Cast.mira.name): \(Cast.Messages.packingList)", mark: .new(3)))
  private static let raids = HomeRow.category(CategoryRow(id: "raids", name: Cast.Categories.raids, shown: 3, total: 3))
  private static let loot = HomeRow.channel(ChannelRow(id: "loot", name: Cast.Channels.loot, preview: "\(Cast.lin.name): @\(Cast.ada.name) \(Cast.Messages.whichChest)", mark: .mention(1)))
  private static let long = HomeRow.channel(ChannelRow(id: "long", name: Cast.Channels.longName))

  private static let fewer: [HomeRow] = [lounge, general, raids, loot, long]
  private static let offline: [HomeRow] = fewer + [.voice(VoiceRow(id: "harbour", name: Cast.Rooms.harbour))]
  private static let channels: [HomeRow] = fewer + [
    .channel(ChannelRow(id: "officers", name: Cast.Channels.officers, isPrivate: true)),
    .voice(VoiceRow(id: "harbour", name: Cast.Rooms.harbour)), .voice(VoiceRow(id: "afk", name: Cast.Rooms.afk, isAfk: true)),
  ]

  static func person(_ cast: CastPerson, presence: Presence = .online) -> Person {
    Person(id: cast.id, name: cast.name, handle: cast.handle, initials: AvatarRule.initials(of: cast.name), isBot: cast.isBot, presence: presence)
  }

  /// Folds a category and opens it again. Folded, it keeps its channels with something new.
  private static func folding(_ whole: [HomeRow]) -> @Sendable (HomeState, HomeAction) -> HomeState {
    { state, action in
      guard case .toggleCategory(let id) = action, case .ready(let rows) = state.rows else { return state }
      let isOpen = rows.contains { if case .category(let category) = $0 { category.id == id && !category.folded } else { false } }
      var next = state, within = false, shown: [HomeRow] = []
      for row in whole {
        switch row {
        case .category(let category):
          within = isOpen && category.id == id
          guard within else { break }
          let kept = whole.drop { $0 != row }.dropFirst().prefix { if case .channel = $0 { true } else { false } }
          shown.append(.category(CategoryRow(id: id, name: category.name, folded: true, shown: kept.count(where: hasNews), total: kept.count)))
          continue
        case .channel: if within && !hasNews(row) { continue }
        case .voice: within = false
        }
        shown.append(row)
      }
      next.rows = .ready(shown)
      return next
    }
  }

  private static func hasNews(_ row: HomeRow) -> Bool { if case .channel(let channel) = row { channel.mark != .none } else { false } }

  // MARK: The bar alone

  private static let tabs: [Fixture] = [("home", HomeTab.home), ("dms", .messages), ("activity", .activity), ("you", .you)].map { name, tab in
    Fixture("Tabs:active=\(name)", TabsState(active: tab, marks: marks)) { (state: TabsState, action: TabsAction) in
      guard case .tab(let tab) = action else { return state }
      return TabsState(active: tab, marks: state.marks)
    }
  }
}
