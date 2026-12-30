// The pages of the gallery that show the design's component sheets, one for each heading of a sheet. No screen of the client uses
// these: they only gather the states of the components that the screens are made of.

/// The banners of the sheet.
public enum SampleBanner: Banner, CaseIterable {
  case messageGone, numberChanged, reportRefused

  public var kind: BannerKind {
    switch self {
    case .messageGone: .news
    case .numberChanged: .warning
    case .reportRefused: .error
    }
  }
}

public enum ComponentPage: Equatable, Sendable, Discreet {
  // Components 1
  case tabs([TabsState])
  /// The third is the header of a page of our own, which has no name in the data.
  case headers([HeaderState])
  case home(ServerHead, ServersState, isOpen: Bool)
  case callBars([CallBar])
  /// The first line, the banners, then the other lines.
  case lines([ConnectionLine], [SampleBanner], name: String, instance: String, code: String)
  // Components 2
  case channels([HomeRow], selected: String)
  case categories([HomeRow], [HomeRow])
  case dms([DmRow])
  case members([MemberRow])
  case settings(codes: Progress, sync: Bool, previews: Bool)
  case choices(chosen: Int, ticked: [Bool], volume: Int)
  case fields(name: String, password: String, address: String, busyAddress: String, placeholder: String)
  case buttons(host: String)
  case chips([Reaction], ThreadChip, [Span], many: [Reaction], all: Bool)
  case swipes(MessageRow, ChannelRow)
  // Components 3
  case messages([MessageRow], OpenedParts)
  /// Outside of a message each card says and does its own.
  case cards([[FileCard]], [LinkPreview], [MessageRow])
  case composer([FieldState])
  case messageSheet(MessageRow, recent: [Emoji])
  case attach
  case emoji(EmojiState)
  // Components 4
  /// The three heights: what a long press on a channel opens, who is in it, and a form.
  case actionSheet, memberSheet([MemberRow]), formSheet(invite: String)
  case question
  case explainer(room: String)
  case toasts([Toast])
  case empty
  case step(Progress)
  // Components 5
  case dock
  case people([VoicePerson])
  case stage([StageTileState], volume: Int, controls: Bool)
  case outputs(OutputState)
  /// The second one is as small as it may be made.
  case floating([StageTileState])
  // Components 6
  case icon
  case launch
}

public struct ComponentsState: Equatable, Sendable {
  public var page: ComponentPage
  public init(_ page: ComponentPage) { self.page = page }
}

public enum ComponentsAction: Equatable, Sendable, Discreet {
  /// Anything that only a screen could answer.
  case pressed
  case choose(Int)
  case tick(Int)
  case volume(Int)
  case sync(Bool)
  case previews(Bool)
  case field(at: Int, FieldAction)
  case emoji(EmojiAction)
  case message(id: String, MessageAction)
  case output(id: String)
  case toggleControls
  case servers(isOpen: Bool)
}
