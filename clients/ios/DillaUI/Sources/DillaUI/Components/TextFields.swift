import SwiftUI
import UIKit

/// What is typed into a field: chooses the keyboard, what the phone offers to fill in, and what it leaves alone.
enum FieldKind { case invite, address, username, password, newPassword, code, backupCode, key, search }

extension FieldKind {
  /// A password is what was typed. Everything else is shown and taken without the signs that turn letters.
  func clean(_ text: String) -> String { self == .password || self == .newPassword ? text : text.plain }
}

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
  /// What has to be known before the problem: see `ProblemLine`.
  var before: String?
  /// Marks the field when the problem is told elsewhere.
  var isWrong = false
  var isOff = false
  var helper: (title: String, action: () -> Void)?
  var clean: ((String) -> String)?
  /// With another number the cursor goes into the field.
  var called = 0
  /// Which problem is heard where two come at once.
  var turn = Turn.usual
  var submit: () -> Void = {}
  /// The person has gone on from the field.
  var left: () -> Void = {}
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
        TextInput(text: kind.clean(text), label: label, value: count?.text, placeholder: placeholder, kind: kind, token: Type.field, isOff: isOff, called: called, clean: clean ?? kind.clean, submit: submit, focus: { isIn in
          if focused && !isIn { left() }
          focused = isIn
        }, edit: edit)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
        if let helper {
          Button(action: helper.action) {
            Text(verbatim: helper.title).type(Type.interfaceLarge).foregroundStyle(Colors.text)
              .padding(.horizontal, Sizes.buttonPaddingHorizontal).frame(minHeight: Sizes.buttonSmall)
              .background(Colors.surfaceHigh, in: RoundedRectangle(cornerRadius: Sizes.radiusSmall))
              .contentShape(Rectangle())
          }
          .buttonStyle(.plain).disabled(isOff).padding(.trailing, (Sizes.fieldHeight - Sizes.buttonSmall) / 2)
        }
      }
      .frame(height: look.isLarge ? Sizes.largestField : Sizes.fieldHeight)
      .fieldBox(isWrong || problem != nil ? .wrong : focused ? .inUse : .atRest, isInUse: focused)
      if let problem {
        ProblemLine(text: problem, before: before, turn: turn).padding(.top, Sizes.fieldErrorGap)
      }
    }
    .tellsTheFormWhenInUse(focused)
  }
}

/// It finds as somebody types. The label says what, in the field until something is typed.
struct SearchField: View {
  @Environment(\.look) private var look
  @State private var focused = false
  let label: String
  let query: String
  var isOff = false
  let edit: (String) -> Void

  var body: some View {
    HStack(spacing: 0) {
      Icons.search.resizable().frame(width: Sizes.rowIcon, height: Sizes.rowIcon).foregroundStyle(look.colors.textQuiet).padding(.leading, Sizes.fieldPadding)
      TextInput(text: query, label: label, value: nil, placeholder: "", hint: label, kind: .search, token: Type.field, isOff: isOff, clean: FieldKind.search.clean, submit: {}, focus: { focused = $0 }, edit: edit)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
    .frame(height: look.isLarge ? Sizes.largestField : Sizes.touchTarget)
    .fieldBox(focused ? .inUse : .atRest, isInUse: focused)
  }
}

enum FieldEdge { case atRest, inUse, wrong, empty }

extension View {
  /// The ground and the border of what can be typed into.
  func fieldBox(_ edge: FieldEdge, isInUse: Bool = false) -> some View { modifier(FieldBox(edge: edge, isInUse: isInUse || edge == .inUse)) }
}

private struct FieldBox: ViewModifier {
  @Environment(\.look) private var look
  let edge: FieldEdge
  let isInUse: Bool

  func body(content: Content) -> some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let line = switch edge {
    case .atRest: look.colors.controlEdge
    case .inUse: look.colors.accentSign
    case .wrong: Colors.danger
    case .empty: look.colors.hairline
    }
    content.background(Colors.surface, in: shape).overlay { shape.strokeBorder(line, lineWidth: isInUse ? look.lengths.fieldBorder : 1).allowsHitTesting(false) }
  }
}

