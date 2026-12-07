# Who Reacted, the Channel Access Picker, and the Releases Channel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Three approved designs ship on one branch:
- a reaction pill names who reacted;
- a channel's access is set and read as a row of chips;
- the Bot posts dilla's GitHub release notes into a built-in, Bot-only `#releases` channel, and chat gains headings,
  lists, tables and `[text](address)` links.

**Architecture:**
- **Who reacted.** The core's reaction summary gains up to three reactor ids per emoji, the client's `Reaction` carries
  them, and the desktop builds the tooltip sentence and the pill's accessible name from them. Nothing new reaches the
  server.
- **Access picker.** A pure model in `dilla-client` (`features/channel_access.rs`) turns a channel's overwrites into
  chips, using the one resolver (`server_admin::resolve::channel`) for counts. It also plans the overwrite writes for a
  draft (adds before removes, only `view_channel` touched). A new `AccessPicker` component in `dilla-desktop-ui` draws
  the chips, and the edit view and the create dialog use it. No server rule changes.
- **Releases.**
  - CI signs a `releases.json` (latest 20 releases) on the existing Pages site.
  - dillad polls and verifies it, then records each post in `release_posts`, exactly once.
  - dillad hands each pending post to the Bot as `bot_event` kind 12.
  - The Bot posts it as an ordinary end-to-end encrypted message into a Bot channel that carries the built-in marker
    `{"releases":"builtin"}`.
  - The core accepts message bodies up to 16 000 bytes from a Bot sender only.

**Tech Stack:**
- Go: dillad `internal/api`, `internal/store` (SQLite and Postgres, goose), `internal/config`, a new
  `internal/releasefeed`; the Bot in `cmd/dillabot` and `internal/bot`.
- Rust 2024: `dilla-core`, `dilla-client`, `dilla-desktop-ui`, `dilla-desktop` (GPUI).
- Node: CI scripts, the string generator and the protocol vectors.
- GitHub Actions.

**Spec:**
- `docs/superpowers/specs/2026-12-06-who-reacted-design.md`;
- `docs/superpowers/specs/2026-12-06-channel-access-picker-design.md`;
- `docs/superpowers/specs/2026-12-06-releases-channel-design.md`.

All three were approved by Jonas on 2026-12-06 and are binding. Where a design marks a choice "my call" or "left to the
builder", this plan decides it and says so ("**Plan decides**").

## Global Constraints

### Order, branch and models

- **Branch:** `feat/releases-access-reactions`, cut from `main` after the Part C wave 4 PR (`feat/part-c-wave-4`) is
  merged. One PR for the whole plan (Jonas: fewer PRs).
- **Order:** who reacted (T1–T3), then the access picker (T4–T8), then releases (T9–T21). The markdown parser (T9) is
  independent and may run beside T1–T8 on its own files.
- **Model tiers:**
  - **opus** builds and opus reviews every task that touches security, authz, the protocol, Bot posting or envelope
    limits: T4, T5, T12, T13, T14, T16, T17, T18 and T21.
  - **sonnet** builds the recipe tasks: T1, T3, T7, T8, T9, T10, T11, T15, T19 and T20. Sonnet reviews them, except T9,
    whose link rule an opus reviewer checks.
  - **haiku** writes the strings tasks (T2, T6 and T10) and the docs in T22. Sonnet reviews them.

### Project rules

- **Exact values come from the designs:**
  - the 16 000 / 4 000 byte limits;
  - the 3-name tooltip;
  - the 10-name hover list;
  - 20 feed entries;
  - a 30-minute poll;
  - the channel name `releases`;
  - the marker `{"releases":"builtin"}`.
  Where the plan adds a value, the task names it.
- **UI strings** live in `packages/web/src/strings/*.ts`.
  - Generate them with `node scripts/gen-gpui-strings.mjs`, then check them with `node scripts/check-ui-copy.mjs`.
  - No crypto words in UI copy.
  - Plurals use the existing `.one` / `.n` key pairs (as `admin.invites.uses.one` / `.n` do).
  - Sentence case and curly apostrophes.
- **The Bot's own message text** (the upgrade line, the cut-notes line) lives in `internal/bot/strings`, the Bot's copy
  package. It is message content, not desktop copy.
- **Never log** any of these:
  - E2EE content, release bodies posted into a channel, keys, ids, names or URLs;
  - the feed URL;
  - a reactor's id or name.
  Server logs carry counts and outcome codes only. Every new type that holds a body, a name or reactor ids has a
  hand-written `Debug` that prints lengths or counts, as `Reaction`'s does.
- **WCAG:** keyboard access, accessible names and announced state for every new control. Each task's tests say which.
- **Flakes are bugs.** No sleeps, retries or raised timeouts in tests. Drive time through `internal/clock` and the
  existing test seams, and wait on events.
- **Parity goldens** are blessed with `DILLA_PARITY_BLESS=1`, only for the screens a task changes. Look at each blessed
  image before committing it.
- **Docs:**
  - user docs (`docs/user`) and the README's "What works today" are updated in the last task (T22);
  - protocol docs (`protocol/*.md` and `protocol/vectors`) are updated in the task that changes a wire or format.
- **Before push:** `npm run ci:local -- --changed --keep-going --jobs 8`.
- **Migrations:** the Part C wave 4 branch takes Go migration `00061` and store schema `054`. This plan takes:
  - `00062_releases.sql` (both dialects);
  - schema `055_releases.sql` (both dialects).
  Before T15 starts, re-check `internal/store/*/migrations` on `main`, and take the next free numbers if wave 4 or a
  hotfix used these.
- **Rebase rule:** another builder is editing `core/dilla-core/src/client/history.rs` and `clients/desktop/dilla-client`
  on `feat/part-c-wave-4`. T1, T4, T5, T12 and T19 start only after that branch is merged.

### Build and test environment

- `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`.
- One cargo command at a time. After each build or test run, delete `target/debug/incremental` and prune stale deps.
  Check `df -h /home` before `ci:local`.
- Real-server Rust tests (T5, T19, T21) need, once per session, from the repo root:
  ```sh
  cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked
  go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost
  go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot
  cargo build -p dilla-bot-core --release --locked
  export DILLA_TESTHOST="$PWD/target/dilla-testhost" DILLA_CORE_WASI="$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm"
  ```
  Rebuild the test host after each server task lands.
- Store tests run on both engines: Postgres when `DILLA_TEST_PG` is set.
- Format only your own files: `rustfmt --edition 2024 <files>` and `gofmt -w <files>`.
- Plain, separate git commands. No `&&`, `;` or `cd`.
- `git commit -s`, commit style `area: sentence`, with the session's trailers. No push before T22.

---

## Review Focus

1. **The owner or an administrator posts in `#releases`.** Overwrites cannot stop them: the owner short-circuit and
   Administrator resolve every bit. T16 adds a post-policy rule that refuses a class-0 upload by anyone but the
   community's ready Bot in the releases channel.
   Tests:
   - T16 `TestOwnerCannotPostInTheReleasesChannel`;
   - T16 `TestAdministratorCannotPostInTheReleasesChannel`;
   - T16 `TestBotPostsAndMembersReactInTheReleasesChannel`.
2. **A release post is sent twice, or never.** This must hold across:
   - a dillad restart mid-post;
   - two dillad starts on one version;
   - the Bot offline for a day;
   - the channel off and on, and the channel deleted and made again.
   Tests:
   - T17 `TestTwoStartsOnOneVersionQueueOneRunningPost`;
   - T17 `TestAPendingPostIsSentAgainUntilTheBotConfirms`;
   - T18 `TestARestartMidPostNeverSendsTwice`;
   - T21 `turning_the_channel_off_and_on_posts_nothing_new`.
3. **Release notes the Bot cannot post.** Notes over 16 000 bytes would fail forever, and `@everyone` or `<@id>` in
   notes would ping. The Bot cuts the notes at a line, keeps the release-page link, and defangs mentions and markers.
   Tests:
   - T18 `TestNotesOverTheLimitAreCutAtALineAndKeepTheLink`;
   - T18 `TestReleaseNotesNeverPingAnyone`.
4. **A link that lies about its destination.** `[https://github.com](https://evil.example)` must show `evil.example`.
   Tests:
   - T9 `a_named_link_whose_text_is_an_address_still_shows_the_real_host`;
   - T11 `a_named_link_is_read_as_text_and_host`.
5. **Saving access loses state or hides the channel half-way.** An overwrite's other bits must survive a chip's
   removal. A failed write after the adds leaves access wider, never narrower.
   Tests:
   - T4 `removing_a_chip_clears_only_view_channel`;
   - T4 `the_plan_writes_adds_before_removes`;
   - T5 `a_failed_remove_leaves_access_wider_not_narrower`.

Also exercised, though not in the five: a member's body over 4 000 bytes arriving through shared history or an archive
restore (T12 `a_shared_history_entry_over_4000_from_a_member_is_dropped`), and the desktop update feed replayed as the
releases feed (T14 `TestADesktopFeedNeverVerifiesAsTheReleasesFeed`).

---

## Task overview

