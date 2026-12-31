import ScreenModels
import SwiftUI

/// A person with a dot for how they are. The row says it in a word: a dot alone would say it by its colour.
struct PresenceAvatar: View {
  @Environment(\.look) private var look
  let person: Person
  let size: CGFloat
  let dot: CGFloat
  var speaking = false

  var body: some View {
    Avatar(person: person, size: size, speaking: speaking)
      .overlay(alignment: .bottomTrailing) {
        PresenceDot(presence: person.presence, size: dot)
          .padding(Sizes.statusDotEdge).background(Colors.ground, in: Circle()).offset(x: Sizes.statusDotOffset + Sizes.statusDotEdge, y: Sizes.statusDotOffset + Sizes.statusDotEdge)
          .opacity(person.presence == .offline ? 0 : 1)
      }
  }
}

/// Each state has a shape of its own: a full circle, a ring, a bar.
struct PresenceDot: View {
  let presence: Presence
  let size: CGFloat

  var body: some View {
    Group {
      switch presence {
      case .online: Circle().fill(Colors.live)
      case .idle: Circle().strokeBorder(Colors.warn, lineWidth: size / 4)
      case .doNotDisturb: Circle().fill(Colors.danger).overlay { Capsule().fill(Colors.ground).frame(width: size / 2, height: size / 6) }
      case .offline: Color.clear
      }
    }
    .frame(width: size, height: size)
  }
}

extension Presence {
  var word: String {
    switch self {
    case .online: Words.presenceOnline()
    case .idle: Words.presenceIdle()
    case .doNotDisturb: Words.presenceDnd()
    case .offline: Words.presenceOffline()
    }
  }
}

/// A conversation with a person or a group.
struct DmRowView: View {
  @Environment(\.look) private var look
  let row: DmRow
  var swiped = false
  let open: () -> Void
  let actions: () -> Void
  let markRead: () -> Void

  var body: some View {
    let mark = row.mark.of(muted: row.muted), isNew = mark != .none
    Button(action: open) {
      HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.dmRowGap) {
        face
        VStack(alignment: .leading, spacing: look.step(Sizes.dmRowNamePreview, smallest: Sizes.dmRowNamePreviewSmallest, large: Sizes.dmRowNamePreviewLarge)) {
          if look.isLarge {
            title(isNew).lineLimit(2).mayShorten()
            time
            last(isNew).lineLimit(2).mayShorten()
            side(mark)
          } else {
            HStack(alignment: .firstTextBaseline, spacing: Sizes.fieldGap) { title(isNew).lineLimit(1).mayShorten().frame(maxWidth: .infinity, alignment: .leading); time }
            HStack(spacing: Sizes.fieldGap) { last(isNew).lineLimit(1).mayShorten().frame(maxWidth: .infinity, alignment: .leading); side(mark) }
          }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.horizontal, Sizes.listSide).padding(.vertical, look.isLarge ? Sizes.largestRowPadding : 0)
      .frame(minHeight: look.step(Sizes.dmRowHeight, smallest: Sizes.dmRowHeightSmallest, large: Sizes.dmRowHeightLarge))
    }
    .buttonStyle(RowStyle())
    // no role: "Conversation actions" in the list of the row.
    .highPriorityGesture(LongPressGesture().onEnded { _ in actions() })
    .isOneButton()
    .accessibilityLabel(Text(said: row.title)).accessibilityValue(Text(said: spoken(mark)))
    .offers([ReaderAction(Words.s413ConversationActions(), actions)] + (isNew ? [ReaderAction(Words.shellChannelsMarkRead(), markRead)] : []))
    .swipe(Swipe(toTheRight: false), title: Words.shellChannelsMarkRead(), held: swiped, action: isNew ? markRead : nil)
  }

  private var avatar: CGFloat { look.step(Sizes.dmRowAvatar, smallest: Sizes.dmRowAvatarSmallest, large: Sizes.dmRowAvatarLarge) }

