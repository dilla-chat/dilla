# Edits without their message Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Line numbers are those of `771e68570`** (branch `fix/unlinked-edits`). A task moves the numbers of the files it changes, so later tasks go by the names.

**Goal:** The text of an edit never leaves a device without the message it belongs to, a device keeps no copy of such an edit that another device sent it, and a message the instance deleted does not come back from an older copy.

**Architecture:** One predicate in the Rust core, "the edit's message is shown here", decides what the history bundle and the archive writer may take. The bundle's importer applies the same predicate after its last entry, and the desktop client applies it to restored and shared copies once a restore is over. `message.deleted` for a message this device does not hold is remembered by its seq. At open, the core applies an author's delete that an older client stored for a hidden message but could not apply.

**Spec:** "What happens today" below, and `protocol/04` § Semantics and § Franking (joiner check), `protocol/06` § Archive, § Restore and § History bundle, `protocol/08` (new-member history, the history archive), `protocol/10` (unverified removal, and the list of text that outlasts a deletion). Task 8 changes them.

## What happens today

Paths are in `core/dilla-core/src/client/` unless they say otherwise. "Unlinked edit": a stored type-1 row whose `reply_to` resolves to no message here (`fold::resolve`, `fold.rs:41`). All of this was read, not run.

**What leaves a device**

| Way out | What it takes | Where |
|---|---|---|
| History bundle, to a newcomer | rows with status 0, an envelope, a sender, type 0 to 6, `seq > 0`, inside the depth, not in `app_purges`; newest first, until 10 000 entries or the byte budget | `take`, `history.rs:87-179` (SQL `97-106`, caps `117` and `155`) |
| Archive, to the account's own devices | the same status, envelope and sender test, provenance 0 or 2, not archived, any type but 7 and 8; and every deleted row as an entry without content | `take_rows`, `archive.rs:386-459` (SQL `389-400`); the same test again in `archive_pending_bytes`, `archive.rs:1124-1166` (SQL `1127-1136`) |

Neither looks at an edit's target. `protocol/10:1977-1982` states the leak as a known limit: "Like any stored envelope, such an edit goes into the account's archive and into history that a member shares."

**When the leak exists**
- The *instance* deleted the message before this device read it: a moderator's removal, or the author's delete when its type-2 envelope is missing here. The message comes as a deleted row with no id (`sync.rs:230`), its edit decrypts and is stored with status 0 and its text, and both ways out take it. (Exception: this device's own upload keeps its id, `sync.rs:188-229`.)
- A verified removal was read from the feed first, and the message is this device's own upload, a pruned row or a deleted one: the row is stored without an id (`sync.rs:235-238`).
- The message was pruned (`sync.rs:239-245`), failed to decrypt, or was sent before this device joined.
- The message was removed or deleted here before the archive brought its copy, which is skipped whole. This is neighbour a below.

**When it does not**
- An ordinary delete by the author. The type-2 envelope names the message id, so the fold blanks the author's edits even when the message was never held (`fold.rs:284-349`), and a row without an envelope is not taken.
- A message this device held when it was removed: `delete_checked` blanks its edits (`removals.rs:358-371`).
- A live message that decrypts after its verified removal was read: it is stored deleted *with* its id (`sync.rs:1097-1117`), so its edits are found and blanked.

**What an importer does with an edit whose target it lacks**
- Bundle: `import_entry` (`history.rs:1229-1318`) never looks at the target. The fingerprint row outlives the deletion (`protocol/02` § Retention), so the edit passes every check and is stored as provenance 2.
- Archive: `restore_entry(c, entry)` (`archive.rs:740-916`) stores it as provenance 1 or 2. That is on purpose: chunks are imported by descending number over all devices (`clients/desktop/dilla-client/src/account/archive.rs:1181`), so an edit often comes before its message (`protocol/06` § Restore: "in any order").
- A shared edit counts only on a shared message, never on a live or restored one (`provenance <= ?5`, `fold.rs:237`).

**How long it lives.** Without limit. What can remove or blank one: the message arrives and is deleted; the author's type-2 envelope; a deletion of the edit's own seq; the sender's device being refused (`trust.rs:823`). Nothing works by age, at the end of a feed read or at open, and rows of `app_messages` are never pruned on the device. `app_awaiting_kind` holds only long type-0 bodies, and `app_pending_history` holds an edit until its sender's list decides. Neither the archive nor a bundle reads those two tables.

**Can it be told apart from an edit that came early?** Not in general. An edit names a message id; a deleted row and a removal entry name a seq; nothing on the device joins the two. "Every row below the edit is here" would settle it, but:
- messages and handshakes share one seq counter (`protocol/02`, role 2) and only 64 handshakes are kept, so a hole says nothing;
- a device does not store where it began reading a group;
- the archive or a member's bundle can still bring a message from before that point.

The archive's copy of a removed message does carry the id, but using it is wrong: see neighbour a.

**What the sender knows that the receiver cannot.** The sender knows whether it shows the message right now, which is all the rule needs. The receiver sees a fingerprint without a type, so to it a withheld edit is a gap like any other. The *moderator's* client knows the message id, but the signed removal does not carry it (owner decision B).

**`message.deleted` for a message that is not held.** `message_deleted` (`sync.rs:708-749`) calls `delete_checked`, which answers `None` without a row (`removals.rs:350-352`), and nothing is stored. An older chunk or a bundle can then bring the message with its text. It is shown, and from there it can go into the next bundle. The order test skips these orders as `unheard` (`removals.rs:1049`, `1068-1070`). `protocol/04` says already that a deletion "applies whichever of the two arrives first".

**An older client on a newer store (M3).** Checked against the tag `desktop-v0.2.0-alpha.48`: it opens a store that holds `app_removal_held` and ignores the table. For a message that is hidden there it leaves:

| Deletion it processed | Trace in the store | Can the next open use it? |
|---|---|---|
| Author's delete | the type-2 row, status 0; its fold returns early on status 2 | yes: Task 7 |
| Verified removal of the same seq | an `app_removal_entries` row with a later revision | **no, see below** |
| `message.deleted`, or a deleted row | none | no |

Judging the later entries again at open would not be safe. Since `c6b95cf31`, `ingest_unchecked_removal` (`mod.rs:102`) applies an entry as unchecked *although* the list at hand vouches for its signer, because the client could not learn whether a newer list revokes them. Such an entry is stored exactly like one that alpha.48 verified: the table has no verdict column. That would wipe a message on a word the client had refused. So a later entry changes nothing at open; its text stays set aside, unseen and unshared.

## The four neighbours

| | Verdict | Why |
|---|---|---|
| **a.** The message was removed before the archive brought it, so its edit keeps its text | **In: Tasks 1, 2 and 5** | A restored or shared edit is removed once the restore is over; a live one stays but cannot leave. No row gets an id from the archive: the copy may be a repeat of another message, and naming the row by it took that message's edits in both orders (`02b0eca77`; pinned by `an_archive_entry_for_a_deleted_row_changes_no_other_message`). In the 60 plain orders this clears all 36 where the edit is restored; the 24 left have a live edit. |
| **b.** A late edit of a deleted message is blanked, also when the deleted row is a repeat (`fold.rs:384-396`) | **Out** | Until the original is here, the device cannot tell a deleted repeat from the deleted message, and keeping the text would break "no text left". Keeping it would not even help when the repeat is live and the original restored: the live row stays the target (`RESOLVE_SQL` orders by provenance). *Effect:* only when both are restored copies, the repeat alone was deleted, the edit came after that and the original last, the original shows as edited and empty. That is wrong, but no old text passes as current. Another member's edit never counts, so blanking it loses nothing seen. |
| **c, first half.** `message.deleted` for an unheld seq records nothing | **In: Task 4** | A removed message comes back *shown*, and can be shared again. The fix is one row in a table that exists. |
| **c, second half.** Dropping a waiting long post skips the `close_gap` its release would have made | **Out** | No text is involved. A line "Some earlier messages weren’t shared" stays where the post was, until a later import covers that seq. `restore_entry` closes no gap for any restored row, so the fix belongs with that, not here. |
| **d.** A long post from the archive whose author's delete comes only from shared history is stored and shown | **Out: owner decision A** | It follows from the rank rule (R52: a shared fold never changes a restored row) and holds for short posts too. Letting a shared delete hide a restored message changes what people see, on another member's word. |

## The rules

1. **Exporter.** An edit goes only when its message, by the same author and with a lower seq, is shown on this device (status 0); in a history bundle, only when that message goes in the same bundle.
2. **Importer.** After the last entry of a bundle, a stored edit whose message is neither shown here nor waiting for its sender's list or attestation is removed again and counted as dropped. Restored and shared copies meet the same test when no restore is owed.
3. **In the device's own store.** A copy (provenance 1 or 2) lives until the import or the restore that brought it is over. A live edit (provenance 0) is kept, cannot leave the device (rule 1), and is counted.
4. **The instance's deletion of a message that is not held** is remembered by its seq and keeps every copy of it out.

**Where the two aims conflict, and what was chosen**

| Case | Chosen | Cost |
|---|---|---|
| The sharer shows the message, but it is outside the depth or past the size cap | the edit stays (no screen of the newcomer would show it) | one more "Some earlier messages weren’t shared" line, near the oldest end |
| This device has the edit but never got the message; another device of the account has the message but missed the edit | the edit waits, un-archived | that other device, or one restored from its chunks, shows the message's **old text with no sign**. It heals when this device gets the message. Chosen because this device cannot tell a removed message from a missing one |
| A live edit without its message, in the device's own store | kept | text of a removed message can stay in the encrypted store for good. Removing it by age would make a message that the archive still brings show its old text with no sign |
| A restored edit was removed after the restore, and its message then comes **live** | removed | the feed serves the edit live too. Only if that copy fails to decrypt does the message show its old text |
| A shared edit of a message this device holds live or restored: it does not count here, so this screen shows the older text | it **travels**, since the message is shown and goes too | none for privacy; withholding it would show the newcomer the old text with no sign |
| An earlier edit that a later one replaced | travels, as today | the newcomer's device holds an older text of a message that is shown |

**Two versions side by side.** No wire or schema bump: no route, body, frame, entry layout, error code or table column changes, and the one new index is additive.

| Exporter | Importer | Result |
|---|---|---|
| new | old | the edit is not in the bundle or chunk; the old client shows at most the gap line |
| old | new | the edit is refused at the end of the import (bundle) or removed after the restore (archive) |
| old | old | as today |

Chunks that an old client already wrote keep the edit: they cannot be changed. Only the account's own devices can open them, and a new client removes the edit after each restore. A bundle from an old sharer that holds nothing but such edits leaves no shared row, so `history_held` does not call it imported and the client may import it again at a later start; the result is the same each time.

## Each way out, and the test that fails today

| Text that leaves, or stays when it should not | Test | Task |
|---|---|---|
| Edit of a removed message, in a bundle | `an_edit_of_a_message_this_device_never_had_is_not_shared`; the order test's `leaves` | 1 |
| Edit whose message is too old or too large for the bundle | `an_edit_goes_only_in_the_bundle_that_carries_its_message` | 1 |
| Another member's edit, which nobody ever saw | `someone_elses_edit_of_a_shown_message_is_not_shared` | 1 |
| Edit of a removed message, in an archive chunk | `an_edit_waits_for_its_message_before_it_is_archived`; the order test's `leaves` | 2 |
| Edit from an old sharer, kept by the newcomer | `an_imported_edit_without_its_message_is_not_kept` | 3 |
| Edit of a long post that the attestation then refuses | `an_edit_of_a_waiting_message_shares_its_fate` | 3 |
| A message deleted before it was held, back from an older chunk | `a_deletion_of_an_unheld_message_keeps_its_archive_copy_out`; the order test without `unheard` | 4 |
| An edit deleted before it was held, that an unchecked entry names too | `the_instances_word_on_an_unheld_row_outranks_an_unchecked_entry` | 4 |
| Restored edit of a removed message, kept for good (neighbour a) | `a_finished_restore_keeps_no_copied_edit_without_its_message`; the end of the order test | 5, 6 |
| Text set aside although the author's delete is stored | `a_delete_an_older_client_stored_applies_at_the_next_open` | 7 |

**Looked at and left out**
- *A Bot's queue* (`bot_events::record_accepted`) gets a live edit whose message its device lacks. It is that Bot's own live mail on its own host, and no other member's store gets it.
- *Reports, removal evidence and attachments* start from a message the person sees (type 0, status 0), never from an edit.
- *The author's own queued edit.* `send_prepare` refuses an edit of a deleted message (`messages.rs:2014`), but `send_encrypt` does not look again, so an edit written offline is sent although the message was removed meanwhile. It is a live upload by its author, not a copy, and the fix must decide what the app does with the queued row. It needs its own change; this plan makes sure that no receiver passes it on.
- *Reactions* to a removed message still travel with their emoji, as today.
- *A frame for a group this device is not in yet* is refused (`E_CORE_NOT_FOUND`) and not remembered. The deletion entry of another device of the account covers the archive, and a sharer's own deleted row covers a bundle.

## Global Constraints

- No log line carries content, ids, names or device names: counts and fixed codes only.
- `removals::delete_checked` → `removals::wipe` stays the only place where text of a deleted message is wiped. Rule 2 removes a *copy whose message is unknown*; it is not a deletion, writes no deletion entry, and lives in its own module.
- `a_checked_deletion_leaves_no_text_in_any_order` and `an_unverified_removal_keeps_the_text_in_any_order` in `removals.rs` are extended, never loosened: no order leaves the matrix and no assertion goes. Their stores have no identity, so nothing they call may use `ClientCore::own`.
- No wire bump, no store schema bump.
- Core commands: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-core --locked --all-features <filter>`. Client commands: the same with `-p dilla-client`.
- Commits name files, never directories, and end with the session's attribution lines.

## Order

| Task | Needs | Can run beside |
|---|---|---|
| 1 Bundle exporter | none | 8 |
| 2 Archive exporter | 1 | **3**, 8 |
| 3 Bundle importer | 1 | **2**, **4**, 8 |
| 4 `message.deleted` for an unheld seq | 2 (same test files) | **3**, 8 |
| 5 Core: remove unlinked copies | 3, 4 | 8 |
| 6 Client: call it | 5 | **7**, 8 |
| 7 Author's stored delete at open | 5 | **6**, 8 |
| 8 Protocol pages and notes | none (the wording is fixed below); merge it last | all |

Pairs in bold touch no common file. Each task is one commit and one review.

## Review Focus

1. **An edit of a Bot's long message that waits for the Bot's attestation.** The message is in the import but in no row. The edit must stay, and must go if the attestation then refuses the message. Task 3.
2. **An edit inside the depth of a message outside it, or cut off by the size cap.** The sharer shows the message, the newcomer never gets it. Task 1.
3. **Only unlinked edits wait for the archive.** `archive_pending_bytes` must say 0, or the writer finds a chunk due on every tick and builds none. Task 2.
4. **A restore that is not over.** Some chunks still wait for a group, or the app restarted half-way. Removing copies then loses edits whose message is in the next chunk. Task 6.
5. **Judge first, then remove.** An edit's row can be what makes a later type 0 a repeat (`RESOLVE_SQL`), so removing while judging makes the result depend on the row order. Task 3.

---

### Task 1: A history bundle carries an edit only with its message

**Files:**
- Create: `core/dilla-core/src/client/unlinked.rs`; modify `core/dilla-core/src/client/mod.rs:5-32` (`mod unlinked;` after `mod trust;`)
- Modify: `core/dilla-core/src/client/history.rs:68-179` (`Taken`, `take`), doc comments at `77-86` and `313-331`
- Modify: `core/dilla-core/src/client/removals.rs` (tests: the two order tests, `1034` and `1346`)
- Test: `core/dilla-core/tests/client_history.rs` (after `edits_and_deletes_travel_as_their_own_entries`, which ends at line 1059)

**Interfaces:**
- Produces, in `unlinked.rs`:

```rust
/// The seq of the message that the edit at `seq` by `sender` names, when this device shows it and the edit can count on
/// it: `fold::resolve` answers it with status 0, the same author and a lower seq.
pub(super) fn shown_target(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    seq: u64,
    sender: &[u8; 16],
    target: &[u8; 16],
) -> Result<Option<u64>, StorageError>;
```

- Produces, in `history.rs`: `#[cfg(test)] pub(super) fn bundle_seqs(c: &rusqlite::Connection, group: &[u8; 16]) -> Vec<u64>` (the seqs `take` takes with `since` 0 and a budget of `BUNDLE_MAX_PLAINTEXT`, read back from `Taken::entries` with `decode_entry`; empty for its `E_CORE_NOT_FOUND`).

- [ ] **Step 1: Write the failing tests** in `client_history.rs`:

```rust
const FIRST: [u8; 16] = [0x51; 16];

/// What a bundle of GROUP carries, newest first.
fn carried(me: &mut Core, depth_days: i64, max_part: u64) -> Vec<u64> {
    let b = try_build(me, &[GROUP], depth_days, max_part).expect("history_bundle_build");
    bundle(&b).2.iter().map(|e| e.seq).collect()
}

/// A message with `body`, an edit of it, and a later message; `me` has read none of them yet.
fn edited(body: &str) -> (Relay, Core, RawPeer, [u64; 3]) {
    let (_i, mut relay, me, mut peer) = start();
    let sent = [
        (fold_envelope(FIRST, EnvelopeType::Message, None, body), 0),
        (fold_envelope([0x52; 16], EnvelopeType::Edit, Some(FIRST), "second words"), 1),
        (fold_envelope([0x53; 16], EnvelopeType::Message, None, "still here"), 0),
    ];
    let seqs = sent.map(|(env, class)| post(&mut peer, &mut relay, &env, class));
    (relay, me, peer, seqs)
}

/// The instance removed the message before this device read it: the edit is stored, with its text, and stays here.
#[test]
fn an_edit_of_a_message_this_device_never_had_is_not_shared() {
    let (mut relay, mut me, _peer, [message, edit, later]) = edited("first words");
    relay.delete_message(message);
    me.sync(&relay);
    assert_eq!(stored(&me, edit), (0, String::new(), Some(1)));
    let body: String = me
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT body FROM app_messages WHERE seq = ?1", [edit as i64], |r| r.get(0))
        .expect("the edit");
    assert_eq!(body, "second words", "the device holds the text");
    assert_eq!(carried(&mut me, -1, 1 << 20), vec![later]);
}

/// The message is shown here but does not go: it is older than the depth, or the next one past the size cap.
#[test]
fn an_edit_goes_only_in_the_bundle_that_carries_its_message() {
    let (relay, mut me, _peer, [message, edit, later]) = edited("first words");
    me.sync(&relay);
    assert_eq!(carried(&mut me, 7, 1 << 20), vec![later, edit, message]);
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET recv_ts = ?2 WHERE seq = ?1",
            rusqlite::params![message as i64, (NOW - 8 * DAY) as i64],
        )
        .expect("an old message");
    assert_eq!(carried(&mut me, 7, 1 << 20), vec![later]);

    let (relay, mut me, _peer, [_, _, later]) = edited(&"a".repeat(3_000));
    me.sync(&relay);
    // Ten parts of 100 bytes: room for the two short entries, not for the long one.
    assert_eq!(carried(&mut me, -1, 116), vec![later]);
}

/// Another member's edit never counts, so nobody sees that it travels: it does not.
#[test]
fn someone_elses_edit_of_a_shown_message_is_not_shared() {
    let (relay, mut me, _peer, [message, edit, later]) = edited("first words");
    me.sync(&relay);
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET sender_user = ?2 WHERE seq = ?1",
            rusqlite::params![edit as i64, me.user.as_slice()],
        )
        .expect("another author");
    assert_eq!(carried(&mut me, -1, 1 << 20), vec![later, message]);
}
```

In `removals.rs`, both order tests check after **every** event, not only at the end:

```rust
/// Unless the message is shown, no bundle takes its edit.
fn leaves(store: &Store) -> bool {
    let bundle = store.core.read(|c| Ok(super::super::history::bundle_seqs(c, &G))).expect("read");
    bundle.contains(&E)
}
// after each `store.run(*event)` in both tests:
assert!(store.message() == 0 || !leaves(&store), "{order:?} after {event:?}");
```

- [ ] **Step 2: Run** with the filters `client_history` and `in_any_order`. Expected: `bundle_seqs` does not exist, so first add it alone; then the three new tests fail with the edit's seq in the list, and `a_checked_deletion_leaves_no_text_in_any_order` fails on an order in which the edit is stored before the message.
- [ ] **Step 3: Implement** `shown_target` with `fold::resolve`. In `take`:
  - select `m.type` and `m.reply_to` too, and skip a type 1 with no `shown_target` before it is measured against the caps;
  - after the walk, leave out each edit whose `(group_id, target seq)` was not taken. The caps apply to the walk, so an edit left out here has used its room, and the bundle can be a few entries short of a cap;
  - `count`, `lo` and `hi` describe what is left. Nothing left is `E_CORE_NOT_FOUND`, as for an empty depth;
  - keep each entry's byte range rather than a second copy of up to 64 MiB.

  Deletes, reactions and pins go as before: a delete must reach the newcomer, since it blanks edits. The doc comments of `take` and `history_bundle_build` say the rule.
- [ ] **Step 4: Run** the same filters. Expected: pass, with `edits_and_deletes_travel_as_their_own_entries` and the cap tests unchanged.
- [ ] **Step 5: Commit** `unlinked.rs`, `mod.rs`, `history.rs`, `removals.rs`, `client_history.rs`: `core: shared history carries an edit only with its message`.

### Task 2: The archive takes an edit only once its message is here

**Files:**
- Modify: `core/dilla-core/src/client/archive.rs:378-459` (`take_rows`), `1119-1166` (`archive_pending_bytes`), doc comment at `1044-1056`
- Modify: `core/dilla-core/src/client/removals.rs` (tests)
- Test: `core/dilla-core/tests/client_archive.rs` (after `pending_bytes_are_the_entries_a_chunk_would_carry`, line 380; `edit_onto_live_target`, line 2184)

**Interfaces:**
- Consumes: `unlinked::shown_target` (Task 1).
- Produces: `#[cfg(test)] pub(super) fn content_seqs(c: &rusqlite::Connection) -> Vec<u64>` in `archive.rs`: the seqs `take_rows` takes as content, with no limit. Private, for both statements:

```rust
/// Whether a content row waits for its message: an edit (type 1) without `unlinked::shown_target`.
fn waits(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    seq: u64,
    kind: i64,
    sender: &[u8; 16],
    reply_to: Option<&[u8; 16]>,
) -> Result<bool, StorageError>;
```

- [ ] **Step 1: Write the failing test:**

```rust
/// An edit without its message waits: it is in no chunk and does not count as waiting bytes, so the writer is not due
/// for it. It goes with the message once that is here.
#[test]
fn an_edit_waits_for_its_message_before_it_is_archived() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 2, sender, &edit, 0, None);
    assert_eq!(a.core.archive_pending_bytes().expect("pending"), 0);
    assert_eq!(a.core.archive_chunk_build(4 << 20).expect("build"), None);

    let message = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &message, 0, None);
    let pending = a.core.archive_pending_bytes().expect("pending");
    let bytes = a.core.archive_chunk_build(4 << 20).expect("build").expect("a chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    assert_eq!(chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(pending, chunk.entries_raw.len() as u64 - 1, "the entries, less the list head");
}
```

In `removals.rs`, `leaves` becomes `bundle.contains(&E) || archive::content_seqs(c).contains(&E)`.

- [ ] **Step 2: Run** with the filters `client_archive` and `in_any_order`. Expected: the new test fails because the pending bytes are not 0; the order test fails once `leaves` reads `content_seqs`.
- [ ] **Step 3: Implement.** Both statements select what `waits` needs in their content arm, and both skip a row that waits, before it is measured: the two must never disagree. `archive_pending_bytes` still reads only lengths of envelopes. The deletion arm does not change.
- [ ] **Step 4: Adapt `edit_onto_live_target`**, which archives an edit alone: `a` also stores the message at seq 1, with the same provenance and sharer as the edit, so the chunk holds both. `b` holds seq 1 live, so the outcome becomes `(1, 1, 0, None)`. It is the only test of the two crates that archives an edit alone. Its assertion about the shown text stays.
- [ ] **Step 5: Run** the same filters. Expected: pass.
- [ ] **Step 6: Commit** `archive.rs`, `removals.rs`, `client_archive.rs`: `core: the archive takes an edit only once its message is here`.

### Task 3: An import keeps no edit without its message

**Files:**
- Modify: `core/dilla-core/src/client/unlinked.rs`
- Modify: `core/dilla-core/src/client/history.rs:1141-1210` (`Fate`, `import_entries`), `1417-1477` (`release_shared_rows`), doc comment at `640-678`
- Test: `core/dilla-core/tests/client_history.rs` (new tests after `withheld_messages_become_a_gap`, line 2109, and at the end of the file). The helper `joined_after` is at line 1591

**Interfaces:**
- Produces, in `unlinked.rs`:

```rust
/// The messages that wait in `app_awaiting_kind` or `app_pending_history`, unseen: `(group, author, message id)`.
pub(super) fn waiting(
    c: &rusqlite::Connection,
) -> Result<BTreeSet<([u8; 16], [u8; 16], [u8; 16])>, StorageError>;

/// Removes, of the rows at `rows`, each copied edit (type 1, provenance 1 or 2, status 0, with an envelope) whose message
/// is neither shown here nor waiting. Answers how many. The row goes, so a later copy can come with its message. Every
/// row is judged before the first one goes.
pub(super) fn drop_among(
    c: &rusqlite::Connection,
    rows: &[([u8; 16], u64)],
) -> Result<u64, StorageError>;
```

- [ ] **Step 1: Write the failing tests.** `FIRST` is Task 1's constant; `stored_at` is at line 2797.

```rust
fn edited_history(peer: RawPeer, body: &str, peer_kind: Option<u8>) -> Share {
    let sent = [
        fold_envelope(FIRST, EnvelopeType::Message, None, body),
        fold_envelope([0x52; 16], EnvelopeType::Edit, Some(FIRST), "second words"),
        fold_envelope([0x53; 16], EnvelopeType::Message, None, "still here"),
    ];
    joined_after(peer, &sent, peer_kind)
}

/// A sharer on an older client sends an edit whose message the joiner does not take. The edit is not kept, and its seq
/// is a gap. A later import that brings the message brings the edit too.
#[test]
fn an_imported_edit_without_its_message_is_not_kept() {
    let mut s = edited_history(RawPeer::new(0xe5, 0xe6), "first words", None);
    let [message, edit, later] = s.posts[..] else { panic!("three posts") };
    let b = s.build(&[GROUP]);
    s.send(&b);
    // Without its fingerprint the message is dropped, as if the bundle had never carried it.
    let prints = s.prints(&[edit, later]);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (1, 2, vec![(GROUP, edit, edit)]));
    assert!(!stored_at(&s.joiner, edit));
    assert_eq!(s.shown_seqs(), vec![later]);

    let prints = s.prints(&[message, edit, later]);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let bodies: Vec<String> = s.shown().into_iter().map(|r| r.1).collect();
    assert_eq!(bodies, ["second words", "still here"]);
}

/// The message waits for its sender's attestation: the edit stays with it, and shares its fate.
#[test]
fn an_edit_of_a_waiting_message_shares_its_fate() {
    for (kind, kept) in [(1, true), (0, false)] {
        let long = "a".repeat(16_000);
        let mut s = edited_history(RawPeer::new_bot(0xe5, 0xe6), &long, Some(1));
        let [message, edit, later] = s.posts[..] else { panic!("three posts") };
        let peer = s.peer.user;
        s.joiner
            .probe
            .lock()
            .expect("lock")
            .execute("DELETE FROM app_account_kinds WHERE user_id = ?1", [peer.as_slice()])
            .expect("no attestation at the joiner yet");
        let b = s.build(&[GROUP]);
        s.send(&b);
        let prints = s.prints(&s.posts);
        assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![(GROUP, message, message)]));
        assert!(stored_at(&s.joiner, edit));
        s.joiner
            .core
            .account_kind_ingest(&peer, &account_kind_attestation(&peer, kind))
            .expect("attested");
        assert_eq!(stored_at(&s.joiner, edit), kept);
        assert_eq!(s.shown_seqs(), if kept { vec![message, later] } else { vec![later] });
        if kept {
            assert_eq!(s.shown()[0].1, "second words");
        }
    }
}
```

- [ ] **Step 2: Run** with the filter `client_history`. Expected: the first test fails with `(2, 1, [])` instead of `(1, 2, …)`; the second fails for `kind = 0`, where the edit is still stored.
- [ ] **Step 3: Implement.**
  - `waiting` reads `app_awaiting_kind` (`user_id`, and the id from the envelope inside `entry`) and `app_pending_history` (`user_id`, `envelope`). It is read once per call of `drop_among`, never per row.
  - `drop_among` judges all rows, deletes those that fail, then calls `messages::refold_shape(c, group, (Some(1), None, Some(id)))` once for each message id they named: without the edit's row, a later message with that id may be the target now.
  - `import_entries` remembers the edits it stored and calls `drop_among` once, after the loop and before `merge_gaps`, in the same write unit. What it removes moves from `imported` to `dropped`. A bundle is newest first, so the edit comes before its message: never judge it inside the loop.
  - `release_shared_rows` collects the message ids of every row it does not store or find held, on each of its `continue` paths where the envelope decodes too, and after its loop passes the *shared* edits that name them to `drop_among`.
  - A restored edit of a long post that the attestation refuses is not handled here: it goes at the next start (Task 6).

  A drop makes the client read the group's device lists once and import once more (`receive.rs:690`, `dropped > 0`). With an old sharer that is one extra read; the second import gives the same result.
- [ ] **Step 4: Run** the same filter. Expected: pass, with `two_partial_imports_merge_by_seq` and `gaps_are_worked_out_per_group` unchanged.
- [ ] **Step 5: Commit** `unlinked.rs`, `history.rs`, `client_history.rs`: `core: an import keeps no edit without its message`.

### Task 4: The instance's deletion of a message that is not held keeps its copies out

**Files:**
- Modify: `core/dilla-core/src/client/removals.rs` (a new function beside `delete_checked`, `332`; tests: `Frame` at `917-922`, the order test at `1020-1084`)
- Modify: `core/dilla-core/src/client/sync.rs:717-719` (`message_deleted`)
- Test: `core/dilla-core/tests/client_archive.rs` (after `a_post_deleted_while_it_waits_is_never_shown`, line 2669)

**Interfaces:**
- Produces, in `removals.rs`:

```rust
/// The revision of a tombstone that no feed entry made. Nothing reads a tombstone's revision; the column wants one above 0.
const NO_REVISION: i64 = i64::MAX;

/// The instance's `message.deleted` for `seq`: [`delete_checked`] of the row. Without a row the seq is remembered, so that
/// no copy from the archive or from another member brings the message back. Answers whether a row held anything.
pub(super) fn instance_deleted(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
    own_user: &[u8; 16],
) -> Result<bool, StorageError>;
```

- [ ] **Step 1: Write the failing tests.** In `client_archive.rs`:

```rust
/// `message.deleted` names a message this device does not hold. An older chunk still has its text and does not bring it
/// back, and the timeline shows no row for it.
#[test]
fn a_deletion_of_an_unheld_message_keeps_its_archive_copy_out() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    for seq in [1, 2] {
        let post = env(seq as u8, EnvelopeType::Message, None, "first comet");
        put_message(&a, &GROUP, seq, (PEER, PEER_DEVICE), &post, 0, None);
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    b.core.message_deleted(&GROUP, 1).expect("op 21");
    assert!(b.timeline(&GROUP).is_empty(), "no row is made up for it");
    assert_eq!(import(&mut b, &stored, &blob), (1, 1, 0, None));
    assert_eq!(held_row(&b, &GROUP, 1), None);
    assert_eq!(held_row(&b, &GROUP, 2).expect("the other post").body, "first comet");
}
```

  In `removals.rs`, `Frame` calls the new function, so the test runs what `message_deleted` runs:

```rust
Frame => {
    self.deleted = true;
    write(&mut self.core, |c| instance_deleted(c, &G, T, &ME).map(|_| ()));
}
```

```rust
/// The instance deleted an edit that an entry nobody could check names too, and this device holds neither. An unchecked
/// entry alone lets a copy of an edit in; the instance's word keeps it out.
#[test]
fn the_instances_word_on_an_unheld_row_outranks_an_unchecked_entry() {
    let mut store = Store::new(true);
    store.run(Message);
    store.run(Unverified(E));
    write(&mut store.core, |c| instance_deleted(c, &G, E, &ME).map(|_| ()));
    store.run(Edit);
    assert_eq!(store.message(), 0);
    assert_eq!(store.count("SELECT COUNT(*) FROM app_messages WHERE seq=11"), 0);
}
```

  `a_checked_deletion_leaves_no_text_in_any_order` loses its exception: `unheard` goes with its `continue`, its doc paragraph and its part of `gone`. The formula of `nameless` stays as it is. The totals become `(792, 264, 72)`: the 48 orders that were skipped, all nameless, 12 of them unmixed.
- [ ] **Step 2: Run** with the filters `client_archive`, `in_any_order` and `outranks`. Expected, with `instance_deleted` first written as a plain call of `delete_checked`: the archive test fails with `(2, 0, 0, None)`, the order test on a restored order with `Frame` before `Message` (`message()` is 0), the third with a row at seq 11.
- [ ] **Step 3: Implement.** `delete_checked` with `Edits::Authors`; on `None`, `forget_unverified`, then `INSERT OR IGNORE` into `app_removal_tombstones` with `NO_REVISION`. `keeps_out`, `is_removed` and `arrived` then work as for a removal from the feed, for the archive (`archive.rs:769`) and for a bundle (`seq_held`, `history.rs:1335`). `message_deleted` calls it and lists the seq when it answers `true`. `apply_message` keeps calling `delete_checked`: it stores a deleted row itself.
- [ ] **Step 4: Run** the filters of Step 2, then `client_sync` and `client_history`. Expected: pass, with `a_deleted_frame_clears_a_stored_row` unchanged (it asserts that `app_messages` gets no row for an unfetched seq).
- [ ] **Step 5: Commit** `removals.rs`, `sync.rs`, `client_archive.rs`: `core: a deletion of a message that is not held keeps its copies out`.

**What it changes besides:** a fingerprint at such a seq is no gap any more (`merge_gaps`, `history.rs:1531`), so the line "Some earlier messages weren’t shared" does not appear for a message the device knows is deleted. If an unchecked entry named the seq too, a deleted row that catch-up stores later no longer says that this device could not check who removed it. An instance could name a seq before it serves the message; it could as well delete it right after, so it gains nothing.

### Task 5: The core removes copied edits that have no message

**Files:**
- Modify: `core/dilla-core/src/client/unlinked.rs`; `core/dilla-core/src/client/mod.rs:34-48` (`pub use unlinked::UnlinkedEdits;`)
- Modify: `core/dilla-core/src/client/schema.rs` (`EDIT_INDEX` beside `MENTION_INDEXES`, `762-772`; run in `migrate_conn` after `seed_archive`, line 958)
- Test: `core/dilla-core/tests/client_archive.rs`; `core/dilla-core/src/client/removals.rs` (tests)

**Interfaces:**
- Consumes: `unlinked::drop_among` (Task 3), `unlinked::shown_target` (Task 1).
- Produces:

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnlinkedEdits {
    /// Restored and shared edits removed.
    pub dropped: u64,
    /// Live edits that belong to no message shown here: kept, never shared or archived.
    pub kept: u64,
}
impl ClientCore {
    /// Only when no restore is owed: until then an edit's message may be in a chunk that is still to come. Needs no
    /// identity.
    pub fn drop_unlinked_copies(&mut self) -> Result<UnlinkedEdits, ClientError>;
}
```

- [ ] **Step 1: Write the failing tests.** In `client_archive.rs`:

```rust
/// An older client archived an edit without its message, or the message's chunk cannot be read. The edit is stored as it
/// lands, since its message may come next, and goes when the restore is over. A live one stays.
#[test]
fn a_finished_restore_keeps_no_copied_edit_without_its_message() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let mut w = Writer::new();
    put_message(&a, &GROUP, 1, sender, &env(1, EnvelopeType::Message, None, "first comet"), 0, None);
    let (message, message_blob) = w.chunk(&mut a);
    put_message(&a, &GROUP, 2, sender, &env(2, EnvelopeType::Edit, Some(1), "edited comet"), 0, None);
    let (edit, edit_blob) = w.chunk(&mut a);

    let mut b = restorer(&a, &rk, &w);
    put_message(&b, &GROUP, 9, sender, &env(9, EnvelopeType::Edit, Some(8), "live comet"), 0, None);
    assert_eq!(import(&mut b, &edit, &edit_blob), (1, 0, 0, None));
    let settled = b.core.drop_unlinked_copies().expect("settle");
    assert_eq!((settled.dropped, settled.kept), (1, 1));
    assert_eq!(held_row(&b, &GROUP, 2), None);
    assert_eq!(held_row(&b, &GROUP, 9).expect("the live edit").body, "live comet");

    // The row is gone, not marked deleted: both chunks restore it whole.
    assert_eq!(import(&mut b, &edit, &edit_blob), (1, 0, 0, None));
    assert_eq!(import(&mut b, &message, &message_blob), (1, 0, 0, None));
    assert_eq!(b.core.drop_unlinked_copies().expect("settle").dropped, 0);
    assert_eq!(b.row_at(&GROUP, 1).body, "edited comet");
}
```

In `removals.rs`, `a_checked_deletion_leaves_no_text_in_any_order` ends each run, after its present assertions and counters, with:

```rust
store.core.drop_unlinked_copies().expect("settle");
// Only a live edit whose message's id never came is left.
assert_eq!(store.texts("app_messages"), i64::from(nameless && !restored.1), "{what}");
```

  That clears 132 of the 264 nameless orders: every one whose edit is a copy. The other 132 have a live edit, which Tasks 1 and 2 keep on the device.
- [ ] **Step 2: Run** with the filters `client_archive` and `in_any_order`. Expected, with a stub that answers `UnlinkedEdits::default()`: `(0, 0)` instead of `(1, 1)`, and the order test fails on a restored order.
- [ ] **Step 3: Implement.** Candidates come from a new partial index, `app_messages_edits ON app_messages (group_id, seq) WHERE type = 1 AND status = 0 AND envelope IS NOT NULL` (created at every open with `IF NOT EXISTS`, no schema bump), which the query names with `INDEXED BY`. Copies go through `drop_among` in one unit; live ones without a `shown_target` are only counted.
- [ ] **Step 4: Run** the same filters, then the whole `dilla-core` suite once, since every test opens a store with the new index. Expected: pass.
- [ ] **Step 5: Commit** `unlinked.rs`, `mod.rs`, `schema.rs`, `removals.rs`, `client_archive.rs`: `core: restored and shared edits without their message can be removed`.

### Task 6: The client removes them when no restore is owed

**Files:**
- Modify: `clients/desktop/dilla-client/src/account/archive.rs:1092-1165` (`run_restore`), module text at `45-63`
- Modify: `clients/desktop/dilla-client/src/account/mod.rs:260-278` (`ready_pass`), `243-249` (the one caller of `run_restore`), and a field `edits_settled: AtomicBool` beside `seen_ready` (`88`, `137`)
- Modify: `clients/desktop/dilla-client/src/state/restore.rs:34-52` (`ArchiveReport`)
- Test: `clients/desktop/dilla-client/src/account/archive.rs` (tests), `clients/desktop/dilla-client/tests/archive.rs`

**Interfaces:**
- Consumes: `ClientCore::drop_unlinked_copies` (Task 5).
- Produces:

```rust
// account/archive.rs. Answers whether the core did it.
pub(super) async fn settle_edits(c: &CoreHandle, report: &watch::Sender<ArchiveReport>) -> bool;
// run_restore gains a last argument, `report: watch::Sender<ArchiveReport>` (ready_pass gives it `archive_report.clone()`).
// ArchiveReport gains:
/// Times the copied edits without a message were removed.
pub edit_passes: u64,
```

- [ ] **Step 1: Write the failing tests** in `account/archive.rs`. `Fake` (line 1307) gains `fail_gets: BTreeSet<u64>` in its `Server`, the chunk numbers for which `get_chunk` answers `ApiError::local(503, "E_UNAVAILABLE", "")` as `fail_deletes` does. A `Sink` implements `RestoreSink`: its groups are a set the test can change, `publish` keeps the last state, `ended` counts on a `watch` channel the test waits on. One helper starts from `ready()`, stores a message and its edit as real `Envelope`s, builds chunk 1 (the message) and chunk 2 (the edit) with `archive_chunk_build` and `archive_chunk_uploaded`, seals and holds the manifest (`archive_manifest_seal`, `archive_manifest_staged_uploaded`), puts all three into the `Fake`, deletes both rows from the store and calls `mark_restore_owed` on a temporary directory.
  - `a_finished_restore_settles_the_edits`: chunk 1 is missing at the port. After `run_restore`: state `Done` with one gap, no type-1 row in the store, `edit_passes == 1`.
  - `a_restore_that_waits_for_a_group_settles_nothing`: a third chunk holds a row of a group whose `app_groups` row was deleted, and chunk 1 is missing. While chunk 3 is pending, `edit_passes == 0` and the edit's row is still there. Once the group's row is back, the sink names it and a nudge comes, `run_restore` ends and `edit_passes == 1`.
  - `a_failed_restore_settles_nothing`: chunk 2 is served, chunk 1 fails. State `Idle`, `edit_passes == 0`, the edit's row still there. The test then drops the nudges' sender, which ends the run.

  In `tests/archive.rs` (`#[ignore]`d like the rest of that file; CI runs it), `a_ready_with_no_restore_owed_settles_the_edits_once`: start, wait for `archive_reports()` with `edit_passes >= 1`; `disconnect()`, `reconnect()`, wait for `sync_reports()` with `readies >= 2` (as `account_sync.rs:1146` does); `edit_passes` is still 1.
