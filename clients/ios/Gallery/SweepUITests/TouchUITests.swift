import XCTest

/// What only a real finger shows: which of two gestures takes a drag.
@MainActor final class TouchUITests: XCTestCase {
  private let app = XCUIApplication()

  override func setUp() async throws { continueAfterFailure = false }

  /// From the edge of the screen a drag goes back and sends nothing. Further in, over a message, it replies and stays.
  func testASwipeFromTheEdgeNeverReplies() {
    open("probe-swiped")
    drag(fromX: 80, by: 200)
    XCTAssertTrue(app.staticTexts["act(ScreenModels.MessageActionKind.reply)"].waitForExistence(timeout: 5), "a swipe over the message replies")

    app.terminate()
    open("probe-swiped")
    drag(fromX: 2, by: 300)
    XCTAssertTrue(app.staticTexts["Gone back"].waitForExistence(timeout: 5), "the edge goes back, and nothing was sent")
  }

  /// A drag up or down over a message moves the list.
  func testAScrollOverAMessageSendsNothing() {
    open("probe-swiped")
    let first = message, before = first.frame.minY
    point(x: 200, y: first.frame.midY + 300).press(forDuration: 0, thenDragTo: point(x: 215, y: first.frame.midY + 50))
    XCTAssertTrue(app.staticTexts["Nothing sent"].exists)
    XCTAssertTrue(!first.exists || first.frame.minY < before - 50, "the list moved")
  }

  func testALongPressOpensTheActionsAndATapDoesNot() {
    open("probe-swiped")
    let at = message.frame
    point(x: 200, y: at.midY).tap()
    XCTAssertTrue(app.staticTexts["Nothing sent"].exists)
    point(x: 200, y: at.midY).press(forDuration: 1)
    XCTAssertTrue(app.staticTexts["openActions"].waitForExistence(timeout: 5))
  }

  /// Held, a reaction tells who it was, and the message's sheet does not open as well.
  func testHoldingAReactionTellsWhoReacted() {
    open("probe-swiped")
    let chip = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Thumbs up, 3 reactions, including yours")).firstMatch
    XCTAssertTrue(chip.waitForExistence(timeout: 5))
    let at = CGPoint(x: chip.frame.midX, y: chip.frame.midY)
    point(x: at.x, y: at.y).press(forDuration: 1)
    XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'whoReacted'")).firstMatch.waitForExistence(timeout: 5), "holding a reaction does not tell who reacted; the message's own actions: \(app.staticTexts["openActions"].exists)")
    point(x: at.x, y: at.y).tap()
    XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'react('")).firstMatch.waitForExistence(timeout: 5), "a tap is a reaction")
  }

