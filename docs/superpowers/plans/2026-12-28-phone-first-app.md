# The first real phone app Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One installable app on the owner's iPhone and on an Android emulator in which a person joins a server or makes an account, confirms it with a code, sees servers and channels, reads and sends messages and direct messages, sees removals take effect, and signs out. Real server, real encryption, the pages that exist.

**Architecture:** The spec's approach B stays: each phone has its own client in its own language, over `dilla-core` behind one synchronous binding. What is new is a third, small Rust part under both: every answer that needs no network, clock or screen (addresses, wire bytes, what to do after a refusal, how to cut a text) is given once, in `dilla-phone-rules`, and a shared set of cases runs against it and against both clients. Between client and pages stands one adapter per page family. A page cannot tell an adapter from a fixture, so the galleries go on as they are.

**Tech Stack:** Rust 1.100.1, UniFFI 0.33.0, `dilla-core` as on `main` after server 0.6.1; Kotlin 2.0.21, OkHttp 4.12.0, JNA 5.19.1, Compose 1.10.6, Android plugin 8.13.0, NDK r28c, min SDK 28; Swift 6.4, SwiftUI, iOS 18.0, XcodeGen 2.49.1; `cmd/dilla-testhost`, Node for scripts. **No new library in either app** beyond what M0 and the screens already pinned.

**Spec:** `docs/superpowers/specs/2026-12-25-native-mobile-design.md`: 4.1, 4.4, 5.1 to 5.5, 5.9, 7, 8, 9, 10 (M1a, M2 steps 1 and 2). Section 11 is taken as recommended. Further sources:

- `M0` = `experiments/mobile-m0` and its `results/b.md` ("The pages do not say", "What the real client must do otherwise").
- `S` = the screens: `clients/{android,ios,phone-core}` on `feat/phone-screens`, and `2026-12-25-phone-screens-shell.md`. `S8` means task 8 there.
- `C/` = `clients/desktop/dilla-client/src/`, the example for every behaviour. Where this plan is silent, the desktop's behaviour holds.

**What this plan takes out of order.** The spec wants the test kit and `protocol/wire/10.json` (M1a, M1b) before a client. This plan builds the part of them the app needs (the shared cases, the line-by-line driver) and leaves the rest. Cost if wrong: a case written twice, once here and once for the kit.

## Global Constraints

- **Scope.** Not here: calls, push from Apple or Google, the notification helper, stores, passkeys and identity providers, sending files, reactions, threads, search, editing profiles, safety numbers, creating servers. A page that shows such a thing shows what the store has; a control for it says "Not on the phone yet" (one word added to `words.json`, `app.not_yet`) and does nothing else.
- **The rule for who decides.** If the core answers a question, nobody else answers it. If the answer needs no network, clock, thread or screen, it is in `dilla-phone-rules`. Only the rest is written in Kotlin and Swift. A reviewer who finds the same decision in both languages sends it down.
- **The binding is synchronous.** No async function, callback or stream crosses it. One owner of the core per account: a single-threaded dispatcher, an actor. Never the main thread.
- **Nothing is logged that names or shows anything:** no content, key, token, code, id, name, handle, title, file name, address, path, invite, and no text of an error. A log line is a code of a fixed list with counts and durations (Task 16). The same holds for exceptions, test failures, crash texts and commit messages.
- **Secrets.** A password, recovery key, setup key, backup code, session token or store key never sits in a UniFFI record, a data class with a generated `toString`, a saved screen state, an intent, a user activity or a file.
- **The host is not trusted** with who reads a text, with who removed something, or with how much memory it may take. It is trusted to deliver, and the app says so when it does not.
- **Nothing the host answers erases a store.** Only the sign-in ceremony that made it, or the person (Rule 4).
- `clients/desktop/**` changes only in tests that read the shared cases. `core/**` and `protocol/**` change only on the main line, in the tasks "First, elsewhere"; this branch takes them by merging `main`.
- **Shared files change on Linux only:** `clients/phone-core/**`, generated files, `protocol/vectors/**`. A Mac task that misses something reports it.
- **Merging waits for the licence** (spec, decision 8). Building does not.
- **Machines.** A task without a mark runs on Linux. `[Mac]` runs in the Mac session, in its own clone, on its own branch, in folders no Linux task touches. The emulator is the plan's own; ports and AVD names come from the untracked prelude. Nobody touches the owner's emulator.
- Nothing needs `sudo`, a password or a prompt while the owner is away. A step that would is `[owner]`, and all of these are in Task 18.
- Builds, disk, downloads and git as in the screens plan's Global Constraints. **The repository is public:** no home folder, host name, account, team id or device name in a tracked file (`npm run check:private-refs`).
- An implementer runs only the tests that the task names. Every test is seen to fail first; the report quotes the failure.

## Review Focus

1. **A text sealed for the wrong people.** The host's list names channel B with A's group. Pinned: Task 10, `aTextGoesOnlyToTheGroupTheStoreHasForItsChannel`, in the cases, so both phones run it.
2. **A removed or deleted text that comes back:** after a kill between notice and store, on a screen that is already open, in Home's last-message line, in a reply's excerpt. Pinned: Task 9, `aDeletionOutlivesAKill`, `anOpenScreenLosesTheText`, `noPreviewOutlivesItsMessage`.
3. **A message sent twice, or lost without a word,** after a lost answer, a kill or a refusal with nobody waiting. Pinned: Task 10, `aLostAnswerNeverPostsTwice`, `aRefusedTextIsStillThere`.
4. **A second account, or an account whose key nobody has.** Pinned: Task 11, `aLostAnswerNeverMakesASecondAccount`, `noAccountBeforeTheKeyIsTicked`.
5. **The app suspended with the store open,** or two programs on one store: iOS ends the app, and a group's keys can part. Pinned: Task 15, `theStoreIsClosedBeforeTheAppSleeps`; on the device in Task 18.

## Decisions

Each with the reason and the cost if it is wrong.

### 1. How much is shared: the spec's way, with every pure answer in Rust

**Decided: two native clients stay, and a shared `dilla-phone-rules` goes under them.** `dilla-client` does not go under the phones in this plan. Task 4 measures whether it should before the plan after this one.

| Question | What is known |
|---|---|
| Why did the spec decide so? | The owner chose B on 2026-12-25 with the price in view: "three clients to keep in step". Reasons given: no wide async binding on a tool below 1.0, no large move out of the shipping desktop, native networking and background work |
| What would send it back to the owner? | The spec's own limit: more than 35,000 projected lines per phone before screens |
| What did M0 measure? | `count-lines.mjs swift` on today's code: 2,866 lines, projected 15,792, at the unfavourable end 18,487. Kotlin has 2,736 lines in the same six areas (the script does not project it yet: its call code is in an area the frozen list does not count). **The limit is not reached.** These are not recorded verdicts of b4 and b5 |
| Size, start, memory? | The core behind the binding is 6.9 MB on arm64 (8.1 MB on x86-64), and a second open takes 3.6 ms. **Nothing was measured with `dilla-client` on a phone.** It has never been compiled for one |
| What speaks for `dilla-client`? | It already does all of this, with hundreds of tests. Its ties to a desktop are few when read: the keychain (behind a trait), the data folder, opening a browser and the certificate lookup, one or two files each. So the spec's "large move" looks smaller than written. And both reviews of M0 found faults in one phone that the other did not have, in the same rules |
| What speaks against it? | It assumes a process that stays alive, brings its own threads, network stack and picture decoders, holds Bot, music and server administration, and its state has to cross the binding as a stream of large snapshots |

