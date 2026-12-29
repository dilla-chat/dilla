import ScreenModels
import SwiftUI
import Testing

@testable import DillaUI
@testable import Gallery

/// One name that turns the letters after it, and one that runs from right to left, through everything that draws or says a name of
/// somebody. What is said has none of the signs that turn letters, neither the name's own nor ours; in a line of ours the name
/// stands in an isolate.
@MainActor @Suite(.serialized) struct OthersNamesTests {
  nonisolated static let names = ["ab\u{202E}cd", "שלום"]

  private func person(_ bad: String) -> Person { Person(id: "1", name: bad, handle: bad, initials: "AB", presence: .online) }

  private func turns(_ text: String) -> Bool { text.unicodeScalars.contains { (0x202A...0x202E).contains($0.value) || (0x2066...0x206F).contains($0.value) } }

  private func check(_ name: String, _ what: String, names: Int = 1, _ view: some View) async {
    let page = await Hosted(view), said = page.spoken
    #expect(said.filter { $0.contains(name.plain) }.count >= names, "\(what) does not say the name: \(said)")
    #expect(said.filter(turns) == [], "\(what)")
  }

  @Test(arguments: names) func whatIsSaidHasNoSignThatTurns(bad: String) async {
    let places = [CallPlace.room(name: bad, server: bad), .dm(title: bad)]
    for place in places { for state in CallBar.State.allCases { await check(bad, "the call bar \(state)", CallBarView(bar: CallBar(place: place, time: "1:02", state: state), open: {}, mute: {}, leave: {})) } }
    for news in [NewsLine.direct(person: bad), .mention(person: bad, channel: bad, server: bad)] { await check(bad, "the news", NewsLineView(news: news, person: person(bad), open: {})) }
    await check(bad, "the sound output", OutputSheet(state: OutputState(outputs: [Output(id: "1", way: .bluetooth(name: bad))]), choose: { _ in }, more: {}, onClose: {}))
    let head = ServerHead(name: "x", online: 1, inVoice: 0)
    let homes = [
      HomeState(server: head, rows: .ready([]), notice: .channelGone(bad)), HomeState(server: head, rows: .ready([]), removedFrom: bad), HomeState(server: ServerHead(name: "x", online: 1, inVoice: 0, writesAs: bad), rows: .ready([])),
      HomeState(server: head, rows: .ready([]), sheet: .channel(id: "1", name: bad, server: bad, isUnread: true, muted: false)), HomeState(server: head, rows: .ready([]), sheet: .server(id: "1", name: bad, isUnread: true, muted: false, isOwner: true)),
      HomeState(server: head, rows: .ready([]), sheet: .notify(id: "1", .channel(name: bad, server: bad, choice: nil, serverChoice: .all))), HomeState(server: head, rows: .ready([]), sheet: .leave(id: "1", server: bad, .asked)),
    ]
    for home in homes { await check(bad, "Home", HomeScreen(state: home, send: { _ in })) }
    await check(bad, "a banner", BannerView(kind: .news, text: "it is \(bad.isolated)", detail: "of \(bad.isolated)", button: ("to \(bad.isolated)", {})))
    await check(bad, "the explainer", names: 2, Explainer(icon: Icons.microphone, title: "in \(bad.isolated)", text: "of \(bad.isolated)", main: SheetAction(title: "x", action: {}), other: SheetAction(title: "y", action: {}), onClose: {}))
    await check(bad, "a question", names: 2, Question(title: "in \(bad.isolated)", text: "of \(bad.isolated)", main: SheetAction(title: "x", action: {}), onCancel: {}))
    await check(bad, "the servers", names: 2, ServersDropdown(state: ServersState(groups: [group(bad, "1"), InstanceGroup(instance: Host.of("y.example")!, handle: bad, servers: [])]), open: { _ in }, actions: { _ in }, remove: { _ in }) {})
    await check(bad, "a header", PhoneHeader(state: HeaderState(title: bad, person: person(bad)), back: {}, press: { _ in }))
    await check(bad, "a header with a line", PhoneHeader(state: HeaderState(title: "x", line: bad), back: {}, press: { _ in }))
    await check(bad, "a member", MemberRowView(row: MemberRow(person: person(bad)), open: {}, actions: {}))
    await check(bad, "the connection", ConnectionLineView(line: .connecting(node: bad)))
    await check(bad, "a channel", ChannelRowView(row: ChannelRow(id: "1", name: bad, last: LastMessage(author: bad, quote(bad)), mark: .new(1)), open: {}, actions: {}, markRead: {}))
    await check(bad, "a voice channel", VoiceRowView(row: VoiceRow(id: "1", name: bad, people: [VoicePerson(person: person(bad), sharing: true)]), isLive: true, open: {}, actions: {}))
    for isOpen in [true, false] { await check(bad, "the server's name", HomeHeader(name: bad, mentionsElsewhere: isOpen ? 0 : 1, line: nil, isLive: true, isOpen: isOpen, openServers: {}, search: {})) }
    for place in [FieldPlace.channel(bad)] { await check(bad, "the field", MessageField(state: .open(OpenField(place: place)), onAction: { _ in })) }
    for isCamera in [true, false] {
      let tile = StageTileState(id: "1", by: bad, picture: PictureRef(id: "screen"), isCamera: isCamera, quality: "x")
      await check(bad, "the stage", StageTile(tile: tile, controls: true, onAction: { _ in }))
      await check(bad, "the small picture", FloatingPicture(tile: tile, open: {}, stop: {}))
    }
    await check(bad, "files that wait", names: 2, FileTray(files: [.upload(id: "1", name: bad, picture: nil, .ready(size: "1 KB"))], retry: { _ in }, remove: { _ in }))
    let message = MessageRow(id: "1", author: person(bad), time: "19:52", body: .text([.plain(bad), .mention(id: "1", name: bad, you: false)]), replyTo: .to(author: bad, quote(bad)), reactions: [Reaction(.own(PictureRef(id: "1"), name: bad), count: 1)])
    await check(bad, "a message", MessageView(message: message, onAction: { _ in }))
    await check(bad, "a conversation", DmRowView(row: DmRow(id: "1", people: [person(bad)], title: bad, preview: .fromMember(name: bad, quote(bad)), time: "18:02"), open: {}, actions: {}, markRead: {}))
    await check(bad, "a person in the room", RoomPerson(person: VoicePerson(person: person(bad)), size: 60))
  }

