# Sourced, never run. Works in bash and zsh, on Linux and macOS.
# ROOT is the clone this file lies in. M0_OUT, where everything heavy goes, is the caller's, or else a folder of its own.
ROOT=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE:-$0}")/../../.." && pwd) || return 1
[ -f "$ROOT/experiments/mobile-m0/scripts/env.sh" ] || { echo "env.sh: name it with its folder: . <clone>/experiments/mobile-m0/scripts/env.sh" >&2; return 1; }
if [ "$(uname)" = Linux ]; then
  : "${M0_OUT:=$HOME/.cache/dg/target-mobile-m0}"
  export JAVA_HOME="$HOME/.local/jdk/jdk-21.0.13+9" ANDROID_HOME="$HOME/Android/Sdk"
  export ANDROID_USER_HOME="$M0_OUT/android-home" ANDROID_EMULATOR_HOME="$M0_OUT/android-home" ANDROID_AVD_HOME="$M0_OUT/avd"
  export GRADLE_USER_HOME="$M0_OUT/gradle-home" # Not ~/.gradle: Gradle deletes there what is unused for 30 days.
  export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/linux-x64-release"
else
  : "${M0_OUT:=$ROOT/experiments/mobile-m0/target}"
  export PATH="$M0_OUT/tools/go/bin:$M0_OUT/tools/node/bin:$(dirname "$(cd "$ROOT" && rustup which cargo)"):$PATH"
  export GOMODCACHE="$M0_OUT/go-mod"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/mac-arm64-release"
fi
export ROOT M0_OUT TMPDIR="$M0_OUT/tmp"
export M0="$ROOT/experiments/mobile-m0"
export CARGO_TARGET_DIR="$M0_OUT/cargo" CARGO_BUILD_JOBS=4 GOCACHE="$M0_OUT/go-build"
export DILLA_TESTHOST="$M0_OUT/bin/dilla-testhost"
export DILLA_CORE_WASI="$CARGO_TARGET_DIR/wasm32-wasip1/release/dilla_core_wasi.wasm"
mkdir -p "$M0_OUT/bin" "$M0_OUT/shots" && mkdir -p -m 0700 "$M0_OUT/state" "$TMPDIR"
# LiveKit's build script downloads its library unchecked when LK_CUSTOM_WEBRTC names none, and a crate's own build script
# runs too late to stop that. So nothing that may link it builds without a folder whose record matches the pins in
# fetch-webrtc.sh. A plain cargo goes round this.
m0webrtc() {
  case "${LK_CUSTOM_WEBRTC:-}" in
    '') echo "LK_CUSTOM_WEBRTC is not set: source env.sh, for a phone env-android.sh too" >&2; return 1 ;;
    /*) "$M0/scripts/fetch-webrtc.sh" --check "$LK_CUSTOM_WEBRTC" ;;
    *) echo "LK_CUSTOM_WEBRTC is no absolute path: $LK_CUSTOM_WEBRTC" >&2; return 1 ;;
  esac
}
# The crates and features that do not reach the library. webrtc.test.mjs asks cargo tree whether that still holds.
m0_free_crates='m0-core-ffi m0-peer m0-rounds m0-seed uniffi-bindgen'
m0_free_features='panic-test selftest'
# m0_listed <list> <words, split by commas or spaces>: every word is in the list, and there is one.
m0_listed() {
  m0_rest="$2,"; m0_found=1
  while [ -n "$m0_rest" ]; do
    m0_word=${m0_rest%%[, ]*}; m0_rest=${m0_rest#*[, ]}
    [ -n "$m0_word" ] || continue
    case " $1 " in *" $m0_word "*) m0_found=0 ;; *) return 1 ;; esac
  done
  return $m0_found
}
# Whether a cargo command surely builds nothing that links the library: it compiles nothing, or it names only the crates and
# features above. Whatever this does not understand counts as linking it.
m0_free() {
  case "${1:-}" in
    metadata|tree|fmt|version|--version|-V) return 0 ;;
    build|b|check|c|clippy|test|t|run|r|bench|rustc|doc|d) shift ;;
    *) return 1 ;;
  esac
  m0_named=1
  while [ $# -gt 0 ]; do
    case "$1" in
      --) break ;;
      --workspace|--all|--all-features|--config|--config=*) return 1 ;;
      -p|--package) m0_listed "$m0_free_crates" "${2:-}" || return 1; m0_named=0; shift ;;
      --package=*) m0_listed "$m0_free_crates" "${1#*=}" || return 1; m0_named=0 ;;
      -F|--features) m0_listed "$m0_free_features" "${2:-}" || return 1; shift ;;
      --features=*) m0_listed "$m0_free_features" "${1#*=}" || return 1 ;;
      -[!-]*[pF]*|-[pF]*) return 1 ;; # -pNAME, -qp NAME: write -p NAME
    esac
    shift
  done
  return $m0_named
}
# m0cargo test -p m0-peer -- --nocapture   (--locked goes in before any second --)
m0cargo() {
  m0_free "$@" || m0webrtc || return 1
  m0_sub=$1; shift; (cd "$ROOT" && cargo "$m0_sub" --manifest-path "$M0/Cargo.toml" --locked "$@")
}
# The same, and never without the library: for whatever links it.
m0calls() { m0webrtc && m0cargo "$@"; }
m0gradle() { "$M0/android/gradlew" -p "$M0/android" --project-cache-dir "$M0_OUT/gradle/cache" "-Pkotlin.project.persistent.dir=$M0_OUT/gradle/kotlin" "$@"; }
