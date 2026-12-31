# Adding a second factor takes a second factor: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The password alone no longer changes how an account signs in. Every signed-in device is told of each such change, with what and when.

**Architecture:** The server stops giving a step-up token for the password, except as one half of the proof for a deletion. Changing the password takes such a token beside the old password. Each change to the sign-in writes a row in its own transaction. `GET /v1/auth/factors` lists the rows, and the existing nudge `account_changed` tells the other devices to read it. The desktop asks for a passkey or a code where it asked for the password, and shows one banner and one list.

**Tech Stack:** Go (`internal/`), SQLite and PostgreSQL through sqlc, the desktop's client layer and screens (Rust, GPUI).

**Spec:** the coordinator's ruling of 26 Dec 05:41 in the ledger of `2026-12-26-deleted-accounts-and-bot-text.md`; `task-A4-report.md`, "What is left open, plainly"; `protocol/09` § Second factors.

**No wire bump.** What grows: one appended element in one answer, one value in an existing frame, one error code. One migration (00075).

Paths: `C` = `clients/desktop/dilla-client/src`, `D` = `clients/desktop/dilla-desktop/src`. Line numbers are those of `b4f05a328`. Find the named item, not the number. Everything here was read, nothing was run.

## What happens today

| Question | Answer | Where |
|---|---|---|
| What does the password alone change | It gives a step-up token (method 0, `act` 0). With it one adds an authenticator or a passkey, removes a factor, makes new backup codes, and installs or changes the Bot | `internal/api/auth.go:2051`, `:1819`, `bot_installations.go:475` |
| And the password itself | The old password is enough. An appended token is accepted and ignored | `auth.go:472-590`, `protocol/09:586` |
| Can somebody far away do this with only the password | **No.** These routes take an enrolled session. A sign-in on a new device needs the factor, and then the recovery key | `api.go:343-372`, `protocol/09:603-690` |
| So who can | Somebody at an unlocked computer, or with a stolen session, who knows the password. Afterwards their own passkey signs them in from anywhere, though without the recovery key they read nothing | same |
| What about the deletion | Password, a factor made with the password, and 72 hours. The last step needs an enrolled session too, so the thief must come back to the computer or still hold the session | `auth.go:1549`, `accounts_delete_test.go:177` |
| Who is told | **Nobody.** *Sign-in* shows each passkey with its day, if one happens to look. A removed factor or new codes leave no trace there but the count | `D/screens/factor/settings.rs:654` |
| What does the desktop ask for | **Only the password**, when the account has one. Without one: a passkey if there is any, with no way over to a code | `settings.rs:211-218`, the same again in `D/screens/factor/mod.rs:213-217` |
| Do the user's papers know | They say "type your password" | `docs/user/getting-started.md`, "Settings → Sign-in" |
| Who has no factor | Only an account that just signed up or was reset by the host. It owes one, needs no token, and can do nothing else | `auth.go:1830`, `protocol/09` § Second factors |

## The rules

1. **A change to the sign-in is confirmed with a factor the account has:** a passkey, a code from the app, or a backup code. This holds for a new factor, a removed factor, new codes, a first or a changed password, and the Bot's installation, which uses the same token. The password never gives a token for these.
2. **Changing a password takes the old password and a factor.**
3. **An account without a factor stays as it is:** sign-up and the time after a host's reset need no token. That a session alone is enough there is a gap we keep for 0.7.0, because the released desktop could not answer a question for the password (decision 8). The server of 0.7.0 takes the password as proof and does not ask for it; Task 6 asks, of every account that has a password.
4. **Who lost the only factor** uses a backup code. Without one, the host resets the factors with the command that exists, after checking who asks. The recovery key is not a way in this release (decision 2).
5. **Each change is written down with what, when and which device,** in the transaction that makes it, and kept 90 days. **There is no exception for a first factor:** the server cannot tell for certain a new account from one that was reset or marked as owing, so each added factor has its row, on a new account too.
6. **Every other signed-in device hears at once; every device, the one that did it included, at its next connect.** A device remembers by itself what it has shown. No device can dismiss the notice for another. **The device that made the change says so in other words** ("You added a passkey"), calmly, so that nobody learns to click away an alarm they caused themselves. It still offers **Not me**, because somebody else may have sat there. **One case is silent:** an *added factor* made by this device within ten minutes of its own registration, on an account whose list holds nothing else. That is the end of a sign-up. Every other row is shown, also a device's own and those from before it was registered.
7. **The 72 hours stay.** They now guard one case: after a host's reset any session the account still has sets up the first factor, and nothing is asked for it. With the password, that session would else have both halves of the proof. They stay after Task 6: the password is then asked for, but the password alone would again be both halves.

## What an attacker can do

