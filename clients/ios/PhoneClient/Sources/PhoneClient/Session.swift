import Foundation
import Observation
import ScreenModels

/// One page's model: the state the session gives it, and what it sends back to the session.
@MainActor @Observable public final class Page<State: Equatable & Sendable, Action: Equatable & Sendable>: ScreenModel {
  public var state: State
  @ObservationIgnored var handle: (Action) -> Void = { _ in }

  public init(_ state: State) { self.state = state }

  public func send(_ action: Action) { handle(action) }
}

/// The app from its start: adding this phone to an account, then Home, the messages and a conversation. It calls the engine, and asks the
/// running client again for what it shows whenever it says that something changed. Out of sight the client is stopped.
@MainActor @Observable public final class Session {
  public enum Place: Equatable, Sendable {
    /// Before the engine has said whether this phone has an account.
    case opening
    case start, signIn, code, addDevice, added
    case home, messages
    case conversation
    /// A voice channel before joining it, and the room of the call.
    case voicePreview, room
  }

  public private(set) var place = Place.opening
  public let start = Page<StartState, StartAction>(StartState())
  public let signIn = Page<SignInState, SignInAction>(SignInState(instance: ""))
  public let code = Page<CodeState, CodeAction>(CodeState(instance: "", handle: ""))
  public let addDevice = Page<AddDeviceState, AddDeviceAction>(AddDeviceState(instance: "", handle: ""))
  public let added = Page<AddedState, AddedAction>(AddedState(instance: "", handle: "", deviceName: ""))
  public let home = Page<HomeState, HomeAction>(HomeState(server: nil, rows: .loading))
  public let messages = Page<DmsState, DmsAction>(DmsState(rows: .loading, online: 0))
  public private(set) var conversation: Page<ConversationState, InConversation>?
  public private(set) var preview: Page<VoicePreviewState, PreviewAction>?
  public private(set) var room: Page<RoomState, RoomAction>?
  /// The call as the pages drive it (the app's CallKitController); without one the voice buttons do nothing.
  @ObservationIgnored public weak var phoneCall: (any PhoneCall)?
  /// Where the sound goes (AVAudioSession); without it the speaker, and no Outputs sheet.
  @ObservationIgnored public var routes: (any AudioRoutes)?
  /// Where the voice pages go back to.
  @ObservationIgnored private var belowVoice = Place.home
  /// A call lost while its room was not in sight: Home offers to join it again.
  @ObservationIgnored private var lost: (channelId: String, room: String)?
  /// The room the person left or closed: what the engine still says of it does not open it again.
  @ObservationIgnored private var leftRoom: String?
  /// The person sheet's values of this call, by person: their volume and the mute for this phone alone.
  @ObservationIgnored private var tuned: [String: (volume: Int, mutedForMe: Bool)] = [:]
  /// The dock as the person's presses leave it, until the room shows what those presses ask, or a view comes after the last press
  /// was answered: a second press before then turns the first around, and it never stands in for what the room shows longer.
  @ObservationIgnored private var pressed: (dock: DockState, press: Int, answered: Bool)?
  @ObservationIgnored private var presses = 0
  /// A join was asked for and the engine has not taken it yet: the end it still says is the call before's.
  @ObservationIgnored private var joining = false
  /// The refresh that runs last: the next waits for it.
  @ObservationIgnored private var lastRefresh: Task<Void, Never>?
  /// A refresh asked for that has not begun to read yet: those asked meanwhile are this one.
  @ObservationIgnored private var waitingRefresh: Task<Void, Never>?

  @ObservationIgnored private let engine: any Engine
  @ObservationIgnored private let calls = Calls()
  /// The wait for a passkey, on a queue of its own: the other calls, a cancel among them, are not held up by it.
  @ObservationIgnored private let passkeyWait = Calls()
  /// The instance's passkey page while a passkey is waited for: the app shows it in a sheet over Sign In.
  public private(set) var passkeyPage: URL?
  /// The person closed that sheet, which the page then says.
  @ObservationIgnored private var passkeySheetClosed = false
  @ObservationIgnored private let deviceName: String
  @ObservationIgnored private let days: Days
  @ObservationIgnored private var flow: (any SignInFlow)?
  /// The instance whose client runs, or ran before the app left sight.
  @ObservationIgnored private var instance: InstanceRow?
  @ObservationIgnored private var client: (any PhoneClient)?
  @ObservationIgnored private var changes: Changes?
  /// Where the page goes back to from a conversation.
  @ObservationIgnored private var below = Place.home
  @ObservationIgnored private var returned = 0
  @ObservationIgnored private let doneShownFor: Duration
  /// The restore as it was last read, and whether its gaps were closed: they are said once.
  @ObservationIgnored private var restoring: ScreenModels.Progress?
  @ObservationIgnored private let remembered: any Remembers
  /// The gaps of this instance's restore were closed: said once, also across starts.
  private var gapsClosed: Bool {
    get { instance.map { remembered.bool(forKey: "gapsClosed." + $0.id) } ?? false }
    set { if let instance { remembered.set(newValue, forKey: "gapsClosed." + instance.id) } }
  }
  /// That no history backup was found was closed: said once, also across starts.
  private var noArchiveClosed: Bool {
    get { instance.map { remembered.bool(forKey: "noArchiveClosed." + $0.id) } ?? false }
    set { if let instance { remembered.set(newValue, forKey: "noArchiveClosed." + instance.id) } }
  }
  @ObservationIgnored private var dayTurns: Task<Void, Never>?
  /// Of the conversation that is open: whether its list stands at the newest, and the newest row that was marked read.
  @ObservationIgnored private var atNewest = false
  @ObservationIgnored private var readUpTo: ConversationRow.Key?
  /// What was opened in the messages of the conversation that is open: it stays open as its rows are read again, until it is left.
  @ObservationIgnored private var opened = OpenedParts()
  /// The words each message had when something in it was opened: what was opened stays open only over those words. Kept in memory
  /// for the open conversation only, never written anywhere.
  @ObservationIgnored private var openedOver: [String: MessageBody] = [:]
  /// After how long a page that waits with nothing to show says it takes longer: the design's slow-connection-after.
  @ObservationIgnored private let slowAfter: Duration
  /// Since when the open page has waited with nothing to show.
  @ObservationIgnored private var waitingSince: ContinuousClock.Instant?
  @ObservationIgnored private let opens: @MainActor (URL) -> Void
  /// The system's time to finish a task once the app is out of sight (UIApplication.beginBackgroundTask).
  @ObservationIgnored private let backgroundTime: any BackgroundTime
  /// A voice call lives (CallKitController): the engine runs on in the background.
  @ObservationIgnored private var holdsCall = false
  /// The app is out of sight.
  @ObservationIgnored private var inBackground = false
  @ObservationIgnored private let copies: @MainActor (String) -> Void

