// The six steps from an invite to Home, and an invite that is opened with an account. Every failure is a case by name; the screen has
// the words. What is typed lives in the state; nothing of it is written to the phone, so an app that was ended has kept none of it.
//
// The order is the desktop's. "Create account" makes the keys on this phone and nothing else. The account is made by going on from
// the recovery key, once the person says that they have kept it: who leaves before that leaves no account.
//
// The answer to that can be lost although the account was made. From then on it may exist, which is a fact of its own (`mayExist`),
// apart from the last failure: the keys stay on this phone, nothing says that there is no account or that the key is over, and the
// instance is asked again until it has answered for certain about that very account. Only what the engine holds says so, asked after every
// answer: `after` decides it for the page of the key. `clients/phone-core/cases/after-key.json` has all cases, for both phones.
//
// As long as it holds, no new account can be begun on that instance: not from Start (`StartState.isRefused`), not from Join
// (`InviteProblem.accountMayExist`) and not from the page of signing in (`SignInState.accountMayExist`). An invite from outside that
// leads there opens Start with the invite filled in, and not Join. Signing in, other instances and forgetting the attempt stay open.
//
// `withTerms`: this build of the app has terms to agree to, which make one step more.

// MARK: Step 1, where the invite leads

public enum InviteProblem: Equatable, Sendable, CaseIterable {
  /// Or used up, or unknown.
  case expired
  case notAnInvite
  /// The instance takes no new accounts.
  case noNewAccounts
  /// The connection was lost, or the instance does not answer. The invite stays.
  case failed
  /// The invite was changed here to one that leads to where an account may be already. Start is the page to ask from.
  case accountMayExist
}

public struct JoinState: Equatable, Sendable, Discreet {
  public var invite: Secret
  /// Read from the invite on this phone, nil while it leads nowhere. The person sees it before anything is sent there.
  public var host: Host?
  /// This phone is at that instance already, so there is nothing to ask.
  public var known: Bool
  public var problem: InviteProblem?
  public var busy: Bool
  /// Not where a link from outside opened the app here.
  public var leadsBack: Bool
  public var withTerms: Bool
  /// With `InviteProblem.accountMayExist`: it does, and is not finished.
  public var accountIsMade: Bool
  /// As `AccountState.keyIsVoid`, where the way back leads here.
  public var keyIsVoid: Bool

  public init(invite: Secret, host: Host?, known: Bool = false, problem: InviteProblem? = nil, busy: Bool = false, leadsBack: Bool = true, withTerms: Bool = false, accountIsMade: Bool = false, keyIsVoid: Bool = false) {
    (self.invite, self.host, self.known, self.problem) = (invite, host, known, problem)
    (self.busy, self.leadsBack, self.withTerms) = (busy, leadsBack, withTerms)
    (self.accountIsMade, self.keyIsVoid) = (accountIsMade, keyIsVoid)
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: JoinAction) -> Bool {
    switch action {
    case .back: leadsBack
    case .useAnotherInstance: true
    case .connect: !busy && host != nil && (problem == nil || problem == .failed)
    case .edit, .signIn: !busy
    }
  }
}

public enum JoinAction: Equatable, Sendable {
  case edit(Secret)
  case connect
  case signIn
  case useAnotherInstance
  case back
}

// MARK: Step 2, name and password, and before them the terms

public enum NameProblem: Equatable, Sendable, CaseIterable {
  case taken
  /// Too short or too long, or with letters that a name cannot have.
  case againstTheRule
}

public enum AccountFailure: Equatable, Sendable, Discreet {
  /// Nothing of this try reached the instance.
  case connectionDropped
  /// The view-model counts down and takes this away at 0, not before. Nil where the instance does not say how long: then the person may try.
  case tooManyTries(seconds: Int?)
  /// The instance did not take the name or the password, and does not say which.
  case detailsRefused
  /// Another instance answers at the address. Nothing was sent to it. It may be for a while only.
  case otherInstance
  /// Everything else, also a phone that cannot write.
  case failed(code: String)

  /// Only the clock ends this wait.
  public var isWait: Bool { if case .tooManyTries(.some) = self { true } else { false } }
}

