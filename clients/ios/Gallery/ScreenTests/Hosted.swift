import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import Gallery

/// A screen in a window of its own, read as a screen reader reads it, and moved as a finger would.
@MainActor final class Hosted {
  struct Stop {
    let label: String
    let value: String
    let frame: CGRect
    let traits: UIAccessibilityTraits
    let element: NSObject
    var spoken: String { [label, value].filter { !$0.isEmpty }.joined(separator: " · ") }
  }

  let window: UIWindow
  let host: UIHostingController<AnyView>

  /// `keyboard` is the height that it takes away from the bottom.
  init(_ screen: some View, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0, reducedMotion: Bool = true, heard: Heard? = nil, reader: Reader? = nil) async {
    Self.listen
    let look = LookSettings(textFactor: text, contrast: false, reducedMotion: reducedMotion)
    let shown = DillaTheme(look: look, pictures: DrawnPictures()) { screen }
      .environment(\.announce) { heard?.said.append($0) }
      .environment(\.readerFocus, ReaderFocus(current: { reader?.at }, move: { reader?.moves.append($0) }))
    host = UIHostingController(rootView: AnyView(shown))
    window = UIWindow(frame: CGRect(origin: .zero, size: size))
    window.windowScene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    window.frame = CGRect(origin: .zero, size: size)
    host.additionalSafeAreaInsets.bottom = keyboard
    window.rootViewController = host
    window.makeKeyAndVisible()
    await settle()
  }

  static func open(_ id: String, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0) async throws -> Hosted {
    let fixture = try #require(Fixtures.named(id))
    guard case .found(let screen) = screen(of: fixture.model()) else { throw NoScreen(id: id) }
    return await Hosted(screen, text: text, size: size, keyboard: keyboard)
  }
  struct NoScreen: Error { let id: String }

  /// SwiftUI builds the tree for a screen reader only when something listens. A test says so to the simulator, as the system's own do.
  private static let listen: Void = {
    typealias Turn = @convention(c) (Int32) -> Void
    guard let library = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW), let turn = dlsym(library, "_AXSSetAutomationEnabled") else { return }
    unsafeBitCast(turn, to: Turn.self)(1)
  }()

  func settle(frames: Int = 4) async {
    host.view.layoutIfNeeded()
    await Frames.wait(frames)
  }

  var stops: [Stop] {
    var found: [Stop] = []
    collect(host.view, into: &found)
    return found
  }
  var spoken: [String] { stops.map(\.spoken) }
  func stop(_ label: String) throws -> Stop { try #require(stops.first { $0.label == label }, "\(label) is not among \(spoken)") }

  private func collect(_ node: NSObject, into found: inout [Stop]) {
    if (node as? UIView)?.isHidden == true || node.accessibilityElementsHidden { return }
    if node.isAccessibilityElement {
      found.append(Stop(label: node.accessibilityLabel ?? "", value: node.accessibilityValue ?? "", frame: node.accessibilityFrame, traits: node.accessibilityTraits, element: node))
      return
    }
    let count = node.accessibilityElementCount()
    if count != NSNotFound, count > 0 {
      for at in 0..<count { if let child = node.accessibilityElement(at: at) as? NSObject { collect(child, into: &found) } }
    } else if let children = node.accessibilityElements as? [NSObject], !children.isEmpty {
      for child in children { collect(child, into: &found) }
    } else if let view = node as? UIView {
      for child in view.subviews { collect(child, into: &found) }
    }
  }

  /// The system's gesture of someone who hears the screen, on whatever takes it.
  func escape() -> Bool {
    func ask(_ node: NSObject) -> Bool {
      if node.accessibilityPerformEscape() { return true }
      let count = node.accessibilityElementCount()
      let below = count != NSNotFound && count > 0 ? (0..<count).compactMap { node.accessibilityElement(at: $0) as? NSObject } : (node as? UIView)?.subviews ?? []
      return below.contains(where: ask)
    }
    return ask(host.view)
  }

  func views<View: UIView>(_ kind: View.Type) -> [View] {
    func all(_ view: UIView) -> [View] { (view as? View).map { [$0] } ?? view.subviews.flatMap(all) }
    return all(host.view)
  }

  /// What is neither under a bar of the system's nor under the keyboard.
  var free: CGRect { window.bounds.inset(by: host.view.safeAreaInsets) }

  func scroll(to frame: CGRect) async throws {
    let list = try #require(views(UIScrollView.self).first)
    list.scrollRectToVisible(list.convert(frame, from: nil), animated: false)
    await settle()
  }
}

/// What was announced.
@MainActor final class Heard { var said: [String] = [] }

/// A model whose state a test sets, as the client does when something happens.
@MainActor @Observable final class Played<State: Equatable & Sendable, Action: Equatable & Sendable>: ScreenModel {
  var state: State
  @ObservationIgnored var sent: [Action] = []
  @ObservationIgnored private let next: (State, Action) -> State

  init(_ state: State, next: @escaping (State, Action) -> State = { state, _ in state }) {
    self.state = state
    self.next = next
  }

  func send(_ action: Action) {
    sent.append(action)
    state = next(state, action)
  }
}
