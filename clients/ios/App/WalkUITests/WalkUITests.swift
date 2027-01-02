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

  /// The system offers to keep the password, in a window of its own over the next page: not now, and on once it has gone. The first
  /// tap may land while the window still comes in (a new app's first offer), so it is pressed again while the window stays.
  private func declineToKeepThePassword() {
    let notNow = app.buttons["Not Now"]
    guard notNow.waitForExistence(timeout: 5) else { return }
    for _ in 0..<3 where notNow.exists {
      if notNow.isHittable { notNow.tap() }
      _ = notNow.waitForNonExistence(timeout: 3)
    }
    XCTAssertFalse(notNow.exists, "the offer to keep the password stays")
  }

  /// The app follows the phone's text size: at the smallest, the start page's words are smaller than at the normal size.
  /// The voice engine's LiveKit runtime comes up in the app as it is linked: its video encoder factory answers, where an
  /// app linked without libwebrtc's Objective-C categories aborts with an "unrecognized selector" (task I1). No network.
  func testTheVoiceFactoryComesUpInTheAppAsLinked() throws {
    app.launchArguments = ["-voiceFactoryCheck", "-asNew", "-standIn"]
    app.launch()
    XCTAssertTrue(app.wait(for: .runningForeground, timeout: 30), "the app is gone: the factory aborted")
    XCTAssertTrue(app.buttons.firstMatch.waitForExistence(timeout: 30), "the app shows its first page after the check")
  }

  func testTheAppFollowsThePhonesTextSize() throws {
    func connectHeight(_ size: String) -> CGFloat {
      app.launchArguments = ["-asNew", "-standIn", "-UIPreferredContentSizeCategoryName", size]
      app.launch()
      let connect = app.buttons["Connect"]
      XCTAssertTrue(connect.waitForExistence(timeout: time), "the start page")
      defer { app.terminate() }
      // The page's longest words, by their width: a field or a button may keep its height at any text size.
      return app.staticTexts.allElementsBoundByIndex.map(\.frame.height).max() ?? 0
    }
    let normal = connectHeight("UICTContentSizeCategoryL"), smallest = connectHeight("UICTContentSizeCategoryXS")
    let largest = connectHeight("UICTContentSizeCategoryXXXL")
    XCTAssertLessThan(smallest, normal, "smaller at the smallest text size")
    XCTAssertGreaterThan(largest, normal, "larger at a larger text size")
  }

  private func type(_ text: String, into field: XCUIElement) {
    tap(field)
    app.typeText(text) // to what has the keyboard: a field drawn by itself may stand over the one that takes the letters
  }

  /// Typing the address leaves Connect in sight above the keyboard, on the smallest phone too (an iPhone SE): one taps it
  /// without first putting the keyboard away.
  func testConnectStandsAboveTheKeyboard() throws {
    app.launchArguments = ["-asNew", "-standIn"]
    app.launch()
    let field = app.textFields["Instance address"]
    XCTAssertTrue(field.waitForExistence(timeout: time))
    field.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
    app.typeText("chat.midgard.example")
    let keys = app.keyboards.firstMatch
    XCTAssertTrue(keys.waitForExistence(timeout: time), "the keyboard")
    let connect = app.buttons["Connect"]
    let top = keys.keys.allElementsBoundByIndex.map(\.frame.minY).min() ?? keys.frame.minY
    XCTAssertLessThanOrEqual(connect.frame.maxY, top, "Connect \(connect.frame) is under the keys from \(top)")
    XCTAssertGreaterThanOrEqual(field.frame.minY, app.windows.firstMatch.frame.minY, "the field stays in sight")
  }

  /// A voice call through the pages and the stand-in: the channel before joining, the room with Mira speaking, the microphone off and
  /// on, the room's audit, and Leave back to Home with no call. The simulator never activates CallKit's audio session, so the call
  /// goes the way of a storefront without CallKit (its own setting, in the arguments' defaults); CallKit's side is CallTests'.
  func testAVoiceCallIsJoinedMutedAndLeft() throws {
    app.launchArguments = ["-asNew", "-standIn", "-standInVoice", "-voice.storefrontHasNoCallKit", "YES"]
    app.launch()
    type("chat.midgard.example", into: app.textFields["Instance address"])
    tap(app.buttons["Connect"])
    type("ada", into: app.textFields["Username"])
    type("correct-horse-battery\n", into: app.secureTextFields["Password"])
    declineToKeepThePassword()
    type("902715", into: app.textFields["Six-digit code"])
    tap(app.buttons["Verify"])
    type("0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJK", into: app.textFields["Recovery key"])
    tap(app.buttons["Add device"])
    tap(button("Open Dilla"))

    tap(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Lounge'")).firstMatch)
    tap(app.buttons["Join voice"])
    allowTheMicrophone()
    XCTAssertNotNil(inSight("Mute"), "the room")
    let mira = app.buttons.matching(NSPredicate(format: "label == 'Mira' AND value == 'speaking'")).firstMatch
    XCTAssertTrue(mira.waitForExistence(timeout: time), "Mira speaking, as the engine hears her")

    tap(try XCTUnwrap(inSight("Mute")))
    tap(try XCTUnwrap(inSight("Unmute"), "muted"))
    XCTAssertNotNil(inSight("Mute"), "unmuted")

    // What the gallery's sweep audits (Gallery/SweepUITests): the design's colours are checked against its own contrast rules.
    // Home and the messages lie under the room, hidden from a reader (the simulator's reader tree has none of them) but not from
    // the audit: what it finds of them, covered and out of reach, is not the room's.
    var found: [String] = []
    try app.performAccessibilityAudit(for: [.sufficientElementDescription, .trait, .hitRegion, .textClipped]) { issue in
      if let element = issue.element, element.exists, !element.isHittable { return true }
      found.append("\(issue.compactDescription): \(issue.element?.label ?? "an element the system does not name")")
      return true
    }
    XCTAssertEqual(found, [], "the room's audit")

    tap(try XCTUnwrap(inSight("Leave")))
    XCTAssertTrue(app.staticTexts["Midgard Crew"].waitForExistence(timeout: time), "Home")
    XCTAssertFalse(app.buttons["Leave"].exists, "no call's bar")
  }

  /// The button of that name that is in sight: Home and the messages stay under a page, where the walk's queries still find theirs
  /// (a reader does not: they are hidden from it).
  private func inSight(_ label: String) -> XCUIElement? {
    let end = Date(timeIntervalSinceNow: time)
    repeat {
      if let found = app.buttons.matching(identifier: label).allElementsBoundByIndex.first(where: \.isHittable) { return found }
      _ = app.buttons[label].waitForExistence(timeout: 0.5)
    } while Date() < end
    return nil
  }

  /// The system asks once whether the app may use the microphone: yes.
  private func allowTheMicrophone() {
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    let allow = springboard.alerts.firstMatch.buttons["Allow"].firstMatch
    if allow.waitForExistence(timeout: 5) { allow.tap() }
  }

  func testAPhoneIsAddedWritesGetsAnAnswerAndStaysSignedIn() throws {
    app.launchArguments = ["-asNew", "-standIn"]
    app.launch()
    type("chat.midgard.example", into: app.textFields["Instance address"])
    tap(app.buttons["Connect"])

    type("ada", into: app.textFields["Username"])
    // The keyboard's own "continue" key takes the button's name: send from the field.
    type("correct-horse-battery\n", into: app.secureTextFields["Password"])
    declineToKeepThePassword()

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
    app.launchArguments = ["-standIn"]
    app.launch()
    XCTAssertTrue(app.staticTexts["Midgard Crew"].waitForExistence(timeout: time), "a new start is still signed in")
    XCTAssertFalse(app.textFields["Instance address"].exists)
  }

  /// What the walk's file says, by name (`WALK_SECRETS`), or a skip without it.
  private func walkFile() throws -> (path: String, value: (String) throws -> String) {
    guard let path = ProcessInfo.processInfo.environment["WALK_SECRETS"] else { throw XCTSkip("no walk host: run scripts/walk-engine.mjs") }
    let said = try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: path))) as? [String: String] ?? [:]
    return (path, { key in try XCTUnwrap(said[key], "\(key) is not in the walk's file") })
  }

  /// Adds this phone to the walk's account, from the start page to Home.
  private func addThisPhone(_ value: (String) throws -> String) throws {
    type(try value("address"), into: app.textFields["Instance address"])
    tap(app.buttons["Connect"])
    type(try value("username"), into: app.textFields["Username"])
    type(try value("password") + "\n", into: app.secureTextFields["Password"])
    declineToKeepThePassword()
    type(try value("code"), into: app.textFields["Six-digit code"])
    tap(app.buttons["Verify"])
    type(try value("recoveryKey"), into: app.textFields["Recovery key"])
    tap(app.buttons["Add device"])
    tap(button("Open Dilla"))
  }

  /// The voice channel on the real engine, against the walk host's **lounge** with bob in it (clients/phone-engine/WALK.md), as
  /// `scripts/walk-engine.mjs … voice` runs it: join, bob drawn speaking, his level, mute and unmute, leave. The engine is a test build
  /// with the silent audio host (DILLA_SILENT_AUDIO), so the Mac's microphone and speakers stay out of it; the simulator has no
  /// CallKit audio session, so the call goes as on a storefront without CallKit. Without the walk's file, it is skipped.
  func testOnTheEngineALoungeCallIsJoinedMutedAndLeft() throws {
    let (_, value) = try walkFile()
    app.launchArguments = ["-asNew", "-voice.storefrontHasNoCallKit", "YES"]
    app.launchEnvironment["DILLA_SILENT_AUDIO"] = "1"
    app.launch()
    try addThisPhone(value)
    let lounge = try value("voiceName"), bob = try value("peerName")
    let row = app.buttons.matching(NSPredicate(format: "label BEGINSWITH[c] %@", lounge)).firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 60), "Home shows the voice channel")
    tap(row)
    tap(app.buttons["Join voice"])
    allowTheMicrophone()
    XCTAssertNotNil(inSight("Mute"), "the room")
    let speaking = app.buttons.matching(NSPredicate(format: "label == %@ AND value == 'speaking'", bob)).firstMatch
    XCTAssertTrue(speaking.waitForExistence(timeout: 60), "bob speaking, as the engine hears him")

    // His level: his menu's volume, moved down and read back.
    tap(speaking)
    // The app's own slider, one adjustable element: its track is its lower part, a tap on it sets the level there.
    let volume = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'User volume'")).firstMatch
    XCTAssertTrue(volume.waitForExistence(timeout: time), "bob's volume")
    let before = volume.value as? String
    volume.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.8)).tap()
    let moved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value != %@", before ?? ""), object: volume)
    XCTAssertEqual(XCTWaiter().wait(for: [moved], timeout: time), .completed, "his level moved from \(before ?? "nothing")")
    // Closed by a tap beside it, on the dimmed page above, as a finger does.
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.15)).tap()
    XCTAssertTrue(volume.waitForNonExistence(timeout: time), "his menu is closed")

    tap(try XCTUnwrap(inSight("Mute")))
    tap(try XCTUnwrap(inSight("Unmute"), "muted"))
    XCTAssertNotNil(inSight("Mute"), "unmuted")
    tap(try XCTUnwrap(inSight("Leave")))
    XCTAssertTrue(row.waitForExistence(timeout: time), "Home")
    XCTAssertFalse(app.buttons["Leave"].exists, "no call's bar")
  }

  /// The same walk on the real engine, the channel first and then the DM, against the phones' walk host (clients/phone-engine/WALK.md), as scripts/walk-engine.mjs runs it:
  /// what a person types is in the file it wrote (`TEST_RUNNER_WALK_SECRETS`); a file beside it says the phone is added, and the other
  /// side writes then, and answers once the phone's message reaches it. This test talks to nobody but the app. Without the file, it is skipped.
  func testOnTheEngineAPhoneIsAddedToAnAccountOnATestHost() throws {
    let (path, value) = try walkFile()
    app.launchArguments = ["-asNew"]
    app.launch()
    try addThisPhone(value)
    let server = try value("serverName"), peer = try value("peerName")
    XCTAssertTrue(app.staticTexts[server].waitForExistence(timeout: 30), "Home shows the server")
    // The phone is added: the other side writes now, as what came before it is not on this device.
    XCTAssertTrue(FileManager.default.createFile(atPath: path + ".added", contents: nil), "the walk is told the phone is added")
    let field = app.textViews.matching(NSPredicate(format: "label BEGINSWITH 'Message'")).firstMatch

    // The channel: what the other side wrote, a message, and the answer.
    tap(button(try value("channelName")))
    XCTAssertTrue(app.staticTexts["who is in tonight"].waitForExistence(timeout: 60), "the channel's message is there")
    type("count me in", into: field)
    tap(app.buttons["Send"])
    XCTAssertTrue(app.staticTexts["see you there"].waitForExistence(timeout: 60), "the answer comes in the channel")
    tap(button("Back"))

    // The DM.
    tap(button("Messages"))
    XCTAssertTrue(button(peer).waitForExistence(timeout: 60), "the DM is in the list")
    tap(button(peer))
    XCTAssertTrue(app.staticTexts["a word to you"].waitForExistence(timeout: 60), "the peer's message is there")
    type("on my way", into: field)
    tap(app.buttons["Send"])
    // The host answers once the message has reached the other side; on the phone within a minute, as on Android.
    XCTAssertTrue(app.staticTexts["got it"].waitForExistence(timeout: 60), "the answer comes")

    app.terminate()
    app.launchArguments = []
    app.launch()
    XCTAssertTrue(app.staticTexts[server].waitForExistence(timeout: 30), "a new start is still signed in")
    XCTAssertFalse(app.textFields["Instance address"].exists)
  }
}
