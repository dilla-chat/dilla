# The test on the owner's iPhone

The phones share `dilla-client` if this passes. The limits were set on 2026-12-28, before anything ran on an iPhone, and do not move.
**Pass:** every row of a part holds, on the phone, in one build. A row not run is NOT MEASURED, and the part has not passed. A miss may be repaired once; then the whole table runs again.

## What the Mac builds, without the owner. Stop and report at the first step that fails

1. `cargo check -p dilla-client --target aarch64-apple-ios --locked`, then the probe crate with `--features wide`. Report the lines that had to change.
2. **Repair the probe's `stop` first.** It looks for open files in `/proc`. An iPhone has none, so it would always pass. Ask each descriptor for its path instead (`fcntl`, `F_GETPATH`), with a test on
   the Mac that opens a file and sees it.
3. **The app,** from M0's (`experiments/mobile-m0/ios`, `scripts/build-ios.sh`, at `fc998da83`): Release, `opt-level=s`, `wide`, no team in any file. Store in the app group's folder, key in the shared Keychain group. App and helper hold one
   lock file for as long as the store is open. Leaving the screen: ask iOS for time, `stop`, free the lock. Coming back: start anew.
4. **The notification helper:** take the lock, start, wait until the pushed message is stored, stop. Two variants: W1 on `dilla-client`, W2 on M0's small core and Swift client. Row 11 passes if one does.
5. **An empty app** that keeps the screen on, to stand in front while the probe is in the background.
6. **The server on the Mac:** `run-host.mjs --lan <address>`, `probe-seed` (50 groups, 60 messages each), a writer that keeps a ledger, and a relay that cuts or stalls the connection on command.
7. **The driver** with `xcrun devicectl`: installs, copies the store, starts and ends apps, collects results and crash logs. No debugger: under one, iOS never suspends an app. Rehearse it all on the simulator.

**Two controls first.** *Lock:* the store is left open on purpose in the background. iOS must end the app (`0xdead10cc`) at least once in 10 tries, else row 3 is NOT MEASURED. *Loss:* one message is taken out of the phone's ledger, and the comparison must notice.

## What must be true

| # | What | Times | Limit, at worst unless said |
|---|---|---|---|
| 1 | **Start**, cold, from the tap: Home's names; the first message of the last page | 20 | 1 s; 4 s, and 2 s in the median |
| 2 | **Memory** (iOS's `phys_footprint`) after ten channels, 1,000 messages | 5 | 200 MB |
| 3 | **Leaving:** until no file of the store is open and the lock is free | 50, 20 of them in a catch-up or a send | 3 s (iOS promises about 5); **0** ends by iOS |
| 4 | **Nothing keeps running** after that, while iOS still lets the app count | the same 50 | none of the client's threads; 50 ms of processor time in 2 s; the server saw the connection close |
| 5 | **Back after a minute** | 20 | last page 2 s; all 50 groups up to date 5 s |
| 6 | **Back after an hour**, 500 messages later | 1 | last page 2 s; up to date 15 s |
| 7 | **Back after being killed**, half of them in a catch-up or a send | 20 | as row 5; the store opens each time |
| 8 | **Against the ledger**, after rows 3 to 12 | all | 0 missing, 0 double |
| 9 | **Network lost:** a start without one, then it returns; a connection that goes silent | 10 each | names and direct messages 1 s, server channels say that they wait; up to date 10 s after the return; silence noticed in 60 s |
| 10 | **Network changed:** Wi-Fi to mobile and back | 2 each way | connected again in 10 s |
| 11 | **A push wakes a locked phone:** read, stored, shown; the app is not running, and in half of them the session has expired | 100 | 95 in 10 s, all in 20 s (iOS gives about 30); 16 MB; 0 ends by iOS |
| 12 | **Push and app at once,** within 2 s | 20 | never both in the store |
| 13 | **Certificates** | 1 each | a public server is accepted, one signed by nobody refused |
| 14 | **Size** of app and helper, installed | 1 | 25 MB |

From the phone plan: 3 s, 200 MB, 25 MB. From M0: row 10's 10 s, 16 MB, the 10 s of a wake. The rest is set here.

**Likely to be tight:** row 14, because the helper carries its own copy (on Android 17.4 MB for the app; W1 adds up to 16.4, W2 adds 5.5). Row 11 with W1. Row 9, because the start without a network has never run.
If only W1 misses, the app stays on `dilla-client` and the helper goes to the small core. If row 3 or 8 misses, the shared engine is not fit as it stands.

## What needs the owner: one sitting of about 25 minutes

1. Apple account: names for app and helper, an app group, push, a push key. Start `send-push.mjs --serve` in a terminal of your own; no agent sees the key. (10 min)
2. Connect and unlock the phone, developer mode on (it restarts), choose the team in Xcode, trust the app, allow notifications and the local network. (8 min)
3. Automatic lock to 5 minutes. Then row 10: Wi-Fi off and on, twice, when the screen says so. (7 min)
4. Leave the phone on the cable, untouched, for about four hours. The driver does the rest. The pushes come last: the empty app lets go, and the phone locks itself.

## Two parts (decided 2026-12-28)

**Part 1: is the shared engine fit?** Rows 1 to 9, 13 and 14 (app alone, 18 MB; with a helper, 25 MB), and row 10 as Wi-Fi off and on. It needs no push key: of the owner's list only points 2 to 4. If every row
of part 1 holds, the app is built on `dilla-client`.
**Part 2: the push.** Rows 11, 12 and row 10 over mobile data, against a test server on a public address, when the owner makes the push key. It decides whether the helper runs on `dilla-client` or on the small core;
it does not take part 1 back. Until then mobile data and pushes are NOT MEASURED, and no one but the owner gets the app.

**Not covered:** calls; the deeper sleep of a phone without a cable; real use, which is a week afterwards. **Not known yet:** whether `devicectl` can do every step on this version of iOS, and whether the helper may use the local network.