- [ ] **Step 2: Run** the client filter `archive`. Expected, with a `settle_edits` that nothing calls: `edit_passes` stays 0, so the first two tests fail; the third passes and guards the change.
- [ ] **Step 3: Implement.** `settle_edits` calls the core, raises `edit_passes` when that worked, and logs one line with the two counts when either is above 0, or the code when it failed. It runs in two places:
  - in `run_restore`, after the `while !pending.is_empty()` loop, so only when every listed chunk was tried and none waits for a group. The early returns (nothing owed, client stopped) do not call it;
  - in `ready_pass`, first in the branch for a listed device, when `edits_settled` is not set, a data directory is known and `restore_owed` says no. The flag is set only when it answered `true`. This comes before the question whether the device syncs: a device without sync can hold shared copies too. It also clears what older clients planted before this release.
- [ ] **Step 4: Run** the same filter. Expected: pass.
- [ ] **Step 5: Commit** the three `src` files and `tests/archive.rs`: `Client: a finished restore leaves no edit without its message`.

**Known limit:** a chunk whose groups this device never joins keeps the restore open, and with it the copied edits. They stay unseen on that device and cannot leave it (Tasks 1 and 2).

### Task 7: At open, a hidden message meets its author's delete that an older client stored

The smallest gain in this plan: it needs a person who went back to alpha.48 and forward again. It can be left out without touching the others.

