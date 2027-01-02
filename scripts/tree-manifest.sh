#!/usr/bin/env bash
# What a folder holds, as one text to compare: every entry below it with its type (f file, d folder, l symlink) and a
# symlink's target, then the SHA-256 of every file. A file changed, added or gone changes it, and so does an added symlink
# or empty folder. scripts/lib/pinned-libwebrtc.sh keeps the fetched libwebrtc only while this stays the same.
# The same text with GNU's find and on macOS (BSD find has no -printf, BSD sha256sum another output): made here, entry by
# entry, as GNU `find -printf '%y %p %l'` and `sha256sum` wrote it. Usage: tree-manifest.sh <folder>
set -euo pipefail
# shellcheck source=scripts/lib/sha256.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib/sha256.sh"
cd "$1"
entries=$(find . -mindepth 1 -print0 | LC_ALL=C sort -z | tr '\0' '\n')
{
  while IFS= read -r entry; do
    [ -n "$entry" ] || continue
    if [ -L "$entry" ]; then printf 'l %s %s\n' "$entry" "$(readlink "$entry")"
    elif [ -d "$entry" ]; then printf 'd %s \n' "$entry"
    elif [ -f "$entry" ]; then printf 'f %s \n' "$entry"
    else printf '? %s \n' "$entry"
    fi
  done <<< "$entries"
} | LC_ALL=C sort
while IFS= read -r entry; do
  [ -n "$entry" ] && [ -f "$entry" ] && [ ! -L "$entry" ] || continue
  # Its own statement: a failed substitution among printf's arguments would be an empty digest and no failure.
  digest=$(sha256_of "$entry") || exit 1
  printf '%s  %s\n' "$digest" "$entry"
done <<< "$entries"
