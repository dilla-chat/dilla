#!/usr/bin/env bash
# Builds the phone engine for the iPhone and writes what clients/ios takes:
#   $PHONE_ENGINE_OUT/PhoneEngine/                           the local Swift package PhoneEngine, product PhoneEngine
#   $PHONE_ENGINE_OUT/PhoneEngine/PhoneEngineFFI.xcframework  the static library: aarch64-apple-ios (phones) and
#                                                             aarch64-apple-ios-sim (the simulator), as built: the app's
#                                                             release build strips what it links
#   $PHONE_ENGINE_OUT/PhoneEngine/Sources/PhoneEngine/        the Swift glue, generated from the library
# Release code built for size with LTO (the profile `phone-lto` of Cargo.toml), iOS 18.
# Usage: build-ios.sh [--no-lto] [device|simulator]...    (no target: both)
#   --no-lto: CI's, for the simulator's tests and checks: the static library with the profile `phone` (no LTO), and the Swift glue
#   read from that same library, so the engine is compiled once and not twice. Never for a build that ships: an upload job may not
#   use it (scripts/check-ci-workflow.mjs).
# The xcframework holds the slices of this run only: the glue checks nothing at load (uniffi.toml), so a slice of older
# code behind newer glue would go unseen.
# Needs a Mac with Xcode, and the Rust targets aarch64-apple-ios and aarch64-apple-ios-sim.
# PHONE_ENGINE_OUT defaults to ~/.cache/dg/target-phone-app/ios, CARGO_TARGET_DIR to ~/.cache/dg/target-phone-app.
# At most two compile jobs (CARGO_BUILD_JOBS overrides it), at the lowest priority. Exit: 0 built, 2 usage, else the failing step's.
# PHONE_ENGINE_FEATURES: the engine's features, comma-separated; `voice` (the desktop's media, with LiveKit's libwebrtc) when
# unset, as the app needs it (its test host calls the voice factory check). Set it empty for an engine without voice.
# PHONE_ENGINE_WALK=1: the engine of the lounge walk (clients/ios/scripts/walk-engine.mjs), with PHONE_ENGINE_FEATURES=voice,testing.
# Without it scripts/check-engine-features.sh refuses every test feature. Never for a library that ships, so give it a
# PHONE_ENGINE_OUT of its own.
# With voice, each slice links LiveKit's libwebrtc as reviewed (LK_CUSTOM_WEBRTC), and webrtc-sys downloads nothing of its own:
# scripts/lib/pinned-libwebrtc.sh fetches it with scripts/fetch-libwebrtc.sh, checked against its pinned SHA-256, into
# PHONE_ENGINE_LIBWEBRTC (default $CARGO_TARGET_DIR/libwebrtc), and uses a kept folder again only while it matches the list of
# what was unpacked, as build-android.sh does. A build that cannot have it fails.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
[ "$(uname)" = Darwin ] || { echo "build-ios.sh: needs a Mac with Xcode" >&2; exit 2; }
out=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/ios}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/dg/target-phone-app}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}

profile=phone-lto
targets=()
for kind in "$@"; do
  case "$kind" in
    --no-lto) profile=phone ;;
    device) targets+=(aarch64-apple-ios) ;;
    simulator) targets+=(aarch64-apple-ios-sim) ;;
    *) echo "usage: build-ios.sh [--no-lto] [device|simulator]..." >&2; exit 2 ;;
  esac
done
[ ${#targets[@]} -gt 0 ] || targets=(aarch64-apple-ios aarch64-apple-ios-sim)

features=()
wanted=${PHONE_ENGINE_FEATURES-voice}
[ -z "$wanted" ] || features=(--features "$wanted")
check_walk=()
[ "${PHONE_ENGINE_WALK:-}" != 1 ] || check_walk=(--walk)
webrtc_root=${PHONE_ENGINE_LIBWEBRTC:-$CARGO_TARGET_DIR/libwebrtc}
# Whether the build has voice: by what the features resolve to (webrtc-sys in the tree), not by their names, as factory-probe alone
# turns voice on. It decides the libwebrtc and the app's link alike; the same for both targets.
tree=$(cargo tree --manifest-path "$here/Cargo.toml" --locked -p phone-engine -e normal --features "$wanted" --target "${targets[0]}" \
  --prefix none -f '{p}') || { echo "build-ios.sh: cargo tree failed" >&2; exit 2; }
with_voice=0
if grep -q '^webrtc-sys ' <<<"$tree"; then with_voice=1; fi
# The reviewed libwebrtc of a target, with voice; without it, one that names nothing, which webrtc-sys never reads (no voice,
# no webrtc-sys in the build).
webrtc_of() {
  local name
  [ "$with_voice" = 1 ] || { echo /nonexistent-no-voice; return 0; }
  case "$1" in
    aarch64-apple-ios) name=ios-device-arm64-release ;;
    aarch64-apple-ios-sim) name=ios-simulator-arm64-release ;;
  esac
  bash "$here/../../scripts/lib/pinned-libwebrtc.sh" "$1" "$webrtc_root" "$name"
}

