#!/usr/bin/env bash
# Checks the phone engine's Android library as it ships (clients/phone-engine/build-android.sh runs it on each stripped
# libphone_engine.so; phone voice plan, section 5, task A1). Fails unless
#   - it exports every Java_livekit_org_webrtc_* that the libwebrtc.a it linked defines, no fewer (LiveKit's
#     livekit.org.webrtc classes in libwebrtc.jar find their natives by these names; cargo applies webrtc-sys's own
#     export link arguments to webrtc-sys alone, so without build-android.sh's the library exports none, and the app dies
#     of an UnsatisfiedLinkError in the first call);
#   - it exports JNI_OnLoad and Java_chat_dilla_engine_NativeInit_initAndroid (src/android.rs);
#   - it exports UniFFI's entry points (the contract version and at least one function of the surface);
#   - it has no testing probe (`voice_factory_probe`, the feature factory-probe), unless --probe asks for a probe build,
#     and never the iPhone's test-host hook `phone_engine_voice_factory_check`;
#   - it is no build with the test hooks: phone-engine's `testing`, dilla-media's `testing` and dilla-call-session's
#     `testing` and `test-hooks` each export a `dilla_testing_build_*` marker, refused here whatever else was asked;
#   - every LOAD segment is aligned to 16 KB or more (Google Play's 16 KB page rule, Android 15+);
#   - its size is within clients/phone-engine/size-budget.json (ENGINE_SIZE_BUDGET overrides the path):
#     `.android["<abi>"].stripped` in bytes, <abi> arm64-v8a or x86_64. A missing file, or one without that number, fails.
#     The size, and its gzip -9 size, are printed.
# The expected JNI count is read from libwebrtc.a, never written here. Only Java_livekit_org_webrtc_* counts:
# libwebrtc.a also defines Java_livekit_J_N_*, jni_zero's multiplexed proxy natives, for a class livekit.J.N that
# libwebrtc.jar does not ship (LiveKit builds without jni_zero's multiplexing), so nothing can call them and they are not
# exported. What jni_zero itself needs is Java: livekit.org.jni_zero, which JNI_OnLoad looks up (the engine's R8 rules).
# Usage: check-engine-so.sh <libphone_engine.so> <libwebrtc.a> [--probe]
# llvm-nm and llvm-readelf: LLVM_BIN's, else the NDK's under ANDROID_HOME (28.2.13676358), else on PATH.
# Exit: 0 passes, 1 a finding, 2 usage or tooling error.
set -uo pipefail

usage() { echo "check-engine-so: usage: check-engine-so.sh <libphone_engine.so> <libwebrtc.a> [--probe]" >&2; exit 2; }
[ "$#" -eq 2 ] || { [ "$#" -eq 3 ] && [ "$3" = --probe ]; } || usage
so=$1
webrtc=$2
probe=${3:-}
for f in "$so" "$webrtc"; do
  [ -f "$f" ] && [ -r "$f" ] || { echo "check-engine-so: $f is not a readable file" >&2; exit 2; }
done

here=$(cd "$(dirname "$0")" && pwd)
llvm=${LLVM_BIN:-}
if [ -z "$llvm" ] && [ -n "${ANDROID_HOME:-}" ]; then
  llvm=$ANDROID_HOME/ndk/28.2.13676358/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin
fi
tool() {
  if [ -n "$llvm" ] && [ -x "$llvm/$1" ]; then echo "$llvm/$1"; return; fi
  command -v "$1" || { echo "check-engine-so: no $1 (set LLVM_BIN or ANDROID_HOME)" >&2; exit 2; }
}
nm=$(tool llvm-nm) || exit 2
readelf=$(tool llvm-readelf) || exit 2

fail=0
finding() { echo "check-engine-so: ${so}: $*" >&2; fail=1; }

