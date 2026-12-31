import ScreenModels
import SwiftUI

/// The first line of a form: the way back, and where one is.
struct FormHeader: View {
  @Environment(\.look) private var look
  let place: String
  var back: (() -> Void)?

  var body: some View {
    HStack(spacing: 0) {
      if let back { BackButton(action: back).padding(.leading, -Sizes.fieldPadding) }
      Text(ours: place).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      Spacer(minLength: 0)
    }
    .frame(minHeight: Sizes.touchTarget)
  }
}

struct BackButton: View {
  @Environment(\.look) private var look
  var name: String?
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Text(verbatim: "‹").type(Type.heading.regular).foregroundStyle(look.colors.accentSign)
        .frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget).contentShape(Rectangle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(said: name ?? Words.factorBack()))
  }
}

extension HeaderButton {
  fileprivate var icon: Image {
    switch self {
    case .threads: Icons.threads
    case .info: Icons.info
    case .call: Icons.call
    case .conversationInfo: Icons.info
    }
  }
  fileprivate var name: String {
    switch self {
    case .threads: Words.layoutHeaderThreads()
    case .info: Words.dAChannelChannelInfoAndMembers()
    case .call: Words.callStart()
    case .conversationInfo: Words.dEAConversationInfo()
    }
  }
}

/// The header of every screen that one can leave: the way back, where one is, and at most two things to do.
struct PhoneHeader: View {
  @Environment(\.look) private var look
  @Environment(\.isLowWindow) private var isLow
  let state: HeaderState
  /// Said in place of "Back" where the way back says more.
  var backName: String?
  /// Said in place of "Call", with whom.
  var callName: String?
  let back: () -> Void
  let press: (HeaderButton) -> Void

  var body: some View {
    HStack(spacing: 0) {
      BackButton(name: backName, action: back).accessibilitySortPriority(2)
      if let person = state.person { PresenceAvatar(person: person, size: Sizes.avatarHeader, dot: Sizes.headerStatusDot).unheard().padding(.trailing, Sizes.avatarNameGap) }
      let layout = isLow ? AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.fieldGap)) : AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
      layout {
        HStack(spacing: 0) {
          if state.isChannel { Text(verbatim: "# ").type(isConversation ? Type.headerTitle.regular : Type.row).foregroundStyle(look.colors.textQuiet) }
          Text(verbatim: state.title).type(isConversation ? Type.headerTitle : Type.row.bold).foregroundStyle(Colors.text).lineLimit(1).mayShorten()
        }
        .layoutPriority(isLow ? 1 : 0)
        // Names end in "…" after two lines. A sentence wraps, and the header grows with it.
        // With large letters the title has the header for itself. A reader has the line all the same.
        if let line, !look.isLarge { Text(ours: line).type(isConversation ? Type.headerLine : Type.extraSmall).foregroundStyle(look.colors.textQuiet).lineLimit(isLow ? 1 : 2).mayShorten() }
        if let sentence = state.sentence { Text(ours: sentence).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
      }
      .fixedSize(horizontal: false, vertical: true)
      // A conversation's header at the smallest text is lower than a target and its padding: the padding gives way.
      .frame(maxWidth: .infinity, minHeight: Sizes.touchTarget, alignment: .leading).padding(.vertical, isLow ? 0 : min(Sizes.headerPadding, (height - Sizes.touchTarget) / 2))
      .accessibilityElement(children: .combine) // with the texts left out, the audit finds a cut one that is not there
      .accessibilityLabel(Text(said: state.title)).accessibilityValue(Text(said: [line, state.sentence].compactMap(\.self).joined(separator: " · "))).accessibilityAddTraits(.isHeader)
      .accessibilitySortPriority(1)
      ForEach(state.buttons.eachOnce(by: \.self), id: \.self) { button in
        Button { press(button) } label: {
          button.icon.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(Colors.textStrong).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(said: button == .call ? callName ?? button.name : button.name))
      }
    }
    // Read from the leading side whatever stands higher: a title on one line stands lower than the buttons.
    .accessibilityElement(children: .contain)
    .padding(.horizontal, Sizes.headerPadding).frame(minHeight: look.isLarge ? Sizes.largestHeader : isLow ? Sizes.touchTarget : height)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }

  /// A conversation's header has the design's styles of round 5; the other pages keep theirs.
  private var isConversation: Bool { state.isConversation }
  private var height: CGFloat {
    isConversation ? look.step(Sizes.conversationHeaderHeight, smallest: Sizes.conversationHeaderHeightSmallest, large: Sizes.conversationHeaderHeightLarge) : Sizes.header
  }

  var line: String? { state.person.flatMap { state.line == nil ? $0 : nil }.map { "\("@\($0.handle)".isolated) · \($0.presence.word)" } ?? [state.line.map(\.isolated), state.members.map { Words.settingsRedesignMembersCountOther(n: $0) }].compactMap(\.self).joined(separator: " · ").nonEmpty }
}

