# Quiet failures Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Where the app fails today and says nothing, or something wrong, it says what is true and offers the step that helps.

**Architecture:** No new design. Each task connects a place that is silent to a part that exists: the update banner to the updater, the running shell to the start's failure screen, sign-in errors to their own sentence, the skeletons to "Could not load … / Try again". Two tasks need more than words. A screen that says "signed out" must rest on a sure answer, so the client first learns to tell a sure refusal from a passing one (Task 2). A first password set too late can only be tried again on a fresh session, which the desktop client never makes (Task 5).

**Tech Stack:** Rust, tokio, GPUI desktop client; Go host (`internal/`); one TypeScript page served by the host (`internal/desktopauth/browser`).

**Spec:** the table of claims below; it comes from a design brief that is not in git. Checked by reading at `6333d6b63`; nothing was built, run or measured.

| Claim | In the code |
|---|---|
| Update in the banner never checks | Right. `check_for_update` always answers `Unavailable`. |
| (asked) What does Reload of `ClientTooOld` do? | **Nothing.** It calls `Client::reconnect` → `Link::connect`, which returns at once while the refused gateway still sits in its slot; only `Link::disconnect` empties it, and no refusal calls that. A real reconnect would meet the same refusal, unless the host had changed. |
| A removed device's running app goes quiet | Right, in all points. Also true for a window opened on a client that is already signed out: `started` looks only for `FactorSetup`. |
| The same when "the app's own storage fails" | **Imprecise.** `AccountPhase::Failed` means a panic in the core or in a job. An ordinary storage error (a full disk) never sets it. |
| The same when the host is not the known one | Right. `Failed` is used for this too, with nothing to tell the two apart. |
| Damaged recovery data shows debug text | Right. `core_error` formats with `{e:?}` and `code()` cuts it at 48 characters. Three more texts that are not codes get out the same way (Task 4). |
| A first password too late says "wrong" | Right, **but the right words alone would be untrue**: "Try again" cannot succeed (Task 5). |
| Members and GIF settings load for ever; members ask at every draw | Right. The channel's member aside and the self-roles page share the member list's read and its silence. |
| The passkey reason is dropped in the page | Right. |

Two more things, which Task 2 rests on:

- **Unsure answers sign out today.** `Api::attempt_session` takes *any* 401 for "this device was removed", a proxy's too. The host answers 401 also when its database fails (`Sessions.issue`, for `GetDevice` and `GetUser`). A second refusal soon after a session the host itself just issued also signs out. An instance document that does not decode (a captive portal's page) counts as "another host".
- Nobody saw this, since nothing was shown. Task 3 makes it visible, with **Forget this device** beside it. So Task 3 never ships without Task 2.

Paths used below:

- `D` = `clients/desktop/dilla-desktop/src/`, `DT` = `clients/desktop/dilla-desktop/tests/`
- `C` = `clients/desktop/dilla-client/src/`, `CT` = `clients/desktop/dilla-client/tests/`

Line numbers are those of `6333d6b63`. They move as tasks land, so find the named item, not the number.

## Global Constraints

