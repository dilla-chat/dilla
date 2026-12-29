import ScreenModels

// Activity: mentions, direct messages that are not read, and missed calls.
extension Fixtures {
  static let activity: [Fixture] = [
    page("Activity", whatHappened),
    page("G-2.2", ActivityState(fresh: .loading, tabs: marks)),
    page("G-2.3", ActivityState(fresh: .ready([]))),
    page("Activity:state=failed", ActivityState(fresh: .failed, tabs: marks)),
    page("Activity:state=kinds", ActivityState(fresh: .ready(kinds), tabs: TabMarks(messages: marks.messages, activity: .mention(kinds.count)))),
    page("Activity:state=gone", ActivityState(fresh: .ready([.gone(id: idOf("mention-officers"), channel: Cast.Channels.officers)]), tabs: TabMarks(messages: marks.messages, activity: .mention(1)))),
  ]

  public static let whatHappened = ActivityState(
    fresh: .ready([
      entry("mention-map", Cast.mira, inChannel(Cast.Channels.general), "20:11", .mentioned(quote(Cast.Messages.theMap), how: .byName)),
      entry("dm-outbox", Cast.mira, .direct, "20:14", .wrote(quote(Cast.Messages.outbox))),
      entry("call-sam", Cast.sam, .direct, "19:02", .missedCall),
    ]),
    earlier: [
      entry("mention-rota", Cast.bjorn, inChannel(Cast.Channels.random), Cast.times[0], .mentioned(quote(Cast.Messages.rotaLooksRight), how: .byName)),
      entry("mention-loot", Cast.lin, inChannel(Cast.Channels.loot), Cast.times[1], .deleted),
    ],
    older: .offered, tabs: marks)

  private static let three = ActivityPlace.group(name: [Cast.sam, Cast.lin, Cast.bjorn].map(\.name).joined(separator: ", "))
  private static let kinds: [ActivityRow] = [
    entry("reply", Cast.mira, inChannel(Cast.Channels.general), "20:14", .mentioned(holds(.pictures(2)), how: .reply)),
    entry("everyone", Cast.bjorn, inChannel(Cast.Channels.random), "20:12", .mentioned(quote(Cast.Messages.rotaIsUp), how: .everyone)),
    entry("left", nil, inChannel(Cast.Channels.loot), "20:11", .mentioned(quote(Cast.Messages.noKey), how: .unknown)),
    entry("group-poll", Cast.lin, three, "19:40", .wrote(holds(.poll))),
    entry("group-call", Cast.sam, three, "19:02", .missedCall),
    .gone(id: idOf("no-name"), channel: nil),
  ]

  private static func entry(_ id: String, _ person: CastPerson?, _ place: ActivityPlace, _ time: String, _ what: ActivityEntry.What) -> ActivityRow {
    .entry(ActivityEntry(id: idOf(id), person: person.map { Person($0) }, place: place, time: time, what: what))
  }
  private static func inChannel(_ name: String) -> ActivityPlace { .channel(name: name, server: Cast.midgard.name) }

  private static func page(_ id: String, _ state: ActivityState) -> Fixture {
    Fixture(id, state) { (state: ActivityState, action: ActivityAction) in
      var next = state
      switch action {
      case .dismiss(let id):
        if case .ready(let rows) = state.fresh { next.fresh = .ready(rows.filter { $0.id != id }) }
        next.earlier.removeAll { $0.id == id }
      case .showOlder: next.older = .loading
      case .tryAgain: return whatHappened
      default: break
      }
      return next
    }
  }
}
