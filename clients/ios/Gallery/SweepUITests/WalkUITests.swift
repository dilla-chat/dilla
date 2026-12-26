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

  private func tap(_ name: String) {
    let button = app.buttons[name]
    XCTAssertTrue(button.waitForExistence(timeout: 5), name)
    button.tap()
  }

  private func sees(_ text: String) { XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 5), text) }
}
