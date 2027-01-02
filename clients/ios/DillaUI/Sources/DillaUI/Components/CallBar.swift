import ScreenModels
import SwiftUI

/// The call that goes on, above the tabs. It leads back to it, and has the two things one must reach at once.
extension View {
  /// VoiceOver's Magic Tap mutes and unmutes the call from anywhere on a page that shows its bar, as it does in the room. Without a
  /// call the page offers none, and the system's own (play and pause) is left to it. The page stays the same view either way.
  func magicTapMutes(_ bar: CallBar?, _ mute: @escaping () -> Void) -> some View {
    accessibilityActions {
      if bar != nil { Color.clear.accessibilityAction(.magicTap, mute) }
    }
  }
}

struct CallBarView: View {
  @Environment(\.look) private var look
  @Environment(\.isLowWindow) private var isLow
  let bar: CallBar
  let open: () -> Void
  let mute: () -> Void
  let leave: () -> Void

  var body: some View {
    HStack(spacing: Sizes.callBarGap) {
      Button(action: open) {
        HStack(spacing: Sizes.callBarGap) {
          if bar.state == .rejoining { Spinner(ink: Colors.warn) } else { Icons.signalBars.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(Colors.live) }
          let layout = isLow ? AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.fieldGap)) : AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.textGapSmall))
          layout {
            Text(ours: title).type(Type.interfaceLarge.bold).foregroundStyle(bar.state == .rejoining ? Colors.warn : Colors.liveText)
            let detail = Text(ours: self.detail).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
            // Names may end in "…", a sentence of ours may not.
            // In one line there is no room for it.
            if bar.state == .rejoining { if !isLow { detail } } else { detail.lineLimit(look.isLarge ? 2 : 1).mayShorten() }
          }
          .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(minHeight: isLow ? Sizes.touchTarget : Sizes.callBar).contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .isOneButton()
      .accessibilityLabel(Text(said: spoken)).accessibilityValue(Text(said: bar.state == .rejoining ? Words.j3ThisCanTakeUpTo() : ""))
      let isMuted = bar.state == .muted
      disc(isMuted ? Icons.microphoneOff : Icons.microphone, isMuted ? Words.voiceRoomUnmute() : Words.androidMute(), isRed: isMuted, action: mute)
      disc(Icons.callEnd, leaves, isRed: true, isSoft: true, action: leave)
    }
    .padding(.leading, Sizes.callBarPaddingStart).padding(.trailing, Sizes.callBarPaddingEnd)
    .background(Colors.surface)
    .overlay(alignment: .top) { look.colors.cardEdge.frame(height: 1) }
  }

  private var leaves: String { if case .dm = bar.place { Words.callsystemEndTheCall() } else { Words.j3HomeDuringLeaveVoice() } }

  /// `isSoft`: the way out, whose edge is quieter than that of something that is off.
  private func disc(_ icon: Image, _ name: String, isRed: Bool, isSoft: Bool = false, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      icon.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(isRed ? Colors.danger : Colors.text)
        .frame(width: Sizes.callBarDisc, height: Sizes.callBarDisc)
        .background(isRed ? Colors.tintDanger : Colors.surfaceHigh, in: Circle()).overlay { Circle().strokeBorder(isRed ? Colors.danger.opacity(isSoft && !look.contrast ? Double(Sizes.leaveSoftEdgeOpacity) / 100 : 1) : look.colors.controlEdgeRaised) }
        .contentShape(Circle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(said: name))
  }

  var title: String {
    guard bar.state == .rejoining else { return Words.voiceDockConnected() }
    switch bar.place {
    case .room(let name, _), .dm(let name): return Words.j3RejoiningRoom(room: name.isolated)
    }
  }

  var detail: String {
    if bar.state == .rejoining { return Words.j3ThisCanTakeUpTo() }
    switch bar.place {
    case .room(let name, let server): return Words.j3RoomServer(room: name.isolated, server: server.isolated)
    case .dm(let title): return Words.k3DmDuringCallWithNameTime(name: title.isolated, time: bar.time ?? "")
    }
  }

  private var spoken: String {
    if bar.state == .rejoining { return title }
    switch bar.place {
    case .room(let name, _): return Words.j3HomeDuringVoiceConnectedInRoomReturn(room: name)
    case .dm(let title): return Words.k3DmDuringVoiceConnectedCallWithName(name: title)
    }
  }
}