  /// `doneShownFor`: how long Home shows a finished restore before the card goes. `remembered`: what stays from one start to the
  /// next, by instance and never of the account's content (for now only that its restore's gaps were closed). `opens`: the system
  /// opens a link's address. `copies`: a text goes to the clipboard, and nowhere else.
  public init(
    engine: any Engine, deviceName: String, days: Days, doneShownFor: Duration = .seconds(5), remembered: any Remembers = UserDefaults.standard,
    opens: @escaping @MainActor (URL) -> Void = { _ in }, copies: @escaping @MainActor (String) -> Void = { _ in },
    slowAfter: Duration = .seconds(5), backgroundTime: any BackgroundTime = NoBackgroundTime()
  ) {
    (self.slowAfter, self.backgroundTime) = (slowAfter, backgroundTime)
    (self.engine, self.deviceName, self.days, self.doneShownFor, self.remembered) = (engine, deviceName, days, doneShownFor, remembered)
    (self.opens, self.copies) = (opens, copies)
    start.handle = { [unowned self] in onStart($0) }
    signIn.handle = { [unowned self] in onSignIn($0) }
    code.handle = { [unowned self] in onCode($0) }
    addDevice.handle = { [unowned self] in onAddDevice($0) }
    added.handle = { [unowned self] in if $0 == .openDilla { place = .home } }
    home.handle = { [unowned self] in onHome($0) }
    messages.handle = { [unowned self] in onMessages($0) }
  }

  /// Opens the account this phone has, or the start.
  public func open() async {
    let engine = engine
    let instances = (try? await calls.run { try engine.instances() }) ?? []
    for instance in instances {
      if await run(instance) == .ready { place = .home; return }
    }
    place = .start
  }

  /// The app is in sight again: the client of before runs again.
  public func foreground() async {
    inBackground = false
    guard client == nil, let instance else { return }
    _ = await run(instance)
  }

  /// The app is out of sight: nothing of the account goes on behind it, and no file of its store stays open. While a voice call
  /// lives the engine runs on, and it stops once the call ends (`callEnded`).
  public func background() async {
    inBackground = true
    guard !holdsCall else { return }
    changes?.stop()
    changes = nil
    dayTurns?.cancel()
    dayTurns = nil
    guard let client else { return }
    self.client = nil
    _ = try? await calls.run { try client.stop() }
  }

  /// Back to the start, with nothing of the account left on any page.
  private func leaveAccount() async {
    // The system's call never outlives the client: the engine ends its call as it stops.
    if phoneCall?.isLive == true { await phoneCall?.engineEnded() }
    (preview, room, lost, leftRoom, tuned, joining) = (nil, nil, nil, nil, [:], false)
    changes?.stop()
    changes = nil
    dayTurns?.cancel()
    dayTurns = nil
    let client = client
    (self.client, instance, conversation, flow) = (nil, nil, nil, nil)
    home.state = HomeState(server: nil, rows: .loading)
    messages.state = DmsState(rows: .loading, online: 0)
    place = .start
    if let client { _ = try? await calls.run { try client.stop() } }
  }

  /// Starts the client of an instance, and keeps it if it has an account there. Answers its phase.
  private func run(_ row: InstanceRow) async -> Phase? {
    let engine = engine
    guard let client = try? await calls.run({ try engine.start(instanceId: row.id) }) else { return nil }
    let phase = await settled(client)
    guard phase == .ready || phase == .loading else {
      _ = try? await calls.run { try client.stop() }
      return phase
    }
    (self.client, instance) = (client, row)
    // A new client has no page open: the one in sight is opened again.
    if let id = conversation?.state.id.id { _ = try? await calls.run { try client.open(conversationId: id) } }
    let changes = Changes(client)
    self.changes = changes
    changes.start { [weak self] in Task { await self?.refresh() } }
    // A DM's day hint is the engine's, worked out from now: read again when the day turns.
    dayTurns?.cancel()
    dayTurns = Task { [weak self] in
      while let wait = self?.days.untilTomorrow, !Task.isCancelled {
        try? await Task.sleep(for: wait + .seconds(1))
        guard !Task.isCancelled else { return }
        await self?.dayTurned()
      }
    }
    await refresh()
    return .ready
  }

