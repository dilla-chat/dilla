import ScreenModels
import SwiftUI

/// The files of a message: its pictures in two columns, the last of them with how many more there are, then a card for everything
/// else. `silent`: the message's stop says them and offers what can be done with them.
struct FileCards: View {
  let files: [FileCard]
  var silent = false
  let onAction: (MessageAction) -> Void

  var body: some View {
    let tiles = files.tiles
    VStack(spacing: Sizes.attachmentGap) {
      if !tiles.isEmpty {
        Grid(horizontalSpacing: Sizes.pictureGridGap, verticalSpacing: Sizes.pictureGridGap) {
          ForEach(Array(stride(from: 0, to: tiles.count, by: 2)), id: \.self) { row in
            GridRow {
              ForEach(tiles[row..<min(row + 2, tiles.count)], id: \.place) { tile in
                PictureTile(tile: tile) { onAction(tile.tap) }.gridCellColumns(tile.place == tiles.count && tile.place % 2 == 1 ? 2 : 1)
              }
            }
          }
        }
      }
      ForEach(files.eachOnce()) { file in
        switch file {
        case .picture: EmptyView()
        case .file(let id, let name, let about, let state): FileRow(name: name.fileName, about: state.words(about), canSave: state != .gone) { onAction(.saveFile(id: id)) }
        case .upload(let id, let name, _, let step, _): UploadRow(name: name.fileName, step: step) { onAction(.retryFile(id: id)) } remove: { onAction(.removeFile(id: id)) }
        }
      }
    }
    .unheard(if: silent)
  }
}

/// A picture among all of its message. `more`: how many the last one stands for as well.
private struct Tile {
  let picture: PictureRef
  let state: PictureState
  let place: Int
  let total: Int
  let more: Int
  let tap: MessageAction

  var note: String? {
    switch state {
    case .ready: nil
    case .loading: Words.mediaLoading()
    case .waits(let size): Words.d5SizeTapToLoad(size: size)
    case .notSaved: Words.s47NotSavedTapToLoad()
    }
  }
  var value: String { [note, more > 0 ? Words.d4NMore(n: more) : nil].compactMap(\.self).joined(separator: " · ") }
  var name: String { Words.s413PictureNOfTotal(n: place, total: total) }
}

extension [FileCard] {
  fileprivate var tiles: [Tile] {
    let pictures = compactMap { file in if case .picture(let id, let ref, let state) = file { (id: id, ref: ref, state: state) } else { nil } }
    let shown = pictures.prefix(Sizes.picturesShown)
    return shown.enumerated().map { at, each in
      let isThere = each.state == .ready || each.state == .loading
      return Tile(
        picture: each.ref, state: each.state, place: at + 1, total: pictures.count, more: at == shown.count - 1 ? pictures.count - shown.count : 0,
        tap: isThere ? .openPicture(file: each.id) : .loadPicture(file: each.id))
    }
  }

  /// What a reader hears of the files of a message, as they are drawn.
  var spoken: [String] {
    tiles.map { [$0.name, $0.value].filter { !$0.isEmpty }.joined(separator: " · ") } + compactMap { file in
      switch file {
      case .picture: nil
      case .file(_, let name, let about, let state): "\(name.fileName) · \(state.words(about))"
      case .upload(_, let name, _, let step, _): "\(name.fileName) · \(step.words)"
      }
    }
  }

  /// What can be pressed there. A button that stands beside a name is called with it.
  var parts: [MessagePart] {
    zip(tiles, spoken).map { MessagePart(title: $1, does: $0.tap) } + flatMap { file -> [MessagePart] in
      switch file {
      case .picture, .file(_, _, _, .gone): return []
      case .file(let id, let name, _, _): return [MessagePart(title: "\(name.fileName) · \(Words.settingsEditingSave())", does: .saveFile(id: id))]
      case .upload(let id, let name, _, let step, _):
        let remove = MessagePart(title: Words.shellTrayRemove(name: name.fileName), does: .removeFile(id: id))
        return step.hasFailed ? [MessagePart(title: "\(name.fileName) · \(Words.commandsRetry())", does: .retryFile(id: id)), remove] : [remove]
      }
    }
  }
}

