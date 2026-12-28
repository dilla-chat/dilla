import ScreenFixtures
import ScreenModels
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

/// What each built page of the list says and offers, compared with the list. The actions of a stop can be seen only here, inside of
/// the app's own process: a UI test finds none of them.
@MainActor @Suite(.serialized) struct ListTests {
  /// Pages whose words nobody has written down: the list has none for them.
  nonisolated static let pages = Family.allCases.flatMap { Catalogue.of($0) }.filter { entry in !entry.heard.isEmpty && Fixtures.named(entry.id) != nil }.map(\.id)

  @Test(arguments: pages) func thePageSaysAndOffersWhatTheListHas(id: String) async throws {
    let entry = try #require(Family.allCases.flatMap { Catalogue.of($0) }.first { $0.id == id })
    // High enough for the longest page: a list builds only the rows that have a place on the screen.
    let page = try await Hosted.open(id, size: CGSize(width: 390, height: 4000))
    #expect(page.spoken == entry.heard)
    for stop in page.stops {
      #expect(stop.element.accessibilityCustomActions?.map(\.name) ?? [] == entry.offered[stop.spoken] ?? [], "\(stop.spoken)")
    }
  }

  /// Without this a page that nobody has built would be left out above without a word.
  @Test func everyListedPageOfABegunFamilyIsBuilt() {
    func missing(_ families: [Family]) -> [String] { families.flatMap { Catalogue.of($0) }.filter { !$0.heard.isEmpty && Fixtures.named($0.id) == nil }.map(\.id) }
    let begun = Family.allCases.filter { !Fixtures.of($0).isEmpty }, others = Family.allCases.filter { Fixtures.of($0).isEmpty }
    #expect(missing(begun) == [], "listed, but there is no fixture")
    // No fault, but not a silence either: whoever reads the result sees what nobody has looked at.
    withKnownIssue("listed pages of families that are not begun", isIntermittent: true) { #expect(missing(others) == []) }
  }

  @Test func theListHasActionsOnlyForWhatItReads() {
    #expect(Self.pages.count > 30)
    for entry in Family.allCases.flatMap({ Catalogue.of($0) }) where !entry.heard.isEmpty { #expect(Set(entry.offered.keys).isSubset(of: entry.heard), "\(entry.id)") }
  }
}
