# Native phone apps for iOS and Android: design

**Date:** 2026-12-25. Written against `fix/winter-followups` (`2d762a65b`). Revised after a builder's check on the same day.
**Architecture:** approach B, the owner's decision of 2026-12-25: native clients over the shared Rust core.
**Status:** Draft for the owner's approval.
**Request (the owner, 2026-12-25, verbatim):** "Start planning for native Android and iOS apps", and "Make sure to take help
from Claude design to make the design".
**Builds on:** 2026-11-05 mobile design (web-view app, removed); 2026-12-25 conformance-kit design.

How to read this page:

- **Who decided.** "The owner decided (date)" is settled. "Recommended" waits for the owner; section 11 lists each one. "The
  controller's call" stands unless the owner objects. Answers dated 2026-11-05 come from the November spec.
- **Outside facts** carry the research's tag: **[P]** a primary source was read, **[S]** a search excerpt or a secondary
  source, **[M]** memory, **[I]** inference. Nothing has been built or measured for this page.
- **Code facts** carry `file:line`, give or take a few lines. `C/` is `clients/desktop/dilla-client/src/`, `M/` is
  `clients/desktop/dilla-media/src/`, `D/` is `clients/desktop/dilla-desktop/src/`. `S1` is the 2026-09-23 product spec, `S2`
  the November mobile spec, `K1` and `K2` the conformance-kit specs of 16 and 25 December.

## 1. What this is and why

Two native apps, one for iPhone and one for Android, for people who use dilla servers or have been invited to one. The client
of each is written for its platform, in Swift and in Kotlin: screens, network, sync and background work. Below that, both use
the Rust core the desktop uses: encryption, the encrypted store and the state of messages.

**Why now: an assumption to confirm.** The owner has not said. The controller's reading: a chat app that people cannot reach
from their phone does not replace Discord for a friend group. The web-view app of November was removed on 26 November
(`efd94e91`), with native apps promised later. The README lists phone apps and phone push as planned, with no date.

**What is different from November.** The web view is gone, and with it the reason for some November answers (no system call
screen, because a web view gets no microphone while one is up, `S2:33-37`). So is the browser client that ran in it.

**The first version ("v1") does** (the controller's proposal; the owner was told the outline and may change it):

- sign in and add the phone as a device; several servers in one app, as the owner decided (2026-11-05);
- **create an account on the phone, and join a server by an invite link** (the controller's call: a friend who has only a
  phone must be able to join);
- servers, channels, direct messages and threads: reading, writing, replies, reactions, edits, deletes, mentions, emoji,
  attachments (view; send photos and files), and link previews as the desktop shows them;
- unread marks and an activity list, search, the member list and profiles;
- block and report;
- notifications, with their settings;
- joining a voice channel: talk, mute, deafen, choose the speaker or headset, see who is there;
- direct-message calls that ring, and watching someone's screen share or camera.

**Not in v1:** receiving a share from another app (the first follow-up), sending camera video (the second), sharing the
phone's screen, the soundboard, music controls, moderation beyond report and block, creating or administering a server (done
on the desktop; the phone joins by invite), role editing, seasonal effects, uploading custom emoji. **Deleting the account in
the app** comes with M6; until then the app opens a page on the server for it, which has to be built (section 6, change 6).

**Two items in v1 are not ports.** *Reporting:* the server takes reports, but the README says the app "has no control for it",
and **the core has no call that hands out what a report needs**: the sealed message record and its franking key, which lets
the server check that the message is genuine (`protocol/09`, `POST /v1/reports`). The core stores both
(`core/dilla-core/src/client/schema.rs:123`); its evidence calls are for moderators' removals and warnings
(`client/moderation.rs:272-792`). So a small core change is part of M1. *The page for deleting an account* is the other.

## 2. Goals, non-goals, anti-goals

**Goals**

1. A person with a phone and an existing account can read, write and be called, without a computer switched on.
2. Both phones and the desktop behave the same. The core decides what it can; written rules and shared tests hold the rest.
3. A server update does not lock a phone out.
4. A phone learns of a message while the app is closed, and nobody but the home server and the phone learns whose it is.
5. No product's change waits for another's. A phone may lag behind the desktop only where a list says so (5.3).

**Non-goals**

- Tablets, watches, cars and widgets. The app may run on an iPad in its phone form.
- A phone as someone's only way to set up or run a server.
- Encryption, group state or message storage written in Swift or Kotlin (unless decision 2 goes the other way).
- F-Droid in v1. The design avoids closing the door: no Google library is linked if push option A works (4.3).

**Anti-goals: what would make this a failure even if it works**

- A relay that can read who talks to whom, beyond tokens, timing and which home server is sending.
- Notification text that shows message content, or names, to Apple or Google.
- A phone app that falls behind the server's wire and locks people out.
- Two native apps that drift apart in behaviour, because each reads a rule its own way.
- A second copy of WebRTC (the library that carries call audio and video) in one app.
- A notification helper that damages the message store it reads.
- A phone that makes the whole project's CI slower or its releases harder.

**What B replaces.** Both kit drafts rule out a "second protocol implementation in Swift or Kotlin" (`K1:37`, `K2:113`).
Approach B overrides that for sync, networking and state. It still holds for encryption and storage. The appendix has the
details.

## 3. Constraints

### 3.1 From the platforms and stores

| # | Constraint | Source |
|---|---|---|
| 1 | Push to an iPhone goes through Apple's service (APNs), and only the holder of the app's key can send. A home server cannot do it alone | [P] Apple UserNotifications |
| 2 | Every VoIP push must show an incoming call. Repeated failure stops delivery | [P] Apple PushKit |
| 3 | The iPhone's notification extension (a small helper program that may change a notification before it is shown) gets about 30 s, visible alerts only, and a tight memory limit Apple does not document (24 MB on forums [S], 16 MB in a Matrix pull request [P]). Hiding a notification needs an entitlement that Apple grants on request | [P] Apple |
| 4 | Passkeys inside an iPhone app work only for domains named in the signed app | [P] Apple Associated Domains |
| 5 | Push may not be required for the app to work, nor carry sensitive data | [P] App Review 4.5.4 |
| 6 | User content needs filtering, reporting, blocking and a published contact | [P] App Review 1.2, Play UGC policy |
| 7 | Account deletion inside the app; on Google Play also at a web address | [P] App Review 5.1.1(v), Play 13327111 |
| 8 | Reviewers need a working server and account | [P] App Review 2.1 |
| 9 | Android camera and microphone services cannot start from the background; screen capture asks every time | [P] Android 14+ |
| 10 | Google Play wants target API 36 now. Targeting 37 brings a local-network permission: a server on the home network is unreachable until the person agrees | [P] Google |
| 11 | Without Google's push service or another push app, Android background delivery needs a permanent service or a battery exemption | [P] Doze documentation |
| 12 | Encryption export answers for every Apple upload; a French declaration if offered in France | [P] Apple |
| 13 | Android apps installed outside Google Play need a verified developer, worldwide in 2027 | [P] Google |
| 14 | After a reboot nothing protected is readable until the phone is unlocked once | [P] Apple, Android |
| 15 | F-Droid allows no Google libraries and no untrusted prebuilt binaries | [P] Inclusion Policy |

### 3.2 From this codebase

