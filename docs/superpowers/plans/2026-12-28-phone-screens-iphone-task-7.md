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
| `JoinState` | invite (secret), host?, known, problem?, busy, leadsBack, withTerms, accountIsMade, keyIsVoid | `Host` is a type of its own; `leadsBack` false when a link from outside opened the app here; `withTerms` makes it 7 steps; `accountIsMade`: rule 18, beside `accountMayExist`; `keyIsVoid`: as on Account, rule 15 |
| `InviteProblem` | expired, notAnInvite, noNewAccounts, failed, accountMayExist | the two that need an account are in the sheet's own type. `accountMayExist`: rule 18 |
| `AccountState` | instance, name, password (secret), nameProblem?, passwordTooShort, terms?, failure?, busy, keyIsVoid | `nameProblem`: taken, againstTheRule. `failure`: connectionDropped, tooManyTries(seconds?), detailsRefused, otherInstance, failed(code), which was `refused`. `keyIsVoid`: a key was shown, then the instance refused |
| `Terms` | ticked, done | |
| `RecoveryKeyState` | instance, handle, groups (secrets), saved, busy, failure?, withTerms, held, refusal?, forget? | `failure` is the account's type. `held`: nothing, keys, unsure, unfinished, as the engine's `held()` said it; `mayExist` is worked out from it: unsure or unfinished. `refusal`: what was refused last. `forget`: the question, rule 18a |
| `FactorState` | instance, handle, passkeyPossible, busy, withTerms, forget? | `forget`: rule 18a |
| `AuthenticatorState` | instance, handle, setupKey (one secret; the view makes groups of four), digits (secret), problem?, busy, withTerms, replacesEarlier | `problem`: wrong, connectionDropped. `replacesEarlier`: an earlier setup key was shown |
| `BackupCodesState` | instance, handle, codes (secrets), saved, withTerms, replacesEarlier | |
| `JoinServerState` | invite (secret), instance, handle, problem?, busy | `problem`: expired, notAnInvite, notForAServer, notAccepted, signedOut, failed(code) |
| `StartState` (task 5) | also `unfinished?`: noAccount, unknown(instance, asking, forget?, isMade, failure: AccountFailure?); `inviteHost?`; `isRefused` from both | a warning under the welcome; actions `askAgain`, `forgetDevice`, `forgetSignUp`, `keepSignUp` (rule 18) |
| `SignInState` (task 5) | also `accountMayExist` and `accountIsMade`; `SignInProblem` also accountMayExist | rule 18 |
| `CodeState` (task 5) | also `unanswered?` (secret): the last code that was sent and got no answer | `mayHaveArrived` is worked out from it and the field, rule 21 |
| `AddDeviceState`, the key page (task 5) | also `mayHaveArrived`; `KeyProblem` also tooManyTries(seconds?) | rule 21. A sign-in that ran out is a state of its own without a key |
| `HomeState` | also `restored: Progress?`, `hasGaps`; rows can be `noServer(instance, handle)` | in place of `WelcomeState`: it is Home |

`instance` is a `Host` in every type of this family and in `HomeRows.noServer`, never a plain text. The types of signing in still hold a text.