  /// The phase once the client has read its store: loading only while it does.
  private func settled(_ client: any PhoneClient) async -> Phase? {
    for _ in 0..<50 {
      guard let status = try? await calls.run({ try client.status() }) else { return nil }
      if status.phase != .loading { return status.phase }
      _ = try? await calls.run { try client.nextChange(waitMs: 100) }
    }
    return .loading
  }

  /// Home's restore card: how far while it runs; all of it for a moment once it is done; its gaps, until closed, once; that there is
  /// no backup at all, until closed, once.
  private func restored(_ restore: RestoreView) -> (ScreenModels.Progress?, Bool, Bool) {
    switch restore.phase {
    case .restoring:
      restoring = ScreenModels.Progress(done: Int(restore.done), total: Int(restore.total))
      return (restoring, false, false)
    // The join pass after the chunks: the card stays until that is done too.
    case .joining:
      let parts = restoring?.total ?? home.state.restored?.total ?? 0
      restoring = ScreenModels.Progress(done: parts, total: parts, joining: Int(restore.joining))
      return (restoring, false, false)
    case .done where restore.gaps > 0:
      restoring = nil
      return (nil, !gapsClosed, false)
    case .noArchive:
      restoring = nil
      return (nil, false, !noArchiveClosed)
    case .done:
      guard let was = restoring else { return (home.state.restored, false, false) }
      restoring = nil
      // After a restart only the joining was seen: there are no parts to name.
      guard was.total > 0 else { return (nil, false, false) }
      let wait = doneShownFor
      Task { [weak self] in
        try? await Task.sleep(for: wait)
        guard let self, self.restoring == nil, self.home.state.restored?.done == was.total else { return }
        self.home.state.restored = nil
      }
      return (ScreenModels.Progress(done: was.total, total: was.total), false, false)
    case .none:
      restoring = nil
      return (nil, false, false)
    }
  }

  /// Whether the open page has waited with nothing to show for longer than `slowAfter`. While it waits and the time has not come,
  /// it looks again once it has.
  private func isSlow(_ view: ConversationView?) -> Bool {
    guard Translate.waits(view) else { waitingSince = nil; return false }
    let now = ContinuousClock.now, since = waitingSince ?? now
    waitingSince = since
    let waited = now - since
    if waited >= slowAfter { return true }
    let left = slowAfter - waited
    Task { [weak self] in
      try? await Task.sleep(for: left)
      await self?.refresh()
    }
    return false
  }

  /// The message of this id on the page, as it is shown.
  private func row(_ id: String, of page: Page<ConversationState, InConversation>) -> MessageRow? {
    guard case .rows(let rows) = page.state.content else { return nil }
    return rows.rows.lazy.compactMap { if case .message(let row) = $0, row.id == id { row } else { nil } }.first
  }

  /// The rows with what was opened in them. A message whose words are no longer those it had when something in it was opened hides
  /// it again, whatever the page showed in between: they may say something else now.
  private func withOpened(_ content: ConversationContent) -> ConversationContent {
    guard case .rows(var rows) = content else { return content }
    for case .message(let message) in rows.rows where openedOver[message.id].map({ $0 != message.words }) ?? false {
      opened.edited(message.id)
      openedOver[message.id] = nil
    }
    rows.rows = rows.rows.map { row in
      guard case .message(var message) = row else { return row }
      message.opened = opened[message.id]
      // A blocked author's words, once the person asked to see them: still with no name.
      if message.opened.blocked, case .blocked(nil) = message.body, let words = message.blockedWords { message.body = .blocked(shown: words) }
      return .message(message)
    }
    return .rows(rows)
  }

  /// The day has turned: what says "today" or "yesterday" is read again.
  public func dayTurned() async { await refresh() }

  /// Asks the client again for all that is shown.
  /// Each change starts one, and they run one after another: an older view never lands after a newer one, though a refresh
  /// may wait on CallKit in between. One asked for while another waits to begin is that one, as it reads after both were asked.
  /// Awaited, it is done when the newest asked for so far is.
  public func refresh() async {
    if let waitingRefresh { return await waitingRefresh.value }
    let before = lastRefresh
    let this = Task { [weak self] in
      await before?.value
      // It reads from now on: what is asked later needs a newer view.
      self?.waitingRefresh = nil
      await self?.refreshNow()
    }
    (lastRefresh, waitingRefresh) = (this, this)
    await this.value
  }