| Task | What | Model | Runs beside |
|---|---|---|---|
| T1 | Core and client: reactors in the reaction summary | sonnet | T9 |
| T2 | Strings: who reacted | haiku | T1 |
| T3 | Desktop: the who-reacted tooltip and name | sonnet | T9 |
| T4 | Client: the channel access model | opus | T9 |
| T5 | Client: saving access, and creating with people | opus | — |
| T6 | Strings: the access picker | haiku | T4 |
| T7 | UI: the `AccessPicker` component | sonnet | T4, T5 |
| T8 | Desktop: the picker in the edit view and the create dialog | sonnet | — |
| T9 | Markdown: headings, lists, tables, named links (parser) | sonnet (opus review) | T1–T8 |
| T10 | Strings: markdown reading and the releases setting | haiku | T9 |
| T11 | Desktop: rendering and reading the new markdown | sonnet | T12 |
| T12 | Core: 16 000-byte bodies from the Bot; protocol 04 and vectors | opus | T11, T13 |
| T13 | CI: the signed releases feed | opus | T12, T14 |
| T14 | Server: fetching and verifying the feed; `[releases] feed_url` | opus | T13, T15 |
| T15 | Server: migration 00062 and the releases store | sonnet | T14 |
| T16 | Server: the releases route, the marker and the posting rights | opus | — |
| T17 | Server: release posts, Bot feed kind 12, the confirm route | opus | — |
| T18 | Bot: posting release notes | opus | T19 |
| T19 | Client: releases state, turning it on and off, notify default | sonnet | T18 |
| T20 | Desktop: the Releases channel setting | sonnet | T18 |
| T21 | End to end on the real test host | opus | — |
| T22 | Docs, notes, review, ci:local, push (controller) | haiku docs, opus review | — |

---

# Part 1: Who reacted

### Task 1: Core and client: reactors in the reaction summary

