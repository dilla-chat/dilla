import ScreenModels
import QuartzCore
import SwiftUI

/// The newest is at the bottom, and the list is laid from there: it is drawn upside down, so that the newest is where a scroll view begins. So nothing moves
/// when older ones come at the other end, when the height of rows that were not drawn yet is found, or when the keyboard takes room: that comes off the top.
/// Whoever is at the bottom sees what comes there. Whoever has gone up stays where they are.
///
/// Two things come of the list being upside down, and are kept so:
/// - A tap on the status bar scrolls a list to where it begins, which here is the newest, not the oldest.
/// - The keyboard is not dragged away with the list (`scrollDismissesKeyboard(.interactively)`): the drag would run the wrong way.
struct MessageList: View {
  @Environment(\.look) private var look
  @Environment(\.pause) private var pause
  /// So many rows before the oldest the page asks for older ones.
  private static let rowsBeforeTheEnd = 20
  /// So many rows up, or half a page, somebody is far from the newest.
  private static let rowsAway = 3
  /// In seconds: so long is a message tinted that somebody was led to.
  private static let tint = 2.0
  /// Near the top as it is seen: the list itself is upside down.
  private static let nearTheTop = UnitPoint(x: 0.5, y: 0.85)

  let place: ConversationPlace
  let content: ConversationRows
  let hasNews: Bool
  let typing: Typing?
  /// Whether a message that comes late may still take the reader to it.
  let mayLead: Bool
  let send: (ConversationAction) -> Void

  /// Where the lower edge of the page is.
  private struct Edge: Equatable {
    /// How much of the list is below what is seen.
    var below: CGFloat = 0
    var isDown = true
    var isHalfAPageUp = false
  }

  /// What a finger found: which rows, and not their words, as one of them may be removed meanwhile. Nothing else moves under it.
  @State private var held: Held?
  /// The message that the page was opened at and that has not come yet.
  @State private var awaited: String?
  @State private var position = ScrollPosition(idType: ConversationRow.Key.self)
  /// Where the list opens, if not at the newest. Once it is there it is forgotten.
  @State private var start: Start?
  private struct Start {
    let id: ConversationRow.Key
    let anchor: UnitPoint
  }
  @State private var edge: Edge?
  /// None of the newest rows is in sight.
  @State private var isRowsUp = false
  @State private var isNearOldest = false
  /// The row that older ones could not be loaded has been out of sight.
  @State private var hasLeftFailure = false
  /// The newest message as they were last at the bottom.
  @State private var seen: String?
  @State private var tinted: String?
  /// Which change of the rows is being kept for; another one, or a way to the newest, ends it.
  @State private var keeping = 0
  /// At most so many layouts after a change of the rows.
  private static let keepingLayouts = 30
  private enum Kept { case moved, there, unknown }
  /// So far, in points, a row may be from where it was and still be there.
  private static let still = 0.01
  /// How often a message that somebody was led to never came: each time it is said once.
  @State private var neverCame = 0
  @State private var light: Double

  init(place: ConversationPlace, content: ConversationRows, hasNews: Bool, typing: Typing?, mayLead: Bool, comesIn: Bool, send: @escaping (ConversationAction) -> Void) {
    (self.place, self.content, self.hasNews, self.typing, self.mayLead, self.send) = (place, content, hasNews, typing, mayLead, send)
    _light = State(initialValue: comesIn ? 0 : 1)
    // Only the first drawing asks where it opens.
    var start: Start?, tinted: String?, awaited: String?
    switch content.startAt {
    case .newest: break
    case .new: if content.rows.contains(.new) { start = Start(id: .new, anchor: Self.nearTheTop) }
    case .message(let id, _): if content.rows.contains(where: { $0.id == .message(id) }) { (start, tinted) = (Start(id: .message(id), anchor: .center), id) } else { awaited = id }
    }
    _start = State(initialValue: start)
    _tinted = State(initialValue: tinted)
    _awaited = State(initialValue: awaited)
  }

