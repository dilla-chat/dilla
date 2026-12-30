#!/usr/bin/env bash
# Builds the phone engine for Android and writes what clients/android's :engine module takes:
#   $PHONE_ENGINE_OUT/jniLibs/<abi>/libphone_engine.so    arm64-v8a (phones) and x86_64 (the emulator)
#   $PHONE_ENGINE_OUT/kotlin/chat/dilla/engine/*.kt        the Kotlin glue, generated from the library
# Release code built for size with LTO (the profile `phone-lto` of Cargo.toml), API level 28, with the NDK's clang as in M0's
# env-android.sh. The library alone (`cargo rustc --crate-type cdylib`): where the crate types include lib or staticlib
# (Cargo.toml), rustc applies no LTO. The glue comes from a `phone` build without LTO, whose UniFFI metadata stands as written.
# Usage: build-android.sh [arm64|x86_64]...    (no argument: both)
# Needs ANDROID_HOME with NDK 28.2.13676358, and the Rust targets aarch64-linux-android and x86_64-linux-android.
# PHONE_ENGINE_OUT defaults to ~/.cache/dg/target-phone-app/android, CARGO_TARGET_DIR to ~/.cache/dg/target-phone-app.
# At most two compile jobs (CARGO_BUILD_JOBS overrides it), at the lowest priority. Exit: 0 built, 2 usage, else the failing step's.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
out=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/android}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/dg/target-phone-app}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
ndk=$ANDROID_HOME/ndk/28.2.13676358
bin=$ndk/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin
[ -d "$bin" ] || { echo "build-android.sh: no NDK 28.2.13676358 under $ANDROID_HOME/ndk" >&2; exit 2; }

abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=(arm64 x86_64)
for abi in "${abis[@]}"; do
  case "$abi" in
    arm64) cpu=aarch64; dir=arm64-v8a ;;
    x86_64) cpu=x86_64; dir=x86_64 ;;
    *) echo "usage: build-android.sh [arm64|x86_64]..." >&2; exit 2 ;;
  esac
  target=$cpu-linux-android
  clang=$bin/${target}28-clang
  [ -x "$clang" ] || { echo "build-android.sh: no NDK compiler at $clang" >&2; exit 2; }
  var=${target//-/_}
  upper=$(echo "$var" | tr '[:lower:]' '[:upper:]')
  # The cc crate (SQLite, aws-lc) and the linker take the NDK's clang for this target only.
  ndk_env=("CC_$var=$clang" "CXX_$var=$clang++" "AR_$var=$bin/llvm-ar" "CXXSTDLIB_$var=c++_static"
    "CARGO_TARGET_${upper}_LINKER=$clang")
  env "${ndk_env[@]}" nice -n 19 cargo rustc --manifest-path "$here/Cargo.toml" --locked --profile phone-lto --lib \
    --target "$target" --crate-type cdylib
  mkdir -p "$out/jniLibs/$dir"
  "$bin/llvm-strip" --strip-unneeded -o "$out/jniLibs/$dir/libphone_engine.so" \
    "$CARGO_TARGET_DIR/$target/phone-lto/libphone_engine.so"
  if [ -z "${built:-}" ]; then
    # The glue's library, from the first target: the plain `phone` build, without LTO.
    env "${ndk_env[@]}" nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --profile phone --lib --target "$target"
    built=$CARGO_TARGET_DIR/$target/phone/libphone_engine.so
  fi
done

# The glue comes from the library's own metadata (the unstripped one, without LTO), the same for every ABI. The generator runs
# on this computer.
nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --release -p phone-engine-bindgen
# One file, written anew each time.
(cd "$here" && "$CARGO_TARGET_DIR/release/phone-engine-bindgen" generate --library "$built" --language kotlin \
  --out-dir "$out/kotlin" --no-format)
for so in "$out"/jniLibs/*/libphone_engine.so; do
  echo "$(stat -c %s "$so") bytes  ${so#"$out/"}"
done
