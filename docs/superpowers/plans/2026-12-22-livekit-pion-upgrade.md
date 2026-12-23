# LiveKit 1.14 / Pion voice-stack upgrade (server only)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** move dillad's embedded SFU from livekit-server v1.13.7 to v1.14.1, along with its Pion stack and dillad's own
TURN relay. The move ships in the next server release, beside the New Year desktop alpha (Jonas, 2026-12-22, target
30 Dec). Desktop alpha.45/46 clients, the Go bots and CT 144 must keep working unchanged. The wire version stays 10.

**Architecture:** dillad runs livekit-server as a library (`internal/sfu/livekit.go`: `config.NewConfig` →
`routing.NewLocalNode` → `service.InitializeServer`), on loopback behind the `/rtc` gate. Go ignores `replace` in
dependencies, so dilla's `go.mod` must copy LiveKit's fork replaces byte for byte. The bots (`cmd/dillabot`,
`cmd/dilla-mediabot`, `cmd/dilla-loadrig`, `internal/bot/music/livekit`, `internal/media`) use server-sdk-go in the same
module, so they get the same forks. dillad's TURN relay (`internal/server/turn.go`) is pion/turn used directly, and
LiveKit's own TURN stays off (`turn: enabled: false`). E2EE is dilla-sframe inside the clients, and the SFU only forwards
opaque frames.

**Tech stack:** Go 1.27.5, livekit-server / protocol / server-sdk-go, the pion forks `livekit/webrtc-pion` and `livekit/ice`,
upstream pion/dtls v4, pion/turn v5.1, pion/transport v5, pion/stun v4. Nothing changes on the desktop side (Rust `livekit`
0.11.0, vendored `webrtc-sys` 0.3.54 / `libwebrtc` 0.4.1 / `webrtc-sys-build` 0.3.21) or in npm (`livekit-client` 2.22.3).

**Evidence:** a scratch build on 2026-12-22 used `-modfile` plus an `-overlay` for the import changes, with no tracked
file changed. It established the facts below. The tasks quote its results.

## What was established (read before Task 1)

1. **The brief's target versions are not all reachable:**
   - **protocol v1.56.0 is impossible.** livekit-server v1.14.1 requires `github.com/livekit/protocol
     v1.56.1-0.20261215180639-74479d5d92ba`, and `go get protocol@v1.56.0` is refused. Use that pseudo-version. It is
     MVS's answer, the same kind of pin as B13.
   - **server-sdk-go v2.20.1 does not compile with LiveKit's forks.** v2.20.1 (2026-11-25, upstream PR #1097 "restore pion
     branches to upstream") goes back to upstream pion/webrtc on pion/dtls **v3**. LiveKit's `webrtc-pion v4.2.25-warp.5`
     is built on pion/dtls **v4**, and the replace is module-wide, so `transport.go:223-225` breaks with mismatched
     `SRTPProtectionProfile` / `elliptic.Curve` types. **Use v2.20.0** (2026-11-16): it is tagged, built on dtls/v4
     (v4.0.0-rc.8, which MVS lifts to v4.0.2) and on the same forks (warp.3 / warp.4). It compiles, and the Go E2EE tests
     pass with it.
   - **server-sdk-go main is not an option.** Its main (`v2.20.2-0.20261222101526-4ce024d5ce50`) pulls in
     `pion/webrtc/v5 v5.0.0-rc.2`, a release candidate in production code.
   - **pion/webrtc v4.2.30 is nominal.** The replace means the binary runs the fork `v4.2.25-warp.5`, whatever the
     `require` line says. Pin the require at **v4.2.26**, which is what livekit-server v1.14.1 requires, so go.mod does
     not suggest that upstream 4.2.27-4.2.30 is in the build.
2. **The replace set livekit-server v1.14.1 ships** (its go.mod lines 185-187):
   - `pion/webrtc/v4 => livekit/webrtc-pion/v4 v4.2.25-warp.5`;
   - `pion/ice/v4 => livekit/ice/v4 v4.4.8-warp.5`;
   - **no dtls replace**: `livekit/dtls/v3 v3.1.5-warp.1` goes. pion/dtls/v4 v4.0.2 is upstream. dtls/v3 v3.1.15 stays
     only as an indirect dependency.