  var body: some View {
    let shown = shown, isUnwritten = shown.rows.isEmpty, rows = (isUnwritten ? [.beginning] : shown.rows).eachOnce(), isDown = edge?.isDown ?? true
    // Under a finger: in the order it found them, a gone one in its place.
    let drawn = held.map { content.rows.still($0.rows).eachOnce() } ?? rows.map(Still.row)
    let _ = places.begin(rows.map(\.id))
    ScrollViewReader { list in
    VStack(spacing: 0) {
      ScrollView {
        LazyVStack(spacing: 0) {
          Color.clear.frame(height: Sizes.messageListBottom).id(End.newest) // under the last message, above the field
          // each once: `drawn` is made by eachOnce() above, and only turned round here.
          ForEach(drawn.reversed()) { each in
            drawnRow(each, isUnwritten: isUnwritten)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { frame in
              places.at[each.id] = frame.minY
              places.heights[each.id] = frame.height
            }
            .onDisappear { places.at[each.id] = nil }
          }
          if shown.older != .none { older(shown.older).upsideDown().accessibilityScrollAction(byEar) }
        }
        .scrollTargetLayout()
        // Under the header: the first line has one line of the body above it already, so only what the design has beyond that.
        .padding(.bottom, hasNews ? NewsHost.room(look) : max(0, look.step(Sizes.messageListTop, smallest: Sizes.messageListTopSmallest, large: Sizes.messageListTopLarge)
          - look.step(Sizes.messageBetweenGroups, smallest: Sizes.messageBetweenGroupsSmallest, large: Sizes.messageBetweenGroupsLarge)))
      }
      .scrollPosition($position)
      .onScrollGeometryChange(for: Edge.self) { space in
        let below = space.contentOffset.y + space.contentInsets.top
        return Edge(below: below, isDown: below <= Sizes.touchTarget, isHalfAPageUp: below > space.containerSize.height / 2)
      } action: { edge = $1 }
      .onScrollTargetVisibilityChange(idType: ConversationRow.Key.self, threshold: 0.01) { ids in
        let shown = Set(ids)
        guard !shown.isEmpty else { return }
        isRowsUp = !rows.suffix(Self.rowsAway).contains { shown.contains($0.id) }
        isNearOldest = rows.prefix(Self.rowsBeforeTheEnd).contains { shown.contains($0.id) }
      }
      // The page itself jumps, and only a reader scrolls.
      .onScrollPhaseChange { if $1 != .idle { awaited = nil } }
      // Writing gives it up, as looking around does.
      .onChange(of: mayLead, initial: true) { if !$1 { awaited = nil } }
      .upsideDown()
      .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { (places.height, places.top) = ($0.height, $0.minY) }
      .gesture(Finger { isTouched in held = isTouched ? Held(rows: content.rows.map(\.id), older: content.older) : nil })
      .opacity(light)
      .onAppear {
        if let start { list.scrollTo(start.id, anchor: start.anchor) }
        start = nil
      }
      .onAppear { withAnimation(Motion.messagesAfterWaiting.animation(look)) { light = 1 } }
      .task(id: tinted) {
        guard tinted != nil else { return }
        await pause(Self.tint)
        if !Task.isCancelled { tinted = nil }
      }
      .onChange(of: rows.last?.id) { if isDown { toNewest(list) } }
      // Rows that come below are made room for by the list itself, but not rows that go: the first row in sight that stays keeps its place.
      .onChange(of: rows.map(\.id)) { _, ids in
        guard !isDown else { return }
        // After each of the next frames, until it stays: the heights of rows that were only guessed are found then. Not after a way
        // to the newest, and not after the rows changed again: that keeps for itself.
        keeping += 1
        let number = keeping, ids = Set(ids)
        Task {
          var still = 0
          for _ in 0..<Self.keepingLayouts where number == keeping && still < 2 {
            switch keep(ids) {
            case .moved: still = 0
            case .there: still += 1
            case .unknown: break // not laid out yet
            }
            await NextFrame.wait()
          }
        }
      }
      // What a person has just sent from here they see, wherever they were.
      .onChange(of: rows.onTheirWay) { before, now in if let first = now.first, !before.contains(first) { toNewest(list) } }
      .onChange(of: awaited.map { id in rows.contains { $0.id == .message(id) } }) {
        guard let id = awaited, $1 == true else { return }
        awaited = nil
        guard mayLead else { return }
        position.scrollTo(id: ConversationRow.Key.message(id), anchor: .center)
        tinted = id
      }
      // All of them have come, and it is not there: it never comes. Said once, over the foot of the list.
      .onChange(of: awaited != nil && content.older == .none, initial: true) {
        guard $1 else { return }
        awaited = nil
        if mayLead { neverCame += 1 }
      }
      // Led there again.
      .onChange(of: content.startAt) { _, now in
        guard case .message(let id, _) = now else { return }
        if rows.contains(where: { $0.id == .message(id) }) {
          awaited = nil
          position.scrollTo(id: ConversationRow.Key.message(id), anchor: .center)
          tinted = id
        } else { awaited = id }
      }
      .onChange(of: edge?.isDown) { if let edge { send(.atNewest(isThere: edge.isDown)) } }
      .onChange(of: Asking(older: content.older, oldest: rows.first?.id, count: rows.count, isNear: isNearOldest), initial: true) { if $1.older == .offered && $1.isNear { send(.loadOlder) } }
      .onChange(of: Seen(isDown: isDown, newest: newest(of: rows)), initial: true) { if $1.isDown { seen = $1.newest } }
      .overlay(alignment: .bottom) { NeverCame(times: neverCame) }
      .overlay(alignment: .bottom) {
        if let edge, isRowsUp || edge.isHalfAPageUp || !edge.isDown && seen != newest(of: rows) { ToNewest {
          awaited = nil
          toNewest(list)
        }.accessibilitySortPriority(1) }
      }
      TypingRoom(typing: typing)
    }
    }
    // Who is typing takes room below the rows: at the newest they rise with it, further up nothing moves. The keyboard takes its room from the top.
    .onChange(of: typing == nil) {
      guard let below = edge?.below, below > 1 else { return }
      position.scrollTo(y: below + (typing == nil ? -Sizes.typingLineHeight : Sizes.typingLineHeight))
    }
  }