extension FileState {
  fileprivate func words(_ about: String) -> String {
    switch self {
    case .ready: about
    case .cannotPlay: Words.mediaError()
    case .tooLarge: "\(about) · \(Words.shellAttachmentTooLarge())"
    case .gone: Words.historyAttachmentExpired()
    }
  }
}

extension UploadStep {
  fileprivate var words: String {
    switch self {
    case .reading: Words.shellTrayReading()
    case .preparing: Words.shellTrayPreparing()
    case .uploading: Words.shellTrayUploading()
    case .paused: Words.ePaused()
    case .waiting: Words.eWaitingForTheConnection()
    case .failed(let code): didNotWork(code, unknown: Words.s48Failed()) { Words.shellTrayFailed(code: $0) }
    case .tooLarge(let instance): instance.map { Words.eFileIsLargerThan(instance: $0.shown.isolated) } ?? Words.shellTrayOverLimit()
    case .ready(let size): Words.dEASizeReadyToSend(size: size)
    }
  }
  /// The size alone once it is ready.
  fileprivate var short: String { if case .ready(let size) = self { size } else { words } }
  fileprivate var isReady: Bool { if case .ready = self { true } else { false } }
  fileprivate var hasFailed: Bool { if case .failed = self { true } else { false } }
  fileprivate var isWrong: Bool { if case .tooLarge = self { true } else { hasFailed } }

  /// How much of the line along the lower edge is filled.
  fileprivate var share: CGFloat {
    switch self {
    case .uploading(let progress): CGFloat(progress.done) / CGFloat(max(progress.total, 1))
    case .failed: 1
    default: 0
    }
  }
}

extension View {
  fileprivate func progress(_ step: UploadStep) -> some View {
    overlay(alignment: .bottomLeading) {
      GeometryReader { space in
        VStack { Spacer(minLength: 0); (step.hasFailed ? Colors.danger : Colors.accent).frame(width: space.size.width * step.share, height: Sizes.previewEdge) }
      }
      .allowsHitTesting(false)
    }
  }
}

private struct PictureTile: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let tile: Tile
  let tap: () -> Void

  var body: some View {
    Button(action: tap) {
      ZStack {
        if tile.state == .ready { pictures.picture(tile.picture) } else { Colors.surfaceHigh }
        if tile.more > 0 {
          look.colors.scrim
          Text(verbatim: Words.d4N(n: tile.more)).type(Type.medium.regular).foregroundStyle(Colors.avatarInitials)
        } else if tile.state == .loading {
          Spinner()
        } else if let note = tile.note {
          Text(verbatim: note).type(Type.extraSmall).foregroundStyle(Colors.textStrong).multilineTextAlignment(.center).padding(Sizes.composerPadding)
        }
      }
      .frame(maxWidth: .infinity, minHeight: Sizes.pictureTile).frame(height: tile.state == .ready ? Sizes.pictureTile : nil)
      .clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton)).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .isOneButton()
    .accessibilityLabel(Text(said: tile.name)).accessibilityValue(Text(said: tile.value))
  }
}

/// The name of a file on one line, with its end in sight: that tells what kind it is.
private struct FileName: View {
  let name: String
  var body: some View { Text(ours: name.isolated).lineLimit(1).truncationMode(.middle).mayShorten() }
}

/// A sign, two lines, and what can be done with it at the right, or at a large text below.
private struct CardRow<Buttons: View>: View {
  @Environment(\.look) private var look
  let name: String
  let about: String
  var isWrong = false
  /// What a reader hears in the place of the two lines.
  var spoken: String?
  @ViewBuilder let buttons: Buttons

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.fileCardGap))
    layout {
      HStack(spacing: Sizes.fileCardGap) {
        Icons.file.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(Colors.textStrong)
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          FileName(name: name).type(Type.interfaceLarge).foregroundStyle(Colors.text)
          Text(verbatim: about).type(Type.extraSmall).foregroundStyle(isWrong ? Colors.danger : look.colors.textQuiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.vertical, Sizes.dropdownPadding).frame(minHeight: Sizes.fileCard)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: spoken ?? name)).accessibilityValue(Text(said: spoken == nil ? about : ""))
      HStack(spacing: 0) { buttons }
    }
    .padding(.horizontal, Sizes.fieldPadding)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

