import ScreenModels
import SwiftUI

/// A person in a list of people: how they are, and what they are here.
struct MemberRowView: View {
  @Environment(\.look) private var look
  let row: MemberRow
  let open: () -> Void
  let actions: () -> Void

  var body: some View {
    let person = row.person
    Button(action: open) {
      HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.memberRowGap) {
        Avatar(person: person, size: Sizes.avatarMember)
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.textGapSmall)) : AnyLayout(HStackLayout(spacing: Sizes.fieldGap))
          layout {
            Text(verbatim: person.name).type(Type.body).foregroundStyle(person.presence == .offline ? Colors.textStrong : Colors.text).lineLimit(look.isLarge ? 2 : 1).mayShorten()
            if person.isBot { TagView(tag: .bot) }
            if row.isOwner { SmallTag(text: Words.layoutProfileOwner()) }
          }
          if !person.isBot { // a program is there or it is not a member
            HStack(alignment: .firstTextBaseline, spacing: Sizes.fieldErrorGap) {
              if person.presence != .offline { PresenceDot(presence: person.presence, size: Sizes.memberStatusDot) }
              Text(ours: line).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
            }
          }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, look.isLarge ? Sizes.largestRowPadding : 0).frame(minHeight: Sizes.memberRow)
    }
    .buttonStyle(RowStyle())
    // no role: "Member actions" in the list of the row.
    .highPriorityGesture(LongPressGesture().onEnded { _ in actions() })
    .isOneButton()
    .accessibilityLabel(Text(said: person.name))
    .accessibilityValue(Text(said: person.isBot ? Words.layoutProfileBot() : [row.isOwner ? Words.layoutProfileOwner() : "", line].filter { !$0.isEmpty }.joined(separator: " · ").plain))
    .offers([ReaderAction(Words.s413MemberActions(), actions)])
  }

  /// "do not disturb · @sam"
  var line: String { [row.person.presence.word, "@\(row.person.handle)".isolated, row.you ? Words.voiceRoomYou() : ""].filter { !$0.isEmpty }.joined(separator: " · ") }
}

/// Somebody to choose among others.
struct PersonPick: View {
  @Environment(\.look) private var look
  let person: Person
  let isPicked: Bool
  var isOff = false
  let toggle: () -> Void

  var body: some View {
    let line = "\("@\(person.handle)".isolated) · \(person.presence.word)"
    Button(action: toggle) {
      HStack(spacing: Sizes.memberRowGap) {
        Avatar(person: person, size: Sizes.avatarMember)
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: person.name).type(Type.body).foregroundStyle(isOff ? look.colors.textQuiet : Colors.text).lineLimit(look.isLarge ? 2 : 1).mayShorten()
          Text(ours: line).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        TickBox(isTicked: isPicked)
      }
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.chipGap).frame(minHeight: Sizes.pickPersonRow)
    }
    .buttonStyle(RowStyle()).disabled(isOff)
    .isOneButton()
    .accessibilityLabel(Text(said: person.name)).accessibilityValue(Text(said: line)).accessibilityAddTraits(isPicked ? [.isToggle, .isSelected] : .isToggle)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}