slices=$out/slices
rm -rf -- "$slices"
for target in "${targets[@]}"; do
  webrtc=$(webrtc_of "$target")
  # No test code in what ships (as build-android.sh checks).
  bash "$here/../../scripts/check-engine-features.sh" "$here/Cargo.toml" "$wanted" "$target" ${check_walk[@]+"${check_walk[@]}"}
  # The cc crate (SQLite, aws-lc) takes the deployment target from here; the generator below is built for the Mac apart.
  # The static library alone, with the profile phone-lto: where the crate types include lib or cdylib (Cargo.toml), LTO
  # does not apply, and the app linked one object per crate with every Rust symbol exported. With --no-lto, the profile phone.
  env IPHONEOS_DEPLOYMENT_TARGET=18.0 LK_CUSTOM_WEBRTC="$webrtc" nice -n 19 cargo rustc --manifest-path "$here/Cargo.toml" \
    --locked --profile "$profile" --lib --target "$target" --crate-type staticlib ${features[@]+"${features[@]}"}
  mkdir -p "$slices/$target"
  # As built, not stripped: strip rewrites the archive's objects, and the app's link then fails on aws-lc's assembly ("address
  # not in any section"). The app's own release build strips the linked binary.
  cp "$CARGO_TARGET_DIR/$target/$profile/libphone_engine.a" "$slices/$target/libphone_engine.a"
done

# The glue is generated from a library built without LTO (profile phone), whose UniFFI metadata stands as written; it is the same
# for every target, so the first one's is read. With --no-lto that is the slice just built.
if [ "$profile" = phone-lto ]; then
  webrtc=$(webrtc_of "${targets[0]}")
  env IPHONEOS_DEPLOYMENT_TARGET=18.0 LK_CUSTOM_WEBRTC="$webrtc" nice -n 19 cargo build --manifest-path "$here/Cargo.toml" \
    --locked --profile phone --lib --target "${targets[0]}" ${features[@]+"${features[@]}"}
fi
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
# A static library carries none of its native dependencies: the app's link is told them here. With voice, libwebrtc and the
# media need libc++, iconv and these frameworks (rustc's --print native-static-libs of the voice build, 2027-01-01; the
# system's own libraries, clang's runtime and the Swift side's frameworks come by themselves).
links=""
if [ "$with_voice" = 1 ]; then
    links='.linkedLibrary("c++"), .linkedLibrary("iconv")'
    for framework in AVFAudio AVFoundation AudioToolbox CloudKit CoreAudio CoreData CoreFoundation CoreGraphics CoreImage \
      CoreLocation CoreMedia CoreText CoreVideo Foundation GLKit Metal MetalKit Network OpenGLES QuartzCore Security UIKit \
      UserNotifications VideoToolbox; do
      links="$links, .linkedFramework(\"$framework\")"
    done
fi
cat >"$package/Package.swift" <<P
// swift-tools-version:6.0
// Written by clients/phone-engine/build-ios.sh: not edited by hand.
import PackageDescription

let package = Package(
  name: "PhoneEngine",
  platforms: [.iOS(.v18)],
  products: [.library(name: "PhoneEngine", targets: ["PhoneEngine"])],
  targets: [
    .binaryTarget(name: "PhoneEngineFFI", path: "PhoneEngineFFI.xcframework"),
    .target(name: "PhoneEngine", dependencies: ["PhoneEngineFFI"], swiftSettings: [.swiftLanguageMode(.v5)], linkerSettings: [$links]),
  ])
P
for target in "${targets[@]}"; do
  echo "$(stat -f %z "$slices/$target/libphone_engine.a") bytes  libphone_engine.a $target, as built"
done