**Files:**
- Modify: `core/dilla-core/src/client/removals.rs` (beside `authors_delete`, `658-679`)
- Modify: `core/dilla-core/src/client/mod.rs:298-304` (`open`, after `Self` is built)
- Test: `core/dilla-core/tests/client_removals.rs` (after `an_older_store_opens_and_reads_past_an_unverified_entry`, line 778)

**Interfaces:**
- Consumes: `fold::refold` with `FoldScope::Delete` and a `FoldTrigger` (`fold.rs:10`).
- Produces: `pub(super) fn settle_hidden(core: &mut ClientCore) -> Result<(), ClientError>`.

- [ ] **Step 1: Write the tests:**

```rust
/// What alpha.48 leaves of the author's delete of a hidden message: the delete's row, and nothing done.
fn older_client_took_a_delete(lab: &Lab) {
    lab.sql(
        "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,franking_tag,reply_to) \
         SELECT group_id,900,0,0,0,sender_user,?2,zeroblob(16),2,zeroblob(32),msg_id FROM app_messages WHERE seq=?1",
        params![lab.seqs[0] as i64, lab.a.device.as_slice()],
    );
}

#[test]
fn a_delete_an_older_client_stored_applies_at_the_next_open() {
    let mut lab = hidden();
    older_client_took_a_delete(&lab);
    lab.a = lab.a.reopen();
    // No text left, and the files of this account's own message are owed their delete.
    gone(&lab, "");
    assert_eq!(lab.count("app_removal_unverified"), 0);
}

/// Nothing else ends an unchecked removal at open. A later entry was perhaps refused on purpose: the list at hand vouches
/// for its signer, but the client could not learn whether a newer one does.
#[test]
fn a_hidden_message_stays_hidden_and_kept_at_open() {
    let mut lab = hidden();
    lab.a = lab.a.reopen();
    lab.hidden_and_kept(lab.seqs[0]);
    let entry = lab.verified(2, lab.seqs[0]);
    assert_eq!(lab.a.core.ingest_unchecked_removal(&GROUP, &entry).unwrap(), 2);
    assert!(lab.a.core.removal_verifies(&GROUP, &entry).unwrap());
    lab.a = lab.a.reopen();
    lab.hidden_and_kept(lab.seqs[0]);
}
```

