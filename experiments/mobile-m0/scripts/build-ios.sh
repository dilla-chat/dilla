#!/usr/bin/env bash
# Builds m0-core-ffi for the iPhone or its simulator on a Mac, release code always, with `selftest`, and puts it where the
# app takes it from:
#   $M0_OUT/ios/M0Core.xcframework    the static library
#   $M0_OUT/gen/swift/m0_core_ffi/    its Swift
#   $M0_OUT/ios/binding/              both as the Swift package `binding`; its module is m0_core_ffi, as on Linux (swift.sh)
# The xcframework also keeps the other slice of an earlier run, but only when that one's Swift is the same, byte for byte:
# the glue checks nothing at load (uniffi.toml), so an older library behind newer glue would go unseen.
# Then: (cd "$M0/ios" && "$M0_OUT/tools/xcodegen/bin/xcodegen" generate)
# Usage: build-ios.sh <device|simulator>
# Exit: 0 built, 2 usage, else what the failing step answered.
set -euo pipefail
usage() { echo "usage: build-ios.sh <device|simulator>" >&2; exit 2; }
[ $# -eq 1 ] || usage
case "$1" in
  device) target=aarch64-apple-ios other=simulator ;;
  simulator) target=aarch64-apple-ios-sim other=device ;;
  *) usage ;;
esac
[ "$(uname)" = Darwin ] || { echo "build-ios.sh: needs a Mac with Xcode" >&2; exit 2; }
: "${ROOT:?set ROOT to the clone that holds this script}"
. "$(cd "$(dirname "$0")" && pwd)/env.sh"

lib=m0_core_ffi
# For the C code (SQLite) and the linker too, and only here: the next cargo builds for the Mac.
(export IPHONEOS_DEPLOYMENT_TARGET=18.0; m0cargo build --release -p m0-core-ffi --features selftest --target "$target")
built="$CARGO_TARGET_DIR/$target/release/lib$lib.a"

out=$M0_OUT/ios
slice=$out/slices/$1
rm -rf -- "$slice"
mkdir -p "$slice/gen" "$slice/include/${lib}FFI"
m0cargo run --release -p uniffi-bindgen -- generate --language swift --no-format --out-dir "$slice/gen" "$built"
cp "$built" "$slice/lib$lib.a"
# In a folder of its own, because Xcode puts the headers of all libraries into one place.
cp "$slice/gen/${lib}FFI.h" "$slice/include/${lib}FFI/"
printf 'module %sFFI {\n  header "%sFFI.h"\n  export *\n}\n' "$lib" "$lib" >"$slice/include/${lib}FFI/module.modulemap"

slices=(-library "$slice/lib$lib.a" -headers "$slice/include")
if [ -d "$out/slices/$other" ]; then
  if diff -rq "$slice/gen" "$out/slices/$other/gen" >/dev/null; then
    slices+=(-library "$out/slices/$other/lib$lib.a" -headers "$out/slices/$other/include")
  else
    echo "build-ios.sh: the $other slice is of other code and left out: run build-ios.sh $other"
    rm -rf -- "$out/slices/$other"
  fi
fi
rm -rf -- "$out/M0Core.xcframework"
xcodebuild -create-xcframework "${slices[@]}" -output "$out/M0Core.xcframework"

gen=$M0_OUT/gen/swift/$lib
mkdir -p "$gen"
cp "$slice/gen/"* "$gen/"

package=$out/binding
rm -rf -- "$package"
mkdir -p "$package/Sources/$lib"
cp "$gen/$lib.swift" "$package/Sources/$lib/"
cp -cR "$out/M0Core.xcframework" "$package/" # A package takes nothing from outside its folder; -c shares the blocks.
cat >"$package/Package.swift" <<'P'
// swift-tools-version:6.0
import PackageDescription

let package = Package(
  name: "binding",
  platforms: [.iOS(.v18)],
  products: [.library(name: "m0_core_ffi", targets: ["m0_core_ffi"])],
  targets: [
    .binaryTarget(name: "m0_core_ffiFFI", path: "M0Core.xcframework"),
    .target(name: "m0_core_ffi", dependencies: ["m0_core_ffiFFI"], swiftSettings: [.swiftLanguageMode(.v5)]),
  ])
P
echo "lib$lib.a $target: $(wc -c <"$built" | tr -d ' ') bytes as built"
