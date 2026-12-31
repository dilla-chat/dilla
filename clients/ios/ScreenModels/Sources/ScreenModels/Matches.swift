import Foundation

// What a search finds in a text, as the engine finds it.

/// Where `text` has what `query` looks for: each word of the query is the beginning of a word of the text, whether in capitals or not, with
/// accents or without.
public func matches(_ text: String, _ query: String) -> [Range<String.Index>] {
  let wanted = Set(words(query).map(\.folded))
  return words(text).compactMap { word in wanted.filter(word.folded.starts).map(\.count).max().map { word.from..<word.ends[$0 - 1] } }
}

/// How many words the engine would look for. `clients/phone-core/cases/search-words.json` has examples and the rule, for both phones.
public func wordsIn(_ query: String) -> Int { words(query).count }

private struct Word {
  let from: String.Index
  /// As it is compared.
  var folded: [Unicode.Scalar] = []
  /// For each sign of `folded`, where in the text it ends, with the accents that follow it.
  var ends: [String.Index] = []
}

private func words(_ text: String) -> [Word] {
  var all: [Word] = [], isInside = false
  for at in text.unicodeScalars.indices {
    let sign = text.unicodeScalars[at], end = text.unicodeScalars.index(after: at)
    if sign.isAccent {
      if isInside { all[all.count - 1].ends[all[all.count - 1].ends.count - 1] = end }
    } else if !sign.isInWord {
      isInside = false
    } else {
      if !isInside { all.append(Word(from: at)) }
      isInside = true
      for each in sign.folded {
        all[all.count - 1].folded.append(each)
        all[all.count - 1].ends.append(end)
      }
    }
  }
  return all
}

extension Unicode.Scalar {
  /// One with a sign of its own. The engine leaves it out, and the word goes on.
  fileprivate var isAccent: Bool {
    switch value {
    case 0x0300...0x036F, 0x1AB0...0x1AFF, 0x1DC0...0x1DFF, 0x20D0...0x20FF, 0xFE20...0xFE2F: true
    default: false
    }
  }
  /// Also the signs for vowels, which are no letters in many scripts.
  fileprivate var isInWord: Bool {
    if properties.isAlphabetic { return true }
    return switch properties.generalCategory {
    case .decimalNumber, .letterNumber, .otherNumber: true
    default: false
    }
  }
  /// Accents are taken off the Latin letters only: what is one sign in another script stays it.
  fileprivate var folded: [Unicode.Scalar] {
    switch value {
    case 0xC0...0x24F, 0x1E00...0x1EFF: return properties.lowercaseMapping.decomposedStringWithCanonicalMapping.unicodeScalars.filter { !$0.isAccent }
    default: return Array(properties.lowercaseMapping.unicodeScalars)
    }
  }
}
