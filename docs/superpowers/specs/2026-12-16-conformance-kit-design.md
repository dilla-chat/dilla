# Conformance kit: how clients prove they speak the server's protocol — design

Status: 2026-12-16. It builds on Jonas's binding decision of 2026-12-16 (below); the answers at the end are binding. It is
planned after the emoji batch.

## Intent

Today the server and the desktop are tested together, from one commit:
- Each desktop CI leg builds `dilla-testhost` and the WASI core from source (`.github/workflows/desktop-gpui.yml:243-256`).
- About 300 `#[ignore = "needs dillad …"]` tests in `dilla-client/tests` then start that host through
  `dilla-client/src/testing/host.rs:186-245`.
- Any Go change runs the desktop's Linux client shard (`scripts/ci-areas.mjs:64`, `:94-99`).

That proves "this commit's client works with this commit's server". It doesn't prove two things that matter once
there are three clients:

1. **A client can prove it speaks the server's protocol without building the server.** iOS and Android can't build Go
   and the WASI core in their CI.
2. **A server change can't break a client that has already shipped.** Today nothing runs the *released* desktop
   against a *new* server before that server is tagged.

## Jonas's decision (2026-12-16, binding)

- Each server release ships a versioned **conformance kit**: the `dilla-testhost` binary, a scenario suite and the
  protocol vectors.
- Every client runs the kit in its own CI against the current and the previous server release. That means the desktop
  now, and iOS and Android later.
- The mobile apps reuse the Rust core through UniFFI, so crypto and protocol are tested once, in the core.
- Each app adds only its own UI and platform tests.
- The release-repo split is on hold. This design assumes one repo, but nothing in the kit reads a repo path, so another
  repo can consume it later.

## Non-goals and anti-goals

Non-goals for this batch:
- **No device farm.** Mobile CI uses one simulator or emulator, and only later.
- **No second protocol implementation in Swift or Kotlin.** The shims marshal calls. They never encode CBOR, run MLS
  or derive keys.
- **No media tests.** Call scenarios stop at signalling: the token, the room join, the call group and its key epochs.
  `dilla-media`'s live tests stay desktop tests.
- **No UI, and no compatibility across wires.** "One wire, forced upgrade" stays (`protocol/07-versioning.md:27-36`).

Anti-goals:
- **No secrets or content in kit output.** Reports and logs carry scenario ids, step numbers, error codes and timings
  only. Never message bodies, keys, recovery or TOTP secrets, invite codes, user, device, group or blob ids, or paths.
- **No test seams in a shipping binary.** `dillad` stays free of the `dilla_testhost` tag
  (`server-release.yml:198-204`).
- **No test host on a real network.** The host's `/debug/*` routes (clock, kick, seed, restore;
  `internal/dillad/dilladtest/seed.go:35-466`) must not become a way to run an instance.

## Approaches considered

1. **Kit as server-release assets, driven by a Rust runner that talks to the client's adapter over JSON lines.
   Recommended.**
   - The runner starts the host, seeds the world through `/debug/*` and sends each step to the client's adapter
     process.
   - `dilla-testkit media-driver` and `web-driver` already use this pattern, one JSON request per stdin line
     (`testkit/src/bin/dilla-testkit.rs:33-46`).
   - Any client, in any language, implements one small protocol.
2. **A Rust crate pinned by tag.** It ties every client to Cargo, and a server PR could test a released client only by
   rebuilding the old tag.
3. **Every client builds the server from a pinned tag.** That puts Go and WASI in every client's CI, which is exactly
   what mobile can't pay, and it still never tests the released client.

## What a kit contains

All of these are assets of the `server-vX.Y.Z` release:

| asset | what |
|---|---|
| `dilla-kit-X.Y.Z.tar.gz` | `kit.json`, `scenarios/`, `vectors/`, `fixtures/`, `LICENSE` |
| `dilla-testhost-X.Y.Z-<os>-<arch>` | for linux-amd64, linux-arm64, darwin-arm64 and windows-amd64; `-tags dilla_testhost`, `CGO_ENABLED=0` (modernc SQLite and wazero are pure Go, so it cross-compiles) |
| `dilla-kit-runner-X.Y.Z-<os>-<arch>` | the same four platforms: reads the manifest, runs the host, speaks the adapter protocol, writes the report |
| `dilla_core_wasi.wasm`, `dillabot-*`, `dilla-bot-core-*` | already assets; the host loads them with `-core` and `-bot` (`cmd/dilla-testhost/main.go:96`, `:113-117`) |
| `SHA256SUMS` | the existing file, extended to the kit (`server-release.yml:256`) |

