import SafariServices
import SwiftUI

/// The instance's own passkey page, in Safari's view: there the phone's passkeys for the instance's address are offered, as in Safari.
/// The app reads nothing of the page; the engine has its answer from the instance. Done closes it, as the sheet's swipe does.
struct PasskeyPage: UIViewControllerRepresentable {
  let page: URL
  let closed: () -> Void

  func makeUIViewController(context: Context) -> SFSafariViewController {
    let configuration = SFSafariViewController.Configuration()
    configuration.entersReaderIfAvailable = false
    let safari = SFSafariViewController(url: page, configuration: configuration)
    safari.dismissButtonStyle = .cancel
    safari.delegate = context.coordinator
    return safari
  }

  func updateUIViewController(_ safari: SFSafariViewController, context: Context) { context.coordinator.closed = closed }

  func makeCoordinator() -> Closing { Closing(closed) }

  final class Closing: NSObject, SFSafariViewControllerDelegate {
    var closed: () -> Void
    init(_ closed: @escaping () -> Void) { self.closed = closed }
    func safariViewControllerDidFinish(_ controller: SFSafariViewController) { closed() }
  }
}