/// A word that can be pressed.
private struct WordButton: View {
  @Environment(\.look) private var look
  let title: String
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Text(verbatim: title).type(Type.interfaceLarge.semibold).foregroundStyle(look.colors.accentSign).frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }
}

private struct FileRow: View {
  let name: String
  let about: String
  /// One that is gone has nothing to save.
  let canSave: Bool
  let save: () -> Void

  var body: some View { CardRow(name: name, about: about) { if canSave { WordButton(title: Words.settingsEditingSave(), action: save) } } }
}

private struct UploadRow: View {
  let name: String
  let step: UploadStep
  var spoken: String?
  let retry: () -> Void
  let remove: () -> Void

  var body: some View {
    CardRow(name: name, about: spoken == nil ? step.words : step.short, isWrong: step.isWrong, spoken: spoken) {
      if step.hasFailed { WordButton(title: Words.shellMessageRetry(), action: retry) }
      Button(action: remove) {
        Icons.close.resizable().frame(width: Sizes.rowIcon, height: Sizes.rowIcon).foregroundStyle(Colors.textStrong).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
      }
      .buttonStyle(.plain).accessibilityLabel(Text(said: Words.shellTrayRemove(name: name)))
    }
    .progress(step).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusCard))
  }
}

/// The page that a link leads to: where it is, its title, a line about it and a small picture.
struct LinkPreviewView: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let preview: LinkPreview
  let open: () -> Void

  var body: some View {
    Button(action: open) {
      HStack(alignment: .top, spacing: Sizes.fileCardGap) {
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: preview.link.host).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
          Text(verbatim: preview.title).type(Type.body.semibold).foregroundStyle(look.colors.accentSign).lineLimit(2).mayShorten()
          if let text = preview.text { Text(verbatim: text).type(Type.interface).foregroundStyle(Colors.textStrong).lineLimit(1).mayShorten() }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        if let picture = preview.picture, !look.isLarge { pictures.picture(picture).frame(width: Sizes.previewPicture, height: Sizes.previewPicture).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton)) }
      }
      .boxed(look)
    }
    .buttonStyle(.plain)
    .isOneButton()
    .accessibilityLabel(Text(said: preview.spoken)).accessibilityAddTraits(.isLink)
  }
}

extension LinkPreview {
  /// "host · title · text"
  var spoken: String { [link.host, title, text].compactMap(\.self).joined(separator: " · ") }
}

extension View {
  fileprivate func boxed(_ look: LookSettings) -> some View {
    padding(.vertical, Sizes.previewPaddingVertical).padding(.horizontal, Sizes.fieldPadding)
      .background(Colors.surface)
      .overlay(alignment: .leading) { look.colors.faintSign.frame(width: Sizes.previewEdge) }
      .clipShape(UnevenRoundedRectangle(bottomTrailingRadius: Sizes.radiusButton, topTrailingRadius: Sizes.radiusButton))
      .contentShape(Rectangle())
  }
}

/// The files that go out with the next message, each with how far it is.
struct FileTray: View {
  @Environment(\.look) private var look
  let files: [FileCard]
  let retry: (String) -> Void
  let remove: (String) -> Void

  private struct Upload: Identifiable {
    let id: String
    let name: String
    let picture: PictureRef?
    let step: UploadStep
    let isCleaned: Bool