- Never show "This device was signed out" on an unsure answer, and never wipe anything without the person's confirmation on that screen.
- No error's own text reaches a person or a log: no `{e:?}`, no `Display` of a transport or core error. Stable codes only.
- Encryption stays invisible in the words. Existing strings first; new ones are named in Decisions.
- Strings: edit `clients/desktop/strings/*.ts`, then `node scripts/gen-gpui-strings.mjs`. Never edit `D strings.rs` by hand. After it: `node --test scripts/gen-gpui-strings.test.mjs` and `npm run check:copy`.
- No change of the wire version or of any route's shape.
- Not touched, since other branches change them: `C features/voice.rs`, `D screens/voice/*`, `dilla-media/*`, `features/soundboard/*`, `features/reports.rs`, `D screens/messages/*`. This plan needs none of them.
- Tests never sleep to let something happen; a wait with a deadline (`world::wait_for`, `until_screen`) is fine, and paused tokio time for delays.
- Builds: `CARGO_TARGET_DIR=<the clone's own target folder> CARGO_BUILD_JOBS=2 nice -n 19 cargo … --locked`. Written below as `cargo …`.
- An implementer runs only the tests named in their task. CI runs the rest.
- Before each commit: `cargo fmt --all --check` and `cargo clippy -p <touched crate> --all-targets --locked -- -D warnings`.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>`, with the attribution trailers of the implementer's own session. No `add -A`, stash, amend, rebase, `--no-verify` or push.

## Review Focus

1. **A refusal that is only passing**: a proxy's 401, a host that just restarted (its challenges are forgotten), a database that is busy. Task 2: `a_foreign_401_is_no_verdict`, `one_refusal_is_asked_again_before_it_signs_out`; Task 3: `a_restarted_host_shows_no_signed_out_screen`.
2. **The old client still runs when Forget or Reload is pressed.** Forget would delete an open store; Reload would get the same dead client back from the registry, for ever. Task 3: `forget_waits_for_the_old_clients_store`, `reload_after_a_failure_starts_a_new_client`.
3. **A sign-out made here, whose 4004 from the host overtakes its own answer.** The person would see "another device removed you". Task 3: `a_sign_out_made_here_never_shows_the_removed_screen`.
4. **An updater state from before the refusal**, or a copy that cannot update itself. "Up to date" of this morning says nothing about a refusal now. Task 1: `an_old_check_is_no_answer_to_a_new_refusal`, `each_kind_of_copy_gets_its_own_step`.
5. **A read that failed only because the connection dropped.** Today it heals at the next draw; with a kept failure it would stick. Task 6: `a_new_ready_forgets_failed_reads`.

## Decisions

The code does not settle these. **Decided 2026-12-26: all ten as recommended;** number 6 is judged by a security reviewer with Task 2.

| # | Question | Recommendation | Cost if wrong |
|---|---|---|---|
| 1 | Does the banner check by itself when the refusal first shows? | Yes, once and quietly (`start_check(false)`). A person who must update should not press first to learn that it is ready. | One extra request per refusal. |
| 2 | `ClientTooOld`: keep Reload? | No. Give it Update, the same states as the other banner. Its text already says "Update the app". | If a host is misconfigured rather than newer, Update finds nothing and says so. |
| 3 | Does the app try again after a version refusal? | Not in this plan. It stays refused until it restarts, also when the operator updates the host (`InstanceTooOld`). Name it as a follow-up: a quiet try every 10 minutes through `Link::restart`. | People restart by hand, as today. |
| 4 | How is a removal confirmed? | The host's own code (`E_UNAUTHENTICATED` in dilla's error form) twice, 3 s apart. The verified device list leaving this device out counts at once. | The screen comes about 3 s after the removal. Shorter: a busy old host can still look like a removal. |
| 5 | A second refusal right after a session the host issued: sign out? | No, renew again with the existing backoff. | A host that contradicts itself for ever shows "Connecting" instead of a screen. |
| 6 | An undecodable instance document: final? | No, retry. No socket is opened meanwhile, so it stays closed. **This relaxes a check that a test pins, so it needs a security look.** | If refused: a hotel's login page ends the session until a restart, and Task 3 would show it as an error. |
| 7 | Which screen for a panic, and for another host? | The one a start shows: "Dilla could not start … Error {code}", with Reload and "switch instance". | "Could not start" is slightly wrong for a running app. A sentence of its own would be new copy, for the design. |
| 8 | Which draft, and what is the button called? | All kept drafts of this host, newest channel first, joined by blank lines. "Copy unsent text", then the existing "Copied". No button when there is none. | A longer clipboard than expected. Only the open draft: others are lost without a word. |
| 9 | The GIF sentence | New: "Could not load the GIF settings.", in the form of its neighbours. | None; the unread lower-case string stays unread. |
| 10 | First password: a fresh session costs a reconnect | Accept: "Connecting" shows for a moment after "Set password". | Without it, "Try again" is untrue for anyone signed in over 5 minutes ago. |

## Order

| Task | Must follow | May run beside |
|---|---|---|
| 1. The update banner | none; **ships first, alone if needed** | all |
| 2. A sure answer (client and host) | none | 1, 4A, 6, 7 |
| 3. The screen at once (desktop) | 2 | 1, 5, 7 |
| 4. Sign-in errors (A: client; B: desktop) | A: none. B: A and 3 (`app.rs`) | A: 1, 2, 6, 7. B: 1, 5, 6, 7 |
| 5. The first password | 2 (`client.rs`, `api.rs`) | 1, 3, 4B, 6, 7 |
| 6. Members and GIFs | none, but not beside 3 (both write the strings) | 1, 2, 4, 5, 7 |
| 7. The passkey's reason | none | all |

Tasks 5 and 7 are both in `D screens/factor/`, in different files (`settings.rs`, `setup.rs`). All share one target directory, so builds take turns.

---

### Task 1: Update in the banner really updates

**Why:** The next wire version refuses every older app. The one button on that banner is a placeholder.

**Files:**
- Modify: `D screens/diagnostics/banner.rs` (`check_for_update` 69-74, `UpdateSurface`, `plan`, the action near 157, tests from 193)
- Modify: `D updater/mod.rs` only if a reader is missing (whether the Store page exists yet is `packaging::identity().listed`, as `store_row` there asks; share that rule, do not copy it)
- Modify: `DT diagnostics.rs` (`older_client_refused_banner_no_reconnect_keeps_draft` calls `plan`)

**Interfaces:**
- Consumes: `updater::{phase, installed_now, observe, start_check, restart_to_update, open_release_page, open_store_page}`, `updater::{Phase, Installed}`; for tests `install_for_test`, `set_phase_for_test`.
- Produces: `enum UpdateStep { Check, Restart, ReleasePage(tag), StorePage, MovedToStore }`; `fn update_view(installed: &Installed, phase: &Phase, asked: bool) -> (String, Option<UpdateStep>)`; `BannerPlan::UpdateRequired` and `BannerPlan::ClientTooOld` without a message of their own. `UpdateOutcome`, `check_for_update` and `UpdateMessage` go.

What `update_view` answers. `asked` means: a check was started since this refusal first showed.

| Copy and phase | Text | Button |
|---|---|---|
| updates itself; `Idle` or `Failed`, not asked | `update.required` (for `ClientTooOld` its own sentence) | Update |
| `Checking`, `Downloading` | About's sentence for the phase | none (the banner has no disabled button) |
| `Idle`, asked | `update.requiredUnavailable` | Update |
| `Failed`, asked | the phase's own message key | Update |
| `Ready` | About's ready sentence | `desktop.update.restart` |
| package manager, any phase | `update.requiredManual` | none |
| installed by hand, `Available` | `settingsRedesign.about.phase.availableDownload` | `desktop.update.releasePage` |
| Store | `desktop.update.store` | the Store page, only when it is listed |
| moved to the Store | `desktop.update.moved.title` | `desktop.update.moved.row` |

- [ ] **Step 1: Write the failing tests** in `banner.rs`:
  - `each_kind_of_copy_gets_its_own_step`: every row of the table, text key and step.
  - `an_old_check_is_no_answer_to_a_new_refusal`: `Idle` with a check time from before, not asked: "Update Dilla to continue" with Update, never "No update is ready".
  - `the_refusal_checks_once_by_itself` (gpui, `install_for_test`): drawing the refused state twice starts one check, `Phase::Checking` shows, and no notification is asked for (the check is not manual; a manual one would announce "Dilla is up to date").
  - `the_banner_follows_the_updater`: `set_phase_for_test` to `Downloading`, then `Ready`, redraws the banner without another event; the press at `Ready` calls the restart.
  - `a_client_too_old_updates_and_does_not_reload`: no Reload action.
  - Remove the placeholder's assertions from `the_press_message_keys_exist_in_strings`; keep its check that each key exists.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::diagnostics::banner --locked`. Expected: FAIL.
