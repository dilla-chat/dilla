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
  init(_ screen: some View, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0, reducedMotion: Bool = true, heard: Heard? = nil, reader: Reader? = nil, isReadOut: Bool = true) async {
    Self.listen
    let look = LookSettings(textFactor: text, contrast: false, reducedMotion: reducedMotion)
    let shown = DillaTheme(look: look, pictures: DrawnPictures()) { screen }
      .environment(\.announce) { heard?.said.append($0); heard?.turns.append($1) }
      .environment(\.isReadOut, isReadOut)
      .environment(\.readerFocus, ReaderFocus(current: { reader?.at }, move: { reader?.moves.append($0) }))
    host = UIHostingController(rootView: AnyView(shown))
    window = UIWindow(frame: CGRect(origin: .zero, size: size))
    window.windowScene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    window.frame = CGRect(origin: .zero, size: size)
    window.rootViewController = host
    window.makeKeyAndVisible()
    // A phone on its side has no bar at the top; the scene of the tests stands upright.
    let bars = window.safeAreaInsets, isOnItsSide = size.width > size.height
    host.additionalSafeAreaInsets = UIEdgeInsets(top: isOnItsSide ? -bars.top : 0, left: 0, bottom: isOnItsSide && keyboard > 0 ? keyboard - bars.bottom : keyboard, right: 0)
    await settle()
  }

  static func open(_ id: String, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0, heard: Heard? = nil, reader: Reader? = nil, isReadOut: Bool = true) async throws -> Hosted {
    let fixture = try #require(Fixtures.named(id))
    guard case .found(let screen) = screen(of: fixture.model()) else { throw NoScreen(id: id) }
    return await Hosted(screen, text: text, size: size, keyboard: keyboard, heard: heard, reader: reader, isReadOut: isReadOut)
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

  /// The same, as the system asks for it: the element that the reader is at, and then what that stands in.
  func escape(from stop: Stop) -> Bool {
    var node: NSObject? = stop.element
    while let asked = node {
      if asked.accessibilityPerformEscape() { return true }
      node = asked.value(forKey: "accessibilityContainer") as? NSObject ?? (asked as? UIView)?.superview
    }
    return false
  }

  /// The two-finger double tap of someone who hears the screen, from the element the reader is at, as the system asks for it.
  func magicTap(from stop: Stop) -> Bool {
    var node: NSObject? = stop.element
    while let asked = node {
      if asked.accessibilityPerformMagicTap() { return true }
      node = asked.value(forKey: "accessibilityContainer") as? NSObject ?? (asked as? UIView)?.superview
    }
    return false
  }

  /// As a reader presses what it is at.
  func press(_ label: String) async throws {
    _ = try stop(label).element.accessibilityActivate()
    await settle()
  }
  func isOff(_ label: String) throws -> Bool { try stop(label).traits.contains(.notEnabled) }

  func views<View: UIView>(_ kind: View.Type) -> [View] {
    func all(_ view: UIView) -> [View] { (view as? View).map { [$0] } ?? view.subviews.flatMap(all) }
    return all(host.view)
  }

  /// What is neither under a bar of the system's nor under the keyboard.
  var free: CGRect { window.bounds.inset(by: host.view.safeAreaInsets) }

  /// In the list that is in front: a sheet lies over the page's.
  func scroll(to frame: CGRect) async throws {
    let list = try #require(views(UIScrollView.self).last)
    list.scrollRectToVisible(list.convert(frame, from: nil), animated: false)
    await settle()
  }
}

/// The pixels of a hosted view, two for each point of the screen's.
@MainActor struct Picture {
  private static let scale = 2
  private static let noise = 32
  private let pixels: [UInt8], wide: Int, high: Int