| Attack | Answer | Test |
|---|---|---|
| Password at an unlocked computer: add a passkey, an app, new codes; remove a factor; set up the Bot | No token is given | `TestThePasswordGivesNoTokenForAChange` |
| The same with an older app's request, which leaves `act` out | Left out is `act` 0 | same, second row |
| Change the password with the old one, to lock the owner out | `403`, nothing written | `TestAChangedPasswordNeedsAFactor` |
| Try passwords at `/stepup` with `act` 0, to learn which is right | Refused before the password is looked at: the same answer for right and wrong | `TestTheRefusalSaysNothingAboutThePassword` |
| Use a proof for a deletion for a change | Refused as today | `TestADeletionStepUpOpensNoOtherRoute` (exists) |
| Holds a factor too (a found backup code): make a change quietly | The owner's devices say so. The change goes through, and if the thief exchanged every factor the owner cannot undo it alone: the host resets them | `TestEveryChangeIsListedOnce` |
| Bury the change under many others | One backup code buys a set of ten new ones, so rows of new codes are cheap: they take only the places that the other kinds leave among the 100. Added and removed passkeys and changed passwords can still fill the list, at one proof each, and a set of codes is ten proofs. The banner counts what it does not name, and what was added still stands among the factors with its day | `TestNewCodesPushNoOtherChangeOut`, `the_banner_counts_what_it_does_not_name` |
| Confirm with a stolen factor, and use that after the owner has removed it | A proof is bound to how the account signed in when it was made. Each change ends all of them, and every enrolment begun with one | `TestAProofDoesNotOutliveTheWayItWasMade` |
| Use an old or stolen device that is still signed in, after a host's reset, to add the first factor | **Works in 0.7.0,** without the password, until Task 6. The change is listed and told, a deletion waits 72 hours, and the host revokes that device before the reset: the command and the deploy guide say so. Deleting the sessions would not help, since a device makes itself a new one | `TestTheFirstFactorOfAnAccountIsListedAndTold`, `TestResetFactorsRemovesTheFactorsAndKeepsTheSessions` |
| Dismiss the notice on the owner's unlocked computer | Works there, not on the other devices. The list stays 90 days | `a_notice_put_away_here_stays_on_the_other_device` |
| Give a passkey a name that reads like a message of the app | The name stands in quotes, isolated, one line, at most 64 bytes | `a_passkeys_name_cannot_write_the_banner` |
| Ask the host for a reset | The host checks who asks (deploy guide). Every device then says it. The 72 hours hold back a deletion | `TestAResetIsListedAndSoIsTheFactorAfterIt` |
| A server that lies | It can leave rows out. It runs the sign-in anyway, so this gives it nothing new. `protocol/09` says so | none |

## Old and new together

| App | Server | What happens |
|---|---|---|
| Shipped desktop, account with a password | New | Asks for the password as before, and the server answers `403 E_STEP_UP_FACTOR`. The app shows "That did not work (E_STEP_UP_FACTOR). Try again." **Until it is updated it can change neither the sign-in, nor the password, nor the Bot's installation.** Messages, calls and signing in work |
| Shipped desktop, account without a password | New | Asks for a passkey or a code already: works |
| Shipped desktop | New, nudge | Reads its list of account records once more, finds nothing newer, shows nothing |
| New desktop | Old | Offers a passkey or a code, which the old server takes. It sends a token with a changed password, and the old server ignores it. No list comes, so no banner. The old server still takes the password from others |
| Any desktop, account that owes a factor | 0.7.0 | Sets up the first factor as before; no password is asked for, and a proof of it is taken |
| Desktop with Task 3, account that owes a factor | Task 6 | Asks for the password when the server wants it, then goes on |
| Desktop from before Task 3, account that owes a factor | Task 6 | **Stuck:** the page returns to the choice without a word, and its only button deletes the messages on the device. So Task 6 ships only once people have a desktop with Task 3, and its notes name the lowest version |

There is no time in which both ways hold: a server that goes on taking the password for old apps leaves the hole open. The desktop release goes out first, the server right after it.

**Factors from before the upgrade** count like all others. Nobody can say afterwards who added them. The list begins with the upgrade; the release notes ask everybody to look at *Settings → Sign-in* once, where each passkey stands with its day. Tokens live in memory, so none made with a password outlives the restart.

## Global Constraints

