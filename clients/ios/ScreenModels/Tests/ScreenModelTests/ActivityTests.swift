import ScreenFixtures
import Testing

@testable import ScreenModels

struct ActivityTests {
  private let gone = ActivityRow.gone(id: idOf("gone"), channel: "zanzibar")

  @Test func nothingNewStandsOnlyWhereThereIsNothingAtAll() {
    #expect(ActivityState(fresh: .ready([])).isEmpty)
    for state in [ActivityState(fresh: .loading), ActivityState(fresh: .failed), ActivityState(fresh: .ready([gone])), ActivityState(fresh: .ready([]), earlier: [gone]), ActivityState(fresh: .ready([]), older: .offered), ActivityState(fresh: .ready([]), older: .loading)] {
      #expect(!state.isEmpty, "\(state)")
    }
  }

  @Test func whatIsPrintedHasNoNames() {
    let place = ActivityPlace.channel(name: "zanzibar", server: "zanzibar")
    let entry = ActivityEntry(id: idOf("x"), person: Person(id: idOf("m"), name: "zanzibar", handle: "zanzibar", initials: "Z"), place: place, time: "zanzibar", what: .wrote(Excerpt(.text("zanzibar"))))
    for printed in ["\(ActivityState(fresh: .ready([gone, .entry(entry)])))", "\(ActivityPlace.group(name: "zanzibar"))", "\(entry)"] { #expect(!printed.contains("zanzibar"), "\(printed)") }
  }
}
