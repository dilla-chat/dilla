// What the engine says of a sign-up. No phone makes any of it from a status, a code or a text.

/// Why the instance itself said no to a new account.
public enum Refusal: Equatable, Sendable, CaseIterable { case nameTaken, detailsRefused, inviteInvalid, noNewAccounts }

/// What `held()` says of the keys of a sign-up, asked after EVERY answer. It alone decides whether an account may be there. Nil wherever
/// it is asked for: the engine could not say.
public enum Held: Equatable, Sendable, CaseIterable {
  /// None, or those of an account that is finished. So it proves nothing by itself: `resume()` knows which of the two.
  case nothing
  /// Nothing in doubt: no account has them, and no request is on its way that could still make one.
  case keys
  /// An account may have them.
  case unsure
  /// The account was made, and only this phone can finish it.
  case unfinished

  /// What Start says after the app was ended while the key was shown, also in the middle of a request. The engine kept it; no screen did.
  public func atNextStart(_ instance: Host) -> Unfinished? {
    switch self {
    case .nothing: nil
    case .keys: .noAccount
    case .unsure: .unknown(instance: instance)
    case .unfinished: .unknown(instance: instance, isMade: true)
    }
  }
}

/// The question whether to forget a sign-up, from `asked` until nothing of it is left on this phone. Only then the page is left; until
/// then nothing says that it is forgotten. After a failure the question is still open: keep it, or try again.
public enum Forget: Equatable, Sendable, Discreet {
  case asked
  /// There is no way back. A request that was on its way was ended before.
  case running
  case connectionDropped
  /// The phone's store of keys refused, and nothing was deleted.
  case keyKept
  case failed(code: String)
}

extension Forget? {
  /// Whether it can be answered.
  public var isOpen: Bool { self != nil && self != .running }
}

/// What the engine is called for at a press. It never goes by what the page was drawn with: `held()` is asked first.
public enum SignUpCall: Equatable, Sendable {
  /// The request for the account, with the same keys as ever.
  case submit
  /// What became of the account.
  case resume
  /// The keys go, and all that is known of them.
  case startOver
}

extension Held? {
  /// For `RecoveryKeyAction.continue`. An account that may be finished is not asked for once more: its own invite is used up, and the
  /// refusal would be a false one.
  public var toContinue: SignUpCall { self == .keys || self == .unsure ? .submit : .resume }

  /// For "Forget", on the page of the key and on Start, once a request on its way has ended. Nil: what is held cannot be read, so nothing
  /// is done, and it has failed.
  public var toForget: SignUpCall? {
    switch self {
    case nil: nil
    // `start_over()` would do nothing to a finished account, and say that all is well.
    case .nothing: .resume
    case .keys, .unsure, .unfinished: .startOver
    }
  }
}
