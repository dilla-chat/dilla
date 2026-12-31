import Testing

import ScreenFixtures
@testable import ScreenModels

/// Letters from right to left, vowel signs, and an emoji of several parts.
private let whole = ["שָׁלוֹם מי בא?", "مرحبا.pdf", "👩‍👩‍👧 ok", "می‌خواهم"]

/// Nothing that somebody has written turns or hides what stands around it. The cases are the desktop's own.
@Suite struct OthersWordsTests {
  @Test func theNameOfAFileShowsWhatItIs() {
    let cases = [
      ("report.pdf", "report.pdf"), ("../etc/passwd", ".._etc_passwd"), ("a\\b.txt", "a_b.txt"), ("\u{202E}gnp.exe", "gnp.exe"), ("\u{2066}x\u{2069}.png", "x.png"),
      ("invoice.pdf\u{200E}\u{200F}.exe", "invoice.pdf.exe"), ("photo.jpg\u{061C}.exe", "photo.jpg.exe"), ("report.pdf\u{206A}\u{206F}.exe", "report.pdf.exe"),
      ("tab\there", "tabhere"), ("\u{0085}x\u{007F}\u{009F}", "x"), ("  spaced  ", "spaced"), ("", "file"), ("\u{2066}\u{2069} \u{0000}", "file"),
      (String(repeating: "a", count: 300), String(repeating: "a", count: 255)), (String(repeating: "é", count: 200), String(repeating: "é", count: 127)),
      (String(repeating: "😀", count: 70), String(repeating: "😀", count: 63)),
    ] + whole.map { ($0, $0) }
    for (name, safe) in cases { #expect(Array(name.safeName(unnamed: "file").unicodeScalars) == Array(safe.unicodeScalars), "\(safe)") }
  }

  @Test func whatIsWhollyWrittenStaysWhole() {
    for text in whole { #expect(Array(text.plain.unicodeScalars) == Array(text.unicodeScalars)) }
    #expect("two\n\u{202E}lines\u{0007}".plain == "two\nlines")
    #expect(Array("a\u{2069}\u{202E}b\u{200F}\u{061C}\u{2066}\u{202A}c".isolated.unicodeScalars) == Array("\u{2068}abc\u{2069}".unicodeScalars))
  }

  @Test func onlyAnAddressThatIsShownAsItIsMayOpen() {
    let refused = [
      "", "javascript:alert(1)", "JaVaScRiPt:alert(1)", "data:text/html,<script>alert(1)</script>", "vbscript:x", "file:///etc/passwd", "blob:https://example.com/x", "ftp://example.com", "tel:+4631", "//example.com",
      "https://user:pw@example.com", "https://user@example.com", "https://", "https:///x", "http://exa\u{202E}mple.com", "https://example.com/\u{200B}x", "nohost", "https", "https://good.example\\@bad.example",
      "https://\u{0430}pple.com/login", "https://-x.example", "https://good.example:/x", "https://good.example:x", "https://[]", "https://[x]", "[::1]/x", "http\u{017F}://good.example", "https://\u{212A}.example",
      // Without a scheme it has to look like an address.
      "1.5", "20.15/x", "3.14:80", "user@good.example/x",
      "mailto:", "mailto:nobody", "mailto:@b.example", "mailto:a@", "mailto:a@b.example?attach=/etc/passwd", "mailto:a@b.example?body=x", "mailto:a@b.example,c@d.example", "mailto:?to=a@b.example",
      "mailto:a@b.example/x", "mailto:a@b@c.example", "mailto:a@-b.example", "mailto:a@b.example.", "mailto:\u{0430}@b.example",
      // A mail app would decode these.
      "mailto:a%2Cb@host", "mailto:a%40b@host", "mailto:a%3Fb@host", "mailto:a%0Ab@host", "mailto:a%b@host", "mailto:%@host",
    ]
    let unseen = [0x61C, 0x115F, 0x1160, 0x3164, 0xFFA0, 0xE0041, 0xE0000, 0x34F, 0x180E, 0x2800, 0x200D, 0xAD, 0xFFF9, 0x2060, 0x202E, 0x2028, 0x0A].compactMap(Unicode.Scalar.init(_:))
      .flatMap { ["https://good.example/\($0)x", "https://good.example/x\($0)", "https://go\($0)od.example/", "mailto:a\($0)@b.example"] }
    #expect((refused + unseen).filter { Link.of($0) != nil } == [])
    let opened = [
      ("https://example.com", "https://example.com", "example.com"), ("HTTP://example.com:8080/a?b=c#d", "HTTP://example.com:8080/a?b=c#d", "example.com"),
      ("https://xn--pple-43d.com/login", "https://xn--pple-43d.com/login", "xn--pple-43d.com"), ("https://[2001:db8::1]/x", "https://[2001:db8::1]/x", "[2001:db8::1]"),
      ("http://localhost:3000/", "http://localhost:3000/", "localhost"), ("https://example.com/räksmörgås", "https://example.com/räksmörgås", "example.com"),
      ("https://evil.example/?moc.elgoog//:sptth", "https://evil.example/?moc.elgoog//:sptth", "evil.example"), ("maps.midgard.example/bridge", "https://maps.midgard.example/bridge", "maps.midgard.example"),
      ("https://1.5", "https://1.5", "1.5"), ("1.example", "https://1.example", "1.example"),
      ("mailto:a@b.example", "mailto:a@b.example", "b.example"), ("mailto:a.b+c@host", "mailto:a.b+c@host", "host"), ("MailTo:a.b+c@localhost", "mailto:a.b+c@localhost", "localhost"),
    ]
    for (written, address, host) in opened {
      let link = Link.of(written)
      #expect(link?.shown == written)
      #expect(link?.address == address)
      #expect(link?.host == host)
    }
  }
}

@Suite struct MessageModelTests {
  @Test func aQuoteTellsNothingOfWhatIsHidden() {
    let spoiler = MessageBody.text([.plain("it drops "), .spoiler("a hat")])
    #expect(spoiler.excerpt()?.kind == .hidden)
    #expect(spoiler.excerpt(opened: Opened(hidden: [1]))?.kind == .text("it drops a hat"))
    #expect(spoiler.excerpt(opened: Opened(hidden: [0]))?.kind == .hidden)
    #expect(MessageBody.blocked(shown: nil).excerpt()?.kind == .blocked)
    #expect(MessageBody.blocked(shown: [.plain("gold")]).excerpt()?.kind == .text("gold"))
    #expect(MessageBody.deleted.excerpt() == nil)
    #expect(MessageBody.unreadable.excerpt() == nil)
    let spans: [Span] = [.mention(id: "m", name: "Sam", you: false), .plain(" "), .channelLink(id: "c", name: "loot"), .plain(" "), .emoji(PictureRef(id: "x"), name: "gg"), .plain("\u{202E}")]
    #expect(MessageBody.text(spans).excerpt()?.kind == .text("@Sam #loot :gg:"))
  }

  @Test func whatWasOpenedIsKeptByMessage() {
    var opened = OpenedParts()
    for action: MessageAction in [.showHidden(at: 0), .showHidden(at: 2), .showBlocked, .showReactions, .openThread] { opened.take(action, of: "one") }
    #expect(opened["one"] == Opened(hidden: [0, 2], blocked: true, reactions: true))
    #expect(opened["other"] == Opened())
    opened.edited("one")
    #expect(opened["one"] == Opened(reactions: true), "another text: what is hidden and a blocked author's words close again; all reactions stay")
  }

  @Test func onlyWhatIsReadyCanBeSent() {
    func field(_ text: String = "agreed", files: [FileCard] = [], left: Int? = nil, slowFor: String? = nil, editing: Editing? = nil) -> Bool {
      OpenField(text: text, place: .thread, editing: editing, files: files, left: left, slowFor: slowFor).canSend
    }
    func file(_ step: UploadStep) -> FileCard { .upload(id: "f", name: "f", picture: nil, step, details: .notAPhotoOrVideo) }
    #expect(field())
    #expect(field(left: 0))
    #expect(field("", files: [file(.ready(size: "1 MB"))]))
    #expect(field(slowFor: "0:42", editing: .open), "a change does not wait")
    #expect(!field(""))
    #expect(!field(" \n"))
    #expect(!field(left: -1))
    #expect(!field(slowFor: "0:42"))
    for step: UploadStep in [.reading, .preparing, .uploading(Progress(done: 1, total: 2)), .paused, .waiting, .failed(code: "x"), .tooLarge()] { #expect(!field(files: [file(step)]), "\(step)") }
  }

  /// Everything that holds a text of a person, filled with one that no log line and no report of a crash may show.
  @Test func whatIsPrintedHoldsNoTextOfAnybody() {
    let secret = "the-troll-is-in-the-lunchbox", length = "\(secret.count)"
    let picture = PictureRef(id: "p"), somebody = Person(id: "id", name: secret, handle: secret, initials: secret), excerpt = Excerpt(.text(secret))
    let address = Link.of("good.example/\(secret)")!
    let spans: [Span] = [.plain(secret), .mention(id: "id", name: secret, you: false), .channelLink(id: "id", name: secret), .link(address), .spoiler(secret), .code(secret), .emoji(picture, name: secret)]
    let files: [FileCard] = [.file(id: "id", name: secret, about: "1 MB", .ready), .upload(id: "id", name: secret, picture: nil, .paused, details: .notAPhotoOrVideo)]
    let preview = LinkPreview(link: address, title: secret, text: secret)
    let emoji = Emoji.own(picture, name: secret), last = LastMessage(author: secret, excerpt)
    let message = MessageRow(id: "id", author: somebody, time: "20:11", body: .text(spans), replyTo: .to(author: secret, excerpt), files: files, preview: preview, reactions: [Reaction(emoji, count: 1)], marks: [.shared(by: secret)])
    let field = OpenField(text: secret, place: .channel(secret), reply: .to(author: secret, excerpt), files: files, suggestions: [.someone(somebody), .channel(id: "id", name: secret, about: secret), .ofEmoji(emoji, typed: secret)])
    let server = ServerRow(id: "id", name: secret, initials: "S"), person = VoicePerson(person: somebody)
    let rows: [HomeRow] = [.channel(ChannelRow(id: "id", name: secret, last: last)), .voice(VoiceRow(id: "id", name: secret, people: [person])), .category(CategoryRow(id: "id", name: secret, shown: 1, total: 1))]
    let share = StageTileState(id: "id", by: secret, picture: picture, quality: "720p", watchers: 1)
    let dms: [DmPreview] = [.fromThem(excerpt), .fromYou(excerpt), .fromMember(name: secret, excerpt)]
    let everything: [Any] = [
      spans, excerpt, message, field, FieldState.open(field), FieldClosed.mayNotWrite(channel: secret), FieldClosed.safety(.personChanged(name: secret)), FieldAction.edit(Written(secret, cursor: 1)), FieldAction.pick(.channel(id: "id", name: secret, about: secret), at: 0, Written(secret, cursor: 1)), Returned(1, secret), Editing.failed(code: secret),
      MessageAction.openLink(address), MessageAction.react(emoji), EmojiState(query: secret, tab: .all, server: secret, groups: [EmojiGroup(emoji: [emoji])]), EmojiAction.search(secret), EmojiAction.choose(emoji), ConversationSheet.tooLarge(file: secret, name: secret, size: secret, smaller: secret), ConversationSheet.pickEmoji(id: "id", EmojiState(query: secret, tab: .all, server: secret, groups: [EmojiGroup(emoji: [emoji])])),
      ConversationAction.ofEmoji(.search(secret)), ConversationAction.sendSmaller(file: secret), FileCard.upload(id: "id", name: secret, picture: picture, .ready(size: "1 MB"), details: .removed),
      rows, dms, DmRow(id: "id", people: [somebody], title: secret, preview: .noMessages, time: ""), MemberRow(person: somebody), server, ServersState(groups: [InstanceGroup(instance: Host.of("chat.midgard.example")!, handle: secret, servers: [server])]),
      ServerHead(id: "id", name: secret, online: 1, inVoice: 1, writesAs: secret), HomeState(server: nil, rows: .loading, removedFrom: secret), HomeSheet.channel(id: "id", name: secret, server: secret, isUnread: true, muted: false),
      HomeSheet.server(id: "id", name: secret, isUnread: true, muted: false), HomeSheet.notify(id: "id", .channel(name: secret, server: secret, choice: nil, serverChoice: .all), failed: secret), HomeSheet.notify(id: "id", .server(name: secret, choice: .all)),
      HomeSheet.leave(id: "id", server: secret, .failed(code: secret)), HeaderState(title: secret, line: secret), CallBar(place: .room(name: secret, server: secret), state: .muted), CallBar(place: .dm(title: secret), state: .muted),
      share, Output.Way.bluetooth(name: secret), Toast(id: "id", says: .blocked(name: secret)), Toast(id: "id", says: .noLongerInRoom(secret)), News(id: "id", person: somebody, title: secret, place: .channel(name: secret, server: secret), time: ""),
      ConversationState(id: RemoteId(Host.of("chat.midgard.example")!, "id"), place: .group(title: secret, people: 2), content: .rows(ConversationRows([.message(message), .day(id: "id", day: "Today")])), field: .open(field), typing: .one(name: secret)), ConversationPlace.channel(name: secret, server: secret, members: 1),
      ConversationPlace.dm(somebody, about: secret), Hearing.Said.one(author: secret, excerpt), ConversationAction.field(.send(Written(secret, cursor: nil))),
      SignInState(instance: secret, name: secret, password: Secret(secret)), SignInAction.editPassword(Secret(secret)), CodeState(instance: secret, handle: secret), StartState(invite: Secret(secret), address: secret), StartAction.editInvite(Secret(secret)),
      AddDeviceState(instance: secret, handle: secret, key: Secret(secret)), AddDeviceAction.edit(Secret(secret)), CodeAction.edit(Secret(secret)),
    ]
    for each in everything {
      let printed = "\(each)" + String(reflecting: each)
      #expect(!printed.contains("troll") && !printed.contains("lunchbox"), "\(type(of: each))")
    }
    #expect("\(spans[4])" == "spoiler(\(length))" || "\(spans[4])".contains(length), "it tells the kind and the length")
    #expect("\(spans[1])".contains("id: RemoteId(id, 20)"), "an id, and no more of the instance than how long its name is")
  }

  /// Each instance picks its own ids, and one can pick those of another on purpose.
  @Test func anIdIsOfItsInstance() {
    let (mine, theirs) = (RemoteId(Host.of("one.example")!, "1"), RemoteId(Host.of("two.example")!, "1"))
    #expect(mine != theirs && mine.key != theirs.key && !"\(theirs)".contains("two"))
    #expect(HomeRow.channel(ChannelRow(id: mine, name: "a")).id != HomeRow.channel(ChannelRow(id: theirs, name: "a")).id && HomeRow.channel(ChannelRow(id: mine, name: "a")).id != HomeRow.voice(VoiceRow(id: mine, name: "a")).id)
    #expect(ServerRow(id: mine, name: "a", initials: "A") != ServerRow(id: theirs, name: "a", initials: "A"))
  }

  @Test func onlyWhatIsUnderWayKeepsItsSheet() {
    for state in [LeaveState.asked, .leaving, .failed(code: "x"), .noAnswer, .owner] { #expect(HomeSheet.leave(id: "a", server: "a", state).isBusy == (state == .leaving)) }
    for state in RemoveState.allCases { #expect(HomeSheet.removeInstance(Host.of("one.example")!, state).isBusy == (state == .removing)) }
    #expect(!HomeSheet.notify(id: "a", .server(name: "a", choice: .all)).isBusy)
  }
}

@Suite struct HiddenDetailsTests {
  func upload(_ id: String, picture: Bool = true, step: UploadStep = .ready(size: "1 MB"), _ details: HiddenDetails) -> FileCard {
    .upload(id: id, name: id, picture: picture ? PictureRef(id: id) : nil, step, details: details)
  }

  @Test func theyAreSaidToBeRemovedOnlyWhereThatIsKnownOfEveryPhotoAndVideo() {
    let photo = upload("photo", .removed), plan = upload("plan", picture: false, .notAPhotoOrVideo)
    #expect(HiddenDetails.areRemoved(from: [photo, plan]))
    #expect(!HiddenDetails.areRemoved(from: [plan]), "nothing to say it of")
    #expect(!HiddenDetails.areRemoved(from: []))
    #expect(!HiddenDetails.areRemoved(from: [photo, upload("video", picture: false, .kept)]), "a video without a preview counts")
    #expect(!HiddenDetails.areRemoved(from: [photo, upload("late", picture: false, .notKnownYet)]), "a photo whose preview has not come counts")
    #expect(!HiddenDetails.areRemoved(from: [photo, upload("waits", step: .waiting, .notKnownYet)]))
    #expect(HiddenDetails.areRemoved(from: [photo, upload("huge", picture: false, step: .tooLarge(), .notKnownYet)]), "what is too large is never sent")
    #expect(!HiddenDetails.areRemoved(from: [upload("huge", picture: false, step: .tooLarge(), .notKnownYet)]))
  }
}
