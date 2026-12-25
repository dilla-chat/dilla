# Sourced after env.sh, never run: . $M0/scripts/env-android.sh <aarch64|x86_64>
# Points cargo and the cc crate at the NDK's clang for one Android target, at API level 28 (Android 9, decision 12).
# Works in bash and zsh.
case "${1-}" in
  aarch64) m0_abi=arm64 ;;
  x86_64) m0_abi=x64 ;;
  *) echo "usage: . env-android.sh <aarch64|x86_64>" >&2; return 1 ;;
esac
: "${ANDROID_HOME:?source env.sh first}" "${M0_OUT:?source env.sh first}"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/28.2.13676358"
m0_bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin"
m0_clang="$m0_bin/$1-linux-android28-clang"
[ -x "$m0_clang" ] || { echo "no NDK compiler at $m0_clang" >&2; return 1; }
m0_target="$1_linux_android"
export "CC_$m0_target=$m0_clang" "CXX_$m0_target=$m0_clang++" "AR_$m0_target=$m0_bin/llvm-ar"
export "CXXSTDLIB_$m0_target=c++_static"
export "CARGO_TARGET_$(echo "$m0_target" | tr '[:lower:]' '[:upper:]')_LINKER=$m0_clang"
export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/android-$m0_abi-release"
unset m0_abi m0_bin m0_clang m0_target
