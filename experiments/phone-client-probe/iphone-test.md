# The test on the owner's iPhone

The phones share `dilla-client` if this passes. The limits were set on 2026-12-28, before anything ran on an iPhone, and do not move.
On 2026-12-29 rows 3, 11 and 12 became stricter after M0's figures on Linux; no number was relaxed.
**Pass:** every row of a part holds, on the phone, in one build. A row not run is NOT MEASURED, and the part has not passed. A miss may be repaired once; then the whole table runs again.

## What the Mac builds, without the owner. Stop and report at the first step that fails

1. Done (`f5e941579`): `dilla-client` and the probe compile for the iPhone.
2. Done (`f5e941579`): the probe's `stop` sees its open files there.
3. **The app,** from M0's (`experiments/mobile-m0/ios`, `scripts/build-ios.sh`, at `fc998da83`): Release, `opt-level=s`, `wide`, no team in any file. Store in the app group's folder, key in the shared Keychain group. App and helper hold one
   lock file for as long as the store is open. Leaving the screen: ask iOS for time, `stop`, free the lock. Coming back: start anew.
4. **The notification helper (part 2),** on `dilla-client`: take the lock, start, wait until the pushed message is stored, stop. If the lock is held it waits 200 ms, then shows a general text. Without the sender's
   device list too. App and helper load one framework: two copies would be up to 34 MB by Android's figures (row 14).
5. **An empty app** that keeps the screen on, to stand in front while the probe is in the background.
6. **The server on the Mac,** from `feat/mobile-m0` at `5e309282d`: `run-host.mjs --lan <address>`, `m0-peer seed-host` for the world and `m0-peer rounds` for member changes; also a writer that keeps a ledger (never while `rounds` runs: both are
   the same people), and a relay that cuts or stalls the connection on command. **The world:** 50 groups (30 channels, 20 direct messages) of 60 messages, but one of the channels has 200 people and 500 messages.
   *Still to write, about 25 lines in `seed_host.rs`:* this size beside `FULL` and `--small`, and the keys of `people/p000`, which is the phone's folder in `dilla-client`'s own form. Today those keys are lost at the end.
   The converted copy in `--out` is for M0's small core; never use both, they are one device. `rounds` serves as it is, with the driver as its command, but it lists no
   messages: `probe-ledger` reads them from a copy of the desktop's folder in `people/`, and of the friend's for their direct messages. The app answers the same lines about its own store with `ledger`, after `stop`. `probe-seed` is not used.
7. **The driver** with `xcrun devicectl`: installs, copies the store, starts and ends apps, collects results and crash logs. No debugger: under one, iOS never suspends an app. Rehearse it all on the simulator.

**Two controls first.** *Lock:* the store is left open on purpose in the background. iOS must end the app (`0xdead10cc`) at least once in 10 tries, else row 3 is NOT MEASURED. *Loss:* one message is taken out of the phone's ledger, and the comparison must notice.

## What must be true

