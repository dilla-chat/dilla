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
# m0cargo test -p m0-peer -- --nocapture   (--locked goes in before any second --)
m0cargo() { m0_sub=$1; shift; (cd "$ROOT" && cargo "$m0_sub" --manifest-path "$M0/Cargo.toml" --locked "$@"); }
# The same for whatever links LiveKit's library: never without it, or the build script downloads one unchecked.
m0calls() { [ -d "$LK_CUSTOM_WEBRTC/lib" ] || { echo "no WebRTC library at $LK_CUSTOM_WEBRTC" >&2; return 1; }; m0cargo "$@"; }
m0gradle() { "$M0/android/gradlew" -p "$M0/android" --project-cache-dir "$M0_OUT/gradle/cache" "$@"; }
