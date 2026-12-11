#!/usr/bin/env bash
# Drops the runner image's apt sources this repository never installs from, before an `apt-get update`
# (scripts/ci-apt-install.sh and scripts/ci-llvm.sh run it first).
#
# packages.microsoft.com: the hosted Ubuntu images list it, nothing here installs from it, and apt treats an index it
# can no longer fetch as an error. Run 48794135767 (2026-12-11, the desktop-v0.2.0-alpha.31 release gate): one runner's
# CDN edge answered 403 for its InRelease on all five tries ("The repository ... is no longer signed"), so
# `apt-get update` exited 100 and the job failed before installing anything, though every mirror it needed answered.
#
# Matched by content, not by file name, so a renamed list or a deb822 .sources file is dropped too. A file is dropped
# whole: a .sources file that also held another stanza would lose it. The hosted images give the Microsoft source a
# file of its own, so the simpler rule is kept on purpose. DILLA_APT_SOURCES_DIR points it at a test directory.
#
# Runs only on a CI runner (CI or GITHUB_ACTIONS set): a developer's own Microsoft source is never removed.
set -euo pipefail

if [ -z "${CI:-}" ] && [ -z "${GITHUB_ACTIONS:-}" ]; then
  echo "ci-apt-sources: not a CI runner (CI and GITHUB_ACTIONS unset); no apt source is touched"
  exit 0
fi

dir="${DILLA_APT_SOURCES_DIR:-/etc/apt/sources.list.d}"
shopt -s nullglob
for f in "$dir"/*.list "$dir"/*.sources; do
  if grep -q 'packages\.microsoft\.com' "$f"; then
    echo "ci-apt-sources: dropping $(basename "$f") (packages.microsoft.com: nothing is installed from it)"
    sudo rm -f -- "$f"
  fi
done
