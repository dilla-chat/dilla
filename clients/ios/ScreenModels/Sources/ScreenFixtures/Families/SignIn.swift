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
    Fixture("A-1.3", StartState(invite: Secret(Cast.Invites.bad), problem: .badInvite), next: typing),
  ]

  static func typing(_ state: StartState, _ action: StartAction) -> StartState {
    var next = state
    switch action {
    case .editInvite(let text): (next.invite, next.inviteHost) = (text, whereto(text))
    case .editAddress(let text): next.address = text
    case .pasteInvite: (next.invite, next.inviteHost) = (Secret(Cast.Invites.raid), whereto(Secret(Cast.Invites.raid)))
    case .forgetDevice, .keepSignUp:
      if case .unknown(let instance, let asking, _, let isMade, let failure) = state.unfinished { next.unfinished = .unknown(instance: instance, asking: asking, forget: action == .forgetDevice ? .asked : nil, isMade: isMade, failure: failure) }
    case .forgetSignUp: next.unfinished = nil
    case .askAgain: next.unfinished = state.unfinished?.asked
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
    Fixture("SI-3.1", SignInState(instance: instance, atProvider: true), next: typing),
    Fixture("SI-3.2", SignInState(instance: instance, problem: .passkeyOfAnotherAccount), next: typing),
  ]

  private static func signedOut(passkey: PasskeyWay = .offered, problem: SignInProblem? = nil) -> SignInState {
    SignInState(instance: instance, name: handle, password: Secret(Cast.Secrets.password), passkey: passkey, problem: problem)
  }

  static func typing(_ state: SignInState, _ action: SignInAction) -> SignInState {
    var next = state
    switch action {
    case .editName(let text): next.name = text
    case .editPassword(let text): next.password = text
    case .usePasskey: next.passkey = .waiting; next.problem = nil
    case .cancelPasskey: next.passkey = .offered; next.problem = .passkeyClosed
    case .useIdentityProvider: next.atProvider = true; next.problem = nil
    case .cancelProvider: next.atProvider = false
    case .usePassword: next.problem = nil
    default: break
    }
    return next
  }

  // MARK: The code

  private static let code: [Fixture] = [
    Fixture("SignInCode", asked(Cast.Secrets.signInCode), next: typing),
    Fixture("SI-1.1", asked("", problem: .wrong), next: typing),
    Fixture("SI-1.2", asked("4812"), next: typing),
    Fixture("SI-1.3", asked(Cast.backupCodes[0], .backup), next: typing),
    Fixture("SI-1.4", asked(Cast.Secrets.refusedBackupCode, .backup, problem: .wrong), next: typing),
    Fixture("States-SI-1:state=maybeused", asked(Cast.Secrets.refusedBackupCode, .backup, problem: .wrong, unanswered: Secret(Cast.Secrets.refusedBackupCode)), next: typing),
    Fixture("SI-2.1", asked(Cast.Secrets.signInCode, problem: .connectionDropped), next: typing),
  ]

  private static func asked(_ code: String, _ kind: CodeKind = .authenticator, problem: CodeProblem? = nil, unanswered: Secret? = nil) -> CodeState {
    CodeState(instance: instance, handle: handle, kind: kind, code: Secret(code), problem: problem, unanswered: unanswered)
  }

  private static func typing(_ state: CodeState, _ action: CodeAction) -> CodeState {
    switch action {
    case .edit(let code): state.with(code)
    case .useBackupCode: state.with(.backup)
    case .useAuthenticatorApp: state.with(.authenticator)
    case .verify, .back: state
    }
  }

  // MARK: The recovery key

  private static let key: [Fixture] = [
    Fixture("AddDevice", adding(String(Cast.Secrets.recoveryKey.prefix(22))), next: typing),
    Fixture("B-1.1", adding(oneWrongLetter, problem: .wrongKey(wrongGroups: [6])), next: typing),
    Fixture("B-1.2", adding(Cast.Secrets.recoveryKey, busy: true), next: typing),
    Fixture("SI-2.2", adding(Cast.Secrets.recoveryKey, problem: .connectionDropped), next: typing),
    Fixture("SI-2.3", adding("", problem: .signInRanOut), next: typing),
    Fixture("SI-4.1", adding(String(Cast.Secrets.recoveryKey.prefix(44)), problem: .tooShort), next: typing),
    Fixture("SI-4.2", adding(Cast.backupCodes[0], problem: .backupCodeTyped), next: typing),
    Fixture("SI-4.3", adding(Cast.Secrets.recoveryKey, problem: .tooManyDevices), next: typing),
    Fixture("States-SI-4:state=maybeadded", adding(Cast.Secrets.recoveryKey, problem: .tooManyDevices, mayHaveArrived: true), next: typing),
    Fixture("States-SI-2:state=waiting", adding(Cast.Secrets.recoveryKey, problem: .tooManyTries(seconds: 42)), next: typing),
    Fixture("States-44-5:state=damaged", adding(Cast.Secrets.recoveryKey, problem: .damagedData), next: typing),
    Fixture("44-5.3", adding(Cast.Secrets.recoveryKey, problem: .wrongKey(wrongGroups: [])), next: typing),
  ]

  /// The sixth group reads MNPO where the key has MNPQ.
  private static let oneWrongLetter: String = {
    var letters = Array(Cast.Secrets.recoveryKey)
    letters[23] = "O"
    return String(letters)
  }()

  private static func adding(_ key: String, problem: KeyProblem? = nil, busy: Bool = false, mayHaveArrived: Bool = false) -> AddDeviceState {
    AddDeviceState(instance: instance, handle: handle, key: Secret(key), problem: problem, adding: busy, mayHaveArrived: mayHaveArrived)
  }

  private static func typing(_ state: AddDeviceState, _ action: AddDeviceAction) -> AddDeviceState {
    switch action {
    case .edit(let key): state.with(key)
    case .use: state.with(Secret(Cast.Secrets.recoveryKey))
    default: state
    }
  }

  // MARK: Done

  private static let done: [Fixture] = [
    Fixture("Added", added(3), next: closing),
    Fixture("SI-5.1", added(10), next: closing),
    Fixture("SI-5.2", added(3, hasGaps: true), next: closing),
  ]

  private static func added(_ done: Int, hasGaps: Bool = false) -> AddedState {
    AddedState(instance: instance, handle: handle, deviceName: Cast.Devices.phone, restored: Progress(done: done, total: 10), hasGaps: hasGaps)
  }

  private static func closing(_ state: AddedState, _ action: AddedAction) -> AddedState {
    var next = state
    if action == .closeHistory { (next.restored, next.hasGaps) = (nil, false) }
    return next
  }

  // MARK: The first look at Home

  static let marks = TabMarks(messages: .new(2), activity: .mention(3))

  public static let atHome = HomeState(server: head(mentionsElsewhere: 2), rows: .ready(channels), tabs: marks)

  private static let main: [Fixture] = [
    Fixture("Main", atHome, next: onHome(channels)),
    Fixture("C-1.1", HomeState(server: head(), rows: .loading, tabs: marks), next: folding([])),
    Fixture("C-1.2", HomeState(server: head(mentionsElsewhere: 2), connection: .offline, rows: .ready(sixRows), tabs: marks), next: folding(sixRows)),
    Fixture("410-1.1", HomeState(server: head(), rows: .ready([.voice(VoiceRow(id: idOf("lounge"), name: Cast.Rooms.lounge, count: 3)), general, loot, long])), next: folding([])),
  ]

  static func head(mentionsElsewhere: Int = 0) -> ServerHead {
    ServerHead(id: Cast.midgard.at, name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: mentionsElsewhere)
  }

  private static let lounge = HomeRow.voice(VoiceRow(id: idOf("lounge"), name: Cast.Rooms.lounge, people: [
    VoicePerson(person: Person(Cast.mira), speaking: true), VoicePerson(person: Person(Cast.sam), sharing: true), VoicePerson(person: Person(Cast.bjorn), voice: .muted),
  ]))
  private static let general = HomeRow.channel(ChannelRow(id: idOf("general"), name: Cast.Channels.general, last: LastMessage(author: Cast.mira.name, quote(Cast.Messages.packingList)), mark: .new(3)))
  private static let raids = HomeRow.category(CategoryRow(id: idOf("raids"), name: Cast.Categories.raids, shown: 3, total: 3))
  private static let loot = HomeRow.channel(ChannelRow(id: idOf("loot"), name: Cast.Channels.loot, last: LastMessage(author: Cast.lin.name, quote("@\(Cast.ada.name) \(Cast.Messages.whichChest)")), mark: .mention(1)))
  private static let long = HomeRow.channel(ChannelRow(id: idOf("long"), name: Cast.Channels.longName))

  private static let fewer: [HomeRow] = [lounge, general, raids, loot, long]
  /// As the boards draw it: fewer channels than there are.
  static let sixRows: [HomeRow] = fewer + [.voice(VoiceRow(id: idOf("harbour"), name: Cast.Rooms.harbour))]
  static let channels: [HomeRow] = fewer + [
    .channel(ChannelRow(id: idOf("officers"), name: Cast.Channels.officers, isPrivate: true)),
    .voice(VoiceRow(id: idOf("harbour"), name: Cast.Rooms.harbour)), .voice(VoiceRow(id: idOf("afk"), name: Cast.Rooms.afk, isAfk: true)),
  ]

  /// Folds a category and opens it again. Folded, it keeps its channels with something new.
  static func folding(_ whole: [HomeRow]) -> @Sendable (HomeState, HomeAction) -> HomeState {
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
