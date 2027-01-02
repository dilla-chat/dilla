#!/usr/bin/env bash
# LiveKit's prebuilt libwebrtc for a release build (desktop and phones), pinned by SHA-256 (GPUI release plan D14).
#
# webrtc-sys's build.rs downloads this archive itself (webrtc_sys_build::download_webrtc) with no digest check. A
# release build instead fetches it here, checks the checked-in digest, unpacks it and points LK_CUSTOM_WEBRTC at it, so
# webrtc-sys links exactly the reviewed bytes and downloads nothing. CI's ordinary builds keep downloading.
#
# The archives are the ones webrtc-sys-build 0.3.21 (webrtc-sys 0.3.54, Cargo.lock) names: tag WEBRTC_TAG =
# webrtc-a545de4 of livekit/rust-sdks, asset webrtc-<os>-<arch>-release.zip, root directory <os>-<arch>-release/.
# The digests were taken from the downloaded archives on 2026-11-15 (desktop) and 2027-01-01 (Android, iOS) and match
# GitHub's own asset digests. The phones' archives have the same root layout; Android's holds libwebrtc.jar too. When
# Cargo.lock moves webrtc-sys-build, scripts/fetch-libwebrtc.test.mjs fails until the tag and digests here move too.
#
# Usage: fetch-libwebrtc.sh <target-triple> <out-dir> [--archive FILE]
# Prints LK_CUSTOM_WEBRTC=<dir> on success (append it to $GITHUB_ENV). Exit 1 on a mismatch or bad usage.
#
# fetch-libwebrtc.sh --pin <target-triple> prints `archive <sha256> <tag>`, what a target's archive is held to, and fetches
# nothing: scripts/lib/pinned-libwebrtc.sh keeps an unpacked folder only while this stays the same.
set -euo pipefail
# shellcheck source=scripts/lib/sha256.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib/sha256.sh"

WEBRTC_SYS_BUILD_VERSION=0.3.21
WEBRTC_TAG=webrtc-a545de4

usage() { echo 'usage: fetch-libwebrtc.sh <target-triple> <out-dir> [--archive FILE] | --pin <target-triple>' >&2; exit 1; }
pin_only=''
if [ "${1:-}" = --pin ]; then
  [ "$#" -eq 2 ] || usage
  pin_only=1 target=$2 out=''
else
  [ "$#" -eq 2 ] || { [ "$#" -eq 4 ] && [ "$3" = --archive ]; } || usage
  target=$1 out=$2
fi
case "$target" in
  x86_64-unknown-linux-gnu)
    triple=linux-x64-release
    sha256=2ece73b9a72a2cacd73d0c62ac3a414e202f37885c3c8f49dddb43c1443ac0bd
    ;;
  aarch64-apple-darwin)
    triple=mac-arm64-release
    sha256=153a1f1a268b812b4a501deda6505037f29481691efec52be817f560ff09e206
    ;;
  x86_64-pc-windows-msvc)
    triple=win-x64-release
    sha256=862403fcb248c7d8803487e4c22b8821c6130e89100cb9c69be95ef45ff46146
    ;;
  aarch64-linux-android)
    triple=android-arm64-release
    sha256=1e481a9bf70bf885464844e9ff53a5e62ca84619fe5ddf48531ddf3f5b5b68f3
    ;;
  x86_64-linux-android)
    triple=android-x64-release
    sha256=1f6ef7fbcf2613411d2bab973ffe0ec2b7df67c40c41abed6cafef8cb079c783
    ;;
  aarch64-apple-ios)
    triple=ios-device-arm64-release
    sha256=a4297461202fabb4d024809a8f958068e0779e2df2502021032c37c5d86428a3
    ;;
  aarch64-apple-ios-sim)
    triple=ios-simulator-arm64-release
    sha256=3a1e245f9aeb176c451b6f6a654e74b3d4ad7db3ee6e43d5ade1df077d8d240a
    ;;
  *) echo "fetch-libwebrtc: no pinned libwebrtc for target $target" >&2; exit 1 ;;
esac
[ -z "$pin_only" ] || { echo "archive $sha256 $WEBRTC_TAG"; exit 0; }
archive_name=webrtc-$triple.zip
url=https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/$archive_name

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
archive=$tmp/$archive_name
if [ "$#" -eq 4 ]; then
  cp -- "$4" "$archive"
else
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 "$url" -o "$archive"
fi
sha256_check "$sha256" "$archive" || {
  echo "fetch-libwebrtc: SHA-256 mismatch for $archive_name ($WEBRTC_TAG, webrtc-sys-build $WEBRTC_SYS_BUILD_VERSION)" >&2
  exit 1
}

mkdir -p "$out"
dir=$(cd "$out" && pwd -P)/$triple
[ ! -e "$dir" ] || { echo "fetch-libwebrtc: $dir already exists" >&2; exit 1; }
# GitHub's windows-2025 image 20261207 dropped unzip from Git Bash; every
# Windows image ships 7-Zip, so fall back to it.
if command -v unzip >/dev/null 2>&1; then
  unzip -q "$archive" -d "$tmp/x"
elif command -v 7z >/dev/null 2>&1; then
  # 7z.exe is a native Windows program: hand it Windows paths, not Git Bash's /tmp ones.
  zin=$archive zout=$tmp/x
  if command -v cygpath >/dev/null 2>&1; then zin=$(cygpath -w "$zin"); zout=$(cygpath -w "$zout"); fi
  7z x -bd -y -o"$zout" "$zin" >/dev/null
else
  echo "fetch-libwebrtc: neither unzip nor 7z is installed" >&2
  exit 1
fi
[ "$(ls -A "$tmp/x")" = "$triple" ] || { echo "fetch-libwebrtc: $archive_name does not hold exactly $triple/" >&2; exit 1; }
for need in include lib webrtc.ninja; do
  [ -e "$tmp/x/$triple/$need" ] || { echo "fetch-libwebrtc: $archive_name has no $triple/$need" >&2; exit 1; }
done
mv "$tmp/x/$triple" "$dir"
echo "LK_CUSTOM_WEBRTC=$dir"
