#!/usr/bin/env bash
# The live feed files of the Pages site, byte for byte, for the gh-pages switch (release split, Task 9).
#
# Run it before the switch and after it, into two directories, then compare:
#   bash scripts/pages-snapshot.sh "$before"
#   ... switch Pages to the gh-pages branch ...
#   bash scripts/pages-snapshot.sh "$after"
#   diff "$before/SHA256SUMS" "$after/SHA256SUMS" && diff -r "$before" "$after"
# Every file must be identical: the feed URLs installed clients and dillad read do not change by a byte.
#
# Each file is read with curl: HTTPS only, no redirect followed (anything but a 200 fails), a cache-busting query.
# The directory must be new or empty. Prints the site paths and their SHA-256 digests.
set -euo pipefail

SITE='https://dilla-chat.github.io/dilla'
FILES=(
  beta/desktop-beta.json
  beta/desktop-beta.json.sig
  beta/appcast-arm64.xml
  gpui-alpha/desktop-gpui-alpha.json
  gpui-alpha/desktop-gpui-alpha.json.sig
  releases/releases.json
  releases/releases.json.sig
)

out="${1:?usage: pages-snapshot.sh OUT_DIR (new or empty)}"
mkdir -p "$out"
if [ -n "$(ls -A "$out")" ]; then
  echo "pages-snapshot: the output directory is not empty" >&2
  exit 1
fi

stamp="$(date +%s)"
for path in "${FILES[@]}"; do
  mkdir -p "$out/$(dirname "$path")"
  code="$(curl --proto '=https' --tlsv1.2 -sS --max-time 30 -H 'Cache-Control: no-cache' -o "$out/$path" -w '%{http_code}' "$SITE/$path?t=$stamp")"
  if [ "$code" != 200 ]; then
    echo "pages-snapshot: $path answered HTTP $code" >&2
    exit 1
  fi
  if [ ! -s "$out/$path" ]; then
    echo "pages-snapshot: $path is empty" >&2
    exit 1
  fi
done

(cd "$out" && sha256sum "${FILES[@]}" > SHA256SUMS && cat SHA256SUMS)
