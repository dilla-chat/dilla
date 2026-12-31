# Deleted accounts, hidden messages, and what the Bot keeps: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A deleted account leaves every encrypted group and every member list. A message hidden by a removal nobody could check is checked again when that becomes possible. The Bot keeps no text of members' messages. Deleting an account takes the person, not only their device.

**Architecture:** Three parts, each a release of its own if need be.
Part A (server, and the names in the desktop) puts account deletion in one shared function for the route and the operator's command. The route asks for the password and the second factor, for this one act. The function revokes the devices and ends the memberships; the existing Remove path and sweep do the rest. The host marks deleted accounts in the list of direct messages, and tells a deleted account's own devices what happened.
Part B (core and desktop) gives stored unverified removals a second look, with the code that judged them the first time.
Part C (core and Bot) stops the Bot from storing message text, and deletes its unused removal reader and event journal.

**Tech Stack:** Go (`internal/`, `cmd/`), SQLite and PostgreSQL through sqlc, the MLS core (`core/dilla-core`), the Bot's helper (`core/dilla-bot-core`), the desktop's client layer (`clients/desktop/dilla-client`).

**Spec:** five claims of the maintainer's backlog (285, 293, 294, 302 and 322 below), each checked against the code; `protocol/02`, `03`, `08`, `09`, `10`.

**No wire bump, no migration, no store schema bump, no new screen.** What grows on the wire: one appended element each in two requests and one answer, the body of a route no released app calls, and one error code.

Paths used below:

- `K` = `core/dilla-core/src/client`, `KT` = `core/dilla-core/tests`
- `H` = `core/dilla-bot-core/src`
- `C` = `clients/desktop/dilla-client/src`, `CT` = `clients/desktop/dilla-client/tests`
- `D` = `clients/desktop/dilla-desktop/src`

Line numbers are those of `6333d6b63`. Find the named item, not the number. Everything here was read, nothing was run.

## What happens today

### 1. Deleting an account: confirmed

| Question | Answer | Where |
|---|---|---|
| What does `DELETE /v1/accounts/me` do | Tombstones the account, disables it, deletes its sessions, closes its sockets and calls | `internal/api/accounts.go:369-440`, `internal/auth/session.go:1057` |
| Are its devices revoked | **No** | same |
| Why does the leaf stay for good | The sweep removes leaves of revoked or quarantined devices, and of users the access rule no longer admits. The device is not revoked, the member row is still there, and the rule for text and call groups does not ask whether the account is deleted | `internal/ds/reconcile.go:40-190`, `queries/mls.sql:158`, `internal/api/dsacl.go:53` |
| What do members see | The account in the member list for good, under its username | `internal/api/communities.go:758` |
| Does the operator's `dillad admin user delete` do the same | **No, it does more:** it revokes the devices, so the sweep removes the leaves. But it reads the device list before its transaction, so a device added in between survives, and it leaves the member rows | `cmd/dillad/admin.go:688-730` |
| Can an owner delete their account | Yes, and the server is left without an owner. *Leave* refuses the owner | `accounts.go`, against `communities.go:~950` |
| Are the sign-in secrets deleted | No. `protocol/09` promises it in its table and takes it back below | `protocol/09:162`, `:264-271` |
| What proves that it is the person | **Nothing.** The 300 s rule proves the device (below) | `internal/api/accounts.go:410` |
| Does the profile picture go | Yes, by the hourly clean-up (below) | `internal/blob/gc.go:292` |
| Who calls the route | **No shipped app.** The desktop has no such control | `C/http/routes.rs` |

So the harm today is small, but the route is public and its page promises more. It must be right before an app offers the button.

A design brief for that button then read the app's side. Its findings, checked in the code:

#### Proof

| Question | Answer | Where |
|---|---|---|
| Does the 300 s rule prove the person | **No.** The app renews its session with the device's key and asks nobody; a new session counts as fresh | `C/client.rs:3372-3390`, `internal/auth/session.go:389-401` |
| Would keeping it beside a step-up add anything | No, and it does harm: a step-up token is bound to its session. An app with an older session would have to renew it, and lose the proof | `internal/api/auth.go:1555` |
| What is a step-up token bound to today | Account and session. One use, 300 s, in memory. **Not to an act**, and it does not say how it was earned | `internal/api/auth.go:1522-1585` |
| Does one step-up prove password and second factor | No. One method each time: password, code, backup code, or passkey (which always asks for the finger or PIN) | `internal/api/auth.go:1788, 1907`, `protocol/09:622-624` |
| Can the host ask an outside provider again | Not today: that takes a browser round trip, and its answer ends in a sign-in assertion | `internal/api/auth.go:1382-1502` |
| Can an account without a second factor call the route | No. It owes one and gets `403 E_FACTOR_REQUIRED` | `protocol/02`, item 8 |

#### Names

| Question | Answer | Where |
|---|---|---|
| Does a direct message keep the username | **No.** The app takes names from member lists only. The host's list of direct messages holds ids | `C/features/trust.rs:333-354`, `internal/api/dms.go:220` |
| May the list's rows grow | Yes. Both readers in the app take three elements or more, alpha.48 too | `C/state/dms.rs:111`, `C/features/ring.rs:1154` |
| And old messages in a server | Eight characters of the id, for everyone who has left | `D/screens/timeline.rs:524` |
| Is it eight characters everywhere | No. Threads say "unknown", pins "–", shared history "a former member" | `D/screens/threads/mod.rs:518`, `D/screens/messages/dialogs.rs:89`, `D/screens/timeline.rs:1525` |
| Who can already learn that an account is deleted | Anyone signed in who knows the user id: the head of its device list then has four elements instead of eight. Opening a direct message with it is refused | `internal/api/devices.go:503`, `internal/api/dms.go:208` |

So **Part A as first written would have made this worse**: a deleted account goes from its username to `5f0c91ab`, in direct messages and over every old message.

#### The person's other devices

| Question | Answer | Where |
|---|---|---|
| What does a removed device get | `401 E_UNAUTHENTICATED`, before its signature is looked at | `internal/auth/session.go:467` |
| What does a device of a deleted account get **today** | `403 E_FORBIDDEN` "account disabled", after its signature was checked, because deletion does not revoke it. The app takes that for a passing fault and shows "Connecting…" for good, or at start "Dilla could not start" | `internal/auth/session.go:492`, `C/client.rs:2595`, `D/screens/boot.rs:138-153` |
| And after Part A | The device is revoked, so `401`, like a removed one: "This device was signed out" | |
| How does the app read a `401` here | By the status alone, alpha.48 too, so a new code with the same status changes nothing for shipped apps. `fix/quiet-failures` changes that: then only the host's own codes count (A5) | `C/sync/api.rs:679` |

#### The profile picture: it goes

No work is needed. From the deletion on the host serves it to nobody (`internal/api/avatars.go:86`). The next hourly pass drops it (`internal/blob/gc.go:292`), and the file is deleted 24 hours later (`blobs.gc_grace`), unless something else holds the same bytes. `TestSweeperDropsGoneUsersAvatarRefs` covers it. Copies in other people's apps stay there.

### 2. A removal nobody can check: no longer as described

In the shipped desktop (alpha.48) one such entry closes the channel for good. On `fix/winter-followups` it does not. It **hides its own message only**, the feed moves on, and the app says "message removed. This device could not check who removed it." (`shell.message.deletedUnverified`). The server refuses new entries that clients would refuse (`internal/api/removal_signer.go`). An older app's closed channel opens once the app is updated.

What still closes a channel is a feed that does not hold together: a gap, a changed entry, an entry that does not decode. Go and Rust make the same shape checks before an entry is accepted (`internal/bot/protocol/codec.go:744`, `core/dilla-core/src/bot/mod.rs:1004`), so no member can cause that. Only the host can, and it can also just withhold messages. This stays closed.

**What is left is line 294.** A stored unverified removal is never judged again (`protocol/10` says so). If the moderator's device list arrives in the eleventh minute, the message stays "could not check" on that device for good, its text stays set aside in the store, and the files of one's own removed message are never deleted.

### 3. The Bot and removals: confirmed, and the promise is empty

| Question | Answer | Where |
|---|---|---|
| Who calls the Bot's removal reader | Nobody | `internal/bot/service/removal_sync.go`, `internal/bot/native/removals.go`, `internal/bot/client/moderation_removals.go`; helper operations 17 and 18 |
| What does the Bot do with a channel message | **Nothing.** Commands are sealed requests. The event journal is read and every event thrown away | `cmd/dillabot/membership_pass.go:73-77` |
| What does "the queued event is not delivered" protect | Nobody: no event is delivered to anything | `protocol/10:1185-1196` |
| What would people expect | That a removed message is not lying in the Bot's store | |
| Is it | **Yes.** The Bot stores the text of every message in every Bot channel, in the clear inside its encrypted database, and never deletes it. A removal does not touch it, and neither does the instance's `message.deleted` (the Bot parses it and does nothing) | `K/sync.rs:1148` through `K/messages.rs:273`; `internal/bot/gatewayclient/frame.go:604` |
| Does anything in the Bot read that text | No reader found: not the helper (`H/*.rs`), not the Go side. Log excerpts come from the moderator's app | |