**`kit.json`** holds:
- `kit`: the server version.
- `wire`, `e2ee` and `media`: currently 10, 1 and 1.
- `adapter_protocol`: starts at 1.
- The SHA-256 of every host, runner and vector file.
- One entry per scenario, with:
  - `id`: immutable, for example `auth.mfa.totp_enrol`;
  - `profile`;
  - `since` and `deprecated`: kit versions;
  - `platforms`: `bot` is Linux and macOS only, because the Bot runs behind a Unix socket.

**Scenarios** are `.scn` files in today's line language (`testkit/src/scenario/mod.rs:1-3`). It already has 36
scenarios and verbs for groups, joins, kicks, the clock, assets and calls (`parse.rs:6-299`). The kit adds product
verbs, among them `sign_up`, `sign_in`, `react`, `set_avatar`, `add_emoji`, `call_join`, `request_history`,
`bot_command` and `expect_refused`.

**Vectors** are `protocol/vectors/*.json`, as generated (`protocol/vectors/README.md`).

**Signing** uses a GitHub build-provenance attestation on every kit asset. It's the same keyless step the desktop
release uses (`desktop-release.yml:206-222`). The server release still reads no secret (`server-release.yml:10-11`); it
only gains `id-token` and `attestations` write permissions.

## Where it's published, and how a client pins it

- **Release assets, not OCI or Pages.** Releases are immutable once published (`server-release.yml:7-10`), so a kit
  can never change under a client. The kit is attached by the one `gh release create` call (`:304`). OCI or Pages
  would add a second place to trust and keep in sync.
- **Pin:** each client commits a `conformance.lock` naming:
  - the current and previous server tags;
  - the kit archive's SHA-256 for each;
  - the runner's SHA-256 for each platform.
- **Fetch:** `scripts/kit-fetch.mjs` runs `gh release download`, then checks `SHA256SUMS`, the lock and
  `gh attestation verify`. A mismatch fails, and it never falls back to "latest".
- **Bump:** when a `server release` run completes, a `workflow_run` opens one PR that moves the lock. The old current
  becomes previous, and the new tag becomes current.
- **Another repo later** copies the lock file and the fetch script. Nothing else is repo-relative.

## The scenario suite

**Profiles:**
- **`core`** (every client must pass it):
  - sign-up with password plus TOTP, and a second device;
  - the recovery key;
  - a community, a channel and a DM;
  - MLS join by Welcome and by external commit;
  - send and decrypt, edit, delete and reactions;
  - kick and readmit, key-package refill and resync;
  - history requests;
  - version refusal.
- **`assets`:**
  - soundboard;
  - avatars and server icons (kinds 1 and 2);
  - custom emoji (kind 3);
  - late-joiner snapshots;
  - a forged record refused.
- **`calls`:** start, SFU token, call-group epochs and key derivation, leave, AFK.
- **`bot`:** a Bot channel command and its sealed answer, role panels, a webhook.

**Seeding:**
- Only the runner calls `/debug/*`, as `host.rs` does today (`host.rs:322-334`). The adapter never learns the
  control URL.
- Other people in a scenario are played by the testkit's `TestClient` (`testkit/src/client.rs`), the reference peer.

**Adapter protocol 1** (JSON lines over stdin and stdout):
- `hello` returns the adapter's name, version, wire, profiles and the newest kit it knows.
- Each step is `{step, verb, args}`. The args use scenario labels ("alice", "general"), and only the adapter maps
  them to ids.
- The answer is `ok` with an `observed` object of enumerated keys (`decrypted`, `catalog`, …), or `refused` with a
  code, or `unsupported`.
- The desktop adapter is a small binary on `dilla-client`, the headless app layer, with no GPUI. It drives the same
  `Client` the app uses.