**Files:**
- Modify:
  - `core/dilla-core/src/client/messages.rs:1160-1180` (the per-emoji query);
  - `core/dilla-core/src/client/wire.rs:248` (`TimelineView.reactions`) and `:352-355` (the encoding);
  - `core/dilla-core/tests/client_support/mod.rs:322,386-392` (the test decoder);
  - `clients/desktop/dilla-client/src/state/messages.rs:37-42` (`Reaction`), `:215-223` (its `Debug`), `:327-334`
    (`reaction()`);
  - `packages/client-core/src/core-port.ts:546-549` (`readReaction`, the deprecated web's decoder).
- Test:
  - `core/dilla-core/tests/client_fold.rs`;
  - the unit tests in `clients/desktop/dilla-client/src/state/messages.rs`;
  - `packages/client-core/src/core-port.test.ts`.

**Interfaces:**
- Produces:
  - core: `pub(crate) const REACTORS_MAX: usize = 3` in `messages.rs`;
  - core: `TimelineView.reactions: Vec<(String, u64, bool, Vec<[u8; 16]>)>`;
  - core: each reaction entry on the wire is `[emoji tstr, count uint, mine uint, [user_id bstr16 …]]`, at most 3 ids.
    The own user comes first when `mine`, then the others newest first (highest `seq`).
  - client: `pub struct Reaction { pub emoji: String, pub count: u32, pub mine: bool, pub reactors: Vec<UserId> }`.
    `reaction()` accepts 3 elements (empty `reactors`) or 4. Its `Debug` prints `reactors` as a count only.
  - client-core TS: `readReaction` accepts 3 or 4 elements and ignores the fourth.
  - test support: `TimelineRow` gains `pub reactors: Vec<Vec<[u8; 16]>>`, parallel to `reactions`. The existing
    `reactions` tuple keeps its shape, so the fold vectors' assertions stay as they are.

- [ ] **Step 1: Write the failing tests.**
  - In `client_fold.rs`, using `fold_envelope` and `row_at`:
    - `reactors_are_listed_mine_first_then_newest`: three peers and `me` react 👍 in the order p1, me, p2, p3. Assert
      `row.reactors[0] == [ME, P3, P2]` and count 4.
    - `the_reactor_list_stops_at_three_and_the_count_does_not`: five peers react. Assert `reactors[0].len() == 3` and
      count 5.
    - `a_removed_reaction_leaves_the_reactor_list`: p1 adds then removes. Assert p1 is not listed.
  - In `state/messages.rs`:
    - `a_reaction_decodes_its_reactors`;
    - `a_three_element_reaction_decodes_with_no_reactors`;
    - `reaction_debug_prints_only_the_reactor_count`: `format!("{r:?}")` contains `reactors: 2` and no hex.
  - In `core-port.test.ts`: `reads a four-element reaction and ignores its reactors`.
- [ ] **Step 2: Run them and see them fail.**
  - `cargo test -p dilla-core --test client_fold --locked reactor`
  - `cargo test -p dilla-client --lib --locked state::messages`
  - `npx vitest run packages/client-core/src/core-port.test.ts`
  Expected: FAIL (no field `reactors`; a four-element entry is a shape error).
- [ ] **Step 3: Implement.** For each emoji row the existing query returns, run one more query:
  `SELECT user_id FROM app_reactions WHERE group_id=?1 AND target=?2 AND emoji=?3 ORDER BY (user_id = ?4) DESC, seq DESC LIMIT 3`.
  `history.rs:1452`'s `Vec::new()` needs no edit.
- [ ] **Step 4: Run the Step 2 commands and see them pass.** Then run the whole `client_fold` test, so the fold vectors
  still pass.
- [ ] **Step 5: Commit:** `core: the reaction summary names up to three reactors`.

### Task 2: Strings: who reacted

**Files:**
- Modify:
  - `packages/web/src/strings/en.ts` (next to `shell.message.reaction`);
  - `clients/desktop/dilla-desktop/src/strings.rs` (generated).

- [ ] **Step 1: Add the keys** (copy fixed by the design: "Mira, Ana and 3 others reacted with 👍"):
  - `shell.message.reactors.one` "{a}";
  - `shell.message.reactors.two` "{a} and {b}";
  - `shell.message.reactors.three` "{a}, {b} and {c}";
  - `shell.message.reactors.many` "{a}, {b} and {n} others";
  - `shell.message.reactedWith` "{who} reacted with {emoji}";
  - `shell.message.reactorYou` "You";
  - `shell.message.reactionWho.one` "{name}, 1 reaction, {who}";
  - `shell.message.reactionWho.n` "{name}, {count} reactions, {who}".
- [ ] **Step 2: Generate and check.**
  - `node scripts/gen-gpui-strings.mjs`
  - `node scripts/check-ui-copy.mjs`
  - `npx vitest run packages/web/src/strings`
  Expected: clean.
- [ ] **Step 3: Commit:** `strings: who reacted`.

### Task 3: Desktop: the who-reacted tooltip and name

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/reactions/mod.rs:143-174` (`chip_tooltip`) and `:203-218` (the chip's
    `name`);
  - `clients/desktop/dilla-desktop/src/fixture/reactions.rs` (it fills `Reaction.reactors` from the spec's `by`, in
    place of `state.reactions`);
  - `clients/desktop/dilla-desktop-ui/src/components/reactions/bar.rs` (a focused chip shows its tooltip).
- Delete: `clients/desktop/dilla-client/src/state/reactions.rs` and its `AppState` field. The row is now the one source
  of reactors.
- Create: `clients/desktop/parity/fixtures/reactions/who-reacted.json`.
- Test:
  - the unit tests in `screens/reactions/mod.rs`;
  - `clients/desktop/dilla-desktop/tests/reactions.rs`.

**Interfaces:**
- Consumes: T1's `Reaction.reactors` and T2's keys.
- Produces: `pub(crate) fn reactor_phrase(names: &[String], count: u32) -> String` in `screens/reactions/mod.rs`.
  - It lists at most 3 names.
  - When `count > 3`, it shows the first two names and `count - 2` others.
  - The own id is shown as `shell.message.reactorYou` and is already first (T1).
  - Other names come from `timeline::user_name`.

- [ ] **Step 1: Write the failing tests:**
  - `the_phrase_names_one_two_three_and_more`:
    - "Mira";
    - "Mira and Ana";
    - "Mira, Ana and Kim";
    - "Mira, Ana and 3 others" for count 5.
  - `you_come_first_when_you_reacted`: "You and Mira reacted with 👍".
  - `the_chip_is_named_with_its_reactors`: the chip's name is `tf("shell.message.reactionWho.n", …)`, i.e.
    "<emoji name>, 5 reactions, Mira, Ana and 3 others". **Plan decides:** the emoji part keeps `reaction_name()`, as
    every chip name does today.
  - In `tests/reactions.rs`:
    - `focusing_a_chip_shows_its_tooltip`: keyboard focus on chip 0 shows the tooltip with the sentence;
    - `parity_reactions_who_reacted` (native golden `reactions-who-reacted`, chip focused).
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::reactions`.
- [ ] **Step 3: Implement.** The tooltip's text is `shell.message.reactedWith`, and its faces are the resolved names.
  `ReactionTooltip` is unchanged.
- [ ] **Step 4: Bless and check.** Bless the new golden only:
  `DILLA_PARITY_BLESS=1 cargo test -p dilla-desktop --test reactions --locked parity_reactions_who_reacted`. Look at
  the image. Then run `--test reactions` and the lib tests: PASS.
- [ ] **Step 5: Commit:** `desktop: a reaction pill names who reacted`.

---

# Part 2: The channel access picker

### Task 4: Client: the channel access model

**Files:**
- Create: `clients/desktop/dilla-client/src/features/channel_access.rs`. Register it in `features/mod.rs`.
- Modify: `clients/desktop/dilla-client/src/features/server_admin.rs:1004` (`channel_grid_bits` leaves out
  `perm::VIEW_CHANNEL`) and its test at `:2800`.
- Test: the unit tests in `channel_access.rs`.

**Interfaces:**
- Consumes:
  - `server_admin::{Overwrite, PermContext, resolve, perm}`;
  - `crate::state::Member` (with `role_ids`).
- Produces:
  ```rust
  pub enum ChipTarget { Everyone, Role([u8; 16]), Member(UserId) }
  pub enum Hidden { ServerRole, HigherRole, MemberDenied }
  pub struct AccessChip { pub target: ChipTarget, pub label: String, pub sees: u32,
                          pub cant_see: Vec<(UserId, Hidden)>, pub locked: bool }
  pub enum Fixed { OwnerAndAdmins, AfkEveryone }
  pub struct AccessView { pub private: bool, pub fixed: Fixed, pub access: Vec<AccessChip>,
                          pub except: Vec<AccessChip>, pub can_add: bool }
  pub struct AccessDraft { pub private: bool, pub access: Vec<ChipTarget>, pub except: Vec<ChipTarget> }
  pub struct OverwriteWrite { pub kind: u8, pub target: [u8; 16], pub allow: u32, pub deny: u32 } // 0/0 deletes
  pub fn access_view(channel: ChannelId, overwrites: &[Overwrite], ctx: &PermContext<'_>, afk: bool) -> AccessView;
  pub fn draft_of(view: &AccessView) -> AccessDraft;
  pub fn save_plan(channel: ChannelId, overwrites: &[Overwrite], everyone: [u8; 16], draft: &AccessDraft) -> Vec<OverwriteWrite>;
  pub fn would_hide(channel: ChannelId, overwrites: &[Overwrite], draft: &AccessDraft, ctx: &PermContext<'_>) -> bool;
  pub fn hover_names(chip: &AccessChip, members: &[Member]) -> (Vec<String>, usize); // at most 10, then the rest
  ```

**Rules** (the design's "rules that keep the picker honest"):
- **Counts.** `sees` counts members whose `resolve::channel` bits hold `view_channel` and who are admitted through this
  chip.
- **Who can't see.** `cant_see` names the chip's members who still can't see the channel. The reason is decided in this
  order:
  1. the community-level bits lack the view bit: `ServerRole`;
  2. a member overwrite denies it: `MemberDenied`;
  3. otherwise: `HigherRole`.
- **Private.** A channel is private when `server_admin::is_private` says so.
- **The access row.** It holds the Everyone chip (public only), plus every role or member overwrite with a
  `view_channel` allow.
- **The Except row.** It holds every role or member overwrite with a `view_channel` deny, other than `@everyone`'s.
- **Locked chips.** A chip is `locked` when `PermEntry.editable` would be false for its target. Reuse
  `perm_entries`'s rank rule; do not add a second one.
- **The AFK channel.** It gives `Fixed::AfkEveryone`, an empty except row and `can_add = false`.
- **Removing a chip** clears only `view_channel` on that overwrite. It deletes the overwrite only when both masks become
  0.
- **Making a channel private** uses `privacy_plan`.
- **Order of writes.** `save_plan` returns every allow it adds first, then the `@everyone` change, then the denies it
  adds, then the removals.
- **Hiding.** `would_hide` is false for the owner and for Administrator holders (as `set_channel_private` does). For
  anyone else, it is true when the drafted overwrites leave the manager without the view bit.

- [ ] **Step 1: Write the failing tests:**
  - `a_public_channel_shows_one_everyone_chip_with_its_count`;
  - `a_private_channel_lists_role_and_member_allows`;
  - `a_chip_count_is_who_actually_sees_it`: crew has 5 holders, and one has a member deny. Assert `sees == 4` and
    `cant_see == [(kim, MemberDenied)]`.
  - `a_server_wide_deny_is_named_as_the_reason`;
  - `a_public_deny_shows_under_except`;
  - `a_role_allow_beside_everyone_stays_in_the_access_row`;
  - `a_chip_at_or_above_my_top_role_is_locked`;
  - `the_afk_channel_has_a_fixed_everyone_and_no_add`;
  - `removing_a_chip_clears_only_view_channel`: allow `VIEW|SEND` is written as allow `SEND`.
  - `removing_a_chip_with_no_other_bits_deletes_the_overwrite`;
  - `the_plan_writes_adds_before_removes`;
  - `making_private_denies_view_on_everyone_and_keeps_its_other_bits`;
  - `would_hide_is_true_when_no_chip_admits_a_plain_manager`;
  - `would_hide_is_false_for_the_owner_and_administrators`;
  - `hover_lists_ten_names_then_the_rest`;
  - in `server_admin.rs`: `assert!(!channel_grid_bits(perm::VIEW_CHANNEL))`.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-client --lib --locked features::channel_access features::server_admin`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command and see it pass.**
- [ ] **Step 5: Commit:** `client: the channel access model, counted by the resolver`.

### Task 5: Client: saving access, and creating with people

**Files:**
- Modify:
  - `clients/desktop/dilla-client/src/features/server_admin.rs`: add `save_access` next to `set_channel_private`
    (`:1154`);
  - `clients/desktop/dilla-client/src/features/signup.rs:1240-1311` (`create_channel_with`) and `:1457-1483`
    (`private_overwrites`).
- Test: `clients/desktop/dilla-client/tests/server_settings.rs` (real test host).

**Interfaces:**
- Consumes: T4's `AccessDraft`, `save_plan` and `would_hide`.
- Produces:
  - `ServerAdmin::save_access(&self, channel: ChannelId, draft: AccessDraft) -> Reply<()>`.
    - It reads the access again (`read_access_with`).
    - It refuses unread overwrites with `E_BAD_INPUT`, and a hiding draft with `E_WOULD_HIDE`, before any write.
    - It writes `save_plan`'s list in order through `set_overwrite`, then reads the access again.
    - On a failed write it stops and reads the access again. The writes already made stay, and they only widen access.
  - `pub struct PrivateAccess { pub roles: Vec<[u8; 16]>, pub members: Vec<UserId> }`.
    - `create_channel_with`'s last parameter becomes `private: Option<&PrivateAccess>`.
    - `private_overwrites` adds a kind-1 `view_channel` allow per member, after the roles.
    - It keeps the creator's own allow and `check_overwrite_count` (100).

- [ ] **Step 1: Write the failing tests:**
  - `saving_access_makes_a_channel_private_and_members_match_the_chips`: remove Everyone, add crew, add Kim, save.
    Then `GET /v1/channels/{id}/members` lists exactly the owner, crew's holders and Kim.
  - `an_exception_removed_deletes_the_overwrite`;
  - `a_private_create_admits_roles_and_people_in_one_request`: the host saw one create, with 1 + roles + people
    overwrites.
  - `a_save_that_would_hide_the_channel_is_refused_before_any_write`;
  - `a_failed_remove_leaves_access_wider_not_narrower`: the host refuses the last write. The adds are kept, and the
    removed role still sees the channel.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-client --test server_settings --locked access`.
- [ ] **Step 3: Implement.** Update every `create_channel_with` caller to the new parameter (`rg create_channel_with`).
- [ ] **Step 4: Run the Step 2 command, then the whole `--test server_settings`. Both pass.**
- [ ] **Step 5: Commit:** `client: save a channel's access in one pass, and create with people`.

### Task 6: Strings: the access picker

**Files:** `packages/web/src/strings/chperm.ts`; `clients/desktop/dilla-desktop/src/strings.rs` (generated).

The design names the strings but not their wording. **Plan decides** the copy below, and Jonas confirms it in review.

- [ ] **Step 1: Add the keys:**
  - `chperm.access.title` "Who can access #{name}";
  - `chperm.access.everyone` "Everyone";
  - `chperm.access.fixed` "Owner and admins";
  - `chperm.access.always` "always";
  - `chperm.access.count.one` "1 member";
  - `chperm.access.count.n` "{n} members";
  - `chperm.access.cantSee.one` "1 can’t see";
  - `chperm.access.cantSee.n` "{n} can’t see";
  - `chperm.access.except` "Except";
  - `chperm.access.add` "Add role or person";
  - `chperm.access.addException` "Add exception";
  - `chperm.access.more` "and {n} more";
  - `chperm.access.reason.server` "{name}: a server-wide role hides it";
  - `chperm.access.reason.higher` "{name}: a higher role hides it";
  - `chperm.access.reason.member` "{name}: hidden from them here";
  - `chperm.access.locked` "This is at or above your highest role.";
  - `chperm.access.chip` "{name}, {count}, remove";
  - `chperm.access.fixedChip` "Owner and admins, always";
  - `chperm.access.added` "{name} can now see #{channel}";
  - `chperm.access.removed` "{name} can no longer see #{channel}";
  - `chperm.access.wouldHide` "Saving this would hide #{name} from you. Add a role you hold first.";
  - `chperm.advanced` "Advanced permissions";
  - `chperm.custom` "Custom permissions".

  Keep `chperm.privateHint`. T8 deletes the keys it leaves unused (`chperm.private`, `chperm.who`,
  `chperm.create.private`, `chperm.create.roles`).
- [ ] **Step 2: Generate and check:**
  - `node scripts/gen-gpui-strings.mjs`
  - `node scripts/check-ui-copy.mjs`
  - `npx vitest run packages/web/src/strings`
- [ ] **Step 3: Commit:** `strings: the channel access picker`.

### Task 7: UI: the `AccessPicker` component

**Files:**
- Create: `clients/desktop/dilla-desktop-ui/src/components/access_picker.rs`. Register it in `components/mod.rs`.
- Test: `clients/desktop/dilla-desktop/tests/a11y_components.rs` and `tests/components.rs`.

**Interfaces:**
- Produces (plain types; `dilla-desktop-ui` does not depend on `dilla-client`):
  ```rust
  pub struct PickerChip { pub key: SharedString, pub label: SharedString, pub detail: SharedString,
                          pub name: SharedString, pub removable: bool, pub hover: Vec<SharedString> }
  pub struct PickerOption { pub key: SharedString, pub label: SharedString, pub person: bool }
  pub struct AccessPicker { /* id, title, fixed: PickerChip, access, except: Option<Vec<PickerChip>>, options, add_label, except_label */ }
  impl AccessPicker {
      pub fn new(id: impl Into<ElementId>, title: SharedString, fixed: PickerChip) -> Self;
      pub fn access(self, chips: Vec<PickerChip>) -> Self;
      pub fn except(self, chips: Option<Vec<PickerChip>>) -> Self;
      pub fn options(self, options: Vec<PickerOption>, add_label: SharedString, except_label: SharedString) -> Self;
      pub fn on_remove(self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self;
      pub fn on_add(self, f: impl Fn(&SharedString, bool /*except*/, &mut Window, &mut App) + 'static) -> Self;
  }
  ```
- **Layout.** The chips wrap. Use the Signal tokens of `pill.rs`/`tag.rs`, and the muted token for the fixed chip.
  **Plan decides** the layout the design leaves to the builder: chips are 24 px high with an 8 px gap, the Except row
  starts on its own line with its label, and Add is the row's last item.
- **Add.** Add is a combobox: a text field with a listbox under it, options filtered by substring. Roles come first
  (`person == false`).
- **Keyboard.**
  - Tab moves through the chips.
  - Delete or Backspace on a removable chip calls `on_remove`.
  - Enter on Add opens the search.
  - Escape closes it and returns focus to Add.
- **Hover and focus.** Hovering or focusing a chip shows `hover` in the shared tooltip.

- [ ] **Step 1: Write the failing tests:**
  - `access_picker_chips_are_a_list_of_named_buttons`;
  - `backspace_on_a_chip_removes_it`;
  - `delete_on_the_fixed_chip_does_nothing`;
  - `enter_on_add_opens_the_search_and_escape_returns_focus`;
  - `the_add_search_lists_roles_before_people`;
  - `focusing_a_chip_shows_its_member_list`.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-desktop --test a11y_components --locked access_picker`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command, plus `--test components`. Both pass.**
- [ ] **Step 5: Commit:** `ui: the access picker`.

### Task 8: Desktop: the picker in the edit view and the create dialog

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/server_settings/body.rs` (an `access_draft: Option<AccessDraft>`; the
    edit view's Save also calls `save_access`; `set_private` is no longer called from the view);
  - `clients/desktop/dilla-desktop/src/screens/server_settings/body/draw.rs:690-1016`:
    - the picker sits at the top of Permissions, with `chperm.privateHint` under it when the draft is private;
    - the grid moves under a collapsed `chperm.advanced` disclosure;
    - "Who has settings here" becomes `chperm.custom`;
    - the grid filter already drops View channel (T4).
  - `clients/desktop/dilla-desktop/src/screens/create/flows.rs:549-700` (the private switch and role ticks become the
    picker; it sends `PrivateAccess`).
  - `packages/web/src/strings/chperm.ts`: delete the keys left unused, then regenerate.
- Create these fixtures:
  - `clients/desktop/parity/fixtures/server-settings/channel-access-public.json`;
  - `…/channel-access-private.json`;
  - `…/channel-access-exceptions.json`;
  - `…/create/channel-access.json`.
- Test:
  - `clients/desktop/dilla-desktop/tests/server_settings.rs`;
  - `tests/sign_in.rs` (`parity_create_channel_private` lives there).

**Interfaces:** consumes T4 (`access_view`, `draft_of`, `would_hide`, `hover_names`), T5 (`save_access`,
`PrivateAccess`), T6's keys and T7's `AccessPicker`.

- **Announcing.** Each chip add or remove announces `chperm.access.added`/`removed` through the view's existing `say`.
- **Hiding.** `would_hide` shows `chperm.access.wouldHide` above Save and disables Save.

- [ ] **Step 1: Write the failing tests:**
  - `the_picker_replaces_the_private_switch`;
  - `removing_everyone_asks_the_make_private_confirm` (the existing dialogs stay);
  - `adding_everyone_back_asks_the_make_public_confirm`;
  - `the_view_row_is_gone_from_the_advanced_grid`;
  - `chip_changes_are_a_draft_until_save`;
  - `the_would_hide_warning_shows_before_save`;
  - `the_afk_channel_shows_a_fixed_everyone_and_no_add`;
  - `the_create_dialog_makes_a_private_channel_with_a_person`;
  - the goldens:
    - `parity_server_settings_channel_access_public`;
    - `…_private`;
    - `…_exceptions`;
    - `parity_create_channel_access`.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-desktop --test server_settings --locked access`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Bless.** Bless the four new goldens, and re-bless the screens this task changes:
  - `server-settings-channel-permissions`;
  - `-b`;
  - `-private`;
  - `create/channel-private`.
  Use `DILLA_PARITY_BLESS=1` on each named test only, and look at each image. Then run `--test server_settings` and
  `--test sign_in`: PASS.
- [ ] **Step 5: Commit:** `desktop: set who can access a channel with chips`.

---

# Part 3: The releases channel

### Task 9: Markdown: headings, lists, tables and named links (parser)

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/markdown.rs`:
  - `Tree` and `Body` gain variants;
  - `Debug` stays redacted;
  - `parse` gains the block rules;
  - `inline` gains named links;
  - `has_link`/`strip`/`resolve_tree` recurse into the new variants.
- Test: the unit tests in `markdown.rs` (`the_grammar_table` and new tests).

**Interfaces:**
- Produces, in `markdown.rs`:
  ```rust
  Tree::Heading { level: u8 /* 1..=3 */, children: Vec<Tree> }
  Tree::List { ordered: bool, start: u32, items: Vec<ListItem> }
  pub struct ListItem { pub children: Vec<Tree>, pub nested: Option<Box<Tree>> } // nested is a Tree::List with no nesting of its own
  Tree::Table { head: Vec<Vec<Tree>>, rows: Vec<Vec<Vec<Tree>>> }
  Tree::NamedLink { href: String, text: Vec<Tree>, host: String }
  // Body mirrors each: Body::Heading { level, children: Vec<Body> }, Body::List { ordered, start, items: Vec<BodyItem> },
  // Body::Table { head: Vec<Vec<Body>>, rows: Vec<Vec<Vec<Body>>> }, Body::NamedLink { href, text: Vec<Body>, host }
  pub fn link_host(href: &str) -> Option<String>; // the url crate's host (punycode); a mailto's domain
  ```

**Grammar** (from the design). **Plan decides** the details the design leaves open:
- **Headings.** `#`, `##` or `###` plus a space at the start of a line. `####` and deeper are level 3. A `#` without
  the space is text.
- **Lists.**
  - A bullet item starts with `- ` or `* `. A numbered item starts with `N. `, and the first number is `start`.
  - An item indented by 2 or more spaces is nested one level under the previous item. Deeper indents fold into that
    one level.
  - A blank line ends the list.
- **Tables.**
  - A table is a header row with at least one `|`, then a separator row of `---` cells (alignment colons allowed and
    ignored), then rows until a line without `|`.
  - Leading and trailing pipes are optional.
  - Cells are inline-parsed, with no blocks inside.
  - A row with fewer cells is padded with empty cells. Extra cells are dropped.
- **Named links.** `[text](address)` becomes a link only when `safe_link(address)` is `Some`. Otherwise all of it stays
  literal. The text is inline-parsed without links, and the shown host is always `link_host(href)`. `![…](…)` and raw
  HTML stay literal.
- **Cost.** The O(n log n) bound holds on 16 000 bytes. Block detection is per line, and the named-link scan uses the
  existing link work budget.

- [ ] **Step 1: Write the failing tests:**
  - `headings_one_to_three_and_deeper_as_three`;
  - `a_hash_without_a_space_is_text`;
  - `bullet_and_numbered_lists_with_one_level_of_nesting`;
  - `a_second_level_of_nesting_folds_into_the_first`;
  - `a_numbered_list_keeps_its_start`;
  - `a_pipe_table_needs_its_separator_row`;
  - `table_cells_hold_inline_markdown`;
  - `a_short_table_row_is_padded_and_a_long_one_cut`;
  - `a_named_link_keeps_its_text_and_shows_its_host`;
  - `a_named_link_to_an_unsafe_address_stays_literal` (`javascript:`, `ftp:`, credentials);
  - `a_named_link_whose_text_is_an_address_still_shows_the_real_host`: `[https://github.com](https://evil.example/x)`
    gives host `evil.example`.
  - `a_non_ascii_host_shows_as_punycode`;
  - `a_mailto_named_link_shows_the_domain`;
  - `images_and_html_stay_literal`;
  - `mixed_and_malformed_blocks_stay_literal`;
  - `a_parsed_body_stays_out_of_debug` (extended to the new variants);
  - `a_16000_byte_body_parses_in_bounded_work`: a test-only step counter, `#[cfg(test)] fn work() -> usize`, bumped in
    the index build and the scans, stays ≤ 64 · n · ⌈log2 n⌉ on 16 000 bytes of `[`, `|`, `-` and `#` runs.
  - The `the_grammar_table` rows for each construct.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-desktop --lib --locked screens::messages::markdown`.
- [ ] **Step 3: Implement.** Until T11, `body.rs` handles the new `Body` variants by drawing their plain text, so the
  crate builds.
- [ ] **Step 4: Run the Step 2 command, then `cargo test -p dilla-desktop --lib --locked screens::messages`. Both
  pass.** **Plan decides:** the deprecated web parser (`packages/web/src/screens/markdown.ts`) keeps its grammar, and its
  tests stay green unchanged.
- [ ] **Step 5: Commit:** `desktop: markdown headings, lists, tables and named links`.

### Task 10: Strings: markdown reading and the releases setting

**Files:**
- Modify:
  - `packages/web/src/strings/en.ts` (markdown reading);
  - `packages/web/src/strings/admin.ts` (the setting);
  - `clients/desktop/dilla-desktop/src/strings.rs` (generated).

The design names the strings but not their wording. **Plan decides** the copy below.

- [ ] **Step 1: Add the keys:**
  - markdown reading:
    - `shell.message.heading` "heading level {level}";
    - `shell.message.list.one` "list, 1 item";
    - `shell.message.list.n` "list, {n} items";
    - `shell.message.cell` "{header}: {text}";
    - `shell.message.namedLink` "{text}, {host}".
  - the setting:
    - `admin.releases.label` "Releases channel";
    - `admin.releases.hint` "The Bot posts dilla’s release notes here. Nobody else can write in it.";
    - `admin.releases.name` "Channel name";
    - `admin.releases.unavailable` "Release posts aren’t available on this server.";
    - `admin.releases.noBot` "Install the Bot in this server to turn this on.";
    - `admin.releases.off.title` "Stop release posts?";
    - `admin.releases.off.body` "#{name} stays as a read-only channel. You can delete it like any channel.";
    - `admin.releases.off.confirm` "Stop posting";
    - `admin.releases.error.other` "Could not change the releases channel ({code}). Try again.".
- [ ] **Step 2: Generate and check:**
  - `node scripts/gen-gpui-strings.mjs`
  - `node scripts/check-ui-copy.mjs`
  - `npx vitest run packages/web/src/strings`
- [ ] **Step 3: Commit:** `strings: markdown reading and the releases channel`.

### Task 11: Desktop: rendering and reading the new markdown

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/messages/body.rs`. The draw covers:
    - headings, at the text scale's three sizes;
    - list markers and the nested indent;
    - a table in a horizontally scrolling box, inside the message column;
    - a named link: its text in the link style, then " (host)" in the muted token.
    The read-aloud walker (`body.rs:740-770`) speaks T10's keys.
  - `clients/desktop/dilla-desktop/src/screens/messages/links.rs:150-160` (`hrefs` includes named links, so the link
    menu and the open action work).
- Create: `clients/desktop/parity/fixtures/messages/release-post.json`: a Bot post whose body is
  `docs/deploy/releases/v0.1.0-gpui14.md`.
- Test: the unit tests in `body.rs` and `links.rs`; `clients/desktop/dilla-desktop/tests/messages.rs`.

**Interfaces:** consumes T9's `Body` variants and T10's keys.

- [ ] **Step 1: Write the failing tests:**
  - `a_heading_is_read_as_a_heading_with_its_level`;
  - `a_list_is_read_with_its_item_count`;
  - `a_table_cell_is_read_with_its_column_header`;
  - `a_named_link_is_read_as_text_and_host`;
  - `hrefs_include_named_links`;
  - `a_wide_table_scrolls_inside_the_message` (the row's width never exceeds the column);
  - `parity_messages_release_post` (native golden `messages-release-post`).
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::messages`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Bless and check.** Bless the new golden only, and look at it. Run `--test messages` and `--test links`:
  PASS.
- [ ] **Step 5: Commit:** `desktop: draw and read headings, lists, tables and named links`.

### Task 12: Core: 16 000-byte bodies from the Bot (protocol 04 and vectors)

**Files:**
- Modify:
  - `core/dilla-core/src/envelope/mod.rs:16-24,91-100`:
    - add `pub const MAX_BODY_BOT: usize = 16_000`;
    - `EnvelopeType::Message`'s `body_limit()` becomes `MAX_BODY_BOT`;
    - `Edit` stays at `MAX_BODY_LONG`;
    - add `pub fn sender_allows(kind: EnvelopeType, body_len: usize, sender: identity::Kind) -> bool`: a type-0 body
      over `MAX_BODY_LONG` is allowed only for `Kind::Bot`.
  - `core/dilla-core/src/client/messages.rs`:
    - `send_prepare` (`:1807`) refuses a body over `MAX_BODY_LONG` from a `Kind::User` device (`E_ENVELOPE_LIMIT`);
    - `bot_send_prepare` (`:1435`) allows `MAX_BODY_BOT`.
  - `core/dilla-core/src/client/sync.rs:968-1000`. In the `Application` arm, after `validate_cached_sender`: when
    `!sender_allows(r.envelope.kind, body.len(), r.sender.kind)`, store the row as `(STATUS_CANNOT_DECRYPT,
    "E_ENVELOPE_LIMIT")`.
  - `core/dilla-core/src/client/history.rs` (the bundle entry import at `:1245`) and
    `core/dilla-core/src/client/archive.rs:737`: a type-0 body over 4 000 bytes is imported only when
    `account_kind::attested_kind(c, sender_user) == Some(Kind::Bot as u8)`. Otherwise the entry is dropped, as a failed
    check is.
  - `internal/bot/native/groups.go:1046-1050`: an event body may be up to 16 000 bytes when the event's sender kind is
    1 (Bot), and 4 000 otherwise.
  - `core/dilla-core/src/vectors/mod.rs:855-865`: the over-limit case is 16 001.
  - `packages/protocol-vectors/src/generate.ts` and `protocol/vectors/envelope.json`:
    - a reject `a message body one byte over 16000` (`E_ENVELOPE_LIMIT`);
    - a new section `sender_limits`: `[[sender_kind, type, body_len, accepted]…]`, with these cases:
      - `[0,0,4000,1]`;
      - `[0,0,4001,0]`;
      - `[1,0,16000,1]`;
      - `[1,0,16001,0]`;
      - `[1,1,4001,0]`.
  - `protocol/04-envelope-and-franking.md` (§ Envelope limits: the sender rule) and `protocol/07-versioning.md` (one row:
    behaviour change, no version bump; older cores show a Bot body over 4 000 bytes as unreadable).
- Create: `core/dilla-core/tests/client_body_limits.rs`.

**Interfaces:**
- Consumes: `identity::Kind` and `account_kind::attested_kind`.
- Produces: `envelope::MAX_BODY_BOT` and `envelope::sender_allows`, which T18 relies on, and the reason
  `E_ENVELOPE_LIMIT` on a refused row.

- **Plan decides** how the core recognises a Bot sender:
  - live rows use the MLS credential's kind (`r.sender.kind`), which is authenticated with the message;
  - shared and restored entries, which carry no credential, use the instance's attested account kind;
  - an unknown kind is a member.

- [ ] **Step 1: Write the failing tests.**
  - In `client_body_limits.rs` (the Bot peer is built like `client_bot_events.rs`'s `ready_bot()`):
    - `the_bot_can_send_16000_bytes`;
    - `a_bot_message_of_16000_bytes_is_shown`;
    - `a_member_cannot_send_4001_bytes`;
    - `a_members_message_of_4001_bytes_is_refused_on_receipt` (a peer whose core skips the send check, through the test
      support's raw envelope sender);
    - `a_shared_history_entry_over_4000_from_a_member_is_dropped`;
    - `a_shared_history_entry_of_16000_from_the_bot_is_imported`;
    - `a_restored_entry_over_4000_from_a_member_is_dropped`.
  - In `envelope/mod.rs`: `validate_enforces_every_limit` gains a type-0 body at 16 000 (ok), at 16 001 (refused) and
    an edit at 4 001 (refused).
  - In Go: `TestABotEventBodyMayHold16000BytesFromABotOnly` in `internal/bot/native/groups_test.go`.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-core --test client_body_limits --locked`
  - `cargo test -p dilla-core --lib --locked envelope`
  - `go test ./internal/bot/native -run TestABotEventBody`
- [ ] **Step 3: Implement,** then regenerate the vectors with `npm run vectors`.
- [ ] **Step 4: Run them and see them pass.** Also run:
  - `cargo test -p dilla-core --test vectors_native --locked`;
  - `--test client_history`;
  - `--test client_archive`;
  - `go test ./internal/api -run 'Envelope|Franking'` (readable channels keep 4 000).
- [ ] **Step 5: Commit:** `core: a Bot message may hold 16 000 bytes, a member’s 4 000`.

### Task 13: CI: the signed releases feed

**Files:**
- Create: `scripts/releases-feed.mjs` and `scripts/releases-feed.test.mjs`.
- Modify:
  - `.github/workflows/desktop-gpui-sign.yml`:
    - a `workflow_dispatch` trigger with input `releases_only: true`;
    - in that mode a `releases-gate` job, a `releases-sign` job and the `feed` job run, and the build jobs are skipped;
    - the existing desktop path also builds and signs `releases.json`.
  - `.github/workflows/release.yml`: after the release is created, run
    `gh workflow run desktop-gpui-sign.yml --ref main -f releases_only=true`. The job gets `actions: write` and reads
    no secret.
  - `scripts/desktop-gpui-pages.mjs`:
    - `build` also places `releases/releases.json` and `.sig`;
    - in releases-only mode it carries the live `gpui-alpha/` files forward byte for byte, after verifying them under
      the pinned keys, as it already does for `beta/`;
    - `verify` checks all of it.
  - `scripts/check-ci-workflow.mjs` (`checkDesktopGpuiSignWorkflow`): pin the new jobs, the one secret step
    (`DESKTOP_METADATA_KEY_A`, in `releases-sign` only) and the dispatch's permissions.

**Interfaces:**
- Produces the feed at `https://dilla-chat.github.io/dilla/releases/releases.json` and `.json.sig`. **Plan decides**
  the path: a new folder, so `beta/` and `gpui-alpha/` keep their bytes.
- The document's canonical bytes are `JSON.stringify(doc) + "\n"`:
  ```json
  { "format": 1, "channel": "releases", "publishedAt": "…Z", "expiresAt": "…Z (publishedAt + 90 days)",
    "releases": [ { "tag": "v0.1.0-gpui14", "kind": "server", "version": "0.1.0-gpui14", "title": "…",
                    "publishedAt": "…Z", "body": "…exactly gh release view --json body…" } ] }
  ```
- `releases` lists the newest 20 published releases, newest first.
  - The kind is `server` for a `v*` tag and `desktop` for a `desktop-gpui-v*` tag. Other tags are skipped.
  - Drafts are skipped.
- **Domain separation.** `channel` is `"releases"`, which `desktopdownload.Verify` refuses as a desktop channel. The
  releases verifier refuses every channel but `"releases"`.
- The feed uses the same detached Ed25519 scheme and key slot A as `desktop-gpui-feed.mjs`, and the pins come from
  `clients/desktop/release-trust.json`.
- Usage:
  - `releases-feed.mjs build <outDir>` (reads releases through `gh api`);
  - `releases-feed.mjs verify <json> <sig>`.

- [ ] **Step 1: Write the failing tests:**
  - in `releases-feed.test.mjs`:
    - `builds the newest 20 releases, newest first, by kind`;
    - `skips drafts and unknown tags`;
    - `keeps each body byte for byte`;
    - `verify refuses an unsigned, tampered, expired or non-releases document`;
    - `a desktop feed never verifies as the releases feed`.
  - in `desktop-gpui-pages.test.mjs`:
    - `releases-only build keeps gpui-alpha and beta byte for byte`;
    - `refuses a live gpui-alpha that does not verify`.
  - in `check-ci-workflow.test.mjs`:
    - `the releases-only dispatch skips the build jobs`;
    - `only releases-sign names the metadata key`.
- [ ] **Step 2: Run them and see them fail:**
  `node --test scripts/releases-feed.test.mjs scripts/desktop-gpui-pages.test.mjs scripts/check-ci-workflow.test.mjs`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command and see it pass.**
- [ ] **Step 5: Commit:** `ci: sign a releases feed beside the desktop feed`.

### Task 14: Server: fetching and verifying the feed; `[releases] feed_url`

**Files:**
- Create:
  - `internal/releasefeed/feed.go` (verify);
  - `internal/releasefeed/poll.go` (the poller);
  - `internal/releasefeed/feed_test.go`;
  - `internal/releasefeed/poll_test.go`;
  - `internal/releasefeed/testdata/` (feeds signed with a test key).
- Modify:
  - `internal/config/config.go` (`Releases Releases \`toml:"releases"\``, with `FeedURL string \`toml:"feed_url"\``);
  - `internal/config/defaults.go` (the default is the pinned URL from T13; an explicit `""` turns the feature off);
  - `internal/config/validate.go` (a non-empty value must be `https://`).

**Interfaces:**
- Consumes: `desktopdownload.PinnedKeys()` and `internal/clock`.
- Produces:
  ```go
  type Release struct { Tag, Kind, Version, Title, Body string; PublishedAt time.Time } // Kind "server" | "desktop"
  type Feed struct { PublishedAt, ExpiresAt time.Time; Releases []Release }
  const MaxFeedBytes = 4 << 20
  const MaxReleases = 20
  func Verify(feed, sig []byte, keys []ed25519.PublicKey, now time.Time) (Feed, error)
  type Options struct { URL string; Keys []ed25519.PublicKey; Client *http.Client; Clock clock.Clock; Log *slog.Logger
                        Active func(context.Context) (bool, error); OnFeed func(context.Context, Feed) }
  const PollEvery = 30 * time.Minute
  func NewPoller(o Options) *Poller
  func (p *Poller) Run(ctx context.Context)
  func (p *Poller) Wake()
  ```
- `Verify` checks:
  - format 1 and channel `releases`;
  - publication not in the future (5 minutes of skew), not expired, and expiry at most 93 days after publication;
  - at most 20 entries;
  - each kind is `server` or `desktop`, each tag matches its kind's pattern, and each body is valid UTF-8.
- **Polling.**
  - The poller fetches only when `Active` reports true: at least one community has the channel on, and the Bot is
    enabled.
  - It polls every `PollEvery`, plus jitter of up to 3 minutes from the clock's seed. **Plan decides** the jitter.
  - A failed fetch waits for the next poll. **Plan decides:** no retries.
  - `Wake` polls now (T16 calls it on a turn-on).
  - It logs outcome codes only: never the URL or a body.

- [ ] **Step 1: Write the failing tests:**
  - `TestAValidFeedVerifies`;
  - `TestAnUnsignedFeedIsIgnored`;
  - `TestATamperedFeedIsIgnored`;
  - `TestAnExpiredFeedIsIgnored`;
  - `TestAFeedUnderAnUnpinnedKeyIsIgnored`;
  - `TestADesktopFeedNeverVerifiesAsTheReleasesFeed`;
  - `TestMoreThanTwentyEntriesIsRefused`;
  - `TestThePollerSleepsWhileNoCommunityIsOn` (a fake clock and a counting HTTP server);
  - `TestThePollerFetchesEveryThirtyMinutesWhileActive`;
  - `TestAFailedFetchWaitsForTheNextPoll`;
  - `TestAnEmptyFeedURLTurnsTheFeatureOff` (config);
  - `TestAPlainHTTPFeedURLIsRefused` (config).
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/releasefeed ./internal/config`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command and see it pass.**
- [ ] **Step 5: Commit:** `dillad: fetch and verify the signed releases feed`.

### Task 15: Server: migration 00062 and the releases store

**Files:**
- Create:
  - `internal/store/sqlite/migrations/00062_releases.sql`;
  - `internal/store/postgres/migrations/00062_releases.sql`;
  - `internal/store/sqlite/schema/055_releases.sql`;
  - `internal/store/postgres/schema/055_releases.sql`;
  - `internal/store/releases.go` (the interface);
  - `internal/store/sqlite/releases.go`;
  - `internal/store/postgres/releases.go`;
  - `internal/store/releases_test.go`;
  - `internal/store/releases_migration_test.go`.
- Modify:
  - `internal/store/store.go` (`Repository` embeds `Releases`);
  - `internal/store/schema_test.go`;
  - `internal/store/dump.go`;
  - `internal/store/contract_test.go`.
  Follow the entries 00061/054 added.

**Interfaces:**
- Produces:
  ```go
  type CommunityReleasesRow struct { CommunityID id.ID; Enabled bool; ChannelID *id.ID; EnabledAt int64; UpdatedBy id.ID; UpdatedAt int64 }
  type ReleasePostRow struct { CommunityID, ChannelID id.ID; Tag string; Event, Kind uint8; CreatedAt int64; PostedAt *int64 }
  const ReleaseEventPublished, ReleaseEventRunning uint8 = 0, 1
  const ReleaseKindServer, ReleaseKindDesktop uint8 = 0, 1
  type Releases interface {
      GetCommunityReleases(ctx context.Context, community id.ID) (CommunityReleasesRow, error) // ErrNotFound when none
      PutCommunityReleases(ctx context.Context, row CommunityReleasesRow) error
      ListEnabledReleaseCommunities(ctx context.Context) ([]CommunityReleasesRow, error)
      PutReleasePost(ctx context.Context, row ReleasePostRow) (bool, error) // inserts unless the key exists
      ListPendingReleasePosts(ctx context.Context, community id.ID) ([]ReleasePostRow, error) // posted_at NULL, oldest first
      MarkReleasePosted(ctx context.Context, community, channel id.ID, tag string, event uint8, at int64) (bool, error)
  }
  ```
- **Tables.**
  - `community_releases(community_id PK → communities ON DELETE CASCADE, enabled 0|1, channel_id, enabled_at,
    updated_by, updated_at)`.
  - `release_posts(community_id, channel_id, tag, event, kind, created_at, posted_at NULL)`.
    - Its primary key is `(community_id, channel_id, tag, event)`, the exactly-once key.
    - CHECKs: `event IN (0,1)`, `kind IN (0,1)` and `length(tag) BETWEEN 1 AND 64`.
    - It has an index on `(community_id) WHERE posted_at IS NULL`.
  - The design's five columns are kept. **Plan decides** two extra columns: `kind`, so the Bot is told which release
    kind it posts, and `created_at`, for order.
- The down migration drops both tables.

- [ ] **Step 1: Write the failing tests:**
  - `TestReleasePostKeyIsExactlyOnce`;
  - `TestMarkReleasePostedIsIdempotent`;
  - `TestPendingPostsAreOldestFirst`;
  - `TestCommunityReleasesRoundTrip`;
  - `TestReleasesMigrationUpAndDown`;
  - the schema, dump and contract entries.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/store/... -run 'Release'`. Run it on Postgres too,
  with `DILLA_TEST_PG`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command on both engines, then `go test ./internal/store/...`. All pass.**
- [ ] **Step 5: Commit:** `store: the releases channel setting and its exactly-once posts`.

### Task 16: Server: the releases route, the marker and the posting rights

**Files:**
- Create: `internal/api/releases.go` and `internal/api/releases_test.go`.
- Modify:
  - `internal/api/postpolicy.go:115-124` (the class-0 rule);
  - `internal/api/roles.go:1058-1070` (`overwritePath`: the releases channel's send bits are fixed);
  - `internal/api/channels.go:870-885` (the releases channel keeps its kind and mode, as the AFK channel does);
  - `internal/api/afk.go`'s start-up ensure, or a sibling `EnsureReleasesChannels` called from the same place in
    `internal/dillad/server.go` (drift restore);
  - `internal/dillad/routes.go` (register the routes).

**Interfaces:**
- Consumes:
  - T15's store;
  - T14's `Poller.Wake`;
  - `bot_channels.go`'s `proposeBotInto` and `BotChannelEvents`;
  - `store.MarkBotChannel`;
  - the Bot installation's managed role;
  - `SetChannelHistoryPolicy`.
- Produces:
  - `GET /v1/communities/{community}/releases` (any member) answers
    `200 [enabled uint, channel_id bstr16|null, availability uint]`.
    - Availability 0 means available.
    - 1 means unavailable on this server: no Bot on the instance, or an empty `feed_url`.
    - 2 means the Bot is not installed (no ready installation).
    - `channel_id` is null when the marked channel is deleted.
  - `PUT /v1/communities/{community}/releases`, body `[enabled uint, channel_id bstr16|null]`, answers `204`.
    - Only a human member who is the owner or holds `manage_channels` may call it.
    - Turning it on needs availability 0 (else `409 E_RELEASES_UNAVAILABLE`) and a live end-to-end text channel of the
      community. That channel is not the AFK channel, and no other live channel carries the marker.
    - In one transaction, turning it on:
      - sets `settings_json` to `{"releases":"builtin"}`;
      - marks the channel as a Bot channel, with the caller as `MarkedBy`;
      - writes the `@everyone` overwrite with `send_messages` denied (other bits kept);
      - writes the Bot managed role's overwrite with `send_messages` allowed;
      - sets the history policy to All (-1);
      - upserts `community_releases` (enabled, channel, `enabled_at = now` when it was off).
    - After the commit it calls `BotChannelMarked`, `proposeBotInto`, `Deps.ReleasesHooks.Enabled` and
      `Poller.Wake`.
    - Turning it off sets `enabled = 0` only.
  - `const releasesBuiltinSettings = \`{"releases":"builtin"}\``.
  - `func isReleasesChannel(ch store.ChannelRow) bool`.
  - `type ReleasesHooks interface { Enabled(ctx context.Context, community, channel id.ID) error }` on `Deps`, with
    `NoReleasesHooks` as the default (the `BotChannelEvents` pattern). T17's `ReleasePosts` implements it.
- **Post policy.** In a releases channel, a class-0 upload from anyone but the community's ready Bot is
  `403 "only the Bot posts in the releases channel"`. This holds whatever their bits. Classes 1 and 2 are unchanged, so
  reactions, pins and history sharing still work.
- **Overwrites.** On a releases channel, a PUT or DELETE that would change any overwrite's `send_messages` allow or
  deny bit is `403 "the releases channel's posting rights are fixed"`. Every other bit may change, so the access picker
  works there.
- **Drift.** At start-up, for each enabled community whose marked channel is live, the server puts back these things,
  with one null-actor audit row each:
  - the two send overwrites;
  - the Bot-channel mark;
  - the marker.
  The name is never reset.

- **Plan decides** the Bot-channel mark. The design has the owner's client mark the channel. The Bot-channel route
  needs `manage_community` (`humanForBot`), but the design lets `manage_channels` turn this on. So the releases route
  writes the mark itself, the AFK way, and the Bot-channel route keeps its authority.

- [ ] **Step 1: Write the failing tests** (`releases_test.go`, on both engines):
  - `TestOnlyTheOwnerOrManageChannelsTurnsItOn`;
  - `TestTurningOnMarksAndLocksTheChannel`: marker, Bot channel, the two overwrites and history All.
  - `TestAvailabilityNamesTheReason`: no Bot gives 1, an empty feed gives 1, not installed gives 2.
  - `TestTurningOnWhileUnavailableIsRefused`;
  - `TestTheAFKChannelCannotBeTheReleasesChannel`;
  - `TestOwnerCannotPostInTheReleasesChannel`;
  - `TestAdministratorCannotPostInTheReleasesChannel`;
  - `TestModeratorAndMemberCannotPostInTheReleasesChannel`;
  - `TestBotPostsAndMembersReactInTheReleasesChannel`;
  - `TestReleasesOverwritesKeepTheirSendBits`;
  - `TestTheViewBitStillChangesOnTheReleasesChannel`;
  - `TestDriftIsRestoredAndARenameSurvives`;
  - `TestTurningOffKeepsTheMarkerAndTheChannel`;
  - `TestAChannelPatchCannotMakeItReadable`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api -run 'Releases|ReleasesChannel'`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command and see it pass.** Then run `go test ./internal/api` (the post-policy and
  overwrite suites).
- [ ] **Step 5: Commit:** `dillad: the releases channel route, its marker and its posting rights`.

### Task 17: Server: release posts, Bot feed kind 12, the confirm route

**Files:**
- Create: `internal/api/release_posts.go` and `internal/api/release_posts_test.go`.
- Modify:
  - `internal/gateway/codec.go:160-185` (`BotEventRelease uint64 = 12`);
  - `internal/api/bot_feed.go`:
    - pending posts are sent live when poked;
    - they are sent again in every cold-start snapshot, after the overwrites and before `snapshot_end`;
  - `internal/dillad/server.go` (start the poller with `OnFeed: posts.FeedArrived`, and call `posts.Started` with
    `cmd/dillad`'s `Version`);
  - `protocol/02-delivery-service.md` (the kind-12 row);
  - `protocol/09-http-api.md` (the two releases routes and the confirm route);
  - `protocol/10-community-bot.md` (release posts).

**Interfaces:**
- Consumes: T14's `Feed` and T15's store.
- Produces:
  ```go
  type ReleasePosts struct { /* Repo, Feed hooks, Clock, Log */ }
  func (p *ReleasePosts) Enabled(ctx context.Context, community, channel id.ID) error // T16's ReleasesHooks; queues the newest server and desktop release
  func (p *ReleasePosts) FeedArrived(ctx context.Context, f releasefeed.Feed)          // queues entries published at or after enabled_at
  func (p *ReleasePosts) Started(ctx context.Context, version string) error           // queues "running" for tag "v"+version
  ```
- **Bot feed kind 12** `release`:
  `[community_id, channel_id, event uint(0 published, 1 running), kind uint(0 server, 1 desktop), tag tstr, title tstr, body tstr]`.
  - It is sent only for a pending row whose tag the current verified feed lists.
  - A running row whose tag the feed does not list is sent with empty title and body. The Bot then posts the upgrade
    line alone.
- **Confirm route.** `POST /v1/bot-runtime/communities/{community}/release-posts`, body
  `[channel_id, tag tstr, event uint]`, answers `204`.
  - Only the community's ready Bot may call it, through `botSocketChain`.
  - It sets `posted_at`.
  - It is idempotent: a second call is also `204`.
- **Running posts.**
  - `Started` queues a running post only when `version` matches `^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`. A dev build queues
    nothing.
  - It queues one only for enabled communities whose channel is live.
  - The tag is `"v" + version`, and the kind is server.
- **What gets queued.** Nothing is queued for a community that never turned the channel on. Nothing is posted while
  the Bot is uninstalled: rows wait, and are sent on the next Bot identify.

- [ ] **Step 1: Write the failing tests:**
  - `TestTurningOnQueuesOnlyTheNewestOfEachKind`;
  - `TestANewServerEntryIsQueuedOnce`;
  - `TestOlderEntriesThanTheTurnOnAreNotBackfilled`;
  - `TestTwoStartsOnOneVersionQueueOneRunningPost`;
  - `TestADevBuildQueuesNoRunningPost`;
  - `TestAPendingPostIsSentAgainUntilTheBotConfirms` (live and in the snapshot);
  - `TestOnlyTheCommunitysBotConfirms`;
  - `TestARecreatedChannelGetsTheNewestPostsAgain`;
  - `TestACommunityThatNeverTurnedItOnGetsNothing`;
  - `TestTheReleaseEventCarriesNoOtherCommunity`;
  - in `internal/gateway/bot_feed_test.go`: `TestKind12IsEncodedAsDocumented`.
- [ ] **Step 2: Run them and see them fail:**
  `go test ./internal/api ./internal/gateway -run 'Release|Kind12'`.
- [ ] **Step 3: Implement.** Update the three protocol docs.
- [ ] **Step 4: Run the Step 2 command and see it pass.** Then run `go test ./internal/api ./internal/gateway`.
- [ ] **Step 5: Commit:** `dillad: queue release posts exactly once and hand them to the Bot`.

### Task 18: Bot: posting release notes

**Files:**
- Create:
  - `cmd/dillabot/release_post.go` and `cmd/dillabot/release_post_test.go`;
  - `internal/bot/service/release_runtime.go` (`ReleaseSender`, modelled on `WelcomeSender` in
    `welcome_runtime.go:105-160`);
  - `internal/bot/strings/releases.go` and `internal/bot/strings/releases_test.go`.
- Modify:
  - `internal/bot/gatewayclient/frame.go` (decode kind 12);
  - `cmd/dillabot/feed_handlers.go` (route kind 12 to the release worker);
  - `internal/bot/client` (the confirm route call).

**Interfaces:**
- Consumes:
  - T17's kind 12 and confirm route;
  - T12's 16 000-byte rule;
  - `webhookMentions(text, false)` and `DefangMarkers`;
  - `SendCoordinator`;
  - native state area 8.
- Produces:
  ```go
  const maxReleaseBody = 16000
  func releaseOperationID(community, channel id.ID, tag string, event uint64) id.ID // SHA-256("dilla.bot.release.v1\x00"‖community‖channel‖tag‖0x00‖event)[:16]
  func releaseText(e releaseEvent) string                                         // published: "# {title}\n\n{body}\n\n[Release page](https://github.com/dilla-chat/dilla/releases/tag/{tag})"
  func fitRelease(text string, footer string) string                              // cut at the last '\n' that fits, then botstrings.ReleaseCut() and the footer
  // botstrings:
  func ReleaseRunning(tag string) string // "This server now runs {tag}"
  func ReleaseCut() string               // "The full notes are on the release page."
  ```
- **Episodes.** Each post is an episode in state area 8, under the prefix `dilla.bot.releases.v1/`, keyed by the
  operation id. Its value is `[status, msg_id|null]`. The publish post's `msg_id` comes from `PreparedSend.MessageID`.
- **A running event:**
  - when the publish episode for `(channel, tag)` holds a `msg_id`, the Bot posts `ReleaseRunning(tag)` as a reply
    (`reply_to` = that id);
  - otherwise it posts `ReleaseRunning(tag) + "\n\n" + releaseText(...)`.
  **Plan decides** where the upgrade reply points, which the design leaves to the builder.
- **Defanging.** The body is defanged before it is fitted: `webhookMentions(text, false)`, then `DefangMarkers`.
- **Confirming.** The Bot confirms to dillad only once the send receipt is final. A refused send (not a Bot channel)
  stays pending and is not confirmed. It never logs the body or the title.

- [ ] **Step 1: Write the failing tests:**
  - `TestAPublishedReleaseIsPostedWithItsNotesAndLink`;
  - `TestARunningReleaseRepliesToItsPublishPost`;
  - `TestARunningReleaseWithNoPublishPostCarriesTheNotes`;
  - `TestNotesOverTheLimitAreCutAtALineAndKeepTheLink`: a 20 000-byte body gives ≤ 16 000 bytes, ending in the cut
    line and the link.
  - `TestReleaseNotesNeverPingAnyone` (`@everyone`, `@here`, `<@…>` and `[dilla-music:…]` are all inert);
  - `TestARestartMidPostNeverSendsTwice` (same operation id; the native outbox is reused);
  - `TestTheBotConfirmsOnlyAFinalReceipt`;
  - `TestAnUnknownEventKindIsStillSkipped` (kinds 13 and up);
  - `TestReleaseRunningCopy`.
- [ ] **Step 2: Run them and see them fail:**
  `go test ./cmd/dillabot ./internal/bot/... -run 'Release'`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 command and see it pass.** Then run `go test ./cmd/dillabot ./internal/bot/...`.
- [ ] **Step 5: Commit:** `bot: post dilla’s release notes into the releases channel`.

### Task 19: Client: releases state, turning it on and off, the notify default

**Files:**
- Modify:
  - `clients/desktop/dilla-client/src/http/routes.rs` (`GetReleases`, `PutReleases`);
  - `clients/desktop/dilla-client/src/features/server_admin.rs` (`load_releases` and `set_releases`);
  - `clients/desktop/dilla-client/src/state/server_admin.rs` (the per-community `ReleasesSettings`, read again on op 54
    `community_changed`);
  - `clients/desktop/dilla-client/src/features/notify.rs:146-174` (`effective_notify_mode`);
  - the composer gate: `chperm.cannotSend` is shown for the releases channel unless this account is the Bot.
- Test: `clients/desktop/dilla-client/tests/server_settings.rs` and the unit tests in `features/notify.rs`.

**Interfaces:**
- Consumes: T16's routes and T5's `create_channel_with`.
- Produces:
  ```rust
  pub enum ReleasesAvailability { Available, Unavailable, NoBot }
  pub struct ReleasesSettings { pub enabled: bool, pub channel: Option<ChannelId>, pub availability: ReleasesAvailability }
  impl ServerAdmin {
      pub fn load_releases(&self, community: CommunityId) -> Reply<ReleasesSettings>;
      pub fn set_releases(&self, community: CommunityId, on: bool, name: &str) -> Reply<()>;
  }
  ```
- **Turning it on.**
  - When `channel` is live, `set_releases` sends `PUT [1, channel]`.
  - Otherwise it creates a text channel named `channel_name(Text, name)` with `create_channel_with` (which also makes
    its group), then sends `PUT [1, new_id]`.
  - **Plan decides:** a failed PUT after a create leaves an ordinary channel, which the error names.
- **Turning it off** sends `PUT [0, null]`.
- **Renaming** uses `update_channel`.
- **Notifications.** `effective_notify_mode` gains `releases: bool`. When no channel value is stored and `releases` is
  true, it answers `Mentions`, above the server's and the device's defaults.

- [ ] **Step 1: Write the failing tests:**
  - `turning_it_on_creates_the_channel_and_locks_it`;
  - `turning_it_on_again_reuses_the_marked_channel`;
  - `a_deleted_releases_channel_is_made_again`;
  - `turning_it_off_keeps_the_channel`;
  - `a_rename_from_the_setting_renames_the_channel`;
  - `the_releases_channel_defaults_to_mentions_even_when_the_device_says_everything`;
  - `an_explicit_channel_setting_still_wins`;
  - `the_composer_is_read_only_in_the_releases_channel_for_the_owner`.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-client --test server_settings --locked releases` and
  `cargo test -p dilla-client --lib --locked features::notify`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the Step 2 commands and see them pass.**
- [ ] **Step 5: Commit:** `client: turn the releases channel on and off`.

### Task 20: Desktop: the Releases channel setting

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/server_settings/body.rs` and `body/draw.rs` (in the Channels section: a
    `SettingsRow` with a `Toggle` and a name field; the disabled reason; the turn-off confirm);
  - `clients/desktop/dilla-desktop/src/screens/server_settings/model.rs` (load on open).
- Create:
  - `clients/desktop/parity/fixtures/server-settings/releases.json`;
  - `…/releases-unavailable.json`.
- Test: `clients/desktop/dilla-desktop/tests/server_settings.rs`.

**Interfaces:** consumes T19's `ReleasesSettings`, `load_releases` and `set_releases`, and T10's `admin.releases.*`
keys.

- **The switch.** It is disabled with `admin.releases.unavailable` or `admin.releases.noBot`. It shows only to the
  owner or `manage_channels` holders (`model.rs` `visible`).
- **Announcing.** The state is announced on change.
- **The name field.** It defaults to `releases`, and saves with the switch or on Enter when the switch is on.

- [ ] **Step 1: Write the failing tests:**
  - `the_switch_shows_the_reason_when_unavailable`;
  - `turning_off_asks_first_and_keeps_the_channel`;
  - `the_name_field_defaults_to_releases`;
  - `the_switch_is_keyboard_operable_and_announced`;
  - `parity_server_settings_releases`;
  - `parity_server_settings_releases_unavailable`.
- [ ] **Step 2: Run them and see them fail:**
  `cargo test -p dilla-desktop --test server_settings --locked releases`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Bless and check.** Bless the two new goldens, and re-bless `server-settings-channels` and `-b`, which
  this task changes. Look at each image. Then run `--test server_settings`: PASS.
- [ ] **Step 5: Commit:** `desktop: the releases channel setting`.

### Task 21: End to end on the real test host

**Files:**
- Create: `clients/desktop/dilla-client/tests/releases.rs`.
- Modify: `cmd/dilla-testhost` (a test-only feed endpoint and key, behind the `dilla_testhost` build tag, so the
  pinned production keys are untouched).

**Interfaces:** consumes T12–T19.

- [ ] **Step 1: Write the failing tests:**
  - `turning_the_channel_on_posts_the_newest_server_and_desktop_release`: the owner's client shows two Bot posts, with
    headings and a named link.
  - `a_new_feed_entry_is_posted_once`;
  - `starting_a_new_version_posts_a_reply_to_its_release`;
  - `a_restart_on_the_same_version_posts_nothing`;
  - `turning_the_channel_off_and_on_posts_nothing_new`;
  - `a_newcomer_gets_past_posts_from_an_admins_device` (history sharing, depth All);
  - `a_member_and_the_owner_cannot_send_there`;
  - `a_16000_byte_post_is_shown_and_a_members_4001_is_not`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test releases --locked`. Rebuild the test
  host and the Bot first.
- [ ] **Step 3: Implement the test host seam,** and fix whatever the tests find in the task that owns it.
- [ ] **Step 4: Run the Step 2 command and see it pass.**
- [ ] **Step 5: Commit:** `test: the releases channel end to end`.

### Task 22: Docs, notes, review, ci:local and push (controller)

- [ ] **Step 1 (haiku), protocol:** check that 02, 04, 07, 09 and 10 carry their tasks' changes, and that
  `npm run vectors` is clean.
- [ ] **Step 2 (haiku), user docs:**
  - `docs/user/getting-started.md`:
    - who reacted;
    - setting who can access a channel (chips, Except, Advanced permissions);
    - the releases channel (turning it on, renaming, turning it off);
    - headings, lists, tables and links in messages.
  - The README's "What works today".
  - `docs/deploy/README.md`: `[releases] feed_url`, its default, `""` to turn it off, and what the poll reveals (the
    instance's address to GitHub Pages, every 30 minutes while a community has the channel on).
  - Re-shoot `docs/user/screenshots` for the goldens this plan added.
- [ ] **Step 3: Release notes.** Write `docs/deploy/releases/<tag>.md`. Its **Before you upgrade** names:
  - migration 00062;
  - the Bot must update with dillad (kind 12, 16 000-byte posts);
  - desktops from before this release show a release post longer than 4 000 bytes as a message they can't read;
  - the new config key.
- [ ] **Step 4: Review and push.**
  - Run the whole-branch review (opus) with every Review Focus line, then one fix wave.
  - Run `npm run ci:local -- --changed --keep-going --jobs 8`.
  - Push and open the PR.
- [ ] **Needs Jonas:**
  1. Confirm the picker's and the setting's copy (T6, T10).
  2. Confirm the chip layout and the release-post golden.
  3. Turn the channel on in a real community, and see the newest server and desktop notes posted by the Bot.
  4. Confirm that the CI change, a server release dispatching the sign workflow, is acceptable.

---

## Contradictions and gaps found in the code (resolved here, for Jonas to confirm)

- **Bot-channel marking needs `manage_community`.** `humanForBot` (`internal/api/bot_installations.go:203`) requires
  it, but the design lets `manage_channels` turn the channel on. T16's route writes the mark itself.
- **Overwrites cannot stop the owner or administrators.** The owner short-circuit and Administrator resolve every bit
  (`postpolicy.go` checks `PermSendMessages` only). T16 adds a releases rule to the post policy.
- **The upgrade line is Bot message text.** It lives in Go `internal/bot/strings`, not in
  `packages/web/src/strings`.
- **"The two disabled reasons" covers three cases.** No Bot on the instance and an empty feed share one reason. A Bot
  that is not installed has its own.
- **The core enforces 4 000 bytes before it knows the sender.** `Envelope::decode` checks the limit before the sender
  is known, and `internal/bot/native/groups.go:1048` caps Bot events at 4 000. Shared and restored history rows carry
  no sender kind (`sender_kind: None`). T12 splits the limit into a structural 16 000 bytes plus a sender rule, and uses
  the attested account kind for history.
- **Older desktops refuse long Bot posts.** A desktop from before this release refuses a Bot body over 4 000 bytes as
  that one unreadable row. There is no wire bump. The release notes say so.
- **The Pages deploy replaces the whole site.** A server-release run must carry `gpui-alpha/` and `beta/` forward. The
  sign workflow is `workflow_run`-only today, so `release.yml` dispatches it, which needs `actions: write` but no
  secret.
- **Who reacted already has a tooltip.** A `ReactionTooltip` with faces exists, fed by a fixture-only `ReactionState`.
  T3 makes the row the one source and removes the slice. The deprecated web's strict 3-element reaction decoder is
  widened in T1.
- **`E_WOULD_HIDE` is a client-side check.** The server has none. The picker computes it before Save.
