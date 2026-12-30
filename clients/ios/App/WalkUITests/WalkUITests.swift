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
    func covered() -> Bool {
      let keyboard = app.keyboards.firstMatch
      return keyboard.exists && element.frame.midY > keyboard.frame.minY
    }
    for _ in 0..<4 where covered() { app.swipeUp() }
    element.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
  }

  private func type(_ text: String, into field: XCUIElement) {
    tap(field)
    // A tap while the page still comes in is lost: tap until there is a keyboard.
    for _ in 0..<5 where !app.keyboards.firstMatch.waitForExistence(timeout: 1) { tap(field) }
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
