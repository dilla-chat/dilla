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
  /// The answer was lost, so it may be there. `asking`: the instance is asked again.
  case unknown(instance: Host, asking: Bool)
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

  public init(invite: Secret = Secret(""), address: String = "", instances: [InstanceRow] = [], checking: Bool = false, checkedHost: String? = nil, problem: StartProblem? = nil, unfinished: Unfinished? = nil) {
    self.invite = invite
    self.address = address
    self.instances = instances
    self.checking = checking
    self.checkedHost = checkedHost?.plain
    self.problem = problem
    self.unfinished = unfinished
  }

  /// Whether the action means anything now. A second tap may come before the screen shows that the first one is under way.
  public func takes(_ action: StartAction) -> Bool {
    guard action == .askAgain else { return !checking }
    return if case .unknown(_, asking: false) = unfinished { !checking } else { false }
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

  public init(instance: String, name: String = "", handle: String? = nil, password: Secret = Secret(""), passkey: PasskeyWay = .offered, problem: SignInProblem? = nil, busy: Bool = false, atProvider: Bool = false) {
    self.instance = instance.plain
    self.name = name
    self.handle = handle?.plain
    self.password = password
    self.passkey = passkey
    self.problem = problem
    self.busy = busy
    self.atProvider = atProvider
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: SignInAction) -> Bool {
    switch action {
    case .back, .backToInstances, .useAnotherAccount, .cancelPasskey, .cancelProvider, .openPageAgain: true
    case .signIn: if case .tooManyTries = problem { false } else { !busy }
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

  public init(instance: String, handle: String, kind: CodeKind = .authenticator, code: Secret = Secret(""), problem: CodeProblem? = nil, busy: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.kind = kind
    self.code = code
    self.problem = problem
    self.busy = busy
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
  case damagedData
  case tooShort
  /// Half of a key is as long as a backup code, so this does not come while a person types: only after a helper, many letters at
  /// once, or `keyLeft`.
  case backupCodeTyped
  case tooManyDevices
  /// The key stays, and `add` tries again.
  case connectionDropped
  /// The sign-in is only good for a while. The key went with it.
  case signInRanOut
}

public struct AddDeviceState: Equatable, Sendable, Discreet {
  public static let length = 52
  public static let groupLength = 4

  public var instance: String
  public var handle: String
  public var key: Secret
  public var helpers: Set<KeyHelper>
  public var problem: KeyProblem?
  public var adding: Bool

  public init(instance: String, handle: String, key: Secret = Secret(""), helpers: Set<KeyHelper> = Set(KeyHelper.allCases), problem: KeyProblem? = nil, adding: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.key = key
    self.helpers = helpers
    self.problem = problem
    self.adding = adding
  }

  public var isWhole: Bool { key.text.count == Self.length }

  /// Whether the action means anything now: see `StartState`. A key that was refused has to be changed first; for one device too
  /// many, and after a lost connection, it may be tried again.
  public func takes(_ action: AddDeviceAction) -> Bool {
    switch action {
    case .back, .backToInstances: true
    case .add: !adding && isWhole && (problem == nil || problem == .tooManyDevices || problem == .connectionDropped)
    case .edit, .use, .keyLeft, .signInAgain: !adding
    }
  }

  /// The characters of a key, without the spaces, dashes and small letters it may have been written down with.
  public static func key(in text: String) -> String {
    String(text.uppercased().filter { $0.isASCII && ($0.isLetter || $0.isNumber) }.prefix(length))
  }

  /// The key's 13 groups of four; those not typed yet are shorter or empty.
  public var groups: [String] {
    let all = Array(key.text)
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
  /// How much of the history is here. Nothing where there is none to restore, and once there is nothing more to say about it.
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
