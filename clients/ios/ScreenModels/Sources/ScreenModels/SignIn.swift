// The five steps from the first start to Home. What is typed lives in the state, so it survives whatever else changes.

// MARK: Which instance?

public struct InstanceRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: String
  public let host: String
  public let handle: String

  public init(id: String, host: String, handle: String) {
    self.id = id
    self.host = host.plain
    self.handle = handle.plain
  }
}

/// The app was ended while an account was being made.
public enum Unfinished: Equatable, Sendable, Discreet {
  /// None was made. The recovery key that was shown is over.
  case noAccount
  /// The answer was lost, so it may be there, and with `isMade` it is and is not finished. Only a certain answer ends this, or the person
  /// who forgets it. `asking`: the instance is asked again. `forget`: the person is asked whether to forget it. `failure`: why the last asking came to
  /// nothing, with which it is as unknown as before. While that is a wait with seconds, the instance is not asked.
  case unknown(instance: Host, asking: Bool = false, forget: Forget? = nil, isMade: Bool = false, failure: AccountFailure? = nil)

  /// What `StartAction.askAgain` does with the page, before the engine's `resume()` is called.
  public var asked: Unfinished {
    guard case .unknown(let instance, _, let forget, let isMade, _) = self else { return self }
    return .unknown(instance: instance, asking: true, forget: forget, isMade: isMade)
  }

  /// Decided as on the page of the key (`RecoveryKeyState.after`), by what the engine says after this answer. Only that an answer was lost
  /// is said here as well: nothing else on Start says that there is no connection.
  public func after(_ answer: AccountAnswer, held: Held?) -> AfterAsking {
    guard case .unknown(let instance, _, let forget, let isMade, _) = self else { return .shows(self) }
    if answer == .made { return .made }
    if held == .keys || held == .nothing && answer == .noAccount { return .shows(.noAccount) }
    return .shows(.unknown(instance: instance, forget: forget, isMade: held.map { $0 == .unfinished } ?? isMade, failure: answer.failure(mayExist: false)))
  }
}

/// Where `StartAction.askAgain` leads.
public enum AfterAsking: Equatable, Sendable {
  /// To the second factor.
  case made
  /// Start stays, with this. For `noAccount` the engine's `reset()` goes first, where keys are held.
  case shows(Unfinished)
}

public enum StartProblem: Equatable, Sendable, CaseIterable { case couldNotConnect, badInvite }

public struct StartState: Equatable, Sendable, Discreet {
  public var invite: Secret
  public var address: String
  public var instances: [InstanceRow]
  public var checking: Bool
  /// The instance that is checked. An invite or a row leads to one that is not in the address field.
  public var checkedHost: String?
  public var problem: StartProblem?
  public var unfinished: Unfinished?
  /// Where the invite leads, read from it on this phone. Nil while it leads nowhere.
  public var inviteHost: Host?

  public init(invite: Secret = Secret(""), address: String = "", instances: [InstanceRow] = [], checking: Bool = false, checkedHost: String? = nil, problem: StartProblem? = nil, unfinished: Unfinished? = nil, inviteHost: Host? = nil) {
    self.invite = invite
    self.address = address
    self.instances = instances
    self.checking = checking
    self.checkedHost = checkedHost?.plain
    self.problem = problem
    self.unfinished = unfinished
    self.inviteHost = inviteHost
  }

  /// The invite leads to where an account may be already, so it is not used: a second key would take the place of the first. An
  /// address leads to signing in, and an invite to another instance to an account there: both stay open.
  public var isRefused: Bool { if case .unknown(let instance, _, _, _, _) = unfinished { inviteHost == instance } else { false } }

  /// Whether the action means anything now. A second tap may come before the screen shows that the first one is under way.
  public func takes(_ action: StartAction) -> Bool {
    switch (action, unfinished) {
    case (.askAgain, .unknown(_, asking: false, forget: nil, _, let failure)): !checking && failure?.isWait != true
    case (.forgetDevice, .unknown(_, _, forget: nil, _, _)): !checking
    // Once the instance has answered there is nothing to forget.
    case (.forgetSignUp, .unknown(_, _, let forget, _, _)), (.keepSignUp, .unknown(_, _, let forget, _, _)): forget.isOpen
    case (.askAgain, _), (.forgetDevice, _), (.forgetSignUp, _), (.keepSignUp, _): false
    case (.connect, _): !checking && !isRefused
    default: !checking
    }
  }
}