So the measurements do not overturn the decision, and only the owner could. But the reason to look again is real, and it grows with every feature written twice. The clients for *this* plan's scope exist already in M0, twice, and pass the check. The larger part does not: threads, search, files, profiles, trust, history.

- **Cost if wrong, now:** Tasks 8 to 13 are done twice, and some of it is thrown away. Pages, adapters, key stores and cases stay, because the adapters see only `PhoneClient`.
- **Cost if wrong, later:** about 13,000 more lines on each phone, by the projection. That is why Task 4 comes before the next plan and not after it.

**What goes into `dilla-phone-rules`:** the instance's address and the invite's parts; the wire (frames and bodies to records and back, which removes both CBOR readers); the next step after each answer; catch-up arithmetic; live frame to row; the row plan and the pieces of a message's text; the form of names, keys and codes. No state, no thread, no clock, no dependency on `dilla-client`. **Cost if wrong:** one more crate, whose functions move into the core or into `dilla-client`'s place unchanged.

### 2. Pages and engine

- **One adapter per page family, on each phone:** `SignInPages`, `JoinPages`, `HomePages`, `DirectPages`, `ConversationPages`, `YouPages`, `SystemPages`. Each implements `ScreenModel<S, A>` for its pages, takes a `PhoneClient`, and holds no rule. A state is a function of the client's published snapshot and of what was typed.
- Fixtures implement the same `ScreenModel`. The galleries link the screens and the fixtures, and **never the client**: a test reads their dependency lists.
- The adapters live outside the screens' libraries: `clients/android/pages` and `clients/ios/DillaPages`. `DillaPages` uses `ScreenModels` and `DillaClient` only, so it builds and is tested on Linux. **Cost if wrong:** two folders to merge.
- `PhoneClient` is an interface in each language with the same names. `FakeClient` implements it for the adapters' tests. **Cost if wrong:** a method renamed on two sides.

### 3. Storage and keys

| | Android | iPhone |
|---|---|---|
| Store | `noBackupFilesDir/accounts/<random 16 bytes>/store.db` | app group container, `accounts/<random>/store.db`, readable header |
| Key | 32 random bytes, wrapped with AES-256-GCM by a non-exportable Keystore key that needs no unlock prompt; the wrapped bytes lie beside the store | 32 bytes and the salt in the Keychain, "after first unlock, this device only", never synchronised |
| Kept out of backups | `allowBackup=false`, and `dataExtractionRules` that exclude everything for cloud and for device transfer | folder marked as excluded from backups |
| One program at a time | the core's lock file, taken before opening and freed after closing | the same |

