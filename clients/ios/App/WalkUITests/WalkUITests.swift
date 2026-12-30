import XCTest

/// The way a person takes through the app, on its real pages: add this phone to the account, Home, the DM, send and get an answer, and a
/// new start that is still signed in. Against the stand-in until the real engine is built in; the same walk then runs against a test host.
@MainActor final class WalkUITests: XCTestCase {
  private let app = XCUIApplication()
  private let time: TimeInterval = 10

  override func setUp() async throws { continueAfterFailure = false }

  private func button(_ starts: String) -> XCUIElement { app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", starts)).firstMatch }

  /// Taps it where it is drawn, first scrolling the page up while the keyboard covers it. By its place: a field drawn by itself over
  /// the one that takes the letters is never "hittable".
  private func tap(_ element: XCUIElement) {
    XCTAssertTrue(element.waitForExistence(timeout: time), "\(element) is not on the page, which shows: \(app.staticTexts.allElementsBoundByIndex.map(\.label))")
    // By the top of its keys: the keyboard's own frame may take in more than them.
    func keysTop() -> CGFloat? { app.keyboards.firstMatch.keys.allElementsBoundByIndex.map(\.frame.minY).min() }
    // Under the keyboard: the page lets it go when it is pulled down into it, as a person would.
    if keysTop().map({ element.frame.maxY > $0 }) ?? false {
      app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.98)))
    }
    XCTAssertFalse(keysTop().map { element.frame.maxY > $0 } ?? false, "\(element) is under the keyboard")
    element.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
  }

  private func type(_ text: String, into field: XCUIElement) {
    tap(field)
    app.typeText(text) // to what has the keyboard: a field drawn by itself may stand over the one that takes the letters
  }

  func testAPhoneIsAddedWritesGetsAnAnswerAndStaysSignedIn() throws {
    app.launchArguments = ["-asNew"]
    app.launch()
    type("chat.midgard.example", into: app.textFields["Instance address"])
    tap(app.buttons["Connect"])

    type("ada", into: app.textFields["Username"])
    // The keyboard's own "continue" key takes the button's name: send from the field.
    type("correct-horse-battery\n", into: app.secureTextFields["Password"])
    // The system offers to keep the password, in a window of its own over the next page: not now.
    let notNow = app.buttons["Not Now"]
    if notNow.waitForExistence(timeout: 5) { notNow.tap() }

    type("902715", into: app.textFields["Six-digit code"])
    tap(app.buttons["Verify"])

    type("0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJK", into: app.textFields["Recovery key"])
    tap(app.buttons["Add device"])

    tap(button("Open Dilla"))
    XCTAssertTrue(app.staticTexts["Midgard Crew"].waitForExistence(timeout: time), "Home shows the server")

    tap(button("Messages"))
    tap(button("Mira"))
    let field = app.textViews.matching(NSPredicate(format: "label BEGINSWITH 'Message'")).firstMatch
    type("on my way", into: field)
    tap(app.buttons["Send"])
    let answer = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'I bring the good shields'")).firstMatch
    XCTAssertTrue(answer.waitForExistence(timeout: 5), "Mira's answer comes within 5 s")

    app.terminate()
    app.launchArguments = []
    app.launch()
    XCTAssertTrue(app.staticTexts["Midgard Crew"].waitForExistence(timeout: time), "a new start is still signed in")
    XCTAssertFalse(app.textFields["Instance address"].exists)
  }
}