**"Conforms" means:**
- Every scenario passes that:
  - is in a profile the adapter claims;
  - runs on this platform;
  - has a `since` no newer than the adapter's kit;
  - is not deprecated.
- A newer scenario is `skipped (newer)` and never fails.
- `unsupported` on an older scenario fails.

`conformance-report.json` lists:
- the kit, wire, adapter and its version;
- per scenario: the id, the result, the failing step, the error code and the duration;
- nothing else.

## CI wiring

### Desktop: the new `conformance` job in `desktop-gpui.yml`

It runs on every desktop or shared change, against three kits:
- **kit@HEAD:** built from the commit, on Linux. A wire bump changes server and desktop in one commit.
- **Kit N:** fetched.
- **Kit N-1:** fetched.

| client wire vs kit wire | expected result |
|---|---|
| equal | conforms |
| client newer (kit from before a wire bump) | `version.refused` passes: the client reads the hello's older wires and stops before identify as `Refusal::InstanceOutdated` (`dilla-client/src/gateway/mod.rs:1041-1042`). The host would answer an identify with `E_VERSION` (`internal/gateway/session.go:576-588`). All other scenarios skip. |

**Correction to the brief:** after a wire bump, the desktop against N-1 expects *instance outdated*, not
`E_UPGRADE_REQUIRED`. `E_UPGRADE_REQUIRED` is the answer to an *older client*, so it belongs to the server job below.

Wires 8, 9 and 10 landed on 13, 15 and 16 December (`07-versioning.md:205-207`). For now, N-1 mostly proves the
refusal path.

### Server PRs: the new `conformance-released-desktop` job in `server.yml`

It runs on server or shared changes:
1. It fetches the last *published* desktop's `dilla-conformance-<v>-linux-x64`. That's a new, attested asset of
   `desktop-release.yml`.
2. It builds kit@HEAD. `go-harness` already has the inputs (`server.yml:465-505`).
3. It runs the released adapter against kit@HEAD:
   - **Same wire:** every scenario up to the adapter's kit must pass.
   - **The PR bumps the wire:** the adapter must reach `Refusal::UpgradeRequired` (`E_UPGRADE_REQUIRED`, close 4006;
     `gateway/mod.rs:1037-1040`), and the PR must carry the `07` bump and the `Wire:` line that `check:release-notes`
     enforces (`RELEASING.md:23-38`).

### What it slims

- **No more desktop job for a server change.** The `server-contract` rule that starts the desktop client shard
  (`ci-areas.mjs:64`, `:96-97`) is replaced by the server job above, so a server PR starts no `desktop-gpui` job.
- **Fewer builds on Mac and Windows.** The `gpui` legs fetch the prebuilt host instead of installing Go and building
  the host and the WASI core (`desktop-gpui.yml:176-256`). That cuts Mac minutes on every desktop PR.
- **`go-harness` becomes kit@HEAD with the reference adapter.**
- **Protocol suites move into scenarios, wave by wave.** These are gateway, http_sign_in, sync, keypackages, removals,
  history, avatars, soundboard, reactions and dms (`desktop-gpui.yml:555-575`). App-state suites stay: unread, notify,
  settings, search and drafts.

## Mobile

- **One UniFFI crate.** `dilla-mobile-ffi` exports `dilla-client`'s headless API through UniFFI. `dilla-client`
  already has `cfg` arms for iOS and Android (`clients/desktop/dilla-client/Cargo.toml:70-78`).
- **The same Rust adapter, on Linux.** Each app runs the full kit with that adapter, built for the host, on a Linux
  runner.
- **Thin Swift and Kotlin shims,** about 200 lines each. They run a `core` smoke subset of about five scenarios on one
  simulator or emulator, through the generated bindings. That proves bytes, errors and callbacks cross the binding
  layer, not the protocol again.
- **Each app tests on its own:**
  - UI and navigation;
  - push and background wake;
  - Keychain and Keystore (the `keyring` seams);
  - suspend mid-call;
  - audio and camera permissions;
  - store packaging;
  - accessibility.

## Versioning rules