  @ViewBuilder private func drawnRow(_ each: Still<ConversationRow>, isUnwritten: Bool) -> some View {
    switch each {
    case .row(let one): row(one, isUnwritten: isUnwritten).upsideDown().accessibilityScrollAction(byEar)
    // Gone under the finger: it keeps its height, and nothing is there for the eye, a reader or a finger.
    case .gone(let id): Color.clear.frame(height: places.heights[id] ?? 0).accessibilityHidden(true).allowsHitTesting(false)
    }
  }

  @State private var places = Places()
  /// How high the list is, and where its rows are on the screen. Nothing is drawn by it.
  private final class Places {
    var height: CGFloat = 0
    var top: CGFloat = 0
    var at: [ConversationRow.Key: CGFloat] = [:]
    /// How high each row was when it was last drawn: a row that goes under a finger keeps it.
    var heights: [ConversationRow.Key: CGFloat] = [:]
    /// Where they were before the rows last changed.
    private(set) var before: [ConversationRow.Key: CGFloat] = [:]
    private var rows: [ConversationRow.Key] = []
    func begin(_ rows: [ConversationRow.Key]) {
      if rows != self.rows { (before, self.rows) = (at, rows) }
    }
  }
  /// The first row in sight that is still there goes back to where it was. Hundreds that come at once push it out of what is drawn: then
  /// it is found by its key, wherever it now is.
  private func keep(_ ids: Set<ConversationRow.Key>) -> Kept {
    guard let below = edge?.below, let (id, then) = places.before.filter({ $0.value >= places.top && ids.contains($0.key) }).min(by: { $0.value < $1.value }) else { return .unknown }
    if let now = places.at[id] {
      // Not even a fraction of a pixel: the edges of every letter would change.
      guard abs(now - then) > Self.still else { return .there }
      position.scrollTo(y: below + then - now)
      return .moved
    }
    guard let high = places.heights[id], places.height > high else { return .unknown }
    // Turned over: the row's top as it is seen is its lower end in the list, and the unit point is the same for the row and the list.
    let seen = (then - places.top) / places.height
    position.scrollTo(id: id, anchor: UnitPoint(x: 0.5, y: (places.height * (1 - seen) - high) / (places.height - high)))
    return .moved
  }

  private enum End { case newest }
  /// The scroll view's own way up is the way to the newest. So each row says where up is, and whoever hears the page goes up to older ones.
  /// The three fingers ask the row they are on first.
  private func byEar(_ edge: SwiftUI.Edge) {
    guard let below = self.edge?.below else { return }
    let page = places.height * 0.8
    position.scrollTo(y: edge == .top ? below + page : max(0, below - page))
  }
  /// Not by the scroll position: with an edge in it, it would go back there with each row that comes.
  private func toNewest(_ list: ScrollViewProxy) {
    keeping += 1
    list.scrollTo(End.newest, anchor: .top)
  }

  private struct Held {
    let rows: [ConversationRow.Key]
    let older: ConversationRows.Older
  }
  /// While a finger is on the list, the rows that it found that are still there, as they are now.
  private var shown: ConversationRows {
    guard let held else { return content }
    var shown = content
    (shown.rows, shown.older) = (content.rows.still(held.rows).compactMap(\.row), held.older)
    return shown
  }

