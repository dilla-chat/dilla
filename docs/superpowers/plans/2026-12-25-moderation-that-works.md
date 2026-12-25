# Moderation that works Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A moderator's removal, a report and an author's delete keep working after the server has pruned the message, a refused removal says why, and a deleted message's files really leave the server.

**Architecture:** The server answers from the `message_fingerprints` row when the `mls_app_messages` row is gone: that row survives the prune and already holds the franking tuple and the author. The desktop client carries the refusal's code to the removal dialog, and gains the job that drains the core's `app_purges` queue (the retired web client had it; the Rust client never did).

**Tech Stack:** Go (`internal/api`, `internal/ds`, `internal/store`), Rust (`core/dilla-core`, `clients/desktop/dilla-client`, `clients/desktop/dilla-desktop`), sqlc for both SQL engines.

**Spec:** the investigation of 2026-12-25, which proved the three defects with tests and file:line. Its findings are summarised in each task below, so a task brief stands alone. `protocol/02` § Retention, `protocol/04` § Franking and `protocol/09` § Reports and § Blobs are the binding documents: the fixes make the code do what they already say.

## Global Constraints

- No migration, no new stored data, no retention change, no wire change (wire stays 10).
- The server keeps nothing it does not keep today. A blob `DELETE` stays the uploading user's only (rulings R29 and R34, `internal/api/blobs.go:813`): no moderator delete of files in this plan.
- An answer for a channel the caller cannot view stays byte for byte the answer for one that does not exist.
- Never log message content, keys, ids, names or paths. Logs carry a class or a code.
- New user-facing text goes in `clients/desktop/strings/en.ts` through the generator, in the file's own style (typographic apostrophes, plain words, no blame, no protocol terms).
- Every server behaviour is tested on SQLite and on the Postgres leg (`DILLA_TEST_PG`), since the two engines have separate SQL.
- Each task updates the user guide and the protocol text it makes true or false.

## Review Focus

1. **A second removal of the same pruned message.** A moderator presses Remove twice, or two moderators do. Expected: the second gets the answer an already removed message gets today, never a 400 from a unique-key failure. Test in Task 1.
2. **A message with no fingerprint row** (stored before commitments existed, or a group kind that writes none). Expected: 404 as today, no panic, no 500. Test in Task 1.
3. **A fingerprint whose `uploader_user` is all zero** (rows from before migration 00061). Expected: the author is taken from the uploader device's user; if that device is gone too, the removal is refused as not found, never accepted with no rank check. Test in Task 1.
4. **A purge that keeps failing** (server down, a blob already gone, the group no longer active). Expected: 404 and a blob's 403 count as done; anything else leaves the row for the next run; the job never spins and never blocks a ready. Tests in Task 3.
5. **A refusal while the dialog was closed and reopened.** Expected: the line belongs to the attempt, is cleared by typing or by a new attempt, and is never shown on another message's dialog. Test in Task 2.

---

### Task 1: The server answers from the fingerprint when the message row is gone

**Why:** the retention sweep runs every minute and deletes every message row at or below the lowest cursor of the group's active member devices (`PruneAppMessages`). With every device online that is 30 to 90 seconds after the last device receives a message. From then on a moderator's removal, a report and the author's server `DELETE` all look the row up with `GetAppMessage` and answer 404. Proven by a test on SQLite: two devices acknowledge, one sweep, then all three routes answer 404.

**Files:**
- Modify: `internal/api/reports.go` (`target`, about line 164)
- Modify: `internal/api/moderation_removal.go` (the lookup about line 259 and what follows it)
- Modify: `internal/store/sqlite/moderation_removals.go`, `internal/store/postgres/moderation_removals.go` (`AcceptModerationRemoval`, about lines 37 to 46) and their queries
- Modify: `internal/ds/message.go` (`DeleteMessage`)
- Test: `internal/api`, `internal/store/storetest` (or where the shared store tests live), `internal/ds`
- Modify: `protocol/02-delivery-service.md` § Retention, `protocol/09-http-api.md` § Reports (about line 2178) and the removal row (about line 476), `protocol/10-community-bot.md` (about lines 1833 to 1838), `protocol/07-versioning.md` (one "behaviour change, no version bump" row)

