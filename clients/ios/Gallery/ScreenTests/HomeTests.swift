import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

/// Home: its channels, the list of servers, and the sheets over both.
@MainActor @Suite(.serialized) struct HomeTests {
  private let loot = idOf(Cast.Channels.loot), bridge = Cast.bridgeWatch.at.instance
  private let small = CGSize(width: 360, height: 640)

  private func played(_ change: (inout HomeState) -> Void) -> Played<HomeState, HomeAction> {
    var state = Fixtures.atHome
    change(&state)
    return Played(state)
  }
  private func open(_ model: Played<HomeState, HomeAction>, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844)) async -> Hosted { await Hosted(HomeState.screen(model), text: text, size: size) }
  private func asking(_ sheet: HomeSheet, over servers: ServersState? = nil) -> Played<HomeState, HomeAction> { played { ($0.sheet, $0.servers) = (sheet, servers) } }
  private func act(_ page: Hosted, _ label: String, _ action: String) throws {
    let element = try page.stop(label).element, offered = try #require(element.accessibilityCustomActions?.first { $0.name == action }, "\(label) offers no \(action)")
    _ = offered.actionHandler?(offered)
  }

  // MARK: The channels

  @Test func aLoadingListKeepsItsHeaderAndTabs() async throws {
    let model = played { $0.rows = .loading }, page = await open(model)
    for stop in ["Search", "You", "Midgard Crew. Switch server. 2 mentions in other servers"] { try await page.press(stop) }
    #expect(model.sent == [.search, .tab(.you), .openServers])
  }

  /// Channels and servers come from several instances and lists.
  @Test func whatComesTwiceIsShownOnce() async throws {
    let row = HomeRow.channel(ChannelRow(id: loot, name: "loot"))
    #expect(await open(played { $0.rows = .ready([row, row]) }).spoken.filter { $0.hasPrefix("loot") }.count == 1)
    var servers = Fixtures.servers
    let one = try #require(servers.groups.first)
    servers.groups = [InstanceGroup(instance: one.instance, handle: one.handle, reachable: true, servers: [one.servers[0], one.servers[0]]), one]
    let page = await open(played { $0.servers = servers })
    #expect(page.stops.filter { $0.label == one.servers[0].name || $0.label.hasPrefix(one.servers[0].name + ",") }.count == 1, "\(page.spoken)")
  }

  @Test func aRowThatIsStillCheckedShowsNoFalseCount() async throws {
    let page = await open(played { $0.rows = .ready([.channel(ChannelRow(id: loot, name: "loot", mark: .new(9), checking: true))]) }), row = try page.stop("loot, channel")
    #expect(row.value.contains("checking with the server…") && !page.spoken.contains { $0.contains("9") })
    #expect(row.element.accessibilityCustomActions?.map(\.name) == ["Channel actions"], "nothing is known to be unread")
  }

  @Test func aMutedChannelSaysSoAndShowsNoCount() async throws {
    let page = await open(played { $0.rows = .ready([.channel(ChannelRow(id: loot, name: "general", mark: .new(3), muted: true))]) })
    #expect(try page.stop("general, channel").value == "muted", "\(page.spoken)")
  }

  @Test func aFoldedCategoryKeepsItsUnreadChannels() async throws {
    let page = try await Hosted.open("C-2.2", size: CGSize(width: 390, height: 2000))
    for stop in ["Raids · 2 of 6 shown", "loot, channel", "planning, channel"] { #expect(page.spoken.contains { $0.hasPrefix(stop) }, "\(page.spoken)") }
    #expect(!page.spoken.contains { $0.hasPrefix("patch-notes") })
    try await page.press("Raids · 2 of 6 shown")
    #expect(page.spoken.contains { $0.hasPrefix("patch-notes") })
  }

  @Test func aHundredChannelsScrollUnderTheHeader() async throws {
    let rows = (0..<100).map { HomeRow.channel(ChannelRow(id: idOf("\($0)"), name: "channel \($0)")) }
    let page = await open(played { $0.rows = .ready(rows) })
    #expect(page.stops.count < 80, "\(page.stops.count)")
    let list = try #require(page.views(UIScrollView.self).last)
    list.setContentOffset(CGPoint(x: 0, y: list.contentSize.height - list.bounds.height + list.adjustedContentInset.bottom), animated: false)
    await page.settle(frames: 10)
    for stop in ["channel 99, channel", "Midgard Crew. Switch server. 2 mentions in other servers", "Home", "You"] { #expect(page.stops.contains { $0.label == stop }, "\(page.spoken)") }
  }

  /// Also one with the same name, and without a loading page between. What only changes the count or the rows leaves the list where it is.
  @Test func anotherServerBeginsAtItsTop() async throws {
    func rows(_ count: Int) -> HomeRows { .ready((0..<count).map { .channel(ChannelRow(id: idOf("\($0)"), name: "channel \($0)")) }) }
    func head(_ id: String, online: Int) -> ServerHead { ServerHead(id: idOf(id), name: "Twin", online: online, inVoice: 0) }
    let model = played { ($0.server, $0.rows) = (head("1", online: 1), rows(100)) }, page = await open(model)
    func place() throws -> CGFloat { try #require(page.views(UIScrollView.self).last).contentOffset.y }
    try #require(page.views(UIScrollView.self).last).setContentOffset(CGPoint(x: 0, y: 900), animated: false)
    await page.settle()
    (model.state.server, model.state.rows) = (head("1", online: 2), rows(101))
    await page.settle()
    #expect(try place() == 900)
    (model.state.server, model.state.rows) = (head("2", online: 2), rows(100))
    await page.settle()
    let top = try place()
    #expect(top <= 0 && page.stops.contains { $0.label == "channel 0, channel" }, "\(top)")
  }

  @Test func aServerWithNobodyInVoiceDoesNotCountThem() async throws {
    let page = try await Hosted.open("C-2.1")
    #expect(page.spoken.contains("2 online"), "\(page.spoken)")
    try await page.press("Dismiss")
    #expect(!page.spoken.contains { $0.contains("no longer in") })
  }

  // MARK: The servers

  @Test func oneInstanceIsNotNamed() async throws {
    let page = await open(played { $0.servers = ServersState(groups: Array(Fixtures.servers.groups.prefix(1))) })
    #expect(!page.spoken.contains { $0.contains(Cast.midgard.host) || $0.contains("@ada") } && page.stops.contains { $0.label == "Vanaheim" }, "\(page.spoken)")
    #expect(try await Hosted.open("Servers").spoken.contains { $0.contains(Cast.midgard.host) })
  }

  @Test func anUnreachableInstanceDoesNotGreyTheOthers() async throws {
    let page = try await Hosted.open("C-5.1"), said = page.spoken
    #expect(said.contains("Can’t be reached right now. Last connected 19:40.") && said.contains("Bridge Watch · direct messages stay readable"), "\(said)")
    #expect(said.contains("Midgard Crew · 4 online · 3 in voice · Open now") && said.contains("Vanaheim · 2 online") && said.filter { $0.contains("stay readable") }.count == 1)
    // At the left edge of the tile, beside its letters.
    let picture = Picture(page)
    let full = try ["Vanaheim", "Bridge Watch"].map { name in
      let row = try page.stop(name).frame
      return !picture.places(of: Colors.hover, in: CGRect(x: row.minX + Sizes.dropdownRowPadding + 3, y: row.midY - 2, width: 3, height: 4), within: 1).isEmpty
    }
    #expect(full == [true, false])
  }

  /// Not a time that nobody knows, and not as if all were well.
  @Test func anInstanceThatNeverAnsweredIsSaidToo() async throws {
    let said = try await Hosted.open("States-C-5:state=never").spoken
    #expect(said.contains("Can’t be reached right now.") && said.contains("Bridge Watch · direct messages stay readable"), "\(said)")
  }

  /// Each instance picks its own ids, and one can pick those of another on purpose.
  @Test func twoInstancesMayUseTheSameId() async throws {
    let mine = idOf("1"), theirs = RemoteId(bridge, "1")
    let twins = ServersState(groups: zip(Fixtures.servers.groups, [(mine, "Mine"), (theirs, "Theirs")]).map { group, one in InstanceGroup(instance: group.instance, handle: group.handle, servers: [ServerRow(id: one.0, name: one.1, initials: "A")]) })
    let model = played { $0.servers = twins }, page = await open(model)
    for name in ["Theirs", "Mine"] {
      try await page.press(name)
      try act(page, name, "Server actions")
    }
    #expect(model.sent == [.openServer(id: theirs), .serverActions(id: theirs), .openServer(id: mine), .serverActions(id: mine)])
    let sheet = asking(.server(id: theirs, name: "Theirs", isUnread: true, muted: false), over: twins), actions = await open(sheet)
    for row in ["Mark as read", "Mute server", "Notify", "Leave Theirs"] { try await actions.press(row) }
    let leave = asking(.leave(id: theirs, server: "Theirs", .asked), over: twins)
    try await open(leave).press("Leave")
    #expect(sheet.sent + leave.sent == [.markRead(id: theirs), .mute(id: theirs, on: true), .askNotify(id: theirs), .askLeave(id: theirs), .leave(id: theirs)])
  }

  /// Without the arrow nothing shows that the name opens a list. With large text it stands below the name, and the mark beside it.
  @Test(arguments: [1, 1.5, 2, 3.1], [true, false]) func theArrowBesideTheNameStaysAtEverySize(text: Double, isOpen: Bool) async throws {
    let page = await open(played { $0.servers = isOpen ? Fixtures.servers : nil }, text: text, size: small), picture = Picture(page), look = Palette(contrast: false)
    let name = try #require(page.stops.first { $0.label.hasPrefix("Midgard Crew. ") }).frame, line = page.stops.first { $0.label.contains("online") && $0.traits.contains(.staticText) }?.frame
    let mark = picture.places(of: Colors.warn, in: name)
    // Closed, the sign stands between the name and the mark, or both of them below the line.
    let side = Sizes.serverSwitchMark + 2, sign = isOpen ? name : text < 1.5 ? CGRect(x: (mark.map(\.x).min() ?? 0) - Sizes.serverSwitchGap - side, y: name.minY, width: side + 1, height: name.height)
      : CGRect(x: name.minX, y: try #require(line).maxY, width: name.width, height: name.maxY - (line?.maxY ?? 0) + 1)
    let arrow = picture.places(of: isOpen ? look.accentSign : Colors.textStrong, in: sign)
    let ring = try #require(arrow.isEmpty ? nil : picture.box(of: isOpen ? look.accentSign : look.controlEdge, in: sign, around: arrow))
    #expect(arrow.filter { ring.insetBy(dx: ring.width / 4, dy: ring.height / 4).contains($0) }.count > 10, "\(ring)")
    #expect(mark.isEmpty == isOpen && (isOpen || text < 1.5 || mark.allSatisfy { $0.y >= sign.minY }), "how often elsewhere: the open list says it itself")
  }

  /// What is unread stands out by its weight, and what is open the most.
  @Test func theNamesOfServersWeighWhatIsUnread() async throws {
    let rows = [("a", Mark.none), ("b", .new(1)), ("c", .mention(1))].map { ServerRow(id: idOf($0), name: "Millennium", initials: "M", mark: $1) }
    let page = await open(played { $0.servers = ServersState(groups: [InstanceGroup(instance: Cast.midgard.at.instance, handle: "ada", servers: rows)]) }), picture = Picture(page)
    let ink = page.stops.filter { $0.label == "Millennium" }.map { row in
      let left = row.frame.minX + Sizes.dropdownRowPadding + Sizes.serverTile + Sizes.dropdownRowGap
      return picture.places(of: Colors.textStrong, in: CGRect(x: left, y: row.frame.minY, width: 100, height: row.frame.height), within: 40).count
    }
    #expect(ink.count == 3 && ink[0] < ink[1] && ink[1] < ink[2], "\(ink)")
  }

  @Test func aMutedServerCountsOnlyMentions() async throws {
    let rows = [("a", Mark.new(3)), ("b", .mention(2))].map { ServerRow(id: idOf($0), name: "Quiet \($0)", initials: "Q", mark: $1, muted: true) }
    let page = await open(played { $0.servers = ServersState(groups: [InstanceGroup(instance: Cast.midgard.at.instance, handle: "ada", servers: rows)]) })
    #expect(try page.stop("Quiet a").value == "muted" && page.stop("Quiet b").value == "2 mentions · muted", "\(page.spoken)")
  }

  /// Green says that who is online is known.
  @Test func theDotIsGreenOnlyWhileTheListIsThere() async throws {
    for (rows, isGreen) in [(Fixtures.atHome.rows, true), (.loading, false), (.failed, false)] {
      let page = await open(played { ($0.rows, $0.server) = (rows, ServerHead(id: "1", name: "Midgard Crew", online: 1, inVoice: 0, writesAs: "ada")) })
      let header = try #require(page.stops.first { $0.label.hasPrefix("Midgard Crew. ") }).frame
      #expect(Picture(page).places(of: Colors.live, in: header).isEmpty != isGreen, "\(rows)")
    }
  }

  @Test func theListOfServersHidesWhatIsUnderIt() async throws {
    let model = played { $0.servers = Fixtures.servers }, page = await open(model)
    for under in ["general, channel", "Search", "Activity"] { #expect(!page.stops.contains { $0.label.hasPrefix(under) }, "\(page.spoken)") }
    // The reader who opened the list is at the header still, and one who went on is in the list.
    for place in ["Midgard Crew. Close the server list", "Vanaheim"] { #expect(try page.escape(from: page.stop(place)), "\(place)") }
    try await page.press("Midgard Crew. Close the server list")
    #expect(model.sent == [.closeServers, .closeServers, .closeServers])
    model.state.servers = nil
    await page.settle()
    _ = try page.escape(from: page.stop("Search"))
    #expect(model.sent.count == 3, "there is nothing to close")
  }

  @Test func theListLeadsOn() async throws {
    let model = played { $0.servers = Fixtures.servers }, page = await open(model)
    for stop in ["Vanaheim", "Join a server", "Add an instance"] { try await page.press(stop) }
    #expect(model.sent == [.openServer(id: Cast.vanaheim.at), .joinServer, .addInstance])
  }

  @Test func theSwitchToAnotherAccountIsSaid() async throws {
    let page = try await Hosted.open("Servers")
    try await page.press("Bridge Watch")
    #expect(page.spoken.contains { $0.hasPrefix("Bridge Watch. Switch server") } && page.spoken.contains { $0.plain == "as @ada_bw" }, "\(page.spoken)")
  }

  /// Many servers and the largest text on a low phone: the last row can be reached, and pressed.
  @Test(arguments: [CGSize(width: 360, height: 640), CGSize(width: 640, height: 360)]) func aLongListOfServersScrolls(size: CGSize) async throws {
    let many = InstanceGroup(instance: Cast.midgard.at.instance, handle: "ada", servers: (0..<60).map { ServerRow(id: idOf("\($0)"), name: "Server \($0)", initials: "S") })
    let model = played { $0.servers = ServersState(groups: [many, Fixtures.servers.groups[1]]) }, page = await open(model, text: 2, size: size)
    #expect(page.stops.count < 40, "\(page.stops.count)")
    let list = try #require(page.views(UIScrollView.self).last)
    // As far at once as a finger moves it: what is not built yet has only a guessed height.
    for _ in 0..<200 where !page.stops.contains(where: { $0.label == "Add an instance" }) {
      list.setContentOffset(CGPoint(x: 0, y: list.contentOffset.y + list.bounds.height * 0.8), animated: false)
      await page.settle(frames: 2)
    }
    try await page.scroll(to: page.stop("Add an instance").frame)
    let last = try page.stop("Add an instance")
    #expect(page.window.bounds.contains(last.frame), "\(last.frame)")
    try await page.press("Add an instance")
    #expect(model.sent == [.addInstance])
  }

  // MARK: The sheets

  @Test func aSheetOffersWhatFits() async throws {
    let channel = asking(.channel(id: loot, name: "loot", server: "Midgard Crew", isUnread: false, muted: true, notify: .nothing)), page = await open(channel)
    #expect(page.spoken == ["Channel actions · 4 actions", "loot · Midgard Crew", "Unmute", "Notify · nothing", "Pinned messages", "Copy link"])
    for row in ["Unmute", "Notify", "Pinned messages", "Copy link"] { try await page.press(row) }
    #expect(channel.sent == [.mute(id: loot, on: false), .askNotify(id: loot), .openPins(id: loot), .copyLink(id: loot)])
    let id = Cast.vanaheim.at, server = asking(.server(id: id, name: "Vanaheim", isUnread: true, muted: false), over: Fixtures.servers), other = await open(server)
    #expect(other.spoken == ["Server actions · 4 actions", "Vanaheim", "Mark as read", "Mute server", "Notify", "Leave Vanaheim · You can rejoin with a new invite."])
  }

  @Test func oneOfTheChoicesIsChosen() async throws {
    let page = try await Hosted.open("C-3.2")
    func chosen() -> [String] { page.stops.filter { $0.traits.contains(.selected) }.map(\.label) }
    #expect(chosen() == ["Notify: all messages"])
    try await page.press("Notify: default")
    #expect(chosen() == ["Notify: default"], "and the sheet is still there")
  }

  @Test func nobodyLeavesTwice() async throws {
    let id = Cast.vanaheim.at, model = asking(.leave(id: id, server: "Vanaheim", .asked)), page = await open(model)
    try await page.press("Leave")
    #expect(model.sent == [.leave(id: id)])
    model.state.sheet = .leave(id: id, server: "Vanaheim", .leaving)
    await page.settle()
    #expect(try page.isOff("Leaving…") && page.isOff("Cancel"))
    #expect(page.escape(), "the sheet hears it")
    #expect(model.sent.count == 1, "the instance has not answered")
    model.state.sheet = .leave(id: id, server: "Vanaheim", .failed(code: "E_INTERNAL"))
    await page.settle()
    #expect(page.spoken.contains { $0.contains("Could not leave (E_INTERNAL). Try again.") }, "\(page.spoken)")
    for button in ["Leave", "Cancel"] { try await page.press(button) }
    #expect(model.sent == [.leave(id: id), .leave(id: id), .closeSheet])
    model.state.sheet = .leave(id: id, server: "Vanaheim", .failed(code: "Call me"))
    await page.settle()
    #expect(!page.spoken.contains { $0.contains("Call me") })
  }

  /// The instance may have let the person go. Neither a failure nor a success is said.
  @Test func noAnswerToLeavingIsNoNo() async throws {
    let id = Cast.vanaheim.at, model = asking(.leave(id: id, server: "Vanaheim", .noAnswer)), page = await open(model)
    #expect(page.spoken.map(\.plain) == ["Leave Vanaheim?", "No answer yet. Dilla does not know whether you left.", "Try again", "Close"])
    for button in ["Try again", "Close"] { try await page.press(button) }
    #expect(model.sent == [.leave(id: id), .closeSheet])
  }

  /// The sheet stays the same one, so the reader is still at its button, and hears what came of it.
  @Test func whatCameOfLeavingIsTold() async throws {
    let id = Cast.vanaheim.at, owns = "You own Vanaheim, so you cannot leave it. Hand it to another member or delete it. Both are done in the desktop app."
    for (state, says, button) in [(LeaveState.noAnswer, "No answer yet. Dilla does not know whether you left.", "Try again"), (.owner, owns, "OK"), (.failed(code: "E_INTERNAL"), "Could not leave (E_INTERNAL). Try again.", "Leave")] {
      let heard = Heard(), reader = Reader(), model = asking(.leave(id: id, server: "Vanaheim", .leaving)), page = await Hosted(HomeState.screen(model), heard: heard, reader: reader)
      let before = try page.stop("Leaving…").element
      heard.said = []
      model.state.sheet = .leave(id: id, server: "Vanaheim", state)
      await page.settle()
      #expect(heard.said == [says])
      #expect(try page.stop(button).element === before, "\(button) is another element")
      #expect(reader.moves.isEmpty)
    }
  }

  /// Another sheet in the place of the first: the reader begins at its title. Closed, it is back where the first one was opened.
  @Test func aReaderBeginsAtTheTopOfAnotherSheet() async throws {
    let id = Cast.vanaheim.at, notify = NotifyChoiceState.server(name: "Vanaheim", choice: .all)
    let pairs: [(HomeSheet, HomeSheet, String)] = [
      (.server(id: id, name: "Vanaheim", isUnread: false, muted: false), .leave(id: id, server: "Vanaheim", .asked), "Leave Vanaheim?"), (.channel(id: loot, name: "loot", server: "Midgard Crew", isUnread: false, muted: false), .notify(id: loot, notify), "Notify"),
    ]
    for (first, then, title) in pairs {
      let reader = Reader(), model = played { _ in }, page = await Hosted(HomeState.screen(model), reader: reader), opener = try page.stop("Search").element
      reader.at = opener
      model.state.sheet = first
      await page.settle()
      #expect(reader.moves.count == 1)
      model.state.sheet = then
      await page.settle()
      #expect(reader.moves.count == 2 && reader.moves.last == .some(nil) && page.stops.first?.label.plain == title, "\(page.spoken)")
      model.state.sheet = nil
      await page.settle()
      #expect(reader.moves.count == 3 && reader.moves.last??.accessibilityLabel == "Search")
    }
  }

  /// The name of a server may have 255 letters. They scroll away, and never take the buttons with them.
  @Test(arguments: [CGSize(width: 320, height: 568), CGSize(width: 568, height: 320)], [1, 3.1]) func aLongNameLeavesRoomForTheButtons(size: CGSize, text: Double) async throws {
    let name = String(repeating: "Vanaheim", count: 32).prefix(255)
    for (state, buttons) in [(LeaveState.asked, ["Leave", "Cancel"]), (.noAnswer, ["Try again", "Close"]), (.owner, ["OK"])] {
      let page = await open(asking(.leave(id: Cast.vanaheim.at, server: String(name), state)), text: text, size: size), list = try #require(page.views(UIScrollView.self).last)
      #expect(try #require(page.stops.first).label.contains(name), "it is said, and first")
      let room = list.convert(list.bounds, to: nil).intersection(page.window.bounds)
      #expect(room.height > size.height / 4, "\(room)")
      for button in buttons {
        try await page.scroll(to: page.stop(button).frame)
        let frame = try page.stop(button).frame
        #expect(room.insetBy(dx: -1, dy: -1).contains(frame), "\(button) is at \(frame) in \(room)")
      }
    }
  }

  @Test func anOwnerIsNotOfferedToLeave() async throws {
    let actions = try await Hosted.open("States-C-4:state=owner").stops
    #expect(!actions.contains { $0.label.hasPrefix("Leave") || $0.spoken.contains("rejoin") })
    let owns = try #require(actions.first { $0.label == "You own Midgard Crew, so you cannot leave it." })
    #expect(!owns.traits.contains(.button))
    let question = try await Hosted.open("C-4.2")
    #expect(question.stops.filter { $0.traits.contains(.button) }.map(\.label) == ["OK"])
  }

  /// It would only fail.
  @Test func nobodyLeavesAServerThatCannotBeReached() async throws {
    let page = await open(asking(.server(id: Cast.bridgeWatch.at, name: "Bridge Watch", isUnread: false, muted: false, reachable: false)))
    let row = try #require(page.stops.first { $0.label.plain == "Leave Bridge Watch" }, "\(page.spoken)")
    #expect(row.traits.contains(.notEnabled) && row.value == "Can’t be reached right now.")
  }

  @Test func aChoiceThatWasNotKeptIsSaid() async throws {
    let page = await open(asking(.notify(id: loot, .channel(name: "loot", server: "Midgard Crew", choice: nil, serverChoice: .all), failed: "E_STORE")))
    #expect(page.spoken.contains { $0.contains("That did not work (E_STORE). Try again.") }, "\(page.spoken)")
  }

  /// What the board says of a channel it does not say of a whole server.
  @Test func onlyAChannelSaysWhenItNotifies() async throws {
    let sentence = "On this iPhone, channels notify only while Dilla is open."
    #expect(await open(asking(.notify(id: loot, .channel(name: "loot", server: "Midgard Crew", choice: nil, serverChoice: .all)))).spoken.contains(sentence))
    let server = await open(asking(.notify(id: Cast.vanaheim.at, .server(name: "Vanaheim", choice: .all))))
    #expect(!server.spoken.contains(sentence) && server.spoken.contains { $0.contains("mentions only") }, "\(server.spoken)")
  }

  // MARK: Removing an instance

  /// The line below the names is text, and nothing to do.
  @Test func onlyTheHeadingOfAnInstanceOffersRemove() async throws {
    let page = try await Hosted.open("C-5.1")
    let line = try #require(page.stops.first { $0.label.hasPrefix("Can’t be reached right now. Last connected") }, "\(page.spoken)")
    #expect(line.traits.contains(.staticText) && line.traits.isDisjoint(with: [.header, .button]) && line.element.accessibilityCustomActions?.isEmpty != false)
    #expect(page.stops.filter { $0.element.accessibilityCustomActions?.contains { $0.name == "Remove" } == true }.map { $0.traits.contains(.header) } == [true, true])
  }

  @Test func anInstanceIsRemovedAfterAQuestion() async throws {
    let list = played { $0.servers = Fixtures.servers }, heading = await open(list)
    let of = try #require(heading.stops.first { $0.label.contains(Cast.bridgeWatch.host) })
    #expect(of.traits.contains(.header) && of.element.accessibilityCustomActions?.map(\.name) == ["Remove"])
    try act(heading, of.label, "Remove")
    #expect(list.sent == [.askRemoveInstance(bridge)])
    let model = asking(.removeInstance(bridge, .asked)), page = await open(model)
    #expect(!page.spoken.contains { $0.contains("sign") }, "it does not sign out")
    try await page.press("Remove")
    model.state.sheet = .removeInstance(bridge, .removing)
    await page.settle()
    #expect(try page.isOff("Removing…") && page.isOff("Cancel"))
    #expect(page.escape(), "the sheet hears it")
    #expect(model.sent == [.removeInstance(bridge)])
    for (state, says) in [(RemoveState.keyKept, "This phone could not delete the key of \(Cast.bridgeWatch.host), so nothing was removed. Try again."), (.unfinished, "The removal is not finished. Remove it again in a moment.")] {
      model.sent = []
      model.state.sheet = .removeInstance(bridge, state)
      await page.settle()
      #expect(page.spoken.contains { $0.plain.contains(says) }, "\(page.spoken)")
      for button in ["Remove", "Cancel"] { try await page.press(button) }
      #expect(model.sent == [.removeInstance(bridge), .closeSheet])
    }
  }

  // MARK: The banners

  /// A list that did not come is the graver of the two, and the other is not forgotten.
  @Test func aRemovalWaitsBehindAFailedList() async throws {
    let model = played { ($0.rows, $0.removedFrom) = (.failed, "Midgard Crew") }, page = await open(model)
    #expect(page.spoken.contains { $0.contains("Couldn’t reach the server. Try again.") } && !page.spoken.contains { $0.contains("no longer in") }, "\(page.spoken)")
    model.state.rows = Fixtures.atHome.rows
    await page.settle()
    #expect(page.spoken.contains { $0.contains("no longer in") }, "\(page.spoken)")
  }

  @Test(arguments: [(HomeNotice.appTooOld, Words.shellBannerClientTooOld()), (.instanceTooOld, Words.shellBannerInstanceTooOld())]) func aNoticeSaysWhyTheListDidNotCome(notice: HomeNotice, words: String) async throws {
    let model = played { ($0.rows, $0.notice) = (.failed, notice) }, page = await open(model)
    #expect(page.spoken.contains(words) && !page.spoken.contains { $0.contains("Couldn’t reach") }, "\(page.spoken)")
    try await page.press("Try again")
    #expect(model.sent == [.tryAgain])
  }

  /// On the lowest phone with the largest text: no way out lies under an edge that nothing scrolls.
  @Test(arguments: [("States-C-5:state=failed", "Cancel"), ("States-C-4:state=noanswer", "Close"), ("C-4.1", "Cancel"), ("C-4.2", "OK"), ("C-5.2", "Cancel"), ("C-3.1", "Copy link"), ("C-3.2", "Notify: nothing")]) func theButtonsOfEachSheetAreReachable(id: String, button: String) async throws {
    let page = try await Hosted.open(id, text: 3.1, size: CGSize(width: 320, height: 568))
    try await page.scroll(to: page.stop(button).frame)
    let frame = try page.stop(button).frame
    #expect(page.window.bounds.insetBy(dx: -1, dy: -1).contains(frame), "\(frame)")
  }
}
