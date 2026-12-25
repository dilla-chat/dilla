# Mobile, wave M0: the spikes

Throwaway code that answers six questions before the native phone apps are built. The plan is
`docs/superpowers/plans/2026-12-25-native-mobile-m0.md`. This branch is never merged, no pull request is opened for it, and
nothing here is a product.

Every shell call starts with the prelude, because nothing carries over between calls:

```sh
. /home/thim/.cache/dg/mobile-m0/experiments/mobile-m0/scripts/env.sh                      # Linux
export ROOT=<the Mac's clone> && . "$ROOT/experiments/mobile-m0/scripts/env.sh"            # Mac
```

It puts everything heavy under `$M0_OUT` and gives three functions: `m0cargo` (always `--locked`), `m0calls` (the same, for
what links LiveKit's library) and `m0gradle`.

## The test host

Build it and its core once, from this branch:

```sh
(cd "$ROOT" && GOPROXY=off go build -tags dilla_testhost -o "$DILLA_TESTHOST" ./cmd/dilla-testhost)
(cd "$ROOT" && cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked)
node $M0/scripts/run-host.mjs [--lan <ip>] [--port 18443] [--sfu] [--tls <cert> <key>] [--data <dir>]
```

It prints one JSON line with `public`, `control` and `invites`, keeps the host's clock on wall time, and stops the host on
SIGTERM.

## A verdict

`criteria.json` holds the limits. It was committed before any measurement; a change of a limit needs the owner. `n_exact`
marks a count of exactly `min_n` tries, and `needs` names the criterion that must be GO before this one can be. A harness writes a
JSON file, `record.mjs` turns it into a row for `results/<spike>.md`, and `check-results.mjs` computes every verdict again.
A number from another device, from a debug build where release is needed, or from too few runs is NOT MEASURED. It stands
only under a heading "Not the verdict".

## The scripts

| Script | What it does |
|---|---|
| `env.sh` | the prelude above |
| `env-android.sh <aarch64\|x86_64>` | sourced after it: the NDK's compilers for one Android target |
| `run-host.mjs` | the test host, on wall time |
| `record.mjs <measurement.json>` | a result row from a harness's JSON |
| `check-results.mjs <results/<spike>.md>` | checks a result file against `criteria.json` |
| `check-b.mjs --client <name>` | spike (b)'s hand-run check, six steps; the contract of a client under test stands at its top |
| `count-lines.mjs [swift\|kotlin]` | the yardsticks by area (`v1-areas.json`), and the projection for one language |
| `check-lock.mjs` | fails when `Cargo.lock` has a shared crate at another version than the root lock |
| `prune.sh` | the end of every task: deletes what a build makes again, and checks the disk limits |

Tests: `node --test $M0/scripts/*.test.mjs`.