extension AccountFailure? {
  /// A lost connection has a button of its own to try again, and a wait has none.
  public var leavesTheButton: Bool {
    switch self {
    case .connectionDropped, .tooManyTries(.some): false
    default: true
    }
  }
}

/// `ticked`: the person agrees. `done`: and has gone on, so the account is next.
public struct Terms: Equatable, Sendable {
  public var ticked: Bool
  public var done: Bool

  public init(ticked: Bool = false, done: Bool = false) { (self.ticked, self.done) = (ticked, done) }
}

public struct AccountState: Equatable, Sendable, Discreet {
  public var instance: Host
  public var name: String
  public var password: Secret
  /// Both can be there at once. An edit of the one field takes away what is wrong with that field only.
  public var nameProblem: NameProblem?
  public var passwordTooShort: Bool
  /// Only the build of a store has them.
  public var terms: Terms?
  public var failure: AccountFailure?
  /// The keys are being made on this phone.
  public var busy: Bool
  /// The person has seen a recovery key, and the instance then said that its account was not made. That key is over; a new one is made.
  public var keyIsVoid: Bool

  public init(instance: Host, name: String = "", password: Secret = Secret(""), nameProblem: NameProblem? = nil, passwordTooShort: Bool = false, terms: Terms? = nil, failure: AccountFailure? = nil, busy: Bool = false, keyIsVoid: Bool = false) {
    (self.instance, self.name, self.password, self.nameProblem, self.passwordTooShort) = (instance, name, password, nameProblem, passwordTooShort)
    (self.terms, self.failure, self.busy, self.keyIsVoid) = (terms, failure, busy, keyIsVoid)
  }

  /// What is missing is said once a person asks for the account: with nothing typed there is nothing to say.
  public var isFilled: Bool { name.contains { !$0.isWhitespace } && !password.isEmpty && nameProblem == nil && !passwordTooShort }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: AccountAction) -> Bool {
    switch action {
    case .back, .readAppTerms, .readInstanceRules: true
    case .create: !busy && isFilled && failure?.isWait != true
    case .agree: !busy && terms?.ticked == true
    case .editName, .editPassword, .signIn, .tickTerms: !busy
    }
  }
}

public enum AccountAction: Equatable, Sendable, Discreet {
  case editName(String)
  case editPassword(Secret)
  case create
  case signIn
  case readAppTerms
  case readInstanceRules
  case tickTerms(Bool)
  case agree
  case back
}

// MARK: Step 3, the recovery key

public struct RecoveryKeyState: Equatable, Sendable, Discreet {
  public var instance: Host
  public var handle: String
  /// The 13 groups of four.
  public var groups: [Secret]
  public var saved: Bool
  /// The account is being made, or with `mayExist` asked for.
  public var busy: Bool
  /// Why the last try came to nothing, and no more than that.
  public var failure: AccountFailure?
  public var withTerms: Bool
  /// What the engine said after the last answer.
  public var held: Held
  /// What the instance refused while the account is in doubt. It stays beside a later answer.
  public var refusal: Refusal?
  /// The person is asked whether to forget it.
  public var forget: Forget?

  public init(instance: Host, handle: String, groups: [Secret], saved: Bool = false, busy: Bool = false, failure: AccountFailure? = nil, withTerms: Bool = false, held: Held = .keys, refusal: Refusal? = nil, forget: Forget? = nil) {
    (self.instance, self.handle, self.groups, self.saved) = (instance, handle.plain, groups, saved)
    (self.busy, self.failure, self.withTerms) = (busy, failure, withTerms)
    (self.held, self.refusal, self.forget) = (held, refusal, forget)
  }

  /// The key stays in sight, and nothing says that there is no account. To try again never makes a second one.
  public var mayExist: Bool { held == .unsure || held == .unfinished }

