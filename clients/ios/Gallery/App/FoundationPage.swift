import DillaUI
import SwiftUI

/// What everything else is made of, to look at beside the design: the styles, the colours that change, and the icons.
struct FoundationPage: View {
  static let id = "foundation"
  @Environment(\.look) private var look

  private typealias T = DillaUI.`Type`
  private let styles: [(String, TypeToken)] = [
    ("server name", T.serverName), ("welcome", T.welcome), ("heading", T.heading), ("large", T.large), ("medium", T.medium), ("row", T.row), ("body", T.body),
    ("key", T.key), ("interface", T.interface), ("extra small", T.extraSmall), ("tab label", T.tabLabel), ("micro", T.micro),
  ]
  private let icons: [Image] = [Icons.home, Icons.messages, Icons.bell, Icons.you, Icons.microphone, Icons.microphoneOff, Icons.speaker, Icons.call, Icons.video, Icons.search, Icons.lock, Icons.send]

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 12) {
        ForEach(styles, id: \.0) { name, token in Text(verbatim: name).type(token).foregroundStyle(Colors.text).background(Colors.surfaceHigh) }
        Text(verbatim: "Two lines of the body, to see how far apart they stand when they wrap.").type(T.body).foregroundStyle(look.colors.textBody).background(Colors.surfaceHigh)
        LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 6), spacing: 16) {
          ForEach(icons.indices, id: \.self) { icons[$0].foregroundStyle(look.colors.accentSign) }
        }
        let colors = look.colors
        let changing = [colors.textQuiet, colors.textBody, colors.controlEdge, colors.controlEdgeRaised, colors.cardEdge, colors.hairline, colors.accentSign, colors.scrim]
        HStack(spacing: 6) { ForEach(changing.indices, id: \.self) { changing[$0].frame(height: 32) } }
        HStack(spacing: 6) { ForEach(Colors.avatarGrounds.indices, id: \.self) { Circle().fill(Colors.avatarGrounds[$0]).frame(height: 32) } }
      }
      .padding(Sizes.marginRow)
    }
  }
}