/// What is wrong, in red and with a sign, so that the colour does not say it alone. A screen reader says it when it comes.
struct ProblemLine: View {
  let text: String
  /// What a person has to know before it. One stop and one announcement with it, so that a reader does not say it last.
  var before: String?
  /// Where to look, below it. Of the same stop.
  var after: String?
  var turn = Turn.usual

  /// First what is read as the name of the stop, then the rest.
  private var parts: [String] { [before, text, after].compactMap(\.self) }

  var body: some View {
    VStack(alignment: .leading, spacing: Sizes.fieldErrorGap) {
      if let before { Text(ours: before).foregroundStyle(Colors.textStrong) }
      HStack(alignment: .firstTextBaseline, spacing: Sizes.fieldErrorGap) {
        Text(verbatim: "!").accessibilityHidden(true)
        Text(ours: text)
      }
      .foregroundStyle(Colors.danger)
      if let after { Text(ours: after).foregroundStyle(Colors.textStrong) }
    }
    .type(Type.interface)
    .fixedSize(horizontal: false, vertical: true)
    .frame(maxWidth: .infinity, alignment: .leading)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(said: parts[0])).accessibilityValue(Text(said: parts.dropFirst().joined(separator: " ")))
    .accessibilityAddTraits(.isStaticText)
    .announced(parts.joined(separator: " "), turn: turn)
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
    let each = Array(digits)
    HStack(spacing: Sizes.codeDigitGap) {
      ForEach(0..<length, id: \.self) { at in
        Text(verbatim: at < each.count ? String(each[at]) : " ").type(Type.heading.semibold).foregroundStyle(Colors.text)
          .frame(maxWidth: .infinity, minHeight: Sizes.codeDigit)
          .fieldBox(isWrong ? .wrong : isNext(at) ? .inUse : .atRest, isInUse: isNext(at))
      }
    }
    .accessibilityHidden(true)
    .tellsTheFormWhenInUse(focused)
    .overlay {
      TextInput(text: digits, label: label, value: [digits, Words.s413NOf6Digits(n: digits.count)].filter { !$0.isEmpty }.joined(separator: " · "), placeholder: "", kind: .code, token: Type.heading, isDrawn: false, isOff: isOff, clean: clean, submit: submit, focus: { focused = $0 }, edit: edit)
    }
  }

  private func isNext(_ at: Int) -> Bool { focused && at == min(digits.count, length - 1) }
}

/// The system's own field. The text is the model's, so a model must have taken an edit when `send` returns. SwiftUI's would put the cursor at the end whenever a typed letter is changed, as those of a key are.
private struct TextInput: UIViewRepresentable {
  @Environment(\.look) private var look
  /// Not on a sheet that is leaving.
  @Environment(\.isEnabled) private var isEnabled
  let text: String
  let label: String
  let value: String?
  let placeholder: String
  /// The label again, while nothing is typed. As a placeholder it would be read twice.
  var hint = ""
  let kind: FieldKind
  let token: TypeToken
  var isDrawn = true
  var isOff = false
  var called = 0
  let clean: (String) -> String
  let submit: () -> Void
  let focus: (Bool) -> Void
  let edit: (String) -> Void

  /// It takes nothing now.
  private var refuses: Bool { isOff || !isEnabled }

  func makeCoordinator() -> Coordinator { Coordinator(self) }

