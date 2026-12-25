import ScreenModels
import SwiftUI

/// "3 new" on the accent, "@1" on yellow for a mention of you. Its row says it in words.
struct MarkTag: View {
  let mark: Mark

  var body: some View {
    switch mark {
    case .none: EmptyView()
    case .new(let count): tag(Words.layoutRowNew(n: count), Colors.accent)
    case .mention(let count): tag("@\(count)", Colors.warn)
    }
  }

  private func tag(_ text: String, _ ground: Color) -> some View {
    Text(verbatim: text).type(Type.extraSmall.bold).foregroundStyle(Colors.inkOnAccent)
      .padding(.horizontal, Sizes.markPaddingHorizontal).padding(.vertical, Sizes.markPaddingVertical)
      .background(ground, in: RoundedRectangle(cornerRadius: Sizes.radiusSmall))
      .fixedSize()
  }
}

extension Mark {
  /// "3 new", "1 mention"; nothing when there is nothing.
  var spoken: String {
    switch self {
    case .none: ""
    case .new(let count): Words.layoutRowNew(n: count)
    case .mention(let count): Words.c1C3ServerNMentions(n: count)
    }
  }
}

/// The count on a tab.
struct TabCount: View {
  let mark: Mark

  var body: some View {
    switch mark {
    case .none: EmptyView()
    case .new(let count): circle(count, Colors.accent)
    case .mention(let count): circle(count, Colors.warn)
    }
  }

  private func circle(_ count: Int, _ ground: Color) -> some View {
    Text(verbatim: "\(count)").type(Type.tabLabel.bold).foregroundStyle(Colors.inkOnAccent)
      .padding(.horizontal, Sizes.tagPaddingHorizontal).frame(minWidth: Sizes.tabMark, minHeight: Sizes.tabMark)
      .background(ground, in: Capsule()).fixedSize()
  }
}

/// On a person who shares a screen.
struct LiveTag: View {
  var body: some View {
    Text(verbatim: Words.voiceRoomLive()).type(Type.micro.bold).foregroundStyle(Colors.inkOnAccent)
      .padding(.horizontal, Sizes.liveTagPaddingHorizontal).padding(.vertical, Sizes.liveTagPaddingVertical)
      .background(Colors.danger, in: RoundedRectangle(cornerRadius: Sizes.radiusTag)).fixedSize()
  }
}
