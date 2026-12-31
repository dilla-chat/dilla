import XCTest

/// The paths of the design, walked with a finger from the first screen to the last.
@MainActor final class WalkUITests: XCTestCase {
  private let app = XCUIApplication()

  override func setUp() async throws { continueAfterFailure = false }

  /// Path 2: a person who has an account adds this phone.
  func testPathTwoCanBeWalkedByTouch() {
    app.launchArguments = ["-walk", "2"]
    app.launch()
    tap("Connect")
    sees("Use your Dilla username and password.")
    tap("Continue")
    sees("Enter your code")
    tap("Back")
    sees("Use your Dilla username and password.")
    tap("Continue")
    let code = app.textFields["Six-digit code"]
    code.tap()
    code.typeText("123456")
    XCTAssertEqual(code.value as? String, "123456 · 6 of 6 digits")
    tap("Verify")
    sees("Add this device")
    XCTAssertFalse(app.buttons["Add device"].isEnabled, "the key is not whole")
    tap("Back")
    sees("Enter your code")
    XCTAssertEqual(code.value as? String, "123456 · 6 of 6 digits", "what was typed is still there")
    tap("Verify")
    tap("Paste")
    tap("Add device")
    sees("You’re in")
    tap("Open Dilla")
    XCTAssertTrue(app.buttons["general, channel"].waitForExistence(timeout: 5), "Home")
  }

  /// Path 1: from an invite that somebody sent to Home.
  func testPathOneCanBeWalkedByTouch() {
    app.launchArguments = ["-walk", "1"]
    app.launch()
    sees("Join with an invite")
    sees("Connect to chat.midgard.example?")
    swipeFromTheEdge()
    sees("Join with an invite")
    tap("Connect")
    sees("Create your account")
    let name = app.textFields["Username"], password = app.secureTextFields["Password"]
    XCTAssertFalse(app.buttons["Create account"].isEnabled, "nothing is typed")
    name.tap()
    name.typeText("ada")
    tap("Back")
    sees("Join with an invite")
    tap("Connect")
    XCTAssertTrue(name.waitForExistence(timeout: 5))
    XCTAssertEqual(name.value as? String, "ada", "what was typed is still there")
    swipeFromTheEdge()
    sees("Join with an invite")
    tap("Connect")
    XCTAssertTrue(password.waitForExistence(timeout: 5))
    password.tap()
    password.typeText("short\n")
    sees("Use at least 12 characters.")
    XCTAssertFalse(app.buttons["Create account"].isEnabled)
    password.typeText("-horse-battery\n")
    sees("Save your recovery key")
    XCTAssertFalse(app.buttons["Back"].exists)
    swipeFromTheEdge()
    sees("Save your recovery key") // the one time that it is shown
    XCTAssertFalse(app.buttons["I saved it"].isEnabled)
    app.switches["I saved my recovery key somewhere safe"].tap()
    tap("I saved it")
    sees("Add a second factor")
    swipeFromTheEdge()
    sees("Add a second factor") // the account is there now, and the swipe has pressed no card on its way
    tap("Continue")
    sees("Enter your code")
    swipeFromTheEdge()
    sees("Add a second factor")
    tap("Continue")
    let code = app.textFields["Six-digit code"]
    XCTAssertTrue(code.waitForExistence(timeout: 5))
    code.tap()
    code.typeText("481204")
    tap("Verify")
    sees("You’re in")
    XCTAssertFalse(app.buttons["Open Dilla"].isEnabled)
    swipeFromTheEdge()
    sees("You’re in")
    app.switches["I saved my backup codes somewhere safe"].tap()
    tap("Open Dilla")
    XCTAssertTrue(app.buttons["general, channel"].waitForExistence(timeout: 5), "Home")
  }

  private func swipeFromTheEdge() {
    let edge = app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.4))
    edge.press(forDuration: 0.05, thenDragTo: app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.4)))
  }

  private func tap(_ name: String) {
    let button = app.buttons[name]
    XCTAssertTrue(button.waitForExistence(timeout: 5), name)
    button.tap()
  }

  private func sees(_ text: String) { XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 5), text) }
}
