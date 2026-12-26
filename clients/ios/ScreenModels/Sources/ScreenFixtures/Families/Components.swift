import ScreenModels

// The design's component sheets, a page for each heading of a sheet: `K-2-rows` is the first one of its sheet, `K-2-rows:part=dms` a later one.
extension Fixtures {
  static let components: [Fixture] = navigation + rows + messages + sheets + calls + system

  private static func page(_ id: String, _ page: ComponentPage) -> Fixture { Fixture(id, ComponentsState(page), next: answered) }

  /// What a page can answer without a screen: a choice, a switch, a slider, and what is typed.
  @Sendable private static func answered(_ state: ComponentsState, _ action: ComponentsAction) -> ComponentsState {
    switch (state.page, action) {
    case (.choices(_, let ticked, let volume), .choose(let at)): return ComponentsState(.choices(chosen: at, ticked: ticked, volume: volume))
    case (.choices(let chosen, var ticked, let volume), .tick(let at)):
      ticked[at].toggle()
      return ComponentsState(.choices(chosen: chosen, ticked: ticked, volume: volume))
    case (.choices(let chosen, let ticked, _), .volume(let volume)): return ComponentsState(.choices(chosen: chosen, ticked: ticked, volume: volume))
    case (.settings(let codes, _, let previews), .sync(let isOn)): return ComponentsState(.settings(codes: codes, sync: isOn, previews: previews))
    case (.settings(let codes, let sync, _), .previews(let isOn)): return ComponentsState(.settings(codes: codes, sync: sync, previews: isOn))
    case (.composer(var fields), .field(let at, .edit(let text))):
      guard case .open(var field) = fields[at] else { return state }
      field.text = text
      fields[at] = .open(field)
      return ComponentsState(.composer(fields))
    case (.emoji(var emoji), .emoji(let action)):
      switch action {
      case .search(let query): emoji.query = query
      case .tab(let tab): emoji.tab = tab
      case .choose: return state
      }
      return ComponentsState(.emoji(emoji))
    default: return state
    }
  }

  private static let ada = Person(Cast.ada), mira = Person(Cast.mira), sam = Person(Cast.sam), bjorn = Person(Cast.bjorn), lin = Person(Cast.lin)
  private static let map = PictureRef(id: "map"), oldMap = PictureRef(id: "map-old"), sunset = PictureRef(id: "bridge-at-sunset"), screen = PictureRef(id: "screen")

  // MARK: 1

