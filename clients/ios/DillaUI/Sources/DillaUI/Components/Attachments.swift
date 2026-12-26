import ScreenModels
import SwiftUI

/// The files of a message: pictures in two columns with the rest behind "+6", and a card for everything else.
struct FileCards: View {
  let files: [FileCard]
  let open: (String) -> Void
  let save: (String) -> Void
  private let most = 4

  var body: some View {
    let pictures = files.filter { $0.picture != nil && [.ready, .waitsForTap, .notSaved].contains($0.state) }
    let shown = Array(pictures.prefix(pictures.count > most ? most : pictures.count)), more = pictures.count - shown.count
    let cards = files.filter { file in !pictures.contains(file) }
    VStack(spacing: Sizes.attachmentGap) {
      if !shown.isEmpty {
        Grid(horizontalSpacing: Sizes.pictureGridGap, verticalSpacing: Sizes.pictureGridGap) {
          ForEach(Array(stride(from: 0, to: shown.count, by: 2)), id: \.self) { row in
            GridRow {
              ForEach(shown[row..<min(row + 2, shown.count)]) { file in
                let at = shown.firstIndex(of: file) ?? 0
                PictureTile(file: file, place: .init(done: at + 1, total: pictures.count), more: at == most - 1 ? more : 0) { open(file.id) }
                  .gridCellColumns(shown.count == 1 || (at == shown.count - 1 && at % 2 == 0) ? 2 : 1)
              }
            }
          }
        }
      }
      ForEach(cards) { file in FileCardView(file: file) { open(file.id) } save: { save(file.id) } }
    }
  }
}

private struct PictureTile: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let file: FileCard
  let place: ScreenModels.Progress
  /// The last tile stands for these as well.
  let more: Int
  let open: () -> Void

  var body: some View {
    Button(action: open) {
      ZStack {
        if let note {
          Colors.surfaceHigh
          Text(verbatim: note).type(Type.extraSmall).foregroundStyle(Colors.textStrong).multilineTextAlignment(.center).padding(Sizes.composerPadding)
        } else {
          if let picture = file.picture { pictures.picture(picture) }
          if more > 0 {
            look.colors.scrim
            Text(verbatim: Words.d4N(n: more)).type(Type.medium.regular).foregroundStyle(Colors.avatarInitials)
          }
        }
      }
      .frame(maxWidth: .infinity, minHeight: Sizes.pictureTile).frame(height: note == nil ? Sizes.pictureTile : nil)
      .clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton)).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .isOneButton()
    .accessibilityLabel(Text(verbatim: Words.s413PictureNOfTotal(n: place.done, total: place.total)))
    .accessibilityValue(Text(verbatim: note ?? (more > 0 ? Words.d4N(n: more) : "")))
  }

  private var note: String? {
    switch file.state {
    case .waitsForTap: Words.d5SizeTapToLoad(size: file.size)
    case .notSaved: Words.s47NotSavedTapToLoad()
    default: nil
    }
  }
}

struct FileCardView: View {
  @Environment(\.look) private var look
  let file: FileCard
  let open: () -> Void
  let save: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.fileCardGap))
    layout {
      // One that is gone is no button: switched off, it would be too dim to read why.
      Button(action: open) {
        HStack(spacing: Sizes.fileCardGap) {
          Icons.file.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(Colors.textStrong)
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: file.name).type(Type.interfaceLarge).foregroundStyle(Colors.text).lineLimit(look.isLarge ? 2 : 1).mayShorten()
            Text(verbatim: note).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
          }
          .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, Sizes.dropdownPadding).frame(minHeight: Sizes.fileCard).contentShape(Rectangle())
      }
      .buttonStyle(.plain).allowsHitTesting(file.state != .gone)
      .isOneButton()
      .accessibilityLabel(Text(verbatim: file.name)).accessibilityValue(Text(verbatim: note)).accessibilityRemoveTraits(file.state == .gone ? .isButton : [])
      if file.state != .gone {
        Button(action: save) {
          Text(verbatim: Words.settingsEditingSave()).type(Type.interfaceLarge.semibold).foregroundStyle(look.colors.accentSign)
            .frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
      }
    }
    .padding(.horizontal, Sizes.fieldPadding)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }

  private var note: String {
    switch file.state {
    case .tooLargeToOpen: "\(file.size) · \(Words.shellAttachmentTooLarge())"
    case .gone: Words.historyAttachmentExpired()
    case .cannotPlay: Words.mediaError()
    default: file.size
    }
  }
}