  init(_ page: Hosted) {
    let size = page.window.bounds.size, format = UIGraphicsImageRendererFormat()
    format.scale = CGFloat(Self.scale)
    let image = UIGraphicsImageRenderer(size: size, format: format).image { _ in page.window.drawHierarchy(in: page.window.bounds, afterScreenUpdates: true) }
    (wide, high) = (Int(size.width) * Self.scale, Int(size.height) * Self.scale)
    var pixels = [UInt8](repeating: 0, count: wide * high * 4)
    let context = CGContext(data: &pixels, width: wide, height: high, bitsPerComponent: 8, bytesPerRow: wide * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    if let drawn = image.cgImage { context?.draw(drawn, in: CGRect(x: 0, y: 0, width: wide, height: high)) }
    self.pixels = pixels
  }

  /// Where the colour is, give or take what the drawing rounds.
  func places(of color: Color, in area: CGRect? = nil, within: Int = 6) -> [CGPoint] {
    var (red, green, blue): (CGFloat, CGFloat, CGFloat) = (0, 0, 0)
    UIColor(color).getRed(&red, green: &green, blue: &blue, alpha: nil)
    let parts = [red, green, blue].map { Int(($0 * 255).rounded()) }
    let whole = CGRect(x: 0, y: 0, width: wide / Self.scale, height: high / Self.scale), area = area.map(whole.intersection) ?? whole
    var found: [CGPoint] = []
    for y in Int(area.minY) * Self.scale..<Int(area.maxY) * Self.scale {
      for x in Int(area.minX) * Self.scale..<Int(area.maxX) * Self.scale {
        let at = (y * wide + x) * 4
        if abs(Int(pixels[at]) - parts[0]) <= within, abs(Int(pixels[at + 1]) - parts[1]) <= within, abs(Int(pixels[at + 2]) - parts[2]) <= within {
          found.append(CGPoint(x: CGFloat(x) / CGFloat(Self.scale), y: CGFloat(y) / CGFloat(Self.scale)))
        }
      }
    }
    return found
  }

  /// The box around what has the colour near these places: within 20 points of their middle.
  func box(of color: Color, in area: CGRect, around places: [CGPoint]) -> CGRect? {
    let all = places.map { CGRect(origin: $0, size: .zero) }.reduce(CGRect.null) { $0.union($1) }
    let near = CGRect(x: all.midX - 20, y: all.midY - 20, width: 40, height: 40)
    let found = self.places(of: color, in: area.intersection(near))
    return found.isEmpty ? nil : found.map { CGRect(origin: $0, size: .zero) }.reduce(CGRect.null) { $0.union($1) }
  }

  /// Between the lightest and the darkest point there, as WCAG counts it.
  func contrast(in area: CGRect) -> Double {
    let area = area.intersection(CGRect(x: 0, y: 0, width: wide / Self.scale, height: high / Self.scale))
    var (least, most) = (1.0, 0.0)
    for y in Int(area.minY) * Self.scale..<Int(area.maxY) * Self.scale {
      for x in Int(area.minX) * Self.scale..<Int(area.maxX) * Self.scale {
        let parts = (0..<3).map { Double(pixels[(y * wide + x) * 4 + $0]) / 255 }.map { $0 <= 0.04045 ? $0 / 12.92 : pow(($0 + 0.055) / 1.055, 2.4) }
        let light = 0.2126 * parts[0] + 0.7152 * parts[1] + 0.0722 * parts[2]
        (least, most) = (min(least, light), max(most, light))
      }
    }
    return (most + 0.05) / (least + 0.05)
  }

  /// How much of what the other picture shows there is drawn here so far further down, line by line, give or take a little noise. nil: it showed nothing, or nothing of it could be left.
  func share(of other: Picture, in area: CGRect, movedBy way: CGFloat = 0) -> Double? {
    let left = Int(area.minX) * Self.scale * 4, width = Int(area.width) * Self.scale * 4, top = Int(area.minY) * Self.scale, bottom = Int(area.maxY) * Self.scale, way = Int((way * CGFloat(Self.scale)).rounded())
    var (all, found) = (0, 0)
    for y in top..<bottom where (top..<bottom).contains(y + way) {
      let line = other.pixels[(y * wide * 4 + left)..<(y * wide * 4 + left + width)]
      if line.dropLast(4).elementsEqual(line.dropFirst(4)) { continue } // nothing is on it
      all += 1
      // A window whose size changed draws the same with a little noise, where a line of text that moved by one pixel differs by far more.
      if zip(line, pixels[((y + way) * wide * 4 + left)..<((y + way) * wide * 4 + left + width)]).allSatisfy({ abs(Int($0.0) - Int($0.1)) <= Self.noise }) { found += 1 }
    }
    return all < 40 ? nil : Double(found) / Double(all)
  }

  /// As `share`, but of the shapes alone: what stands out from the ground of each line, whatever colour that ground is. What is so far further down may stand anywhere here.
  func shapes(of other: Picture, in area: CGRect, movedBy way: CGFloat = 0) -> Double? {
    let left = Int(area.minX) * Self.scale * 4, width = Int(area.width) * Self.scale * 4, top = Int(area.minY) * Self.scale, bottom = Int(area.maxY) * Self.scale, way = Int((way * CGFloat(Self.scale)).rounded())
    func shape(_ pixels: [UInt8], _ y: Int) -> [Bool] {
      let start = y * wide * 4 + left, ground = pixels[start..<(start + 3)]
      return stride(from: start, to: start + width, by: 4).map { at in zip(pixels[at..<(at + 3)], ground).contains { abs(Int($0) - Int($1)) > Self.noise } }
    }
    var (all, found) = (0, 0)
    for y in top..<bottom where (0..<high).contains(y + way) {
      let theirs = shape(other.pixels, y)
      guard theirs.contains(true) else { continue }
      all += 1
      if zip(theirs, shape(pixels, y + way)).filter({ $0 != $1 }).count <= theirs.count / 50 { found += 1 }
    }
    return all < 40 ? nil : Double(found) / Double(all)
  }

  var colours: Int { Set(stride(from: 0, to: pixels.count, by: 4).map { [pixels[$0], pixels[$0 + 1], pixels[$0 + 2]] }).count }

  func isLike(_ other: Picture) -> Bool { pixels == other.pixels }
}

/// What was announced.
@MainActor final class Heard {
  var said: [String] = []
  var turns: [Turn] = []
}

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
