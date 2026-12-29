import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI

@MainActor @Suite(.serialized) struct ActivityTests {
  private func model(_ change: (inout ActivityState) -> Void = { _ in }) -> Played<ActivityState, ActivityAction> {
    var state = Fixtures.whatHappened
    change(&state)
    return Played(state)
  }
  private func open(_ model: Played<ActivityState, ActivityAction>, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844)) async -> Hosted { await Hosted(ActivityState.screen(model), text: text, size: size) }
  private func entry(_ what: ActivityEntry.What, id: String = "x", name: String? = Cast.mira.name, place: ActivityPlace = .channel(name: "general", server: "Midgard Crew"), time: String = "20:11") -> ActivityRow {
    .entry(ActivityEntry(id: idOf(id), person: name.map { Person(id: idOf("mira"), name: $0, handle: "mira", initials: "M") }, place: place, time: time, what: what))
  }
  private func press(_ page: Hosted, _ start: String) throws { _ = try #require(page.stops.first { $0.spoken.hasPrefix(start) }, "\(page.spoken)").element.accessibilityActivate() }

  @Test func anEmptyActivityIsNotALoadingOne() async throws {
    #expect(await open(model { ($0.fresh, $0.earlier, $0.older) = (.ready([]), [], .none) }).spoken.contains("Nothing new"))
    for fresh in [Loadable<[ActivityRow]>.loading, .failed] {
      let model = model { ($0.fresh, $0.earlier, $0.older) = (fresh, [], .none) }, page = await open(model)
      #expect(!page.spoken.contains("Nothing new"))
      #expect(page.spoken.contains("Loading activity…") == (fresh == .loading))
      if fresh == .failed {
        try await page.press("Try again")
        #expect(model.sent == [.tryAgain])
      }
    }
  }

  @Test func whatWasSeenStaysWhenNothingIsNew() async throws {
    let page = await open(model { $0.fresh = .ready([]) })
    #expect(page.spoken.contains("Earlier") && !page.spoken.contains { $0.hasPrefix("New") || $0.hasPrefix("Nothing new") })
    #expect(page.spoken.contains { $0.hasPrefix("Björn · random · Midgard Crew · mentioned you: @Ada saw your note") })
  }

  @Test func aRowLeadsToWhatItIsAbout() async throws {
    let model = model(), page = await open(model)
    #expect(page.spoken.contains("New · 3"))
    try press(page, "unread · Mira · general · Midgard Crew · mentioned you: @Ada the map")
    try press(page, "unread · Sam · Direct message · Missed call · 19:02")
    try press(page, "Lin · loot · Midgard Crew · That message is no longer available · Mon")
    for name in ["Call back", "Show older", "Home"] { try await page.press(name) }
    #expect(model.sent == [.open(id: idOf("mention-map")), .open(id: idOf("call-sam")), .open(id: idOf("mention-loot")), .callBack(id: idOf("call-sam")), .showOlder, .tab(.home)])
  }

  /// Not everything there has the person's name in it.
  @Test func aRowSaysHowThePersonWasWrittenTo() async throws {
    let rope = try #require(MessageBody.text([.plain("rope")]).excerpt())
    for (how, words) in [(Addressed.byName, "mentioned you:"), (.reply, "replied to you:"), (.everyone, "mentioned everyone:"), (.unknown, "wrote to you:")] {
      let page = await open(model { $0.fresh = .ready([self.entry(.mentioned(rope, how: how))]) })
      #expect(page.spoken.contains("unread · Mira · general · Midgard Crew · \(words) rope · 20:11"), "\(page.spoken)")
    }
  }

  @Test func whoAndWhereAreNeverLeftEmpty() async throws {
    let rows = [entry(.missedCall, id: "a", name: nil), entry(.missedCall, id: "b", place: .group(name: "Sam, Lin")), ActivityRow.gone(id: idOf("c"), channel: nil)]
    let spoken = await open(model { $0.fresh = .ready(rows) }).spoken
    for start in ["unread · @unknown user · general · ", "unread · Mira · Sam, Lin · ", "unread · You can no longer see that channel."] { #expect(spoken.contains { $0.hasPrefix(start) }, "\(spoken)") }
  }

  @Test func aChannelThatIsGoneLeadsNowhereAndCanBeTakenAway() async throws {
    let model = model { $0.fresh = .ready([.gone(id: idOf("gone"), channel: "officers")]) }, page = await open(model)
    let row = try #require(page.stops.first { $0.spoken == "unread · You can no longer see #officers." }, "\(page.spoken)")
    #expect(!row.traits.contains(.button))
    _ = row.element.accessibilityActivate()
    #expect(model.sent.isEmpty)
    let dismiss = try #require(row.element.accessibilityCustomActions?.first { $0.name == "Dismiss" })
    _ = dismiss.actionHandler?(dismiss)
    #expect(model.sent == [.dismiss(id: idOf("gone"))])
  }

  /// What is new is told by a dot and by a word.
  @Test func theDotIsThereForWhatIsNew() async throws {
    let page = await open(model()), picture = Picture(page)
    for (start, isNew) in [("unread · Mira · general", true), ("Björn · random", false)] {
      let row = try #require(page.stops.first { $0.spoken.hasPrefix(start) }).frame
      #expect(picture.places(of: Colors.accent, in: CGRect(x: Sizes.marginRow, y: row.minY, width: Sizes.activityDot, height: row.height)).isEmpty != isNew, "\(start)")
    }
  }

  @Test func olderOnesAreAskedForOnce() async throws {
    let model = model { $0.older = .loading }, page = await open(model)
    #expect(try page.isOff("Show older"))
    try await page.press("Show older")
    #expect(model.sent.isEmpty)
  }

  /// The time stands at the edge. A long name leaves some of the line to the place, and a short one all it does not need.
  @Test func theFirstLineIsUsedToItsEnd() throws {
    func frames(_ widths: [CGFloat]) throws -> [CGRect] {
      var frames = [CGRect](repeating: .zero, count: 3)
      let line = NameLine(gap: 8) { ForEach(0..<3, id: \.self) { at in Color.clear.frame(minWidth: 0, idealWidth: widths[at], maxWidth: widths[at], minHeight: 10, maxHeight: 10).onGeometryChange(for: CGRect.self) { $0.frame(in: .named("line")) } action: { frames[at] = $0 } } }
      let host = UIHostingController(rootView: line.frame(width: 300).coordinateSpace(.named("line")))
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 300, height: 100))
      window.rootViewController = host
      window.isHidden = false
      host.view.layoutIfNeeded()
      RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
      return frames
    }
    let short = try frames([50, 400, 30]), long = try frames([400, 400, 30])
    #expect(short.map(\.minX) == [0, 58, 270] && short[1].width == 204, "\(short)")
    #expect(long[0].width == 180 && long[1].width == 74 && long[2].minX == 270, "\(long)")
  }

  /// At the largest size nothing is beside anything.
  @Test func withLargeTextCallBackStandsUnderTheRow() async throws {
    let page = await open(model { ($0.fresh, $0.earlier) = (.ready([self.entry(.missedCall)]), []) }, text: 3.1)
    let row = try #require(page.stops.first { $0.spoken.hasPrefix("unread · Mira") }).frame
    #expect(try page.stop("Call back").frame.minY >= row.maxY - 1)
  }

  /// A new one comes under the label, which stays the first; the reader sees it.
  @Test func whatIsNewComesIntoSightAtTheTop() async throws {
    let many = (0..<60).map { entry(.missedCall, id: "n\($0)", place: .direct, time: "\($0)") }
    let model = model { ($0.fresh, $0.earlier) = (.ready(many), []) }, page = await open(model)
    model.state.fresh = .ready([entry(.missedCall, id: "new", place: .direct, time: "now")] + many)
    await page.settle(frames: 8)
    let first = try #require(page.stops.first { $0.spoken.hasPrefix("unread · Mira") })
    #expect(first.spoken.hasSuffix("now") && page.free.contains(first.frame), "\(first.spoken)")
    #expect(page.spoken.contains("New · 61"))
  }

  /// Whatever it is given: with an id twice it would end the app as soon as the order changes.
  @Test func aListTakesNoIdTwice() async throws {
    struct Line: Identifiable, Equatable { let id: Int }
    struct Lines: View {
      let model: Played<[Int], Int>
      var body: some View { StillList(rows: model.state.map(Line.init), padding: 0) { Text(verbatim: "row \($0.id)").frame(height: Sizes.pictureTile) } }
    }
    let model = Played<[Int], Int>(Array(0..<20) + [3]), page = await Hosted(Lines(model: model), size: CGSize(width: 390, height: 400)), list = try #require(page.views(UIScrollView.self).first)
    #expect(abs(list.contentSize.height - 20 * Sizes.pictureTile) < 1, "\(list.contentSize.height)")
    list.setContentOffset(CGPoint(x: 0, y: 3 * Sizes.pictureTile), animated: false)
    await page.settle()
    model.state = [4] + (0..<20).filter { $0 != 4 } + [4, 3]
    await page.settle(frames: 8)
    #expect(abs(list.contentSize.height - 20 * Sizes.pictureTile) < 1 && page.spoken.contains("row 5"), "\(page.spoken)")
  }

  /// It is in one list, and should it be in both, it is new.
  @Test func aRowThatComesTwiceIsShownOnce() async throws {
    let twice = entry(.missedCall, id: "t", place: .direct, time: "17:00")
    #expect(await open(model { $0.fresh = .ready([twice, twice]) }).spoken.contains("New · 1"))
    let row = entry(.missedCall, id: "a", place: .direct, time: "19:02"), model = model { ($0.fresh, $0.earlier, $0.older) = (.ready([row]), [row], .none) }, page = await open(model)
    #expect(page.spoken.filter { $0.contains("19:02") }.count == 1 && page.spoken.contains { $0.hasPrefix("unread · Mira") } && !page.spoken.contains("Earlier"), "\(page.spoken)")
    model.state.earlier.append(entry(.missedCall, id: "b", place: .direct, time: "18:00"))
    await page.settle(frames: 8)
    #expect(page.spoken.filter { $0.contains("19:02") }.count == 1 && page.spoken.contains { $0.hasSuffix("18:00") }, "\(page.spoken)")
  }
}