## The rules

1. **A deleted account is one whose devices are all revoked and whose memberships have all ended.** One transaction does it. Groups follow from the revoked devices, at once if the server is running, else by the sweep.
2. **Direct messages keep their participant row.** The other person keeps the conversation. Its title says "a deleted account". The deleted devices leave the group.
3. **A deleted account's signed device lists are still served.** Removals and sounds it signed must still check.
4. **An unverified removal keeps its message hidden until something this device can check settles it.** Nobody can bring the message back: not the reader, not the server's owner, not a host admin. The host has deleted the message already, and a button that shows it again would undo honest removals.
5. **New trust material can only turn an unverified removal into a verified one.** The newest list decides. An older list that would have vouched counts for nothing, else a stolen and revoked device could still remove messages.
6. **The second look never delays a channel** and costs at most one list request per moderator and connection.
7. **The Bot stores no text of a channel's messages.** It opens them only because staying in the group means moving its keys on.
8. **Deleting an account proves the person:** the password if there is one, and a second factor, both for this act and this session.

## What an attacker can do

| Who | Before | After | Test |
|---|---|---|---|
| Someone with a deleted account's device, helped by the host | Reads every later message in all its groups | Reads up to the commit that carries the Remove, nothing after | A8 `a_deleted_account_opens_nothing_sent_after_it_left` |
| Someone who adds a device while the account is being deleted | That device survives (operator's command) | Revoked with the rest, or refused | A2 `TestDeleteAccountTakesADeviceAddedJustBefore` |
| Someone at an unlocked computer | Deletes the account | Is asked for the password and the second factor | A4 `TestAFreshSessionAloneDeletesNothing` |
| Someone there who also knows the password | Deletes the account | Refused | A4 `TestAPasswordAloneDeletesNothing` |
| Someone who gets a confirmation that was meant for another act | Not needed today | It does not delete, and a deletion's opens nothing else | A3 `TestADeletionStepUpOpensNoOtherRoute` |
| A stranger who asks whether an account existed | Learns nothing at the session route | The same: one answer for every device id | A5 `TestADeletedAccountIsNoOracle` |
| A dishonest host | Can keep the leaf in | **Still can**, by never proposing the Remove. Members cannot see that. The page says so | none: a limit |
| A dishonest host, with forged removals | Hides messages one by one, marked as unchecked | The same. A forged entry never verifies, so it wipes nothing | B1 `a_second_look_at_a_forged_entry_changes_nothing` |
| Someone with a moderator's stolen, revoked device | Hides, marked as unchecked | The same, also after later lists | B1 `a_list_that_revoked_the_device_first_settles_nothing` |
| A host that swaps an entry at the second look | Not possible today | Not possible: the entries come from the device's own store, and a changed one is refused | B1 `a_changed_entry_is_refused_and_settles_nothing` |
| Someone who gets the Bot's store and its key later | Reads the whole history of every Bot channel | Reads no message | C1 `a_bots_store_holds_no_text` |

An operator with root can still read the running Bot's memory (`protocol/08`, adversary 1). Part C does not change that.

## Old and new together

| Pair | What happens |
|---|---|
| Any shipped app, new server (A) | Works. Apps already commit the host's Removes and re-read the member list when told. Until it is updated, an app titles the conversation with eight characters, as it does for anyone who shares no server |
| New app (A7), old server | Works. There is no mark, so a deleted account that is in no list reads "a former member" in a server and eight characters in a direct message |
| Any shipped app on a device of a deleted account, new server | "This device was signed out". Today it says "Connecting…" for good |
| An app with quiet-failures' Task 2, new server | The same, since the code stands in that app's list (A5) |
| New app (B), old server | Works. The second look uses routes that exist |
| App alpha.48 on a store that B wrote | Meets an ordinary tombstone. No new table |
| A device that was offline when an account was deleted | Reads the Remove's commit when it returns. A group where nobody is online stays frozen until one member returns, as after any revocation |
| New Bot, older server, or the reverse | Works. Bot and helper are one package |
| An older Bot put back after C | Stores text again. The next new Bot clears it at start |

## Global Constraints

- No wire bump, migration, store schema bump, new screen or changed layout.
- Nothing logged or shown in `Debug` names a person, device, channel or text beyond what the package logs today. `npm run check:log-privacy` passes.
- Never call the delivery service inside a `store.Repository.Tx`. The SQLite write pool has one connection, and the call would block for good (`internal/api/membership.go:138`).
- `wipe` in `K/removals.rs` stays the only place that removes a message's text on a person's device. The order tests `a_checked_deletion_leaves_no_text_in_any_order` and `an_unverified_removal_keeps_the_text_in_any_order` are extended, never loosened.
- Rust commands, from the clone's root: `CARGO_BUILD_JOBS=2 TMPDIR=<your scratch folder> npm run cargo -- test -p <crate> --locked --all-features <filter>`. Written below as `cargo test -p <crate> <filter>`.
- An implementer runs only the tests their task names. CI runs the rest, the Postgres tests (`DILLA_TEST_PG`) and the `#[ignore]`d live tests among them.
- Before each commit: `cargo fmt --all --check` and `cargo clippy -p <crate> --all-targets --locked -- -D warnings`; for Go `go vet ./internal/... ./cmd/...` and `gofmt -l internal cmd`.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>` with the attribution trailers of the implementer's own session. One commit per task. No `add -A`, stash, amend, rebase, `--no-verify`.

## The neighbours

| Plan | What it means here |
|---|---|
| `2026-12-25-unlinked-edits.md` (being built) | **Must land before Part B.** It edits `K/removals.rs`, `K/mod.rs`, `KT/client_removals.rs` and the same paragraphs of `protocol/10`. Its Task 7 settles hidden messages at open by the *author's* delete and leaves later entries alone, because it cannot know whether a newer list disagrees. Part B asks first, so the two do not overlap. We reuse its test `a_hidden_message_stays_hidden_and_kept_at_open` unchanged |
| `2026-12-26-quiet-failures.md` (branch `fix/quiet-failures`, being built) | **Its Task 2 must land before A5.** The app then counts only the host's own codes as a refusal, twice, and `E_ACCOUNT_DELETED` has to be among them. It also changes `issue` in `internal/auth/session.go`: a store fault answers `500`, and a revoked device with a login is refused like an unknown one. Its Task 3 shows the "signed out" screen in a running app, so a deleted account's other device no longer goes quiet. Its Task 6 makes the member list say when it cannot be read; A7 names people from that list: whichever lands second rebases |
| Moderation (draft) | Its Task 2.2 words a verified removal as "removed by a moderator" and reads `app_removal_unverified`. A settled entry leaves that table, so the words follow by themselves, in either order of landing. Its Task 3.2 moves checks in `moderation_removal.go`, which no task here touches. Its Task 2.5 empties the Bot's stored excerpts; with Part C the Bot then holds no message text from either source. Both edit `protocol/10` and `protocol/07`: rebase |
| Voice room (server 0.7.0, migration 00072) | Nothing shared but `protocol/07` and the release notes. Part A can ride in 0.7.0 or go earlier |

## Review Focus

1. **The process dies between the commit and the Removes.** Expected: the sweep proposes them. Task A2: `TestTheSweepRemovesADeletedAccountsLeaves`.
2. **An owner deletes their account and the server is left to nobody.** Expected: refused, nothing changed. Task A4: `TestAnOwnerCannotDeleteTheAccount`.
3. **A second look that runs before the feed is reported keeps a channel closed while a slow request runs.** Expected: the channel opens first. Task B2: `a_second_look_never_holds_the_channel`.
4. **A look at a moderator's list that failed is taken for an answer, and the old list vouches.** Expected: nothing is settled. Task B2: `an_unanswered_list_settles_nothing`.
5. **The Bot loses its place in a group because a row without text is refused or read back.** Expected: it goes on, over a restart. Task C1: `a_bot_without_text_reads_on_after_a_restart`.
6. **The proof is lost because the session was renewed between the step-up and the deletion.** Expected: `403 E_STEP_UP`, nothing deleted, and the app asks again. Task A3: `TestTheDeletionProof`, the row "another session's".

## Order

| Task | Must follow | May run beside |
|---|---|---|
| A1 One function ends a membership | none | B, C |
| A2 One function deletes an account | A1 | A3, B, C |
| A3 A step-up for one deletion | none | A1, A2, A6, B, C |
| A4 The route and the operator's command | A2, A3 | A6, B, C |
| A5 A deleted account's devices are told | A2, quiet-failures Task 2 | A4, A6, B, C |
| A6 The list of direct messages marks deleted accounts | A2 (both generate store code) | A3, A4, A5, B, C |
| A7 The app names people who are gone | A6 | A4, A5, B, C |
| A8 Live test with two devices | A4, A5, A7 | B, C |
| A9 Protocol, documents, notes | A8 | |
| B1 Core: the entries to look at again, and settling them | unlinked-edits | A |
| B2 Client: the second look | B1 | A, C2 |
| B3 Protocol, notes | B2 | |
| C1 The Bot's store holds no text | none | A, B2 |
| C2 The removal reader goes | none | A, B |
| C3 The event journal goes | C1, C2 | A |
| C4 Protocol, documents, notes | C3 (or C2 if C3 is left out) | |

B1 and C1 both change `K/mod.rs` and take turns. Tasks that write the same protocol file or release notes take turns too. A2, A3, A4, A5, B1, B2 and C1 change authorization or what is kept: strongest model, and a key security review before the merge.

---

# Part A: a deleted account is gone (server and desktop)

### The proof, in one table

| The account has | It must prove | How |
|---|---|---|
| A password and a second factor | **Both** | Password, and one of: code, backup code, passkey |
| A passkey only | The passkey | Passkey; a backup code also counts, as at sign-in |
| Sign-in through an outside provider, no password | Its second factor | Code, backup code or passkey. The provider is not asked |
| An outside provider and a password | Both | as the first row |

- Each half is one step-up, with one new element that names the act: `1`, delete this account. The host gives one token for each. `DELETE /v1/accounts/me` takes both at once.
- A token made for a deletion opens nothing else, and no other token deletes an account.
- Both are bound to the account and the session, live 300 s, and are used up by the first `DELETE` they are enough for.
- **An older app** calls the route never. One that did, with an empty body, gets `400 E_INVALID_REQUEST` and nothing is deleted.
- **A new app on an older host** gets `400` at its first step-up, because the old host refuses the third element. It learns that before anything is deleted.

### Task A1: One function ends a membership

**Files:**
- Create: `internal/ops/membership.go`, `internal/ops/membership_test.go`
- Modify: `internal/api/communities.go` (`removeMember` 889, `leave` 945, `appendMemberEpisodeEvent` 1021), `internal/api/bans.go:131-155`

**Interfaces:**

```go
// EndMembership takes user out of community inside tx: the leave event for the Bot, the member row, the user's own
// overwrites and channel rows. The caller holds the community lock (LockCommunity). was is false when there was no
// member row; overwrites and channel rows go either way. Groups follow after the commit, never inside it.
func EndMembership(ctx context.Context, tx store.Repository, community, user id.ID, now int64) (was bool, err error)
// AppendMemberEvent is appendMemberEpisodeEvent, moved; the two joins and the Bot's removal call it here.
func AppendMemberEvent(ctx context.Context, tx store.Repository, kind protocol.EventKind, community, user, episode id.ID, at int64) error
```

- [ ] **Step 1: Failing tests** in `internal/ops`: `TestEndMembershipTakesTheRowTheOverwritesAndTheChannels` (one leave event with the member's episode id; a second community's rows are untouched), `TestEndMembershipOfNobodyStillClearsLeftovers` (`was` false, no event, an overwrite left behind is gone).
- [ ] **Step 2: Run** `go test ./internal/ops -run EndMembership`. Expected: does not compile.
- [ ] **Step 3: Implement**, then use it in all three handlers. Kick and leave answer `404` when `was` is false, as now. The Bot's own removal (`bot_installations.go:738`) keeps its steps, since it does not clear overwrites; only the event function moves.
- [ ] **Step 4: Run** Step 2 again, then `go test ./internal/api -run 'Kick|Leave|Ban|Member'`. Expected: pass, with no test changed.
- [ ] **Step 5: Commit** `server: kick, ban and leave end a membership through one function`

### Task A2: One function deletes an account [security]

**Files:**
- Create: `internal/ops/delete_account.go`, `internal/ops/delete_account_test.go`, `internal/ops/delete_account_pg_test.go`
- Modify: `internal/store/{sqlite,postgres}/queries/auth.sql` and the generated files, `internal/store/{sqlite,postgres}/repo.go`, `internal/store/store.go` (beside 485-509)
- Test: `internal/store/` (the suite that runs on both engines), `internal/ds/reconcile_test.go`

**Interfaces:**
- Consumes: `EndMembership` (A1); `LockUserForDeviceRegistration`, `ListDevicesByUser`, `RevokeDevice`, `DeleteSessionsByUser`, `ListCommunitiesForUser`, `LockCommunity`.
- Produces:

```go
type DeleteAccountOptions struct {
	Actor *id.ID // nil: the operator
	// LeaveOwned deletes the account of an owner too. Without it an owner gets *OwnsCommunitiesError.
	LeaveOwned bool
}
type DeleteAccountResult struct {
	Revoked     []id.ID // devices revoked by this call
	Communities []id.ID // memberships ended by this call
	Owned       []id.ID // communities left without an owner (LeaveOwned)
}
type OwnsCommunitiesError struct{ Communities []id.ID }
var ErrBotAccount error

// DeleteAccount deletes an account in one transaction. On an account that is already deleted it finishes what is
// left (devices, memberships, sign-in secrets), keeps the first deleted_at and writes an audit row only if it changed
// something. A device it revokes gets now as its time, so never a time before deleted_at (Task A5 relies on that).
func DeleteAccount(ctx context.Context, repo store.Repository, uid id.ID, now int64, o DeleteAccountOptions) (DeleteAccountResult, error)

// store.Repository. Password, TOTP secret, backup codes, passkeys, passkey handles, open passkey ceremonies and OIDC
// identities of the user, in the tables of 00001_init.sql:80-149 that name one.
DeleteSignInSecrets(ctx context.Context, userID id.ID) error
```

- [ ] **Step 1: Failing tests.** In `internal/ops`:
  - `TestDeleteAccountRevokesLeavesAndPurges`: two devices, one revoked earlier (keeps its time), two communities, one DM, every kind of secret. After: tombstoned, disabled, no session, both devices revoked, no member row, **the DM's channel row still there**, the username still taken, the device list still readable, no secret left, one `user.delete` audit row.
  - `TestDeleteAccountTakesADeviceAddedJustBefore`: a repository wrapper adds a device in the moment before `Tx` begins; it is revoked.
  - `TestDeleteAccountRefusesAnOwner`: the error names the community; the account, its devices, sessions and secrets are as before.
  - `TestDeleteAccountCanLeaveOwnedCommunities`: with `LeaveOwned`, `Owned` names it.
  - `TestDeleteAccountFinishesAnEarlierDeletion`: an account that is only tombstoned, as today's route leaves it. The call revokes and leaves, `deleted_at` does not move, and a third call writes no audit row.
  - `TestDeleteAccountRefusesABot`: `ErrBotAccount`, nothing changed.
  - The first test on Postgres, in the form of `revoke_devices_pg_test.go`.

  In `internal/ds/reconcile_test.go`, `TestTheSweepRemovesADeletedAccountsLeaves`: a member of a text group and of a DM; `ops.DeleteAccount` and nothing else, as after a crash; one pass proposes one Remove for each leaf, a second pass none.
- [ ] **Step 2: Run** `go test ./internal/ops -run DeleteAccount` and `go test ./internal/ds -run DeletedAccount`. Expected: does not compile.
- [ ] **Step 3: Implement.** The order of locks is: the user's row, then the communities in id order, then each owner is read again **under** its community's lock, since a hand-over may have committed in between. All owner checks come before the first write. No path today takes the two locks the other way round; look again when building, because Postgres would answer that with a deadlock error.
- [ ] **Step 4: Run** Step 2 and `go test ./internal/store/...`. Expected: pass.
- [ ] **Step 5: Commit** `server: one transaction deletes an account, its devices, memberships and sign-in secrets`

**Accepted limit:** a join that read the account as alive and commits after the deletion leaves a member row. Its devices are revoked, so it gets no keys. Running the operator's command again clears the row.

### Task A3: A step-up that is good for one deletion [security]

**Files:**
- Modify: `internal/api/auth.go` (`StepUps` 1511-1585, `StepUp` 1860, `FinishPasskeyStepUp` 1986)
- Test: `internal/api/auth_test.go` (beside `TestAStepUpTokenIsBoundToItsSession` 842)

**Interfaces:**

```go
// Which half of a sign-in a step-up proved.
type StepUpProof uint8
const (
	ProvedPassword StepUpProof = iota
	ProvedFactor // a code, a backup code or a passkey
)
// IssueForDeletion mints a token that only SpendForDeletion takes. Issue, Spend and Valid keep their signatures; the
// last two refuse a deletion token and do not consume it.
func (s *StepUps) IssueForDeletion(userID id.ID, sessHash []byte, proof StepUpProof) (string, int64)
// SpendForDeletion consumes tokens and reports true when they are deletion tokens of this user and session, unexpired,
// and prove the second factor and, with password, the password too. Else it consumes none. One lock covers both.
func (s *StepUps) SpendForDeletion(tokens []string, userID id.ID, sessHash []byte, password bool) bool
```

On the wire, one appended element that may be left out:

- `POST /v1/auth/stepup`: `[method, secret]` or `[method, secret, act(uint)]`
- `POST /v1/auth/stepup/passkey/finish`: `[ceremony_id, response]` or `[ceremony_id, response, act(uint)]`

`act` is `0` for a change to how one signs in (also when it is left out) and `1` for deleting the account. Anything else is `400`. The answers do not change.

- [ ] **Step 1: Failing tests.**
  - `TestADeletionStepUpOpensNoOtherRoute`: a token with `act` 1 at `factors/remove`, `recovery/codes`, `totp/enroll` and the Bot's installation is `403 E_STEP_UP`, and it still deletes afterwards. This is the attack where one confirmation is used for another act.
  - `TestTheDeletionProof`, one row each: password and code; password and backup code; password and passkey; factor alone with no password on the account: **true**. Password alone; factor alone with a password on the account; the same token twice; two tokens of the same half; one ordinary token among them; another session's; another account's; one of the two expired: **false**.
  - `TestAFailedDeletionProofSpendsNothing`: the password's token alone is refused, then goes through together with the code's.
  - `TestADeletionProofIsSpentOnce`: two at the same time, one is true.
  - `TestAStepUpWithoutAnActIsAsBefore`: two elements; the token removes a factor. `TestAnUnknownActIsRefusedBeforeTheGuess`: `400`, no backup code spent, nothing counted on the ledgers.
- [ ] **Step 2: Run** `go test ./internal/api -run 'StepUp|DeletionProof|UnknownAct'`. Expected: does not compile.
- [ ] **Step 3: Implement.** The optional element is read as `POST /v1/auth/password` reads its third (`auth.go:489-505`). Ledgers, lockouts and the address budget stay as they are: a guess is a guess, whatever the act.
- [ ] **Step 4: Run** Step 2 again. Expected: pass, with the older step-up tests unchanged.
- [ ] **Step 5: Commit** `server: a step-up can be made for deleting the account, and only for that`

### Task A4: The route and the operator's command use them [security]

**Files:**
- Modify: `internal/api/accounts.go:369-440` (and its comment), `internal/api/api.go` (`Deps`, beside `AfterDeviceList`), `internal/dillad/server.go:531-556`
- Modify: `cmd/dillad/admin.go:684-730`
- Test: `internal/api/accounts_delete_test.go`, `internal/api/account_socket_test.go:106`, `internal/dillad/` (the server tests with a real delivery service), `cmd/dillad/admin_test.go:346`

**Interfaces:**
- Consumes: `DeleteAccount` (A2), `SpendForDeletion` (A3), `GetPasswordCredential`.
- Produces: `DELETE /v1/accounts/me` takes `[stepups([tstr])]`, one or two tokens, and

```go
// Deps. Runs after the commit, on a context the caller's disconnect does not end.
AfterAccountDeleted func(ctx context.Context, user id.ID, res ops.DeleteAccountResult)
```

- [ ] **Step 1: Failing tests.**
  - `TestAFreshSessionAloneDeletesNothing`: a session established this second, no tokens: `403 E_STEP_UP`, the account as before. This is the attack of someone at an unlocked computer. It replaces `TestAStaleSessionCannotDeleteTheAccount` and `TestDeleteMeWithoutAConfigRefusesRatherThanSkippingTheStepUp`, whose rule goes.
  - `TestAPasswordAloneDeletesNothing`: an account with a password and a TOTP: one token is `403`, both are `204`. `TestAnAccountWithoutAPasswordDeletesWithItsFactor`: one row with a passkey, one signed up through a provider with a TOTP.
  - `TestAnOldSessionWithBothProofsDeletes`: past `reauth_window`: `204`. `TestADeletionWithoutABodyIsRefused`: `400`, the account as before.
  - `TestDeletingAnAccountRevokesItsDevicesAndMemberships` (extends the file's first test); `TestAnOwnerCannotDeleteTheAccount`: `403`, the words of *leave*, and the session still works.
  - In `internal/dillad`: `TestADeletedAccountsLeavesAreProposedForRemovalAtOnce`: `DELETE` over a socket; without a sweep, the community's text group, its assets group and the DM each hold one Remove per device; another member's socket gets the member-list change; the deleted account's sockets are closed.
  - `TestADeletionIsAnsweredWhenTheRemovesFail`: the delivery service refuses; the answer is `204`, the failure is logged with ids only, and the sweep proposes the Removes.
  - `cmd/dillad`: extend `TestUserDeleteTombstonesRevokesAndKeepsTheHandleReserved` with the member row and the password; `TestUserDeleteNamesServersLeftWithoutAnOwner`; `TestUserDeleteFinishesAnEarlierDeletion`; `TestUserDeleteRefusesABot`.
- [ ] **Step 2: Run** `go test ./internal/api -run 'DeletingAnAccount|OwnerCannotDelete|Deletes|Deletion|AccountAreaIsSocketOnly'`, `go test ./internal/dillad -run 'DeletedAccount|Deletion'`, `go test ./cmd/dillad -run UserDelete`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - **The fresh-session check goes**, with its read of `reauth_window`. The setting stays, for a first password. The handler reads whether the account has a password, spends the tokens, calls `SelfRevoking` and then `DeleteAccount`. A password that is added between the read and the deletion does no harm: adding one takes a step-up of its own.
  - An owner's refusal comes after the tokens are spent, so the person proves it again. The app knows the owned servers and says so first; a second check only to save a code is not worth its lines.
  - It closes sockets with `OnRevoke` for **every** device of the account, as `devices.go:436` does. `RevokeUser` is no longer called there: the transaction has done its work, and a failure after the commit must not answer 500.
  - `AfterAccountDeleted` calls `RemoveRevokedDevices`, logging failures as `AfterDeviceList` does (make that log loop one function), then the member-list notice for each community, as a kick sends it.
  - The command passes `LeaveOwned: true` and prints the communities left without an owner. There is no command to hand one over, so refusing would leave the operator stuck. It runs in its own process, so groups and lists follow within the sweep's pass. It asks for no proof: the operator is not the person.
- [ ] **Step 4: Run** Step 2 again. Expected: pass.
- [ ] **Step 5: Commit** `server: deleting an account needs its password and second factor, and takes it out of its groups and servers`

### Task A5: A device of a deleted account is told so [security]

**Files:**
- Modify: `internal/auth/session.go` (`issue` 448-507), `internal/server/errors.go`, `protocol/02-delivery-service.md` (refusals 153, error table 1295, the paragraph at 1361). The docs check compares code and table, so they go together
- Test: `internal/auth/session_test.go`

**Interfaces:** `CodeAccountDeleted Code = "E_ACCOUNT_DELETED"`, status **401**, no detail. It answers `POST /v1/devices/{device_id}/sessions` only.

**Stands after `fix/quiet-failures`** (its plan `2026-12-26-quiet-failures.md`, Task 2), for two reasons:

- There the app stops reading a `401` by its status. It counts only the host's own codes, and signs out after two such answers. `E_ACCOUNT_DELETED` has to be one of them. Without it that app would take the answer for a passing fault and try for ever. Check this before starting: if the list lacks the code, add it here, with the test `a_deleted_account_is_a_sure_refusal` (twice: refused; once: asked again).
- It changes `issue` in `session.go`, committed there as `2dc17609`: a store fault answers `500`, and a **revoked device that comes with a login** gets the same refusal as an unknown id, a malformed registration's `400` included. Keep both.

Why it is safe: the host says it only after a signature by that device's own key over a nonce that is used once. Without the key every device id, known or not, gets the same `401 E_UNAUTHENTICATED` as today. A device that was removed **before** the deletion (a stolen laptop) also keeps hearing only that. Why it is cheap: no new field, table or route.

It also answers another open question of the brief. If the connection drops during the deletion, the app asks for a session again and learns what happened.

- [ ] **Step 1: Failing tests.**
  - `TestADeviceOfADeletedAccountIsToldSo`: `ops.DeleteAccount`, then an establish with the right key: `E_ACCOUNT_DELETED`, status 401.
  - `TestADeletedAccountIsNoOracle`, for four ids: a device of a deleted account, a removed one, a live one, one that does not exist. With another key's signature all four answers are byte for byte the same.
  - `TestADeviceRemovedBeforeTheDeletionIsNotTold`: `E_UNAUTHENTICATED`.
  - `TestADisabledAccountIsNotCalledDeleted`: `403` "account disabled", as now.
  - `TestALoginNeverHearsOfTheDeletion`: a device of a deleted account with a login gets the answer of an id nobody knows, with a good and with a malformed registration.
- [ ] **Step 2: Run** `go test ./internal/auth -run 'Deleted|Disabled|Deletion|Nonce'`. Expected: does not compile.
- [ ] **Step 3: Implement.** Without a login, the check for a revoked device moves behind the signature check, so that a revoked and a live device cost the same work; the nonce is still spent first. **With** a login the check stays where it is, and never answers the new code: an app sends a login only to register, and there a revoked id must look like an unknown one. Then: account deleted, and device not revoked or revoked at `deleted_at` or later: the new code. Else revoked: `401` as now. The Bot's branch comes after that, unchanged for a live Bot. `register` stays: nobody can hold an assertion for a deleted account.
- [ ] **Step 4: Run** Step 2, `go test ./internal/auth ./internal/server` and `npm run check:docs`. Expected: pass.
- [ ] **Step 5: Commit** `server: a device that proves its key hears that its account was deleted`

The app does nothing new with it yet: it shows "This device was signed out". Its own words belong to the screen (see the design handoff below).

### Task A6: The list of direct messages marks deleted accounts

**Files:**
- Modify: `internal/store/{sqlite,postgres}/queries/structure.sql` (beside `ListChannelsForUser` 208) and the generated files, `repo.go` of both, `internal/store/store.go:796`, `internal/api/dms.go:220-250`
- Test: `internal/api/dms_test.go:237`, the store suite for both engines

**Interfaces:**

```go
// store.Repository. The deleted accounts among the participants of the user's live DMs and group DMs, each once.
ListDeletedDMParticipants(ctx context.Context, userID id.ID) ([]id.ID, error)
```

`GET /v1/dms` answers `[[channel_id, kind, members([bstr16]), deleted([bstr16])]]`. `deleted` is the part of `members` whose accounts are deleted, in the same order; `[]` for none.

**What the host says to whom:** only to the participants of that conversation, only that an account is deleted. They could already work it out (table above). It does not send the username (Decision 5), and it does not mark an account the operator disabled.

- [ ] **Step 1: Failing tests:** `TestADMListMarksADeletedAccount`: a pair and a group with one deleted member; the pair and the group mark that one and nobody else, a DM with a **disabled** account marks none, and a person outside sees no row. `TestGETDMsListsTheCallersDMsNewestFirst` expects four elements.
- [ ] **Step 2: Run** `go test ./internal/api -run DM`. Expected: FAIL.
- [ ] **Step 3: Implement** with one query for the whole list, not one per member.
- [ ] **Step 4: Run** Step 2 and `go test ./internal/store/...`. Expected: pass.
- [ ] **Step 5: Commit** `server: the list of direct messages says which accounts are deleted`

### Task A7: The app names people who are gone

**Files:**
- Modify: `C/state/dms.rs` (`DmSummary`, `DmRow`, `decode_dms`), `C/features/dms.rs` (`KnownDm`, `publish_dms`), `C/features/notify.rs` (`observe` 1295, which already tells a live message from an old one)
- Modify: `D/screens/timeline.rs:509-545, 1513-1527`, `D/screens/threads/mod.rs:503-530`, `D/screens/messages/dialogs.rs:78-97`, `D/screens/dms/home.rs:160-208`, `D/screens/activity.rs:70-79`, and the places that show `DmSummary.name`: `D/screens/shell.rs:594, 1626, 2470`, `D/screens/settings_host.rs:356`, `D/screens/commands/chips.rs:500`, `D/screens/voice/panel.rs:774`
- Test: beside each; `reactions/mod.rs:783` and `timeline.rs:3884` expect eight characters today and change

**Interfaces:**

```rust
// DmSummary and KnownDm gain `deleted`: the members whose accounts are deleted. An older host's row has none.
pub deleted: Vec<UserId>,
// dilla-desktop. The words for a person no member list names. `place` is the server the text stands in, None in a DM.
pub(crate) fn absent_name(state: &AppState, place: Option<CommunityId>, user: UserId) -> String;
// dilla-desktop. A DM's title, from the member lists and absent_name. Replaces DmSummary.name.
pub(crate) fn dm_title(state: &AppState, dm: &DmSummary) -> String;
```

| `absent_name` answers | When |
|---|---|
| "a deleted account" (`admin.bans.unknownUser`) | Any direct message marks the user as deleted |
| "a former member" (`admin.member.former`) | `place` is a server whose member list is loaded |
| Eight characters of the id, as now | Else: nothing true is known, such as someone in a direct message who shares no server any more |

Both texts exist. The first keeps its key. No layout changes.

**Someone who has just joined** must not stay "a former member". The app already reads the list again when the host says that the server changed, which it does after every join (`internal/api/communities.go:584`, `C/client.rs:450`), and tries a failed read again. What it does not do is ask because of a name it lacks. So: a message that arrives **live** from someone the loaded list does not name starts one new read of that server's member list (`reload_members`). At most one for each server and sender until the next connect, whatever the read answers. Old messages start none, or every log with a former member in it would.

- [ ] **Step 1: Failing tests.**
  - `an_older_hosts_row_marks_nobody` (three elements) and `a_row_marks_its_deleted_members` in `C/state/dms.rs`.
  - `a_person_who_is_gone_is_named_truly`: the three rows of the table, the last one also for a server whose list is not loaded.
  - `a_dm_with_a_deleted_account_says_so`: the title, and in a group "Cleo, a deleted account".
  - `no_old_message_shows_an_id`: a log, a pin, a thread's root and a reaction by someone who left all say "a former member".
  - `an_unnamed_live_sender_starts_one_read` in `C/features/notify.rs`: two live messages from the same unnamed sender: one read, also when the new list still lacks them. After a reconnect one more. A message from before the connect: none.
- [ ] **Step 2: Run** `cargo test -p dilla-client dms`, `cargo test -p dilla-client unnamed_live_sender` and `cargo test -p dilla-desktop gone`. Expected: does not compile.
- [ ] **Step 3: Implement.** `DmSummary.name` and the client's `dm_name` go once the app uses `dm_title`; check first that nothing else in `C` reads them. The names in ringing, typing, calls and notifications stay: a deleted account does none of these. The log starts a new block when the sender changes, by id and not by name (`grouped_with_above`), so two former members in a row do not run together.
- [ ] **Step 4: Run** Step 2 and the tests of the files named above. Expected: pass.
- [ ] **Step 5: Commit** `Desktop: people who are gone are named in words, not by their id`

### Task A8: Live test with two devices

**Files:**
- Modify: `CT/support/world.rs` (`Person`, `enrol_totp` 304), `CT/members.rs` (`departs` 3294-3346, the test at 3721-3726, two new tests beside it)

- [ ] **Step 1: Write the tests.**
  - `world.rs`: `Person` keeps the backup codes that `totp/confirm` answers, which are thrown away today. A code from the authenticator would have to wait for the next 30 seconds.
  - `departs`: `Then::Deletes` first makes both step-ups with `act` 1 over the same socket (the password of `sign_up_with`, one backup code), then sends `DELETE` with both. An empty body no longer works. It joins the arm that waits until no leaf of the moderator is left in the tree. The comment at 3331 ("a deleted account out of no group") goes, and so does the one at 3721.
  - `a_deleted_account_opens_nothing_sent_after_it_left`: Ada and Bea are in a channel, and Bea's app stops. Ada sends "before". Bea's session deletes the account. Once her leaf is gone from the group's tree, Ada sends "after". The test then plays the dishonest host: it reads the group's rows from the host's database (`mls_handshakes`, `mls_app_messages`) from Bea's next seq on and hands them all to her store through `group_apply`, encoded as the client's own fetch does. "before" is readable there, which proves the hand-over works. "after" is in no table of her store: `app_messages`, `app_pending_history`, `app_search_rows`. Ada's member list has no Bea, and Ada still sees "before" in the channel.
  - `the_other_person_keeps_the_conversation`: Ada and Bea have a direct message with "before". Bea deletes her account. Ada's list still has the conversation, now with Bea in `deleted`, and "before" is still readable. A session request signed with the key of Bea's device is answered `E_ACCOUNT_DELETED`.
- [ ] **Step 2: Run** `cargo test -p dilla-client --test members --no-run`. The tests are `#[ignore]`d and run in CI. On a server without A4 the step-up is refused with `400`.
- [ ] **Step 3: Commit** `Client tests: a deleted account opens nothing sent after it left`

### Task A9: Protocol, documents and notes of Part A

**Files:** `protocol/09-http-api.md:162, 264-271, 589-626, 641-660, 1079, 2300`, `protocol/03-*.md:226-230`, `protocol/08-threat-model.md`, `protocol/07-versioning.md`, `docs/deploy/README.md` (beside 1150-1192), `docs/user/getting-started.md:605`, `docs/releases/server/<version>.md`, `docs/releases/desktop/<version>.md`

- [ ] **Step 1: Write.**
  - `09`, the route's row: request `[stepups([tstr])]`; "`204`: deletes the sign-in secrets, revokes every device, ends every membership, and proposes the Removes; keeps `username`. `403 E_STEP_UP` without the proof below. `403 E_FORBIDDEN` for the owner of a community." The paragraph at 264-271 goes, as it says itself; the sentence that introduces it goes too if nothing else is listed there.
  - `09`, § Second factors: the `act` element in the two rows, and: "A step-up with `act` 1 is good for `DELETE /v1/accounts/me` and nothing else. That route takes one for the second factor and, when the account has a password, one for the password, both of the calling session. They are spent together, or not at all." "Only these routes spend one" then names it, and the Bot's installation, which the sentence forgets today. "What this does not prove: an account that signs in through an outside provider and has no password proves its second factor only."
  - `09`, new sentences: "Direct messages keep the participant. Messages already sent stay. The profile picture is served to nobody from then on, and its file goes with the next clean-up after `blobs.gc_grace`. A group's Remove takes effect when a member commits it, so until then the group takes no new messages." And: "The account's signed device lists stay readable, so that what it signed can still be checked."
  - `09:1079`: the fourth element of `GET /v1/dms`: "A client that reads three elements is unaffected. A participant who shares no server and is not marked has no name here."
  - `09:2300`: `user delete` "does the same without the proof, also for an owner, and names the communities it leaves without one. Run on a deleted account, it finishes what an earlier version left."
  - `08`: "An instance that does not propose the Removes of a deleted account keeps its keys in the groups. Members cannot tell." And: "Someone at an unlocked computer cannot delete the account without its password and second factor. Someone who also holds both can."
  - `07`: one row "**Additive (no version bump).**" for `act`, the body of `DELETE /v1/accounts/me` (no released client sends it), the fourth element of `GET /v1/dms` and `E_ACCOUNT_DELETED`; one row "**Behaviour change (no version bump).**" for what a deletion does.
  - `docs/deploy`: "Deleting an account: `dillad admin user delete`", what goes (also the profile picture, after about a day) and what stays (messages, uploaded files, the encrypted backups).
  - `docs/user/getting-started.md`: what "a former member" and "a deleted account" mean, once, beside 605.
- [ ] **Step 2: Notes.** Server: "**Deleting an account.** A deleted account is now taken out of every server and every encrypted channel, and its password, passkeys and codes are deleted. If you deleted accounts with an earlier version, run `dillad admin user delete` on them once more: it takes them off the member lists. No app has a button for this yet." Desktop: "**People who are gone.** Old messages of someone who left a server now say "a former member", not eight characters. A conversation with a deleted account says so."
- [ ] **Step 3: Run** `npm run check:docs` and `npm run check:release-notes`. Expected: pass. README's list of what works does not change, since no app offers the button.
- [ ] **Step 4: Commit** `docs: what deleting an account does`

---

# Part B: a hidden message gets a second look (core and desktop)

### Task B1: The entries to look at again, and settling them [security]

**Files:**
- Modify: `K/removals.rs` (`ingest` 223-292), `K/mod.rs` (beside `removal_verifies`)
- Test: `KT/client_removals.rs`

**Interfaces:**

```rust
/// The stored entries after `after`, in feed order and at most `limit`, whose message is hidden by a removal this device
/// could not check. Every entry for such a message counts, also a later one.
pub fn unverified_removals(&self, group_id: &[u8; 16], after: u64, limit: u32) -> Result<Vec<RemovalFeedEntry>, ClientError>;
// ingest_removals: unchanged signature. A replayed entry (its revision at or below the cursor) that verifies now and
// whose message is still hidden applies in full.
```

- [ ] **Step 1: Failing tests**, on the file's `Lab` (its phone is the moderator's device that Alice's list does not name; `gone`, `hidden_and_kept` and `list_phone` exist):

```rust
#[test]
fn a_list_that_comes_later_settles_a_hidden_message() {
    let mut lab = lab();
    let phone = lab.phone.clone();
    let entry = lab.entry(1, lab.seqs[0], &phone, |_| {});
    lab.owe_evidence(&entry);
    lab.a.core.ingest_removals(&GROUP, &[entry.clone()]).unwrap();
    lab.hidden_and_kept(lab.seqs[0]);
    assert_eq!(lab.a.core.unverified_removals(&GROUP, 0, 256).unwrap().len(), 1);

    lab.list_phone(&phone, NOW - 10, None);
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[entry.clone()]).unwrap(), 1, "the cursor stays");
    // No text left, shown or set aside, and the files of this account's own message are owed their delete.
    gone(&lab, "");
    assert!(lab.evidence_settled(&entry));
    assert!(lab.a.core.unverified_removals(&GROUP, 0, 256).unwrap().is_empty());
    assert_eq!(lab.finds("zebra"), 1, "the other message is untouched");
}
```

  Then:
  - `a_second_look_at_a_forged_entry_changes_nothing`: another key signed; the phone is listed later; replayed; `hidden_and_kept`.
  - `a_list_that_revoked_the_device_first_settles_nothing`: `list_phone(&phone, NOW - 10, Some(NOW))`, with the entry accepted at `NOW + 1`.
  - `a_changed_entry_is_refused_and_settles_nothing`: the same revision with a proof that verifies but is not the stored one: `E_CORE_INPUT`, `hidden_and_kept`.
  - `an_unchecked_replay_settles_nothing`: `ingest_unchecked_removal` of a stored entry whose signer is listed now.
  - `a_later_entry_an_older_client_passed_settles_it`: revision 2 for the same message stands in `app_removal_entries` though the mark is still there, as alpha.48 leaves it. `unverified_removals` names both, and a replay of 2 settles the message.
  - `pages_go_on_from_a_revision`: three hidden messages with `limit` 2.
  - `an_unverified_removal_keeps_the_text_in_any_order` gains a last step: replay after the list came, then the assertions of the checked order test.
- [ ] **Step 2: Run** `cargo test -p dilla-core --test client_removals`, and the filter `in_any_order`. Expected: does not compile; with a stub that answers an empty list, the message stays hidden.
- [ ] **Step 3: Implement.** Only the replay branch of `ingest` changes: after the match check, a verified entry also goes through `apply_removal`. That releases, wipes and records the files' delete in one unit, as for a live entry, and does nothing for a message that is not marked.
- [ ] **Step 4: Run** Step 2 again. Expected: pass.
- [ ] **Step 5: Commit** `core: a replayed removal that verifies now settles its hidden message`

### Task B2: The client takes the second look [security]

**Files:**
- Modify: `C/sync/removals.rs` (beside `recover_group` 338; its comment at 336 goes), `C/sync/mod.rs` (`recover_removals_with` 1757-1793), `C/sync/trust.rs` (`TrustMemory`: a field beside `list_waits` 331)
- Test: `C/sync/trust.rs` (tests), `CT/members.rs`

**Interfaces:**
- Consumes: `unverified_removals`, `removal_verifies`, `ingest_removals`, `refresh_actor`.
- Produces:

```rust
/// Looks again at `group`'s stored unverified removals. Answers how many it settled.
pub(crate) async fn judge_again(core: &CoreHandle, api: &Api, trust: &tokio::sync::Mutex<TrustMemory>, group: [u8; 16]) -> u64;
// TrustMemory. Whether `user`'s list was asked for since the last ready, and whether it was answered.
pub(super) fn second_look(&self, user: &[u8; 16]) -> Option<bool>;
pub(super) fn note_second_look(&mut self, user: [u8; 16], answered: bool);
```

- [ ] **Step 1: Failing tests.** In `trust.rs`: `a_ready_and_an_answered_list_end_the_second_look` (`forget_read_leaves` clears all of them; `list_answered` and `take_answered_feeds` clear that user's). In `CT/members.rs`, module of the ten-minute tests:
  - `waits_ten_minutes`, the branch where the list never came: after its present assertions the fault is lifted and the client reconnects; the row turns to a checked removal, `aside` is `None`, and the text is found nowhere.
  - `steady_removals_under_an_unread_list_do_not_close_the_channel_again`: its last expectation, eight unchecked rows for good, is the old rule. After the fault is lifted, wait until all nine rows are checked.
  - `an_unanswered_list_settles_nothing`: the device holds an older list that vouches, the list route fails, the client reconnects twice: still hidden and kept.
  - `a_second_look_never_holds_the_channel`: a hidden message, and the second look held before its first request by a new `Hold` (`hold_second_look(device)`, beside `hold_catch_up` in `client::read_faults`): the channel shows its timeline and sends a message while the hold is on. Once it is dropped, the row is settled.
  - `a_moderator_met_later_is_checked_then`: `removed_while_away` with `Then::Leaves` hides the message; the moderator joins again by an invite; after Bea's next connection the row is checked.
  - `a_forged_removal_costs_one_request_a_connection`: an entry with a broken signature put into the host's table; two more messages arrive; the list of its named signer is asked for once by the second look, and again only after a reconnect.
- [ ] **Step 2: Run** `cargo test -p dilla-client second_look`, then `cargo test -p dilla-client --test members --no-run`. Expected: FAIL; the live tests run in CI.
- [ ] **Step 3: Implement.**
  - `recover_removals_with` reports a good read first (`removals_read`), then queues the second look on the group's lane with `lane_coalesce(.., "removal-judge", ..)`. It never fails the read, and an error of the store is only logged with its code.
  - Per moderator among the entries: ask once per connection, through `refresh_actor`. `Answered`: replay the entries that `removal_verifies` says yes to. `Unanswered`: nothing, and no second request until the list is answered or the next ready. `NotAsked` (this device trusts no list of theirs) costs no request and is not noted, so meeting the moderator later is enough. `second_look` true for a moderator another group asked about: no request, but judge.
  - Settled entries report the group changed, so the row and the search update.
- [ ] **Step 4: Run** Step 2 again. Expected: pass.
- [ ] **Step 5: Commit** `Client: a removal that could not be checked is checked again`

### Task B3: Protocol and notes of Part B

**Files:** `protocol/10-community-bot.md:1945-1973`, `protocol/07-versioning.md`, `docs/releases/desktop/<version>.md`

- [ ] **Step 1: Write.**
  - `10`: "Entries applied so stay unverified." becomes "Entries applied so stay unverified until the client looks again." "The client does not go back to an unverified entry by itself." becomes: "After each good read of the feed the client looks again at its stored unverified entries. It asks for the signer's newest list, at most once per connection. If the list is answered and vouches for the signer, the entry applies as a verified one. A list that was not answered settles nothing. Nothing else brings the message back or ends the mark: no choice of the reader, the owner or the instance's operator." The sentence the unlinked-edits plan adds there stays.
  - `10`, one sentence with the reason, since it will be asked again: "An older list that would have vouched does not count, or a device revoked as stolen could still remove messages."
  - `07`: a behaviour row (client, no version bump).
- [ ] **Step 2: Note:** "**Removed messages.** If your app could not check who removed a message, it now tries again when it connects. Once it can, the message is deleted for good from your device." The app's words do not change, so the user guide does not either.
- [ ] **Step 3: Run** `npm run check:docs`, `npm run check:release-notes`. Expected: pass.
- [ ] **Step 4: Commit** `protocol: an unverified removal is judged again`

---

# Part C: the Bot keeps no message text (core and Bot)

**Decided: the promise changes and the reader goes.** Wired up, it would guard a queue nobody reads, and it blocks a page on an unknown signer (`refreshActors`, `removal_sync.go:118-148`). Storing no text is the stronger promise and needs no feed, no signer and no timing: a removal has nothing left to remove.

### Task C1: The Bot's store holds no text [security]

**Files:**
- Modify: `K/messages.rs` (`insert_message` 273), `K/bot_identity.rs`, `K/mod.rs` (`open`, beside `remove_interaction_groups`)
- Test: `KT/client_bot_events.rs`

**Interfaces:**

```rust
// bot_identity.rs
/// Whether this store is a Bot's: it holds a Bot binding.
pub(super) fn is_bot_store(c: &rusqlite::Connection) -> Result<bool, StorageError>;
/// Clears the text that Bots before this rule stored: bodies, envelopes, edits, search rows.
pub(super) fn drop_stored_text(provider: &DillaProvider) -> Result<(), ClientError>;
```

- [ ] **Step 1: Failing tests** on `bot_with_trusted_peer()`:
  - `a_bots_store_holds_no_text`: the peer posts "keep the zebra out", edits it, reacts; the Bot posts too. Drain and acknowledge. No column of any `app_` table holds "zebra" or the Bot's own text; the test walks `sqlite_schema`, so a table added later is covered. Seq, sender, kind and message id are still there.
  - `a_bot_without_text_reads_on_after_a_restart`: open again; the next message arrives; an edit, an author's delete and a reaction to the earlier one are applied without an error; the Bot sends.
  - `text_an_older_bot_stored_is_cleared_at_open`: write bodies, an envelope, an `edit_body` and a search row by SQL; after `open` they are gone, and a second `open` changes no row.
  - `a_persons_store_keeps_its_text`: the same open on a human store changes nothing.
- [ ] **Step 2: Run** `cargo test -p dilla-core --test client_bot_events`. Expected: the first and third fail on "zebra".
- [ ] **Step 3: Implement.** The guard sits inside `insert_message`, the one way a live row gets in, so no caller can forget it: a Bot's row is stored with an empty body and no envelope. The binding is read with a cached statement, since every message on every device passes here. `drop_stored_text` runs at each open of a Bot's store, without a marker, so an older Bot in between is covered too. The Bot opens its database with `secure_delete` (`H/store.rs:70`), so cleared text is overwritten.
  - `an_unverified_removal_withholds_the_queued_event_and_wipes_nothing` asserts a kept body: that assertion goes.
- [ ] **Step 4: Run** Step 2 again and `cargo test -p dilla-bot-core`. Expected: pass.
- [ ] **Step 5: Commit** `core: a Bot stores no text of the messages it opens`

Until C3, two places still hold text: the journal, from a message's arrival to the end of the next poll, and `app_pending_history`, for a message whose sender's list is not known yet.

### Task C2: The removal reader goes

**Files:**
- Delete: `internal/bot/service/removal_sync.go` and its test, `internal/bot/native/removals.go` and its test, `internal/bot/client/moderation_removals.go` and its test, `internal/bot/service/sender_history.go`
- Modify: `H/helper.rs:125-130, 196-272`, `internal/bot/protocol/codec.go:1058-1059`, `internal/bot/service/source_sync_integration_test.go:178`, `protocol/vectors/bot.json:544-552`
- Test: `H/helper.rs` (tests)

- [ ] **Step 1: Failing test:** `operations_17_and_18_are_unknown`: each, with the payload it took until now, on an open helper answers status 1, as any unknown operation. The helper goes on.
- [ ] **Step 2: Run** `cargo test -p dilla-bot-core operations_17`. Expected: FAIL.
- [ ] **Step 3: Delete.** The numbers stay reserved: in Go two blank lines (`_`) hold their place in the `iota` list, so 19 and up do not move. **Group suboperations 17 and 18 (`H/group_adapter.rs:75-76`) are others and stay.** The core's `removals.rs` stays, since the desktop uses it; so does the server's feed route. The integration test builds its history with the peer it already has, or with a small reader of its own. The two vectors go, in one commit with both sides that read them.
- [ ] **Step 4: Run** Step 2, `go build ./... && go vet ./internal/bot/... ./cmd/dillabot`, `go test ./internal/bot/protocol ./internal/bot/native ./internal/bot/service ./internal/bot/client`, `cargo test -p dilla-core --test bot_vectors`. Expected: pass, about 970 lines fewer.
- [ ] **Step 5: Commit** `Bot: the removal reader that nothing called is gone`

### Task C3: The event journal goes

**Why:** it holds text for a reader that was removed with Bot v1. While its poll fails, the text stays, and so do messages waiting for their sender's list (`app_pending_history`), for good if the list never comes. Without it a Bot has no use for either.

**Files:**
- Delete: `K/bot_events.rs`, `internal/bot/service/group_event_poller.go` with its three tests and `group_event_rate_limit_test.go`
- Modify: `K/sync.rs` (384, 1152, 1186), `K/fold.rs` (300, 314, 335, 392), `K/removals.rs` (407, 412, 603), `K/trust.rs:824` (the calls into it), `K/bot_identity.rs` (`drop_stored_text` also empties `app_bot_events` and `app_pending_history`), `H/group_adapter.rs:76-77, 614-645`
- Modify: `internal/bot/native/groups.go:104-125, 997-1140`, `internal/bot/service/{actor_authority,moderation_action}.go` (`ModerationActorRoles`, which only the journal's event type fed), `cmd/dillabot/{main,membership_pass,gateway_runtime}.go`
- Test: `KT/client_bot_events.rs` (keeps C1's tests, renamed `client_bot_store.rs`), `cmd/dillabot/{membership_follow,poll_class,poll_degraded,poll_degraded_more,poll_degraded_sustain}_test.go`

- [ ] **Step 1: Failing tests:** `a_bots_store_holds_no_text` runs without draining, and with a message whose sender's list is not known yet. `TestAPollIsMembershipThenSubscribe`: two stages in that order; a failed membership pass ends it, and groups that failed alone do not.
- [ ] **Step 2: Run** `cargo test -p dilla-core --test client_bot_store` and `go test ./cmd/dillabot -run Poll`. Expected: FAIL.
- [ ] **Step 3: Delete.** The two tables stay in the schema, empty, so an older Bot still opens the store. A row whose sender cannot be judged yet is stored as refused, without its text; the Bot's group membership does not depend on it. Group suboperations 18 and 19 become unknown, 20 keeps its number.
  - **Health:** the poll's `events` stage and its "degraded after three failures" mark go with the journal (`noteEventsStage`, `gateway_runtime.go:532`). First check what else they catch. A helper that stopped answering must still turn the Bot unhealthy, through the real command that is sent every minute. If that does not cover it, the mark moves to the `subscribe` stage, which also asks the helper. Write the answer into the commit message.
  - The gateway's `message.deleted` for the Bot stays parsed and unused: the host sends it to every member.
- [ ] **Step 4: Run** Step 2, `go test ./cmd/dillabot ./internal/bot/...`, `cargo test -p dilla-bot-core`, and the whole `dilla-core` suite once, since fold and trust lost calls. Expected: pass.
- [ ] **Step 5: Commit** `Bot: channel messages are no longer queued for a reader that is gone`

### Task C4: Protocol, documents and notes of Part C

**Files:** `protocol/10-community-bot.md:1124-1134, 1175-1176, 1187-1207, 1267-1268, 1300, 1312-1355`, `protocol/08-threat-model.md:200-205`, `protocol/07-versioning.md`, `docs/user/bot-commands.md`, `docs/deploy/README.md:895`, `docs/releases/server/<version>.md`

- [ ] **Step 1: Write.**
  - `10`: the rows and paragraphs of operations 17 and 18 go, with "17 and 18 are reserved; they answer status 1". § Authenticated event journal goes; suboperations 18 and 19 are reserved likewise. In their place: "The Bot is a member of its channels' groups, so it receives and opens their messages, and its keys move on with them. It acts on none of them and stores none of their text: a row keeps its place, sender, kind and id. So a removal or a deletion leaves nothing to clear in the Bot, and the Bot does not read the removal feed." If C3 is left out, the journal's section stays, and the text says that a message's text is held until the next poll has ended, and until its sender's list is known.
  - `08`, at "an operator with root there can read the Bot's state directory and memory": "The state directory holds no text of channel messages; the running Bot's memory holds each while it is opened, and its keys open those that come."
  - `docs/user/bot-commands.md`: "**What the Bot keeps.** The Bot is in its channels, but it only acts on commands. It does not store what people write there." Say that polls, reminders, announcements and the moderation log are stored, since those are given to it on purpose.
  - `docs/deploy`: "Backups of the Bot's state made before this version hold the text of messages from Bot channels. Delete them when you no longer need them."
  - `07`: a behaviour row (Bot and its helper, no version bump).
- [ ] **Step 2: Note:** "**The Bot no longer stores messages.** Until now it kept a copy of what was written in its channels, in its encrypted database, also after a message was removed. It stores none now, and clears what it had when it starts. Older backups of the Bot's state still hold it." Upgrade the Bot with the server, as always.
- [ ] **Step 3: Run** `npm run check:docs`, `npm run check:release-notes`. Expected: pass.
- [ ] **Step 4: Commit** `docs: the Bot stores no message text`

---

## What a person sees

| State | Words | New? |
|---|---|---|
| A deleted account in a server | Gone from the member list. Its old messages stay, under "a former member", or "a deleted account" where a direct message with it says so | existing words, new place |
| Someone else who left a server | "a former member" over their old messages, no longer eight characters | existing words, new place |
| A direct message with a deleted account | Stays, titled "a deleted account" | existing words, new place |
| An owner who tries to delete the account | "the owner must transfer ownership or delete the community" (the server's words for *leave*) | reused |
| A removal that could not be checked | "message removed. This device could not check who removed it." | no |
| The same, once checked | The row of any other removed message | no |

**For a design handoff, not in any task here:** the "Delete account" screen in the desktop. Tasks A3 to A6 give it everything it needs from the server. It has to cover:

- **The proof:** the password and then the second factor; accounts without a password, the factor only. If the second fails, the first stays good for five minutes. An owner's refusal uses up both, so the servers one still owns come first. A code from the authenticator works once, so one just used means a wait of up to 30 seconds.
- **What stays** (messages, files, the encrypted backup) and what goes (the profile picture after about a day). The username is never free again.
- **A lost connection:** the app asks for a session, and `E_ACCOUNT_DELETED` means that it is done.
- **The person's other devices:** their words with that code, and without it.
- **Others:** the words of the table above. The composer of a conversation with a deleted account.

## Left out, and why

- **The channel that waits without end while the group's backlog cannot be read** (`KnownLater::Anyone`, `C/sync/mod.rs:1779`). The channel is closed because its messages cannot be fetched either, and it retries by itself. An end to the wait would show a channel that is known to be incomplete.
- **Line 294's "judge against the list history".** Rejected, rule 5. Its honest causes, clocks that ran wrong, are closed: apps stamp their lists with the server's time.
- **M3** (a device list published between the signer check and the commit, on Postgres). The result is one message marked as unchecked. The fix would add a lock to every list publish, and could deadlock with the community lock the removal holds.
- **M8** (three decoders of the signed list in Go). A clean-up without effect on anyone. Take it when one of the three changes.
- **An account the operator disabled.** Its app says "Connecting…" for good: the host answers `403` "account disabled", and the app takes that for a passing fault (`C/client.rs:2595`). Out of scope here and in quiet-failures, but it is a real gap: the person is never told.
- **A living person who shares no server any more** is still eight characters in a direct message. The host has no word for it, and sending their name needs a rule about who gets it (Decision 5).
- **Op 54 after `dillad admin user delete`** (ruled 2026-12-29: not now). The command is a process of its own and cannot tell the running server, so an open member list shows the person until it is read again. The cheap way, without a table: when the sweep (`internal/ds/reconcile.go`) proposes a Remove for a device whose account is deleted, it hands `GroupRow.CommunityID` to a callback, as `CallEvictor` does for calls, and `dillad` calls `botRoleNotify.Changed(community)` once per community and run. No migration; one read of the account for each proposed Remove. It misses a community in which the person's devices held no leaf, and comes with the first sweep, not at once.

**Found on the way, not looked into further:** after `dillad restore`, a device's place in the removal feed can be ahead of the restored feed. New removals then reuse numbers the device has passed, and it would not read them from the feed. The live `message.deleted` and the deleted row in catch-up still remove the message, unless both were missed. I found no code that resets the place on a new generation. Worth a test of its own.

## Decisions, all nine ruled as recommended (2026-12-26)

1. **An owner who deletes their account.** *Recommendation:* the route refuses, as *leave* does; the operator's command goes on and names the servers left without an owner. Cost: an owner must hand over or delete each server first. The alternative, handing over by itself, gives a server to someone nobody chose.
2. **Delete the sign-in secrets in the same step.** *Recommendation:* yes. The page has promised it, and it is one store function. Cost: after a mistaken deletion nothing can be restored but from a backup, and someone who signed in through an outside provider can make a new account with the same identity.
3. **Task C3, removing the journal.** *Recommendation:* yes, with C1 and C2. It takes out about 2 600 lines, tests included, and makes "the Bot stores nothing" true without a footnote. Cost: it touches the Bot's health signals, so it needs the most careful review of Part C. Without it C1 already removes the lasting copy.
4. **Accounts deleted before this release.** *Recommendation:* the operator runs the command again; the notes say so. Cost: ghosts stay in member lists where nobody does. A job at start would fix all of them, but changes member lists without anyone asking. Until then those accounts are still named by their username.
5. **The username of a deleted account in direct messages.** *Recommendation:* the host sends the mark only. The person asked to be gone, the mark is true, and a name can be added later but not taken back. Cost if wrong: two conversations with deleted accounts look alike until opened. Sending the name is little code, but needs a rule about who gets it: pictures are already kept from people the owner never wrote to (`UsersShareCommunityOrDM`), and a name would need the same. The third way, the app remembering names, needs a new table in its store and fails on a new device.
6. **Password and second factor, both.** *Recommendation:* yes, also when the second factor is a passkey, though a passkey alone signs in. It is the one act with no way back. Cost if wrong: someone who forgot the password but has a passkey cannot delete the account; the operator can.
7. **An account from an outside provider without a password proves its second factor only.** *Recommendation:* accept it and say so in the protocol. Cost if wrong: whoever holds an unlocked computer and the authenticator can delete it. Asking the provider again is a browser round trip and a new kind of proof, a task of its own.
8. **`E_ACCOUNT_DELETED` for the person's own devices.** *Recommendation:* yes. Cost if wrong: one more code in the protocol that no app words differently until the screen is built. Without it the app must say something that is true for both, and cannot tell after a lost connection whether the account is gone.
9. **"a former member" over old messages in servers now, not with the screen.** *Recommendation:* now, because without it Part A turns a deleted person's username into eight characters. Cost if wrong: two people who left look alike in a log, where eight characters told them apart, and someone who has just joined can be called a former member for a moment. Task A7 keeps that short: a live message from an unnamed sender starts one new read of the list. The design may choose other words later; they stand in one function.

## Self-review

- Names used across tasks: `EndMembership`, `AppendMemberEvent` (A1); `DeleteAccount`, `DeleteAccountResult`, `OwnsCommunitiesError`, `DeleteSignInSecrets` (A2); `IssueForDeletion`, `SpendForDeletion` (A3); `AfterAccountDeleted` (A4); `CodeAccountDeleted` (A5); `ListDeletedDMParticipants` (A6); `DmSummary.deleted`, `absent_name`, `dm_title` (A7); `unverified_removals` (B1); `judge_again`, `second_look`, `note_second_look` (B2); `is_bot_store`, `drop_stored_text` (C1, C3).
- Review Focus 1 to 6 are in Tasks A2, A4, B2, B2, C1 and A3. Each row of the attack table that is not marked as a limit has its test in the task it names.
- Not run: every expected failure is from reading. A failure of another kind is a finding, not a number to adjust.