  /// Once for each oldest row, and again after an answer that brought none.
  private struct Asking: Equatable {
    let older: ConversationRows.Older
    let oldest: ConversationRow.Key?
    let count: Int
    let isNear: Bool
  }
  private struct Seen: Equatable {
    let isDown: Bool
    let newest: String?
  }
  private func newest(of rows: [ConversationRow]) -> String? { rows.last { $0.message != nil }?.message?.id }

  @ViewBuilder private func row(_ row: ConversationRow, isUnwritten: Bool) -> some View {
    switch row {
    case .day(_, let day): ListLine(text: day)
    case .new: ListLine(text: Words.messagesNewDivider(), isNew: true)
    case .message(let message): MessageView(message: message) { send(.act(id: message.id, $0)) }.background(tinted == message.id ? Colors.tintFound : .clear)
    case .missedCall(let id, let time): MissedCallRow(time: time) { send(.callBack(id: id)) }
    case .beginning: BeginningRow(place: place, isUnwritten: isUnwritten)
    case .gap(_, let why): QuietLine(text: why == .unchecked ? Words.historyUnchecked() : Words.historyGap())
    case .sharedBy(_, let name): QuietLine(text: Words.historySharedBy(name: name.isolated))
    }
  }

  @ViewBuilder private func older(_ older: ConversationRows.Older) -> some View {
    if older == .failed {
      NoOlder { send(.loadOlder) }.onScrollVisibilityChange { isSeen in
        if isSeen, hasLeftFailure { send(.loadOlder) }
        hasLeftFailure = !isSeen
      }
    } else {
      WaitingLine().frame(minHeight: Sizes.olderLine)
    }
  }
}

private struct OneStop: ViewModifier {
  let isOne: Bool
  let label: String
  func body(content: Content) -> some View {
    if isOne { content.accessibilityElement(children: .ignore).accessibilityLabel(Text(said: label)) } else { content.accessibilityElement(children: .contain) }
  }
}

extension View {
  /// Turned over top to bottom, as the list of messages is: twice is the right way up.
  func upsideDown() -> some View { scaleEffect(x: 1, y: -1) }
}

/// Something is on its way, in one quiet line.
struct WaitingLine: View {
  @Environment(\.look) private var look

  var body: some View {
    HStack(spacing: Sizes.messageAvatarGap) {
      Spinner()
      Text(verbatim: Words.shellLogLoading()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    }
    .frame(maxWidth: .infinity).contentShape(Rectangle()).accessibilityElement(children: .combine).heardOverATouch()
  }
}

/// It asks again by the button, and by itself when it has been out of sight and comes back.
private struct NoOlder: View {
  @Environment(\.look) private var look
  let tryAgain: () -> Void

  var body: some View {
    VStack(spacing: 0) {
      Text(verbatim: Words.d1OlderMessagesOlderMessagesCouldNotBe()).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center).announced(Words.d1OlderMessagesOlderMessagesCouldNotBe())
        .frame(maxWidth: .infinity).contentShape(Rectangle()).accessibilityElement(children: .combine).heardOverATouch()
      TextButton(title: Words.j1TryAgain(), action: tryAgain)
    }
    .frame(maxWidth: .infinity, minHeight: Sizes.olderLine).padding(.horizontal, Sizes.marginRow)
  }
}

/// "That message is no longer available", over the foot of the list for the time of a toast, and said once: somebody was led to a message
/// that never comes.
private struct NeverCame: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @Environment(\.pause) private var pause
  let times: Int
  @State private var shown = 0

  var body: some View {
    ZStack {
      if shown > 0 && shown == times {
        ToastView(says: .messageGone, onAction: {}).transition(look.reducedMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
      }
    }
    .animation(Motion.toast.animation(look), value: shown == times)
    .task(id: times) {
      guard times > 0 else { return }
      shown = times
      announce(Words.searchUnavailable().plain, .usual)
      await pause(Motion.toastStay.seconds(look))
      if !Task.isCancelled { shown = 0 }
    }
  }
}

/// The next frame that the screen draws: a layout has been done by then.
@MainActor private final class NextFrame: NSObject {
  private var done: CheckedContinuation<Void, Never>?

  static func wait() async {
    let frame = NextFrame()
    await withCheckedContinuation { done in
      frame.done = done
      CADisplayLink(target: frame, selector: #selector(drawn)).add(to: .main, forMode: .common)
    }
  }

  @objc private func drawn(_ link: CADisplayLink) {
    link.invalidate()
    done?.resume()
    done = nil
  }
}

/// Over the list, for whoever has gone up. From far away nobody wants to see all of it go by, so it jumps.
private struct ToNewest: View {
  @Environment(\.look) private var look
  let go: () -> Void

