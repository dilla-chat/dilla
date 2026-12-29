#!/usr/bin/env bash
# Builds the probe's library for the iPhone or its simulator, release code always, as a Swift package beside its glue, and the
# two apps' project. After experiments/mobile-m0/scripts/build-ios.sh at fc998da83.
# Usage: build.sh <device|simulator>, with CARGO_TARGET_DIR, M0_OUT and XCODEGEN set.
set -euo pipefail
case "${1:-}" in
  device) target=aarch64-apple-ios ;;
  simulator) target=aarch64-apple-ios-sim ;;
  *) echo "usage: build.sh <device|simulator>" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "$0")/.." && pwd)
lib=phone_client_probe
cd "$here/.."
(export IPHONEOS_DEPLOYMENT_TARGET=18.0 CARGO_PROFILE_RELEASE_OPT_LEVEL=s; cargo build --release --locked -p phone-client-probe --features wide --target "$target")
built="$CARGO_TARGET_DIR/$target/release/lib$lib.a"
out=$M0_OUT/ios
rm -rf -- "$out/slice" "$out/binding"
mkdir -p "$out/slice/gen" "$out/slice/include/${lib}FFI" "$out/binding/Sources/$lib"
cargo run --release --locked -p probe-bindgen -- generate --language swift --no-format --out-dir "$out/slice/gen" "$built"
# In a folder of its own, because Xcode puts the headers of all libraries into one place.
cp "$out/slice/gen/${lib}FFI.h" "$out/slice/include/${lib}FFI/"
printf 'module %sFFI {\n  header "%sFFI.h"\n  export *\n}\n' "$lib" "$lib" >"$out/slice/include/${lib}FFI/module.modulemap"
xcodebuild -create-xcframework -library "$built" -headers "$out/slice/include" -output "$out/binding/Probe.xcframework"
cp "$out/slice/gen/$lib.swift" "$out/binding/Sources/$lib/"
cat >"$out/binding/Package.swift" <<P
// swift-tools-version:6.0
import PackageDescription

let package = Package(
  name: "binding",
  platforms: [.iOS(.v18)],
  products: [.library(name: "$lib", targets: ["$lib"])],
  targets: [
    .binaryTarget(name: "${lib}FFI", path: "Probe.xcframework"),
    .target(name: "$lib", dependencies: ["${lib}FFI"], swiftSettings: [.swiftLanguageMode(.v5)]),
  ])
P
(cd "$here" && "$XCODEGEN" generate --quiet)
echo "$target: $(wc -c <"$built" | tr -d ' ') bytes as built"