- [ ] **Step 3: Implement.** The banner observes the updater as `updates_row` in About does. `asked` lives in an app-wide global (an update is the app's, not a window's) and is cleared when no window is refused any more. Without the updater's global (a fixture) the first row shows and the press does nothing.
- [ ] **Step 4: Adapt** `DT diagnostics.rs` to the new `plan`. **Run** Step 2's command and `cargo test -p dilla-desktop --test diagnostics --locked`. Expected: PASS. **Commit:** `Desktop: Update in the "update to continue" banner uses the app's updater`

---

### Task 2: Only a sure refusal signs out, and a failure says why

**Why:** Task 3 shows a full screen on these answers. Today a proxy, a busy database or a login page can produce them.

**Files:**
- Modify: `C sync/api.rs` (`establish` 627, `attempt_session` 660, `pin_after_establish`), `C client.rs` (`RenewGate` 2478, `renew` ~2583, `pin_verdict` ~2341, `on_connection` ~3370-3425, `sign_out` ~3303, `fail` ~4287, the HTTP pin refusal ~3478), `C state/mod.rs` (`AccountState`), `C state/profile.rs`, `C features/devices.rs` (`sign_out_and_remove` 624)
- Modify: `internal/auth/session.go` (`issue` ~449)
- Test: `C client/tests.rs`, `C sync/api.rs` tests, `internal/auth/session_test.go`

**Interfaces:**
- Produces: `AccountState::failure: Option<AccountFailure>`; `enum AccountFailure { Broken, OtherHost }` with `fn code(self) -> &'static str` (`E_CORE_STORAGE`, `E_CORE_STATE`; the second is what a start on a changed host reports). `ProfileState::signing_out: bool`. `const REVOKE_CONFIRM: Duration` (3 s).
- Unchanged: `AccountPhase`, `Client::start`'s errors.

