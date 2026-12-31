import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

/// What each built page of the list says and offers, compared with the list. The actions of a stop can be seen only here, inside of
/// the app's own process: a UI test finds none of them.
@MainActor @Suite(.serialized) struct ListTests {
  /// Pages whose words nobody has written down: the list has none for them.
  nonisolated static let pages = Family.allCases.flatMap { Catalogue.of($0) }.filter { entry in !entry.read.isEmpty && Fixtures.named(entry.id) != nil }.map(\.id)

  @Test(arguments: pages) func thePageSaysAndOffersWhatTheListHas(id: String) async throws {
    let entry = try #require(Family.allCases.flatMap { Catalogue.of($0) }.first { $0.id == id })
    // High enough for the longest page: a list builds only the rows that have a place on the screen.
    let page = try await Hosted.open(id, size: CGSize(width: 390, height: 4000))
    // The way back to the newest is there only while they are out of sight, and here all is in sight: it is looked for on a phone.
    let back = "\(Words.layoutLogOlder()) · \(Words.layoutLogJump())"
    if entry.read.contains(back), !page.spoken.contains(back) {
      #expect(try await Hosted.open(id).spoken.contains(back), "on a phone")
      #expect(page.spoken == entry.read.filter { $0 != back })
    } else {
      #expect(page.spoken == entry.read)
    }
    for stop in page.stops {
      #expect(stop.element.accessibilityCustomActions?.map(\.name) ?? [] == entry.actions[stop.spoken] ?? [], "\(stop.spoken)")
    }
  }

  /// Without this a page that nobody has built would be left out above without a word.
  @Test func everyListedPageOfABegunFamilyIsBuilt() {
    func missing(_ families: [Family]) -> [String] { families.flatMap { Catalogue.of($0) }.filter { !$0.read.isEmpty && Fixtures.named($0.id) == nil }.map(\.id) }
    let begun = Family.allCases.filter { !Fixtures.of($0).isEmpty }, others = Family.allCases.filter { Fixtures.of($0).isEmpty }
    // Of what is to come, only what the list has words for.
    let toCome = Fixtures.toCome.filter { id in Family.allCases.flatMap { Catalogue.of($0) }.contains { $0.id == id && !$0.read.isEmpty } }
    #expect(Set(missing(begun)) == toCome, "listed, but there is no fixture")
    // No fault, but not a silence either: whoever reads the result sees what nobody has looked at.
    withKnownIssue("listed pages that are not built", isIntermittent: true) { #expect(missing(others) + toCome.sorted() == []) }
  }

  /// The two tests above leave out what the list has no words for, so that must be nothing that is built.
  @Test func everyBuiltPageOfTheListHasItsOrder() {
    #expect(Family.allCases.flatMap { Catalogue.of($0) }.filter { $0.read.isEmpty && Fixtures.named($0.id) != nil }.map(\.id) == [])
  }

  @Test func theListHasActionsOnlyForWhatItReads() {
    #expect(Self.pages.count > 30)
    for entry in Family.allCases.flatMap({ Catalogue.of($0) }) where !entry.read.isEmpty { #expect(Set(entry.actions.keys).isSubset(of: entry.read), "\(entry.id)") }
  }
}

@MainActor @Suite(.serialized) struct CutTextTests {
  /// The sweep asks the system's audit, which needs lines higher than the design's. A text that is cut only with the design's own
  /// lines is found here: each is asked itself. A page that is a little too high for the screen is where one gives way, so it is
  /// looked at in many heights.
  @Test(arguments: Family.allCases.flatMap { family in Fixtures.of(family).map { ($0.id, [.join, .signin].contains(family)) } }) func noTextIsCutWithTheDesignsLines(id: String, isForm: Bool) async throws {
    for (text, widths) in [(1, [320.0, 360, 390]), (1.2, [320]), (1.5, [360]), (2, [320]), (3.1, [360])] {
      guard case .found(let screen) = screen(of: try #require(Fixtures.named(id)).model()) else { throw Hosted.NoScreen(id: id) }
      let texts = Texts(), page = await texts.open(screen.environment(\.scenePhase, .active), text: text)
      for width in widths {
        for height in isForm && text == 1 ? Array(stride(from: 480.0, through: 860, by: 20)) : [568.0, 640, 844] {
          page.window.frame = CGRect(x: 0, y: 0, width: width, height: height)
          await page.settle(frames: 1)
          #expect(texts.all > 0 && texts.cut == 0, "\(id) at \(text), \(Int(width)) x \(Int(height)): \(texts.cut) of \(texts.all)")
        }
      }
    }
  }

  /// The check itself: a text that gives way is found at every size, and one that has its room is not.
  @Test(arguments: [1, 1.2, 1.5, 2, 3.1]) func aCutTextIsFound(text: Double) async {
    let long = Text(verbatim: "No account was made. Throw away the recovery key you saved. You will get a new one.").type(DillaUI.`Type`.body)
    for (page, isCut) in [(AnyView(VStack { long.frame(height: 30) }), true), (AnyView(long), false)] {
      let texts = Texts(), hosted = await texts.open(page.frame(width: 280), text: text)
      #expect(texts.all == 1 && (texts.cut == 1) == isCut, "\(texts.cut) at \(text), \(hosted.window.bounds.width) wide")
    }
  }

  @MainActor private final class Texts {
    var all = 0, cut = 0

    func open(_ page: some View, text: Double) async -> Hosted {
      await Hosted(page.onPreferenceChange(Text.LayoutKey.self) { found in
        MainActor.assumeIsolated { (self.all, self.cut) = (found.count, found.filter(\.layout.isTruncated).count) }
      }, text: text)
    }
  }
}
