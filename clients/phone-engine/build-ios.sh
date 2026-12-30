#!/usr/bin/env bash
# Builds the phone engine for the iPhone and writes what clients/ios takes:
#   $PHONE_ENGINE_OUT/PhoneEngine/                           the local Swift package PhoneEngine, product PhoneEngine
#   $PHONE_ENGINE_OUT/PhoneEngine/PhoneEngineFFI.xcframework  the static library: aarch64-apple-ios (phones) and
#                                                             aarch64-apple-ios-sim (the simulator), as built: the app's
#                                                             release build strips what it links
#   $PHONE_ENGINE_OUT/PhoneEngine/Sources/PhoneEngine/        the Swift glue, generated from the library
# Release code built for size with LTO (the profile `phone-lto` of Cargo.toml), iOS 18.
# Usage: build-ios.sh [device|simulator]...    (no argument: both)
# The xcframework holds the slices of this run only: the glue checks nothing at load (uniffi.toml), so a slice of older
# code behind newer glue would go unseen.
# Needs a Mac with Xcode, and the Rust targets aarch64-apple-ios and aarch64-apple-ios-sim.
# PHONE_ENGINE_OUT defaults to ~/.cache/dg/target-phone-app/ios, CARGO_TARGET_DIR to ~/.cache/dg/target-phone-app.
# At most two compile jobs (CARGO_BUILD_JOBS overrides it), at the lowest priority. Exit: 0 built, 2 usage, else the failing step's.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
[ "$(uname)" = Darwin ] || { echo "build-ios.sh: needs a Mac with Xcode" >&2; exit 2; }
out=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/ios}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/dg/target-phone-app}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}

kinds=("$@")
[ ${#kinds[@]} -gt 0 ] || kinds=(device simulator)
targets=()
for kind in "${kinds[@]}"; do
  case "$kind" in
    device) targets+=(aarch64-apple-ios) ;;
    simulator) targets+=(aarch64-apple-ios-sim) ;;
    *) echo "usage: build-ios.sh [device|simulator]..." >&2; exit 2 ;;
  esac
done

slices=$out/slices
rm -rf -- "$slices"
for target in "${targets[@]}"; do
  # The cc crate (SQLite, aws-lc) takes the deployment target from here; the generator below is built for the Mac apart.
  # The static library alone, with the profile phone-lto: where the crate types include lib or cdylib (Cargo.toml), LTO
  # does not apply, and the app linked one object per crate with every Rust symbol exported.
  IPHONEOS_DEPLOYMENT_TARGET=18.0 nice -n 19 cargo rustc --manifest-path "$here/Cargo.toml" --locked --profile phone-lto \
    --lib --target "$target" --crate-type staticlib
  mkdir -p "$slices/$target"
  # As built, not stripped: strip rewrites the archive's objects, and the app's link then fails on aws-lc's assembly ("address
  # not in any section"). The app's own release build strips the linked binary.
  cp "$CARGO_TARGET_DIR/$target/phone-lto/libphone_engine.a" "$slices/$target/libphone_engine.a"
done

# The glue is generated from a library built without LTO (profile phone, all crate types), whose UniFFI metadata stands as
# written; it is the same for every target, so the first one's is read.
IPHONEOS_DEPLOYMENT_TARGET=18.0 nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --profile phone \
  --lib --target "${targets[0]}"
built=$CARGO_TARGET_DIR/${targets[0]}/phone/libphone_engine.a

# The glue comes from the library's own metadata (the unstripped one), the same for every target. The generator runs on this computer.
nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --release -p phone-engine-bindgen
gen=$out/gen
rm -rf -- "$gen"
(cd "$here" && "$CARGO_TARGET_DIR/release/phone-engine-bindgen" generate --library "$built" --language swift \
  --out-dir "$gen" --no-format)

# The C header in a folder of its own, because Xcode puts the headers of all libraries into one place.
headers=$out/include
rm -rf -- "$headers"
mkdir -p "$headers/PhoneEngineFFI"
cp "$gen/PhoneEngineFFI.h" "$headers/PhoneEngineFFI/"
cp "$gen/PhoneEngineFFI.modulemap" "$headers/PhoneEngineFFI/module.modulemap"

package=$out/PhoneEngine
rm -rf -- "$package"
mkdir -p "$package/Sources/PhoneEngine"
args=()
for target in "${targets[@]}"; do args+=(-library "$slices/$target/libphone_engine.a" -headers "$headers"); done
xcodebuild -create-xcframework "${args[@]}" -output "$package/PhoneEngineFFI.xcframework" >/dev/null
cp "$gen/PhoneEngine.swift" "$package/Sources/PhoneEngine/"
cat >"$package/Package.swift" <<'P'
// swift-tools-version:6.0
// Written by clients/phone-engine/build-ios.sh: not edited by hand.
import PackageDescription

let package = Package(
  name: "PhoneEngine",
  platforms: [.iOS(.v18)],
  products: [.library(name: "PhoneEngine", targets: ["PhoneEngine"])],
  targets: [
    .binaryTarget(name: "PhoneEngineFFI", path: "PhoneEngineFFI.xcframework"),
    .target(name: "PhoneEngine", dependencies: ["PhoneEngineFFI"], swiftSettings: [.swiftLanguageMode(.v5)]),
  ])
P
for target in "${targets[@]}"; do
  echo "$(stat -f %z "$slices/$target/libphone_engine.a") bytes  libphone_engine.a $target, as built"
done
