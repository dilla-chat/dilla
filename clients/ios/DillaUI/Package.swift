// swift-tools-version:6.0
// The phone's screens in SwiftUI: the design's values, words, icons and fonts, the components, and the screens.
import PackageDescription

let package = Package(
  name: "DillaUI",
  defaultLocalization: "en",
  platforms: [.iOS(.v18)],
  products: [.library(name: "DillaUI", targets: ["DillaUI"])],
  dependencies: [.package(path: "../ScreenModels")],
  targets: [
    .target(
      name: "DillaUI", dependencies: [.product(name: "ScreenModels", package: "ScreenModels")],
      resources: [.process("Resources")])
  ])