public enum StartAction: Equatable, Sendable, Discreet {
  case editInvite(Secret)
  case pasteInvite
  case editAddress(String)
  case connect
  case open(instanceId: String)
  /// Whether the account of `Unfinished.unknown` is there.
  case askAgain
  /// Asks first, with `forget`. Nothing goes yet.
  case forgetDevice
  /// By `toForget`, which can fail: see `Forget`. The keys of `Unfinished.unknown` and all that is known of it go from this phone. `unfinished` is nil after it, now and at every
  /// next start, and never `noAccount`: the account may exist. Only these keys could finish it.
  case forgetSignUp
  case keepSignUp
}

// MARK: Name and password, or a passkey

public enum PasskeyWay: Equatable, Sendable, CaseIterable {
  case offered
  /// The instance's page is open in a sheet over this screen.
  case waiting
  /// Only on iPhone: the instance's certificate is not one that everybody trusts.
  case notPossibleHere
}

public enum SignInProblem: Equatable, Sendable {
  case wrongPassword
  case tooManyTries(seconds: Int)
  case passkeyClosed
  case passkeyUnknown
  /// The instance knows it, but not as one of the account that is signing in.
  case passkeyOfAnotherAccount
  /// The account is older than the rule that asks for a second factor.
  case noSecondFactor
  /// Nothing on this phone can help: the account has to be opened on its first device.
  case noRecoveryData
  case connectionDropped
  /// Somebody else signs in where an account may exist. Said once, before that sign-in goes on; `signIn` then goes on, on the way that
  /// was begun. What is known of the sign-up stays, with its keys.
  case accountMayExist
}

public struct SignInState: Equatable, Sendable, Discreet {
  public var instance: String
  public var name: String
  /// The account, once the instance has said which: a passkey needs no name typed.
  public var handle: String?
  public var password: Secret
  public var passkey: PasskeyWay
  public var problem: SignInProblem?
  public var busy: Bool
  /// The page of the identity provider is open. While that or a passkey is waited for there is no problem: the page would not show it.
  public var atProvider: Bool
  /// One was asked for here and the answer was lost, so no other can be begun from this page. Signing in stays open. With the name of
  /// that sign-up it is the certain answer "made" only if the account has its device or keys, which the instance is asked.
  public var accountMayExist: Bool
  /// It was made for certain, and is not finished.
  public var accountIsMade: Bool

  public init(instance: String, name: String = "", handle: String? = nil, password: Secret = Secret(""), passkey: PasskeyWay = .offered, problem: SignInProblem? = nil, busy: Bool = false, atProvider: Bool = false, accountMayExist: Bool = false, accountIsMade: Bool = false) {
    self.instance = instance.plain
    self.name = name
    self.handle = handle?.plain
    self.password = password
    self.passkey = passkey
    self.problem = problem
    self.busy = busy
    self.atProvider = atProvider
    self.accountMayExist = accountMayExist
    self.accountIsMade = accountIsMade
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: SignInAction) -> Bool {
    switch action {
    case .back, .backToInstances, .useAnotherAccount, .cancelPasskey, .cancelProvider, .openPageAgain: true
    case .signIn: if case .tooManyTries = problem { false } else { !busy }
    case .createAccount: !busy && !accountMayExist
    default: !busy
    }
  }
}

public enum SecondFactor: Equatable, Sendable, CaseIterable { case authenticatorApp, passkey }

public enum SignInAction: Equatable, Sendable, Discreet {
  case editName(String)
  case editPassword(Secret)
  case signIn
  case usePasskey
  case useIdentityProvider
  case openPageAgain
  case cancelPasskey
  case cancelProvider
  case usePassword
  case addSecondFactor(SecondFactor)
  case createAccount
  case useAnotherAccount
  case backToInstances
  case back
}

