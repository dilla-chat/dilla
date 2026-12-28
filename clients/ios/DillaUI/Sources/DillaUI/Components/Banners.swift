import ScreenModels
import SwiftUI

/// One block under the header or in a form, with a coloured edge that says how serious it is; its text says it too.
struct BannerView: View {
  @Environment(\.look) private var look
  let kind: BannerKind
  let text: String
  var detail: String?
  /// What has to be known before it, in the same letters.
  var before: String?
  var button: (title: String, action: () -> Void)?
  var isBusy = false
  /// The number in it counts down.
  var isCountdown = false

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.bannerPadding)) : AnyLayout(HStackLayout(spacing: Sizes.bannerGap))
    layout {
      VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
        if let before { Text(ours: before).type(Type.interfaceLarge).foregroundStyle(Colors.text) }
        Text(ours: text).type(Type.interfaceLarge).foregroundStyle(Colors.text)
        if let detail { Text(ours: detail).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: before ?? text)).accessibilityValue(Text(said: [before == nil ? nil : text, detail].compactMap(\.self).joined(separator: " · ")))
      if let button { SmallButton(title: button.title, action: button.action).disabled(isBusy) }
    }
    .padding(EdgeInsets(top: Sizes.bannerPadding, leading: Sizes.bannerPaddingStart, bottom: Sizes.bannerPadding, trailing: Sizes.bannerPadding))
    .frame(minHeight: Sizes.bannerMinHeight)
    .background(Colors.surface)
    .overlay(alignment: .leading) { edge.frame(width: Sizes.bannerEdge) }
    .clipShape(shape)
    .overlay { shape.strokeBorder(look.contrast && kind == .warning ? Colors.warn : look.colors.cardEdge).mask { Rectangle().padding(.leading, Sizes.bannerEdge) } }
    .announced([before, text].compactMap(\.self).joined(separator: " "), isCountdown: isCountdown)
  }

  private var edge: Color {
    switch kind {
    case .news: look.colors.faintSign
    case .warning: Colors.warn
    case .error: Colors.danger
    }
  }
}
