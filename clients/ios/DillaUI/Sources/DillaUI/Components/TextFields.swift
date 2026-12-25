import SwiftUI
import UIKit

/// What is typed into a field: chooses the keyboard, what the phone offers to fill in, and what it leaves alone.
enum FieldKind { case invite, address, username, password, code, key }

/// A field with its label above and its problem under it. The text is the state's; the field keeps only the cursor and the focus.
struct LabelledField: View {
  @Environment(\.look) private var look
  @State private var focused = false
  let label: String
  let text: String
  let kind: FieldKind
  var placeholder = ""
  /// At the right of the label, and what a screen reader hears as the field's value.
  var count: (text: String, isWhole: Bool)?
  var problem: String?
  /// Marks the field when the problem is told elsewhere.
  var isWrong = false
  var isOff = false
  var helper: (title: String, action: () -> Void)?
  var clean: (String) -> String = { $0 }
  var submit: () -> Void = {}
  let edit: (String) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      // The field says its label itself, so here it is only drawn.
      let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.fieldGap))
      layout {
        Text(verbatim: label).frame(maxWidth: .infinity, alignment: .leading)
        if let count { Text(verbatim: count.text).foregroundStyle(count.isWhole ? Colors.liveText : look.colors.textQuiet) }
      }
      .type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.bottom, Sizes.fieldLabelGap)
      .accessibilityHidden(true)
      HStack(spacing: 0) {
        TextInput(text: text, label: label, value: count?.text, placeholder: placeholder, kind: kind, token: Type.field, isOff: isOff, clean: clean, submit: submit, focus: { focused = $0 }, edit: edit)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
        if let helper {
          Button(action: helper.action) {
            Text(verbatim: helper.title).type(Type.interfaceLarge).foregroundStyle(Colors.text)
              .padding(.horizontal, Sizes.buttonPaddingHorizontal).frame(minHeight: Sizes.buttonSmall)
              .background(Colors.surfaceHigh, in: RoundedRectangle(cornerRadius: Sizes.radiusSmall))
              .contentShape(Rectangle())
          }
          .buttonStyle(.plain).padding(.trailing, (Sizes.fieldHeight - Sizes.buttonSmall) / 2)
        }
      }
      .frame(height: look.isLarge ? Sizes.largestField : Sizes.fieldHeight)
      .fieldBox(isWrong || problem != nil ? .wrong : focused ? .inUse : .atRest)
      if let problem { ProblemLine(text: problem).padding(.top, Sizes.fieldErrorGap) }
    }
  }
}

enum FieldEdge { case atRest, inUse, wrong, empty }

extension View {
  /// The ground and the border of what can be typed into.
  func fieldBox(_ edge: FieldEdge) -> some View { modifier(FieldBox(edge: edge)) }
}

private struct FieldBox: ViewModifier {
  @Environment(\.look) private var look
  let edge: FieldEdge

  func body(content: Content) -> some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let line = switch edge {
    case .atRest: look.colors.controlEdge
    case .inUse: look.colors.accentSign
    case .wrong: Colors.danger
    case .empty: look.colors.hairline
    }
    content.background(Colors.surface, in: shape).overlay { shape.strokeBorder(line, lineWidth: look.contrast && edge == .inUse ? Sizes.focusRing : 1).allowsHitTesting(false) }
  }
}

/// What is wrong, in red and with a sign, so that the colour does not say it alone. A screen reader says it when it comes.
struct ProblemLine: View {
  let text: String

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: Sizes.fieldErrorGap) {
      Text(verbatim: "!").accessibilityHidden(true)
      Text(verbatim: text)
    }
    .type(Type.interface).foregroundStyle(Colors.danger)
    .fixedSize(horizontal: false, vertical: true)
    .frame(maxWidth: .infinity, alignment: .leading)
    .onAppear { AccessibilityNotification.Announcement(text).post() }
  }
}

/// Six boxes for a code. One field lies over them, so a pasted code and the one that the phone offers land in all of them.
struct CodeField: View {
  @Environment(\.look) private var look
  @State private var focused = false
  let label: String
  let digits: String
  let length: Int
  var isWrong = false
  var isOff = false
  let clean: (String) -> String
  var submit: () -> Void = {}
  let edit: (String) -> Void

  var body: some View {
    let digits = Array(digits)
    HStack(spacing: Sizes.codeDigitGap) {
      ForEach(0..<length, id: \.self) { at in
        Text(verbatim: at < digits.count ? String(digits[at]) : " ").type(Type.heading.semibold).foregroundStyle(Colors.text)
          .frame(maxWidth: .infinity, minHeight: Sizes.codeDigit)
          .fieldBox(isWrong ? .wrong : focused && at == min(digits.count, length - 1) ? .inUse : .atRest)
      }
    }
    .accessibilityHidden(true)
    .overlay {
      TextInput(text: String(digits), label: label, value: nil, placeholder: "", kind: .code, token: Type.heading, isDrawn: false, isOff: isOff, clean: clean, submit: submit, focus: { focused = $0 }, edit: edit)
    }
  }
}

/// The system's own field. SwiftUI's would put the cursor at the end whenever a typed letter is changed, as those of a key are.
private struct TextInput: UIViewRepresentable {
  @Environment(\.look) private var look
  let text: String
  let label: String
  let value: String?
  let placeholder: String
  let kind: FieldKind
  let token: TypeToken
  var isDrawn = true
  var isOff = false
  let clean: (String) -> String
  let submit: () -> Void
  let focus: (Bool) -> Void
  let edit: (String) -> Void

