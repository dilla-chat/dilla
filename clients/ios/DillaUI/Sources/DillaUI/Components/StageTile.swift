import ScreenModels
import SwiftUI

enum StageAction: Equatable, Sendable { case makeSmall, fullScreen, volume(Int), stopWatching }

/// A share on the stage, with the words that lie on it, and what can be done about it below.
struct StageTile: View {
  @Environment(\.look) private var look
  let tile: StageTileState
  /// In per cent; nil where the share has no sound.
  let volume: Int?
  let onAction: (StageAction) -> Void

  var body: some View {
    VStack(spacing: 0) {
      picture
      let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.stageInset)) : AnyLayout(HStackLayout(spacing: Sizes.stageInset))
      layout {
        if let volume, tile.hasSound {
          ValueSlider(title: Words.callStageMenuStreamVolume(), value: volume, range: 0...100, quiet: true) { onAction(.volume($0)) }
        } else {
          Text(verbatim: tile.isCamera ? Words.voiceRoomACameraHasNoSound() : Words.voiceRoomThisShareHasNoSound()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
        }
        SmallButton(title: Words.voiceRoomStopWatching()) { onAction(.stopWatching) }
      }
      .padding(.horizontal, Sizes.toastPaddingVertical).padding(.vertical, Sizes.stageInset)
    }
  }

  private var picture: some View {
    StagePicture(tile: tile)
      .aspectRatio(Sizes.stageWidth / Sizes.stageHeight, contentMode: .fit)
      .overlay(alignment: .topLeading) {
        OnPicture { Text(verbatim: tile.title).type(Type.dockLabel.semibold); if tile.phase == .live && !tile.isCamera { LiveTag() } }.padding(Sizes.stageInset)
      }
      .overlay(alignment: .topTrailing) {
        if tile.watchers > 0 {
          OnPicture { Icons.watchers.resizable().frame(width: Sizes.spinner, height: Sizes.spinner); Text(verbatim: "\(tile.watchers)").type(Type.dockLabel) }.padding(Sizes.stageInset)
        }
      }
      .overlay(alignment: .bottomLeading) {
        OnPicture { Text(verbatim: tile.lowered && !look.isLarge ? Words.voiceRoomQualityLowerQuality(quality: tile.quality) : tile.quality).type(Type.dockLabel) }.padding(Sizes.stageInset)
      }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: tile.spokenName)).accessibilityValue(Text(verbatim: said)).accessibilitySortPriority(1)
      .overlay(alignment: .bottomTrailing) {
        HStack(spacing: Sizes.stageChipPadding) {
          button(Icons.makeSmall, Words.voiceRoomMakeItSmallAndKeep()) { onAction(.makeSmall) }
          button(Icons.fullScreen, Words.s413FullScreen()) { onAction(.fullScreen) }
        }
        .padding(Sizes.stageInset)
      }
      .accessibilityElement(children: .contain) // the picture first, then what can be done with it
  }

  private var said: String {
    let quality = tile.lowered ? Words.voiceRoomQualityLowerQuality(quality: tile.quality) : tile.quality
    return [tile.phase.word ?? "", tile.watchers > 0 ? Words.callStageWatchingSpoken(count: tile.watchers) : "", quality].filter { !$0.isEmpty }.joined(separator: " · ")
  }

  private func button(_ icon: Image, _ name: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) {
      icon.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(Colors.text).frame(width: Sizes.stageButton, height: Sizes.stageButton)
        .onPicture(look).contentShape(Rectangle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(verbatim: name))
  }
}

/// The picture itself; while it is not there yet, or stands still, a word says so.
struct StagePicture: View {
  @Environment(\.pictures) private var pictures
  let tile: StageTileState

  var body: some View {
    ZStack {
      Colors.stageTile
      if tile.phase != .starting { pictures.picture(tile.picture) }
      if let word = tile.phase.word {
        OnPicture { if tile.phase == .starting { Spinner() }; Text(verbatim: word).type(Type.dockLabel) }
      }
    }
    .clipped()
  }
}

/// Words on a dark ground, so that they can be read on any picture.
struct OnPicture<Content: View>: View {
  @Environment(\.look) private var look
  @ViewBuilder let content: Content

  var body: some View {
    HStack(spacing: Sizes.stageChipGap) { content }.lineLimit(1).foregroundStyle(Colors.text)
      .padding(.horizontal, Sizes.stageChipPadding).frame(minHeight: Sizes.stageChip).onPicture(look)
  }
}

extension View {
  fileprivate func onPicture(_ look: LookSettings) -> some View {
    background(look.colors.chipOnPicture, in: RoundedRectangle(cornerRadius: Sizes.radiusSmall)).overlay { RoundedRectangle(cornerRadius: Sizes.radiusSmall).strokeBorder(look.colors.chipOnPictureEdge) }
  }
}

extension StageTileState {
  var title: String { isCamera ? Words.voiceRoomNameCamera(name: by) : Words.callStageScreenOf(name: by) }
  var spokenName: String { isCamera ? title : Words.s413NameSScreenLive(name: by) }
}

extension TilePhase {
  fileprivate var word: String? {
    switch self {
    case .starting: Words.voiceRoomStarting()
    case .paused: Words.voiceRoomPicturePaused()
    case .live: nil
    }
  }
}