  private func refreshNow() async {
    guard let client, let instance else { return }
    let days = days
    guard let (status, home, dms) = try? await calls.run({ (try client.status(), try client.home(), try client.dms(utcOffsetMinutes: days.utcOffsetMinutes)) }) else { return }
    // The one check for every page: a phone taken off the account, or signed out, shows nothing of it any more.
    if status.phase == .revoked || status.phase == .noAccount { return await leaveAccount() }
    var roomView: RoomView?
    // The press answered before this read: only a view read after the answer is the engine's answer, and drops it.
    let answered = pressed.flatMap { $0.answered ? $0.press : nil }
    if let voice { roomView = (try? await calls.run { voice.voiceRoom() }) ?? nil }
    let callBar = roomView.flatMap(Translate.callBar)
    var next = Translate.home(home, status: status, instance: instance.host)
    next.sheet = self.home.state.sheet
    next.callBar = callBar
    next.callLost = callBar == nil ? lost.map { CallLost(room: $0.room, dropped: true) } : nil
    (next.restored, next.hasGaps, next.noArchive) = restored(status.restore)
    self.home.state = next
    var list = Translate.dms(dms, status: status, instance: instance.host, days: days)
    list.sheet = messages.state.sheet
    list.callBar = callBar
    messages.state = list
    await showRoom(roomView, on: instance.host, answered: answered)
    if let preview, place == .voicePreview { await reload(preview) }
    conversation?.state.callBar = callBar
    if let page = conversation {
      let id = page.state.id.id, offset = days.utcOffsetMinutes
      let view = try? await calls.run { try client.conversation(conversationId: id, utcOffsetMinutes: offset) }
      guard conversation === page else { return }
      page.state.content = withOpened(Translate.content(view ?? nil, instance: instance.host, days: days, slow: isSlow(view ?? nil)))
      page.state.field = Translate.field(view ?? nil, now: page.state.field)
      page.state.connection = Translate.connection(status)
      await markReadIfNewest(page)
    }
  }

  // MARK: Adding this phone

  private func onStart(_ action: StartAction) {
    switch action {
    case .editAddress(let address): (start.state.address, start.state.problem) = (address, nil)
    case .connect:
      let typed = start.state.address.trimmingCharacters(in: .whitespaces)
      // The engine takes a whole address: a host typed alone is one over HTTPS.
      let (engine, address) = (engine, typed.contains("://") ? typed : "https://" + typed)
      guard !address.isEmpty, !start.state.checking else { return }
      start.state.checking = true
      Task {
        do {
          let flow = try await calls.run { try engine.signIn(address: address) }
          self.flow = flow
          start.state.checking = false
          signIn.state = SignInState(instance: Translate.shown(flow.address()))
          place = .signIn
        } catch {
          (start.state.checking, start.state.problem) = (false, .couldNotConnect)
        }
      }
    default: break
    }
  }

  static func problem(_ error: Error) -> SignInProblem {
    guard let error = error as? EngineError else { return .connectionDropped }
    switch error.code {
    case EngineError.unauthenticated: return .wrongPassword
    case EngineError.rateLimited: return .tooManyTries(seconds: Int(error.seconds ?? 0))
    default: return .connectionDropped
    }
  }

  private func onSignIn(_ action: SignInAction) {
    switch action {
    case .editName(let name): (signIn.state.name, signIn.state.problem) = (name, nil)
    case .editPassword(let password): (signIn.state.password, signIn.state.problem) = (password, nil)
    case .back, .backToInstances: leaveFlow()
    case .signIn:
      guard let flow, !signIn.state.busy else { return }
      let (name, password) = (signIn.state.name, signIn.state.password.text)
      signIn.state.busy = true
      Task {
        do {
          let owed = try await calls.run { try flow.login(username: name, password: password) }
          signIn.state.busy = false
          switch owed {
          case .code: code.state = CodeState(instance: Translate.shown(flow.address()), handle: name); place = .code
          case .nothing: toKey(flow)
          case .passkey: usePasskey(flow)
          }
        } catch {
          (signIn.state.busy, signIn.state.problem) = (false, Self.problem(error))
        }
      }
    case .usePasskey:
      guard let flow, !signIn.state.busy, passkeyPage == nil else { return }
      usePasskey(flow)
    case .cancelPasskey:
      passkeySheetClosed = false
      flow?.cancelPasskey()
    default: break
    }
  }

  /// The sheet of the passkey page was closed by hand: the wait ends, and the page says the passkey was not used.
  public func passkeyPageClosed() {
    guard passkeyPage != nil else { return }
    passkeySheetClosed = true
    flow?.cancelPasskey()
  }

  /// A passkey on the instance's page, in a sheet; its answer closes the sheet and goes on as a code would.
  private func usePasskey(_ flow: any SignInFlow) {
    (signIn.state.problem, signIn.state.busy, passkeySheetClosed) = (nil, true, false)
    Task {
      do {
        let page = try await calls.run { try flow.passkeyPage() }
        guard let url = Self.passkeyPage(page, of: flow.address()) else {
          flow.cancelPasskey()
          throw EngineError("E_NO_PASSKEY_PAGE")
        }
        (signIn.state.busy, signIn.state.passkey, passkeyPage) = (false, .waiting, url)
        let owed = try await passkeyWait.run { try flow.passkeyResult() }
        (passkeyPage, signIn.state.passkey) = (nil, .offered)
        switch owed {
        case .code: code.state = CodeState(instance: Translate.shown(flow.address()), handle: signIn.state.name); place = .code
        case .nothing: toKey(flow)
        case .passkey: signIn.state.problem = .connectionDropped
        }
      } catch {
        (passkeyPage, signIn.state.passkey, signIn.state.busy) = (nil, .offered, false)
        signIn.state.problem = Self.passkeyProblem(error, closed: passkeySheetClosed)
      }
    }
  }