  /// The box is for the key alone. Once the account was asked for, nobody takes it back.
  public var isAsked: Bool { busy || failure != nil || mayExist }
  /// Also under the question whether to forget it, so that nothing moves there.
  public var offersToTryAgain: Bool { !busy && failure?.isWait != true }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: RecoveryKeyAction) -> Bool {
    switch action {
    case .saveToFiles, .print: true
    case .tick: !isAsked
    case .continue: saved && !busy && failure?.isWait != true && forget == nil
    case .startOver: !busy && failure != nil && !mayExist && forget == nil
    case .forgetDevice: mayExist && forget == nil
    case .forgetSignUp, .keepSignUp: forget.isOpen
    }
  }
}

/// What the engine answered to `RecoveryKeyAction.continue`. It asks by itself about an account that was refused, so a refusal here is one
/// that was checked.
public enum AccountAnswer: Equatable, Sendable, Discreet {
  case made
  case refused(Refusal)
  /// The instance does not know the account of these keys.
  case noAccount
  /// What came back is not the instance's own word: nothing, half of an answer, a fault of a server, or the page of a proxy.
  case lost
  /// Nothing reached the instance.
  case notSent
  case tooManyTries(seconds: Int?)
  case otherInstance
  case failed(code: String)
}

public enum AfterKey: Equatable, Sendable {
  case stays(RecoveryKeyState)
  /// The page waits with this, `resume()` is called, and its answer goes through `after`.
  case asks(RecoveryKeyState)
  /// To the second factor.
  case made
  /// For certain there is no account. The engine's `reset()` throws the keys away first, and where that fails the page stays with it. Then
  /// back to the account with `AccountState.keyIsVoid`, or to the invite (`Refusal.leadsToInvite`). Another try gets another key.
  case keyIsVoid(Refusal?)
}

extension Refusal {
  /// The page of the account could do nothing about it.
  public var leadsToInvite: Bool { self == .inviteInvalid || self == .noNewAccounts }
}

extension RecoveryKeyState {
  /// What `RecoveryKeyAction.continue` does with the page, before the engine is called.
  public var asked: RecoveryKeyState {
    var next = self
    (next.busy, next.failure) = (true, nil)
    return next
  }

  /// The one place that decides whether a key is over. `held`: what the engine says after this answer. What is not known is in doubt.
  ///
  /// A key ends by the engine's proof that this very account was not made, or by the person who forgets the sign-up. No refusal alone ends
  /// it: the name may be taken, and the invite used up, by this account. Nothing held is no proof either, as a finished account leaves
  /// nothing: only `resume()` finds that there is none.
  public func after(_ answer: AccountAnswer, held: Held?) -> AfterKey {
    var next = self
    if case .refused(let why) = answer { next.refusal = why }
    switch (answer, held) {
    case (.made, _): return .made
    case (.refused, .keys), (.noAccount, .keys), (.noAccount, .nothing): return .keyIsVoid(next.refusal)
    default: break
    }
    (next.busy, next.held) = (false, doubt(held))
    next.failure = answer.failure(mayExist: next.mayExist)
    if next.held == .unfinished { next.refusal = nil } // an account that was made was not refused
    return .stays(next)
  }

  /// What was made stays made, also where the engine cannot say it now. Nothing held may be a finished account.
  private func doubt(_ now: Held?) -> Held {
    switch now {
    case nil: held == .unfinished ? .unfinished : .unsure
    case .nothing: .unsure
    case let now?: now
    }
  }

  /// What `RecoveryKeyAction.startOver` does with the page at the press, before `held()` is asked: from then on neither it nor
  /// `continue` is taken again.
  public var startingOver: RecoveryKeyState {
    var next = self
    next.busy = true
    return next
  }

  /// What that press does, after `startingOver`. `held` is asked at the press: the page may have been drawn long before. Only where no
  /// account can have the keys do they go without a question. With nothing held the account may be finished, so that is asked.
  public func startOver(held: Held?) -> AfterKey {
    var next = self
    if held == .keys { return .keyIsVoid(nil) }
    next.held = doubt(held)
    if held == .nothing { return .asks(next.asked) }
    (next.busy, next.forget) = (false, .asked)
    return .stays(next)
  }
}

/// Where "Forget" leads when it became `SignUpCall.resume`.
public enum Forgetting: Equatable, Sendable {
  /// To Start.
  case forgotten
  /// The account is finished: the question goes, and the page goes on to the second factor. There "Forget this device" signs the device out.
  case made
  /// The question stays, with this.
  case stays(Forget)
}

