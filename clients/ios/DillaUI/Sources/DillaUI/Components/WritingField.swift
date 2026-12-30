import QuartzCore
import ScreenModels
import SwiftUI
import UIKit

/// The words of a message field, shared by its text view, Send and the names to pick from. The field has the words and the view-model
/// follows: see `Writing`. Each letter goes out as `edit` when it is typed; nothing is kept here when the app is put aside.
@MainActor final class FieldText: NSObject, ObservableObject, UITextViewDelegate {
  @Published private(set) var text: String
  @Published private(set) var isInUse = false
  private var writing: Writing
  private var onAction: (FieldAction) -> Void = { _ in }
  /// While the change of a message is saved nothing can be typed, nor while a sheet lies over the page.
  private var isSaving = false
  var isHeld = false
  private var refuses: Bool { isSaving || isHeld }
  /// While the field itself puts words in, what the text view says of it is no news.
  private var isPutting = false
  weak var view: UITextView? {
    didSet { put() }
  }

  init(_ field: OpenField) {
    writing = Writing(field, oneTap: UIKitTiming.doubleTap)
    text = writing.text
  }

  func shows(_ field: OpenField, onAction: @escaping (FieldAction) -> Void) {
    self.onAction = onAction
    isSaving = field.editing == .saving
    let (changed, told) = writing.shows(field)
    if changed { put() }
    if let told { onAction(told) }
  }

  func send() {
    guard !refuses, let sent = writing.send(at: CACurrentMediaTime()) else { return }
    put()
    onAction(sent)
  }

  func pick(_ suggestion: Suggestion) {
    guard !refuses, let picked = writing.pick(suggestion) else { return }
    put()
    onAction(picked)
  }

  /// The field's words into the text view, where they differ from what it shows.
  private func put() {
    text = writing.text
    guard let view else { return }
    isPutting = true
    defer { isPutting = false }
    if view.text != writing.text {
      let style = view.typingAttributes
      view.attributedText = NSAttributedString(string: writing.text, attributes: style)
      view.typingAttributes = style
    }
    let selection = NSRange(location: writing.selection.lowerBound, length: writing.selection.count)
    if view.selectedRange != selection { view.selectedRange = selection }
    view.invalidateIntrinsicContentSize()
  }

  private func report(_ view: UITextView) {
    guard !isPutting else { return }
    // Whatever got in meanwhile: the words stay as they are.
    if refuses { return view.text == writing.text ? () : put() }
    let selected = view.selectedRange
    let told = writing.typed(view.text, selection: selected.location..<(selected.location + selected.length), isMarked: view.markedTextRange != nil)
    // What was given back while a word was marked has come in, or the cursor stood within a character.
    if writing.text != view.text || NSRange(location: writing.selection.lowerBound, length: writing.selection.count) != selected { put() } else { text = writing.text }
    if let told { onAction(told) }
  }

  func textView(_ view: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool { !refuses }
  func textViewDidChange(_ view: UITextView) { report(view) }
  func textViewDidChangeSelection(_ view: UITextView) { report(view) }
  func textViewDidBeginEditing(_ view: UITextView) { isInUse = true }
  func textViewDidEndEditing(_ view: UITextView) {
    report(view) // what was being composed is a text now
    isInUse = false
  }
}

/// How long two taps may be apart and still be one, as the system has it.
private enum UIKitTiming {
  static let doubleTap = 0.3
}

/// The text view of a message field. It grows with its lines up to `lines`, and scrolls then.
struct WritingField: UIViewRepresentable {
  @Environment(\.look) private var look
  @Environment(\.hasLooseLines) private var hasLooseLines
  @ObservedObject var own: FieldText
  /// What it shows now: SwiftUI asks for its size again when it changes.
  let text: String
  let label: String
  let lines: Int

  func makeUIView(context: Context) -> UITextView {
    let view = UITextView()
    view.backgroundColor = .clear
    view.textContainerInset = .zero
    view.textContainer.lineFragmentPadding = 0
    view.isScrollEnabled = false
    view.keyboardAppearance = .dark
    view.accessibilityIdentifier = BoxedField.identifier
    view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    view.delegate = own
    own.view = view
    return view
  }

  func updateUIView(_ view: UITextView, context: Context) {
    view.accessibilityLabel = label
    if context.coordinator.drawn != look || context.coordinator.isLoose != hasLooseLines {
      (context.coordinator.drawn, context.coordinator.isLoose) = (look, hasLooseLines)
      let font = self.font, line = self.line
      let lines = NSMutableParagraphStyle()
      (lines.minimumLineHeight, lines.maximumLineHeight) = (line, line)
      view.typingAttributes = [.font: font, .foregroundColor: look.colors.textBody.forTheSystem, .paragraphStyle: lines, .baselineOffset: (line - font.lineHeight) / 4]
      // What stands there already takes the same.
      let selection = view.selectedRange
      view.textStorage.setAttributes(view.typingAttributes, range: NSRange(location: 0, length: view.textStorage.length))
      view.selectedRange = selection
      view.tintColor = look.colors.accentSign.forTheSystem
    }
  }

  func makeCoordinator() -> Coordinator { Coordinator() }

  @MainActor final class Coordinator {
    var drawn: LookSettings?
    var isLoose = false
  }

  private var font: UIFont {
    let scaled = Type.field.at(look.textFactor)
    return UIFont(name: Type.field.typeface, size: scaled.size) ?? .systemFont(ofSize: scaled.size)
  }

  /// The design's line, as every text has it: where lines may be loose and the font needs more, the font's own (see `LineBox`).
  private var line: CGFloat {
    let scaled = Type.field.at(look.textFactor)
    return hasLooseLines ? max(scaled.line, font.lineHeight) : scaled.line
  }

  func sizeThatFits(_ proposal: ProposedViewSize, uiView view: UITextView, context: Context) -> CGSize? {
    let width = proposal.width ?? view.bounds.width
    let line = self.line
    let most = line * CGFloat(lines)
    let needed = max(view.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height, line)
    let isScrolled = needed > most + 0.5
    if view.isScrollEnabled != isScrolled { view.isScrollEnabled = isScrolled }
    return CGSize(width: width, height: min(needed, most))
  }
}