  /// Two of a group, one behind the other.
  @ViewBuilder private var face: some View {
    if row.people.count > 1 {
      let small = avatar * 2 / 3
      ZStack {
        Avatar(person: row.people[0], size: small).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        Avatar(person: row.people[1], size: small).padding(Sizes.statusDotEdge).background(Colors.ground, in: Circle()).padding(-Sizes.statusDotEdge)
          .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
      }
      .frame(width: avatar, height: avatar)
    } else if let person = row.people.first {
      if row.callTime == nil { PresenceAvatar(person: person, size: avatar, dot: Sizes.dmRowStatusDot) } else { Avatar(person: person, size: avatar, speaking: true) }
    }
  }

  /// Bold and in the first ink while something in it is unread; semibold and quieter once read (round 5, R5-2).
  private func title(_ isNew: Bool) -> some View { Text(verbatim: row.title).type(isNew ? Type.dmName : Type.dmNameRead).foregroundStyle(isNew ? Colors.text : Colors.textStrong) }
  private var time: some View { Text(verbatim: row.time).type(Type.time).foregroundStyle(look.colors.textQuiet) }

  /// In the phone's own face, the body ink while unread and quiet once read; who wrote it ("You:", "Lin:") in the name's face.
  private func last(_ isNew: Bool) -> some View {
    lastText.type(Type.preview).foregroundStyle(row.callTime != nil ? Colors.liveText : isNew ? look.colors.textBody : look.colors.textQuiet)
  }
  private var lastText: Text {
    let named: (who: String, excerpt: Excerpt)? = switch row.preview {
    case .fromYou(let excerpt): (Words.workspaceGroupYou(), excerpt)
    case .fromMember(let name, let excerpt): (name, excerpt)
    default: nil
    }
    guard row.callTime == nil, let named, named.excerpt.kind != .blocked else { return Text(verbatim: preview) }
    let face = Type.quoteName.font(Type.preview.at(look.textFactor).size)
    return Text(verbatim: "\(named.who.isolated):").font(face) + Text(verbatim: " \(named.excerpt.words.isolated)")
  }

  @ViewBuilder private func side(_ mark: Mark) -> some View {
    if row.muted { SmallTag(text: Words.cMuted()) }
    switch mark {
    case .new(let count):
      let height = look.step(Sizes.unreadCountHeight, smallest: Sizes.unreadCountHeightSmallest, large: Sizes.unreadCountHeightLarge)
      Text(verbatim: "\(count)").type(Type.unreadCount).foregroundStyle(Colors.inkOnAccent)
        .padding(.horizontal, Sizes.unreadCountPadding).frame(minWidth: height, minHeight: height).background(Colors.accent, in: Capsule()).fixedSize()
    case .mention: MarkTag(mark: mark)
    case .none: EmptyView()
    }
  }

  private var preview: String { row.callTime.map { Words.g1InACallTime(time: $0) } ?? lastWords }
  private var lastWords: String {
    switch row.preview {
    case .fromThem(let excerpt): excerpt.written(by: nil)
    case .fromYou(let excerpt): excerpt.written(by: Words.workspaceGroupYou())
    case .fromMember(let name, let excerpt): excerpt.written(by: name)
    case .noMessages: Words.g1NoMessagesYet()
    }
  }

  private func spoken(_ mark: Mark) -> String {
    // Offline is not worth a word: it is how a dot that is not there looks.
    let presence = row.people.count == 1 && row.people[0].presence != .offline ? row.people[0].presence.word : ""
    let last = row.callTime == nil ? lastWords : Words.k3DmDuringInACallWithYou()
    return [mark.spoken, last, row.time, presence, row.muted ? Words.cMuted() : ""].filter { !$0.isEmpty }.joined(separator: " · ").plain
  }
}

/// A small word in a box: "muted".
struct SmallTag: View {
  @Environment(\.look) private var look
  let text: String
  var token = Type.tabLabel

  var body: some View {
    Text(verbatim: text).type(token).foregroundStyle(look.colors.textQuiet)
      .padding(.horizontal, Sizes.tagPaddingHorizontal).overlay { RoundedRectangle(cornerRadius: Sizes.radiusTag).strokeBorder(look.colors.controlEdge) }.fixedSize()
  }
}
