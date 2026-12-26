import ScreenModels
import SwiftUI

/// A person is a circle, a bot a rounded square. Without a picture: two letters on the ground that belongs to the name.
struct Avatar: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let person: Person
  let size: CGFloat
  var speaking = false

  var body: some View {
    let shape = person.isBot ? AnyShape(RoundedRectangle(cornerRadius: size / 4)) : AnyShape(Circle())
    Group {
      if let picture = person.picture {
        pictures.picture(picture)
      } else {
        let ground = Colors.avatarGrounds[AvatarRule.ground(of: person.name, among: Colors.avatarGrounds.count)]
        ground.overlay { Text(verbatim: person.initials).font(.custom(Type.row.bold.typeface, fixedSize: letters)).foregroundStyle(Colors.avatarInitials) }
      }
    }
    .frame(width: size, height: size).clipShape(shape)
    .overlay {
      if speaking { shape.stroke(Colors.live, lineWidth: look.lengths.speakingRing).padding(-(Sizes.speakingRingGap + look.lengths.speakingRing / 2)) }
    }
    .accessibilityHidden(true)
  }

  /// As drawn: 9 in 24, 10 in 28, 12 in 36, 14 in 44, 20 in 64, 40 in 132, give or take half a point.
  private var letters: CGFloat { 2 * (size / 7 + 1) }
}