- [ ] **Step 2: Run** with the filter `client_removals`. Expected: the first fails because the message still reads `E_REMOVAL_UNVERIFIED`; the second passes and guards the change.
- [ ] **Step 3: Implement.** For each row of `app_removal_unverified` whose message is stored with an id and a sender, in one unit per message: fold again each stored type-2 row (status 0) by that sender that names the id, in seq order, with scope `Delete { user }`, that row as the trigger and this device's `Own`. `fold::refold` decides whether the delete counts, then releases, wipes and records the file purge as it does live. `app_removal_entries` is not read. A store without a ready identity has nothing to do. A storage error fails the open, as for the other repairs there. With no unverified rows it costs one small read.
- [ ] **Step 4: Run** the filter, then the whole `dilla-core` suite once, since every test opens a store. Expected: pass.
- [ ] **Step 5: Commit** `removals.rs`, `mod.rs`, `client_removals.rs`: `core: at open, a hidden message meets its author's stored delete`.

### Task 8: The protocol pages and the notes say it

**Files:**
- Modify: `protocol/04-envelope-and-franking.md:168-176` and after `771`; `protocol/06-backup-archive.md:389-396`, `509-516`, `526-534`, `572-587`; `protocol/08-threat-model.md:168-176`, `267-273`; `protocol/10-community-bot.md:1972-1996`; `protocol/07-versioning.md` (a new row above line 212)
- Modify: `docs/releases/desktop/<version>.md` of the release that carries this