Actions: Join {edit, connect, signIn, useAnotherInstance, back}; Account {editName, editPassword, create, signIn, readAppTerms, readInstanceRules, tickTerms, agree, back}; RecoveryKey {saveToFiles, print, tick, continue, startOver, forgetDevice, forgetSignUp, keepSignUp}; Factor {continue(factor), forgetDevice, forgetSignUp, keepSignUp}; Authenticator {openApp, copySetupKey, edit, verify, back}; BackupCodes {saveToFiles, copy, tick, openDilla}; JoinServer {edit, join, signIn, cancel}; Home also {joinServer, closeHistory}.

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
7. **What turns the button off.** Account: an empty field, a problem of a field, connectionDropped (the banner has "Try again") or tooManyTries with seconds. Every other failure leaves it on. RecoveryKey: the same failures, an open box, and `mayExist`. The sheet: every problem but `failed(code)`; with `signedOut` another button is there (rule 17). Key and codes: until the box is ticked. Code: under six digits, or connectionDropped. On Join a lost connection (`failed`) turns the button off as well, as the banner has "Try again". **The Go of the keyboard does what that button does there**, on both phones; with any other problem it does nothing.
8. **An edit takes away what is wrong with its own field only.** Both can be there at once. An edit also clears `failure`, **but not tooManyTries**: only the clock ends that wait. In the sheet it does not clear `signedOut`. While a field is wrong, or after a failure, "Already have an account? Sign in" is gone from Account.
9. **Back:** none from RecoveryKey, SecondFactor and Done, **so no swipe from the edge there either**. Back from Account leads to Join, from Code to SecondFactor, both by swipe too. Join without back shows the brand row in its place.
10. **Turned or ended:** a turned phone keeps everything, by the view-model. An app that was ended has kept nothing, also no name. Rule 18 says what the person meets then.
11. **Steps:** 6, or 7 with terms, which are step 2 then. Every later step counts one more on every page.
12. **Home without a server:** the header says "Dilla" and "{host} · @{name}" with a grey dot, and has no search. **History:** the card stands under the header while the list works. When all is there it says "Your history is restored."; the view-model takes it away after five seconds. With gaps a warning card stays until it is closed.
13. **The sheet over Home** opens without the keyboard, though the board draws the focus. While it asks, the button says "Joining…" with a spinner.
14. **Largest text, on its side, keyboard open:** the main button can be scrolled to on every page.

