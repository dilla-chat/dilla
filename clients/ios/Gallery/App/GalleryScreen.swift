import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// Shows what it is asked to open, on the whole screen or inside a smaller phone. Asked for nothing: the list.
struct GalleryScreen: View {
  @Environment(\.self) private var system
  @Binding var request: OpenRequest
  let desk: Desk

  var body: some View {
    let look = request.look(LookSettings(system: system))
    DillaTheme(look: look, pictures: DrawnPictures()) {
      if let frame = request.frame {
        marked.frame(width: frame.width, height: frame.height).border(Colors.edge)
          .frame(maxWidth: .infinity, maxHeight: .infinity).background(Colors.ground2)
      } else {
        marked
      }
    }
    .task(id: Shown(request: request, look: look)) {
      await Frames.wait(3)
      guard !Task.isCancelled else { return }
      desk.write(request, look)
    }
  }

  /// What the desk is told anew when it changes, the phone's own settings included.
  private struct Shown: Equatable {
    let request: OpenRequest
    let look: LookSettings
  }

  /// Its name lets a test find the page among what the gallery draws around it.
  private var marked: some View {
    page.id(request)
      .frame(maxWidth: .infinity, maxHeight: .infinity).background(Colors.ground)
      .accessibilityElement(children: .contain)
      .accessibilityIdentifier("page")
  }

  @ViewBuilder private var page: some View {
    if let id = request.id {
      if id == FoundationPage.id {
        FoundationPage()
      } else if let probe = Probe(rawValue: id) {
        probe
      } else if let fixture = fixture(id), let shown = screen(of: fixture.model()) {
        shown
      } else {
        NotBuilt(id: id)
      }
    } else if let walk = request.walk {
      NotBuilt(id: "walk \(walk)")
    } else {
      IdList { request.id = $0 }
    }
  }

  private func fixture(_ id: String) -> Fixture? {
    Family.allCases.lazy.flatMap(Fixtures.of).first { $0.id == id }
  }
}

/// The screen of the model's state, or nothing when that state has none.
@MainActor func screen(of model: any FixtureStart) -> AnyView? {
  func open<State: ScreenState>(_: State) -> AnyView? {
    (model as? FixtureModel<State, State.Action>).map { AnyView(State.screen($0)) }
  }
  guard let state = model.anyState as? any ScreenState else { return nil }
  return open(state)
}

/// Every id by family, with what can be opened.
private struct IdList: View {
  @Environment(\.look) private var look
  let open: (String) -> Void

  var body: some View {
    ScrollView {
      LazyVStack(alignment: .leading, spacing: 0) {
        Text(verbatim: "Gallery").type(DillaUI.`Type`.serverName).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader).padding(.vertical, Sizes.headerHomePaddingTop)
        row(FoundationPage.id, "Styles, colours and icons", built: true)
        ForEach(Family.allCases, id: \.self) { family in
          Text(verbatim: family.rawValue).type(DillaUI.`Type`.micro).foregroundStyle(look.colors.textQuiet).accessibilityAddTraits(.isHeader)
            .padding(.top, 24).padding(.bottom, 8)
          let built = Set(Fixtures.of(family).map(\.id))
          ForEach(Catalogue.of(family)) { row($0.id, $0.title, built: built.contains($0.id)) }
        }
      }
      .padding(.horizontal, Sizes.marginRow)
    }
  }

  private func row(_ id: String, _ title: String, built: Bool) -> some View {
    Button { open(id) } label: {
      VStack(alignment: .leading, spacing: 2) {
        Text(verbatim: id).type(DillaUI.`Type`.row).foregroundStyle(built ? Colors.text : look.colors.textQuiet)
        Text(verbatim: built ? title : "\(title) · not built yet").type(DillaUI.`Type`.extraSmall).foregroundStyle(look.colors.textQuiet)
      }
      .multilineTextAlignment(.leading)
      .frame(maxWidth: .infinity, minHeight: Sizes.touchTarget, alignment: .leading).padding(.vertical, 6).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}

private struct NotBuilt: View {
  @Environment(\.look) private var look
  let id: String

  var body: some View {
    VStack(spacing: 8) {
      Text(verbatim: id).type(DillaUI.`Type`.medium).foregroundStyle(Colors.text)
      Text(verbatim: "not built yet").type(DillaUI.`Type`.body).foregroundStyle(look.colors.textQuiet).accessibilityIdentifier("not built")
    }
  }
}

/// Stand-ins for photos and videos: a tile whose shade comes from the picture's id.
struct DrawnPictures: PictureSource {
  func picture(_ ref: PictureRef) -> AnyView {
    let shade = Colors.avatarGrounds[AvatarRule.ground(of: ref.id, among: Colors.avatarGrounds.count)]
    return AnyView(Rectangle().fill(shade.gradient))
  }
}
