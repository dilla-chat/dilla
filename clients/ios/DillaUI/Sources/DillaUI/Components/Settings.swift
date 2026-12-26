import SwiftUI

/// Rows of settings under a small label.
struct SettingsCard<Content: View>: View {
  @Environment(\.look) private var look
  let title: String?
  @ViewBuilder let content: Content

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      if let title {
        Capitals(text: title).foregroundStyle(look.colors.textQuiet).accessibilityAddTraits(.isHeader)
          .padding(EdgeInsets(top: Sizes.groupLabelPaddingTop, leading: Sizes.marginRow, bottom: Sizes.groupLabelPaddingBottom, trailing: Sizes.marginRow))
      }
      content
    }
  }
}

/// A row that leads on, with what is set there now. At a large text that goes under the name.
struct SettingsRow: View {
  @Environment(\.look) private var look
  let title: String
  var detail: String?
  var value: String?
  var isDanger = false
  /// A row that does something here has no "›".
  var opens = true
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      SettingsLine(title: title, detail: detail, isDanger: isDanger) {
        if let value { Text(verbatim: value).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(look.isLarge ? .leading : .trailing) }
      } end: {
        if opens { Text(verbatim: "›").type(Type.row).foregroundStyle(look.colors.faintSign).accessibilityHidden(true) }
      }
    }
    .buttonStyle(RowStyle())
    .isOneButton()
    .accessibilityLabel(Text(verbatim: title)).accessibilityValue(Text(verbatim: [detail, value].compactMap(\.self).joined(separator: " · ")))
  }
}

/// The system's switch in the design's colours. "On" or "Off" stands beside it, so that neither its colour nor its shape has to be read.
struct SwitchRow: View {
  @Environment(\.look) private var look
  let title: String
  var detail: String?
  let isOn: Bool
  var isOff = false
  let set: (Bool) -> Void

  var body: some View {
    let word = isOn ? Words.voiceRoomOn() : Words.voiceRoomOff()
    SettingsLine(title: title, detail: detail) {
      Text(verbatim: word).type(Type.interface).foregroundStyle(look.colors.textQuiet)
    } end: {
      Toggle(isOn: Binding(get: { isOn }, set: { set($0) })) {}.labelsHidden().tint(Colors.accent)
    }
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: title)).accessibilityValue(Text(verbatim: [detail, word].compactMap(\.self).joined(separator: " · ")))
    .accessibilityAddTraits(.isToggle)
    .accessibilityAction { set(!isOn) }
    .disabled(isOff)
  }
}

private struct SettingsLine<Side: View, End: View>: View {
  @Environment(\.look) private var look
  let title: String
  var detail: String?
  var isDanger = false
  @ViewBuilder let side: Side
  @ViewBuilder let end: End

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.textGapSmall)) : AnyLayout(HStackLayout(spacing: Sizes.settingsRowGap))
    HStack(spacing: Sizes.settingsRowGap) {
      layout {
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: title).type(Type.body).foregroundStyle(isDanger ? Colors.danger : Colors.text)
          if let detail { Text(verbatim: detail).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        side
      }
      end
    }
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, look.isLarge ? Sizes.largestSettingsRowPadding : Sizes.settingsRowPadding)
    .frame(minHeight: detail == nil ? Sizes.settingsRow : Sizes.settingsRowTwoLines)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}