15. **The account is made by "I saved it", and not before** (ruled: the desktop's order). "Create account" makes only the keys on the phone; its button says "Making your keys" while busy.
    - Leaving before "I saved it" leaves no account, and no page may say that there is one. `continue` and `startOver` of the key ask the engine: **`busy` is set at the press, before `held()`**, and until the answer a second press of either is ignored. For `startOver` that is `RecoveryKeyState.startingOver()` (`startOverPressed` in the table): the banner stays, both buttons are off, and the button does not say "Creating account…".
    - Busy: the button says "Creating account…" with the spinner. The box stays ticked and is off, from then on also with a failure.
    - **Open in the engine:** `lost` is every answer that is not the instance's own word. A fault of the server, or a device that the instance refused twice after the account was made, is `lost` too, and the page then says "The connection dropped", which is not the reason. The engine is to tell them apart; until then these words stand.
    - connectionDropped: the banner stands under "Dilla never keeps this key…", "Try again" sends `continue`, the button is off. It means that nothing reached the instance. tooManyTries likewise, with the countdown, and it does not void the key either.
    - **mayExist** (7C, was `failure.unknown`; ruled in I3): apart from `failure`. An answer was lost, so the account may be there. In the same place as the other banners: "Dilla does not know yet whether your account was made. Keep your recovery key, and ask {host} again." with "Try again" (`continue`). With `held` = unfinished the account is there for certain, and the banner says "Your account was made, but it is not finished yet. Keep your recovery key, and try again." (`RecoveryKey:state=unfinished`). It ends only by the engine's proof, or by the person who forgets the sign-up. Key and tick stay, the main button is off. While it is asked again the banner stays without its button, and the main button has the spinner and still says "I saved it", with "checking with the server…" for VoiceOver. No page may say "no account was made" here.
    - With mayExist and any `failure`: the banner of the failure first and without a button, then the sentence above with the one "Try again". While a known number of seconds runs it has none. At 0 the failure goes and the sentence stays.
    - **One function decides it: `RecoveryKeyState.after(answer, held)`** in `JoinModel.kt`, and `asked()` is what `continue` does to the page before the engine is called (busy, no failure, the rest stays). **The table of all cases is `clients/phone-core/cases/after-key.json`, and the tests of both phones read it** (`everyAnswerLeadsWhereTheTableSays`). It lies outside of the Swift package: a test finds it from `#filePath`, up to `clients`.
    - **`held` alone decides about doubt**, asked again after EVERY answer (rule 15a). No page guesses it from a status or from the answer. What the engine could not say (`held()` failed) counts as in doubt.
      - Made: to the second factor.
      - **Nothing proves nothing by itself.** The engine says it where no keys are held, and also of an account that is finished. Which of the two it is only `resume()` can say.
      - Refused with `held` = keys, and no account known with keys or nothing (that is `Resumed::Fresh`): `keyIsVoid`. Refused with nothing: in doubt, and the page stays. With unsure: the page stays and the key too. That is so after a lost answer, then "name taken", then a `prove` that says no: the first request may still arrive.
      - Too many tries on the first try begins `mayExist` when `held` is unsure: the engine had sent the request, and was not let ask about it.
      - Lost with `held` = keys: nothing went out, so it is connectionDropped without doubt.
      - What was refused stays beside a later answer while the account is in doubt, and goes once it is known to be made.
    - `Refusal` is four words and no text: nameTaken, detailsRefused, inviteInvalid, noNewAccounts. **The phones make none from a status or a code:** the engine does it (`refusal` in `signup.rs`), so `Refusal.of` is gone. **Ruled on 29 December, in place of the earlier rule:** any other code of the instance is no refusal but failed(code). It stays on this page with "Try again" and "Start over", and no longer leads to Account. So are `asks`, `asking` and `RecoveryKey:state=checking`: the engine asks about a refused account inside of `submit`, and the page is just busy meanwhile: "Creating account…" the whole time, however long it takes (ruled 29 December).
    - **With mayExist and a refusal** the reason stands above the sentence, in an error banner without a button and without advice, as there is no field here and this account itself may have used the invite up: `a3.name_is_taken`; `a3.details_not_accepted`, "{instance} did not accept the username or the password."; `join.error.invalid`; `onboarding.closed.title`. A failure takes the place of the reason, and the reason comes back when the failure goes.
    - **otherInstance** (`RecoveryKey:state=otherinstance`): our own `a3.other_instance`, word for word the desktop's of alpha.51 (`onboarding.error.otherInstance`), which this branch does not have yet; with mayExist `a3.other_instance_forget`, which ends with "forget this device", the button that stands below it then; `a3.start_over` likewise. Once the branches meet, `a3.other_instance` and `a3.start_over` become the desktop's keys; the desktop has no word like `a3.other_instance_forget`, which stays ours. **failed(code)** (`RecoveryKey:state=phonefailed`), also a phone that is full or locked: `onboarding.error.other`, and with mayExist `settings.error.other`, as nobody knows then that the account could not be created. Without mayExist both leave "I saved it" on, which tries again. With it the main button is off as ever, and "Try again" is the one below the sentence.
    - **A code is shown only if it is on our own list**, `clients/phone-core/cases/codes.json` (a test compares it with `OWN_CODES` in `Codes.kt`). Any other is a text of a server, of any length: then "That didn’t work. Try again." (`privateResult.failed`). One helper does it for every page with a code (`didNotWork`): also joining a server, leaving one, and Notify.
    - **A way out from every failure:** with mayExist "Forget this device" below the sentence, also while it is asked again (rule 18a). Without it "Start over" (`startOver`) below the banner, which leads to Account with `keyIsVoid`. **At the press `held()` is asked again**, and `RecoveryKeyState.startOver(held)` decides: with keys they go without a question (`reset()`). With nothing `resume()` is called first (`asks`: the page waits, in doubt), and its answer goes through `after`. Else, also when the engine cannot say, it becomes the question of "Forget this device".
    - **Where `keyIsVoid` leads**, and what that page shows:

      | Refusal | Page | Shows |
      |---|---|---|
      | nameTaken | Account, `keyIsVoid` | `nameProblem` = taken |
      | detailsRefused | Account, `keyIsVoid` | `failure` = detailsRefused |
      | none (no account known, or "Start over") | Account, `keyIsVoid` | |
      | inviteInvalid | Join, `keyIsVoid` (`Join:state=void`) | `problem` = expired (A-5.2) |
      | noNewAccounts | Join, `keyIsVoid` | `problem` = noNewAccounts (A-6.1) |

    - `keyIsVoid`, on Account and on Join: a warning between the title's sentence and the first field, "No account was made. Throw away the recovery key you saved. You will get a new one."
15a. **How the engine is bound.** Read from `dilla-client/src/features/signup.rs` and `factors.rs` as of desktop alpha.51; nothing of it runs on a phone yet. One `Signup` for each instance, one call at a time, and `held()` after each.

    | Where | Call |
    |---|---|
    | "Create account" | `begin()`, which gives the key to show |
    | `continue` on the key, `held()` at the press = keys or unsure | `submit(invite, name, password)`, with what was typed before; it sends the same keys, so it never makes a second account |
    | `continue` on the key, `held()` = unfinished, nothing, or not to be read | `resume()`. After nothing a `submit` would be wrong: the account may be finished, its invite is used up by it, and "This invite is expired" would be a false no |
    | Start when the app opens, and `askAgain` | `resume()` |
    | `startOver`, `held()` = nothing | `resume()`, then `after` |
    | `keyIsVoid`, `startOver` with keys | `reset()`, before the page is left. If it fails: `after(failed(code), held)`, and the page stays |
    | "Forget" on the key and on Start, once a request on its way has ended | `held()`, then as `toForget` says: `start_over()`; with nothing `resume()`; where it cannot be read, nothing, and it has failed with that code |
    | "Forget" on the second factor | `sign_out_device()`, then `close_and_forget()` |

    | The engine says | Answer |
    |---|---|
    | `Ok(Submitted)`, `Resumed::Done` | made |
    | `UsernameTaken`, `DetailsRefused`, `InviteInvalid`, `Closed` | refused(nameTaken, detailsRefused, inviteInvalid, noNewAccounts) |
    | `Resumed::Fresh`, `Resumed::NotKnown` | noAccount |
    | `Stalled` | lost |
    | `Network` | notSent |
    | `RateLimited` | tooManyTries, its wait rounded up to whole seconds |
    | `OtherInstance` | otherInstance |
    | `Store`, `InUse`, `Keychain`, `Other` | failed(`code()`) |

    - **`submit` asks by itself** about the account after each refusal but a lost answer, before it returns. So a refusal is always a checked one, and `held()` after it says what came of it: keys is not made, unsure is not settled. `prove()` alone is no proof: it says only that the instance does not know this device now.
    - Which call a press becomes is in the table too: `press` (`Held?.toContinue()`, `Held?.toForget()`), and `forgetResumed` has where "Forget" leads after `resume()` (`whileForgetting`).
    - **`begin()` that failed** may have made the keys and not the note about them. So `held()` is asked after it as well: with keys or nothing Account says what failed, by the table above: without a connection it is connectionDropped, too many tries is tooManyTries, and only the rest is failed(code). "Create account" then tries again (keys: `reset()` before it). With unsure, unfinished, or not to be read the page is Start with `unfinished` = unknown, as "Create account" could only stall.
    - Two things to know, both of the engine and the desktop too: a `submit` whose reading of the invite fails for a moment forgets the server that the first request had kept, so the person can end up without it. And after a restart in doubt a phone can only ask again or forget, where the desktop also lets the person type name and password once more for the same keys.
    - What the engine takes for its own word: `E_RATE_LIMITED` with any status is too many tries; a 429 without the instance's own form is lost, as is every answer to the request for the account without a code of the instance.
    - **The app was ended while the key was shown**, before or in the middle of a request: the next start says what `held()` says then, before `resume()` is called, which throws keys away (`Held.atNextStart`, in the table under `nextStart`). Keys: noAccount. Unsure: unknown. Unfinished: unknown with `isMade` (`Start:state=unfinished`). Nothing: no `unfinished`, and `resume()` says whether there is an account to go on with.
    - **After `askAgain` on Start, which is `resume()`** (29 December): `Unfinished.unknown.asked()` at the press (`asking`, the failure goes), then `Unfinished.unknown.after(answer, held)`: to the second factor, or Start stays with noAccount or unknown. All cases are in the table under `askAgain`, each answer with all that can be held. **Whatever went wrong is said on Start as on the page of the key**, by the same banner with the words for an account that may exist, over "Dilla does not know yet …" (`Start:state=otherinstance`: "There is another Dilla instance at this address now. … forget this device."; "That did not work ({code}). Try again."). While the instance names a wait, the countdown stands there and "Try again" is gone (`Start:state=wait`); the view-model counts, and takes the failure away at 0. An answer that was lost says "The connection dropped" here (`failure` = connectionDropped), other than on the page of the key: without a connection `resume()` gives nothing else. Where `held()` cannot be read, an account that was made stays made (`before` in the table). The same holds on the page of the key, for `after` and for `startOver`. What the engine cannot tell apart today: a connection that was lost, a fault of the instance, and a device that it refused twice though the account was made; all of them say that the connection dropped.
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
    - `accountIsMade` on Join and on Sign-in, beside `accountMayExist`: `held()` said unfinished. Then both say "Your account was made, but it is not finished yet. …" as the key's page does, and not that nobody knows.
    - Join: a problem `accountMayExist` for an invite that was changed there: the same sentence at the field, no card, "Already have an account? Sign in" and "Use another instance" as on A-6.1. A link from outside to that instance opens Start with the invite filled in.
    - Sign-in: `accountMayExist` takes "Have an invite? Create an account" away. Signing in stays open. The name of the sign-up, accepted by the instance, is the answer "made" only if the account has the device or the keys of this sign-up, which the engine asks with the device's own key: then its second factor is next. If it has other keys, the sign-in goes on as any other, and the sign-up stays. With another name the problem `accountMayExist` comes once before the sign-in goes on: the unknown sentence in a warning banner without a button, "Continue" and the other ways stay on and go on; only "Have an invite? Create an account" is gone. The sign-up stays. State `SignIn:state=mayexist`.
18a. **The question whether to forget** is one sheet for three pages: `RecoveryKey:state=forget`, `SecondFactor:state=forget`, `Start:state=forget`. The sheet of K-4 with "Forget this sign-up?", its text, then "Keep" as the main button (`keepSignUp`, also for a pull down, a tap beside it and the way back), and below it "Forget" as a text button in the red of a danger (`forgetSignUp`). On Start "Forget this device" is off while an address or an invite is being checked: what comes of that would meet a sign-up that is gone.
    - Its text says whether the account may be there or was made (`a3.forget_made_sign_up_text`: always on the second factor, elsewhere with `held` = unfinished or `isMade`). No text may say that the recovery key brings it back: an account that owes its factor may not store a backup yet (`owedOK` in `internal/api/api.go`).
    - `forget`: asked, running, connectionDropped, keyKept, failed(code). **It can fail, and until it has worked nothing says that anything is forgotten:** the page is left only once `start_over()` has worked, `resume()` has found nothing, or the store of the account is gone.
    - **`held()` = nothing at the press of "Forget"** is not "forgotten": the request that was just ended may have finished the account, and `start_over()` would do nothing and say that all is well. So `resume()` is asked. No account, and still nothing held: to Start. No account with anything else held: the question stays. **Made: the question goes and the page goes on to the second factor**, where "Forget this device" signs the device out. An error: the question stays with it.
    - Running (`RecoveryKey:state=forgetting`): "Removing…" with a spinner in the place of "Forget", both buttons off, nothing closes the sheet. A request on its way is ended, and has ended, before the keys go; its answer is not shown, and `held()` is asked after it, as just said.
    - Failed (`RecoveryKey:state=forgetfailed`, `SecondFactor:state=forgetfailed`): the sentence over the buttons, "Keep" and "Try again". connectionDropped: `signin.error.network`. keyKept, from `Keychain`: `c3.key_was_not_deleted`. The rest: failed(code), `settings.error.other`.
    - **On the key and on Start `toForget` says which call it is**, `start_over()` or `resume()`. On the page of the second factor `start_over()` does nothing and answers that all is well: the account is finished for it, and would be there again at the next start. There it is what the desktop does: first the device is signed out at the instance (`sign_out_device`; it needs a connection, and a 401 counts as done), then the store is closed and deleted (`close_and_forget`). If the second fails: failed(`E_FORGET_STORE`), and "Try again" does both again.
    - It leads to Start without `unfinished`, and no word there or after it says that the account was not made. If the answer arrives while the question is only asked, the answer goes on as ever and the question goes with the page; "Forget" on a sheet that is leaving sends nothing.
    - The engine's `forget_device` deletes the key first. A store of keys that refuses is an error then (`ForgetError::Keychain`), and everything on the phone is as it was: being mended on the desktop for alpha.52. **On the second factor it is failed(`E_KEYCHAIN`) and not keyKept**, as the device is signed out by then and "nothing was removed" would be untrue; "Try again" does both again.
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
| RecoveryKey:state=dropped | ticked, connectionDropped, "Start over" below |
| RecoveryKey:state=unknown | ticked, `mayExist` |
| RecoveryKey:state=unknowndropped, :state=unknownwaiting | the same with connectionDropped, with tooManyTries(42) |
| RecoveryKey:state=refused | ticked, `held` = unsure, a name that is taken |
| RecoveryKey:state=otherinstance, :state=phonefailed | ticked, `held` = keys, otherInstance, failed("E_STORE") |
| RecoveryKey:state=unfinished | ticked, `held` = unfinished |
| RecoveryKey:state=forget, :state=forgetting, :state=forgetfailed | the question over `refused`: asked, running, keyKept |
| SecondFactor:state=forget, :state=forgetfailed | the question over SecondFactor: asked, connectionDropped |
| Code:state=again | no digits, `replacesEarlier` |
| Done:state=again | `replacesEarlier` |
| States-C-6:state=signedout | the sheet, `signedOut` |
| Start:state=noaccount, Start:state=unknown, Start:state=unfinished | Start with `unfinished`, the last with `isMade`; they are in this family's list |
| Start:state=forget | unknown and `forget` = asked: the question over the page |
| Start:state=unknowninvite | unknown, and the raid invite with its host: Connect is off |
| Join:state=unknown | with back, `accountMayExist` |
| Join:state=void | with back, `problem` = expired, `keyIsVoid` |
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

## Codes in other places (29 December)
- A file that failed goes by the one helper too: `didNotWork(code, unknown)` has a second text for a code that is not our own. In the tray that is the word "failed" alone. `Toasts` and `Attachments` of the iPhone go the same way before a page uses them.
- The codes that the boards invented are none of ours, so by that rule they would not be shown. The cast has real ones in their places, under the same names: `error` E_STORE, `otherError` E_NETWORK, `reportError` E_FORBIDDEN, `startError` E_UNAVAILABLE. The generator's test fails when the cast holds a code that is not in `codes.json`.
- `codes.json` has the engine's codes for files now (`E_ATTACHMENT_*`, `E_BLOB_*`, `E_BODY_TOO_LARGE`, `E_NOT_READY`, `E_TRAY_NOT_READY`).
- **A file that did not go: `uploadFailed(code, instance)`.** `E_ATTACHMENT_TOO_LARGE` becomes `UploadStep.tooLarge(nil)`, "Over 25 MB"; `E_TOO_LARGE`, from an instance with a lower limit, becomes `tooLarge(instance)`, "This file is larger than {instance} allows." Both offer only "Remove", as it can never go. Any other is `failed(code)` with "retry".
- `Start:state=madeinvite`: the account was made, and the invite in the field leads to its instance. Banner and field say the same sentence.
- The tests of the table also check that no row is missing: `forgetResumed` and `askAgain` have every answer with all that can be held, `asked` and `startOverPressed` a fixed list.
