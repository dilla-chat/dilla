# Native mobile, wave M0: the six spikes — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Measure, with throwaway code, whether approach B stands: the shared Rust core, two native clients, our own call media, iPhone notifications, Android push and a ringing locked iPhone.

**Architecture:** One standalone Cargo workspace, `experiments/mobile-m0/`, holds a narrow synchronous UniFFI crate over `dilla-core`, a store seeder and a desktop-side peer. A Swift package and a Kotlin module, both free of platform classes, sit on that crate; bare iOS and Android test apps wrap them. Every measurement ends in a result file, and a checker computes the verdict from the number, the device and the build.

**Tech Stack:** Rust 1.100.1 (the repo's pin), UniFFI 0.33.0, Swift 6.4 (SwiftUI, PushKit, CallKit), Kotlin 2.0.21 with OkHttp 4.12.0 and JNA 5.19.1, Android NDK r28c, `cmd/dilla-testhost`, Node for scripts.

**Spec:** `docs/superpowers/specs/2026-12-25-native-mobile-design.md`, section 10 (M0), with 5.1–5.6, 5.8, 11 and 12. Until PR #313 is merged, read it at `/home/thim/Repositories/dilla/.claude/worktrees/signal-design/docs/superpowers/specs/2026-12-25-native-mobile-design.md`. After the merge the controller merges `main` into the branch with a merge commit, never a rebase. Section 11's recommended answers are the working basis.

## Global Constraints

The controller hands this section to every implementer, together with their task.

**The go criteria, from the spec's spike table**

| Spike | Go |
|---|---|
| a | "the store opens in under 1 s; any page of 50 messages is read in under 100 ms on the iPhone; a group is created and joined on both" (iPhone and Android emulator). Store: 50 groups, 100,000 messages, 10,000 of them in one channel |
| b | "a hand-run check passes on each platform: sign in; a message goes both ways with a desktop; after ten minutes offline nothing is missing or double. The same check passes with Swift on Linux. It reports lines written, days taken, and what share of the v1 list that is". A projection **above 35,000 lines for each phone before screens** sends decision 3 back to the owner |
| c | "30 minutes of two-way sound, locked, with no frame refused; a third person joins and leaves in between (the keys change); Wi-Fi to mobile and back within 10 s; the desktop's shared screen seen; no heat warning; under 200 MB" |
| d | "the text for a direct message always shows; the mention is found within 10 s; memory stays under 16 MB; no message lost in 1,000 rounds; no kill by iOS". Set-up: 200 members in the test channel, 20 membership changes waiting before the mention, an expired session to renew first, the removal feed read too, the readable header and the lock of 5.4, the app opening and closing at random |
| e | "95 of 100 arrive within 60 s, and the last 20 as fast as the first 20; one push for a call may start a call service". 100 pushes over three hours to a mentions-only channel, of which the app shows 5, to a phone left still in deep sleep |
| f | "in 20 tries of 20 the call shows at once and sound goes both ways within 8 s of answering, inside the 30 s a ring lasts" |

**Scope**

- No server work, no wire change, no product screen. Spike screens are buttons and a text field.
- Everything lives in `experiments/mobile-m0/` on branch `feat/mobile-m0`, which starts from `main`. **The branch is never merged** until the owner has settled the licence of phone code (decision 8). No pull request is opened: `experiments/**` counts as `desktop` in `scripts/ci-areas.mjs`, so a PR would start the desktop CI. A pushed branch without a PR starts nothing.
- One exception outside that folder, in `clients/desktop/dilla-media`: the `#[cfg]` switches of Task 12a and, only if Task 12c builds it, the feature `m0-platform-audio`. Each is a commit of its own.
- `core/dilla-core` is not edited. A spike that needs a core change records it as a finding for M1.
- `core/vendor/webrtc-sys` and `core/vendor/libwebrtc`: a phone build that needs an edit there is a finding first. The task stops and reports before it edits. An edit that is then agreed is a commit of its own with `#[cfg]` only.

**Machines**

- **Linux** builds and runs every task without a mark. **The Mac** (macOS 27.2.1 arm64, Xcode 27.3, Swift 6.4.4, simulator runtime iOS 27.2) runs every task marked [Mac]. The iPhone is a 17 Pro on iOS 27.2.1, paired with that Mac.
- For every task that uses the iPhone, **the host, the peer and the driver all run on the Mac**, on the phone's Wi-Fi. No firewall is changed on Linux, ever.
- On the Mac, run `xcodebuild -checkFirstLaunchStatus` before any `simctl` or `devicectl` command. If it does not exit 0, stop and report; do not run the first-launch set-up.
- Nothing may need `sudo`, a password or a prompt. A step that would is reported and left.

**Where things live, and the prelude**

Source is in the builder clone. Everything heavy is outside it, because the clone's parent folder has a 5 GB cap. Every shell call starts with this one line, because nothing carries over between calls:

```sh
. /home/thim/.cache/dg/mobile-m0/experiments/mobile-m0/scripts/env.sh                      # Linux
export ROOT=<the Mac's clone> && . "$ROOT/experiments/mobile-m0/scripts/env.sh"            # Mac
```

Task 1 writes `env.sh` first, with exactly this text:

```sh
# Sourced, never run. Works in bash and zsh, on Linux and macOS.
if [ "$(uname)" = Linux ]; then
  export ROOT=/home/thim/.cache/dg/mobile-m0
  export M0_OUT=/home/thim/Repositories/dilla/.claude/worktrees/signal-design/target/mobile-m0
  export TMPDIR=/home/thim/.cache/dg
  export JAVA_HOME="/home/thim/.local/jdk/jdk-21.0.13+9" ANDROID_HOME=/home/thim/Android/Sdk
  export ANDROID_USER_HOME="$M0_OUT/android-home" ANDROID_EMULATOR_HOME="$M0_OUT/android-home" ANDROID_AVD_HOME="$M0_OUT/avd"
  export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/linux-x64-release"
else
  : "${ROOT:?set ROOT to the clone that holds feat/mobile-m0}"
  export ROOT M0_OUT="$ROOT/experiments/mobile-m0/target"
  export PATH="$M0_OUT/tools/go/bin:$M0_OUT/tools/node/bin:$(dirname "$(cd "$ROOT" && rustup which cargo)"):$PATH"
  export GOMODCACHE="$M0_OUT/go-mod"
  export LK_CUSTOM_WEBRTC="$M0_OUT/webrtc/mac-arm64-release"
fi
export M0="$ROOT/experiments/mobile-m0"
export CARGO_TARGET_DIR="$M0_OUT/cargo" CARGO_BUILD_JOBS=4 GOCACHE="$M0_OUT/go-build"
export DILLA_TESTHOST="$M0_OUT/bin/dilla-testhost"
export DILLA_CORE_WASI="$CARGO_TARGET_DIR/wasm32-wasip1/release/dilla_core_wasi.wasm"
mkdir -p "$M0_OUT/bin" "$M0_OUT/shots" && mkdir -p -m 0700 "$M0_OUT/state"
# m0cargo test -p m0-peer -- --nocapture   (--locked goes in before any second --)
m0cargo() { m0_sub=$1; shift; (cd "$ROOT" && cargo "$m0_sub" --manifest-path "$M0/Cargo.toml" --locked "$@"); }
# The same for whatever links LiveKit's library: never without it, or the build script downloads one unchecked.
m0calls() { [ -d "$LK_CUSTOM_WEBRTC/lib" ] || { echo "no WebRTC library at $LK_CUSTOM_WEBRTC" >&2; return 1; }; m0cargo "$@"; }
m0gradle() { "$M0/android/gradlew" -p "$M0/android" --project-cache-dir "$M0_OUT/gradle/cache" "$@"; }
```

| What | Where |
|---|---|
| Rust output | `$M0_OUT/cargo` |
| WebRTC libraries | `$M0_OUT/webrtc/<os>-<arch>-release` |
| Seeded stores, host data, test accounts | `$M0_OUT/state` (mode 0700) |
| Gradle's build folders | `$M0_OUT/gradle` (one line in the root build file reads `M0_OUT`; without it, in the tree) |
| Swift's build folder | `$M0_OUT/swift` (the container mounts it) |
| Generated Swift and Kotlin | `$M0_OUT/gen/<language>/<library>` |
| Screenshots | `$M0_OUT/shots/<task>/` |

On Linux nothing is written outside `$ROOT`, `$M0_OUT`, `~/.cargo`, `~/.rustup`, `~/.gradle`, `~/Android/Sdk`, podman's own store and `$TMPDIR`. On the Mac `$M0_OUT` is inside the clone and ignored by git; only the rows M1 and M6 of Task 0 land elsewhere. `adb` reads the key it already has in `~/.android`; the emulator and Gradle keep their own files in `$M0_OUT/android-home`.

**Builds and disk**

- Performance numbers come from `--release` builds only.
- No command builds the whole workspace: name the crate with `-p`. Until Task 12a, only crates that do not link LiveKit's library build.
- `scripts/prune.sh` runs at the end of every task. It holds `$M0_OUT` under **25 GB**. If the disk has less than 80 GB free on Linux, or 40 GB on the Mac, stop and report.
- `/tmp` is a small RAM disk: nothing of the spike goes there.
- Nothing is installed or downloaded that is not in Task 0's list.
- Cargo runs one at a time in practice, because all crates share one build folder. The one emulator serves one task at a time.

**The emulator and pictures**

- The emulator runs without a window (`-no-window`) and is driven by `adb`. `M0_EMULATOR_WINDOW=1` opens its window.
- A task that reaches a visible milestone on the emulator or a simulator (first sign-in, first message both ways, first call, first push shown) saves one screenshot, and for a call also a recording of at most 20 s, under `$M0_OUT/shots/<task>/`, and names the files in its report. Only test data is on the screen.
- A simulator is preparation, never a verdict. No result file takes a number from one.

**Privacy and secrets**

- No log line, result file or commit carries message content, keys, ids, names, tokens, push addresses or server addresses. Harness lines carry codes, counts, sizes and durations.
- Test accounts are throwaway. Their password, recovery key and authenticator secret live in a file with mode 0600 under `$M0_OUT/state`, never in git, and never in a command line or an intent.
- Apple keys, signing certificates and any Android signing key are handled by the owner only. No agent opens such a file, sets a variable that names it, or prints its path. A step that needs one is **[owner]**.

**Marks:** **[Mac]** runs on the Mac, **[iPhone]** needs the owner's iPhone connected and unlocked, **[Android phone]** a borrowed phone, **[owner]** the owner's own hands, account or decision. A task without a mark is finished on Linux.

**Commits:** one git command per shell call.

1. `git -C $ROOT add <files by name>`
2. `git -C $ROOT commit -s --only <files by name> -F $M0_OUT/state/msg`

Files are named, never folders. No `add -A`, stash, amend, rebase, `--no-verify` or push; the controller pushes. The message ends with these two lines:

```
Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG
```

## Review Focus

1. **An emulator, a simulator or this computer standing in for a phone.** Their speed, memory limit, sound and sleep say nothing about the limits above. Pinned by `check-results.mjs` and `record.mjs` (Task 1): a criterion whose required device was not used is NOT MEASURED, whatever the number.
2. **A debug build's timings, or a warm store.** Pinned in Task 1 (the build column) and Task 3 (`open_is_measured_in_a_fresh_process`).
3. **A store seeded without realistic groups.** Fifty groups of two people open fast and prove nothing. Pinned in Task 3: `the_seed_has_the_shape_the_spec_names` counts members, groups and rows by reading the finished store.
4. **A counter that cannot see a loss, or a kill detector that cannot see a kill.** Pinned by control runs that must fail: Task 6 (a dropped, a doubled and an absent ledger), Task 10a (two stores open without the lock), Task 11 (encrypted header, lock held while suspended).
5. **A call or a push judged from one end only.** Pinned in Tasks 12b and 13 (both ends write the same line) and Task 11 (a push without a report counts as missing).
6. **A network path that hides the thing under test.** The test host has a frozen clock, speaks plain HTTP and offers media only on loopback and LAN addresses; a VPN would hide the change from Wi-Fi to mobile. Pinned in Task 1 (`the host clock follows the wall clock`) and Task 13 Step 5.

## What the code says that the plan must respect

Read at `4d56c1a38` and checked again at `bd37e015e`. Nothing was built.

- **The narrow API exists already.** `ClientCore` (`core/dilla-core/src/client/mod.rs`) is synchronous, takes and returns bytes, and is shared as `Arc<Mutex<ClientCore>>` by the desktop (`dilla-client/src/sync/api.rs:31`). `ClientCore::open` takes a connection (`mls::ConnHandle`), so the spike can key the file itself, with salt and header, without touching the core.
- **What the store needs from a platform:** a path, a 32-byte key, POSIX file locks and WAL shared memory. No thread, no runtime, no keychain, no network.
- **The salt has no way in today.** `native_store::open_keyed` accepts only `raw:<64 hex>`. The library accepts key and salt together as `raw:<96 hex>` (`sqlite3mcExtractRawKey`) and `plaintext_header_size` up to 100 for `chacha20`, of which 32 is used here.
- **C code in the core's own tree: only `sqlite3mc-src` through the vendored `libsqlite3-sys`.** `cargo tree` for both phone targets shows no `ring`, no `aws-lc`, no OpenSSL under `dilla-core`; `getrandom` 0.4 uses the system's call. The calls tree adds `aws-lc-sys`, `ring`, `webrtc-sys`, `cxx`, `cpal` and `tract-linalg`. `cmake` is missing on Linux; `aws-lc-sys` has ready-made bindings for `aarch64-linux-android`, so it is probably not needed.
- **`dilla-media` does not compile for a phone as it is.** `sources/desktop.rs:24-27` imports `livekit::webrtc::desktop_capturer` for everything but macOS; `core/vendor/libwebrtc/src/lib.rs:50-51` has that module on macOS, Windows and Linux only. `app_audio/mod.rs:183-202` names the desktop sources, and `room.rs` uses `app_audio`.
- **One call for each process.** The frame hook is process-wide: a second call answers `E_CALL_BUSY` (`dilla-media/src/lib.rs`, `MediaError::Busy`).
- **The test host** (`cmd/dilla-testhost`) listens on `127.0.0.1` by default; prints `public`, `control` and `DILLA_TESTKIT_INVITE=`; has no rate limits; and **its clock stands still** until `POST /debug/clock` moves it, so sessions and rings never expire by themselves. Its LiveKit is fixed at `node_ip 127.0.0.1` plus the LAN address, with TURN off (`internal/dillad/dilladtest/sfu.go`, `host.go`).
- **Call routes are socket routes.** `GET /v1/channels/{id}/call` and the others are reachable only as a request frame (op 59) on the gateway, never over HTTP (`internal/api/callread.go`, `internal/server/mux.go`, `Socket`).
- **Experiments** keep their own `[workspace]`, `Cargo.lock` and `[patch]` table (`experiments/gpui-voice-proof/Cargo.toml`). A nested workspace root is found first, so the root `Cargo.toml` needs no edit.

## Order of work

| Group | Tasks | Waits for |
|---|---|---|
| A | 1 | nothing; Task 0's Linux installs are done |
| B | 2, 12a | 1 |
| C | 3, 6 | 2 |
| D | 4, 7 | 4: 3. 7: 2 and 6 |
| E | 8, 10a, 10b | 8: 4, 6 and 7. 10a: 2, so it may start earlier. 10b: 6 and 7, and the counts of 10a for its last steps |
| F | 12b, then 12c | 12b: 8, 10b and 12a. 12c: 12b |
| G | 16 | 4; beside E or F |
| iPhone | 5; 9; 11; 13; 15 | 5: 4. 9: 5 and 7. 11: 9 and 10b. 13: 5 and 12c. 15: 13, and the build and the sender of 11. They share the Xcode project, so one is edited at a time |
| Android phone | 14; 17 | 14: 12c. 17: 16 |
| Close | 18 | whatever has been measured by then |

Tasks in one group touch different files and may run side by side. Two things are shared: cargo's build folder and the emulator, which 4, 8, 12c and 16 use one at a time. An absent device never blocks the Linux groups.

## What runs without the owner

The owner is away for some days. Nothing below asks for them.

**On Linux, to the end:** 1, 2, 3, 4, 6, 7, 8, 10a, 10b, 12a, 12b, 12c, 16.

**On the Mac, as preparation.** Build device targets with `CODE_SIGNING_ALLOWED=NO`. A smoke run on a simulator is marked "preparation, not a verdict" and gives no number to a result file.

| Task | Can be prepared | Waits for the owner |
|---|---|---|
| 5 | rows M1, M3, M4; both cross-builds; the Xcode project; the seeded store, made on the Mac; the app opens the small store on a simulator | signing, install, all timings |
| 9 | the host, built and run on the Mac; the two views; sign-in and a message both ways on a simulator | the local-network prompt, the check on the phone |
| 11 | the extension, `send-push.mjs` with its test, `rounds-iphone.mjs`, the seeded host on the Mac; `Wake.run` called from the app on a simulator | the Apple account, the push key, every push, all rounds |
| 13 | rows M2 and M5; the device link with the calls library; `AudioEngine`, `CallView` and `CallLog` compiled | every call: there is no pinned library for the simulator |
| 15 | all Swift files compiled; `rings-iphone.mjs` run against a peer alone | VoIP for the app id, all tries |

**Nothing to prepare:** 14 and 17 need the borrowed phone; their Linux halves are 12c and 16. Task 18 can close with what is measured by then.

All steps that need the owner are collected, in order and with times, in "The owner's checklist" after Task 18.

---

### Task 0: What is installed, and what still comes

**Files:** none. Task 1 writes the record to `experiments/mobile-m0/results/installed.md`.

The owner said yes to this list on 2026-12-25. No step here waits for an answer. "Est." is an estimate; every other size was read from the publisher or measured.

**Installed on Linux on 2026-12-25, without `sudo`**

| # | What | Version | Size on disk |
|---|---|---|---|
| L1 | Rust target `aarch64-linux-android` | 1.100.1 | 30 MB download |
| L2 | Rust target `x86_64-linux-android` (emulator) | 1.100.1 | 30 MB download |
| L3 | Android NDK r28c, `~/Android/Sdk/ndk/28.2.13676358` | 28.2.13676358 | 2.2 GB |
| L4 | Swift for Linux, container image `swift:6.4.4-resolute`, amd64 `sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec` | 6.4.4 | 4.27 GB as `podman` reports it. `podman` uses the `vfs` driver, which keeps a full copy for each layer, so the disk use is higher: measure it in Task 1 |

**Still to come on Linux**

| # | What | Version and digest | Source | Download | With |
|---|---|---|---|---|---|
| L5 | LiveKit's libwebrtc, Android arm64 | `webrtc-a545de4`, `sha256:1e481a9bf70bf885464844e9ff53a5e62ca84619fe5ddf48531ddf3f5b5b68f3` | GitHub, `livekit/rust-sdks` | 161 MB | Task 12a |
| L6 | The same, Android x64 (emulator) | `webrtc-a545de4`, `sha256:1f6ef7fbcf2613411d2bab973ffe0ec2b7df67c40c41abed6cafef8cb079c783` | the same | 163 MB | Task 12a |
| L7 | Rust crates: `uniffi` with its own tree | 0.33.0 | crates.io | est. 10 MB | Task 1 |
| L8 | `net.java.dev.jna:jna` (jar and aar) 5.19.1, `com.squareup.okhttp3:okhttp` 4.12.0 with `okio` | as named | Maven Central | est. 4 MB | Task 4 |
| L9 | Spike e: `org.unifiedpush.android:connector` 3.3.6, `embedded-fcm-distributor` 3.1.0, with `tink` 1.24.0 and `kotlin-stdlib` 2.3.0 | as named | Maven Central | est. 8 MB | Task 16 |
| L10 | What Gradle still misses of the Android plugin 8.13.0 and Kotlin 2.0.21 (both mostly cached). Already cached and used as they are: `junit` 4.13.2, `hamcrest-core` 1.3, `kotlinx-coroutines-core-jvm` 1.9.0 | as named | Google Maven, Maven Central | est. up to 100 MB | Task 4 |
| L11 | LiveKit's libwebrtc, Linux x64 | `webrtc-a545de4`, `sha256:2ece73b9a72a2cacd73d0c62ac3a414e202f37885c3c8f49dddb43c1443ac0bd` (the pin in `scripts/fetch-libwebrtc.sh`) | a copy already unpacked in the release worktree; else GitHub | none expected | Task 12a |

**On the Mac, per user, without `sudo`**

| # | What | Version and digest | Source | Download | With |
|---|---|---|---|---|---|
| M1 | Rust 1.100.1 if missing (the Mac had 1.98.1), its targets `aarch64-apple-ios`, `aarch64-apple-ios-sim` and `wasm32-wasip1` | 1.100.1 | rustup | est. 300 MB | Task 5 |
| M2 | LiveKit's libwebrtc, iOS devices | `webrtc-a545de4`, `sha256:a4297461202fabb4d024809a8f958068e0779e2df2502021032c37c5d86428a3` | GitHub, `livekit/rust-sdks` | 229 MB | Task 13 |
| M3 | XcodeGen (writes the Xcode project from a text file), into `$M0_OUT/tools` | 2.49.1 | GitHub, `yonaskolb/XcodeGen` | 5.8 MB | Task 5 |
| M4 | Go 1.27.5 and Node 24, only what is missing. From the publisher's archive into `$M0_OUT/tools`; with Homebrew only if it is already there. Check the published digest and record it | as named | go.dev, nodejs.org | est. 130 MB | Task 5 |
| M5 | LiveKit's libwebrtc, macOS arm64: the peer runs on the Mac and joins calls | `webrtc-a545de4`, `sha256:153a1f1a268b812b4a501deda6505037f29481691efec52be817f560ff09e206` (the pin in `scripts/fetch-libwebrtc.sh`) | GitHub, `livekit/rust-sdks` | digest known, size to be recorded | Task 13 |
| M6 | The Rust crates and Go modules the two lock files name | as locked | crates.io, GitHub, the Go module proxy | est. 1 GB | Tasks 5, 9 |

M1's, M4's and M6's sizes are estimates. The Mac had 75 GiB free on 2026-12-25; the spike takes at most 25 GB of it.

**Not needed, though it looked missing:** Gradle (8.14.3, the `-all` distribution, is unpacked under `~/.gradle/wrapper/dists`), a JDK that Gradle accepts (21.0.13 is in `~/.local/jdk`; the default `java` is 27 and does not run this Gradle), a Kotlin compiler (comes with the Gradle plugin), `cargo-ndk` (a few environment variables do its work), `adb`, an emulator image (Android 35 with Google APIs, x86_64, is installed).

**Outside services the spikes talk to:** Google's push servers (e), Apple's push servers (d, f; from the owner's Mac). Payloads are test data, encrypted where the design encrypts them.

**What only the owner can start [owner].** Three items; none blocks a Linux task:

- ask Apple for the notification filtering entitlement (`com.apple.developer.usernotifications.filtering`), and create an Apple push key for the development service, which stays on their Mac;
- find an Android phone to borrow for two evenings, with Google Play services, Android 14 or later if possible, and look for the old Android signing key (decision 9; M0 does not need it, M5 does);
- set up one throwaway `dillad` that a phone can reach over mobile data. Not an instance with real people on it. Without it c4 and c11 stay NOT MEASURED.

---

### Task 1: The workspace, the test host runner and the verdict checker

**Files:**
- Create in `experiments/mobile-m0/`: `Cargo.toml`, `Cargo.lock`, `.gitignore`, `README.md`, `criteria.json`
- Create in `experiments/mobile-m0/scripts/`: `env.sh`, `check-results.mjs`, `check-results.test.mjs`, `record.mjs`, `record.test.mjs`, `check-lock.mjs`, `run-host.mjs`, `run-host.test.mjs`, `env-android.sh`, `prune.sh`
- Create an empty shell of every crate, `Cargo.toml` and one source file (`src/main.rs` for `uniffi-bindgen` and `m0-peer`, `src/lib.rs` for the others), in `experiments/mobile-m0/crates/`: `m0-core-ffi`, `uniffi-bindgen`, `m0-seed`, `m0-peer`, `m0-rounds`, `m0-calls-ffi`
- Create: `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes: nothing.
- Produces:
  - `env.sh`: the variables and the functions `m0cargo`, `m0calls`, `m0gradle` of the Global Constraints.
  - `criteria.json`: `[{"id","spike","text","op":"<"|"<="|">="|"==","limit":number,"unit","device":"iphone"|"android-phone"|"android-emulator"|"linux","build":"release"|"any","min_n":number,"limit_from":"spec"|"plan","reading":string|null}]`
  - Result row: `| <id> | <device> | <build> | <measured> <unit> | <n> | GO / NO-GO |`. Without a number: `| c1 | – | – | – min | 0 | NOT MEASURED |`. A number taken elsewhere goes under a heading "Not the verdict", in a table the checker does not read.
  - Every result file has the line `Limits this plan set itself: <ids, or none>.`, naming each criterion of the spike that has a `reading`.
  - `node $M0/scripts/check-results.mjs $M0/results/<spike>.md`: prints the readings; exit 0 when every criterion of the spike has a row, every written verdict is the one the checker computes, and that line is there and complete.
  - `node $M0/scripts/record.mjs <measurement.json>`: prints the result row and a line "Measured on: <model>, <system>, build <app_build>". Every harness writes that JSON itself: `{"id","device","model","system","simulator":bool,"build":"debug"|"release","app_build","measured":number|null,"unit","n"}`. It refuses a simulator, and a debug build where the criterion needs release. No device or build is typed by hand.
  - `node $M0/scripts/run-host.mjs [--lan <ip>] [--port 18443] [--sfu] [--tls <cert> <key>] [--data <dir>]`: starts the test host, keeps its clock on wall time, prints one JSON line `{"public","control","invites"}`. SIGTERM stops both. `startHost(options)` is the same as a function, with `stop()`.
  - `. $M0/scripts/env-android.sh <aarch64|x86_64>`: exports `CC_<target>`, `CXX_<target>`, `AR_<target>`, `CARGO_TARGET_<TARGET>_LINKER`, `ANDROID_NDK_HOME`, `CXXSTDLIB_<target>=c++_static`, at API level 28 (decision 12: Android 9), and points `LK_CUSTOM_WEBRTC` at `$M0_OUT/webrtc/android-<arm64|x64>-release`.

- [ ] **Step 1: Write `env.sh`** with the text of the Global Constraints, and source it. Build the host and its core from this branch, so that no other worktree can change them under a run:
  - `(cd "$ROOT" && GOPROXY=off go build -tags dilla_testhost -o "$DILLA_TESTHOST" ./cmd/dilla-testhost)`. If a Go module is not in the local cache, run it once with `GOPROXY` unset and `GOMODCACHE="$M0_OUT/go-mod"`, and record that.
  - `(cd "$ROOT" && cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked)`

  Expected: both exit 0, and `$DILLA_TESTHOST` and `$DILLA_CORE_WASI` exist.
- [ ] **Step 2: Write the failing tests.** `check-results.test.mjs`:

```js
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { verdict, checkFile } from './check-results.mjs';

const criteria = JSON.parse(readFileSync(new URL('../criteria.json', import.meta.url)));
const open = { id: 'a1', op: '<', limit: 1000, unit: 'ms', device: 'iphone', build: 'release', min_n: 20 };
const row = r => ({ id: 'a1', device: 'iphone', build: 'release', measured: 640, unit: 'ms', n: 20, ...r });

test('a number under the limit on the named device is GO', () => assert.equal(verdict(open, row({})), 'GO'));
test('the limit itself is not under the limit', () => assert.equal(verdict(open, row({ measured: 1000 })), 'NO-GO'));
test('an emulator never stands in for the iPhone', () => assert.equal(verdict(open, row({ device: 'android-emulator' })), 'NOT MEASURED'));
test('a debug build is no measurement', () => assert.equal(verdict(open, row({ build: 'debug' })), 'NOT MEASURED'));
test('too few runs are no measurement', () => assert.equal(verdict(open, row({ n: 19 })), 'NOT MEASURED'));
test('a missing number is no measurement', () => assert.equal(verdict(open, row({ measured: null })), 'NOT MEASURED'));
test('another unit is refused', () => assert.throws(() => verdict(open, row({ unit: 's' }))));
test('two quick medians, written as 1, are GO', () => {
  const e2 = criteria.find(c => c.id === 'e2');
  assert.equal(verdict(e2, { id: 'e2', device: 'android-phone', build: 'release', measured: 1, unit: 'ratio', n: 40 }), 'GO');
});
test('a file that hides the limits of the plan is refused', () => {
  const rows = criteria.filter(c => c.spike === 'e').map(c => `| ${c.id} | – | – | – ${c.unit} | 0 | NOT MEASURED |`).join('\n');
  assert.throws(() => checkFile('e', rows), /Limits this plan set itself/);
  assert.doesNotThrow(() => checkFile('e', `Limits this plan set itself: e2.\n\n${rows}`));
});
test('a limit of the plan has a reading', () => assert.ok(criteria.every(c => c.limit_from === 'spec' || c.reading)));
test('every spike has criteria and no id is used twice', () => {
  assert.deepEqual([...new Set(criteria.map(x => x.spike))].sort(), ['a', 'b', 'c', 'd', 'e', 'f']);
  assert.equal(new Set(criteria.map(x => x.id)).size, criteria.length);
});
```

  `record.test.mjs`: `a simulator is refused`; `a debug build is refused where release is needed`; `a missing number gives the NOT MEASURED row`.

  **Run** `node --test $M0/scripts/check-results.test.mjs $M0/scripts/record.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Write `criteria.json`** with exactly these rows. It is committed before any measurement and not edited afterwards; a change needs the owner. Where the table gives no unit, the unit is `count`.

| id | text | op, limit | device | build | min n |
|---|---|---|---|---|---|
| a1 | store open, the slowest | < 1000 ms | iphone | release | 20 |
| a2 | a page of 50, the slowest | < 100 ms | iphone | release | 200 |
| a3 | groups created and joined | >= 1 | iphone | any | 1 |
| a4 | groups created and joined | >= 1 | android-emulator | any | 1 |
| b1, b2, b3 | check steps failed (Swift iPhone; Kotlin emulator; Swift Linux) | == 0 | iphone; android-emulator; linux | any | 1 |
| b4, b5 | projected lines before screens (Swift; Kotlin) | <= 35000 lines | linux | any | 1 |
| c1 | minutes of two-way sound while locked | >= 30 min | iphone | release | 1 |
| c2 | frames refused in that call | == 0 | iphone | release | 1 |
| c3 | third person's joins and leaves survived (one of each) | >= 2 | iphone | release | 1 |
| c4 | silence at a network change, the longest | <= 10 s | iphone | release | 2 |
| c5 | frames of the desktop's shared screen shown | >= 100 | iphone | release | 1 |
| c6 | heat warnings | == 0 | iphone | release | 1 |
| c7 | memory, highest | < 200 MB | iphone | release | 1 |
| c8–c14 | the same seven | the same | android-phone | release | the same |
| d1 | direct-message texts missing | == 0 | iphone | release | 100 |
| d2 | time to find the mention, the slowest | <= 10 s | iphone | release | 100 |
| d3 | extension memory, highest | < 16 MB | iphone | release | 100 |
| d4 | messages lost or doubled | == 0 | iphone | release | 1000 |
| d5 | kills by iOS | == 0 | iphone | release | 1000 |
| e1 | pushes arrived within 60 s, of 100 | >= 95 | android-phone | release | 100 |
| e2 | median of the last 20 divided by that of the first 20 | <= 2 ratio | android-phone | release | 40 |
| e3 | call service started by one push from sleep | >= 1 | android-phone | release | 1 |
| f1 | calls shown at once, of 20 | >= 20 | iphone | release | 20 |
| f2 | answer to sound both ways, the slowest | <= 8 s | iphone | release | 20 |
| f3 | ring sent to sound both ways, the slowest | < 30 s | iphone | release | 20 |

  `limit_from` is `plan` for c5, c6, c12, c13, e2 and f1, where the spec gives words and no number, and `spec` for all others. These rows get a `reading`, because the plan decides how the spec's words are measured:

  | id | `reading` |
  |---|---|
  | a3, a4 | the smaller of the two counts, created and joined |
  | b1, b2, b3 | 6 minus the steps passed; after coming back the ledgers have 60 s to agree |
  | c1, c8 | a minute counts when the phone's decoded level and the peer's decoded level of the phone were both over −50 dBFS for at least 10 s in it |
  | c4, c11 | the longest gap without an opened frame, at either end; a gap that never closes counts as its full length |
  | c5, c12 | 100 frames shown |
  | c6, c13 | iOS: `ProcessInfo.thermalState` reaches `serious`; Android: `THERMAL_STATUS_SEVERE` |
  | c7, c14 | iOS: `phys_footprint`; Android: total PSS |
  | d1 | a push without a report is a missing text |
  | d2 | a mention that ended in the generic text, or left no report, counts as over 10 s; only `E_STORE_LOCKED` while the app was open is set apart |
  | e2 | 1 when both medians are under 5 s, otherwise the ratio; at most 2 stands for "as fast as" |
  | f1 | at most 2 s from the push reaching the app to iOS confirming the call, and the owner saw the screen; a push that never came counts as a failed try |
  | f2, f3 | times of two clocks, corrected by the measured offset; a try without sound both ways counts as over the limit |

- [ ] **Step 4: Implement** `verdict(criterion, row)`, `checkFile(spike, text)` and `record.mjs`. **Run** Step 2's command again. Expected: PASS, 14 tests.
- [ ] **Step 5: Write the failing test** `run-host.test.mjs`:

```js
test('the host clock follows the wall clock', async () => {
  const host = await startHost({ port: 0 });
  try {
    await new Promise(r => setTimeout(r, 4000));
    const { now } = await (await fetch(`${host.control}/debug/clock`)).json();
    assert.ok(Math.abs(now - Date.now() / 1000) <= 2, 'the test host froze its clock');
  } finally { await host.stop(); }
});
test('the control listener stays on loopback', async () => {
  const host = await startHost({ port: 0 });
  try { assert.match(host.control, /^http:\/\/127\.0\.0\.1:/); } finally { await host.stop(); }
});
```

- [ ] **Step 6: Run** `node --test $M0/scripts/run-host.test.mjs`. Expected: FAIL. **Implement** `startHost`:
  - flags as `clients/desktop/dilla-client/src/testing/host.rs` passes them: `-production-acl`, `-core "$DILLA_CORE_WASI"`, `-data-dir` under `$M0_OUT/state`;
  - the wall-clock loop of `testing/host/bot.rs`. It posts `{"seconds": n, "sweep": false}`: without `sweep` every second forces a full sweep, which slows seeding;
  - with `--sfu`, `-sfu -sfu-any-port` and a one-page web root as `testing/host/music.rs`, `sfu_args`, writes it; without that page calls get no usable LiveKit address;
  - `--lan` changes the public listener only. The control listener stays on `127.0.0.1`.

  **Run again.** Expected: PASS, 2 tests.
- [ ] **Step 7: Set up the workspace.** `Cargo.toml` has `[workspace]` with `members = ["crates/*"]`, `resolver = "3"`, the root's `[profile.release]`, and the root's `[patch.crates-io]` lines for `libsqlite3-sys`, the six OpenMLS crates, `webrtc-sys`, `libwebrtc` and `livekit`, with paths two levels up. `publish = false` everywhere. The crates are empty shells **with their final dependencies**, so that no later task changes the lock:

  | Crate | Depends on |
  |---|---|
  | `m0-core-ffi` (`lib`, `cdylib`, `staticlib`; features `selftest`, `panic-test`) | `dilla-core`, `uniffi` 0.33.0, `rusqlite` and `sha2` at the root's versions; behind `selftest`, what `core/dilla-core/tests/client_support/mod.rs` imports, the OpenMLS crates among them |
  | `uniffi-bindgen` | `uniffi` with its `cli` feature |
  | `m0-seed` | `m0-core-ffi`, `dilla-core`, what the same fixture file imports, `serde_json`, `libc` |
  | `m0-peer` (feature `calls`, off by default) | `dilla-client` with `testing-host`, `dilla-core`, `m0-core-ffi`, `tokio`, `serde_json`, `sha2`; behind `calls`, `dilla-media` |
  | `m0-rounds` | as `m0-seed` |
  | `m0-calls-ffi` (`lib`, `cdylib`, `staticlib`; feature `platform-audio`, off by default) | `m0-core-ffi`, `dilla-media`, `uniffi`, `tokio`; for Android `jni` and `ndk-context` at the locked versions; build-dependency `webrtc-sys-build` 0.3.21 |

  Copy the root `Cargo.lock` in and resolve once without `--locked`: `(cd "$ROOT" && cargo metadata --manifest-path "$M0/Cargo.toml" --format-version 1 >/dev/null)`. Then **run** `node $M0/scripts/check-lock.mjs`: every package that is also in the root lock has a version and source the root lock has. Expected: exit 0. Later tasks do not change the lock; one that must says so and lists the file.
- [ ] **Step 8: Run** `m0cargo check -p m0-core-ffi -p uniffi-bindgen -p m0-seed -p m0-peer -p m0-rounds`. Expected: exit 0. `m0-calls-ffi` waits for Task 12a.
- [ ] **Step 9: Write `results/installed.md`** from Task 0: row, version, digest, size on disk. Measure L4 with `podman system df` and `du` on podman's store.
- [ ] **Step 10: Write `prune.sh`**: prints the size of `$M0_OUT` by first-level folder and the free space; deletes `cargo/*/incremental` and `cargo/debug`; never touches `state`, `webrtc`, `avd` or `shots`; deletes nothing while a cargo runs, because tasks run side by side; exits 1 above 25 GB, or below 80 GB free (40 GB on the Mac). **Run it.** Expected: exit 0. `.gitignore` names `target/`, `.build/`, `.gradle/`, `.kotlin/`, `*.xcodeproj` and `jniLibs/`.
- [ ] **Step 11: Commit** the files listed above, each by name: `mobile m0: workspace, host runner, verdict checker`.

---
### Task 2 (a): The binding crate

**Files:**
- Modify in `experiments/mobile-m0/crates/m0-core-ffi/`: `src/lib.rs` (an empty shell so far)
- Create in `experiments/mobile-m0/crates/m0-core-ffi/`: `uniffi.toml` (`omit_checksums = true`), `src/store.rs`, `src/records.rs`, `tests/store.rs`, `tests/surface.rs`
- Modify: `experiments/mobile-m0/crates/uniffi-bindgen/src/main.rs`

**Interfaces:**
- Consumes: `m0cargo`; `dilla_core::client::ClientCore`; the fixtures of `core/dilla-core/tests/client_support/mod.rs`, included by `#[path]` as `core/dilla-bot-core/tests/socket_process.rs` does.
- Produces, for Swift and Kotlin (b, d and f build on these names):

```rust
#[derive(uniffi::Error)] pub enum M0Error { Core { code: String } }      // a code and nothing else
#[derive(uniffi::Enum)]  pub enum HeaderMode { Encrypted, Readable }      // Readable: 32 plain bytes, salt given
#[derive(uniffi::Enum)]  pub enum LockMode { None, Held }                 // Held: <path>.lock for as long as it is open

#[derive(uniffi::Object)] pub struct M0Core { /* Mutex<Option<Open>> */ }
#[uniffi::export] impl M0Core {
    #[uniffi::constructor]
    pub fn open(path: String, key: Vec<u8>, salt: Option<Vec<u8>>, header: HeaderMode, lock: LockMode) -> Result<Arc<Self>, M0Error>;
    pub fn shut(&self) -> Result<(), M0Error>;   // never named close; checkpoints, closes, then frees the lock
    pub fn timeline(&self, group: Vec<u8>, before_seq: u64, limit: u32) -> Result<Vec<TimelineRow>, M0Error>;
    pub fn groups(&self) -> Result<Vec<GroupRow>, M0Error>;
    pub fn activity(&self) -> Result<Vec<ActivityRow>, M0Error>;
    pub fn identity(&self) -> Result<IdentityState, M0Error>;
    pub fn session(&self) -> Result<Option<SessionState>, M0Error>;
}
#[uniffi::export] pub fn convert_store(from: String, from_key: Vec<u8>, to: String, key: Vec<u8>, salt: Vec<u8>) -> Result<(), M0Error>;
#[uniffi::export] pub fn short_hash(bytes: Vec<u8>) -> Result<Vec<u8>, M0Error>;   // the first 8 bytes of SHA-256, for ledgers
```

- Produces, for Rust crates only, **not** exported:

```rust
pub fn open_connection(path: &str, key: &[u8; 32], salt: Option<&[u8; 16]>, header: HeaderMode) -> Result<ConnHandle, M0Error>;
impl M0Core {
    pub fn with_client<T>(&self, f: impl FnOnce(&mut ClientCore) -> Result<T, ClientError>) -> Result<T, M0Error>;
}
```

- `TimelineRow` has the 22 fields of `ClientCore::timeline`, in the order that `decode_timeline_row` in `core/dilla-core/tests/client_support/mod.rs` reads them. `GroupRow` has the 9 fields of `ClientCore::groups`; none of them is a member count.
- **Pass-through methods** keep `ClientCore`'s names. Ids are `Vec<u8>` checked for length, bodies are bytes, answers stay CBOR:
  - *signing in:* `enrol_begin`, `enrol_session_sign`, `enrol_registered`, `enrol_complete`, `device_list_body`, `device_list_published`, `sealed_objects`, `state_sealed_uploaded`, `session_sign`, `session_store`, `session_clear`, `key_packages`, `instance_signer_key_pin`
  - *groups:* `group_row`, `group_create`, `group_registered`, `group_join_external`, `group_joined`, `welcomes_apply`, `group_heal_snapshot`, `commit_build`, `commit_confirm`, `commit_abort`, `group_apply`, `cursor_body`, `cursor_acked`, `message_deleted`
  - *trust:* `proposed_adds`, `device_list_ingest_add`, `pending_leaves`, `device_list_ingest`, `ingest_device_list`, `account_kind_ingest`, `authority_set`, `ingest_removals`
  - *sending:* `send_prepare`, `send_encrypt`, `send_confirm`, `send_requeue`, `send_fail`, `outbox`
  - *calls:* `call_group_create`, `call_group_join_external`, `call_join_check`, `call_leave_proposal`, `call_group_forget`. **`call_media_epoch` is not exported:** a call key never crosses. Rust reads it through `with_client`.
- `signup_begin` and `signup_complete` are not exported either. A test or a seeder that needs a signed-up store in a file opens it with `open_connection` and signs up through `ClientCore`.

- [ ] **Step 1: Write the failing tests** `tests/store.rs`. `store(header)` makes the file with `open_connection`, then `ClientCore::signup_begin` and `signup_complete` as the fixture `ready_core` does in memory:

```rust
#[test] fn a_readable_header_shows_sqlite_and_nothing_else() {
    let s = store(HeaderMode::Readable);                       // signed up, one group, one message with MARKER in it
    let bytes = std::fs::read(&s.path).unwrap();
    assert_eq!(&bytes[..16], b"SQLite format 3\0");
    assert!(!contains(&bytes, MARKER.as_bytes()));
    assert!(!contains(&bytes[32..], b"CREATE TABLE"));
}
#[test] fn an_encrypted_header_stays_as_the_desktop_writes_it() {
    let s = store(HeaderMode::Encrypted);
    assert_ne!(&std::fs::read(&s.path).unwrap()[..16], b"SQLite format 3\0");
    assert!(dilla_core::native_store::open_keyed(&s.path, flags(), &KEY, |_| Ok(())).is_ok());
}
#[test] fn without_its_salt_a_readable_store_does_not_open() {
    let s = store(HeaderMode::Readable);
    let code = open_err(&s.path, &KEY, Some([9; 16]), HeaderMode::Readable);
    assert_eq!(code, "E_STORE_KEY");
}
#[test] fn a_second_process_is_refused_while_the_store_is_open() {
    let s = store(HeaderMode::Readable);
    let first = open(&s, LockMode::Held);
    assert_eq!(child_opens(&s), "E_STORE_LOCKED");             // re-runs this test binary as a child
    first.shut().unwrap();
    assert_eq!(child_opens(&s), "ok");
}
#[test] fn converting_keeps_every_row() {
    let old = store(HeaderMode::Encrypted);
    let new = converted(&old);
    assert_eq!(all_rows(&old), all_rows(&new));                // every table, ordered, compared as bytes
}
```

  and `tests/surface.rs`:
  - `a_panic_becomes_an_error_and_poisons_the_handle`: a method behind the cargo feature `panic-test` panics; the call answers `E_PANICKED`, the next `E_CORE_POISONED`. It is a feature because an integration test does not see `#[cfg(test)]` items;
  - `a_panic_prints_a_code_and_not_its_text`: the text of that panic is on neither output of a child process;
  - `an_error_carries_only_its_code`;
  - `an_id_of_the_wrong_length_is_refused` (`E_INPUT`);
  - `every_exported_function_can_fail`: reads the source; each `pub fn` in an exported block or under `#[uniffi::export]` returns `Result`, and none is named `close`.

- [ ] **Step 2: Run** `m0cargo test -p m0-core-ffi --features panic-test`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The key order for `Readable` is cipher, `plaintext_header_size = 32`, then `raw:` with key and salt as 96 hex digits, then a real read, then WAL; `attempt` in `core/dilla-core/src/native_store.rs` is the model. `convert_store` copies page by page between two keyed connections with SQLite's backup call; if the library refuses, copy by `ATTACH`, and say which in the report. One `guard` wraps every exported body in `catch_unwind`. The default panic hook prints the panic's text, which may hold data: install one that prints `E_PANICKED` and nothing else.
- [ ] **Step 4: Run** Step 2's command again. Expected: PASS, 10 tests.
- [ ] **Step 5: Generate the glue.** `m0cargo build -p m0-core-ffi --release`, then `m0cargo run -p uniffi-bindgen -- generate $CARGO_TARGET_DIR/release/libm0_core_ffi.so --language kotlin --out-dir $M0_OUT/gen/kotlin/m0_core_ffi`, and the same with `swift`. Expected: all exit 0. Generated files never enter git.
- [ ] **Step 6: Prune** (`$M0/scripts/prune.sh`) **and commit** the files above: `mobile m0: the text binding over dilla-core`.

---

### Task 3 (a): The seeded store and its timings on Linux

**Files:**
- Modify in `experiments/mobile-m0/crates/m0-seed/`: `src/lib.rs`
- Create in `experiments/mobile-m0/crates/m0-seed/`: `src/main.rs`, `src/measure.rs`, `tests/shape.rs`
- Create: `experiments/mobile-m0/results/a.md`

**Interfaces:**
- Consumes:
  - from `m0-core-ffi`: `open_connection(path, key, salt, header) -> Result<ConnHandle, M0Error>`; `M0Core::open(path, key, salt, header, lock)`, `shut()`, `timeline(group, before_seq, limit)`, `groups()`; `HeaderMode::{Encrypted, Readable}`, `LockMode::{None, Held}`;
  - the fixtures of `core/dilla-core/tests/client_support/mod.rs`, included by `#[path]` (`Relay`, `Core`, `RawPeer`, `Instance`);
  - `check-results.mjs`; a result file needs the line `Limits this plan set itself: <ids>.`
- Produces:
  - `m0-seed offline --out <dir>`: `store.db` and `store.json` (key, salt, big channel's group id, counts), mode 0600
  - `m0-seed offline --small --out <dir>`: the same shape with 1 % of the messages, for tests
  - `m0-seed measure --store <dir> --json <file>`: `{"device","model","system","simulator","build","app_build","open_ms":[…],"page_ms":[…],"pages":n,"rss_mb":x}`
  - `struct Shape { groups, messages, big_messages, big_members, server_channels, dms, median_members }` and `fn shape_of(core: &M0Core, conn: &ConnHandle) -> Shape`

**The shape** (50 groups, 100,000 messages): one channel with 200 members and 10,000 messages; 29 channels with 20 members and 2,800 messages each; 20 direct messages with 2 members and 440 each. On top, 5,000 reactions and 2,000 edits. Bodies are 20 to 400 characters from a fixed seed. Eight senders in each channel. **`--small`** (1,000 messages): 100 in the big channel, 28 in each of the 29 channels, and 88 in the direct messages: 12 with 4 and 8 with 5.

- [ ] **Step 1: Write the failing test** `tests/shape.rs`:

```rust
#[test] fn the_seed_has_the_shape_the_spec_names() {
    let (core, conn) = open_small();
    let s = shape_of(&core, &conn);                            // counted from the finished store, not from the plan
    assert_eq!((s.groups, s.server_channels, s.dms), (50, 30, 20));
    assert_eq!(s.big_members, 200);
    assert_eq!(s.median_members, 20);
    assert_eq!((s.messages, s.big_messages), (1_000, 100));    // --small; the full run asserts 100_000 and 10_000
}
#[test] fn every_seeded_message_was_really_decrypted() {
    let (core, _conn) = open_small();
    assert_eq!(rows_with_status_other_than_shown(&core), 0);
}
```

  Member counts come from loading each group with `DillaGroup` over the finished store and asking `member_count()`, never from the seeder's own numbers.
- [ ] **Step 2: Run** `m0cargo test -p m0-seed --release`. Expected: FAIL.
- [ ] **Step 3: Implement.** The seeder opens the file with `open_connection` and signs up through `ClientCore`. Senders and the big group's members live in memory; the store under test is a file that takes pages of 256 through `group_apply`, as a client does. Every member's device list is taken in first, or rows wait as unverified. Durability is off while seeding and back on, with a checkpoint, before the counts are read. **Run again.** Expected: PASS, 2 tests.
- [ ] **Step 4: Seed the full store** into `$M0_OUT/state/seed-a/`, with a readable header. `main` asserts the full `Shape` before it writes `store.json`. Record seconds and file size. If the file is over 1.5 GB, stop and report: it has to be copied to a phone.
- [ ] **Step 5: Write the measuring harness** `src/measure.rs`. Its method is the one every device follows:
  - `open_ms`: 20 fresh processes. The clock starts before `M0Core::open` and stops when `groups()` has answered. On Linux the file is dropped from the page cache before each run (`posix_fadvise`, `DONTNEED`).
  - `page_ms`: all 200 pages of the big channel from the newest to the oldest through `timeline(group, before_seq, 50)`, then the first page of each other group. It asserts 50 rows a page, 10,000 different sequence numbers in all, and that decoding into records is inside the clock.
  - It reports the maximum, the median and the 95th percentile. **The verdict uses the maximum,** because the spec says "any page".
  - Tests: `open_is_measured_in_a_fresh_process` (20 process ids, all different) and `a_debug_build_refuses_to_measure`.
- [ ] **Step 6: Run** `m0cargo run -p m0-seed --release -- measure --store $M0_OUT/state/seed-a --json $M0_OUT/state/a-linux.json`. Record it in `results/a.md` under "Not the verdict", device `linux`. If Linux is already over a limit, report before going on: a phone will not be faster. The likely suspects are the `COUNT` and join work in `timeline_sql` and the migrations at each open.
- [ ] **Step 7: Write `results/a.md`** with a1–a4 as NOT MEASURED and the line `Limits this plan set itself: a3, a4.` **Run** `node $M0/scripts/check-results.mjs $M0/results/a.md`. Expected: exit 0.
- [ ] **Step 8: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: the 100,000-message store and its timings on linux`.

---

### Task 4 (a): Android: the core on the emulator

**Files:**
- Create in `experiments/mobile-m0/android/`: `settings.gradle.kts`, `build.gradle.kts`, `gradle.properties`, `gradlew`, `gradlew.bat`, `gradle/wrapper/gradle-wrapper.properties`, `gradle/wrapper/gradle-wrapper.jar`
- Create: `experiments/mobile-m0/android/core/build.gradle.kts` (plain JVM module, generated Kotlin and JNA), `experiments/mobile-m0/android/core/src/test/kotlin/CoreSmokeTest.kt`
- Create in `experiments/mobile-m0/android/spike/`: `build.gradle.kts`, `src/main/AndroidManifest.xml`, `src/main/kotlin/chat/dilla/m0/MeasureActivity.kt`
- Create empty modules: `experiments/mobile-m0/android/client/build.gradle.kts`, `experiments/mobile-m0/android/push/build.gradle.kts`, `experiments/mobile-m0/android/push/src/main/AndroidManifest.xml`
- Create in `experiments/mobile-m0/scripts/`: `build-android.sh`, `emulator.sh`, `shot.sh`, `emulator-a.mjs`
- Create: `experiments/mobile-m0/crates/m0-core-ffi/src/selftest.rs`
- Modify: `experiments/mobile-m0/crates/m0-core-ffi/src/lib.rs` (the module, behind `selftest`), `experiments/mobile-m0/results/a.md`, `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes:
  - `M0Core.open(path, key, salt, HeaderMode, LockMode)`, `timeline(group, beforeSeq, limit)`, `groups()`, `shut()`, and the error `M0Exception.Core(code)`, from the generated Kotlin in `$M0_OUT/gen/kotlin/m0_core_ffi` and `libm0_core_ffi`;
  - `$M0_OUT/state/seed-a/` with `store.db` and `store.json` (key, salt, big channel's group id); `m0-seed offline --small --out <dir>` for a small one;
  - `. $M0/scripts/env-android.sh <aarch64|x86_64>`, `m0gradle`, `record.mjs`, `check-results.mjs`.
- Produces:
  - `build-android.sh <aarch64|x86_64> [m0-core-ffi|m0-calls-ffi]`: the stripped library in the `:core` module's `jniLibs` under `$M0_OUT/gradle`, and its generated Kotlin. The Gradle property `m0.lib` (default `m0_core_ffi`) picks the library the app carries.
  - `emulator.sh start|stop`: the AVD `m0` in `$M0_OUT/avd`, made on first use with `avdmanager` from the installed image `system-images;android-35;google_apis;x86_64`. Started with `-no-window`, or with a window when `M0_EMULATOR_WINDOW=1`; `start` returns when `sys.boot_completed` is 1.
  - `M0_SERIAL=<serial> shot.sh <task> <name> [--record <seconds, at most 20>]`: a screenshot or a recording into `$M0_OUT/shots/<task>/`.
  - `selftest_group_round() -> Result<SelfTest, M0Error>` with `SelfTest { created: u32, joined: u32, read_back: u32 }`: this device creates a group that a second in-memory core joins, joins one that the other created, and each reads the other's message. It runs on the phone's processor, with the fixture `Relay` as the server.
  - App id `chat.dilla.m0`, never `chat.dilla.app`.

- [ ] **Step 1: Set up Gradle.** Make the wrapper with the unpacked Gradle, after writing `settings.gradle.kts`: `(cd "$M0/android" && "$HOME"/.gradle/wrapper/dists/gradle-8.14.3-all/*/gradle-8.14.3/bin/gradle wrapper --gradle-version 8.14.3 --distribution-type all --no-validate-url --offline)`. The properties file must then say `distributionUrl=https\://services.gradle.org/distributions/gradle-8.14.3-all.zip`: a `-bin` address would download a second Gradle.
  - `settings.gradle.kts` has `include(":core", ":spike", ":client", ":push")`, so later tasks do not touch it.
  - The root build file reads `M0_OUT` once and puts every module's build folder under `$M0_OUT/gradle/<module>`.
  - `gradle.properties` has `kotlin.compiler.execution.strategy=in-process`, `org.gradle.daemon=false` and `kotlin.project.persistent.dir` under `$M0_OUT/gradle`, so nothing is written elsewhere.
  - Android plugin 8.13.0 and `kotlin-gradle-plugin` 2.0.21 come through `buildscript`, because the plugin markers are not cached.

  Rows L8 and L10 are downloaded by the first run. Add their versions and digests to `results/installed.md`.
- [ ] **Step 2: Write the failing test** `CoreSmokeTest.kt`, on plain Java 21 with **JUnit 4.13.2** (`kotlin-test` and JUnit 5 are not on the list):

```kotlin
@Test fun theGeneratedGlueOpensAndPages() {
    val core = M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
    val rows = core.timeline(store.bigGroup, 0u, 50u)
    assertEquals(50, rows.size)
    core.shut()
}
@Test fun aSecondOpenIsAnErrorAndNotACrash() {
    val first = M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
    val e = Assert.assertThrows(M0Exception.Core::class.java) {
        M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
    }
    assertEquals("E_STORE_LOCKED", e.code)
    first.shut()
}
```

- [ ] **Step 3: Run** `m0gradle :core:test`. Expected: FAIL. **Implement** the module. **Run again.** Expected: PASS, 2 tests.
- [ ] **Step 4: Cross-compile.** `$M0/scripts/build-android.sh x86_64` and `aarch64`, each with `selftest`. Expected: exit 0. If a crate fails, the finding is the crate's name and the first error, not a workaround. Record both stripped sizes.
- [ ] **Step 5: Measure on the emulator.** `M0_SERIAL=emulator-<port> node $M0/scripts/emulator-a.mjs` takes an emulator that has booted, installs the APK of build type `measure` (release code with `debuggable true`, because `run-as` needs it), pushes the store into the app's private folder with `run-as`, starts the activity 20 times with `am force-stop` between, and pulls the JSON. The activity follows this method: `open_ms` runs from before `M0Core.open` to the answer of `groups()`; `page_ms` covers all 200 pages of the big channel and the first page of each other group; the maximum counts. Then one `selftest_group_round`. Expected: `created 1, joined 1, read_back 2`.
- [ ] **Step 6: Record.** a4 is the smaller of `created` and `joined`; `record.mjs` makes the row from the activity's JSON. The emulator's timings go under "Not the verdict". **Run** `node $M0/scripts/check-results.mjs $M0/results/a.md`. Expected: exit 0.
- [ ] **Step 7: Prune** (`$M0/scripts/prune.sh`) **and commit** the files above, each by name: `mobile m0: the core on the android emulator`.

---

### Task 5 (a): The core on the iPhone [Mac] [iPhone] [owner]

**Files:**
- Create in `experiments/mobile-m0/ios/`: `project.yml` (XcodeGen; app `chat.dilla.m0`, iOS 18.0), `App/M0App.swift`, `App/MeasureView.swift`, `App/Info.plist`
- Create: `experiments/mobile-m0/scripts/build-ios.sh`
- Modify: `experiments/mobile-m0/results/a.md`, `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes:
  - `m0-core-ffi` with `M0Core.open(path:key:salt:header:lock:)`, `groups()`, `timeline(group:beforeSeq:limit:)`, `shut()`, and behind the feature `selftest` `selftestGroupRound() -> SelfTest { created, joined, readBack }`;
  - `m0-seed offline --out <dir>`: `store.db` and `store.json` (key, salt, big channel's group id, counts);
  - `record.mjs`, `check-results.mjs`, `prune.sh`.
- Produces:
  - `build-ios.sh <device|simulator>`: `$M0_OUT/ios/M0Core.xcframework` from the static library, with `IPHONEOS_DEPLOYMENT_TARGET=18.0`, and its generated Swift;
  - `Measure.run(store: URL) async -> Data`: `{"device","model","system","simulator","build","app_build","open_ms":[…],"page_ms":[…],"pages":n,"rss_mb":x}`.

**Prepared without the owner**

- [ ] **Step 1 [Mac]:** Fetch and check out `feat/mobile-m0` in the Mac's clone; leave its two old untracked folders alone. Run `xcodebuild -checkFirstLaunchStatus`: expected exit 0. Install M1, M3 and what is missing of M4, all per user. Check each published digest and add the rows to `results/installed.md`.
- [ ] **Step 2 [Mac]:** `$M0/scripts/build-ios.sh device` and `simulator`. Expected: exit 0. Write `project.yml` without a team id and generate the project. Build the device target in Release with `CODE_SIGNING_ALLOWED=NO`. Expected: exit 0. Record the size of the linked app.
- [ ] **Step 3 [Mac]:** Seed the full store on the Mac into `$M0_OUT/state/seed-a` (`m0cargo run -p m0-seed --release -- offline --out …`), and a small one with `--small`. On a simulator, open the small store and run one `selftestGroupRound`. **Preparation, not a verdict:** `record.mjs` refuses these numbers.
- [ ] **Step 4 [Mac]: Commit** the files above, without `results/a.md`: `mobile m0: the core in an ios test app`.

**With the owner**

- [ ] **Step 5 [Mac] [iPhone] [owner]:** The owner connects and unlocks the phone, picks the team in Xcode and allows the first install. Nothing about signing is committed.
- [ ] **Step 6 [Mac] [iPhone]:** Copy the seeded store with `xcrun devicectl device copy to`. Release configuration, started from the home screen or by `devicectl` and **not** by Xcode: the debugger changes the timings.
- [ ] **Step 7 [iPhone] [owner]:** Restart the phone, unlock it, wait two minutes, then 20 launches. `devicectl device process launch --terminate-existing` makes each one fresh. `open_ms` runs from before `M0Core.open` to the answer of `groups()`; `page_ms` covers all 200 pages of the big channel and the first page of each other group. The first launch after the restart is the coldest: note it apart; it counts in the maximum.
- [ ] **Step 8 [iPhone]:** One `selftestGroupRound`. Expected: `created 1, joined 1, readBack 2`. a3 is the smaller of the first two.
- [ ] **Step 9:** Fill a1–a3 with `record.mjs`. **Run** `node $M0/scripts/check-results.mjs $M0/results/a.md`. Expected: exit 0. On a NO-GO, add the time split into keying, migrations and `groups()`, since a no-go here means "replace the crate at fault".
- [ ] **Step 10: Prune and commit** `results/a.md`: `mobile m0: spike a measured on the iphone`.

---

### Task 6 (b): The check, the desktop peer and the list to count against

**Files:**
- Modify: `experiments/mobile-m0/crates/m0-peer/src/main.rs`
- Create in `experiments/mobile-m0/crates/m0-peer/`: `src/lib.rs`, `src/ledger.rs`, `tests/ledger.rs`
- Create in `experiments/mobile-m0/scripts/`: `check-b.mjs`, `count-lines.mjs`, `count-lines.test.mjs`
- Create: `experiments/mobile-m0/v1-areas.json`, `experiments/mobile-m0/results/b.md`

**Interfaces:**
- Consumes: `run-host.mjs [--lan <ip>] [--port] [--data <dir>]`, which prints `{"public","control","invites"}`; `dilla_client::testing::host::sign_up_at(public, control, root, invite, username, display)`. `sign_up` does not fit: it takes a `Host` that only Rust can start.
- Produces:
  - `m0-peer --world <file>` is **the desktop's own client library**: `dilla_client::Client`, against the host whose JSON line is in `<file>`. Its data folder is under `$M0_OUT/state`. It reads JSON lines on stdin. `{"op":"setup"}` makes a server with one channel, the phone's account and its secrets file (mode 0600); `{"op":"send","n":3}`, `{"op":"wait","n":3}`, `{"op":"ledger"}`.
  - **The client under test is a program with the same lines on both platforms:** `{"op":"sign_in"}`, `{"op":"servers"}`, `{"op":"send","n":1}`, `{"op":"offline"}`, `{"op":"online"}`, `{"op":"ledger"}`. In an app, the same six are buttons. A ledger is a list of `[seq, sha256(msg_id)[..8]]`; no text leaves either side.
  - `compare(sent: &[Entry], shown: &[Entry]) -> Verdict { missing, doubled, out_of_order }` with `clean()`, which is false when `sent` is empty.
  - `check-b.mjs --client <peer|swift-linux|kotlin-jvm|android-emulator|manual> [--lan <ip>] [--offline-seconds n] [--kill-at-random]`. It starts the host and the peer itself.
  - `v1-areas.json`: `[{"area","v1":true,"spike_covers":0.0–1.0,"desktop_paths":[…],"ts_paths":[…]}]`

- [ ] **Step 1: Write the failing tests** `tests/ledger.rs`, the control runs of this spike:

```rust
#[test] fn a_dropped_message_is_seen()  { let mut s = ten(); let all = ten(); s.remove(4); assert_eq!(compare(&all, &s).missing, 1); }
#[test] fn a_doubled_message_is_seen()  { let mut s = ten(); s.push(s[4]); assert_eq!(compare(&ten(), &s).doubled, 1); }
#[test] fn a_swapped_pair_is_seen()     { let mut s = ten(); s.swap(2, 3); assert_eq!(compare(&ten(), &s).out_of_order, 1); }
#[test] fn the_same_list_is_clean()     { assert!(compare(&ten(), &ten()).clean()); }
#[test] fn an_empty_ledger_is_not_clean() { assert!(!compare(&[], &[]).clean()); }
```

- [ ] **Step 2: Run** `m0cargo test -p m0-peer --test ledger`. Expected: FAIL. **Implement** and **run again.** Expected: PASS, 5 tests.
- [ ] **Step 3: Write `check-b.mjs`,** the check of the go criterion, one numbered step each:
  1. sign in as a new device: password, authenticator code, recovery key;
  2. list servers: the one server and its channel;
  3. the peer sends 3, the client shows 3; the client sends 3, the peer shows 3. Both ledgers hold 6 entries;
  4. offline: the client's connection closes. For **600 s** the peer sends 40 messages, edits 2, deletes 1, adds one member and removes one, so the epoch moves;
  5. online: within 60 s the ledgers agree: 0 missing, 0 doubled, 0 out of order, and at least 46 entries sent;
  6. the client process is killed and started again: the ledger is the same.

  The number for b1 to b3 is `6 − steps passed`, so a run that stops early counts the steps it never reached. `--offline-seconds 5` is for development. A run under 600 s prints `NOT THE CHECK` and exits 3.
- [ ] **Step 4: Prove the check on a client known to work.** A second `m0-peer` plays the client under test. **Run** `node $M0/scripts/check-b.mjs --client peer`. Expected: 6 of 6 steps, exit 0. A failure here is a fault of the check.
- [ ] **Step 5: Freeze the list before any Swift is written.** `v1-areas.json` has a row for each area of the spec's v1 list (section 1), with the paths of the desktop client that do it and those of the removed browser client at `a968333fc^:packages/client-core/src`. Areas v1 leaves out are listed with `"v1": false`. `spike_covers` is filled now for what the spike will build (sign-in without passkey or browser; gateway; catch-up; timeline; sending text) and changed later only downwards.
- [ ] **Step 6: Write `count-lines.mjs`** with a test. Lines are physical lines without test files and generated files, the measure behind the spec's 22,000. For each covered area, `r = spike lines / (yardstick lines × spike_covers)`. `projection = Σ over v1 areas (yardstick lines × r)`, with the median `r` for areas the spike did not touch. It is computed against both yardsticks; **the higher result is the number,** and both are printed. Tests: `an_area_left_out_of_v1_adds_nothing`, `the_higher_projection_wins`. **Run** `node --test $M0/scripts/count-lines.test.mjs`. Expected: PASS, 2 tests.
- [ ] **Step 7: Write `results/b.md`** with b1–b5 NOT MEASURED and the line `Limits this plan set itself: b1, b2, b3.` **Run** `node $M0/scripts/check-results.mjs $M0/results/b.md`. Expected: exit 0.
- [ ] **Step 8: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: the hand-run check, the desktop peer and the v1 list`.

---

### Task 7 (b): The Swift client, on Linux

This is the largest single piece. Its review comes in two parts: after sign-in (Step 5) and after sync (Step 8).

**Files:**
- Create in `experiments/mobile-m0/ios/DillaClient/`: `Package.swift`
- Create in `experiments/mobile-m0/ios/DillaClient/Sources/DillaClient/`: `Cbor.swift`, `Transport.swift`, `Http.swift`, `Gateway.swift`, `SignIn.swift`, `CoreActor.swift`, `SyncEngine.swift`, `Sender.swift`, `Trust.swift`, `Client.swift`
- Create: `experiments/mobile-m0/ios/DillaClient/Sources/m0-client/main.swift`
- Create in `experiments/mobile-m0/ios/DillaClient/Tests/DillaClientTests/`: `CborTests.swift`, `WebSocketProbeTests.swift`, `SignInTests.swift`, `SyncTests.swift`
- Create: `experiments/mobile-m0/scripts/swift.sh`
- Modify: `experiments/mobile-m0/results/b.md`, `experiments/mobile-m0/scripts/check-b.mjs` (the client `swift-linux`)

**Interfaces:**
- Consumes:
  - `libm0_core_ffi.so` in `$CARGO_TARGET_DIR/release` and its generated Swift in `$M0_OUT/gen/swift/m0_core_ffi`: `M0Core.open(path:key:salt:header:lock:)`, `shut()`, `timeline`, `groups`, `identity`, `session`, and the pass-through methods that keep the names of `ClientCore` (`enrol_*`, `session_*`, `group_*`, `welcomes_apply`, `commit_*`, `cursor_*`, `device_list_*`, `ingest_*`, `send_*`, `outbox`), with bytes in and CBOR out; `shortHash(bytes:)` for ledgers, since Swift on Linux has no CryptoKit;
  - `node $M0/scripts/check-b.mjs --client swift-linux`. The program under test reads JSON lines: `sign_in`, `servers`, `send` with `n`, `offline`, `online`, `ledger`; a ledger is a list of `[seq, short hash of the message id]`; the secrets file of the test account has mode 0600;
  - `node $M0/scripts/run-host.mjs`, which prints `{"public","control","invites"}`.
- Produces:

```swift
public protocol GatewaySocket: Sendable { func send(_ frame: Data) async throws; func receive() async throws -> Data; func shut() async }
public protocol KeyStore: Sendable { func load(_ name: String) throws -> Data?; func save(_ name: String, _ value: Data) throws; func remove(_ name: String) throws }
public actor CoreActor { public init(path: String, keys: KeyStore, server: String) throws; public func shut() async }
public actor DillaClient {
    public init(server: URL, data: URL, keys: KeyStore, socket: @escaping @Sendable (URL) async throws -> GatewaySocket)
    public func signIn(user: String, password: String, code: String, recoveryKey: String) async throws
    public func servers() async throws -> [ServerRow]
    public func connect() async throws                  // identify, catch up every group, then live
    public func disconnect() async                      // finish the write, save cursors, close the store
    public func send(_ text: String, to channel: Data) async throws
    public func bringUpToDate(group: Data) async throws -> [TimelineRow]   // one group, then stop: spike d
    public func renewSession() async throws             // challenge, sign with the device key, store
}
```

  `swift.sh <swift arguments>` runs the image `docker.io/library/swift@sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec` with `podman run --rm --network host --security-opt label=disable`, `$ROOT` mounted read-only and `$M0_OUT` read-write at their own paths, `HOME` and `--scratch-path` under `$M0_OUT/swift`.

- [ ] **Step 1: Answer the riskiest question first.** `WebSocketProbeTests.swift`: `foundationOpensAWebSocketOnLinux` opens `URLSessionWebSocketTask` to the test host's `/gateway` and reads `hello` (op 0, whose first element contains wire 10). **Run** `$M0/scripts/swift.sh test --filter foundationOpensAWebSocketOnLinux`.
  - Foundation on Linux uses libcurl's WebSocket calls, there from 7.86 but only in a libcurl built with them. That is why the image is Ubuntu 26.04 (`resolute`) and not 24.04.
  - **If it fails:** write a small RFC 6455 client over a socket behind `GatewaySocket`, about 200 lines, plain `ws://` only. Mark b3 "with a substitute socket" and count those lines apart. The owner then hears both facts.
- [ ] **Step 2: Check that the library loads.** `$ROOT/scripts/check-glibc-max.sh 2.43 $CARGO_TARGET_DIR/release/libm0_core_ffi.so`: this machine has glibc 2.44, the image an older one. If it fails, build the Rust library inside the container with the mounted toolchain.
- [ ] **Step 3: Write the failing tests for sign-in.**
  - `CborTests`: every case of `protocol/vectors/frames.json` decodes and encodes back to the same bytes; a non-shortest integer, an unsorted map and trailing bytes are refused.
  - `SignInTests`, against the test host: `aNewDeviceSignsInWithPasswordCodeAndRecoveryKey`; `aWrongCodeIsACodeAndNothingElse`; `aRenewedSessionIsSignedByTheDeviceKey`.
- [ ] **Step 4: Run** `$M0/scripts/swift.sh test --filter 'CborTests|SignInTests'`. Expected: FAIL.
- [ ] **Step 5: Implement** the codec, the transport, `SignIn` and `CoreActor`. Rules come from the pages (`protocol/02`, `03`, `09` § Socket requests); where a page is silent, from `clients/desktop/dilla-client/src/signin.rs`. **Each time the page did not suffice, add a line to `results/b.md` under "The pages do not say":** that list is the first draft of `protocol/11`. No Apple-only import in `Sources/DillaClient`. **Run** Step 4's command again. Expected: PASS. **Commit** the files so far, each by name: `mobile m0: a swift client signs in, on linux`. This is the first review.
- [ ] **Step 6: Write the failing tests** `SyncTests`, against a scripted `GatewaySocket`: `aLiveFrameBelowNextSeqIsDropped`; `aGapStartsACatchUpAndAppliesOnce`; `anAnswerLostOnSendDoesNotPostTwice` (catch up first, resend only if the echo is absent); `closingInTheMiddleOfAPageLosesNothing`; `aRemovalFeedIsReadBeforeAGroupIsShown`. **Run** `$M0/scripts/swift.sh test --filter SyncTests`. Expected: FAIL.
- [ ] **Step 7: Implement** sync, sending and trust by the same rule; where the pages are silent, `clients/desktop/dilla-client/src/sync/mod.rs:1-45`. **Run** `$M0/scripts/swift.sh test`. Expected: PASS.
- [ ] **Step 8: The check.** `node $M0/scripts/check-b.mjs --client swift-linux`. Expected: 6 of 6 after a real 600 s offline, exit 0. Then three more runs with `--kill-at-random`: the client is killed at a random moment during step 5 of the check.
- [ ] **Step 9: Record** b3 with `record.mjs`; the lines by area; hours of work with start and end times (an agent's hours, said as such, not a person's days). b4 stays NOT MEASURED here. **Run** `node $M0/scripts/check-results.mjs $M0/results/b.md`. Expected: exit 0.
- [ ] **Step 10: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: a small swift client, checked on linux`.

---

### Task 8 (b): The Kotlin client, and the projection

**Files:**
- Modify: `experiments/mobile-m0/android/client/build.gradle.kts` (plain JVM, no Android classes; an empty module so far)
- Create in `experiments/mobile-m0/android/client/src/main/kotlin/chat/dilla/m0/client/`: `Cbor.kt`, `Transport.kt`, `Http.kt`, `Gateway.kt`, `SignIn.kt`, `CoreDispatcher.kt`, `SyncEngine.kt`, `Sender.kt`, `Trust.kt`, `DillaClient.kt`, `Main.kt`
- Create in `experiments/mobile-m0/android/client/src/test/kotlin/chat/dilla/m0/client/`: `CborTest.kt`, `SyncTest.kt`
- Create: `experiments/mobile-m0/android/spike/src/main/kotlin/chat/dilla/m0/ClientActivity.kt`
- Modify: `experiments/mobile-m0/android/spike/src/main/AndroidManifest.xml`, `experiments/mobile-m0/android/spike/build.gradle.kts`, `experiments/mobile-m0/scripts/check-b.mjs` (the clients `kotlin-jvm` and `android-emulator`), `experiments/mobile-m0/results/b.md`

**Interfaces:**
- Consumes:
  - the Gradle module `:core`: the generated Kotlin of `M0Core` with `open`, `shut`, `timeline`, `groups`, `identity`, `session`, the pass-through methods that keep the names of `ClientCore`, and `shortHash(bytes)`;
  - `m0gradle`, `emulator.sh start|stop`, `shot.sh <task> <name>`, `build-android.sh x86_64`, `count-lines.mjs`, `record.mjs`;
  - `check-b.mjs --client <name>`. The program under test reads JSON lines: `sign_in`, `servers`, `send` with `n`, `offline`, `online`, `ledger`; a ledger is a list of `[seq, short hash of the message id]`.
- Produces:

```kotlin
interface GatewaySocket { suspend fun send(frame: ByteArray); suspend fun receive(): ByteArray; suspend fun shut() }
interface KeyStore { fun load(name: String): ByteArray?; fun save(name: String, value: ByteArray); fun remove(name: String) }
class DillaClient(server: String, data: File, keys: KeyStore, socket: suspend (String) -> GatewaySocket) {
    suspend fun signIn(user: String, password: String, code: String, recoveryKey: String)
    suspend fun servers(): List<ServerRow>
    suspend fun connect()                                   // identify, catch up every group, then live
    suspend fun disconnect()                                // finish the write, save cursors, close the store
    suspend fun send(text: String, channel: ByteArray)
    suspend fun bringUpToDate(group: ByteArray): List<TimelineRow>
    suspend fun renewSession()                              // challenge, sign with the device key, store
}
```

- [ ] **Step 1: Write the failing tests,** with JUnit 4.13.2 and `kotlinx-coroutines-core-jvm` 1.9.0.
  - `CborTest`: every case of `protocol/vectors/frames.json` decodes and encodes back to the same bytes; a non-shortest integer, an unsorted map and trailing bytes are refused.
  - `SyncTest`, against a scripted `GatewaySocket`: `aLiveFrameBelowNextSeqIsDropped`; `aGapStartsACatchUpAndAppliesOnce`; `anAnswerLostOnSendDoesNotPostTwice` (catch up first, resend only if the echo is absent); `closingInTheMiddleOfAPageLosesNothing`; `aRemovalFeedIsReadBeforeAGroupIsShown`.

  **Run** `m0gradle :client:test`. Expected: FAIL.
- [ ] **Step 2: Implement** from the pages (`protocol/02`, `03`, `09` § Socket requests) and the tests, with OkHttp for HTTP and WebSocket. Where a page is silent, read the section "The pages do not say" of `results/b.md`, then `clients/desktop/dilla-client/src/sync/mod.rs:1-45` and `signin.rs`. Add what that section lacks. **Run again.** Expected: PASS.
- [ ] **Step 3: The check on plain Java.** `node $M0/scripts/check-b.mjs --client kotlin-jvm`. Expected: 6 of 6.
- [ ] **Step 4: The check on the emulator.** `adb reverse tcp:18443 tcp:18443`, so the device's `127.0.0.1` is this machine; the spike's manifest allows cleartext for `127.0.0.1` only. The secrets file goes into the app's private folder with `run-as`; `ClientActivity` takes **only the operation's name** as an intent extra, because extras end up in Android's log. **Run** `node $M0/scripts/check-b.mjs --client android-emulator`. Expected: 6 of 6. Take `shot.sh task-8 first-sign-in` and `shot.sh task-8 first-messages`. Record b2 with `record.mjs`.
- [ ] **Step 5: The projection.** `node $M0/scripts/count-lines.mjs`. Record for each language: lines written, hours, share of the v1 list covered, both projections, and the higher as b4 (Swift) and b5 (Kotlin). Add what the number leaves out: screens, calls, notification code, and tests.
- [ ] **Step 6: Run** `node $M0/scripts/check-results.mjs $M0/results/b.md`. Expected: exit 0. If b4 or b5 is NO-GO, decision 3 goes to the owner with the table before M2 is planned.
- [ ] **Step 7: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: a small kotlin client and the size projection`.

---

### Task 9 (b): The Swift client on the iPhone [Mac] [iPhone]

**Files:**
- Create in `experiments/mobile-m0/ios/App/`: `ClientView.swift`, `KeychainStore.swift`
- Modify: `experiments/mobile-m0/ios/project.yml`, `experiments/mobile-m0/ios/App/Info.plist`, `experiments/mobile-m0/results/b.md`

**Interfaces:**
- Consumes:
  - the Swift package `ios/DillaClient`: `DillaClient(server:data:keys:socket:)` with `signIn(user:password:code:recoveryKey:)`, `servers()`, `connect()`, `disconnect()`, `send(_:to:)`; the protocols `GatewaySocket` and `KeyStore` (`load`, `save`, `remove`);
  - `build-ios.sh <device|simulator>`; `run-host.mjs`; `check-b.mjs --client manual`, which starts the host and drives the peer while a person or `simctl` works the client, and compares the client's ledger, a list of `[seq, short hash]`, from a file.
- Produces: `KeychainStore: KeyStore`, with items "after first unlock, this device only" in a shared access group.

**Prepared without the owner**

- [ ] **Step 1 [Mac]:** The host, the peer and the driver run on the Mac. Build them there:
  - `(cd "$ROOT" && go build -tags dilla_testhost -o "$DILLA_TESTHOST" ./cmd/dilla-testhost)`
  - `(cd "$ROOT" && cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked)`
  - `m0cargo build -p m0-peer --release`

  **Run** `node $M0/scripts/check-b.mjs --client peer --offline-seconds 5`. Expected: 6 of 6, `NOT THE CHECK`, exit 3. Read the state of the Mac's own firewall with `/usr/libexec/ApplicationFirewall/socketfilterfw --getglobalstate`. If it is on, macOS may ask once whether `dilla-testhost` may accept connections: that answer is **[owner]**. Change nothing.
- [ ] **Step 1b [Mac]:** Run the client's own tests on macOS: `HttpTests` first, then all but the checks. The two marked as known issues on Linux (the endless redirect) must pass here: Apple's Foundation is another implementation, and the size limit is proven only by this run. The test server's macOS code is compiled here for the first time.
- [ ] **Step 2 [Mac]:** The spike's `Info.plist` allows plain HTTP on the local network and has a local-network text. `ClientView` has six buttons: sign in, servers, send, offline, online, ledger. Build Release for the device with `CODE_SIGNING_ALLOWED=NO`. Expected: exit 0.
- [ ] **Step 3 [Mac]:** On a simulator: sign in and one message each way against the local host. Save `xcrun simctl io booted screenshot $M0_OUT/shots/task-9/first-sign-in.png` and `first-messages.png`. Preparation, not a verdict. **Commit** the files above without `results/b.md`: `mobile m0: the swift client in an ios app`.

**With the owner**

- [ ] **Step 4 [Mac] [iPhone] [owner]:** `node $M0/scripts/check-b.mjs --client manual --lan <the Mac's Wi-Fi address>`, which starts `node $M0/scripts/run-host.mjs --lan <address> --port 18443`. Install Release. The owner allows the local network once.
- [ ] **Step 5 [iPhone] [owner]:** Run the check by the app's six buttons, while the driver on the Mac reads the phone's ledger from the file it pulls with `devicectl`. Ten minutes in flight mode for step 4 of the check, on Wi-Fi again after it. Expected: 6 of 6.
- [ ] **Step 6 [iPhone] [owner]:** Once more with the real desktop app as the other person, by hand: a message each way.
- [ ] **Step 7:** Record b1 with `record.mjs`. **Run** `node $M0/scripts/check-results.mjs $M0/results/b.md`. Expected: exit 0. **Prune and commit** `results/b.md`: `mobile m0: spike b on the iphone`.

---

### Task 10a (d): Two programs on one store

**Files:**
- Modify: `experiments/mobile-m0/crates/m0-rounds/src/lib.rs`
- Create in `experiments/mobile-m0/crates/m0-rounds/`: `src/main.rs`, `tests/rounds.rs`

**Interfaces:**
- Consumes: `M0Core::open(path, key, salt, header, lock)`, `shut()`, `groups()`, `timeline(..)`, `M0Core::with_client(|core| …)` and `open_connection(path, key, salt, header)` from `m0-core-ffi`; `LockMode::{None, Held}`; the fixture `Relay` of `core/dilla-core/tests/client_support/mod.rs`, included by `#[path]`.
- Produces: `rounds(n: u32, lock: LockMode, kill: KillPlan) -> Report { missing, doubled, undecryptable, app_opens, wakes, lock_refusals }` with `KillPlan::{Never, EveryTenth}`, and the binary `m0-rounds`, which plays "app" or "extension" as a process of its own.

- [ ] **Step 1: Write the failing tests** `tests/rounds.rs`. Two real processes, "app" and "extension", share one store and are killed with SIGKILL at a random point of every tenth round:

```rust
#[test] fn a_thousand_rounds_lose_nothing() {
    let r = rounds(1000, LockMode::Held, KillPlan::EveryTenth);
    assert_eq!((r.missing, r.doubled, r.undecryptable), (0, 0, 0));
    assert!(r.app_opens > 200 && r.wakes > 200 && r.lock_refusals > 0, "the two never met: nothing was tested");
}
#[test] fn without_the_lock_the_harness_sees_the_loss() {        // the control: it must go wrong
    let r = rounds(200, LockMode::None, KillPlan::Never);
    assert!(r.missing + r.undecryptable > 0, "the harness cannot see a loss");
}
```

- [ ] **Step 2: Run** `m0cargo test -p m0-rounds --release`. Expected: FAIL. **Implement** and **run again.** Expected: PASS, 2 tests. A real loss with the lock held is a finding for the owner, not a flaky test: keep both processes' logs of codes.
- [ ] **Step 3: If the run without the lock loses nothing,** the harness is unproven. Do not weaken the test. Report it: d4 then stays NOT MEASURED, whatever the phone shows.
- [ ] **Step 4: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: two programs on one store`. The report gives the counts of both runs; Task 10b's implementer gets them from the controller for `results/d.md`.

---

### Task 10b (d): The seeded host and the wake, on Linux

**Files:**
- Create in `experiments/mobile-m0/crates/m0-peer/src/`: `seed_host.rs`, `rounds.rs`
- Create in `experiments/mobile-m0/ios/DillaClient/`: `Sources/DillaClient/Wake.swift`, `Sources/m0-wake/main.swift`, `Tests/DillaClientTests/WakeTests.swift`
- Modify: `experiments/mobile-m0/crates/m0-peer/src/main.rs`, `experiments/mobile-m0/ios/DillaClient/Package.swift`
- Create: `experiments/mobile-m0/results/d.md`

**Interfaces:**
- Consumes:
  - `convert_store(from, from_key, to, key, salt)`, `LockMode::Held`, error `E_STORE_LOCKED`;
  - `m0-peer --world <file>` with `setup`, `send`, `wait`, `ledger`; its `compare(sent, shown)`; `sign_up_at` of `dilla_client::testing::host`;
  - Swift: `DillaClient.bringUpToDate(group:) -> [TimelineRow]`, `renewSession()`, `KeyStore`, `GatewaySocket`; `swift.sh`;
  - `run-host.mjs --data <dir>`; the counts of the two `m0-rounds` runs (1,000 with the lock, 200 without), handed over by the controller.
- Produces:

```swift
public enum WakeOutcome: Sendable { case text(kind: PushKind), mention(ms: Int), generic(reason: String) }  // reason is a code
public struct WakeReport: Codable, Sendable { public var outcome: String; public var totalMs, lockMs, openMs, sessionMs, feedMs, readMs, requests: Int; public var peakBytes: UInt64 }
public struct Wake { public static func run(push: PushRecord, client: @Sendable () throws -> DillaClient, deadline: Duration) async -> (WakeOutcome, WakeReport) }
```

  - `PushRecord`: kind, channel, server or none, sender, position. The test push carries it in clear, with throwaway ids.
  - `m0-peer seed-host --world <file> --out <dir>` makes a store like spike a's **on a real test host**, since a store seeded against the fixture relay belongs to no server. The shape: 50 groups and 100,000 messages; one channel with 200 members and 10,000 messages, 29 channels with 20 members and 2,800 each, 20 direct messages with 440 each. It writes the phone's store with a readable header by `convert_store`.
  - `m0-peer rounds --n 1000 --membership 20`: in each round the peer makes 20 membership changes in the 200-member channel, posts 0 to 5 plain messages and one mention, or a direct message in every fourth round, and records the ledger.

- [ ] **Step 1: Prove that a kept host starts again,** before anything depends on it. Start the host with `--data $M0_OUT/state/host-d`, sign one account up, stop the host, start it on the same folder, sign in again. Expected: the sign-in works and the instance id is the same. (A restart adds a second instance row, `internal/dillad/dilladtest/host.go`, and the host reads the first without an order.) If it fails, the host must stay up from seeding to the last round: say so in `results/d.md`.
- [ ] **Step 2: Seed the host.** 200 accounts, 50 groups, 100,000 messages through the test host, which has no rate limit. If it takes over three hours, stop and write down the counts reached. **Under 50 groups, 100,000 messages or 200 members, d2 to d4 stay NOT MEASURED** and the numbers go under "Not the verdict". Keep `$M0_OUT/state/host-d`.
- [ ] **Step 3: Write the failing tests** `WakeTests.swift`: `aDirectMessageNeedsNoStore` (outcome `text`, the store file's modification time unchanged); `aMentionReadsTheFeedFirst` (the order of requests); `anExpiredSessionIsRenewedOnce`; `aHeldLockGivesTheGenericText` (`E_STORE_LOCKED`, within 200 ms); `twoWakesInOneProcessQueue`; `aDeadlineStopsBetweenTwoCoreCalls`. **Run** `$M0/scripts/swift.sh test --filter WakeTests`. Expected: FAIL. **Implement** `Wake.run`, each step one core call. **Run again.** Expected: PASS, 6 tests.
- [ ] **Step 4: Measure the wake on Linux.** `m0-wake` runs 100 rounds against `m0-peer rounds --membership 20` with a session that is **really dead**: the stored token is replaced by random bytes before each wake, so the server answers 401 and the renewal runs. (Waiting would not do: the host's clock follows the wall, and a session lives 12 idle hours.) `sessionMs` must be over 0 in every mention report, or the round does not count. Record the parts of `WakeReport` and the number of requests, under "Not the verdict".
- [ ] **Step 5: Lower the memory now.** Record the peak memory of `m0-wake`. SQLite's cache size, page batch size and the 200-member tree are the three levers. If Linux needs over 16 MB for the store and tree alone, say so before anyone picks up a phone.
- [ ] **Step 6:** Write `results/d.md`: d1–d5 NOT MEASURED, the line `Limits this plan set itself: d1, d2.`, and the counts of the two runs without a phone. **Run** `node $M0/scripts/check-results.mjs $M0/results/d.md`. Expected: exit 0.
- [ ] **Step 7: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: a seeded host and the wake, on linux`.

---

### Task 11 (d): The notification extension on the iPhone [Mac] [iPhone] [owner]

**Files:**
- Create in `experiments/mobile-m0/ios/NotifyExtension/`: `NotificationService.swift`, `Info.plist`, `NotifyExtension.entitlements`
- Create in `experiments/mobile-m0/ios/App/`: `Lifecycle.swift`, `MemoryProbe.swift`, `KillReports.swift`, `App.entitlements`
- Create in `experiments/mobile-m0/scripts/`: `send-push.mjs`, `send-push.test.mjs`, `rounds-iphone.mjs`
- Modify: `experiments/mobile-m0/ios/project.yml`, `experiments/mobile-m0/results/d.md`

**Interfaces:**
- Consumes:
  - `Wake.run(push:client:deadline:) -> (WakeOutcome, WakeReport)`; `WakeOutcome` is `text`, `mention(ms:)` or `generic(reason:)`; `WakeReport` has `outcome, totalMs, lockMs, openMs, sessionMs, feedMs, readMs, requests, peakBytes`; `PushRecord` has kind, channel, server or none, sender, position;
  - `KeychainStore` (items "after first unlock, this device only", shared group);
  - `m0-peer seed-host --world <file> --out <dir>` and `m0-peer rounds --n 1000 --membership 20`; `run-host.mjs --lan <ip> --port 18443 --data <dir>`;
  - `m0_core_ffi` alone is linked into the extension, never the calls library.
- Produces:
  - `send-push.mjs --serve --port 18555`, **started by the owner in a terminal of their own, once.** It alone knows the path of the Apple key, from variables the owner sets in that terminal. It listens on `127.0.0.1` only, takes `{"kind":"alert"|"voip","token","record"}` and answers `{"status": <Apple's status code>}`. Node's own HTTP/2 and ES256. It prints nothing else. Test, with a key made in the test: `the_token_is_signed_and_nothing_secret_is_printed`, `the_sender_listens_on_loopback_only`.
  - `MemoryProbe.start() -> Probe`, `Probe.peak() -> UInt64`: `phys_footprint` from `task_info`, sampled every 20 ms, beside the system's own peak value, with `os_proc_available_memory()` at the start. Together they give the extension's true limit, which nobody has documented.

**Prepared without the owner**

- [ ] **Step 1 [Mac]:** Write `send-push.test.mjs`. **Run** `node --test $M0/scripts/send-push.test.mjs`. Expected: FAIL. **Implement. Run again.** Expected: PASS, 2 tests. No step here or later sets the key's variables.
- [ ] **Step 2 [Mac]: Seed the host on the Mac,** where it will run: `node $M0/scripts/run-host.mjs --lan <the Mac's Wi-Fi address> --port 18443 --data $M0_OUT/state/host-d`, then `m0cargo run -p m0-peer --release -- seed-host --world <file> --out $M0_OUT/state/phone-d`. Under 50 groups, 100,000 messages or 200 members, d2 to d4 stay NOT MEASURED.
- [ ] **Step 3 [Mac]:** Build app and extension in Release with `CODE_SIGNING_ALLOWED=NO`. Expected: exit 0. The store goes to the app group container, key and salt to the shared keychain group. The app closes the store when it leaves the screen (5.5). A test switch in the extension replaces the stored session with random bytes **before every wake**. On a simulator, call `Wake.run` once from the app: preparation, not a verdict. **Commit** the files above without `results/d.md`: `mobile m0: the notification extension and the push sender`.

**With the owner**

- [ ] **Step 4 [owner]:** In the Apple account: app ids for the app and the extension, one app group, push. Then start `send-push.mjs --serve` in a terminal and leave it open. No agent opens the key, sets its variables or starts the sender.
- [ ] **Step 5 [Mac] [iPhone] [owner]:** Install both targets in Release. The owner allows notifications and opens the app once. Send one direct-message push. Expected: status 200 and the name-and-place text on the screen. Take a picture with `xcrun devicectl` if it can; otherwise the owner takes one.
- [ ] **Step 6 [iPhone]: The control runs first, 20 rounds each. Each must go wrong:**
  - encrypted header, store left open when the app is suspended: iOS should end the app with `0xdead10cc`;
  - readable header, `LockMode::Held` kept through suspension: records what iOS does about the lock file itself.

  The Mac copies the phone's crash logs with `devicectl` after each set. `KillReports` also reads the exit counts from MetricKit, which come at most once a day. **If the first control shows no kill, the detector is unproven: d5 stays NOT MEASURED until it can see one.**
- [ ] **Step 7 [iPhone] [owner]: 1,000 rounds.** `rounds-iphone.mjs` runs on the Mac with the phone on a cable. In each round the peer acts and one push is sent.
  - *First 500, phone unlocked, automatic lock off:* with probability 0.8 the app is opened by `devicectl` at a random moment from 2 s before to 10 s after the push, and left again after 1 to 8 s.
  - *Then the owner locks the phone; 500 more.* `devicectl` cannot open an app on a locked phone, so no app opens here.

  The extension writes one `WakeReport` line into the group container. At 15 to 20 s a round each half takes two to three hours; the script waits between the halves for the locked phone, and it resumes after a stop.
- [ ] **Step 8 [iPhone] [owner]: Only if the phone is at hand.** After a restart, before the first unlock, 5 pushes: each shows "New activity" and no store file is touched. This is not in the spike's row.
- [ ] **Step 9: Record,** from the JSON the app writes, with `record.mjs`.
  - A mention round counts only when its `sessionMs` is over 0: otherwise the session was not renewed inside the time.
  - d1: direct-message pushes whose shown text was not the name-and-place text. A generic text counts as missing, and so does a push without a report. Check the shown text with `getDeliveredNotifications` when the app next opens. A push Apple refused (any status but 200) is counted apart and named.
  - d2: the slowest mention. A mention push that ended `generic`, or left no report, counts as over 10 s. Only `E_STORE_LOCKED` while the app was open is set apart, with its count beside the verdict.
  - d3: the largest peak over all mention rounds.
  - d4: the ledger comparison after the last round **and** after a full catch-up in the app. It needs at least 1,000 sent messages in the peer's ledger. If `results/d.md` says that the Linux run without the lock saw no loss, d4 stays NOT MEASURED.
  - d5: kills of either program. The time or memory limit counts too.
  - Also the median parts of a wake, the count of `generic` outcomes by reason, and whether one shared session worked.
- [ ] **Step 10: Run** `node $M0/scripts/check-results.mjs $M0/results/d.md`. Expected: exit 0. Mixed evidence is a NO-GO (spec, section 13). **Prune and commit** `results/d.md`: `mobile m0: spike d on the iphone`.

---

### Task 12a (c): `dilla-media` builds and links for Android

**Files:**
- Create: `experiments/mobile-m0/scripts/fetch-webrtc.sh`
- Modify, as a commit of its own: `clients/desktop/dilla-media/src/sources/mod.rs`, `clients/desktop/dilla-media/src/app_audio/mod.rs`, `clients/desktop/dilla-media/src/lib.rs`, `clients/desktop/dilla-media/src/room.rs`, and any other file in that crate the phone build names, with `#[cfg]` only
- Modify: `experiments/mobile-m0/crates/m0-calls-ffi/src/lib.rs` (an empty shell so far), `experiments/mobile-m0/results/installed.md`
- Create in `experiments/mobile-m0/crates/m0-calls-ffi/`: `build.rs`, `src/android.rs`

**Interfaces:**
- Consumes: `m0calls`, `. $M0/scripts/env-android.sh <aarch64|x86_64>`, which points `LK_CUSTOM_WEBRTC` at `$M0_OUT/webrtc/android-<arm64|x64>-release`.
- Produces:
  - `fetch-webrtc.sh <linux-x64|mac-arm64|android-arm64|android-x64|ios-arm64>`: the checked library in `$M0_OUT/webrtc/<name>-release`;
  - `libm0_calls_ffi.so` for both Android processors, which links and exports the Java symbols. Its functions come in Task 12c.

- [ ] **Step 1: Pin the libraries first.** `webrtc-sys` builds before `dilla-media`, and its build script downloads an archive with no digest check when `LK_CUSTOM_WEBRTC` is not set or names a missing folder. So nothing that links it is built before this step, host builds included.
  - `fetch-webrtc.sh` is a copy of `scripts/fetch-libwebrtc.sh` with these digests, tag `webrtc-a545de4`:
    - Linux x64 `2ece73b9a72a2cacd73d0c62ac3a414e202f37885c3c8f49dddb43c1443ac0bd`
    - macOS arm64 `153a1f1a268b812b4a501deda6505037f29481691efec52be817f560ff09e206`
    - Android arm64 `1e481a9bf70bf885464844e9ff53a5e62ca84619fe5ddf48531ddf3f5b5b68f3`
    - Android x64 `1f6ef7fbcf2613411d2bab973ffe0ec2b7df67c40c41abed6cafef8cb079c783`
    - iOS devices `a4297461202fabb4d024809a8f958068e0779e2df2502021032c37c5d86428a3`
  - **Linux x64 needs no download.** Copy the folder `linux-x64-release` from `/home/thim/Repositories/dilla/.claude/worktrees/signal-design/target/release/build/scratch-*/out/livekit_webrtc/livekit/linux-x64-release-webrtc-a545de4/` to `$M0_OUT/webrtc/`. Read only there. If it is gone, fetch it with the script. A copy cannot be checked against the archive's digest: write "copied, unpacked by the release build" in `results/installed.md`.
  - Fetch both Android libraries. Record version, digest and size.
- [ ] **Step 2: Prove the fault.** `. $M0/scripts/env-android.sh aarch64 && m0calls build -p m0-calls-ffi --target aarch64-linux-android --release`. Expected: FAIL in `dilla-media/src/sources/desktop.rs`, unresolved import `desktop_capturer`.
- [ ] **Step 3: Fix it with switches only.** Put the desktop sources and app audio behind `#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]`. `app_audio/mod.rs:183-202` names `sources::desktop`, and `room.rs` holds `app_audio` types in the call's own fields, so both need the switch too. If a file in `core/vendor/webrtc-sys` or `core/vendor/libwebrtc` has to change, **stop and report before editing it.** Prove the desktop unchanged:
  - `(cd "$ROOT" && cargo test -p dilla-media --lib --locked)`. Expected: PASS.
  - `(cd "$ROOT" && cargo check -p dilla-desktop --locked)`. Expected: exit 0.

  **Commit** only the named files of `clients/desktop/dilla-media`: `dilla-media: desktop sources behind their platforms (m0 only)`.
- [ ] **Step 4: Export the Java symbols.** `webrtc-sys`'s build script keeps the `Java_*` symbols with link arguments, and cargo applies those to that package only, not to a library that depends on it. So `m0-calls-ffi/build.rs` calls `webrtc_sys_build::configure_jni_symbols()` when `CARGO_CFG_TARGET_OS` is `android`. `src/android.rs` defines `JNI_OnLoad`, which keeps the Java VM and calls LiveKit's `initialize_android`.
- [ ] **Step 5: Link for arm64 and x86_64.** The command of Step 2 for both targets. Expected: exit 0. Check each library with the NDK's `llvm-nm -D`: `Java_livekit_org_webrtc_` symbols over 0, and one `JNI_OnLoad`. Record the stripped sizes and whether `cmake` was missed.
- [ ] **Step 6: Prune** (`$M0/scripts/prune.sh`) **and commit** the files under `experiments/`: `mobile m0: the call media links for android`.

---

### Task 12b (c, f): The call signalling, in small

Nobody else writes this code: how a phone gets from a channel to a LiveKit token and an agreed key. On the desktop it is `clients/desktop/dilla-client/src/calls/`, about 2,300 lines without tests. The spike needs the straight path only, without the desktop's retries and rejoin waits: a refusal ends the join with its code.

**Files:**
- Create: `experiments/mobile-m0/ios/DillaClient/Sources/DillaClient/Calls.swift`, `experiments/mobile-m0/ios/DillaClient/Tests/DillaClientTests/CallsTests.swift`
- Create: `experiments/mobile-m0/android/client/src/main/kotlin/chat/dilla/m0/client/Calls.kt`, `experiments/mobile-m0/android/client/src/test/kotlin/chat/dilla/m0/client/CallsTest.kt`
- Create: `experiments/mobile-m0/crates/m0-peer/src/call.rs`
- Modify: `experiments/mobile-m0/crates/m0-peer/src/main.rs`
- Modify, only to hand the core and the request frames to `Calls`: `CoreActor.swift`, `Gateway.swift` in `experiments/mobile-m0/ios/DillaClient/Sources/DillaClient/`; `CoreDispatcher.kt`, `Gateway.kt` in `experiments/mobile-m0/android/client/src/main/kotlin/chat/dilla/m0/client/`

**Interfaces:**
- Consumes:
  - `M0Core`'s `call_group_create`, `call_group_join_external`, `call_join_check`, `call_leave_proposal`, `call_group_forget`, `group_registered`, `group_joined`, `group_apply`, `groups`, under their generated names;
  - `DillaClient` in Swift and Kotlin (`connect`, `renewSession`); the gateway's request frame (op 59, `[id, method, route, body, idem]`) and response (op 60);
  - `m0-peer --world <file>` and its JSON lines; `dilla_client::calls::{Calls, CallTarget}` and `dilla_media::{Call, CallOptions, Mic}`, `Stats` (`dilla-media/src/transform.rs`), behind the feature `calls`;
  - `run-host.mjs --sfu`, `swift.sh`, `m0gradle`, `m0calls`.
- Produces, the same names in Swift and Kotlin:

```swift
public struct CallSeat: Sendable { public let core: M0Core; public let group: Data; public let call: Data; public let url: String; public let token: String }
extension DillaClient {
    public func joinCall(channel: Data) async throws -> CallSeat            // start or read the call, register or join its group, get the token
    public func onCallCommit(_ moved: @escaping @Sendable (Data) -> Void) async   // the group's id, after the core has applied a commit; the app then calls M0Call.epochMoved()
    public func leaveCall(_ seat: CallSeat) async throws                    // self-removal proposal, then forget
    public func ringStillStands(channel: Data) async throws -> Bool         // GET /v1/channels/{id}/call as a request frame (op 59)
}
```

  - `m0-peer` (built with `--features calls`) gains:
    - `{"op":"call"}`: joins the channel's call and publishes speech from `clients/desktop/dilla-media/tests/data/speech.wav`, or a tone with `"tone": 440`;
    - `{"op":"third_join"}`, `{"op":"third_leave"}`: a third person, as a process of its own, since a process holds one call;
    - `{"op":"share"}`: publishes a synthetic test picture that changes with every frame;
    - `{"op":"ring"}`: starts the call of the direct message, which rings the phone's account;
    - `{"op":"hang_up"}`.
  - **The peer writes the same line a second as the phone:** `{"t","level_from_phone_dbfs","opened","refused","longest_gap_ms"}`, where the level is **decoded from the phone's sound**. `refused` is `total_failed()` without the `sif` entry, the frames LiveKit itself puts in.
  - `m0-peer --clock wall`: serves `/debug/clock` with this machine's time on loopback, for its own sign-ups. A real `dillad` has no such route. With it, `<file>` holds `{"public","invites"}` of that server.

- [ ] **Step 1: Write the failing tests,** in Swift and in Kotlin under the same names, against `run-host.mjs --sfu` and `m0-peer`:
  - `theFirstOneInRegistersTheCallGroup`: the phone joins an empty call; the peer joins after it; both report the same epoch from `groups()`;
  - `aLaterOneJoinsByExternalCommit`: the peer is in the call first; the seat has a URL and a token;
  - `aThirdPersonMovesTheEpochTwice`: `third_join`, `third_leave`; `onCallCommit` fires for each and the epochs still agree;
  - `leavingForgetsTheGroup`;
  - `aRingStandsUntilItIsOver`: `ringStillStands` is true after the peer's `ring` and false after its `hang_up`.

  **Run** `$M0/scripts/swift.sh test --filter CallsTests` and `m0gradle :client:test --tests '*CallsTest'`. Expected: FAIL.
- [ ] **Step 2: Implement the peer's operations.** **Run** `m0calls build -p m0-peer --features calls --release`. Expected: exit 0.
- [ ] **Step 3: Implement** `Calls.swift`, then `Calls.kt`. The routes and bodies are in `clients/desktop/dilla-client/src/calls/wire.rs`, the order of the join in `join.rs`, the pages in `protocol/02` and `09` § Voice. All call routes are request frames, never HTTP. In a server's voice channel `joinCall` also sends the **exempt** form `[channel_id, 1]` to `POST /v1/communities/{id}/afk/activity`: a server with an away channel moves silent people there. The peer and the third person send it too. **Run** Step 1's commands again. Expected: PASS, 5 tests each. Where a page did not suffice, name it in the report: the controller adds it to the list in `results/b.md`.
- [ ] **Step 4: Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: a phone joins, leaves and checks a call`.

---

### Task 12c (c): The calls binding, on Linux and the emulator

**Files:**
- Modify: `experiments/mobile-m0/crates/m0-calls-ffi/src/lib.rs`, `experiments/mobile-m0/crates/m0-calls-ffi/src/android.rs`
- Create in `experiments/mobile-m0/crates/m0-calls-ffi/`: `uniffi.toml`, `src/audio.rs`, `tests/call.rs`
- Create: `experiments/mobile-m0/android/spike/src/main/kotlin/chat/dilla/m0/CallActivity.kt`
- Modify: `experiments/mobile-m0/scripts/build-android.sh`, `experiments/mobile-m0/android/spike/build.gradle.kts`, `experiments/mobile-m0/android/spike/src/main/AndroidManifest.xml`
- Create: `experiments/mobile-m0/results/c.md`
- Only if `LiveKitPlatform` is built, as a commit of its own: `clients/desktop/dilla-media/Cargo.toml`, `clients/desktop/dilla-media/src/room.rs`; and then `experiments/mobile-m0/crates/m0-calls-ffi/Cargo.toml`, whose feature `platform-audio` is empty so far

**Interfaces:**
- Consumes:
  - `M0Core::with_client(|core| core.call_media_epoch(&group))`: the call key stays inside Rust; `Arc<M0Core>` from `m0-core-ffi`;
  - `dilla_media::{Call, CallOptions, EpochFeed, LiveKitToken, Mic}`; `Call::join_on(token, keys, options, host: Arc<dyn AudioHost>)`, which takes any `AudioHost` (`devices.rs`); `Stats` (`transform.rs`);
  - `joinCall(channel) -> CallSeat { core, group, call, url, token }`, `onCallCommit`, `leaveCall` in Kotlin; `m0-peer` built with `--features calls`: `call`, `third_join`, `third_leave`, `share`, `hang_up`, and its line a second with the level decoded from the phone, `opened`, `refused`, `longest_gap_ms`;
  - `run-host.mjs --sfu [--tls <cert> <key>]`, `emulator.sh`, `shot.sh`, `env-android.sh`, `m0calls`.
- Produces, as the first guess at `dilla-calls-ffi`. Changing it is the point of the spike:

```rust
#[derive(uniffi::Object)] pub struct M0Call { /* Call, its runtime, the epoch feed */ }
#[uniffi::export] impl M0Call {
    #[uniffi::constructor] pub fn join(core: Arc<M0Core>, group: Vec<u8>, url: String, token: String, audio: AudioPath) -> Result<Arc<Self>, M0Error>;
    pub fn handle(&self) -> Result<u64, M0Error>;               // the `call` of the C functions below
    pub fn epoch_moved(&self) -> Result<(), M0Error>;           // reads the new key from the core inside Rust
    pub fn next_event(&self, wait_ms: u32) -> Result<Option<CallEvent>, M0Error>;   // polled on a thread of the app
    pub fn set_muted(&self, muted: bool) -> Result<(), M0Error>;
    pub fn stats(&self) -> Result<CallStats, M0Error>;          // opened, refused, undecrypted, longest_gap_ms, level_in_dbfs, level_out_dbfs, rss
    pub fn leave(&self) -> Result<(), M0Error>;
}
#[derive(uniffi::Enum)] pub enum AudioPath { Cpal, Shared, LiveKitPlatform }
#[unsafe(no_mangle)] pub extern "C" fn m0_audio_pull(call: u64, out: *mut i16, frames: usize) -> usize;       // Shared: called on the audio thread,
#[unsafe(no_mangle)] pub extern "C" fn m0_audio_push(call: u64, input: *const i16, frames: usize) -> usize;   // no lock, no allocation
#[unsafe(no_mangle)] pub extern "C" fn m0_video_latest(call: u64, stream: u64, out: *mut VideoPlanes) -> bool; // plane pointers, no copy; held until
#[unsafe(no_mangle)] pub extern "C" fn m0_video_release(call: u64, stream: u64);                              // this is called
```

  - `refused` is `total_failed()` without the `sif` entry (frames LiveKit itself puts in), plus `undecrypted`. The whole map of codes is recorded beside it.
  - **`Shared`** is an `AudioHost` of our own in `m0-calls-ffi`, passed to `Call::join_on`. It needs no edit in `dilla-media`.
  - **`LiveKitPlatform` is optional.** `Mic` has only `None`, `Device` and `Pcm`, so it needs one new variant behind a cargo feature `m0-platform-audio` of `dilla-media`, off by default, which this crate's feature `platform-audio` turns on. If it takes more than about 100 lines, drop it, record why, and let `join` answer `E_AUDIO_PATH`.
  - **One library in an app.** An app with calls carries `libm0_calls_ffi` only, and both generated bindings load that one library (`cdylib_name`). With two libraries an `Arc<M0Core>` would pass between two copies of the Rust code. The same static library on iOS. The notification extension carries `m0-core-ffi` alone.

- [ ] **Step 1: Write the failing test** `tests/call.rs`, on Linux with `run-host.mjs --sfu`. **Each side is its own process,** because a process holds one call: the test starts its own binary again as the second and the third person. Both use the binding.
  - `two_calls_hear_each_other_through_the_binding`: each side sends a tone of its own frequency through `m0_audio_push`; after 10 s each finds the other's tone in `m0_audio_pull`; `refused == 0` and `opened > 0` on both;
  - `a_third_person_moves_the_keys_and_nothing_is_refused`: join, 10 s, leave, 10 s;
  - `a_call_whose_core_was_shut_ends_with_a_code`;
  - `a_second_call_in_one_process_is_refused`: `E_CALL_BUSY`.

  **Run** `m0calls test -p m0-calls-ffi --release`. Expected: FAIL. **Implement. Run again.** Expected: PASS, 4 tests.
- [ ] **Step 2: Decide about `LiveKitPlatform`** by the rule above. If it is built: **run** `(cd "$ROOT" && cargo test -p dilla-media --lib --locked)`, expected PASS, and **commit** the two named files of `clients/desktop/dilla-media`: `dilla-media: a platform microphone behind a feature (m0 only)`.
- [ ] **Step 3: The Android app with calls.** `$M0/scripts/build-android.sh x86_64 m0-calls-ffi` and `aarch64 m0-calls-ffi`, then `m0gradle :spike:assembleMeasure -Pm0.lib=m0_calls_ffi`. The build refuses to run when `LK_CUSTOM_WEBRTC` names no library.
  - `libwebrtc.jar` goes into the APK from `$LK_CUSTOM_WEBRTC`. The vendored build script also writes a copy under `core/vendor/target/`: ignore it, it is not in git.
  - The app calls `System.loadLibrary("m0_calls_ffi")` **before** its first JNA call: JNA does not run `JNI_OnLoad`.

  Expected: exit 0, and one `libm0_*.so` in the APK for each processor.
- [ ] **Step 4: A call from the emulator.** `CallActivity` joins with a generated tone in place of the microphone, for 10 minutes, with one third person joining and leaving and the peer sharing its test picture. Media goes from the emulator's own network to this machine's LAN address. If no path is found, record LiveKit's code and stop: no firewall is changed. Take `shot.sh task-12c first-call --record 20` and one screenshot of the shared picture. It proves the frame hook, the keys, the Java start-up and the video handle. **It proves nothing about sound, heat or memory on a phone,** and is recorded under "Not the verdict".
- [ ] **Step 5: TLS, once without and once with roots.** The host serves plain `ws://`, which hides a known gap: LiveKit's socket reads the system's root files (`rustls-native-certs` 0.8.5, which has readers of its own for macOS and Windows only) and finds none on a phone. Start the host with `--tls` and a throwaway certificate, made with `openssl` in `$M0_OUT/state`.
  - Without help: record the error code of the join on the emulator.
  - **The way round for M0 is `SSL_CERT_FILE`:** the app writes a PEM file from its assets to its private folder and sets the variable with `Os.setenv` before the join. Expected: the join works. The fix belongs to M4; the fact belongs in the result.
- [ ] **Step 6:** Write `results/c.md`: c1–c14 NOT MEASURED, the line `Limits this plan set itself: c1, c4, c5, c6, c7, c8, c11, c12, c13, c14.`, and a first section "The shape of `dilla-calls-ffi`": what changed from the guess above and why. **Run** `node $M0/scripts/check-results.mjs $M0/results/c.md`. Expected: exit 0.
- [ ] **Step 7: Prune** (`$M0/scripts/prune.sh`) **and commit** the files under `experiments/`: `mobile m0: calls through dilla-media on linux and the emulator`.

---

### Task 13 (c): A call on the iPhone [Mac] [iPhone] [owner]

**Files:**
- Create in `experiments/mobile-m0/ios/App/`: `CallView.swift`, `AudioEngine.swift`, `CallLog.swift`
- Modify: `experiments/mobile-m0/scripts/build-ios.sh`, `experiments/mobile-m0/ios/project.yml`, `experiments/mobile-m0/ios/App/Info.plist`, `experiments/mobile-m0/results/c.md`, `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes:
  - `M0Call.join(core:group:url:token:audio:)`, `handle()`, `epochMoved()`, `nextEvent(waitMs:)`, `setMuted(muted:)`, `stats()` (opened, refused, undecrypted, longest gap, levels, memory), `leave()`; `AudioPath` `.cpal`, `.shared`, `.liveKitPlatform` (may answer `E_AUDIO_PATH`); the C functions `m0_audio_pull`, `m0_audio_push`, `m0_video_latest`, `m0_video_release`, each with `handle()` as its first argument;
  - `DillaClient.joinCall(channel:) -> CallSeat { core, group, call, url, token }`, `onCallCommit(_:)`, `leaveCall(_:)`;
  - `m0-peer` built with `--features calls`: `call`, `third_join`, `third_leave`, `share`, `hang_up`; its line a second with the level **decoded from the phone**, `opened`, `refused`, `longest_gap_ms`; `--clock wall`;
  - `fetch-webrtc.sh <ios-arm64|mac-arm64>`, `build-ios.sh`, `run-host.mjs`, `record.mjs`.
- Produces: `AudioEngine` (`start()`, `stop()`, `onRouteChange`), and `CallLog`: one line a second with opened, refused, longest gap, memory (`phys_footprint`, sampled every 20 ms, beside the system's own peak value), thermal state and the level in each direction.

**Prepared without the owner**

- [ ] **Step 1 [Mac]:** Fetch rows M2 and M5 with `$M0/scripts/fetch-webrtc.sh ios-arm64` and `mac-arm64`; record them. `build-ios.sh device` now also builds `m0-calls-ffi`, with `LK_CUSTOM_WEBRTC` at the iOS library. The app links that one static library with `-ObjC`; the extension keeps `m0-core-ffi` alone. Build Release with `CODE_SIGNING_ALLOWED=NO`. Expected: exit 0. A link failure is recorded with its symbol names. If a file in `core/vendor/webrtc-sys` or `core/vendor/libwebrtc` has to change, stop and report before editing it. A simulator build leaves the calls out behind the Swift flag `M0_CALLS`: there is no pinned library for it.
- [ ] **Step 2 [Mac]:** `m0calls build -p m0-peer --features calls --release`. Then two peers in one call on the Mac, against `node $M0/scripts/run-host.mjs --lan <the Mac's Wi-Fi address> --port 18443 --sfu`: `opened > 0`, `refused == 0` on both. This proves host and peer before a phone is there. **Commit** the files above without `results/c.md`: `mobile m0: a call in the ios app`.

**With the owner.** The host, the peer and the driver run on the Mac, with the command of Step 2.

- [ ] **Step 3 [iPhone] [owner]: Choose the sound path,** five minutes each, unlocked: `Shared` with one `AVAudioEngine` and voice processing, then `LiveKitPlatform` if it was built, then `Cpal`. For each: does the peer hear itself back, which routes work (earpiece, speaker, headset), CPU. The best carries the rest; the comparison goes into "The shape of `dilla-calls-ffi`".
- [ ] **Step 4 [iPhone] [owner]: The 30-minute call.** Session `playAndRecord` / `voiceChat`, background mode **`audio` alone**; November's 388 s had `voip` as well. The phone is locked after the first minute, and the call runs 31 minutes, so 30 are locked. The peer plays speech; a radio stands by the phone so the microphone always has something to send. At minute 10 a third person joins, at minute 15 leaves, at minute 20 the desktop shares its test picture.
  - **Two-way is:** in each minute the phone's decoded level **and the peer's decoded level of the phone** were both over −50 dBFS for at least 10 s. c1 counts those minutes.
  - c2 is the sum of refused at both ends, with opened over 0 at both.
  - c3 counts the join and the leave after which both ends still opened frames under the new key.
  - c6 is the number of times `thermalState` reached `serious`; c7 the highest `phys_footprint`.
- [ ] **Step 5 [iPhone] [owner]: Wi-Fi to mobile and back.** The test host cannot serve this: it offers its LAN address only and has no relay. Use the owner's throwaway public `dillad`, with `m0-peer --clock wall`. Its rooms are `wss://`, and LiveKit's socket finds no root certificates on an iPhone: the app sets `SSL_CERT_FILE` with `setenv`, before the join, to a PEM file in its bundle that holds the root of that server's certificate. **No VPN:** a tunnel hides the change from the call. Turn Wi-Fi off, wait 60 s, turn it on; twice. c4 is the longest gap without an opened frame at either end; a gap that never closes counts as its full length. Without such a server, c4 stays NOT MEASURED and the closing report says so.
- [ ] **Step 6 [iPhone] [owner]:** Unlock during a call and look at the shared picture for a minute. Record c5 and frames a second. The owner takes one screenshot.
- [ ] **Step 7:** Record with `record.mjs`. **Run** `node $M0/scripts/check-results.mjs $M0/results/c.md`. Expected: exit 0. **On a NO-GO:** stop. The fallback spike of the spec (one call with LiveKit's SDK and our keys) needs a plan and a download list of its own. **Prune and commit** `results/c.md`: `mobile m0: spike c on the iphone`.

---

### Task 14 (c): A call on an Android phone [Mac] [Android phone] [owner]

**Files:**
- Create: `experiments/mobile-m0/android/spike/src/main/kotlin/chat/dilla/m0/CallService.kt`
- Modify in `experiments/mobile-m0/android/spike/src/main/`: `kotlin/chat/dilla/m0/CallActivity.kt`, `AndroidManifest.xml`
- Modify: `experiments/mobile-m0/results/c.md`

**Interfaces:**
- Consumes:
  - `M0Call.join(core, group, url, token, audio)`, `handle()`, `epochMoved()`, `stats()`, `leave()`; `AudioPath` `Shared`, `LiveKitPlatform` (may answer `E_AUDIO_PATH`), `Cpal`; the C functions `m0_audio_pull`, `m0_audio_push`, `m0_video_latest`, `m0_video_release`;
  - Kotlin `DillaClient.joinCall(channel) -> CallSeat { core, group, call, url, token }`, `onCallCommit`, `leaveCall`;
  - `m0-peer` built with `--features calls`: `call`, `third_join`, `third_leave`, `share`; its line a second with the level **decoded from the phone**, `opened`, `refused`, `longest_gap_ms`; `--clock wall`;
  - `build-android.sh aarch64 m0-calls-ffi`, `m0gradle … -Pm0.lib=m0_calls_ffi`, `record.mjs`.
- Produces: `CallService`, a foreground service of type `microphone` and `phoneCall`.

**Where it runs.** The phone is on USB at the Linux machine. Media is UDP to that machine's LAN address, which its firewall may stop, and no firewall is changed. So the host and the peer run on the Mac: `node $M0/scripts/run-host.mjs --lan <the Mac's Wi-Fi address> --port 18443 --sfu`. The phone is on the same Wi-Fi.

- [ ] **Step 1:** Write `CallService`. `AudioRecord` with `VOICE_COMMUNICATION` and `AudioTrack` on urgent threads feed `Shared`. **Run** `$M0/scripts/build-android.sh aarch64 m0-calls-ffi`, then `m0gradle :spike:assembleRelease -Pm0.lib=m0_calls_ffi`. Expected: exit 0. This step needs no phone.
- [ ] **Step 2 [Android phone] [owner]:** Install over USB. Five minutes of `Shared`, then of `LiveKitPlatform` if it was built. The better one carries the rest.
- [ ] **Step 3 [Android phone] [owner]: The 30-minute call.** The phone is locked after the first minute; the call runs 31 minutes. The peer plays speech; a radio stands by the phone. At minute 10 a third person joins, at minute 15 leaves, at minute 20 the desktop shares its test picture. Before locking, and again at the end, `adb shell dumpsys audio` must show the recording as not silenced.
  - c8: minutes in which the phone's decoded level and the peer's decoded level of the phone were both over −50 dBFS for at least 10 s.
  - c9: the sum of refused at both ends, with opened over 0 at both.
  - c10: the join and the leave after which both ends still opened frames under the new key.
  - c13: times the thermal status reached `THERMAL_STATUS_SEVERE`. c14: the highest total PSS, from `adb shell dumpsys meminfo`.
- [ ] **Step 4 [Android phone] [owner]: Wi-Fi to mobile and back,** against the owner's throwaway public `dillad`, with `m0-peer --clock wall`. Its rooms are `wss://`: the app sets `SSL_CERT_FILE` with `Os.setenv`, before the join, to a PEM file that holds the root of that server's certificate. No VPN. `adb shell svc wifi disable`, wait 60 s, `adb shell svc wifi enable`; twice. c11 is the longest gap without an opened frame at either end; a gap that never closes counts as its full length. Without such a server, c11 stays NOT MEASURED.
- [ ] **Step 5 [Android phone] [owner]:** Unlock during a call and look at the shared picture for a minute. Record c12 and frames a second.
- [ ] **Step 6:** Record c8–c14 with `record.mjs`. **Run** `node $M0/scripts/check-results.mjs $M0/results/c.md`. Expected: exit 0. **Prune and commit:** `mobile m0: spike c on an android phone`.

---

### Task 15 (f): A ring wakes a locked iPhone [Mac] [iPhone] [owner]

**Files:**
- Create in `experiments/mobile-m0/ios/App/`: `VoipPush.swift`, `CallKitProvider.swift`, `RingFlow.swift`
- Create: `experiments/mobile-m0/scripts/rings-iphone.mjs`, `experiments/mobile-m0/results/f.md`
- Modify: `experiments/mobile-m0/ios/project.yml`, `experiments/mobile-m0/ios/App/Info.plist`

**Interfaces:**
- Consumes:
  - the push sender the owner has started, on `127.0.0.1:18555`: it takes `{"kind":"voip","token","record"}` and answers `{"status"}`;
  - `DillaClient.renewSession()`, `joinCall(channel:) -> CallSeat { core, group, call, url, token }`, `onCallCommit(_:)`, `leaveCall(_:)`, `ringStillStands(channel:) -> Bool`;
  - `M0Call.join(core:group:url:token:audio:)`, `epochMoved()`, `stats()`, `leave()`; `AudioEngine` (`start()`, `stop()`);
  - `m0-peer` built with `--features calls`: `ring` starts the direct message's call and rings, `"tone": 440` sends a tone from the start, `hang_up` ends it;
  - `run-host.mjs`, `record.mjs`.
- Produces: `RingFlow.run(push:) async`, which logs one line of times: push received, call reported, answered, store open, session renewed, group joined, audio activated, first sound in, first sound out.

**Prepared without the owner**

- [ ] **Step 1 [Mac]:** Write the three Swift files. The call is reported to CallKit before any other work; the name comes from the push record. Sound starts only in `didActivate`. **Whether the ring still stands is asked with `ringStillStands(channel:)`,** a request frame (op 59) for `GET /v1/channels/{id}/call` on the gateway, after connecting: the server does not repeat a ring to a device that connects late, and M0 changes no server. The background modes are `voip` and `audio`. Build Release with `CODE_SIGNING_ALLOWED=NO`. Expected: exit 0.
- [ ] **Step 2 [Mac]:** Write `rings-iphone.mjs` and `results/f.md` (f1–f3 NOT MEASURED, the line `Limits this plan set itself: f1, f2, f3.`).
  - **Two clocks.** f2 and f3 subtract times taken on the phone and on the Mac. Before and after the 20 tries the app asks the driver for its time ten times; the offset is the one of the shortest round trip. Its error is half that round trip: record it.
  - **Run** `node $M0/scripts/check-results.mjs $M0/results/f.md`. Expected: exit 0. **Commit** the files above: `mobile m0: the ring flow and its driver`.

**With the owner.** On the Mac: `node $M0/scripts/run-host.mjs --lan <the Mac's Wi-Fi address> --port 18443 --sfu`.

- [ ] **Step 3 [owner]:** Allow VoIP for the app id, and check that the push sender (`send-push.mjs --serve`) still runs in the owner's terminal.
- [ ] **Step 4 [iPhone] [owner]: One dry run,** unlocked, then locked. Fix the order of steps, not the limits.
- [ ] **Step 5 [iPhone] [owner]: 20 tries.** Before each: the app ended by `devicectl` (**not** swiped away, which stops pushes by design), the stored session made invalid, then the phone locked for at least 60 s. The desktop peer rings; the push is sent in the same second. The owner answers by hand after a random 2 to 10 s. The peer sends a tone from the start, and a tone generator by the phone gives the microphone something: "sound both ways" is the later of the first tone found on each side. Do 10 with the phone recently used, then let it lie for 30 minutes and do 10 more.
- [ ] **Step 6: Record** with `record.mjs`. f1 counts tries where the time from push received to CallKit's confirmation was at most 2 s **and** the owner saw the call screen. f2 and f3 take the slowest; a try without sound both ways counts as over the limit in both. A try where Apple delivered nothing within 30 s counts as failed and is named. Record the offset's error and the median of each part: it shows what a slow one is made of.
- [ ] **Step 7: Run** `node $M0/scripts/check-results.mjs $M0/results/f.md`. Expected: exit 0. **Prune and commit** `results/f.md`: `mobile m0: spike f on the iphone`.

---

### Task 16 (e): Web Push to Android: the Linux half

**Files:**
- Create in `experiments/mobile-m0/scripts/`: `web-push.mjs`, `web-push.test.mjs`, `run-e.mjs`, `run-e.test.mjs`
- Modify in `experiments/mobile-m0/android/push/` (an empty module so far): `build.gradle.kts`, `src/main/AndroidManifest.xml`
- Create in `experiments/mobile-m0/android/push/src/main/java/chat/dilla/m0/push/`: `PushReceiver.java`, `RegisterActivity.java`, `CallStartService.java`
- Create: `experiments/mobile-m0/results/e.md`
- Modify: `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes: `m0gradle`, `emulator.sh start|stop`, `shot.sh <task> <name>`, `record.mjs`, `check-results.mjs`.
- Produces:
  - `web-push.mjs`: `encrypt(plain, p256dh, auth) -> Buffer` (RFC 8291), `vapid(endpoint, key) -> string` (RFC 8292), `send({endpoint, p256dh, auth, body, urgency, ttl}) -> status`. Node's own crypto, no package.
  - `run-e.mjs --plan 100x3h --show 5`: a fixed-seed schedule of 100 pushes over 10,800 s, five of them marked to show, none among the first ten. The phone logs index, arrival time, `isDeviceIdleMode()` and standby bucket.
  - `run-e.mjs` computes e2: 1 when both medians, of the first and of the last 20, are under 5 s, otherwise the ratio. Both medians are written under the table.
  - The app is written in **Java**: the push libraries are built with Kotlin 2.3, which the cached compiler 2.0.21 cannot read. App id `chat.dilla.m0.push`.

- [ ] **Step 1: Write the failing tests.** `web-push.test.mjs`: `the_rfc_8291_example_encrypts_to_the_published_bytes` (RFC 8291, appendix A); `the_vapid_token_names_only_the_push_origin`. `run-e.test.mjs`: `the_schedule_has_100_pushes_in_three_hours_and_5_to_show`; `a_push_that_never_came_counts_as_late`; `the_verdict_reads_first_and_last_twenty_by_send_order`; `two_medians_under_five_seconds_give_1`. **Run** `node --test $M0/scripts/web-push.test.mjs $M0/scripts/run-e.test.mjs`. Expected: FAIL. **Implement. Run again.** Expected: PASS, 6 tests.
- [ ] **Step 2: The app.** `connector` with `embedded-fcm-distributor`: no Google library in the app, no gateway, because the sender signs. A push marked to show posts a notification; the others post none. `CallStartService` is a foreground service of type `phoneCall` (`MANAGE_OWN_CALLS`), started from the receiver by a push of kind "call". **Run** `m0gradle :push:assembleRelease`. Expected: exit 0. The first run downloads row L9: add versions and digests to `results/installed.md`.
- [ ] **Step 3: On the emulator** (its image has Google's services): register, 10 pushes awake, then `adb shell dumpsys deviceidle force-idle` and 10 more, 1 of them a call. Take `shot.sh task-16 first-push`. This proves registration, decryption, the log and the service start, **not** delivery times in real sleep. If Google refuses an emulator, note the code and leave it for the phone. The push address stays in `$M0_OUT/state`, never in a log.
- [ ] **Step 4:** Write `results/e.md`: e1–e3 NOT MEASURED and the line `Limits this plan set itself: e2.` **Run** `node $M0/scripts/check-results.mjs $M0/results/e.md`. Expected: exit 0. **Prune** (`$M0/scripts/prune.sh`) **and commit:** `mobile m0: web push to android, sender and app`.

---

### Task 17 (e): Three hours asleep on an Android phone [Android phone] [owner]

**Files:** Modify: `experiments/mobile-m0/results/e.md`

**Interfaces:**
- Consumes: the APK of `m0gradle :push:assembleRelease`, whose app logs index, arrival time, `isDeviceIdleMode()` and standby bucket; `run-e.mjs --plan 100x3h --show 5`, which also computes e2 (1 when both medians are under 5 s, otherwise the ratio); `record.mjs`.
- Produces: e1, e2, e3.

- [ ] **Step 1 [Android phone] [owner]:** Install over USB, register, allow notifications. Measure the phone's clock against this machine's over `adb`, before and after. No battery exemption is given to the app: a chat app would not get one.
- [ ] **Step 2 [Android phone] [owner]:** Unplugged, screen off, lying still. After an hour's rest, `node $M0/scripts/run-e.mjs --serial <the phone's> --plan 100x3h --show 5`, all with `Urgency: high`. Nobody touches the phone. The app's log must show deep sleep (`isDeviceIdleMode`) for most arrivals; if not, the run does not count and is repeated.
- [ ] **Step 3 [Android phone]:** From the same sleep, one push of kind "call". e3 is 1 when the service runs and its notification shows, with no `ForegroundServiceStartNotAllowedException`. Whether a `microphone` service may start as well is noted, not judged.
- [ ] **Step 4 [Android phone] [owner]: Only if e1 or e2 is NO-GO:** the spec's second try on another evening: channel pushes at `Urgency: normal`, direct messages and calls at `high`. If that fails too, the result names option B of 4.3.
- [ ] **Step 5:** Record arrivals within 60 s, e2 with both medians written under the table, the standby bucket over time, model, Android version and maker. **Run** `node $M0/scripts/check-results.mjs $M0/results/e.md`. Expected: exit 0. **Commit:** `mobile m0: spike e on an android phone`.

---

### Task 18: Close M0

**Files:**
- Create: `experiments/mobile-m0/results/README.md`
- Modify: `experiments/mobile-m0/results/installed.md`

**Interfaces:**
- Consumes: `results/a.md` to `f.md`, `check-results.mjs`, the section "What each spike feeds" of this plan. If `f.md` does not exist yet, write it with f1–f3 NOT MEASURED and the line `Limits this plan set itself: f1, f2, f3.`
- Produces: the one table the owner reads.

- [ ] **Step 1: Run** `for s in a b c d e f; do node $M0/scripts/check-results.mjs $M0/results/$s.md || exit 1; done`. Expected: exit 0.
- [ ] **Step 2: Write `results/README.md`:** one table with each criterion, its number and its verdict; below it, for each spike, what it settles in at most five lines. A criterion without its device says NOT MEASURED and what is missing.
- [ ] **Step 3: Hand the controller,** for the owner, the NO-GOs and what the spec says each means, and any NOT MEASURED that M1 must not wait for.
- [ ] **Step 4: Clean up,** only when no device task is still open, since those need the seeded stores and libraries: empty `$M0_OUT` on Linux and on the Mac, except `shots`. List what stays installed (L3 and L4 are the large ones). Removing those is **[owner]**: ask, do not remove.
- [ ] **Step 5: Commit** the two files: `mobile m0: results`. The branch stays unmerged.

---

## The owner's checklist

Everything that needs the owner's hands, in working order. Times are estimates where no run length is given. Items 1 to 3 are waiting times or errands and can be started at any moment.

| # | What | Task | Your time | Then it runs by itself |
|---|---|---|---|---|
| 1 | Ask Apple for the notification filtering entitlement. Look for the old Android signing key | 0 | 20 min | weeks, at Apple |
| 2 | Set up a throwaway public `dillad`, or say no: c4 and c11 then stay NOT MEASURED | 13, 14 | 60 min | – |
| 3 | Borrow an Android phone for two evenings | 14, 17 | – | – |
| 4 | **The iPhone sitting starts.** In the Apple account: app ids for app and extension, one app group, push, VoIP. Create the push key for the development service | 11, 15 | 20 min | – |
| 5 | Connect and unlock the iPhone, pick the team in Xcode, allow the install. If macOS asks, let `dilla-testhost` accept connections | 5, 9 | 10 min | – |
| 6 | Restart the phone, unlock it, leave it on the cable | 5 | 5 min | 10 min |
| 7 | Allow the local network. Work the six buttons, ten minutes in flight mode, then a message each way with the real desktop app | 9 | 25 min | – |
| 8 | Three sound paths, five minutes each. A radio by the phone | 13 | 20 min | – |
| 9 | Start the 30-minute call and lock the phone. Unlock at the end and look at the shared picture | 13 | 5 min | 31 min |
| 10 | Wi-Fi off and on, twice, against the public server | 13 | 10 min | – |
| 11 | Start `send-push.mjs --serve` in a terminal of your own, with the key's variables, and leave it open. Allow notifications | 11 | 10 min | – |
| 12 | One dry ring, then 20 rings to answer by hand, with 30 minutes' rest after the tenth | 15 | 70 min | 30 min |
| 13 | Start the control rounds, then the 1,000 rounds, with automatic lock off. Come back once, after round 500, turn automatic lock on again and lock the phone. Best begun last | 11 | 10 min, twice | about 2 h 45 min, twice |
| 14 | If you like: restart the phone and wait for five pushes before unlocking | 11 | 5 min | – |
| 15 | **The Android sitting.** Connect, install, two sound paths, the 30-minute call, Wi-Fi off and on, the shared picture | 14 | 40 min | 31 min |
| 16 | Allow notifications, unplug, lay the phone down and leave it | 17 | 10 min | 1 h rest and 3 h of pushes |
| 17 | Decide: what may be uninstalled, and what each NO-GO means | 18 | 15 min | – |

## What each spike feeds

| Spike | Output | Settles |
|---|---|---|
| a | open and page times, crate by crate build results, library sizes | Whether B stands at all. Keep or replace a crate at fault; UniFFI or plain C (5.2); JNA or the newer generator (12). The record types of `dilla-core-ffi` for M1a |
| a, d | `HeaderMode::Readable`, salt, `convert_store`, lock | The salt option in `native_store.rs` and the lock of 5.4, both in M1a. Whether an install could still be converted later |
| b | the projection, both yardsticks | Decision 3 (two clients or Kotlin Multiplatform), before M2 |
| b | Swift's check on Linux, with or without a substitute socket | Whether the kit runs Swift in pull requests (5.3), or the owner is asked again about the Mac |
| b | the list "The pages do not say" | The first draft of `protocol/11-client-behaviour.md`; which of the first 20 scenarios come first (M1a) |
| c | "The shape of `dilla-calls-ffi`": polling or callbacks, who owns threads, the sound path, UniFFI or C for frames | 5.2 and the first step of M4; decision 4. How `dilla-media` finds certificates on a phone (12). The build switches of `dilla-media` |
| c, no-go | the failing step and its evidence | The fallback spike for option (a), then decision 14 |
| d | the parts of a wake, requests in each, true memory limit, kills | What an iPhone gets pushes for (5.6); whether one shared session works or the server needs a longer idle time (5.4); how much change 3 of section 6 must save |
| e | arrival in sleep, first against last 20, call service | Decision 6 (Web Push or the relay with Google's push); whether channel pushes go at normal priority |
| f | the time line of a ring | Whether direct calls ring a locked iPhone in M4; decision 14 if not. How much of 30 s is left for the open-ring change (section 6, change 4) |

## Self-review

- **Every row of the spec's table has tasks:** a 2–5, b 6–9, c 12a–14, d 10a, 10b and 11, e 16 and 17, f 12b and 15.
- **Every criterion has a number** in `criteria.json` and a task that measures it: a1–a3 Task 5, a4 Task 4; b1 Task 9, b2, b4 and b5 Task 8, b3 Task 7; c1–c7 Task 13, c8–c14 Task 14; d1–d5 Task 11; e1–e3 Task 17; f1–f3 Task 15. "Days taken" is reported and has no limit, as in the spec.
- **The limits and readings this plan set itself** are in `criteria.json` (`limit_from`, `reading`), printed by the checker and named in every result file.
- **Names agree across tasks:** `M0Core`, `HeaderMode`, `LockMode`, `open_connection`, `with_client`, `convert_store` (2 → 3, 4, 10a, 10b, 12c); `DillaClient`, `KeyStore`, `GatewaySocket` (7, 8 → 9, 10b, 12b, 15); `Wake`, `WakeReport` (10b → 11); `CallSeat`, `joinCall`, `onCallCommit`, `leaveCall`, `ringStillStands` (12b → 12c, 13, 14, 15); `M0Call`, `AudioPath` (12c → 13, 14, 15); `AudioEngine` (13 → 15); `send-push.mjs --serve` (11 → 15).
- **Nothing installs outside Task 0's list.** Swift packages: none. Node packages: none. Nothing needs `sudo`.
- **Where this plan departs from the spec, and why:** d's store is seeded on a real test host, because spike a's store belongs to no server; the change from Wi-Fi to mobile needs a public server, because the test host cannot be reached over mobile data; `dilla-media` gets build switches on the branch, because it does not compile for phones without them; d starts after Task 7, because the extension uses the Swift client.
- **Proportion:** harnesses and limits are exact. Client code is named by its interface and tests only; it is thrown away.
