#!/usr/bin/env bash
# Checks an Android APK of the app as R8 made it (phone voice plan, A1/A2; the mobile android job and android-release.yml).
# Fails unless
#   - lib/ holds exactly the ABI folders named (the release: arm64-v8a alone; JNA's libjnidispatch.so and the other
#     libraries must not leave a folder of another ABI), each with the engine's libphone_engine.so;
#   - every lib/**.so is stored uncompressed (the phone maps it from the APK, as Play lays it out) and zipalign -P 16 finds
#     them 16 KB aligned;
#   - each ABI folder holds JNA's libjnidispatch.so;
#   - R8 kept, under their own names, the classes native code and JNA reach by name: livekit.org.webrtc.PeerConnectionFactory,
#     livekit.org.jni_zero.JniZero (what webrtc::InitAndroid looks up in JNI_OnLoad), chat.dilla.engine.UniffiLib (the
#     glue's JNA library), chat.dilla.engine.NativeInit (its native method is bound by name) and com.sun.jna.Native
#     (libjnidispatch.so binds to it by name);
#   - it kept the method names bound by name too: NativeInit.initAndroid, and every uniffi_phone_engine_fn_* of UniffiLib
#     that the generated Kotlin declares ($PHONE_ENGINE_OUT/kotlin, as build-android.sh writes it), for JNA's direct
#     mapping finds each in the library under the method's own name;
#   - the release APK (the ABI arm64-v8a alone) is within `.android["arm64-v8a"].apk` bytes of
#     clients/phone-engine/size-budget.json (ENGINE_SIZE_BUDGET overrides the path). A missing file, or one without that
#     number, fails. Other ABI sets (CI's x86_64 build, which is not released) have no APK budget.
# Usage: check-android-apk.sh <apk> <abi>...
#   - each ABI's libphone_engine.so, as it is in the APK, exports no test hook and no testing probe (scripts/lib/engine-hooks.sh): a
#     release built on somebody's own machine is held to what build-android.sh holds its libraries to;
# dexdump and zipalign: DEXDUMP and ZIPALIGN, else ANDROID_HOME's build-tools 35.0.0. llvm-nm: LLVM_BIN's, else the NDK's under
# ANDROID_HOME, else on PATH. unzip, zipinfo and jq on PATH.
# Exit: 0 passes, 1 a finding, 2 usage or tooling error.
set -uo pipefail

