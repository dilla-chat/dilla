import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// Shows what it is asked to open, on the whole screen or inside a smaller phone. Asked for nothing: the list. Shaking the phone
/// (Device > Shake on a simulator) goes back to the list: a button for it would be in the pictures and in the tests.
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
    .environment(\.hasLooseLines, request.looseLines == true)
    .environment(\.isReadOut, request.isReadOut)
    .task(id: Shown(request: request, look: look)) { [asked = request] in // the binding may hold the next request already
      await turn(sideways: asked.id.map(Fixtures.sideways.contains) == true && asked.frame == nil)
      await Frames.wait(3)
      let goesOn = await LongPage.show(asked.part ?? 1)
      guard !Task.isCancelled else { return }
      desk.write(asked, look, more: asked.isBuilt ? goesOn ? "yes" : "no" : "not built")
    }
    .onReceive(NotificationCenter.default.publisher(for: .shaken)) { _ in request = OpenRequest() }
  }

  /// The phone as the page's board holds it. The small phone is a frame on an upright one.
  private func turn(sideways: Bool) async {
    guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first, scene.effectiveGeometry.interfaceOrientation.isLandscape != sideways else { return }
    scene.requestGeometryUpdate(.iOS(interfaceOrientations: sideways ? .landscapeRight : .portrait))
    for _ in 0..<120 where scene.effectiveGeometry.interfaceOrientation.isLandscape != sideways { await Frames.wait(1) }
    await Frames.wait(30) // the turn is drawn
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
      } else if let fixture = Fixtures.named(id) {
        OpenedFixture(fixture)
      } else {
        NotBuilt(id: id)
      }
    } else if let walk = request.walk {
      if Walk.paths.contains(walk) { Walk(path: walk) } else { NotBuilt(id: "walk \(walk)") }
    } else {
      IdList { request.id = $0 }
    }
  }
}

/// A fixture on the screen. It keeps the model it was opened with, so what is typed or moved is still there after a redraw.
struct OpenedFixture: View {
  @State private var model: any FixtureStart
  private let id: String

  init(_ fixture: Fixture) {
    id = fixture.id
    _model = State(initialValue: fixture.model())
  }

  var body: some View {
    switch screen(of: model) {
    case .found(let screen): screen
    case .none: NotBuilt(id: id)
    case .otherAction: NotBuilt(id: id, why: "its fixture sends another type of action than its screen")
    }
  }
}

enum FoundScreen {
  case found(AnyView)
  case none
  case otherAction
}

/// The screen of the model's state, if that state has one.
@MainActor func screen(of model: any FixtureStart) -> FoundScreen {
  func open<State: ScreenState>(_: State) -> FoundScreen {
    (model as? FixtureModel<State, State.Action>).map { .found(AnyView(State.screen($0))) } ?? .otherAction
  }
  guard let state = model.anyState as? any ScreenState else { return .none }
  return open(state)
}

extension Notification.Name { static let shaken = Notification.Name("shaken") }

extension UIWindow {
  open override func motionEnded(_ motion: UIEvent.EventSubtype, with event: UIEvent?) {
    super.motionEnded(motion, with: event)
    if motion == .motionShake { NotificationCenter.default.post(name: .shaken, object: nil) }
  }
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
          Text(verbatim: family.rawValue).type(DillaUI.`Type`.micro).accessibilityLabel(Text(verbatim: family.rawValue)).foregroundStyle(look.colors.textQuiet).accessibilityAddTraits(.isHeader)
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
  var why = "not built yet"

  var body: some View {
    VStack(spacing: 8) {
      Text(verbatim: id).type(DillaUI.`Type`.medium).foregroundStyle(Colors.text)
      Text(verbatim: why).type(DillaUI.`Type`.body).foregroundStyle(look.colors.textQuiet).accessibilityIdentifier("not built")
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

extension OpenRequest {
  /// There is a page for the id, or none is asked for. (The sweep has the request too, and not the pages.)
  @MainActor fileprivate var isBuilt: Bool {
    guard let id else { return true }
    return id == FoundationPage.id || Probe(rawValue: id) != nil || Fixtures.named(id) != nil
  }
}