  /// The instance's own passkey page, or nil: https on the instance's host and port, a path under /desktop-auth/ with nothing that
  /// leads out of it, no query, fragment or credentials. Plain http only on this computer, and only in a debug build.
  static func passkeyPage(_ page: String, of instance: String) -> URL? {
    guard let url = URLComponents(string: page), let home = URLComponents(string: instance), let host = url.host?.lowercased(),
      host == home.host?.lowercased(), url.port == home.port, url.user == nil, url.password == nil, url.query == nil,
      url.fragment == nil, url.path.hasPrefix("/desktop-auth/"), !url.path.split(separator: "/").contains(where: { $0 == ".." || $0 == "." }),
      !url.percentEncodedPath.contains("%")
    else { return nil }
    #if DEBUG
      let loopback = ["localhost", "127.0.0.1", "[::1]", "::1"].contains(host)
      guard url.scheme == "https" || (url.scheme == "http" && loopback && home.scheme == "http") else { return nil }
    #else
      guard url.scheme == "https" else { return nil }
    #endif
    return url.url
  }

  static func passkeyProblem(_ error: Error, closed: Bool) -> SignInProblem? {
    switch (error as? EngineError)?.code {
    case EngineError.passkeyCancelled: closed ? .passkeyClosed : nil
    case EngineError.passkeyUnknown: .passkeyUnknown
    case EngineError.passkeyOtherAccount: .passkeyOfAnotherAccount
    default: problem(error)
    }
  }

  private func leaveFlow() {
    flow?.cancelPasskey()
    passkeyPage = nil
    if let flow { Task { try? await calls.run { flow.end() } } }
    flow = nil
    place = .start
  }

  private func toKey(_ flow: any SignInFlow) {
    addDevice.state = AddDeviceState(instance: Translate.shown(flow.address()), handle: signIn.state.name)
    place = .addDevice
  }

  private func onCode(_ action: CodeAction) {
    switch action {
    case .edit(let typed): (code.state.code, code.state.problem) = (typed, nil)
    case .back: place = .signIn
    case .verify:
      guard let flow, !code.state.busy else { return }
      let typed = String(code.state.code.text.filter(\.isNumber))
      code.state.busy = true
      Task {
        do {
          try await calls.run { try flow.code(code: typed) }
          code.state.busy = false
          toKey(flow)
        } catch let error as EngineError where error.code == EngineError.noAssertion {
          code.state.busy = false
          place = .signIn
        } catch let error as EngineError {
          code.state.busy = false
          code.state.problem = switch error.code {
          case EngineError.unauthenticated: .wrong
          case EngineError.rateLimited: .tooManyTries(seconds: Int(error.seconds ?? 0))
          default: .connectionDropped
          }
        } catch {
          (code.state.busy, code.state.problem) = (false, .connectionDropped)
        }
      }
    default: break
    }
  }

  static func problem(ofKey error: EngineError) -> KeyProblem {
    switch error.code {
    case EngineError.keyLength: .tooShort
    case EngineError.recoveryKey: .wrongKey(wrongGroups: [])
    case EngineError.forbidden: .tooManyDevices
    case EngineError.signInExpired: .signInRanOut
    case EngineError.rateLimited: .tooManyTries(seconds: error.seconds.map(Int.init))
    default: .connectionDropped
    }
  }

  private func onAddDevice(_ action: AddDeviceAction) {
    switch action {
    case .edit(let key): addDevice.state = addDevice.state.with(key)
    case .back: place = .code
    case .backToInstances, .signInAgain: leaveFlow()
    case .add:
      guard let flow, addDevice.state.takes(.add) else { return }
      let (key, engine) = (addDevice.state.key.text, engine)
      addDevice.state.adding = true
      Task {
        do {
          _ = try await calls.run { try flow.addDevice(recoveryKey: key) }
          await added(flow)
        } catch let error as EngineError where error.mayHaveArrived {
          // The phone may be a device of the account already: its client says so.
          let row = InstanceRow(id: flow.instanceId(), address: flow.address(), host: flow.address())
          let rows = (try? await calls.run { try engine.instances() }) ?? []
          if await run(rows.first { $0.id == row.id } ?? row) == .ready { await added(flow) } else {
            (addDevice.state.adding, addDevice.state.problem, addDevice.state.mayHaveArrived) = (false, .connectionDropped, true)
          }
        } catch let error as EngineError {
          (addDevice.state.adding, addDevice.state.problem) = (false, Self.problem(ofKey: error))
        } catch {
          (addDevice.state.adding, addDevice.state.problem) = (false, .connectionDropped)
        }
      }
    default: break
    }
  }

  private func added(_ flow: any SignInFlow) async {
    let engine = engine
    // The sign-in holds its instance until it ends: no start before that (E_RUNNING).
    _ = try? await calls.run { flow.end() }
    if client == nil {
      let rows = (try? await calls.run { try engine.instances() }) ?? []
      if let row = rows.first(where: { $0.id == flow.instanceId() }) { _ = await run(row) }
    }
    addDevice.state.adding = false
    added.state = AddedState(instance: Translate.shown(flow.address()), handle: signIn.state.name, deviceName: deviceName)
    self.flow = nil
    place = .added
  }

