// The pages of the gallery that show the design's component sheets, one for each heading of a sheet. No screen of the client uses
// these: they only gather the states of the components that the screens are made of.

public enum SheetHeight: Equatable, Sendable, CaseIterable { case small, half, full }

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

public enum ComponentPage: Equatable, Sendable {
  // Components 1
  case tabs([TabsState])
  case headers([HeaderState])
  case home(ServerHead, open: ServersState, more: ServersState)
  case callBars([CallBar])
  case lines([ConnectionLine], [SampleBanner], name: String, instance: String, code: String)
  // Components 2
  /// The voice channel shows its number alone, without the people.
  case channels([HomeRow], selected: String)
  case categories([HomeRow], [HomeRow])
  case dms([DmRow])
  case members([MemberRow])
  case settings(codes: Progress, sync: Bool, previews: Bool)
  case choices(chosen: Int, ticked: [Bool], volume: Int)
  case fields(name: String, password: String, address: String)
  case buttons
  case chips([Reaction], ThreadChip, MessageRow)
  case swipes(MessageRow, ChannelRow)
  // Components 3
  case messages([MessageRow])
  case attachments([MessageRow])
  case composer([FieldState])
  case messageSheet(MessageRow, recent: [EmojiSign])
  case attach
  case emoji(EmojiState)
  // Components 4
  case sheet(SheetHeight)
  case question
  case explainer(room: String)
  case toasts([Toast], [NewsLine], [Person])
  case empty
  case step(Progress)
  // Components 5
  case dock
  case people([VoicePerson])
  case stage([StageTileState], volume: Int)
  case outputs(OutputState)
  case floating(StageTileState)
  case camera(PictureRef)
  // Components 6
  case icon
  case launch
}

public struct ComponentsState: Equatable, Sendable {
  public var page: ComponentPage
  public init(_ page: ComponentPage) { self.page = page }
}

public enum ComponentsAction: Equatable, Sendable {
  /// Anything that only a screen could answer.
  case pressed
  case choose(Int)
  case tick(Int)
  case volume(Int)
  case sync(Bool)
  case previews(Bool)
  case field(at: Int, FieldAction)
  case emoji(EmojiAction)
  case message(MessageAction)
}
