import ScreenModels
import SwiftUI

/// A person in a voice room. The more there are, the smaller each is.
struct RoomPerson: View {
  @Environment(\.look) private var look
  let person: VoicePerson
  let size: CGFloat

  var body: some View {
    VStack(spacing: Sizes.dockDiscGap) {
      Avatar(person: person.person, size: size, speaking: person.speaking)
      Text(verbatim: person.person.name).type(Type.interface).foregroundStyle(Colors.text).lineLimit(1).mayShorten()
      if let word = person.word { Text(verbatim: word).type(Type.extraSmall).foregroundStyle(person.speaking ? Colors.liveText : look.colors.textQuiet) }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: person.person.name)).accessibilityValue(Text(verbatim: person.word ?? ""))
  }

  static func size(among count: Int) -> CGFloat {
    if count < 2 { return Sizes.roomAvatar1 }
    if count < 3 { return Sizes.roomAvatar2 }
    if count < 7 { return Sizes.roomAvatar3To6 }
    return count < 13 ? Sizes.roomAvatar7To12 : Sizes.roomAvatar13Up
  }
}

/// The same person in the list that the room becomes at a large text.
struct RoomPersonRow: View {
  @Environment(\.look) private var look
  let person: VoicePerson

  var body: some View {
    HStack(alignment: .top, spacing: Sizes.memberRowGap) {
      Avatar(person: person.person, size: Sizes.largestAvatar, speaking: person.speaking)
      VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
        Text(verbatim: person.person.name).type(Type.row).foregroundStyle(Colors.text)
        if let word = person.word { Text(verbatim: word).type(Type.interface).foregroundStyle(person.speaking ? Colors.liveText : look.colors.textQuiet) }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.largestRowPadding)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: person.person.name)).accessibilityValue(Text(verbatim: person.word ?? ""))
  }
}

extension VoiceMark {
  var word: String? {
    switch self {
    case .none: nil
    case .muted: Words.voiceRoomMuted()
    case .mutedByModerator: Words.voiceRoomMutedByAModerator()
    case .deafened: Words.voiceRoomDeafened()
    case .idle: Words.voiceRoomIdle()
    }
  }
}

extension VoicePerson {
  /// How this person is: all that lasts, and only without that, that they speak.
  var word: String? {
    let own: String? = switch voice {
    case .muted where you: Words.voiceRoomYouMuted()
    case .deafened where you: Words.voiceRoomYouDeafened()
    default: voice.word ?? (you ? Words.voiceRoomYou() : nil)
    }
    let lasting = [own, sharing ? Words.j1BeforeJoiningSharingAScreen() : nil].compactMap(\.self).joined(separator: " · ")
    return lasting.isEmpty ? (speaking ? Words.voiceRoomSpeaking() : nil) : lasting
  }
}