  private static let navigation: [Fixture] = [
    page("K-1-navigation", .tabs([
      TabsState(active: .home, marks: TabMarks(messages: .new(2), activity: .mention(3))), TabsState(active: .messages, marks: TabMarks()),
      TabsState(active: .activity, marks: TabMarks(messages: .new(2))), TabsState(active: .you, marks: TabMarks(activity: .mention(3))),
    ])),
    page("K-1-navigation:part=header", .headers([
      HeaderState(title: Cast.Channels.general, isChannel: true, line: Cast.midgard.name, buttons: [.threads, .info]),
      HeaderState(title: Cast.mira.name, person: mira, buttons: [.call, .conversationInfo]),
      HeaderState(title: Cast.bjorn.name, person: Person(Cast.bjorn, .idle), buttons: [.conversationInfo]),
      HeaderState(title: Cast.Channels.longName, isChannel: true),
    ])),
    page("K-1-navigation:part=home", .home(
      ServerHead(name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: 2),
      open: ServersState(groups: [group(Cast.midgard, [server(Cast.midgard, isOpen: true), server(Cast.vanaheim, .mention(2))])]),
      more: ServersState(groups: [group(Cast.midgard, [server(Cast.midgard, .new(5)), server(Cast.vanaheim, isOpen: true)]), group(Cast.bridgeWatch, lastSeen: Cast.times[7], [server(Cast.bridgeWatch)])]))),
    page("K-1-navigation:part=call-bar", .callBars([
      CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .connected), CallBar(place: .dm(title: Cast.mira.name), time: "00:58", state: .muted),
      CallBar(place: .room(name: Cast.Rooms.lounge, server: Cast.midgard.name), state: .rejoining),
    ])),
    page("K-1-navigation:part=banners", .lines([.offline, .connecting(node: Cast.Technical.node), .catchingUp], SampleBanner.allCases, name: Cast.mira.name, instance: Cast.Hosts.midgard, code: Cast.Technical.reportError)),
  ]

  private static func group(_ server: CastServer, lastSeen: String? = nil, _ servers: [ServerRow]) -> InstanceGroup {
    InstanceGroup(host: server.host, handle: server.handle, reachable: lastSeen == nil, lastSeen: lastSeen, servers: servers)
  }
  private static func server(_ server: CastServer, _ mark: Mark = .none, isOpen: Bool = false) -> ServerRow {
    ServerRow(id: server.id, name: server.name, initials: AvatarRule.initials(of: server.name), mark: mark, isOpen: isOpen)
  }

  // MARK: 2

  private static let unread = ChannelRow(id: "unread", name: Cast.Channels.general, preview: "\(Cast.mira.name): \(Cast.Messages.packingList)", mark: .new(3))
  private static let loot = ChannelRow(id: "loot", name: Cast.Channels.loot, preview: "\(Cast.lin.name): @\(Cast.ada.name) \(Cast.Messages.whichChest)", mark: .mention(1))
  private static let three = [VoicePerson(person: mira, speaking: true), VoicePerson(person: sam, sharing: true), VoicePerson(person: bjorn, voice: .muted)]

  private static let rows: [Fixture] = [
    page("K-2-rows", .channels([
      .channel(ChannelRow(id: "rest", name: Cast.Channels.general)), .channel(unread), .channel(loot), .channel(ChannelRow(id: "selected", name: Cast.Channels.general)),
      .channel(ChannelRow(id: "officers", name: Cast.Channels.officers, isPrivate: true)), .channel(ChannelRow(id: "patch-notes", name: Cast.Channels.patchNotes, muted: true)),
      .voice(VoiceRow(id: "lounge", name: Cast.Rooms.lounge, people: three)), .channel(ChannelRow(id: "long", name: Cast.Channels.longName, mark: .new(12))),
    ], selected: "selected")),
    page("K-2-rows:part=categories", .categories([
      .category(CategoryRow(id: "raids", name: Cast.Categories.raids, shown: 2, total: 2)), .channel(loot), .channel(ChannelRow(id: "planning", name: Cast.Channels.planning, checking: true)),
      .category(CategoryRow(id: "archive", name: Cast.Categories.archive, folded: true, shown: 0, total: 2)),
    ], [
      .voice(VoiceRow(id: "lounge", name: Cast.Rooms.lounge, people: three + [VoicePerson(person: lin, voice: .deafened), VoicePerson(person: ada, you: true)])),
      .voice(VoiceRow(id: "afk", name: Cast.Rooms.afk, isAfk: true)),
    ])),
    page("K-2-rows:part=dms", .dms([
      DmRow(id: "mira", people: [mira], title: Cast.mira.name, preview: .message(by: nil, text: Cast.Messages.sendTheMap), time: "20:14", mark: .new(2)),
      DmRow(id: "bjorn", people: [Person(Cast.bjorn, .idle)], title: Cast.bjorn.name, preview: .message(by: .you, text: Cast.Messages.atTheBridge), time: "18:02"),
      DmRow(id: "kari", people: [Person(Cast.kari, .offline)], title: Cast.kari.name, preview: .message(by: nil, text: Cast.Messages.patchNotes), time: Cast.times[2], muted: true),
      DmRow(id: "group", people: [sam, lin], title: "\(Cast.sam.name), \(Cast.lin.name), \(Cast.tor.name)", preview: .message(by: .person(Cast.lin.name), text: Cast.Messages.whichChest), time: Cast.times[0], mark: .mention(1)),
      DmRow(id: "call", people: [sam], title: Cast.sam.name, preview: .message(by: nil, text: Cast.Messages.hello), time: "19:41", callTime: "02:14"),
      DmRow(id: "long", people: [Person(id: "long", name: Cast.Profiles.longName, handle: "max", initials: AvatarRule.initials(of: Cast.Profiles.longName))], title: Cast.Profiles.longName, preview: .nothingYet, time: Cast.times[1]),
    ])),
    page("K-2-rows:part=members", .members([
      MemberRow(person: ada, you: true), MemberRow(person: mira, isOwner: true), MemberRow(person: Person(Cast.sam, .doNotDisturb)), MemberRow(person: Person(Cast.bjorn, .idle)),
      MemberRow(person: Person(Cast.rota)), MemberRow(person: Person(Cast.kari, .offline)),
    ])),
    page("K-2-rows:part=settings", .settings(codes: Progress(done: 8, total: 10), sync: true, previews: false)),
    page("K-2-rows:part=choices", .choices(chosen: 0, ticked: [true, false], volume: 100)),
    page("K-2-rows:part=fields", .fields(name: Cast.ada.handle, password: Cast.Secrets.password, address: Cast.Invites.badAddress)),
    page("K-2-rows:part=buttons", .buttons),
    page("K-2-rows:part=chips", .chips(
      [thumbs, Reaction(id: "party", sign: .text("🎉"), name: Cast.Reactions.party, count: 1), Reaction(id: "gg", sign: .picture(PictureRef(id: Cast.Emoji.gg)), name: Cast.Emoji.gg, count: 2)],
      thread,
      MessageRow(id: "chips", author: mira, time: "20:11", startsGroup: false, body: .text([.mention(name: Cast.ada.name, you: true), .plain(" the map is in "), .channelLink(Cast.Channels.loot), .plain(", see "), .link(Cast.Links.map), .plain(" and ask "), .mention(name: Cast.bjorn.name, you: false)]), actions: others))),
    page("K-2-rows:part=swipe", .swipes(MessageRow(id: "swiped", author: mira, time: "20:11", body: text(Cast.Messages.packingList), actions: others), unread)),
  ]

  private static let thumbs = Reaction(id: "thumbs", sign: .text("👍"), name: Cast.Reactions.thumbsUp, count: 3, yours: true)
  private static let thread = ThreadChip(replies: 2, last: "20:14")

  // MARK: 3

  private static let others: [MessageActionKind] = [.reply, .replyInThread, .copyText, .markUnread, .report, .block]
  private static let own: [MessageActionKind] = [.reply, .replyInThread, .copyText, .markUnread, .edit, .delete]
  private static let unsent: [MessageActionKind] = [.copyText, .retry, .discard]
  private static func text(_ text: String) -> MessageBody { .text([.plain(text)]) }
  private static func mine(_ id: String, _ time: String, _ text: String, _ marks: Set<MessageMark> = [], _ actions: [MessageActionKind] = own) -> MessageRow {
    MessageRow(id: id, author: ada, own: true, time: time, body: self.text(text), marks: marks, actions: actions)
  }

  private static let recent = [
    EmojiSign(id: "thumbs", sign: .text("👍"), name: Cast.Reactions.thumbsUp), EmojiSign(id: "heart", sign: .text("❤️"), name: Cast.Reactions.heart), EmojiSign(id: "laughing", sign: .text("😂"), name: Cast.Reactions.laughing),
    EmojiSign(id: "party", sign: .text("🎉"), name: Cast.Reactions.party), EmojiSign(id: "eyes", sign: .text("👀"), name: Cast.Reactions.eyes),
  ]

  private static let messages: [Fixture] = [
    page("K-3-messages", .messages([
      MessageRow(id: "first", author: bjorn, time: "19:52", body: text(Cast.Messages.raidTonight), reactions: [thumbs, Reaction(id: "party", sign: .text("🎉"), name: Cast.Reactions.party, count: 1)], thread: thread, actions: others),
      MessageRow(id: "next", author: bjorn, time: "19:53", startsGroup: false, body: text(Cast.Messages.hello), actions: others),
      MessageRow(id: "mention", author: mira, time: "19:53", body: .text([.mention(name: Cast.ada.name, you: true), .plain(" the map from saturday is in "), .channelLink(Cast.Channels.loot)]), marks: [.pinned], actions: others),
      mine("edited", "19:54", Cast.Messages.shields, [.edited]),
      MessageRow(id: "reply", author: sam, time: "19:58", body: text(Cast.Messages.thursdayItIs), replyTo: .to(name: Cast.mira.name, text: Cast.Messages.thursdayWorks), actions: others),
      MessageRow(id: "reply-gone", author: Person(Cast.rota), time: "20:00", body: text(Cast.Messages.rotaIsUp), replyTo: .deleted, actions: others),
      MessageRow(id: "spoiler", author: lin, time: "20:02", body: .text([.spoiler(Cast.Messages.bossDrops), .plain(" "), .code(Cast.Emoji.loot), .plain(" "), .emoji(PictureRef(id: Cast.Emoji.gg), name: Cast.Emoji.gg)]), actions: others),
      MessageRow(id: "shared", author: Person(Cast.kari, .offline), time: Cast.times[5], body: text(Cast.Messages.foundIt), marks: [.shared(by: Cast.mira.name)], actions: others),
      mine("sending", "20:14", Cast.Messages.agreed, [.sending], [.copyText]),
      mine("waiting", "20:15", Cast.Messages.atTheBridge, [.waitingForConnection], [.copyText, .discard]),
      mine("failed", "20:16", Cast.Messages.bringTheRope, [.notSent], unsent),
      MessageRow(id: "deleted", author: bjorn, time: "20:17", body: .deleted), MessageRow(id: "unreadable", author: bjorn, time: "20:18", body: .unreadable),
      MessageRow(id: "blocked", author: Person(Cast.vex), time: "20:19", body: .blocked(shown: nil), actions: [.report]),
      MessageRow(id: "blocked-shown", author: Person(Cast.vex), time: "20:20", body: .blocked(shown: [.plain(Cast.Messages.cheapGold)]), actions: [.report]),
    ])),
    page("K-3-messages:part=attachments", .attachments([
      MessageRow(id: "grid", author: mira, time: "20:21", body: text(Cast.Messages.fourPictures), files: pictures, actions: others),
      MessageRow(id: "one", author: bjorn, time: "20:22", body: text(Cast.Messages.bridgeAtSunset), files: [FileCard(id: "sunset", name: Cast.Files.sunset, size: "1.8 MB", picture: sunset)], actions: others),
      MessageRow(id: "files", author: sam, time: "20:23", body: text(Cast.Messages.andThePlan), files: [
        FileCard(id: "plan", name: Cast.Files.plan, size: "1.2 MB"), FileCard(id: "recording", name: Cast.Files.recording, size: "310 MB", state: .tooLargeToOpen),
        FileCard(id: "old", name: Cast.Files.oldMap, size: "2.1 MB", state: .gone), FileCard(id: "video", name: Cast.Files.video, size: "18 MB", state: .cannotPlay),
      ], actions: others),
      MessageRow(id: "link", author: lin, time: "20:24", body: .text([.link(Cast.Links.map)]), preview: .ready(site: Cast.Hosts.maps, title: Cast.Links.mapTitle, text: Cast.Links.mapText, picture: map, link: Cast.Links.map), actions: others),
      MessageRow(id: "guide", author: lin, time: "20:25", body: .text([.link(Cast.Links.guide)]), preview: .ready(site: Cast.Hosts.wiki, title: Cast.Links.guideTitle, text: Cast.Links.guideText, picture: nil, link: Cast.Links.guide), actions: others),
      MessageRow(id: "fetching", author: ada, own: true, time: "20:26", body: .text([.link(Cast.Links.map)]), preview: .fetching, actions: own),
    ])),
    page("K-3-messages:part=field", .composer([
      .open(OpenField(place: .channel(Cast.Channels.general))),
      .open(OpenField(text: Cast.Messages.foundIt, place: .dm(Cast.mira.name), reply: .to(name: Cast.mira.name, text: Cast.Messages.sendTheMap))),
      .open(OpenField(text: Cast.Drafts.shieldsAndRope, place: .channel(Cast.Channels.general), editing: true)),
      .open(OpenField(text: Cast.Drafts.mention, place: .thread, suggestions: [Suggestion(id: "mira", what: .person(mira)), Suggestion(id: "everyone", what: .everyone)])),
      .open(OpenField(text: Cast.Drafts.nearTheLimit, place: .channel(Cast.Channels.general), left: 120)), .open(OpenField(text: Cast.Drafts.overTheLimit, place: .channel(Cast.Channels.general), left: -14)),
      .open(OpenField(place: .channel(Cast.Channels.general), files: [
        FileCard(id: "a", name: Cast.Files.map, size: "2.4 MB", picture: map), FileCard(id: "b", name: Cast.Files.plan, size: "1.2 MB", state: .uploading(Progress(done: 45, total: 100))),
        FileCard(id: "c", name: Cast.Files.sunset, size: "1.8 MB", picture: sunset, state: .failed(code: Cast.Technical.error)), FileCard(id: "d", name: Cast.Files.tooLarge, size: "48 MB", state: .tooLargeToSend),
      ])),
      .open(OpenField(text: Cast.Messages.hello, place: .channel(Cast.Channels.general), slowFor: "0:42")),
      .closed(.onlySomeMayPost(channel: Cast.Channels.announcements)), .closed(.mayNotWrite(channel: Cast.Channels.general)), .closed(.timedOut(until: Cast.times[9])),
      .closed(.safety(.personChanged(name: Cast.mira.name))), .closed(.safety(.unknownDevice)), .closed(.needsUpdate),
    ])),
    page("K-3-messages:part=actions", .messageSheet(MessageRow(id: "hers", author: mira, time: "20:11", body: text(Cast.Messages.packingList), actions: others), recent: recent)),
    page("K-3-messages:part=attach", .attach),
    page("K-3-messages:part=emoji", .emoji(EmojiState(tab: .recent, server: Cast.midgard.name, signs: recent + [
      EmojiSign(id: Cast.Emoji.gg, sign: .picture(PictureRef(id: Cast.Emoji.gg)), name: Cast.Emoji.gg), EmojiSign(id: Cast.Emoji.troll, sign: .picture(PictureRef(id: Cast.Emoji.troll)), name: Cast.Emoji.troll),
      EmojiSign(id: Cast.Emoji.loot, sign: .picture(PictureRef(id: Cast.Emoji.loot)), name: Cast.Emoji.loot), EmojiSign(id: Cast.Emoji.rip, sign: .picture(PictureRef(id: Cast.Emoji.rip)), name: Cast.Emoji.rip),
    ]))),
  ]

  private static let pictures: [FileCard] = (1...10).map { at in
    FileCard(id: "picture \(at)", name: Cast.Files.map, size: "14 MB", picture: [map, sunset, oldMap][at % 3], state: at == 1 ? .waitsForTap : at == 2 ? .notSaved : .ready)
  }

  // MARK: 4

  private static let sheets: [Fixture] = [
    page("K-4-sheets", .sheet(.small)), page("K-4-sheets:part=half", .sheet(.half)), page("K-4-sheets:part=full", .sheet(.full)),
    page("K-4-sheets:part=question", .question), page("K-4-sheets:part=explainer", .explainer(room: Cast.Rooms.lounge)),
    page("K-4-sheets:part=toast", .toasts([
      Toast(id: "1", says: .didNotWork(code: Cast.Technical.error)), Toast(id: "2", says: .blocked(name: Cast.tor.name)), Toast(id: "3", says: .noLongerInRoom(Cast.Rooms.lounge)), Toast(id: "4", says: .filesTooLarge),
    ], [.direct(person: Cast.mira.name), .mention(person: Cast.lin.name, channel: Cast.Channels.loot, server: Cast.midgard.name)], [mira, lin])),
    page("K-4-sheets:part=empty", .empty), page("K-4-sheets:part=steps", .step(Progress(done: 3, total: 6))),
  ]

  // MARK: 5

  private static func share(_ id: String, hasSound: Bool = true, isCamera: Bool = false, lowered: Bool = false, watchers: Int = 3, _ phase: TilePhase = .live) -> StageTileState {
    StageTileState(id: id, by: Cast.sam.name, picture: screen, isCamera: isCamera, quality: lowered ? Cast.Technical.lowerQuality : Cast.Technical.quality, lowered: lowered, watchers: watchers, phase: phase, hasSound: hasSound)
  }

  private static let calls: [Fixture] = [
    page("K-5-calls", .dock),
    page("K-5-calls:part=people", .people([
      VoicePerson(person: ada, you: true), VoicePerson(person: mira, speaking: true), VoicePerson(person: sam, voice: .muted), VoicePerson(person: bjorn, voice: .deafened), VoicePerson(person: lin, voice: .idle),
    ])),
    page("K-5-calls:part=stage", .stage([share("live"), share("starting", hasSound: false, .starting), share("paused", lowered: true, .paused), share("camera", hasSound: false, isCamera: true, watchers: 0)], volume: 80)),
    page("K-5-calls:part=outputs", .outputs(OutputState(outputs: [
      Output(id: "speaker", way: .speaker, inUse: true), Output(id: "earpiece", way: .earpiece), Output(id: "earbuds", way: .bluetooth(name: Cast.Devices.earbuds)), Output(id: "wired", way: .wired),
    ]))),
    page("K-5-calls:part=floating", .floating(share("small"))), page("K-5-calls:part=camera", .camera(PictureRef(id: "own-camera"))),
  ]

  // MARK: 6

  private static let system: [Fixture] = [page("K-6-system:part=icon", .icon), page("K-6-system:part=launch", .launch)]
}
