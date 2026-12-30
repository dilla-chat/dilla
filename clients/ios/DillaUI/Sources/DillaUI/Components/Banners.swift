import ScreenModels
import SwiftUI

/// One block under the header or in a form, with a coloured edge that says how serious it is; its text says it too.
struct BannerView: View {
  @Environment(\.look) private var look
  let kind: BannerKind
  let text: String
  var detail: String?
  var button: (title: String, action: () -> Void)?
  var isBusy = false
  /// It goes on by itself, and a spinner says so.
  var waits = false
  /// The number in it counts down.
  var isCountdown = false
  /// It is announced as it comes, unless the page does so.
  var saysItself = true

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.bannerPadding)) : AnyLayout(HStackLayout(spacing: Sizes.bannerGap))
    layout {
      if waits { Spinner() }
      VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
        Text(ours: text).type(Type.interfaceLarge).foregroundStyle(Colors.text)
        if let detail { Text(ours: detail).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: text)).accessibilityValue(Text(said: detail?.plain ?? ""))
      if let button { SmallButton(title: button.title, action: button.action).disabled(isBusy) }
    }
    .padding(EdgeInsets(top: Sizes.bannerPadding, leading: Sizes.bannerPaddingStart, bottom: Sizes.bannerPadding, trailing: Sizes.bannerPadding))
    .frame(minHeight: Sizes.bannerMinHeight)
    .background(Colors.surface)
    .overlay(alignment: .leading) { edge.frame(width: Sizes.bannerEdge) }
    .clipShape(shape)
    .overlay { shape.strokeBorder(look.contrast && kind == .warning ? Colors.warn : look.colors.cardEdge).mask { Rectangle().padding(.leading, Sizes.bannerEdge) } }
    .modifier(SaidByItself(text: saysItself ? [text, detail].compactMap(\.self).joined(separator: " ") : nil, isCountdown: isCountdown))
  }

  private var edge: Color {
    switch kind {
    case .news: look.colors.faintSign
    case .warning: Colors.warn
    case .error: Colors.danger
    }
  }
}

private struct SaidByItself: ViewModifier {
  let text: String?
  let isCountdown: Bool
  func body(content: Content) -> some View { if let text { content.announced(text, isCountdown: isCountdown) } else { content } }
}
