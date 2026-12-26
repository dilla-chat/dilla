import ScreenModels
import SwiftUI

/// A share that goes on small while something else of the app is on the screen. It can be moved out of the way and made smaller.
struct FloatingPicture: View {
  @Environment(\.look) private var look
  @State private var place = CGSize.zero
  @GestureState private var moving = CGSize.zero
  @State private var width: CGFloat
  @GestureState private var pinch: CGFloat = 1
  let tile: StageTileState
  let open: () -> Void
  let stop: () -> Void

  init(tile: StageTileState, width: CGFloat = Sizes.floatingPictureWidth, open: @escaping () -> Void, stop: @escaping () -> Void) {
    (self.tile, self.open, self.stop) = (tile, open, stop)
    _width = State(initialValue: width)
  }

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusFloatingPicture), wide = Self.width(width * pinch)
    Button(action: open) {
      StagePicture(tile: tile).frame(width: wide, height: wide * Sizes.floatingPictureHeight / Sizes.floatingPictureWidth)
        .overlay(alignment: .bottomLeading) { OnPicture { if tile.phase == .live { TagView(tag: tile.isCamera ? .cam : .live, isFixed: true) }; Text(verbatim: tile.title).font(.custom(Type.dockLabel.typeface, fixedSize: Type.dockLabel.size)) }.padding(Sizes.floatingPictureInset) }
        .clipShape(shape).overlay { shape.strokeBorder(look.colors.controlEdge) }
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(verbatim: spoken)).accessibilitySortPriority(1)
    .overlay(alignment: .topTrailing) {
      Button(action: stop) { CloseMark(size: Sizes.floatingPictureClose).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle()) }
        .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.voiceRoomStopWatchingTheCallGoes()))
    }
    .accessibilityElement(children: .contain)
    .shadow(color: Colors.inkOnAccent.opacity(Double(Sizes.shadowFloatingOpacity) / 100), radius: Sizes.shadowFloatingBlur / 2, y: Sizes.shadowFloatingY)
    .offset(x: place.width + moving.width, y: place.height + moving.height)
    .highPriorityGesture(DragGesture().updating($moving) { drag, moved, _ in moved = drag.translation }.onEnded { drag in
      place = CGSize(width: place.width + drag.translation.width, height: place.height + drag.translation.height)
    })
    .simultaneousGesture(MagnifyGesture().updating($pinch) { fingers, pinch, _ in pinch = fingers.magnification }.onEnded { width = Self.width(width * $0.magnification) })
  }

  private var spoken: String {
    if let word = tile.phase.word { return "\(tile.spokenName) · \(word)" }
    return tile.isCamera ? Words.j3HomeDuringNameSCameraLiveRoom(name: tile.by) : Words.j3HomeDuringNameSScreenLiveRoom(name: tile.by)
  }

  private static func width(_ asked: CGFloat) -> CGFloat { min(max(asked, Sizes.floatingPictureMinWidth), Sizes.floatingPictureWidth) }
}

/// This person's own camera, small in a corner.
struct OwnCamera: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let picture: PictureRef

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusFloatingPicture)
    pictures.picture(picture).frame(width: Sizes.pictureTile, height: Sizes.pictureTile * 4 / 3)
      .overlay(alignment: .bottomLeading) { OnPicture { Text(verbatim: Words.workspaceGroupYou()).type(Type.dockLabel) }.padding(Sizes.floatingPictureInset) }
      .clipShape(shape).overlay { shape.strokeBorder(look.colors.controlEdge) }
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: "\(Words.workspaceGroupYou()), \(Words.callStageBarCamera())"))
  }
}