  @Test(arguments: names) func aBannerIsAnnouncedPlain(bad: String) async {
    let heard = Heard()
    _ = await Hosted(BannerView(kind: .news, text: "it is \(bad.isolated)"), heard: heard)
    #expect(heard.said == ["it is \(bad.plain)"])
  }

  @Test(arguments: names) func whatIsSaidWhileSigningInHasNoSignThatTurns(bad: String) async {
    let row = InstanceRow(id: "1", host: bad, handle: bad)
    await check(bad, "the start", names: 2, StartScreen(state: StartState(instances: [row], checking: true, checkedHost: bad), send: { _ in }))
    let problems: [SignInProblem?] = [nil, .wrongPassword, .tooManyTries(seconds: 3), .passkeyClosed, .passkeyUnknown, .noSecondFactor, .noRecoveryData, .connectionDropped]
    for problem in problems { await check(bad, "sign in, \(String(describing: problem))", SignInScreen(state: SignInState(instance: bad, handle: bad, problem: problem), send: { _ in })) }
    await check(bad, "the instance's page", names: 2, SignInScreen(state: SignInState(instance: bad, handle: bad, passkey: .waiting), send: { _ in }))
    await check(bad, "the code", CodeScreen(state: CodeState(instance: bad, handle: bad), send: { _ in }))
    for problem in [KeyProblem?.none, .tooManyDevices] { await check(bad, "the key", AddDeviceScreen(state: AddDeviceState(instance: bad, handle: bad, problem: problem), send: { _ in })) }
    await check(bad, "done", names: 2, AddedScreen(state: AddedState(instance: bad, handle: bad, deviceName: bad), send: { _ in }))
  }

  /// The lines of ours, as they are drawn.
  @Test(arguments: names) func inALineOfOursANameStandsAlone(bad: String) {
    let alone = bad.isolated
    func bar(_ place: CallPlace, _ state: CallBar.State = .connected) -> CallBarView { CallBarView(bar: CallBar(place: place, time: "1:02", state: state), open: {}, mute: {}, leave: {}) }
    #expect(bar(.room(name: bad, server: bad)).detail == Words.j3RoomServer(room: alone, server: alone))
    #expect(bar(.dm(title: bad)).detail == Words.k3DmDuringCallWithNameTime(name: alone, time: "1:02"))
    #expect(bar(.dm(title: bad), .rejoining).title == Words.j3RejoiningRoom(room: alone))
    #expect(NewsLineView(news: .mention(person: bad, channel: bad, server: bad), person: nil, open: {}).place == Words.iMentionedYouChannelServer(channel: alone, server: alone))
    #expect(InstanceHeading(group: group(bad, "1"), remove: {}).line == "\("x.example".isolated) · \("@\(bad)".isolated)")
    #expect(MemberRowView(row: MemberRow(person: person(bad)), open: {}, actions: {}).line.contains("@\(bad)".isolated))
    #expect(PhoneHeader(state: HeaderState(title: "x", person: person(bad)), back: {}, press: { _ in }).line?.contains("@\(bad)".isolated) == true)
    #expect(SignInState(instance: bad, handle: bad).place == Words.a4InstanceName(instance: alone, name: alone))
    #expect(SignInState(instance: bad).title == Words.signinLoginTitle(instance: alone))
  }

  private func quote(_ text: String) -> Excerpt { MessageBody.text([.plain(text)]).excerpt()! }
  private func group(_ bad: String, _ id: String) -> InstanceGroup { InstanceGroup(instance: Host.of("x.example")!, handle: bad, servers: [ServerRow(id: RemoteId(Host.of("x.example")!, id), name: "x", initials: "X")]) }
}