  func makeUIView(context: Context) -> InsetField {
    let field = InsetField()
    field.accessibilityIdentifier = Shortening.identifier // one line: a longer text ends in "…" until it is typed in
    field.inset = Sizes.fieldPadding
    field.staysAtEnd = kind == .code
    field.delegate = context.coordinator
    field.addTarget(context.coordinator, action: #selector(Coordinator.changed), for: .editingChanged)
    field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    field.autocorrectionType = .no
    field.autocapitalizationType = .none
    field.spellCheckingType = .no
    field.smartInsertDeleteType = .no
    field.inlinePredictionType = .no
    field.writingToolsBehavior = .none
    field.keyboardAppearance = .dark
    switch kind {
    case .invite: (field.keyboardType, field.returnKeyType) = (.URL, .go)
    case .address: (field.keyboardType, field.returnKeyType, field.textContentType) = (.URL, .go, .URL)
    case .username: (field.returnKeyType, field.textContentType) = (.next, .username)
    case .password: (field.returnKeyType, field.textContentType, field.isSecureTextEntry) = (.go, .password, true)
    case .newPassword: (field.returnKeyType, field.textContentType, field.isSecureTextEntry) = (.go, .newPassword, true)
    case .code: (field.keyboardType, field.textContentType) = (.numberPad, .oneTimeCode)
    case .search: field.returnKeyType = .search
    case .backupCode, .key: (field.keyboardType, field.autocapitalizationType, field.returnKeyType) = (.asciiCapable, .allCharacters, .go)
    }
    return field
  }

  func updateUIView(_ field: InsetField, context: Context) {
    let last = context.coordinator.drawn
    context.coordinator.input = self
    if last != look {
      context.coordinator.drawn = look
      let size = token.at(look.textFactor).size
      var style: [NSAttributedString.Key: Any] = [.font: token.uiFont(size), .foregroundColor: isDrawn ? Colors.text.forTheSystem : .clear]
      if kind == .key { style[.kern] = Type.key.tracking * size }
      field.defaultTextAttributes = style
      style[.foregroundColor] = look.colors.textQuiet.forTheSystem
      field.attributedPlaceholder = NSAttributedString(string: placeholder, attributes: style)
      (field.hint.font, field.hint.textColor) = (style[.font] as? UIFont, look.colors.textQuiet.forTheSystem)
      field.tintColor = isDrawn ? look.colors.accentSign.forTheSystem : .clear
    }
    field.isRefusing = refuses
    field.accessibilityLabel = label
    field.spokenValue = value
    (field.hint.text, field.hint.isHidden) = (hint, !text.isEmpty)
    if field.text != text, field.markedTextRange == nil { field.write(text, cursor: text.utf16.count) } // letters that are being composed stay
    context.coordinator.held = text
    if context.coordinator.called != called {
      context.coordinator.called = called
      Task { field.becomeFirstResponder() } // it tells the view, which is being drawn now
    }
  }

  func sizeThatFits(_ proposal: ProposedViewSize, uiView: InsetField, context: Context) -> CGSize? {
    proposal.replacingUnspecifiedDimensions(by: CGSize(width: Sizes.touchTarget, height: Sizes.touchTarget))
  }

  @MainActor final class Coordinator: NSObject, UITextFieldDelegate {
    var input: TextInput
    var drawn: LookSettings?
    /// What the model has, or was last told: the next update of the view may be a few changes behind.
    var held: String
    var called: Int

    init(_ input: TextInput) {
      self.input = input
      held = input.text
      called = input.called
    }

    /// While something is under way the field stays in use, with its keyboard, and takes nothing. A field that is switched off lets
    /// go of the keyboard and does not get it back.
    func textField(_ field: UITextField, shouldChangeCharactersIn range: NSRange, replacementString string: String) -> Bool { !input.refuses }
    func textFieldShouldBeginEditing(_ field: UITextField) -> Bool { !input.refuses }

    @objc func changed(_ field: InsetField) {
      if input.refuses { return field.text == held ? () : field.write(held, cursor: held.utf16.count) }
      let typed = field.text ?? "", kept = input.clean(typed)
      if field.markedTextRange != nil {
        if kept == typed { tell(kept) }
        return
      }
      if kept != typed {
        let cursor = field.selectedTextRange.map { field.offset(from: field.beginningOfDocument, to: $0.start) } ?? typed.utf16.count
        guard kept.hasSuffix(String(decoding: typed.utf16.dropFirst(cursor), as: UTF16.self)) else {
          // There is no room for it, and what stands behind it would fall off the end.
          return field.write(held, cursor: cursor - (typed.utf16.count - held.utf16.count))
        }
        field.write(kept, cursor: input.clean(String(decoding: typed.utf16.prefix(cursor), as: UTF16.self)).utf16.count)
      }
      tell(kept)
    }

    private func tell(_ text: String) {
      guard text != held else { return }
      held = text
      input.edit(text)
    }

    func textFieldDidBeginEditing(_ field: UITextField) {
      input.focus(true)
      (field as? InsetField)?.comeIntoView()
    }
    func textFieldDidEndEditing(_ field: UITextField) {
      if let field = field as? InsetField { changed(field) } // what was being composed is a text now
      input.focus(false)
    }

    func textFieldDidChangeSelection(_ field: UITextField) {
      guard let field = field as? InsetField, field.staysAtEnd, let chosen = field.selectedTextRange, chosen.isEmpty, chosen.end != field.endOfDocument else { return }
      field.selectedTextRange = field.textRange(from: field.endOfDocument, to: field.endOfDocument)
    }

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
      if input.refuses { return false }
      if field.returnKeyType == .search { return field.resignFirstResponder() } // it finds as somebody types
      if field.returnKeyType == .next { (field as? InsetField)?.following?.becomeFirstResponder() } else { input.submit() }
      return false
    }
  }
}