extension String {
  fileprivate var nonEmpty: String? { isEmpty ? nil : self }
}

/// Dilla's sign and name, where no way leads back.
struct BrandHeader: View {
  var withCaret = false

  var body: some View {
    let name = Words.settingsRedesignAboutGroupDilla()
    HStack(spacing: Sizes.rowGap) {
      Text(verbatim: String(name.prefix(1))).type(Type.interfaceLarge.bold).foregroundStyle(Colors.avatarInitials)
        .frame(minWidth: Sizes.brandTile, minHeight: Sizes.brandTile)
        .background(Colors.brand, in: RoundedRectangle(cornerRadius: Sizes.radiusRow))
      Text(verbatim: name).type(Type.interface.bold.inCapitals).foregroundStyle(Colors.text)
      if withCaret { Caret(isSmall: true) }
    }
    .frame(minHeight: Sizes.touchTarget)
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: name))
  }
}

/// A small label in capitals with a line behind it, or on both of its sides.
struct GroupLabel: View {
  @Environment(\.look) private var look
  let text: String
  var centered = false

  var body: some View {
    HStack(spacing: Sizes.stepGap) {
      if centered { line }
      Capitals(text: text).foregroundStyle(look.colors.textQuiet).layoutPriority(1)
      line
    }
  }

  private var line: some View { look.colors.hairline.frame(height: 1) }
}

/// Between two days of a conversation, or before the first message that was not read.
struct ListLine: View {
  @Environment(\.look) private var look
  let text: String
  var isNew = false

  var body: some View {
    HStack(spacing: Sizes.stepGap) {
      // A label on the text would become capitals along with it, so a plain text stands in for it.
      let token = isNew ? Type.newMessagesLine : Type.dayLine
      Text(verbatim: text).type(token).accessibilityRepresentation { Text(verbatim: text).type(token.asWritten) }
        .foregroundStyle(isNew ? look.colors.accentSign : look.colors.textQuiet).layoutPriority(1)
      (isNew ? look.colors.accentSign : look.colors.hairline).frame(height: 1)
    }
    // A group, a day line and "NEW MESSAGES" have one line of the body above them; what follows has room of its own.
    .padding(.horizontal, Sizes.listSide).padding(.top, look.step(Sizes.messageBetweenGroups, smallest: Sizes.messageBetweenGroupsSmallest, large: Sizes.messageBetweenGroupsLarge))
    // All of it is where it stands, for a finger of whoever hears it too.
    .contentShape(Rectangle())
    .accessibilityAddTraits(.isHeader)
  }
}

/// Something to do at the right of a header.
struct HeaderAction {
  let name: String
  let icon: Image
  let action: () -> Void
}

/// The header of the tabs beside Home: what is there, and a line with a dot where somebody is. The last of the actions has an edge.
struct TabHeader: View {
  @Environment(\.look) private var look
  let title: String
  var type = Type.serverName
  var line: String?
  var isLive = false
  var actions: [HeaderAction] = []

  var body: some View {
    HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.fieldGap) {
      VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
        Text(verbatim: title).type(type).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader)
        if let line {
          HStack(spacing: Sizes.connectionGap) {
            if isLive { Circle().fill(Colors.live).frame(width: Sizes.onlineDot, height: Sizes.onlineDot) }
            Text(ours: line).type(Type.interface).foregroundStyle(look.colors.textQuiet)
          }
        }
      }
      .multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityElement(children: .contain) // both of them before what stands beside them
      ForEach(actions.indices, id: \.self) { at in SquareButton(action: actions[at], hasEdge: at == actions.count - 1) }
    }
    .padding(EdgeInsets(top: Sizes.headerHomePaddingTop, leading: Sizes.headerHomePaddingStart, bottom: Sizes.headerHomePaddingBottom, trailing: Sizes.headerHomePaddingEnd))
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}

private struct SquareButton: View {
  @Environment(\.look) private var look
  let action: HeaderAction
  var hasEdge = true

