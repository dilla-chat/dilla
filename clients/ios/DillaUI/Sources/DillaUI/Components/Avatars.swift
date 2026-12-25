import ScreenModels
import SwiftUI

/// A person is a circle, a bot a rounded square. Without a picture: two letters on the ground that belongs to the name.
struct Avatar: View {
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
      if speaking { shape.stroke(Colors.live, lineWidth: Sizes.speakingRing).padding(-(Sizes.speakingRingGap + Sizes.speakingRing / 2)) }
    }
    .accessibilityHidden(true)
  }

  /// The letters keep their share of the circle, as in the two sizes that are drawn most: 9 in 24, 11 in 34.
  private var letters: CGFloat { max(size / 3, 1) }
}
