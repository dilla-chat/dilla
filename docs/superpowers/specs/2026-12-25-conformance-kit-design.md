# Conformance kit and the wire rule: design

**Status:** Draft for the owner's approval. Written 2026-12-25 against `fix/winter-followups` (be2187646).
**Builds on:** `2026-12-16-conformance-kit-design.md`, which carries the owner's decision and eight answers (two of
them the owner's own words, the rest calls made for the owner). That page left "compatibility across wires" out on
purpose. This page opens it, because the kit is worth little without it, and makes the kit smaller.

## Intent and why

The server and its clients are tested together, from one commit. That proves "this app works with this server". It does
not prove what people really run: an app of one version against a server of another. Every self-hosted instance is
updated when its operator gets to it, and an app from a store is updated when the store and the phone get to it.

The kit answers that. Each server release ships its test server, its scenarios and the protocol vectors as one versioned
package. Each client runs that package in its own CI, against the current and the previous server.

Reading the code turned up the harder half. **A client speaks exactly one wire version, and so does the server.** When
they differ, the only thing a kit can prove is that the refusal is polite. So the owner has to choose what happens to a
phone on the day the wire changes. That choice is decision 1, and the rest of this page follows from it.

## Open decisions for the owner

Section "The wire question" has the reasoning behind 1 to 5.

**1. What happens when the wire changes?**

| option | what people see | cost |
|---|---|---|
| (a) the server accepts N and N−1 for a window | old apps keep working, but not for new kinds of content | high: the server, the store and every shared group carry two wires at once, and it does not work without (c) |
| **(b) clients ship first and speak N and N+1** | nothing, if they update within the waiting time | medium: each client carries two wires; a new wire reaches people weeks after it is built |
| (c) no number; every addition is negotiated | old apps show "update to see this" on new content | high, and for good: readers must accept what they do not know, and every feature adds a combination to test |
| (d) keep today's rule | phones are locked out on wire days until their store approves the app and the phone installs it | nothing to build; Windows already pays it |

Recommendation: **(b)**. An instance is on one wire at a time, so encrypted groups never mix wires, and the server stays
nearly as simple as it is.

**2. How long are the two waits?** (i) From the day the new app is live in every store until the server release with the
new wire. (ii) From that server release until apps may drop the old wire. Longer waits lock fewer people out and make
wires rarer: a client that speaks at most two wires cannot start a third until (ii) has passed.
Recommendation: **14 and 30 days until 1.0, then 14 and 90**. Two weeks should cover a store review and automatic updates (not measured), and
three months is a fair time to ask of someone who runs a server at home.

**3. When does the rule start?** With the first phone app, or with the next wire (11).
Recommendation: **with wire 11**. Windows ships only through the Microsoft Store, where certification takes hours to
days, so Windows people are locked out on wire days already (`RELEASING.md`, "What a hold does not do").

**4. What happens to the promise in `protocol/07-versioning.md`?** § Negotiation says both sides MUST support the current
version and the two before it for 12 months. A later paragraph sets that aside "before the first public release". So the
promise comes into force by itself at 1.0, and nothing implements it.
Recommendation: **replace it with the rule from 1 and 2 before 1.0**, because a promise of three wires for a year costs
far more than (b) and nobody has asked for it.

**5. May a security fix skip the wait?** A flaw in the wire itself may need every old app shut out the same day.
Recommendation: **yes, on the owner's explicit go, named in the release notes**. The forced refusal exists today and stays.

**6. Does this page replace the one of 2026-12-16?** It keeps the owner's answers there: the desktop runs the kit from its
own commit as well as the released ones, every pull request runs it on Linux, and Mac and Windows run core scenarios
nightly and at release only. It changes these points, most of them that page's own calls:

| 2026-12-16 | here | why |
|---|---|---|
| a released runner binary for four platforms, and a JSON protocol to each client's adapter | the runner is a Rust crate at the client's commit; no runner is released | every planned client is built on the shared Rust client |
| test servers released for four platforms | Linux x64 first; macOS when the iPhone app needs it | nothing else would fetch them |
| "previous" is the previous release only | also the last release of the older wire, while clients still speak it | under (b) old wires must work, not only be refused |
| a released desktop test binary, as a new release file | built from the desktop tag in CI | no change to the desktop release |
| about 300 tests are ported | about 40 to 60 scenarios (an estimate) | most of those tests are not about the server |