  /// The line is lower than a finger needs, so what is just under it belongs to it too.
  func testATapOnTheLineAboveAnAnswerGoesToTheOriginal() {
    open("probe-swiped")
    let line = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "thursday works")).firstMatch
    for below in [0.0, 18.0] {
      let at = line.frame
      point(x: at.midX, y: at.midY + below).tap()
      XCTAssertTrue(app.staticTexts["openOriginal"].waitForExistence(timeout: 5), "\(below) under the middle of the line")
      point(x: at.midX, y: at.midY).press(forDuration: 1)
      XCTAssertTrue(app.staticTexts["openActions"].waitForExistence(timeout: 5), "a long press is still the message's")
    }
  }

  /// How a switch stands is also written, for who does not see its colour. The reader hears it as the value, so only a test sees the
  /// word itself.
  func testASwitchHasItsWordBesideIt() {
    open("K-2-rows:part=settings")
    let word = { (text: String) in self.app.staticTexts.matching(NSPredicate(format: "label == %@", text)) }
    XCTAssertTrue(word("On").firstMatch.waitForExistence(timeout: 5))
    let before = (word("On").count, word("Off").count)
    app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ AND value ENDSWITH 'On'", "Sync")).firstMatch.tap()
    XCTAssertTrue(word("Off").element(boundBy: before.1).waitForExistence(timeout: 5), "one more is off")
    XCTAssertEqual(word("On").count, before.0 - 1)
  }

  func testAFingerPullsASheetAway() {
    open("probe-pulled")
    let title = app.staticTexts["Members"].firstMatch
    XCTAssertTrue(title.waitForExistence(timeout: 5))
    let at = title.frame
    point(x: at.midX, y: at.midY).press(forDuration: 0, thenDragTo: point(x: at.midX, y: at.midY + 30), withVelocity: .slow, thenHoldForDuration: 0.3)
    XCTAssertTrue(title.exists, "a short pull leaves it")
    point(x: at.midX, y: at.midY).press(forDuration: 0, thenDragTo: point(x: at.midX, y: at.midY + 300))
    XCTAssertTrue(app.staticTexts["Closed"].waitForExistence(timeout: 5))
  }

  /// What it asked was answered, or is no question any more. The finger that lay on a button when it began to leave does nothing, nor
  /// does the next one, on the button or beside the sheet, and none of them reaches the page.
  func testASheetThatLeavesTakesNoTap() {
    for beside in [false, true] {
      app.terminate()
      open("probe-leaving")
      let inside = app.buttons["Keep"].firstMatch
      XCTAssertTrue(inside.waitForExistence(timeout: 5))
      let at = beside ? point(x: 200, y: 200) : point(x: inside.frame.midX, y: inside.frame.midY)
      at.press(forDuration: 0.5)
      XCTAssertEqual(did, "Leaving: ", "a finger that lay there, beside: \(beside)")
      at.tap()
      XCTAssertEqual(did, "Leaving: ", "a new one, beside: \(beside)")
      let page = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in MainActor.assumeIsolated { at.tap(); return self.did == "Leaving: page" } }, object: nil)
      wait(for: [page], timeout: 20) // the page is there again
    }
  }
  private var did: String { app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Leaving:' OR label BEGINSWITH 'Open:'")).firstMatch.label }

  /// The text of a field is lower than a finger needs: its whole box takes the tap.
  func testATapBesideTheTextOfAFieldIsForTheField() {
    for (id, name, x, y) in [("K-3-messages:part=field", "Message #general", 8.0, -7.0), ("K-3-messages:part=emoji", "Search emoji", 8.0, 4.0)] {
      open(id)
      let field = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", name)).firstMatch
      XCTAssertTrue(field.waitForExistence(timeout: 5), name)
      point(x: field.frame.minX + x, y: field.frame.minY + y).tap()
      field.typeText("a") // fails where the field is not in use
    }
  }

  /// Beside the open list of servers a tap closes it and does nothing else. Held, a row or the name of an instance asks what to do.
  func testAFingerOnTheListOfServers() {
    let has = { (start: String) in self.app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", start)).firstMatch }
    for (id, held, opens) in [("Servers", "Vanaheim", "Server actions"), ("Servers", "watch.example", "Remove this instance?"), ("C-5.1", "be reached right now", "Remove this instance?")] {
      app.terminate()
      open(id)
      let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", held)).firstMatch
      XCTAssertTrue(row.waitForExistence(timeout: 5), held)
      point(x: row.frame.midX, y: row.frame.midY).press(forDuration: 1)
      XCTAssertTrue(has(opens).waitForExistence(timeout: 5), held)
    }
    app.terminate()
    open("probe-servers")
    let asked = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked:'")).firstMatch
    has("Midgard Crew. Close the server list").tap()
    let tab = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Messages'")).firstMatch
    XCTAssertTrue(tab.waitForExistence(timeout: 5))
    let place = tab.frame
    has("Midgard Crew. Switch server").tap()
    XCTAssertTrue(has("Midgard Crew. Close the server list").waitForExistence(timeout: 5))
    point(x: place.midX, y: place.midY).tap()
    XCTAssertTrue(has("Midgard Crew. Switch server").waitForExistence(timeout: 5), "it is closed")
    XCTAssertEqual(asked.label, "Asked: closeServers, openServers, closeServers", "the tab under the finger was not pressed")
    point(x: place.midX, y: place.midY).tap()
    XCTAssertTrue(asked.label.contains("tab"), "and now it is: \(asked.label)")
  }

  /// The instance has not answered, so nothing closes the question.
  func testATapBesideAQuestionUnderWayDoesNothing() {
    open("Servers") // the pages that begin with a sheet keep it whatever happens
    let row = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Vanaheim'")).firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    point(x: row.frame.midX, y: row.frame.midY).press(forDuration: 1)
    for start in ["Leave ", "Leave"] {
      let button = app.buttons.matching(NSPredicate(format: start == "Leave" ? "label == %@" : "label BEGINSWITH %@", start)).firstMatch
      XCTAssertTrue(button.waitForExistence(timeout: 5), start)
      button.tap()
    }
    let busy = app.buttons["Leaving…"].firstMatch
    XCTAssertTrue(busy.waitForExistence(timeout: 5))
    point(x: 200, y: 200).tap()
    XCTAssertFalse(busy.waitForNonExistence(timeout: 2), "it was closed")
  }

  private var message: XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Björn, 19:52")).firstMatch }

  private func open(_ id: String) {
    app.launchArguments = ["-id", id]
    app.launch()
    if id == "probe-swiped" { XCTAssertTrue(message.waitForExistence(timeout: 5)) }
  }

  private func drag(fromX x: CGFloat, by way: CGFloat) {
    let y = message.frame.midY
    point(x: x, y: y).press(forDuration: 0, thenDragTo: point(x: x + way, y: y))
  }

  private func point(x: CGFloat, y: CGFloat) -> XCUICoordinate { app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y)) }
}