    /// One of several: what it is, which, and its size or what becomes of it.
    func spoken(_ number: Int, of total: Int) -> String {
      let which = picture == nil ? [name, Words.d5NOfTotal(n: number, total: total)] : [Words.s413PictureNOfTotal(n: number, total: total)]
      return (which + [step.short]).joined(separator: ", ")
    }
  }

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    let uploads = files.eachOnce().compactMap { file in if case .upload(let id, let name, let picture, let step, let isCleaned) = file { Upload(id: id, name: name.fileName, picture: picture, step: step, isCleaned: isCleaned) } else { nil } }
    let spoken = uploads.count < 2 ? [:] : Dictionary(uploads.enumerated().map { ($1.id, $1.spoken($0 + 1, of: uploads.count)) }) { first, _ in first }
    VStack(alignment: .leading, spacing: Sizes.composerGap) {
      if uploads.contains(where: \.step.isOnItsWay) {
        Text(verbatim: Words.shellTrayNotReady()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).padding(.leading, Sizes.fieldGap).announced(Words.shellTrayNotReady())
      }
      VStack(alignment: .leading, spacing: Sizes.attachmentGap) {
        if look.isLarge {
          ForEach(uploads) { file in UploadRow(name: file.name, step: file.step, spoken: spoken[file.id]) { retry(file.id) } remove: { remove(file.id) } }
        } else {
          ScrollView(.horizontal) { HStack(alignment: .top, spacing: Sizes.bannerGap) { ForEach(uploads) { tile($0, spoken: spoken[$0.id]) } } }
            .scrollIndicators(.hidden).scrollBounceBehavior(.basedOnSize, axes: .horizontal).accessibilityIdentifier(Sideways.identifier)
        }
        // Only what is true of every picture.
        if uploads.contains(where: { $0.picture != nil }), uploads.allSatisfy({ $0.picture == nil || $0.isCleaned }) { Text(verbatim: Words.dEAThePlaceItWasTaken()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: false, vertical: true) }
      }
      .padding(Sizes.bannerGap).frame(maxWidth: .infinity, alignment: .leading)
      .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
    }
    .fixedSize(horizontal: false, vertical: true) // whole: what is above gives way, as for every notice over the field
  }

  private func tile(_ file: Upload, spoken: String?) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      TrayPicture(picture: file.picture, step: file.step)
        .overlay(alignment: .topTrailing) {
          Button { remove(file.id) } label: { CloseMark(size: Sizes.floatingPictureClose).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityLabel(Text(said: Words.shellTrayRemove(name: file.name)))
        }
      VStack(alignment: .leading, spacing: 0) {
        // Among several a picture that is ready shows what it is by itself.
        if spoken == nil || file.picture == nil || !file.step.isReady { FileName(name: file.name).foregroundStyle(Colors.textStrong) }
        Text(verbatim: spoken == nil ? file.step.words : file.step.short).foregroundStyle(file.step.isWrong ? Colors.danger : look.colors.textQuiet)
      }
      .type(Type.extraSmall).padding(.top, Sizes.composerGap)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: spoken ?? file.name)).accessibilityValue(Text(said: spoken == nil ? file.step.words : "")).accessibilitySortPriority(2)
      if file.step.hasFailed {
        Button { retry(file.id) } label: {
          Text(verbatim: Words.shellMessageRetry()).type(Type.extraSmall).foregroundStyle(look.colors.accentSign).frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilitySortPriority(1)
      }
    }
    .frame(width: Sizes.trayTileWidth)
    .accessibilityElement(children: .contain)
  }
}

private struct TrayPicture: View {
  @Environment(\.pictures) private var pictures
  let picture: PictureRef?
  let step: UploadStep

  var body: some View {
    ZStack {
      Colors.surfaceHigh
      if let picture { pictures.picture(picture) } else { Icons.file.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(Colors.textStrong) }
    }
    .frame(height: Sizes.trayTileHeight).progress(step).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton))
    .accessibilityHidden(true)
  }
}

/// A cross on a dark disc, on top of a picture.
struct CloseMark: View {
  @Environment(\.look) private var look
  let size: CGFloat

  var body: some View {
    Icons.close.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(Colors.text)
      .frame(width: size, height: size).background(look.colors.chipOnPicture, in: Circle()).overlay { Circle().strokeBorder(look.colors.chipOnPictureEdge) }
  }
}