- [ ] **Step 1: Write the failing tests** in the client:
  - `a_foreign_401_is_no_verdict` (`api.rs`): a 401 without dilla's error body, or with another code, on `PostSession` is `SessionError::Api`, and the stored session is kept. With `E_UNAUTHENTICATED` twice it is `Revoked`, as now.
  - `one_refusal_is_asked_again_before_it_signs_out` (paused time): `renew` gets `Revoked`, then `Ok`: renewed, never signed out. `Revoked` twice, `REVOKE_CONFIRM` apart: signed out. Rewrite `only_the_instances_refusal_signs_out`, which pins exactly one call.
  - `a_second_refusal_before_the_next_ready_renews_again`: replaces `a_second_refusal_before_the_next_ready_signs_out`; each further one waits longer (`renewal_backoff`), and a ready resets it.
  - `an_unlisted_device_is_signed_out` stays as it is: that answer is verified by the core, and is shown at once.
  - `an_undecodable_instance_document_is_retried`: `pin_verdict` and `pin_after_establish` give retry and fail, not refuse; no socket is opened. A changed key and another instance id still refuse for good. Change that one row in `the_pre_connect_pin_check_fails_closed` and `a_reestablished_session_is_held_to_the_pin`.
  - `a_failure_names_its_cause`: a panicked job gives `Broken`; `InstanceSignerChanged` and the HTTP pin refusal give `OtherHost`; a ready client has none.
  - `a_sign_out_made_here_is_marked_before_the_host_can_answer`: `signing_out` is published before the list is sent, and is cleared on each way `sign_out_and_remove` can fail.
- [ ] **Step 2: Write the failing Go test** `TestAStoreFaultIsNotARefusedDevice`: `GetDevice` or `GetUser` failing with anything but `ErrNotFound` answers 500, not 401; an unknown and a revoked device still answer 401. Check first that a login with a device id nobody knows still cannot be told from a revoked one.
- [ ] **Step 3: Run** `cargo test -p dilla-client --lib client::tests --locked`, `cargo test -p dilla-client --lib sync::api --locked` and `go test ./internal/auth -run 'TestAStoreFault'`. Expected: FAIL.
- [ ] **Step 4: Implement.** While a refusal is being confirmed the status is `Connecting`. `SessionError::Scope` is confirmed like `Revoked`. `NoIdentity` is this device's own store, not the host's word: `Failed` with `Broken`. `signing_out` is published with the settled form of `publish`, so the state holds it before the request leaves. Old hosts keep answering 401 for a store fault; the confirmation covers a short one.
- [ ] **Step 5: Run** Step 3's commands and `cargo test -p dilla-client --test gateway --locked`. Expected: PASS. **Commits:** `Client: only a confirmed refusal signs this device out, and a failure says why`; `Host: a store fault while signing in is a 500, not a refused device`

