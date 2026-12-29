/// A search over what this phone holds: nothing of it goes to an instance. Channels and people are there at once, and the `answer` follows,
/// first in parts.
public struct SearchState: Equatable, Sendable, Discreet {
  public var query: String
  /// Where a person can search from here, and the one that they chose.
  public var scopes: [SearchScope]
  public var scope: SearchScope
  public var channels: [FoundChannel]
  public var people: [Person]
  public var answer: SearchAnswer
  /// The day of the oldest message that this phone holds, if it does not hold all of them.
  public var since: String?

  public init(query: String, scopes: [SearchScope], scope: SearchScope, channels: [FoundChannel] = [], people: [Person] = [], answer: SearchAnswer, since: String? = nil) {
    (self.query, self.scopes, self.scope) = (query, scopes, scope)
    (self.channels, self.people, self.answer, self.since) = (channels, people, answer, since)
  }

  /// So many messages, the newest, an engine gives at most.
  public static let most = 50
  private static let mostBytes = 128, mostWords = 8

  /// Whether there is something to look for in what is typed: signs alone are nothing.
  public var asks: Bool { wordsIn(query) > 0 }
  /// The engine takes no more, and says nothing then of what there is.
  public var isTooLong: Bool { query.trimmed.utf8.count > Self.mostBytes || wordsIn(query) > Self.mostWords }
  /// The answer to what stands here now. One to an older text or to another choice is none: until its own comes, this search goes on.
  public var messages: SearchAnswer { answer.query.trimmed == query.trimmed && answer.scope == scope ? answer : SearchAnswer(query: query, scope: scope, hits: [], stage: .searching) }
  public var found: Int { channels.eachOnce().count + people.eachOnce().count + messages.hits.eachOnce().count }
  public var foundNothing: Bool { asks && messages.stage == .ended && found == 0 }
}

extension String {
  /// Without the spaces around it.
  public var trimmed: String {
    let isSpace = { (sign: Unicode.Scalar) in sign.properties.isWhitespace }
    return String(String.UnicodeScalarView(unicodeScalars.drop(while: isSpace).reversed().drop(while: isSpace).reversed()))
  }
}

/// The messages that were found so far for this text in this scope. They stay when the search fails.
public struct SearchAnswer: Equatable, Sendable, Discreet {
  public let query: String
  public let scope: SearchScope
  public let hits: [Hit]
  public let stage: Stage
  public enum Stage: Equatable, Sendable { case searching, ended, failed }

  public init(query: String, scope: SearchScope, hits: [Hit], stage: Stage) { (self.query, self.scope, self.hits, self.stage) = (query, scope, hits, stage) }
}

public enum SearchScope: Hashable, Sendable, Discreet {
  case everywhere
  /// Already chosen when the search was opened from the channel.
  case channel(id: RemoteId, name: String)
  case directMessages
  /// The one that the search was opened from.
  case thisConversation(id: RemoteId)
}

public struct FoundChannel: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  public let server: String
  public let isVoice: Bool

  public init(id: RemoteId, name: String, server: String, isVoice: Bool = false) { (self.id, self.name, self.server, self.isVoice) = (id, name.plain, server.plain, isVoice) }
}

/// A message. No `excerpt` once it is not there any more; it leads nowhere then.
public struct Hit: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let author: Author
  public let place: Place
  public let time: String
  public let excerpt: Excerpt?

  public init(id: RemoteId, author: Author, place: Place, time: String, excerpt: Excerpt?) { (self.id, self.author, self.place, self.time, self.excerpt) = (id, author, place, time, excerpt) }

  public enum Author: Equatable, Sendable, Discreet {
    /// The engine has said so. That it has no name for somebody does not make them the person themselves.
    case you
    case named(String)
    case unknown
  }
  public enum Place: Equatable, Sendable, Discreet {
    case channel(name: String)
    case direct
    case group(name: String)
  }
}

public enum SearchAction: Equatable, Sendable, Discreet {
  case cancel
  case search(String)
  case choose(SearchScope)
  case openChannel(id: RemoteId)
  case openPerson(id: RemoteId)
  case openMessage(id: RemoteId)
  case tryAgain
}
