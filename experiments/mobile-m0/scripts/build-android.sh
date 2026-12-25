#!/usr/bin/env bash
# Builds one library of the spikes for one Android processor, release code always, and puts it where the app takes it from:
#   $M0_OUT/gradle/core/jniLibs/<library>/<abi>/lib<library>.so   stripped
#   $M0_OUT/gen/kotlin/<library>/                                 its Kotlin, made from the unstripped library
# Then: m0gradle :spike:assembleMeasure [-Pm0.lib=m0_calls_ffi]
# m0-core-ffi is built with `selftest`: the app measures the store and makes a group with one library.
# Usage: build-android.sh <aarch64|x86_64> [m0-core-ffi|m0-calls-ffi]
# Exit: 0 built, 2 usage, else what the failing step answered.
set -euo pipefail
usage() { echo "usage: build-android.sh <aarch64|x86_64> [m0-core-ffi|m0-calls-ffi]" >&2; exit 2; }
[ $# -ge 1 ] && [ $# -le 2 ] || usage
case "$1" in aarch64) abi=arm64-v8a ;; x86_64) abi=x86_64 ;; *) usage ;; esac
crate=${2:-m0-core-ffi}
case "$crate" in m0-core-ffi) features=(--features selftest) ;; m0-calls-ffi) features=() ;; *) usage ;; esac
arch=$1
here=$(cd "$(dirname "$0")" && pwd)
. "$here/env.sh"
. "$here/env-android.sh" "$arch"

lib=${crate//-/_}
m0cargo build --release -p "$crate" ${features[@]+"${features[@]}"} --target "$arch-linux-android"
built="$CARGO_TARGET_DIR/$arch-linux-android/release/lib$lib.so"
m0cargo run --release -p uniffi-bindgen -- generate --language kotlin --no-format --out-dir "$M0_OUT/gen/kotlin/$lib" "$built"

out="$M0_OUT/gradle/core/jniLibs/$lib/$abi"
mkdir -p "$out"
"$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-strip --strip-unneeded -o "$out/lib$lib.so" "$built"
echo "lib$lib.so $abi: $(wc -c <"$built") bytes as built, $(wc -c <"$out/lib$lib.so") stripped"
