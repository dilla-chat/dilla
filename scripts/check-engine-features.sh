#!/usr/bin/env bash
# Fails a phone engine build that would turn on test code: any `testing…` or `test-…` feature, or `factory-probe`, of
# dilla's own crates and the LiveKit ones it patches (dilla-client's `testing` and `testing-host` are a store that reads as
# open, the test host and its accounts; the engine's `testing` turns on dilla-call-session's `testing` and `test-hooks`,
# dilla-media's `testing` and webrtc-sys's `dilla-test-frames`). clients/phone-engine/build-android.sh and build-ios.sh run it
# before they compile, with the features and target they build with. dilla-client is `#![forbid(unsafe_code)]`, so unlike
# the crates check-engine-so.sh reads it can export no marker; this asks cargo instead. cargo tree resolves the features as
# the build does, through any chain of crates and features, which reading the Cargo.toml files would not; `-e normal`
# leaves the dev-dependencies out, and with them what their features turn on (phone-engine's tests enable `testing-host`
# that way).
# Without a fourth argument the build is one meant to ship, and all of them are refused. Two builds that never ship:
#   --probe  the engine with the app's factory probe (build-android.sh with PHONE_ENGINE_PROBE=1): phone-engine's
#            `factory-probe` passes, nothing else.
#   --walk   the engine of the iPhone's lounge walk (build-ios.sh with PHONE_ENGINE_WALK=1): phone-engine's `testing` and
#            what it turns on passes; dilla-client's test features and `factory-probe` do not.
# Usage: check-engine-features.sh <phone-engine's Cargo.toml> <features> <target> [--probe|--walk]
# Exit: 0 passes, 1 a finding, 2 usage or tooling error.
set -uo pipefail

usage() { echo "check-engine-features: usage: check-engine-features.sh <Cargo.toml> <features> <target> [--probe|--walk]" >&2; exit 2; }
[ "$#" -eq 3 ] || [ "$#" -eq 4 ] || usage
# What the mode lets through, as `<crate> <feature>` entries split by `;` (macOS's awk takes no newline in a -v value).
case ${4-} in
  '') [ "$#" -eq 3 ] || usage; allowed='' ;;
  --probe) allowed='phone-engine factory-probe' ;;
  --walk) allowed='phone-engine testing;dilla-call-session testing;dilla-call-session test-hooks;dilla-media testing;webrtc-sys dilla-test-frames' ;;
  *) usage ;;
esac
# One line a package: `<name> v<version> …|<its features>`, then " (*)" on one already printed. No colour, whatever
# CARGO_TERM_COLOR says (CI: always): it wraps that mark in escape codes, and the mark would stay part of the last feature's name.
tree=$(cargo tree --color never --manifest-path "$1" --locked -p phone-engine -e normal --features "$2" --target "$3" \
  --prefix none -f '{p}|{f}') || { echo "check-engine-features: cargo tree failed" >&2; exit 2; }
grep -q '^dilla-client ' <<<"$tree" || { echo "check-engine-features: cargo tree names no dilla-client" >&2; exit 2; }
found=$(awk -F'|' -v allowed="$allowed" '
  BEGIN { n = split(allowed, lines, ";"); for (i = 1; i <= n; i++) pass[lines[i]] = 1 }
  {
    split($1, words, " "); crate = words[1]
    if (crate !~ /^(dilla-.*|phone-engine|webrtc-sys|libwebrtc|livekit)$/) next
    sub(/ \(\*\)$/, "", $2)
    n = split($2, features, ",")
    for (i = 1; i <= n; i++) {
      f = features[i]
      if (f !~ /^(testing.*|test-.*|.*-test-.*|factory-probe)$/ || (crate " " f) in pass) continue
      print crate " feature \"" f "\""
    }
  }' <<<"$tree" | sort -u) || { echo "check-engine-features: reading the tree failed" >&2; exit 2; }
if [ -n "$found" ]; then
  echo "check-engine-features: the build with --features $2 turns on test code: $(paste -sd, - <<<"$found")" >&2
  exit 1
fi
