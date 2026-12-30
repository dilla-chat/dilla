import ScreenModels
import SwiftUI

/// Under the header, over the messages: something came in another conversation. A tap leads there. It goes by itself, by a swipe up, or by
/// a reader's two-finger scrub. iOS has no setting that keeps it longer for a reader.
struct NewsHost: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @Environment(\.pause) private var pause
  let news: News?
  let open: (String) -> Void
  let gone: (String) -> Void

  /// So much of the list is under it: the oldest rows can be pulled out from there.
  static func room(_ look: LookSettings) -> CGFloat { Sizes.listPadding + Sizes.fileCard + (look.isLarge ? Sizes.fileCard : 0) + Sizes.shadowFloatingBlur }

  var body: some View {
    ZStack(alignment: .top) {
      if let news {
        NewsLineView(news: news) { open(news.id) }
          .simultaneousGesture(DragGesture().onEnded { if $0.translation.height < 0 { gone(news.id) } })
          // A reader's two-finger scrub takes it away, as it closes a sheet.
          .accessibilityAction(.escape) { gone(news.id) }
          .padding(.top, Sizes.listPadding)
          .id(news.id).transition(look.reducedMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
      }
    }
    .animation(Motion.toast.animation(look), value: news?.id)
    .accessibilitySortPriority(2)
    // Empty, it is no stop.
    .accessibilityHidden(news == nil)
    .onChange(of: news?.id, initial: true) { if let news { announce([news.title, news.whereItCame].joined(separator: " · ").plain, .usual) } }
    .task(id: news?.id) {
      guard let id = news?.id else { return }
      await pause(Motion.lineForNewsStay.seconds(look))
      if !Task.isCancelled { gone(id) } // else another one took its place
    }
  }
}

struct NewsLineView: View {
  @Environment(\.look) private var look
  let news: News
  let open: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusDropdown)
    Button(action: open) {
      HStack(spacing: Sizes.toastGap) {
        Avatar(person: news.person, size: Sizes.chip)
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: news.title).type(Type.interfaceLarge.bold).foregroundStyle(Colors.text).lineLimit(1).mayShorten()
          Text(ours: news.whereItCame).type(Type.interface).foregroundStyle(look.colors.textQuiet).lineLimit(1).mayShorten()
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        Text(verbatim: news.time).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
      }
      .padding(.horizontal, Sizes.toastPaddingHorizontal).padding(.vertical, Sizes.rowPreviewGap).frame(minHeight: Sizes.fileCard)
      .background(Colors.surfaceHigh, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }.contentShape(shape)
    }
    .buttonStyle(.plain).isOneButton()
    .accessibilityLabel(Text(said: [news.title, news.whereItCame, news.time].joined(separator: " · ")))
    .shadow(color: Colors.inkOnAccent.opacity(Double(Sizes.shadowFloatingOpacity) / 100), radius: Sizes.shadowFloatingBlur / 2, y: Sizes.shadowFloatingY)
    .padding(.horizontal, Sizes.marginBanner)
  }
}

extension News {
  /// What it says of the place that it came to.
  var whereItCame: String {
    switch place {
    case .dm: Words.i3DirectMessage()
    case .channel(let name, let server): "#\(name.isolated) · \(server.isolated)"
    }
  }
}