- No wire bump. The new element is read by its place and may be missing. Body arrays do not grow: older servers refuse longer ones.
- Never send to the gateway inside a `store.Repository.Tx`. The nudge goes after the commit.
- No code, token, passkey name or user id is logged beyond what the file logs today. `npm run check:log-privacy` and `npm run check:docs` pass.
- Both engines: SQLite and Postgres (`DILLA_TEST_PG`). An implementer runs only the tests their task names; CI runs the rest.
- Rust: `CARGO_BUILD_JOBS=2 TMPDIR=<your scratch folder> npm run cargo -- test -p <crate> --locked --all-features <filter>`; then `cargo fmt --all --check` and clippy with `-D warnings`. Go: `go vet ./internal/... ./cmd/...`, `gofmt -l internal cmd`.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>` with the implementer's own trailers. One commit per task.

## The neighbours

| Plan | What it means here |
|---|---|
| Deleted accounts, Part A (this branch) | Tasks 1 and 2 start from its A4 as reviewed. `TestAFactorMadeWithThePasswordDoesNotConfirmADeletion` and `TestAStepUpWithoutAnActIsAsBefore` make factors with the password and must be rewritten: the first with a host's reset. The later dialog for deleting an account does ask for the password; `StepUpMethod::Password` stays in the client for it |
| `2026-12-26-quiet-failures.md` | Its Tasks 5 and 7 edit `D/screens/factor/`. **Tasks 3 and 4 start after its merge** |
| Voice room (00072), moderation (00073) | Schema file `065` is taken twice already. This one is `066_sign_in_changes.sql`; whoever merges later renames, as `task-A4-report.md` says |
| Account and warnings (design brief) | Our banner stands among the account's own warnings, in the order that brief decides |

## Order

| Task | What | Needs | Review |
|---|---|---|---|
| 1 | The server asks for a factor | Part A's A4 | **security** |
| 2 | The server keeps and tells the changes | 1 | **security** |
| 3 | The desktop confirms with a factor | quiet-failures | normal |
| 4 | The desktop shows the changes | 2, 3, the design | normal, with the design |
| 5 | Protocol, papers, notes | 1 to 4 | normal |
| 5b | A host can reset a forgotten password | 1 to 5 | **security** |
| 6 | The server requires the password before a first factor, **in a release after 0.7.0**; 0.7.0 only takes it | 3, 5b, and time for people to update | **security** |

Task 3 can ship alone, before the server. Task 1 must not ship before Task 3. If Task 4's design is late, it can follow in the next desktop release.

### Task 1: The server asks for a factor [security]

**Files:** `internal/server/errors.go:130-137,179`; `internal/api/auth.go` (`ChangePassword` 472, `StepUp` 2051, the comment at `DeletionFactorAge` 1548-1551); tests `internal/api/auth_test.go`, `deletion_stepup_test.go`, `deletion_factor_age_test.go`, new `internal/api/factor_proof_test.go`; `C/testing/host/bot.rs:585-605` and `clients/desktop/dilla-desktop/tests/factors.rs:905`, which step up with the password.

**Interfaces:** `CodeStepUpFactor Code = "E_STEP_UP_FACTOR"`, 403: "this needs a passkey, a code or a backup code; the password is not enough".

- [ ] Write the failing tests in `factor_proof_test.go`:
  - `TestThePasswordGivesNoTokenForAChange`: `act` left out and `act` 0, each with the right password: `403 E_STEP_UP_FACTOR`. With `act` 1 it still gives a token.
  - `TestTheRefusalSaysNothingAboutThePassword`: right and wrong password get the same bytes, no hash is computed, and neither step-up ledger counts anything.
  - `TestEachFactorConfirmsEachChange`: code, backup code and passkey, each against enrol, register, remove, new codes, first password, changed password.
  - `TestAChangedPasswordNeedsAFactor`: two elements or a null token: `403 E_STEP_UP_FACTOR`; a spent, foreign or deletion token: `403 E_STEP_UP`; the old password still signs in after each.
  - `TestAWrongOldPasswordSpendsNoToken`, and the guess is counted as today.
  - `TestAnAccountWithoutAFactorAddsItsFirst`: sign-up, and after a reset by the host.
- [ ] Run `go test ./internal/api -run 'TestThePassword|TestTheRefusal|TestEachFactor|TestAChangedPassword|TestAWrongOld|TestAnAccountWithout'`. Expected: all fail but `TestEachFactor…` (its changed-password rows aside) and `TestAnAccountWithout…`.
- [ ] Implement. In `StepUp`, refuse method 0 with `act` 0 right after `checkAct`, before `stepUpGate`. This one place is enough: no other code gives a token for the password, so `Spend`, the five routes and the Bot's installation stay as they are.
- [ ] Implement `ChangePassword`: both cases (first and changed password) check the token before a guess is counted or a hash computed, and spend it after the new hash, as the first password does now. A changed password without any token answers `E_STEP_UP_FACTOR`; else an older app would say "that took too long" and ask for the password for ever. The fresh-session rule stays for a first password only.
- [ ] Write the reason for the 72 hours next to the number: the comment at `DeletionFactorAge` says today that the password alone makes new codes or adds a passkey, which stops being true. The new reason is rule 7.
- [ ] Rewrite the older tests that step up with the password. Say in the report which, and that none was only loosened. The two Rust callers use the host fixture's authenticator (`C/testing/host.rs:378`).
- [ ] Run `go test ./internal/api ./internal/dillad` and the two Rust tests. Commit: `api: a change to how one signs in takes a second factor, never the password alone`.

### Task 2: The server keeps and tells the changes [security]

**Files:** `internal/store/{sqlite,postgres}/migrations/00075_sign_in_changes.sql`, `schema/066_sign_in_changes.sql`, `queries/auth.sql`, sqlc output; `internal/store/store.go`, both `repo.go` (`DeletePersonalTraces`), `dump.go:52`; `internal/api/auth.go` (`ConfirmTOTP`, `FinishPasskeyRegistration`, `RemoveFactor`, `RecoveryCodes`, `ChangePassword`, `Factors`), `backups.go:560`; `internal/ops/factors.go`, `person_columns_test.go`; `internal/dillad/server.go:945`; new `internal/api/sign_in_changes_test.go`.

**Interfaces:**
- Table `sign_in_changes(id, user_id, kind, name, device_id, at)`: `id` grows (`AUTOINCREMENT`, identity), but goes on from the highest one left after a dump and a load, so ids of deleted rows can come again; `name` only for passkeys; `device_id` null for the host. Index on `(user_id, id)`.
- Kinds: 0 authenticator added, 1 authenticator removed, 2 passkey added, 3 passkey removed, 4 new backup codes, 5 password set or changed, 6 the host removed every second factor.
- `GET /v1/auth/factors` gets a seventh element: `changes([[id(uint), kind(uint), name(tstr|null), device_id(bstr16|null), at(uint)]])`, newest first, at most 100. When there are more, new backup codes (kind 4) are left out first.
- Op 13 `account_changed` gets kind 255, "how the account signs in changed", with the change's id as `version`. Sent to the user's other devices after the commit.

- [ ] Write the failing tests:
  - `TestEveryChangeIsListedOnce`: a table of the six kinds a person can cause; kind, name, device and time are right; a refused or rolled-back change (the last factor, a wrong code, a full list of passkeys) leaves no row and sends no nudge.
  - `TestTheFirstFactorOfAnAccountIsListedAndTold`: a new account; after a reset, also one from before the upgrade or whose row is pruned; an account marked as owing at a start. One row each; the backup codes that come with it have none.
  - `TestAResetIsListedAndSoIsTheFactorAfterIt`.
  - `TestTheOtherDevicesAreNudgedAfterTheCommit`: op 13 with 255 and the id; not to the device that did it, not to other accounts.
  - `TestAPendingSessionReadsNoChanges`: `/factors` refuses it as today.
  - `TestChangesGoAfterNinetyDays`; `TestAPrunedListNeverUsesAnIdTwice`, both engines.
  - `TestEveryColumnWithAPersonsIDIsDecided` (exists) goes red until the table is in `deletedColumns` and `seedLeaver`.
- [ ] Run them. Expected: compile errors, then failures by name.
- [ ] Implement one helper in `internal/api` that writes the row inside the caller's transaction, under the lock `HoldCaller` already takes.
- [ ] `ops.ResetFactors` writes kind 6 in its transaction. It sends no nudge: it closes the connections already, and a separate `dillad admin` has none to send on.
- [ ] Give `nudgeAccountChanged` the second caller. Prune hourly beside the sign-in attempts, with a constant `SignInChangeRetention` of 90 days.
- [ ] Run `go test ./internal/api ./internal/ops ./internal/store/... ./internal/dillad`, with Postgres too; `sqlc diff`. `TestMigrationsAreNumberedWithoutGaps` stays red until 00072 and 00073 merge. Commit: `server: every change to how an account signs in is kept for 90 days and told to its devices`.

### Task 3: The desktop confirms with a factor

**Files:** `D/screens/factor/step_up.rs`, `settings.rs:211-218,440-560`, `mod.rs:207-220`; `D/strings.rs:923-937`; tests `clients/desktop/dilla-desktop/tests/settings_redesign/signin.rs`, `tests/factors.rs`; for the page of an owed factor `D/screens/factor/setup.rs:480-497` (`step_up_refused`) and `forced.rs`.

- [ ] Write the failing tests:
  - `the_dialog_never_asks_for_the_password`: accounts with a password and an app, a passkey, or both.
  - `a_lost_passkey_can_be_replaced_with_a_code`: the dialog opens on the passkey; **Use a code instead** shows the field, which takes the app's code and a backup code; and back again.
  - `a_changed_password_asks_for_a_factor_first`, then old, new and again; an expired token asks again and says so.
  - `the_bot_page_asks_the_same_way`.
  - `who_has_neither_is_told_whom_to_ask`.
  - `an_owed_factor_asks_for_the_password_when_the_server_wants_it`: `403 E_STEP_UP` on the begin or the finish, and the account still owes a factor after the re-read. The page shows a field for the password, says why, and goes on with what the person had chosen. A wrong password is said and asked for again. *Forget this device* is never the only way on. The same in a sign-up and in a sign-in.
  - `an_owed_factor_added_elsewhere_ends_the_page` (today's case of that refusal): after the re-read nothing is owed, so no password is asked for.
  - `a_server_that_does_not_ask_is_not_asked`: with 0.7.0 nobody sees the field.
- [ ] Run `cargo test -p dilla-desktop signin` and `… factors`. Expected: they fail, except the last two.
- [ ] Implement. One function decides how the dialog opens (passkey if the account has one, else code) and replaces the two copies. `Proof::Password` and its strings go, unless the deletion dialog is on the branch by then. `Purpose::FirstPassword` becomes `Purpose::Password`, for both cases.
- [ ] The password goes to `POST /v1/auth/stepup/first` as `[password]`, over HTTP, and its token into the begin that the page sends with `null` today. The route comes out of `NOT_CALLED` in `clients/desktop/dilla-client/tests/http.rs`. The server of 0.7.0 answers that route and asks for nothing, so the page never gets there by itself; the live test calls the route directly. `400 E_INVALID_REQUEST` (no password on the account), `403 E_STEP_UP_FACTOR` (a factor exists by now) and `404` (an older server) end the question: the page reads the factors again.
- [ ] The switch is a plain text button in the dialog's existing `fields`. Under the code field one line: "Neither at hand? Ask whoever runs {instance} to reset your second factor."
- [ ] Run again, take pictures of the dialog in its states at both themes. Commit: `Desktop: a change to how you sign in is confirmed with a passkey or a code`.

**As built** (where the plan and the code differed, the code won):
- "Neither at hand?" names the server's host (`dilla.test`), not the instance's name: the page has the host at every moment, and the person needs it to know whom to ask.
- While the factors are not read, the dialog opens on the code and offers the passkey too.
- The token of a changed password is kept until the change is made, because the server does not spend it on a wrong old password.
- `a_server_that_does_not_ask_is_not_asked` has no test of its own name: the live `forced_setup_then_joins_invited_server` goes through the whole set-up on a server that does not ask.
- The live `an_owed_factor_takes_the_password_and_goes_on` puts a small proxy before the real server that refuses a begin without a proof, as Task 6 will; everything else is the real server's answer.
- The app has one theme, so there is one set of pictures: `native/user-settings-sign-in-confirm`, `-confirm-code` and `native/factor-password`.

### Task 4: The desktop shows the changes

**Files:** `C/state/factors.rs`, `C/features/factors.rs:257-310`, `C/client.rs:407,433-446`, `C/sync/mod.rs:269,1038`; `D/screens/dms/conversation.rs:55-77`, `D/screens/factor/settings.rs`, `D/strings.rs`; tests beside each and in `clients/desktop/dilla-client/tests/factors.rs`.

**Interfaces:** `Factors.changes: Vec<SignInChange { id, kind, name, device, at }>`, empty when the element is missing; an unknown kind is kept and shown as "Your sign-in changed". `account_changed(kind: u8)` in the engine's hooks. The preference `signin.seen_change` holds the `id` **and** the `at` of the newest row this device has shown. **A row is new if its `id` or its `at` is higher.** An empty list does not clear the mark: the list may only have been pruned.

- [ ] Write the failing tests: `factors_read_with_and_without_changes`; `kind_255_reads_the_factors_and_not_the_records`; `every_ready_reads_the_factors` (op 13 is not replayed, and this client never resumes: `C/sync/route.rs:137`); `the_device_that_did_it_shows_it_at_its_next_connect_and_not_at_once`; `the_device_that_did_it_says_you_did_it` (an own change alone gets the calm words; with one from another device or the host beside it, the alarm; both offer **Not me**); `a_new_device_shows_what_is_listed`; `a_notice_put_away_here_stays_on_the_other_device`; `a_restored_server_does_not_silence_the_notice` (ids come again: a new row with exactly the remembered id; an unseen row below it with a later one above it); `the_mark_survives_an_empty_list`; `only_the_end_of_a_sign_up_is_silent` (rule 6: an added factor, by this device, within ten minutes of its registration, alone in the list; each of the four broken once is shown); `the_banner_counts_what_it_does_not_name`; `a_passkeys_name_cannot_write_the_banner`.
- [ ] Run them. Expected: compile errors, then failures by name.
- [ ] Implement as listed. A failed read says nothing and is made again at the next ready.
- [ ] Banner and list as the design returns them (below). The words follow from the row's `device`: this device's own id gives the calm ones, any other or none (the host) the alarm. **It was me** (on the own change: **OK**) writes the mark; **Not me** opens *Sign-in* at the list and leaves the banner.
- [ ] One ignored live test with two devices and the real server: one adds a passkey, the other shows the banner within five seconds and removes the passkey; the first shows both at its next start.
- [ ] Commit: `Desktop: a change to how you sign in is shown on every device`.

### Task 5: Protocol, papers and notes

- [ ] `protocol/09`: the rows of `/stepup`, `/auth/password`, `/auth/factors`; the "Step-up" and "72 hours" bullets, whose reason changes to rule 7; what a lying server can leave out; that `id` is counted over the whole instance, so whoever sees two of their own rows can estimate how many changes the instance had between them, but learns no name and no account; that a proof ends with each change to the sign-in. `protocol/02`: `E_STEP_UP_FACTOR`, op 13's kind 255. `protocol/07`: one row, additive for the answer and the frame, **behaviour change** for the password.
- [ ] `docs/user/getting-started.md`: "Settings → Sign-in" and "A lost phone or passkey" (way 1 now needs a passkey or a code), with new pictures. Say plainly: keep the backup codes, because without them and without your phone only the host can help.
- [ ] `docs/deploy/README.md`, the section on `reset-factors`: more people will ask for it now; the reset shows on every device of the person; the rest (check who asks, revoke the one lost device **before** the reset with `user show` and `device revoke --id`, never `--all`, and why deleting sessions does not help) is in the guide and in the command's own words since Task 2.
- [ ] Notes of server 0.7.0, under "Before you upgrade", in plain words: people update the desktop first, **with the lowest version by number** (the release Task 3 ships in), and what an older app cannot do and says until then. The same in the desktop's notes. Both: "look once at Settings → Sign-in and remove what you do not know".
- [ ] `npm run check:docs`. Commit: `Docs: a change to how you sign in takes a second factor, and is told`.

### Task 5b: The host resets a forgotten password [security]

**It ships in 0.7.0.** Its commits stand alone all the same, and the notes for the host get their lines with it.

**Why:** nobody can reset a password today, and since Task 1 somebody who forgot it cannot change it either. Task 6 would shut such a person out for good. **Task 6's refusal never ships without this command.**

**The command:** `dillad admin user reset-password --id=ID|--username=NAME --yes`. It makes a random password of 100 bits, in groups that can be read aloud, prints it once, and writes it to no log, audit row or table in plain text. Audit row `user.password_reset`. A deleted account and a Bot's are refused, and so is an account without a password: "signs in through an outside provider or with a passkey, and has no password".

**The rules:**

| # | Rule | How |
|---|---|---|
| 1 | The old password stops at once, and of several resets only the newest works | The new hash takes the old one's place in `password_credentials.phc`. Migration 00076 adds `reset_expires`. A sign-in that is half done with the old password ends too: its assertion remembers the hash it was made with, and the session route compares |
| 2 | It works for 24 hours | After that it is answered exactly like a wrong password, at the cost of a hash. The account still counts as having a password; otherwise an expired reset would open "set a first password" and Task 6's exception for accounts without one |
| 3 | One sign-in, and it chooses a new password before anything else | The factor is asked for first, as always. Then the session route answers `409 E_NEW_PASSWORD` (not 403, which the apps up to alpha.51 take for the device limit), leaves the assertion unspent and gives no session. `POST /v1/auth/password/new` `[assertion, new]` writes the password and answers a new assertion. The one-time password ends in that write, not at its first use: a broken connection strands nobody, and of two sign-ins the second finds it gone. The mark follows the assertion through code, backup code and passkey. A backup code is spent in the same write and not at `/recovery/verify`, so an older app that tries again loses none |
| 4 | It lifts no other guard | Second factor and recovery key are asked for as before. It is no proof for a deletion and gives no token at `/v1/auth/stepup` |
| 5 | Somebody still signed in who owes a factor | `POST /v1/auth/stepup/first` takes `[password]` or `[password, new]`. A one-time password without `new`: `409 E_NEW_PASSWORD`. With it, one transaction writes the new password, and the proof is bound to that |
| 6 | Somebody still signed in who holds a factor | *Change password* takes it as the old one, beside the step-up as always. Without this they would have to sign out and need the recovery key |
| 7 | Guesses are limited as today | The same ledgers in all three places. The command cannot clear a lockout from before the reset, because it lives in the running server, so its words say to wait |

**The sessions stay,** as with `reset-factors`. That one keeps them because deleting them does not help: a device makes itself a new session with its key. It blocks every device instead, through the owed factor. Here nothing is blocked either: forgetting a password says nothing against the devices, and the person who asks often sits at one. The command's words and the guide say what to do otherwise: a lost device is revoked, an account in doubt is disabled.

**The account is told:** kind 7, no device. Banner: "Your password was reset by whoever runs {instance}, {when}." with **Not me**. The password chosen then is a row of kind 5; at a sign-in it has no device, because there is none yet, and the list says "at a sign-in". The command has no way to the sockets, so a connected device would hear of the reset only at its next connect. Instead the gateway's tick, which already reads each connection's session, reads `reset_expires` with it and sends op 13 kind 255 when it changed: within one heartbeat.

**What an attacker can do with it:** the host can set a password today by writing to the database; the command makes it no worse, and now it is told. Whoever is handed the one-time password by mistake still lacks the factor and the recovery key. **If the host resets the factors too, only the recovery key is left**, and an attacker who persuades a host to do both can take the sign-in, though not the messages. The guide says so.

**Old and new together:** an older desktop signs in with it up to the session, then shows `E_NEW_PASSWORD` as an unknown code. The person needs the desktop of this release; the command's words name it. An older server has neither the command nor the routes, and the desktop never asks it.

**Files:** migration 00076 on both engines, `queries/auth.sql`, `internal/ops/password.go`, `cmd/dillad/admin.go`, `internal/api/auth.go`, `internal/auth/session.go`, `internal/gateway/heartbeat.go`; `C/signin.rs`, `C/features/factors.rs`, `C/state/factors.rs`; `D/screens/factor/setup.rs`, the sign-in screens; `protocol/02`, `09`, `docs/deploy/README.md`, `docs/user/getting-started.md`, both notes.

- [ ] Write the failing tests, both engines. Server: the old password stops, also in a half-done sign-in; 24 hours, to the second; the newest of two; no session before the new password, by code, backup code and passkey; two sign-ins at once, one wins; no use for a deletion or a step-up; the first factor with and without `new`; *Change password*; an expired reset still counts as a password; the lockout; the same bytes for expired and wrong; the row, the audit row and the frame; the password in no log line and no audit row; each account the command refuses; the command against a running server at the moment the person's new password is written: one of the two is valid afterwards, never the old one.
- [ ] Desktop: the page "Choose a new password" (the fields and rules of *Change password* in the frame of the sign-in steps) after the recovery key was typed and before the device is added (the app finds out only then, since a waiting backup code is sent with the key), and two more fields on "Confirm it is you" when the server answers `E_NEW_PASSWORD`; the banner and the list; what was typed is let go of. One live test with the real command: reset, sign in, choose, the old and the one-time password both refused.
- [ ] The command's words: the printed password stays in the terminal's scrollback, and in a recording of the session.
- [ ] The guide: be sure who asks, in some other way than dilla, before you reset; hand the password over the same way, never in a dilla message.
- [ ] Commits: `dillad: a host can reset a forgotten password`, then `Desktop: a reset password is changed before anything else`.

### Task 6: The server asks for the password before a first factor [security], after 0.7.0

**Condition:** the refusal never ships in a server without `dillad admin user reset-password` (Task 5b).

**Only the refusal is left for this task, and it is not in 0.7.0.** The server of 0.7.0 already takes the proof (`POST /v1/auth/stepup/first`, `requireStepUpToAdd`) and requires nothing, so the page of Task 3 can be tried against a real server. The refusal ships once a desktop with Task 3 has been out long enough; the notes name the lowest version.

**Why a route of its own** and not `act` 2 of `/v1/auth/stepup`, as first ruled: that route is answered on the gateway's socket, and an account that owes a factor gets no socket. The route says what the proof is for, so no number is needed.

**The rule:** an account that has a password and no factor needs that proof for its first factor, always. **The one exception is the account's first ten minutes** (`users.created`): that is the sign-up, also with an older desktop, and the ten minutes that rule 6 already accepts. No mark on the session and no migration. Cost: somebody who takes longer to sign up, or signs in after a reset, types the password once more; a desktop that still holds it may send it by itself. An account that was reset within its first ten minutes is not asked, which is accepted.

**A gap that stays:** an account without a password (sign-in through an outside provider) has nothing to be asked for. There a kept session goes on being enough after a reset, so the word to the host to revoke a lost device first stays.

**Files:** `internal/api/auth.go` (`requireStepUpToAdd`, `recheckStepUp`, `DeletionFactorAge`'s comment); tests in `internal/api/first_factor_proof_test.go`.

- [ ] Write the failing tests, both engines (those of the proof itself are there):
  - `TestAKeptSessionAloneAddsNoFirstFactor`: after a reset, after a changed `rp_id`, with a session the device made itself, and on an account older than ten minutes that never had a factor; an authenticator and a passkey. `403 E_STEP_UP`.
  - `TestASignUpIsNotAskedAgain`: nine minutes after the sign-up without a proof; eleven minutes after it, refused. An account from the future (a wrong clock) is asked.
  - `TestAnAccountWithoutAPasswordAddsItsFirstFactorAsBefore`.
  - A password that is set between the begin and the write, on an account without one: the write is refused.
- [ ] Implement: in `requireStepUpToAdd`, `nil, nil` becomes the refusal, except in those two cases.
- [ ] Rules 3 and 7, the reason at `DeletionFactorAge`, `noteSignInChange`, `protocol/09`, the deploy guide and the command's words on lost devices change with it.
- [ ] With the real server and the desktop of Task 3: a reset, a kept session, the password, the factor. Commit: `api: the first factor of an account that has a password takes the password`.

## What a person sees

| Where | What | New drawing |
|---|---|---|
| "Confirm it is you" | A passkey or a code, a way between the two, one line for who has neither | An existing dialog, two small additions |
| Change password | The same dialog first, then the old one | None |
| Banner, in the place of the account's own warnings | "The passkey “Work laptop” was added to your account, 26 December, 14:02." or "… and 2 more changes to your sign-in." **Not me** · **It was me** | Existing banner with its two actions |
| The same place, on the device that made the change | "You added the passkey “Work laptop” on this device, 26 December, 14:02." **Not me** · **OK** | The same banner in its calm tone |
| *Settings → Sign-in*, new group "Recent changes" | One existing row each: what, when, on which device ("the host", "a device that is gone"). Below: "Not you? Remove what you do not know, make new backup codes, change your password, and sign out devices you do not know." with a way to *Devices & sync* | Existing rows, one new group |
| **Without any signed-in device** | At the sign-in: nothing, since whoever knows only the password must learn nothing. After factor and recovery key the new device shows everything listed, at once. If the factors were exchanged, the person cannot get in; the host resets them | None |

**For the design handoff:** the way between passkey and code, the line for who has neither, the banner's place and rank among the account's warnings (questions 15 to 20 of the account-and-warnings brief), its words for each of the seven kinds, the calm words for a change made on this device (six kinds: the host's reset has none), and the group "Recent changes". No new screen and no new component.

## Left out and why

- **The recovery key as a proof.** Safe against this thief, but it takes a change in the core (`device_list_revoke` refuses to sign a list that revokes nobody, `core/dilla-core/src/client/identity.rs:1392`), a third step-up on the server, a third state of the dialog, and a security review of its own.
- **Mail.** There is none. **Signing out others by itself after a change:** the devices are the owner's; removing one takes the recovery key.
- **Working out the changes on each device from the factors' dates, with no table.** It misses removals' times, and what was added and removed while a device was away.
- **A wait before a new factor may remove an older one.** It would slow the owner who is throwing the thief out just as much.
- **Changing a forgotten password without the host.** Who has a passkey signs in without it; everybody else asks the host (Task 5b).

## Decisions

Ruled by the coordinator on 26 December, all as recommended:

1. **The password is refused at once, with no time for older apps.** The desktop that can answer ships first, and the server's notes say it plainly with the lowest desktop version. Cost: people with an older desktop cannot change their sign-in, password or the Bot's installation until they update.
2. **Only a backup code or the host's `reset-factors` helps who lost the only factor, in 0.7.0.** The recovery key gets a plan of its own later. Cost: a person with a lost phone and no codes, who today gets by with the password, must reach the host. So must an owner whose every factor a thief exchanged.
3. **The Bot's installation asks for a factor too.** It uses the same token, and an exception would need code. Cost: an owner opens the authenticator to change what the Bot may do.
4. **The 72 hours stay,** with the reason written next to the number (rule 7, Task 1). Cost: none beyond today's.
5. **The device that made the change says so in other words** (rule 6, Task 4). Added by the coordinator. Cost: a second set of words, for six kinds.

Taken with the plan, not ruled on one by one:

6. **That device shows it at its next connect.** Often it is the only one, and the one the thief sat at. Cost: the owner sees their own change once more.
7. **90 days, with the device's id.** Cost: the host can see that long which device changed what; today it sees only the dates of what exists.

Ruled by the coordinator on 28 December:

8. **An account that owes a factor and has a password proves the password for its first new factor, but not in 0.7.0.** The desktop learns to ask first (Task 3), the server's rule comes in a later release (Task 6). **Why not at once:** a person with the released desktop would be stuck. Its page for an owed factor sends no proof and has no field for the password (`D/screens/factor/setup.rs:480-497`, `forced.rs`, `C/sync/api.rs:611`). On `403 E_STEP_UP` it goes back to the choice without a word, each time, and a restart brings no password either. Its only button is *Forget this device*, which deletes the messages on it. It would hit everybody after a reset or a changed `rp_id`, and a sign-up that takes longer than ten minutes. Cost: until Task 6 a kept session is enough for that first factor. It is listed and told, it cannot confirm a deletion for 72 hours, and the host revokes a lost device before the reset.

## Self-review

- Each question of the task has its place: 1 rules 1 to 4; 2 rule 6, Task 4, the table above; 3 "Old and new together"; 4 the paragraph below it; 5 the design handoff.
- Not checked by running: that the shipped app shows exactly the quoted sentence (read in `step_up.rs:71-82` and `strings.rs:902`; the password dialog has its own, `settings.password.error.other`), and that an older app ignores kind 255 (read in `C/gateway/frames.rs:404-409` and `C/client.rs:407`).