/// The page that a link leads to: whose it is, its title, a line about it and a small picture.
struct LinkPreviewView: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let preview: LinkPreview
  let open: (String) -> Void

  var body: some View {
    switch preview {
    case .fetching:
      HStack(spacing: Sizes.bannerGap) {
        Spinner()
        Text(verbatim: Words.d6GettingAPreview()).type(Type.interface).foregroundStyle(Colors.textStrong).frame(maxWidth: .infinity, alignment: .leading)
      }
      .boxed(look)
    case .ready(let site, let title, let text, let picture, let link):
      Button { open(link) } label: {
        HStack(alignment: .top, spacing: Sizes.fileCardGap) {
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: site).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
            Text(verbatim: title).type(Type.body.semibold).foregroundStyle(look.colors.accentSign)
            if let text { Text(verbatim: text).type(Type.interface).foregroundStyle(Colors.textStrong) }
          }
          .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
          if let picture, !look.isLarge { pictures.picture(picture).frame(width: Sizes.previewPicture, height: Sizes.previewPicture).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton)) }
        }
        .boxed(look)
      }
      .buttonStyle(.plain)
      .isOneButton()
      .accessibilityLabel(Text(verbatim: title)).accessibilityValue(Text(verbatim: [site, text ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))).accessibilityAddTraits(.isLink)
    }
  }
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
  let remove: (String) -> Void
  let retry: (String) -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    VStack(alignment: .leading, spacing: Sizes.attachmentGap) {
      let columns = [GridItem(.adaptive(minimum: look.isLarge ? Sizes.pictureTile * 2 : Sizes.pictureTile), spacing: Sizes.bannerGap, alignment: .top)]
      LazyVGrid(columns: columns, alignment: .leading, spacing: Sizes.bannerGap) { ForEach(files, content: tile) }
      Text(verbatim: Words.dEAThePlaceItWasTaken()).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    }
    .padding(Sizes.bannerGap).frame(maxWidth: .infinity, alignment: .leading)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }

  private func tile(_ file: FileCard) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      TrayPicture(file: file, note: note(file)).accessibilitySortPriority(1)
        .overlay(alignment: .topTrailing) {
          Button { remove(file.id) } label: {
            CloseMark(size: Sizes.floatingPictureClose).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
          }
          .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.shellTrayRemove(name: file.name)))
        }
      if case .failed = file.state {
        Button { retry(file.id) } label: {
          (Text(verbatim: "\(note(file)) · ").foregroundStyle(Colors.danger) + Text(verbatim: Words.shellMessageRetry()).foregroundStyle(look.colors.accentSign)).type(Type.extraSmall)
            .multilineTextAlignment(.leading).padding(.vertical, Sizes.composerGap).frame(minHeight: Sizes.touchTarget, alignment: .top).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
      } else {
        Text(verbatim: note(file)).type(Type.extraSmall).foregroundStyle(file.state == .tooLargeToSend ? Colors.danger : look.colors.textQuiet).padding(.top, Sizes.composerGap).accessibilityHidden(true)
      }
    }
    .accessibilityElement(children: .contain)
  }

  private func note(_ file: FileCard) -> String {
    switch file.state {
    case .uploading: Words.shellTrayUploading()
    case .failed(let code): Words.shellTrayFailed(code: code)
    case .tooLargeToSend: Words.shellTrayOverLimit()
    default: Words.dEASizeReadyToSend(size: file.size)
    }
  }
}

private struct TrayPicture: View {
  @Environment(\.pictures) private var pictures
  let file: FileCard
  let note: String

  var body: some View {
    ZStack {
      Colors.surfaceHigh
      if let picture = file.picture { pictures.picture(picture) } else { Icons.file.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(Colors.textStrong) }
    }
    .overlay(alignment: .bottomLeading) {
      GeometryReader { space in
        VStack { Spacer(minLength: 0); bar.frame(width: space.size.width * share, height: Sizes.previewEdge) }
      }
    }
    .frame(height: Sizes.pictureTile * 3 / 4).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusButton))
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: file.picture == nil ? file.name : Words.dEAPictureFile(file: file.name))).accessibilityValue(Text(verbatim: note))
  }

  private var bar: Color { if case .uploading = file.state { Colors.accent } else { Colors.danger } }
  private var share: CGFloat {
    switch file.state {
    case .uploading(let progress): CGFloat(progress.done) / CGFloat(max(progress.total, 1))
    case .failed: 1
    default: 0
    }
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