**Interfaces:**
- Consumes: `store.FingerprintRow` (`internal/store/rows.go`): group, seq, channel, epoch, uploader device, C, T, receive time, franking key id, uploader user, class.
- Produces: no new exported name another task uses. Task 3's client relies on this behaviour: `DELETE /v1/groups/{id}/messages/{seq}` for a pruned message of the caller's own answers success and sends the `message.deleted` notice.

- [ ] **Step 1: Write the failing tests.** One helper sets up "two members, one message, both devices acknowledge, one sweep" and is used by all of them. On both engines:
  - `TestAReportOfAPrunedMessageIsVerified`: the report answers `201` and its stored verdict is "verified".
  - `TestAModeratorRemovesAPrunedMessage`: the removal answers `200`, a row is in `moderation_removals`, and the removals feed lists it.
  - `TestASecondRemovalOfAPrunedMessageAnswersLikeARemovedOne`: the same status and body as a second removal of an unpruned message gets today.
  - `TestARemovalOfAPrunedMessageStillChecksRank`: a moderator who does not outrank the author is refused `403`, exactly as before the prune.
  - `TestARemovalOfAPrunedMessageInAHiddenChannelAnswersLikeNoChannel`: byte for byte the unknown-channel answer.
  - `TestAPrunedMessageWithNoFingerprintIsNotFound`: report, removal and delete answer `404`.
  - `TestAFingerprintWithNoUploaderUserFallsBackToTheDevice`: with an all-zero `uploader_user` the author comes from the device; with the device gone as well, the removal is `404`.
  - `TestAnAuthorDeletesTheirOwnPrunedMessage`: `DELETE /v1/groups/{id}/messages/{seq}` by the author answers success and one `message.deleted` notice goes out; by anyone else it is refused as today.
- [ ] **Step 2: Run them and record that they fail** with 404 (and, for the second removal, whatever the unfixed code answers).
- [ ] **Step 3: Implement.** In each of the three routes, when `GetAppMessage` is not found, read the fingerprint row for `(group, seq)` and continue with its values. `AcceptModerationRemoval` accepts zero updated message rows when the message row is absent and a fingerprint exists, in the same transaction; it looks for an existing removal of `(group, target_seq)` first. One place resolves "the message's tuple and author, from the row or from the fingerprint", and the three routes call it.
- [ ] **Step 4: Run the tests** on SQLite and with `DILLA_TEST_PG` set. Expected: all pass; `go test ./internal/api/... ./internal/ds/... ./internal/store/...` passes.
- [ ] **Step 5: Protocol text.** `protocol/09`: name the pruned case in § Reports and give the removal row its answers. `protocol/02` § Retention: one sentence that the three routes answer from the fingerprint row after a prune. `protocol/10`: acceptance of a removal whose target the instance has pruned. `protocol/07`: the row. `npm run check:docs` passes.
- [ ] **Step 6: Commit** (store, routes, protocol as separate commits).

### Task 2: A refused removal says why

**Why:** `post_proof` maps every definite refusal (a 4xx other than 408) to `Removal::Rejected` and drops the code (`features/moderation.rs`, about lines 703 and 840). The dialog then returns to its question with the reason still typed and no message (`screens/messages/ui.rs`, about lines 1074 to 1079; the retry at about 1144 does the same). A moderator refused for rank, a lost right, a hidden channel or an expired proof sees nothing.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/moderation.rs` (`Removal`, `RemovalOutcome`, `post_proof`)
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs`, `screens/messages/moderation.rs`
- Modify: `clients/desktop/strings/en.ts` and the generated `strings.rs` (through the generator)
- Modify: `clients/desktop/dilla-client/src/features/bot.rs` about line 782 (the hard-coded "The message could not be removed." moves to the string table and uses the same three lines)
- Test: the client's moderation tests and the desktop screen's tests
- Modify: `docs/user/getting-started.md` (the moderator removal section, about lines 1414 to 1416)

**Interfaces:**
- Produces: `Removal::Rejected(Refusal)` where `enum Refusal { NotAllowed, Gone, Other }`: `NotAllowed` for 403, `Gone` for 404, `Other` for every other definite refusal. The enum carries no server text and no id.

- [ ] **Step 1: Write the failing tests.**
  - Client: a first post answered 403, 404 and 400 gives `Rejected(NotAllowed)`, `Rejected(Gone)`, `Rejected(Other)`; 408 and 5xx stay `Unknown`.
  - Screen: after each, the dialog is open with the reason kept and shows exactly the string below; typing in the reason, or a new attempt, clears the line; closing the dialog and opening it on another message shows no line; the line is announced to a screen reader as an alert.
