import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

/// What the design draws and nobody says: seen in the pixels, or in the place that it takes.
@MainActor @Suite(.serialized) struct DrawnTests {
  private let ada = Person(id: "1", name: "Ada", handle: "ada", initials: "AD")

  private func picture(_ view: some View, text: Double = 1) async -> Picture { Picture(await Hosted(at(view), text: text)) }
  /// At the top of the screen, on its ground.
  private func at(_ view: some View) -> some View { VStack { view; Spacer(minLength: 0) }.frame(maxWidth: .infinity, maxHeight: .infinity).background { Colors.ground.ignoresSafeArea() } }
  private func height(_ view: some View, text: Double = 1) async -> CGFloat {
    let read = Height()
    _ = await Hosted(at(view.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { read.is = $0 }), text: text)
    return read.is
  }
  private final class Height { var `is`: CGFloat = 0 }

  // MARK: Buttons

  /// What is under way is said by the button that is off then, so its words are as easy to read as any other.
  @Test func whatIsUnderWayIsReadable() async throws {
    for button in [AnyView(TextButton(title: "Removing", busy: true) {}), AnyView(WideButton(title: "Removing", busy: true, saysBusy: true) {})] {
      let page = await Hosted(at(button)), frame = try page.stop("Removing").frame
      // The spinner stands before the words.
      let words = CGRect(x: frame.midX, y: frame.minY + Sizes.radiusButton, width: Sizes.spinner, height: frame.height - 2 * Sizes.radiusButton)
      let contrast = Picture(page).contrast(in: words)
      #expect(contrast >= 4.5, "\(contrast)")
    }
  }

  /// As on the other phone: what went wrong stands clear of the button below it.
  @Test func whatWentWrongStandsClearOfTheButton() async throws {
    let page = await Hosted(at(Question(title: "a", text: "b", main: SheetAction(title: "Keep") {}, wrong: "It did not work") {}))
    #expect(try abs(page.stop("Keep").frame.minY - page.stop("It did not work").frame.maxY - Sizes.sheetPaddingHorizontal) < 1)
  }

  // MARK: Calls

  @Test func aDiscSaysHowAPersonIs() async {
    // The edge of a letter has the disc's colour in a pixel or two.
    func ground(_ picture: Picture) -> Int { picture.places(of: Colors.ground2, within: 1).count }
    for (voice, color) in [(VoiceMark.muted, Colors.danger), (.mutedByModerator, Colors.danger), (.deafened, Colors.danger), (.idle, Colors.textStrong)] {
      for text in [1, 3.1] {
        let person = VoicePerson(person: ada, voice: voice)
        let drawn = text > 1 ? await picture(RoomPersonRow(person: person), text: text) : await picture(RoomPerson(person: person, size: 84))
        #expect(ground(drawn) > 100 && !drawn.places(of: color).isEmpty, "\(voice) at \(text): \(ground(drawn))")
      }
    }
    #expect(ground(await picture(RoomPerson(person: VoicePerson(person: ada), size: 84))) < 20)
  }

