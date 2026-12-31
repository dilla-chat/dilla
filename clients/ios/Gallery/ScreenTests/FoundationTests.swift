import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import Gallery

private let plain = LookSettings(textFactor: 1, contrast: false, reducedMotion: false)

/// One after the other: two of them look at what `KnownState` showed last.
@MainActor @Suite(.serialized) struct FoundationTests {
  // MARK: Text

  /// A style with steps is the design's at the smallest, the normal and the large text size of the phone, and between them it moves
  /// along: what people write is as large as the phone's own text at each.
  @Test func aStyleWithStepsIsTheDesignsAtEachOfThePhonesSizes() {
    func at(_ size: DynamicTypeSize, _ token: TypeToken = DillaUI.`Type`.messageBody) -> ScaledType { token.at(LookSettings.textFactor(of: size)) }
    #expect(at(.xSmall) == ScaledType(size: 14, line: 18))
    #expect(at(.large) == ScaledType(size: 17, line: 22))
    #expect(at(.xxxLarge) == ScaledType(size: 23, line: 30))
    #expect(at(.accessibility5) == ScaledType(size: 34, line: 44.2))
    #expect(at(.xSmall, DillaUI.`Type`.time) == ScaledType(size: 11, line: 14))
    #expect(at(.xxxLarge, DillaUI.`Type`.authorName) == ScaledType(size: 22, line: 28))
    let between = at(.medium)
    #expect(between.size > 14 && between.size < 17, "\(between)")
  }

  @Test func textGrowsWithTheSystemAndStopsAtTheDesignsLargest() {
    #expect([1.0, 1.5, 2.0, 3.1].map { DillaUI.`Type`.body.at($0).size } == [15, 22.5, 30, 30])
    #expect(DillaUI.`Type`.micro.at(3.1).size == 16)
    #expect(DillaUI.`Type`.tabLabel.at(0.85).size == 11)
    #expect(DillaUI.`Type`.body.at(0.8).size == 12)
    for token in types {
      #expect(token.at(1) == ScaledType(size: token.size, line: token.line))
      #expect(token.at(9) == ScaledType(size: token.largestSize, line: token.largestLine))
    }
  }

  @Test func theLineMovesBetweenItsEnds() {
    // Body: 15 on 22 to 30 on 40. Half of the way in size is half of the way in line.
    #expect(DillaUI.`Type`.body.at(1.5).line == 31)
  }

  @Test func theSystemsStepsGiveTheFactor() {
    #expect(LookSettings.textFactor(of: .large) == 1)
    #expect(LookSettings.textFactor(of: .xSmall) < 1)
    // The design's 200 per cent is reached at the third of the five steps for accessibility.
    #expect(DillaUI.`Type`.body.at(LookSettings.textFactor(of: .accessibility2)).size < 30)
    #expect(DillaUI.`Type`.body.at(LookSettings.textFactor(of: .accessibility3)).size == 30)
    // Every style is at its end there, so the two steps above change nothing.
    for token in types { #expect(token.at(LookSettings.textFactor(of: .accessibility3)) == token.at(LookSettings.textFactor(of: .accessibility5)), "\(token)") }
  }

  /// What is drawn is as high as the token says, not as the font would like it.
  @Test(arguments: [1.0, 1.5, 3.1]) func aLineIsAsHighAsTheDesignSays(factor: Double) {
    for token in types {
      let look = LookSettings(textFactor: factor, contrast: false, reducedMotion: false)
      #expect(abs(drawn("one", token, look).height - token.at(factor).line) < 0.6, "\(token)")
      #expect(abs(drawn("one\ntwo\nthree", token, look).height - 3 * token.at(factor).line) < 1.1, "\(token)")
    }
  }

  /// The look holds the phone's text size already: at the phone's largest step a letter is as wide as the token's size makes it.
  @Test func theSystemDoesNotScaleTheTextOnceMore() throws {
    let letters = String(repeating: "m", count: 20)
    for token in types where !token.capitals {
      let name = try #require(Fonts.all.first { $0.weight == token.weight && $0.family == token.family }?.name)
      let font = try #require(UIFont(name: name, size: token.size))
      let expected = (letters as NSString).size(withAttributes: [.font: font, .kern: token.tracking * token.size]).width
      #expect(abs(drawn(letters, token, plain).width - expected) < 1.5, "\(token)")
    }
  }

  @Test func theFontsAreOurs() throws {
    #expect(Fonts.all.count == 4)
    Typefaces.register()
    for file in Fonts.all {
      let font = try #require(UIFont(name: file.name, size: 20), "\(file.name)")
      #expect(font.fontName == file.name)
      let from = CTFontCopyAttribute(font as CTFont, kCTFontURLAttribute) as? URL
      #expect(from?.standardizedFileURL.path == file.url?.standardizedFileURL.path, "\(file.name) is not the package's")
    }
    // Every style has its own cut: nothing is thickened or slanted by the system.
    for token in types { #expect(Fonts.all.contains { $0.weight == token.weight && $0.family == token.family }, "\(token)") }
  }

  // MARK: Colours and motion

  @Test func contrastSwapsWhatTheDesignSays() {
    let normal = Palette(contrast: false), more = Palette(contrast: true)
    #expect([normal.textQuiet, normal.textBody, normal.controlEdge, normal.controlEdgeRaised, normal.cardEdge, normal.hairline, normal.faintSign, normal.accentSign, normal.scrim, normal.chipOnPicture, normal.chipOnPictureEdge]
      == [Colors.text2, Colors.textBody, Colors.controlEdgePhone, Colors.controlEdgePhoneRaised, Colors.hairline2, Colors.hairline, Colors.edge, Colors.accent, Colors.scrim, Colors.chipOnPicture, .clear])
    #expect([more.textQuiet, more.textBody, more.controlEdge, more.controlEdgeRaised, more.cardEdge, more.hairline, more.faintSign, more.accentSign, more.scrim, more.chipOnPicture, more.chipOnPictureEdge]
      == [Colors.icTextQuiet, Colors.icTextBody, Colors.icControlEdge, Colors.icControlEdge, Colors.icControlEdge, Colors.icHairline, Colors.text2, Colors.icAccent, Colors.icScrim, Colors.icChipOnPicture, Colors.icChipOnPictureOutline])
    #expect(Mirror(reflecting: normal).children.count == 11, "a colour that no line of this test names")
  }

