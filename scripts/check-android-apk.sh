#!/usr/bin/env bash
# Checks an Android APK of the app as R8 made it (phone voice plan, A1/A2; the mobile android job and android-release.yml).
# Fails unless
#   - lib/ holds exactly the ABI folders named (the release: arm64-v8a alone; JNA's libjnidispatch.so and the other
#     libraries must not leave a folder of another ABI), each with the engine's libphone_engine.so;
#   - every lib/**.so is stored uncompressed (the phone maps it from the APK, as Play lays it out) and zipalign -P 16 finds
#     them 16 KB aligned;
#   - R8 kept, under their own names, the classes native code and JNA reach by name: livekit.org.webrtc.PeerConnectionFactory,
#     livekit.org.jni_zero.JniZero (what webrtc::InitAndroid looks up in JNI_OnLoad), chat.dilla.engine.UniffiLib (the
#     glue's JNA library) and chat.dilla.engine.NativeInit (its native method is bound by name).
# Usage: check-android-apk.sh <apk> <abi>...
# dexdump and zipalign: DEXDUMP and ZIPALIGN, else ANDROID_HOME's build-tools 35.0.0. zipinfo (unzip's) on PATH.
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

fail=0
finding() { echo "check-android-apk: ${apk}: $*" >&2; fail=1; }

listing=$(zipinfo "$apk") || { echo "check-android-apk: zipinfo failed on $apk" >&2; exit 2; }
# zipinfo's columns: permissions, version, os, size, type, method, date, time, name.
libs=$(awk '$NF ~ /^lib\/[^/]+\/[^/]+$/ { print $6, $NF }' <<<"$listing")
have=$(awk '{ split($2, p, "/"); print p[2] }' <<<"$libs" | sort -u | paste -sd' ' -)
want=$(printf '%s\n' "$@" | sort -u | paste -sd' ' -)
[ "$have" = "$want" ] || finding "lib/ holds ABI folders [$have], not [$want]"
for abi in "$@"; do
  grep -qx "[a-zA-Z]* lib/$abi/libphone_engine.so" <<<"$libs" || finding "has no lib/$abi/libphone_engine.so"
done
while read -r method name; do
  [ -n "$name" ] || continue
  [ "$method" = stor ] || finding "$name is compressed ($method): native libraries are stored"
done <<<"$libs"
"$zipalign" -c -P 16 4 "$apk" >/dev/null 2>&1 || finding "zipalign -c -P 16 4 fails: a native library is not 16 KB aligned"

classes=$("$dexdump" "$apk" 2>/dev/null | sed -n "s/^ *Class descriptor *: *'\(.*\)'$/\1/p") || true
[ -n "$classes" ] || { echo "check-android-apk: dexdump read no class from $apk" >&2; exit 2; }
for class in Llivekit/org/webrtc/PeerConnectionFactory\; Llivekit/org/jni_zero/JniZero\; Lchat/dilla/engine/UniffiLib\; Lchat/dilla/engine/NativeInit\;; do
  grep -qxF -- "$class" <<<"$classes" || finding "R8 removed or renamed $class"
done

[ "$fail" -eq 0 ] && echo "check-android-apk: $apk passes (lib/: $have)"
exit "$fail"