final class InsetField: UITextField {
  let hint = UILabel()
  var inset: CGFloat = 0
  /// Its cursor is not drawn, so it may not be anywhere else.
  var staysAtEnd = false
  /// It takes nothing now, and says so.
  var isRefusing = false
  /// Said in place of the text, such as how much of a key is there.
  var spokenValue: String?

  override init(frame: CGRect) {
    super.init(frame: frame)
    addSubview(hint)
    NotificationCenter.default.addObserver(self, selector: #selector(comeIntoView), name: UIResponder.keyboardDidShowNotification, object: nil)
  }
  required init?(coder: NSCoder) { nil }

  override func layoutSubviews() {
    super.layoutSubviews()
    hint.frame = textRect(forBounds: bounds)
  }
  override func textRect(forBounds bounds: CGRect) -> CGRect { super.textRect(forBounds: bounds).insetBy(dx: inset, dy: 0) }
  override func editingRect(forBounds bounds: CGRect) -> CGRect { super.editingRect(forBounds: bounds).insetBy(dx: inset, dy: 0) }
  override func placeholderRect(forBounds bounds: CGRect) -> CGRect { textRect(forBounds: bounds) }

  override var accessibilityValue: String? {
    // Of a password not even how long it is. Told nothing, the system would count its letters.
    get { isSecureTextEntry ? "" : spokenValue ?? super.accessibilityValue }
    set { super.accessibilityValue = newValue }
  }

  /// What tells a reader not to say the letters that are typed. The system has no name for it, and drops it from a field that is in
  /// use when the page changes around that.
  private static let secretMark: UIAccessibilityTraits = {
    let secret = UITextField()
    secret.isSecureTextEntry = true
    return secret.accessibilityTraits.subtracting(UITextField().accessibilityTraits)
  }()

  override var accessibilityTraits: UIAccessibilityTraits {
    get { super.accessibilityTraits.union(isRefusing ? .notEnabled : []).union(isSecureTextEntry ? Self.secretMark : []) }
    set { super.accessibilityTraits = newValue }
  }

  func write(_ new: String, cursor: Int) {
    text = new
    guard let place = position(from: beginningOfDocument, offset: min(max(cursor, 0), new.utf16.count)) else { return }
    selectedTextRange = textRange(from: place, to: place)
  }

  private var form: UIScrollView? {
    var above = superview
    while let view = above, !(view is UIScrollView) { above = view.superview }
    return above as? UIScrollView
  }

  /// The next field further down in the form.
  var following: InsetField? {
    guard let form else { return nil }
    func fields(_ view: UIView) -> [InsetField] { (view as? InsetField).map { [$0] } ?? view.subviews.flatMap(fields) }
    func top(_ field: InsetField) -> CGFloat { form.convert(field.bounds, from: field).minY }
    return fields(form).filter { top($0) > top(self) }.min { top($0) < top($1) }
  }

  /// Moves the form so that the field in use is above the keyboard.
  @objc func comeIntoView() {
    guard isFirstResponder, let form else { return }
    form.scrollRectToVisible(form.convert(bounds.insetBy(dx: 0, dy: -Sizes.fieldBelow), from: self), animated: false)
  }
}

extension Color {
  /// The same colour for a view of UIKit's. Written with `init`, because the source check takes the type's name before a bracket for a colour made up here.
  var forTheSystem: UIColor { .init(self) }
}