  // MARK: Home and the messages

  private func onHome(_ action: HomeAction) {
    switch action {
    case .openChannel(let id): open(id.id, from: .home)
    case .openVoice(let id): openVoice(id.id)
    case .openCall: openCall()
    case .toggleMute: if let room { onRoom(room, .mic) }
    case .leaveCall: leaveCall()
    case .rejoin:
      guard let lost else { return }
      join(lost.channelId)
    case .tab(let tab): if tab == .messages { place = .messages }
    case .closeSheet: home.state.sheet = nil
    case .closeHistory:
      if home.state.hasGaps { gapsClosed = true }
      if home.state.noArchive { noArchiveClosed = true }
      (home.state.hasGaps, home.state.noArchive) = (false, false)
    default: break
    }
  }

  private func onMessages(_ action: DmsAction) {
    switch action {
    case .open(let id): open(id.id, from: .messages)
    case .openCall: openCall()
    case .toggleMute: if let room { onRoom(room, .mic) }
    case .leaveCall: leaveCall()
    case .tab(let tab): if tab == .home { place = .home }
    case .closeSheet: messages.state.sheet = nil
    case .tryAgain: Task { await refresh() }
    default: break
    }
  }

  // MARK: A conversation

  private func open(_ id: String, from: Place) {
    guard let client, let instance else { return }
    below = from
    let (days, offset) = (days, days.utcOffsetMinutes)
    Task {
      // Opening may fail (a phone waiting to be let back in, a timeout): the page says so, and only reading it shows that.
      let view = try? await calls.run { () -> ConversationView? in
        try? client.open(conversationId: id)
        return try client.conversation(conversationId: id, utcOffsetMinutes: offset)
      }
      guard let view = view ?? nil else { return }
      let page = Page<ConversationState, InConversation>(ConversationState(
        id: RemoteId(Translate.host(instance.host), view.id), place: Translate.place(view, instance: instance.host), content: Translate.content(view, instance: instance.host, days: days),
        field: Translate.field(view, now: .open(OpenField(place: Translate.fieldPlace(view))))))
      page.handle = { [weak self, unowned page] in self?.onConversation(page, $0) }
      (atNewest, readUpTo, opened, openedOver, waitingSince) = (false, nil, OpenedParts(), [:], nil)
      if Translate.waits(view) { page.state.content = Translate.content(view, instance: instance.host, days: days, slow: isSlow(view)) }
      conversation = page
      // It is read once its newest message was shown (`atNewest`), not when it opens.
      place = .conversation
    }
  }

  /// Read once the newest message was shown: when the list stands at its newest, and each time a new one arrives there (SURFACE.md).
  private func markReadIfNewest(_ page: Page<ConversationState, InConversation>) async {
    guard atNewest, let client, case .rows(let content) = page.state.content, let newest = content.rows.last(where: { $0.message != nil })?.id, newest != readUpTo else { return }
    readUpTo = newest
    let id = page.state.id.id
    _ = try? await calls.run { try client.markRead(conversationId: id) }
  }

  private func onConversation(_ page: Page<ConversationState, InConversation>, _ action: InConversation) {
    guard action.id == page.state.id, let client else { return }
    let id = page.state.id.id
    switch action.action {
    case .back:
      place = below
      conversation = nil
      Task { _ = try? await calls.run { try client.close(conversationId: id) } }
    case .loadOlder: Task { _ = try? await calls.run { try client.loadEarlier(conversationId: id) } }
    case .openCall: openCall()
    case .toggleMute: if let room { onRoom(room, .mic) }
    case .leaveCall: leaveCall()
    case .atNewest(let isThere):
      atNewest = isThere
      Task { await markReadIfNewest(page) }
    case .tryAgain:
      Task {
        _ = try? await calls.run { try client.open(conversationId: id) }
        await refresh()
      }
    case .field(let field):
      guard case .open(var open) = page.state.field else { return }
      switch field {
      case .edit(let written): open.text = written.text
      case .send(let written):
        let text = written.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        // A new number: the field takes the empty text, and the words are the engine's now. What it refuses comes back.
        (open.text, open.writing) = ("", open.writing + 1)
        Task {
          do { _ = try await calls.run { try client.send(conversationId: id, text: text, replyTo: nil) } } catch {
            // What the engine kept comes back; if it kept nothing, the words as they were typed.
            let back = ((try? await calls.run { try client.takeBack(conversationId: id) }) ?? nil) ?? written.text
            guard conversation === page, case .open(var field) = page.state.field else { return }
            returned += 1
            field.returned.append(Returned(returned, back))
            page.state.field = .open(field)
          }
        }
      default: break
      }
      page.state.field = .open(open)
    case .act(let messageId, let does):
      switch does {
      // Only an address that the link check let through opens: https, http or mailto.
      case .openLink(let link): if let url = URL(string: link.address) { opens(url) }
      case .showHidden, .showBlocked, .showReactions:
        guard let message = row(messageId, of: page) else { return }
        if let was = openedOver[message.id], was != message.words { opened.edited(message.id) }
        openedOver[message.id] = message.words
        opened.take(does, of: message)
        page.state.content = withOpened(page.state.content)
      case .act(.copyText):
        // What the engine's copyText gives, as on Android: the spoilers the person opened in it by their numbers, the rest hidden.
        guard let shown = row(messageId, of: page), !shown.body.isBlockedAndShut else { return }
        let (offset, host, places) = (days.utcOffsetMinutes, instance?.host ?? "", opened[messageId].hidden)
        Task {
          let text = try? await calls.run { () -> String? in
            let view = try client.conversation(conversationId: id, utcOffsetMinutes: offset)
            let message = view?.rows.lazy.compactMap { if case .message(let m) = $0, m.key == messageId { m } else { nil } }.first
            let numbers = message.map { Translate.spoilerNumbers($0.body, on: host) } ?? [:]
            return try client.copyText(conversationId: id, key: messageId, revealedSpoilers: places.compactMap { numbers[$0] }.map(UInt32.init).sorted())
          }
          if let text = text ?? nil, !text.isEmpty { copies(text) }
        }
      case .copyCode(let at):
        guard let message = row(messageId, of: page), let spans = message.body.spans, spans.indices.contains(at), case .code(let code) = spans[at]
        else { return }
        copies(code)
      default: break
      }
    default: break
    }
  }
}

