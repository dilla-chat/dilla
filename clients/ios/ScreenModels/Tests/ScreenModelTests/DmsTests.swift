import ScreenFixtures
import Testing

@testable import ScreenModels

struct DmsTests {
  private let people = ["mira", "sam", "lin"].map { Pickable(person: Person(id: idOf($0), name: $0, handle: $0, initials: "X")) }

  @Test func onePersonIsWrittenToAndMoreAreAGroup() {
    func new(_ chosen: Int, _ failure: NewDmFailure? = nil, opening: Bool = false) -> NewDmState { NewDmState(people: .ready(people), chosen: chosen, opening: opening, failure: failure) }
    #expect([0, 1, 2, 9].map { new($0).button } == [.off, .message, .startGroup, .startGroup])
    #expect([0, 1, 8, 9].map { new($0).isFull } == [false, false, false, true], "the person counts too")
    #expect(!new(0).takes(.start) && new(1).takes(.start) && !new(1, opening: true).takes(.start))
    // Where the same people would only be refused again it is off, and where it may help it is not.
    #expect([.cannotReceive, .tooMany, .noAnswer, .failed(code: "E_STORE")].map { new(2, $0).takes(.start) } == [false, false, true, true])
    let one = idOf("mira")
    #expect(!new(9).takes(.pick(id: one, on: true)) && new(9).takes(.pick(id: one, on: false)) && !new(2, opening: true).takes(.pick(id: one, on: false)))
  }

  @Test func whoIsTickedOutOfSightIsKnown() {
    var picked = people
    picked[0].picked = true
    #expect(!NewDmState(people: .ready(picked), chosen: 1).hidesChosen && NewDmState(query: "l", people: .ready([people[2]]), chosen: 1).hidesChosen)
    #expect(!NewDmState(people: .loading, chosen: 1).hidesChosen)
    #expect(NewDmState(people: .ready([])).isAlone && !NewDmState(query: "zed", people: .ready([])).isAlone && !NewDmState(people: .ready([]), chosen: 1).isAlone)
  }

  /// What is hidden or blocked stays that, whatever hangs on the message.
  @Test func aMessageWithoutATextIsNamedByWhatItHolds() {
    #expect(MessageBody.text([]).excerpt(holds: .gif)?.kind == .holds(.gif) && MessageBody.text([.plain(" \n")]).excerpt(holds: .pictures(2))?.kind == .holds(.pictures(2)))
    #expect(MessageBody.text([.plain(" ")]).excerpt() == nil)
    #expect(MessageBody.text([.plain("here")]).excerpt(holds: .files(1))?.kind == .text("here"))
    #expect(MessageBody.text([.spoiler("")]).excerpt(holds: .gif)?.kind == .hidden && MessageBody.blocked(shown: nil).excerpt(holds: .gif)?.kind == .blocked)
    #expect(MessageBody.deleted.excerpt(holds: .poll) == nil)
  }

  @Test func whatIsPrintedHasNoNameAndNothingTyped() {
    let state = NewDmState(query: "zanzibar", people: .ready(people))
    for printed in ["\(state)", "\(NewDmAction.search("zanzibar"))", "\(DmSheet.actions(id: idOf("x"), title: "zanzibar", isUnread: true, muted: false))", "\(NewDmFailure.failed(code: "zanzibar"))"] { #expect(!printed.contains("zanzibar"), "\(printed)") }
  }
}
