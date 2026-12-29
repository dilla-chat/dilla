# Mobile, wave M0: the spikes

Throwaway code that answers six questions before the native phone apps are built. The plan is
`docs/superpowers/plans/2026-12-25-native-mobile-m0.md`. This branch is never merged, no pull request is opened for it, and
nothing here is a product.

Every shell call starts with the prelude, because nothing carries over between calls:

```sh
. <the clone>/experiments/mobile-m0/scripts/env.sh
```

`ROOT` is the clone the script lies in. Everything heavy goes under `$M0_OUT`: the folder you set before, or else
`~/.cache/dg/target-mobile-m0` on Linux and `experiments/mobile-m0/target` in the clone on a Mac. It gives three functions: `m0cargo` (always `--locked`), `m0calls` (the same, for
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
| `record.mjs <measurement.json>` | a result row from a harness's JSON; refuses a run of spike (b) that was offline for under 600 s |
| `check-results.mjs <results/<spike>.md>` | checks a result file against `criteria.json` |
| `check-b.mjs --client <name>` | spike (b)'s hand-run check, six steps; the contract of a client under test stands at its top. Exit 0 six of six, 1 a step failed, 2 usage, 3 not the check (offline for under 600 s), 4 the host, the peer or the check itself failed, which gives no number and says nothing about the client. After a failed step and after 4 the run's folders stay under `$M0_OUT/state`, with the test accounts' secrets: delete them when read |
| `check-b.cheat.mjs` | the wrong clients `check-b.test.mjs` runs it with, one for each way of cheating |
| `count-lines.mjs [swift\|kotlin]` | the yardsticks by area (`v1-areas.json`), and the projection for one language as a range; the verdict takes the high end, the worst single share. The list is frozen in `v1-areas.frozen.json`: a difference needs an entry in the list's `changes`, and a share never goes up. Who rewrites the frozen copy and its hash (`v1-areas.frozen.sha256`) together passes the script, so it prints the hash beside the number: compare it with the one in `results/b.md` |
| `check-lock.mjs` | fails when `Cargo.lock` has a shared crate at another version than the root lock |
| `prune.sh` | the end of every task: deletes what a build makes again, and checks the disk limits |

What `check-b.mjs` cannot see: it asks the server about every second whether the client has a gateway connection. Messages
fetched over HTTP without one, an account the client has set invisible, and a connection shorter than the time between two
looks all read as offline. Such a client must also hide what it fetched to pass, because its ledger after the offline time
must be the one from before.

Tests: `node --test $M0/scripts/*.test.mjs`. `check-b.test.mjs` needs the prelude and a release `m0-peer`, and takes about
six minutes; without them its live tests are skipped.
