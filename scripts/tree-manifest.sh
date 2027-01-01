#!/usr/bin/env bash
# What a folder holds, as one text to compare: every entry below it with its type (f file, d folder, l symlink) and a
# symlink's target, then the SHA-256 of every file. A file changed, added or gone changes it, and so does an added symlink
# or empty folder. clients/phone-engine/build-android.sh keeps the fetched libwebrtc only while this stays the same.
# Usage: tree-manifest.sh <folder>
set -euo pipefail
cd "$1"
find . -mindepth 1 -printf '%y %p %l\n' | LC_ALL=C sort
find . -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum
