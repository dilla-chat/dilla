import ScreenModels

// The design's component sheets, a page for each heading of a sheet: `K-2-rows` is the first one of its sheet, `K-2-rows:part=dms` a
// later one. What a sheet draws comes first; below it stand the states that it only names. Android shows the same.
extension Fixtures {
  static let components: [Fixture] = navigation + rows + messages + sheets + calls + system

  private static func page(_ id: String, _ page: ComponentPage) -> Fixture { Fixture(id, ComponentsState(page), next: answered) }

  /// What a page can answer without a screen: a choice, a switch, a slider, what is typed, and what is opened in a message.
  @Sendable private static func answered(_ state: ComponentsState, _ action: ComponentsAction) -> ComponentsState {
    switch (state.page, action) {
    case (.home(let server, let servers, _), .servers(let isOpen)): return ComponentsState(.home(server, servers, isOpen: isOpen))
    case (.choices(_, let ticked, let volume), .choose(let at)): return ComponentsState(.choices(chosen: at, ticked: ticked, volume: volume))
    case (.choices(let chosen, var ticked, let volume), .tick(let at)):
      ticked[at].toggle()
      return ComponentsState(.choices(chosen: chosen, ticked: ticked, volume: volume))
    case (.choices(let chosen, let ticked, _), .volume(let volume)): return ComponentsState(.choices(chosen: chosen, ticked: ticked, volume: volume))
    case (.settings(let codes, _, let previews), .sync(let isOn)): return ComponentsState(.settings(codes: codes, sync: isOn, previews: previews))
    case (.settings(let codes, let sync, _), .previews(let isOn)): return ComponentsState(.settings(codes: codes, sync: sync, previews: isOn))
    case (.chips(let few, let thread, let text, let many, _), .message(_, .showReactions)): return ComponentsState(.chips(few, thread, text, many: many, all: true))
    case (.messages(let rows, var opened), .message(let id, let action)):
      opened.take(action, of: id)
      return ComponentsState(.messages(rows, opened))
    case (.composer(var fields), .field(let at, let action)):
      guard case .open(let field) = fields[at] else { return state }
      fields[at] = .open(field.after(action))
      return ComponentsState(.composer(fields))
    case (.emoji(var emoji), .emoji(let action)):
      switch action {
      case .search(let query): emoji.query = query
      case .tab(let tab): emoji.tab = tab
      case .choose: return state
      }
      return ComponentsState(.emoji(emoji))
    case (.stage(let tiles, _, let controls), .volume(let volume)): return ComponentsState(.stage(tiles, volume: volume, controls: controls))
    case (.stage(let tiles, let volume, let controls), .toggleControls): return ComponentsState(.stage(tiles, volume: volume, controls: !controls))
    case (.outputs(var outputs), .output(let id)):
      outputs.outputs = outputs.outputs.map { Output(id: $0.id, way: $0.way, inUse: $0.id == id) }
      return ComponentsState(.outputs(outputs))
    default: return state
    }
  }

  private static let ada = Person(Cast.ada), mira = Person(Cast.mira), sam = Person(Cast.sam), bjorn = Person(Cast.bjorn), lin = Person(Cast.lin), rota = Person(Cast.rota)
  private static func picture(_ id: String) -> PictureRef { PictureRef(id: id) }

  // MARK: 1

  private static let navigation: [Fixture] = [
    page("K-1-navigation", .tabs([
      TabsState(active: .messages, marks: TabMarks(messages: .mention(12))), TabsState(active: .home, marks: TabMarks(messages: .new(2), activity: .new(3))),
    ])),
    page("K-1-navigation:part=headers", .headers([
      HeaderState(title: Cast.Channels.general, isChannel: true, line: Cast.midgard.name, members: 5, buttons: [.threads, .info]),
      HeaderState(title: Cast.mira.name, person: mira, buttons: [.call, .conversationInfo]),
      HeaderState(title: ""),
      HeaderState(title: Cast.Channels.longName, isChannel: true, line: Cast.midgard.name, buttons: [.threads]),
    ])),
    page("K-1-navigation:part=servers", .home(
      ServerHead(id: Cast.midgard.at, name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: 2),
      ServersState(groups: [InstanceGroup(instance: Cast.midgard.at.instance, handle: Cast.midgard.handle, servers: [
        server(Cast.midgard, isOpen: true), server(Cast.vanaheim, .mention(2)), server(Cast.bridgeWatch, .new(5), ServerCount(online: 1, inVoice: 3)),
      ])]),
      isOpen: true)),
    page("K-1-navigation:part=callbar", .callBars([
      CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected), CallBar(place: .dm(title: Cast.mira.name), time: "02:14", state: .muted),
      CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .rejoining),
    ])),
    page("K-1-navigation:part=banners", .lines([.offline, .connecting(node: Cast.Technical.node), .catchingUp], SampleBanner.allCases, name: Cast.mira.name, instance: Cast.Hosts.midgard, code: Cast.Technical.reportError)),
  ]

  private static func server(_ server: CastServer, _ mark: Mark = .none, _ count: ServerCount? = nil, isOpen: Bool = false) -> ServerRow {
    ServerRow(id: server.at, name: server.name, initials: AvatarRule.initials(of: server.name), count: count, mark: mark, isOpen: isOpen)
  }

  // MARK: 2

  private static let unread = ChannelRow(id: idOf("unread"), name: Cast.Channels.general, last: LastMessage(author: Cast.mira.name, quote(Cast.Messages.shortList)), mark: .new(3))
  private static let loot = ChannelRow(id: idOf("loot"), name: Cast.Channels.loot, last: LastMessage(author: Cast.lin.name, quote("@\(Cast.ada.name) \(Cast.Messages.whichChest)")), mark: .mention(1))
  private static let inLounge = [
    VoicePerson(person: mira, speaking: true), VoicePerson(person: sam, sharing: true), VoicePerson(person: bjorn, voice: .muted), VoicePerson(person: lin, voice: .deafened),
  ]

  private static let rows: [Fixture] = [
    page("K-2-rows", .channels([
      .channel(ChannelRow(id: idOf("rest"), name: Cast.Channels.general)), .channel(unread), .channel(loot), .channel(ChannelRow(id: idOf("selected"), name: Cast.Channels.general)),
      .channel(ChannelRow(id: idOf("officers"), name: Cast.Channels.officers, isPrivate: true)), .channel(ChannelRow(id: idOf("patch-notes"), name: Cast.Channels.patchNotes, muted: true)),
      .voice(VoiceRow(id: idOf("lounge"), name: Cast.Rooms.lounge, count: 3)), .channel(ChannelRow(id: idOf("long"), name: Cast.Channels.longName, mark: .new(12))),
      .channel(ChannelRow(id: idOf("planning"), name: Cast.Channels.planning, checking: true)),
    ], selected: "selected")),
    page("K-2-rows:part=categories", .categories([
      .category(CategoryRow(id: idOf("raids"), name: Cast.Categories.raids, shown: 1, total: 1)), .channel(ChannelRow(id: idOf("loot"), name: Cast.Channels.loot)),
      .category(CategoryRow(id: idOf("archive"), name: Cast.Categories.archive, folded: true, shown: 0, total: 2)),
    ], [
      .voice(VoiceRow(id: idOf("lounge"), name: Cast.Rooms.lounge, people: inLounge)), .voice(VoiceRow(id: idOf("harbour"), name: Cast.Rooms.harbour, people: [VoicePerson(person: ada, you: true)])),
    ])),
    page("K-2-rows:part=dms", .dms([
      DmRow(id: idOf("mira"), people: [mira], title: Cast.mira.name, preview: .fromThem(quote(Cast.Messages.sendTheMap)), time: "20:14", mark: .new(2)),
      DmRow(id: idOf("bjorn"), people: [Person(Cast.bjorn, .idle)], title: Cast.bjorn.name, preview: .fromYou(quote(Cast.Messages.atTheBridge)), time: "18:02"),
      DmRow(id: idOf("kari"), people: [Person(Cast.kari, .offline)], title: Cast.kari.name, preview: .fromThem(quote(Cast.Messages.patchNotes)), time: Cast.times[2], muted: true),
      DmRow(id: idOf("group"), people: [sam, lin, bjorn], title: "\(Cast.sam.name), \(Cast.lin.name), \(Cast.bjorn.name)", preview: .fromMember(name: Cast.lin.name, quote(Cast.Messages.whoBringsSnacks)), time: Cast.times[0], mark: .mention(1)),
      DmRow(id: idOf("call"), people: [mira], title: Cast.mira.name, preview: .fromThem(quote(Cast.Messages.sendTheMap)), time: "now", callTime: "02:14"),
      DmRow(id: idOf("long"), people: [Person(id: idOf("long"), name: Cast.Profiles.longName, handle: "max", initials: AvatarRule.initials(of: Cast.Profiles.longName))], title: Cast.Profiles.longName, preview: .noMessages, time: ""),
    ])),
    page("K-2-rows:part=members", .members([
      MemberRow(person: Person(Cast.sam, .doNotDisturb)), MemberRow(person: rota), MemberRow(person: mira, isOwner: true), MemberRow(person: Person(Cast.bjorn, .idle)),
      MemberRow(person: ada, you: true), MemberRow(person: Person(Cast.lin, .offline)),
    ])),
    page("K-2-rows:part=settings", .settings(codes: Progress(done: 8, total: 10), sync: true, previews: false)),
    page("K-2-rows:part=choices", .choices(chosen: 0, ticked: [true, false], volume: 100)),
    page("K-2-rows:part=fields", .fields(name: Cast.ada.handle, password: Cast.Secrets.password, address: Cast.Invites.badAddress, busyAddress: Cast.Hosts.bridgeWatch, placeholder: Cast.Hosts.midgard)),
    page("K-2-rows:part=buttons", .buttons(host: Cast.Hosts.midgard)),
    page("K-2-rows:part=chips", .chips(
      [Reaction(thumbsUp, count: 3, yours: true), Reaction(party, count: 1)], thread, theMap,
      many: (recent + own).enumerated().map { at, emoji in Reaction(emoji, count: at + 1, yours: at == 6) }, all: false)),
    page("K-2-rows:part=swipes", .swipes(packing, unread)),
  ]

  // MARK: 3

  private static let thumbsUp = Emoji.sign("👍", name: Cast.Reactions.thumbsUp), party = Emoji.sign("🎉", name: Cast.Reactions.party)
  private static let recent = [thumbsUp, .sign("❤", name: Cast.Reactions.heart), .sign("😂", name: Cast.Reactions.laughing), party, .sign("👀", name: Cast.Reactions.eyes)]
  /// The server's own.
  private static let own = [Cast.Emoji.gg, Cast.Emoji.rip, Cast.Emoji.loot, Cast.Emoji.troll, Cast.Emoji.afk].map { Emoji.own(picture($0), name: $0) }
  private static let thread = ThreadChip(replies: 2, last: "20:14")

  private static let theirs: [MessageActionKind] = [.react, .reply, .replyInThread, .copyText, .markUnread, .report, .block]
  private static let yours: [MessageActionKind] = [.react, .reply, .replyInThread, .copyText, .markUnread, .edit, .delete]
  private static let unsent: [MessageActionKind] = [.copyText, .retry, .discard]

  private static func text(_ text: String) -> MessageBody { .text([.plain(text)]) }
  private static func message(
    _ id: String, _ author: Person, _ time: String, _ body: MessageBody, startsGroup: Bool = true, marks: Set<MessageMark> = [], replyTo: ReplyLine? = nil, reactions: [Reaction] = [], thread: ThreadChip? = nil,
    actions: [MessageActionKind]? = nil
  ) -> MessageRow {
    let isMine = author.id == ada.id
    return MessageRow(id: id, author: author, own: isMine, time: time, startsGroup: startsGroup, body: body, replyTo: replyTo, reactions: reactions, thread: thread, marks: marks, actions: actions ?? (isMine ? yours : theirs))
  }
  private static func to(_ person: Person, you: Bool = false) -> Span { .mention(id: person.id, name: person.name, you: you) }
  private static let lootLink = Span.channelLink(id: idOf("loot"), name: Cast.Channels.loot)

  private static let theMap: [Span] = [to(ada, you: true), .plain(" the map is in "), lootLink, .plain(", see "), .link(link("\(Cast.Hosts.maps)/bridge")), .plain(" and ask "), to(bjorn)]
  private static let packing = message("packing", mira, "20:11", text(Cast.Messages.shortList))

  private static let written: [MessageRow] = [
    message("raid", bjorn, "19:52", text(Cast.Messages.raidQuestion)),
    message("troll", bjorn, "19:52", text(Cast.Messages.tookEverything), startsGroup: false),
    message("reactions", bjorn, "19:52", text(Cast.Messages.raidTonight), reactions: [Reaction(thumbsUp, count: 3, yours: true), Reaction(party, count: 1)], thread: thread),
    message("hello", bjorn, "19:53", text(Cast.Messages.hello), startsGroup: false),
    message("mention", mira, "19:53", .text([to(ada, you: true), .plain(" the map from saturday is in "), lootLink]), marks: [.pinned]),
    message("shields", ada, "19:54", text(Cast.Messages.shields), marks: [.edited]),
    message("reply", sam, "19:58", text(Cast.Messages.thursdayItIs), replyTo: .to(author: Cast.mira.name, quote(Cast.Messages.thursdayWorks))),
    message("lost", rota, "20:00", text(Cast.Messages.rotaIsUp), replyTo: .deleted),
    message("spoiler", lin, "20:02", .text([.spoiler(Cast.Messages.bossDrops), .plain(" "), .emoji(picture(Cast.Emoji.loot), name: Cast.Emoji.loot), .plain(" "), .emoji(picture(Cast.Emoji.gg), name: Cast.Emoji.gg)])),
    message("shared", Person(Cast.kari), Cast.times[5], text(Cast.Messages.foundIt), marks: [.shared(by: Cast.mira.name)]),
    message("sending", ada, "20:14", text(Cast.Messages.agreed), marks: [.sending], actions: unsent),
    message("bridge", ada, "20:15", text(Cast.Messages.atTheBridge), marks: [.waitingForConnection], actions: unsent),
    message("rope", ada, "20:16", text(Cast.Messages.bringTheRope), marks: [.notSent], actions: unsent),
    message("deleted", mira, "20:17", .deleted, actions: []),
    message("unreadable", mira, "20:18", .unreadable, actions: []),
    message("blocked", Person(Cast.vex), "20:19", .blocked(shown: nil)),
    message("shown", Person(Cast.vex), "20:20", .blocked(shown: [.plain(Cast.Messages.cheapGold)])),
  ]

  private static let messages: [Fixture] = [
    page("K-3-messages", .messages(written, OpenedParts())),
    page("K-3-messages:part=cards", .cards([
      (1...10).map { .picture(id: "picture \($0)", picture("picture \($0)"), $0 == 3 ? .waits(size: "14 MB") : .ready) } + [.file(id: "plan", name: Cast.Files.plan, about: "1.2 MB", .ready)],
      [
        .picture(id: "loading", picture("loading"), .loading), .picture(id: "lost", picture("lost"), .notSaved),
        .file(id: "horn", name: Cast.Files.horn, about: "0:42 · 310 KB", .ready), .file(id: "video", name: Cast.Files.video, about: "18 MB", .cannotPlay), .file(id: "recording", name: Cast.Files.recording, about: "212 MB", .tooLarge),
        .file(id: "gone", name: Cast.Files.oldMap, about: "2 MB", .gone), .upload(id: "sending", name: Cast.Files.sunset, picture: picture("sunset"), .uploading(Progress(done: 1, total: 2)), details: .removed),
      ],
    ], [
      LinkPreview(link: link(Cast.Hosts.maps), title: Cast.Links.mapTitle, text: Cast.Links.mapTextCut, picture: picture("map")), LinkPreview(link: link(Cast.Hosts.wiki), title: Cast.Links.guideTitle, text: Cast.Links.guideText),
    ], [
      message("links", mira, "20:21", .text(theMap)), message("code", rota, "20:22", .text([.plain("\(Cast.Messages.sealedCommand) "), .code("/rota")])),
    ])),
    page("K-3-messages:part=field", .composer([
      .open(OpenField(place: general)), .open(OpenField(text: Cast.Drafts.halfTyped, place: general)),
      .open(OpenField(text: Cast.Drafts.short, place: general, reply: .to(author: Cast.mira.name, quote(Cast.Messages.sendTheMap)))),
      .open(OpenField(place: general, slowFor: "0:42")), .closed(.safety(.personChanged(name: Cast.mira.name))),
      .open(OpenField(text: Cast.Messages.shields, place: general, editing: .open)),
      .open(OpenField(text: Cast.Drafts.nearTheLimit, place: .dm(Cast.mira.name), left: 120)), .open(OpenField(text: Cast.Drafts.overTheLimit, place: .dm(Cast.mira.name), left: -86)),
      .open(OpenField(text: Cast.Drafts.mention, place: general, suggestions: [.someone(mira), .everyone, .channel(id: idOf("general"), name: Cast.Channels.general), .ofEmoji(own[0])])),
      .open(OpenField(text: Cast.Links.map, place: .thread, fetchesPreview: true)),
      .open(OpenField(text: Cast.Messages.hereTheyAre, place: .room(Cast.Rooms.lounge), files: [
        .upload(id: "map", name: Cast.Files.map, picture: picture("map"), .uploading(Progress(done: 1, total: 2)), details: .removed), .upload(id: "sunset", name: Cast.Files.sunset, picture: picture("sunset"), .failed(code: Cast.Technical.otherError), details: .removed),
        .upload(id: "large", name: Cast.Files.tooLarge, picture: nil, .tooLarge(), details: .notKnownYet), .upload(id: "plan", name: Cast.Files.plan, picture: nil, .ready(size: "1.2 MB"), details: .notAPhotoOrVideo),
        .upload(id: "horn", name: Cast.Files.horn, picture: nil, .paused, details: .notAPhotoOrVideo), .upload(id: "old", name: Cast.Files.oldMap, picture: picture("old"), .waiting, details: .removed),
      ])),
      .closed(.onlySomeMayPost(channel: Cast.Channels.announcements)), .closed(.mayNotWrite(channel: Cast.Channels.officers)), .closed(.timedOut(until: "20:40")), .closed(.waitsForUpdate),
    ])),
    page("K-3-messages:part=actions", .messageSheet(packing, recent: recent)),
    page("K-3-messages:part=attach", .attach),
    page("K-3-messages:part=emoji", .emoji(EmojiState(tab: .server, server: Cast.midgard.name, groups: [EmojiGroup(emoji: Cast.pickerEmoji.map { .sign($0, name: $0) } + own)]))),
  ]
  private static let general = FieldPlace.channel(Cast.Channels.general)

  // MARK: 4

  private static let sheets: [Fixture] = [
    page("K-4-sheets", .actionSheet),
    page("K-4-sheets:part=half", .memberSheet([
      MemberRow(person: mira, isOwner: true), MemberRow(person: Person(Cast.bjorn, .idle)), MemberRow(person: Person(Cast.sam, .doNotDisturb)), MemberRow(person: ada, you: true),
      MemberRow(person: Person(Cast.lin, .offline)), MemberRow(person: Person(Cast.kari, .offline)), MemberRow(person: rota),
    ])),
    page("K-4-sheets:part=full", .formSheet(invite: Cast.Invites.vanaheim)),
    page("K-4-sheets:part=question", .question), page("K-4-sheets:part=explainer", .explainer(room: Cast.Rooms.lounge)),
    page("K-4-sheets:part=toasts", .toasts([
      Toast(id: "1", says: .didNotWork(code: Cast.Technical.error)), Toast(id: "2", says: .blocked(name: Cast.tor.name)), Toast(id: "3", says: .noLongerInRoom(Cast.Rooms.lounge)),
    ])),
    page("K-4-sheets:part=empty", .empty), page("K-4-sheets:part=step", .step(Progress(done: 3, total: 6))),
  ]

  // MARK: 5

  private static func share(_ id: String, by person: CastPerson, isCamera: Bool = false, lowered: Bool = false, watchers: Int = 3, _ phase: TilePhase = .live, hasSound: Bool = true) -> StageTileState {
    StageTileState(id: id, by: person.name, picture: picture("screen"), isCamera: isCamera, quality: lowered ? Cast.Technical.lowerQuality : Cast.Technical.quality, lowered: lowered, watchers: watchers, phase: phase, hasSound: hasSound)
  }

  private static let calls: [Fixture] = [
    page("K-5-calls", .dock),
    page("K-5-calls:part=people", .people([
      VoicePerson(person: ada, you: true), VoicePerson(person: mira, speaking: true), VoicePerson(person: sam), VoicePerson(person: bjorn), VoicePerson(person: lin),
      VoicePerson(person: Person(Cast.kari), voice: .muted), VoicePerson(person: Person(Cast.tor), voice: .deafened), VoicePerson(person: Person(Cast.edda), sharing: true), VoicePerson(person: Person(Cast.finn), voice: .muted, sharing: true),
    ])),
    page("K-5-calls:part=stage", .stage([
      share("live", by: Cast.sam), share("camera", by: Cast.mira, isCamera: true, lowered: true, watchers: 0, hasSound: false), share("starting", by: Cast.lin, .starting, hasSound: false), share("paused", by: Cast.bjorn, .paused),
    ], volume: 80, controls: true)),
    page("K-5-calls:part=output", .outputs(OutputState(outputs: [
      Output(id: "speaker", way: .speaker, inUse: true), Output(id: "earpiece", way: .earpiece), Output(id: "earbuds", way: .bluetooth(name: Cast.Devices.earbuds)), Output(id: "wired", way: .wired),
    ], more: true))),
    page("K-5-calls:part=picture", .floating([share("screen", by: Cast.sam), share("small", by: Cast.sam), share("camera", by: Cast.mira, isCamera: true), share("starting", by: Cast.lin, .starting)])),
  ]

  // MARK: 6

  private static let system: [Fixture] = [page("K-6-system:part=icon", .icon), page("K-6-system:part=launch", .launch)]
}

extension OpenField {
  /// What a field shows after an action, as the client does it.
  func after(_ action: FieldAction) -> OpenField {
    var next = self
    switch action {
    case .edit(let written): next.text = written.text
    case .send(let written):
      next.text = written.text
      guard next.canSend else { return self }
      // A change is saved: another text begins, the draft. A new message is gone from the field already.
      if editing != nil { next.writing += 1 }
      (next.text, next.reply, next.editing, next.files) = ("", nil, nil, [])
    case .cancel:
      if editing != nil { (next.writing, next.text) = (writing + 1, "") }
      (next.reply, next.editing) = (nil, nil)
    case .pick(_, _, let written): (next.text, next.suggestions) = (written.text, [])
    case .removeFile(let id): next.files.removeAll { $0.id == id }
    case .removePreview: next.fetchesPreview = false
    case .attach, .retryFile: break
    }
    return next
  }
}
