#!/usr/bin/env bash
# LiveKit's prebuilt libwebrtc for the spikes, pinned by SHA-256: a copy of scripts/fetch-libwebrtc.sh with the phones'
# archives, and those of the two computers. webrtc-sys's build script would fetch the same archive with no digest check
# when LK_CUSTOM_WEBRTC names no folder, so this runs before anything that links it is built.
#
# The archives are the ones webrtc-sys-build 0.3.21 names: tag webrtc-a545de4 of livekit/rust-sdks. When the root
# Cargo.lock moves webrtc-sys-build, the tag and the digests here move too.
#
# Usage: fetch-webrtc.sh <linux-x64|mac-arm64|android-arm64|android-x64|ios-arm64>. Source env.sh first.
# Leaves the library in $M0_OUT/webrtc/<name>-release and prints that folder, the archive's size and its digest.
# Exit 1 on bad usage, a digest that does not match (nothing is unpacked, the archive is deleted) or a folder that is
# already there.
set -euo pipefail
: "${M0_OUT:?source env.sh first}"

WEBRTC_TAG=webrtc-a545de4

name=${1-}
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
  *) echo 'usage: fetch-webrtc.sh <linux-x64|mac-arm64|android-arm64|android-x64|ios-arm64>' >&2; exit 1 ;;
esac
[ "$#" -eq 1 ] || { echo 'fetch-webrtc: one name only' >&2; exit 1; }
archive_name=webrtc-$triple.zip
url=https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/$archive_name

mkdir -p "$M0_OUT/webrtc"
dir=$M0_OUT/webrtc/$name-release
[ ! -e "$dir" ] || { echo "fetch-webrtc: $dir already exists" >&2; exit 1; }

# Beside the target, so the last step is a rename and never leaves half a library there.
tmp=$(mktemp -d "$M0_OUT/webrtc/.fetch.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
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
bytes=$(wc -c <"$archive" | tr -d ' ')

unzip -q "$archive" -d "$tmp/x"
[ "$(ls -A "$tmp/x")" = "$triple" ] || { echo "fetch-webrtc: $archive_name does not hold exactly $triple/" >&2; exit 1; }
for need in include lib/libwebrtc.a webrtc.ninja; do
  [ -e "$tmp/x/$triple/$need" ] || { echo "fetch-webrtc: $archive_name has no $triple/$need" >&2; exit 1; }
done
mv "$tmp/x/$triple" "$dir"
echo "$dir: $archive_name, $bytes bytes, sha256 $got"