// MARK: The code

/// A code of the authenticator app has six digits, a backup code 26 letters and digits.
public enum CodeKind: Equatable, Sendable, CaseIterable { case authenticator, backup }

public enum CodeProblem: Equatable, Sendable {
  /// The page stays: the view-model signs in again by itself. It takes a wrong code of the authenticator away, as that one is over.
  /// A backup code stays, as a letter of it may be misread.
  case wrong
  /// Lost while the code was on its way. The code stays, and `verify` tries again.
  case connectionDropped
  /// So many wrong ones that the instance takes none for a while.
  case tooManyTries(seconds: Int)
}

public struct CodeState: Equatable, Sendable, Discreet {
  public static let length = 6
  public static let backupLength = 26

  public var instance: String
  public var handle: String
  /// Of the kind that is asked for. The other kind starts with an empty field.
  public var kind: CodeKind
  /// What was typed: digits only for the authenticator, and a backup code with its dashes and in either case.
  public var code: Secret
  public var problem: CodeProblem?
  public var busy: Bool
  /// The last code that was sent and got no answer of the instance, as it was sent. It stays through every refusal and every edit.
  public var unanswered: Secret?

  public init(instance: String, handle: String, kind: CodeKind = .authenticator, code: Secret = Secret(""), problem: CodeProblem? = nil, busy: Bool = false, unanswered: Secret? = nil) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.kind = kind
    self.code = code
    self.problem = problem
    self.busy = busy
    self.unanswered = unanswered
  }

  /// A backup code works once, and a try whose answer was lost may have used it. That is so for this very code, however it is written
  /// and also when it is typed anew, and for no other.
  public var mayHaveArrived: Bool {
    func signs(_ code: Secret) -> [Unicode.Scalar] { code.text.uppercased().unicodeScalars.filter(\.isLetterOrDigit) }
    return kind == .backup && unanswered.map { signs($0) == signs(code) } == true
  }

  /// With what is typed now, and nothing wrong with it. A wait ends only with the clock.
  public func with(_ typed: Secret) -> CodeState {
    var next = self
    next.code = typed
    if case .tooManyTries = problem {} else { next.problem = nil }
    return next
  }

  /// The other kind of code starts empty. A wait stays.
  public func with(_ kind: CodeKind) -> CodeState {
    var next = with(Secret(""))
    next.kind = kind
    return next
  }

  /// With or without the dashes between its groups, a backup code is the same code.
  public var isWhole: Bool {
    switch kind {
    case .authenticator: code.text.count == Self.length
    case .backup: code.text.unicodeScalars.count(where: \.isLetterOrDigit) == Self.backupLength
    }
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: CodeAction) -> Bool {
    switch action {
    case .back: true
    case .verify: if case .tooManyTries = problem { false } else { !busy && isWhole }
    case .edit, .useBackupCode, .useAuthenticatorApp: !busy
    }
  }

  /// The digits of what was typed or pasted: "123 456" is a code too.
  public static func digits(in text: String) -> String {
    String(text.filter { $0.isASCII && $0.isNumber }.prefix(length))
  }
}

public enum CodeAction: Equatable, Sendable, Discreet {
  case edit(Secret)
  case verify
  case useBackupCode
  case useAuthenticatorApp
  case back
}

// MARK: The recovery key

public enum KeyHelper: Equatable, Hashable, Sendable, CaseIterable { case paste, scanText, passwords }

public enum KeyProblem: Equatable, Sendable {
  /// Counted from 1, as they are said; empty when only the whole key is known to be wrong.
  case wrongKey(wrongGroups: [Int])
  /// The key is not the problem: another device repairs the data, and then the same key works.
  case damagedData
  case tooShort
  /// Half of a key is as long as a backup code, so this does not come while a person types: only after a helper, many letters at
  /// once, or `keyLeft`.
  case backupCodeTyped
  case tooManyDevices
  /// The key stays, and `add` tries again.
  case connectionDropped
  /// The sign-in is only good for a while. The key goes with it: the state drops it.
  case signInRanOut
  /// The key stays. Only the clock ends it, and neither an edit nor a helper. Nil when the instance does not say how long: then it may
  /// be tried again.
  case tooManyTries(seconds: Int?)
}

