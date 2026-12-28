# Account and Warnings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The desktop app says what happened to a person's channel, call, device and account, in one kind of banner with an order, and lets them delete their account.

**Architecture:** Six parts, each of which can ship alone. Parts 1 to 4 are desktop only. Part 5 is one operator command on the host. Part 6 is the Delete account page; it needs server 0.7.0, whose deletion is the trust plan's Part A. State that says *why* something ended is made in `dilla-client`, once; the desktop only words it. All banner rules (order, counting, folding, what is read out) are one pure function with table tests, and one component draws every banner.

**Tech Stack:** Rust (GPUI: `dilla-desktop-ui`, `dilla-desktop`; `dilla-client`), Go (`cmd/dillad`, `internal/ops`), the TypeScript string sources and their generator.

**Spec:** the design canvas, copied into the repository by the branch that ships it (artifact `67943f5e`, version `1798246909-7ea4`: 220 boards), with `2026-12-26-account-and-warnings-check.md` beside this plan (called `check.md` below) and the rulings recorded when it was accepted. That version has the corrections A1 to B8 and the boards L11 to L14 and D30 to D32 in it; what it still leaves open is in `check.md`, "Still open" (O1 to O8; O8 is left as drawn). The branch that builds a part copies `canvas/` to `docs/design/account-and-warnings-handoff/`. Boards are named W03, D27 and so on; every string is in `canvas/S-5-copy.dc.html`.

Paths: `U` = `clients/desktop/dilla-desktop-ui/src`, `D` = `clients/desktop/dilla-desktop/src`, `DT` = `clients/desktop/dilla-desktop/tests`, `C` = `clients/desktop/dilla-client/src`, `CT` = `clients/desktop/dilla-client/tests`, `S` = `clients/desktop/strings`. Line numbers are those of 702e94a58.

---

## What the code says today

| Question | Answer | Evidence |
|---|---|---|
| Which host work is new? | **One item: the operator's reset of recovery data** (Part 5). The proof, the deletion, "deleted" against "removed", and the mark in the list of direct messages are the trust plan's A2 to A6 | `README.md:140`; trust plan, Tasks A1 to A8 |
| Does the wire stay 10? | Yes. Part A only appends an element to two requests and one to a list. Part 5 changes no route | trust plan, "Old and new together" |
| How does a call's end reason reach the screen? | It does not. `RoomEnd::code` → `Voice::lost` → `after_end` writes `voice.call.error`, and the only reader looks at it while a call is *paused*. A reader hears "You left {where}." | `dilla-media/src/room.rs:527-556`, `D/screens/voice/session.rs:2223-2233`, `C/features/voice.rs:1191-1201`, `D/screens/voice/mod.rs:1131`, `D/screens/shell.rs:2906-2948` |
| Is every end stored? | No. When this device's own leaf is gone from the call group, `removed()` passes no reason at all | `C/features/voice.rs:1168-1189` |
| How does a lost channel reach the screen? | `set_state` replaces the state, `settle_selection` finds the channel gone and opens the first text channel. No word, and the composer keeps the focus, so the next Enter goes there | `D/screens/shell.rs:553`, `:585-645` |
| Where does its draft go? | To the prefs under the lost channel's key, for good. Nothing deletes it when the channel is gone | `D/screens/composer.rs:666-690` |
| How does the app notice that the computer slept? | It does not. `Instant` stands still during sleep on Linux and macOS and runs on Windows, so only a jump of the wall clock between two ticks works everywhere | no match in `C`, `D`, `dilla-media`; `D/seasonal/midnight.rs:8` knows the problem |
| How many banner components are there? | Five and a box: `U/components/banner.rs`, `settings/group.rs:165-262`, `link_banner.rs`, `dms/trust_alert.rs`, `dms/privacy.rs:217`, and `notice_box` in `D/screens/voice/mod.rs:6857` | |
| Where are they put in order? | Nowhere: `slots::banners` appends diagnostics, then trust, then the sync prompt, across the whole window | `D/slots.rs:339`, `D/screens/shell.rs:2439-2448`, `:2783` |
| Does F6 exist? Is there a bottom bar? | No, and no. The design draws no bar any more | `D/screens/shell/keys.rs`; `docs/user/getting-started.md:1019` |

## Global Constraints

- No wire bump, no migration, no store schema change. (The field that remembers a host's generation is quiet-failures' own.)
- No log line and no `Debug` output holds content, keys, ids, names, addresses or titles. New state that holds a name or a draft prints lengths only, as `RemovalNotice` does (`C/state/removed.rs:25-35`). `npm run check:log-privacy` passes.
- The app never tells a person that somebody else muted, reported or blocked them. "A moderator …" names nobody.
- Words come from `S-5-copy`; `check.md`, "Still open", has the few that differ. "The host", "the people who run it", "server" only for a community, "Dilla" for the app.
- Strings go into `S/*.ts`; `node scripts/gen-gpui-strings.mjs` writes `D/strings.rs`, which nobody edits. `node --test scripts/gen-gpui-strings.test.mjs` and `npm run check:copy` pass.
- Tokens only. The one new thing is the icon `octagon-alert`.
- No motion in a banner. Everything can be done with the keyboard, and every state has words, not only a colour.
- Rust commands, from the clone's root: `CARGO_BUILD_JOBS=2 TMPDIR=<your scratch folder> npm run cargo -- test -p <crate> --locked <filter>`; below `cargo test -p <crate> <filter>`. An implementer runs only the tests the task names; CI runs the rest, the `#[ignore]`d host tests among them.
- Before each commit: `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets --locked -- -D warnings`; for Go `gofmt -l` and `go vet` on the touched packages.
- Git: `git add <paths>`, `git commit -s --only <paths> -F <message file>` with the implementer's own trailers. One commit per task. No `add -A`, stash, amend, rebase or `--no-verify`.

## The neighbours