extension AccountAnswer {
  /// What a page says went wrong. Where an account `mayExist`, the page says so when an answer was lost, and nothing of the connection.
  func failure(mayExist: Bool) -> AccountFailure? {
    switch self {
    case .lost: mayExist ? nil : .connectionDropped
    case .notSent: .connectionDropped
    case .tooManyTries(let seconds): .tooManyTries(seconds: seconds)
    case .otherInstance: .otherInstance
    case .failed(let code): .failed(code: code)
    case .made, .noAccount, .refused: nil
    }
  }

  public func whileForgetting(held: Held?) -> Forgetting {
    switch self {
    case .made: .made
    case .noAccount: held == .nothing ? .forgotten : .stays(.asked)
    case .lost, .notSent: .stays(.connectionDropped)
    case .failed(let code): .stays(.failed(code: code))
    // `resume()` does not say these. Nothing went, so the question is open again.
    case .otherInstance, .refused, .tooManyTries: .stays(.asked)
    }
  }
}

/// There is none to copy the key: what is copied, other apps can read.
public enum RecoveryKeyAction: Equatable, Sendable {
  case saveToFiles
  case print
  case tick(Bool)
  /// Makes the account, or finds out about it: `toContinue`.
  case `continue`
  /// With a failure and nothing in doubt: see `startOver(held:)`. Then `reset()`, and to the account with `AccountState.keyIsVoid`.
  case startOver
  /// Asks first, with `forget`. Nothing goes yet.
  case forgetDevice
  /// By `toForget`, as `StartAction.forgetSignUp`. Leads to Start once it has worked.
  case forgetSignUp
  case keepSignUp
}

// MARK: Step 4, a second factor. From here on the account is there.

public struct FactorState: Equatable, Sendable, Discreet {
  public var instance: Host
  public var handle: String
  /// Else the app is the one way.
  public var passkeyPossible: Bool
  public var busy: Bool
  public var withTerms: Bool
  /// The person is asked whether to forget the account here.
  public var forget: Forget?

  public init(instance: Host, handle: String, passkeyPossible: Bool, busy: Bool = false, withTerms: Bool = false, forget: Forget? = nil) {
    (self.instance, self.handle, self.passkeyPossible, self.busy, self.withTerms) = (instance, handle.plain, passkeyPossible, busy, withTerms)
    self.forget = forget
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: FactorAction) -> Bool {
    switch action {
    case .continue, .forgetDevice: !busy && forget == nil
    case .forgetSignUp, .keepSignUp: forget.isOpen
    }
  }
}

public enum FactorAction: Equatable, Sendable {
  case `continue`(SecondFactor)
  /// Asks first, with `forget`. Nothing goes yet.
  case forgetDevice
  /// The account stays without a factor, and this phone without the account. Not `start_over()`, which does nothing here and says that all
  /// is well: the device is signed out at the instance (`sign_out_device`), then the store is closed and deleted (`close_and_forget`).
  case forgetSignUp
  case keepSignUp
}

// MARK: Step 5, the code

public enum DigitsProblem: Equatable, Sendable, CaseIterable { case wrong, connectionDropped }

public struct AuthenticatorState: Equatable, Sendable, Discreet {
  public var instance: Host
  public var handle: String
  /// As the instance gave it.
  public var setupKey: Secret
  /// After a wrong code the view-model takes them away.
  public var digits: Secret
  public var problem: DigitsProblem?
  public var busy: Bool
  public var withTerms: Bool
  /// An earlier setup key was shown for this account, and this one has taken its place.
  public var replacesEarlier: Bool

  public init(instance: Host, handle: String, setupKey: Secret, digits: Secret = Secret(""), problem: DigitsProblem? = nil, busy: Bool = false, withTerms: Bool = false, replacesEarlier: Bool = false) {
    (self.instance, self.handle, self.setupKey, self.digits) = (instance, handle.plain, setupKey, digits)
    (self.problem, self.busy, self.withTerms, self.replacesEarlier) = (problem, busy, withTerms, replacesEarlier)
  }

