import SwiftUI

/// One of a few: a ring that is filled for the chosen one, whose name is bold too.
struct PickRow: View {
  @Environment(\.look) private var look
  let title: String
  var detail: String?
  let isChosen: Bool
  let choose: () -> Void

  var body: some View {
    Button(action: choose) {
      HStack(spacing: Sizes.pickRowGap) {
        Circle().strokeBorder(isChosen ? look.colors.accentSign : look.colors.controlEdge, lineWidth: isChosen ? Sizes.radioRing : 1).frame(width: Sizes.radio, height: Sizes.radio)
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: title).type(isChosen ? Type.row.bold : Type.row).foregroundStyle(Colors.text)
          if let detail { Text(verbatim: detail).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.settingsRowPadding).frame(minHeight: Sizes.settingsRow)
    }
    .buttonStyle(RowStyle())
    .isOneButton()
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: detail ?? "")).accessibilityAddTraits(isChosen ? .isSelected : [])
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}

struct TickBox: View {
  @Environment(\.look) private var look
  let isTicked: Bool

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusSmall)
    ZStack {
      if isTicked {
        shape.fill(Colors.accent)
        Icons.check.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(Colors.inkOnAccent)
      } else {
        shape.strokeBorder(look.colors.controlEdge)
      }
    }
    .frame(width: Sizes.checkbox, height: Sizes.checkbox)
  }
}

/// Something a person confirms. A tick shows it, not the colour alone.
struct TickRow: View {
  @Environment(\.look) private var look
  let title: String
  let isTicked: Bool
  /// In a form it stands at the margin, in smaller letters.
  var isInForm = false
  var isOff = false
  let toggle: () -> Void

  var body: some View {
    Button(action: toggle) {
      HStack(spacing: Sizes.pickRowGap) {
        TickBox(isTicked: isTicked)
        Text(verbatim: title).type(isInForm ? Type.interfaceLarge : Type.body).foregroundStyle(isOff ? look.colors.textQuiet : Colors.text).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.horizontal, isInForm ? 0 : Sizes.marginRow).padding(.vertical, Sizes.settingsRowPadding).frame(minHeight: Sizes.checkboxRow)
    }
    .buttonStyle(RowStyle()).disabled(isOff)
    .isOneButton()
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: isTicked ? Words.voiceRoomOn() : Words.voiceRoomOff())).accessibilityAddTraits(.isToggle)
  }
}

/// A slider that says its value in words: "80 %".
struct ValueSlider: View {
  @Environment(\.look) private var look
  let title: String
  /// In per cent.
  let value: Int
  let range: ClosedRange<Int>
  var quiet = false
  let set: (Int) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: quiet ? 0 : Sizes.rowPreviewGap) {
      let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.fieldGap))
      layout {
        Text(verbatim: title).frame(maxWidth: .infinity, alignment: .leading)
        Text(verbatim: Words.voiceVolumeValue(n: value))
      }
      .type(quiet ? Type.extraSmall : Type.row).foregroundStyle(quiet ? look.colors.textQuiet : Colors.text)
      GeometryReader { space in
        let room = space.size.width - Sizes.sliderKnob, share = CGFloat(value - range.lowerBound) / CGFloat(range.count - 1)
        ZStack(alignment: .leading) {
          Capsule().fill(Colors.controlEdge).frame(height: Sizes.sliderTrack)
          Capsule().fill(Colors.accent).frame(width: share * room + Sizes.sliderKnob / 2, height: Sizes.sliderTrack)
          Circle().fill(Colors.knob).frame(width: Sizes.sliderKnob, height: Sizes.sliderKnob).offset(x: share * room)
        }
        .frame(maxHeight: .infinity).contentShape(Rectangle())
        // Up or down over it moves the page.
        .gesture(SidewaysPan(begins: { x, moving in abs(moving.width) > abs(moving.height) && x >= Sizes.backSwipeEdge }, moved: { at, _ in set(at, in: room) }, ended: { _ in }))
        .simultaneousGesture(SpatialTapGesture().onEnded { set($0.location.x, in: room) }) // no role: the slider's own, on the whole
      }
      .frame(height: Sizes.touchTarget)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: Words.voiceVolumeValue(n: value)))
    .accessibilityAdjustableAction { direction in
      let step = max((range.count - 1) / 20, 1)
      switch direction {
      case .increment: set(min(value + step, range.upperBound))
      case .decrement: set(max(value - step, range.lowerBound))
      @unknown default: break
      }
    }
  }

  private func set(_ at: CGFloat, in room: CGFloat) {
    let share = min(max((at - Sizes.sliderKnob / 2) / room, 0), 1)
    let new = range.lowerBound + Int((share * CGFloat(range.count - 1)).rounded())
    if new != value { set(new) }
  }
}