// MARK: Voice

extension Session {
  /// Before joining: what the engine has of the channel, which sends nothing. The room of the call in it opens instead.
  private func openVoice(_ channelId: String) {
    guard let voice, let instance else { return }
    belowVoice = place
    if let room, room.state.id.id == channelId, room.state.end == nil { place = .room; return }
    let host = instance.host
    Task {
      guard let view = try? await calls.run({ try voice.voicePreview(channelId: channelId) }) else { return }
      let page = Page<VoicePreviewState, PreviewAction>(Translate.preview(view, on: host))
      page.handle = { [weak self, unowned page] in self?.onPreview(page, $0) }
      preview = page
      place = .voicePreview
    }
  }

  /// The preview read again; a join under way stays so until the room comes.
  private func reload(_ page: Page<VoicePreviewState, PreviewAction>) async {
    guard let voice, let instance else { return }
    let channelId = page.state.id.id
    guard let view = try? await calls.run({ try voice.voicePreview(channelId: channelId) }), preview === page else { return }
    let next = Translate.preview(view, on: instance.host)
    let joining = page.state.door == .joining && phoneCall?.isLive == true && next.door.isOpen
    page.state = joining ? VoicePreviewState(id: next.id, room: next.room, server: next.server, people: next.people, door: .joining) : next
  }

  private func onPreview(_ page: Page<VoicePreviewState, PreviewAction>, _ action: PreviewAction) {
    switch action {
    case .back:
      place = belowVoice
      preview = nil
    case .join:
      guard page.state.door.isOpen else { return }
      let was = page.state
      page.state = VoicePreviewState(id: was.id, room: was.room, server: was.server, people: was.people, door: .joining)
      join(page.state.id.id)
    case .tryAgain: Task { await reload(page) }
    default: break
    }
  }

  private func join(_ channelId: String) {
    (leftRoom, lost, home.state.callLost, joining) = (nil, nil, nil, true)
    Task {
      await phoneCall?.join(channelId: channelId)
      await refresh()
    }
  }

  private func openCall() {
    guard room != nil else { return }
    belowVoice = place
    place = .room
  }

  /// Leave: the room goes at once, and the call with it.
  private func leaveCall() {
    pressed = nil
    if let room { leftRoom = room.state.id.id }
    room = nil
    if place == .room { place = belowVoice }
    Task { await phoneCall?.leave() }
  }

  /// The room as the engine has it now, with the phone's route. Its end tells the system's call; while it lives, the system's mute
  /// shows the engine's.
  private func showRoom(_ view: RoomView?, on host: String, answered: Int?) async {
    guard let view else {
      // No call: a room still live goes; one that ended stays until it is closed.
      if let room, room.state.end == nil {
        self.room = nil
        if place == .room { place = belowVoice }
      }
      return
    }
    guard view.channelId != leftRoom else { return }
    if view.end == nil { joining = false } else if joining { return }
    let output = routes?.current ?? .speaker
    if let room, room.state.id.id == view.channelId {
      room.state = Translate.room(view, on: host, output: output, sheet: room.state.sheet)
      // What the switches ask, compared, not the fields: the engine shows a deafened person muted.
      let shown = room.state.dock
      if let pressed, pressed.press == answered || pressed.dock.micPress == shown.micPress && pressed.dock.headsetPress == shown.headsetPress
        || shown.micPress == nil && shown.headsetPress == nil
      {
        self.pressed = nil
      } else if let pressed {
        // Not taken yet: the room draws what the press asked, so a second tap sees it.
        (room.state.dock.mic, room.state.dock.deafened) = (pressed.dock.mic, pressed.dock.deafened)
      }
    } else {
      pressed = nil
      let page = Page<RoomState, RoomAction>(Translate.room(view, on: host, output: output))
      page.handle = { [weak self, unowned page] in self?.onRoom(page, $0) }
      (room, tuned) = (page, [:])
    }
    if place == .voicePreview, preview?.state.id.id == view.channelId {
      place = .room
      preview = nil
    }
    if let end = view.end {
      if end == .lost, place != .room {
        lost = (view.channelId, view.room)
        home.state.callLost = CallLost(room: view.room, dropped: true)
      }
      if phoneCall?.isLive == true { await phoneCall?.engineEnded() }
    } else {
      await phoneCall?.engineMuted(Translate.systemMuted(view.dock))
    }
  }