  var body: some View {
    Button(action: action.action) {
      action.icon.resizable().frame(width: Sizes.searchIcon, height: Sizes.searchIcon).foregroundStyle(Colors.text)
        .frame(width: Sizes.searchButton, height: Sizes.searchButton)
        .overlay { if hasEdge { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.controlEdge) } }
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(said: action.name))
  }
}

/// The head of a server's channels: its name opens the list of servers.
struct HomeHeader: View {
  @Environment(\.look) private var look
  let name: String
  let mentionsElsewhere: Int
  /// "4 online · 3 in voice", or what goes on instead.
  let line: String?
  let isLive: Bool
  /// The list of the others is there, and the name closes it.
  var isOpen = false
  let openServers: () -> Void
  /// Nil where there is nothing to search.
  let search: (() -> Void)?

  var body: some View {
    HStack(spacing: Sizes.serverSwitchGap) {
      Button(action: openServers) {
        VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
          HStack(spacing: Sizes.serverSwitchGap) {
            ServerName(name: name)
            if !look.isLarge { sign }
          }
          if let line { HStack(spacing: Sizes.connectionGap) {
            Circle().fill(isLive ? Colors.live : look.colors.textQuiet).frame(width: Sizes.onlineDot, height: Sizes.onlineDot)
            Text(ours: line).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.leading).anchorPreference(key: LinePlace.self, value: .bounds) { $0 }
          } }
          // The name needs all of its line then. That it opens something is still to be seen.
          if look.isLarge { HStack(spacing: Sizes.serverSwitchGap) { sign } }
        }
        .frame(maxWidth: .infinity, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .isOneButton()
      .accessibilityLabel(Text(said: spoken)).accessibilityAddTraits(.isHeader)
      // A stop of its own: the name says where it leads, not who is there. A finger goes through it. The open list says it for each server.
      .overlayPreferenceValue(LinePlace.self) { place in
        if let place, let line, !isOpen {
          GeometryReader { space in
            // The middle of the button is the name's, also where a large line reaches over it.
            let top = max(space[place].minY, space.size.height / 2 + 1)
            Color.clear.accessibilityElement().accessibilityLabel(Text(said: line)).accessibilityAddTraits(.isStaticText)
              .frame(width: space[place].width, height: max(space[place].maxY - top, 1)).offset(x: space[place].minX, y: top)
          }
          .allowsHitTesting(false)
        }
      }
      .accessibilityElement(children: .contain) // both of them before what stands beside them
      if let search { SquareButton(action: HeaderAction(name: Words.signalSettingsKeyboardSearch(), icon: Icons.searchHeader, action: search)) }
    }
    .padding(EdgeInsets(top: Sizes.headerHomePaddingTop, leading: Sizes.headerHomePaddingStart, bottom: Sizes.headerHomePaddingBottom, trailing: Sizes.headerHomePaddingEnd))
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }

  /// That the name opens a list, and how often this person was mentioned in the others. The open list says itself in which.
  @ViewBuilder private var sign: some View {
    (isOpen ? Icons.chevronUp : Icons.chevronDown).resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(isOpen ? look.colors.accentSign : Colors.textStrong)
      .frame(width: Sizes.serverSwitchMark, height: Sizes.serverSwitchMark).background(isOpen ? Colors.tintAccent : .clear, in: Circle()).overlay { Circle().strokeBorder(isOpen ? look.colors.accentSign : look.colors.controlEdge) }
    if mentionsElsewhere > 0 && !isOpen { MarkTag(mark: .mention(mentionsElsewhere)) }
  }
}

extension HomeHeader {
  fileprivate var spoken: String {
    if isOpen { return Words.c1C3ServerServerCloseTheServerList(server: name) }
    return mentionsElsewhere > 0 ? Words.c1HomeServerSwitchServerNMentions(server: name, n: mentionsElsewhere) : Words.c1HomeServerSwitchServer(server: name)
  }
}

private struct LinePlace: PreferenceKey {
  static let defaultValue: Anchor<CGRect>? = nil
  static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = value ?? nextValue() }
}

/// A long name first becomes smaller, and only then ends in "…". (SwiftUI's own way to do this cuts letters off when the lines
/// have a height of their own.)
private struct ServerName: View {
  let name: String
  private let steps = 4

  var body: some View {
    let most = 1 - Type.heading.size / Type.serverName.size
    ViewThatFits(in: .horizontal) {
      ForEach(0...steps, id: \.self) { step in
        Text(verbatim: name).type(Type.serverName.smaller(1 - most * Double(step) / Double(steps))).foregroundStyle(Colors.text).lineLimit(1).mayShorten()
      }
    }
  }
}
