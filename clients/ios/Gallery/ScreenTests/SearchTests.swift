import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI

@MainActor @Suite(.serialized) struct SearchTests {
  private let hits = Fixtures.found.answer.hits

  private func open(_ model: Played<SearchState, SearchAction>, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0, heard: Heard? = nil) async -> Hosted {
    await Hosted(SearchState.screen(model), text: text, size: size, keyboard: keyboard, heard: heard)
  }
  private func spoken(_ state: SearchState) async -> [String] { await open(Played(state)).spoken }
  /// What matched stands on it.
  private static let mark = Colors.ground.mix(with: Color(.sRGB, red: 90 / 255, green: 168 / 255, blue: 230 / 255), by: 0.22, in: .device)
  private func press(_ page: Hosted, _ start: String) throws { _ = try #require(page.stops.first { $0.spoken.hasPrefix(start) }, "\(page.spoken)").element.accessibilityActivate() }

  @Test func whatWasFoundOpens() async throws {
    let model = Played<SearchState, SearchAction>(Fixtures.found), page = await open(model)
    for start in ["maps · Midgard Crew", "Maple Syrup · @maple", "You · Direct message · found it", "In #general", "Cancel"] { try press(page, start) }
    #expect(model.sent == [.openChannel(id: Fixtures.found.channels[0].id), .openPerson(id: Fixtures.found.people[0].id), .openMessage(id: hits[2].id), .choose(Fixtures.found.scopes[1]), .cancel])
    #expect(page.stops.filter { $0.traits.contains(.selected) }.map(\.label) == ["Everywhere"])
  }

  @Test func aSearchOnItsWayIsNotAnEmptyOne() async {
    let nothing = await spoken(Fixtures.nothing(for: "map").with([], .searching)), some = await spoken(Fixtures.found.with([hits[0]], .searching))
    #expect(nothing.contains("Searching your messages") && !nothing.contains { $0.hasPrefix("Nothing on") })
    #expect(some.contains("Searching your messages") && some.contains("maps · Midgard Crew") && some.contains { $0.hasPrefix("Mira · general") })
    #expect(await spoken(Fixtures.nothing(for: "map")).contains("Nothing on this device matches “map”."))
  }

  @Test func nothingIsMissedBeforeSomethingIsTyped() async {
    for query in [" ", "?!"] {
      for stage in [SearchAnswer.Stage.ended, .searching, .failed] {
        let said = await spoken(Fixtures.nothing(for: query).with([], stage))
        #expect(!said.contains { $0.hasPrefix("Nothing on") || $0.hasPrefix("Searching your") || $0.hasPrefix("Your messages could") } && said.contains("Searches messages held on this device"), "\(said)")
      }
    }
  }

  /// What was found until then stays.
  @Test func aSearchThatFailedCanBeAskedForAgain() async throws {
    let model = Played<SearchState, SearchAction>(Fixtures.found.with([hits[0]], .failed)), page = await open(model)
    #expect(page.spoken.contains("Your messages could not be searched") && page.spoken.contains { $0.hasPrefix("Mira · general") })
    try await page.press("Try again")
    #expect(model.sent == [.tryAgain])
  }

  /// The engine stops at the newest.
  @Test func aSearchSaysWhereItStopped() async throws {
    func says(_ count: Int, _ stage: SearchAnswer.Stage) async throws -> Bool {
      let many = (0..<count).map { Hit(id: idOf("m\($0)"), author: .you, place: .direct, time: "\($0)", excerpt: hits[0].excerpt) }
      let page = await open(Played<SearchState, SearchAction>(Fixtures.found.with(many, stage))), list = try #require(page.views(UIScrollView.self).first)
      for _ in 0..<80 where list.contentOffset.y < list.contentSize.height - list.bounds.height - 1 {
        list.setContentOffset(CGPoint(x: 0, y: min(list.contentOffset.y + 400, list.contentSize.height - list.bounds.height)), animated: false)
        await page.settle()
      }
      #expect(page.spoken.contains { $0.hasSuffix(" · \(count - 1)") }, "the last row")
      return page.spoken.contains("The newest 50 messages are shown.")
    }
    #expect(try await says(50, .ended))
    #expect(try await !says(49, .ended))
    #expect(try await !says(50, .searching))
  }

  /// Whoever hears the page is told once that something came, and not of each row.
  @Test func aReaderHearsOnceHowManyWereFound() async {
    let heard = Heard(), model = Played<SearchState, SearchAction>(Fixtures.found.with([], .searching)), page = await open(model, heard: heard)
    func after(_ state: SearchState) async -> [String] {
      heard.said = []
      model.state = state
      await page.settle()
      return heard.said
    }
    #expect(heard.said == ["Searching your messages"])
    #expect(await after(Fixtures.found.with([hits[0]], .searching)) == [])
    #expect(await after(Fixtures.found) == ["5 results"])
    #expect(await after(Fixtures.found.with([hits[0], hits[1]])) == [], "one goes away later")
    var other = Fixtures.found
    other.query = "maps"
    #expect(await after(other.with([], .searching)) == ["Searching your messages"])
    var longer = other
    longer.query = "maps a"
    #expect(await after(longer.with([], .searching)) == [], "not with each letter")
    #expect(await after(other.with([hits[0]], .ended)) == ["3 results"])
    #expect(await after(Fixtures.nothing(for: "found").with([hits[2]])) == ["1 result"])
    #expect(await after(Fixtures.nothing(for: "zed")) == ["Nothing on this device matches “zed”."])
    #expect(await after(Fixtures.nothing(for: String(repeating: "word ", count: 9))) == ["This search text is too long. Use fewer words."])
    #expect(await after(Fixtures.nothing(for: "")) == [])
    #expect(await after(Fixtures.found.with([], .failed)) == ["Your messages could not be searched"])
  }

  /// Somebody whom this phone does not know is not the person themselves.
  @Test func nobodyIsTakenForThePerson() async {
    let unknown = Hit(id: idOf("x"), author: .unknown, place: .group(name: "Sam, Lin"), time: "1", excerpt: hits[2].excerpt)
    let said = await spoken(Fixtures.found.with([unknown, hits[2]]))
    #expect(said.contains { $0.hasPrefix("@unknown user · Sam, Lin · found it") } && said.contains { $0.hasPrefix("You · Direct message · found it") })
  }

  @Test func aResultThatIsGoneOpensNothing() async throws {
    let model = Played<SearchState, SearchAction>(Fixtures.found.with([Hit(id: idOf("x"), author: .you, place: .direct, time: "1", excerpt: nil)])), page = await open(model)
    let gone = try #require(page.stops.first { $0.spoken == "You · Direct message · That message is no longer available · 1" }, "\(page.spoken)")
    #expect(!gone.traits.contains(.button))
    _ = gone.element.accessibilityActivate()
    #expect(model.sent.isEmpty)
  }

  /// The field keeps the keyboard while what stands below it changes.
  @Test func theFieldStaysWhereItIsTypedIn() async throws {
    let model = Played<SearchState, SearchAction>(Fixtures.nothing(for: ""), next: Fixtures.onSearch), page = await open(model), field = try #require(page.views(UITextField.self).first)
    field.becomeFirstResponder()
    field.insertText("zed")
    await page.settle()
    #expect(page.spoken.contains("Nothing on this device matches “zed”.") && field.isFirstResponder && field.window != nil && field.text == "zed")
  }

  /// What matched stands on a ground of its own.
  @Test func whatWasFoundIsMarked() async throws {
    func marks(_ query: String) async throws -> Bool {
      let page = await open(Played<SearchState, SearchAction>(Fixtures.nothing(for: query).with([hits[1]]))), row = try #require(page.stops.first { $0.spoken.hasPrefix("Mira") }).frame
      return Picture(page).places(of: Self.mark, in: row, within: 3).count > 200
    }
    #expect(try await marks("map"))
    #expect(try await !marks("ome"), "the middle of a word")
  }

  /// The "#" is no part of a voice channel. A reader does not hear it either way.
  @Test func aVoiceChannelHasNoSign() async throws {
    func start(isVoice: Bool) async throws -> CGFloat {
      var state = Fixtures.nothing(for: "map")
      state.channels = [FoundChannel(id: idOf("c"), name: "maps", server: "Midgard Crew", isVoice: isVoice)]
      let page = await open(Played(state)), row = try #require(page.stops.first { $0.spoken.hasPrefix("maps") }).frame
      return try #require(Picture(page).places(of: Self.mark, in: row, within: 3).map(\.x).min())
    }
    let (voice, text) = (try await start(isVoice: true), try await start(isVoice: false))
    #expect(abs(voice - Sizes.marginRow) < 2 && text > voice + 10, "\(voice) and \(text)")
  }

  /// Whoever has gone down in what was found sees the first of what comes for another text, and stays where they are as more comes for the same.
  @Test func anotherTextBeginsAtTheTop() async throws {
    func many(_ query: String, _ count: Int = 40, scope: Int = 0) -> SearchState {
      var state = Fixtures.nothing(for: query).with((0..<count).map { Hit(id: idOf("m\($0)"), author: .you, place: .direct, time: "\($0)", excerpt: hits[0].excerpt) })
      state.scope = state.scopes[scope]
      state.answer = SearchAnswer(query: query, scope: state.scope, hits: state.answer.hits, stage: .ended)
      return state
    }
    let model = Played<SearchState, SearchAction>(many("map")), page = await open(model), list = try #require(page.views(UIScrollView.self).first), top = list.contentOffset.y
    func down(then state: SearchState) async -> CGFloat {
      list.setContentOffset(CGPoint(x: 0, y: top + 600), animated: false)
      await page.settle()
      model.state = state
      await page.settle(frames: 8)
      return list.contentOffset.y - top
    }
    #expect(await down(then: many("map", 41)) > 500)
    #expect(await down(then: many("map ")) > 500, "the same text")
    #expect(await abs(down(then: many("maps"))) < 1)
    #expect(await abs(down(then: many("maple"))) < 1, "and again")
    #expect(await abs(down(then: many("maple", scope: 1))) < 1, "another place")
  }

  /// The row that says it is not on the screen then.
  @Test func aFailureIsHeardFurtherDownToo() async throws {
    let some = (0..<40).map { Hit(id: idOf("m\($0)"), author: .you, place: .direct, time: "\($0)", excerpt: hits[0].excerpt) }, heard = Heard()
    let model = Played<SearchState, SearchAction>(Fixtures.found.with(some, .searching)), page = await open(model, heard: heard), list = try #require(page.views(UIScrollView.self).first)
    list.setContentOffset(CGPoint(x: 0, y: 1200), animated: false)
    await page.settle()
    heard.said = []
    model.state = Fixtures.found.with(some, .failed)
    await page.settle(frames: 8)
    #expect(heard.said == ["Your messages could not be searched"])
    list.setContentOffset(.zero, animated: false)
    await page.settle(frames: 8)
    #expect(heard.said.count == 1, "once: \(heard.said)")
  }

  /// On its side a keyboard leaves room for little: the filters and the results share it.
  @Test(arguments: [(360.0, 640.0, 260.0), (640, 360, 180), (390, 844, 336)], [1.0, 3.1]) func theResultsAreInReachBesideAKeyboard(phone: (Double, Double, Double), text: Double) async throws {
    let page = await open(Played<SearchState, SearchAction>(Fixtures.found), text: text, size: CGSize(width: phone.0, height: phone.1), keyboard: phone.2)
    let list = try #require(page.views(UIScrollView.self).first), shown = list.convert(list.bounds, to: nil).intersection(page.free)
    #expect(shown.height >= Sizes.touchTarget, "\(shown.height)")
    var seen: Set<String> = []
    for step in 0..<80 {
      for stop in page.stops where page.free.contains(CGPoint(x: stop.frame.midX, y: stop.frame.midY)) { seen.insert(stop.spoken) }
      let end = list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height
      if list.contentOffset.y >= end - 1 { break }
      #expect(step < 79)
      list.setContentOffset(CGPoint(x: 0, y: min(list.contentOffset.y + shown.height / 2, end)), animated: false)
      await page.settle()
    }
    for start in ["Everywhere", "Direct messages", "maps", "Maple", "You · Direct message · found it", "Searches messages held"] { #expect(seen.contains { $0.hasPrefix(start) }, "\(start): \(seen)") }
  }
}