[ "$#" -ge 2 ] || { echo "check-android-apk: usage: check-android-apk.sh <apk> <abi>..." >&2; exit 2; }
apk=$1
shift
[ -f "$apk" ] && [ -r "$apk" ] || { echo "check-android-apk: $apk is not a readable file" >&2; exit 2; }
tools=${ANDROID_HOME:+$ANDROID_HOME/build-tools/35.0.0}
dexdump=${DEXDUMP:-$tools/dexdump}
zipalign=${ZIPALIGN:-$tools/zipalign}
for t in "$dexdump" "$zipalign"; do [ -x "$t" ] || { echo "check-android-apk: no $t (set ANDROID_HOME, or DEXDUMP and ZIPALIGN)" >&2; exit 2; }; done
command -v zipinfo >/dev/null 2>&1 || { echo "check-android-apk: zipinfo is not installed" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib/engine-hooks.sh
. "$here/lib/engine-hooks.sh"
nm=$(llvm_tool llvm-nm) || { echo "check-android-apk: no llvm-nm (set LLVM_BIN or ANDROID_HOME)" >&2; exit 2; }
command -v unzip >/dev/null 2>&1 || { echo "check-android-apk: unzip is not installed" >&2; exit 2; }
work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
fail=0
finding() { echo "check-android-apk: ${apk}: $*" >&2; fail=1; }

listing=$(zipinfo "$apk") || { echo "check-android-apk: zipinfo failed on $apk" >&2; exit 2; }
# zipinfo's columns: permissions, version, os, size, type, method, date, time, name.
# A `/` inside a bracket expression is escaped: BSD awk (macOS) otherwise ends the regex there.
libs=$(awk '$NF ~ /^lib\/[^\/]+\/[^\/]+$/ { print $6, $NF }' <<<"$listing")
have=$(awk '{ split($2, p, "/"); print p[2] }' <<<"$libs" | sort -u | paste -sd' ' -)
want=$(printf '%s\n' "$@" | sort -u | paste -sd' ' -)
[ "$have" = "$want" ] || finding "lib/ holds ABI folders [$have], not [$want]"
for abi in "$@"; do
  for lib in libphone_engine.so libjnidispatch.so; do
    grep -qx "[a-zA-Z]* lib/$abi/$lib" <<<"$libs" || finding "has no lib/$abi/$lib"
  done
  if grep -qx "[a-zA-Z]* lib/$abi/libphone_engine.so" <<<"$libs"; then
    unzip -p "$apk" "lib/$abi/libphone_engine.so" >"$work/$abi.so" || { echo "check-android-apk: cannot extract lib/$abi/libphone_engine.so" >&2; exit 2; }
    exported=$("$nm" -D --defined-only --format=just-symbols "$work/$abi.so") || { echo "check-android-apk: llvm-nm failed on lib/$abi/libphone_engine.so" >&2; exit 2; }
    # A name's version (`@@JNI_WEBRTC`) is not part of the name.
    refuse_hooks "lib/$abi/libphone_engine.so " "$(sed 's/@.*//' <<<"$exported")"
  fi
done
while read -r method name; do
  [ -n "$name" ] || continue
  [ "$method" = stor ] || finding "$name is compressed ($method): native libraries are stored"
done <<<"$libs"
"$zipalign" -c -P 16 4 "$apk" >/dev/null 2>&1 || finding "zipalign -c -P 16 4 fails: a native library is not 16 KB aligned"

# From dexdump's listing: each class ("C <descriptor>") and each method ("M <descriptor> <name>"). Fields have the same
# name lines as methods, so only those under a "methods" heading count.
dexed=$("$dexdump" "$apk" 2>/dev/null | awk -v q="'" '
  /^ *Class descriptor *:/ { split($0, p, q); print "C " p[2]; methods = 0; next }
  /^ *(Direct|Virtual) methods / { methods = 1; next }
  /^ *(Static|Instance) fields / || /^Class #/ { methods = 0; next }
  methods && /^ *#[0-9]+ *: \(in / { of = $0; sub(/^.*\(in /, "", of); sub(/\)$/, "", of); next }
  methods && /^ *name *:/ { split($0, p, q); print "M " of " " p[2] }
') || true
grep -q '^C ' <<<"$dexed" || { echo "check-android-apk: dexdump read no class from $apk" >&2; exit 2; }
for class in Llivekit/org/webrtc/PeerConnectionFactory\; Llivekit/org/jni_zero/JniZero\; Lchat/dilla/engine/UniffiLib\; Lchat/dilla/engine/NativeInit\; Lcom/sun/jna/Native\;; do
  grep -qxF -- "C $class" <<<"$dexed" || finding "R8 removed or renamed $class"
done
grep -qxF -- "M Lchat/dilla/engine/NativeInit; initAndroid" <<<"$dexed" ||
  finding "R8 removed or renamed the method Lchat/dilla/engine/NativeInit; initAndroid"
glue=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/android}/kotlin
bound=$(grep -rhoE 'external fun `?uniffi_phone_engine_fn_[A-Za-z0-9_]+' "$glue" 2>/dev/null | grep -oE 'uniffi_.*' | LC_ALL=C sort -u)
[ -n "$bound" ] || { echo "check-android-apk: no uniffi_phone_engine_fn_* in the generated Kotlin under $glue (set PHONE_ENGINE_OUT)" >&2; exit 2; }
kept=$(sed -n 's/^M Lchat\/dilla\/engine\/UniffiLib; //p' <<<"$dexed" | LC_ALL=C sort -u)
gone=$(LC_ALL=C comm -23 <(echo "$bound") <(echo "$kept"))
[ -z "$gone" ] ||
  finding "R8 removed or renamed $(grep -c . <<<"$gone") of the $(grep -c . <<<"$bound") methods of Lchat/dilla/engine/UniffiLib;: $(head -5 <<<"$gone" | paste -sd' ' -)"

# The release's size (arm64-v8a alone).
# wc, not stat: its flags differ between GNU and BSD, and BSD wc pads the number.
size=$(wc -c <"$apk" | tr -d ' ') && [[ $size =~ ^[0-9]+$ ]] || { echo "check-android-apk: cannot read the size of $apk" >&2; exit 2; }
echo "check-android-apk: $size bytes"
if [ "$want" = arm64-v8a ]; then
  budget_file=${ENGINE_SIZE_BUDGET:-$here/../clients/phone-engine/size-budget.json}
  if [ -f "$budget_file" ]; then
    command -v jq >/dev/null 2>&1 || { echo "check-android-apk: jq is not installed (reads size-budget.json)" >&2; exit 2; }
    # Plain digits from a file of one document: see check-engine-so.sh.
    budget=$(jq -rs 'if length == 1 then .[0].android["arm64-v8a"].apk | numbers else empty end' "$budget_file") ||
      { echo "check-android-apk: $budget_file does not parse" >&2; exit 2; }
    if ! [[ $budget =~ ^[1-9][0-9]{0,17}$ ]]; then
      finding "size-budget.json has no android[\"arm64-v8a\"].apk (a whole number of bytes in plain digits, in one JSON document)"
    elif [ "$size" -gt "$budget" ]; then
      finding "is $size bytes, over the budget of $budget (raising it is a reviewed change)"
    fi
  else
    finding "no size budget: $budget_file is missing"
  fi
fi

[ "$fail" -eq 0 ] && echo "check-android-apk: $apk passes (lib/: $have)"
exit "$fail"
