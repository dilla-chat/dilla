import ScreenModels
import SwiftUI

/// Shows a short message over the page for six seconds, with at most one thing to do about it.
struct ToastHost: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @Environment(\.pause) private var pause
  let toast: Toast?
  let onAction: () -> Void
  let onGone: () -> Void

  var body: some View {
    ZStack(alignment: .bottom) {
      if let toast { ToastView(says: toast.says, onAction: onAction).id(toast.id).transition(look.reducedMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity)) }
    }
    .animation(Motion.toast.animation(look), value: toast?.id)
    .onChange(of: toast?.id, initial: true) { if let toast { announce(toast.says.text) } }
    .task(id: toast?.id) {
      guard toast != nil else { return }
      await pause(Motion.toastStay.seconds(look))
      if !Task.isCancelled { onGone() } // another one took its place
    }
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
      Text(verbatim: says.text).type(Type.interfaceLarge).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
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
    case .didNotWork(let code): Words.factorErrorOther(code: code)
    case .blocked(let name): Words.blockBlocked(name: name)
    case .noLongerInRoom(let room): Words.j3YouAreNoLongerIn(room: room)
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
          Text(verbatim: place).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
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
    .accessibilityLabel(Text(verbatim: name)).accessibilityValue(Text(verbatim: place))
    .padding(.horizontal, Sizes.marginBanner)
  }

  private var name: String {
    switch news {
    case .direct(let person), .mention(let person, _, _): person
    }
  }
  private var place: String {
    switch news {
    case .direct: Words.i3DirectMessage()
    case .mention(_, let channel, let server): Words.iMentionedYouChannelServer(channel: channel, server: server)
    }
  }
}