# The library's exported (dynamic, defined) symbols, and the JNI names libwebrtc.a defines.
# A name's version (`@@JNI_WEBRTC`, the version script build-android.sh links with) is not part of the name.
exported=$("$nm" -D --defined-only --format=just-symbols "$so") || { echo "check-engine-so: llvm-nm failed on $so" >&2; exit 2; }
exported=$(sed 's/@.*//' <<<"$exported")
wanted=$("$nm" --defined-only --format=just-symbols "$webrtc" 2>/dev/null | grep -E '^Java_livekit_org_webrtc_' | sort -u)
[ -n "$wanted" ] || { echo "check-engine-so: $webrtc defines no Java_livekit_org_webrtc_* (not LiveKit's Android libwebrtc?)" >&2; exit 2; }
want=$(grep -c . <<<"$wanted")
have=$(grep -E '^Java_livekit_org_webrtc_' <<<"$exported" | sort -u | comm -12 - <(echo "$wanted") | grep -c .)
[ "$have" -eq "$want" ] || finding "exports $have of libwebrtc.a's $want Java_livekit_org_webrtc_* symbols"

for sym in JNI_OnLoad Java_chat_dilla_engine_NativeInit_initAndroid ffi_phone_engine_uniffi_contract_version; do
  grep -qx -- "$sym" <<<"$exported" || finding "does not export $sym"
done
grep -qE '^uniffi_phone_engine_fn_' <<<"$exported" || finding "exports no UniFFI function (uniffi_phone_engine_fn_*)"
grep -qE '^dilla_testing_build_' <<<"$exported" &&
  finding "is a build with test hooks: it exports $(grep -E '^dilla_testing_build_' <<<"$exported" | paste -sd, -)"
# The iPhone's test-host check is for Apple's static library alone; a shipped Android library exports no such hook.
grep -qx 'phone_engine_voice_factory_check' <<<"$exported" && finding "exports phone_engine_voice_factory_check (the iPhone's test-host hook)"
if grep -q 'voice_factory_probe' <<<"$exported"; then
  [ "$probe" = --probe ] || finding "carries the testing probe voice_factory_probe (the feature factory-probe is compiled in)"
elif [ "$probe" = --probe ]; then
  finding "has no voice_factory_probe, and --probe asked for a probe build"
fi

# 16 KB pages: each LOAD's alignment (the last column of llvm-readelf -lW) is a power of two of at least 0x4000.
loads=$("$readelf" -lW "$so" | awk '$1 == "LOAD" { print $NF }')
[ -n "$loads" ] || { echo "check-engine-so: no LOAD segment in $so" >&2; exit 2; }
while read -r align; do
  [ $((align)) -ge 16384 ] || finding "a LOAD segment is aligned to $align, under 16 KB"
done <<<"$loads"

machine=$("$readelf" -hW "$so" | awk -F: '$1 ~ /Machine/ { gsub(/^ +/, "", $2); print $2 }')
case "$machine" in
  AArch64) abi=arm64-v8a ;;
  *X86-64*) abi=x86_64 ;;
  *) abi=unknown ;;
esac
size=$(stat -c %s "$so") && [[ $size =~ ^[0-9]+$ ]] || { echo "check-engine-so: cannot read the size of $so" >&2; exit 2; }
gz=$(gzip -9 -c "$so" | wc -c)
echo "check-engine-so: $abi: $size bytes stripped, $gz bytes gzip -9; $have Java_livekit_org_webrtc_* exported of $want"
budget_file=${ENGINE_SIZE_BUDGET:-$here/../clients/phone-engine/size-budget.json}
if [ -f "$budget_file" ]; then
  command -v jq >/dev/null 2>&1 || { echo "check-engine-so: jq is not installed (reads size-budget.json)" >&2; exit 2; }
  # Only plain digits can be compared: bash reads 1000.0 or 1E+30 (as jq prints them) as an error, which an `elif`
  # takes for "not over". -s reads every document of the file, and only a file of one counts.
  budget=$(jq -rs --arg abi "$abi" 'if length == 1 then .[0].android[$abi].stripped | numbers else empty end' "$budget_file") ||
    { echo "check-engine-so: $budget_file does not parse" >&2; exit 2; }
  if ! [[ $budget =~ ^[1-9][0-9]{0,17}$ ]]; then
    finding "size-budget.json has no android[\"$abi\"].stripped (a whole number of bytes in plain digits, in one JSON document)"
  elif [ "$size" -gt "$budget" ]; then
    finding "is $size bytes, over the budget of $budget (raising it is a reviewed change)"
  fi
else
  finding "no size budget: $budget_file is missing"
fi

[ "$fail" -eq 0 ] && echo "check-engine-so: $so passes"
exit "$fail"
