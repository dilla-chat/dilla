import ScreenModels
import SwiftUI

/// A round button with its word under it. Its word changes with its state: the colour does not say it alone.
struct DockButton: View {
  enum Kind { case rest, off, on, leave }

  @Environment(\.look) private var look
  let icon: Image
  let title: String
  var kind = Kind.rest
  /// What a screen reader hears, where the word alone is not enough.
  var spoken: String?
  var isOff = false
  let action: () -> Void

  var body: some View {
    let side = look.isLarge ? Sizes.largestDockDisc : Sizes.dockDisc
    Button(action: action) {
      VStack(spacing: Sizes.dockDiscGap) {
        icon.resizable().frame(width: Sizes.dockIcon, height: Sizes.dockIcon).foregroundStyle(ink)
          .frame(width: side, height: side)
          .background(kind == .leave ? Colors.danger : kind == .off ? Colors.tintDanger : Colors.surfaceHigh, in: Circle())
          .overlay { Circle().strokeBorder(kind == .rest ? look.colors.controlEdgeRaised : kind == .on ? look.colors.accentSign : Colors.danger) }
        Text(verbatim: title).type(Type.dockLabel).foregroundStyle(kind == .off || kind == .leave ? Colors.danger : Colors.textStrong).lineLimit(1).fixedSize()
      }
      .frame(minWidth: Sizes.dockDiscWidth).contentShape(Rectangle())
    }
    .buttonStyle(.plain).disabled(isOff)
    .accessibilityLabel(Text(said: spoken ?? title))
    .accessibilityShowsLargeContentViewer { Label { Text(verbatim: title) } icon: { icon } }
  }

  private var ink: Color {
    switch kind {
    case .rest: Colors.text
    case .off: Colors.danger
    case .on: look.colors.accentSign
    case .leave: Colors.inkOnAccent
    }
  }
}

/// What a person can do in the dock.
enum DockAction: Equatable, Sendable { case mic, deafen, outputs, leave }

/// The buttons at the bottom of a voice room.
struct Dock: View {
  enum Leave { case room, call }

  let state: DockState
  let leave: Leave
  let onAction: (DockAction) -> Void

  var body: some View {
    HStack(alignment: .top, spacing: 0) {
      button { MicButton(mic: state.mic) { onAction(.mic) } }
      button { DeafenButton(isDeafened: state.deafened) { onAction(.deafen) } }
      button { OutputButton(output: state.output) { onAction(.outputs) } }
      button { LeaveButton(leave: leave) { onAction(.leave) } }
    }
    .padding(.horizontal, Sizes.sheetPaddingHorizontal).padding(.vertical, Sizes.toastPaddingVertical)
  }

  private func button(@ViewBuilder _ button: () -> some View) -> some View { button().frame(maxWidth: .infinity) }
}

struct MicButton: View {
  let mic: Mic
  let action: () -> Void

  var body: some View {
    switch mic {
    case .on: DockButton(icon: Icons.microphone, title: Words.androidMute(), action: action)
    case .muted: DockButton(icon: Icons.microphoneOff, title: Words.voiceRoomUnmute(), kind: .off, action: action)
    case .off: DockButton(icon: Icons.microphoneOff, title: Words.voiceRoomMicOff(), kind: .off, action: action)
    // Only a moderator can undo it, so it says how things are.
    case .mutedByModerator: DockButton(icon: Icons.microphoneOff, title: Words.voiceStateMuted(), kind: .off, spoken: Words.voiceModMutedMarker(), isOff: true, action: action)
    }
  }
}

struct DeafenButton: View {
  let isDeafened: Bool
  let action: () -> Void

  var body: some View {
    DockButton(icon: isDeafened ? Icons.headsetOff : Icons.headset, title: isDeafened ? Words.voiceRoomUndeafen() : Words.callStageBarDeafen(), kind: isDeafened ? .off : .rest, action: action)
  }
}

struct OutputButton: View {
  let output: OutputKind
  let action: () -> Void

  var body: some View { DockButton(icon: icon, title: title, spoken: Words.voiceRoomSoundOutputRouteChange(route: title), action: action) }

  private var title: String {
    switch output {
    case .speaker: Words.voiceRoomSpeaker()
    case .earpiece: Words.dmCallEarpiece()
    case .headset: Words.voiceRoomHeadset()
    }
  }
  var icon: Image {
    switch output {
    case .speaker: Icons.speaker
    case .earpiece: Icons.call
    case .headset: Icons.headset
    }
  }
}

struct LeaveButton: View {
  let leave: Dock.Leave
  let action: () -> Void

  var body: some View { DockButton(icon: Icons.callEnd, title: leave == .room ? Words.androidLeave() : Words.dmCallEnd(), kind: .leave, action: action) }
}

/// Where the sound comes out: one row for each way, with the one in use marked by a word.
struct OutputSheet: View {
  @Environment(\.look) private var look
  let state: OutputState
  let choose: (String) -> Void
  let more: () -> Void
  let onClose: () -> Void

  var body: some View {
    BottomSheet(size: .small, title: Words.voiceRoomSoundOutput(), mayGrow: true, onClose: onClose) {
      ForEach(state.outputs.eachOnce(), content: row)
      if state.more { SheetRow(row: SheetAction(title: Words.voiceRoomMore(), side: "›", action: more)) }
    }
  }

  private func row(_ output: Output) -> some View {
    let (name, detail) = output.way.words
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.textGapSmall)) : AnyLayout(HStackLayout(spacing: Sizes.memberRowGap))
    return Button { choose(output.id) } label: {
      layout {
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: name).type(output.inUse ? Type.row.bold : Type.row).foregroundStyle(Colors.text)
          if let detail { Text(verbatim: detail).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        if output.inUse { Text(verbatim: "✓ \(Words.voiceRoomInUse())").type(Type.interface).foregroundStyle(look.colors.accentSign) }
      }
      .padding(.horizontal, Sizes.sheetRowPadding).padding(.vertical, Sizes.dropdownPadding).frame(minHeight: Sizes.outputRow)
    }
    .buttonStyle(RowStyle())
    .isOneButton()
    .accessibilityLabel(Text(said: name)).accessibilityValue(Text(said: [detail, output.inUse ? Words.voiceRoomInUse() : nil].compactMap(\.self).joined(separator: " · "))).accessibilityAddTraits(output.inUse ? .isSelected : [])
    .overlay(alignment: .top) { look.colors.hairline.frame(height: 1) }
  }
}

extension Output.Way {
  fileprivate var words: (name: String, detail: String?) {
    switch self {
    case .speaker: (Words.voiceRoomSpeaker(), Words.voiceRoomThisIphone())
    case .earpiece: (Words.voiceRoomEarpiece(), Words.voiceRoomHeldToTheEar())
    case .bluetooth(let name): (name.plain, Words.voiceRoomBluetooth())
    case .wired: (Words.voiceRoomWiredHeadset(), Words.voiceRoomPluggedIn())
    case .other(let name): (name.plain, nil)
    }
  }
}