public struct AddDeviceState: Equatable, Sendable, Discreet {
  public static let length = 52
  public static let groupLength = 4

  public var instance: String
  public var handle: String
  /// As it was typed: `signs` is what counts of it.
  public var key: Secret
  public var helpers: Set<KeyHelper>
  public var problem: KeyProblem? { didSet { if problem == .signInRanOut { key = Secret("") } } }
  public var adding: Bool
  /// The answer to a try was lost, so this phone may be one of the devices already. Only a certain answer ends it, and not an edit.
  public var mayHaveArrived: Bool

  public init(instance: String, handle: String, key: Secret = Secret(""), helpers: Set<KeyHelper> = Set(KeyHelper.allCases), problem: KeyProblem? = nil, adding: Bool = false, mayHaveArrived: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.key = problem == .signInRanOut ? Secret("") : key
    self.mayHaveArrived = mayHaveArrived
    self.helpers = helpers
    self.problem = problem
    self.adding = adding
  }

  /// The letters and digits of what was typed.
  public var signs: String { Self.key(in: key.text) }

  public var isWhole: Bool { signs.count == Self.length }

  /// With what is typed now. An edit lifts what is wrong with the key, and no wait.
  public func with(_ typed: Secret) -> AddDeviceState {
    var next = self
    next.key = typed
    if case .tooManyTries = problem {} else { next.problem = nil }
    return next
  }

  /// Whether the action means anything now: see `StartState`. A key that was refused has to be changed first. For one device too
  /// many, for damaged data and after a lost connection the same one may be tried again.
  public func takes(_ action: AddDeviceAction) -> Bool {
    switch action {
    case .back, .backToInstances: true
    case .add: !adding && isWhole && [nil, .tooManyDevices, .damagedData, .connectionDropped, .tooManyTries(seconds: nil)].contains(problem)
    case .edit, .use, .keyLeft, .signInAgain: !adding
    }
  }

  /// The characters of a key, without the spaces, dashes and small letters it may have been written down with.
  public static func key(in text: String) -> String {
    String(text.uppercased().filter(isSign).prefix(length))
  }

  private static func isSign(_ letter: Character) -> Bool { letter.isASCII && (letter.isLetter || letter.isNumber) }

  /// What the field keeps of what was typed: the dashes and spaces that it was written down with stay, and nothing after a whole key.
  public static func typed(in text: String) -> String {
    var kept = "", count = 0
    for letter in text.uppercased() where isSign(letter) || (letter == "-" || letter == " ") {
      if count == length { break }
      kept.append(letter)
      if isSign(letter) { count += 1 }
    }
    return kept
  }

  /// The key's 13 groups of four; those not typed yet are shorter or empty.
  public var groups: [String] {
    let all = Array(signs)
    return stride(from: 0, to: Self.length, by: Self.groupLength).map { from in
      String(all[min(from, all.count)..<min(from + Self.groupLength, all.count)])
    }
  }
}

public enum AddDeviceAction: Equatable, Sendable, Discreet {
  case edit(Secret)
  /// The person has left the field: what is in there is what they mean.
  case keyLeft
  case use(KeyHelper)
  case add
  case signInAgain
  case backToInstances
  case back
}

// MARK: Done

public struct AddedState: Equatable, Sendable, Discreet {
  public var instance: String
  public var handle: String
  public var deviceName: String
  /// How much of the history is here. Nothing where there is none to restore. The card stays as long as this step does, also once all of
  /// it is here; only on Home it goes away by itself.
  public var restored: Progress?
  /// Some of it could not be restored. That stays said until the person closes it.
  public var hasGaps: Bool

  public init(instance: String, handle: String, deviceName: String, restored: Progress? = nil, hasGaps: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.deviceName = deviceName.plain
    self.restored = restored
    self.hasGaps = hasGaps
  }
}

public enum AddedAction: Equatable, Sendable { case openDilla, closeHistory }
