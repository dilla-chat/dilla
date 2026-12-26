#!/usr/bin/env bash
# Runs Swift on ios/DillaClient, with the binding of m0-core-ffi beside it as a package: on Linux in its container, on a Mac
# Xcode's own, for macOS. The package for the iPhone is build-ios.sh's.
# Usage: swift.sh <swift arguments>      swift.sh build -c release · swift.sh test --filter CborTests
# `swift.sh test` starts three test hosts with an account each first (swift-world.mjs), and stops them at the end.
# `swift.sh client <name> <arguments>` runs the m0-client of a release build in a container of that name (check-b.mjs), and
# `swift.sh wake <arguments>` the m0-wake (m0-peer rounds).
# M0_BINDING names the binding's package for Package.swift. What Swift writes goes to $M0_OUT/swift.
# Source env.sh first, and build the library: m0cargo build -p m0-core-ffi -p uniffi-bindgen --release.
# Exit: swift's, or 2 when something is missing.
set -euo pipefail
: "${ROOT:?source env.sh first}" "${M0:?}" "${M0_OUT:?}" "${CARGO_TARGET_DIR:?}"
[ $# -gt 0 ] || { echo "usage: swift.sh <swift arguments>" >&2; exit 2; }
# Swift 6.4 on Ubuntu 26.04: Foundation's WebSocket needs a libcurl built with WebSockets, which 24.04 does not have.
image=docker.io/library/swift@sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec
lib=$CARGO_TARGET_DIR/release gen=$M0_OUT/gen/swift/m0_core_ffi out=$M0_OUT/swift so=libm0_core_ffi.so
# On a Mac build-ios.sh writes that folder, for a library with `selftest`.
if [ "$(uname)" = Darwin ]; then gen=$out/gen so=libm0_core_ffi.dylib; fi
[ -f "$lib/$so" ] || { echo "swift.sh: no $so: m0cargo build -p m0-core-ffi --release" >&2; exit 2; }

if [ "$1" = client ] || [ "$1" = wake ]; then
  program=m0-$1
  if [ "$1" = client ]; then name=${2:?a name for the container}; shift; else name=m0-wake-$$; fi
  shift
  # With the storage driver vfs every container is a copy of the image, 4 GB. On a busy computer deleting that takes longer than
  # check-b.mjs waits for a client it killed. There the image is a plain folder, which can lie under an overlay instead.
  of=("$image")
  root=$(podman unshare sh -c 'podman image mount "$1" && podman image unmount "$1" >&2' - "$image" 2>/dev/null || true)
  if [ -d "$root/usr/lib/swift" ]; then of=(--rootfs "$root:O"); fi
  exec podman run --rm --init --interactive --name "$name" --network host --security-opt label=disable \
    -v "$M0_OUT:$M0_OUT" "${of[@]}" "$out/build/release/$program" "$@"
fi

# Everything: the floods of HttpTests come after the rest. Beside them, on a busy computer, sign-ins missed their deadlines.
if [ "$*" = test ] && [ -z "${M0_SECRETS:-}" ]; then
  code=0
  "$0" test --skip HttpTests || code=$?
  "$0" test --filter HttpTests || code=$?
  exit "$code"
fi

if [ "$1" = test ] && [ -z "${M0_SECRETS:-}" ]; then
  exec node "$M0/scripts/swift-world.mjs" "$0" "$@"
fi

# The binding, made again when the library is newer, and as a package. Unchanged files keep their times, for Swift's sake.
if [ ! -f "$gen/m0_core_ffi.swift" ] || [ "$lib/$so" -nt "$gen/m0_core_ffi.swift" ]; then
  "$lib/uniffi-bindgen" generate --language swift --no-format --out-dir "$gen" "$lib/$so"
  touch "$gen/m0_core_ffi.swift"
fi
put() { # <file>, from stdin
  mkdir -p "$(dirname "$1")"
  cat >"$1.new"
  if cmp -s "$1.new" "$1"; then rm "$1.new"; else mv "$1.new" "$1"; fi
}
package=$out/binding
put "$package/Sources/m0_core_ffi/m0_core_ffi.swift" <"$gen/m0_core_ffi.swift"
put "$package/Sources/m0_core_ffiFFI/include/m0_core_ffiFFI.h" <"$gen/m0_core_ffiFFI.h"
printf 'module m0_core_ffiFFI {\n  header "m0_core_ffiFFI.h"\n  link "m0_core_ffi"\n  export *\n}\n' |
  put "$package/Sources/m0_core_ffiFFI/include/module.modulemap"
printf '#include "m0_core_ffiFFI.h"\n' | put "$package/Sources/m0_core_ffiFFI/empty.c"
put "$package/Package.swift" <<'P'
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

mkdir -p "$out/home"
command=$1; shift
if [ "$(uname)" = Darwin ]; then
  cd "$M0/ios/DillaClient"
  export M0_BINDING=$package
  exec swift "$command" --scratch-path "$out/build" -Xlinker "-L$lib" "$@"
fi
# Line by line: of a run that hangs one wants to see where.
exec nice -n 19 podman run --rm --init --name "m0-swift-$command-$$" --network host --security-opt label=disable \
  -v "$ROOT:$ROOT:ro" -v "$M0_OUT:$M0_OUT" -w "$M0/ios/DillaClient" -e "HOME=$out/home" -e "ROOT=$ROOT" -e "M0_BINDING=$package" \
  -e M0_SECRETS -e M0_UNFINISHED_SECRETS -e M0_SYNC_SECRETS -e M0_SYNC_PEER -e M0_OUT "$image" \
  stdbuf -oL swift "$command" --scratch-path "$out/build" -Xlinker "-L$lib" -Xlinker -rpath -Xlinker "$lib" "$@"
