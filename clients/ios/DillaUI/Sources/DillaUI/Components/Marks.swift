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
  /// A muted place counts nothing but mentions.
  func of(muted: Bool) -> Mark { if muted, case .new = self { .none } else { self } }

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

/// The small words in capitals: a shared screen, a camera, and somebody who is a program.
enum Tag: CaseIterable {
  case live, cam, bot

  /// The mark of a camera is drawn "cam" and said "camera".
  fileprivate var words: (drawn: String, spoken: String) {
    switch self {
    case .live: (Words.voiceRoomLive(), Words.voiceRoomLive())
    case .cam: (Words.voiceRoomCam(), Words.voiceCameraOn())
    case .bot: (Words.layoutProfileBot(), Words.layoutProfileBot())
    }
  }
}

/// What is around it says it too, or it stands alone.
struct TagView: View {
  @Environment(\.look) private var look
  let tag: Tag
  /// In a picture that a person makes smaller, the letters stay as they are.
  var isFixed = false

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusTag), isLive = tag == .live // it is the one that asks for a look
    text.foregroundStyle(isLive ? Colors.inkOnAccent : Colors.textStrong)
      .padding(.horizontal, isLive ? Sizes.markTagPaddingSide : Sizes.markTagPaddingSideWithBorder).frame(minHeight: look.isLarge && !isFixed ? Sizes.markTagHeightLargestText : Sizes.markTagHeight)
      .background { if isLive { shape.fill(Colors.danger) } else { shape.strokeBorder(look.colors.controlEdge) } }
      .fixedSize()
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: tag.words.spoken)).accessibilityAddTraits(.isStaticText)
  }

  @ViewBuilder private var text: some View {
    if isFixed {
      Text(verbatim: tag.words.drawn).font(.custom(Type.mark.typeface, fixedSize: Type.mark.size)).tracking(Type.mark.tracking * Type.mark.size).textCase(.uppercase)
    } else {
      Text(verbatim: tag.words.drawn).type(Type.mark)
    }
  }
}
