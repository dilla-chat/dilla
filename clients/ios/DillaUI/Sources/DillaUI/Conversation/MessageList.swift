import ScreenModels
import SwiftUI

/// The newest is at the bottom. Whoever is there sees what comes, and the list holds on to that end by itself. Whoever has gone up stays where they are:
/// there it holds on to its other end, so that nothing moves by what comes below, and the page puts the rows back when something changed above them.
struct MessageList: View {
  @Environment(\.look) private var look
  @Environment(\.pause) private var pause
  /// So many rows before the oldest the page asks for older ones.
  private static let rowsBeforeTheEnd = 20
  /// So many rows up, or half a page, somebody is far from the newest.
  private static let rowsAway = 3
  /// In seconds: so long is a message tinted that somebody was led to.
  private static let tint = 2.0
  private static let nearTheTop = UnitPoint(x: 0.5, y: 0.15)

  let place: ConversationPlace
  let content: ConversationRows
  let hasNews: Bool
  let typing: Typing?
  /// Whether a message that comes late may still take the reader to it.
  let mayLead: Bool
  let send: (ConversationAction) -> Void

  /// Where the lower edge of the page is.
  private struct Edge: Equatable {
    var isAtEnd = true
    var isDown = true
    var isHalfAPageUp = false
  }

  /// What a finger found: which rows, and not their words, as one of them may be removed meanwhile. Nothing else moves under it.
  @State private var held: Held?
  /// The message that the page was opened at and that has not come yet.
  @State private var awaited: String?
  /// It only says where the list opens, if not at the newest. With the edge in it the list would go back there with each row that comes.
  @State private var position: ScrollPosition
  @State private var places = SeenRows<ConversationRow.Key>()
  @State private var edge: Edge?
  /// None of the newest rows is in sight.
  @State private var isRowsUp = false
  @State private var isNearOldest = false
  /// The row that older ones could not be loaded has been out of sight.
  @State private var hasLeftFailure = false
  /// The newest message as they were last at the bottom.
  @State private var seen: String?
  @State private var tinted: String?
  @State private var light: Double

  init(place: ConversationPlace, content: ConversationRows, hasNews: Bool, typing: Typing?, mayLead: Bool, comesIn: Bool, send: @escaping (ConversationAction) -> Void) {
    (self.place, self.content, self.hasNews, self.typing, self.mayLead, self.send) = (place, content, hasNews, typing, mayLead, send)
    _light = State(initialValue: comesIn ? 0 : 1)
    // Only the first drawing asks where it opens.
    var start = ScrollPosition(idType: ConversationRow.Key.self), tinted: String?, awaited: String?
    switch content.startAt {
    case .newest: break
    case .new: if content.rows.contains(.new) { start = ScrollPosition(id: ConversationRow.Key.new, anchor: Self.nearTheTop) }
    case .message(let id): if content.rows.contains(where: { $0.id == .message(id) }) { (start, tinted) = (ScrollPosition(id: ConversationRow.Key.message(id), anchor: .center), id) } else { awaited = id }
    }
    _position = State(initialValue: start)
    _tinted = State(initialValue: tinted)
    _awaited = State(initialValue: awaited)
  }

  var body: some View {
    let shown = shown, isUnwritten = shown.rows.isEmpty, rows = (isUnwritten ? [.beginning] : shown.rows).eachOnce(), isDown = edge?.isDown ?? true
    let _ = places.begin(rows.map(\.id))
    ScrollViewReader { list in
      VStack(spacing: 0) {
        ScrollView {
          LazyVStack(spacing: 0) {
            if shown.older != .none { older(shown.older) }
            ForEach(rows) { each in
              row(each, isUnwritten: isUnwritten).onGeometryChange(for: CGRect.self) { $0.frame(in: .scrollView) } action: { places.rows[each.id] = $0 }.onDisappear { places.rows[each.id] = nil }
            }
            Color.clear.frame(height: Sizes.listPadding / 2).id(End.newest)
          }
          .scrollTargetLayout()
          .padding(.top, hasNews ? NewsHost.room(look) : Sizes.listPadding / 2)
        }
        .defaultScrollAnchor(.bottom)
        .scrollPosition($position)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { places.height = $0 }
        .onChange(of: Above(older: shown.older, hasNews: hasNews, rows: rows.map(\.id))) { if !isDown { keep(from: $0, to: $1, in: list) } }
        .onScrollGeometryChange(for: Edge.self) { space in
          let hidden = space.contentSize.height + space.contentInsets.bottom - space.contentOffset.y - space.containerSize.height
          return Edge(isAtEnd: hidden <= 1, isDown: hidden <= Sizes.touchTarget, isHalfAPageUp: hidden > space.containerSize.height / 2)
        } action: { edge = $1 }
        .onScrollTargetVisibilityChange(idType: ConversationRow.Key.self, threshold: 0.01) { ids in
          let shown = Set(ids)
          guard !shown.isEmpty else { return }
          isRowsUp = !rows.suffix(Self.rowsAway).contains { shown.contains($0.id) }
          isNearOldest = rows.prefix(Self.rowsBeforeTheEnd).contains { shown.contains($0.id) }
        }
        .gesture(Finger { isTouched in held = isTouched ? Held(rows: content.rows.map(\.id), older: content.older) : nil })
        // The page itself jumps, and only a reader scrolls.
        .onScrollPhaseChange { if $1 != .idle { awaited = nil } }
        .opacity(light)
        .onAppear { withAnimation(Motion.messagesAfterWaiting.animation(look)) { light = 1 } }
        .task(id: tinted) {
          guard tinted != nil else { return }
          await pause(Self.tint)
          if !Task.isCancelled { tinted = nil }
        }
        // By itself the list would keep the row that was the last in its place, and what came below it out of sight.
        .onChange(of: rows.last?.id) { if isDown { list.scrollTo(End.newest, anchor: .bottom) } }
        // What a person has just sent from here they see, wherever they were.
        .onChange(of: rows.onTheirWay) { before, now in if let first = now.first, !before.contains(first) { list.scrollTo(End.newest, anchor: .bottom) } }
        .onChange(of: awaited.map { id in rows.contains { $0.id == .message(id) } }) {
          guard let id = awaited, $1 == true else { return }
          awaited = nil
          guard mayLead else { return }
          list.scrollTo(ConversationRow.Key.message(id), anchor: .center)
          tinted = id
        }
        .onChange(of: edge?.isDown) { if let edge { send(.atNewest(isThere: edge.isDown)) } }
        .onChange(of: Asking(older: content.older, oldest: rows.first?.id, count: rows.count, isNear: isNearOldest), initial: true) { if $1.older == .offered && $1.isNear { send(.loadOlder) } }
        .onChange(of: Seen(isDown: isDown, newest: newest(of: rows)), initial: true) { if $1.isDown { seen = $1.newest } }
        .overlay(alignment: .bottom) {
          if let edge, isRowsUp || edge.isHalfAPageUp || !edge.isDown && seen != newest(of: rows) { ToNewest {
            awaited = nil
            list.scrollTo(End.newest, anchor: .bottom)
          }.accessibilitySortPriority(1) }
        }
        TypingRoom(typing: typing)
      }
      // Who is typing takes room below the rows. The keyboard, and all else, takes it from the top.
      .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { if edge?.isAtEnd == false { raise(by: $0 - $1, in: list) } }
    }
  }

