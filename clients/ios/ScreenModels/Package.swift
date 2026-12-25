// swift-tools-version:6.0
// What the screens show and what they send, and invented data for each of the design's states. No SwiftUI: it builds on Linux.
import PackageDescription

let package = Package(
  name: "ScreenModels",
  platforms: [.iOS(.v18), .macOS(.v15)],
  products: [
    .library(name: "ScreenModels", targets: ["ScreenModels"]),
    .library(name: "ScreenFixtures", targets: ["ScreenFixtures"]),
  ],
  targets: [
    .target(name: "ScreenModels"),
    .target(name: "ScreenFixtures", dependencies: ["ScreenModels"]),
    .testTarget(name: "ScreenModelTests", dependencies: ["ScreenModels", "ScreenFixtures"]),
  ])
