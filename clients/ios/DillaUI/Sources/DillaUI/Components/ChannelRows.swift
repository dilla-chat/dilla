import ScreenModels
import SwiftUI

/// A row of the channel list. Beside the name stands at most one thing; at a large text it goes under the name.
private struct ListRow<Sign: View, Side: View>: View {
  @Environment(\.look) private var look
  let name: String
  let strong: Bool
  var quiet = false
  var preview: String?
  var lock = false
  /// At a large text a line closes the row, unless more follows that belongs to it.
  var isClosed = true
  @ViewBuilder let sign: Sign
  @ViewBuilder let side: Side

  var body: some View {
    let color = strong ? Colors.text : quiet ? look.colors.textQuiet : Colors.textStrong
    let token = strong ? Type.row.bold : Type.row
    if look.isLarge {
      HStack(alignment: .top, spacing: Sizes.largestRowPadding) {
        sign.foregroundStyle(look.colors.textQuiet).frame(width: Sizes.largestRowSign, height: Type.row.at(look.textFactor).line)
        VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
          title(color, token)
          side
          if let preview { Text(verbatim: preview).type(Type.interface).foregroundStyle(look.colors.textQuiet).lineLimit(2).mayShorten() }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.vertical, Sizes.largestRowPadding).padding(.horizontal, Sizes.rowPaddingHorizontal)
      .overlay(alignment: .bottom) { if isClosed { look.colors.hairline.frame(height: 1) } }
    } else {
      VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
        HStack(spacing: Sizes.rowGap) {
          sign.foregroundStyle(look.colors.textQuiet).frame(width: Sizes.rowSign)
          title(color, token).lineLimit(1).mayShorten().frame(maxWidth: .infinity, alignment: .leading)
          side
        }
        if let preview { Text(verbatim: preview).type(Type.interface).foregroundStyle(look.colors.textQuiet).lineLimit(1).mayShorten().padding(.leading, Sizes.rowPreviewIndent) }
      }
      .padding(.vertical, Sizes.rowPaddingVertical).padding(.horizontal, Sizes.rowPaddingHorizontal)
      .frame(maxWidth: .infinity, minHeight: preview == nil ? Sizes.channelRow : Sizes.channelRowWithPreview, alignment: .leading)
    }
  }

  private func title(_ color: Color, _ token: TypeToken) -> some View {
    HStack(spacing: Sizes.fieldErrorGap) {
      Text(verbatim: name).type(token).foregroundStyle(color)
      if lock { Icons.lock.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(look.colors.textQuiet) }
    }
  }
}

struct ChannelRowView: View {
  @Environment(\.look) private var look
  let row: ChannelRow
  let open: () -> Void
  let actions: () -> Void
  let markRead: () -> Void

  var body: some View {
    // A muted channel shows no count, and one that is being checked claims nothing.
    let mark = row.muted || row.checking ? Mark.none : row.mark
    Button(action: open) {
      ListRow(name: row.name, strong: mark != .none, quiet: row.muted, preview: mark == .none ? nil : row.preview, lock: row.isPrivate) {
        Text(verbatim: "#").type(Type.row)
      } side: {
        if mark != .none { MarkTag(mark: mark) } else if let note { Text(verbatim: note).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
      }
    }
    .buttonStyle(RowStyle())
    .highPriorityGesture(LongPressGesture().onEnded { _ in actions() })
    .shortensInside()
    .accessibilityLabel(Text(verbatim: Words.s413NameChannel(name: row.name)))
    .accessibilityValue(Text(verbatim: [mark.spoken, row.isPrivate ? Words.chpermPrivateTag() : "", note ?? ""].filter { !$0.isEmpty }.joined(separator: ", ")))
    .accessibilityHint(Text(verbatim: mark == .none ? "" : row.preview ?? ""))
    .accessibilityAction(named: Text(verbatim: Words.s413ChannelActions()), actions)
    .accessibilityActions { if mark != .none { Button(action: markRead) { Text(verbatim: Words.shellChannelsMarkRead()) } } }
  }

  private var note: String? { row.checking ? Words.s42CatchingUp() : row.muted ? Words.cMuted() : row.isSlow ? Words.c1Slow() : nil }
}

/// A voice channel with the people in it. All of it opens the channel, so it is one stop.
struct VoiceRowView: View {
  @Environment(\.look) private var look
  let row: VoiceRow
  /// Not live: the count is what was last known, and nobody is said to speak or share now.
  let isLive: Bool
  let open: () -> Void

