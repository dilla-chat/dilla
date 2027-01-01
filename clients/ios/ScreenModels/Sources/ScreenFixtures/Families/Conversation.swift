import ScreenModels

// The conversation, and what is written there.
extension Fixtures {
  /// The board shows the phone on its side.
  public static let sideways: Set<String> = ["48-1.2"]

  static let conversation: [Fixture] = [
    page("Channel:call=none", channel),
    page("R5-C-markdown-l", general([today] + markdown.map { .message($0) })),
    // The same page at the smallest text: what -l shows.
    page("R5-C-markdown-xs", general([today] + markdown.map { .message($0) })),
    page("R5-A-own-messages-l", samDm(saturday + [answer])),
    page("R5-A-own-messages-xs", samDm(saturday + [answer])),
    page("R5-A-own-messages-no-colour", samDm(saturday + [answer])),
    page("R5-B-top-of-a-conversation-l", samDm(bridgeKey + saturday)),
    page("R5-B-top-of-a-conversation-xs", samDm(bridgeKey + saturday)),
    page("R5-1-conversation-dark-l", general(whoWroteWhat)),
    page("R5-1-conversation-dark-xs", general(whoWroteWhat)),
    page("R5-1-conversation-dark-xxxl", general(whoWroteWhat)),
    page("R5-1-conversation-hc-l", general(whoWroteWhat)),
    page("R5-1-conversation-hc-xs", general(whoWroteWhat)),
    page("R5-1-conversation-hc-xxxl", general(whoWroteWhat)),
    page("R5-1-direct-conversation", dm(mira, "@\(mira.handle) · online", direct)),
    // The board Channel's conversation in round 5's rail, with five members and your message waiting for the connection.
    page("R5-1-channel-all-parts", with(general([today] + said(
      message("raid", bjorn, "19:52", text(Cast.Messages.raidTonight), reactions: [Reaction(.sign("👍", name: Cast.Reactions.thumbsUp), count: 3, yours: true), Reaction(.sign("🎉", name: Cast.Reactions.party), count: 1)]), shields)
      + [.new] + said(theMap, packed, message("bridge", ada, "20:15", text(Cast.Messages.atTheBridge), marks: [.waitingForConnection], actions: unsent)))) {
      $0.typing = .one(name: Cast.bjorn.name)
    }),
    page("R5-1-group-measured", general(measured)),
    page("R5-2-reply-quotes", with(general(quotes)) {
      $0.field = .open(OpenField(text: Cast.Messages.shields, place: .channel(Cast.Channels.general), reply: .to(author: Cast.bjorn.name, quote(Cast.Messages.raidQuestion))))
    }),
    page("R5-3-refused", general(.failed(.refused))),
    page("41-4.3", with(general(.waitsForUpdate(instance: Cast.midgard.host, old: .instance))) { $0.field = .closed(.waitsForUpdate) }),
    page("States-41-4:old=app", with(general(.waitsForUpdate(instance: Cast.midgard.host, old: .app))) { $0.field = .closed(.waitsForUpdate) }),
    page("R5-3-did-not-pass", general(.failed(.didNotPass))),
    page("R5-3-could-not-be-loaded", general(.failed(.couldNotLoad(canTryAgain: true)))),
    page("R5-3-waiting-to-be-let-back-in", with(general([])) { $0.field = .closed(.waitsToBeLetIn) }),
    page("Channel:call=voice", with(channel) { $0.callBar = CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected) }),
    page("Channel:messageType=mono", channel),
    page("DM:start=none", miraDm),
    page("DM:start=attach", with(miraDm) { $0.sheet = .attach() }),
    page("E-1.3", with(dm(mira, "@\(mira.handle) · online", [today] + said(retry))) { $0.sheet = .pickEmoji(id: "retry", emojiOfTheServer) }),
    page("E-2.1", with(asked) {
      $0.field = .open(OpenField(text: Cast.Messages.hereTheyAre, place: .dm(Cast.mira.name), files: [
        .upload(id: "map", name: Cast.Files.map, picture: PictureRef(id: Cast.Files.map), .uploading(Progress(done: 3, total: 5)), details: .removed),
        .upload(id: "sunset", name: Cast.Files.sunset, picture: PictureRef(id: "sunset"), .failed(code: Cast.Technical.otherError), details: .removed),
        .upload(id: "video", name: Cast.Files.tooLarge, picture: nil, .tooLarge(), details: .notKnownYet),
      ]))
    }),
    page("E-2.2", with(asked) { $0.sheet = .tooLarge(file: "video", name: Cast.Files.tooLarge, size: "212 MB", smaller: "18 MB") }),
    page("E-2.3", with(asked) { $0.sheet = .attach() }),
    page("44-2.1", with(asked) { $0.sheet = .attach(cameraIsOpen: false) }),
    page("41-1.1", with(dm(Person(Cast.mira, .offline), "@\(Cast.mira.handle)", [today] + said(retry, standup, outbox, sendMap, message("found", ada, "20:14", text(Cast.Messages.foundIt), marks: [.waitingForConnection], actions: unsent)))) { $0.connection = .offline }),
    page("41-1.2", waiting),
    page("41-2.1", with(general(.loading(slow: true))) { $0.connection = .connecting(node: Cast.Technical.node) }),
    page("41-2.2", general([today] + said(raid, shields) + [.new] + said(shortMap))),
    page("48-1.2", general([today] + said(raid, shields, message("list", mira, "20:11", text(Cast.Messages.packingList))))),
    page("410-1.2", general(said(message("short", bjorn, "19:52", text(Cast.Messages.raidQuestion)), shields, shortMap))),
    page("414-1.1", inContrast),
    page("414-1.2", inContrast),
    page("D-1.1", general([.beginning, monday] + said(message("first", mira, "18:02", text(Cast.Messages.first))) + [today] + said(raid, shields))),
    page("D-1.2", waiting),
    page("D-2.1", general([])),
    page("D-2.2", longAgo(.loading)),
    page("D-3.1", general([today] + said(
      message("thursday", mira, "19:40", text(Cast.Messages.thursdayWorks), marks: [.edited]),
      message("rota", lin, "19:41", text(Cast.Messages.rotaIsUp), marks: [.pinned]),
      message("deleted", mira, "19:45", .deleted, actions: []),
      message("then", bjorn, "19:52", text(Cast.Messages.thursdayItIs), replyTo: .to(author: Cast.mira.name, quote(Cast.Messages.thursdayWorks))),
      message("agreed", lin, "19:53", text(Cast.Messages.agreed), replyTo: .deleted),
      message("planning", ada, "20:02", .text([.plain("the rota is in "), .channelLink(id: idOf("planning"), name: Cast.Channels.planning)]), marks: [.waitingForConnection], actions: unsent),
      message("rope", ada, "20:03", text(Cast.Messages.bringTheRope), marks: [.notSent], actions: unsent),
      message("there", ada, "20:04", text(Cast.Messages.seeYouThere), marks: [.sending], actions: unsent)))),
    page("D-6.1", with(general([today] + said(
      message("bridge-page", mira, "20:11", .text([.link(link(Cast.Links.map))]), preview: LinkPreview(link: link(Cast.Links.map), title: Cast.Links.mapTitle, text: Cast.Links.mapText, picture: PictureRef(id: Cast.Files.map))),
      message("guide", lin, "20:13", .text([.link(link(Cast.Links.guide))]), preview: LinkPreview(link: link(Cast.Links.guide), title: Cast.Links.guideTitle, text: Cast.Links.guideText))))) {
        $0.field = .open(OpenField(text: Cast.Drafts.shop, place: .channel(Cast.Channels.general), fetchesPreview: true))
      }),
    page("Open-1.1", with(general([today] + said(raid, shields, list))) { $0.typing = .one(name: Cast.bjorn.name) }),
    page("Open-1.2", with(longAgo(.none)) { $0.typing = .many }),
    page("Open-1.3", general(.rows(ConversationRows([], joinedLater: false)))),
    page("Open-1.4", with(miraDm) { $0.content = .rows(ConversationRows([], joinedLater: false)) }),
    page("Open-1.5", general(.loading(slow: false))),
    page("Open-1.6", longAgo(.failed)),
    page("Open-1.7", with(dm(mira, "@\(mira.handle)", [today] + said(message("send", mira, "20:12", text(Cast.Messages.sendTheMap)), message("here", ada, "20:14", text(Cast.Messages.hereItIs), marks: [.waitingForConnection], actions: unsent),
      message("route", ada, "20:15", text(Cast.Messages.routeForThursday), marks: [.waitingForConnection], actions: unsent)))) { $0.connection = .offline }),
    page("Open-1.8", with(inChannel(Cast.Channels.announcements, .rows(ConversationRows([today] + said(message("moved", lin, "18:30", text(Cast.Messages.raidMoved)), message("torches", lin, "18:31", text(Cast.Messages.bringTorches))))))) {
      $0.field = .closed(.onlySomeMayPost(channel: Cast.Channels.announcements))
    }),
    page("Open-1.9", with(general([today] + said(raid, shields, list))) { $0.field = .closed(.timedOut(until: "21:30")) }),
    page("Open-1.10", with(dm(mira, "@\(mira.handle) · online", [.day(id: "saturday", day: Cast.days[2])] + said(message("side", mira, "19:58", text(Cast.Messages.otherSide)), message("care", ada, "20:02", text(Cast.Messages.takeCare))))) {
      $0.field = .closed(.hasLeft(name: Cast.mira.name))
    }),
    page("Open-1.11", with(general([monday] + said(key, chest))) { $0.field = .closed(.waitsToBeLetIn) }),
    page("Open-3.1", inChannel(Cast.Channels.longName, .rows(ConversationRows(said(message("sunset", lin, "20:21", text(Cast.Messages.bridgeAtSunset)), message("view", ada, "20:24", text(Cast.Messages.whatAView))))))),
    page("I-3.2", with(loot) { $0.news = News(id: "news", person: mira, title: mira.name, place: .dm, time: "now") }),
    page("K-4.2", dm(sam, "@\(sam.handle) · online", [today] + said(message("coming", sam, "18:40", text(Cast.Messages.comingTonight))) + [.missedCall(id: "call", time: "19:02")] + said(message("tried", sam, "19:03", text(Cast.Messages.triedToCall))))),
    page("DM:state=group", with(miraDm) {
      let title = [sam, lin, bjorn].map(\.name).joined(separator: ", ")
      $0.id = idOf("group")
      $0.place = .group(title: title, people: 4)
      $0.field = .open(OpenField(place: .dm(title)))
      $0.content = .rows(ConversationRows([today] + said(message("tonight", sam, "18:40", text(Cast.Messages.comingTonight)), message("agreed", lin, "19:12", text(Cast.Messages.agreed)), message("there", ada, "20:04", text(Cast.Messages.seeYouThere)))))
    }),
    page("States-D-3:message=unchecked", general([.gap(id: "unchecked", why: .unchecked), today] + said(raid, message("removed", lin, "19:53", .removedUnchecked, actions: []), shields))),
    page("States-D-3:message=unknown", general([today] + said(
      raid,
      message("newer", mira, "20:02", .text([]), actions: theirs.filter { $0 != .copyText }),
      message("agreed", lin, "20:03", text(Cast.Messages.agreed), replyTo: .missing),
      message("there", bjorn, "20:04", text(Cast.Messages.seeYouThere), replyTo: .deleted)))),
    page("States-I-3:where=channel", with(miraDm) { $0.news = News(id: "news", person: lin, title: lin.name, place: .channel(name: Cast.Channels.loot, server: Cast.midgard.name), time: "now") }),
  ]

  // MARK: Who and what

  private static let ada = Person(Cast.ada), mira = Person(Cast.mira), bjorn = Person(Cast.bjorn, .idle), lin = Person(Cast.lin), sam = Person(Cast.sam)
  private static let theirs: [MessageActionKind] = [.react, .reply, .replyInThread, .copyText, .markUnread, .report, .block]
  private static let yours: [MessageActionKind] = [.react, .reply, .replyInThread, .copyText, .markUnread, .edit, .delete]
  private static let unsent: [MessageActionKind] = [.copyText, .retry, .discard]

  private static func text(_ text: String) -> MessageBody { .text([.plain(text)]) }
  private static func message(
    _ id: String, _ author: Person, _ time: String, _ body: MessageBody, startsGroup: Bool = true, replyTo: ReplyLine? = nil, preview: LinkPreview? = nil, reactions: [Reaction] = [], thread: ThreadChip? = nil,
    marks: Set<MessageMark> = [], actions: [MessageActionKind]? = nil, blocks: [MessageBlock] = [], sharedBelow: String? = nil
  ) -> MessageRow {
    let isMine = author.id == ada.id
    return MessageRow(
      id: id, author: author, own: isMine, time: time, startsGroup: startsGroup, body: body, replyTo: replyTo, preview: preview, reactions: reactions, thread: thread, marks: marks,
      actions: actions ?? (isMine ? yours : theirs), sharedBelow: sharedBelow, blocks: blocks)
  }

  /// Round 5's markdown (R5-C), as the engine's body is laid out: blocks of the spans, " · " between them.
  private static let markdown: [MessageRow] = {
    typealias M = Cast.Markdown
    // The board draws the short address only: what it opens goes on.
    let change = Link.of("https://\(M.change.dropLast())pull/42")!.shown(as: M.change), docs = Link.of("https://\(M.docs)")!.shown(as: M.docs)
    let notes = Link.of("https://git.midgard.example/raids/bridge-troll/wiki/notes")!.shown(as: M.patchNotes)
    // The board's code, as it is indented there.
    let code = [(0, 0), (1, 1), (2, 2), (3, 3), (4, 2), (4, 1), (5, 1), (4, 0)].map { line, depth in String(repeating: "    ", count: depth) + Cast.retryCode[line] }.joined(separator: "\n")
    return [
      message(
        "retry-lives", bjorn, "19:52", .text([.plain("\(M.retryLivesIn) "), .code(M.file), .plain("\(M.changeIsHere) "), .link(change), .plain(" · "), .plain("\(M.andTheDocs) "), .link(docs)]),
        blocks: [.text(0..<4), .text(5..<7)]),
      message("gives-up", mira, "20:11", .text([.plain(M.givesUp), .plain(" · "), .code(code)]), blocks: [.text(0..<1), .code(at: 2, language: M.language)]),
      message("got-it", ada, "20:15", .text([.plain("\(M.gotIt) "), .code(M.maxTries), .plain(" \(M.isTwoThere) "), .link(notes), .styled(" \(M.patchHost)", .muted)])),
    ]
  }()
  private static func said(_ messages: MessageRow...) -> [ConversationRow] { messages.map { .message($0) } }

  /// Round 5's who wrote what (R5-1): a group Mira shared under Monday, groups by the engine's startsGroup, a reply quote under a name.
  private static let whoWroteWhat: [ConversationRow] = {
    typealias M = Cast.Messages
    return [monday] + said(message("key", bjorn, "21:41", text(M.inTheChest), marks: [.shared(by: Cast.mira.name)], sharedBelow: Cast.mira.name)) + [today] + said(
      message("raid", bjorn, "19:52", text(M.raidQuestion)), message("troll", bjorn, "19:52", text(M.lastTimeTroll), startsGroup: false),
      message("shields", ada, "19:54", text(M.shields)),
      message("packed", mira, "20:11", text(M.packingList), replyTo: .to(author: Cast.bjorn.name, quote(M.raidQuestion))),
      message("stain", mira, "20:11", text(M.mapWithTheStain), startsGroup: false))
  }()
  /// Round 5's direct conversation (R5-1): Mira's avatar and your own "›", and a quote of your own message.
  private static let direct: [ConversationRow] = {
    typealias M = Cast.Messages
    return [today] + said(
      message("retry", mira, "19:58", text(M.sealedCommand)), message("second", mira, "19:58", text(M.failsOnTheSecondTry), startsGroup: false),
      message("standup", ada, "20:07", text(M.afterStandup)),
      message("thanks", mira, "20:12", text(M.thankYouSendTheMap), replyTo: .to(author: Cast.ada.name, quote(M.afterStandup), mine: true)),
      message("here", ada, "20:14", text(M.hereItIs)), message("route", ada, "20:14", text(M.routeForThursday), startsGroup: false))
  }()
  /// Round 5's measured group (R5-1): each of the rail's measures once.
  private static let measured: [ConversationRow] = {
    typealias M = Cast.Messages
    return [today] + said(
      message("raid", bjorn, "19:52", text(M.raidQuestion)), message("troll", bjorn, "19:52", text(M.trollTookEverything), startsGroup: false),
      message("shields", ada, "19:54", text(M.shields)),
      message("list", mira, "20:11", text(M.shortList), replyTo: .to(author: Cast.bjorn.name, quote(M.raidQuestion))),
      message("key", lin, Cast.times[6], text(M.keyUnderTheMat), marks: [.shared(by: Cast.mira.name)], sharedBelow: Cast.mira.name))
  }()
  /// Round 5's reply quotes (R5-2): a long quote, a deleted original, a long name.
  private static let quotes: [ConversationRow] = {
    typealias M = Cast.Messages
    return [today] + said(
      message("packed", mira, "20:11", text(M.packingList), replyTo: .to(author: Cast.bjorn.name, quote(M.raidTonight))),
      message("agreed", lin, "20:12", text(M.agreed), replyTo: .deleted),
      message("cart", sam, "20:14", text(M.eightIsFine), replyTo: .to(author: Cast.kariNordmann.name, quote(M.comingOnSaturday))))
  }()

  /// Round 5's conversation with Sam (R5-A, R5-B): own messages in groups, and one answer that quotes Ada's own.
  private static func samDm(_ rows: [ConversationRow]) -> ConversationState { dm(sam, "@\(sam.handle) · online", rows) }
  private static let saturday: [ConversationRow] = {
    typealias M = Cast.Messages
    return [today] + said(
      message("still-on", sam, "19:58", text(M.stillOn)), message("cart", sam, "19:58", text(M.bringTheCart), startsGroup: false),
      message("north-gate", ada, "20:02", text(M.northGate)), message("map", sam, "20:03", text(M.andTheMap)),
      message("bag", ada, "20:05", text(M.inMyBag)), message("stain", ada, "20:05", text(M.coffeeStain), startsGroup: false))
  }()
  private static let answer = ConversationRow.message(
    message("nine", sam, "20:06", text(Cast.Messages.makeItNine), replyTo: .to(author: Cast.ada.name, quote(Cast.Messages.northGate), mine: true)))
  private static let bridgeKey: [ConversationRow] = [monday] + said(
    message("key", sam, "21:40", text(Cast.Messages.whoHasTheKey)), message("chest", ada, "21:41", text(Cast.Messages.inTheChest)))

  private static let today = ConversationRow.day(id: "today", day: "Today"), monday = ConversationRow.day(id: "monday", day: Cast.days[1])
  private static let toAda = Span.mention(id: idOf(Cast.ada.id), name: Cast.ada.name, you: true), lootLink = Span.channelLink(id: idOf("loot"), name: Cast.Channels.loot), chip = ThreadChip(replies: 2, last: "20:14")
  private static let raid = message("raid", bjorn, "19:52", text(Cast.Messages.raidTonight)), shields = message("shields", ada, "19:54", text(Cast.Messages.shields))
  private static let list = message("list", mira, "20:11", text(Cast.Messages.packingList))
  private static let theMap = message("map", mira, "20:11", .text([toAda, .plain(" the map from saturday is in "), lootLink, .plain(", the one with the coffee stain")]))
  private static let shortMap = message("map", mira, "20:11", .text([toAda, .plain(" the map from saturday is in "), lootLink]))
  private static let packed = message("packed", mira, "20:11", text(Cast.Messages.packingList), startsGroup: false, thread: chip)
  private static let key = message("key", lin, "21:40", text(Cast.Messages.whoHasTheKey)), chest = message("chest", bjorn, "21:41", text(Cast.Messages.inTheChest))
  private static let lunchbox = message("lunchbox", mira, "21:44", text(Cast.Messages.lunchbox)), noKey = message("nokey", lin, "21:45", text(Cast.Messages.noKey))
  private static let retry = message("retry", mira, "19:58", text(Cast.Messages.sealedCommand)), standup = message("standup", ada, "20:07", text(Cast.Messages.afterStandup))
  private static let outbox = message("outbox", mira, "20:12", text(Cast.Messages.outbox)), sendMap = message("send", mira, "20:12", text(Cast.Messages.sendTheMap), startsGroup: false)

  // MARK: Pages

  private static func inChannel(_ name: String, members: Int = 5, _ content: ConversationContent) -> ConversationState {
    ConversationState(id: idOf(name), place: .channel(name: name, server: Cast.midgard.name, members: members), content: content, field: .open(OpenField(place: .channel(name))))
  }
  private static func general(_ content: ConversationContent) -> ConversationState { inChannel(Cast.Channels.general, content) }
  private static func general(_ rows: [ConversationRow]) -> ConversationState { general(.rows(ConversationRows(rows))) }
  private static func dm(_ person: Person, _ about: String, _ rows: [ConversationRow]) -> ConversationState {
    ConversationState(id: idOf("dm-\(person.id)"), place: .dm(person, about: about), content: .rows(ConversationRows(rows)), field: .open(OpenField(place: .dm(person.name))))
  }
  private static func with(_ state: ConversationState, _ change: (inout ConversationState) -> Void) -> ConversationState {
    var next = state
    change(&next)
    return next
  }

  /// Two days of it, opened where somebody was reading.
  private static func longAgo(_ older: ConversationRows.Older) -> ConversationState {
    general(.rows(ConversationRows([monday] + said(key, chest, lunchbox, noKey) + [today] + said(raid, shields, theMap, packed, message("bring", ada, "20:20", text(Cast.Messages.bringTheRope)),
      message("tonight", sam, "20:24", text(Cast.Messages.comingTonight)), message("yes", lin, "20:25", text(Cast.Messages.agreed)), message("there", bjorn, "20:26", text(Cast.Messages.seeYouThere))), older: older, startAt: .message(id: "nokey"))))
  }
  /// The conversation of the board `Channel`.
  public static let channel = with(inChannel(Cast.Channels.general, members: 4, .rows(ConversationRows([today] + said(
    message("raid", bjorn, "19:52", text(Cast.Messages.raidTonight), reactions: [Reaction(.sign("👍", name: Cast.Reactions.thumbsUp), count: 3, yours: true), Reaction(.sign("🎉", name: Cast.Reactions.party), count: 1)]), shields)
    + [.new] + said(theMap, packed, message("bridge", ada, "20:15", text(Cast.Messages.atTheBridge), marks: [.sending], actions: unsent)))))) { $0.typing = .one(name: Cast.bjorn.name) }
  /// The conversation of the board `DM`.
  public static let miraDm = dm(mira, "@\(mira.handle) · online", [today] + said(retry, standup) + [.new] + said(outbox, sendMap))
  /// Writing to Mira while in a voice channel (`J-6.2`): the call's bar above the field.
  static let writingInACall = with(dm(mira, "@\(mira.handle) · online", [today] + said(outbox, sendMap))) {
    $0.field = .open(OpenField(text: String(Cast.Messages.foundIt.prefix(13)), place: .dm(mira.name)))
    $0.callBar = CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected)
  }
  /// Mira has asked for something to be sent.
  private static let asked = dm(mira, "@\(mira.handle) · online", [today] + said(message("send", mira, "20:12", text(Cast.Messages.sendTheMap))))
  private static let emojiOfTheServer = EmojiState(tab: .server, server: Cast.midgard.name, groups: [
    EmojiGroup(title: .server, emoji: [Cast.Emoji.gg, Cast.Emoji.rip, Cast.Emoji.loot, Cast.Emoji.troll, Cast.Emoji.afk].map { .own(PictureRef(id: $0), name: $0) }),
    EmojiGroup(title: .all, emoji: Cast.pickerEmoji.map { .sign($0, name: $0) }),
  ])
  private static let waiting = with(general(.waitsForConnection)) { $0.connection = .offline }
  private static let inContrast = general([today] + said(raid, shields, message("map", mira, "20:11", shortMap.body, thread: chip)))
  private static let loot = inChannel(Cast.Channels.loot, .rows(ConversationRows([today] + said(message("which", lin, "20:01", text(Cast.Messages.whichChest)), message("behind", bjorn, "20:09", text(Cast.Messages.behindTheTroll))))))

  private static func page(_ id: String, _ state: ConversationState) -> Fixture {
    // The news stay here, however long somebody looks at them.
    // So does a sheet, whatever is pressed in it: the page shows that state. A sweep's pull may lift on a button, which a button takes for
    // a tap, as any of the system's does.
    Fixture(id, state) { (state: ConversationState, action: InConversation) in
      switch action.action {
      case .newsGone: state
      case _ where state.sheet != nil: state
      default: onConversation(state, action)
      }
    }
  }

  /// What was meant for another conversation changes nothing here.
  @Sendable public static func onConversation(_ state: ConversationState, _ action: InConversation) -> ConversationState {
    guard action.id == state.id else { return state }
    var next = state
    switch action.action {
    case .newsGone, .openNews: next.news = nil
    case .field(.attach): next.sheet = .attach()
    case .field(let action): if case .open(let field) = state.field { next.field = .open(field.after(action)) }
    case .closeSheet, .attach, .openSettings, .sendSmaller, .ofEmoji(.choose): next.sheet = nil
    case .ofEmoji(let action):
      guard case .pickEmoji(let id, var picker) = state.sheet else { break }
      if case .search(let query) = action { picker.query = query }
      if case .tab(let tab) = action { picker.tab = tab }
      next.sheet = .pickEmoji(id: id, picker)
    case .act(let id, let action):
      guard case .rows(var content) = state.content else { break }
      content.rows = content.rows.map { row in
        guard case .message(var message) = row, message.id == id else { return row }
        var parts = OpenedParts([id: message.opened])
        parts.take(action, of: message)
        message.opened = parts[id]
        return .message(message)
      }
      next.content = .rows(content)
    default: break
    }
    return next
  }

  /// So many messages of every kind that comes often, to look at how the page moves. It is in no family, as no board has it.
  public static func longConversation(_ count: Int, older: ConversationRows.Older = .none, startAt: ConversationRows.StartAt = .newest) -> ConversationState {
    let people = [bjorn, ada, mira, lin, sam], texts = [Cast.Messages.packingList, Cast.Messages.agreed, Cast.Messages.whichChest, Cast.Messages.comingTonight, Cast.Messages.raidTonight]
    let rows = (0..<count).flatMap { at -> [ConversationRow] in
      // Three in a row are by the same person, as people write.
      let map = LinkPreview(link: link(Cast.Links.map), title: Cast.Links.mapTitle, text: Cast.Links.mapText, picture: PictureRef(id: Cast.Files.map))
      let row = message("m\(at)", people[at / 3 % people.count], "20:11", at % 13 == 0 ? theMap.body : text(texts[at % texts.count]), startsGroup: at % 3 == 0, preview: at % 19 == 0 ? map : nil,
        reactions: at % 11 == 0 ? [Reaction(.sign("👍", name: Cast.Reactions.thumbsUp), count: 3, yours: true)] : [], thread: at % 17 == 0 ? chip : nil)
      return (at % 50 == 0 ? [.day(id: "day\(at)", day: "Today")] : []) + [.message(row)]
    }
    return general(.rows(ConversationRows(rows, older: older, startAt: startAt)))
  }
}
