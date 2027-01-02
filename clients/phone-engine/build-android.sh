#!/usr/bin/env bash
# Builds the phone engine for Android and writes what clients/android's :engine module takes:
#   $PHONE_ENGINE_OUT/jniLibs/<abi>/libphone_engine.so    arm64-v8a (phones) and x86_64 (the emulator)
#   $PHONE_ENGINE_OUT/kotlin/chat/dilla/engine/*.kt        the Kotlin glue, generated from the library
# Release code built for size with LTO (the profile `phone-lto` of Cargo.toml), API level 28, with the NDK's clang as in M0's
# env-android.sh. The library alone (`cargo rustc --crate-type cdylib`): where the crate types include lib or staticlib
# (Cargo.toml), rustc applies no LTO. The glue comes from a `phone` build without LTO, whose UniFFI metadata stands as written.
# With voice (the `voice` feature, phone voice plan section 5, task A1): libwebrtc is LiveKit's prebuilt Android one,
# fetched and checked against its SHA-256 by scripts/fetch-libwebrtc.sh into $CARGO_TARGET_DIR/libwebrtc/ (each later
# build checks the unpacked folder against the list it wrote then) and linked through
# LK_CUSTOM_WEBRTC (webrtc-sys downloads nothing). cargo applies webrtc-sys's own JNI link arguments to webrtc-sys alone,
# so the final link here exports the Java_livekit_org_webrtc_* natives that libwebrtc.a defines (an @rsp of --undefined and
# --export-dynamic-symbol, and a version script naming them). LiveKit's Java classes, libwebrtc.jar, go to
# $PHONE_ENGINE_OUT/libs/ for :engine. scripts/check-engine-features.sh refuses every test feature before the
# compile, and scripts/check-engine-so.sh checks each stripped library (its size against size-budget.json too).
# PHONE_ENGINE_PROBE=1 adds the testing probe (the feature factory-probe: the app's FactoryOnThePhone test); never for a
# library that ships, so give it a PHONE_ENGINE_OUT of its own (check-engine-so.sh fails a shipped library that has it).
# Usage: build-android.sh [arm64|x86_64]...    (no argument: both)
# Needs ANDROID_HOME with NDK 28.2.13676358, and the Rust targets aarch64-linux-android and x86_64-linux-android.
# PHONE_ENGINE_OUT defaults to ~/.cache/dg/target-phone-app/android, CARGO_TARGET_DIR to ~/.cache/dg/target-phone-app.
# At most two compile jobs (CARGO_BUILD_JOBS overrides it), at the lowest priority. The generated Kotlin is compiled at the
# end (:engine:compileDebugKotlin, with a JDK of 17 to 24). Exit: 0 built, 2 usage, else the failing step's.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
out=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/android}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/dg/target-phone-app}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
ndk=$ANDROID_HOME/ndk/28.2.13676358
bin=$ndk/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin
[ -d "$bin" ] || { echo "build-android.sh: no NDK 28.2.13676358 under $ANDROID_HOME/ndk" >&2; exit 2; }

features=voice
check_probe=()
if [ "${PHONE_ENGINE_PROBE:-}" = 1 ]; then features=voice,factory-probe; check_probe=(--probe); fi
# webrtc-sys finds the NDK's tools through ANDROID_NDK_HOME.
export ANDROID_NDK_HOME=$ndk
webrtc_root=$CARGO_TARGET_DIR/libwebrtc
mkdir -p "$webrtc_root" "$out/libs"
rm -f "$out/libs/libwebrtc.jar"

abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=(arm64 x86_64)
for abi in "${abis[@]}"; do
  case "$abi" in
    arm64) cpu=aarch64; dir=arm64-v8a; archive=android-arm64-release ;;
    x86_64) cpu=x86_64; dir=x86_64; archive=android-x64-release ;;
    *) echo "usage: build-android.sh [arm64|x86_64]..." >&2; exit 2 ;;
  esac
  target=$cpu-linux-android
  clang=$bin/${target}28-clang
  [ -x "$clang" ] || { echo "build-android.sh: no NDK compiler at $clang" >&2; exit 2; }
  var=${target//-/_}
  upper=$(echo "$var" | tr '[:lower:]' '[:upper:]')
  # The reviewed libwebrtc: fetched and its archive checked against the pinned SHA-256, then kept (a folder of the build's
  # own, under CARGO_TARGET_DIR) with a list of what it unpacked to (scripts/tree-manifest.sh: every entry, symlinks and
  # empty folders too, and every file's SHA-256). A kept folder is used again only while it still matches that list; one
  # without its list, or that changed, is fetched anew.
  webrtc=$webrtc_root/$archive
  sums=$webrtc_root/$archive.sha256
  if [ -d "$webrtc" ] && ! { [ -f "$sums" ] && bash "$here/../../scripts/tree-manifest.sh" "$webrtc" | cmp -s - "$sums"; }; then
    echo "build-android.sh: $webrtc is not as it was fetched: fetching it again" >&2
    rm -rf "$webrtc" "$sums"
  fi
  if [ ! -d "$webrtc" ]; then
    rm -f "$sums"
    bash "$here/../../scripts/fetch-libwebrtc.sh" "$target" "$webrtc_root" >/dev/null
    bash "$here/../../scripts/tree-manifest.sh" "$webrtc" > "$sums.part" && mv "$sums.part" "$sums"
  fi
  [ -f "$webrtc/lib/libwebrtc.a" ] && [ -f "$webrtc/libwebrtc.jar" ] || { echo "build-android.sh: no libwebrtc in $webrtc" >&2; exit 1; }
  # No test code in what ships (dilla-client can carry no marker for check-engine-so.sh to find); the probe build may
  # have the probe, and that alone.
  bash "$here/../../scripts/check-engine-features.sh" "$here/Cargo.toml" "$features" "$target" "${check_probe[@]}"
  # The natives libwebrtc.jar's classes call, as libwebrtc.a defines them: kept and exported at the final link.
  jni=$CARGO_TARGET_DIR/jni-$target
  mkdir -p "$jni"
  "$bin/llvm-nm" --defined-only --format=just-symbols "$webrtc/lib/libwebrtc.a" 2>/dev/null \
    | grep -E '^Java_livekit_org_webrtc_' | sort -u > "$jni/symbols.txt"
  [ -s "$jni/symbols.txt" ] || { echo "build-android.sh: $webrtc/lib/libwebrtc.a defines no Java_livekit_org_webrtc_*" >&2; exit 1; }
  sed 's/.*/-Wl,--undefined=&\n-Wl,--export-dynamic-symbol=&/' "$jni/symbols.txt" > "$jni/link.rsp"
  { printf 'JNI_WEBRTC {\n\tglobal: '; paste -sd';' "$jni/symbols.txt" | sed 's/;/; /g'; printf '; \n};\n'; } > "$jni/webrtc_jni.map"
  # The cc crate (SQLite, aws-lc, webrtc-sys's C++) and the linker take the NDK's clang for this target only.
  ndk_env=("CC_$var=$clang" "CXX_$var=$clang++" "AR_$var=$bin/llvm-ar" "CXXSTDLIB_$var=c++_static"
    "CARGO_TARGET_${upper}_LINKER=$clang" "LK_CUSTOM_WEBRTC=$webrtc")
  env "${ndk_env[@]}" nice -n 19 cargo rustc --manifest-path "$here/Cargo.toml" --locked --profile phone-lto --lib \
    --target "$target" --crate-type cdylib --features "$features" \
    -- -C "link-arg=@$jni/link.rsp" -C "link-arg=-Wl,--version-script=$jni/webrtc_jni.map"
  mkdir -p "$out/jniLibs/$dir"
  "$bin/llvm-strip" --strip-unneeded -o "$out/jniLibs/$dir/libphone_engine.so" \
    "$CARGO_TARGET_DIR/$target/phone-lto/libphone_engine.so"
  LLVM_BIN=$bin bash "$here/../../scripts/check-engine-so.sh" "$out/jniLibs/$dir/libphone_engine.so" \
    "$webrtc/lib/libwebrtc.a" "${check_probe[@]}"
  # One jar for every ABI: the archives carry the same classes.
  if [ -f "$out/libs/libwebrtc.jar" ]; then
    cmp -s "$webrtc/libwebrtc.jar" "$out/libs/libwebrtc.jar" || { echo "build-android.sh: $archive's libwebrtc.jar differs from the other ABI's" >&2; exit 1; }
  else
    cp "$webrtc/libwebrtc.jar" "$out/libs/libwebrtc.jar"
  fi
  if [ -z "${built:-}" ]; then
    # The glue's library, from the first target: the plain `phone` build, without LTO.
    env "${ndk_env[@]}" nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --profile phone --lib --target "$target" \
      --features "$features"
    built=$CARGO_TARGET_DIR/$target/phone/libphone_engine.so
  fi
done

# The glue comes from the library's own metadata (the unstripped one, without LTO), the same for every ABI. The generator runs
# on this computer.
nice -n 19 cargo build --manifest-path "$here/Cargo.toml" --locked --release -p phone-engine-bindgen
# One file, written anew each time.
(cd "$here" && "$CARGO_TARGET_DIR/release/phone-engine-bindgen" generate --library "$built" --language kotlin \
  --out-dir "$out/kotlin" --no-format)
# The glue must compile: a name of the surface that shadows a type of Kotlin's (a variant `List` inside a sealed class) is
# caught here, never in an app. A JDK Gradle runs on: PHONE_ENGINE_JDK, else ~/.local/jdk/jdk-21.0.13+9 where it is, else
# JAVA_HOME. Gradle's output goes to SHELL_OUT, by default beside the library's build.
jdk=${PHONE_ENGINE_JDK:-}
[ -n "$jdk" ] || { [ -x "$HOME/.local/jdk/jdk-21.0.13+9/bin/java" ] && jdk=$HOME/.local/jdk/jdk-21.0.13+9; } || true
jdk=${jdk:-${JAVA_HOME:-}}
[ -x "$jdk/bin/java" ] || { echo "build-android.sh: no JDK for the glue's compile check (set PHONE_ENGINE_JDK or JAVA_HOME)" >&2; exit 2; }
(cd "$here/../android" && JAVA_HOME="$jdk" PHONE_ENGINE_OUT="$out" SHELL_OUT="${SHELL_OUT:-$CARGO_TARGET_DIR/android-check}" \
  nice -n 19 ./gradlew -q :engine:compileDebugKotlin)

for so in "$out"/jniLibs/*/libphone_engine.so; do
  echo "$(stat -c %s "$so") bytes, $(gzip -9 -c "$so" | wc -c) gzip -9  ${so#"$out/"}"
done