- **Kit version = server version.**
- **Adding a scenario** is always allowed. Its `since` is the new kit, and older adapters skip it.
- **Changing a scenario's meaning** isn't allowed. Add a new id instead, and deprecate the old one. A fix to a scenario
  that was itself wrong is noted in the kit changelog.
- **A deprecated scenario** stays for two server releases and never fails a run.
- **The adapter protocol** doesn't bump for a new verb or an optional field. It bumps when something is removed or
  redefined, and a runner refuses an adapter protocol it doesn't speak.
- **Vectors are frozen per wire.** A bump adds cases and never edits an older wire's.

## Migration steps

1. **Adapter seam.** Split `Runner` (`testkit/src/scenario/run.rs:79`) from `TestClient` behind an adapter trait. The
   36 scenarios stay green.
2. **Runner.** Add a `kit-run` subcommand and `kit.json`. Redact `StepResult.detail` (`run.rs:26-31`) to codes only.
3. **Vectors from files.** The core compiles the vectors in (`core/dilla-core/src/vectors/mod.rs:89-95`). Add
   `run_all_from_dir`. The Go golden (`internal/mlswasi/testdata/vectors_suites.golden`) and the TS generator
   (`packages/protocol-vectors`) stay as they are.
4. **Kit build.** `scripts/kit-build.mjs`, the cross-builds and the attestations in `server-release.yml`, and the
   host's loopback-only guard. Prove it with a `0.0.0-dryrun` tag.
5. **Desktop adapter** binary, plus its Linux release asset.
6. **CI.** The `conformance` job, the released-desktop job, the lock file, `kit-fetch.mjs` and the bump workflow. Then
   drop the `server-contract` → desktop shard rule.
7. **Port the suites** in waves: `core`, then `assets`, `calls` and `bot`. Each wave lists the deleted `#[ignore]`
   tests next to the scenario ids that replace them.
8. **Docs:** `docs/dev/testing.md`, `RELEASING.md` and the area table in `CONTRIBUTING.md`.

**Ramp:** published releases can't gain assets, so the first kit ships with the next server release, and N-1 starts
with the second. Until then the N-1 leg is a skip with a notice.

## Costs and risks

- **Mac runners are scarce.** The kit runs on Linux on every PR. Mac and Windows run kit@HEAD `core` only, in the
  nightly and release tiers. Fetching the host should *save* Mac minutes overall.
- **The test host becomes a public asset.** That reverses `cmd/dilla-testhost/main.go:1-4` ("never built into a
  release"). Mitigations:
  - the host refuses a non-loopback `-listen`, `-control` or `-rtc-tls-listen`;
  - it prints a test-only banner;
  - a check pins that `install.sh` never names it.
- **Redaction drift.** A new verb's `observed` field could leak content. Mitigations: a closed report schema, and a
  test that pushes known secrets through every verb and greps the report.
- **`/debug/*` becomes part of the runner-to-host contract.** Both ship in the same release, but the routes now need
  a version.
- **Release time.** The eight new cross-builds add roughly 10 minutes on Linux runners to a server release.
- **The ports are the real work.** About 300 ignored tests feed the waves, and a port that drops an assertion fails
  silently. The per-wave list above is the guard.

## Answers (2026-12-16)

1. **kit@HEAD: yes** (Jonas). The desktop runs kit@HEAD, N and N-1, so a wire bump can merge in one commit.
2. **Mobile binds `dilla-client`'s headless layer** (Claude's call; Jonas: "idk"). HTTP, gateway, sync, the
   encrypted store and the crypto are shared through UniFFI. Swift and Kotlin do UI and platform only.
3. **`dilla-testhost` is published** as a server release asset (Claude's call; Jonas: "idk"). It listens on
   loopback only and refuses any other address; `install.sh` never names it.
4. **The kit lives in GitHub release assets** (Claude's call). N-1 starts from the second kit release.
5. **The server PR job gets the released desktop adapter** as an attested release asset (Claude's call).
6. **"Previous" means N-1 only** (Claude's call): with forced upgrades, older kits only test refusals.
7. **Mac and Windows run the kit nightly and at release, core scenarios only** (Jonas). Every PR runs it on Linux.
8. **A deprecated scenario stays for two server releases** (Claude's call).