  @Test func reducedMotionUsesTheReducedTime() {
    let still = LookSettings(textFactor: 1, contrast: false, reducedMotion: true)
    #expect(Motion.sheetUp.seconds(plain) == 0.28)
    #expect(Motion.sheetUp.seconds(still) == 0.12)
    #expect(Motion.sheetUp.animation(plain) != nil)
    #expect(Motion.stage.animation(still) == nil, "no time: it appears")
  }

  // MARK: Words

  @Test func oneIsNotSaidLikeMany() {
    #expect(Words.s48NFiles(n: 1) == "1 file")
    #expect(Words.s48NFiles(n: 3) == "3 files")
  }

  // MARK: From a state to its screen

  @Test func aStateFindsItsScreen() throws {
    let known = Fixture("known", KnownState(text: "a")) { (_: KnownState, action: KnownAction) in KnownState(text: action.text) }
    let unknown = Fixture("unknown", 1) { (state: Int, _: Int) in state }
    let other = Fixture("other", KnownState(text: "a"), sends: Int.self)
    guard case .found = screen(of: known.model()), case .none = screen(of: unknown.model()), case .otherAction = screen(of: other.model()) else {
      Issue.record("each of the three has its own answer")
      return
    }
  }

  /// The body runs again after every action. What was typed must not start over then.
  @Test func anOpenedFixtureKeepsItsState() async throws {
    let fixture = Fixture("known", KnownState(text: "a")) { (_: KnownState, action: KnownAction) in KnownState(text: action.text) }
    let host = UIHostingController(rootView: DillaTheme(look: plain, pictures: DrawnPictures()) { OpenedFixture(fixture) })
    let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
    window.rootViewController = host
    window.isHidden = false
    host.view.layoutIfNeeded()
    try #require(KnownState.shown).send(KnownAction(text: "b"))
    await Frames.wait(2)
    host.rootView = DillaTheme(look: plain, pictures: DrawnPictures()) { OpenedFixture(fixture) }
    await Frames.wait(2)
    #expect(KnownState.shown?.state.text == "b")
    #expect(KnownState.drawn.contains("b"), "the screen shows it")
  }

  // MARK: The gallery

  @Test func theGalleryReadsWhatItIsAskedToOpen() throws {
    let asked = OpenRequest(arguments: ["app", "-id", "Tabs:active=home", "-text", "2.5", "-contrast", "on", "-motion", "reduced", "-frame", "360x640", "-walk", "2"])
    #expect(asked == OpenRequest(id: "Tabs:active=home", text: 2.5, contrast: true, reducedMotion: true, frame: CGSize(width: 360, height: 640), walk: 2))
    #expect(OpenRequest(arguments: ["app", "-NSDocumentRevisionsDebugMode", "YES"]) == OpenRequest())
    #expect(OpenRequest(arguments: ["app", "-text", "large", "-frame", "360"]) == OpenRequest())
    #expect(try JSONDecoder().decode(OpenRequest.self, from: JSONEncoder().encode(asked)) == asked, "the sweep asks in JSON")
  }

  @Test func whatIsNotAskedForFollowsTheSystem() {
    let system = LookSettings(textFactor: 1.3, contrast: true, reducedMotion: true)
    #expect(OpenRequest().look(system) == system)
    #expect(OpenRequest(text: 2, contrast: false).look(system) == LookSettings(textFactor: 2, contrast: false, reducedMotion: true))
  }

  private var types: [TypeToken] {
    typealias T = DillaUI.`Type`
    return [T.micro, T.extraSmall, T.interface, T.interfaceLarge, T.body, T.row, T.field, T.medium, T.large, T.heading, T.serverName, T.callName, T.welcome, T.key, T.tabLabel, T.dockLabel]
  }

  private func drawn(_ text: String, _ token: TypeToken, _ look: LookSettings) -> CGSize {
    let view = DillaTheme(look: look, pictures: DrawnPictures()) { Text(verbatim: text).type(token) }
      .environment(\.locale, Locale(identifier: "en")).environment(\.dynamicTypeSize, .accessibility5)
    return UIHostingController(rootView: view).sizeThatFits(in: CGSize(width: 2000, height: 2000))
  }
}

private struct KnownState: ScreenState {
  let text: String
  @MainActor static var shown: (any ScreenModel<KnownState, KnownAction>)?
  @MainActor static var drawn: [String] = []

  static func screen(_ model: any ScreenModel<KnownState, KnownAction>) -> some View {
    shown = model
    drawn.append(model.state.text)
    return Text(verbatim: model.state.text)
  }
}
private struct KnownAction: Equatable, Sendable { let text: String }