  func makeCoordinator() -> Coordinator { Coordinator(self) }

  func makeUIView(context: Context) -> InsetField {
    let field = InsetField()
    field.accessibilityIdentifier = Shortening.identifier // one line: a longer text ends in "…" until it is typed in
    field.inset = Sizes.fieldPadding
    field.delegate = context.coordinator
    field.addTarget(context.coordinator, action: #selector(Coordinator.changed), for: .editingChanged)
    field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    field.autocorrectionType = .no
    field.autocapitalizationType = .none
    field.spellCheckingType = .no
    field.smartInsertDeleteType = .no
    field.keyboardAppearance = .dark
    switch kind {
    case .invite: (field.keyboardType, field.returnKeyType) = (.URL, .go)
    case .address: (field.keyboardType, field.returnKeyType, field.textContentType) = (.URL, .go, .URL)
    case .username: (field.returnKeyType, field.textContentType) = (.next, .username)
    case .password: (field.returnKeyType, field.textContentType, field.isSecureTextEntry) = (.go, .password, true)
    case .code: (field.keyboardType, field.textContentType) = (.numberPad, .oneTimeCode)
    case .key: (field.keyboardType, field.autocapitalizationType, field.returnKeyType) = (.asciiCapable, .allCharacters, .go)
    }
    return field
  }

  func updateUIView(_ field: InsetField, context: Context) {
    let last = context.coordinator.drawn
    context.coordinator.input = self
    if last != look {
      context.coordinator.drawn = look
      let size = token.at(look.textFactor).size
      var style: [NSAttributedString.Key: Any] = [.font: UIFont(name: token.typeface, size: size) ?? .systemFont(ofSize: size), .foregroundColor: isDrawn ? Colors.text.forTheSystem : .clear]
      if kind == .key { style[.kern] = Type.key.tracking * size }
      field.defaultTextAttributes = style
      style[.foregroundColor] = look.colors.textQuiet.forTheSystem
      field.attributedPlaceholder = NSAttributedString(string: placeholder, attributes: style)
      field.tintColor = isDrawn ? look.colors.accentSign.forTheSystem : .clear
    }
    if field.isEnabled == isOff { field.isEnabled = !isOff }
    field.accessibilityLabel = label
    field.spokenValue = value
    // Letters on their way through an input method are not in the state yet.
    if field.text != text, field.markedTextRange == nil { field.write(text, cursor: text.count) }
  }

  func sizeThatFits(_ proposal: ProposedViewSize, uiView: InsetField, context: Context) -> CGSize? {
    proposal.replacingUnspecifiedDimensions(by: CGSize(width: Sizes.touchTarget, height: Sizes.touchTarget))
  }

  @MainActor final class Coordinator: NSObject, UITextFieldDelegate {
    var input: TextInput
    var drawn: LookSettings?

    init(_ input: TextInput) { self.input = input }

    @objc func changed(_ field: InsetField) {
      guard field.markedTextRange == nil else { return }
      let typed = field.text ?? "", kept = input.clean(typed)
      if kept != typed {
        let cursor = field.selectedTextRange.map { field.offset(from: field.beginningOfDocument, to: $0.start) } ?? typed.utf16.count
        field.write(kept, cursor: input.clean(String(decoding: typed.utf16.prefix(cursor), as: UTF16.self)).count)
      }
      if kept != input.text { input.edit(kept) }
    }

    func textFieldDidBeginEditing(_ field: UITextField) {
      input.focus(true)
      (field as? InsetField)?.comeIntoView()
    }
    func textFieldDidEndEditing(_ field: UITextField) { input.focus(false) }

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
      input.submit()
      return false
    }
  }
}

final class InsetField: UITextField {
  var inset: CGFloat = 0
  /// Said in place of the text, such as how much of a key is there.
  var spokenValue: String?

  override init(frame: CGRect) {
    super.init(frame: frame)
    NotificationCenter.default.addObserver(self, selector: #selector(comeIntoView), name: UIResponder.keyboardDidShowNotification, object: nil)
  }
  required init?(coder: NSCoder) { nil }

  override func textRect(forBounds bounds: CGRect) -> CGRect { super.textRect(forBounds: bounds).insetBy(dx: inset, dy: 0) }
  override func editingRect(forBounds bounds: CGRect) -> CGRect { super.editingRect(forBounds: bounds).insetBy(dx: inset, dy: 0) }
  override func placeholderRect(forBounds bounds: CGRect) -> CGRect { textRect(forBounds: bounds) }

  override var accessibilityValue: String? {
    get { spokenValue ?? super.accessibilityValue }
    set { super.accessibilityValue = newValue }
  }

  func write(_ new: String, cursor: Int) {
    text = new
    guard let place = position(from: beginningOfDocument, offset: min(cursor, new.count)) else { return }
    selectedTextRange = textRange(from: place, to: place)
  }

  /// Moves the form so that the field in use is above the keyboard.
  @objc func comeIntoView() {
    guard isFirstResponder else { return }
    var above = superview
    while let view = above, !(view is UIScrollView) { above = view.superview }
    guard let form = above as? UIScrollView else { return }
    form.scrollRectToVisible(form.convert(bounds.insetBy(dx: 0, dy: -Sizes.fieldBelow), from: self), animated: false)
  }
}

extension Color {
  /// The same colour for a view of UIKit's. Written with `init`, because the source check takes the type's name before a bracket for a colour made up here.
  fileprivate var forTheSystem: UIColor { .init(self) }
}
