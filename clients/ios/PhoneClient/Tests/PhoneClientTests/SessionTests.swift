import Foundation
import PhoneClient
import ScreenModels
import StandInEngine
import Testing

@MainActor @Suite struct SessionTests {
  let days = Days(today: "Today", yesterday: "Yesterday")
  /// What a session remembers stays in a place of this test's own.
  func session(_ engine: StandIn) -> Session { Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory()) }

  /// Waits for what the session's own tasks bring, without a sleep of a guessed length: it looks again after each turn of the main actor.
  /// Waits for what the session shows to change until it is there, and says so when it has not come by the end.
  func until(_ what: String, within seconds: Double = 5, _ isThere: () -> Bool) async throws {
    let end = DispatchTime.now() + seconds
    while !isThere() {
      guard DispatchTime.now() < end else { Issue.record("never: \(what)"); return }
      await withCheckedContinuation { (go: CheckedContinuation<Void, Never>) in
        let once = Once(go)
        withObservationTracking { _ = isThere() } onChange: { once.resume() }
        DispatchQueue.main.asyncAfter(deadline: end) { once.resume() }
      }
    }
  }

  func signedIn(_ keys: KeysInMemory, engine: StandIn) async throws -> Session {
    let session = session(engine)
    try await signIn(session)
    return session
  }

  func signIn(_ session: Session) async throws {
    await session.open()
    #expect(session.place == .start)
    session.start.send(.editAddress(StandIn.address))
    session.start.send(.connect)
    try await until("the sign-in") { session.place == .signIn }
    session.signIn.send(.editName("ada"))
    session.signIn.send(.editPassword(Secret("not it")))
    session.signIn.send(.signIn)
    try await until("a wrong password is said") { session.signIn.state.problem == .wrongPassword }
    session.signIn.send(.editPassword(Secret("correct-horse-battery")))
    session.signIn.send(.signIn)
    try await until("the code") { session.place == .code }
    session.code.send(.edit(Secret("902715")))
    session.code.send(.verify)
    try await until("the recovery key") { session.place == .addDevice }
    session.addDevice.send(.edit(Secret("0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJK")))
    session.addDevice.send(.add)
    try await until("added") { session.place == .added }
    session.added.send(.openDilla)
    try await until("Home with the server") { session.place == .home && session.home.state.server != nil }
  }

  func toSignIn(_ session: Session) async throws {
    await session.open()
    session.start.send(.editAddress(StandIn.address))
    session.start.send(.connect)
    try await until("the sign-in") { session.place == .signIn }
  }

  /// A passkey alone: the instance's page opens in a sheet; its passkey goes on to the recovery key, and the sheet closes.
  @Test func aPasskeyOnTheInstancesPageSignsIn() async throws {
    let engine = StandIn(keys: KeysInMemory())
    let session = session(engine)
    try await toSignIn(session)
    session.signIn.send(.usePasskey)
    try await until("the page") { session.passkeyPage != nil }
    #expect(session.passkeyPage?.absoluteString.hasPrefix(StandIn.whole + "/desktop-auth/") == true)
    #expect(session.signIn.state.passkey == .waiting)
    engine.answerPasskey(.nothing)
    try await until("the recovery key") { session.place == .addDevice }
    #expect(session.passkeyPage == nil, "the sheet closes")
    #expect(session.signIn.state.passkey == .offered)
  }

  /// A password login that owes a passkey opens the page at once; a passkey that did not verify the person still owes the code.
  @Test func aLoginThatOwesAPasskeyOpensThePage() async throws {
    let engine = StandIn(keys: KeysInMemory())
    engine.owesPasskey = true
    let session = session(engine)
    try await toSignIn(session)
    session.signIn.send(.editName("ada"))
    session.signIn.send(.editPassword(Secret("correct-horse-battery")))
    session.signIn.send(.signIn)
    try await until("the page") { session.passkeyPage != nil }
    engine.answerPasskey(.code)
    try await until("the code") { session.place == .code }
    #expect(session.passkeyPage == nil)
  }

  /// The sheet closed by hand says the passkey was not used; Cancel goes back without a word; an unknown passkey is said.
  @Test func aPasskeyNotGivenIsSaidAsTheDesignHasIt() async throws {
    let engine = StandIn(keys: KeysInMemory())
    let session = session(engine)
    try await toSignIn(session)
    session.signIn.send(.usePasskey)
    try await until("the page") { session.passkeyPage != nil }
    session.passkeyPageClosed()
    try await until("closed") { session.signIn.state.problem == .passkeyClosed }
    #expect(session.passkeyPage == nil && session.signIn.state.passkey == .offered && !session.signIn.state.busy)

    session.signIn.send(.usePasskey)
    try await until("the page again") { session.passkeyPage != nil }
    #expect(session.signIn.state.problem == nil)
    session.signIn.send(.cancelPasskey)
    try await until("back") { session.passkeyPage == nil }
    try await until("offered") { session.signIn.state.passkey == .offered }
    #expect(session.signIn.state.problem == nil)

    session.signIn.send(.usePasskey)
    try await until("the page a third time") { session.passkeyPage != nil }
    engine.answerPasskey(nil, refused: EngineError(EngineError.passkeyUnknown))
    try await until("unknown") { session.signIn.state.problem == .passkeyUnknown }
    #expect(session.place == .signIn)
  }

  /// Only the instance's own page opens: https, the instance's host, a path under /desktop-auth/. Anything else is refused and
  /// cancelled, and no sheet opens.
  @Test func aPassKeyPageElsewhereIsNeverOpened() async throws {
    for page in ["https://elsewhere.example/desktop-auth/" + String(repeating: "A", count: 43),
                 "http://" + StandIn.address + "/desktop-auth/" + String(repeating: "A", count: 43),
                 StandIn.whole + "/login?next=desktop-auth/",
                 StandIn.whole + "/desktop-auth/../login",
                 "https://" + StandIn.address + ".elsewhere.example/desktop-auth/x"] {
      let engine = StandIn(keys: KeysInMemory())
      engine.passkeyPageAddress = page
      let session = session(engine)
      try await toSignIn(session)
      session.signIn.send(.usePasskey)
      try await until("refused: \(page)") { session.signIn.state.problem == .connectionDropped }
      #expect(session.passkeyPage == nil, "\(page)")
      #expect(engine.passkeyCancelled, "the ceremony is ended: \(page)")
      #expect(session.signIn.state.passkey == .offered && !session.signIn.state.busy)
    }
  }

  /// A link opens its whole address through the system; "copy" puts a code block's code on the clipboard, and nothing else of it.
  @Test func aLinkOpensAndACodeBlockIsCopied() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys)
    var opened: [URL] = [], copied: [String] = []
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory(), opens: { opened.append($0) }, copies: { copied.append($0) })
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    let link = try #require(Link.of("https://loot.example/maps/saturday")).shown(as: "loot.example/…")
    let row = MessageRow(
      id: "code", author: Person(id: page.state.id, name: "Mira", handle: "mira", initials: "MI"), time: "20:11",
      body: .text([.plain("see"), .plain(" · "), .code("let x = 1"), .plain(" · "), .link(link)]), blocks: [.text(0..<1), .code(at: 2, language: "swift"), .text(4..<5)])
    page.state.content = .rows(ConversationRows([.message(row)]))
    page.send(InConversation(page.state.id, .act(id: "code", .copyCode(at: 2))))
    page.send(InConversation(page.state.id, .act(id: "code", .copyCode(at: 0))))
    page.send(InConversation(page.state.id, .act(id: "code", .openLink(link))))
    #expect(copied == ["let x = 1"], "only the code, and only from a code span")
    #expect(opened == [URL(string: "https://loot.example/maps/saturday")!])
  }

  /// "Copy text" copies what the engine gives: a spoiler stays hidden in the copy until the person opened it.
  @Test func anUnopenedSpoilerIsNotCopied() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    var copied: [String] = []
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory(), copies: { copied.append($0) })
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    let text = "meet at ||the old mill|| at ||nine||"
    page.send(InConversation(page.state.id, .field(.send(Written(text, cursor: text.count)))))
    func secret() -> MessageRow? {
      guard case .rows(let content) = page.state.content else { return nil }
      return content.rows.compactMap(\.message).last { $0.body.spans?.contains(.spoiler("nine")) == true }
    }
    try await until("what was sent") { secret() != nil }
    let row = try #require(secret())
    page.send(InConversation(page.state.id, .act(id: row.id, .act(.copyText))))
    try await until("copied") { copied.count == 1 }
    #expect(copied == ["meet at ||spoiler|| at ||spoiler||"])
    let mill = try #require(row.body.spans?.firstIndex(of: .spoiler("the old mill")))
    page.send(InConversation(page.state.id, .act(id: row.id, .showHidden(at: mill))))
    page.send(InConversation(page.state.id, .act(id: row.id, .act(.copyText))))
    try await until("copied again") { copied.count == 2 }
    #expect(copied.last == "meet at the old mill at ||spoiler||", "only what was opened")
  }

  /// "Copy text" copies the engine's own text of the message; what was opened in a message stays open as the rows are read again.
  @Test func copyTextIsTheEnginesTextAndWhatWasOpenedStaysOpen() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    var copied: [String] = []
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory(), copies: { copied.append($0) })
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    page.send(InConversation(page.state.id, .field(.send(Written("on my way", cursor: 9)))))
    func mine() -> MessageRow? {
      guard case .rows(let content) = page.state.content else { return nil }
      return content.rows.compactMap(\.message).last { $0.body.spans == [.plain("on my way")] }
    }
    try await until("what was sent") { mine() != nil }
    let id = try #require(mine()?.id)
    page.send(InConversation(page.state.id, .act(id: id, .act(.copyText))))
    try await until("copied") { !copied.isEmpty }
    #expect(copied == ["on my way"])
    page.send(InConversation(page.state.id, .act(id: id, .showReactions)))
    #expect(mine()?.opened.reactions == true)
    await session.refresh()
    #expect(mine()?.opened.reactions == true, "still open after the rows were read again")
  }

  /// A message whose words changed hides again what was opened in it; the others keep theirs.
  @Test func anEditedMessageHidesAgainWhatWasOpened() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = session(engine)
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    for text in ["first", "second"] { page.send(InConversation(page.state.id, .field(.send(Written(text, cursor: text.count))))) }
    func row(_ text: String) -> MessageRow? {
      guard case .rows(let content) = page.state.content else { return nil }
      return content.rows.compactMap(\.message).last { $0.body.spans == [.plain(text)] }
    }
    try await until("both sent") { row("first") != nil && row("second") != nil }
    let (first, second) = (try #require(row("first")?.id), try #require(row("second")?.id))
    for id in [first, second] { page.send(InConversation(page.state.id, .act(id: id, .showHidden(at: 0)))) }
    engine.edit(first, to: "changed")
    await session.refresh()
    #expect(row("changed")?.opened.hidden == [], "the edited one hides again")
    #expect(row("second")?.opened.hidden == [0], "the other keeps what was opened")
  }

  /// What was opened stays open only over the words it was opened in: an edit that lands while the page shows no rows still hides it.
  @Test func anEditWhileThePageWasNotShownHidesAgainWhatWasOpened() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = session(engine)
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    page.send(InConversation(page.state.id, .field(.send(Written("first", cursor: 5)))))
    func row(_ text: String) -> MessageRow? {
      guard case .rows(let content) = page.state.content else { return nil }
      return content.rows.compactMap(\.message).last { $0.body.spans == [.plain(text)] }
    }
    try await until("sent") { row("first") != nil }
    let id = try #require(row("first")?.id)
    page.send(InConversation(page.state.id, .act(id: id, .showHidden(at: 0))))
    page.state.content = .loading(slow: false)
    engine.edit(id, to: "changed")
    await session.refresh()
    #expect(row("changed")?.opened.hidden == [], "hidden again over the new words")
    await session.refresh()
    #expect(row("changed")?.opened.hidden == [], "and it stays hidden")
  }

  /// A conversation that cannot be opened is still shown: its page says why and offers Try again, instead of a tap that does nothing.
  @Test func aConversationThatDoesNotOpenSaysWhy() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = session(engine)
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    engine.refusesOpens = true
    session.messages.send(.open(id: mira.id))
    try await until("the page") { session.place == .conversation }
    #expect(session.conversation?.state.content == .failed(.couldNotLoad(canTryAgain: true)))
  }

  /// "Show" on a blocked message shows its words, still with no name; an edit closes them again.
  @Test func aBlockedMessageShowsItsWordsWhenAsked() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = session(engine)
    try await signIn(session)
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    page.send(InConversation(page.state.id, .field(.send(Written("first", cursor: 5)))))
    func rows() -> [MessageRow] { if case .rows(let content) = page.state.content { content.rows.compactMap(\.message) } else { [] } }
    try await until("sent") { rows().contains { $0.body.spans == [.plain("first")] } }
    let id = try #require(rows().last { $0.body.spans == [.plain("first")] }?.id)
    engine.block(id)
    await session.refresh()
    let blocked = try #require(rows().first { $0.id == id })
    #expect(blocked.body == .blocked(shown: nil) && blocked.author.name.isEmpty)
    page.send(InConversation(page.state.id, .act(id: id, .showBlocked)))
    #expect(rows().first { $0.id == id }?.body == .blocked(shown: [.plain("first")]))
    await session.refresh()
    #expect(rows().first { $0.id == id }?.body == .blocked(shown: [.plain("first")]), "it stays shown")
    #expect(rows().first { $0.id == id }?.author.name.isEmpty == true, "still with no name")
    engine.edit(id, to: "changed")
    await session.refresh()
    #expect(rows().first { $0.id == id }?.body == .blocked(shown: nil), "an edit closes it again")
  }

  /// A page that waits with nothing to show says it takes longer only after a while (Motion.slowConnectionAfter), as on Android.
  @Test func takingLongerIsSaidOnlyAfterAWhile() async throws {
    for (after, slow) in [(Duration.seconds(60), false), (.zero, true)] {
      let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
      let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory(), slowAfter: after)
      try await signIn(session)
      session.home.send(.tab(.messages))
      try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
      guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
      engine.stillJoining = true
      session.messages.send(.open(id: mira.id))
      try await until("the page") { session.place == .conversation }
      await session.refresh()
      #expect(session.conversation?.state.content == .loading(slow: slow), "after \(after)")
    }
  }

  @Test func aPhoneIsAddedSendsAndReceivesAndStaysSignedIn() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys)
    let session = try await signedIn(keys, engine: engine)
    guard case .ready(let rows) = session.home.state.rows else { Issue.record("no rows"); return }
    #expect(rows.count == 2)

    session.home.send(.tab(.messages))
    #expect(session.place == .messages)
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { return }
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation }
    let page = try #require(session.conversation)
    page.send(InConversation(page.state.id, .field(.edit(Written("on my way", cursor: 9)))))
    page.send(InConversation(page.state.id, .field(.send(Written("on my way", cursor: 9)))))
    func said() -> [String] {
      guard case .rows(let content) = page.state.content else { return [] }
      return content.rows.compactMap { row in row.message?.body.spans?.compactMap { if case .plain(let text) = $0 { text } else { nil } }.joined() }
    }
    try await until("what was sent") { said().contains("on my way") }
    if case .open(let field) = page.state.field { #expect(field.text.isEmpty && field.writing == 1, "the field is empty again") }
    try await until("Mira's answer") { said().count == 3 }

    await session.background()
    #expect(engine.client == nil, "nothing goes on in the background")
    await session.foreground()
    #expect(engine.client != nil)
    try await until("the page again") { said().count == 3 }

    // A new start: the same keys, no sign-in.
    await session.background()
    let again = self.session(StandIn(keys: keys))
    await again.open()
    try await until("Home at once") { again.place == .home && again.home.state.server != nil }
  }

  /// Gate G11: a call keeps the engine running in the background, and its end there stops it, within the system's background time.
  @Test func aCallKeepsTheEngineInTheBackgroundAndItsEndThereStopsIt() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil), time = CountedTime()
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: RememberedInMemory(), backgroundTime: time)
    try await signIn(session)
    session.callStarted()
    await session.background()
    #expect(engine.client != nil, "the engine runs on while the call lives")
    await session.callEnded()
    #expect(engine.client == nil, "the call over in the background: the engine stops")
    #expect(time.begun == 1 && time.ended == 1, "within the system's background time")
    await session.foreground()
    #expect(engine.client != nil)
    // A call that ends in sight stops nothing.
    session.callStarted()
    await session.callEnded()
    #expect(engine.client != nil && time.begun == 1)
  }

  /// Refreshes asked for while one already waits to start join it: each still ends with the newest, and the engine is read less
  /// often than it was asked (the re-review's M-5).
  @Test func refreshesThatWaitTogetherAreOne() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = try await signedIn(keys, engine: engine)
    let client = try #require(engine.client)
    func homes() -> Int { client.asked.filter { $0 == "home" }.count }
    let before = homes()
    let asks = (0..<3).map { _ in Task { await session.refresh() } }
    for ask in asks { await ask.value }
    #expect(homes() - before < 3, "\(homes() - before) reads for three asks")
    #expect(homes() - before >= 1)
  }

  /// What is unread stays so until its newest message has been shown, not when the conversation opens.
  @Test func aConversationIsReadOnceItsNewestMessageWasShown() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = try await signedIn(keys, engine: engine)
    let page = try await openTheDM(session)
    page.send(InConversation(page.state.id, .back))
    let client = try #require(engine.client)
    try await until("closed") { client.asked.contains("close") }
    #expect(!client.asked.contains("markRead"), "opened, but its newest was never shown")

    let again = try await openTheDM(session)
    again.send(InConversation(again.state.id, .atNewest(isThere: false)))
    #expect(!client.asked.contains("markRead"), "not at the newest")
    again.send(InConversation(again.state.id, .atNewest(isThere: true)))
    func reads() -> Int { client.asked.filter { $0 == "markRead" }.count }
    try await until("read") { reads() == 1 }

    // A new one arrives where the list stands at the newest: read again; one more look at the same newest is not.
    again.send(InConversation(again.state.id, .field(.send(Written("on my way", cursor: 9)))))
    try await until("what was sent") { said(again).contains("on my way") }
    await session.refresh()
    #expect(reads() == 2, "read again")
    await session.refresh()
    #expect(reads() == 2, "the same newest is read once")
  }

  /// The history restore fills Home's card: how far it is while it runs, the finished card for a moment, and its gaps until closed, once.
  @Test func theRestoreShowsOnHomeAsTheDesignHasIt() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = Session(engine: engine, deviceName: "iPhone", days: days, doneShownFor: .zero, remembered: RememberedInMemory())
    try await signIn(session)
    engine.restore = RestoreView(phase: .restoring, done: 2, total: 5, gaps: 0)
    await session.refresh()
    #expect(session.home.state.restored == ScreenModels.Progress(done: 2, total: 5) && !session.home.state.hasGaps)
    engine.restore = RestoreView(phase: .done, done: 0, total: 0, gaps: 0)
    await session.refresh()
    #expect(session.home.state.restored == ScreenModels.Progress(done: 5, total: 5), "all of it, for a moment")
    try await until("the card goes") { session.home.state.restored == nil }

    engine.restore = RestoreView(phase: .done, done: 0, total: 0, gaps: 2)
    await session.refresh()
    #expect(session.home.state.hasGaps && session.home.state.restored == nil)
    session.home.send(.closeHistory)
    #expect(!session.home.state.hasGaps)
    await session.refresh()
    #expect(!session.home.state.hasGaps, "said once")

    engine.restore = RestoreView(phase: .none, done: 0, total: 0, gaps: 0)
    await session.refresh()
    #expect(session.home.state.restored == nil && !session.home.state.hasGaps)
  }

  /// An account without any history backup says so on Home, until closed, once: also after a new start.
  @Test func noBackupIsSaidOnceUntilClosed() async throws {
    let defaults = RememberedInMemory(), keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    engine.restore = RestoreView(phase: .noArchive)
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: defaults)
    try await signIn(session)
    #expect(session.home.state.noArchive && !session.home.state.hasGaps && session.home.state.restored == nil)
    session.home.send(.closeHistory)
    #expect(!session.home.state.noArchive)
    await session.refresh()
    #expect(!session.home.state.noArchive, "said once")
    await session.background()
    let again = Session(engine: engine, deviceName: "iPhone", days: days, remembered: defaults)
    await again.open()
    #expect(!again.home.state.noArchive, "also after a new start")
  }

  /// Once closed, the gaps card stays closed for that instance, also after a new start; another instance says its own.
  @Test func closedGapsStayClosedAfterANewStart() async throws {
    let defaults = RememberedInMemory()
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    engine.restore = RestoreView(phase: .done, gaps: 1)
    let session = Session(engine: engine, deviceName: "iPhone", days: days, remembered: defaults)
    try await signIn(session)
    #expect(session.home.state.hasGaps)
    session.home.send(.closeHistory)
    await session.background()

    let again = Session(engine: engine, deviceName: "iPhone", days: days, remembered: defaults)
    await again.open()
    try await until("Home") { again.place == .home }
    #expect(!again.home.state.hasGaps, "closed before")
    #expect(defaults.keys == ["gapsClosed.\(StandIn.instanceId)"], "the instance alone")
  }

  /// A DM's time says "Yesterday" once the day has turned, without a change from the engine.
  @Test func theDMListIsReadAgainWhenTheDayTurns() async throws {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = try #require(TimeZone(identifier: "UTC"))
    let clock = Clock(Date(timeIntervalSince1970: 1_798_502_340)) // Monday 28 December 2026, 23:59 UTC
    let days = Days(today: "Today", yesterday: "Yesterday", calendar: calendar, now: { clock.now })
    #expect(days.untilTomorrow == .seconds(60))
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil, now: { clock.now })
    let session = self.session(engine)
    try await signIn(session)
    engine.lastDay = .today
    await session.refresh()
    func time() -> String? { if case .ready(let rows) = session.messages.state.rows { rows.first?.time } else { nil } }
    #expect(time() != "Yesterday")
    clock.now += 120
    engine.lastDay = .yesterday
    await session.dayTurned()
    #expect(time() == "Yesterday")
  }

  /// Words the engine refuses come back to the field, also when the engine kept none of them.
  @Test func wordsThatCouldNotBeSentComeBackToTheField() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys, answerAfter: nil)
    let session = try await signedIn(keys, engine: engine)
    let page = try await openTheDM(session)
    engine.refusesSends = true
    page.send(InConversation(page.state.id, .field(.send(Written("on my way", cursor: 9)))))
    func returned() -> [String] { if case .open(let field) = page.state.field { field.returned.map(\.text) } else { [] } }
    try await until("the words again") { returned() == ["on my way"] }
  }

  func said(_ page: Page<ConversationState, InConversation>) -> [String] {
    guard case .rows(let content) = page.state.content else { return [] }
    return content.rows.compactMap { row in row.message?.body.spans?.compactMap { if case .plain(let text) = $0 { text } else { nil } }.joined() }
  }

  func openTheDM(_ session: Session) async throws -> Page<ConversationState, InConversation> {
    session.home.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    guard case .ready(let dms) = session.messages.state.rows, let mira = dms.first else { throw Missing() }
    let before = session.conversation
    session.messages.send(.open(id: mira.id))
    try await until("the conversation") { session.place == .conversation && session.conversation != nil && session.conversation !== before }
    return try #require(session.conversation)
  }

  @Test func aPhoneTakenOffTheAccountShowsNothingOfItAndGoesBackToTheStart() async throws {
    let keys = KeysInMemory(), engine = StandIn(keys: keys)
    let session = try await signedIn(keys, engine: engine)
    session.messages.send(.tab(.messages))
    try await until("the DM") { if case .ready(let dms) = session.messages.state.rows { !dms.isEmpty } else { false } }
    try #require(engine.client).revoke()
    try await until("the start") { session.place == .start }
    #expect(session.home.state.server == nil && session.conversation == nil)
    if case .ready = session.messages.state.rows { Issue.record("the DMs still show") }
    try await until("the client stopped") { engine.client == nil }
  }

  @Test func anAddressWithoutAnInstanceIsSaid() async throws {
    let session = session(StandIn(keys: KeysInMemory()))
    await session.open()
    session.start.send(.editAddress("nothing.example"))
    session.start.send(.connect)
    try await until("refused") { session.start.state.problem == .couldNotConnect && !session.start.state.checking }
    #expect(session.place == .start)
  }

  @Test func aWrongKeyIsSaidAndAddsNothing() async throws {
    let keys = KeysInMemory(), session = session(StandIn(keys: keys))
    await session.open()
    session.start.send(.editAddress(StandIn.address))
    session.start.send(.connect)
    try await until("the sign-in") { session.place == .signIn }
    session.signIn.send(.editName("ada"))
    session.signIn.send(.editPassword(Secret("correct-horse-battery")))
    session.signIn.send(.signIn)
    try await until("the code") { session.place == .code }
    session.code.send(.edit(Secret("000000")))
    session.code.send(.verify)
    try await until("a wrong code") { session.code.state.problem == .wrong }
    session.code.send(.edit(Secret("902715")))
    session.code.send(.verify)
    try await until("the key") { session.place == .addDevice }
    session.addDevice.send(.edit(Secret(String(repeating: "A", count: 52))))
    #expect(session.addDevice.state.isWhole)
    session.addDevice.send(.add)
    try await until("a wrong key") { session.addDevice.state.problem == .wrongKey(wrongGroups: []) }
    #expect(try keys.get(account: "device") == nil)
    #expect(session.place == .addDevice)
  }
}

private struct Missing: Error {}

/// A time that the test moves.
private final class Clock: @unchecked Sendable {
  private let lock = NSLock()
  private var value: Date
  init(_ value: Date) { self.value = value }
  var now: Date {
    get { lock.withLock { value } }
    set { lock.withLock { value = newValue } }
  }
}

/// Goes on once, for whichever comes first: a change, or the end.
private final class Once: @unchecked Sendable {
  private let lock = NSLock()
  private var go: CheckedContinuation<Void, Never>?
  init(_ go: CheckedContinuation<Void, Never>) { self.go = go }
  func resume() { lock.withLock { go.take() }?.resume() }
}

/// The system's background time, counted.
@MainActor final class CountedTime: BackgroundTime {
  var begun = 0, ended = 0
  func begin() -> Int { begun += 1; return begun }
  func end(_ token: Int) { ended += 1 }
}
