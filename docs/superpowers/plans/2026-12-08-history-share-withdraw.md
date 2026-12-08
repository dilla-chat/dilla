# Withdrawing a queued history share, and outbox insertion order: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turning a DM's history opt-in off fails every type-7 history share still queued on this device, and the core's outbox reads back in insertion order.

**Architecture:** The "off" press queues its type 8 and fails the group's queued type 7 rows (`send_fail(msg, "withdrawn")`) in one core call under the engine's `prepare_gate`. The sharer then reads that error code and counts `OPT_IN_WITHDRAWN`. The core gains an additive `app_outbox.queue_seq` column, set on every insert. Every outbox reader orders by it, because `app_outbox` is `WITHOUT ROWID` and has no `rowid` to order by.

**Tech Stack:** Rust (dilla-core, dilla-client), SQLite (rusqlite), tokio; dillad test host (Go) on the WASI core for the history suite.

**Spec:** this brief (below). No separate spec document.

## Spec

Background: desktop alpha.21 (PR #242; fixes 7642562a7 and 3c9e0c48c) closed a race. The history sharer treats any type-8 outbox row whose body is not `"on"`, in any state, as off. It makes its last check and writes the type 7 in one `with_core` closure under `prepare_gate`. The Opus E2EE review left two items open:

- **R1 (I3(b)): withdrawing stops an already-queued, unsent share.**
  - The gap: a type 7 queued before an "off" is still sent by the drain, which runs ahead of the "off".
  - When `set_history_opt_in(dm, false)` queues an "off", every type-7 row of that group's outbox still in state 0 (queued, not in flight) is failed, under `prepare_gate`, so it never leaves the device.
  - The sharer's `stored()` sees the failed row, calls `discard_send`, and counts `OPT_IN_WITHDRAWN` (not `SEND_FAILED`). The claim lapses and "done" is never posted.
  - Rows in flight (state 1) cannot be recalled. That is accepted and documented in a comment.
  - Test: an integration test in `tests/history.rs` that holds the drain with the type 7 queued, withdraws, and expects nothing at the newcomer and `OPT_IN_WITHDRAWN` counted.
- **R2 (M3): the outbox reads in insertion order.**
  - The gap: the core orders the outbox by `created, msg_id`. `created` has whole seconds and `msg_id` is random, so rows of one second come back in random order.
  - After a restart the engine's in-memory `queued` is empty and the drain uses that order. Two type-8 rows of one second can then go out in the wrong order, and the instance stores the wrong final opt-in.
  - Required: order by insertion; check whether a migration or index is needed; check every other reader of outbox order.
  - Test: a core unit test that queues several rows within one second and reads them back in insertion order.
- **Also, if small:** unit tests for the error paths of `read_facts` and `opt_ins_now`.

### Verified against the tree (3e2990332)

- **`queue_history`:** `clients/desktop/dilla-client/src/sync/mod.rs:2289-2316`.
- **`queue_prepared_if`:** `sync/mod.rs:2354-2366`. It holds the gate and pushes onto `queued`.
- **`outbox_in_queue_order`:** `sync/mod.rs:2371-2386`. It uses a stable sort, and a rank of -1 keeps the core's order.
- **`drain_one`:** `sync/mod.rs:2520-2652`.
  - It releases the gate after reading the outbox and then calls `send_encrypt` at `:2564`.
  - `send_encrypt` refuses any row that is not QUEUED with `E_CORE_STATE` (`messages.rs:2031`). The drain's `E_CORE_STATE` arm returns without sending.
  - So a row failed between the drain's pick and its `send_encrypt` is never sent.
- **`set_history_opt_in`:** `features/dms.rs:253-268`. It calls `send_with_trust_retry` (`sync/mod.rs:2252`).
- **`share.rs` (drifted):**
  - `opt_ins_now` is at `:811` and `withdraw_unsent` at `:825`.
  - `stored()` is at `:1017` (not ~975). It returns `bool`, and `finish` (`:659`) maps `false` to `SendFailed`.
- **`send_fail`:** `core/dilla-core/src/client/messages.rs:2331`, allowed from QUEUED and IN_FLIGHT.
  - Reviewer's suggestion verified: from QUEUED it is right. Discarding the row instead would be wrong, because `stored()` reads a missing row as "stored" and would post "done".
  - It must not touch IN_FLIGHT rows, because the instance may already hold those.
- **Outbox order:** `messages.rs:2360-2361` orders by `created,msg_id`. So does `sync.rs:204` (`unresolved_with`).
- **`app_outbox`:** `schema.rs:236-245`. It is `WITHOUT ROWID` and has the index `app_outbox_by_group (group_id, created, msg_id)`.
- **Outbox inserts:** two only, at `messages.rs:2005` (`send_prepare`) and `history.rs:504` (`history_envelope`, `created` = the group's MAX).
- **Holds:** none holds the drain today. The precedents are `History::hold_before_send` (`features/history/mod.rs:44`) and `client::read_faults` (`client.rs:1545-1650`: `Point`, `Hold::engaged`, `pass`).

## Global Constraints

- **E2EE:** never log content, keys, ids, names or URLs. Errors and diagnostics carry codes only.
- **Flakes are bugs:** no sleeps, retries or raised timeouts. Tests wait on hooks and conditions (`Hold::engaged`, `wait_for`, `outcome`).
- **Build environment:**
  - Prefix every cargo command: `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4 AWS_LC_SYS_USE_SYSTEM=0`.
  - Run one cargo command at a time.
  - Check `df -h /home` first.
  - After building, prune `target/debug/incremental` and deps older than 6 h: `rm -rf target/debug/incremental; find target/debug/deps -mmin +360 -delete`.
- **History tests** need dillad and the WASI core. Build both once (from `.github/workflows/desktop-gpui.yml:243-247`):
  - `cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked`
  - `go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`
  - Then run with `DILLA_TESTHOST=$PWD/target/dilla-testhost DILLA_CORE_WASI=$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm cargo test -p dilla-client --test history --locked -- --ignored`.
  - Rebuild the WASI core after Task 1: the test host must run this commit's core.
- **Before push:** `npm run ci:local`.
- **Commits:** `git commit -s --only <paths>`, with subject prefix `client:` or `core:` (`docs:` for docs only). `git add` new files first. Trailers:
  - `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  - `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`
- **Branch:** `fix/history-share-withdraw`. Do not switch.
- **No schema bump:** additive columns follow the existing `has_column` pattern in `migrate_conn` (`schema.rs:817`).

## Review Focus

1. **The drain already picked the type 7 when the "off" lands.** The row must still never be sent. Pinned by Task 2's integration test, which holds the drain after its pick and before `send_encrypt`.
2. **A type 7 already in flight (state 1).** It is left alone, not failed: the instance may hold it, and failing it would count a withdrawal for a share that went out. Pinned by `fail_queued_shares` filtering `state == 0`; the comment says so.
3. **An "on" press, and every other send.** These withdraw nothing. Pinned by Task 2: only `set_history_opt_in(.., false)` takes the withdrawing path, and the existing `an_honest_newcomer_to_a_group_dm_gets_the_share` stays green.
4. **Rows queued by an older client after a downgrade.** They carry `queue_seq` 0 and sort first. That is harmless (rare, and `withdraw_unsent` is order-free); the doc comment says so.
5. **A failed type 7 whose sharer is gone (app restarted between queue and withdrawal).** It stays failed in the outbox and is never shown (type 7 has no timeline item) or sent. Accepted; it is noted in the comment on `fail_queued_shares`.

---

### Task 1: The outbox reads in insertion order (core)

Suggested model: **sonnet** (fully specified storage change). Opus reviews it.

**Files:**
- Modify: `core/dilla-core/src/client/schema.rs:143-145` (doc), `:236-245` (table), `migrate_conn` (`:817-938`)
- Modify: `core/dilla-core/src/client/messages.rs:2003-2008` (insert), `:2360-2361` (order)
- Modify: `core/dilla-core/src/client/history.rs:503-507` (insert)
- Modify: `core/dilla-core/src/client/sync.rs:204` (order)
- Test: `core/dilla-core/src/client/messages.rs` (the `#[cfg(test)]` module with `connection()`, `bot()`, `request()`, `GROUP`, around `:3010-3060`)

**Interfaces:**
- Produces: column `app_outbox.queue_seq INTEGER NOT NULL DEFAULT 0`. Every outbox read orders by `queue_seq, created, msg_id`. `ClientCore::outbox`'s answer is unchanged in shape.

- [ ] **Step 1: Write the failing test** in the messages.rs test module:

```rust
#[test]
fn rows_queued_in_one_second_read_back_in_insertion_order() {
    let mut core = bot(connection());
    let queued: Vec<[u8; 16]> = (0..8)
        .map(|_| {
            let raw = core.send_prepare(&GROUP, &request(), 1_800_000_002).expect("queued");
            decode_strict(&raw, |d| { d.array(1)?; d.bytes_exact::<16>() }).expect("msg id")
        })
        .collect();
    let listed: Vec<[u8; 16]> = /* decode core.outbox(&GROUP): each row's element 0 */;
    assert_eq!(listed, queued, "insertion order");
}
```

  With random ids, the old order passes by chance once in 8! (40 320) runs.

  Also add `an_older_store_gains_the_queue_column`. Open a connection whose `app_outbox` was created without `queue_seq`: use the schema-12 fixture in `core/dilla-core/tests/client_migrate.rs`, or `ALTER`-free DDL from `:330-339`. Then assert that after `ClientCore::open`, `has_column(c, "app_outbox", "queue_seq")` holds and a pre-existing row reads with `queue_seq = 0`. Put it in `tests/client_migrate.rs` if that file's helpers make it shorter.

- [ ] **Step 2: Run and see it fail**

  Run: `cargo test -p dilla-core --lib rows_queued_in_one_second_read_back_in_insertion_order`.
  Expected: FAIL (order differs).

- [ ] **Step 3: Implement**
  - **Schema:**
    - Add `queue_seq INTEGER NOT NULL DEFAULT 0` to the `CREATE TABLE app_outbox` in `schema.rs`.
    - In `migrate_conn`, next to the other additive steps (after `LEAF_ADDED_SCHEMA`), add `if !has_column(c, "app_outbox", "queue_seq")? { c.execute_batch("ALTER TABLE app_outbox ADD COLUMN queue_seq INTEGER NOT NULL DEFAULT 0")?; }`. Add no schema bump and no index: a group's outbox is a few rows, filtered by `app_outbox_by_group`.
    - Document the column in the `schema.rs:143` list: insertion order, global and only rising; 0 for rows from before the column or from an older client, which sort first.
  - **Both inserts** set `queue_seq` to `(SELECT COALESCE(MAX(queue_seq),0)+1 FROM app_outbox)` in the same `INSERT` statement.
  - **Both readers** (`messages.rs` `outbox`, `sync.rs` `unresolved_with`) use `ORDER BY queue_seq, created, msg_id`. `unresolved_with` matches by commitment, so its order changes nothing; it keeps one rule for the outbox.
  - **Client readers that rely on core order** need no change and now get insertion order:
    - `sync/mod.rs` `outbox_in_queue_order` (stable sort; unranked rows keep core order);
    - `state/dms.rs:162` `queued_opt_in` (the *last* type 8);
    - the timeline's pending items.
    - `share.rs` `withdraw_unsent` is order-free by design.
    - Update the `withdraw_unsent` doc comment (`share.rs:822-824`), which says rows of one second sort by a random id. It should say the order is now insertion order, and that the check stays order-free anyway.

- [ ] **Step 4: Run the core tests**

  Run in turn:
  - `cargo test -p dilla-core --lib`
  - `cargo test -p dilla-core --test client_migrate --test client_identity --test client_history --test client_sync`

  Expected: PASS. `client_identity` lists schema objects; no new index, so it is unchanged.

- [ ] **Step 5: Commit**

```bash
git commit -s --only core/dilla-core/src/client/schema.rs core/dilla-core/src/client/messages.rs \
  core/dilla-core/src/client/history.rs core/dilla-core/src/client/sync.rs \
  clients/desktop/dilla-client/src/features/history/share.rs [core/dilla-core/tests/client_migrate.rs] \
  -m "core: the outbox reads back in insertion order" -m "<trailers>"
```

### Task 2: Turning the opt-in off fails a queued, unsent share (client)

Suggested model: **opus** (E2EE privacy path, gate and race reasoning). Independent of Task 1's files, so it may run in parallel. Its integration test needs a WASI core built from the tree it runs on.

**Files:**
- Modify: `clients/desktop/dilla-client/src/sync/mod.rs` (`send_with_trust_retry` `:2252`, `send_prepared` `:2317`, new `send_opt_out`, new `fail_queued_shares`, new const; hold point in `drain_one` before `:2564`)
- Modify: `clients/desktop/dilla-client/src/features/dms.rs:253-268`
- Modify: `clients/desktop/dilla-client/src/features/history/share.rs` (`stored` `:1017`, `finish` `:659`, unit tests)
- Modify: `clients/desktop/dilla-client/src/client.rs` `read_faults` (`:1545-1650`)
- Test: `clients/desktop/dilla-client/tests/history.rs` (beside `a_withdrawn_opt_in_stops_an_unsent_share`, `:761`)

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces:
  - `pub(crate) const SHARE_WITHDRAWN: &str = "withdrawn";` in `sync/mod.rs`: the outbox error of a type 7 failed by a withdrawal.
  - `fn fail_queued_shares(c: &mut ClientCore, g: &Gid) -> Result<(), CoreError>` in `sync/mod.rs`: `send_fail(msg, SHARE_WITHDRAWN)` for every outbox row with `kind == 7 && state == 0`. A row list that does not decode answers `ClientError::new(E_CORE_STORAGE, ..)`.
  - `pub(crate) async fn send_opt_out(self: &Arc<Self>, g: Gid, request: Zeroizing<Vec<u8>>) -> Result<Gid, SyncError>`: `send_with_trust_retry` whose prepare closure first runs `fail_queued_shares(c, &g)?` and then `c.send_prepare(..)`, in the same `with_core` call inside `queue_prepared` (under `prepare_gate`). The leaf-verdict retry withdraws again; that is idempotent.
    - Implement it by giving the private `send_prepared` a `withdraw_shares: bool` parameter. `send_with_trust_retry` passes `false` and `send_opt_out` passes `true`, through a shared private body. No public signature changes.
  - `share.rs`: `fn failed_outcome(row: &OutboxRow) -> Outcome`, which answers `OptInWithdrawn` when `row.error == SHARE_WITHDRAWN` and `SendFailed` otherwise. `stored()` becomes `async fn stored(..) -> Result<(), Outcome>`: `Ok` when the row left the outbox stored, `Err(failed_outcome(&row))` on a failed row (after `discard_send`), and `Err(SendFailed)` on the deadline. `finish` returns that error.
  - `read_faults::hold_drain(device: [u8; 16], group: [u8; 16]) -> Hold` (pub, feature `testing`) and `pub(crate) async fn drain(device, group)`. The new `Point::Drain` passes with head 1, as `catch_up` does.

- [ ] **Step 1: Write the failing tests**

  Unit test in `share.rs`:

```rust
#[test]
fn a_withdrawn_share_counts_as_a_withdrawal() {
    let mut row = outbox_row(7, 2, "");
    row.error = crate::sync::SHARE_WITHDRAWN.to_owned();
    assert_eq!(failed_outcome(&row), Outcome::OptInWithdrawn);
    row.error = "E_FORBIDDEN".to_owned();
    assert_eq!(failed_outcome(&row), Outcome::SendFailed);
}

#[test]
fn opt_ins_fail_closed_on_a_store_without_the_group() {
    let core = ClientCore::open(Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()))).unwrap();
    assert!(opt_ins_now(&core, &[7; 16]).is_err());
}
```

  This covers the "also consider" item for `opt_ins_now`. `read_facts` needs an `Inner` and stays covered by the integration suite.

  Integration test `a_withdrawal_fails_a_queued_unsent_share` in `tests/history.rs`. It has the same attributes as `:759-760` and is modelled on `a_withdrawn_opt_in_stops_an_unsent_share`:
  1. `let g = group_dm("t25-queued", true).await;` then `let before = a.history().hold_before_send();` then `add_eir(&g)`, and wait for `before.reached()`, with the same panic message pattern.
  2. `let group = group_of(a, dm).await;` (the DM's active text group). Then `let mut drain = dilla_client::client::read_faults::hold_drain(pa.device_id, group);` and `before.release();`, then `drain.engaged().await` under `timeout(WAIT, ..)`.
  3. Read A's outbox through `a.core_handle()` (as `group_of` does). Decode each row `[msg_id, state, error, created, body, type, ..]` and assert exactly one row with type 7 and state 0.
  4. `a.dms().set_history_opt_in(dm, false).await.unwrap().expect("opted out")`. Read the outbox again and assert that no type-7 row is in state 0, and that any type-7 row left has state 2 and error `"withdrawn"` (the sharer may already have discarded it).
  5. `drop(drain);` then `let counts = outcome(a, "OPT_IN_WITHDRAWN").await;` and `assert_eq!(counts, BTreeMap::from([("OPT_IN_WITHDRAWN".to_owned(), 1)]))`.
  6. `a.dms().send_text(dm, "after the withdrawal".into())`, then `wait_for(e, WAIT, .., |s| shows(s, dm, "after the withdrawal"))`. Then `assert!(offers(e, dm).await.is_empty(), "no type 7 reached the newcomer")`. The later post proves Eir's feed moved past where a type 7 would sit.

- [ ] **Step 2: Run and see them fail**

  Run: `cargo test -p dilla-client --lib a_withdrawn_share_counts_as_a_withdrawal` (expected: does not compile, as `failed_outcome` is missing).

  Then run the integration test with the history-test environment: `cargo test -p dilla-client --test history --locked -- --ignored --exact a_withdrawal_fails_a_queued_unsent_share`. Expected: it does not compile (`hold_drain` is missing). Once the hold exists, step 3 of the test fails because the type 7 stays in state 0.

- [ ] **Step 3: Implement**
  - `read_faults`: add `Point::Drain`, `hold_drain` and `drain`, and extend the module doc: the hold also covers a drain that picked a row, held before it seals it.
  - `drain_one`, after the `trust_retried` check and right before `send_encrypt`, under `#[cfg(feature = "testing")]`: read the device id as `catch_up_ended` does (`:1112-1118`) and `crate::client::read_faults::drain(device, g).await`. The gate is not held there, so a held drain cannot block the "off".
  - `fail_queued_shares`, `SHARE_WITHDRAWN`, `send_opt_out` as above. Comment on `fail_queued_shares`, saying:
    - it runs in the core call that queues the "off", under the prepare gate, so no type 7 is written between the two (the sharer's `queue_history` gate reads the "off");
    - a drain that already picked the row is refused by `send_encrypt` (`E_CORE_STATE`), because the row is no longer QUEUED;
    - a row in flight (state 1) cannot be recalled: the instance may already hold it, so it is left alone, and the share completes or fails on its own;
    - a failed row whose sharer is gone (a restart) stays failed and unsent.
  - `dms.rs` `set_history_opt_in`: `if on { send_with_trust_retry } else { send_opt_out }`. Update its doc: an "off" also fails this device's queued, unsent shares of the group.
  - `share.rs`: `failed_outcome`, `stored` returning `Result<(), Outcome>`, and `finish` passing its error through. Update the module doc step list (`:21-25`): a withdrawal also fails a type 7 that is queued but not yet sent.

- [ ] **Step 4: Run the tests**
  - `cargo test -p dilla-client --lib`
  - `cargo clippy -p dilla-client --all-targets --locked -- -D warnings`
  - With the history-test environment: `cargo test -p dilla-client --test history --locked -- --ignored`, then `cargo test -p dilla-client --test dms --locked -- --ignored`.

  Expected: all PASS, including `a_withdrawn_opt_in_stops_an_unsent_share` and `an_honest_newcomer_to_a_group_dm_gets_the_share`.

- [ ] **Step 5: Commit**

```bash
git commit -s --only clients/desktop/dilla-client/src/sync/mod.rs clients/desktop/dilla-client/src/features/dms.rs \
  clients/desktop/dilla-client/src/features/history/share.rs clients/desktop/dilla-client/src/client.rs \
  clients/desktop/dilla-client/tests/history.rs \
  -m "client: turning history sharing off fails a share still queued" -m "<trailers>"
```

### Task 3: Release notes, user docs and the alpha.22 bump

Suggested model: **haiku**.

**Files:**
- Modify: `docs/deploy/releases/v0.1.0-gpui16.md`: add `## Desktop alpha.22` after `## Desktop alpha.21` (`:124-149`), before `## Protocol`. No server release, so the notes stay in gpui16's file, as alpha.18-21's do.
- Modify: `docs/user/getting-started.md` (the **Direct messages** paragraph, `:476-480`)
- Modify: `clients/desktop/dilla-desktop/Cargo.toml:3`, `Cargo.lock` (`dilla-desktop`, `:2251`): `0.2.0-alpha.21` → `0.2.0-alpha.22`

- [ ] **Step 1: Notes.** Open with "Desktop only; the server needs no upgrade for it." Then two bullets in the file's plain style:
  - **Turning off history sharing also stops a share that is waiting to be sent.** If your app had prepared your earlier messages for someone new but had not sent them yet, turning **Share history** off now cancels it. A share that is already being sent cannot be called back.
  - **Changes you make quickly are sent in the order you made them.** Turning sharing on and off within one second could reach the others in the wrong order after the app restarted; now the order is kept.

- [ ] **Step 2: User docs.** Append to the Direct messages paragraph: "Turning your switch off also cancels a share your device has prepared but not sent yet; a share already on its way cannot be called back."

- [ ] **Step 3: Bump and check**

  Edit the version, then run `cargo metadata --format-version 1 --locked >/dev/null` (expected: no lockfile change needed beyond the edited line) and `npm run ci:local`.

- [ ] **Step 4: Commit**

```bash
git commit -s --only docs/deploy/releases/v0.1.0-gpui16.md docs/user/getting-started.md \
  clients/desktop/dilla-desktop/Cargo.toml Cargo.lock \
  -m "client: desktop alpha.22 notes and version" -m "<trailers>"
```

**Release facts for the closing message:**
- **Desktop only.** The client fix is desktop-only. The core change ships inside the desktop binary.
- **No vectors.** No vector covers the outbox (`core/dilla-core/src/vectors`, `internal/mlswasi/testdata/vectors_suites.golden`), so none is regenerated.
- **Browser core.** The browser build (`dilla-core-wasm`) is deprecated and nothing of it is committed, so nothing is rebuilt.
- **WASI core.** The WASI core runs the Bot inside dillad. It picks up the order fix and the additive column at the next server release, and nothing in this batch needs that sooner.
- **CT 144 needs no upgrade** for alpha.22. Per the standing rule, tell the Homelab session only when a server release follows.
