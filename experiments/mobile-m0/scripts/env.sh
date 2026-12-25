# Sourced, never run. Works in bash and zsh, on Linux and macOS.
if [ "$(uname)" = Linux ]; then
  export ROOT=/home/thim/.cache/dg/mobile-m0
  export M0_OUT=/home/thim/Repositories/dilla/.claude/worktrees/signal-design/target/mobile-m0
  export TMPDIR=/home/thim/.cache/dg
  export JAVA_HOME="/home/thim/.local/jdk/jdk-21.0.13+9" ANDROID_HOME=/home/thim/Android/Sdk
  export ANDROID_USER_HOME="$M0_OUT/android-home" ANDROID_EMULATOR_HOME="$M0_OUT/android-home" ANDROID_AVD_HOME="$M0_OUT/avd"
  export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/linux-x64-release"
else
  : "${ROOT:?set ROOT to the clone that holds feat/mobile-m0}"
  export ROOT M0_OUT="$ROOT/experiments/mobile-m0/target"
  export PATH="$M0_OUT/tools/go/bin:$M0_OUT/tools/node/bin:$(dirname "$(cd "$ROOT" && rustup which cargo)"):$PATH"
  export GOMODCACHE="$M0_OUT/go-mod"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/mac-arm64-release"
fi
export M0="$ROOT/experiments/mobile-m0"
export CARGO_TARGET_DIR="$M0_OUT/cargo" CARGO_BUILD_JOBS=4 GOCACHE="$M0_OUT/go-build"
export DILLA_TESTHOST="$M0_OUT/bin/dilla-testhost"
export DILLA_CORE_WASI="$CARGO_TARGET_DIR/wasm32-wasip1/release/dilla_core_wasi.wasm"
mkdir -p "$M0_OUT/bin" "$M0_OUT/shots" && mkdir -p -m 0700 "$M0_OUT/state"
# LiveKit's build script downloads its library unchecked when LK_CUSTOM_WEBRTC names none, and a crate's own build script
# runs too late to stop that. So whatever links it (m0-calls-ffi, dilla-media, m0-peer's feature "calls") builds only with a
# folder that fetch-webrtc.sh made: ORIGIN in it says where its library came from.
m0webrtc() {
  m0_lib=${LK_CUSTOM_WEBRTC:-}
  case "$m0_lib" in
    '') echo "LK_CUSTOM_WEBRTC is not set: source env.sh, for a phone env-android.sh too" >&2; return 1 ;;
    /*) ;;
    *) echo "LK_CUSTOM_WEBRTC is no absolute path: $m0_lib" >&2; return 1 ;;
  esac
  [ -f "$m0_lib/lib/libwebrtc.a" ] || { echo "no WebRTC library at $m0_lib: scripts/fetch-webrtc.sh" >&2; return 1; }
  grep -Eq '^origin: (fetched|copied, unchecked)$' "$m0_lib/ORIGIN" 2>/dev/null ||
    { echo "no record of where $m0_lib came from (ORIGIN): fetch it again with scripts/fetch-webrtc.sh" >&2; return 1; }
}
# m0cargo test -p m0-peer -- --nocapture   (--locked goes in before any second --)
m0cargo() {
  case " $* " in *calls*|*dilla-media*) m0webrtc || return 1 ;; esac
  m0_sub=$1; shift; (cd "$ROOT" && cargo "$m0_sub" --manifest-path "$M0/Cargo.toml" --locked "$@")
}
# The same for whatever links LiveKit's library, whatever its arguments say.
m0calls() { m0webrtc && m0cargo "$@"; }
m0gradle() { "$M0/android/gradlew" -p "$M0/android" --project-cache-dir "$M0_OUT/gradle/cache" "$@"; }