---

### Task 3: A running app shows the screen its next start would show, at once

**Why:** The old conversation stays on screen, nothing new comes, and nothing says so.

**Files:**
- Modify: `D app.rs` (`started` 1175, `reset_device` ~1488, `release` 1652, the state loop of `show_shell` ~1721, the `Screen::Fatal` arm ~2228), `D screens/boot.rs`, `D screens/composer.rs` (a public flush beside `let_go`). `composing::draft_key` in `D screens/messages` is only read
- Modify: `clients/desktop/strings/en.ts` (one string, Decision 8), generated `D strings.rs`
- Test: `DT shell.rs`, `DT factors.rs`, `D screens/boot.rs` tests

**Interfaces:**
- Consumes: Task 2's `failure`, `signing_out`; `boot::fatal`; `Client::{voice, halt, store_probe}`; `windows::{wipe_begin, wipe_end, wipe_may_delete, drop_client}`; `Prefs::{instance, text_values}`.
- Produces: `fn ended(state: &AppState) -> Option<ClientError>` in `boot.rs` (`Revoked` → `ClientError::Revoked`; `Failed` → `ClientError::Sync(code)`; `None` while `signing_out` or `signed_out`); `AppView::client_ended(client, error, window, cx)`; `Composer::flush_draft(cx)`; `boot::unsent_text(prefs) -> Option<String>`.

The order inside `client_ended` matters:

1. Write the open draft to the prefs. The composer's write waits 400 ms, and letting go of the composer drops it.
2. Start `client.voice().leave()` and do not wait for it: the media link is cut before its first wait, and the host may never answer.
3. `AppView::release`: the shell, the settings over it, the registry's hold and the call's media session go. The microphone closes here at the latest.
4. `client.halt()`. Not before 2, or the leave ends before it began.
5. `Screen::Fatal(error, cfg)`, and the window takes the start's size, as a sign-out does today.
6. Reload and Forget wait until the old store is closed, with the loop `wipe` already has. That loop becomes one shared helper; its limits stay.

- [ ] **Step 1: Write the failing unit tests** in `boot.rs`:
  - `a_running_client_ends_like_a_failed_start`: `Revoked` → `Boot::Revoked`; `Failed` with each cause → `Boot::Fatal` with its code; `Ready`, `Loading`, `VersionRefused` and `FactorSetup` → nothing.
  - `a_sign_out_made_here_is_not_a_removal`: `Revoked` with `signing_out` → nothing.
  - `unsent_text_joins_every_kept_draft`: two drafts joined, empty ones left out, other text values in the prefs never included; none → no button.
- [ ] **Step 2: Write the failing window tests**, ignored (they need the test host):
  - `a_device_removed_while_it_runs_shows_the_signed_out_screen` (`shell.rs`, beside `revoked_device_boot_explains_and_resets`): a second device removes the first. The first shows `Boot::Revoked` without a restart; its data dir still exists; after the confirmed Forget it is gone.
  - `a_draft_typed_just_before_the_removal_can_be_copied`: type and remove within the 400 ms. The button puts the text on the clipboard, and a restart offers it again.
  - `a_restarted_host_shows_no_signed_out_screen`: stop and start the host on the same data; the shell stays and comes online.
  - `a_removed_device_in_a_call_closes_its_microphone`: the call's capture is gone before the host answered the leave (`hold_next_leave`).
  - `another_hosts_window_stays`: two hosts, one removal; the other window keeps its shell and its client.
  - `a_window_opened_on_an_ended_client_shows_the_screen`: remove while no window is open, then open one (`started`).
  - `forget_waits_for_the_old_clients_store` and `reload_after_a_failure_starts_a_new_client`: hold one more handle to the client while the button is pressed. Nothing is deleted or started until it goes; then exactly one new client runs.
  - `a_sign_out_made_here_never_shows_the_removed_screen` (`factors.rs`, beside `signing_out_this_device_wipes_its_store_after_the_shell`): the window goes from the shell to the sign-in, and no frame between shows `Boot::Revoked`.
