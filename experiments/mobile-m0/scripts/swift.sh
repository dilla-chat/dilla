#!/usr/bin/env bash
# Runs Swift on Linux in its container, on ios/DillaClient, with the binding of m0-core-ffi beside it as a package.
# Usage: swift.sh <swift arguments>      swift.sh build -c release · swift.sh test --filter CborTests
# `swift.sh test` starts two test hosts with an account each first (swift-world.mjs), and stops them at the end.
# M0_BINDING names the binding's package for Package.swift. What Swift writes goes to $M0_OUT/swift.
# Source env.sh first, and build the library: m0cargo build -p m0-core-ffi -p uniffi-bindgen --release.
# Exit: swift's, or 2 when something is missing.
set -euo pipefail
: "${ROOT:?source env.sh first}" "${M0:?}" "${M0_OUT:?}" "${CARGO_TARGET_DIR:?}"
[ $# -gt 0 ] || { echo "usage: swift.sh <swift arguments>" >&2; exit 2; }
# Swift 6.4 on Ubuntu 26.04: Foundation's WebSocket needs a libcurl built with WebSockets, which 24.04 does not have.
image=docker.io/library/swift@sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec
lib=$CARGO_TARGET_DIR/release gen=$M0_OUT/gen/swift/m0_core_ffi out=$M0_OUT/swift
[ -f "$lib/libm0_core_ffi.so" ] || { echo "swift.sh: no libm0_core_ffi.so: m0cargo build -p m0-core-ffi --release" >&2; exit 2; }

if [ "$1" = test ] && [ -z "${M0_SECRETS:-}" ]; then
  exec node "$M0/scripts/swift-world.mjs" "$0" "$@"
fi

# The binding, made again when the library is newer, and as a package. Unchanged files keep their times, for Swift's sake.
if [ ! -f "$gen/m0_core_ffi.swift" ] || [ "$lib/libm0_core_ffi.so" -nt "$gen/m0_core_ffi.swift" ]; then
  "$lib/uniffi-bindgen" generate --language swift --no-format --out-dir "$gen" "$lib/libm0_core_ffi.so"
  touch "$gen/m0_core_ffi.swift"
fi
put() { mkdir -p "$(dirname "$2")"; cmp -s "$1" "$2" || cp "$1" "$2"; }
package=$out/binding
put "$gen/m0_core_ffi.swift" "$package/Sources/m0_core_ffi/m0_core_ffi.swift"
put "$gen/m0_core_ffiFFI.h" "$package/Sources/m0_core_ffiFFI/include/m0_core_ffiFFI.h"
put <(printf 'module m0_core_ffiFFI {\n  header "m0_core_ffiFFI.h"\n  link "m0_core_ffi"\n  export *\n}\n') "$package/Sources/m0_core_ffiFFI/include/module.modulemap"
put <(printf '#include "m0_core_ffiFFI.h"\n') "$package/Sources/m0_core_ffiFFI/empty.c"
put <(cat <<'P'
// swift-tools-version:6.0
import PackageDescription

let package = Package(
  name: "binding",
  products: [.library(name: "m0_core_ffi", targets: ["m0_core_ffi"])],
  targets: [
    .target(name: "m0_core_ffiFFI"),
    .target(name: "m0_core_ffi", dependencies: ["m0_core_ffiFFI"], swiftSettings: [.swiftLanguageMode(.v5)]),
  ])
P
) "$package/Package.swift"

mkdir -p "$out/home"
command=$1; shift
exec nice -n 19 podman run --rm --init --name "m0-swift-$command-$$" --network host --security-opt label=disable \
  -v "$ROOT:$ROOT:ro" -v "$M0_OUT:$M0_OUT" -w "$M0/ios/DillaClient" -e "HOME=$out/home" -e "ROOT=$ROOT" -e "M0_BINDING=$package" \
  -e M0_SECRETS -e M0_SYNC_SECRETS -e M0_SYNC_PEER -e M0_OUT "$image" \
  swift "$command" --scratch-path "$out/build" -Xlinker "-L$lib" -Xlinker -rpath -Xlinker "$lib" "$@"
