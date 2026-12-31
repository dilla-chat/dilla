import ScreenModels

extension Fixtures {
  static let join: [Fixture] = invite + account + key + factor + code + codes + homes + sheets + starts

  private static let instance: Host = host(Cast.midgard.host)
  private static let handle = Cast.ada.handle

  private static func host(_ name: String) -> Host {
    guard let host = Host.of(name) else { preconditionFailure("no host") }
    return host
  }

  // MARK: The invite

  private static let invite: [Fixture] = [
    Fixture("Join", opened(), next: typing),
    Fixture("A-5.2", opened(problem: .expired, leadsBack: true), next: typing),
    Fixture("A-6.1", opened(problem: .noNewAccounts, leadsBack: true), next: typing),
    Fixture("Join:state=unknown", opened(problem: .accountMayExist, leadsBack: true), next: typing),
    Fixture("Join:state=void", opened(problem: .expired, leadsBack: true, keyIsVoid: true), next: typing),
  ]

  private static func opened(problem: InviteProblem? = nil, leadsBack: Bool = false, keyIsVoid: Bool = false) -> JoinState {
    JoinState(invite: Secret(Cast.Invites.raid), host: instance, problem: problem, leadsBack: leadsBack, keyIsVoid: keyIsVoid)
  }

  private static func typing(_ state: JoinState, _ action: JoinAction) -> JoinState {
    guard case .edit(let invite) = action else { return state }
    var next = state
    (next.invite, next.problem) = (invite, nil)
    next.host = whereto(invite)
    return next
  }

  /// Where an invite leads, as the core would say it.
  static func whereto(_ invite: Secret) -> Host? {
    let scheme = "https://"
    return invite.text.hasPrefix(scheme) ? Host.of(String(invite.text.dropFirst(scheme.count).prefix { $0 != "/" })) : nil
  }

  // MARK: Name and password

  /// The instance takes no shorter one.
  private static let shortestPassword = 12

  private static let account: [Fixture] = [
    Fixture("Account", filled(), next: typing),
    Fixture("A-5.1", filled { $0.terms = Terms(ticked: true) }, next: typing),
    Fixture("A-5.3", filled { ($0.password, $0.nameProblem, $0.passwordTooShort) = (Secret(String(Cast.Secrets.password.prefix(8))), .taken, true) }, next: typing),
    Fixture("Account:state=void", filled { ($0.nameProblem, $0.keyIsVoid) = (.taken, true) }, next: typing),
  ]

  private static func filled(_ change: (inout AccountState) -> Void = { _ in }) -> AccountState {
    var state = AccountState(instance: instance, name: handle, password: Secret(Cast.Secrets.password))
    change(&state)
    return state
  }

  private static func typing(_ state: AccountState, _ action: AccountAction) -> AccountState {
    var next = state
    func lift() { if case .tooManyTries = state.failure {} else { next.failure = nil } }
    switch action {
    case .editName(let name): (next.name, next.nameProblem) = (name, nil); lift()
    case .editPassword(let password): (next.password, next.passwordTooShort) = (password, false); lift()
    case .tickTerms(let ticked): next.terms?.ticked = ticked
    case .agree: next.terms?.done = true
    case .create: next.passwordTooShort = state.password.text.count < shortestPassword
    default: break
    }
    return next
  }

  // MARK: The recovery key

  private static let key: [Fixture] = [
    Fixture("RecoveryKey", shown(), next: ticking),
    Fixture("RecoveryKey:state=making", shown(saved: true, busy: true), next: ticking),
    Fixture("RecoveryKey:state=dropped", shown(saved: true, failure: .connectionDropped), next: ticking),
    Fixture("RecoveryKey:state=otherinstance", shown(saved: true, failure: .otherInstance), next: ticking),
    Fixture("RecoveryKey:state=phonefailed", shown(saved: true, failure: .failed(code: "E_STORE")), next: ticking),
    Fixture("RecoveryKey:state=unknown", shown(saved: true, held: .unsure), next: ticking),
    Fixture("RecoveryKey:state=unknowndropped", shown(saved: true, failure: .connectionDropped, held: .unsure), next: ticking),
    Fixture("RecoveryKey:state=unknownwaiting", shown(saved: true, failure: .tooManyTries(seconds: 42), held: .unsure), next: ticking),
    Fixture("RecoveryKey:state=refused", shown(saved: true, held: .unsure, refusal: .nameTaken), next: ticking),
    Fixture("RecoveryKey:state=unfinished", shown(saved: true, held: .unfinished), next: ticking),
  ] + [("forget", Forget.asked), ("forgetting", .running), ("forgetfailed", .keyKept)].map { (state: String, forget: Forget) in
    // A pull does not close a question here: the sweep would go on behind it.
    Fixture("RecoveryKey:state=\(state)", shown(saved: true, held: .unsure, refusal: .nameTaken, forget: forget), sends: RecoveryKeyAction.self)
  }

  private static func shown(saved: Bool = false, busy: Bool = false, failure: AccountFailure? = nil, held: Held = .keys, refusal: Refusal? = nil, forget: Forget? = nil) -> RecoveryKeyState {
    let signs = Array(Cast.Secrets.recoveryKey), length = AddDeviceState.groupLength
    let groups = stride(from: 0, to: signs.count, by: length).map { Secret(String(signs[$0..<min($0 + length, signs.count)])) }
    return RecoveryKeyState(instance: instance, handle: handle, groups: groups, saved: saved, busy: busy, failure: failure, held: held, refusal: refusal, forget: forget)
  }

