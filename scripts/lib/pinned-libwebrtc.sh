#!/usr/bin/env bash
# The reviewed libwebrtc of a target, for a phone engine's build: fetched by scripts/fetch-libwebrtc.sh (the archive checked
# against its pinned SHA-256), kept in <root>/<name> with the list of what it unpacked to (scripts/tree-manifest.sh: every entry,
# symlinks and empty folders too, and every file's SHA-256) in <root>/<name>.sha256, and used again only while it still matches
# that list; a folder without its list, or that changed, is fetched anew. Prints the folder, for LK_CUSTOM_WEBRTC. Fails, printing
# nothing, if the fetch fails or unpacks anywhere else: a build goes on with the reviewed bytes or not at all.
# Usage: pinned-libwebrtc.sh <target-triple> <root> <name> [fetcher]   (the fetcher is fetch-libwebrtc.sh; the tests' stand-in)
set -euo pipefail
lib=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[ "$#" -eq 3 ] || [ "$#" -eq 4 ] || { echo 'usage: pinned-libwebrtc.sh <target-triple> <root> <name> [fetcher]' >&2; exit 2; }
target=$1 root=$2 name=$3 fetcher=${4:-$lib/../fetch-libwebrtc.sh}
manifest=$lib/../tree-manifest.sh
mkdir -p "$root"
root=$(cd "$root" && pwd -P)
webrtc=$root/$name sums=$root/$name.sha256
if [ -e "$webrtc" ] && ! { [ -f "$sums" ] && bash "$manifest" "$webrtc" | cmp -s - "$sums"; }; then
  echo "pinned-libwebrtc: $webrtc is not as it was fetched: fetching it again" >&2
  rm -rf -- "$webrtc" "$sums"
fi
if [ ! -e "$webrtc" ]; then
  rm -f -- "$sums"
  fetched=$(bash "$fetcher" "$target" "$root") || { echo "pinned-libwebrtc: fetching the libwebrtc of $target failed" >&2; exit 1; }
  if [ "$fetched" != "LK_CUSTOM_WEBRTC=$webrtc" ] || [ ! -d "$webrtc" ]; then
    echo "pinned-libwebrtc: the fetch of $target did not unpack to $webrtc" >&2
    exit 1
  fi
  bash "$manifest" "$webrtc" > "$sums.part" && mv -- "$sums.part" "$sums"
fi
[ -f "$webrtc/webrtc.ninja" ] || { echo "pinned-libwebrtc: no libwebrtc in $webrtc" >&2; exit 1; }
echo "$webrtc"