Recommendation: **yes**. Two pages with different kits would be worse than either.

## What exists today

- **One wire.** `WireVersion = 10` (`internal/auth/session.go`). The same number is written again in
  `core/dilla-core/src/lib.rs` (where only a test and the release-notes check read it), in the client's
  `gateway/mod.rs` (`WIRE_PREFERENCE`) and `http/routes.rs` (`NEGOTIATE_OFFER`), in `testkit/src/ds/remote.rs`, in
  `internal/bot/client/models.go` and in a `CHECK` on the sessions table.
- **Refusal works in both directions.** An older client gets `E_UPGRADE_REQUIRED` (426, or gateway close 4006). A newer
  client reads the server's list first and stops with "instance outdated" (`Refusal::InstanceOutdated`).
- **Negotiation exists and is unused.** Both sides exchange lists and pick the highest common number. Until wire 6 the
  server offered `[5,4,3,2]`.
- **"Within minutes" is the rule, not the record.** The three wire releases of December were 16 minutes, 3 h 53 min and
  9 h 10 min apart (0.3.0 and alpha.38; 0.4.0 and alpha.41; 0.5.0 and alpha.43, by the releases' publish times).
- **Behaviour changes without a new wire.** Nine rows of wire 10 in `07-versioning.md` are marked "Behaviour change (no
  version bump)", all from 24 and 25 December. Nothing runs today's client against yesterday's server to see whether it
  copes.
- **The test server** is `cmd/dilla-testhost`: a real instance on a clock the test moves, with a second listener for
  `/debug` routes (clock, kick, seed, snapshot and restore, media server faults). **The build tag does not guard those.**
  They live in the package `internal/dillad/dilladtest`, and `TestTheReleaseBinaryDoesNotLinkTheTestHelpers` fails if
  `dillad` ever links it. The tag `dilla_testhost` adds only the test releases feed (and, in the Bot, fixture music).
- **Host tests.** 474 tests in 63 files under `clients/desktop` are marked as needing the test server: 310 in
  `dilla-client`, 132 in `dilla-desktop`, 32 in `dilla-media`. They start it through
  `clients/desktop/dilla-client/src/testing/host.rs`, not through `testkit`, and take its path from `DILLA_TESTHOST`.