**Interfaces:** none.

- [ ] **Step 1: Write the sentences.**
  - `04` § Semantics, Target, after "applied when a target with a lower `seq` is stored.": "An edit whose target the receiver does not show never leaves the device: it goes neither into the archive nor into a history bundle (`06`)."
  - `04` § Semantics, Delete wins, after "It applies whichever of the two arrives first": "A receiver that does not hold the message remembers the `seq` that `message.deleted` names, so no copy from the archive or from another member brings the message back."
  - `04` joiner check, a paragraph after the one on kept entries: "After the last entry, the device removes each edit it stored whose message, by the same author and with a lower `seq`, it neither shows nor keeps waiting for its sender's list or attestation. The edit counts as dropped."
  - `06` § Archive, Chunks: "An edit is taken only while the device shows its message. Until then it waits, and does not count as a new entry."
  - `06` § Restore, Merging: after "(its tombstone is held: a removed message is never restored", add "; so is a `seq` that `message.deleted` named while no row was held".
  - `06` § Restore, after "(an edit or a delete may arrive before its target)": "When every listed chunk was tried and none waits for a group, the device removes the restored and shared edits whose message it does not show."
  - `06` § History bundle, Entries: "An edit goes only when its message goes in the same bundle. The sharer may hold an edit of a message that was removed before it read it, and then cannot know that it was." In Caps, "one unbroken run of the newest rows" gains ", less the edits left out above".
  - `08`, new-member history: "A message deleted before the share also shows as a gap, as does a DM opt-in (type 8)" becomes "A message deleted before the share also shows as a gap, unless the newcomer's device heard of the deletion itself. So does an edit whose message is not shared (its text stays with the sharer), and a DM opt-in (type 8)". In the history archive list: "Chunks that clients before this rule wrote may hold an edit of a removed message; only the account's own devices can open them."
  - `10`, the list of text that can outlast a deletion, first point: replace "Like any stored envelope, such an edit goes into the account's archive and into history that a member shares." with "Such an edit never leaves the device: neither the archive nor shared history takes an edit whose message is not shown. A copy of one that came from the archive or from another member is removed once no restore is under way. One that came live stays, because the device cannot tell a removed message from one that is still to come." The known gap (`1994-1996`) stays.
  - `10`, after "does not go back to an unverified entry by itself": "When it starts, it does apply the author's own delete that an older client stored for the hidden message without applying it."
  - `07`: a row "**Behaviour change (client, no version bump).**" that names the sections, says what an older client did, and ends "No route, body, frame, entry layout, error code or vector changed, so no version bump."

  If Task 7 is left out, the second sentence for `10` goes too.
