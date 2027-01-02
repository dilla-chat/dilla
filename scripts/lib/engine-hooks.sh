# What no phone engine that ships may export. Sourced by check-engine-so.sh and check-android-apk.sh, which both define `finding`.
# llvm_tool <name>: LLVM_BIN's, else the NDK's under ANDROID_HOME (28.2.13676358), else on PATH; fails with none.
llvm_tool() {
  local llvm=${LLVM_BIN:-}
  if [ -z "$llvm" ] && [ -n "${ANDROID_HOME:-}" ]; then
    llvm=$ANDROID_HOME/ndk/28.2.13676358/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin
  fi
  if [ -n "$llvm" ] && [ -x "$llvm/$1" ]; then echo "$llvm/$1"; return; fi
  command -v "$1"
}

# refuse_hooks <what> <exported names> [--probe]: the test hooks and the testing probe among a library's exported names.
# <what> stands before each finding; --probe asks for a probe build instead.
refuse_hooks() {
  local what=$1 exported=$2 probe=${3:-}
  grep -qE '^dilla_testing_build_' <<<"$exported" &&
    finding "${what}is a build with test hooks: it exports $(grep -E '^dilla_testing_build_' <<<"$exported" | paste -sd, -)"
  # The iPhone's test-host check is for Apple's static library alone; a shipped Android library exports no such hook.
  grep -qx 'phone_engine_voice_factory_check' <<<"$exported" && finding "${what}exports phone_engine_voice_factory_check (the iPhone's test-host hook)"
  if grep -q 'voice_factory_probe' <<<"$exported"; then
    [ "$probe" = --probe ] || finding "${what}carries the testing probe voice_factory_probe (the feature factory-probe is compiled in)"
  elif [ "$probe" = --probe ]; then
    finding "${what}has no voice_factory_probe, and --probe asked for a probe build"
  fi
}
