import ScreenModels

// Messages: the conversations with people and groups, and whom to write to.
extension Fixtures {
  static let dms: [Fixture] = [
    list("DMs", conversations),
    // Round 5's list of DMs at other sizes and with more contrast: the size and the look are the phone's, so each shows what DMs shows.
    list("R5-2-dm-list-dark-l", conversations),
    list("R5-2-dm-list-dark-xs", conversations),
    list("R5-2-dm-list-dark-xxxl", conversations),
    list("R5-2-dm-list-hc-l", conversations),
    list("G-1.1", with(rows: [], online: 0, tabs: TabMarks(activity: marks.activity))),
    list("G-1.2", with(rows: [row(mira, .fromThem(quote(Cast.Messages.sendTheMap)), "now", callTime: "02:14"), bjornsRow, groupsRow, karisRow, row(long, .noMessages, "")])),
    list("DMs:state=loading", with(.loading)),
    list("DMs:state=failed", with(.failed)),
    list("DMs:state=notext", with(rows: [
      row(mira, .fromThem(holds(.pictures(1))), "20:14", .new(2)), row(bjorn, .fromYou(holds(.gif)), "18:02"), group(holds(.files(3))), row(kari, .fromThem(holds(.poll)), Cast.times[2], muted: true),
    ])),
    list("DMs:state=actions", with(sheet: .actions(id: dm(mira), title: mira.name, isUnread: true, muted: false))),
    list("DMs:state=notify", with(sheet: .notify(id: dm(mira), .conversation(title: mira.name, choice: nil, phoneChoice: .all)))),
    whom("G-1.3", everybody),
    whom("States-G-1:state=alone", NewDmState(people: .ready([]))),
    whom("States-G-1:state=nomatch", NewDmState(query: "zed", people: .ready([]), chosen: 2)),
    whom("States-G-1:state=refused", failed(.cannotReceive)),
    whom("States-G-1:state=noanswer", failed(.noAnswer)),
    whom("States-G-1:state=noserver", NewDmState(people: .ready([]), hasServer: false)),
  ]

  // MARK: The conversations

  private static let mira = Person(Cast.mira), sam = Person(Cast.sam), bjorn = Person(Cast.bjorn, .idle), lin = Person(Cast.lin, .offline), kari = Person(Cast.kari, .offline)
  private static let long = Person(id: idOf("max"), name: Cast.Profiles.longName, handle: "max", initials: AvatarRule.initials(of: Cast.Profiles.longName))

  private static func dm(_ person: Person) -> RemoteId { idOf("dm-\(person.id.id)") }
  private static func row(_ person: Person, _ preview: DmPreview, _ time: String, _ mark: Mark = .none, muted: Bool = false, callTime: String? = nil) -> DmRow {
    DmRow(id: dm(person), people: [person], title: person.name, preview: preview, time: time, mark: mark, muted: muted, callTime: callTime)
  }
  private static func group(_ last: Excerpt) -> DmRow {
    DmRow(id: idOf("dm-group"), people: [sam, lin, bjorn], title: [sam, lin, bjorn].map(\.name).joined(separator: ", "), preview: .fromMember(name: lin.name, last), time: Cast.times[0], mark: .mention(1))
  }
  private static let bjornsRow = row(bjorn, .fromYou(quote(Cast.Messages.atTheBridge)), "18:02"), groupsRow = group(quote(Cast.Messages.whoBringsSnacks))
  private static let karisRow = row(kari, .fromThem(quote(Cast.Messages.patchNotes)), Cast.times[2], muted: true)

  public static let conversations = DmsState(rows: .ready([row(mira, .fromThem(quote(Cast.Messages.sendTheMap)), "20:14", .new(2)), bjornsRow, groupsRow, karisRow]), online: 2, tabs: marks)

  private static func with(_ rows: Loadable<[DmRow]>) -> DmsState { DmsState(rows: rows, online: 2, tabs: marks) }
  private static func with(rows: [DmRow], online: Int = 2, tabs: TabMarks = marks) -> DmsState { DmsState(rows: .ready(rows), online: online, tabs: tabs) }
  private static func with(sheet: DmSheet) -> DmsState {
    var next = conversations
    next.sheet = sheet
    return next
  }

  private static func list(_ id: String, _ state: DmsState) -> Fixture {
    // A pull does not close a sheet here: the sweep would go on behind it.
    state.sheet == nil ? Fixture(id, state, next: onConversations) : Fixture(id, state) { state, action in action == .closeSheet ? state : onConversations(state, action) }
  }

  @Sendable private static func onConversations(_ state: DmsState, _ action: DmsAction) -> DmsState {
    var next = state
    func change(_ id: RemoteId, _ row: (DmRow) -> DmRow) {
      next.sheet = nil
      if case .ready(let rows) = state.rows { next.rows = .ready(rows.map { $0.id == id ? row($0) : $0 }) }
    }
    switch action {
    case .actions(let id):
      guard case .ready(let rows) = state.rows, let row = rows.first(where: { $0.id == id }) else { break }
      next.sheet = .actions(id: id, title: row.title, isUnread: row.mark != .none, muted: row.muted)
    case .markRead(let id): change(id) { DmRow(id: $0.id, people: $0.people, title: $0.title, preview: $0.preview, time: $0.time, muted: $0.muted, callTime: $0.callTime) }
    case .mute(let id, let on): change(id) { DmRow(id: $0.id, people: $0.people, title: $0.title, preview: $0.preview, time: $0.time, mark: $0.mark, muted: on, callTime: $0.callTime) }
    case .askNotify(let id): if case .actions(_, let title, _, _, let notify) = state.sheet { next.sheet = .notify(id: id, .conversation(title: title, choice: notify, phoneChoice: .all)) }
    case .notify(let id, let choice): if case .notify(_, .conversation(let title, _, let ofPhone), _) = state.sheet { next.sheet = .notify(id: id, .conversation(title: title, choice: choice, phoneChoice: ofPhone)) }
    case .closeSheet: next.sheet = nil
    case .tryAgain: return conversations
    default: break
    }
    return next
  }

  // MARK: Whom to write to

  /// Of five people two are ticked, as on the board.
  public static let everybody = NewDmState(people: .ready(members), chosen: 2)
  private static let members = [mira, bjorn, sam, lin, kari].enumerated().map { Pickable(person: $1, picked: $0 < 2) }

  private static func failed(_ failure: NewDmFailure) -> NewDmState {
    var next = everybody
    next.failure = failure
    return next
  }

  private static func whom(_ id: String, _ state: NewDmState) -> Fixture {
    Fixture(id, state) { (state: NewDmState, action: NewDmAction) in
      var next = state
      switch action {
      case .search(let query):
        next.query = query
        next.people = .ready(members.filter { query.isEmpty || $0.person.name.lowercased().contains(query.lowercased()) })
      case .pick(let id, let on):
        guard case .ready(let people) = state.people else { break }
        next.people = .ready(people.map { $0.id == id ? Pickable(person: $0.person, picked: on) : $0 })
        (next.chosen, next.failure) = (state.chosen + (on ? 1 : -1), nil)
      default: break
      }
      return next
    }
  }
}
