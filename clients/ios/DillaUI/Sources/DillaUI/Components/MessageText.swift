import ScreenModels
import SwiftUI

/// What lies behind a part of a text.
private struct Ground: TextAttribute {
  enum Kind { case mentionOfYou, mention, code, hidden }
  let kind: Kind
}

/// A message's text: names on their ground, links that open, and texts that are hidden until they are touched.
struct MessageText: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  @Environment(\.displayScale) private var scale
  @Binding var shown: Set<Int>
  let spans: [Span]
  let onAction: (MessageAction) -> Void

  var body: some View {
    spans.indices.reduce(Text(verbatim: "")) { $0 + part($1) }
      .type(Type.body).foregroundStyle(look.colors.textBody)
      .textRenderer(GroundRenderer(look: look))
      .tint(look.colors.accentSign)
      .environment(\.openURL, OpenURLAction { url in
        // The address is only the place of the part in the message, so nothing can leave the app from here.
        guard let at = Int(url.relativeString), spans.indices.contains(at) else { return .discarded }
        open(at)
        return .handled
      })
  }

  private func open(_ at: Int) {
    switch spans[at] {
    case .channelLink(let channel): onAction(.openChannel(channel))
    case .link(let link): onAction(.openLink(link))
    case .spoiler: shown.formSymmetricDifference([at])
    default: break
    }
  }

  private func part(_ at: Int) -> Text {
    switch spans[at] {
    case .plain(let text): return Text(verbatim: text)
    case .mention(let name, let you):
      return Text(verbatim: "@\(name)").foregroundStyle(you ? Colors.warn : Colors.accent2).customAttribute(Ground(kind: you ? .mentionOfYou : .mention))
    case .channelLink(let name): return pressed("#\(name)", at, look.colors.accentSign)
    case .link(let link): return pressed(link, at, look.colors.accentSign)
    case .spoiler(let text):
      let isShown = shown.contains(at)
      return pressed(text, at, isShown ? look.colors.textBody : .clear).customAttribute(Ground(kind: isShown ? .code : .hidden))
    case .code(let text): return Text(verbatim: text).customAttribute(Ground(kind: .code))
    case .emoji(let ref, let name):
      let size = Type.body.at(look.textFactor).size * 4 / 3
      let drawing = ImageRenderer(content: pictures.picture(ref).frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusTag)))
      drawing.scale = scale
      guard let image = drawing.uiImage else { return Text(verbatim: ":\(name):") }
      return Text(Image(uiImage: image)).baselineOffset(-size / 6)
    }
  }

  private func pressed(_ text: String, _ at: Int, _ color: Color) -> Text {
    var part = AttributedString(text)
    part.link = URL(string: "\(at)")
    part.foregroundColor = color
    return Text(part)
  }
}

private struct GroundRenderer: TextRenderer {
  let look: LookSettings
  var displayPadding: EdgeInsets { EdgeInsets(top: 0, leading: Sizes.mentionPadding, bottom: 0, trailing: Sizes.mentionPadding) }

  func draw(layout: SwiftUI.Text.Layout, in context: inout GraphicsContext) {
    for line in layout {
      for run in line {
        if let ground = run[Ground.self] {
          let box = run.typographicBounds.rect.insetBy(dx: -Sizes.mentionPadding, dy: 0)
          context.fill(Path(roundedRect: box, cornerRadius: Sizes.radiusTag), with: .color(color(ground.kind)))
          if look.contrast && ground.kind == .mentionOfYou {
            context.fill(Path(CGRect(x: box.minX, y: box.maxY - Sizes.focusRing, width: box.width, height: Sizes.focusRing)), with: .color(Colors.warn))
          }
        }
        context.draw(run)
      }
    }
  }

  private func color(_ kind: Ground.Kind) -> Color {
    switch kind {
    case .mentionOfYou: Colors.tintMention
    case .mention: Colors.tintAccent
    case .code: Colors.surfaceHigh
    case .hidden: look.colors.controlEdge
    }
  }
}

extension [Span] {
  /// The text as it is said. What is hidden stays so until it is shown.
  func spoken(shown: Set<Int> = []) -> String {
    enumerated().map { at, span in
      switch span {
      case .plain(let text), .link(let text), .code(let text): text
      case .mention(let name, _): "@\(name)"
      case .channelLink(let name): "#\(name)"
      case .spoiler(let text): shown.contains(at) ? text : Words.d2HiddenTextTapToShow()
      case .emoji(_, let name): name
      }
    }.joined()
  }
}