- [ ] **Step 2: Notes**, one point: "**Shared history.** When you share a channel's history with someone new, edits of messages that were removed are no longer sent along. A message that the server deleted before your app had it no longer comes back when you restore your history."
- [ ] **Step 3: Run** `npm run check:docs`. Expected: pass.
- [ ] **Step 4: Commit** the named files: `protocol: an edit travels only with its message`.

---

## Decisions taken

| Decision | If it is wrong |
|---|---|
| An edit whose message is too old or too large for the bundle is left out | a newcomer sees "Some earlier messages weren’t shared" once more. The other choice sends text that no screen shows, only to avoid that line |
| Live edits without a message stay in the device's own store, and are counted | edited text of a removed message stays in the encrypted store of a member's device for as long as the store. It cannot leave |
| Copied edits go after a restore even when a chunk could not be read, which may have held the message | nothing that this device showed is lost. A later full restore that can read the chunk brings both back |
| A later removal entry is not judged again at open | after a visit to alpha.48, the text of a removed message can stay set aside: unseen, unshared, not wiped |
| A deletion of an unheld message is stored as a tombstone with no feed revision, not in a table of its own | if a later change reads a tombstone's revision, it must know `NO_REVISION`. The gain is that an older client keeps the copies out too |

## Decisions for the owner