  /// The setup key in groups of four, as an authenticator app shows it.
  public var setupGroups: String {
    let signs = Array(setupKey.text.filter { $0.isASCII && ($0.isLetter || $0.isNumber) })
    return stride(from: 0, to: signs.count, by: 4).map { String(signs[$0..<min($0 + 4, signs.count)]) }.joined(separator: " ")
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: AuthenticatorAction) -> Bool {
    switch action {
    // Verifying shows the backup codes, once: nobody may be elsewhere when they come.
    case .back: !busy
    case .verify: !busy && digits.text.count == CodeState.length
    case .edit, .openApp, .copySetupKey: !busy
    }
  }
}

public enum AuthenticatorAction: Equatable, Sendable {
  case openApp
  /// To the pasteboard of this phone alone, for a short time: the client's work.
  case copySetupKey
  case edit(Secret)
  case verify
  case back
}

// MARK: Step 6, the backup codes

public struct BackupCodesState: Equatable, Sendable, Discreet {
  public var instance: Host
  public var handle: String
  /// Each good for one time.
  public var codes: [Secret]
  public var saved: Bool
  public var withTerms: Bool
  /// Others were shown before, and no longer work.
  public var replacesEarlier: Bool

  public init(instance: Host, handle: String, codes: [Secret], saved: Bool = false, withTerms: Bool = false, replacesEarlier: Bool = false) {
    (self.instance, self.handle, self.codes, self.saved) = (instance, handle.plain, codes, saved)
    (self.withTerms, self.replacesEarlier) = (withTerms, replacesEarlier)
  }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: BackupCodesAction) -> Bool { action != .openDilla || saved }
}

public enum BackupCodesAction: Equatable, Sendable {
  case saveToFiles
  /// As `AuthenticatorAction.copySetupKey`.
  case copy
  case tick(Bool)
  case openDilla
}

// MARK: With an account

public enum JoinServerProblem: Equatable, Sendable, Discreet {
  /// Or used up, or unknown.
  case expired
  case notAnInvite
  /// It is one for the instance.
  case notForAServer
  /// The server does not let this account in.
  case notAccepted
  /// This phone is no longer signed in there. It is not about the invite, so an edit does not lift it. After signing in the person is
  /// back here, with the same invite.
  case signedOut
  /// The same invite can be tried again.
  case failed(code: String)
}

/// The sheet of an invite that was opened while this phone has an account at its instance. It lies over Home: see `InviteOverHome`.
public struct JoinServerState: Equatable, Sendable, Discreet {
  public var invite: Secret
  public var instance: Host
  public var handle: String
  public var problem: JoinServerProblem?
  public var busy: Bool

  public init(invite: Secret, instance: Host, handle: String, problem: JoinServerProblem? = nil, busy: Bool = false) {
    (self.invite, self.instance, self.handle, self.problem, self.busy) = (invite, instance, handle.plain, problem, busy)
  }

  /// Whether the action means anything now: see `StartState`. The same invite gives the same answer, unless something else went wrong.
  public func takes(_ action: JoinServerAction) -> Bool {
    switch action {
    case .cancel: true
    case .edit: !busy
    case .signIn: !busy && problem == .signedOut
    case .join:
      switch problem {
      case nil, .failed: !busy && invite.text.contains { !$0.isWhitespace }
      default: false
      }
    }
  }
}

public enum JoinServerAction: Equatable, Sendable {
  case edit(Secret)
  case join
  case signIn
  case cancel
}

/// Home with the sheet over it. The invite comes from outside; wherever the app was, it goes to Home first, and the sheet lies over that.
public struct InviteOverHome: Equatable, Sendable, Discreet {
  public var home: HomeState
  /// Nil once the sheet is closed.
  public var invite: JoinServerState?

  public init(home: HomeState, invite: JoinServerState?) { (self.home, self.invite) = (home, invite) }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: InviteOverHomeAction) -> Bool {
    switch action {
    case .home: true
    case .invite(let action): invite?.takes(action) ?? false
    }
  }
}

public enum InviteOverHomeAction: Equatable, Sendable {
  case home(HomeAction)
  case invite(JoinServerAction)
}
