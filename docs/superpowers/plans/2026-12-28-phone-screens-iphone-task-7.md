# What the iPhone builds for task 7 (join by an invite, create an account), after Android's part A

Read `2026-12-25-phone-screens-iphone-after-task-6.md` first: all of its rules hold here (printing, others' text, one press, back). This file adds what is new. Nothing here was run on a Mac.

## Shared data that changed
- `dcdac69db`: nine more words, only added. `join.joining`, `join.error.{notCommunity,forbidden,malformed,other}`, `onboarding.error.{usernameRule,rateLimited,other}`, `a4.new_server_in_the_desktop_app`.
- `0a758f7d4`: the list says "Rota Bot, bot, 20:00 · …" for a bot's message. The tag stands after the name in the head.
- `f38473f1d` and `cdf04ff47`, after the review: ten more words. From the desktop `onboarding.keys.preparing` ("Making your keys"), `onboarding.keys.submitting` ("Creating account…"), `onboarding.error.detailsRefused`, `onboarding.error.rateLimitedNoWait`. Our own `c4.sign_in` ("Sign in"), `a3.no_account_was_made` (Account), `a3.no_account_start_over` (Start), `a3.account_is_unknown`, `a3.earlier_entry_is_over` (name and instance), `a3.earlier_codes_are_over`.
- `06ecff29d`: the list has nine more ids, which no board draws (see "Pages"), and all of the family has the contrast look.
- `phone-shots-list.mjs --same` compares whole pages now: two long pages may begin alike.
- Every page of this family has its reading order in the shared list.

## Types (the brief's, changed where it says so)
| Type | Holds | Different from the brief |
|---|---|---|
| `JoinState` | invite (secret), host?, known, problem?, busy, leadsBack, withTerms | `Host` is a type of its own; `leadsBack` false when a link from outside opened the app here; `withTerms` makes it 7 steps |
| `InviteProblem` | expired, notAnInvite, noNewAccounts, failed, accountMayExist | the two that need an account are in the sheet's own type. `accountMayExist`: rule 18 |
| `AccountState` | instance, name, password (secret), nameProblem?, passwordTooShort, terms?, failure?, busy, keyIsVoid | `nameProblem`: taken, againstTheRule. `failure`: connectionDropped, tooManyTries(seconds?), detailsRefused, refused(code). `keyIsVoid`: a key was shown, then the instance refused |
| `Terms` | ticked, done | |
| `RecoveryKeyState` | instance, handle, groups (secrets), saved, busy, failure?, withTerms, mayExist, refusal?, asking, forgetting | `failure` is the account's type. `mayExist` is a fact beside it: only a certain answer of the instance ends it (rule 15). `refusal`: what was refused last, `asking`: it is being checked, `forgetting`: the question is open |
| `FactorState` | instance, handle, passkeyPossible, busy, withTerms, forgetting | `forgetting`: the question is open |
| `AuthenticatorState` | instance, handle, setupKey (one secret; the view makes groups of four), digits (secret), problem?, busy, withTerms, replacesEarlier | `problem`: wrong, connectionDropped. `replacesEarlier`: an earlier setup key was shown |
| `BackupCodesState` | instance, handle, codes (secrets), saved, withTerms, replacesEarlier | |
| `JoinServerState` | invite (secret), instance, handle, problem?, busy | `problem`: expired, notAnInvite, notForAServer, notAccepted, signedOut, failed(code) |
| `StartState` (task 5) | also `unfinished?`: noAccount, unknown(instance, asking, forgetting); `inviteHost?`; `isRefused` from both | a warning under the welcome; actions `askAgain`, `forgetDevice`, `forgetSignUp`, `keepSignUp` (rule 18) |
| `SignInState` (task 5) | also `accountMayExist`; `SignInProblem` also accountMayExist | rule 18 |
| `CodeState` (task 5) | also `unanswered?` (secret): the last code that was sent and got no answer | `mayHaveArrived` is worked out from it and the field, rule 21 |
| `AddDeviceState`, the key page (task 5) | also `mayHaveArrived`; `KeyProblem` also tooManyTries(seconds?) | rule 21. A sign-in that ran out is a state of its own without a key |
| `HomeState` | also `restored: Progress?`, `hasGaps`; rows can be `noServer(instance, handle)` | in place of `WelcomeState`: it is Home |

`instance` is a `Host` in every type of this family and in `HomeRows.noServer`, never a plain text. The types of signing in still hold a text.

Actions: Join {edit, connect, signIn, useAnotherInstance, back}; Account {editName, editPassword, create, signIn, readAppTerms, readInstanceRules, tickTerms, agree, back}; RecoveryKey {saveToFiles, print, tick, continue, forgetDevice, forgetSignUp, keepSignUp}; Factor {continue(factor), forgetDevice, forgetSignUp, keepSignUp}; Authenticator {openApp, copySetupKey, edit, verify, back}; BackupCodes {saveToFiles, copy, tick, openDilla}; JoinServer {edit, join, signIn, cancel}; Home also {joinServer, closeHistory}.

## Rules
1. **The host before anything is sent.** `Host.of(name)` is the only way to one, and gives nothing for a name that is not ASCII. It takes parts of letters, digits and hyphens with one dot between them, no hyphen at the edge of a part and no dot at the end, or an IPv6 address in brackets; then perhaps `:` and a port from 1 to 65535. No `@`, slash, space or `%`. The shared core gives a look-alike as punycode, and it is shown so ("xn--pple-43d.com"). It is shown whole, over as many lines as it needs, never with "…". Without a host "Connect" is off, from the keyboard too.
2. **What others wrote in a field.** The invite and every other field but a password is shown and taken without the signs that turn letters and without controls (`plain`). Zero-width signs pass, as emoji need them. A password is taken exactly as typed.
3. **The invite's field shows its beginning**, where the host is, and not its end.
4. **Secrets:** invite, password, key, setup key, digits, backup codes. They print "•••", go into no scene storage or restoration, and the keyboard learns none.
   - The pages RecoveryKey, Code, Done and A-6.2 are covered in the app switcher and in recordings. Join, Account, SecondFactor and the sheet are not. **Ruled:** the pages with an invite stay visible in the app switcher and in screenshots, as people share invites and a host can end one. It still prints as dots, and no keyboard learns it.
   - The recovery key has no way to be copied: no button, menu, selection or reader's action.
   - The setup key and the backup codes have "Copy", as the boards draw. On the iPhone: a local item of the pasteboard that expires (the client's work, listed in the spec under M2).
5. **Password managers:** `.username` and `.newPassword`; no correction, no suggestions, no capitals.
6. **The key.** One stop "Read the recovery key aloud" (a button) before the 13 groups, and 13 stops of one group each, read sign by sign. The button lies beside the groups in the tree and not around them, or a reader takes them for its parts. It announces all groups with a stop after each. It is there only while VoiceOver runs: whoever steers by voice or a switch hears nothing of it. Four in a row at every text size; the text stops growing at 25.
7. **What turns the button off.** Account: an empty field, a problem of a field, connectionDropped (the banner has "Try again") or tooManyTries with seconds. Every other failure leaves it on. RecoveryKey: the same failures, and an open box. The sheet: every problem but `failed(code)`; with `signedOut` another button is there (rule 17). Key and codes: until the box is ticked. Code: under six digits, or connectionDropped.
8. **An edit takes away what is wrong with its own field only.** Both can be there at once. An edit also clears `failure`, **but not tooManyTries**: only the clock ends that wait. In the sheet it does not clear `signedOut`. While a field is wrong, or after a failure, "Already have an account? Sign in" is gone from Account.
9. **Back:** none from RecoveryKey, SecondFactor and Done, **so no swipe from the edge there either**. Back from Account leads to Join, from Code to SecondFactor, both by swipe too. Join without back shows the brand row in its place.
10. **Turned or ended:** a turned phone keeps everything, by the view-model. An app that was ended has kept nothing, also no name. Rule 18 says what the person meets then.
11. **Steps:** 6, or 7 with terms, which are step 2 then. Every later step counts one more on every page.
12. **Home without a server:** the header says "Dilla" and "{host} · @{name}" with a grey dot, and has no search. **History:** the card stands under the header while the list works. When all is there it says "Your history is restored."; the view-model takes it away after five seconds. With gaps a warning card stays until it is closed.
13. **The sheet over Home** opens without the keyboard, though the board draws the focus. While it asks, the button says "Joining…" with a spinner.
14. **Largest text, on its side, keyboard open:** the main button can be scrolled to on every page.

15. **The account is made by "I saved it", and not before** (ruled: the desktop's order). "Create account" makes only the keys on the phone; its button says "Making your keys" while busy.
    - Leaving before "I saved it" leaves no account, and no page may say that there is one. `continue` of the key is one of the actions that ask the instance: a second press is ignored until the answer.
    - Busy: the button says "Creating account…" with the spinner. The box stays ticked and is off, from then on also with a failure.
    - connectionDropped: the banner stands under "Dilla never keeps this key…", "Try again" sends `continue`, the button is off. It means that nothing reached the instance. tooManyTries likewise, with the countdown, and it does not void the key either.
    - **mayExist** (7C, was `failure.unknown`; ruled in I3): a field of its own in the state, apart from `failure`. An answer was lost, so the account may be there. In the same place as the other banners: "Dilla does not know yet whether your account was made. Keep your recovery key, and ask {host} again." with "Try again" (`continue`). It ends only by a certain answer of the instance, made or not made, or by the person who forgets the sign-up. Key and tick stay, the main button is off. While it is asked again the banner stays without its button, and the main button has the spinner and still says "I saved it", with "checking with the server…" for VoiceOver. No page may say "no account was made" here.
    - With mayExist and connectionDropped, or tooManyTries: the banner of the failure first and without a button, then the sentence above with the one "Try again". While a known number of seconds runs it has none. At 0 the failure goes and the sentence stays.
    - One function decides it from the answer, `RecoveryKeyState.after(AccountAnswer)` in `JoinModel.kt`: made, notMade, notSent, lost, tooManyTries(seconds?), refused(Refusal). `refused` gives `asks`, see below. **The table of all cases is `clients/phone-core/cases/after-key.json`, and the tests of both phones read it** (`everyAnswerLeadsWhereTheTableSays`). `continue` sets busy and takes `failure` away, and leaves the rest.
    - **`lost` is every answer that is not the instance's own word:** none, half of one, a 5xx, a proxy's page, something that cannot be read, also with a status that says all went well. `refused` is only a refusal that the instance itself gives in its own form. `Refusal` is a type with a private initialiser and one way in, `Refusal.of(status:code:)`: nil unless the status is 400 to 499 and not 429, and the code is whole `E_[A-Z][A-Z0-9_]*`. It keeps the status too, prints the length of the code only, and gives a `reason` in the rows of the desktop's `refusal`: E_INVITE_INVALID inviteInvalid, E_INVALID_REQUEST with 409 nameTaken, any other E_INVALID_REQUEST detailsRefused, E_FORBIDDEN noNewAccounts, all else other. Test table: `onlyTheInstanceItselfRefuses` in `JoinTest.kt`.
    - **No refusal voids the key, the first one neither** (ruled 29 December; both phones). `after(refused)` gives `asks(state)`: busy, asking, with the refusal and no failure; mayExist stays as it was. The page stays, and the engine asks at once about this very account; that answer goes through `after` too.
    - **The answer to that question** is made, notMade, lost, notSent or tooManyTries, **never refused**. What the engine cannot settle is lost, with the refusal that is in the state: after a lost first answer, a refusal and a negative proof, for one. Should a refusal come all the same, `after` takes it for lost and does not ask again.
    - **While the first refusal is checked** the page keeps "Creating account…" and says nothing new (`RecoveryKey:state=checking`, the picture of `making`). mayExist begins when the check comes to nothing: lost, not sent or too many tries.
    - **With mayExist and a refusal** the reason stands above the sentence, in an error banner without a button, in the desktop's words: `onboarding.error.detailsRefused`, `.inviteInvalid`, `onboarding.closed.title`, and for other codes `settings.error.other`. A name that is taken has our own `a3.name_is_taken`, "The name @{name} is taken on {instance}.": the desktop's "Try another" needs a field, and stays where there is one. Not `onboarding.error.other`: it says that the account could not be created. A failure takes the place of the reason, and the reason comes back when the failure goes.
    - **"Forget this device" stands below the sentence whenever mayExist holds**, also while it is asked again. It asks first, with the question of rule 18, word for word (`RecoveryKey:state=forget`), and leads to Start without `unfinished`. An answer that comes while the question is open does what it does otherwise.
    - **After "name taken"**: the engine proves notMade, the key is void and thrown away, and a new one is made with the new name. `refusal` of the state is what the next page shows at its field.
    - `keyIsVoid` comes only from `notMade`, the engine's proof, or from the person's choice after a question. Then name taken, details refused and other codes lead back to Account with `keyIsVoid`; an invite that is no longer good leads back to Join with its problem. Join has no word yet that the saved key is void: a known gap, do not add one alone.
    - `keyIsVoid`: a warning between the title's sentence and the first field, "No account was made. Throw away the recovery key you saved. You will get a new one."
16. **A new page:** it stands at its top, VoiceOver is told of it and its focus is on the title. That also holds from the terms to the account, which are one screen, from the digits to a backup code, and for every page of signing in. A turned phone shows the same page and moves nobody. One place does it for all (`OnboardingPage` on Android, by its title).
    - After "Create account" with something wrong the cursor goes to the first wrong field, so that it is in sight. The error of the name interrupts, the error of the password waits its turn.
    - The buttons of the terms are called "Read, Dilla’s terms" and "Read, Rules of {host}", without the "›".
17. **Signed out of that instance (C4):** `signedOut`. The box says "Sign in to {host} to use this invite." in the place of "You join as…", and is told when it changes. "Sign in" stands in the place of "Join" and sends `signIn`, as does the keyboard's "Go". "Cancel" and the invite stay. After signing in the person is back at the sheet with the same invite.
18. **The next start after the app was ended.** The core says it from what it has; no screen keeps anything.

| Ended at | Next start |
|---|---|
| Join, terms, Account | Start |
| RecoveryKey, before "I saved it" | Start with `unfinished` = noAccount: "Your account was not made. Throw away the recovery key you saved, and open your invite again to start over." |
| RecoveryKey, asked, answer unknown | Start with `unfinished` = unknown, the sentence of rule 15 and "Try again" (`askAgain`, gone while `asking`). Once the instance has answered: SecondFactor, or noAccount as above. Below the banner "Forget this device" (`forgetDevice`), which asks first. |
| The same, and forgotten | Start without `unfinished`, and never noAccount: nobody knows that. The client's open work |
| SecondFactor, Code | SecondFactor. Code then has a new setup key and `replacesEarlier`: a warning above the card, "If you already added {name}@{instance} to your authenticator app, delete that entry. It no longer works. Add this one." The instance there is its name without a port, as in the entry itself |
| Done, not ticked | First the page that asks for the second factor (M-4.3, family "you", not built yet), as the server wants it before it makes codes. Then Done with new codes and `replacesEarlier`: "The backup codes you saved before for this account no longer work. Save these." |

    - **No second account meanwhile** (7C, ruled in I2). `StartState` has `inviteHost?` and `isRefused` = `unfinished` is unknown and `inviteHost` is its instance. Then the invite field has the unknown sentence as its error, "Connect" is off and the keyboard's Go does nothing. Paste, an address, another instance's invite and the known instances stay open.
    - Join: a problem `accountMayExist` for an invite that was changed there: the same sentence at the field, no card, "Already have an account? Sign in" and "Use another instance" as on A-6.1. A link from outside to that instance opens Start with the invite filled in.
    - Sign-in: `accountMayExist` takes "Have an invite? Create an account" away. Signing in stays open. The name of the sign-up, accepted by the instance, is the answer "made" only if the account has the device or the keys of this sign-up, which the engine asks with the device's own key: then its second factor is next. If it has other keys, the sign-in goes on as any other, and the sign-up stays. With another name the problem `accountMayExist` comes once before the sign-in goes on: the unknown sentence in a warning banner without a button, "Continue" and the other ways stay on and go on; only "Have an invite? Create an account" is gone. The sign-up stays. State `SignIn:state=mayexist`.
    - **The question** (`forgetting`, state `Start:state=forget`): the sheet of K-4 with "Forget this sign-up?", its text, then "Keep" as the main button (`keepSignUp`, also for a pull down, a tap beside it and the way back), and below it "Forget" as a text button in the red of a danger (`forgetSignUp`). The recovery key is not named: it does not bring back an account whose answer was lost. If the answer arrives while the question is open, the question goes, and "Forget" on the sheet that is leaving sends nothing. After "Forget" `unfinished` is nil. No word there or after it says that the account was not made.
    - **The page of the second factor** has "Forget this device" with a question too (`SecondFactor:state=forget`, `forgetting` in `FactorState`): the same sheet, "Keep" as the main button and "Forget" in red below it. The title is Start's too. The account was made here, so the text begins otherwise: "Your account was made, but it is not finished, and only this phone can finish it. If you forget it here, nobody can sign in to that account, and its name may stay taken." No text may say that the recovery key brings it back: an account that owes its factor may not store a backup yet (`owedOK` in `internal/api/api.go`).
19. **The passkey's text** on the iPhone is the board's (Face ID, Touch ID). Android's differs (`a3_step_4.your_fingerprint_your_face_or`), so do not take it from there.
20. **Names in our sentences** (`onboarding.closed.title`, "Rules of…", "You join as…", details refused, "Sign in to…") are isolated, as in task 6.
21. **A lost answer when signing in** (`mayHaveArrived`, a field of its own beside `problem`).
    - Backup code: once it is refused, "The connection dropped on an earlier try, so this code may already be used." stands between the field and "That backup code did not work. Try another one." The fact goes with the code that was SENT and not with the text in the field: the state keeps the sent code as a secret, and compares with that. Test: a lost try, one letter out and the same letter in again, a refusal: the sentence is there. With another letter in its place: it is not. Hyphens and case do not count. The code of the app does not need it. **Both sentences are one stop and one announcement, in this order:** of two announcements at once, a reader says the more urgent one first. Test what is announced, not only the order of the stops.
    - Key page with tooManyDevices: the box has "The connection dropped on an earlier try, so this phone may already be one of your devices. Look for it in Settings before you remove another one.", and the board's sentence below it, quiet, in the same stop. Only a certain answer ends it, for this phone or against it: an edit does not, and after a new sign-in the client asks first whether this phone is one of the devices.
    - `KeyProblem` has tooManyTries(seconds?): sign-in's words, the key stays, the button is off, and neither an edit nor a helper (paste, scan, passwords) lifts it. Without seconds: "Too many attempts from this network. Wait a few minutes, then try again.", and the button is on.
    - damagedData: the field is not red, "Add device" is on.
    - "You're in": the bar of the history is no stop. The card has two: the words with the count, and "You can start now…".
    - **A sheet that leaves takes no tap,** once for all sheets: not a new one, not one of a finger that lay on a button when it began to leave, not one beside it, and the page below gets none of them. The instance may have answered while "Forget this sign-up?" was open.
22. **Two findings of the iPhone's reviews, still open there.**
    - The banner about the void key is cut on the small phone ("You will g…"). Every text of a banner and of a form takes its full height, and a check with the design's own line heights on the small phone holds it: the sweep runs with looser lines and passed the cut one.
    - A key that was typed is dropped when the sign-in ran out: SI-2.3 says "The key you typed was not kept". `signInRanOut` holds no key, and the test "The text is still there for afterwards" (`SignInTests.swift`) changes with it.

## Pages
| Id | State |
|---|---|
| Join | raid invite, host, no way back |
| Account | "ada" and a password |
| RecoveryKey, Done | not ticked (the boards draw both states of the button) |
| SecondFactor | the app is chosen, a passkey is possible |
| Code | 481204 typed |
| A-5.1 | terms, ticked, step 2 of 7 |
| A-5.2 | Join with back, expired |
| A-5.3 | name taken and password of 8 |
| A-6.1 | noNewAccounts, with back: full-size bold secondary button, quiet "Use another instance" |
| A-6.2 | connectionDropped with the digits; no card with the setup key |
| A-7.1 | Home, noServer, no marks on the tabs |
| A-7.2 | Home, 3 of 10; six rows and a category as drawn, Lounge with a count and no people |
| C-6.1, C-6.2 | the sheet over the same Home; the second expired |
| Account:state=void | name taken, `keyIsVoid` |
| RecoveryKey:state=making | ticked, busy |
| RecoveryKey:state=dropped | ticked, connectionDropped |
| RecoveryKey:state=unknown | ticked, `mayExist` |
| RecoveryKey:state=unknowndropped, :state=unknownwaiting | the same with connectionDropped, with tooManyTries(42) |
| RecoveryKey:state=checking | ticked, busy, asking, a name that is taken; shows the same as `making` |
| RecoveryKey:state=refused | ticked, mayExist, a name that is taken |
| RecoveryKey:state=forget, SecondFactor:state=forget | the question over `refused`, over SecondFactor |
| Code:state=again | no digits, `replacesEarlier` |
| Done:state=again | `replacesEarlier` |
| States-C-6:state=signedout | the sheet, `signedOut` |
| Start:state=noaccount, Start:state=unknown | Start with `unfinished`; they are in this family's list |
| Start:state=forget | unknown and `forgetting`: the question over the page |
| Start:state=unknowninvite | unknown, and the raid invite with its host: Connect is off |
| Join:state=unknown | with back, `accountMayExist` |
| SignIn:state=mayexist | "mira", a password, `accountMayExist` as fact and as problem |
| States-SI-1:state=maybeused | SI-1.4, and `unanswered` is the code in the field |
| States-SI-4:state=maybeadded | SI-4.3 and `mayHaveArrived` |
| States-SI-2:state=waiting | a whole key, tooManyTries(42) |
| States-44-5:state=damaged | a whole key, damagedData: button on, field not red |

## Reading order
All pages of joining are in the shared list now (`spoken` in `catalogue.json`), so `written` in `Heard.swift` can go. Where the phones differ the list has both texts.

**Channel rows (A-7.2, ruled):** the last message is the last part of the row's own stop, "general, channel · 3 new · Mira: packing list: rope, torches". Not a hint and not a stop of its own. The list has it so for both phones in `Main`, `K-2-rows`, `K-2-rows:part=swipes` and `A-7.2`, with the actions under the longer name. `further` has no last message any more; it stays for the states that no board draws.

**How a switch stands** is in the list for the iPhone ("· On", "· Off"), so `heard` needs no cases for `K-2-rows:part=choices` and `RecoveryKey`.

**No page without an order.** Every built page of `signin`, `components` and `join` has one now, taken from the boards. A page of these without one is an error: the list's own test says so, and the sweep of each phone has to as well (Android: "the list has no order for it"). What the iPhone may have to change for it:

| Page | What the list has |
| --- | --- |
| A-3.3 | the passkey's text ends after "a security key." (`a2.face_id_touch_id_or_a`). The sentence about the sheet is only on `SecondFactor` |
| B-1.2 | no "It is the 52 characters you saved…" while the phone is being added. The hint stands only while nothing is wrong and nothing runs |
| 44-5.3 | "This phone is new…" stays under the title, as on B-1.1, which is the same state; the board of 44-5 leaves it out |
| 410-1.1 | Lounge without the people under it, no marks on the tabs, no mention elsewhere, no category |
| K-4-sheets | the five actions of the board States-C-3 |
| K-4-sheets:part=half | the seven members of the board States-H-1, in its order, without the headings |
| K-4-sheets:part=full | a form: "Join a server" with its field, "Join" and "Cancel" |
| K-6-system:part=icon, :part=launch | one stop each: "Dilla", "Starting Dilla". The "D" of the launch screen is not read |

**An arrow in a button is a drawing** and never read, at the end or inside: "Continue → in 42 s" is "Continue, in 42 s" (A-2.2).

Walk 1: Join, Account (empty at first), RecoveryKey, SecondFactor, Code or straight to Done with a passkey, Done, Home (`Main`).

## Also with Task 7, from the re-check of 5B and 6B

- The recovery key page and the backup codes page use `.secret()`, as the code page does.
- Waiting files are one sideways row, a list from text size 1.5, on both phones. The list gets a greatest height and scrolls inside when the chat page is built.
- `Sideways` marks only a row that the sweep really moves to its end; a tile wider than the phone still fails.
- A listed page of a family that is not begun says so in the test, instead of nothing.
