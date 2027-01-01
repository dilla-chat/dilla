#!/usr/bin/env bash
# Fails a phone engine build that would turn on dilla-client's `testing` or `testing-host` (a store that reads as open,
# the test host and its accounts). clients/phone-engine/build-android.sh and build-ios.sh run it before they compile, with
# the features and target they build with. dilla-client is `#![forbid(unsafe_code)]`, so unlike the crates check-engine-so.sh reads it can
# export no marker; this asks cargo instead. cargo tree resolves the features as the build does, through any chain of
# crates and features, which reading the Cargo.toml files would not; `-e normal,features` leaves the dev-dependencies out,
# and with them what their features turn on (phone-engine's tests enable `testing-host` that way).
# Usage: check-engine-features.sh <phone-engine's Cargo.toml> <features> <target>
# Exit: 0 passes, 1 a finding, 2 usage or tooling error.
set -uo pipefail

[ "$#" -eq 3 ] || { echo "check-engine-features: usage: check-engine-features.sh <Cargo.toml> <features> <target>" >&2; exit 2; }
tree=$(cargo tree --manifest-path "$1" --locked -p phone-engine -e normal,features --features "$2" --target "$3" \
  -i dilla-client --prefix none) || { echo "check-engine-features: cargo tree failed" >&2; exit 2; }
grep -q '^dilla-client ' <<<"$tree" || { echo "check-engine-features: cargo tree names no dilla-client" >&2; exit 2; }
found=$(grep -oE '^dilla-client feature "testing[^"]*"' <<<"$tree" | sort -u)
if [ -n "$found" ]; then
  echo "check-engine-features: the build with --features $2 turns on test code: $(paste -sd, - <<<"$found")" >&2
  exit 1
fi
