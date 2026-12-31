import SwiftUI

@main struct GalleryApp: App {
  @State private var request = OpenRequest(arguments: ProcessInfo.processInfo.arguments)
  private let desk = Desk()

  var body: some Scene {
    WindowGroup {
      GalleryScreen(request: $request, desk: desk).onAppear { desk.listen { request = $0 } }
    }
  }
}