| # | What | Times | Limit, at worst unless said |
|---|---|---|---|
| 1 | **Start**, cold, from the tap: Home's names; the first message of the last page | 20 | 1 s; 4 s, and 2 s in the median |
| 2 | **Memory** (iOS's `phys_footprint`) after ten channels, 1,000 messages | 5 | 200 MB |
| 3 | **Leaving:** until no file of the store is open and the lock is free | 50, 20 of them in a catch-up or a send; in 10 of these 20 the channel of 200 has 10 member changes waiting | 3 s (iOS promises about 5); **0** ends by iOS |
| 4 | **Nothing keeps running** after that, while iOS still lets the app count | the same 50 | none of the client's threads; 50 ms of processor time in 2 s; the server saw the connection close |
| 5 | **Back after a minute** | 20 | last page 2 s; all 50 groups up to date 5 s |
| 6 | **Back after an hour**, 500 messages later | 1 | last page 2 s; up to date 15 s |
| 7 | **Back after being killed**, half of them in a catch-up or a send | 20 | as row 5; the store opens each time |
| 8 | **Against the ledger**, after rows 3 to 12 | all | 0 missing, 0 double |
| 9 | **Network lost:** a start without one, then it returns; a connection that goes silent | 10 each | names and direct messages 1 s, server channels say that they wait; up to date 10 s after the return; silence noticed in 60 s |
| 10 | **Network changed:** Wi-Fi to mobile and back | 2 each way | connected again in 10 s |
| 11 | **A push wakes a locked phone:** read, stored, shown with its text; the app is not running, and in half of them the session has expired | 100 mentions in the channel of 200 after member changes | 95 in 10 s, all in 20 s (iOS gives about 30); 16 MB at the **peak**, read on the phone; 0 ends by iOS. A general text is counted on its own, and is not "shown" |
| 12 | **Push and app at once,** within 2 s | 20 | never both in the store; each push shows its text or the general one, and both are counted |
| 13 | **Certificates** | 1 each | a public server is accepted, one signed by nobody refused |
| 14 | **Size** of app and helper, installed | 1 | 25 MB |

From the phone plan: 3 s, 200 MB, 25 MB. From M0: row 10's 10 s, 16 MB, the 10 s of a wake. The rest is set here.

**Row 3's changes:** `rounds --n 14 --membership 10` makes them, five at a time, while the app is away. Three rounds are direct messages and the first has only five changes; the other 10 count. The driver leaves the app at a random moment
of the catch-up. If a desktop loses its place in the channel (the server's rule for slow members), the round is run again.
**Likely to be tight:** row 3, because one call into the core cannot be ended: up to 5.2 s with M0's Swift client on a busy Linux computer. Row 11's memory: there 71 of 75 wakes ended over 16 MB, and at about 12 MB with an allocator that
gives back at once, which is the first repair to try. Row 9, because the start without a network has never run.
If row 3 or 8 misses, the shared engine is not fit as it stands.

## What needs the owner: about 15 minutes for part 1

1. Connect and unlock the phone, developer mode on (it restarts), choose the team in Xcode (it registers the app and its app group), trust the app, allow notifications and the local network. (8 min)
2. Automatic lock to 5 minutes. Then row 10: Wi-Fi off and on, twice, when the screen says so. (7 min)
3. Leave the phone on the cable, untouched, for about four hours. The driver does the rest.

Part 2, on a later day: push for app and helper and a push key in the Apple account, and `send-push.mjs --serve` in a terminal of the owner's own, where no agent sees the key (10 min); row 10 over mobile data (3 min). Then the phone stays on the cable; the empty app lets go, and the phone locks itself.

## Two parts (decided 2026-12-28)

**Part 1: is the shared engine fit?** Rows 1 to 9, 13 and 14 (app alone, 18 MB; with a helper, 25 MB), and row 10 as Wi-Fi off and on. It needs no push key. If every row of part 1 holds, the app is built on `dilla-client`.
**Part 2: the push.** Rows 11, 12, row 14 with the helper, and row 10 over mobile data, against a test server on a public address. It decides one thing: whether a mention in a channel is shown with its text.
If row 11 misses, it gets the general text; direct messages keep theirs, which comes with the push (on Linux in under 1 ms, without the store). Part 1 stands either way.
Until then mobile data and pushes are NOT MEASURED, and no one but the owner gets the app.
**M0's Swift helper is not measured on the phone.** No decision hangs on it: the engine is chosen, and on Linux it was over 16 MB with the same core.

**Not covered:** calls; the deeper sleep of a phone without a cable; real use, which is a week afterwards. **Not known yet:** whether `devicectl` can do every step on this version of iOS; whether the helper may use the local network;
whether the app opens a store that `seed-host` made with the older `dilla-client` of its branch (the wire version is the same, and the store is brought up to date when it is opened; not tried).
