#!/usr/bin/env bash
# LiveKit's prebuilt libwebrtc for the spikes, pinned by SHA-256: a copy of scripts/fetch-libwebrtc.sh with the phones'
# archives, and those of the two computers. webrtc-sys's build script would fetch the same archive with no digest check
# when LK_CUSTOM_WEBRTC names no folder, so this runs before anything that links it is built.
#
# The archives are the ones webrtc-sys-build 0.3.21 names: tag webrtc-a545de4 of livekit/rust-sdks. When the root
# Cargo.lock moves webrtc-sys-build, the tag and the digests here move too.
#
# Usage: fetch-webrtc.sh <linux-x64|mac-arm64|android-arm64|android-x64|ios-arm64> [--copy FOLDER]. Source env.sh first.
# Leaves the library in $M0_OUT/webrtc/<name>-release, with a record of its origin in the file ORIGIN, which m0calls
# (env.sh) asks for, and prints that record. --copy takes a library that is already unpacked instead of the archive;
# nothing can check that against the digest, and ORIGIN says so.
#
# fetch-webrtc.sh --check FOLDER, what m0calls and m0cargo run: exit 0 when FOLDER (<name>-release) holds a library and its
# ORIGIN names the archive, tag and digest pinned here. It reads the record; it does not see a file changed since.
#
# Exit 1 on bad usage, a digest that does not match (nothing is unpacked, the archive is deleted), a folder that is
# already there, or another run of this script.
set -euo pipefail

WEBRTC_TAG=webrtc-a545de4

usage() {
  echo 'usage: fetch-webrtc.sh <linux-x64|mac-arm64|android-arm64|android-x64|ios-arm64> [--copy FOLDER] | --check FOLDER' >&2
  exit 1
}
check=
copy=
if [ "$#" -eq 2 ] && [ "$1" = --check ]; then
  check=$2
  name=$(basename "$check")
  name=${name%-release}
elif [ "$#" -eq 1 ] || { [ "$#" -eq 3 ] && [ "$2" = --copy ]; }; then
  name=$1
  copy=${3-}
else
  usage
fi
triple=$name-release # the archive's name and its one folder
case "$name" in
  linux-x64) sha256=2ece73b9a72a2cacd73d0c62ac3a414e202f37885c3c8f49dddb43c1443ac0bd ;;
  mac-arm64) sha256=153a1f1a268b812b4a501deda6505037f29481691efec52be817f560ff09e206 ;;
  android-arm64) sha256=1e481a9bf70bf885464844e9ff53a5e62ca84619fe5ddf48531ddf3f5b5b68f3 ;;
  android-x64) sha256=1f6ef7fbcf2613411d2bab973ffe0ec2b7df67c40c41abed6cafef8cb079c783 ;;
  ios-arm64)
    # webrtc-sys-build's target_os() says "ios-device" for a phone and "ios-simulator" for the simulator.
    triple=ios-device-arm64-release
    sha256=a4297461202fabb4d024809a8f958068e0779e2df2502021032c37c5d86428a3
    ;;
  *)
    [ -z "$check" ] || { echo "fetch-webrtc: no library is pinned for a folder of this name: $check" >&2; exit 1; }
    usage
    ;;
esac
archive_name=webrtc-$triple.zip
url=https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/$archive_name

# The lines of ORIGIN that --check compares.
pinned=$(printf 'name: %s\narchive: %s\ntag: %s' "$name" "$archive_name" "$WEBRTC_TAG")
unchecked="none checked; the archive's is $sha256"

if [ -n "$check" ]; then
  [ -f "$check/lib/libwebrtc.a" ] || { echo "no WebRTC library at $check: scripts/fetch-webrtc.sh" >&2; exit 1; }
  record=$(cat "$check/ORIGIN" 2>/dev/null) || record=
  case "$record" in
    "$pinned
sha256: $sha256, "*" bytes
origin: fetched
date: "*) ;;
    "$pinned
sha256: $unchecked
origin: copied, unchecked
date: "*) ;;
    *)
      echo "the record of where $check came from (ORIGIN) is missing or not the pinned one: scripts/fetch-webrtc.sh" >&2
      exit 1
      ;;
  esac
  exit 0
fi

: "${M0_OUT:?source env.sh first}"
out=$M0_OUT/webrtc
dir=$out/$name-release
mkdir -p "$out"

# One run at a time. A killed run leaves the lock: only a person can tell that from a run that still works.
lock=$out/.fetch-lock
mkdir "$lock" 2>/dev/null || {
  echo "fetch-webrtc: another run holds $lock. If none runs, remove that folder (rmdir)" >&2
  exit 1
}
tmp=
trap 'if [ -n "$tmp" ]; then rm -rf -- "$tmp"; fi; rmdir "$lock"' EXIT
# What killed runs left: only the names mktemp gives below, and no other run is there to use one.
rm -rf -- "$out"/.fetch.??????
[ ! -e "$dir" ] || { echo "fetch-webrtc: $dir already exists" >&2; exit 1; }

# Beside the target, so the last step is a rename and never leaves half a library there.
tmp=$(mktemp -d "$out/.fetch.XXXXXX")
if [ -n "$copy" ]; then
  mkdir -p "$tmp/x/$triple"
  cp -R "$copy/." "$tmp/x/$triple" # the slash and dot: what a link names, not the link
  rm -f "$tmp/x/$triple/ORIGIN"
  origin='copied, unchecked'
  digest=$unchecked
else
  archive=$tmp/$archive_name
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 "$url" -o "$archive"
  if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$archive" | cut -d' ' -f1)
  else
    got=$(shasum -a 256 "$archive" | cut -d' ' -f1)
  fi
  if [ "$got" != "$sha256" ]; then
    echo "fetch-webrtc: SHA-256 mismatch for $archive_name ($WEBRTC_TAG): $got" >&2
    exit 1
  fi
  unzip -q "$archive" -d "$tmp/x"
  origin=fetched
  digest="$got, $(wc -c <"$archive" | tr -d ' ') bytes"
fi
[ "$(ls -A "$tmp/x")" = "$triple" ] || { echo "fetch-webrtc: $archive_name does not hold exactly $triple/" >&2; exit 1; }
for need in include lib/libwebrtc.a webrtc.ninja; do
  [ -e "$tmp/x/$triple/$need" ] || { echo "fetch-webrtc: no $triple/$need" >&2; exit 1; }
done
printf '%s\nsha256: %s\norigin: %s\ndate: %s\n' \
  "$pinned" "$digest" "$origin" "$(date -u +%Y-%m-%d)" >"$tmp/x/$triple/ORIGIN"
mv "$tmp/x/$triple" "$dir"
echo "$dir"
cat "$dir/ORIGIN"