  private static func ticking(_ state: RecoveryKeyState, _ action: RecoveryKeyAction) -> RecoveryKeyState {
    var next = state
    switch action {
    case .tick(let saved): next.saved = saved
    case .forgetDevice: next.forget = .asked
    case .keepSignUp: next.forget = nil
    default: break
    }
    return next
  }

  // MARK: The second factor

  private static let factor: [Fixture] = [("", nil), (":state=forget", Forget.asked), (":state=forgetfailed", .connectionDropped)].map { (state: String, forget: Forget?) in
    let start = FactorState(instance: instance, handle: handle, passkeyPossible: true, forget: forget)
    guard forget == nil else { return Fixture("SecondFactor\(state)", start, sends: FactorAction.self) }
    return Fixture("SecondFactor", start) { (state: FactorState, action: FactorAction) in
      var next = state
      if action == .forgetDevice { next.forget = .asked }
      if action == .keepSignUp { next.forget = nil }
      return next
    }
  }

  private static let code: [Fixture] = [
    Fixture("Code", setup(), next: typing),
    Fixture("A-6.2", setup(problem: .connectionDropped), next: typing),
    Fixture("Code:state=again", setup(digits: "", replacesEarlier: true), next: typing),
  ]

  private static func setup(digits: String = "481204", problem: DigitsProblem? = nil, replacesEarlier: Bool = false) -> AuthenticatorState {
    AuthenticatorState(instance: instance, handle: handle, setupKey: Secret(Cast.Secrets.setupKey), digits: Secret(digits), problem: problem, replacesEarlier: replacesEarlier)
  }

  private static func typing(_ state: AuthenticatorState, _ action: AuthenticatorAction) -> AuthenticatorState {
    var next = state
    if case .edit(let digits) = action { (next.digits, next.problem) = (digits, nil) }
    return next
  }

  private static let codes: [Fixture] = [false, true].map { again in
    Fixture(again ? "Done:state=again" : "Done", BackupCodesState(instance: instance, handle: handle, codes: Cast.backupCodes.map(Secret.init), replacesEarlier: again)) { (state: BackupCodesState, action: BackupCodesAction) in
      var next = state
      if case .tick(let saved) = action { next.saved = saved }
      return next
    }
  }

  // MARK: Home, and the sheet over it

  private static let homes: [Fixture] = [
    Fixture("A-7.1", HomeState(server: nil, rows: .noServer(instance: instance, handle: handle)), sends: HomeAction.self),
    Fixture("A-7.2", behind(restored: Progress(done: 3, total: 10)), next: folding(counted)),
  ]

  /// Nobody is named in the voice channel here.
  private static let counted: [HomeRow] = sixRows.map { row in
    if case .voice(let voice) = row { .voice(VoiceRow(id: voice.id, name: voice.name, count: voice.count)) } else { row }
  }

  private static func behind(restored: Progress? = nil) -> HomeState {
    HomeState(server: head(mentionsElsewhere: 2), rows: .ready(counted), tabs: marks, restored: restored)
  }

  private static let sheets: [Fixture] = [("C-6.1", nil), ("C-6.2", .expired), ("States-C-6:state=signedout", .signedOut)].map { (id: String, problem: JoinServerProblem?) in
    let invite = JoinServerState(invite: Secret(Cast.Invites.vanaheim), instance: instance, handle: handle, problem: problem)
    return Fixture(id, InviteOverHome(home: behind(), invite: invite)) { (state: InviteOverHome, action: InviteOverHomeAction) in
      var next = state
      switch action {
      case .invite(.edit(let invite)):
        next.invite?.invite = invite
        if state.invite?.problem != .signedOut { next.invite?.problem = nil }
      default: break
      }
      return next
    }
  }

  // MARK: The next start after the app was ended

  private static let starts: [Fixture] = [
    Fixture("Start:state=noaccount", StartState(address: Cast.midgard.host, unfinished: .noAccount), next: typing),
    Fixture("Start:state=unknown", StartState(address: Cast.midgard.host, unfinished: .unknown(instance: instance, asking: false)), next: typing),
    Fixture("Start:state=forget", StartState(address: Cast.midgard.host, unfinished: .unknown(instance: instance, forget: .asked)), sends: StartAction.self),
    Fixture("Start:state=unfinished", StartState(address: Cast.midgard.host, unfinished: .unknown(instance: instance, isMade: true)), next: typing),
    Fixture("Start:state=otherinstance", doubted(.otherInstance), next: typing),
    Fixture("Start:state=wait", doubted(.tooManyTries(seconds: 42)), next: typing),
    Fixture("Start:state=madeinvite", StartState(invite: Secret(Cast.Invites.raid), address: Cast.midgard.host, unfinished: .unknown(instance: instance, isMade: true), inviteHost: instance), next: typing),
    Fixture("SignIn:state=mayexist", SignInState(instance: Cast.midgard.host, name: Cast.mira.handle, password: Secret(Cast.Secrets.password), problem: .accountMayExist, accountMayExist: true), next: typing),
    Fixture("Start:state=unknowninvite", StartState(invite: Secret(Cast.Invites.raid), address: Cast.midgard.host, unfinished: .unknown(instance: instance, asking: false), inviteHost: instance), next: typing),
  ]

  /// It was asked again, and that came to nothing.
  private static func doubted(_ failure: AccountFailure) -> StartState {
    StartState(address: Cast.midgard.host, unfinished: .unknown(instance: instance, failure: failure))
  }
}