| Plan | What we build on | Where a drawing changes it |
|---|---|---|
| quiet-failures (`fix/quiet-failures`) | Task 1 (`update_view`, `UpdateStep`), Task 2 (`AccountFailure`, `E_ACCOUNT_DELETED` counts as sure, and a cause of its own for a host restored from an older backup, told by the instance's generation: its ruling I1, being built), Task 3 (`boot::ended`, `AppView::client_ended`, `Composer::flush_draft`, `boot::unsent_text`), Task 4 (`SignInError::NoBackupState`) | **Task 1:** "Update Dilla to continue." with a full stop; "{host} needs a newer Dilla. Update the app."; **Try again** after "No update is ready…". **Decision 7:** each cause gets its own words (Task 3.2). **Decision 8:** "Copy unsent text" becomes "Copy draft" with the channel named (Task 3.1), or a row for each draft and "Copy all drafts" (Task 3.2). **Task 4:** a title and one more sentence (Task 1.3). None of it needs a change in that branch before it lands |
| trust, Part A (server 0.7.0) | A3 (`act` 1), A4 (the route), A5 (`E_ACCOUNT_DELETED`), A6 and A7 (`DmSummary.deleted`, `absent_name`, `dm_title`) | None. Old messages of a deleted person read as its A7 has them. The picture's file ("within about a day") is Part A's too. The design's host item "accept a fresh sign-in at the provider as the proof" is **not built** (trust ruling 7), and so D32 is not built as drawn (Task 6.4) |
| mute at once (`fix/mute-at-once`) | Must be merged before Task 2.2: both change how a call ends in `C/features/voice.rs` and `D/screens/voice/session.rs` | None |
| voice room (`feat/voice-room`) | Its 1.4 moves the stage's parts. Whoever comes second rebases Tasks 2.3 and 4.2 | None |
| moderation (`feat/moderation`) | Its 1.4 adds a Host side to Settings: `settings_map.rs`, `settings_host.rs`, `router.rs`. Task 6.2 touches the same three. No banner in common | None |

## Review Focus

1. **The channel list is empty for a moment** (a reconnect, a restarted host, a server that is being joined again). Expected: no "no longer available", the draft stays. Task 2.4: `a_list_that_was_not_read_loses_no_channel`.
2. **The person deleted the channel themself.** Expected: they land in another channel without a warning and without a held Enter. Task 2.4: `my_own_deletion_is_no_loss`.
3. **Enter in the mention list, or in an input method, right after the swap.** Expected: it picks the word; the hold stays for the Enter that would send. Task 2.5: `choosing_a_mention_does_not_use_up_the_hold`.
4. **A call ends and another begins within the same second** (a moderator's move, a rejoin after a deafen). Expected: no reason is shown for the first. Task 2.2: `a_followed_move_says_no_end`.
5. **The answer to a deletion arrives after the host said the account is there.** Expected: the app never says "not deleted" about an account that is deleted a second later. Task 6.6: `one_yes_from_the_host_is_not_enough`.

## Order and releases

| Task | Must follow | May run beside |
|---|---|---|
| **Part 1: small fixes** | | |
| 1.1 The draft card's x | none | all |
| 1.2 Key dialogs | none | 1.1, Part 2 |
| 1.3 Sign-in, two cases | quiet-failures 4 | 1.1, Part 2 |
| 1.4 Documents | 1.1 to 1.3 | |
| **Part 2: lost warnings** | | |
| 2.1 The toast wraps and stays | none | 2.2, 2.4 |
| 2.2 The client says why a call ended | mute at once | 2.1, 2.4 |
| 2.3 The desktop says it | 2.1, 2.2 | 2.4 |
| 2.4 A lost channel | quiet-failures 3 (`flush_draft`) | 2.1 to 2.3 |
| 2.5 The first Enter is held | 2.4 | 2.3 |
| 2.6 Documents | 2.1 to 2.5 | |
| **Part 3: last screens** | | |
| 3.1 The full-window form and the draft | quiet-failures 3 | Parts 1, 2 |
| 3.2 A deleted account, a stop, another host, a restored host, several drafts | 3.1; quiet-failures' cause for a restored host | |
| 3.3 Documents | 3.2 | |
| **Part 4: one banner** | | |
| 4.1 The component | none | Parts 1 to 3 |
| 4.2 Every banner uses it | 4.1, 2.3, quiet-failures 1 | |
| 4.3 The order, as a function | none | 4.1, 4.2 |
| 4.4 Two slots, folding, counting, focus | 4.2, 4.3 | |
| 4.5 What is read out | 4.4 | 4.6 |
| 4.6 F6 | 4.4 | 4.5 |
| 4.7 "What this means" | 4.4 | 4.5, 4.6 |
| 4.8 Documents | all of Part 4 | |
| **Part 5: the operator's reset** | | |
| 5.1 The command | none | all |
| 5.2 A device repairs the data; documents | 5.1 | all |
| **Part 6: delete account** | trust Part A | |
| 6.1 The client's half | trust A4, A5 | 4.x |
| 6.2 The page | 6.1, 3.1; takes turns with moderation 1.4 (same three files) | |
| 6.3 The servers one owns | 6.2 | 6.4 |
| 6.4 Step 1, the proof | 6.2, 4.1 | 6.3 |
| 6.5 Step 2, the last press | 6.4 | |
| 6.6 The answer is lost | 6.5 | 6.8 |
| 6.7 The last screen here | 6.5, 3.2 | 6.8 |
| 6.8 A direct message with a deleted account | trust A7, 4.4 | 6.3 to 6.7 |
| 6.9 Live tests; documents | all of Part 6 | |

**Desktop alpha.50, cut on 28 December in the evening, no host work:** what is merged of Parts 1 and 2 by then. Order: 1.1, 1.2; then 2.4 with 2.5, because a message that goes to the wrong channel is the only one of these faults that cannot be taken back; then 2.1 to 2.3, 1.3. Part 3 joins if quiet-failures Task 3 is merged in time; else that task's own screen ships and Part 3 follows. 3.1 and 3.2 ship together.
**Desktop alpha.51:** Part 4 (and Part 3). It touches some twenty call sites and wants a release of its own.
**Server 0.6.1** (beside alpha.50, no migration): Part 5, else 0.7.0. Task 4.7 only asks the person to turn to the operator, so nothing waits for it.
**Server 0.7.0 and the desktop release with it:** Part 6.

Strongest model and a security review: 2.4, 2.5, 3.1, 5.1, 6.1, 6.4 to 6.7. The others are recipe work.

---

# Part 1: small fixes

### Task 1.1: The x on a draft's link card gets its own column

**Why:** the button is laid over the picture's corner (`U/components/attachments/link_card.rs:233-258`). Boards S01 to S06.

**Files:**
- Modify: `U/components/attachments/link_card.rs` (`DISMISS` 34, the group 232-265, its tests ~345), `D/screens/messages/previews.rs` (focus after removal)
- Test: units in `link_card.rs`, `DT/messages.rs`

**Interfaces:** Produces `DRAFT_WIDTH: Pixels = px(464.0)` (`preview::WIDTH` 432 + gap 8 + button 24). The sent card stays 432.

- [ ] **Step 1: Failing tests.** `a_draft_cards_text_wraps_like_the_sent_card` (same lines for a two-line title, with and without a picture); `the_x_covers_nothing` (the button's bounds and the card's do not meet, both sides are 24); `a_narrow_column_shrinks_the_card_not_the_x` (360 px); `removing_a_card_moves_to_the_next_x_then_the_composer` (two cards, Enter on the first, Delete on the second); `the_removal_is_read_out` ("Preview removed.", polite).
- [ ] **Step 2: Run** `cargo test -p dilla-desktop-ui link_card` and `cargo test -p dilla-desktop --test messages preview`. Expected: FAIL.
- [ ] **Step 3: Implement.** Card and button are siblings in one row; the button is at the top. Its name stays `previews.dismiss`; new string `previews.dismissed`.
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: the x of a link preview no longer covers its picture`

### Task 1.2: A dialog does not ask for a key that cannot work

**Why:** while the host holds recovery data that is not the account's, no key is right, but the dialogs ask for 52 characters and refuse them afterwards. Boards S09 to S12. The dialogs keep the app's own titles and buttons. The boards write "Cancel" where the app's dialogs say **Close** (`dialog.close`): it stays **Close**.

**Files:**
- Modify: `D/screens/user_settings/section.rs` (`key_refused` 598-606, the key dialog's body 1100-1160), `D/screens/user_settings/devices.rs` (`refused` 198, `refused_for_root` 209, `root_mismatch_line` 221), `D/screens/user_settings/sync.rs` (312-327 and its dialog), `S/en.ts`, `S/desktopOverrides.ts`
- Test: `DT/user_settings.rs`

**Interfaces:** Produces `fn key_dialog_body(state: &AppState) -> KeyDialogBody` with `enum KeyDialogBody { AskKey, CannotWork(String) }`, used by the two dialogs that need the recovery root: remove a device, sign out this device. Removing a device that was never listed needs no key and is untouched. **Turn on sync always asks** (ruling in review 1, over this plan's first text and board S12): `root_mismatch` is about the stored root only, turning sync on opens the state object, so the right key works; a wrong one gets the wrong-key line.

- [ ] **Step 1: Failing tests.** `no_key_field_while_the_recovery_data_is_not_ours` (remove and sign out: no text field; the dialog's own confirming button stays in its place and is unavailable, `Button::blocked(true)`; **Close** has the focus; neither a press on the confirming button nor Enter sends a request); `the_field_comes_back_when_the_data_is_right_again` (the state changes under the open dialog); `a_wrong_key_says_only_what_is_known` ("This key does not open this account’s recovery data. Check every character."); `an_unlisted_device_is_still_removed_without_a_key`.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --test user_settings key`. Expected: FAIL.
- [ ] **Step 3: Implement.** The box holds the sentence of `S-5-copy` ("Key dialogs") and nothing stands under it. The body text that asks for the key goes with the field; the line that names the device stays. The button **What this means** comes with Task 4.7 and then has the focus, as drawn; until then the box has none. `devices.rootMismatch` takes the same sentence, so the page and the banner agree.
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: no recovery key is asked for when none can work`

### Task 1.3: Sign-in tells a wrong key from a missing backup

**Files:**
- Modify: `D/screens/sign_in.rs` (the recovery-key step and quiet-failures' no-backup step), `S/en.ts:289`, `S/desktopOverrides.ts:136`
- Test: units in `sign_in.rs`, `DT/sign_in.rs`

**Interfaces:** Consumes `SignInError::{WrongKey, NoBackupState}` (quiet-failures 4). `signin.error.wrongKey` takes `{instance}`.

- [ ] **Step 1: Failing tests.** `a_wrong_key_names_the_other_ways` (case A's three sentences, S07); `a_missing_backup_has_a_title_and_no_field` (case B: title "This account cannot be recovered here yet", the existing sentence, "Your recovery key is not at fault, so it is not asked for again.", buttons **Back** and **Try again**, focus on Try again, S08); `try_again_keeps_the_key_already_typed` (one request, no second typing).
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::sign_in`. Expected: FAIL. **Step 3: Implement.** The kept key lives in the zeroing buffer the step already has and goes when the person leaves the step.
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: sign-in says when the backup is missing and not the key`

### Task 1.4: Documents of Part 1

- [ ] `docs/user/getting-started.md`: the wrong-key words at 1306 and 1288, "If the recovery data is not yours" (1322-1327). One line in the desktop release notes per task. Re-shoot the two device dialogs and the draft card (`npm run docs:shots:desktop`). New parity fixtures `messages/draft-card`, `user-settings/key-cannot-work`; every fixture is reachable from the running app.
- [ ] `npm run check:docs`, `check:copy`, `check:release-notes` pass. **Commit.**

---

# Part 2: warnings that get lost

### Task 2.1: The toast wraps, and a voice line stays 8 seconds

**Files:** Modify `U/components/toast.rs` (one line and `TOAST_MS` 2400 today). Test: units there, `DT/toasts.rs`

**Interfaces:** Produces `show_notice_in(window: Option<WindowId>, text: impl Into<SharedString>, action: Option<ToastAction>, cx: &mut App)`: kind `Info`, grows with its text as far as the window has room, `ACTION_TOAST_MS` with or without an action, a status region named "Message from Dilla". The look stays the app's (`toast` token), `check.md` F.

- [ ] **Step 1: Failing tests.** `a_long_notice_grows_with_its_text_at_900`; `a_notice_without_an_action_stays_eight_seconds`; `hover_and_focus_still_hold_it`; `other_toasts_keep_their_time`.
- [ ] **Step 2:** `cargo test -p dilla-desktop-ui toast`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: a notice wraps and stays long enough to read`

### Task 2.2: The client says why a call ended

**Files:**
- Create: `C/wake.rs`
- Modify: `C/state/voice.rs` (`OwnCall::error` 106, `VoiceState`), `C/features/voice.rs` (`lost` 1119-1164, `removed` 1168-1189, `after_end` 1191-1217), `C/client.rs` (starts the watch)
- Test: units in both, `CT/voice.rs`

**Interfaces, produces:**

```rust
pub enum EndReason { Closed, Removed, LeftServer, Lost, Away }
/// The last call that ended without this person's leave. Debug prints the reason, never `place`.
pub struct CallEnd { pub seq: u64, pub channel: ChannelId, pub community: Option<CommunityId>, pub place: String, pub reason: EndReason }
// VoiceState: pub ended: Option<CallEnd>
impl Voice { pub fn dismiss_end(&self, seq: u64); }
/// How long the computer slept between two ticks: only when the wall clock ran at least 60 s further than `tick`.
pub fn slept(before: SystemTime, now: SystemTime, tick: Duration) -> Option<Duration>;
```

- One rule decides, in `after_end`, after the AFK read has answered:

| Ended with | And | Result |
|---|---|---|
| anything | an AFK notice for this call (move, AFK, takeover, moderator) | no `CallEnd`; that notice speaks |
| anything | a rejoin or a followed move started | no `CallEnd` |
| `E_CALL_ENDED` | | `Closed` |
| `E_REMOVED`, or the own leaf is gone | the server is no longer listed, or its AFK read answers 403 or 404 | `LeftServer` |
| the same | | `Removed` |
| `E_DISCONNECTED` | a sleep within the last 2 minutes | `Away` |
| `E_DISCONNECTED` | | `Lost` |

- `voice.call.error` keeps its meaning for a paused call and is no longer written after an end. A new join clears `ended`.

- [ ] **Step 1: Failing tests.** `each_end_has_its_reason` (the table, one row each); `an_own_leaf_that_is_gone_is_a_removal`; `a_followed_move_says_no_end`; `my_own_leave_says_no_end`; `a_join_clears_the_last_end`; `call_end_debug_holds_no_place`; in `wake.rs`: `a_clock_that_jumps_a_minute_is_a_sleep`, `a_clock_set_back_is_not`, `a_slow_tick_is_not` (10 s late).
- [ ] **Step 2: Run** `cargo test -p dilla-client voice` and `cargo test -p dilla-client wake`. Expected: FAIL.
- [ ] **Step 3: Implement.** The watch ticks every 5 s, only while a call is up. The clock being set forward by hand can give `Away` for a real connection loss; both sentences are true then.
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Client: a call that ends by itself says why`

### Task 2.3: The desktop says it, where the person is

Boards W05 to W23, sheet `W-sheet`.

**Files:**
- Create: `D/screens/voice/ended.rs`
- Modify: `D/screens/voice/mod.rs` (`stage_notice` 1094, `notice_box` 6857, `preview` 6970), `D/screens/ring/mod.rs` (`afk_moved` 539), `D/screens/voice/afk.rs` (`NOTICE_SHOWN` 10 s), `D/screens/shell.rs` (`call_announcement` 2906, call site 2368), `S/en.ts`, `S/stage.ts:24`, `S/afk.ts:10` (a full stop)
- Test: units, `DT/voice.rs`

**Interfaces:** Produces `fn end_line(end: &CallEnd, state: &AppState) -> String` and `fn may_rejoin(end: &CallEnd) -> bool` (`Lost`, `Away`).

One rule for every voice notice: **off the call's stage** a toast (`show_notice_in`) in the window that had the call; **on it** a card until dismissed or joined again. Join again: `Lost` and `Away` only. For a reader the reason replaces "You left {where}.", once, politely, and there is one voice (review 1, I4): a notice (`show_notice_in`) reads itself through the window's announcer, so where a toast shows, `call_announcement` says nothing and Task 2.3 announces nothing itself; on the stage, where the card stands instead, the card is silent and `call_announcement` says the reason. `show_notice_in` answers the notice's number; end it with `end_notice` when what it told of is over (joined again from elsewhere, the stage opened). No plain toast replaces a notice. The notice sees to the rest itself: its time stands still while a dialog is open in its window, it never covers the header, and when it goes (its action, `end_notice`, another notice) while its button has the keyboard, the composer gets it. So Task 2.3 shows one notice per end and moves no focus.

- [ ] **Step 1: Failing tests.** `each_reason_in_words` (five sentences; `LeftServer` names the server); `the_reason_replaces_you_left` (one announcement); `an_own_leave_is_still_you_left`; `on_the_stage_a_card_and_no_toast`; `off_the_stage_a_toast_and_the_card_when_the_stage_is_opened`; `join_again_only_after_a_lost_connection_or_a_sleep`; `the_empty_stage_names_the_channel` ("Nobody is in {channel}." with **Join voice**); `a_move_and_a_takeover_follow_the_same_rule`.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::voice::ended` and `cargo test -p dilla-desktop --test voice ended`. Expected: FAIL.
- [ ] **Step 3: Implement** with today's `notice_box`; Task 4.2 gives it the new look. `callStage.preview.nobody` ("Nobody is here yet") goes.
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: says why a call ended, and offers to join again`

### Task 2.4: A channel that is taken away is told, and its draft is not lost [security]

Boards W01, W02, W04; `check.md` C6.

**Files:**
- Create: `D/screens/shell/lost_channel.rs`
- Modify: `D/screens/shell.rs` (`set_state` 553, `settle_selection` 585-645, `select` 845, `pick_community` 1004), `D/screens/composer.rs` (`write_draft` 666, `switch_channel` 680), `D/screens/dms/conversation.rs:49` (the slot), `D/screens/server_settings/body.rs:1687` (marks an own deletion), `S/en.ts`
- Test: units, `DT/shell.rs`

**Interfaces, produces:**

```rust
/// Debug prints lengths only.
pub struct LostChannel { pub channel: ChannelId, pub name: String, pub landed: Option<String>, pub server: String, pub draft: Option<String> }
/// None unless the channel on screen was in `before`, is not in `now`, the list was read, and this person did not delete it.
pub fn lost(before: &AppState, now: &AppState, shown: ChannelId, mine: &HashSet<ChannelId>) -> Option<LostChannel>;
impl Composer { /// Takes the loaded channel's text and removes it from the prefs.
    pub fn take_draft(&mut self, cx: &mut Context<Self>) -> Option<String>; }
```

- The draft leaves the disk at that moment and is held in memory per client: it was written for a channel this person may no longer read. It goes when Dilla closes, on sign-out and on Forget. If the channel comes back while Dilla runs, the composer gets it back.
- The line goes on **Dismiss**, when a message is sent, or when the person opens something else. **Copy draft** leaves it standing.
- No line for a channel that is not on screen. If the server is gone too, the same line stands under the banner that names the server.

- [ ] **Step 1: Failing tests.** `a_channel_taken_away_is_named_with_the_one_shown_now`; `a_list_that_was_not_read_loses_no_channel`; `my_own_deletion_is_no_loss`; `the_draft_typed_just_before_can_be_copied` (within the 400 ms); `the_draft_is_not_on_the_disk_any_more` (the prefs hold no key of that channel); `the_draft_comes_back_with_the_channel`; `a_server_without_another_text_channel_says_so` (W04, `{server}` at both sizes); `the_line_goes_when_the_person_moves_on`; `lost_channel_debug_holds_no_text`; `it_is_read_once` ("{old} is no longer available to you. Now in {new}.", polite).
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::shell::lost_channel` and `cargo test -p dilla-desktop --test shell lost_channel`. Expected: FAIL.
- [ ] **Step 3: Implement** with `Banner::wrapped()`, `.action()` and `.secondary_action()` of today. `set_state` compares before it replaces `self.state`. Without another text channel the main column says "Choose another server or a direct message from the left."
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: says when a channel is taken away, and keeps the draft to copy`

### Task 2.5: The first Enter after the swap is held [security]

Board W03.

**Files:** Modify `D/screens/composer.rs` (`on_input_event` PressEnter 785, `send` 889), `D/screens/shell/lost_channel.rs`, `S/en.ts`. Test: units in `composer.rs`, `DT/shell.rs`

**Interfaces:** Produces `Composer::hold_next_enter(from: String, to: String)` and `Composer::release_hold()`.

- [ ] **Step 1: Failing tests.** `the_first_enter_sends_nothing` (no request, the text stays, the field shows "Not sent yet. This goes to {new}, not {old}. Press Enter again to send.", read out at once); `the_second_enter_sends_to_the_new_channel`; `choosing_a_mention_does_not_use_up_the_hold`; `an_enter_in_an_input_method_does_not_either`; `an_empty_field_keeps_the_hold`; `a_slash_command_is_held_too`; `opening_a_channel_by_hand_releases_it`; `dismiss_releases_it`; `a_hold_never_survives_a_sign_out`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --lib screens::composer hold`: FAIL. **Step 3: Implement.** The check stands in the Enter path before `send`, after the mention list and the input method. A click on a button is not held.
- [ ] **Step 4:** PASS. **Commit:** `Desktop: a message is not sent to a channel nobody chose`

### Task 2.6: Documents of Part 2

- [ ] `docs/user/getting-started.md`: "You are no longer a member" (1176) and a new paragraph for a lost channel; `docs/user/voice.md`: why a call ends and what one sees; `docs/design/flows/06-voice.md`: the table of ends. Release notes. Pictures: W01, W02, W12, W11. Parity fixtures `shell/lost-channel`, `shell/lost-channel-draft`, `voice/ended-lost`. Checks as in 1.4. **Commit.**

---

# Part 3: last screens

### Task 3.1: The full-window form, with the draft on it [security]

Boards L04, L06, L07. Builds on quiet-failures Task 3, which shows a screen at once and keeps the drafts.

**Files:**
- Modify: `D/screens/boot.rs` (`Boot` ~40, `splash` 194, `unsent_text`), `D/app.rs` (`Screen::Fatal` arm 2228, the forget dialog), `S/desktopOverrides.ts:11-15`, `S/en.ts`
- Test: units in `boot.rs`, `DT/shell.rs`

**Interfaces, produces:**

```rust
pub struct LastScreen { pub title: String, pub body: Vec<String>, pub warning: Option<String>, pub drafts: Vec<KeptDraft>, pub draft_note: String, pub primary: Act, pub more: Vec<Act>, pub quiet: Option<(String, Act)> }
/// `StartAgain` and `TryAgain` do the same (quiet-failures' Reload); only the label differs.
pub enum Act { Forget, StartAgain, TryAgain, SignIn, OtherHost, CloseWindow, ClearAgain }
/// Replaces quiet-failures' `unsent_text`; newest channel first. Debug prints counts.
pub struct KeptDraft { pub place: String, pub text: String }
pub fn last_screen(boot: &Boot, host: &str, running: bool, drafts: Vec<KeptDraft>) -> Option<LastScreen>;
```

- [ ] **Step 1: Failing tests.** `a_device_that_was_refused_while_running` (L07's words) and `…_at_a_start` (L04's); `one_draft_is_shown_with_its_channel`; `the_focus_starts_on_copy_draft_else_on_the_primary`; `copying_is_said` ("Draft copied."); `forgetting_promises_no_sign_in` (L06: "If your account still exists, …"); `title_and_first_paragraph_are_read_at_once`.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::boot`. Expected: FAIL.
- [ ] **Step 3: Implement.** The draft's text scrolls inside itself above 4 lines (76 px, as drawn). `quiet` is a sentence with a text button under the other buttons; only L13 has one. Several drafts are Task 3.2's. The starting and clearing states keep the small splash. The names of channels come from the state the app still holds; without one: "an unsent draft".
- [ ] **Step 4: Run.** Expected: PASS. **Commit:** `Desktop: a full window says that this device was signed out, with the draft`

### Task 3.2: A deleted account, a stop, another host, a restored host, and several drafts [security]

Boards L05, L08, L11 to L14; words in `S-5-copy` ("Other device, once known", "While running", "Dilla stopped", "Another host answers", "Host restored from a backup"); `check.md` O2, O3, O7.

**Files:** Modify `D/screens/boot.rs`, `C/state/mod.rs` (`AccountState`), `C/client.rs` (`sign_out` 3303), `S/en.ts`. Test: units in both, `DT/shell.rs`

**Interfaces:** Produces `AccountState::ended: Option<Ended>` with `enum Ended { Refused, Deleted }`: `Deleted` only for the host's `E_ACCOUNT_DELETED`. Consumes `AccountFailure::{Broken, OtherHost}` and quiet-failures' cause for a restored host (use the name that branch gives it; it is not there yet).

| Cause | Board | Buttons | Never |
|---|---|---|---|
| `Broken` | L11, the code from `AccountFailure::code()` (`E_STORAGE` on the board is a stand-in) | **Start again** | |
| `OtherHost` | L12 | **Try again**, **Sign in to another host** | Forget |
| the host was restored and does not know this device | L13 | **Try again**; under it, quiet: "Only if they tell you to, and it clears those messages from this device:" **Forget this device** (opens L06's dialog; the button is described by that sentence) | Forget as a button of the first rank |
| `Refused`, `Deleted` | L04, L07, L05, L08 | as in 3.1 | |

- L13's second sentence as drawn claims more than the app knows (`check.md` O2). Build: "{host} was restored from an older backup and no longer knows this device. That does not mean that somebody removed it." The rest is as drawn.
- Several drafts, on every one of these screens (L14): the group "{n} unsent drafts", newest channel first; a row for each with its channel, one line of text and **Copy** (named "Copy the draft for {channel}"); then **Copy all drafts**, joined by blank lines. Above 4 rows the rows scroll and **Copy all drafts** stays in view. The note under the count is the screen's own, in the plural: "They are cleared with the rest when you forget this device." (L07, L08) · "Copy them first. They may not be there after the restart." (L11) · "They stay here until you forget this device." (L12) · "They stay here as long as you keep this device." (L13).
- The focus follows one rule on all of them: **Copy draft** or **Copy all drafts** when there is a draft, else the primary button (`S-2-keyboard`; the boards L11 to L13 put it on the primary: `check.md` O3).

- [ ] **Step 1: Failing tests.** `a_deleted_account_is_called_deleted_only_on_the_hosts_word`; `a_removed_device_never_reads_deleted`; `it_does_not_say_who_deleted_it` (no "from another device"); `a_stop_says_that_nothing_was_deleted_and_shows_its_code`; `at_a_start_a_stop_says_could_not_start` ("Dilla could not start on this device", else L11's words); `another_host_warns_against_forgetting` (**Forget** is not among the acts); `a_restored_host_offers_forget_only_quietly` (not primary, not in `more`); `a_restored_host_is_never_called_a_removal` (neither "signed out" nor "nobody removed"); `three_drafts_have_three_rows_and_one_copy_all`; `copying_one_and_copying_all_are_said` ("Draft copied.", "{n} drafts copied."); `with_a_draft_enter_never_restarts` (the focus, on L11); `no_draft_in_debug_or_log`. In `DT/shell.rs`: `a_restored_host_shows_its_screen_with_the_draft`.
- [ ] **Step 2:** `cargo test -p dilla-client ended`, `cargo test -p dilla-desktop --lib screens::boot`, `cargo test -p dilla-desktop --test shell restored`: FAIL. **Step 3: Implement.** Until server 0.7.0 no host sends `E_ACCOUNT_DELETED`, so those words sleep; this is safe to ship before.
- [ ] **Step 4:** PASS. **Commit:** `Desktop: each way an app can end has its own words`

### Task 3.3: Documents of Part 3

- [ ] `docs/user/getting-started.md:987-988` and "Your device was signed out"; a new entry for each of the three causes under "When something is wrong" (Dilla stopped, another host, a restored host). `docs/deploy/README.md`, beside the restore (1069): devices added after the backup show L13; what the operator does then. Release notes. Pictures L04, L07, L13, L14. Parity fixtures `boot/revoked` changed, `boot/revoked-running`, `boot/stopped`, `boot/other-host`, `boot/host-restored`, `boot/three-drafts`. **Commit.**

---

# Part 4: one banner

### Task 4.1: The component

Sheet `B-sheet-component`.

**Files:** Modify `U/components/banner.rs` (all), `clients/desktop/design/icons.ts` (`octagon-alert`, with its hash), the generated icons. Test: units there, `DT/components.rs`

**Interfaces, produces:**

```rust
pub enum BannerForm { Line, Card }
impl Banner {
    pub fn line(id, tone, text) -> Self;
    pub fn card(id, tone, text) -> Self;
    pub fn action(self, action: BannerAction) -> Self;   // drawn in the order given
    pub fn fold(self, folded: bool, short: impl Into<SharedString>, on: ToggleHandler) -> Self;
    pub fn more(self, count: usize, open: bool, on: ToggleHandler) -> Self;
}
pub struct BannerAction { pub id: &'static str, pub label: SharedString, pub name: Option<SharedString>, pub kind: ActionKind, pub on_press: ClickHandler }
pub enum ActionKind { Plain, Primary }
```

- Line: `bg-2`, bottom `hairline-2`, a 3 px bar in the tone, text 12.5/19, padding 8 12 8 15, gap 12, row gap 6. Card: `surface-2`, `danger-soft`, `warn-soft`, 1 px edge, radius 6, text 12/18, padding 10 12, gap 10. Buttons 24 high. Text always wraps; its basis is 260 px, so buttons drop under it.
- Danger is the octagon, warning the triangle, info `›`. A plain button inside a tinted card has an `fg-3` edge, as the boards now draw it.
- The banner is a group named "Danger", "Warning" or "Notice"; it is never live by itself.

- [ ] **Step 1: Failing tests.** `tone_is_never_colour_alone` (changed: three glyphs, no X); `the_longest_text_is_whole_at_900` (the recovery sentence with a long address: no clipping, buttons below); `buttons_drop_under_the_text_in_a_narrow_column` (368 px); `tab_goes_actions_then_more_then_fold`; `escape_does_nothing`; `every_edge_on_every_ground_reaches_three_to_one` (computed from the tokens).
- [ ] **Step 2:** `cargo test -p dilla-desktop-ui banner`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `UI: one banner in two forms`

### Task 4.2: Every banner uses it

**Files:**
- Delete: `U/components/link_banner.rs`, `U/components/dms/trust_alert.rs`, `removed_note` (`U/components/dms/privacy.rs:217`), `Banner` and `BannerTone` in `U/components/settings/group.rs:165-262`
- Modify: `D/screens/voice/mod.rs` (`notice_box`), and the call sites: `messages/mod.rs:154`, `dms/picker.rs:284`, `dms/conversation.rs`, `diagnostics/{banner,removed}.rs`, `server_settings/{view.rs:900,body/draw.rs:1914}`, `voice_settings/section.rs:789,1527`, `user_settings/{profile.rs:207,section.rs:451,927,1130,sync.rs:171}`, `factor/{setup.rs:1165,frame.rs:402,settings.rs:1026,step_up.rs:304}`, `onboarding/{done.rs:407,signup.rs:877}`, `create/flows.rs:1225,1397`, `bot_admin/music_page.rs:504`, `sign_in.rs`
- Test: the screens' existing tests; parity pictures

- [ ] **Step 1: Failing test.** `there_is_one_banner` in `DT/components.rs`: a source scan finds no other type named `Banner`, `LinkBanner` or `TrustAlert`.
- [ ] **Step 2: Implement.** Over the shell and the conversation: `line`. In settings, dialogs, onboarding and on the stage: `card`. An error that was read out as an alert in settings is still read out, through the announcer. Words change only where `S-5-copy` says "changed"; the compare button shows "Compare safety numbers" and carries the name in its accessible name.
- [ ] **Step 3: Run** `cargo test -p dilla-desktop-ui`, the touched screens' tests, and the parity run for these screens; list every changed picture in the report. **Commit:** `Desktop: every banner is the same component`

### Task 4.3: The order, as one function

**Files:** Create `D/screens/notices/order.rs`. Test: units there

**Interfaces, produces:**

```rust
pub enum WindowNotice { Own(OwnTrust), Recovery, Refused(RefusedKind), Offline(LinkStatus), Left(Vec<String>), Sync }
pub enum ConversationNotice { LostChannel, AfterLeaves, Number { user: UserId, comparable: bool }, DeletedAccount }
pub struct Slot<T> { pub shown: Vec<T>, pub counted: Vec<T> }
pub fn window_slot(state: &AppState, now: Instant, link: &LinkClock, seen: &Dismissed) -> Slot<WindowNotice>;
pub fn conversation_slot(state: &AppState, channel: ChannelId, lost: Option<&LostChannel>) -> Slot<ConversationNotice>;
/// "a", "a and b", "a, b and c", "a, b, c and 5 others".
pub fn names(list: &[String]) -> String;
```

- Window: own account, then recovery data, both always shown. Then the state of the connection: refused, or offline or connecting (after 5 s). The two exclude each other, and each **always has its own line**, never counted. Servers left has a line of its own when neither stands; else it alone is counted, as "1 more" on that line. Sync only when the slot is empty; never counted.
- `Changed` and `Unlisted` at once: one banner with `Changed`'s words. Together with `Recovery` its text is the one of "Banner 3a, beside banner 4": it sends the person to the operator.
- Conversation: the lost channel, a deleted account, numbers that changed (the first shown, the rest counted), "after this member leaves" counted under them.

- [ ] **Step 1: Failing tests**, one table each: `the_window_slot` (every board of B-01 to B-22 as a row, B-16 to B-18: own account, recovery, offline, and "1 more" for the servers left), `the_conversation_slot` (B-19, B-20, W01, L10), `offline_is_never_counted` (every combination), `offline_waits_five_seconds_and_comes_back_at_once` (the wait starts anew after each connection), `dismissing_hides_the_named_servers_not_a_later_one`, `names_up_to_three_then_others`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --lib screens::notices::order`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: the order of the warnings is one table`

### Task 4.4: Two slots, folding, counting, focus

**Files:** Create `D/screens/notices/mod.rs` (draws the slots). Modify `D/slots.rs:339`, `D/screens/shell.rs:2439-2448` and `:2783`, `D/screens/diagnostics/{banner,removed}.rs`, `D/screens/dms/conversation.rs:49-106`, `D/screens/user_settings/sync.rs:171-205` (each keeps its data and loses its drawing). Test: `DT/shell.rs`, `DT/dms.rs`

**Interfaces:** Produces `notices::window(ctx: &SlotCx, window, cx) -> Option<AnyElement>` and `notices::conversation(…)`. The conversation's slot stands over the log, not over the window. Per window: `Folds` (which of the two danger banners is folded, dropped when its condition ends) and `Opened` (whether "N more" is open, dropped when nothing is counted).

- [ ] **Step 1: Failing tests.** `own_account_and_recovery_can_be_folded_and_never_closed`; `a_fold_ends_with_its_condition`; `more_opens_and_the_button_keeps_the_focus`; `an_opened_list_that_shrank_is_closed_again`; `dismiss_moves_to_the_next_banner_then_the_composer`; `a_banner_that_ends_with_the_focus_in_it_does_the_same`; `one_that_ends_elsewhere_moves_nothing`; `conversation_notices_do_not_cross_the_sidebar`; `the_log_keeps_its_place_when_a_banner_comes` (its newest message stays visible).
- [ ] **Step 2:** `cargo test -p dilla-desktop --test shell notices`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: warnings stand in two places, in order`

### Task 4.5: What is read out, and when

Sheet `S-3-reader`.

**Files:** Create `D/screens/notices/spoken.rs`. Modify `D/screens/shell.rs:2385-2397` (`heard_root_mismatch` goes). Test: units

**Interfaces:** Produces `struct Spoken` with `fn next(&mut self, slot: &Slot<WindowNotice>, conv: &Slot<ConversationNotice>, visit: ChannelId, now: Instant) -> Option<Line>`; `Line { text: String, now: bool }`. One line per draw, so nothing the announcer holds is overwritten in the same frame.

- [ ] **Step 1: Failing tests.** `own_account_recovery_and_refusals_are_read_at_once_and_once`; `offline_is_read_after_five_seconds_and_back_online_only_after_it`; `a_banner_that_returns_within_a_minute_is_silent`; `two_at_once_read_the_higher_and_a_count` ("… and 1 more notice."); `the_sync_prompt_is_never_read`; `a_conversations_warning_is_read_once_a_visit_after_its_name`; `a_refused_action_is_not_overwritten`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --lib screens::notices::spoken`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: warnings are read out by weight`

### Task 4.6: F6 steps through the regions

**Files:** Modify `D/screens/shell/keys.rs`, `D/screens/shell.rs` (~2690), the keyboard page of Settings, `S/en.ts`. Test: `DT/shell.rs`

**Interfaces:** Produces the actions `NextRegion` (F6) and `PreviousRegion` (Shift+F6), and `fn regions(shell: &ShellView) -> Vec<Region>`: top bar, window notices, rail, sidebar, conversation notices, log, composer, members or thread, toast. A region with nothing to focus is skipped.

- [ ] **Step 1: Failing tests.** `f6_walks_the_regions_in_the_order_seen`; `an_empty_region_is_skipped`; `shift_f6_goes_back`; `f6_reaches_a_toasts_button_while_it_shows`; `f6_does_nothing_under_a_dialog`; `the_keyboard_page_lists_it`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test shell f6`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: F6 goes from region to region`

### Task 4.7: "What this means"

Board B-24.

**Files:** Create `D/screens/notices/recovery_dialog.rs`. Modify `D/screens/user_settings/section.rs:925-932` and Task 1.2's box (both get the button), `S/en.ts`. Test: `DT/dms.rs`

- [ ] **Step 1: Failing tests.** `it_opens_from_the_banner_the_page_and_the_key_dialogs`; `it_never_tells_to_remove_a_device` ("tell the people who run this host: they can remove it"); `open_devices_closes_it_and_goes_there`; `the_focus_returns_to_the_button_that_opened_it`; `it_closes_itself_when_the_data_is_right_again`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test dms what_this_means`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: explains what wrong recovery data means and what to do`

### Task 4.8: Documents of Part 4

- [ ] `docs/user/getting-started.md`: 368-371, 1019-1024 (5 seconds; still no status bar), 1322-1340, 1763-1811; the keyboard list. `docs/design/flows/05-trust-and-polish.md`: the two slots and the order. Release notes. Re-shoot `shell-reconnecting`, `shell-removed`, `privacy-changed` and the direct message with a changed number; new: B-16 opened, B-24. Fixtures: `shell/four-notices`, `trust/three-numbers`. **Commit.**

---

# Part 5: the operator resets an account's recovery data

### Task 5.1: `dillad admin user reset-recovery` [security]

**Why:** the banner tells the person to ask for it, and nobody can do it (`README.md:140`). The host keeps the first root it is given and answers 409 to another, so data that someone stored with a stolen sign-in stays for ever.

**Files:** Create `internal/ops/reset_recovery.go`, `…_test.go`. Modify `cmd/dillad/admin.go` (`nounUsage` "user", `adminUser` ~580), `cmd/dillad/admin_test.go`

**Interfaces, produces:**

```go
type ResetRecoveryResult struct { Root, State bool; Devices int } // what was there, and how many devices can store it again
var ErrNoDeviceLeft error // no device of the account is left that could store the data again
func ResetRecovery(ctx context.Context, repo store.Repository, uid id.ID, now int64) (ResetRecoveryResult, error)
```

`dillad admin user reset-recovery --id=ID | --username=NAME --yes`

- One transaction under the user lock (`LockUserForDeviceRegistration`): the rows of kind 0 (root) and 1 (state) go, their bytes are marked unreferenced, and one audit row `user.recovery_reset` is written. The bytes stay on the disk for the usual day (`blobs.gc_grace`), then the ordinary clean-up takes them. They are **not** purged: a purged root is refused later with `410 E_PRUNED`.
- Kinds 2 to 7 (history, settings) stay. The next device of the account that connects stores its own copy (`C/account/backups.rs:186-215`).
- **Refused without a device that is not revoked**: then nothing could store the data again, and the last copy would be gone. No flag gets around it.
- It cannot tell whose device answers first. The text it prints, and the guide, therefore say: first revoke the devices the person does not know, then have the password changed, then reset. If the warning returns, a wrong device is still signed in; nothing is lost, and it can be repeated.

- [ ] **Step 1: Failing tests**, on SQLite and Postgres: `TestResetRecoveryRemovesRootAndStateOnly`; `TestResetRecoveryKeepsTheBytesForTheGrace`; `TestResetRecoveryRefusesAnAccountWithoutADevice`; `TestResetRecoveryRefusesABotAndADeletedAccount`; `TestResetRecoveryWritesOneAuditRow`; `TestASecondResetSaysNothingWasThere`; `TestAfterAResetAnotherRootIsAccepted` (201 where it was 409, the old bytes too). In `cmd/dillad`: `TestUserResetRecoveryNeedsYes`, `TestUserResetRecoveryLogsNoName`.
- [ ] **Step 2: Run** `go test ./internal/ops -run ResetRecovery`, `go test ./cmd/dillad -run ResetRecovery`. Expected: does not compile. **Step 3: Implement** after the pattern of `ResetFactors` (`internal/ops/factors.go`). **Step 4: Run.** Expected: PASS. **Commit:** `dillad: the operator can reset an account's recovery data`

### Task 5.2: A device repairs it; documents of Part 5

- [ ] **Test** in `CT` (ignored, test host): `after_a_reset_the_warning_ends_and_the_key_works`: store a foreign root, see the warning, reset, reconnect: the warning is gone and a new device signs in with the key. Unit in `C/account/backups.rs`: `a_missing_root_is_stored_again_though_it_was_compared_before`.
- [ ] `docs/deploy/README.md` (beside 1150, with the three steps in order), `protocol/09` § Admin, `README.md:140` goes, `docs/user/getting-started.md:1326`, server release notes. `npm run check:docs`. **Commit.**

---

# Part 6: delete account (server 0.7.0)

### Task 6.1: The client's half [security]

**Files:** Create `C/features/account_delete.rs`. Modify `C/features/factors.rs` (`step_up` 677, `step_up_passkey_finish` 726: an `act`), `C/http/routes.rs`. Test: units, `CT/factors.rs`

**Interfaces, produces:**

```rust
pub enum StepUpAct { SignIn, DeleteAccount }          // sent as a third element only for DeleteAccount
pub enum Need { PasswordThenFactor, Factor }          // from FactorsView
pub struct DeleteProof { password: Option<StepUpToken>, factor: StepUpToken }  // no Debug, zeroed
pub enum DeleteOutcome { Deleted, StillOwner, ProofNeeded, Refused, Unknown }
pub enum Asked { Deleted, StillThere, NoAnswer }
impl Client {
    pub fn delete_account(&self, proof: DeleteProof) -> FactorReply<DeleteOutcome>;
    pub fn ask_whether_deleted(&self) -> FactorReply<Asked>;
}
pub const HOST_TOO_OLD: &str = "E_DELETE_UNSUPPORTED"; // a 400 to the first step-up with an act
```

- Before the request leaves, the client writes a mark ("this device asked for the deletion") to its prefs. `Refused`, `StillOwner`, `ProofNeeded` and `StillThere` clear it. The mark is not a name and not an id.
- The request is never sent twice by itself. A lost answer, a timeout and a 5xx are `Unknown`.
- `StillThere` needs two answers, 3 s apart. `Deleted` needs `E_ACCOUNT_DELETED` once. `E_UNAUTHENTICATED` is neither: the device was removed.

- [ ] **Step 1: Failing tests.** `an_ordinary_step_up_is_sent_as_before` (two elements); `what_each_kind_of_account_must_prove`; `an_old_host_is_recognised_before_anything_is_sent_to_the_route`; `a_deletion_is_sent_once` (the connection drops after the send); `one_yes_from_the_host_is_not_enough`; `a_refusal_keeps_the_mark_away`; `the_mark_survives_a_restart`; `no_proof_in_debug_or_log`.
- [ ] **Step 2:** `cargo test -p dilla-client account_delete`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Client: deletes the account with both proofs, and never guesses`

### Task 6.2: The page

Boards D01, D02, D07, D29, D30; `check.md` C3.

**Files:** Create `D/screens/delete_account/{mod,page}.rs`. Modify `D/router.rs:38-55` (`DeleteAccount = "deleteAccount"`), `D/screens/settings_map.rs:50-62` (last entry, `danger: true`, a rule before it), `D/slots.rs:~350`, `D/screens/search/settings_index`, `S/settingsRedesign.ts`. Test: `DT/settings_host.rs`, `DT/user_settings.rs`

- [ ] **Step 1: Failing tests.** `delete_account_is_last_after_a_rule`; `the_page_says_what_goes_and_what_stays` (the picture under *goes*); `settings_search_finds_it` ("delete account", "close account"); `offline_the_button_says_why_and_keeps_the_focus`; `an_old_host_says_so_after_the_first_try` (D30: the dialog closes, the row says "{host} runs a version that cannot delete an account from Dilla. Ask the people who run it to update it. They can also delete the account for you.", the button is unavailable and has the focus; forgotten at the next connection); `an_account_with_an_outside_sign_in_gets_one_more_line` (no password on the account, and the host offers an outside sign-in: the app knows no more, `C/features/factors.rs:162-194`, `:292`); `in_a_call_the_row_says_that_the_call_ends`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test user_settings delete_account`: FAIL. **Step 3: Implement.** An unavailable button takes the focus, is described by its row's sentence and has no hover fill. **Step 4:** PASS. **Commit:** `Desktop: a page that says what deleting an account does`

### Task 6.3: The servers one owns

Boards D03 to D06, D09.

**Files:** Create `D/screens/delete_account/owned.rs`. Modify `D/screens/settings_host.rs` (`Dest::ServerSection` with a way back), `D/screens/server_settings/body/draw.rs:2028` (the back link). Test: `DT/settings_host.rs`

**Interfaces:** Produces `fn owned(state: &AppState) -> Vec<OwnedServer>` (`Community::owner`, `C/state/channels.rs:16`) with `OwnedServer { id, name, others: Option<usize> }`; `None` while its members were not read: the row then shows no count.

- [ ] **Step 1: Failing tests.** `every_owned_server_is_a_row_and_blocks_the_button`; `one_without_other_members_can_only_be_deleted`; `the_ownership_page_opens_with_the_back_link_focused`; `the_link_and_escape_return_to_the_row_left`; `unsaved_changes_are_still_asked_about`; `a_handover_is_said_and_counted` ("{server} handed to {name}. One server left.", polite); `the_last_one_gone_frees_the_button`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test settings_host owned`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: an owner is led through their servers first`

### Task 6.4: Step 1, the proof [security]

Boards D10 to D19, D31; the ruling: password **and** second factor.

**D32 is not built as drawn.** It asks for a fresh sign-in at the outside provider ("Continue with Midgard ID"). The provider is not asked again (trust ruling 7), the host cannot take that as a proof, and the app does not know the provider's name or even whether the account came from one. What an account without a password sees depends only on its second factor:

| No password, and | Step 1 |
|---|---|
| a passkey and no authenticator | D31 |
| an authenticator (with or without a passkey) | D13's field: "This account has no password. Type the code from your authenticator app, or a backup code, to delete your account." and D31's "This only confirms it is you. Nothing is deleted yet."; **Use a passkey instead** when there is one |

**Files:** Create `D/screens/delete_account/dialog.rs`. Modify `D/screens/factor/step_up.rs` (its three bodies become a shared part `ProofFields` with the words of the act), `S/factorSettings.ts`. Test: `DT/factors.rs`

**Interfaces:** Produces `ProofFields::new(act: StepUpAct, need: Need)`, which emits `Proved(DeleteProof)`; `StepUpDialog` uses it with `StepUpAct::SignIn` and looks and behaves as before.

- [ ] **Step 1: Failing tests.** `password_then_code_then_step_two`; `a_passkey_only_account_starts_at_the_passkey` (D31's words); `an_account_without_a_password_starts_at_the_code`; `no_step_names_or_opens_a_provider`; `use_a_passkey_instead_and_back`; `a_wrong_second_proof_keeps_the_first`; `after_five_minutes_both_are_asked_again` ("That took too long. Confirm it is you again."); `the_new_field_is_focused_and_read`; `escape_cancel_and_close_forget_the_proofs_and_return_the_focus`; `tab_stays_in_the_dialog`; `changing_a_factor_looks_as_before`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test factors proof`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: deleting an account asks for the password and the second factor`

### Task 6.5: Step 2, the last press [security]

Boards D20 to D26, D29; `check.md` O4, O5.

**Files:** Modify `D/screens/delete_account/dialog.rs`. Test: units, `DT/factors.rs`

- [ ] **Step 1: Failing tests.** `only_the_exact_username_makes_it_red` (outer spaces ignored, case counts); `enter_with_a_wrong_name_shows_the_error_and_sends_nothing`; `one_press_sends_one_request` (a double press, a held Enter); `while_it_works_escape_does_nothing`; `a_refusal_says_nothing_changed_and_starts_again` (D24: **Keep account** and **Start again**, no red button; an account that proved one thing reads "Your confirmation is used up. …"); `an_owner_since_a_moment_ago_is_sent_back_to_the_page` (D25: **Keep account** and **Back to the page**, no field and no red button; **Back to the page** puts the focus on that server's row); `offline_nothing_is_sent`; `the_call_is_left_only_after_the_host_said_yes`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test factors last_press`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: the last press deletes the account`

### Task 6.6: The answer is lost [security]

Boards D27, D28; `check.md` C8.

**Files:** Modify `D/screens/delete_account/dialog.rs`, `D/app.rs` (a start with the mark). Test: units, `DT/factors.rs`

- [ ] **Step 1: Failing tests.** `a_dropped_connection_shows_no_red_button_and_no_try_again`; `the_dialog_holds_the_focus` (no control in it); `it_asks_by_itself_until_the_host_answers` (3, 6, 12, then every 30 s); `still_there_offers_to_start_again`; `deleted_shows_the_last_screen`; `closing_the_window_and_starting_again_asks_first` (with the mark and `E_ACCOUNT_DELETED`: "Your account was deleted"; signed in again: the mark goes and nothing is said); `a_removed_device_is_not_called_deleted`.
- [ ] **Step 2:** `cargo test -p dilla-desktop --test factors unknown_answer`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: an unanswered deletion is said to be unknown, and settled`

### Task 6.7: The last screen here [security]

Boards L01 to L03; `check.md` C7.

**Files:** Modify `D/app.rs` (`wipe` 1343-1460: `Wipe::Deleted`, no sign-out request first), `D/screens/boot.rs`. Test: `DT/shell.rs`, `DT/instances.rs`

- [ ] **Step 1: Failing tests.** `the_last_screen_comes_after_the_store_is_gone`; `every_window_of_that_host_shows_it`; `another_host_goes_on_and_is_named` (**Close this window**, **Sign in to another host**); `a_failed_clearing_can_be_tried_again` (L03; the data stays, and a restart says the same); `the_draft_is_not_offered_after_ones_own_deletion`; `nothing_of_the_account_is_left` (data folder, keychain entry, window list).
- [ ] **Step 2:** `cargo test -p dilla-desktop --test shell last_screen`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: after a deletion this device is cleared and says so`

### Task 6.8: A direct message with a deleted account

Board L10. Names and titles are the trust plan's A7; here only the line and the closed composer.

**Files:** Modify `D/screens/notices/order.rs` (`DeletedAccount`), `D/screens/messages/composing.rs` (`Blocked::Deleted`), `S/en.ts`. Test: units, `DT/dms.rs`

- [ ] **Step 1: Failing tests.** `the_line_says_that_the_conversation_stays`; `the_composer_is_closed_and_says_why` ("This account was deleted."); `no_call_can_be_started`; `a_group_with_others_in_it_stays_open`; `without_the_mark_nothing_changes` (an older host).
- [ ] **Step 2:** `cargo test -p dilla-desktop --test dms deleted`: FAIL. **Step 3: Implement. Step 4:** PASS. **Commit:** `Desktop: a conversation with a deleted account says so`

### Task 6.9: Live tests and documents of Part 6

- [ ] **Live tests**, ignored, test host 0.7.0, `DT/factors.rs`: `an_account_is_deleted_from_the_page_to_the_last_screen` (two devices, two people; the second device shows L08, the other person sees L10); `an_owner_must_hand_over_first`; `an_older_host_deletes_nothing`.
- [ ] `docs/user/getting-started.md`: a section "Delete your account" with both lists in the page's words; `docs/user/desktop.md` for the second host; `README.md`, "What works"; release notes that name server 0.7.0. Pictures D01, D04, D10, D22, D30, L01, L10. Fixtures `user-settings/delete-account`, `…-owner`, `boot/deleted-here`. Checks as in 1.4. **Commit.**

---

## What no test shows

A computer that really sleeps, on the three systems, with a call up (2.2). A screen reader that hears the reason and not "You left" (2.3), and one line at a time (4.5): Orca, Narrator, VoiceOver. The banners at 900 px with a long address, by eye. The passkey step of a deletion with a real passkey (6.4).

## Decisions

All eight were accepted as recommended on 26 December.

| # | Question | Recommendation | Cost if wrong |
|---|---|---|---|
| 1 | The design counts on a bottom bar that the app does not have | No bar. Offline always has its own line and is never counted (the design now draws it so) | In the first 5 seconds nothing says "offline"; with a bar 26 px are lost for good on every screen |
| 2 | Words for a stop by a fault, for another host and for a restored one | The design's (L11 to L13), L13 with one sentence changed (`check.md` O2); L12 warns against forgetting the device | Words change in one file. Without them "Dilla could not start" stands over an app that ran |
| 3 | "Remove any device you do not recognise" while the key cannot work | Send the person to the operator, who can remove it (`device revoke`) | A person without a helpful operator waits; as drawn they try something that cannot succeed |
| 4 | A lost channel's draft leaves the disk at once | Yes, memory only, as the design says "until you close Dilla" | A crash in that time loses it. Otherwise words for a channel one may no longer read stay on the disk for ever |
| 5 | The reset is refused when no device is left | Yes, without a flag | An operator who wants to clear such an account must delete it. With a flag, one mistake destroys the last copy |
| 6 | An old host is recognised only at the first try | Yes: the 400 to the first step-up. No version check | The person types the password once for nothing |
| 7 | What goes into alpha.50 | What is merged of Parts 1 and 2 by the evening of 28 December; Part 3 if quiet-failures Task 3 is in too. Part 4 in alpha.51 | If Part 2 slips, 2.4 and 2.5 alone still close the only fault that sends something wrong |
| 8 | The deleted account's other device: who deleted it? | Not said: the host cannot tell the operator from another device | One fact less. As drawn it is sometimes untrue |

## Self-review

- Every state of the brief's section 6 has a task: delete account 6.2 to 6.6; last screens 3.1, 3.2, 6.7; lost warnings 2.2 to 2.5; banners 4.1 to 4.7; small fixes 1.1 to 1.3. L09 is the trust plan's A7.
- `check.md`: A1 4.3 · A2 4.3, 4.7 · A3 2.5 · A4 3.2, 6.6 · B1 6.5 · B2 6.2 · B3 2.3 · B4 6.5 · B5 6.6 · B6 2.4 · B7 1.2 · B8 trust A7 · B9 6.8 · C1 3.2 · C2 6.4 · C3 6.2, 6.4 · C4 6.1, 6.2 · C5 3.2 · C6 2.4 · C7 6.7 · C8 6.1. Still open: O1 6.4 · O2, O3, O7 3.2 · O4, O5 6.5 · O6 1.2.
- The boards of 26 December: L11 to L14 3.2 · D30 6.2 · D31 6.4 · D32 6.4, not as drawn · D25 6.5 · S10, S12 1.2 · offline's own line 4.3.
- Host work: Part 5 is new; everything else of the design's list is the trust plan's. No route, no migration, wire 10.
- Names used across tasks: `CallEnd`, `EndReason` (2.2, 2.3); `LostChannel` (2.4, 2.5, 4.3); `LastScreen`, `KeptDraft` (3.1, 3.2, 6.7); `Banner::{line, card}` (4.1 to 4.7); `WindowNotice`, `ConversationNotice` (4.3 to 4.5, 6.8); `StepUpAct`, `DeleteProof`, `DeleteOutcome` (6.1, 6.4 to 6.6).
