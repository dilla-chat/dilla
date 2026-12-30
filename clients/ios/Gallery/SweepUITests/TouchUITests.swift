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

  func testASwipeTakesARowAwayWhoseChannelIsGone() {
    open("Activity:state=gone")
    let row = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'unread'")).firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    let y = row.frame.midY
    point(x: row.frame.midX, y: y).tap()
    XCTAssertTrue(row.exists, "a tap leads nowhere")
    point(x: 330, y: y).press(forDuration: 0, thenDragTo: point(x: 60, y: y))
    XCTAssertTrue(app.staticTexts["Nothing new"].waitForExistence(timeout: 5))
  }

  // MARK: A list whose rows change places by themselves

  /// At the top what is new comes into sight, also after a finger has been away and back, and not only once.
  func testWhatIsNewComesIntoSightAfterAWayDownAndBack() {
    open("probe-still")
    // Pulled beyond the top, thrown there, and brought there by a tap on the status bar.
    for (round, back) in [{ self.scroll(by: 700) }, { self.app.scrollViews.firstMatch.swipeDown(velocity: .fast) }, { self.point(x: 60, y: 20).tap() }].enumerated() {
      scroll(by: -500)
      XCTAssertFalse(app.buttons["Nr 0"].exists && app.buttons["Nr 0"].frame.minY > top, "the list has moved")
      back()
      waitForFirst(round == 0 ? "Nr 0" : "New \(round)")
      app.buttons["Add"].tap()
      waitForFirst("New \(round + 1)")
    }
  }

  /// The row that is topmost in sight goes to the front, as its conversation has a new message. Whoever reads there stays there.
  func testTheTopmostRowLeavesWithoutTheList() {
    open("probe-still")
    scroll(by: top - app.buttons["Nr 8"].frame.minY)
    XCTAssertEqual(firstRow, "Nr 8", "it is the topmost")
    let before = app.buttons["Nr 11"].frame.minY
    app.buttons["Nr 8 to the front"].tap()
    let gone = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in MainActor.assumeIsolated { self.firstRow != "Nr 8" } }, object: nil)
    XCTAssertEqual(XCTWaiter.wait(for: [gone], timeout: 5), .completed)
    let after = app.buttons["Nr 11"].frame.minY
    XCTAssertEqual(after, before, accuracy: 1, "the first is \(firstRow)")
    app.buttons["Add"].tap()
    XCTAssertEqual(app.buttons["Nr 11"].frame.minY, after, accuracy: 1, "nor does it follow what comes next")
  }

  /// The rows change while the finger lies there: the press is for the row that it began on, and then the list shows what is new.
  func testNothingMovesUnderAFinger() {
    open("probe-still-held")
    let at = CGPoint(x: app.buttons["Nr 3"].frame.midX, y: app.buttons["Nr 3"].frame.midY)
    point(x: at.x, y: at.y).press(forDuration: 0.35)
    XCTAssertTrue(asked("nr-3").waitForExistence(timeout: 5), "\(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked'")).firstMatch.label)")
    waitForFirst("New 3") // three rows above, so that Nr 3 is far from where the finger was
    point(x: at.x, y: at.y).press(forDuration: 1)
    XCTAssertTrue(app.staticTexts["nr-0"].waitForExistence(timeout: 5), "the sheet is of the row that was held")
    point(x: 200, y: 100).tap()
    XCTAssertTrue(app.staticTexts["nr-0"].waitForNonExistence(timeout: 5))
    waitForFirst("New 6")
  }

  func testAMessageThatComesDoesNotMoveTheOneThatIsHeld() {
    open("probe-still-messages")
    let held = beginning("Ada, 20:07")
    XCTAssertTrue(held.waitForExistence(timeout: 5))
    let at = CGPoint(x: held.frame.midX, y: held.frame.midY)
    point(x: at.x, y: at.y).press(forDuration: 1)
    XCTAssertTrue(app.staticTexts["Opened standup"].waitForExistence(timeout: 5), "\(beginning("Opened").label)")
    XCTAssertTrue(beginning("Mira, 20:30").waitForExistence(timeout: 5))
    XCTAssertLessThan(held.frame.midY, at.y - 30, "the list has moved on since")
  }

  /// The message that the finger lies on is removed: it keeps its height and is empty until the finger goes, and the press on it does
  /// nothing. Then the rows close up.
  func testAMessageRemovedUnderTheFingerKeepsItsPlaceEmpty() {
    open("probe-still-removed")
    let held = beginning("Ada, 20:07"), after = beginning("Mira, 19:58") // above it: the list is laid from its newest
    XCTAssertTrue(held.waitForExistence(timeout: 5) && after.exists)
    let at = CGPoint(x: held.frame.midX, y: held.frame.midY), below = after.frame.minY
    let finger = point(x: at.x, y: at.y)
    let lift = expectation(description: "held")
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
      MainActor.assumeIsolated {
        XCTAssertFalse(held.exists, "nothing of it to hear")
        XCTAssertEqual(after.frame.minY, below, accuracy: 1, "the one before it stays where it was")
        lift.fulfill()
      }
    }
    finger.press(forDuration: 1.2)
    wait(for: [lift], timeout: 5)
    XCTAssertTrue(app.staticTexts["Nothing opened"].exists, "no press begins on a row that is gone")
    let closed = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in MainActor.assumeIsolated { after.frame.minY < below - 20 || after.frame.minY > below + 20 } }, object: nil)
    XCTAssertEqual(XCTWaiter.wait(for: [closed], timeout: 5), .completed, "once the finger is gone the rows close up")
  }

  /// In the list drawn upside down a link takes its tap, and a long press beside it is the message's.
  func testALinkAndALongPressInAMessage() {
    open("probe-message-touch")
    let link = app.links.matching(NSPredicate(format: "label CONTAINS 'loot'")).firstMatch
    XCTAssertTrue(link.waitForExistence(timeout: 5), app.debugDescription)
    point(x: link.frame.midX, y: link.frame.midY).tap()
    XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked' AND label CONTAINS 'openChannel'")).firstMatch.waitForExistence(timeout: 5), beginning("Asked").label)
    let message = beginning("Mira, 20:11")
    point(x: message.frame.maxX - 30, y: message.frame.minY + 12).press(forDuration: 1)
    XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked' AND label CONTAINS 'map' AND label CONTAINS 'openActions'")).firstMatch.waitForExistence(timeout: 5), beginning("Asked").label)
  }

  /// Opened far up, the way back floats over the messages, and it is what a finger finds there. A drag down then brings older ones,
  /// as on any list: the list is drawn upside down, and a finger does not know.
  func testTheWayBackTakesATapOverTheMessages() {
    open("Open-1.2")
    let back = app.buttons["viewing older messages · jump to present"]
    XCTAssertTrue(back.waitForExistence(timeout: 5))
    let middle = CGPoint(x: back.frame.midX, y: back.frame.midY)
    XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS ', 2'")).allElementsBoundByIndex.contains { $0.frame.contains(middle) }, "it lies over a message")
    point(x: middle.x, y: middle.y).tap()
    XCTAssertTrue(back.waitForNonExistence(timeout: 5), "at the newest")
    let newest = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Björn, 20:26'")).firstMatch
    XCTAssertTrue(newest.waitForExistence(timeout: 5) && newest.isHittable)
    let before = newest.frame.midY
    point(x: 200, y: 250).press(forDuration: 0, thenDragTo: point(x: 200, y: 500))
    XCTAssertTrue(!newest.isHittable || newest.frame.midY > before + 150, "the messages went down with the finger: \(before) to \(newest.frame.midY)")
  }

  func testNothingMovesUnderAFingerInActivity() {
    open("probe-still-activity")
    let row = beginning("unread · Sam")
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    let y = row.frame.midY
    point(x: 100, y: y).press(forDuration: 0.35)
    XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked: open' AND label CONTAINS 'call-sam'")).firstMatch.waitForExistence(timeout: 5), beginning("Asked").label)
    XCTAssertTrue(beginning("unread · Lin").waitForExistence(timeout: 5))
  }

  /// The list is free again only once the last finger is gone, and it is free then.
  func testTwoFingersLetTheListGo() {
    open("probe-still-held")
    app.scrollViews.firstMatch.pinch(withScale: 1.5, velocity: 1)
    app.buttons["Add"].tap()
    let isFree = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in MainActor.assumeIsolated { self.firstRow.hasPrefix("New") } }, object: nil)
    XCTAssertEqual(XCTWaiter.wait(for: [isFree], timeout: 5), .completed, "\(firstRow) is the first")
  }

  private func asked(_ id: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Asked: open' AND label CONTAINS %@", id)).firstMatch }
  /// Where the list begins.
  private var top: CGFloat { app.scrollViews.firstMatch.frame.minY }
  private var firstRow: String {
    let top = top, rows = app.buttons.matching(NSPredicate(format: "label MATCHES '(Nr|New) [0-9]+'")).allElementsBoundByIndex.map { ($0.label, $0.frame) }
    return rows.filter { $0.1.maxY > top + 1 }.min { $0.1.minY < $1.1.minY }?.0 ?? "none"
  }
  private func waitForFirst(_ name: String) {
    let isFirst = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in MainActor.assumeIsolated { self.firstRow == name } }, object: nil)
    XCTAssertEqual(XCTWaiter.wait(for: [isFirst], timeout: 5), .completed, "\(firstRow) is the first, and not \(name)")
  }
  /// Slowly, and it stands still when the finger goes.
  private func scroll(by way: CGFloat) {
    let start: CGFloat = way < 0 ? 650 : 150
    var left = way
    while abs(left) > 1 {
      let step = max(-450, min(450, left)), from = point(x: 200, y: start)
      from.press(forDuration: 0.05, thenDragTo: point(x: 200, y: start + step + (step < 0 ? -10 : 10)), withVelocity: .slow, thenHoldForDuration: 0.3)
      left -= step
    }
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

  /// The tabs, search and whom to write to lead to each other. A page is where it was left, and a search that was left is over.
  func testTheTabsAreConnectedAndStayWhereTheyWere() {
    app.launchArguments = ["-id", "probe-home", "-text", "1.6"]
    app.launch()
    press("Messages")
    XCTAssertTrue(app.staticTexts["Direct messages"].waitForExistence(timeout: 5))
    press("Message someone")
    XCTAssertTrue(beginning("Search members").waitForExistence(timeout: 5))
    press("Back")
    press("Home")
    let channel = beginning("general")
    XCTAssertTrue(channel.waitForExistence(timeout: 5))
    let before = channel.frame.minY
    point(x: 200, y: channel.frame.midY).press(forDuration: 0, thenDragTo: point(x: 200, y: channel.frame.midY - 80), withVelocity: .slow, thenHoldForDuration: 0.3)
    let left = channel.frame.minY
    XCTAssertLessThan(left, before - 20, "it was scrolled")
    for _ in 0..<2 {
      press("Search")
      let field = app.textFields["Search"]
      XCTAssertTrue(field.waitForExistence(timeout: 5))
      XCTAssertFalse(beginning("Maple").exists, "the last search is over")
      field.tap()
      field.typeText("map")
      XCTAssertTrue(beginning("Maple").waitForExistence(timeout: 5))
      press("Cancel")
      XCTAssertTrue(field.waitForNonExistence(timeout: 5))
      XCTAssertEqual(channel.frame.minY, left, accuracy: 1, "after a search")
    }
    press("Activity")
    XCTAssertTrue(beginning("Mentions, unread").waitForExistence(timeout: 5))
    press("Home")
    XCTAssertEqual(channel.frame.minY, left, accuracy: 1)
  }

  private func beginning(_ start: String) -> XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", start)).firstMatch }
  /// The one that a finger can reach: the pages under it have the same names.
  private func press(_ start: String) {
    let all = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", start))
    XCTAssertTrue(all.firstMatch.waitForExistence(timeout: 5), start)
    guard let button = all.allElementsBoundByIndex.first(where: \.isHittable) else { return XCTFail("\(start) is not in reach") }
    button.tap()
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