  var body: some View {
    let older = Text(verbatim: Words.layoutLogOlder()).foregroundStyle(look.colors.textQuiet), jump = Text(verbatim: Words.layoutLogJump()).fontWeight(.semibold).foregroundStyle(look.colors.accentSign)
    let shape = RoundedRectangle(cornerRadius: Sizes.touchTarget / 2)
    Button(action: go) {
      Text("\(older) \(jump)").type(Type.interface).multilineTextAlignment(.center).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowPreviewGap).frame(minHeight: Sizes.touchTarget)
        .background(Colors.surfaceHigh, in: shape).overlay { shape.strokeBorder(look.colors.controlEdge) }.contentShape(shape)
    }
    .buttonStyle(.plain).accessibilityLabel(Text(said: "\(Words.layoutLogOlder()) · \(Words.layoutLogJump())")).accessibilityIdentifier(Floats.identifier)
    .shadow(color: Colors.inkOnAccent.opacity(Double(Sizes.shadowLowOpacity) / 100), radius: Sizes.shadowLowBlur / 2, y: Sizes.shadowLowY)
    .padding(.horizontal, Sizes.marginRow).padding(.bottom, Sizes.marginBanner)
  }
}

/// Before the first message, and all there is while nobody has written.
private struct BeginningRow: View {
  @Environment(\.look) private var look
  let place: ConversationPlace
  let isUnwritten: Bool

  var body: some View {
    let texts = texts
    VStack(alignment: .leading, spacing: 0) {
      picture.padding(.bottom, Sizes.marginRow)
      Text(ours: texts.title).type(Type.large).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader)
      if let handle = texts.handle { Text(ours: handle).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
      ForEach([texts.start] + (isUnwritten && isChannel ? [Words.shellLogEmptyMade()] : []), id: \.self) {
        Text(verbatim: $0).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.messagePaddingBottom)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    // Alone, in a page without messages, it is one stop. Above the first messages its lines are read one by one, the title as a heading.
    .modifier(OneStop(isOne: isUnwritten, label: ([texts.title] + (texts.handle.map { [$0] } ?? []) + [texts.start] + (isUnwritten && isChannel ? [Words.shellLogEmptyMade()] : [])).joined(separator: " · ")))
    .padding(.horizontal, Sizes.marginRow).padding(.bottom, Sizes.messageAvatarGap)
  }

  private var isChannel: Bool { if case .channel = place { true } else { false } }
  private var texts: (title: String, handle: String?, start: String) {
    switch place {
    case .channel(let name, _, _): (Words.shellLogWelcome(channel: name.isolated), nil, Words.d1ThisIsWhereTheChannel())
    case .dm(let person, _): (person.name.isolated, "@\(person.handle)".isolated, Words.shellLogWelcomeDmBody())
    case .group(let title, _): (title.isolated, nil, Words.shellLogWelcomeDmBody())
    }
  }
  @ViewBuilder private var picture: some View {
    switch place {
    case .channel:
      Text(verbatim: "#").type(Type.heading).foregroundStyle(Colors.textStrong).frame(width: Sizes.beginningDisc, height: Sizes.beginningDisc).background(Colors.surfaceHigh, in: Circle()).unheard()
    case .dm(let person, _): Avatar(person: person, size: Sizes.beginningDisc).unheard()
    case .group: EmptyView()
    }
  }
}

/// Where earlier messages are not on this device, or who shared those that follow: one quiet line, which nothing presses.
private struct QuietLine: View {
  @Environment(\.look) private var look
  let text: String

  var body: some View {
    Text(verbatim: text).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.messagePaddingBottom)
  }
}

private struct MissedCallRow: View {
  @Environment(\.look) private var look
  let time: String
  let callBack: () -> Void

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.chipGap))
    layout {
      HStack(spacing: Sizes.chipGap) {
        Icons.call.resizable().frame(width: Sizes.spinner, height: Sizes.spinner).foregroundStyle(look.colors.textQuiet)
        Text(verbatim: Words.k4MissedCallTime(time: time)).type(Type.interface).foregroundStyle(Colors.textStrong)
      }
      .frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()).accessibilityElement(children: .combine).heardOverATouch().accessibilitySortPriority(1)
      TextButton(title: Words.androidCallBack(), action: callBack)
    }
    .accessibilityElement(children: .contain)
    .padding(.horizontal, Sizes.fileCardGap).overlay { RoundedRectangle(cornerRadius: Sizes.radiusRow).strokeBorder(look.colors.cardEdge) }
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.messagePaddingBottom)
  }
}
