import Foundation
import PhoneClient
import ScreenFixtures
import ScreenModels
import Testing

/// How the engine's rows become the conversation's: what the engine added after the freeze has a place on the screen.
@Suite struct TranslateTests {
  let days = Days(today: "Today", yesterday: "Yesterday")
  let mira = PersonView(id: "11", name: Cast.mira.name, handle: Cast.mira.handle)
  let lin = PersonView(id: "12", name: Cast.lin.name, handle: Cast.lin.handle)

  func message(_ key: String, _ state: MessageState = .sent, startsGroup: Bool = false, reply: ReplyView? = nil, origin: Origin = .live, removalUnchecked: Bool = false) -> RowView {
    .message(MessageView(key: key, id: key, author: mira, own: false, atMs: 0, text: Cast.Messages.thursdayWorks, state: state, startsGroup: startsGroup, reply: reply, origin: origin, removalUnchecked: removalUnchecked))
  }

  func rows(_ rows: [RowView]) -> [ConversationRow] {
    let view = ConversationView(id: "3", isDm: false, title: Cast.Channels.general, serverId: "2", serverName: Cast.midgard.name, people: [], hasEarlier: false, rows: rows)
    guard case .rows(let content) = Translate.content(view, instance: Cast.midgard.host, days: days) else { return [] }
    return content.rows
  }

  /// Where a group begins is the engine's to say, after a gap as anywhere: the phone adds no rule of its own.
  @Test func aGapStandsWhereTheEngineHasItAndAGroupBeginsWhereTheEngineSays() {
    let shown = rows([message("a"), .historyGap(key: "gap", unchecked: false), message("b", startsGroup: true), .historyGap(key: "later", unchecked: true), message("c"), message("d", startsGroup: true)])
    #expect(shown.map(\.id) == [.message("a"), .gap("gap"), .message("b"), .gap("later"), .message("c"), .message("d")])
    #expect(shown[1] == .gap(id: "gap", why: .notShared))
    #expect(shown[3] == .gap(id: "later", why: .unchecked))
    #expect(shown.compactMap(\.message).map(\.startsGroup) == [false, true, false, true])
  }

  @Test func whereAMessageComesFromIsMarkedOnIt() {
    let shown = rows([message("live"), message("archive", origin: .archive), message("shared", origin: .shared(by: lin)), message("unknown", origin: .shared(by: nil))]).compactMap(\.message)
    #expect(shown.map(\.marks) == [[], [.fromArchive], [.shared(by: Cast.lin.name)], []])
  }

  @Test func aLineNamesWhoSharedEachRunOfMessages() {
    let shown = rows([message("a", origin: .shared(by: lin)), message("b", origin: .shared(by: lin)), message("c", origin: .shared(by: mira)), message("d"), message("e", origin: .shared(by: lin)),
      message("f", origin: .shared(by: nil))])
    #expect(shown.map(\.id) == [.sharedBy("shared-a"), .message("a"), .message("b"), .sharedBy("shared-c"), .message("c"), .message("d"), .sharedBy("shared-e"), .message("e"), .message("f")])
    #expect(shown[0] == .sharedBy(id: "shared-a", name: Cast.lin.name))
    #expect(shown[3] == .sharedBy(id: "shared-c", name: Cast.mira.name))
  }

  @Test func aRemovalThatCouldNotBeCheckedSaysSo() {
    let shown = rows([message("checked", .deleted), message("unchecked", .deleted, removalUnchecked: true)]).compactMap(\.message)
    #expect(shown.map(\.body) == [.deleted, .removedUnchecked])
  }

  @Test func aReplyQuotesWhatItAnswersAndNamesNobodyThatIsBlocked() {
    let shown = rows([
      message("there", reply: ReplyView(id: "1", state: .there, author: lin, excerpt: Cast.Messages.raidTonight)),
      message("blocked", reply: ReplyView(id: "2", state: .there, author: lin, excerpt: "", blocked: true)),
      message("deleted", reply: ReplyView(id: "3", state: .deleted, author: lin, excerpt: "")),
      message("missing", reply: ReplyView(id: "4", state: .missing, author: nil, excerpt: "")),
      message("none"),
    ]).compactMap(\.message)
    #expect(shown.map(\.replyTo) == [
      .to(author: Cast.lin.name, MessageBody.text([.plain(Cast.Messages.raidTonight)]).excerpt()!), .to(author: "", MessageBody.blocked(shown: nil).excerpt()!), .deleted, .missing, nil,
    ])
  }
}
