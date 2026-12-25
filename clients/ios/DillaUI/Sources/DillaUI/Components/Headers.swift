import SwiftUI

/// The first line of a form: the way back, and where one is.
struct FormHeader: View {
  @Environment(\.look) private var look
  let place: String
  var back: (() -> Void)?

  var body: some View {
    HStack(spacing: 0) {
      if let back { BackButton(action: back).padding(.leading, -Sizes.fieldPadding) }
      Text(verbatim: place).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      Spacer(minLength: 0)
    }
    .frame(minHeight: Sizes.touchTarget)
  }
}

struct BackButton: View {
  @Environment(\.look) private var look
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Text(verbatim: "‹").type(Type.heading.regular).foregroundStyle(look.colors.accentSign)
        .frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget).contentShape(Rectangle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.factorBack()))
  }
}

/// Dilla's sign and name on the first screen.
struct BrandHeader: View {
  var body: some View {
    let name = Words.settingsRedesignAboutGroupDilla()
    HStack(spacing: Sizes.rowGap) {
      Text(verbatim: String(name.prefix(1))).type(Type.interfaceLarge.bold).foregroundStyle(Colors.avatarInitials)
        .frame(minWidth: Sizes.brandTile, minHeight: Sizes.brandTile)
        .background(Colors.brand, in: RoundedRectangle(cornerRadius: Sizes.radiusRow))
      Text(verbatim: name).textCase(.uppercase).type(Type.interface.bold).tracking(Type.micro.tracking * Type.interface.size).foregroundStyle(Colors.text)
    }
    .frame(minHeight: Sizes.touchTarget)
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: name))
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

/// The head of a server's channels: its name opens the list of servers.
struct HomeHeader: View {
  @Environment(\.look) private var look
  let name: String
  let mentionsElsewhere: Int
  /// "4 online · 3 in voice", or what goes on instead.
  let line: String
  let isLive: Bool
  let openServers: () -> Void
  let search: () -> Void

  var body: some View {
    HStack(spacing: Sizes.serverSwitchGap) {
      Button(action: openServers) {
        VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
          HStack(spacing: Sizes.serverSwitchGap) {
            ServerName(name: name)
            if !look.isLarge {
              Icons.chevronDown.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(Colors.textStrong)
                .frame(width: Sizes.serverSwitchMark, height: Sizes.serverSwitchMark).overlay { Circle().strokeBorder(look.colors.controlEdge) }
            }
            if mentionsElsewhere > 0 { MarkTag(mark: .mention(mentionsElsewhere)) }
          }
          HStack(spacing: Sizes.connectionGap) {
            Circle().fill(isLive ? Colors.live : look.colors.textQuiet).frame(width: Sizes.onlineDot, height: Sizes.onlineDot)
            Text(verbatim: line).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.leading)
          }
        }
        .frame(maxWidth: .infinity, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .shortensInside()
      .accessibilityLabel(Text(verbatim: mentionsElsewhere > 0 ? Words.c1HomeServerSwitchServerNMentions(server: name, n: mentionsElsewhere) : Words.c1HomeServerSwitchServer(server: name)))
      .accessibilityHint(Text(verbatim: line))
      .accessibilityAddTraits(.isHeader)
      Button(action: search) {
        Icons.searchHeader.resizable().frame(width: Sizes.searchIcon, height: Sizes.searchIcon).foregroundStyle(Colors.text)
          .frame(width: Sizes.searchButton, height: Sizes.searchButton)
          .overlay { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.controlEdge) }
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.signalSettingsKeyboardSearch()))
    }
    .padding(EdgeInsets(top: Sizes.headerHomePaddingTop, leading: Sizes.headerHomePaddingStart, bottom: Sizes.headerHomePaddingBottom, trailing: Sizes.headerHomePaddingEnd))
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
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
