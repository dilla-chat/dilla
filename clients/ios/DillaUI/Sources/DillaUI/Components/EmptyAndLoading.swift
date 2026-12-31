import SwiftUI

/// A drawing in a ring, over a title that stands in the middle.
struct RoundMark: View {
  @Environment(\.look) private var look
  let icon: Image
  let ink: Color

  var body: some View {
    icon.resizable().frame(width: Sizes.emptyIcon, height: Sizes.emptyIcon).foregroundStyle(ink)
      .frame(width: Sizes.emptyMark, height: Sizes.emptyMark).overlay { Circle().strokeBorder(look.colors.controlEdge) }
  }
}

/// Where nothing is yet: what will be here, in one sentence, and at most one way to begin.
struct EmptyNote: View {
  @Environment(\.look) private var look
  var icon: Image?
  /// The icon's colour, where it is a sign: quiet otherwise.
  var ink: Color?
  /// Something is on its way, and the title says what.
  var isWaiting = false
  let title: String
  var text: String?
  /// A paragraph of its own under the text, heard apart from it.
  var more: String?
  var button: (title: String, action: () -> Void)?

  var body: some View {
    VStack(spacing: 0) {
      if let icon { RoundMark(icon: icon, ink: ink ?? look.colors.textQuiet).padding(.bottom, Sizes.emptyMarkBelow) }
      if isWaiting { Spinner().padding(.bottom, Sizes.marginRow) }
      Text(ours: title).type(Type.medium).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader)
      ForEach([text, more].compactMap(\.self), id: \.self) { paragraph in
        Text(ours: paragraph).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.sheetTitleGap)
      }
      if let button { WideButton(title: button.title, action: button.action).padding(.top, Sizes.formButtonTop) }
    }
    .multilineTextAlignment(.center).padding(.horizontal, Sizes.emptyPadding).frame(maxWidth: .infinity)
  }
}

/// What stands alone on a page: in the middle, and it scrolls where that is not room enough.
struct CentredPage<Content: View>: View {
  @ViewBuilder let content: Content

  var body: some View {
    GeometryReader { space in
      ScrollView { VStack(spacing: 0) { content }.padding(.vertical, Sizes.listPadding).frame(maxWidth: .infinity, minHeight: space.size.height) }.scrollBounceBehavior(.basedOnSize)
    }
  }
}

/// Grey bars in the shape of the rows that come, with a circle where each has a face.
struct RowSkeleton: View {
  /// Said while it stands alone; nil where something else says that more comes.
  var label: String?
  var count = 3

  var body: some View {
    VStack(spacing: 0) {
      ForEach(0..<count, id: \.self) { _ in
        HStack(spacing: Sizes.memberRowGap) {
          Circle().fill(Colors.surfaceHigh).frame(width: Sizes.avatarMessage, height: Sizes.avatarMessage)
          GeometryReader { space in
            VStack(alignment: .leading, spacing: Sizes.skeletonLineGap) {
              RoundedRectangle(cornerRadius: Sizes.radiusTag).fill(Colors.surfaceHigh).frame(width: space.size.width * 0.62, height: Sizes.skeletonNameHeight)
              RoundedRectangle(cornerRadius: Sizes.radiusTag).fill(Colors.surface2).frame(width: space.size.width * 0.52, height: Sizes.skeletonTextHeight)
            }
            .frame(maxHeight: .infinity)
          }
        }
        .frame(height: Sizes.skeletonRow).padding(.horizontal, Sizes.marginRow)
      }
    }
    .loadingPulse()
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(said: label ?? "")).accessibilityHidden(label == nil)
  }
}

extension View {
  /// Fades in and out while something loads; stands still with reduced motion.
  func loadingPulse() -> some View { modifier(LoadingPulse()) }
}

private struct LoadingPulse: ViewModifier {
  @Environment(\.look) private var look
  @State private var faded = false

  func body(content: Content) -> some View {
    content.opacity(faded ? 0.5 : 1)
      .onChange(of: look.reducedMotion, initial: true) {
        let seconds = Motion.loadingSweep.seconds(look)
        withAnimation(seconds > 0 ? .easeInOut(duration: seconds).repeatForever() : .linear(duration: 0)) { faded = seconds > 0 }
      }
  }
}