- [ ] **Step 2: Run them and record that they fail.**
- [ ] **Step 3: Implement**, with exactly these strings:
  - `shell.moderation.refusedNotAllowed`: `You can’t remove this message. Your role must be above the author’s, and you need Manage messages in this channel.`
  - `shell.moderation.refusedGone`: `This message is already gone, or you can no longer see the channel. Nothing was removed.`
  - `shell.moderation.refusedOther`: `The server refused this. Nothing was removed. Try again.`
  The line uses the dialog error-line style the app already has (the pins dialog's error line is the pattern), in `color::DANGER`. No new colour or size.
- [ ] **Step 4: Run the tests.** Expected: pass; `clippy -D warnings` for both crates.
- [ ] **Step 5: User guide:** one sentence in the moderator removal section on what a refusal says.
- [ ] **Step 6: Commit.**

### Task 3: A deleted message's files leave the server

**Why:** the delete dialog (`en.ts:505`) and the guide (`docs/user/getting-started.md:1405-1406`, `:1600`) say a deleted message's files are deleted from the server. On applying its own delete the core records the message and its blob ids in `app_purges` (`core/dilla-core/src/client/fold.rs`, about line 317), but nothing in the Rust client drains that queue: `ClientCore::purges` and `purge_done` (`core/dilla-core/src/client/messages.rs:2490`, `:2518`) have no caller. The retired web client's job is kept for reference at `clients/desktop/reference/web-client/client-core/worker/controller.ts:5730-5753` (`purgeOnce`). Proven on the server: 78 hours after a delete another member could still fetch the file; once the uploader's `DELETE` of the blob arrives, it is 404 at once and collected a day later. A moderator's removal records no purge at all (`core/dilla-core/src/client/removals.rs`, `ingest`).

**Files:**
- Create: `clients/desktop/dilla-client/src/features/purge.rs` (the job), declared beside the other features
- Modify: `clients/desktop/dilla-client/src/client.rs` (the triggers), `features/messages.rs` (after an own delete applies; the timed-out author's delete path about line 77 records a purge too)
- Modify: `core/dilla-core/src/client/removals.rs` (`ingest`: record a purge when the removed message is this user's own, before the envelope is blanked)
- Test: `core/dilla-core` unit tests; `clients/desktop/dilla-client/tests/` a two-device test against the test host
- Modify: `docs/user/getting-started.md:1405-1406`, `:1414-1416`, `:1600`; `protocol/04-envelope-and-franking.md` about lines 177 to 179 if its wording needs the moderator case

**Interfaces:**
- Consumes: `ClientCore::purges() -> Result<Vec<u8>, ClientError>` (rows of group, seq, channel, blob ids), `ClientCore::purge_done(group_id: &[u8; 16], seq: u64)`; the client's existing blob `DELETE` call (`features/attachments.rs`, about line 1011) and message `DELETE` route (`http/routes.rs`); Task 1's behaviour for a pruned message.
- Produces: `purge::run_once(&Client) -> PurgeReport { done: usize, left: usize }`, called after a ready and after an own delete or a removal of an own message applies. It logs a count and a class, nothing else.

- [ ] **Step 1: Write the failing tests.**
  - Core: `a_removal_of_my_own_message_records_a_purge_with_its_blob_ids`; `a_removal_of_someone_elses_message_records_none`.
  - Client, two devices and the test host: `an_authors_delete_removes_the_files_from_the_server` (after the delete, the other member's fetch of the blob is 404 and `purges()` is empty); `a_moderators_removal_is_cleaned_up_by_the_authors_device`; `a_purge_queued_before_this_version_is_drained_on_the_first_ready` (a row placed in `app_purges` before start); `a_purge_that_fails_stays_queued` (server answers 503: the row stays, `left == 1`, and the next run finishes it); `a_missing_message_or_blob_counts_as_done` (404 on the message, 404 or 403 on a blob).
- [ ] **Step 2: Run them and record that they fail.**
- [ ] **Step 3: Implement the job:** for each queued row, in order: skip a group that is not active; ask the server to delete its copy of the message; delete each blob reference; then `purge_done`. 404 on either and 403 on a blob count as done. Any other failure leaves the row and ends this run. One run at a time; a second trigger while one runs asks for one more run after it, not a parallel one. It never runs on the UI thread and never holds a lock across a request.
- [ ] **Step 4: Run the tests.** Expected: pass; `clippy -D warnings` for `dilla-core` and `dilla-client`.
- [ ] **Step 5: Words.** The guide's two delete passages stay as written (they are now true). The moderator removal passage gains: the message is hidden for everyone at once; its files leave the server when the author's app next connects. `npm run check:docs-shots` passes.
- [ ] **Step 6: Commit** (core, client job, documents as separate commits).

### Task 4: Release notes and the decision left open

**Files:**
- Modify: `.superpowers/sdd/2026-12-24-honest-labels-smooth-releases/backlog.md` (the note for the next server and desktop release notes)
- Modify: `docs/design/moderation-handoff/README.md` (§ on removing a file: state the open decision)

- [ ] **Step 1:** Add to the backlog's "next release notes must name" list: removal, report and delete work after the server pruned the message (server); a refused removal says why, and a deleted message's files now leave the server, including deletes made before the update (desktop).
- [ ] **Step 2:** In the handoff's section on a moderator removing a file, state the decision that is the owner's: a moderator deleting files directly is the only certain way, and it tells the server which files went with a removed message, which rulings R29 and R34 chose not to do. Until then a removal hides the message at once and the files leave when the author's app connects.
- [ ] **Step 3: Commit.**

### Task 5: Your own messages on your other devices

Added 2026-12-25 after Task 2's fix round found it: the message log and the thread pane offer neither Edit nor Delete on a message you sent from another of your devices, and `/edit` refuses it, because `own` in `clients/desktop/dilla-client/src/state/messages.rs` compares the sending device. The user guide says you can edit from any of your devices, and the core's send check, the fold (`protocol/04`: "from any of the author's devices") and the server's `DeleteMessage` all decide by user. `/delete` already does the ordinary delete there (commit `9690a5a4c`).

**Files:**
- Modify: `clients/desktop/dilla-client/src/state/messages.rs` (how an item knows it is the viewer's), the screens that read it (`clients/desktop/dilla-desktop/src/screens/messages/`, `screens/threads/`), `clients/desktop/dilla-client/src/features/bot.rs` (`/edit`), tests beside each, `docs/user/getting-started.md` only if a sentence is wrong.

**Interfaces:**
- Produces: on a message item, two facts instead of one: `own: bool` stays "sent from this device" where the code needs exactly that (outbox keys, retry and discard of a pending post, anything that is about this device's outbox), and a new `mine: bool` = "sent by the signed-in user from any device". Edit and Delete, in the log, the thread pane and `/edit`, are offered on `mine`.

- [ ] **Step 1:** list every reader of `own` (`git grep -n "\.own\b"` in the client and desktop crates) and decide for each, in a table in the report, whether it means "this device" or "this user", with the reason. Anything about the outbox, retries, read position or keys stays on the device; affordances to edit, delete, or style the row as yours go to the user.
- [ ] **Step 2: failing tests.** In the client: a stored message whose sender is the viewer's user on another device has `mine == true` and `own == false`; another user's message has both false. In the desktop: such a message offers Edit and Delete in the log and in the thread pane, and `/edit` targeting it is accepted. A message sent by a Bot or by another user offers neither.
- [ ] **Step 3:** implement; an edit made from device B of a message sent from device A goes through the core's ordinary edit path (no new wire field). Prove with the existing core or client test style that such an edit folds on a third member's device (find the fold's rule and the test that pins "from any of the author's devices"; if none pins it, add one in the client's test tier that already drives two devices of one user, if such a tier exists; otherwise say what is unproven).
- [ ] **Step 4:** what must not change: "remove for everyone" on your own message still follows the rank rule (it is not offered on your own message; the ordinary Delete is); the row's look (alignment, colour) if it depends on `own` today: decide by the Signal design (own messages look the same from any device) and say what changed for the eye.
- [ ] **Step 5:** tests, clippy `-D warnings`, docs checks; commit.

### Task 6: A member's role-panel actions arrive in order

Added 2026-12-25 after Task 1's re-review confirmed it by running: on a self-role panel, un-react followed by a replay of the older react grants the role again. The server keeps no "last applied" sequence per member and panel entry (a server fix needs a migration, which this plan forbids), and the desktop client stores each pending panel action as its own setting and, after a reconnect, replays them in the settings' key order, which is not the order the person acted in (`clients/desktop/dilla-client/src/features/role_panels.rs`, `on_ready` → `pending_of` → `submit`). Until Task 1 the server's 403 for a pruned event hid most of this.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/role_panels.rs` and its tests. Read `protocol/10` (self-role panels) first.

**Interfaces:**
- Consumes: `PendingAction { …, event_seq: String, … }`, `pending_of(settings) -> Vec<(String, Option<PendingAction>)>`, `on_posted`, `on_ready`, `submit`, `schedule`.
- Produces: no new public API. Two rules: (1) at most one stored action per (panel message, emoji) for this device: storing a newer one (higher `event_seq`) replaces the older; an older one arriving late is dropped; (2) stored actions are sent one at a time in ascending `event_seq`, and a later action for the same (panel message, emoji) is never sent while an earlier one is still in flight or waiting for a retry.

- [ ] **Step 1: failing tests** (the module's existing test style): (a) react then un-react stored while offline: after ready, only the un-react is sent; (b) react, un-react, react: only the last is sent; (c) actions on two different emoji of one panel are both sent, in `event_seq` order; (d) an action in flight when a newer one for the same entry is stored: the newer is sent after the first settles, never before, and a retry of the older is not armed after the newer is stored; (e) `pending_of` returning the keys in reverse or shuffled order gives the same sends; (f) an older action stored after a newer one (out-of-order `on_posted`) is dropped.
- [ ] **Step 2:** implement. The setting key: if it already identifies the entry (panel message + emoji), rule 1 is a replace; if it identifies the event, change it to identify the entry and delete stored actions under old-style keys for the same entry when a newer one is stored (old rows from before this change must still be read, ordered and sent). Rule 2: one queue per client, ordered by `event_seq`; the existing `jobs` and `retries` maps must not allow two sends for one entry.
- [ ] **Step 3:** what the server answers for a superseded action no longer matters, but a refusal that deletes the stored action (`on_refusal`) must delete only that action, never a newer one stored under the same entry meanwhile (compare `event_seq` before deleting). Test.
- [ ] **Step 4:** client lib tests for the module, clippy `-D warnings`; if `protocol/10` describes what a client does with pending panel actions, make it true; `npm run check:docs`. Commit.

### Task 7: A warning's case reaches the moderation log

Added 2026-12-25. A scout traced "warn a member" end to end (`.superpowers/sdd/2026-12-25-moderation-that-works/scout-warnings.md`, by reading): the desktop client stages the reason in the core, posts only the request id, marks the row accepted and stops. Nothing uploads the sealed case to the Bot, nothing settles the row, nothing resumes. So the reason never leaves the moderator's device, the toast "case delivery is pending and will retry" is always shown and never true, "Warning sent to the moderation log" is unreachable, and after 32 stored warnings on one device every further warning is refused for good (`E_CORE_LIMIT`; refused and failed posts count too). `protocol/09` (the warning route), `protocol/10`, the dialog strings, the Bot and the core functions all assume the upload; the old browser client did it (`a968333fc^:packages/client-core/src/worker/controller.ts:1841-1866`, `:5527-5552`). This is a porting gap. No server, Bot, wire or schema change.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/moderation.rs` (`warn` `:492-585`; the removal twins `sealed_evidence` `:844-878`, `upload_evidence` `:880-901`, `evidence_stored` `:903-920`, `retire_unsent` `:965-973`, `retires` `:986-995`, `resume_removal_evidence` `:1346-1410`), `clients/desktop/dilla-client/src/client.rs` (the resume spawn near `:3329-3336`), `core/dilla-core/src/client/moderation.rs` (retiring an unaccepted or over-age warning row; exports), `clients/desktop/dilla-desktop/src/screens/commands/builtins.rs` (`/warn`, `:307-321`), `clients/desktop/dilla-desktop/src/screens/members/mod.rs` (`:1496-1522`), `clients/desktop/dilla-desktop/src/strings.rs` (`:1192-1203`), `protocol/10` (`:774`, `:1936-1937`), `docs/user/`.
- Test: `core/dilla-core/tests/client_moderation.rs`, client lib tests beside `moderation.rs`, a host test with a real `dillad` and its Bot (the removal host tests show how).

**Interfaces:**
- Consumes: core `ensure_manual_warning_evidence_request`, `complete_manual_warning_evidence`, `mark_manual_warning_accepted` (exist; the first two have no app caller), `EvidenceOutbox::make_room` (from `1e8cea6ca`), the removal path's upload and resume.
- Produces: `Moderation::warn` returns `Evidence::Accepted` when the Bot stored the case, `Pending` when the instance accepted the warning and the case is still owed, as removal does. A resume of owed warning cases after every ready. No second copy of the upload, settle, retire and resume logic: the removal functions become generic over the kind of evidence (removal, warning), or both call one shared core; a reviewer must not find two near-identical 50-line functions.

Rules (rulings; each is one line in the ledger):
1. After the instance's receipt: reserve the evidence request id, seal the case (the reason; a warning has no message proof), upload it to the Bot, and on the Bot's "stored" complete the row (state 2). On "rejected": retire the row and tell the moderator (a toast that names the cause code), never loop.
2. A warning the instance definitely refused (403, 404, 409 with a final code, 422) retires its row at once. A post that failed without an answer keeps its row for the retry the dialog offers in this session only.
3. At the first ready of a session: rows in state 0 (never accepted) from an earlier session are retired, never posted: a warning must not be issued hours or days late. Rows in state 1 upload their case if `accepted_at` is less than 90 days old (the Bot refuses older ones), else retire. This also frees devices that are locked out today; the test seeds 32 state-0 and state-1 rows of mixed age and asserts a 33rd warning then works.
4. A community without a Bot, or whose Bot lacks the warnings capability: there is nowhere for the case to go. The warning is still recorded by the instance (its audit row); the row is retired after the receipt, and the dialog says so before and after (strings below). Find how the removal path decides "no Bot" and use the same test.
5. Nothing about a warning is logged beyond what removal logs today (no ids, no names, no reason).

Strings (exact; `strings.rs` and the string table's source of truth, with the guard tests updated):
- body, with a Bot: keep "The warning will be added to the moderation log. Its case is private to moderators and retained for 90 days." and add the sentence " {name} is not notified."
- body, without a Bot: "This server has no Bot, so there is no moderation log. The warning is recorded for the server's administrators without its reason. {name} is not notified."
- done (now reachable): keep "Warning sent to the moderation log for {name}."
- pending (now true): keep "Warning accepted for {name}; case delivery is pending and will retry."
- done, without a Bot: "Warning recorded for {name}."
- `/warn`: the same three outcomes, not "{name} was warned." for all.

- [ ] **Step 1: failing tests.** Core: an unaccepted row from an earlier session is retired; an accepted row older than 90 days is retired; the 32 limit counts only rows still owed. Client lib (scripted socket, as the removal tests): warn → receipt → sealed upload sent → "stored" → row state 2 and `Evidence::Accepted`; upload refused → row retired, the returned outcome says rejected; upload unanswered → `Pending`, and the next ready sends it again with the same evidence request id; a definite refusal of the warning retires the row; no Bot → row retired, outcome "recorded"; 33 warnings in a row with a working Bot all succeed; the lockout case of rule 3.
- [ ] **Step 2:** implement in the client by generalising the removal path (rule: no second copy). Spawn the warning resume beside the removal resume in `client.rs` (check `git status --short` on that file first).
- [ ] **Step 3:** core: the retire functions and their exports.
- [ ] **Step 4:** desktop: the three outcomes in the dialog and in `/warn`; strings; the string guard tests.
- [ ] **Step 5: host test** on a real `dillad` with its Bot: a moderator warns a member; the Bot's moderation list then holds one manual case, and opening it as a moderator shows the reason; a second device of the moderator sees the same case. State what the list row shows for "Member" and "By" (the scout says the Bot's list rows carry neither and the app draws "Member" and an empty "By": that is a separate, parked item; do not change the Bot or the wire here).
- [ ] **Step 6:** `protocol/10` `:774` and `:1936-1937` made true; `docs/user/` says what a warning does: recorded, its case in the moderation log for moderators for 90 days, the member is not told, and what happens without a Bot. `npm run check:docs`, `npm run check:log-privacy`, clippy `-D warnings` on the three crates. Commit (core; client; desktop and strings; documents).
