import ScreenModels
import SwiftUI

/// What lies behind a part of a text.
private struct Ground: TextAttribute {
  enum Kind { case mentionOfYou, mention, code, hidden }
  let kind: Kind
}

/// Which of the message's spans a part of the drawn text is.
struct PieceMark: TextAttribute { let at: Int }

/// A message's text: names on their ground, links that open, and texts that are hidden until they are touched.
struct MessageText: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  @Environment(\.displayScale) private var scale
  /// So many letters are in a line at most. Each is as wide as another: that part of their size.
  private static let mostLetters = 72, letter = 0.6
  let spans: [Span]
  /// The hidden texts that are shown, by their place among the spans.
  var opened: Set<Int> = []
  /// Instead of a text's usual colour.
  var ink: Color?
  /// Only these of the spans: a block of a message laid out in blocks. Their places among all the spans stay theirs.
  var range: Range<Int>?
  /// Another style for all of it: a heading's, a quote's.
  var token = Type.messageBody
  let onAction: (MessageAction) -> Void

  var body: some View {
    let ink = ink ?? look.colors.textBody
    (range ?? spans.indices).reduce(Text(verbatim: "")) { $0 + part($1, ink).customAttribute(PieceMark(at: $1)) }
      .type(token).foregroundStyle(ink)
      .textRenderer(GroundRenderer(look: look))
      .tint(look.colors.accentSign)
      .frame(maxWidth: Type.messageBody.at(look.textFactor).size * Self.letter * Double(Self.mostLetters), alignment: .leading)
      .environment(\.openURL, OpenURLAction { url in
        // The address is only the place of the part in the message, so nothing can leave the app from here.
        guard let at = Int(url.relativeString), spans.indices.contains(at), let action = spans[at].action(at: at, opened: opened) else { return .discarded }
        onAction(action)
        return .handled
      })
  }

  /// Each piece of somebody stands in an isolate, so that none turns what is beside it.
  private func part(_ at: Int, _ ink: Color) -> Text {
    switch spans[at] {
    case .plain(let text): return Text(verbatim: text.plain)
    case .mention(_, let name, true): return Text(verbatim: "@\(name)".isolated).foregroundStyle(Colors.warn).customAttribute(Ground(kind: .mentionOfYou))
    case .mention(_, let name, false): return pressed("@\(name)", at, Colors.accent2).customAttribute(Ground(kind: .mention))
    case .channelLink(_, let name): return pressed("#\(name)", at, look.colors.accentSign)
    case .link(let link): return pressed(link.shown, at, look.colors.accentSign, isUnderlined: true)
    case .spoiler(let text):
      // The words that lie there are not the text, so nothing that looks at the screen can find it.
      if opened.contains(at) { return Text(verbatim: text.isolated).customAttribute(Ground(kind: .code)) }
      return pressed(Words.d2HiddenTextTapToShow(), at, .clear).customAttribute(Ground(kind: .hidden))
    case .styled(let text, let style):
      if style.contains(.muted) { return Text(verbatim: text.isolated).font(Type.linkHost.font(Type.linkHost.at(look.textFactor).size)).foregroundStyle(look.colors.textQuiet) }
      return Text(verbatim: text.isolated).bold(style.contains(.strong)).italic(style.contains(.em)).strikethrough(style.contains(.strike))
    case .code(let text):
      return Text(verbatim: text.isolated).font(Type.inlineCode.font(Type.inlineCode.at(look.textFactor).size)).foregroundStyle(Colors.text).customAttribute(Ground(kind: .code))
    case .emoji(let ref, let name):
      let size = Type.messageBody.at(look.textFactor).size * CGFloat(Sizes.emojiInText) / 100
      let drawing = ImageRenderer(content: pictures.picture(ref).frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusTag)))
      drawing.scale = scale
      guard let image = drawing.uiImage else { return Text(verbatim: ":\(name):".isolated) }
      return Text(Image(uiImage: image)).baselineOffset(-size / 6)
    }
  }

  private func pressed(_ text: String, _ at: Int, _ color: Color, isUnderlined: Bool = false) -> Text {
    var part = AttributedString(text.isolated)
    part.link = URL(string: "\(at)")
    part.foregroundColor = color
    if isUnderlined { part.underlineStyle = .single }
    return Text(part)
  }
}

private struct GroundRenderer: TextRenderer {
  let look: LookSettings
  var displayPadding: EdgeInsets { EdgeInsets(top: 0, leading: Sizes.mentionPadding, bottom: 0, trailing: Sizes.mentionPadding) }

  func draw(layout: SwiftUI.Text.Layout, in context: inout GraphicsContext) {
    let under = look.lengths.mentionUnderline
    for line in layout {
      for run in line {
        if let ground = run[Ground.self] {
          let box = run.typographicBounds.rect.insetBy(dx: -Sizes.mentionPadding, dy: 0)
          context.fill(Path(roundedRect: box, cornerRadius: Sizes.radiusTag), with: .color(color(ground.kind)))
          if under > 0, ground.kind == .mentionOfYou || ground.kind == .mention {
            context.fill(Path(CGRect(x: box.minX, y: box.maxY - under, width: box.width, height: under)), with: .color(ground.kind == .mention ? Colors.accent : Colors.warn))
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

extension Span {
  /// What a tap on it does. Your own name leads nowhere: you know who you are.
  func action(at: Int, opened: Set<Int>) -> MessageAction? {
    switch self {
    case .mention(let id, _, false): .openPerson(id: id)
    case .channelLink(let id, _): .openChannel(id: id)
    case .link(let link): .openLink(link)
    case .spoiler where !opened.contains(at): .showHidden(at: at)
    case .plain, .mention, .spoiler, .code, .emoji, .styled: nil
    }
  }

  func spoken(at: Int, opened: Set<Int>) -> String {
    switch self {
    case .plain(let text), .code(let text), .styled(let text, _): text
    case .link(let link): link.shown
    case .mention(_, let name, _): "@\(name)"
    case .channelLink(_, let name): "#\(name)"
    case .spoiler(let text): opened.contains(at) ? text : Words.d2HiddenTextTapToShow()
    case .emoji(_, let name): name
    }
  }
}

extension [Span] {
  /// The text as it is said. What is hidden stays so until it is shown.
  func spoken(opened: Set<Int> = [], blocks: [MessageBlock] = []) -> String {
    var heads: [Int: String] = [:]
    for case .code(let at, let language) in blocks {
      guard case .code(let code) = self[at] else { continue }
      let lines = code.split(separator: "\n", omittingEmptySubsequences: false).count
      heads[at] = "\(language.map { Words.d2CodeCodeLanguageNLines(language: $0, n: lines) } ?? Words.d2CodeCodeNLines(n: lines)) · "
    }
    return enumerated().map { (heads[$0] ?? "") + $1.spoken(at: $0, opened: opened) }.joined().plain
  }
}