  /// A press of the dock's, kept until the room shows it, and drawn at once: its number.
  private func pressing(_ dock: DockState, on page: Page<RoomState, RoomAction>) -> Int {
    presses += 1
    pressed = (dock, presses, false)
    (page.state.dock.mic, page.state.dock.deafened) = (dock.mic, dock.deafened)
    return presses
  }

  /// The call has taken the press: the next view the room reads is the engine's answer, and the press is not kept past it. The room
  /// is read now, as a refused press changes nothing the engine would tell.
  private func answered(_ press: Int) {
    guard pressed?.press == press else { return }
    pressed?.answered = true
    Task { await refresh() }
  }

  private func onRoom(_ page: Page<RoomState, RoomAction>, _ action: RoomAction) {
    let channelId = page.state.id.id
    switch action {
    case .back: place = belowVoice
    case .mic, .magicTap:
      // Only the person's own switch: no microphone, or a moderator's mute or deafen, is not theirs to open (DockState.micPress).
      guard page.state.end == nil, page.state.dock.micPress != nil, var dock = pressed?.dock ?? Optional(page.state.dock), let muted = dock.micPress
      else { return }
      (dock.mic, dock.deafened) = (muted ? .muted : .on, muted && dock.deafened)
      let press = pressing(dock, on: page)
      Task {
        await phoneCall?.setMuted(muted)
        answered(press)
      }
    case .deafen:
      guard page.state.end == nil, page.state.dock.headsetPress != nil, var dock = pressed?.dock ?? Optional(page.state.dock), let on = dock.headsetPress
      else { return }
      dock.deafened = on
      let press = pressing(dock, on: page)
      Task {
        await phoneCall?.setDeafened(on)
        answered(press)
      }
    case .leave: leaveCall()
    case .outputs: if let routes { page.state.sheet = .outputs(routes.outputs()) }
    case .pickOutput(let id):
      routes?.choose(id)
      page.state.sheet = nil
      if let routes { page.state.dock.output = routes.current }
    case .moreOutputs:
      guard let routes else { return }
      // A picker that will not open leaves the sheet, without the way that did nothing.
      if routes.more() { page.state.sheet = nil } else { page.state.sheet = .outputs(OutputState(outputs: routes.outputs().outputs, more: false)) }
    case .openPerson(let id):
      guard let person = page.state.drawn.first(where: { $0.id == id }) else { return }
      let mine = tuned[id.id] ?? (100, false)
      page.state.sheet = .personMenu(person: person, volume: mine.volume, mutedForMe: mine.mutedForMe)
    case .volume(let id, let percent):
      let percent = min(max(percent, 0), 200)
      tuned[id.id, default: (100, false)].volume = percent
      if case .personMenu(let person, _, let muted) = page.state.sheet { page.state.sheet = .personMenu(person: person, volume: percent, mutedForMe: muted) }
      guard let voice else { return }
      let personId = id.id
      Task { _ = try? await calls.run { try voice.voicePersonVolume(personId: personId, percent: UInt32(percent)) } }
    case .muteForMe(let id, let on):
      tuned[id.id, default: (100, false)].mutedForMe = on
      if case .personMenu(let person, let volume, _) = page.state.sheet { page.state.sheet = .personMenu(person: person, volume: volume, mutedForMe: on) }
      guard let voice else { return }
      let personId = id.id
      Task { _ = try? await calls.run { try voice.voiceMuteForMe(personId: personId, on: on) } }
    case .closeSheet: page.state.sheet = nil
    case .rejoin, .moveBack: join(channelId)
    case .close:
      leftRoom = channelId
      room = nil
      place = belowVoice
    // The system's settings of this app, where the microphone is allowed.
    case .openSettings: if let settings = URL(string: "app-settings:") { opens(settings) }
    default: break
    }
  }

  /// The route changed (AVAudioSession): the dock and an open Outputs sheet show the new one.
  public func routesChanged() {
    guard let room, let routes else { return }
    room.state.dock.output = routes.current
    if case .outputs = room.state.sheet { room.state.sheet = .outputs(routes.outputs()) }
  }
}

/// A voice call keeps the engine running in the background; its end there stops it, within the time the system gives for that.
extension Session: CallLife {
  public func callStarted() { holdsCall = true }

  public func callEnded() async {
    holdsCall = false
    joining = false
    if let preview, place == .voicePreview { await reload(preview) }
    guard inBackground else { return }
    let token = backgroundTime.begin()
    await background()
    backgroundTime.end(token)
  }

  /// The running client's voice calls, nil without a client or where it has none.
  public var voice: (any VoiceCalls)? { client as? any VoiceCalls }
}

/// The time the system gives the app to finish once it is out of sight.
@MainActor public protocol BackgroundTime {
  func begin() -> Int
  func end(_ token: Int)
}

/// No such time asked for: tests, and where a stop does not need it.
public struct NoBackgroundTime: BackgroundTime {
  public init() {}
  public func begin() -> Int { 0 }
  public func end(_ token: Int) {}
}