  @Test func theWayInUseHasATick() async throws {
    let page = await Hosted(OutputSheet(state: OutputState(outputs: [Output(id: "1", way: .speaker, inUse: true)]), choose: { _ in }, more: {}, onClose: {}))
    let word = NSAttributedString(string: Words.voiceRoomInUse(), attributes: [.font: try #require(UIFont(name: Type.interface.typeface, size: Type.interface.size))]).size().width
    let first = try #require(Picture(page).places(of: Colors.accent).map(\.x).min())
    #expect(first < 390 - Sizes.sheetRowPadding - word - Sizes.rowPreviewGap, "it begins at \(first), the word is \(word) wide")
  }

  @Test func theEarpieceIsAHandset() { #expect(OutputButton(output: .earpiece, action: {}).icon == Icons.call) }

  @Test func theVolumeHasItsSign() async {
    for hasSound in [true, false] {
      let tile = StageTileState(id: "1", by: "Ada", picture: PictureRef(id: "screen"), quality: "x", hasSound: hasSound)
      let sign = await picture(StageControls(tile: tile, volume: 80, onAction: { _ in })).places(of: Colors.textStrong, in: CGRect(x: 0, y: 0, width: Sizes.toastPaddingVertical + Sizes.callBarIcon, height: 200))
      #expect(!sign.isEmpty, "with sound: \(hasSound)")
    }
  }

  /// 1.4 is the largest text of a phone that is not yet drawn as large: there a line has the least room.
  @Test(arguments: [1.4, 3.1]) func whoIsRejoiningReadsTheWholeSentence(factor: Double) async {
    let bar = CallBarView(bar: CallBar(place: .room(name: "x", server: "x"), state: .rejoining), open: {}, mute: {}, leave: {})
    // What its two buttons, its sign and the space between them leave of the smallest phone.
    let left = 360 - Sizes.callBarPaddingStart - Sizes.callBarPaddingEnd - Sizes.spinner - 2 * Sizes.callBarDisc - 3 * Sizes.callBarGap
    func text(_ line: String, _ token: TypeToken) async -> CGFloat { await height(Text(verbatim: line).type(token).frame(width: left), text: factor) }
    let whole = await text(Words.j3RejoiningRoom(room: "x"), Type.interfaceLarge.bold) + text(Words.j3ThisCanTakeUpTo(), Type.extraSmall)
    #expect(await height(bar.frame(width: 360), text: factor) >= whole, "of \(whole)")
  }

  // MARK: Rows

  @Test func aVoiceChannelIsGreenOnlyWithPeople() async {
    func row(_ people: [VoicePerson], isLive: Bool = true) async -> Picture { await picture(VoiceRowView(row: VoiceRow(id: "1", name: "Lounge", people: people, count: 3), isLive: isLive, open: {}, actions: {})) }
    let sign = CGRect(x: 0, y: 0, width: 40, height: 400)
    let open = await row([VoicePerson(person: ada)]), unknown = await row([]), offline = await row([VoicePerson(person: ada)], isLive: false)
    #expect(!open.places(of: Colors.live, in: sign).isEmpty && !open.places(of: Colors.liveText).isEmpty)
    #expect(unknown.places(of: Colors.live, in: sign).isEmpty && unknown.places(of: Colors.liveText).isEmpty, "a count alone")
    #expect(offline.places(of: Colors.live, in: sign).isEmpty && offline.places(of: Colors.liveText).isEmpty)
  }

  // MARK: Messages

  @Test func whatIsNoTextOfAnybodyLeans() async {
    let upright = await picture(Text(verbatim: "llll").type(Type.interface).foregroundStyle(Colors.text2)), leaning = await picture(QuietText(text: "llll"))
    #expect(!upright.places(of: Colors.text2).isEmpty && !leaning.isLike(upright))
  }

  /// Round 5: the words hang at the rail's indent, beside the avatar, and from the first accessibility size the rail folds and they take
  /// the width. Your own messages have the sign "›" and "You" in the accent where the avatar would be.
  @Test func theWordsHangAtTheRailAndTakeTheWidthWhenItFolds() async throws {
    func message(own: Bool = false) -> some View { MessageView(message: MessageRow(id: "1", author: ada, own: own, time: "20:16", body: .text([.plain("mmmm\nmmmm\nmmmm")])), onAction: { _ in }) }
    // Under the avatar, whose letters may be in the same colour: the last line.
    func left(_ text: Double) async throws -> CGFloat {
      let picture = await picture(message(), text: text), lowest = try #require(picture.places(of: Colors.textBody, within: 40).map(\.y).max())
      return try #require(picture.places(of: Colors.textBody, in: CGRect(x: 0, y: lowest - 4, width: 1000, height: 5), within: 40).map(\.x).min())
    }
    let normal = try await left(1), small = try await left(LookSettings.textFactor(of: .xSmall)), folded = try await left(LookSettings.textFactor(of: .accessibility1))
    #expect(abs(normal - Sizes.railIndent) < 2, "\(normal)")
    #expect(abs(small - Sizes.railIndentSmallest) < 2, "\(small)")
    #expect(abs(folded - Sizes.listSide) < 2, "\(folded)")
    let own = await picture(message(own: true)), theirs = await picture(message())
    // In the rail, wherever the message stands in its picture.
    #expect(!own.places(of: Colors.accent, in: CGRect(x: 0, y: 0, width: Sizes.railIndent - 4, height: 1000), within: 30).isEmpty, "the sign in the rail")
    #expect(theirs.places(of: Colors.accent, in: CGRect(x: 0, y: 0, width: 400, height: 1000), within: 30).isEmpty)
  }

  /// A quote of your own message names you "You" in the accent, and is heard so; a quote of another's names its author.
  @Test func aQuoteOfYourOwnMessageSaysYou() async throws {
    let mira = Person(id: "2", name: "Mira", handle: "mira", initials: "MI")
    func answer(mine: Bool) -> MessageView {
      MessageView(message: MessageRow(id: "1", author: mira, time: "20:06", startsGroup: false, body: .text([.plain("x")]), replyTo: .to(author: "Ada", MessageBody.text([.plain("eight")]).excerpt()!, mine: mine)), onAction: { _ in })
    }
    #expect(await !picture(answer(mine: true)).places(of: Colors.accent).isEmpty, "You, in the accent")
    #expect(await picture(answer(mine: false)).places(of: Colors.accent).isEmpty)
    #expect(await Hosted(answer(mine: true)).spoken == ["Mira, 20:06 · x · reply to You: eight"])
    #expect(await Hosted(answer(mine: false)).spoken == ["Mira, 20:06 · x · reply to Ada: eight"])
  }

  /// Round 5's DM rows: the name in the first ink while unread and quieter once read; the preview in the body ink while unread and quiet once read.
  @Test func aDmRowIsQuieterOnceRead() async {
    func row(_ mark: Mark) -> DmRowView {
      DmRowView(row: DmRow(id: "1", people: [], title: "Mmmm", preview: .fromThem(MessageBody.text([.plain("mmmm mmmm")]).excerpt()!), time: "", mark: mark), open: {}, actions: {}, markRead: {})
    }
    let unread = await picture(row(.new(2))), read = await picture(row(.none))
    #expect(!unread.places(of: Colors.text, within: 6).isEmpty && !unread.places(of: Colors.textBody, within: 6).isEmpty)
    #expect(read.places(of: Colors.text, within: 6).isEmpty, "no first ink once read")
    #expect(!read.places(of: Colors.textStrong, within: 6).isEmpty && !read.places(of: Colors.text2, within: 6).isEmpty)
  }

  /// Folded at the first accessibility size, the avatar stands in the name's line with its top at the line's top, however long the name.
  @Test func aFoldedAvatarStandsAtTheTopOfTheName() async throws {
    let name = String(repeating: "Mmmm ", count: 30)
    let author = Person(id: "1", name: name, handle: "m", initials: "MM")
    let ground = Colors.avatarGrounds[AvatarRule.ground(of: name, among: Colors.avatarGrounds.count)]
    let picture = await picture(MessageView(message: MessageRow(id: "1", author: author, time: "20:16", body: .text([.plain("x")])), onAction: { _ in }), text: LookSettings.textFactor(of: .accessibility1))
    let avatarTop = try #require(picture.places(of: ground, within: 6).map(\.y).min()), nameTop = try #require(picture.places(of: Colors.text, within: 30).map(\.y).min())
    #expect(abs(avatarTop - nameTop) < Type.authorName.at(LookSettings.textFactor(of: .accessibility1)).line / 2, "avatar \(avatarTop), name \(nameTop)")
  }

  /// Round 5's header stands over every conversation, a group's too: its height steps with the text; other pages keep theirs.
  @Test func aGroupHasTheConversationsHeader() async {
    let group = HeaderState(title: "Crew", line: "3 people", buttons: [.call, .conversationInfo], isConversation: true), page = HeaderState(title: "Crew")
    for (text, high) in [(TextSteps.smallest, Sizes.conversationHeaderHeightSmallest), (1, Sizes.conversationHeaderHeight), (TextSteps.large, Sizes.conversationHeaderHeightLarge)] {
      let drawn = await height(PhoneHeader(state: group, back: {}, press: { _ in }), text: text)
      #expect(abs(drawn - high) < 1, "\(text): \(drawn)")
    }
    #expect(await height(PhoneHeader(state: page, back: {}, press: { _ in })) == Sizes.header)
    let channel = HeaderState(title: "general", isChannel: true, line: "Midgard Crew", members: 5, buttons: [.threads, .info])
    #expect(await abs(height(PhoneHeader(state: channel, back: {}, press: { _ in }), text: TextSteps.smallest) - Sizes.conversationHeaderHeightSmallest) < 1, "a channel's too")
  }

  /// Within a group: your own name and sign above it are in the accent, and only the way to send again is.
  @Test func theWayOutOfAMessageNotSentIsGrey() async {
    func message(_ actions: [MessageActionKind]) -> some View { MessageView(message: MessageRow(id: "1", author: ada, own: true, time: "20:16", startsGroup: false, body: .text([.plain("x")]), marks: [.notSent], actions: actions), onAction: { _ in }) }
    #expect(await !picture(message([.retry])).places(of: Colors.accent).isEmpty)
    #expect(await picture(message([.discard])).places(of: Colors.accent).isEmpty)
  }

  @Test func aLongNameTakesThreeLinesAtTheLargestText() async {
    func head(_ name: String) async -> CGFloat { await height(MessageView(message: MessageRow(id: "1", author: Person(id: "1", name: name, handle: "a", initials: "A"), time: "20:16", body: .text([.plain("x")])), onAction: { _ in }), text: 3.1) }
    let line = Type.authorName.at(3.1).line, more = await head(String(repeating: "Ada ", count: 40)) - head("A")
    #expect(abs(more - 2 * line) < 2, "\(more) more, a line is \(line)")
  }

  @Test func aPreviewStaysSmall() async {
    func card(_ title: String, _ text: String) async -> CGFloat { await height(LinkPreviewView(preview: LinkPreview(link: Link.of("https://a.example")!, title: title, text: text), open: {})) }
    let long = String(repeating: "word ", count: 60)
    #expect(await card(long, long) == card("one\ntwo", "one"))
  }

  @Test func filesThatWaitAreOneRow() async {
    func tray(_ count: Int) async -> CGFloat { await height(FileTray(files: (1...count).map { .upload(id: "\($0)", name: "a.txt", picture: nil, .ready(size: "1 KB"), details: .notAPhotoOrVideo) }, retry: { _ in }, remove: { _ in })) }
    #expect(await tray(9) == tray(2), "one alone says more than its size")
  }

  // MARK: What is announced

  @Test func anotherNumberIsAnotherTextUnlessItCountsDown() async {
    for (isCountdown, times) in [(false, 2), (true, 1)] {
      let heard = Heard(), model = Played<Int, Int>(2)
      let page = await Hosted(Counting(model: model, isCountdown: isCountdown), heard: heard)
      model.state = 1
      await page.settle()
      #expect(heard.said.count == times, "\(heard.said)")
    }
  }
}

private struct Counting: View {
  let model: Played<Int, Int>
  let isCountdown: Bool
  var body: some View { BannerView(kind: .news, text: "\(model.state) left", isCountdown: isCountdown) }
}