| Fact | Evidence |
|---|---|
| The core is synchronous, takes and returns bytes, and does no networking | `core/dilla-core/src/client/mod.rs:1-3` |
| The core counts unread messages and mentions; the desktop app parses message text and mention tokens | `core/dilla-core/src/client/messages.rs:822`; `D/screens/messages/markdown.rs`, `mentions.rs` |
| The desktop client assumes a process that stays alive. There is no "sync once, then stop" to copy | `C/client.rs:1270`, `:1372` |
| Every reconnect asks at least three questions for each group, one group after another | `C/sync/mod.rs:1097-1250` |
| Reading messages, handshakes and welcomes works only as requests on the gateway connection, not over HTTP | `protocol/09-http-api.md`, § Socket requests; `protocol/socket-routes.json` |
| The gateway's `ready` cannot tell a client which groups are quiet: its numbers are the device's own acknowledged place, not the newest message | `protocol/02-delivery-service.md` op 3; `internal/gateway/session.go:847-856` |
| The code that joins signalling to media is in the desktop app (6,296 lines) and stays there | `D/screens/voice/session.rs` |
| A channel notifies for **mentions only** unless the person changes it. Direct messages notify for everything | `C/features/notify.rs:142-185` |
| Each upload names a class from 0 to 6: 0 a new message, 1 an edit, reaction, delete or pin, 2 shared history, 3 and up for sounds and other data. Only 0 is news to a person | `protocol/02-delivery-service.md:752-815` |
| The desktop shows no stored message of a server channel until that channel's feed of moderators' removals has been read | `C/client.rs:2708-2732`, `C/sync/removals.rs:1-20` |
| A browser-tier session dies after 12 idle hours, and after 7 days in any case. It is renewed by proving the device key, over HTTP | `internal/config/defaults.go:90`; `internal/auth/session.go:835-839`; `protocol/02:50-116` |
| Nothing locks a store while it is in use. The desktop's file lock covers opening and removing only | `C/store.rs:221`, `:516-528` |
| Two protocol pages still say wire 8 | `protocol/02-delivery-service.md:297`, `:460`; `protocol/09-http-api.md:34`, `:2458`; the code is at 10 (`internal/auth/session.go:1010`) |
| A ring lives in memory for 30 s, reaches only open connections and is never repeated | `internal/api/ring.go:22-33` |
| One wire at a time, today 10; wires 6 to 10 came within about 40 days | `C/gateway/mod.rs:54`, `K2` |
| A device that has not connected for 90 days is removed from its groups; undelivered messages are kept 30 days | `protocol/01-groups.md:331`, `protocol/02` § Retention |
| No push code exists or ever existed, on any branch | searches of all refs |
| The Rust media code finds trusted certificates by reading root files, which finds nothing on Android [P, Element's notes] | `clients/desktop/dilla-media/Cargo.toml:21-24` |
| The store is SQLite3 Multiple Ciphers with ChaCha20-Poly1305, **not** SQLCipher | `core/dilla-core/src/native_store.rs:6-10` |

### 3.3 Standing rules that apply

- Nothing end-to-end encrypted, no keys, ids, names, device names, paths or URLs in logs. This covers Swift, Kotlin, the relay
  and crash reports.
- Keys that sign a **release** exist only inside GitHub's sign workflow, which runs `main`'s copy. (Development builds: 7.2.)
  No tag ref enters an environment with secrets (`RELEASING.md`, § Desktop).
- A published release cannot change. A mistake is fixed with the next version.
- UI goes through Claude Design. Encryption stays silent in the interface.
- One repository, with CI, tags and notes per product (decided 2026-12-09). Mac runners are scarce.

## 4. Approaches

### 4.1 Architecture

**B. Native clients over the shared core. The owner decided (2026-12-25).** His answer to the table of approaches was "B".
What he was shown as B: "Rewrite the client natively; share only the MLS core. For: no bridge, full native control. Against:
three clients to keep in step with a wire that changed five times in 40 days."

**Two things in that row were loose, and are put right here.**

- **"No bridge" was wrong.** The core is Rust, so Swift and Kotlin still reach it through a binding layer. It is a narrow one
  for text: plain calls that take and return data. Calls need a second, richer one (5.2).
- **"The MLS core" is more than MLS.** `core/dilla-core` is about 46,000 lines without its test modules (counted by script, so
  approximate). MLS (the group encryption protocol) itself is 4,000 of them; the client half is 29,500:

| In `core/dilla-core` today | Evidence |
|---|---|
| Groups, commits, welcomes, key packages, repair, applying a page of server rows in order | `client/groups.rs:313-838`, `client/sync.rs:373-822`, `client/heal.rs:27` |
| The encrypted database: its schema, migrations and key handling | `client/schema.rs:188-668`, `native_store.rs:100-158` |
| Messages: folding edits, deletes, reactions and pins; timelines, threads, the outbox | `client/fold.rs:1`, `client/messages.rs:1876-2655` |
| Unread and mention counts, read markers, the mentions inbox, the block list | `client/messages.rs:702-996` |
| Identity, sign-up, enrolling a device, recovery | `client/identity.rs:721-1613` |
| Trust: device lists, safety numbers, when a send is blocked | `client/trust.rs:1655-2825` |
| Search, shared history, the encrypted backup, synced settings | `client/search.rs:313`, `history.rs:332-760`, `archive.rs:991-1422`, `account_record.rs:209-706` |
| Call groups and their media keys; the frame cipher; sealing of files | `client/calls.rs:337-734`, `sframe/`, `attachment.rs:57-97` |

Its own description fits this design: "Rust decides and persists; the caller transports" (`client/mod.rs:1-3`).

**What `dilla-client` adds, and what each phone must therefore write itself.** About 82,000 lines without tests. About 60,000
of them are in modules that v1 touches (sync 8,800; handle and state 9,700; gateway and HTTP 3,200; the rest features), and
about 21,600 are for things v1 leaves out (Bot, music, soundboard, server settings).

**The planning figure is 25,000 to 35,000 lines for each phone, before screens.** It is an estimate (the builder's check). It
comes from the browser client removed on 9 December (`a968333fc`), this same design in TypeScript over the same core: about
22,000 lines without tests, and a binding of 1,400 lines. That is a floor. It spoke wire 7, so it had no pictures of people or
servers and no custom emoji, and its notification rule and call logic lived elsewhere (`packages/web`).

**What the owner accepted with B:** three implementations of sync, retries and state against one wire, each with its own
mistakes, and new behaviour written three times. Section 5.3 is the answer to that.

**What the owner gains:** no large refactor under the shipping desktop; a small binding for text, clear of UniFFI's gaps in
async and streams [P]; code that each platform's own tools can debug from end to end; networking and background work that
follow each platform's rules from the start. And **the forced part of a wire change still lands once:** the last four wires
were each forced by an older *core* refusing new content (`K2:135-143`), and the core stays shared.

**Considered and not chosen**

- **A. The desktop's whole Rust client under native screens.** *For:* sync and state written once; Element X draws this line
  at scale [P/I]. *Against:* a wide binding with async calls and event streams, on a tool that is not at 1.0 [P], and a large
  move of code out of the shipping desktop first. The controller had recommended it.
- **C. One cross-platform toolkit over the core** (Compose Multiplatform, Flutter). *For:* one set of screens; stable tools
  [P]. *Against:* not native on iOS, and the call screen, notification extension and system sheets still need native code.

**Two plain native clients, or the phone logic once in Kotlin Multiplatform?** Kotlin Multiplatform compiles one Kotlin
library for Android and iOS, with SwiftUI and Compose screens on top.

- *For the shared library:* sync, retries and state are written twice in total (Rust, Kotlin), not three times.
- *Against:* a wide bridge again, now between Kotlin and Swift. iOS gets a second toolchain and memory manager, perhaps inside
  the notification extension, where memory is tightest [I]. Its bindings to Rust are third-party; the best-known one had no
  release after October 2025 [P].

**The controller's call: two plain clients,** because the owner chose B for full native control and no bridge. It decides who
writes about half of the phone code, so it is also decision 3.

### 4.2 Calls

| | (a) LiveKit's Swift and Android SDKs | (b) `dilla-media` on phones, for calls only. **Recommended, behind a spike** | (c) Native WebRTC with our cipher in C++ |
|---|---|---|---|
| Fits B | best: native capture, audio session, routes and drawing come ready-made | partly: a second Rust part, with native audio and drawing around it | partly |
| Frame format | LiveKit's own. Both SDKs take keys we derive from the MLS group (raw bytes for each person and index, 16 by default) and offer no public way to add a cipher [P] | unchanged (`dilla-sframe/1`) | unchanged |
| Who else must change | everyone: the desktop, the Bot's music, the test media tools, `protocol/05` and its vectors | nobody | nobody |
| Wire | a new wire and media version | none | none |
| What we write | keys in, settings, screens | microphone and playback, audio session, routes, drawing video, on each platform | glue against one exact WebRTC build on each platform, and a fork of the SDK or our own room code |
| Evidence | mature, widely used [P/I] | the vendored build has iOS and Android arms and compiles our hook for every target (`core/vendor/webrtc-sys/build.rs:127-129`, `:424-513`). Element runs LiveKit's Rust SDK on both phones, experimental and off by default [P] | Android's public interfaces only pass a native pointer; iOS has none [P]. No user found |
| Main risk | a security-critical format change for people who have no phone app | never compiled for a phone by us; no app found with a **custom** cipher this way | upkeep with every WebRTC update |

**What (a) would take.** Every call on an instance uses one format, so each client carries both for the length of the waits:
`transform.rs` in `dilla-media`, and the Bot's Go code (`internal/sframe`, `internal/bot/music/livekit/stream.go`). What our
format promises must be shown again in theirs: the key bound to a device's place in the group, separate counters for each
stream, a replay window of 128 frames, and never a clear frame (`protocol/05-media-frames.md:105-244`). LiveKit's setting that
drops frames while no key is ready is off by default [P]. Whether the rest can be had was not researched.

**Recommended (the controller's recommendation; decision 4): (b).** It leaves the format, the review it had and every
installed app alone, and asks phones to carry the risk of being new. **The fallback is (a),** if spike M0-c fails. It is put
to the owner then, with v1 shipping without calls in the meantime (decision 14).

### 4.3 Push

**iPhone.** Constraint 1 leaves one shape: a relay run by whoever publishes the app. The owner decided that a project-run,
content-blind relay is part of version 1 (2026-11-05). What is open is who may use it (decision 5).

**Android:**

- **A. Encrypted Web Push from each home server. Recommended, if a device test confirms it.** Web Push is the standard
  browsers use: the server encrypts to a key the device made, signs with its own key and posts to an address the device gave
  it. Google's servers accept it, and UnifiedPush documents a way to receive it with no Google library in the app and no
  gateway [P]. *For:* no relay for Android, and the same sender serves UnifiedPush (push through an app of the person's
  choice). *Against:* the phone still needs Google Play services or microG. It is not confirmed that such a message is
  delivered with high priority, or allows a call service to start from the background.
- **B. The project's relay with Google's push (FCM) only.** The owner's decision of 2026-11-05. *For:* the documented route
  for high-priority messages. *Against:* Android then depends on the relay too, and F-Droid is shut out.
- **C. A permanent connection.** Costs battery, and is risky on Google Play [I].

### 4.4 Sign-in

- **A. As the desktop does it. Recommended.** The password and the authenticator code are typed in the app. A passkey, or the
  server's identity provider, opens the server's own page in the system's sign-in sheet: `ASWebAuthenticationSession` on iOS,
  Custom Tabs on Android. The server's half exists, and the desktop shows the client's (`C/signin.rs:1-14`,
  `C/features/browser_auth.rs:1-24`).
- **B. Everything on the server's page, passwords too.** *For:* one form for both phones, and the password never enters the
  app. *Against:* a new page and a new way to hand the result over, for something the desktop's way already covers.
- **C. Native passkeys in the app.** Impossible on iOS for a server that is unknown when the app is built (constraint 4).
  Possible on Android if each server publishes a small file [I, untested]. A later improvement for Android only.

## 5. The design

### 5.1 Layers, owners, and where the code lives

```
 iOS (Swift)                                    Android (Kotlin)
 screens, view models: SwiftUI                  screens, view models: Compose
 -------------------------------------------    -------------------------------------------
 DillaClient, a Swift package, no screens:      :client, a Kotlin module, no screens:
   HTTP and gateway, sync engine, retries,        the same parts, written in Kotlin
   sign-in, state, notifications, call signalling
 Keychain, APNs, CallKit, audio session         Keystore, push, Core-Telecom, audio
 notification extension (uses DillaClient)      (push handled in the app's own process)
 -------------------------------------------    -------------------------------------------
        |            generated Swift                    |            generated Kotlin
        +---------------- dilla-core-ffi: the text binding -----------+
                     dilla-core: MLS, store, message state, search, keys
                     in the app only: dilla-calls-ffi over dilla-media
```

**The rule for who decides** (the controller's call): **if the core already answers a question, no phone answers it again.**
What the core does not answer (the notification rule, message formatting, retries) is written in each client from one written
rule, with test data (5.3).

**Each client's logic is a library without screens, and it builds on Linux** (the controller's call). That is what lets the
conformance kit drive it on ordinary runners. The Kotlin module uses no Android classes and the Swift package no Apple-only
ones; the key store, push, files and the network path come in through interfaces. The Rust library is built for Linux too.

**One actor owns the core.** `ClientCore` is a plain synchronous object that needs exclusive access to write. In Swift it sits
behind an actor, in Kotlin behind a single-threaded dispatcher, never on the main thread. The screens see published state
only.

**Where it lives** (the controller's call):

```
clients/phone-core/dilla-core-ffi/   the text binding, both languages
clients/phone-core/dilla-calls-ffi/  the calls binding, both languages
clients/ios/                         DillaClient package, the app, the extension, the kit adapter
clients/android/                     :client module, the app, the kit adapter
cmd/dilla-push/                      the relay (the name S2 chose; still free)
```

`dilla-client`, `dilla-media` and the desktop's own code **stay where they are**. The binding crates are not put under
`core/`, because every change there runs the server's and the desktop's CI (`scripts/ci-areas.mjs`, rule `core/**`). M0's
throwaway code goes in `experiments/`.

### 5.2 The two bindings

**The controller's call: two binding crates, one native library in the app.** `dilla-core-ffi` is for text and stays
synchronous. `dilla-calls-ffi` is for calls, with callbacks and events. Both are linked into one library, because the call
code uses the core as well; the notification extension gets a library with the text binding only.

**The text binding exposes** the client half of `dilla-core`, as it is, limited to what v1 calls. The browser client's binding
had about 125 functions, Bot and moderation included. It also takes over what `C/store.rs` does around the core today:
creating a store under a temporary name and renaming it, the four cases of "key present or not, file present or not", the
write-ahead log, and the new lock (5.4). `ClientCore::open` itself takes an open connection, not a path.

**What crosses**

- **Bytes the server sent or will be sent,** untouched. The core already reads server rows and builds upload bodies.
- **Records.** The core answers in CBOR, a compact binary format; a timeline row has 22 fields
  (`client/messages.rs:2529-2536`). The binding crate decodes these answers **once, in Rust,** into named records. Two
  hand-written decoders of 22 positions are exactly where two apps would drift.
- **Errors** as a code and nothing else. The core's texts are for tests and stay behind.
- **One handle** for each open store. Opening takes the path, the key and, on an iPhone, the salt (5.4).

**What never crosses**

- MLS state, message keys, call keys. For calls, the epoch key goes from the core to the media code inside Rust.
- **Copied media.** Sound stays inside the native audio path: the audio engine and Rust share a buffer on the audio thread, or
  LiveKit's own platform audio is used. Video reaches a platform view by a handle to a native buffer. Element measured 53 % of
  its process CPU in the frame path when frames were copied [P].
- Secrets, with these exceptions: the 32-byte database key that the platform keeps; a password on its way to the server; a
  recovery key on its way in and, never stored, on its way to the screen that shows it once; the push key. On an iPhone the
  database's salt too, which is not secret but must not be lost.

**UniFFI or a plain C interface?** *UniFFI* writes both languages' glue and memory handling from one description. Its weak
spots are async, cancelling and streams, and the text surface has none; Kotlin goes through JNA, slow for each call and with
known crashes [P]. *Plain C, with JNI by hand,* is what Signal does: best control, highest upkeep [P]. Here it means about a
hundred functions wrapped twice by hand, where a memory mistake can damage the store.

**The controller's call: UniFFI for text, synchronous functions only,** version pinned. House rules from others' mistakes [P]:
compile the generated Swift and Kotlin in CI on every change; no method named `close`, no error field named `message`; a Rust
panic is caught at the edge and becomes an error, because in Swift it would end the app.

**The calls binding** covers `dilla-media`: join and leave, mute, the call's state, who speaks and how loud, remote video by
handle, devices and routes reported in from the platform. `dilla-media` is asynchronous, with watched values and event
receivers (`M/room.rs:85-97`, `:1505-1518`, `:2002-2149`). **Its exact shape is an output of spike M0-c:** events by callback
or by polling, who owns the threads, UniFFI or a small C layer. The rules above for secrets, media and panics hold for it.

The core starts no threads and has no async runtime, which suits the extension's small memory better than `dilla-client` would
have.

### 5.3 What keeps three clients in step

Under B this is part of the product. Nothing in the type system stops the Swift client from re-sending a message that the
desktop would not. Six things do.

**1. The protocol pages are the source of truth, and they need one more page.** They say what the server does and what a
message holds. Much of what a *client* must do is written only in code: the order of catch-up, what to do when the answer to a
send is lost, when to volunteer a commit, how a lost group is joined again (`C/sync/mod.rs:1-45` is the best summary). M1 adds
`protocol/11-client-behaviour.md` with those duties, numbered, and first brings pages `02` and `09` from wire 8 to 10: nobody
should write Swift from a page that is two wires old. A client change that no page explains is a fault in the page.

**2. The conformance kit becomes a gate, not an extra.** Each client is driven by it against the Go test host, on Linux, in
every pull request that touches the client or anything below it. **The kit's drafts have to change for this** (the appendix
has the list). What changes:

- the scenarios stay data, and the runner stays one Rust program;
- the driver gets a second form: the runner starts the client as a program and sends one step at a time as a line of JSON.
  `K1` designed this and `K2` had it for later (`K2:200-201`). It moves to the first slice;
- each phone client ships a small command-line adapter around its library, run on Linux in pull requests. **For Swift this is
  an inference, to be proven in M0-b.** What could break it: WebSocket support in Foundation on Linux, and anything in the
  package that touches the keychain without the interface. The owner's own answer stays: **the Mac runs the kit nightly and at
  release only** (`K1:282`). If Swift on Linux fails, the question goes back to the owner;
- **more scenarios.** `K2` counts on 40 to 60, because 310 host tests cover the desktop's client. The phones have none of
  those. The kit needs the recoveries too: a lost answer, a gap, a refused commit, a pruned log, a restored server, a store
  closed mid-write. The test host gets a switch that drops or delays a chosen answer; it has none today. All of this is wave
  M1b.

**When a rule or a scenario changes** (the controller's call): the change lands in one pull request with the protocol page,
the scenario or vector, the server and the desktop. **A phone client may lag, but only through a recorded entry** in one file
that the kit reads, `protocol/kit-lag.json`: which scenario or vector, which client, why, and by which of that client's
releases it must be gone. With an entry, that client's job reports the failure and passes. The entry then fails **that
client's release gate** when the named release comes. It never fails another product's pull request. A phone client's own pull
request may not add a failure without an entry. For a change of wire no entry is accepted (below).

**3. The two-wire rule** (`K2` decision 1, decision 1 here). Three clients cannot all be ready on the same day. Under today's
rule the slowest one sets the date, or its users are locked out.

**4. Test vectors for everything a client works out by itself.** Vectors are files with inputs and the right answers. Nine
exist in `protocol/vectors/`. The `vectors` job checks that the generated ones are current and runs the core's reader
(`.github/workflows/server.yml:229-258`); `testkit/` adds 36 scenarios that drive bare MLS peers, not a client.

| Rule | Where it is decided today | Vectors | Under B |
|---|---|---|---|
| Is this message a mention of me; unread counts | the core (`client/messages.rs:822`, `:1346-1367`) | inside core tests | shared, nothing to do |
| Permissions | `C/features/server_admin.rs:614` and Go | **`permissions.json` exists** and both read it | each phone reads it |
| Message formatting: bold, code, quotes, spoilers, links | `D/screens/messages/markdown.rs`, desktop only | none | new `markdown.json` |
| Which address a link opens, and how it is shown | `D/screens/messages/links.rs` | none | new; a safety rule |
| Mention, channel and emoji tokens in text; what the composer offers | `D/screens/messages/mentions.rs` | none | new `tokens.json` |
| Does this notify, what do badges count, what does the notice say | `C/features/notify.rs:149-1213` | none | new `notify.json` |
| Name order (Å after Z in Swedish) | `C/features/collate.rs` | none | a few cases; each platform's own sorter |
| Gateway frames, HTTP bodies | `C/gateway`, `C/http` | `frames.json` holds the frame header | from the description below |

The expected answers are written out of the desktop's present behaviour, and the desktop's tests then read the same files.

**5. Wire types from one description for each wire** (the controller's call). Today there is none that a machine can read.
Routes and frames are tables in the protocol pages; `protocol/socket-routes.json` lists methods and paths only; the client
keeps a table of 172 routes by hand (`C/http/routes.rs`), and many of their bodies are untyped there (`Raw`).

- **One file for each live wire:** `protocol/wire/10.json`, later `11.json`. With two wires alive there are two files, and a
  client picks its coder by the wire it negotiated. A file is frozen when the first app that speaks its wire ships, and
  deleted with the wire.
- **It covers first** the frames, routes, bodies and error codes a v1 phone uses. **Swift and Kotlin types and coders are
  generated from it.**
- **Rust and Go are not generated.** They are checked against test cases generated from the file: each case is decoded,
  encoded again and compared byte for byte. Where the desktop's route is `Raw`, only method, path and status are checked until
  somebody gives it a type.
- **Untyped at first:** routes v1 does not use (Bot, server administration, roles, sounds), and bodies that go to the core as
  they came (messages, handshakes, welcomes, device lists, backups). The file marks those "bytes for the core".

**6. A list of behaviours.** `clients/desktop/BEHAVIOUR-GATES.md` maps the 233 tests of the removed clients to the desktop's
own, and CI fails when a row has no test. The phones get the same table: each v1 behaviour names its scenario, its vector or
its manual check, for each platform. A feature is done on a phone when its row is filled. A row may stay empty on purpose; the
release notes then say so.

**What a wire change costs under B, step by step**

1. The protocol page, the new wire's file and the vectors change in one pull request, with new scenarios for the coming wire.
2. The core learns to read both wires and to write what the instance speaks. All clients get this from one change.
3. The server gets the new wire behind its switch, still off.
4. The desktop, Swift and Kotlin clients each add the new wire beside the old: negotiation, any new route, any new screen.
   **This is the step that is done three times.**
5. Each client passes the kit on both wires.
6. Every app is released. The first wait starts when the last one is live in every store.
7. The server's switch is a change of its own. **It is held until every client passes:** `K2` already asks for a published
   desktop that speaks the new wire; the check becomes "every product with a published release".
8. When the second wait ends, each client deletes the old wire.

### 5.4 Storage and keys

**The boundary is the one Wire uses [P]:** the platform keeps one 32-byte key for each server, and on an iPhone a 16-byte salt
beside it; Rust opens the file.

| | iOS | Android |
|---|---|---|
| Key (and salt on iOS) | Keychain, "after first unlock, this device only", in a group shared with the extension. The owner decided the first half (2026-11-05) | a Keystore key with no unlock prompt wraps the database key |
| File | the app group container, so the extension can open it | the app's private storage |
| Backup | excluded. The key would not move anyway | excluded with `dataExtractionRules`, for cloud and device transfer both |
| A copy arrives without its key | detected at open: say so, remove it, sign in again | the same |

**Two things must be right before the first install, because changing them later means moving every install:**

1. **The iPhone database's place and header.** iOS kills a suspended app that holds a lock on a file in a shared container.
   SQLite files are exempt only if iOS can recognise them, and an encrypted header hides that [S for the kill, P for Wire's
   fix]. Wire leaves the first 32 bytes readable. That is a SQLCipher setting, and dilla does not use SQLCipher. The library
   dilla uses has a matching setting for its ChaCha20 format (`plaintext_header_size`, read in the `sqlite3mc-src` 206.1.0
   source; dilla does not set it today). The first 16 bytes of the file are normally the salt, so with a readable header **the
   salt is kept outside the file, in the keychain beside the key**; losing it loses the store. The 32 bytes hold no content.
   Whether iOS then recognises the file is for M0-d to prove. **This is more than a setting:** the keying code is shared with
   the desktop and the Bot, takes a path and a key only, and reads page 1 before it opens
   (`core/dilla-core/src/native_store.rs:100-201`). The salt becomes an option that only the iPhone passes, and a test proves
   that desktop and Bot files stay as they are.
2. **The Android signing key.** Android updates an app only from the same key, and the key's fingerprint is what passkeys and
   developer verification refer to [P]. See decision 9.

**A lock for as long as the store is open** is new work. The desktop locks only opening and removing. On an iPhone two
programs share the file, and each `ClientCore` keeps loaded groups in memory (`core/dilla-core/src/client/mod.rs:60-70`), so
two open at once would each move their own copy. The iPhone's binding therefore takes a lock file at opening and gives it back
at closing. What iOS does to a suspended app that still holds it is part of M0-d.

**The store's recorded path.** The desktop records the absolute data path and treats another path as a copy, with a new
keychain entry each time (`C/store.rs:226-262`). The phones must not copy that: iOS may move an app's container. Each phone
client names its key by the server, not by the path. The desktop keeps its rule.

**Custody.** Devices stay on the browser tier, as the owner decided (2026-11-05). The secrets rest in the store, whose key is
in the platform's key store, as on the desktop (`protocol/03-identity.md`, § Custody by tier).

**The session of a waking phone** (the controller's call, to be confirmed by M0-d). The app and the notification extension
share one device session.

- *Today:* a browser-tier session dies after 12 idle hours and after 7 days in any case. A new one needs a challenge and a
  signature by the device key, two requests that already work over HTTP (`protocol/socket-routes.json`). So most first pushes
  of a morning find a dead session. Session and device key both lie in the store (`client/identity.rs:1039-1090`).
- *On a phone:* the client also keeps the session in the keychain group that app and extension share, so a wake can fetch
  before it opens the store. **The device key stays in the store.** Whoever finds the session dead takes the store's lock,
  signs, and writes the new session back. If the lock is taken, the app is running and renews it itself.
- *What the server must add:* nothing for this to work. The push address belongs to the device and outlives any session. If
  M0-d shows that the two extra requests cost too much of the wake, the server gives a device with a push address a longer
  idle time.
- *Wire:* no change in either case.

### 5.5 Background behaviour

Each client has three states: **active**, **in a call** (background allowed, connection open) and **stopped**.

| Moment | What happens |
|---|---|
| App opens | open the store; show direct messages at once; ask "what changed since"; read the removal feeds and show server channels; fetch what is new; connect the gateway |
| App opens without a connection | direct messages are readable. Server channels show a waiting state (below) |
| App goes to the background, no call | finish the current write, save cursors, disconnect, **close the store**, give back its lock |
| Background during a call | stay connected; the store stays open; the app raises its own notifications |
| A message push | the bounded read below: one group, then stop |
| After a reboot, before the first unlock | nothing is readable: a push shows "New activity" |

**"Wake, sync once, stop" is written natively, twice.** `dilla-client` has no such mode and does not get one for the phones.

- **iOS.** The notification extension has about 30 s [P] and uses an ordinary `URLSession`. The app asks for a few more
  seconds when it leaves the screen, to close cleanly. iOS also grants a refresh now and then, at its own choice; it is used
  to catch up, never relied on. Large files use a background `URLSession`, which carries on while the app sleeps [M].
- **Android.** A push runs a short job; what does not finish goes to WorkManager, Android's scheduler, which waits for a
  network and tries again. A permanent connection is not used (4.3).
- **Both** can be stopped at any step. Each step is therefore one core call, which is one database transaction
  (`client/mod.rs:1-3`): it happened or it did not.

**What the server must provide.** Today a phone could not do this over HTTP at all: since wire 6, reading messages, handshakes
and welcomes exists **only as requests on the gateway connection** (`protocol/09-http-api.md`, § Socket requests;
`protocol/socket-routes.json`). A background `URLSession` cannot hold such a connection [M], and opening one for each push
costs a full greeting and can make a person who is away look idle in place of offline
(`internal/gateway/presence.go:100-128`). So the server offers these over HTTP too (section 6, change 3), with the same
handlers and rules. **None needs a new wire:**

| Read | Why a phone needs it |
|---|---|
| **"What changed since":** groups with something newer than the device's place, and waiting welcomes | new. Without it a wake asks at least three questions for each group, about 150 for 50 groups (inferred, not measured) |
| Messages, handshakes and welcomes of named groups; saving the place | the content |
| The feed of moderators' removals (`GET /v1/groups/{group}/moderation/removals`) | the rule below. The moderators' device lists it is checked against are on HTTP already |
| `heal-state` | tells whether the server was restored from a backup; asked before each group's catch-up (`C/sync/mod.rs:1194`) |
| The index of synced settings (`GET /v1/backups/index`) | a mute made on the desktop reaches a sleeping phone only this way. The chunks themselves are on HTTP already |

**What a phone must read before it shows or announces a message.** The owner's standing decision for the desktop is "privacy
first": no stored message of a server channel is shown until that channel's feed of moderators' removals has been read, so
that a removed message never comes back. **The rule carries over to phones as an existing decision, which the owner may change
(decision 17).** What it costs a phone:

- after a cold start without a connection, server channels show a waiting state and no messages. Phones start cold many times
  a day, often in a lift or a tunnel. Direct messages are not affected;
- a push may announce a channel message only after the phone has read that channel's feed, one more request in each wake.

**The 90-day rule.** A device not seen for 90 days is removed from its groups. "Seen" means a gateway connection, and a wake
makes none. **The controller's call:** the changed-since call counts as being seen. A phone in a drawer that gets no push is
still removed, as a desktop is, and rejoins when opened. After 30 days the messages it missed are gone from delivery; the
encrypted backup has them, if one of the person's devices keeps it.

### 5.6 Notifications, end to end

**The owner decided (2026-11-05):** a notification says who and where ("Alice in #general", "Alice is calling"), never the
message. Mutes are applied on the phone, and the server never learns them.

**The path of one message**

1. Someone posts. The home server sees a class-0 upload in a channel. Edits, reactions and deletes send no push.
2. It picks the devices: those of people who may read the channel, that have registered for push and have no open connection,
   **unless the person is at another device or on Do Not Disturb** (below). For each it builds a small record (kind, channel,
   server unless it is a direct message, sender, position), pads it to a fixed size and encrypts it to that device's push key.
3. It posts the result as a Web Push: to the relay for an iPhone, to Google or a UnifiedPush address for Android.
4. The phone decrypts it. **One function in each client** turns it into text, using a small sealed name-and-settings file that
   the app keeps up to date. Both functions pass the same `notify.json` (5.3). That gives "who and where" without opening the
   message store.
5. A direct message that is not muted: that text is shown. A server channel set to "everything": the same, once the phone has
   read the channel's removal feed (5.5). A muted one: nothing, where the phone is allowed to hide it.
6. **If the channel notifies for mentions only, the push alone cannot decide.** The server cannot know who is mentioned. The
   phone has to read the message, and the removal feed first (5.5).

**Point 6 is the hard part of this design, because "mentions only" is the default for every channel.** November treated it as
"all" until the app was opened (`S2:20`). With today's defaults that would buzz for every message in every channel. So:

- **Android** reads the message in the app's own process, where no second program touches the store.
- **iPhone:** the extension takes the store's lock (5.4), brings that one group up to date and closes. Element X and Signal
  both read messages in their extension [P]. The research found **no** published design for sharing MLS state between an app
  and its extension. Reading a message uses up a key, so two copies of the state that both move on lose messages [I].
- **The safety rule:** only one program has the store open at any time. The app closes it when it leaves the screen. If the
  extension cannot get the lock, the memory or the time, it does not touch the store. A direct message then shows the text of
  step 4, a channel message "New message" without names. The extension may be called twice at once in one process [P], so
  reads queue. When the app returns it reads everything again from the file and trusts nothing it held in memory.
- **If M0-d shows this cannot be done safely,** iPhones get pushes for direct messages and calls only.

**An iPhone may hide a notification only with Apple's permission** (the filtering entitlement). Waits of four weeks or more
are reported [S]. The owner asks for it at the start of M0. Until then nothing that reaches the phone can be hidden, and the
server cannot help, because it knows neither mutes nor blocks. This touches three things:

- *a muted direct message, or a message from a blocked person:* decision 7 says what is shown;
- *channels:* most are set to mentions only, so nearly every push would have to be hidden. **Until the permission is granted,
  an iPhone registers for direct messages and calls only** (the controller's call). An @mention then does not reach a sleeping
  iPhone. Every iPhone does the same, so the server learns nothing about the person's mutes;
- *November's answer "iOS shows muted pushes too"* is replaced by decision 7.

**What each party sees**

| | Home server | Relay (iPhone) | Apple or Google | The phone |
|---|---|---|---|---|
| Who sent it, and where | yes, as today | no | no | yes |
| Message text | no | no | no | only inside the encrypted store |
| Device token | no: a sealed form (5.7). For Android, the push address | yes | yes | yes |
| Which home server | itself | yes: its key and network address | Android: yes. iPhone: only the relay | yes |
| Time, and how often | yes | yes | yes | yes |
| Call or message | yes | yes: Apple's two push types differ | yes | yes |
| Mutes, blocks and mention settings | no (unless decision 7 is (b)) | no | no | yes |

**Not promised in v1:** removing a notification because it was read on another device. It is cleared when the app opens.

**A push while another device is active is not sent, rather than sent late** (the controller's call). Sent late, it would buzz
for things already read: the server cannot know what was read, because read markers are sealed. The cost: if the person walks
away within those minutes, the phone stays silent about what came in, and shows it when opened. The server has what it needs
today:

- *A device is active* when it is connected and has reported input in the last 10 minutes (`internal/gateway/presence.go:43`,
  `:109-126`). The server keeps this for each device, so it holds also for someone who has chosen Idle or Invisible.
- *The states others see* are Offline, Online, Idle and **Do Not Disturb**. The choices are Online, Idle, Do Not Disturb and
  Invisible, one for the whole account (`protocol/02:508`, `protocol/09:159`).
- *Do Not Disturb:* the desktop shows no notification and plays no ring sound, but an open window still shows the call banner
  (`C/features/notify.rs:412`, `:1219`; `D/screens/ring/effects.rs:107-116`; `docs/user/getting-started.md:1097`). Phones
  follow: **no push is sent**, calls included, so a closed phone shows nothing; an open app shows the banner without sound.
- *Rings* otherwise always go out, whichever device is active. The other choices do not hold a push back.

### 5.7 The relay

`cmd/dilla-push`, a small Go service. It takes a Web Push from a home server and hands it to Apple.

- **It keeps no user table.** The phone seals its Apple token, together with the home server's public key and the push kind,
  to the relay's own public key. That sealed text is the push address the home server receives. The relay opens it, checks
  that the sender is the server it was made for, forwards, and forgets. A stolen address is useless to another server, and the
  home server never learns the token. Zulip's relay gives home servers the same protection [P]; this shape is ours.
- **It has two outlets:** messages and calls. Message pushes carry a fixed visible text ("New activity"), because that is what
  shows when the extension cannot run.
- **It limits** by home server and by device, keeps those counters in memory, and answers "gone" when Apple says a token is
  dead, so that the home server deletes the registration.
- **It logs** counts, status codes and times. No tokens, addresses, server keys or payloads.
- **Where it runs.** On the owner's own hardware, as in the November design. If it is down, iPhones get no pushes from any
  server, and the apps still work when opened. Its address is an option in the server's settings and off until set.

### 5.8 Calls, end to end

**Which calls ring** (recommended; it is also today's rule): direct-message calls only. Joining a voice channel rings nobody.
On an iPhone it cannot even be announced by a VoIP push (constraint 2).

**The parts, with option (b) of 4.2**

| Part | Rust | iOS (Swift) | Android (Kotlin) |
|---|---|---|---|
| Signalling: call, token, TURN addresses (relays for networks that block direct traffic), who is in the channel | the call group and its keys, in the core | the client library | the client library |
| Room, frame cipher, codecs, jitter | `dilla-media` behind `dilla-calls-ffi`, reached through `/rtc` as today | – | – |
| Microphone and speaker | mixing, noise suppression, levels; shares a buffer with the audio engine, or LiveKit's platform audio (M0-c decides) | audio engine with the system's echo cancellation | `AudioRecord` and `AudioTrack` on urgent threads |
| Routes and interruptions | – | `AVAudioSession` | Core-Telecom |
| Ringing | – | CallKit, the system's own call screen | Core-Telecom and a full-screen notification |
| Staying alive | – | background mode `audio`; CallKit during a direct call | a foreground service of type microphone, plus phone call for a direct call |
| Video from others | decrypts and decodes | draws the native buffer | draws the native buffer |

What the desktop does between signalling and media (`D/screens/voice/session.rs`) is written again in each client. With option
(a), the second row and most of the third come from LiveKit's SDK, and Rust keeps only the call group and its keys.

`dilla-media` must first build without its desktop parts: `M/sources/desktop.rs` is compiled for everything but macOS and uses
a desktop capturer that phones do not have (inferred). The desktop's code changes only behind build switches.

**A ring that reaches a sleeping iPhone** (spike M0-f). A VoIP push starts the app. Swift must report the call at once, so the
name comes from the sealed name file, through the same function as 5.6. Then the client connects and asks whether the ring
still stands. Rings are never repeated today, so the server must send an open ring to a device that connects during it
(section 6). Answered elsewhere, declined or over: the call screen is taken away. With no connection it stops by itself at 30
s.

**A blocked caller.** Blocks live on the person's devices, and the server does not know them. Each VoIP push must still show a
call. The app reports it and ends it in the same moment, which may flash or sound. M4 checks this on a real phone. If it is
not acceptable, Apple documents another route: an ordinary push that the extension turns into a call, or not. It needs the
same entitlement as 5.6 [P].

**The phone's call list.** CallKit writes calls to the phone's recents unless told not to. Decision 11.

**Voice channels on an iPhone** use a plain audio session, not CallKit (the controller's call). November's spike held a locked
phone's microphone open for 388 s this way, in a web view, with both the `audio` and `voip` modes set. `audio` alone is
unproven (`docs/spikes/2026-11-mobile-webview.md:114`), so M0-c tests it.

**The app is killed.** The call ends for that person, as when a desktop crashes. A new ring starts the app again.

**Silence.** The server moves silent devices out of voice channels, except those that report themselves exempt, a form kept
for phones (`internal/api/afk.go:638-716`). The desktop never sends it; the phone apps do. The design flows say the same: "a
phone is never cut for inactivity" (`docs/design/flows/14-layout-grammar-and-afk.md:16`).

**A limit outside the app.** Servers behind the documented Pangolin set-up have TURN off (`docs/deploy/README.md:682`). A
phone on a mobile network that blocks UDP cannot call there. The app must say so plainly, and the operator guide should name
it before phones arrive.

### 5.9 Sign-in and adding a device

1. The person types the server's address or opens an invite link. An invite works for a new account and for one that exists.
   **Creating an account** on the phone follows the desktop's order (`C/features/signup.rs`, about 1,600 lines): name and
   password, the recovery key shown once, the second factor, its backup codes, and then the invite's server. The core makes
   the keys (`client/identity.rs:745-977`).
2. Password, or the sign-in sheet (4.4). Then the second factor: the code can be filled in by the phone; a passkey opens the
   sheet.
3. The recovery key: 52 characters (there is no word form: `core/dilla-core/src/identity/recovery.rs:4-5`). The phone
   may paste it, take it from a password manager, or read it from paper with the system's text scanner. The app never
   offers to copy or keep it (`protocol/03-identity.md`, § Recovery).
4. The app asks for notifications when the first conversation is open, not before.

**The sheet's way back.** Today the page ends with "Return to your Dilla desktop app", and the app asks the server for the
result every second for up to two minutes (`C/features/browser_auth.rs`). Whether a phone keeps asking while the sheet is in
front is unproven. **The controller's call:** the page gets a phone wording and ends by opening a fixed `dilla://` address
that carries no secret and only brings the app forward. The result still travels the way it does today.

**A server without a publicly trusted certificate** cannot use the sheet on an iPhone, so no passkeys there [P]. Password and
code still work, for a certificate the phone itself has been told to trust.

**QR pairing ("add this device from my desktop") is a follow-up, and smaller help than it sounds.** The core has the types
(`core/dilla-core/src/identity/pairing.rs`); no app has the flow. As specified it still needs the recovery key, typed on the
desktop, because no device keeps the key that admits another; and the **new** device shows the code while the old one scans
it, which is backwards for a phone (`protocol/03-identity.md`, § Pairing). Changing either is a protocol and security decision
(decision 15).

### 5.10 Search, files and link previews

- **Search** is the core's index on the device; the words never leave it. A phone's index covers what the phone holds.
- **Files:** the 25 MB limit stays. Photos are sent through the system's picker, which needs no permission to the library.
- **Photo metadata.** Phone photos often carry the place they were taken. Avatars are stored without metadata
  (`C/features/avatars/image.rs:1110`); no such step was found for attachments. **The controller's call:** each phone client
  removes it before sending, from its first build, and the desktop gets the same as a change of its own.
- **Link previews** keep the rule of 2026-12-16: the sender fetches, off by default. On a phone, that fetch shows the phone's
  network address to the site.
- **Downloads** go to the app's own space, and to Photos or Files only when the person says so.

### 5.11 Accessibility and languages

- System text sizes, VoiceOver and TalkBack names, reduced motion and high contrast from the first screen. The desktop's bar
  is WCAG 2.2 AA; the phone's is the same, with 44 pt (iOS) and 48 dp (Android) targets.
- **Strings:** about 45 files in `clients/desktop/strings/` generate a Rust table only (`scripts/gen-gpui-strings.mjs`). The
  generator learns to write an Apple string catalogue and an Android resource file too. One source, three outputs. English
  only at first. **Design tokens** (`clients/desktop/design/tokens.ts`) get Swift and Kotlin outputs the same way.

### 5.12 Screens come from Claude Design

This page designs no screens. **No phone screen is built before its prototype returns.** The brief for the designer is
`docs/design/mobile-handoff/README.md`, and it lists every screen and state. The owner takes it to Claude Design as soon as
this page is approved, during M0 and M1. **What this page settles and the brief must say:**

- creating an account on the phone, and joining by an invite link, are in v1;
- creating a server on the phone is not in v1 (its C4 leaves it open): no "New server" there;
- sharing into dilla from another app (its E4) is the first follow-up: draw it last, if at all;
- deleting the account opens the server's page until M6; the in-app flow is drawn for M6;
- what an iPhone shows for a push it may not hide ("New message", decision 7). It can come from a blocked person too, so the
  block screen must not promise silence there. A mention may not reach a closed iPhone;
- the waiting state of server channels is the rule, not an option, unless decision 17 changes it;
- on Do Not Disturb a closed phone shows no call; an open app shows the call banner without sound.

## 6. Server, protocol and wire changes

**None of the first nine needs a new wire.** Each is added beside what exists. `GET /v1/instance` tells the app whether the
server has it. An app on an older server works without that part.

| # | Change | Wire | What an older desktop sees |
|---|---|---|---|
| 1 | `PUT` and `DELETE /v1/devices/{id}/push`: up to two push addresses for a device (messages, calls), its push key and a scope (all, or direct messages and calls). Deleted when the device is revoked or the account is deleted | none | nothing |
| 2 | The Web Push sender: a queue, the encryption, the server's own signing key, retries, "gone" handling | none | nothing |
| 3 | Reads over HTTP beside the gateway requests (5.5): "what changed since" (new); messages, handshakes, welcomes and the cursor; the removal feed; `heal-state`; the synced-settings index. The first counts as being seen | none: the same answers by a second way in. `protocol/09` and `socket-routes.json` say so | nothing; it may use the first and reconnect with fewer requests |
| 4 | An open ring is sent to a device that connects during it (the existing op 53) | none; a behaviour change, written in `protocol/07` | a desktop that reconnects mid-ring now rings |
| 5 | The `/desktop-auth` page: phone wording and the way back | none | the same page as today |
| 6 | A page for deleting an account. The server has the call, as a gateway request only and only for a session made in the last 300 s (`internal/config/defaults.go:91`), so the page signs the person in afresh. **There is no such page today** | none | nothing |
| 7 | **The other half of account deletion.** Today the account is disabled and its sessions end, but it stays in its encrypted groups, and the password, code and passkey rows stay on disk (`internal/api/accounts.go:370-392`; `protocol/09-http-api.md:266-271`). Needed before a public store (M6). What happens to a server the person owns is not settled | none expected | members see the account leave |
| 8 | Reports: the server has them. A place to read and close them is needed before a public store (M6). They are read on the desktop by the host's administrators, the only ones the server lets in (`internal/api/reports.go:365`), not on the phone. Where exactly is open question 5 of `docs/design/moderation-handoff/README.md`, not settled here | none | the new screen, once updated |
| 9 | Later: the file that allows native Android passkeys, and accepting Android's origin | none | nothing |
| 10 | **Only if calls take option (a) of 4.2:** a new media version, for every client and the Bot | **yes** | cannot join calls until updated |

**Change 2 makes the server connect to an address that a user supplies.** It must refuse addresses inside the server's own
network, allow only HTTPS, follow no redirect, and bound size and time.

**How a wire change reaches phones:** 5.3 and decision 1. "Update dilla" appears only when nothing in the server's list of
wires fits.

## 7. Repository, CI and releases

### 7.1 CI

Today `clients/ios/**` and `clients/android/**` match no rule, and an unknown path turns every area on
(`scripts/ci-areas.mjs:40-41`, `:279-283`). Every Swift edit would run all server and desktop CI. **The new area is therefore
the first change in M1, before the first Swift file.**

| A change in | Runs |
|---|---|
| `clients/ios/**` | the iOS jobs only: the Swift package and the kit on Linux; the app's build and screen snapshots on a Mac |
| `clients/android/**` | the Android job only, with the kit, on Linux |
| `clients/phone-core/**` | both, with the generated Swift and Kotlin compiled |
| `protocol/vectors/**`, `protocol/wire/**`, the kit's scenarios | every client's rule tests and the kit, on Linux, with the lag file read (5.3) |
| `core/**` | server, desktop, and both phone clients' kit on Linux. The Mac waits for the nightly |
| `clients/desktop/dilla-media/**` | the desktop jobs as today. The phones' calls wait for the nightly |
| `internal/**`, `cmd/**` | as today; the phones' released libraries are checked nightly and before a server release |
| `cmd/dilla-push/**` | the relay's tests, on Linux |

- **One workflow, `mobile.yml`,** with one required check, `mobile-ok`, and the three tiers the desktop has (pull request,
  nightly, release).
- **Linux does most of it:** the Rust build for Android, the Kotlin build, both clients against the kit, and an emulator,
  which works on GitHub's Linux runners [P]. **The Mac** builds the iOS app in a pull request that touches it, and runs the
  kit and a simulator nightly and at release only, as the owner decided for the kit (`K1:282`).
- **Cost.** The list price of a Mac minute is about ten times a Linux minute [P]. The repository is public, where standard
  runners are free [M]. What is short is the number of Macs, which desktop signing needs too. So: one iOS job on a Mac at a
  time.
- **`Cargo.lock`.** A lock change counts as desktop-only when only crates under `clients/desktop` reach it (`:35-38`). The new
  folders must be taught to that rule, or each desktop dependency bump starts the server's CI.
- **`deny.toml`** checks licences and advisories for desktop targets only (`:1-4`). The phone targets are added.
- The checklist for adding a phone lane is the list of nine CI files the last one touched when it was removed
  (`docs/superpowers/plans/2026-11-26-remove-capacitor-mobile.md:33-39`).

### 7.2 Releases

- **One product, one tag:** `mobile-v<version>` for both apps, with notes in `docs/releases/mobile/` (the controller's call).
  They pass the same scenarios, so one number says what they can do. A wave that only iOS has is released with the iPhone app
  alone, and the notes say so. If one store refuses a version, the other goes on, and the fix is the next number. Nothing uses
  that prefix today. The tag ruleset must be made to cover it.
- **Own pace** (recommended, decision 10): not in lockstep with the server. The notes say `Wire: 10, 11`, as `K2` proposes.
- **Signing follows the desktop's two steps.** "mobile release" runs from the tag, has no secret, builds the unsigned Android
  package and leaves a draft. "mobile sign" is `main`'s copy. It checks the tag, the tree's green run and the draft. Then it
  signs the APK, attaches it and publishes, and builds, signs and uploads the iPhone app on a Mac. Only that workflow may
  enter the environment that holds the Apple key and the Android key, and that environment admits `main` only.
- **Before M5, builds reach the owner's iPhone from the owner's own Mac** (the controller's call): Xcode signs a development
  build there with the owner's own Apple account. No signing key enters CI, and nothing signed this way is given to others, so
  the standing rule on release keys holds. App groups, push and the extension need the paid membership for this [M]. Such
  builds get their pushes from Apple's test service, so the relay needs a setting for it [M]. TestFlight starts with M5.
- **The APK is in the draft before it is published.** A release cannot be completed afterwards; `mobile2` shipped without its
  APK for this reason.
- **Version codes.** Android refuses a lower number than the one installed. The old formula depended on the workflow's run
  count, which starts again when a workflow is added anew. The new number comes from the version, above the old range.
- **TestFlight builds expire after 90 days.** A build at least every 60 days is part of the release routine (the controller's
  call), or friends are locked out by the calendar.
- **Downloads and feeds.** `/download/android` leads to the APK, `/download/ios` to the TestFlight or store page
  (`internal/desktopdownload/download.go:50-101`). `releases.json` gains the kind `mobile`. Servers skip kinds they do not
  know (`internal/releasefeed/feed.go:214-217`). Phone releases then take some of its 20 places.
- **Android updates.** The owner decided (2026-11-05) that the app offers a new APK and installs it after checking the pinned
  key. It was never built. It stays for the APK build, and is left out of a Google Play build, where it is likely not allowed
  [I].

## 8. Testing

| What | Where | Proves |
|---|---|---|
| The core's own tests and vectors | Linux, as today | MLS, the store, message state: once, for all clients |
| **The conformance kit against each client's library** | Linux, in every pull request that touches that client or anything below it; the Mac nightly and at release | that this client syncs, sends, recovers and is refused as the pages say |
| The kit against the current and the previous server | the same jobs | the app works with servers people run |
| **The released phone apps' libraries against this commit's server** | nightly, and before a server release | a server change does not break an app people have |
| Vectors for the rules of 5.3 | unit tests of each client, the desktop included | the same answer in three languages |
| Each client's own unit tests: retries, timers, state, closing in mid-work | each platform | what a scenario cannot reach |
| Five core scenarios through the real app library | Android emulator on pull requests; iOS simulator nightly and at release | the generated glue, memory and errors on the phone's processor |
| Screens: snapshots, main paths, accessibility | each platform; the paths nightly | the approved design works by touch and by screen reader |
| Push: relay input is always ciphertext, no log line holds an id, an edit sends no push, a muted channel shows nothing | Go tests; `notify.json` for the phones | the anti-goals |
| App and extension on one store, stopped at every step | Rust tests with two processes, then a device | that no message is lost |

The desktop's 310 host tests cover the desktop only. The kit must grow until it covers the same recoveries, and the honest
measure is the list of behaviours (5.3), not the number of scenarios.

**The test server.** An emulator cannot start `cmd/dilla-testhost`; it runs on the build machine and the device gets its
address. It must also be built for the Mac, for the nightly run. The removed Android smoke test shows how
(`packages/mobile/e2e/android-smoke.mjs` at `efd94e91^`).

**Only a real phone can prove:** the extension's memory limit, VoIP pushes, a call on a locked phone, Bluetooth and speaker
routes, a cellular call interrupting ours, battery, start time, and delivery while the phone sleeps. **The owner has an iPhone
and a Mac. There is no Android phone** (2026-11-05); a friend's does the final check. Under B there is a whole Android client
that nobody on the project uses daily. A cheap used Android phone would do more than any test above.

## 9. Privacy and threat model of the new parts

| Part | What could go wrong | Answer |
|---|---|---|
| Relay | it is run by someone other than the person's server owner, and sees tokens, times, server addresses, and call or message | no content, no table, no log of any of it; published source; a privacy page; it can be left off |
| Relay, broken into | it can send "New activity" and fake rings to tokens it sees from then on. It cannot forge a sender's name, which needs the phone's push key | the phone shows only a generic text for anything it cannot open; the Apple key can be replaced |
| Home server | already sees who posts where. New: that a device is a phone, when it is asleep, a coarse scope | stated in the user guide |
| Apple and Google | time and frequency for each device | padding hides size. Timing cannot be hidden without sending decoys, which is not planned |
| Notification extension | holds the store's key; a crash could damage state | one program at a time, one transaction, never on low memory |
| Lock screen | names are readable by anyone near the phone | the system's own setting for hiding previews, and an app setting for the generic text |
| Call list | the system stores who called and when, and may sync it | off (decision 11) |
| Backups | a copy of the store in someone's cloud | excluded on both, and useless without its key |
| Screenshots and the app switcher | the switcher keeps a picture of the last screen | the app covers itself when it leaves the screen. Screenshots are not blocked, except on the recovery-key screen where the platform allows it |
| Lost phone | the key is usable after the first unlock, without asking again. That is what lets a locked phone ring | revoke the device from another one: its push address dies and it is removed from groups. What it already holds is protected by the phone's lock only. An app lock is a follow-up |
| Clipboard | a pasted recovery key stays there | the app clears it after use where the platform allows |
| Crash reports | can carry memory | none are sent by us. TestFlight's own reports go to the owner; no secret may be in a crash message |
| Three clients | the rules on what is never logged, shown or sent are written three times | log lines take a code from a fixed list in each client; a test in each looks for ids and text; reviews compare the clients |

The security review of the push boundary starts from this table. It is a gate in M3.

## 10. Waves

**iOS leads, Android follows one wave behind** (recommended, decision 13). The Kotlin client is a port of a Swift wave that
has passed its scenarios, checked by the same scenarios, vectors and list of behaviours. It is not a translation line by line:
the pages and the scenarios are what it is written from, and a place where they do not suffice is a fault to fix there. While
Android takes wave N, iOS takes wave N+1.

**Android friends therefore wait about one wave longer,** and iPhones come first. No wave starts a screen without its design.

### M0. Spikes (throwaway code in `experiments/`; every limit below is the controller's call)

**M0 has no server work.** Everything runs against today's Go test host, over the gateway as it is. The new HTTP reads, the
JSON driver and the kit's scenarios are M1. "The iPhone" is the owner's.

| Spike | Set-up | Go | No-go means |
|---|---|---|---|
| **a. The core on phones** | `dilla-core` behind a small UniFFI crate, on the iPhone and an Android emulator; a store with 50 groups and 100,000 messages, 10,000 of them in one channel | the store opens in under 1 s; any page of 50 messages is read in under 100 ms on the iPhone; a group is created and joined on both | replace the crate at fault, or use a plain C interface. If the core cannot run on phones, B falls |
| **b. A client in small** | Swift, then Kotlin: sign in, list servers, read and send in one channel, over the gateway. The Swift package is built and run on Linux too | a hand-run check passes on each platform: sign in; a message goes both ways with a desktop; after ten minutes offline nothing is missing or double. The same check passes with Swift on Linux. **It reports lines written, days taken, and what share of the v1 list that is** | *Size:* if the projection for v1 is **above 35,000 lines for each phone before screens**, decision 3 goes back to the owner with the numbers. *Swift on Linux fails:* the owner is asked again about the kit on a Mac |
| **c. Calls, option (b)** | `dilla-media` with our cipher between the iPhone and a desktop; then an Android phone (an emulator says little about sound) | 30 minutes of two-way sound, locked, with no frame refused; a third person joins and leaves in between (the keys change); Wi-Fi to mobile and back within 10 s; the desktop's shared screen seen; no heat warning; under 200 MB. **Output: the shape of `dilla-calls-ffi`** (5.2) | the fallback (a) gets its own spike: one call with LiveKit's SDK and our keys, against a desktop on a test branch. Then decision 14 |
| **d. Notifications on the iPhone** | the extension, with test pushes. The store of spike a, with 200 members in the test channel and 20 membership changes waiting before the mention; an expired session to renew first; the removal feed read too; the readable header and the lock of 5.4; the app opens and closes at random. The read goes over the gateway, which is slower than M1's HTTP reads will be | the text for a direct message always shows; the mention is found within 10 s; memory stays under 16 MB (the lower of the two reported limits); no message lost in 1,000 rounds; no kill by iOS | iPhones get pushes for direct messages and calls only |
| **e. Android push** | Web Push from a plain sender to a phone left still in deep sleep. **The common case:** 100 pushes over three hours to a channel set to mentions only, of which the app shows 5 | 95 of 100 arrive within 60 s, and the last 20 as fast as the first 20; one push for a call may start a call service | try again with channel pushes at normal priority (they may come late) and only direct messages and calls at high. If that fails too, option B of 4.3 |
| **f. A ring wakes a locked iPhone.** After c | the app killed, the phone locked; a VoIP push; the app shows the call, opens the store, renews the session, joins the call group and starts sound when CallKit allows it | in 20 tries of 20 the call shows at once and sound goes both ways within 8 s of answering, inside the 30 s a ring lasts | direct calls ring on an iPhone only while the app is open. Then decision 14 |

**A warning from the research for spike e.** Google lowers the priority of high-priority messages that show nothing to the
person, and its new interface, still a preview, lets an app hide at most 25 % [P]. With "mentions only" as the default, nearly
all channel pushes show nothing.

**Not testable in M0:** hiding a notification, until Apple grants the permission. **Test pushes** are sent to Apple by a small
script on the owner's Mac, without a relay. The push key stays there; it signs no release. **Order:** a, then b and d; c, then
f; e at any time. Spike e and the last part of c need a borrowed Android phone. **From the owner at the start:** ask Apple for
the filtering permission; look for the old Android key; create the Apple push key.

- **The owner can try:** a bare test app that talks to a desktop. **Server and wire:** nothing.

### M1. Foundations, in three parts

**M1a. The base**

- **Delivers:** the `mobile` CI area; the text binding, with the salt and the lock (5.4); a core call that hands out what a
  report needs (section 1); pages `02` and `09` brought to wire 10; the client-behaviour page; `protocol/wire/10.json` with
  its generator; the first vectors (formatting, links, tokens, notifications); the kit's first slice with the JSON driver, 20
  scenarios and the lag file; the HTTP reads and the open ring; string and token outputs for both platforms.
- **Needs:** M0-a, b and d. The desktop is touched only by tests that read the new vectors.
- **The owner can try:** nothing new on a phone. The kit's report shows the desktop passing.
- **Server and wire:** changes 3 and 4 of section 6. No new wire.
- **Done when:** the desktop passes the first slice through the JSON driver, so the path the phones will take is proven by a
  client that is known to work, and a desktop store made before the change opens after it.

**M1b. The whole kit**

- **Delivers:** the recovery scenarios of 5.3; the test host's switch that drops or delays a chosen answer; the kit published
  with each server release, `conformance.lock`, and the run against the previous server (`K2`, migration step 3).
- **Needs:** M1a, and one server release to publish the first kit. Until a second one, the previous server is built from its
  tag, as `K2` says.
- **The owner can try:** nothing. **Server and wire:** a new file on each server release. No new wire.
- **Done when:** the desktop passes every recovery scenario 20 nights in a row, and a run against the previous release is
  green.

**M1c. The two-wire rule** (if decision 1 is (a))

- **Delivers:** the active wire as a switch in the server; a core that reads two wires and writes the active one; two wires in
  the desktop; the release gates and `protocol/07` rewritten (`K2:160-186`, migration step 4).
- **Needs:** decision 1 only. It touches the shipping desktop and no phone code, so it can run beside M0. It must be finished
  before any work on wire 11, and before M5a.
- **The owner can try:** a desktop that keeps working while a test server moves from one wire to the next.
- **Server and wire:** the switch, off. Wire 10 stays the active one.
- **Done when:** with a made-up wire 11 on the test host, one desktop build passes the kit on both wires, stays in a
  conversation with an older build on wire 10, and carries on by itself when the host moves.

### M2. The text app

- **This is the largest wave by far:** 25,000 to 35,000 lines for each platform before screens (estimate, 4.1). It is done in
  three steps, each with its scenarios green before the next starts:
  1. *Store and account:* open, close, lock; sign-in, sign-up, adding the phone, renewing the session.
  2. *Sync and sending:* gateway, catch-up, joining, repair, removal feeds, retries. The recovery scenarios belong here.
  3. *The rest and the screens:* channels, direct messages, threads, search, files, profiles, activity, block, report,
     invites.
- **Needs:** M1a before step 1, M1b before step 2 is done, the prototype from Claude Design before step 3.
- **The owner can try:** the app on their own iPhone against their own server, installed from their own Mac (7.2). Android on
  an emulator, a wave later.
- **Server and wire:** change 5.
- **What the finished screens ask of step 1** (each with a test):
  - *Clipboard:* the setup key and the backup codes are copied with the system's mark for something sensitive
    (`ClipDescription.EXTRA_IS_SENSITIVE`; on the iPhone a local item that expires). The recovery key is never copied.
  - *Order:* the account is made by "I saved it", never before. No refusal ends the key by itself, not even that of the first request: the
    name may be taken, and the invite used up, by this account. The engine asks about this very account before it hands on a refusal
    (`Signup::submit`), and `Signup::held()` after every answer says whether an account may be there. That alone decides. A negative
    `prove` is no proof: an earlier request may still arrive, and then the engine keeps the doubt. The key is over (`keyIsVoid`, and the
    next try makes a new one) only when nothing is in doubt, or by the person's choice after a question that says what is lost. What the
    instance refused is shown then, with the name or the invite. The calls and their answers are in rule 15a of the iPhone's plan for task 7.
  - *A lost answer:* the account may be there although no answer came. The core writes a mark that lasts before it sends the
    request, keeps the keys until the instance has answered for certain, and finds out: by signing in with the same name and
    password, or by a request that the instance knows as the same one. Tests: the request
    arrives and the answer is lost, once with an ended app and once without. The desktop's core drops the keys here (`resume`
    answers `Fresh`) and needs the same repair.
  - *What is lost, and what is a refusal:* `Lost` is every answer that is not the instance's own word: none, half of one, a 5xx (also with
    a code), a proxy's page, or something that cannot be read, also where the status says that all went well. `Refused` is only a refusal that
    the instance itself gives in its own form: a 4xx with its error code, other than 429. In doubt it is `Lost`: taken for a refusal, it
    would call a key void whose account may exist. `NotSent` is only for a request of which certainly nothing left the phone.
    - The engine decides it (`refusal` with `creating` in `dilla-client/src/features/signup.rs`), for the desktop and for the phones. No screen
      reads a status or a code. A code is shown only if it is on our own list, `clients/phone-core/cases/codes.json`.
    - The same line holds for the backup code and for adding the phone: whatever is lost there begins `mayHaveArrived`.
  - *"The account may exist"* (`mayExist`) is a fact of its own, apart from the last failure. It begins when an answer is lost, in the sense above.
    Only the instance ends it, with one of two answers about that very account: it was made, or it was not made and no
    earlier request can still arrive. Nothing else does: not a connection that drops on the next try, not too many tries or the end of
    their clock, and no refusal of a repeated request. "Username taken" may be the person's own account, and an invite may be
    used up by it. While it holds, the page of the key says that Dilla does not know yet, together with what went wrong last; the
    key stays in sight and the tick stays as it is; and nothing says that no account was made or that the key is to be thrown away
    (`keyIsVoid`, `noAccount`). "Forget this device" on that page is the way out, with the question that Start has. Both phones have one
    function that decides this from the answer (`after` in `JoinModel.kt`), and one table of its cases, `clients/phone-core/cases/after-key.json`.
  - *No second account meanwhile:* while the account may exist, none can be begun on that instance. On Start an invite
    that leads there can be typed and pasted, and then the field says why, and Connect is off. An invite link from outside opens Start with
    the invite filled in, not Join. On Join an invite changed to one that leads there is refused in the same words, with
    signing in and another instance as the ways on. The sign-in page of that instance does not offer to create an account. Open stay: signing in on that
    instance, everything on other instances, asking again, and "Forget this device".
  - *"Forget this device"* on Start is the way out for a person whose instance is gone for good. It asks first: "Forget this sign-up?"
    "Dilla does not know whether your account was made. If it was, only this phone can finish it. If you
    forget it here, nobody can sign in to that account, and its name may stay taken." "Keep" is the main button, "Forget" the destructive one.
    - Why: the request for the account carries no recovery data. The sealed root and the device list go up only after the answer, so until
      then the recovery key opens nothing, and signing in ends at "no recovery data". No screen may promise otherwise.
    - It can fail, and then the question stays with what went wrong and "Try again": nothing says that anything is forgotten which is still there.
      On the page of the second factor it is another act: the device is signed out at the instance, then the store is deleted.
    - After "Forget" the engine drops the keys and the mark, and from then on it knows nothing: `unfinished` is null, now and at every
      next start, and **never `noAccount`**, as the account may exist. An answer that arrives after that changes nothing.
    - The other way round: the answer may arrive while the question is open. Then the question goes, and `ForgetSignUp` does nothing.
  - *Signing in where an account may exist* stays open. Requirements of the engine:
    - The same name (compared as the instance compares names), and the instance accepts the sign-in: that is the certain answer "made" **only
      if the account has the device or the keys of this sign-up**. The engine asks that with the device's own key, as the desktop does from
      alpha.51 on (`Signup::prove` in `dilla-client`). Then the sign-up is finished with the keys that were kept and goes on at the
      second factor, and no device is added. If the account has other keys, somebody had it before: the sign-in goes on as any other, and the
      sign-up stays as it is, with its keys. If the instance does not say, the sign-up stays too, and nothing is finished.
    - Another name: the sign-up stays with its keys, and that sign-in goes on beside it. Before it goes on the person is told once, with the
      sentence of Start's unknown page (`SignInProblem.AccountMayExist`), and "Continue" goes on. With a passkey or a provider the
      name is known only once the instance has answered, so there it is told then. After that sign-in the person is on Home,
      and no page there tells of the kept sign-up: it is seen again on Start.
    - A refused sign-in says nothing about the sign-up, whatever the name.
    - What stands in the way today: the core refuses it. `enrol_begin` (`core/dilla-core/src/client/identity.rs`) answers
      "a signup is pending" with `E_CORE_STATE` for every name, as one store holds one identity. The kept sign-up needs a place of its own.
  - *One form of a host:* the engine gives the same `Host` for every spelling of one instance (capitals, `:443`). The screens compare
    it as it is.
  - *A lost answer when signing in* is a fact of its own too (`mayHaveArrived`), apart from the last problem:
    - A backup code works once. If the code of the lost try is refused after that, an earlier try of the person's own may have used it.
      The page says so before "Try another one": "The connection dropped on an earlier try, so this code may already be used."
      One announcement has both sentences, in this order. The fact goes with the code that was sent: another code, or the other kind of code,
      ends it. The engine compares with the code it sent, hyphens and case aside, so the same code typed again keeps it.
      On both phones the state holds the code that was sent (`unanswered`), and works the fact out from it: there is no mark to take away.
    - The phone may have been added. The client asks for that before it adds the phone again, also after a new sign-in. If the
      instance says that there are too many devices, the page says before "Remove one in Settings": "The connection dropped on
      an earlier try, so this phone may already be one of your devices. Look for it in Settings before you remove another one."
      Only a certain answer ends this fact, and not an edit of the key.
  - *Damaged recovery data* with a whole key: "Add device" stays on, as another device repairs the data and the same key then
    works. The field is not red.
  - *Too many attempts* while the phone is added: the words of signing in, and the button waits for the clock; where the instance names no time, the
    person may try. Neither an edit nor a pasted key ends the wait. The key stays.
  - *The history card* on "You're in" stays as long as the page does. Only on Home it goes five seconds after the history is
    whole.
  - *The next start,* from what the core has itself: before "I saved it" the start page, with one line if a key was shown; after it
    and without a certain answer the start page with `Unknown`, until the instance has answered or the person has forgotten it; at
    the second factor or its code the second factor, with a new setup key and `replacesEarlier`; at the backup codes the
    page that asks for the second factor (board M-4.3), as the server wants that proof first, and then new codes with
    `replacesEarlier`. For that the core marks that the box was never ticked.
  - *Focus on the way back:* the title remembers that it was shown, in the saved state. A navigation that restores this state
    must still bring a reader to the title.
  - *Back on Android below 12:* on the pages where nothing leads back the app goes to the background. The system would end the
    activity there, and the key with it.
  - *Too many tries:* only the clock ends the wait, not an edit.
- **Done when:** all of the kit's text and recovery scenarios pass, the list of behaviours has no empty row for this wave, and
  the owner has used it for a week with no lost or doubled message.

### M3. Push

- **Delivers:** the relay, the sender in the server, the iPhone extension, Android delivery, notification settings.
- **Needs:** M2; M0-d and e; decision 7. Channel pushes on an iPhone wait for Apple's permission and may come later.
- **The owner can try:** a locked phone that says who wrote and where.
- **Server and wire:** changes 1 and 2, in a server release. The relay is deployed first.
- **Done when:** the security review of the push boundary has no open finding, and a week of real use shows no missed direct
  message and nothing from a muted conversation beyond what decision 7 allows.

### M4. Calls

- **Delivers:** call signalling in each client, voice channels, ringing direct calls, watching a share or camera, routes and
  interruptions.
- **Needs:** M0-c and f, M3 (a ring is a push), the design of the call screens. First step: `dilla-calls-ffi` as M0-c found
  it.
- **The owner can try:** being called with the phone locked in a pocket.
- **Server and wire:** none with option (b). With (a), a new wire for everyone, and its waits come before this wave can ship.
- **Done when:** on a real iPhone, and on one real Android phone for Android: a call is answered from the lock screen,
  survives Wi-Fi to mobile, a cellular call and a headset, and runs 30 minutes locked.

### M5. Friend-group release, in two steps

- **Delivers:** the release workflows, downloads and feed entries, the page for deleting an account, user docs with
  screenshots. **5a:** TestFlight for friends with iPhones (Apple reviews the first build given to outside testers [M]).
  **5b:** the signed APK and its updater.
- **Needs:** 5a needs the iOS side of M2 to M4, 5b the Android side; or M2 and M3 if the owner accepts a first version without
  calls. 5a can go out after iOS M3 and gain calls in an update.
- **The owner can try:** sending a friend a link.
- **Server and wire:** change 6 and the downloads table. From 5a on, phones are a published product: they count for the hold
  in 5.3.
- **Done when:** friends on that platform have taken one update without help.

### M6. Store readiness

- **Delivers:** a demo server with an account for reviewers; the other half of account deletion on the server, and then
  deletion in the app; a place on the desktop for the host's administrators to handle reports in time; filtering of
  objectionable content; a contact; accepted terms, which Google asks for [P]; privacy and export answers.
- **Needs:** M5; decisions 8 and 16; the trademark check, which the owner set as a gate for public release (2026-11-05).
- **The owner can try:** the app from the stores.
- **Server and wire:** changes 7 and 8.
- **Done when:** both stores have approved a build, and one update has measured how long approval takes.

## 11. Decisions for the owner

**Decided:** the architecture, approach B (2026-12-25). First, please confirm the "why now" in section 1: it decides what may
be cut. Then:

**1. What happens to phones on the day the wire changes, and does the kit become a gate?** (Decision 1 of the conformance-kit
page.) (a) *Apps go first and speak two wires; every client must pass the kit.* A feature that needs a new wire arrives at
least two weeks after it is built. (b) *As today.* Free, and every phone is locked out on every wire day until its update is
approved. **Recommended: (a), starting with the next wire.** Three clients cannot be ready on one day. **Approving this design
approves the changes to the two kit drafts listed in the appendix.** The owner's answer that the Mac runs the kit nightly and
at release only is kept.

**2. What exactly is shared?** (a) *`dilla-core` as it is.* (b) *MLS operations only;* the store and message state are written
again in Swift and Kotlin. That is closer to the words "only the MLS core", with more native control over data. It means
rewriting up to about 25,000 lines of the core's most careful code, twice (estimated from 4.1). The larger cost is risk: today
a message's key is used up and its text saved in one database transaction. Split across two libraries, a crash between the two
loses the message for good. **Recommended: (a).** It is the controller's reading of the owner's "B", and needs a yes.

**3. One phone client or two?** (a) *Swift and Kotlin, each complete.* (b) *One client in Kotlin Multiplatform, native screens
on both* (4.1). **Recommended: (a).** It comes back to the owner only if M0-b projects more than 35,000 lines for each phone
before screens, and is settled before M2.

**4. How do phones make calls?** (4.2) (a) *LiveKit's own SDKs:* most native; every desktop and the Bot change format, with a
new wire. (b) *Our Rust media code, for calls only:* nobody else changes; more to write on each phone, unproven there, and
more is shared than the core. (c) *Our cipher inside native WebRTC:* two forks to keep. **Recommended: (b), with (a) as the
fallback if spike M0-c fails.**

**5. Who may use the iPhone relay, and who runs it?** (a) *A fixed list of servers* (the owner's answer of 2026-11-05).
Simplest and safest; other people's servers get no iPhone notifications unless added. (b) *Any server, with limits.* Works for
everyone who runs dilla; the owner then runs a public service, with its uptime, abuse and privacy duties. **Recommended: (a)
until M6, then (b).** The list is a setting. The owner runs and pays for it in both cases. Apple's membership costs $99 a year
[P]; the owner had one in November.

**6. How does Android get its notifications?** (a) *Web Push from each server, UnifiedPush with it.* No relay and no Google
library in the app; unproven for calls. (b) *The relay with Google's push only* (the owner's answer of 2026-11-05).
**Recommended: (a) if spike M0-e passes, otherwise (b).** This reverses a November answer, so it needs a yes.

**7. What does an iPhone show for a push it is not allowed to hide?** Without Apple's permission, a message in a muted
conversation or from a blocked person cannot be hidden. Apple may take weeks, or refuse.

- (a) *"New message", without a name or place.* You notice that something came, not from whom. It also happens for
  conversations you muted, and **a blocked person's direct message can still cause it** until Apple agrees. The host learns
  nothing new.
- (b) *The phone tells its home server which conversations not to push.* Muted conversations and blocked people stay silent.
  The host learns what you muted and whom you blocked, which the owner has ruled out for mutes so far (2026-11-05).
- (c) *No iPhone push until the permission is there.* A closed iPhone shows nothing, not even a direct message from a friend.

In all three, server channels stay silent on a closed iPhone until the permission is granted (5.6). With it, all of this falls
away: muted and blocked show nothing, and mentions work if spike M0-d passes.
**Recommended: (a) for the friend-group build,** with the request to Apple made at the start of M0. If Apple refuses for good,
the owner is asked again before M6.

**8. The licence of the phone apps.** Whether AGPL code may be given out under Apple's store terms is a known dispute. **B
makes this easier:** `dilla-core` is Apache-2.0 (`core/dilla-core/Cargo.toml:6`) and the phone code is new. Only
`dilla-media`, if calls use it, is AGPL. (a) *AGPL like the other clients, with a written exception for app stores* that also
covers `dilla-media`. (b) *A permissive licence for the phone apps.* No exception for them; others could build closed apps
from them. (c) *AGPL without an exception, never in Apple's store.* **Recommended: (a), written before the first line of phone
code is merged.** The owner is the only human author in the history (checked 2026-12-25) and can grant it; there is no
contributor agreement (`CONTRIBUTING.md:6`), so it must come before outside contributions. This is a reading, not legal
advice, and the research did not find that TestFlight is exempt.

**9. App id and Android key.** (a) *Keep `chat.dilla.app`* (decided 2026-11-05) *and the old key.* (b) *Keep the id, new key.*
Anyone with the old app must remove it first. (c) *A new id.* Nothing gained. **Recommended: (a) if the key is found,
otherwise (b).** The plan of 26 November had the key's GitHub environment deleted; a copy was to be in the owner's password
manager. Whichever key is used from M5 on is permanent.

**10. Do phone releases move with the server?** (a) *Own pace, own tag.* (b) *Lockstep*, the answer of 2026-11-05.
**Recommended: (a).** Decision 1 needs apps before the server.

**11. CallKit, and the phone's call list.** (a) *CallKit, with calls kept out of the list.* (b) *CallKit, with the list.*
Handy for calling back; the system stores who called, and may sync it to the person's other Apple devices [M]. (c) *No
CallKit*, as in November: no ringing screen on a locked iPhone. Its cause, the web view, is gone. **Recommended: (a)**, with a
setting for (b) later.

**12. Oldest supported phones.** (a) *iOS 18 and Android 9* (97 % of Android phones [P]). (b) *iOS 26 and Android 12:* less to
test; iOS 26 was on 79 % of iPhones in June [P], Android 12 and later is 78 % [P]. (c) *Older:* more workarounds.
**Recommended: (a).** Ask the friend group what they carry before M2.

**13. Does Android follow iOS, or run beside it?** (a) *One wave behind, as a port against the same scenarios.* iPhone friends
get the app first; Android friends about a wave later. (b) *Both at once.* One date for all, and every early mistake twice.
(c) *Android after iOS is finished.* Simplest, and the longest wait. **Recommended: (a).**

**14. If the calls spike fails, may the first version ship without calls?** (a) *Yes*, and calls follow. (b) *Wait for calls.*
**Recommended: (a).**

**15. How is a phone added to an account?** (a) *The recovery key, typed or pasted on the phone.* Nothing new to invent; the
worst minute in the app. (b) *A code on one screen, and the recovery key typed on the desktop.* A better keyboard, not fewer
steps. (c) *A signed-in desktop may admit a phone without the key.* What people expect; it means a device keeps the power to
add devices, which the protocol rules out today, so a stolen desktop could add more. **Recommended: (a) for v1.** Then (c) as
its own security design, not (b).

**16. Who publishes the apps?** (a) *The owner's personal account.* Works now, and is enough for TestFlight. In public stores
the owner's name is shown, and a new personal Google account needs 12 testers for 14 days [P]. (b) *An organisation.* Needs a
legal entity, whose address and phone number Google shows [P]. **Recommended: (a) up to M5, decided again before M6.** One
thing cannot wait: Google's developer verification for APKs applies worldwide in 2027 [P], and its limited account allows 20
or 50 devices (Google's pages disagree [P]).

**17. Do phones keep the rule "no stored message of a server channel before its removals are read"?** It is the owner's own
decision for the desktop, carried over (5.5). (a) *Keep it.* A removed message never comes back; without a connection, a
freshly started phone shows server channels as waiting. (b) *Show what the phone holds and take removed messages away once
connected.* Readable in a tunnel; a removed message can be seen again until then.
**Recommended: (a).**

### Calls made by the controller

These stand unless the owner objects.

| Call | Where |
|---|---|
| **For the owner's eye: creating an account on the phone and joining by invite are in v1;** sharing into the app is the first follow-up; deleting the account in the app comes with M6, with a page on the server from M5 | 1, 5.9 |
| **For the owner's eye: creating a server on the phone is not in v1.** A server is created and administered on the desktop | 1 |
| Until Apple's permission comes, iPhones register for direct messages and calls only | 5.6 |
| A push while another device is active is not sent; Do Not Disturb stops all pushes, calls included, and an open app shows a call banner without sound | 5.6 |
| Two bindings: a synchronous one for text, one with events for calls; UniFFI for text | 5.2 |
| The client libraries build on Linux, and the kit drives both there in pull requests | 5.1, 5.3 |
| A phone may lag behind a rule only through a recorded entry, which fails that phone's release and nothing else | 5.3 |
| One wire description for each live wire; Swift and Kotlin generated, Rust and Go checked | 5.3 |
| App and extension share one session through the keychain and renew it with the device key, which stays in the store | 5.4 |
| The changed-since call counts as being seen for the 90-day rule | 5.5 |
| Builds before M5 come from the owner's own Mac | 7.2 |
| One tag for both phone apps; a TestFlight build at least every 60 days | 7.2 |
| Photo metadata is removed before sending | 5.10 |
| Reports are read on the desktop by the host's administrators, not on the phone; the place is the moderation handoff's question 5 | 6 |

## 12. What is left to the builder, and what is not known

**Left to the builder**

- The exact functions and records of the binding; the layout of the wire files; which 20 scenarios come first.
- The size of the padded push, the retry times, the relay's limits, and whether pushes from one busy channel are joined. If
  they are, the last one must still bring the phone up to date.
- The gap when a phone vanishes: for some seconds the server still counts its connection as open. A message or ring that falls
  in that gap must be pushed once the connection is found dead.
- Whether the binding crate also opens the push payload, or each platform's own crypto does. The text itself is native.
- How `dilla-media` finds trusted certificates on a phone. HTTP and the gateway use the platform's own on both.
- Which old pieces to take back from `efd94e91^`: signing and TestFlight workflow, APK signer check, emulator harness, icons.
  The CallKit probe is at the tag `spike/mobile-m0`.
- JNA or the newer JNI generator for Kotlin. Start with JNA; the other is "very fresh" by its own words [P].

**Could not be determined** (beside what the spikes of M0 answer)

| Unknown | What settles it |
|---|---|
| Whether `dilla-media` and LiveKit's prebuilt phone libraries link with our hook; whether any app runs a custom cipher this way (none found) | M0-c |
| What LiveKit's own frame format does about replay, counters and clear frames | the fallback spike, before option (a) is chosen |
| The extension's true memory limit; whether MLS state can be shared safely; whether iOS recognises our database with a readable header; what it does to an app suspended with the lock; whether one shared session works | M0-d |
| What a device restore does to the keychain entry | a restore test in M2 |
| Whether the sign-in sheet runs passkeys for any domain (an engineer's forum answer [S] and Bitwarden's app [P] say yes), and whether polling survives it | the first sign-in work in M2 |
| Whether ending a call at once is acceptable for a blocked caller | M4 |
| App size (comparable apps: 100 to 250 MB [P]), start time, memory, battery | measured in M2 and M4 |
| How long the stores take to approve; whether Apple grants the entitlement, and when | asked in M0, measured in M5 and M6 |
| Whether our frame format counts as "non-standard" encryption in export rules, and what France asks | advice before M6 |
| Whether the old Android key, App Store record and TestFlight group exist, and whether anyone still has the old app | the owner, before M5 |

## 13. Risks

- **The clients drift apart in behaviour.** The first risk of B: one app notifies, formats or retries where another does not.
  *What catches it:* vectors for rules, kit scenarios for sync, the list of behaviours for the rest. *What does not:* anything
  nobody wrote down. A difference found by a person becomes a vector or a scenario before it is fixed.
- **A phone's sync fault harms others.** A client that retries wrongly can post twice, or commit in a storm that slows a group
  for everyone. *What catches it:* the kit's recovery scenarios. The server's own limits are the last guard.
- **The desktop moves on and the phones stand still.** Every new feature is now three jobs. An empty row in the list shows it.
  Lagging is allowed, but only as a recorded entry with an end (5.3), so it is a choice and not an accident.
- **Swift on Linux is an inference.** If it fails, Swift's sync has no gate in a pull request, or needs scarce Macs.
- **M2 is very large, and Android repeats it.** *What helps:* the size measured in M0-b, and three steps that each end in
  green scenarios.
- **The notification extension is where a mistake costs messages.** If the evidence from M0-d is mixed, take the no-go.
- **Calls may work and still be poor.** Element keeps a similar design switched off. "Done" in M4 lists real situations.
- **The relay is a standing duty:** the first central service that people's phones depend on, with a key to look after.

## Appendix. What the conformance-kit drafts must change for this design

Nothing has been edited. Decision 1 covers these changes.

| Draft and line | It says | It must say |
|---|---|---|
| `K1:28-29` | phones reuse the Rust core, so crypto and protocol are tested once; each app adds only UI and platform tests | crypto, store and message state are tested once, in the core. Each phone client is tested for sync, networking and state |
| `K1:37-38` | no second protocol implementation in Swift or Kotlin; the shims never encode CBOR | none for encryption and storage. Swift and Kotlin have their own sync, and coders generated from the wire files |
| `K1:206-222` | one crate exports `dilla-client`; one Rust adapter serves each app; 200-line shims; five smoke scenarios | `dilla-core-ffi` exports the core; each client has its own adapter and runs the full kit; the five scenarios stay as the test of the real app on a device |
| `K1:275-276` | mobile binds `dilla-client`'s headless layer | mobile binds `dilla-core` |
| `K1:282`, `K2:56-58` | the Mac runs the kit nightly and at release only (the owner's answer) | **unchanged.** Add: Swift's kit runs on Linux in pull requests; if that proves impossible, the owner is asked |
| `K2:62`, `:193-201`, `:258` | the runner is a crate; no JSON protocol; one driver on `dilla-client`; another client is not planned | the runner stays one crate. The driver has two forms, Rust and JSON lines, and three clients use it |
| `K2:63`, `:220-222` | a Mac test server comes later, for a simulator test | it comes with the nightly Swift run (M1a) |
| `K2:66`, `:284-285` | 40 to 60 scenarios, about 20 first | about 20 first, then the recoveries as well (M1b); the measure is the list of behaviours |
| `K2:106`, `:113` | a phone adds nothing about crypto or protocol; no second implementation | as for `K1:28-38` |
| `K2:280-281` | tests that inject a failure stay with the client | failures a server can cause (a lost, late or refused answer) become scenarios; the test host gets the switch. Failures inside a client stay with it |
| `K2:289-294` | what a phone runs: nothing new, the binding, its own tests | the full kit for its own library, then the other two |
| `K2:309-315`, `:359-366` | the released-client job and the wire switch look at the desktop only | every product with a published release: the desktop at once, phones from M5a |
| `K2:325` | Mac: nothing in a pull request | **unchanged** for the kit. The iOS app itself is built on a Mac in pull requests that touch it |
| `K2:401-402`, `:411` | step 2 puts the driver on `dilla-client`; the phone's part comes with each app | step 2 delivers both driver forms (M1a), step 3 is M1b, step 4 is M1c; the lag file `protocol/kit-lag.json` is new |
