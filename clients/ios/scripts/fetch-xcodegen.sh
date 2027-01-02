#!/bin/sh
# Fetches XcodeGen 2.49.1 for generate.sh: the release's xcodegen.zip from github.com/yonaskolb/XcodeGen, its SHA-256
# checked before it is unpacked (the digest GitHub gives for the asset). generate.sh checks the program's own digest.
# Usage: fetch-xcodegen.sh <dir>. Prints XCODEGEN=<program> (append it to $GITHUB_ENV). Exit 1 on a mismatch, 2 on bad usage.
set -eu
[ "$#" -eq 1 ] || { echo "usage: fetch-xcodegen.sh <dir>" >&2; exit 2; }
dir=$1
sha256=85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b
mkdir -p "$dir"
zip=$dir/xcodegen.zip
curl -fsSL --retry 5 --retry-all-errors -o "$zip" https://github.com/yonaskolb/XcodeGen/releases/download/2.49.1/xcodegen.zip
digest=$(shasum -a 256 "$zip" | cut -d ' ' -f 1)
[ "$digest" = "$sha256" ] || { echo "fetch-xcodegen.sh: xcodegen.zip is not the released 2.49.1: $digest" >&2; rm -f "$zip"; exit 1; }
rm -rf "$dir/xcodegen"
unzip -q "$zip" -d "$dir"
rm -f "$zip"
echo "XCODEGEN=$(cd "$dir" && pwd -P)/xcodegen/bin/xcodegen"