**A. May a shared copy of the author's delete hide a message this device restored from its own archive?** (Neighbour d.) Today it may not (R52), so a message its author deleted can come back and stay shown when the archive has the post and only another member's history has the delete.
- Recommendation: yes, for a delete by the message's own author, in a change of its own. The entry has passed the fingerprint check, so forging one takes a sharer *and* the instance, and the instance can already delete any message a device holds.
- Cost: a sharer and an instance together could also hide a restored message. The rank rule gets its first exception, and `a_shared_delete_never_blanks_a_live_edit_of_an_unheld_target` must keep holding for live rows.
- If left as it is: `protocol/10:1994-1996` keeps naming the gap.

**B. Shall a removal name the message id, in the next wire version?** The moderator's client knows the id; the signed proof carries only the seq. With the id, every device could wipe the edits of a removed message, live ones too.
- It cannot be done here: the proof is strictly decoded and signed, so an older client would refuse the new form, and server and desktop would have to ship together.
- Recommendation: put it on the list for the next wire release. The instance would learn which random message id a removed seq had; whether that matters needs a look at `08`.
- If left out: live edits stay as decided above.

## Self-review

- Names used across tasks: `shown_target`, `bundle_seqs`, `FIRST`, `leaves` (Task 1), `waits`, `content_seqs` (Task 2), `waiting`, `drop_among` (Task 3), `instance_deleted`, `NO_REVISION` (Task 4), `drop_unlinked_copies`, `UnlinkedEdits`, `EDIT_INDEX` (Task 5), `settle_edits`, `edit_passes`, `edits_settled` (Task 6), `settle_hidden` (Task 7).
- Review Focus 1 to 5 are in Tasks 3, 1, 2, 6 and 3.
- Not run: every expected failure and every total above is from reading and counting. The first run of each task confirms it; a total that differs is a finding, not a number to adjust.