  private struct Held {
    let rows: [ConversationRow.Key]
    let older: ConversationRows.Older
  }
  /// While a finger is on the list, the rows that it found, as they are now. One that is gone is not kept.
  private var shown: ConversationRows {
    guard let held else { return content }
    var shown = content
    (shown.rows, shown.older) = (content.rows.still(held.rows), held.older)
    return shown
  }

  private enum End { case newest }
  private struct Above: Equatable {
    let older: ConversationRows.Older
    let hasNews: Bool
    let rows: [ConversationRow.Key]
  }

  /// The first row in sight that stays keeps its place, where something changed above it. Else the list does so by itself.
  private func keep(from old: Above, to new: Above, in list: ScrollViewProxy) {
    let now = Dictionary(uniqueKeysWithValues: new.rows.enumerated().map { ($1, $0) })
    let staying = old.rows.enumerated().first { _, id in now[id] != nil && places.before[id].map { $0.maxY > 0 && $0.minY < places.height } ?? false }
    guard let (at, id) = staying, let row = places.before[id], let to = now[id] else { return }
    if old.older == new.older, old.hasNews == new.hasNews, old.rows.prefix(at).elementsEqual(new.rows.prefix(to)) { return }
    if let anchor = places.anchor(of: row, at: row.minY) { list.scrollTo(id, anchor: anchor) }
  }
  private func raise(by way: CGFloat, in list: ScrollViewProxy) {
    guard way != 0, let (id, row) = places.rows.filter({ $0.value.minY < places.height + max(way, 0) }).max(by: { $0.value.minY < $1.value.minY }) else { return }
    if let anchor = places.anchor(of: row, at: row.minY - way) { list.scrollTo(id, anchor: anchor) }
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

/// Something is on its way, in one quiet line.
struct WaitingLine: View {
  @Environment(\.look) private var look

  var body: some View {
    HStack(spacing: Sizes.messageAvatarGap) {
      Spinner()
      Text(verbatim: Words.shellLogLoading()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    }
    .frame(maxWidth: .infinity)
  }
}

/// It asks again by the button, and by itself when it has been out of sight and comes back.
private struct NoOlder: View {
  @Environment(\.look) private var look
  let tryAgain: () -> Void

  var body: some View {
    VStack(spacing: 0) {
      Text(verbatim: Words.d1OlderMessagesOlderMessagesCouldNotBe()).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center).announced(Words.d1OlderMessagesOlderMessagesCouldNotBe())
      TextButton(title: Words.j1TryAgain(), action: tryAgain)
    }
    .frame(maxWidth: .infinity, minHeight: Sizes.olderLine).padding(.horizontal, Sizes.marginRow)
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
    .buttonStyle(.plain).accessibilityLabel(Text(said: "\(Words.layoutLogOlder()) · \(Words.layoutLogJump())"))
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
      Text(ours: texts.title).type(Type.large).foregroundStyle(Colors.text)
      if let handle = texts.handle { Text(ours: handle).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
      ForEach([texts.start] + (isUnwritten && isChannel ? [Words.shellLogEmptyMade()] : []), id: \.self) {
        Text(verbatim: $0).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.messagePaddingBottom)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .accessibilityElement(children: .combine)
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
      Text(verbatim: "#").type(Type.heading).foregroundStyle(Colors.textStrong).frame(width: Sizes.beginningDisc, height: Sizes.beginningDisc).background(Colors.surfaceHigh, in: Circle()).accessibilityHidden(true)
    case .dm(let person, _): Avatar(person: person, size: Sizes.beginningDisc).accessibilityHidden(true)
    case .group: EmptyView()
    }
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
      .frame(maxWidth: .infinity, alignment: .leading)
      TextButton(title: Words.androidCallBack(), action: callBack)
    }
    .padding(.horizontal, Sizes.fileCardGap).overlay { RoundedRectangle(cornerRadius: Sizes.radiusRow).strokeBorder(look.colors.cardEdge) }
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.messagePaddingBottom)
  }
}
