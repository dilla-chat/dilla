# Search that finds the newest, and numbers that are true Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Message search lists the newest matches first and can be limited to one channel; the call statistics the app reports are real; a private channel's lock is never left stale by a failed read; an upgrade takes a database backup first.

**Architecture:** Four independent fixes on disjoint files. The core's `search` orders by receive time instead of by (random) group id and says whether more rows exist; the palette parses one typed token, `in:#channel`, into the scope the core already takes. The voice session reports deltas and the link's real path, round-trip time and loss. The client owes a private-facts read again after a transient failure. The installer runs the installed `dillad backup` before it replaces a binary.

**Tech Stack:** Rust (`core/dilla-core`, `clients/desktop/dilla-client`, `clients/desktop/dilla-desktop`, `clients/desktop/dilla-media`), POSIX shell (`deploy/install.sh`), strings in `clients/desktop/strings/en.ts`.

**Spec:** the scout of 2026-12-25, `.superpowers/sdd/scout-next-batch-2026-12-25.md` (facts with file:line at `81b3aaccd`). Its findings are summarised in each task, so a task brief stands alone. `protocol/09-http-api.md` § call statistics (:2053-2058) is binding for Task 1: counters are "since its previous report".

## Global Constraints

- No wire change (wire stays 10), no server change, no migration of server data. The core's local store may gain an index; it gains no new stored fact about anybody.
- Never log message content, search text, keys, ids, names, addresses or paths. Logs carry a class or a code.
- A report to the server carries no id and no address: a candidate *type* and a relay protocol are allowed, nothing finer.
- New user-facing text goes in `clients/desktop/strings/en.ts` through the generator, in the file's own style (typographic apostrophes, plain words, no blame, no protocol terms).
- No new screen and no new control: the search field takes typed text only. Chips, a results view and a header button wait for a design.
- Each task updates the user guide and the protocol text it makes true or false.
- Shared tree: `.superpowers/sdd/takeover-2026-12-25.md` binds every agent (no private builds, one git command per shell call, `git commit --only <paths>`, never edit a file that carries someone else's uncommitted change).

## Review Focus

1. **More than 50 matches spread over many channels.** Expected: the 50 newest across all channels, whatever their channel; the open channel's matches are not starved by a busier one. Test in Task 2.
2. **Two messages with the same receive time.** Expected: a stable order and a cursor that neither skips nor repeats a row across pages. Test in Task 2.
3. **`in:` with a name that matches no channel, two channels, or a channel the member cannot view.** Expected: no match is the ordinary "nothing matches"; a name shared by two channels takes the one in the open community, else the first in list order; a channel the member cannot view is never searched and never named. Test in Task 3.
4. **A call longer than six hours, and a call with no path known yet.** Expected: every report is accepted (deltas stay small); before a path is known no report claims "host". Tests in Task 1.
5. **An upgrade with too little disk for the backup, and one on Postgres.** Expected: the installer stops before it replaces anything and says how much is needed; Postgres gets a backup too. Tests in Task 5.

---

### Task 1: The call statistics the app reports are real

Today every report says candidate type 0 ("host"), round-trip time 0 and loss 0, and sends the two frame counters as running totals where the server adds them as deltas: sums grow quadratically, and past 1 048 576 (about six hours of audio) the server refuses the whole report. The admin's diagnostics and the metrics are fed by these.

**Files:**
- Modify: `clients/desktop/dilla-media/src/room.rs` (`LinkRead`, ~:967-1013; `link_path_of` ~:699), `clients/desktop/dilla-desktop/src/screens/voice/session.rs` (:2401-2449), `protocol/09-http-api.md` (:2053: the interval is 10 s, not "about every 30 seconds": make the text match `STATS_EVERY` in `clients/desktop/dilla-client/src/features/voice.rs:42`, or the reverse if the server's bound says otherwise: read `internal/api/callstats.go` first)
- Create: a pure module beside the session, e.g. `clients/desktop/dilla-desktop/src/screens/voice/stats_report.rs`, with its tests

**Interfaces:**
- Produces: `LinkRead.path: Option<LinkPath>`; `fn stats_report(totals: Totals, sent: &mut Option<Totals>, link: Option<&LinkRead>) -> Option<CallStatsReport>` (names may follow the file's style): `None` when no path is known yet; counters are `totals - sent`, saturating; candidate host/srflx/prflx/relay → 0..3; relay protocol udp/tcp/tls → 0..2 set only for a relay (the server's `Validate` refuses it otherwise); loss in permille from `loss_since`; `fn sent_ok(sent: &mut Option<Totals>, totals: Totals)` advances the baseline only after `send_stats` returned true.

- [ ] **Step 1: failing tests** for `stats_report`: first report of a call sends the totals; the next sends the difference; a throttled send (baseline not advanced) sends both periods' sum next time; a new call starts from zero; totals lower than the baseline (a counter reset) send zero, not a wrap; no path → `None`; srflx → 1 with no relay protocol; relay over tcp → 3 and 1; a simulated seven-hour call at 50 frames a second never produces a counter above the server's bound (read the bound from `internal/api/callstats.go` and quote it in the test's comment).
- [ ] **Step 2:** `LinkRead.path` and its test beside `media/conn_stats.rs:505-535`'s fake-report tests.
- [ ] **Step 3:** the session loop keeps the last link read and calls `stats_report`; the baseline is per call.
- [ ] **Step 4:** a host test in `clients/desktop/dilla-client/tests/voice.rs` (beside :567-628) or the desktop's voice tests: two reports ten seconds apart are both accepted and the second's counters are smaller than the totals. If no existing harness reaches the desktop session's loop, say so and rely on the pure tests.
- [ ] **Step 5:** `cargo test` for the touched crates' touched modules, clippy `-D warnings`, `npm run check:docs`, `npm run check:log-privacy`. Commit (media; desktop; protocol text).

### Task 2: Message search lists the newest matches first

The core orders matches by `group_id DESC, seq DESC` (`core/dilla-core/src/client/search.rs:171`) and group ids are random, so results come grouped by channel in arbitrary order; with more than 50 matches one busy channel hides every other, the open one included. The client asks page after page until an empty one (the core filters after `LIMIT`, so a short page proves nothing) and then reads each hit's author and time one by one.

**Files:**
- Modify: `core/dilla-core/src/client/search.rs` (query, cursor, rows), `core/dilla-core/src/client/schema.rs` only if an index is needed for the new order, the core's host bindings for `search` (find them: `git grep -n "fn search" -- core clients/desktop/dilla-client/src`), `clients/desktop/dilla-client/src/features/search.rs` (:262-357), `clients/desktop/dilla-client/tests/search.rs`

**Interfaces:**
- Produces (core): `search(scope_kind, scope_id, query, before: (recv_ts, group, seq), limit)` orders by `recv_ts DESC, group_id DESC, seq DESC` with the cursor over the same triple (the `before.0` slot exists and is forced to 0 today, :143); the answer gains a `more: bool` that is true exactly when a further page could hold a row; each row gains the author's user id and the receive time, so the client needs no per-hit timeline read. Filtering happens before the limit, so a page is full unless the matches are exhausted.
- Produces (client): `find` makes one core call per page shown, no empty follow-up query, no per-hit read; its public result type is unchanged for the desktop.

- [ ] **Step 1: failing core tests** (beside :196): 3 channels with 60, 5 and 5 matches interleaved in time: the first page is the 50 newest by receive time and holds rows of all three; page two continues without a skip or a repeat; equal receive times order by group then seq and page stably; `more` is false on an exactly-full last page's successor being empty (decide: `more` must not lie in either direction: fetch `limit + 1` and drop one); edited and deleted messages keep today's rules (:104-127); the LIKE fallback without FTS5 (:152-170) orders the same way.
- [ ] **Step 2:** the core change. `EXPLAIN QUERY PLAN` in a test or the report for the scope-2 query on a store of 100 000 rows: no full sort of `app_search_rows` per keystroke if an index can avoid it; add the index in the schema's own way (a local store upgrade step, as `schema.rs` does for others) and say what it costs in file size.
- [ ] **Step 3:** the client: one call, rows carry author and time; remove `MAX_SEARCH_PAGES` and the loop if nothing else needs them; fix the comment at :262.
- [ ] **Step 4:** host test in `tests/search.rs` (beside "newest-first" :64): a busy channel with 60 matches and the open channel with 2 newer ones: both of the open channel's are in the result.
- [ ] **Step 5:** `cargo test -p dilla-core` search tests, the client lib and `tests/search.rs`, clippy, `check:log-privacy`. Commit (core; client).

### Task 3: Search in one channel: `in:#channel` and Ctrl/⌘+F (starts after Task 2, same implementer)

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/search.rs` (a scope parameter), `clients/desktop/dilla-desktop/src/screens/search/mod.rs` (parse, :191-192 ignores scope today), `providers.rs` (:262-321), `keys.rs` (:16-18), `clients/desktop/strings/en.ts`, `docs/user/getting-started.md` (:1092) and the shortcuts list in `docs/user/desktop.md`
- Do not touch `clients/desktop/dilla-desktop/src/screens/commands/builtins.rs` (another task holds it).

**Interfaces:**
- Consumes: Task 2's `find`.
- Produces: `Search::query_in(channel, text)` (scope 0); a pure `fn parse_scope(input: &str, channels: &[(ChannelId, &str)], open_community: ..) -> (Option<ChannelId>, &str)`: one `in:#name` token anywhere in the text, name compared case-folded, the rest is the query; `in:` with no `#`, or a name that matches nothing, is ordinary text (so it finds nothing, as today's "nothing matches"); two channels of that name: the open community's first, else list order. Only channels in the member's own channel list are candidates.
- Ctrl+F (⌘F on macOS) in a channel opens the palette with `in:#<channel> ` typed; in a DM it opens the palette empty (DM scope waits for a design: it would need a visible label). Check the binding against text fields and menus first (`ctrl-cmd-f` is fullscreen in `native/menus.rs:118`).
- A scoped search shows only the Messages group (no channels, people or actions).
- Strings: the palette's hint line gains the token, as the file's existing hint style does (read `search.note` and its neighbours first); exact text: "Type in:#channel to search one channel." One shortcut row: "Search this channel".

- [ ] **Step 1: failing tests**: `parse_scope` table (token first, last, in the middle, upper case, unknown name, no `#`, two tokens: the first wins and the second is text, a channel named with a dash and digits, a name that is a prefix of another: exact match only); providers: a scoped query lists only messages of that channel; keys: Ctrl+F in a channel prefills, in a DM does not, and is not taken while a dialog is open.
- [ ] **Step 2:** implement; **Step 3:** host test in `tests/search.rs`: two channels with the same word, `query_in` returns only one's.
- [ ] **Step 4:** user guide and shortcuts list; the strings generator; `npm run check:docs`; the desktop crate's search tests, clippy. Commit (client; desktop and strings; documents).

### Task 4: A failed private-facts read is owed again

`read_private` (`clients/desktop/dilla-client/src/features/roles.rs:1594-1612`) swallows every error; `load_structure` (`client.rs:2105-2110`) drops the `None` and the landed read owes nothing, so a channel just made private shows no lock (and one made public keeps it) until the next reconnect or community change. Only the lock in the channel list uses this flag; permissions come from another read.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/roles.rs`, `clients/desktop/dilla-client/src/client.rs` (:2105-2127, :3587-3657), `clients/desktop/dilla-client/src/client/tests.rs` (the `Canned` sink :200-286 needs a 503 answer)

**Interfaces:**
- Produces: `read_private` answers why it failed (a status class, not the body); `Loaded` gains the set of communities whose private read failed transiently (status 0, 429, 5xx); a landed read with a non-empty set keeps them owed and schedules the existing structure retry (`StructureRetry`, 1 s → 30 s) **without** resetting `delay_ms` (today `on_structure_read` resets it at :3648-3650: a naive reuse loops every second); a 4xx is not owed again (it waits for the next ready or community change, as today). One log line with status class and code only.

- [ ] **Step 1: failing tests** beside `a_refused_privacy_read_keeps_the_old_flag` (:334) and `a_rejected_read_owes_its_privacy_again` (:441): a 503 on the private read → the structure lands, the flag is kept, a retry is due, and the retry's success sets the lock; three 503s in a row back off 1 s, 2 s, 4 s (the file's own sequence) and never faster; a 403 → no retry; the retry re-reads only what `privacy_owed()` asks (say in the report whether it re-reads the whole structure and what that costs; if it does, and a cheap narrower read exists in the file, use it).
- [ ] **Step 2:** implement. **Step 3:** the client lib tests, clippy, `check:log-privacy`. Commit.

### Task 5: An upgrade takes a database backup first

The installer replaces the binaries and restarts with no copy of the database; the only automatic copy is the new binary's, made only when a migration is pending and only on SQLite. `rollback_stuck` (`deploy/install.sh:675-676`) offers that copy without saying it may not exist.

**Files:**
- Modify: `deploy/install.sh` (upgrade path :827-911, `rollback_stuck` :675), `deploy/install_test.sh` (upgrade cases from :590; `runuser` is stubbed), `docs/deploy/README.md` (§ Upgrading :505-533, :575-577, :37-41)

**Interfaces:**
- Produces: in the upgrade branch, before the first replaced file, with the **installed** binary: `dillad backup --config=<conf> --include-blobs=false` written to `/var/backups/dilla/pre-upgrade-<UTC>.tar.gz` (directory root-owned 0700, file 0600: the archive holds instance keys), then `dillad backup verify` on it; a failure of either stops the upgrade before anything is replaced, with a message that names the cause class and the `--no-backup` flag; a free-space check first (the snapshot is written under `<data_dir>/.backup-*` and needs about one database size there, plus the archive): too little → stop, say how much is needed and where; the newest 3 `pre-upgrade-*` are kept, older ones removed (the README's rule "the installer never deletes anything under /var/backups" changes to "…except its own `pre-upgrade-*` archives beyond the newest three": say so there); `--no-backup` skips it and prints one line. Works for SQLite and Postgres alike (the backup command covers both: confirm in `internal/ops/archive.go`).
- An installed binary too old to have `backup --include-blobs` or `backup verify`: detect by the command's exit, print one line, continue without a backup only if `--no-backup` was given; otherwise stop and say which release has it. Find the first release with both and name it.

- [ ] **Step 1: verify before writing code** what `dillad restore` does with a blob-less archive (`internal/ops/restore.go:47,124-129,204`: it swaps data-dir entries and moves old ones to `<data_dir>/.old-<hex>`): does the blob directory survive in place? Write the answer in the report and make the README's "roll back after an upgrade" steps true for it. If a blob-less restore would move the blobs away, the README must say exactly how to put them back, and Review Focus 5 gains that case; if it cannot be made safe in words, stop and report (the fallback is the documentation-only fix: README § Upgrading says to take `dillad backup` first, `rollback_stuck` says "if it exists").
- [ ] **Step 2: failing cases** in `deploy/install_test.sh`: an upgrade writes one archive before the first replaced file (order proven by the stub's log); a failing backup stops with nothing replaced; a failing verify likewise; too little disk stops with the needed size in the message; `--no-backup` replaces without an archive; four upgrades leave three archives; a Postgres config takes the same path; an old binary without the command stops with the release named.
- [ ] **Step 3:** implement; `rollback_stuck` names the pre-upgrade archive first and the pre-migration copy "if one exists". `shellcheck deploy/install.sh` if installed (say if not), `sh deploy/install_test.sh`, `npm run check:docs`.
- [ ] **Step 4:** README: § Upgrading, the rollback steps, the disk note, the `/var/backups` rule. Commit (script and tests; documents).

## Later, not in this plan

- `from:`, `before:` / `after:` (core filter arguments), `has:` (needs a stored fact per message), chips, a full results view and a channel-header search button (design).
- Target and actor in the Bot's moderation list rows (a versioned operation: Jonas's wire consideration).
- The Bot's state directory has no backup at all (`/var/lib/dillabot`).
