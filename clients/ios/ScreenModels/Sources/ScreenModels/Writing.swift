/// What a person is writing. The field has the words and the view-model follows: sending, picking a name and taking in what was given back
/// happen here, in the same moment as the tap, so no letter can be on its way to a text that is no longer there. See `OpenField`.
///
/// Places in `text` are counted in UTF-16 units, as the phone's text view counts them; what goes out counts code points.
public struct Writing: Sendable {
  public private(set) var state: OpenField
  public private(set) var text: String
  /// What is selected; empty: the cursor.
  public private(set) var selection: Range<Int>
  /// Whether the keyboard has a word marked that it is in the middle of, as a dictation or a word with several keys has.
  public private(set) var isMarked = false
  /// The highest number among the words given back that are in the field.
  public private(set) var returned = 0
  /// Since the first letter the field does not look at `state.text` again.
  private var hasTyped = false
  /// Where the word begins that a name is picked for: the last one with a sign that the cursor was in. `picked`: a name was picked since.
  private var word: Int?
  private static let picked = -1
  /// What the page showed as something was sent, and when.
  private var sentOn: OpenField?
  private var sentAt = -Double.infinity
  /// In seconds: two taps on Send within it are one, where the field does not empty.
  private let oneTap: Double

  public init(_ state: OpenField, oneTap: Double = 0.3) {
    self.state = state
    text = state.text
    selection = state.text.utf16.count..<state.text.utf16.count
    self.oneTap = oneTap
  }

  /// The view-model shows the field anew, the first time as the page is drawn. Whether the field's text changed by it; then an `edit` says what
  /// was taken in, if anything was.
  public mutating func shows(_ state: OpenField) -> (changed: Bool, told: FieldAction?) {
    // A change that ends without another number, as when its message is removed, leaves none of its words: they are not a new message.
    let isAnother = state.writing != self.state.writing || self.state.editing != nil && state.editing == nil
    self.state = state
    var changed = false
    if isAnother || !hasTyped && state.text != text {
      // Another text begins, the cursor at its end; or the field has not been written in yet, and shows what the state says.
      (text, selection, word) = (state.text, state.text.utf16.count..<state.text.utf16.count, nil)
      if isAnother { hasTyped = false }
      changed = true
    }
    let took = takeReturned()
    return (changed || took, took ? .edit(written) : nil)
  }

  /// What the keyboard did. What was given back while it had a word marked comes in once the word is ended: then `text` is more than what
  /// the keyboard wrote. Nil: nothing changed but the mark of a word.
  public mutating func typed(_ text: String, selection: Range<Int>, isMarked: Bool) -> FieldAction? {
    let selection = Self.whole(selection, in: text)
    let isSame = text == self.text && selection == self.selection
    (self.text, self.selection, self.isMarked) = (text, selection, isMarked)
    hasTyped = true
    aim()
    let took = takeReturned()
    return isSame && !took ? nil : .edit(written)
  }

  /// Send was tapped at the time `now`, in seconds. Nil: there is nothing to send, or it was the second of two quick taps.
  public mutating func send(at now: Double) -> FieldAction? {
    let isBlank = text.allSatisfy(\.isWhitespace)
    if isBlank && state.files.isEmpty { return nil }
    // Files and a changed message stay until the view-model shows something else, and two quick taps are one.
    if (isBlank || state.editing != nil) && sentOn == state && now - sentAt < oneTap { return nil }
    (sentOn, sentAt) = (state, now)
    let sent = FieldAction.send(written)
    // A changed message stays until it is saved.
    if state.editing == nil { (text, selection, word) = ("", 0..<0, nil) }
    hasTyped = true
    return sent
  }

  /// The word that begins with the sign goes, and nothing else: the list can be older than the words. Without such a word the name stands where the
  /// cursor is. Once a name was picked there is nothing to pick for until the next sign, so that a list that is still there takes no name away.
  public mutating func pick(_ suggestion: Suggestion) -> FieldAction? {
    let units = Array(text.utf16), cursor = selection.upperBound
    let from = word ?? Self.word(in: units, at: cursor)
    if from == Self.picked { return nil }
    let start = from.flatMap { $0 < cursor && Self.signs.contains(units[$0]) ? $0 : nil } ?? cursor
    let end = (start..<cursor).first { Self.isSpace(units[$0]) } ?? cursor
    // The space behind it is there already.
    var typed = suggestion.typed
    if end < cursor && units[end] == Self.space, typed.hasSuffix(" ") { typed.removeLast() }
    let put = Array(typed.utf16)
    text = String(decoding: units[..<start] + put + units[end...], as: UTF16.self)
    let at = cursor + put.count - (end - start)
    selection = at..<at
    word = Self.picked
    hasTyped = true
    return .pick(suggestion, at: Self.codePoints(in: Array(units[..<start])), written)
  }

  /// All that stands in the field, as it goes out.
  public var written: Written {
    Written(text, cursor: isMarked || !selection.isEmpty ? nil : Self.codePoints(in: Array(text.utf16.prefix(selection.upperBound))), writing: state.writing, returned: returned)
  }

  private mutating func aim() {
    guard selection.isEmpty, let now = Self.word(in: Array(text.utf16), at: selection.upperBound) else { return }
    word = now
  }

  /// They belong to a new message, and wait while an old one is changed. They also wait for the end of a word that the keyboard is at, as they
  /// would break it off. Whether any came in.
  private mutating func takeReturned() -> Bool {
    let new = state.returned.filter { $0.number > returned }.sorted { $0.number < $1.number }
    guard let last = new.last, state.editing == nil, !isMarked else { return false }
    returned = last.number
    hasTyped = true // what the state says before it has heard of them takes nothing away
    let before = new.map(\.text).joined(separator: Self.between) + (text.isEmpty ? "" : Self.between)
    let shift = before.utf16.count
    text = before + text
    selection = (selection.lowerBound + shift)..<(selection.upperBound + shift)
    if let at = word, at != Self.picked { word = at + shift }
    return true
  }

  /// As the engine has it.
  private static let between = "\n\n"
  private static let space = UInt16(UInt8(ascii: " "))
  private static let signs = Set("@#:".utf16)
  /// What a sign may follow, besides a space: as on the desktop.
  private static let openers = Set("([{\"'".utf16)

  static func isSpace(_ unit: UInt16) -> Bool { Unicode.Scalar(unit)?.properties.isWhitespace ?? false }

  /// Where the word begins that is being written at the place `at`, if it begins with a sign.
  static func word(in units: [UInt16], at: Int) -> Int? {
    guard let from = (0..<min(at, units.count)).reversed().first(where: { signs.contains(units[$0]) && ($0 == 0 || isSpace(units[$0 - 1]) || openers.contains(units[$0 - 1])) }) else { return nil }
    return (from..<at).contains { isSpace(units[$0]) } ? nil : from
  }

  /// A place within a character goes to its edges: the start of a selection back, its end and a cursor forward.
  static func whole(_ range: Range<Int>, in text: String) -> Range<Int> {
    var edges = [0]
    for character in text { edges.append(edges.last! + character.utf16.count) }
    let end = edges.first { $0 >= range.upperBound } ?? edges.last!
    let start = range.isEmpty ? end : edges.last { $0 <= range.lowerBound } ?? 0
    return start..<end
  }

  /// How many characters these units are, each counted once however many units it needs.
  static func codePoints(in units: [UInt16]) -> Int { String(decoding: units, as: UTF16.self).unicodeScalars.count }
}
