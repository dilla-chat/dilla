import ScreenModels

// Search: channels, people and messages that this phone holds.
extension Fixtures {
  static let search: [Fixture] = [
    page("G-3.1", found),
    page("G-3.2", nothing(for: "bridge troll", in: inGeneral, since: Cast.times[4])),
    page("States-G-3:state=searching", found.with([], .searching)),
    page("States-G-3:state=failed", found.with([], .failed)),
    page("States-G-3:state=gone", found.with([Hit(id: hits[0].id, author: hits[0].author, place: hits[0].place, time: hits[0].time, excerpt: nil)] + hits.dropFirst())),
    page("States-G-3:state=toolong", nothing(for: "rope, torches, snacks, shields, maps, keys, bread, beer and a troll")),
    page("States-G-3:state=conversation", {
      var state = nothing(for: "")
      (state.scopes, state.scope) = ([.everywhere, inThisOne, .directMessages], inThisOne)
      return state
    }()),
  ]

  private static let inGeneral = SearchScope.channel(id: idOf(Cast.Channels.general), name: Cast.Channels.general)
  private static let inThisOne = SearchScope.thisConversation(id: idOf("dm-mira"))
  private static let hits = [
    Hit(id: idOf("hit-loot"), author: .named(Cast.mira.name), place: .channel(name: Cast.Channels.general), time: "20:11", excerpt: quote(Cast.Messages.mapInLoot)),
    Hit(id: idOf("hit-home"), author: .named(Cast.mira.name), place: .direct, time: "20:12", excerpt: quote(Cast.Messages.sendTheMap)),
    Hit(id: idOf("hit-found"), author: .you, place: .direct, time: "20:16", excerpt: quote(Cast.Messages.foundIt)),
  ]

  public static let found = SearchState(
    query: "map", scopes: [.everywhere, inGeneral, .directMessages], scope: .everywhere,
    channels: [FoundChannel(id: idOf(Cast.Channels.maps), name: Cast.Channels.maps, server: Cast.midgard.name)], people: [Person(Cast.maple)],
    answer: SearchAnswer(query: "map", scope: .everywhere, hits: hits, stage: .ended))

  /// A search that found nothing, or has not begun.
  public static func nothing(for query: String, in scope: SearchScope = .everywhere, since: String? = nil) -> SearchState {
    SearchState(query: query, scopes: found.scopes, scope: scope, answer: SearchAnswer(query: query, scope: scope, hits: [], stage: .ended), since: since)
  }

  private static func page(_ id: String, _ state: SearchState) -> Fixture { Fixture(id, state, next: onSearch) }

  @Sendable public static func onSearch(_ state: SearchState, _ action: SearchAction) -> SearchState {
    var next = state
    switch action {
    case .search(let query):
      let finds = !query.trimmed.isEmpty && found.query.hasPrefix(query.trimmed.lowercased())
      next = finds ? found : nothing(for: query)
      (next.query, next.scopes, next.scope) = (query, state.scopes, state.scope)
      return next.with(finds ? hits : [])
    case .choose(let scope):
      next.scope = scope
      return next.with(state.answer.hits)
    case .tryAgain: return state.with(hits)
    default: return state
    }
  }
}

extension SearchState {
  /// The answer to what stands here.
  public func with(_ hits: [Hit], _ stage: SearchAnswer.Stage = .ended) -> SearchState {
    var next = self
    next.answer = SearchAnswer(query: query, scope: scope, hits: hits, stage: stage)
    return next
  }
}
