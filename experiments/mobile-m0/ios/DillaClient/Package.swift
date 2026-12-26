// swift-tools-version:6.0
// The phone's client around the shared core: network, sync and sign-in, Foundation only. scripts/swift.sh runs it on Linux.
import Foundation
import PackageDescription

// The generated binding of m0-core-ffi, as a package of its own: it is made at build time and never committed.
let binding = ProcessInfo.processInfo.environment["M0_BINDING"] ?? "../binding"

let package = Package(
  name: "DillaClient",
  // As the app (ios/project.yml), and what `Mutex` in the tests needs.
  platforms: [.iOS(.v18), .macOS(.v15)],
  products: [.library(name: "DillaClient", targets: ["DillaClient"])],
  dependencies: [.package(name: "binding", path: binding)],
  targets: [
    .target(name: "DillaClient", dependencies: [.product(name: "m0_core_ffi", package: "binding")]),
    .executableTarget(name: "m0-client", dependencies: ["DillaClient"]),
    .executableTarget(name: "m0-wake", dependencies: ["DillaClient"]),
    .testTarget(name: "DillaClientTests", dependencies: ["DillaClient", "m0-client"]),
  ])
