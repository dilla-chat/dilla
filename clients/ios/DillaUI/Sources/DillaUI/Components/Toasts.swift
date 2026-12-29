import ScreenModels
import SwiftUI

/// Shows a short message over the page for six seconds, with at most one thing to do about it. A swipe to a side takes it away.
/// Each showing has a life of its own: the same message again, even in the moment in which it went, is said again and has its whole time.
/// `onGone` is called once for each, and the model has taken the message away when that returns.
struct ToastHost: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @Environment(\.pause) private var pause
  @State private var number = 0
  @State private var moved: CGFloat = 0
  @State private var width: CGFloat = 0
  let toast: Toast?
  let onAction: () -> Void
  let onGone: () -> Void

  private struct Showing: Hashable {
    let id: String
    let number: Int
  }
  private var showing: Showing? { toast.map { Showing(id: $0.id, number: number) } }

  var body: some View {
    ZStack(alignment: .bottom) {
      if let toast {
        ToastView(says: toast.says, onAction: onAction)
          .offset(x: moved).opacity(width > 0 ? 1 - Double(abs(moved) / width) : 1)
          .gesture(SidewaysPan(begins: { x, moving in abs(moving.width) > abs(moving.height) && (moving.width < 0 || x >= Sizes.backSwipeEdge) }, moved: { _, way in moved = way }, ended: { way in
            if Self.goes(at: way, of: width) { gone() } else { withAnimation(Motion.swipeToReplyBack.animation(look)) { moved = 0 } }
          }))
          .id(showing).transition(look.reducedMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
      }
    }
    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    .animation(Motion.toast.animation(look), value: showing)
    .onChange(of: showing, initial: true) {
      moved = 0
      if let toast { announce(toast.says.text.plain, .usual) }
    }
    .task(id: showing) {
      guard toast != nil else { return }
      await pause(Motion.toastStay.seconds(look))
      if !Task.isCancelled { gone() } // else another one took its place
    }
  }

  /// Far enough to a side that it is meant.
  static func goes(at way: CGFloat, of width: CGFloat) -> Bool { width > 0 && abs(way) >= width * CGFloat(Sizes.toastSwipeAway) / 100 }

  private func gone() {
    onGone()
    number += 1 // what is there now came after it
  }
}

struct ToastView: View {
  @Environment(\.look) private var look
  let says: Toast.Says
  let onAction: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.toastGap))
    layout {
      Text(ours: says.text).type(Type.interfaceLarge).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
      if let button = says.button {
        Button(action: onAction) {
          Text(verbatim: button).type(Type.interfaceLarge.semibold).foregroundStyle(look.colors.accentSign)
            .padding(.horizontal, look.isLarge ? 0 : Sizes.toastButtonPadding).frame(minHeight: Sizes.buttonSmall).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.vertical, look.isLarge ? 0 : -Sizes.toastButtonPadding)
      }
    }
    .padding(.vertical, Sizes.toastPaddingVertical).padding(.horizontal, Sizes.toastPaddingHorizontal)
    .background(Colors.toast)
    .overlay(alignment: .leading) { (says.isWarning ? Colors.warn : look.colors.faintSign).frame(width: Sizes.bannerEdge) }
    .clipShape(shape)
    .overlay { shape.strokeBorder(look.colors.cardEdge).mask { Rectangle().padding(.leading, Sizes.bannerEdge) } }
    .shadow(color: Colors.inkOnAccent.opacity(1 / 2), radius: Sizes.shadowFloatingBlur / 2, y: Sizes.stageInset)
    .padding(.horizontal, Sizes.marginBanner)
  }
}

extension Toast.Says {
  var text: String {
    switch self {
    case .didNotWork(let code): DillaUI.didNotWork(code) { Words.factorErrorOther(code: $0) }
    case .blocked(let name): Words.blockBlocked(name: name.isolated)
    case .noLongerInRoom(let room): Words.j3YouAreNoLongerIn(room: room.isolated)
    case .filesTooLarge: Words.shellTrayOverLimitToast()
    }
  }

  fileprivate var button: String? {
    switch self {
    case .blocked: Words.hUnblock()
    case .noLongerInRoom: Words.j3Rejoin()
    case .didNotWork, .filesTooLarge: nil
    }
  }

  fileprivate var isWarning: Bool { if case .noLongerInRoom = self { true } else { false } }
}

/// The line under the header for something in another conversation. It opens that conversation.
struct NewsLineView: View {
  @Environment(\.look) private var look
  let news: NewsLine
  let person: Person?
  let open: () -> Void

  var body: some View {
    Button(action: open) {
      HStack(spacing: Sizes.bannerGap) {
        if let person { Avatar(person: person, size: Sizes.avatarMessage) }
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: name).type(Type.interfaceLarge.bold).foregroundStyle(Colors.text)
          Text(ours: place).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.vertical, Sizes.bannerPadding).padding(.horizontal, Sizes.bannerPaddingStart).frame(minHeight: Sizes.bannerMinHeight)
      .background(Colors.toast, in: RoundedRectangle(cornerRadius: Sizes.radiusButton))
      .overlay { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.cardEdge) }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .isOneButton()
    .accessibilityLabel(Text(said: name)).accessibilityValue(Text(said: place))
    .padding(.horizontal, Sizes.marginBanner)
  }

  private var name: String {
    switch news {
    case .direct(let person), .mention(let person, _, _): person.plain
    }
  }
  var place: String {
    switch news {
    case .direct: Words.i3DirectMessage()
    case .mention(_, let channel, let server): Words.iMentionedYouChannelServer(channel: channel.isolated, server: server.isolated)
    }
  }
}
