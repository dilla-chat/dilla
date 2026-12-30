import ScreenModels
import SwiftUI

enum StageAction: Equatable, Sendable { case toggleControls, makeSmall, fullScreen, volume(Int), stopWatching }

/// A shared screen or a camera, across the width and never cropped. `controls`: with the words and the buttons on it, which a tap
/// shows and hides.
struct StageTile: View {
  @Environment(\.look) private var look
  let tile: StageTileState
  let controls: Bool
  let onAction: (StageAction) -> Void

  var body: some View {
    StagePicture(tile: tile, isAlone: false)
      .aspectRatio(Sizes.stageWidth / Sizes.stageHeight, contentMode: .fit)
      .overlay { if controls { words.allowsHitTesting(false).unheard() } }
      .overlay {
        Button { onAction(.toggleControls) } label: { Color.clear.overlay { PhaseWord(phase: tile.phase) }.contentShape(Rectangle()) }
          .buttonStyle(.plain).accessibilityLabel(Text(said: Words.voiceRoomShowOrHideTheControls())).accessibilitySortPriority(1)
      }
      // Read first, and found by a finger where the name is drawn. A tap there goes through it.
      .overlay(alignment: .top) {
        Color.clear.frame(height: Sizes.touchTarget)
          .accessibilityElement().accessibilityLabel(Text(said: tile.spokenName)).accessibilityValue(Text(said: said)).accessibilityAddTraits(.isImage).accessibilitySortPriority(2)
          .allowsHitTesting(false)
      }
      .overlay(alignment: .bottomTrailing) {
        if controls {
          HStack(spacing: Sizes.stageChipPadding) {
            button(Icons.makeSmall, Words.voiceRoomMakeItSmallAndKeep()) { onAction(.makeSmall) }
            button(Icons.fullScreen, Words.s413FullScreen()) { onAction(.fullScreen) }
          }
          .padding(Sizes.stageInset)
        }
      }
      .accessibilityElement(children: .contain) // the picture first, then what can be done with it
  }

  private var words: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack(alignment: .top, spacing: Sizes.stageChipGap) {
        OnPicture { Text(verbatim: tile.title).type(Type.dockLabel.semibold); if tile.phase == .live { TagView(tag: tile.isCamera ? .cam : .live) } }
        Spacer(minLength: 0)
        if tile.watchers > 0 { OnPicture { Icons.watchers.resizable().frame(width: Sizes.spinner, height: Sizes.spinner); Text(verbatim: "\(tile.watchers)").type(Type.dockLabel) } }
      }
      Spacer(minLength: 0)
      OnPicture { Text(verbatim: tile.lowered && !look.isLarge ? Words.voiceRoomQualityLowerQuality(quality: tile.quality) : tile.quality).type(Type.dockLabel) }
    }
    .padding(Sizes.stageInset)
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
    .buttonStyle(.plain).accessibilityLabel(Text(said: name))
  }
}

/// Under the picture: how loud it is, or that it has no sound, and the way out of watching.
struct StageControls: View {
  @Environment(\.look) private var look
  let tile: StageTileState
  /// In per cent.
  let volume: Int
  let onAction: (StageAction) -> Void

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.stageInset)) : AnyLayout(HStackLayout(spacing: Sizes.stageInset))
    layout {
      HStack(spacing: Sizes.stageInset) {
        (tile.hasSound ? Icons.speaker : Icons.soundOff).resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(Colors.textStrong).accessibilityHidden(true)
        if tile.hasSound {
          ValueSlider(title: Words.callStageMenuStreamVolume(), value: volume, range: 0...100, quiet: true) { onAction(.volume($0)) }
        } else {
          Text(verbatim: tile.isCamera ? Words.voiceRoomACameraHasNoSound() : Words.voiceRoomThisShareHasNoSound()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
        }
      }
      SmallButton(title: Words.voiceRoomStopWatching()) { onAction(.stopWatching) }
    }
    .padding(.horizontal, Sizes.toastPaddingVertical).padding(.vertical, Sizes.stageInset)
  }
}

/// While the picture is not there yet, or stands still, a word says so.
private struct PhaseWord: View {
  let phase: TilePhase

  var body: some View {
    if let word = phase.word { OnPicture { if phase == .starting { Spinner() }; Text(verbatim: word).type(Type.dockLabel) } }
  }
}

/// The picture itself. `isAlone`: with the word about it, which a tile has on its button.
struct StagePicture: View {
  @Environment(\.pictures) private var pictures
  let tile: StageTileState
  var isAlone = true

  var body: some View {
    ZStack {
      Colors.stageTile
      if tile.phase != .starting { pictures.picture(tile.picture) }
      if isAlone { PhaseWord(phase: tile.phase) }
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
  /// As it is drawn.
  var title: String { isCamera ? Words.voiceRoomNameCamera(name: by.isolated) : Words.callStageScreenOf(name: by.isolated) }
  /// It is said to be live only while it is.
  var spokenName: String { isCamera || phase != .live ? title.plain : Words.s413NameSScreenLive(name: by) }
}

extension TilePhase {
  var word: String? {
    switch self {
    case .starting: Words.voiceRoomStarting()
    case .paused: Words.voiceRoomPicturePaused()
    case .live: nil
    }
  }
}
