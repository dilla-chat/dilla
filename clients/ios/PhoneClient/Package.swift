// swift-tools-version:6.0
import PackageDescription

// The app's own part between the screens and the engine: what the engine is to it, the view-models that turn the engine's records into the
// screens' states, and the keys in the Keychain. `StandInEngine` is an engine of the same shape in memory, for tests and until the real one comes.
let package = Package(
  name: "PhoneClient",
  platforms: [.iOS(.v18), .macOS(.v15)],
  products: [
    .library(name: "PhoneClient", targets: ["PhoneClient"]),
    .library(name: "StandInEngine", targets: ["StandInEngine"]),
  ],
  dependencies: [.package(path: "../ScreenModels")],
  targets: [
    .target(name: "PhoneClient", dependencies: [.product(name: "ScreenModels", package: "ScreenModels")]),
    .target(name: "StandInEngine", dependencies: ["PhoneClient", .product(name: "ScreenFixtures", package: "ScreenModels")]),
    .testTarget(name: "PhoneClientTests", dependencies: ["PhoneClient", "StandInEngine", .product(name: "ScreenModels", package: "ScreenModels"), .product(name: "ScreenFixtures", package: "ScreenModels")]),
  ])