- [ ] **Step 3: Run** `cargo test -p dilla-desktop --lib screens::boot --locked` and each window test with `cargo test -p dilla-desktop --test <shell|factors> --locked -- --ignored --exact <name>`. Expected: FAIL.
- [ ] **Step 4: Implement.** The loop checks `signed_out` first, then `ended`, then the factor; `started` checks `ended` too. Settings and Server settings need nothing of their own: the loop runs under them and the screen replaces all. The signed-out screen takes the copy button in the place `splash` has for a second action. `reset_device` keeps deleting directly for a failed start, where no client runs.
- [ ] **Step 5: Run** Step 3's commands. Expected: PASS. **Commit:** `Desktop: an app whose device was removed, or that cannot go on, says so at once`

**At a merge:** `fix/mute-at-once` changes how a leave cuts a call that is waiting for the network. Until it lands, step 3 above closes the microphone, bounded by the session's own wait. No file is shared.

---

### Task 4: No internal text in a sign-in error

**Files:**
- Modify (A): `C signin.rs` (`SignInError`, `http_error` 95, `core_error` 112, `code` 129, `complete` 804, "E_DECODE …" and "E_CORE_DECODE …" texts)
- Modify (B): `D screens/sign_in.rs` (`refusal` 130, the runtime error ~443), `D app.rs` (`open_workspace`, the failed window)

**Interfaces:** Produces `SignInError::NoBackupState`, code `E_NO_BACKUP_STATE`, and a `code()` that always has the shape `diagnostics::stable_code` accepts.

Which errors it covers: `enrol_complete` answers `E_CORE_INPUT` when the state object is missing or unreadable, and also when the root or the served device list has lost its form. A device that still holds the account repairs only the first. The sentence is right for the first and for most of the rest ("open Dilla there"); the core's detail text is not a code, so the plan does not split them.

- [ ] **Step 1 (A): Write the failing tests** in `signin.rs`:
  - `a_core_refusal_keeps_only_its_code`: an error with a detail text gives the code alone, never the detail and never `ClientError {`.
  - `every_sign_in_error_has_a_stable_code`: every variant, and `Other` with free text, "HTTP 502" and "E_DECODE backup": `code()` passes `stable_code` unchanged. A status without a code gives `E_HTTP`, a body that does not decode `E_DECODE`.
  - `damaged_recovery_data_is_its_own_error`: `E_CORE_INPUT` from `enrol_complete` → `NoBackupState`; `E_RECOVERY_KEY` → `WrongKey`; `E_CORE_STATE` stays `Other`.
- [ ] **Step 2 (A): Run** `cargo test -p dilla-client --lib signin --locked`. Expected: FAIL. **Implement; run again.** Expected: PASS. `NoBackupState` counts as a failure in `after_complete`, so nothing is wiped. **Commit:** `Client: a sign-in error carries a code, never internal text`
- [ ] **Step 3 (B): Write the failing tests** in `sign_in.rs`: extend `refusals_follow_the_web_table` with `NoBackupState` → `signin.error.noBackupState` on the no-backup step, without the key field; `no_refusal_shows_an_errors_own_text` feeds texts with braces, paths and addresses through every variant and finds none in the result.
- [ ] **Step 4 (B): Implement.** The failed runtime and the failed window use `signin.error.other` with `E_RUNTIME` and `E_WINDOW`. **Run** `cargo test -p dilla-desktop --lib screens::sign_in --locked`. Expected: PASS. **Commit:** `Desktop: sign-in says when an account's recovery data is damaged`

---

### Task 5: A first password set too late can be tried again

**Why:** The host wants a session *created* in the last 5 minutes (`reauth_window`) for a first password. It answers `E_FORBIDDEN`, the same code as a wrong old password. `docs/design/flows/15-change-password.md` says that "Set password" mints a fresh session first; the desktop client never did.

What the code forces:
- The route is a socket route; the host refuses it over plain HTTP. The session it looks at is the one the socket identified with. So a fresh session counts only after the gateway has connected again on it.
- The step-up token is bound to that session. So the fresh session comes **before** the step-up.