3. **third_party/pion-turn has to go.** It is not a choice. The ice fork requires turn v5.1.2+ on transport/v5, and the
   backport is the 5.0.13 API on transport/v4. Its own `DILLA-PATCH.md` already says to remove it once LiveKit's stack can
   use the fixed release. The fix is upstream from v5.1.3 (pion/turn#619, `70eb89e`). Upstream ships the same regression
   test under the same name, `TestAddPermissionPublishesInitializedTimer`, which passed `-race -count=20` on v5.1.4.
4. **dilla's own code: what breaks** (`go build ./...` and `go vet ./...` with the new graph):
   - `internal/server/turn.go`, `export_test.go`, `turn_test.go`, `turncred_test.go`, `turncred2_test.go` and
     `turnfix_test.go` need only an import change: `pion/stun/v3` → `pion/stun/v4` and `pion/transport/v4{,/stdnet}` →
     `pion/transport/v5{,/stdnet}`. With that, the whole module builds, `CGO_ENABLED=0 go build -tags dillapins
     ./internal/deps` passes, and the static dillad grows from 82.1 to 86.7 MB (quic-go and webtransport-go arrive and
     stay unused; `webtransport.port` defaults to 0).
   - Tests fail to compile on the LiveKit metrics API: `RecordSessionJoinLatency`, `RecordSessionStartTime` and
     `RecordSessionDuration` now take the protocol as a `string`, and `RecordSessionStartTime` gained an `sdk` argument.
     This hits `internal/sfu/metrics_test.go:112-114` and `cmd/dillad/front_test.go:299`.
5. **Targeted test results with the new graph:**

   | Result | Packages or tests |
   | --- | --- |
   | Pass | `internal/media`, `internal/bot/music/...`, `cmd/dilla-mediabot`, `cmd/dilla-loadrig` |
   | Pass | The five race-gated E2EE tests: `TestALoopbackCellDecryptsEverything`, `TestTwoBotsDecryptEachOtherThroughTheSFU`, `TestGoPublisherToGoSubscriberDecryptsThroughTheSFU`, `TestTheSFUOfferCarriesOnlyTheDillaCodecs`, `TestPromotionAddsTheVideoSourcesAndDemotionRemovesThem` |
   | Pass | The TURN/SFU wiring tests in `cmd/dillad` (`TestTheRelayPeersFollowLiveKitsInterfaceWalk`, `TestStartSFU…`, `TestMedia…`) |
   | Pass | `internal/ops` under `-race` |
   | Not run locally | `internal/dillad`, `internal/api` and most of `cmd/dillad`: they need the dilla-core-wasi artifact. CI has it. |
   | **Fail** | Five behaviour tests, listed below |

   The five failures:
   - `internal/server` `TestAnExpiredCredentialStillBindsButCannotAllocate` (`turn_test.go:665`). pion/turn 5.1 answers an
     auth-handler refusal with **401 + a fresh nonce** (`internal/server/util.go:113-117`, v5.1.4), where 5.0.13 answered
     400. Past `max_allocation_age` the refusal still happens; only the code changed.
   - `internal/sfu` `TestRemoveParticipantsTakesTheDeviceAndItsShadows` (`grants_test.go:614`). 1.14's
     `CheckConnectLimits` checks the token's participant name at join. `sfu.Token` sets name = identity, and
     `max_participant_name_length` is 32 (`NameLimitBytes`), so the test's 39-byte `<device>#shadow` identity is refused.
     Production identities are device ids (32 hex characters, `internal/api/calls.go:653`), so they are unaffected. 1.14
     also removed `publish=<suffix>`, so LiveKit can no longer create the "shadows" G29 sweeps for.
   - `internal/sfu` `TestTheGoSDKSpeaksTheAdmittedProtocol` (`metrics_test.go:96`). `types.CurrentProtocol` is now 20; the
     Go SDK still sends 17.
   - `internal/sfu` `TestDistinctProtocolJoinsLeaveTheServedSeriesUnchanged` (`metrics_test.go:262`). LiveKit now buckets
     protocol labels ≥ `CurrentProtocol+32` as `"unknown"` (`ProtocolVersion.MetricLabel`), so protocol 3019 is never
     recorded under its own label.
   - `internal/sfu` `TestTheSignallingSchemaGoldenIsCurrent` (`schema_test.go:119,140`). The closure is now 108 messages
     and 33 enums (it was 106 / 30), so the golden is stale.
6. **Client compatibility (read from source):**
   - **The `/rtc` gate keeps admitting what it admits today:** 17 (server-sdk-go v2.20.0 `PROTOCOL = 17`, livekit-client
     2.22.3) and 18 (Rust `livekit-signaling` 0.2.0). 1.14 keeps every gate up to 17 unchanged.
   - **The one new client-protocol gate is `SupportsNegotiatedDataChannels` (v > 17).** It applies only with a single
     PeerConnection. The desktop leaves `single_peer_connection` at its default, `false`, so this path stays off for every
     installed client.
   - **The Rust SDK will now see server protocol 20.** `uses_negotiated_data_channels` also requires single-PC mode, so
     nothing changes.
7. **DTLS behaviour that does change for every client** (livekit-server 1.14 `pkg/rtc/transport.go:397-472`, fork
   `dtlstransport.go:476`):
   - **DTLS 1.3 is on.** The fork's default maximum is 1.3. There is no config knob.
   - **X25519MLKEM768 leads the curve list.** This applies to any SDK except UNKNOWN/ESP32, so it applies to Rust and Go.
     `EnableDTLSPQC` is hard-coded true (`service/roommanager.go:572`).
   - **The SFU now answers as the DTLS server** (`SetAnsweringDTLSRole(DTLSRoleServer)`).

   libwebrtc negotiates down to 1.2 / X25519 if it does not offer the new options. Whether it does is a runtime question,
   and the CI desktop call tests are what answer it.

## Global constraints

- **Logging:**
  - Never log E2EE content, keys, ids, identities, names, paths or URLs. LiveKit's log bridge (`internal/sfu/logbridge.go`)
    must keep dropping or redacting the same fields.
  - 1.14 adds log lines, for example "data blob stored" and data-channel attributes (#5116). Check that the bridge's
    allowlist does not pass new keys through verbatim.
- **Building and testing:**
  - Go: `TMPDIR=/home/thim/.cache/dg go build ./...` and `go vet ./...`. Locally, run `go test` only on the packages you
    touched. CI runs the full suites.
  - Rust is untouched. If a Rust check is ever needed, use `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo
    -- <cmd> --locked`.
  - Run `gofmt` on your own files.
- **Git:**
  - Commit with `git add <paths>` then `git commit -s --only <paths> -F <msgfile>`. Write message files under
    `/home/thim/.cache/dg/`.
  - Use the session's trailers.
  - No amend, rebase, stash, force-push or `--no-verify`. No `add -A`. No compound shell commands.
- **Shared worktree:** another agent edits `clients/desktop/**` (Rust) at the same time. This plan touches only `go.mod`,
  `go.sum`, `third_party/`, `internal/`, `cmd/`, `.github/workflows/server.yml`, `packages/media/scripts/` and docs. Never
  stage a path outside them.
- **Release:** no version bump or tag here. The server release rides the New Year alpha:
  - the desktop signed draft goes first, then publish, then the CT 144 upgrade within minutes (the release-together rule);
  - the server version is chosen at release time.
- **The desktop stays as it is:** no change to `Cargo.toml`, `core/vendor/**` or `packages/media/package.json`.

## Review focus

The five ways this is most likely to hurt a user:

1. **Old desktop clients fail to connect** (DTLS 1.3, the ML-KEM hybrid key share, or the flipped DTLS role):
   - the handshake fails or times out;
   - or it succeeds only after a HelloRetryRequest, and a ~1.2 KB key share fragments over UDP or TURN.

   The symptom would be "joined, but no audio" or a slow join on alpha.45/46. Proof: the desktop call suites below,
   against this server, on Linux, macOS and Windows.
2. **TURN relay regressions** in dillad's relay after the jump from pion/turn 5.0.13 to 5.1.4:
   - error responses are now signed;
   - auth refusals answer 401 with a nonce instead of 400, and a libwebrtc client re-authenticates once on a 401;
   - Send indications reject cross-family peers;
   - relay packet sources are validated.

   Any of these could break relayed calls, or open a quota or credential-expiry gap (SP-25, per-device allocation caps,
   revocation through `callrelay`).
3. **E2EE frames changed in flight:**
   - **What changed in the SFU path:** 1.14 touches packet-trailer stripping (#5125: H.264/H.265 aggregation NALU sizes),
     FlexFEC (#5306; off by default, keep it off), dependency-descriptor resync, screen-share layer picking from measured
     video sizes (#5127), and "skip blank video frames on close".
   - **The risk:** any of these that parses or rewrites a payload would corrupt dilla-sframe ciphertext. Desktops would
     then show undecryptable or frozen video, especially on H.264 screen share.
4. **Joins refused by the new limits:**
   - participant name ≤ 32 bytes, now checked at join;
   - `AddTrack` source/kind match;
   - SDP and signal-message size caps;
   - a 400 for `publish=`.

   A bot, test peer or future identity longer than 32 bytes would be refused. Every `sfu.Token` caller must mint a name
   of at most 32 bytes.
5. **Screen share / simulcast and the Bot:**
   - the forwarder changes (spatial switch hold, down-track seeding, dynacast ordering) could freeze a share or drop a
     layer;
   - the music Bot runs on server-sdk-go v2.20.0 over the new forks, and could stall or lose its first audio frame (the G3
     timing tests).

---

### Task 1: Move the module graph and drop the TURN backport (opus crypto/protocol review)

**Files:** `go.mod`, `go.sum`; delete `third_party/pion-turn/` (whole directory); `internal/server/turn.go`,
`internal/server/export_test.go`, `internal/server/turn_test.go`, `internal/server/turncred_test.go`,
`internal/server/turncred2_test.go`, `internal/server/turnfix_test.go`; `internal/server/demux.go` (comment only);
`.github/workflows/server.yml` (the "TURN permission timer backport regression" step); `internal/deps/deps.go` (comment:
"three pion replace directives" becomes two).

- [ ] **Edit the replace block of `go.mod` to exactly:**
  - `replace github.com/pion/webrtc/v4 => github.com/livekit/webrtc-pion/v4 v4.2.25-warp.5`;
  - `replace github.com/pion/ice/v4 => github.com/livekit/ice/v4 v4.4.8-warp.5`;
  - delete the `pion/dtls/v3` and `pion/turn/v5` replaces.

  Rewrite the comment above them: "copied verbatim from livekit-server v1.14.1's go.mod (lines 185-187)". Add the
  re-copy rule: on every livekit-server bump, diff its replace block and copy it.
- [ ] **Move the direct requirements:**

  | Module | Version |
  | --- | --- |
  | `livekit/livekit-server` | v1.14.1 |
  | `livekit/protocol` | v1.56.1-0.20261215180639-74479d5d92ba |
  | `livekit/server-sdk-go/v2` | v2.20.0 |
  | `pion/rtp` | v1.10.6 |
  | `pion/turn/v5` | v5.1.4 |
  | `pion/webrtc/v4` | v4.2.26 (see fact 1) |

  Run `go mod tidy`. Expect:
  - `pion/stun/v3` and `pion/transport/v4` leave the direct block;
  - `pion/stun/v4 v4.0.1`, `pion/transport/v5 v5.1.6` and `pion/dtls/v4 v4.0.2` arrive;
  - `mediatransportutil` moves to `v0.0.0-20261116220501-6af81419a977`, and `psrpc` to
    `v0.8.3-0.20261130174834-3a5e18b97e27`.
- [ ] **Replace the B13 comment block** with the new pair and why:
  - v1.56.0 is below livekit-server's floor;
  - v2.20.1 went back to dtls/v3 and does not compile against the fork;
  - v2.20.0 is the last tag on the fork line;
  - the next server-sdk-go that builds on dtls/v4 without webrtc/v5 is the one to move to.
- [ ] **Port the TURN relay to the new imports.** In the six `internal/server` files, change the imports only: `stun/v3` →
  `stun/v4`, and `transport/v4` / `transport/v4/stdnet` → `transport/v5` / `transport/v5/stdnet`. No logic change.
  - Re-read `turn.go` around lines 190-215 (the `relayNet` / `RelayAddressGenerator` net) and line 615 (the
    `ra.Method == stun.MethodAllocate` gate) against the v5.1.4 sources. The types now line up, but confirm the semantics
    of `RequestAttributes.Method` too.
  - Refresh the version references in comments: `turn.go:76` and `demux.go:47`. Check whether v5.1.4's `readListener`
    still asserts `*tls.Conn`. If it does, the "accepted loss" note stays, with the new version.
- [ ] **Fix `TestAnExpiredCredentialStillBindsButCannotAllocate`.** Assert the 401 that pion/turn ≥ 5.1.3 sends on an
  auth-handler refusal. Keep the point of the test: the auth handler refused, not the peer filter (403). Assert in
  addition that peer B got nothing.
  - Grep the other TURN tests for `error 400` and update each one the same way, with a comment that cites pion/turn
    `internal/server/util.go` (v5.1.4).
- [ ] **Delete `third_party/pion-turn/` and keep the CI step.** In `server.yml`, rename the step to "TURN permission timer
  race (upstream regression test)". The same command now tests upstream v5.1.4. Check that `scripts/check-ci-workflow.mjs`
  still accepts the step.
- [ ] **Verify** (local, touched packages only):
  - `go build ./...` and `go vet ./...`;
  - `CGO_ENABLED=0 go build -tags dillapins ./internal/deps`;
  - `go test -race ./internal/server/ ./internal/ops/`;
  - `go test -race github.com/pion/turn/v5/internal/allocation -run '^TestAddPermissionPublishesInitializedTimer$' -count=20`.
- [ ] **Commit:** "deps: livekit-server 1.14.1 with its pion forks; pion/turn 5.1.4 retires the TURN backport".

**Opus review (crypto/protocol):**
- the replace set matches 1.14.1 byte for byte, and no dtls/v3 fork is left in the build path (`go mod why
  github.com/pion/dtls/v3`);
- the TURN auth, quota and expiry semantics (SP-25, the per-device cap, revocation) are unchanged under 5.1.4;
- the pion/dtls v4 handshake settings the forks apply: max version 1.3, curve order, role, `InsecureSkipHelloVerify`.

### Task 2: LiveKit config, limits and the metrics/protocol guards (opus review of the gate and labels)

**Files:** `internal/sfu/config.go`, `internal/sfu/metrics.go`, `internal/sfu/metrics_test.go`, `internal/sfu/rtcjoin.go`
(comments), `internal/sfu/grants.go` and `internal/sfu/grants_test.go`, `internal/sfu/livekit.go` (comments),
`internal/sfu/schema_test.go`, `internal/sfu/testdata/livekit-signal-schema.json`,
`packages/media/scripts/check-protocol-schema.mjs`, `cmd/dillad/front_test.go`, `internal/sfu/logbridge.go` (only if the
audit finds a new key).

- [ ] **Config (`config.go` `YAML()`):** keep strict mode. Every rendered key still exists in 1.14.1, which the build plus
  `config.NewConfig(yaml, true, …)` in `TestStartSFU…` prove. Decide each new key explicitly, and write the reason in the
  comment:
  - `limit.max_lk_attributes_size`: leave it at its default of 2048. Only LiveKit agent and server code sets `lk.`
    attributes; dilla grants no attribute updates and mints only `dilla.*`. `0` would disable the limit, so never render
    0.
  - `limit.max_data_tracks_per_participant`: leave the default of 20. 0 would mean unlimited, and dilla's call tokens
    carry no data grant anyway.
  - `webtransport`: leave it unset (port 0, no listener).
  - `token_revocation`: leave it unset.
  - FlexFEC: leave it unset (off).

  Update the comment "Every key exists on LiveKit v1.13.7's config structs" to v1.14.1.
- [ ] **Metrics (`metrics.go`):**
  - Re-audit `liveKitFamilies` against 1.14.1's `pkg/telemetry/prometheus`.
  - `session_start_time_ms` gained a client-written `sdk` label. Either close it to `clientSDKs` or leave it aggregated
    away (unlisted). Record which, under the SFU-1 list in the comment.
  - Check that every listed family still exists with the listed labels (1.14 removed `jitter` and added others), and that
    no new client-written label reaches a served family.
  - Refresh the `file:line` citations in the comment to 1.14.1 lines, or drop the line numbers.
- [ ] **Tests:**
  - `metrics_test.go:112-114` and `front_test.go:299`: pass the protocol as a string (`strconv.Itoa`), and pass an SDK.
  - `TestTheGoSDKSpeaksTheAdmittedProtocol`: assert `lksdk.PROTOCOL == ClientProtocol` and `types.CurrentProtocol >=`
    every admitted protocol (the server must be at least as new as each admitted client). Drop the equality with
    `CurrentProtocol`.
  - `TestDistinctProtocolJoinsLeaveTheServedSeriesUnchanged`: feed values below `types.MaxProtocolVersion` (for example
    21…51) plus one value above it that must land as `"unknown"`. The point stays: what dillad serves does not grow.
- [ ] **`rtcjoin.go`:** `ClientProtocols()` stays `{17, 18}`. Update the comments to name server-sdk-go v2.20.0 and
  livekit-server v1.14.1 (`CurrentProtocol = 20`). Add a line on `SupportsNegotiatedDataChannels` (v > 17, single-PC
  only): the desktop runs dual-PC, so the path is unused.
- [ ] **G29 (`grants.go`, `grants_test.go`):**
  - Keep `RemoveParticipants`' shadow sweep as defence in depth.
  - Rewrite the comment: 1.14 rejects `publish=` with a 400, so LiveKit no longer creates shadows.
  - Change the test so its shadow participant joins with a token whose name is at most 32 bytes. Mint it in the test,
    keeping the long identity. It must still prove that the sweep takes the device and its shadows and nobody else.
- [ ] **Name-length audit:** list every `sfu.Token` caller (`internal/api/calls.go:653`, `internal/sfu/remote.go`,
  `internal/dillad/dilladtest/sfu.go:282`) and every identity the desktop tests send to the test host's debug-token
  endpoint (`clients/desktop/dilla-media/tests/support/live.rs:170,196`, `dilla-client/tests/calls.rs:1963,2210`, the web
  peer in `e2e/media/support/testhost.ts`).
  - Any identity over 32 bytes would now be refused at join.
  - If a test identity is longer, cap the *name* in `dilladtest` (not in production `Token`).
  - Do not edit the Rust tests; the other agent owns them. Report any long identity instead.
- [ ] **Schema golden:**
  - Run `go test ./internal/sfu/ -run TestTheSignallingSchemaGoldenIsCurrent -update-golden`, then set the G39 counts to
    108 / 33.
  - Diff the golden. For each new Go-only field or enum value, add it to `GO_ONLY` in `check-protocol-schema.mjs` with a
    one-line reason ("not sent by livekit-client 2.22.3 nor read from it by dilla").
  - Update the gap G39 comment there (it says "livekit-server v1.13.7").
  - A field-number *conflict*, as opposed to an addition, stops the task: report it.
- [ ] **Log bridge audit:** grep 1.14.1's `pkg/rtc` and `pkg/service` for new structured keys that `logbridge.go` would
  pass, for example the data-channel attributes in #5116 and the data-blob log in #5252. Redact any that can carry an
  identity, name or attribute value. Pin the redaction with a test only if code changes.
- [ ] **Verify:** `go test ./internal/sfu/... ./cmd/dillad/ -run 'Metrics|Protocol|Schema|Remove|Config|Front'`,
  `node packages/media/scripts/check-protocol-schema.mjs`, `go vet ./...`.
- [ ] **Commit:** "sfu: LiveKit 1.14 limits, protocol and metrics guards follow the upgrade".

**Opus review:**
- the `/rtc` gate still admits exactly 17 and 18;
- the served metric label sets stay closed (SFU-1);
- no new log key leaks an identity;
- the schema additions are additions only.

### Task 3: Comments, docs and the SFU version references

**Files:** `internal/sfu/livekit.go`, `internal/sfu/spike_go_publisher_test.go`, `internal/media/media_test.go`,
`internal/sfu/webhook_test.go`, `internal/testports/testports.go`, `cmd/dillad/front.go` (every "v1.13.7" or LiveKit
`file:line` citation); `docs/user` or `deploy/` only if they name the LiveKit version (grep first); the server release notes
draft (the coordinator owns release notes, so hand it the text).

- [ ] Grep `v1.13.7`, `1.13.7`, `v5.0.13`, `dtls/v3` and `warp.1` outside `docs/spikes/`, which is historical and stays.
  Update each reference to the version in the build, or drop the line number. Test names cited in comments must exist.
- [ ] **Release-note text for the server release (to the coordinator):**
  - LiveKit SFU 1.14.1, which carries LiveKit's December security fixes (#5335);
  - DTLS 1.3 with a post-quantum hybrid key exchange where the client supports it;
  - the TURN relay on pion/turn 5.1.4;
  - no client update needed.
- [ ] **Commit:** "docs: LiveKit 1.14.1 references".

### Task 4: CI proof on the branch (no code)

- [ ] **Push.** `server.yml` covers:
  - `go-*` shards (full `go test -race`, including `internal/api` callrelay, callgrants and callevents);
  - `go-checks` (the race-gated E2EE tests above, the TURN timer step, `dillapins`, the static build);
  - `go-native` (`cmd/dillabot` and the Bot under `-race`);
  - `go-harness`, `go-lint`, `go-vuln`.

  `desktop-gpui.yml` runs `gpui-linux` shard `client` on a PR, because `go.mod` is in the `server-contract` area. That
  covers `dilla-client --test calls` and `dilla-media --test live --test call --test e2e_call --test capture --test
  app_audio`: real Rust/libwebrtc clients against this tree's dilla-testhost SFU, which is the same media stack as
  alpha.45/46.
- [ ] **Dispatch `desktop-gpui.yml` on the branch with tier `nightly`**, which a PR does not run on its own. It adds:
  - the macOS call tests (`dilla-client --test gateway --test http_sign_in --test calls`, `dilla-media --test live --test
    e2e_call --test capture`);
  - the Linux `bot` shard (the G3 Bot timing tests);
  - the Windows packaging.

  This is the proof for Review Focus 1, 3 and 5 on all three platforms. Mac runners are scarce over the holidays, so
  dispatch it as soon as Task 1 is green.
- [ ] On the first failing job, find the root cause and fix it in the task that owns the file. Don't wait for the full
  run.
- [ ] Read Copilot's PR comments and verify each one before merge.

### Task 5: Live check on CT 144 after the release (Jonas's hands-on)

- [ ] **After the server publishes and CT 144 upgrades (Homelab session):** a call between an alpha.46 desktop and the New
  Year alpha:
  - voice both ways;
  - camera;
  - an H.264 screen share with share audio;
  - the Bot playing a track;
  - one leg forced through dillad's TURN (for example, UDP blocked on that machine).
- [ ] In the connection-stats panel, note the transport line if it shows the DTLS version or cipher. This is information,
  not a gate.

**Rollback:**
- Revert the merge commit(s) of Tasks 1-3 and release a server patch. The tree goes back to 1.13.7, the three old
  replaces and `third_party/pion-turn`, with no client action.
- There is no data or migration in this change: LiveKit state is in memory, and the wire stays at 10.
- If only DTLS interop with libwebrtc breaks, the fallback is livekit-server **v1.13.11**:
  - it stays on dtls/v3 (`webrtc-pion v4.2.18-warp.7`, `dtls v3.1.5-warp.3`, `ice v4.4.0-warp.3`, transport/v4, turn
    5.0.13, so the TURN backport stays);
  - but it lacks 1.14.0's security fixes, which LiveKit recommends every ≤ 1.13.11 deployment take.

  Treat it as a stopgap only.

### Not in this plan (stays where it is)

- **Desktop Rust `livekit` 0.11.0, `livekit-net` 0.2.0, vendored `webrtc-sys` 0.3.54 / `libwebrtc` 0.4.1,
  `webrtc-sys-build` 0.3.21:** they stay. The server speaks protocol 17/18 and negotiates DTLS down, and the installed
  alpha.45/46 must work unchanged anyway. Moving the client stack is its own change. It is blocked on the vendored
  frame-hook patch and the prebuilt libwebrtc tag.
- **npm `livekit-client` 2.22.3:** it stays. It is a test-only web peer now; the browser client is gone. 2.26.3 sends
  protocol 18 and defaults to single-PC. With 1.14 that switches on negotiated data channels and moves the schema-check
  baseline (`@livekit/protocol` 1.50.4), so bump it after this release as its own change. Until then, 2.22.3 doubles as an
  "older client" probe against 1.14.
- **The race-gated video tests** ("pinned LiveKit race"): the detector conflict may be fixed in 1.14. Retrying them under
  `-race` is a follow-up, not part of this change.