- **A scenario language exists**, with 36 scenarios in `testkit/scenarios/`. They drive bare MLS peers ("commit", "join by
  Welcome"), which prove the server. A real client does those steps by itself, so it cannot be driven by them.
- **Vectors:** nine files in `protocol/vectors/`. The core compiles seven of them in; Go tests in `internal/` read them
  from the tree. The `vectors` job checks that the generated ones are current and runs the core's reader.
- **Releases.** A server release is nine files plus `SHA256SUMS`, created in one step by a workflow that runs **from the
  tag** (on a commit of `main`), with no secret and no attestation. Only the desktop's signing runs from `main`.
- **Time.** On 25 December the Linux client shard took 16 to 18 minutes, about 10 of them tests. Building the test server
  and the WASI core took 1.5 minutes of that, with a warm cache.

## Goals

1. A change to a client that breaks it against a server people run fails before merge.
2. A change to the server that breaks an app people have fails before the server is tagged.
3. A wire change locks out nobody who updates within the waiting time.
4. A phone app adds its binding and its screens to CI, and nothing about crypto or protocol.
5. The whole kit adds one Linux job to a desktop pull request.

## Non-goals

- Not a load rig, not a UI test framework, not a certification programme for other people's clients.
- No audio or video. Call scenarios stop at signalling and keys; `dilla-media`'s live tests stay where they are.
- No second protocol implementation in Swift or Kotlin.
- No support for more than two wires at once.
- No repository split. "What this buys later" says what would make one cheap.

## Anti-goals

- **No test hook reaches a production binary**, and no production `dillad` is under test by accident.
- **No secret or content in kit output.** Reports hold scenario names, step numbers, error codes and times. Never message
  text, keys, invite codes, names, addresses, ids or paths.
- **No gate that people learn to re-run.** A scenario that is not steady does not gate.
- **No weaker signing.** No tag workflow gains a secret or an environment.

## Constraints

- One repository, with CI, tags and release notes per product (decided 2026-12-09).
- Each server release ships the kit; each client runs it against the current and the previous server (decided 2026-12-16).
- A published release cannot change, so the kit must exist before `gh release create`.
- The server never sees content or keys. It cannot rewrite a new message for an old app.
- Mac runners are scarce.

## The wire question

**What forced the last four wires.** It was never a route. Each time an older core refuses something that *another
person's app* writes into a shared, encrypted group:

| wire | what the older core refuses |
|---|---|
| 7 | a history message (upload class 2): the whole page of messages fails to decode, so the channel stops loading |
| 8 | the server assets group (group kind 4) |
| 9 | icons and profile pictures (asset kinds 1 and 2), and one new message type in every DM |
| 10 | custom emoji (asset kind 3) and longer reactions |

The strictness is deliberate: `protocol/04` says an unknown type MUST be refused. And the server cannot help, because it
cannot read what it would have to translate. That decides most of what follows.

**What each option means**

| | (a) server takes N and N−1 | (b) clients speak N and N+1 | (c) negotiated steps | (d) as today |
|---|---|---|---|---|
| `dilla-core` | must learn to tolerate unknown content first, so (c) comes along | writers are told the instance's wire and write only what it allows; readers accept both | every reader tolerates the unknown and keeps its bytes, to read again after an update | nothing |
| server handlers | every wire check becomes a range; answers in two shapes; rows filtered for each session | one active wire, as now; new code waits behind it until the switch | one check for each capability | nothing |
| store | rows that some readers must not get | one migration early, as now | a set of capabilities for each device | nothing |
| Bot | may differ from people's wire again, as before wire 6 | nothing: it ships with the server and speaks its wire | joins the capability sets | nothing |
| encrypted groups | mixed: senders hold back until the last old device leaves, so one forgotten phone holds a group back | never mixed: every device on an instance is on that instance's wire | mixed for good | never mixed |
| the kit | two wires on each server, and mixed groups on top | the client against an N server and an N+1 server | pairs of capabilities, sampled | one pair, and the refusal |

**Why (b) fits dilla.** Groups never cross instances: `instance_id` is part of every group's binding, and a client
refuses one that does not match. So "which wire?" has one answer for each instance, at each moment. App versions in a
group may differ; the wire in it does not. The switch happens when the operator installs the new server: apps reconnect,
see `[11]`, and go on. Someone in two communities on two instances is on two wires, one for each connection.

**What (b) costs, plainly**

- **Waiting.** A feature that needs a new wire reaches people at least two weeks after it is built. Wires 6 to 10 came
  within 40 days. Under this rule that is not possible: with 14 and 90 days, about three wires a year fit. Features must
  be collected into a wire, or built without one, as many are (20 rows of the change table are marked additive).
- **Freezing early.** The new wire is fixed when the first app that speaks it ships, before any public server does. A
  mistake found in the wait means another wire, or a corrected app and a new wait. The kit's test server on the coming
  wire is the main defence.
- **The server prepares in the dark.** Server fixes are released from `main` during the wait. So `main` must still serve
  N while it holds the code for N+1, behind one switch. Today's `-wire` flag only changes the *offered* number, while
  other checks compare with the constant. Those checks must all read the active wire.
- **Two wires in the client.** The code for the old wire is deleted when wait (ii) ends. A check keeps the list at two.
- **Devices of one person.** A new app also writes things that the same person's older app reads: synced settings, the
  history archive, shared history. "Write only what the instance's wire allows" must cover those too.

**What it does not solve.** Someone who does not update in time is refused, as today. An operator who stays on the old
wire past wait (ii) sees "instance outdated" in new apps. And `e2ee_version` is a separate number: `protocol/01` and `07`
say a group is never moved to a new one but re-created. The same order works for it (clients first), but it needs its own
design. No code that re-creates groups for that reason was found (unverified beyond a search).

**A trap for the builder.** After the switch, a saved session still carries the old wire and is told
`E_UPGRADE_REQUIRED` until it negotiates again. An app that speaks both must negotiate first, and show "Update dilla" only
when the instance's list holds nothing it speaks.

If the owner chooses (d) instead, the kit below still works and still catches changes of behaviour within a wire. Its older
wire leg then proves the refusal only. (a) and (c) need more scenarios than this page plans.

## Approaches considered

**A. Scenarios as data, one runner in Rust, a driver on the shared client. Recommended.** The kit carries the test server,
the scenarios and the vectors. The runner and the driver are a crate at the client's commit.
*For:* small to publish; a scenario stays as it was when its server shipped; the phones reuse the driver.
*Against:* a client not built on the Rust crates could not use it as it is. None is planned.

**B. Scenarios as data, and a released runner that talks JSON to any client.** The design of 2026-12-16.
*For:* any language can join; a released app can be tested without rebuilding it.
*Against:* a second protocol to version, and binaries for four platforms, for clients that do not exist.
The one part worth having, a second client in another process, comes in step 4 of the migration.

**C. No published kit: CI builds the older server from its tag.** One repository makes this easy, and it costs under two
minutes on a warm cache.
*For:* nothing to publish or verify.
*Against:* it is not what was decided. It puts Go and the WASI core in every phone's CI, and tests a rebuilt server, not
what was released. It is the right way to **start**, though, because no release carries a kit yet.

## The design

### What the kit is

One file on each server release: `dilla-kit-<version>-linux-amd64.tar.gz`, where `<version>` is the server's. It holds:

- `kit.json`: the kit's version, the active wire and any prepared one, the `e2ee` and `media` numbers, the version of the
  `/debug` routes, and a SHA-256 for every file below;
- `dilla-testhost` and `dilla_core_wasi.wasm`, built from the release's commit;
- `scenarios/`, `vectors/`, and the licence texts.

The Bot's files are already on the same release; the Bot scenarios fetch them when they arrive (step 4). A
`darwin-arm64` file joins when the iPhone app's simulator test needs one. A container image would be a second place to
publish and to trust, for no gain.

The name says kit, not server, so nobody installs it. The test server refuses any address that is not loopback for its
listeners, and prints that it is for tests. `install.sh` picks files by exact name, so an extra line in `SHA256SUMS` does
not reach it.

### The scenario format

The line language of `testkit/src/scenario/`, with a second set of verbs at the level of a person using an app:

```
# A member who was away longer than the server keeps messages comes back and reads new ones.
id sync.catch_up_after_prune
since 0.6.0
profile core
person ada
person bo
community guild owner=ada members=bo
bo offline
ada sends general "before"
clock +31d
bo online
expect bo general gap
ada sends general "after"
expect bo general "after"
```

- A scenario is a fresh instance, some people with one or more devices, steps, and what each person should then see.
- `expect` waits for a state with a limit. There is no "sleep"; time moves only through the test clock.
- `id` never changes meaning. A changed expectation is a new id, and the old one is dropped from the next kit.
- Verbs are only added. One may go when no kit in use has it.
- Against a released server the runner plays **that server's** scenarios, not today's.
- The 36 scenarios of today stay as they are. They test the server and stay in `go-harness`.

### The driver: what a client must be able to do

One Rust trait, implemented once on `dilla-client`'s `Client`. Names are the scenario's labels, never ids.

| area | operations |
|---|---|
| account | sign up with password and second factor; sign in; enrol a second device; restore with the recovery key; sign out |
| connection | go online; go offline; restart from the stored state; report the wire in use or the refusal |
| people and places | create a community; invite; join; create a channel; open a DM; remove, ban and readmit a member; change a role |
| messages | send; edit; delete; reply; react; attach a file; remove as a moderator |
| calls | join; leave; report who is in the call and that the keys match. No media |
| assets | set a picture; add an emoji; add and play a sound |
| Bot | run a command; press a role button |
| observing | the messages of a channel, with gaps; reactions; members; unread counts; the last error code |

The runner owns the rest: it starts the server, moves the clock and calls `/debug`. The driver never learns the control
address, so a client cannot come to depend on it.

### Which of today's tests move

A test becomes a scenario when a change **in the server** could break it and a person could notice.

- **Move** (parts of `gateway`, `http_sign_in`, `sync`, `dms`, `reactions`, `removals`, `readmit`, `keypackages`,
  `history`, `avatars`, `emoji`, `soundboard`, `calls`): sign-in, joining, sending, catching up, removal and return.
- **Stay with the client:** tests that inject a failure, open the store, or check drafts, search, notifications or
  settings.
- **Stay with the desktop:** everything in `dilla-desktop/tests` (screens) and `dilla-media/tests` (sound and video).

A test is deleted only in the change that adds its scenario, and that change lists the pairs. The first kit needs about
20 core scenarios.

### What a phone app runs

1. **The full kit: nothing new.** The shared client passes it on Linux once, for all apps. An app pins the commit of the
   shared client it is built on, and that commit's kit run must be green.
2. **The binding, on one simulator or emulator:** about five core scenarios (sign up, join, send and receive, restart,
   refusal) through the generated Swift or Kotlin binding. This proves that bytes, errors and callbacks survive the
   crossing. Android can run on Linux. iPhone needs a Mac, so nightly and at release only.
3. **Its own tests:** screens, push, the system keychain, being suspended, permissions, packaging.

### Which servers a client meets

| server | what it proves | where |
|---|---|---|
| **this commit**, active wire | the change is consistent with itself | every pull request |
| **this commit**, coming wire, while one is prepared | the app is ready before it ships | every pull request |
| **current release** | the app works with what operators should run | every pull request |
| **previous release** | the app works with what many still run | every pull request |
| **last release of the older wire**, until wait (ii) ends | apps still speak it | nightly and release |

Often two rows are the same release, and it runs once. "Previous" is the server release before the current one by
version, without prereleases and dry runs.

The other direction is one job in `server.yml`: the newest published desktop's shared client, built from its tag, plays
**its own** commit's scenarios against this commit's server. It replaces the desktop client shard that a server change
starts today (the `server-contract` area). A server change that needs a newer app than the published one then fails here,
which is the point. It can start once a published desktop's tag holds the runner.

A change that prepares a new wire keeps passing, because the active wire has not moved. The switch itself is a change of
its own: it passes only when the published app already speaks the new wire. That turns the first wait into a check.

### CI: jobs, time, trust

- **`gpui-linux-x64-kit`**, one more Linux shard in `desktop-gpui.yml`, for desktop and shared changes. It builds this
  commit's test server, fetches the released kits and runs the core scenarios against each, then the vectors. Aim: 15
  minutes; hard limit: 30. Both are estimates. If it passes 20, the owner is asked whether the previous release may
  move to nightly.
- **`released-client`** in `server.yml`, Linux, for server and shared changes. Aim: 15 minutes (estimate; the build from
  the tag has not been measured).
- **Mac:** nothing in a pull request. In the nightly and release tiers the existing Mac leg runs the core scenarios
  against this commit's server, *in place of* the `gateway` and `http_sign_in` suites it runs now. The Mac's
  call tests stay. Windows runs the core scenarios too, where it runs no such test today.
- **Fetching.** `conformance.lock` in the repository names each release used, its wire and its kit's SHA-256. The fetch
  checks the digest against the lock, then the attestation: made by `server-release.yml`, for that tag. It never falls
  back to "the newest". Only the download is retried.
- **Vectors.** The core compiles its vectors in, so a released kit's vectors need a reader that takes files. A vector may
  not change within a wire; the job compares the two sets and says which case moved.
- **Flakiness.** A scenario enters the gate after 20 green nights in a row. A failed scenario is not retried. One that
  fails without a cause in the change goes on a short list in the repository, with a date: it still runs and reports, does
  not gate, and after 14 days the check fails until it is fixed or removed.
- **The right server.** The runner starts the server itself, from the path and digest in `kit.json`, and refuses to go on
  unless `/debug` answers.

**A few scenarios against the real `dillad`: yes.** The test server is built from other wiring than `dillad`, so a fault
in `dillad`'s own start-up is invisible to the kit. When a server release is built, about five scenarios that need no
clock run against the amd64 `dillad` that is about to be published, on loopback. There the runner refuses to go on if
`/debug` *does* answer.

### The release flow

**`server-release.yml`:**

- a new job `kit` builds the archive with `CGO_ENABLED=0`, runs the smoke scenarios against the built `dillad`, and
  attests the archive. The job gets `id-token: write` and `attestations: write`. The workflow still has no secret and no
  environment;
- `release` waits for it, puts the file and its checksum with the other nine, and publishes all in the one
  `gh release create`. The count of nine files, the pinned action list in `scripts/check-ci-workflow.mjs` and the
  generated table of changed files all learn the tenth. The table calls it a test package that operators can ignore.

**The `Wire:` line.** The server's notes keep one number, the active wire, and the check compares it with the code and with
`kit.json`. The desktop's notes list what the app speaks, for example `Wire: 10, 11`. The rule that a wire change needs
a `Server:` line goes, because the app now goes first. The hold stays for releases that need it for another reason.

**The desktop release gate** needs no new kind of proof. It already asks for a green nightly or release run on the tagged
tree, and the kit job is part of that run through `desktop-gpui-ok`. It gains one check: the lock's current release is the
newest published server release. Otherwise a green run could prove an old pair.

**The server release gate** stays as it is; `released-client` is one of the jobs behind `server-ok`. For a release that
switches the wire, `server-release.yml` also checks the first wait: some published desktop that speaks the new
wire must have been public for that long. GitHub knows only its own publish times, so **being live in every store is
confirmed by a person**, in a step of `RELEASING.md`.

**`RELEASING.md` must say:**

- after every server release, move the lock with one command, in the next pull request. (A pull request that a workflow
  opens starts no CI here, as `rust-toolchain-bump.yml` notes, so a person does it);
- a new section, "Change the wire", in five steps: prepare, ship the apps, wait, switch, remove the old wire;
- how the owner skips the wait for a security fix, and what the notes then say;
- what to do when the kit job fails after the tag but before the release: nothing is public, so fix it and use the next
  version.

Signing does not change. The desktop is still signed and published only by `main`'s copy of its workflow, and the kit's
attestation uses no stored key.

## What this buys later

A split of the repository becomes cheap when all of these hold. They follow from the kit; they are not its goal.

- No client CI builds the server: this commit's test server has been replaced by a published one.
- The runner and the shared client can be used by version, not by path.
- The protocol pages and vectors have one home that both sides fetch.
- A wire change never needs one commit on both sides. Option (b) gives exactly that.

The first is the expensive one: a feature that spans both sides would need a server prerelease before its client could be
tested. Until that is worth it, one repository is better.

## Migration

Each step ships alone and is useful alone.

1. **Today's tests against yesterday's server. Small, and it needs no decision above.** A nightly Linux job builds the
   test server and WASI core from the newest `server-v*` tag and runs five existing suites (`gateway`, `http_sign_in`,
   `sync`, `dms`, `reactions`) against it through `DILLA_TESTHOST` and `DILLA_CORE_WASI`, which they already read. It
   has a workflow of its own, so a red night reports and does not close the release gate. No release changes. A test
   that needs an unreleased server is left out by name.
2. **The scenarios.** The runner, the driver on `dilla-client`, and the first 20 core scenarios against this commit's
   server and the one from step 1. After 20 green nights the job joins pull requests.
3. **The published kit.** The `kit` job, the attestation, the lock and the fetch, proved with a dry-run tag. **The first
   release with a kit has no previous one.** Until the second, the previous server is still built from its tag as in step
   1, so there is never a gap or a skipped leg. Then `released-client` replaces the shard that server changes start today.
4. **The wire rule**, if the owner chooses (b): the active wire as a switch in the server, two wires in the client, the
   notes and gate changes, and the text of `protocol/07`. This comes before any work on wire 11. With it comes the second
   client process: the published app and this commit's app in one community, on the old wire, which is how "a new app
   wrote what an old app cannot read" is caught. The Bot scenarios come here too.

The phone's part comes with each phone app.

## What is left to the builder

- Where the crate lives and its name, and its rule in `scripts/ci-areas.mjs`. It belongs to the shared client, not to the
  desktop's screens.
- The exact verbs, and which 20 scenarios come first.
- How the runner supports two versions of the `/debug` routes, if they ever change other than by addition.
- How writers in the core learn the instance's wire. The core's constant has no effect today.
- How second-factor codes are handled against the real `dillad`, whose clock cannot be moved: a code works once, so some
  scenarios must wait for the next one or avoid a second sign-in.
- The two unit tests that read Go files (the opcode table, the offered versions) run in the shard that `released-client`
  replaces. They need a new home that server changes start.
- Whether the server's older checks for "wire 3 or later" (`internal/bot/capability`) can go. Only sessions
  that have not negotiated yet, or not since an upgrade, are below it now.

## Risks

- **A gate that cries wolf** is the likeliest failure. If the dated list grows past three entries, stop adding scenarios.
- **A driver that is not the app.** The kit tests `dilla-client`. A screen that calls it wrongly passes. The desktop's own
  tests stay for that.
- **The second wire is carelessly tested.** During a wait most people work on the new one. The older-wire leg is nightly,
  so a break is found a day late, before a release and not before a merge.
- **The test server becomes a public file.** The answers of 2026-12-16 already accept this. Its `/debug` routes would let
  anyone who reaches them take over that instance; the loopback refusal is what makes it acceptable, and needs a test.
- **Store times are not known here.** How long Apple and Google take to approve an update is unverified. The 14 days are
  chosen to be generous. Measure them on the first beta.
- **Old servers.** An operator two or more releases behind on the same wire is covered by no leg.