**Files:**
- Modify: `C features/factors.rs`, `C client.rs` (`Link::restart` and a wait for the next ready made reachable for features), `C sync/api.rs` (`pin_checked` visible in the crate)
- Modify: `D screens/factor/settings.rs` (`ask_password` 423, `save_password` 455)
- Test: `CT factors.rs`, `settings.rs` tests, `internal/dillad/dilladtest/host.go` if the test host has no account without a password

**Interfaces:** Produces `Factors::fresh_session(&self) -> FactorReply<()>`: establish, pin check, `Link::restart`, then wait at most 20 s for a ready newer than the one before; a timeout is the existing network refusal.

- [ ] **Step 1: Find or make the account.** The step needs an account with a second factor and no password. If the test host cannot seed one, add a control to `dilladtest` that removes a password; nothing in `dillad` itself.
- [ ] **Step 2: Write the failing tests:**
  - `a_first_password_after_the_window_needs_a_fresh_session` (`CT factors.rs`, ignored): `advance_clock` past 300 s. A step-up and a first password answer 403 `E_FORBIDDEN`. After `fresh_session` and a new step-up it is set, and the password signs in.
  - `a_fresh_session_is_held_to_the_known_host`: a changed signer key refuses, and nothing connects.
  - `a_late_first_password_says_so` (`settings.rs`): 403 without an old password closes the dialog and shows `settings.password.error.stale` in the section; with an old password it still says `wrong`, in the dialog.
  - `set_password_asks_for_a_fresh_session_first`: the step-up dialog opens only after the reply; a refusal shows `settings.password.error.other` with the code, or the network sentence; a second press while it waits does nothing.
- [ ] **Step 3: Run** `cargo test -p dilla-desktop --lib screens::factor::settings --locked` and `cargo test -p dilla-client --test factors --locked -- --ignored --exact a_first_password_after_the_window_needs_a_fresh_session`. Expected: FAIL.
- [ ] **Step 4: Implement, run again.** Expected: PASS. Changing a known password mints nothing. **Commit:** `Desktop: a first password starts on a fresh session, and says when it took too long`

---

### Task 6: The member list and the GIF settings say when they cannot be read

**Files:**
- Modify: `D screens/members/mod.rs` (`sync` 205, `ensure_loaded` 278, `read_failed` 324, `retry_bans`), `D screens/members/pages.rs` (Members ~138, the aside `list_with_overlays` ~543, Bans ~333), `D screens/members/self_roles.rs` (its loading state)
- Modify: `D screens/server_settings/body.rs` (~784), `D screens/server_settings/body/draw.rs` (~1555)
- Modify: `clients/desktop/strings/settingsRedesign.ts` (Decision 9), generated `D strings.rs`
- Test: `members/mod.rs` tests, `DT members.rs`, `DT server_settings.rs`

**Interfaces:** Produces in `MembersUi` `failed: HashMap<(&'static str, CommunityId), String>` in place of `bans_error`; `fn failure(w, what, community, cx) -> Option<String>`; `fn retry(w, what, community, cx)`; `body.rs` `gif_load_error: Option<String>`.

