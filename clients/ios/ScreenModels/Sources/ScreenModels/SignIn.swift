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
  public var invite: String
  public var address: String
  public var instances: [InstanceRow]
  public var checking: Bool
  /// The instance that is checked. An invite or a row leads to one that is not in the address field.
  public var checkedHost: String?
  public var problem: StartProblem?
  public var unfinished: Unfinished?

  public init(invite: String = "", address: String = "", instances: [InstanceRow] = [], checking: Bool = false, checkedHost: String? = nil, problem: StartProblem? = nil, unfinished: Unfinished? = nil) {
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
  case editInvite(String)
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
  public var password: String
  public var passkey: PasskeyWay
  public var problem: SignInProblem?
  public var busy: Bool

  public init(instance: String, name: String = "", handle: String? = nil, password: String = "", passkey: PasskeyWay = .offered, problem: SignInProblem? = nil, busy: Bool = false) {
    self.instance = instance.plain
    self.name = name
    self.handle = handle?.plain
    self.password = password
    self.passkey = passkey
    self.problem = problem
    self.busy = busy
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: SignInAction) -> Bool {
    switch action {
    case .back, .backToInstances, .useAnotherAccount, .cancelPasskey, .openPageAgain: true
    case .signIn: if case .tooManyTries = problem { false } else { !busy }
    default: !busy
    }
  }
}

public enum SecondFactor: Equatable, Sendable, CaseIterable { case authenticatorApp, passkey }

public enum SignInAction: Equatable, Sendable, Discreet {
  case editName(String)
  case editPassword(String)
  case signIn
  case usePasskey
  case useIdentityProvider
  case openPageAgain
  case cancelPasskey
  case usePassword
  case addSecondFactor(SecondFactor)
  case createAccount
  case useAnotherAccount
  case backToInstances
  case back
}

// MARK: The code

public struct CodeState: Equatable, Sendable, Discreet {
  public static let length = 6

  public var instance: String
  public var handle: String
  public var digits: String
  public var wrong: Bool
  public var busy: Bool

  public init(instance: String, handle: String, digits: String = "", wrong: Bool = false, busy: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.digits = digits
    self.wrong = wrong
    self.busy = busy
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: CodeAction) -> Bool {
    switch action {
    case .back: true
    case .verify: !busy && digits.count == Self.length
    case .edit, .useBackupCode: !busy
    }
  }

  /// The digits of what was typed or pasted: "123 456" is a code too.
  public static func digits(in text: String) -> String {
    String(text.filter { $0.isASCII && $0.isNumber }.prefix(length))
  }
}

public enum CodeAction: Equatable, Sendable, Discreet {
  case edit(String)
  case verify
  case useBackupCode
  case back
}

// MARK: The recovery key

public enum KeyHelper: Equatable, Hashable, Sendable, CaseIterable { case paste, scanText, passwords }

public enum KeyProblem: Equatable, Sendable {
  /// Counted from 1, as they are said; empty when only the whole key is known to be wrong.
  case wrongKey(wrongGroups: [Int])
  case damagedData
  case tooShort
  case backupCodeTyped
  case tooManyDevices
  case signInRanOut
}

public struct AddDeviceState: Equatable, Sendable, Discreet {
  public static let length = 52
  public static let groupLength = 4

  public var instance: String
  public var handle: String
  public var key: String
  public var helpers: Set<KeyHelper>
  public var problem: KeyProblem?
  public var adding: Bool

  public init(instance: String, handle: String, key: String = "", helpers: Set<KeyHelper> = Set(KeyHelper.allCases), problem: KeyProblem? = nil, adding: Bool = false) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.key = key
    self.helpers = helpers
    self.problem = problem
    self.adding = adding
  }

  public var isWhole: Bool { key.count == Self.length }

  /// Whether the action means anything now: see `StartState`. A key that was refused has to be changed first; for one device too
  /// many it may be tried again.
  public func takes(_ action: AddDeviceAction) -> Bool {
    switch action {
    case .back, .backToInstances: true
    case .add: !adding && isWhole && (problem == nil || problem == .tooManyDevices)
    case .edit, .use, .signInAgain: !adding
    }
  }

  /// The characters of a key, without the spaces, dashes and small letters it may have been written down with.
  public static func key(in text: String) -> String {
    String(text.uppercased().filter { $0.isASCII && ($0.isLetter || $0.isNumber) }.prefix(length))
  }

  /// The key's 13 groups of four; those not typed yet are shorter or empty.
  public var groups: [String] {
    let all = Array(key)
    return stride(from: 0, to: Self.length, by: Self.groupLength).map { from in
      String(all[min(from, all.count)..<min(from + Self.groupLength, all.count)])
    }
  }
}

public enum AddDeviceAction: Equatable, Sendable, Discreet {
  case edit(String)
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
  /// How much of the history is there; nothing once it all is.
  public var restored: Progress?

  public init(instance: String, handle: String, deviceName: String, restored: Progress? = nil) {
    self.instance = instance.plain
    self.handle = handle.plain
    self.deviceName = deviceName.plain
    self.restored = restored
  }
}

public enum AddedAction: Equatable, Sendable { case openDilla }