  var body: some View {
    let people = isLive ? row.people : []
    Button(action: open) {
      VStack(spacing: 0) {
        ListRow(name: row.name, strong: false, isClosed: people.isEmpty) {
          let side = look.isLarge ? Sizes.largestRowSign : Sizes.rowIcon
          (row.isAfk ? Icons.moonAfk : Icons.voice).resizable().frame(width: side, height: side)
        } side: {
          if !row.people.isEmpty { Text(verbatim: Words.layoutSidebarInVoice(n: row.people.count)).type(Type.interface).foregroundStyle(isLive ? Colors.liveText : look.colors.textQuiet) }
        }
        ForEach(people) { VoicePersonRow(person: $0) }
      }
      .padding(.bottom, look.isLarge && !people.isEmpty ? Sizes.largestRowPadding : 0)
      .overlay(alignment: .bottom) { if look.isLarge && !people.isEmpty { look.colors.hairline.frame(height: 1) } }
    }
    .buttonStyle(RowStyle())
    .shortensInside()
    .accessibilityLabel(Text(verbatim: Words.s413NameVoiceChannelNIn(name: row.name, n: row.people.count)))
    .accessibilityValue(Text(verbatim: people.map(\.person.name).joined(separator: ", ")))
    .accessibilityHint(Text(verbatim: people.compactMap(\.spokenSign).joined(separator: ". ")))
  }
}

/// A person under a voice channel: a ring while speaking, and one sign.
struct VoicePersonRow: View {
  @Environment(\.look) private var look
  let person: VoicePerson

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.voicePersonGap))
    HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.voicePersonGap) {
      Avatar(person: person.person, size: Sizes.avatarVoiceRow, speaking: person.speaking)
      layout {
        Text(verbatim: person.person.name).type(Type.body).foregroundStyle(Colors.textStrong).lineLimit(look.isLarge ? nil : 1).frame(maxWidth: .infinity, alignment: .leading)
        sign
      }
    }
    .multilineTextAlignment(.leading)
    .padding(.leading, Sizes.voicePersonIndent).padding(.trailing, Sizes.rowPaddingHorizontal)
    .frame(minHeight: Sizes.voicePersonRow)
  }

  @ViewBuilder private var sign: some View {
    if person.sharing {
      LiveTag()
    } else if let icon = person.voice.icon {
      icon.resizable().frame(width: Sizes.spinner, height: Sizes.spinner).foregroundStyle(person.voice == .idle ? look.colors.textQuiet : Colors.danger)
    } else if person.speaking {
      Text(verbatim: Words.voiceRoomSpeaking()).type(Type.extraSmall).foregroundStyle(Colors.liveText)
    } else if person.you {
      Text(verbatim: Words.voiceRoomYou()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    }
  }
}

extension VoiceMark {
  fileprivate var icon: Image? {
    switch self {
    case .none: nil
    case .muted, .mutedByModerator: Icons.microphoneOff
    case .deafened: Icons.headsetOff
    case .idle: Icons.moonAfk
    }
  }
}

extension VoicePerson {
  /// The sign beside the name, in words: "Mira speaking", "Björn, muted".
  fileprivate var spokenSign: String? {
    if sharing { return Words.s413NameSScreenLive(name: person.name) }
    let word: String? = switch voice {
    case .none: nil
    case .muted: Words.voiceRoomMuted()
    case .mutedByModerator: Words.voiceRoomMutedByAModerator()
    case .deafened: Words.voiceRoomDeafened()
    case .idle: Words.voiceRoomIdle()
    }
    if let word { return "\(person.name), \(word)" }
    return speaking ? Words.j3MiraSpeaking(name: person.name) : nil
  }
}

/// The name of a group of channels. A tap folds it; folded, it still shows the channels with something new.
struct CategoryRowView: View {
  @Environment(\.look) private var look
  let row: CategoryRow
  let toggle: () -> Void

  var body: some View {
    Button(action: toggle) {
      HStack(spacing: Sizes.categoryGap) {
        (row.folded ? Icons.chevronRight : Icons.chevronDown).resizable().frame(width: Sizes.categoryIcon, height: Sizes.categoryIcon)
        Capitals(text: row.folded ? Words.c1NameShownOfTotalShown(name: row.name, shown: row.shown, total: row.total) : row.name)
        look.colors.hairline.frame(height: 1).frame(minWidth: 0)
      }
      .foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.leading)
      .padding(.horizontal, Sizes.rowPaddingHorizontal)
      .frame(maxWidth: .infinity, minHeight: max(Sizes.category, Sizes.touchTarget))
    }
    .buttonStyle(RowStyle())
    .accessibilityElement(children: .ignore) // see shortensInside
    .accessibilityAddTraits(.isButton)
    .accessibilityAddTraits(.isHeader)
    .accessibilityLabel(Text(verbatim: row.folded ? Words.c1NameShownOfTotalShown(name: row.name, shown: row.shown, total: row.total) : row.name))
    .accessibilityValue(Text(verbatim: row.folded ? Words.s413CategoryCollapsed() : Words.s413CategoryExpanded()))
  }
}

/// Grey bars in the shape of the list that comes.
struct ChannelSkeleton: View {
  @Environment(\.look) private var look
  @State private var faded = false
  /// How far the two bars of a row reach, as a share of the row.
  private let rows: [(name: Double, text: Double)] = [(0.62, 0.52), (0.44, 0.70), (0.78, 0.38), (0.52, 0.58), (0.70, 0.48), (0.38, 0.62), (0.58, 0.44), (0.48, 0.78)]

  var body: some View {
    VStack(spacing: 0) {
      ForEach(rows.indices, id: \.self) { at in
        GeometryReader { space in
          VStack(alignment: .leading, spacing: Sizes.skeletonLineGap) {
            RoundedRectangle(cornerRadius: Sizes.radiusTag).fill(Colors.surfaceHigh).frame(width: space.size.width * rows[at].name, height: Sizes.skeletonNameHeight)
            RoundedRectangle(cornerRadius: Sizes.radiusTag).fill(Colors.surface2).frame(width: space.size.width * rows[at].text, height: Sizes.skeletonTextHeight)
          }
          .frame(maxHeight: .infinity)
        }
        .frame(height: Sizes.skeletonRow).padding(.horizontal, Sizes.marginRow)
      }
    }
    .opacity(faded ? 0.5 : 1)
    .onAppear {
      let seconds = Motion.loadingSweep.seconds(look)
      if seconds > 0 { withAnimation(.easeInOut(duration: seconds).repeatForever()) { faded = true } }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: Words.c1LoadingChannels()))
  }
}