- [ ] **Step 1: Write the failing tests:**
  - `a_failed_read_waits_for_the_retry`, for "people", "self" and "bans": one failed read, three draws, one request; Retry makes the second. It replaces `a_failed_ban_read_waits_for_the_retry`, which pins today's asking again for "people".
  - `a_new_ready_forgets_failed_reads`: `connection.readies` goes up and the read is asked once more, without a press. `a_role_change_forgets_a_failed_read` does the same through `sync`.
  - `members_that_cannot_be_read_say_so` (`DT members.rs`): the page and the channel's aside show "Could not load members." with "Try again", no skeleton; a success clears it. A list that is there stays when a later read fails.
  - `gif_settings_that_cannot_be_read_say_so` (`DT server_settings.rs`): the sentence and Retry; Retry reads again and shows the settings.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib screens::members --locked` and `cargo test -p dilla-desktop --test members --test server_settings --locked`. Expected: FAIL.
- [ ] **Step 3: Implement** with `CouldNotLoad`, as `bans_page` and `invite_load_error` do. A failure keeps its `asked` entry. The code is recorded, not shown, as for bans. `fail_bans_for_tests` becomes `fail_read_for_tests(w, what, …)`. The member rows themselves come with the structure read, which has its own retry: "could not load" shows only for the failed "people" read, never while the structure is still on its way.
- [ ] **Step 4: Run** Step 2's commands and the string checks. Expected: PASS. **Commit:** `Desktop: members and GIF settings that cannot be loaded say so and offer a retry`

---

### Task 7: Why a passkey could not be added

**Files:**
- Modify: `internal/desktopauth/browser/desktop-auth-browser.ts`, generated `internal/desktopauth/browser.js` (`node scripts/build-desktop-auth.mjs`)
- Modify: `C features/browser_auth.rs` (`completion` ~397, `BrowserAuthError`), `D screens/factor/setup.rs` (`browser_problem` 189)
- Test: `internal/desktopauth/browser/signin-page.test.ts`, tests in both Rust files

**Interfaces:** The page sends its known kind in the field it has: `error: "passkey:<cancelled|wrongAddress|exists|other>"`. The Go code passes it on as it is (at most 128 characters). `BrowserAuthError::Passkey(PasskeyProblem)`, `enum PasskeyProblem { Cancelled, WrongAddress, Exists }`; anything else stays `Failed`.

- [ ] **Step 1: Write the failing tests:**
  - `signin-page.test.ts`: `posts the kind of the failure` for all four kinds; the two existing "posts an error" tests take the new form, and `test:desktop-auth` in `package.json` its new count.
  - `browser_auth.rs`: `a_known_reason_is_kept_and_any_other_is_not`: three tokens parse; an old host's sentence, "passkey:other", an unknown token and one with extra text are `Failed`.
  - `setup.rs`: `each_passkey_reason_has_its_sentence`: `factor.error.{cancelled,exists,wrongAddress}` with the host filled in; `Failed` keeps the generic line, and the page's own text is never shown.
- [ ] **Step 2: Run** `npm run test:desktop-auth`, `cargo test -p dilla-client --lib features::browser_auth --locked` and `cargo test -p dilla-desktop --lib screens::factor::setup --locked`. Expected: FAIL.
- [ ] **Step 3: Implement**, build the page, **run** Step 2's commands and `npm run check:desktop-auth`. Expected: PASS. Sign-in and step-up match the new variant like `Failed`: their sentences stay. An old app with a new host, and the reverse, show what they show today. **Commit:** `Desktop: adding a passkey says why it did not work`

---

### Closing

The last task that ships does this, with the bullets of the tasks that shipped.

- [ ] **Release notes.** Desktop: in the notes of the version that carries it (`docs/releases/desktop/`; `fix/mute-at-once` plans `0.2.0-alpha.50.md`, so add to that file if it exists). Server: Task 2's status and Task 7's page in the next `docs/releases/server/` notes; the desktop notes say that the passkey reason needs that server.
- [ ] **User guide.** `docs/user/getting-started.md:987`: "says 'This device was signed out'" becomes true; add that it does so while running, and that unsent text can be copied first. `docs/user/bot-commands.md:200-203` ("Press it and the app downloads the new version and restarts"): change to what Task 1 does, a download and then **Restart to update**. Read the README's "what works" and change only what is untrue.
- [ ] **Pictures.** `boot/revoked` changes only if its fixture holds a draft; leave it without one, so the reference stays valid.
- [ ] **Run** `npm run check:release-notes`, `npm run check:docs`, `npm run check:copy`. Expected: PASS. **Commit:** `Docs: failures that now say so`

## What no test here shows

- A real update from the banner to the restarted new version: the updater's worker is held in tests. Try it by hand with the first release that has a newer one behind it.
- A real captive portal or a proxy in front of a host; the tests use their answers.
- An ordinary storage error while running (a full disk). It sets no failure today and none after this plan.
- A disabled or deleted account: the host answers 403, and the app shows "Connecting" for ever. That belongs to the account's deletion, which waits for the design.
- The system browser's own words for a failed passkey, on each platform.