- **The key is named by a random name in the account's folder,** not by address or path: iOS moves an app's container at an update, and two accounts may be on one instance. (M0's `StoreFiles` does this.)
- **The iPhone's place and header from the first install.** The notification helper will need both. Whether iOS then leaves a suspended app alone is still unmeasured, so the app closes the store before it sleeps in any case. **Cost if wrong:** the owner, the only person with the app, signs in again.
- **M0's finding:** with a raw key the salt takes no part in the encryption. It is kept because the library asks for it, and no text may say that losing it loses the store.
- **Sign-out** (Task 14) removes the device from the account with the recovery key, as the desktop and the design do, then erases: mark, key, files, mark. A crash in between is finished at the next start. If the instance cannot be reached, nothing is erased and the page says so.
- **Without the key or the connection,** "Remove this phone's data" erases locally after a question that says the account still lists the phone.
- **A wiped phone** starts empty. **A restored or copied phone** has no store, by the exclusions. If a store arrives without its key: "data unreadable", with the way to start over. A key that *cannot be read now* is another case and is tried again.
- **Reinstalled on the iPhone:** Keychain items outlive an app. A start with no accounts folder removes all of this app's items first.
- **An update** opens the store and lets the core migrate it. A store newer than the app is refused and left as it is ("App older than data"). Each release keeps a store made by the one before as a test file.

### 4. What a start without a connection shows

Decision 17 (a) of the spec: **a server channel shows its messages only after its removal feed was read in this run of the app.** Direct messages show at once. M0 ruled otherwise for the experiment ("shows what it held"); the design has the waiting page, and the spec is the later word for the product. This also settles M0's open item of keeping an "unread feed" mark in the store: after a start every feed is unread. **Cost if wrong:** no channel can be read in a tunnel; the change is one line in each client and one case.

### 5. Several accounts

The list of accounts holds several from the first day, and exactly one is open and connected. Another account's marks are not shown, not even as zero. **Cost if wrong:** a person with two instances switches to see what is new.

## The rules both clients keep

`R` numbers are cited in tests and reviews. "Shared" means that `dilla-phone-rules` decides and the clients obey. **Every rule has a case that both phones run,** in `clients/phone-core/cases/`.

| # | Rule | From | Decided | Task |
|---|---|---|---|---|
| R1 | A text goes to the group the **store** binds to the channel. A list of the host that says otherwise is not followed, neither for sending nor for showing nor for joining | M0, ruling 26 Dec | client | 10 |
| R2 | A deletion notice goes to the store as it arrives, without waiting for its group's turn. If its message is not there yet, the notice is stored until it is | b.md 1; Swift M4 | client | 9 |
| R3 | A group counts as "something may be removed" from the moment the frame arrives, before it queues | Kotlin I1 | client | 9 |
| R4 | A server channel shows nothing before its feed was read in this run. Direct messages have no feed and are exempt | b.md 4, 22; decision 17 | client | 9 |
| R5 | A screen that is open is told when its group closes, and draws no old text | b.md 5 | client, adapter | 9, 13 |
| R6 | An entry that cannot be checked hides what it names. It never stops the feed or closes the channel. One faulty entry costs only itself | ruling 26 Dec | client | 9 |
| R7 | The wait for a signer's list is short (10 to 14 s) and counted for the signer in the group. Then the entry goes through `ingest_unchecked_removal` and is **never** judged by an old list | ruling 28 Dec | client | 9 |
| R8 | No text, page or document promises a second look, until the core has `recheck_removals` | ruling 28 Dec | words | 9 |
| R9 | What waits or was refused is listed with its state and reason, to send again or discard | b.md 8 | client | 10 |
| R10 | A message is refused for a device list only on the core's verdict about a list it has. A 429, a 503 or no answer is not one | b.md 9 | shared | 10 |
| R11 | After a lost answer: look, wait 5 s, look again, then post. A look that fails posts nothing. Leaving never shortens the wait | b.md 13; Kotlin N1, M1 | shared, client | 10 |
| R12 | A 5xx never uses up a try. A 425 or a stale epoch: five tries, as the desktop. `E_LEAF_NOT_CURRENT`: one rejoin. Other 4xx: refused for good, with the reason | b.md 21 | shared | 10 |
| R13 | A message the server answers with 500 is asked about less and less often, and the next ones pass it | b.md 12 | client | 10 |
| R14 | Each group has its lane, for frames too. Device lists are read outside of it | b.md 10; Kotlin I6 | client | 8 |
| R15 | A failed or cancelled catch-up, and a feed refused with a 4xx, are tried again with growing waits. A group may be repaired again after a while | b.md 11, 13 | client | 8 |
| R16 | The connection has a state a screen can follow, also when it is over for good | b.md 14 | client | 8 |
| R17 | The queue of frames is bounded in bytes and count. When it is full the connection ends and the client catches up; a deletion in it is kept | b.md 16 | client | 8, 9 |
| R18 | At each connection the instance's id is compared with the stored one | b.md 17 | client | 8 |
| R19 | Leaving takes at most 3 s, whatever hangs | Swift I3 | client | 8 |
| R20 | The store's lock is taken before opening and freed after closing, and the store closes before the app sleeps | M0 10a | client, app | 6, 15 |
| R21 | A key that cannot be unsealed now is not a key that is gone | b.md 15 | client | 6 |
| R22 | Renewing and resuming never erase. Only the ceremony that failed, or the person's "start over" | rulings 25 Dec | client | 7, 14 |
| R23 | Only a phone that was never listed is told that starting over is the only help | ruling 26 Dec | client | 7 |
| R24 | After a conflict over the own device list, a newer list the core verifies is taken over | b.md, page item 6 | client | 7 |
| R25 | Addresses: one shared function. ASCII hosts only, TLS except loopback in a debug build, the base path kept for every route and for the socket, no redirect followed | rulings 25 and 26 Dec | shared | 3, 5 |
| R26 | Ceilings: 5 MiB an answer, 16 KiB a refusal, 16 MiB and 16 KiB a frame, each frame head counts 64 bytes, 1,000 control frames without a message end the connection, CBOR nests at most 8 deep | M0 | shared, client | 3, 5 |
| R27 | Deadlines 30 s, backups 120 s, counted from the asking. A server that hangs holds up no other. The clock runs while the phone sleeps. Connections are reused | M0 | client | 5 |
| R28 | An error says who said it (client, core, instance), and equality includes that | ruling 25 Dec | client | 5 |
| R29 | A wrong code or backup code keeps the page. The client signs in again with the password from memory: at most 5 min, dropped on success, on back and at the end of the step | S, rulings 26 Dec | client | 7 |
| R30 | The account is made by "I saved it" and not before. A lost answer is asked about, never repeated as a new account. A clear refusal voids the key | S 7A | client | 11 |

## First, elsewhere

Nothing here blocks the first six tasks. Rows 1 and 2 are written by the main line's plans, not by this one.

| # | What | Where | Release | Until then |
|---|---|---|---|---|
| 1 | **A read of deletions from a place on,** for a phone that was away, with the place kept in the store and moved only after the store took them. A normal deletion is a message in the group and is caught up already | server route, `protocol/09`; the core has `message_deleted` | server 0.7.0 | Task 9 builds the client half against a stand-in and asks only where the server says it has the route; how it says so is settled with the route |
| 2 | **A second look at unverified removals:** `recheck_removals(group, actor)`, called after a newer list of that signer was answered; the two sentences in `protocol/10` | core | with 0.7.0 | hidden stays hidden (R8) |
| 3 | `protocol/02` and `09` say wire 8; the duties of a client are on no page (22 items in `b.md`) | protocol pages | any | this plan's cases are the list |
| 4 | Reads over HTTP ("what changed since"), the phone's wording on `/desktop-auth` | server | 0.7.0 or later | not needed: this app connects while open, and has no passkey sheet |

**Minimum server for this app: 0.6.0** (wire 10). 0.6.1 is what it is tested with. 

**From the screens' builders** (their plan, their branch). The order below is asked of them:

| Gate | What | Needed by |
|---|---|---|
| P1 | `S9`, first commit: the types, `Content`, `Rows` and the field, on Android and iPhone | Task 7 |
| P2 | `S7` on the iPhone (Android has it) | Task 11B |
| P3 | the rest of `S9` without viewer, threads, pins and attaching; `S8`: servers, DMs, new DM, Activity | Tasks 12, 13 |
| P4 | of `S13` the You page, sign out and About; of `S14` `WholeScreen` and `Notice` | Tasks 14, 15 |

## Order

Letters: A is Android, B is iPhone. **A and B share no file.** In Tasks 5 and 8 to 10 the B half is a Swift package that builds on Linux.

| Task | Machine | Must follow | May run beside |
|---|---|---|---|
| 1. Branch, folders, CI | Linux | none | 4 |
| 2. The binding `[security]` | Linux | 1 | 3, 4 |
| 3. The shared rules and their cases `[security]` | Linux | 1 | 2, 4 |
| 4. Would `dilla-client` fit? A measurement | Linux | none | all |
| 5A / 5B. The client library, moved in | Linux / Linux | 2, 3 | each other, 6 |
| 6A / 6B. Store and keys `[security]` | Linux / `[Mac]` | 2 | each other, 5 |
| 7A / 7B. **The slice:** sign in, Home, one channel `[security]` | Linux / `[Mac]` | 5, 6 of its letter, P1 | each other |
| **Gate** | – | 7A | – |
| 8A / 8B. A connection that does not stand still | Linux / Linux | 5 | each other |
| 9A / 9B. Nothing taken back comes back `[security]` | Linux / Linux | 8 | each other |
| 10A / 10B. Sending `[security]` | Linux / Linux | 9 | each other |
| 11A / 11B. Make an account, join `[security]` | Linux / `[Mac]` | 7, P2 | 8 to 10, each other |
| 12A / 12B. Servers, channels, names, read marks | Linux / `[Mac]` | 7, 8, P3 | 11, each other |
| 13A / 13B. The conversation and direct messages | Linux / `[Mac]` | 10, 12, P3 | each other |
| 14A / 14B. Sign out and start over `[security]` | Linux / `[Mac]` | 7, P4 | 13, 15 |
| 15A / 15B. Sleep, wake, whole-screen states | Linux / `[Mac]` | 8, P4 | 13, 14 |
| 16. Logs and leaks `[security]` | Linux, one step `[Mac]` | 13 to 15 | none |
| 17. The whole check | Linux, one step `[Mac]` | 16 | none |
| 18. The owner's iPhone `[Mac]` `[owner]` | Mac | 17 | 19 |
| 19. Documents, sizes, the next plan's question | Linux | 17 | 18 |

**Size:** 19 tasks, 30 pieces of work with the halves counted singly. At the widest point four run side by side: two on Linux in separate clones, one on the Mac, and Task 4. Cargo, Gradle and the emulator serve one at a time.

**Something real shows early:** Task 7A ends with a sign-in and one channel on the emulator, before the hard rules of 8 to 10. Until Task 10 is done, the slice is used with test accounts only, never with the owner's.

---

### Task 1: Branch, folders and CI

**Files:**
- Create: `clients/phone-core/{Cargo.toml,Cargo.lock}` (a workspace of its own), `clients/phone-core/cases/README.md`, `clients/android/{core,client,pages,app}/build.gradle.kts`, `clients/ios/{DillaClient,DillaPages}/Package.swift`
- Modify: `clients/android/settings.gradle.kts`, `scripts/ci-areas.mjs` and its test, `.github/workflows/mobile.yml`, `scripts/check-phone-sources.mjs` and its test, `deny.toml`

**Interfaces:**
- Produces: branch `feat/phone-app` from `feat/phone-screens` with `main` (server 0.6.1) merged in, in a clone of its own; the Mac works on `feat/phone-app-ios`. `experiments/**` is copied from, never merged. Bundle and application id `chat.dilla.app`, in debug builds `chat.dilla.app.dev`.
- Who may use whom: `:app` → `:pages` → `:client` → `:core`; `:pages` → `:screens`; `:gallery` → `:screens` only. The same on iOS.

- [ ] **Step 1: Failing tests:** in `ci-areas.test.mjs`: `a change of the binding runs the phones and nothing else`, `a change of the core runs both phones' Linux jobs`; in `check-phone-sources.test.mjs`: `the gallery that depends on the client is refused`, `a page folder may not import the binding`, `a pages folder that calls Log, println, print, os_log or Logger is refused`.
- [ ] **Step 2:** Implement. Three jobs: Rust with cases, `:client` and `:pages` on the JVM, the two Swift packages in the pinned container. The Mac job builds the app on a change under `clients/ios/**` only.
- [ ] **Step 3:** Run the CI script tests, `check:ci`, `check:private-refs`. Expected: PASS. Commit `phones: the folders of the real app, and who may use whom`.

### Task 2: The binding `[security]`

**Files:**
- Create: `clients/phone-core/dilla-core-ffi/{Cargo.toml,uniffi.toml,src/lib.rs,src/records.rs,src/store.rs,src/wake.rs,tests/store.rs,tests/surface.rs}`, `clients/phone-core/uniffi-bindgen/`, `clients/phone-core/scripts/{build-android.sh,build-ios.sh,build-host.sh}`
- Source: `m0-core-ffi` with its tests. The call functions, `selftest` and `convert_store` stay behind; `wake.rs` is not created before the push plan if nothing here needs it.

**Interfaces:**
- Produces: `PhoneCore`, M0's `M0Core` under its product name, and beside it:

```rust
// Everything below is synchronous and answers Result<_, CoreError>; CoreError is a code and nothing else.
fn signup_begin(&self, instance: Vec<u8>) -> Arc<SecretText>;        // the recovery key: reveal() once, wiped on drop
fn signup_request(&self, …); fn signup_complete(&self, …); fn signup_reset(&self); fn signup_phase(&self) -> SignupPhase;
fn device_list_revoke_self(&self, key: Arc<SecretText>, …) -> RevokeBodies;   fn revoke_dropped(&self);
fn ingest_unchecked_removal(&self, group: Vec<u8>, entry: Vec<u8>);
fn send_retry(&self, msg_id: Vec<u8>); fn send_discard(&self, msg_id: Vec<u8>); fn outbox(&self, group: Vec<u8>) -> Vec<OutboxRow>;
fn mark_read(&self, group: Vec<u8>, seq: u64, now: u64); fn mentions(&self, …) -> Vec<MentionRow>; fn blocked_users(&self) -> Vec<Vec<u8>>;
fn note_put(&self, key: PhoneNote, value: String); fn note_delete(&self, key: PhoneNote); fn notes(&self) -> Vec<(PhoneNote, String)>;
```

- `PhoneNote` is an enum (`Deleted { group, seq }`, `DeletionsPlace`, `PendingJoin`). It writes the core's settings under `phone.` and nothing else can be written there from a phone. `PendingJoin` uses the desktop's own key.
- All secrets, in both directions, are objects (`SecretText`, `SecretBytes`), never a field of a record.

- [ ] **Step 1: Failing tests** in `tests/surface.rs`: `no_record_holds_a_secret` (walks the UniFFI metadata: a field or parameter named after a secret must be an object); `every_function_is_synchronous`; `a_panic_becomes_a_code`; `an_error_carries_no_text`; `an_unchecked_removal_hides_and_keeps_the_text_aside`; `a_refused_message_can_be_sent_again_and_discarded`; `phone_notes_are_never_synced` (`synced_setting` is false for each); `a_recovery_key_is_revealed_once`.
- [ ] **Step 2: Failing tests** in `tests/store.rs`, M0's eighteen and the ones it parked: `lock_and_store_are_the_same_place_when_a_link_moves`; `a_folder_or_file_that_is_a_link_is_refused`; `a_killed_holder_frees_the_lock`; `the_lock_outlives_the_connection` (freed after closing, not before); `a_newer_store_is_refused_and_untouched` (bytes equal before and after).
- [ ] **Step 3:** Implement; compile the generated Kotlin and Swift in the job of Task 1.
- [ ] **Step 4:** Build for `aarch64` and `x86_64` Android and the host; write the stripped sizes into the report. Expected: arm64 at most 7 MB.
- [ ] **Step 5:** Commit `phones: the core behind one binding`. Security review: what crosses, what is wiped, who can open.

### Task 3: The shared rules and their cases `[security]`

**Files:**
- Create: `clients/phone-core/dilla-phone-rules/src/{lib,address,wire,after,catch_up,text,rows,forms}.rs`, `clients/phone-core/cases/{address,after,catch-up,text,rows,forms}.json`, `protocol/vectors` is not touched
- Modify: `dilla-core-ffi` (exports them), `clients/desktop/dilla-client/tests/phone_cases.rs` and one test in `dilla-desktop` (both only read the cases)

**Interfaces:**

```rust
address::instance(typed: &str, loopback: bool) -> Result<Instance, AddressProblem>;   // base, shown host, gateway address: one value, made here only
address::invite(typed: &str, loopback: bool) -> Result<Invite, AddressProblem>;       // Instance and the code as a secret
wire::{frame, body}: a record per frame op and per body this app uses; encode and decode; bodies for the core stay bytes
after::sending(stage: Stage, answer: Answer, tried: Tried) -> Next;   enum Next { Done, Look, WaitThenLook(ms), Again(ms), Rejoin, ReadLists, Refused(Reason), RenewSession }
after::catching_up(answer, failures) -> Next;   after::list_of_signer(answer, waited_ms, relation) -> ListWait { Wait(ms), GoOnUnchecked }
catch_up::through_of(messages: PageInfo, handshakes: PageInfo, carry: Option<u64>) -> u64;   catch_up::live_row(frame) -> LiveRow
text::pieces(body: &str, me: Id, names: &[Named], channels: &[Named]) -> Vec<Piece>;    // the screens' Span, by kind
rows::plan(rows: &[RowHead], local_day: &[i32], read_up_to: u64) -> Vec<RowPlan>;        // day lines, "new", who starts a group
forms::{username, password_length, recovery_key, wrong_part, six_digits, backup_code}
```

- `Answer` is what the network layer knows: a status, a code, a delay, or why there was none. It holds no text.
- A name of a piece comes from `names`, never from the message's own words. A link is made by the screens' `Link.of`; `text` only finds the place.

- [ ] **Step 1: Write the cases first,** out of the desktop's present behaviour, each with a name, input and expected answer: at least 40 addresses (paths with `..`, `%2e`, `%2f`, a backslash, a user part, a non-ASCII host, a port of 0, `http` off loopback), every row of R10 to R12, `through_of`'s eight corners, 40 texts (a spoiler across lines, a mention of nobody, a mention inside code, a link with unseen signs).
- [ ] **Step 2:** Make the desktop read the cases. Expected: PASS at once. **A case the desktop fails is reported to the controller and not written into the plan, the cases or a commit message;** it may be a fault people have today.
- [ ] **Step 3: Failing tests** for the crate: one reader per file (`every_case_of_<file>`), and `no_input_panics` (10,000 mutated inputs per function, seeded), `a_frame_nested_nine_deep_is_refused`, `a_claimed_length_allocates_nothing`.
- [ ] **Step 4:** Implement; run; commit `phones: one answer for both phones, and the cases that hold it`.

### Task 4: Would `dilla-client` fit? A measurement

Throwaway code in `experiments/phone-client-probe/`. Nothing waits for it, and **it decides nothing**: it gives the owner numbers before the plan after this one.

**Files:** Create `experiments/phone-client-probe/{Cargo.toml,src/lib.rs,README.md}`, `experiments/mobile-m0/results/shared-client.md`. `dilla-client` is not edited in the tree; what must change there is kept as a patch in the probe, and its lines are counted.

- [ ] **Step 1:** Put `Client::start`, `state`, `open_channel`, `send_text`, `mark_read`, `stop` behind UniFFI with the smallest state that Home and a channel need. Build for `aarch64` and `x86_64` Android. Record: does it build; lines of the patch; which dependencies had to go.
- [ ] **Step 2:** Record beside the binding of Task 2, same emulator, same store of 50 groups: stripped size on arm64; start until Home has rows; memory of the process; binding lines in Rust, Kotlin; how long `stop` takes until the store is closed.
- [ ] **Step 3:** For the iPhone only `cargo check --target aarch64-apple-ios` in the Mac session, when it is free.
- [ ] **Step 4:** `shared-client.md` holds the table, what was not measured (a real phone, the wake, the helper's memory), and the projected lines on both paths. One rule for the reader, set now: **it goes to the owner as a real choice if the patch is under 1,000 lines, the app grows by less than 10 MB and `stop` closes the store within 3 s.** Otherwise the file says no and the question is closed.
- [ ] **Step 5:** Commit `phones: what the desktop's client would cost on a phone`.

### Task 5: The client library, moved in

**A, files:** `clients/android/client/src/{main,test}/kotlin/chat/dilla/client/…` from M0's Kotlin client. **B, files:** `clients/ios/DillaClient/{Sources,Tests}/…` from M0's Swift client. **Both:** call code, `Totp`, `Meter`'s measuring half and `// area:` lines stay behind. The command-line programs become `cases` programs (below).

**Interfaces** (the same names in both languages; Kotlin shown):

```kotlin
interface PhoneClient {                       // one account
    val snapshot: StateFlow<Snapshot>         // connection, servers, channels, dms, marks, people: ids and records, no page type
    suspend fun open(); suspend fun close()   // close: at most 3 s, and the store's lock is free when it answers
    fun rows(place: PlaceId): Conversation    // a window on one group: rows, older(), waiting, closed or why
    suspend fun send(place: PlaceId, text: String, replyTo: MessageId?); suspend fun retry(id: MessageId); suspend fun discard(id: MessageId)
    suspend fun delete(id: MessageId); suspend fun markRead(place: PlaceId, upTo: ULong)
    // sign-in, account, invites, dms, sign-out: added by Tasks 7, 11, 13, 14
}
interface Platform { val keys: KeyStore; val clock: Clock; val random: Random; val folder: File; val log: Log }
class Accounts(platform: Platform) { fun list(): List<Account>; fun client(id: AccountId): PhoneClient; suspend fun forget(id: AccountId) }
```

- The library names no Android or Apple class. `Snapshot`, ids and rows print kind and length only.
- **The cases program:** reads one line of JSON per step on standard input and answers one line; `clients/phone-core/cases/live/*.json` are its scripts; `scripts/phone-cases.mjs --client <kotlin|swift|android-emulator|cheat:…> [case…]` starts the test host, a peer (from `m0-peer`, moved to `clients/phone-core/phone-peer`) and a **proxy that drops, delays or changes one chosen answer**, so no switch is needed in the server.

- [ ] **Step 1: Failing tests, each side** (R25 to R28)**:** `theWireIsReadInRust` (no CBOR reader is left: a source check), `aServerThatHangsHoldsUpNoOther`, `waitingInLineCounts`, `connectionsAreReused`, `aRedirectIsAnError`, `anEndlessAnswerIsCutOff`, `anErrorSaysWhoSaidIt`, `nothingPrintsAnId`; M0's own tests come along and stay green.
- [ ] **Step 2:** Replace the hand-written CBOR, address, `through_of`, live row and answer handling by the rules of Task 3. Expected: fewer lines than M0's 2,866 and 2,736 for the same work; the report gives both.
- [ ] **Step 3:** `scripts/phone-cases.mjs` with M0's six steps as `live/first.json`, and M0's cheating clients as its own tests. Expected: 6 of 6 with 20 s offline for Kotlin and Swift on Linux; each cheat fails at its step.
- [ ] **Step 4:** Commit `phones: the client library, Kotlin` / `phones: the client library, Swift`.

### Task 6: Store and keys `[security]`

**A, files:** `clients/android/app/src/main/kotlin/chat/dilla/app/keys/KeystoreKeys.kt`, `app/src/main/res/xml/data_extraction_rules.xml`, `AndroidManifest.xml`, tests in `app/src/androidTest`. **B, files `[Mac]`:** `clients/ios/App/Keys/KeychainKeys.swift`, `App/Dilla.entitlements`, tests in `clients/ios/AppTests`.

**Interfaces:** Consumes `KeyStore { load(name): Key?; save(name, key); remove(name) }`, where `load` answers nothing, a key, or throws `E_KEY_NOT_NOW` or `E_KEY_BROKEN`. Produces the platform's implementation and the folder it is used with.

- [ ] **Step 1: Failing tests on both:** `aKeySurvivesARestart`; `aRemovedKeyIsGone`; `twoAccountsHaveTwoKeys`; `aLockedPhoneIsNotALostKey` (R21: a throwing platform double leaves the store alone, and the next `open` works); `aStoreWithoutItsKeyIsSaidAndKept` (nothing is erased); `anEraseCutShortIsFinished` at each of its four points; `aKeyIsSavedBeforeItsStoreIsMade`.
- [ ] **Step 2, A:** `theWrappedKeyIsUselessElsewhere` (another Keystore key does not open it); `theKeyCannotLeaveTheKeystore`; `nothingIsBackedUp` (`bmgr` on the emulator gives an empty set, and the merged manifest says so); `noComponentIsOpenToOtherApps` (only the launcher activity is exported, and it reads no extra).
- [ ] **Step 2, B:** `itemsStayOnThisDevice` (the item's attributes read back); `aFreshInstallFindsNoOldKeys`; `theFolderIsNotBackedUp`; `theHeaderIsReadable` (the first 16 bytes name SQLite, and no byte of a known text is in the file).
- [ ] **Step 3:** Implement, run on emulator and simulator, commit. Security review of both halves by one reviewer, side by side.

### Task 7: The slice: sign in, Home, one channel `[security]`

**A, files:** `clients/android/app/…/{DillaApp,MainActivity,Navigation}.kt`, `clients/android/pages/…/{SignInPages,HomePages,ConversationPages,FakeClient}.kt` and tests. **B, files `[Mac]`:** `clients/ios/App/{DillaApp,Navigation}.swift`, `App/project.yml`, and, buildable on Linux, `clients/ios/DillaPages/Sources/DillaPages/{SignInPages,HomePages,ConversationPages,FakeClient}.swift` and tests.

**Interfaces:**
- Consumes: `StartState`, `SignInState`, `CodeState`, `AddDeviceState`, `AddedState`, `HomeState` and their actions; `ConversationState` from P1.
- Adds to the client: `signIn(name, password)`, `code(kind, text)`, `addDevice(key)`, `resume()`, `abandon()`; each ends in a named outcome that the adapter turns into a `SignInProblem`, `CodeProblem` or `KeyProblem`. An answer without a case becomes a `Notice.ActionFailed(code)`, never a wrong sentence.
- The passkey: `PasskeyWay.NotPossibleHere` on both phones in this version. An account with only a passkey is told that this app cannot confirm it yet: one more `SignInProblem`, which is asked of the screens' builders.

- [ ] **Step 1: Failing tests of the adapters, both,** against `FakeClient`: `everySignInOutcomeHasItsProblem` (a table over all outcomes; a new one without a row does not compile); `aSecondPressIsIgnoredUntilTheAnswer`; `aWrongCodeKeepsThePageAndSignsInAgain`, `thePasswordIsGoneAfterFiveMinutes`, `thePasswordIsGoneOnBack` (R29); `onlyTheClockEndsAWait`; `theKeyIsGoneWhenTheSignInRanOut`; `aStateHoldsNoSecretWhenPrinted`; `homeSaysLoadingFailedAndNoServerApart`; `anUnknownChannelKindIsLeftOut`.
- [ ] **Step 2: Failing tests of the client, both, as live cases:** `sign-in`, `sign-in-cut-short-at-every-request` (the proxy drops each answer in turn; afterwards the phone is signed in, or resumes, or is as before, and the account lists it once: R22, R24), `never-listed-says-so` (R23), `too-many-devices`.
- [ ] **Step 3:** Implement. Navigation holds ids and no text. The screens with secrets keep their cover from the shell.
- [ ] **Step 4, A:** On the emulator, a debug build with loopback allowed: sign in as a test account, open one channel, read what the peer wrote, answer; the peer reads it. Save four pictures. **B:** the same on the simulator.
- [ ] **Step 5:** Commit. Security review: what lives how long in memory, what a screen state holds, what the test build allows and the release build does not (`aReleaseBuildRefusesLoopback`).

**Gate.** The controller looks at both phones' pictures beside the artboards, reads `Snapshot` against `ConversationState` and `DmsState`, and fixes `PhoneClient`'s names. After it, a change of that interface goes through the controller.

### Task 8: A connection that does not stand still

**Files:** A `client/…/{Connection,Lanes,SyncEngine,Membership}.kt`; B `DillaClient/…/{Gateway,Lanes,SyncEngine}.swift`; tests; `cases/live/{hang,flood,other-instance,revoked,leave}.json`.

**Interfaces:** `enum Link { Offline, Connecting, CatchingUp, Online, Over(why) }` in `Snapshot`; `why` is one of `revoked`, `otherInstance`, `appTooOld`, `instanceTooOld`. `Lanes.run(group, work)`: one after another in a group, side by side between groups, cancellable while waiting.

- [ ] **Step 1: Failing tests, both** (R14 to R19): `aHangingSendHoldsUpItsOwnGroupOnly`; `aHangingListHoldsUpNobody`; `aFrameOfOneGroupPassesTheWaitOfAnother`; `aFailedCatchUpIsTriedAgain`, with growing waits on a test clock; `aRefusedFeedIsTriedAgain`; `aGroupIsRepairedTwiceWithAPauseBetween`; `theQueueIsBoundedInBytes`; `anotherInstanceAtTheSameAddressIsNotSpokenTo`; `leavingTakesThreeSecondsAtMost` with each request of the session hanging in turn; `anEndForGoodIsSaidAndNotTriedAgain`; `eightQuietHoursReconnect` (the 1,000 control frames).
- [ ] **Step 2:** Implement, run the cases on both, commit `phones: no channel waits for another`.

### Task 9: Nothing taken back comes back `[security]`

**Files:** A `client/…/{Removals,Unread}.kt`; B `DillaClient/…/{Removals,Unread}.swift`; tests; `cases/live/{removed-open,removed-away,deleted-killed,unchecked,late-list,withheld-list}.json`; `phone-peer` learns to withhold a moderator's list and to delete through the instance.

**Interfaces:** `Conversation.state: Waiting | Shown(rows) | Closed(why)`. A row's `removed` says `byAuthor`, `byModerator` or `notChecked`; the page's text for the last is the desktop's.

- [ ] **Step 1: Failing tests, both:**
  - `aDeletionOutlivesAKill` (R2): the notice arrives while its group's lane is held, the process is killed, the next start shows no text. Once for a message the store has, once for one it lacks.
  - `aNoticeCountsWhenItArrives` (R3): 200 frames of other groups wait before it.
  - `aChannelWaitsForItsFeed`, `aDirectMessageWaitsForNoFeed` (R4); offline after a cold start the channel is `Waiting` and holds no text in memory.
  - `anOpenScreenLosesTheText` (R5): `Closed` or new rows are published before any other snapshot, and no later snapshot has the text.
  - `noPreviewOutlivesItsMessage`: Home's last line, the DM list's excerpt and a reply's excerpt come from the same rows and change in the same snapshot.
  - `anUncheckedEntryHidesItsMessageOnly`, `aFaultyEntryCostsItselfOnly` (R6).
  - `afterTheWaitNobodyIsBelievedByAnOldList` (R7): the list is withheld, an older one would vouch; the row says `notChecked`, the core's side text is kept (asked of the binding, which M0's test could not), and `ingest_removals` was not called for it. The count is one signer's: another signer's failures do not shorten it.
  - `aFullQueueKeepsItsDeletions` (R17).
  - `deletionsAwayAreAskedForWhereTheServerHasThem`: with the route the place moves only after the store took them; without it nothing is asked. Written against a stand-in until server 0.7.0.
- [ ] **Step 2:** `nothingPromisesASecondLook` (R8): a check over `words.json` and `docs/user` for the sentences of a later check.
- [ ] **Step 3:** Implement; run the six cases on both; commit. Security review with the question: name one way a removed text is drawn after the app is connected.

### Task 10: Sending `[security]`

**Files:** A `client/…/{Sender,Trust}.kt`; B `DillaClient/…/{Sender,Trust}.swift`; tests; `cases/live/{wrong-group,lost-answer,full-disk,refused,offline-send}.json`.

**Interfaces:** `Conversation.waiting: List<Waiting(id, text, state: Sending | WillRetry | NotSent(Reason))>`; `send` answers when the store has the text. What happens later is seen in `waiting` only, so nothing depends on a caller that is still there.

- [ ] **Step 1: Failing tests, both:**
  - `aTextGoesOnlyToTheGroupTheStoreHasForItsChannel` (R1): the host names channel B with A's group; sending to B fails before anything is sealed, A's members receive nothing, and B is not shown with A's rows. A second case: the host swaps the groups after the phone joined both.
  - `aLostAnswerNeverPostsTwice` (R11), with the answer lost, the look failing, and the app closed in the 5 s.
  - `aRefusedTextIsStillThere` (R9): refused after a restart with nobody waiting; it is listed with its reason; retry sends it once; discard removes it.
  - `aFullDiskLosesNoText` (R12, R13): nine answers of 500, then it goes out once; the second message went before it.
  - `aListNobodyCouldReadRefusesNothing` (R10); `aDeviceTheCoreRefusesStopsTheSend`, and the field becomes `Closed(Paused(…))`.
  - `oneRejoinForAStaleLeaf` (R12); `writtenOfflineGoesOutOnceInOrder`.
- [ ] **Step 2:** Implement; run the cases on both; commit. Security review: from the text in the field to the group it is sealed for, on both phones, beside `C/sync/mod.rs`.

### Task 11: Make an account, join `[security]`

**A, files:** `client/…/SignUp.kt`, `pages/…/JoinPages.kt`, `app/…/{Clipboard,KeyFile}.kt`. **B, files:** `DillaClient/…/SignUp.swift` and `DillaPages/…/JoinPages.swift` (Linux), `App/{Clipboard,KeyFile}.swift` `[Mac]`. Cases `cases/live/{sign-up,sign-up-lost,join,invite-refused}.json`.

**Interfaces:**
- The client: `lookAt(invite)`, `makeKeys()`, `createAccount(…)`, `askAgain()`, `beginFactor()`, `confirmFactor(code)`, `newBackupCodes(code)`, `join(invite)`, `unfinished(): Unfinished?`. Order and routes as `C/features/signup.rs` and `factors.rs`.
- The pages: all of `JoinModel`; `FactorState.passkeyPossible` is false in this version.
- Terms (`withTerms`) are off: they belong to a store build.

- [ ] **Step 1: Failing tests, both:** `noAccountBeforeTheKeyIsTicked` (the host saw no request); `aLostAnswerNeverMakesASecondAccount` (the proxy drops the answer of `POST /v1/accounts`; `askAgain` finds it, the host has one account); `aClearRefusalVoidsTheKey`, `tooManyTriesKeepsIt`; `theNextStartIsWhereThePersonWas` (a kill after each step, against the table at the head of `JoinModel`); `newCodesAskForTheFactorFirst`; `theInvitesServerIsJoinedAfterTheFactor`, also after a kill; `anInviteShowsItsHostBeforeAnythingIsSent`; `aJoinTwiceIsOneJoin`.
- [ ] **Step 2: Failing tests of the platform halves:** `aCopiedSetupKeyIsMarkedSecret` (Android: `EXTRA_IS_SENSITIVE`; iPhone: local and expiring); `theRecoveryKeyHasNoWayToTheClipboard`; `theKeyFileIsWrittenWhereThePersonSaid` and nowhere else, not even for a moment; Android: `backGoesToTheBackgroundWhereNothingLeadsBack` on API 28.
- [ ] **Step 3:** Implement; the whole path on emulator and simulator with a new account and an invite of the test host; pictures without the key. Commit. Security review.

### Task 12: Servers, channels, names, read marks

**A, files:** `client/…/{Servers,People,ReadMarks}.kt`, `pages/…/{HomePages,ActivityPages}.kt`. **B:** the same in `DillaClient` and `DillaPages`, wiring `[Mac]`. Cases `cases/live/{channel-list-changes,read-marks,kicked}.json`.

**Interfaces:** `Snapshot.servers: List<Server(id, name, channels, categories)>`, `people: (UserId) -> PersonName`, `marks: (PlaceId) -> Mark`. Counts come from the core's `activity`, mentions from its `mentions`. Names of people come from the member list; order is each platform's own sorter.

- [ ] **Step 1: Failing tests, both:** `aCountNobodyKnowsYetIsNotZero` (`checking`); `aFoldedCategoryKeepsWhatIsUnread`; `reachingTheEndMarksRead`, and only while the page is in front; `aMarkNeverGoesBack`; `aChannelThatWentIsGoneFromEveryList`; `whoWasRemovedFromAServerSeesItGo` without its texts; `aBlockedPersonsLastMessageIsNotShown`, neither name nor text; `voiceChannelsShowWhoIsThereAndDoNotJoin`; `aThousandChannelsKeepTheListMoving` (the state is made off the main thread in under 16 ms on the emulator's release build).
- [ ] **Step 2:** Implement; commit `phones: servers, channels and what is unread`.

### Task 13: The conversation and direct messages

**A, files:** `client/…/{Conversation,DirectMessages}.kt`, `pages/…/{ConversationPages,DirectPages}.kt`. **B:** the same in the two packages, wiring `[Mac]`. Cases `cases/live/{dm,dm-from-a-stranger,older-pages,delete-own}.json`.

**Interfaces:** `openDirect(user)`, `openGroup(users)`; the list, its polling and the lookup of a missing group as `C/features/dms.rs`. Rows come from `rows::plan` and `text::pieces`. A row's `actions` for this version: `Reply`, `CopyText`, `MarkUnread`, `Delete` (own), `Retry`, `Discard`.

- [ ] **Step 1: Failing tests, both:** `eachKindOfRowHasItsBody` (text, deleted, unreadable, blocked: a table over the binding's row); `aSpoilerIsNowhereBeforeItIsOpened` (state, excerpt, what a screen reader says); `olderPagesJoinWithoutAGapOrADouble`; `theWindowStaysOnItsMessage` when rows come and go above; `aReplyToSomethingRemovedSaysSo`; `deletingIsShownWhenTheStoreHasIt`, and a timed-out author's goes through the instance; `theDraftSurvivesEveryState`, held in memory by place id and never written; `aDirectMessageFromANewPersonAppears` by its welcome; `aGroupHasItsPeople`; `slowModeCountsDown`.
- [ ] **Step 2:** `aFileOrPictureShowsItsNameAndNothingIsLoaded`: this version loads none; the card says `Waits` and pressing it says "Not on the phone yet".
- [ ] **Step 3:** Implement; both directions between emulator, simulator and a desktop build; commit.

### Task 14: Sign out and start over `[security]`

**A, files:** `client/…/SignOut.kt`, `pages/…/YouPages.kt`. **B:** the same in the packages, wiring `[Mac]`. Cases `cases/live/{sign-out,sign-out-cut-short}.json`.

**Interfaces:** `signOut(key): SignedOut | WrongKey | NotReached | Raced`, the order of `C/features/devices.rs` `sign_out_and_remove` (state object, then the list, as the last request); `Accounts.forget(id)` is the local half and the only other way to an erase.

- [ ] **Step 1: Failing tests, both:** `afterSigningOutNothingIsLeft` (no store, key, note, draft, picture or snapshot; the folder is empty; on Android the wrapped key's file too); `theAccountNoLongerListsThePhone`; `aWrongKeyChangesNothing`; `withoutAConnectionNothingIsErased`; `anAnswerThatWasLostIsNotASecondSignOut` (a 409 whose list no longer names the phone is a finished one); `aKillInTheEraseIsFinishedAtTheNextStart`; `unsentTextsAreNamedBeforeTheyGo`; `anotherAccountOnThisPhoneIsUntouched`; `aRemovedPhoneIsToldAndKeepsItsStoreUntilThePersonSaysSo` (R22).
- [ ] **Step 2:** Implement; commit. Security review.

### Task 15: Sleep, wake and whole-screen states

**A, files:** `app/…/Lifecycle.kt`, `pages/…/SystemPages.kt`. **B:** `App/Lifecycle.swift` `[Mac]`, `DillaPages/…/SystemPages.swift`.

**Interfaces:** `SystemPages` maps `Link.Over` and the store's errors to `WholeScreen`: `Starting`, `CouldNotStart(code)`, `DataUnreadable`, `AppTooOld`, `InstanceTooOld`, `SignedOut`, `AppOlderThanData`. In the background: finish the current write, save cursors, disconnect, close the store, free the lock, at most 3 s after the system says so (Android: 10 s after the last page is hidden, so that a visit to another app does not reconnect).

- [ ] **Step 1: Failing tests, both:** `theStoreIsClosedBeforeTheAppSleeps` (R20: a second program can take the lock); `comingBackShowsThePlaceItLeft`, read anew from the store; `aSendUnderWayAtTheEndIsSentLaterOnce`; `everyStoreErrorHasItsScreen`; `anotherAccountIsOneTapAway`; `aStoreOfThePreviousVersionOpens` (a file committed with invented data, made by the binding of Task 2); `aNewerStoreIsLeftAlone`.
- [ ] **Step 2, A:** `aKilledAppComesBackWithoutSecrets` (`am kill`, then the restored state holds ids only). **B:** 20 rounds of background and front on the simulator, none ended by the system. The device's word is Task 18's.
- [ ] **Step 3:** Implement; commit.

### Task 16: Logs and leaks `[security]`

**Files:** `clients/phone-core/log-codes.json` and its generated Swift and Kotlin; `client/…/Log.kt`, `DillaClient/…/Log.swift`; `scripts/check-phone-leaks.mjs` and its test; the source check of Task 1.

**Interfaces:** `Log.event(code: LogCode, count: Int?, ms: Long?)`. There is no function that takes a text. Debug and release builds log the same lines. Nothing is sent anywhere.

- [ ] **Step 1: Failing tests:** `noLogTakesAText` (source check over client, pages and app: no other log call, no `printStackTrace`, no uncaught-error text); `everyThrownErrorPrintsItsCodeOnly`, with OkHttp's and Foundation's errors that carry an address; `nothingWithAnIdPrintsIt`.
- [ ] **Step 2: The canary.** `check-phone-leaks.mjs` runs all live cases with marked values for every kind of secret and name (a text, a handle, a server's and a channel's name, a password, a key, a token, an invite, a host name, the ids) and searches for each, also as hex, base64 and in UTF-16, in: the programs' output, `logcat`, the app's folder outside the encrypted store, the saved instance state, the clipboard at the end, crash texts. Expected: none. A cheating client that prints one id makes it fail.
- [ ] **Step 3 `[Mac]`:** the same over the simulator's log and container, with the Keychain's item names.
- [ ] **Step 4:** Commit. The security review of the whole app starts here, and compares Kotlin and Swift rule by rule along the table R1 to R30.

### Task 17: The whole check

- [ ] **Step 1:** Every live case on Kotlin (JVM), Swift (Linux) and the emulator. Expected: PASS, three runs in a row. `every_rule_has_a_case`: a test reads the table above and fails for an R without a case that both clients ran.
- [ ] **Step 2:** `live/first.json` with 600 s offline, and with a kill at a random moment, five times each on the emulator. Expected: nothing missing, nothing twice; so is a deletion written in the group while the phone was away.
- [ ] **Step 3:** `live/long.json`: 1,000 messages, 300 of them in one absence (more than one page of 256), 20 members joining, five removals, while the proxy drops one answer in 50. Expected: the peer's ledger and the phone's agree.
- [ ] **Step 4 `[Mac]`:** the same cases on the simulator.
- [ ] **Step 5:** A release build of both. Limits this plan sets itself: APK for arm64 at most 14 MB, iPhone app at most 25 MB installed, a cold start to Home's rows under 2 s on the emulator, 200 MB of memory after reading ten channels. What misses its limit is reported with its largest parts.
- [ ] **Step 6:** Expected of the galleries: their whole suites pass and their pictures are those of before.

### Task 18: The owner's iPhone `[Mac]` `[owner]`

Two sittings. Everything before each is prepared, so that the owner waits for nothing.

- [ ] **Step 1 `[Mac]`:** A release-configured build for the device, everything but the signature. `docs/user/phone-preview.md` says in ten lines what works and what does not.
- [ ] **Step 2 `[owner]`, first sitting (about ten minutes of the owner's hands):** choose the team in Xcode once, allow the app group, install; sign in to their own server with password, **authenticator code** and recovery key; read a channel, send one message, one direct message.
- [ ] **Step 3 `[Mac]`, phone connected:** read the device's log for ends by the system and for the canary's kinds of leaks, by count only. Twenty times to the background and back, once over a locked night. Expected: no end by the system. An end for the store's lock is a finding for the spec's 5.4, and the app already closes the store.
- [ ] **Step 4 `[owner]`:** use it for a week beside the desktop, and say what was lost, doubled or wrong. Second sitting: look at the app switcher over the page with the recovery key; sign out; the desktop's device list no longer has the phone.

### Task 19: Documents, sizes, the next plan's question

- [ ] **Step 1:** `README.md` ("what works"), `docs/user/` (install, sign in, what a phone does not do yet), `clients/{android,ios,phone-core}/README.md`, pictures from the real app with test data.
- [ ] **Step 2:** The lines of both clients, of the binding and of the rules; `count-lines.mjs` for both with the Kotlin call area taken out of the count; the table of Task 4 beside them. Both go to the owner with one question: does the next plan stand on two clients or on the desktop's?
- [ ] **Step 3:** The spec: what this plan changed in 5.1 (the rules crate), 5.3 (the cases), 5.4 (the salt). The controller opens the pull request when the licence is written.

---

## What blocks, and what does not

- **Merging:** the licence of the phone apps (spec, decision 8). Building goes on.
- **Task 7** waits for the first commit of the conversation page (P1); 11B, 12 and 13 for the other pages. If P1 is late, Task 8 goes first.
- **Everything `[Mac]`** waits for the Mac session to be free and to push its branch.
- **The device** waits for the owner's two sittings. Nothing else does.
- **No Android phone.** All of Android is an emulator's word, and the document says so.
- **Not a blocker:** servers 0.6.1 and 0.7.0. The app speaks wire 10 as it is.

## The plan after this one

1. The answer to Task 4, first: two clients, or the desktop's under both. Everything below is written once or twice by it.
2. Notifications: the server's sender and HTTP reads, the relay, the iPhone's helper on the closed store, Android's Web Push; a passkey through the system's sheet.
3. The rest of reading and writing: reactions, edits, threads, pins, mentions while typing, files and pictures both ways, link previews, search.
4. Trust and people: safety numbers, blocking, reporting, profiles, devices, history from the backup, and the second look at removals once the core has it.
5. Calls: spike M0-c's binding, CallKit and Android's call service, voice rooms and watching a share.
