# What the iPhone builds for task 7 (join by an invite, create an account), after Android's part A

Read `2026-12-25-phone-screens-iphone-after-task-6.md` first: all of its rules hold here (printing, others' text, one press, back). This file adds what is new. Nothing here was run on a Mac.

## Shared data that changed
- `dcdac69db`: nine more words, only added. `join.joining`, `join.error.{notCommunity,forbidden,malformed,other}`, `onboarding.error.{usernameRule,rateLimited,other}`, `a4.new_server_in_the_desktop_app`.
- `0a758f7d4`: the list says "Rota Bot, bot, 20:00 · …" for a bot's message. The tag stands after the name in the head.
- `f38473f1d` and `cdf04ff47`, after the review: ten more words. From the desktop `onboarding.keys.preparing` ("Making your keys"), `onboarding.keys.submitting` ("Creating account…"), `onboarding.error.detailsRefused`, `onboarding.error.rateLimitedNoWait`. Our own `c4.sign_in` ("Sign in"), `a3.no_account_was_made` (Account), `a3.no_account_start_over` (Start), `a3.account_is_unknown`, `a3.earlier_entry_is_over` (name and instance), `a3.earlier_codes_are_over`.
- `06ecff29d`: the list has nine more ids, which no board draws (see "Pages"), and all of the family has the contrast look.
- `phone-shots-list.mjs --same` compares whole pages now: two long pages may begin alike.
- Of this family only `RecoveryKey` has a reading order in the list. The order of the others is under "Reading order" here.

## Types (the brief's, changed where it says so)
| Type | Holds | Different from the brief |
|---|---|---|
| `JoinState` | invite (secret), host?, known, problem?, busy, leadsBack, withTerms | `Host` is a type of its own; `leadsBack` false when a link from outside opened the app here; `withTerms` makes it 7 steps |
| `InviteProblem` | expired, notAnInvite, noNewAccounts, failed | the two that need an account are in the sheet's own type |
| `AccountState` | instance, name, password (secret), nameProblem?, passwordTooShort, terms?, failure?, busy, keyIsVoid | `nameProblem`: taken, againstTheRule. `failure`: connectionDropped, tooManyTries(seconds?), unknown (only at the key), detailsRefused, refused(code). `keyIsVoid`: a key was shown, then the instance refused |
| `Terms` | ticked, done | |
| `RecoveryKeyState` | instance, handle, groups (secrets), saved, busy, failure?, withTerms | `failure` is the account's type |
| `FactorState` | instance, handle, passkeyPossible, busy, withTerms | |
| `AuthenticatorState` | instance, handle, setupKey (one secret; the view makes groups of four), digits (secret), problem?, busy, withTerms, replacesEarlier | `problem`: wrong, connectionDropped. `replacesEarlier`: an earlier setup key was shown |
| `BackupCodesState` | instance, handle, codes (secrets), saved, withTerms, replacesEarlier | |
| `JoinServerState` | invite (secret), instance, handle, problem?, busy | `problem`: expired, notAnInvite, notForAServer, notAccepted, signedOut, failed(code) |
| `StartState` (task 5) | also `unfinished?`: noAccount, unknown(instance, asking) | a warning under the welcome; action `askAgain` |
| `HomeState` | also `restored: Progress?`, `hasGaps`; rows can be `noServer(instance, handle)` | in place of `WelcomeState`: it is Home |

`instance` is a `Host` in every type of this family and in `HomeRows.noServer`, never a plain text. The types of signing in still hold a text.

Actions: Join {edit, connect, signIn, useAnotherInstance, back}; Account {editName, editPassword, create, signIn, readAppTerms, readInstanceRules, tickTerms, agree, back}; RecoveryKey {saveToFiles, print, tick, continue}; Factor {continue(factor), forgetDevice}; Authenticator {openApp, copySetupKey, edit, verify, back}; BackupCodes {saveToFiles, copy, tick, openDilla}; JoinServer {edit, join, signIn, cancel}; Home also {joinServer, closeHistory}.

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
    - connectionDropped: the banner stands under "Dilla never keeps this key…", "Try again" sends `continue`, the button is off. It means that nothing reached the instance. tooManyTries likewise, with the countdown, and **it does not void the key**: the one refusal that keeps it.
    - unknown: it was sent and the answer was lost, so the account may be there. In the same place: "Dilla does not know yet whether your account was made. Keep your recovery key, and ask {host} again." with "Try again" (`continue`). Key and tick stay. While it is asked again the banner stays without its button, and the main button has the spinner and still says "I saved it", with "checking with the server…" for VoiceOver. No page may say "no account was made" here. Finding out, and keeping the keys until then, is **the client's open work** (spec, M2), not something that works already.
    - Every other clear refusal made no account and voids the key. Name taken, details refused and other codes lead back to Account with `keyIsVoid`; an invite that is no longer good leads back to Join with its problem. Join has no word yet that the saved key is void: a known gap, do not add one alone.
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
| RecoveryKey, asked, answer unknown | Start with `unfinished` = unknown, the sentence of rule 15 and "Try again" (`askAgain`, gone while `asking`). Once the instance has answered: SecondFactor, or noAccount as above. The client's open work |
| SecondFactor, Code | SecondFactor. Code then has a new setup key and `replacesEarlier`: a warning above the card, "If you already added {name}@{instance} to your authenticator app, delete that entry. It no longer works. Add this one." The instance there is its name without a port, as in the entry itself |
| Done, not ticked | First the page that asks for the second factor (M-4.3, family "you", not built yet), as the server wants it before it makes codes. Then Done with new codes and `replacesEarlier`: "The backup codes you saved before for this account no longer work. Save these." |

19. **The passkey's text** on the iPhone is the board's (Face ID, Touch ID). Android's differs (`a3_step_4.your_fingerprint_your_face_or`), so do not take it from there.
20. **Names in our sentences** (`onboarding.closed.title`, "Rules of…", "You join as…", details refused, "Sign in to…") are isolated, as in task 6.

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
| RecoveryKey:state=unknown | ticked, unknown |
| Code:state=again | no digits, `replacesEarlier` |
| Done:state=again | `replacesEarlier` |
| States-C-6:state=signedout | the sheet, `signedOut` |
| Start:state=noaccount, Start:state=unknown | Start with `unfinished`; they are in this family's list |

## Reading order
As Android's screens give it, taken from their tree in the tests; "/" stands between two stops, a comma between the parts of one. `RecoveryKey` is in the shared list. On the iPhone the banner's text and its button are two stops as well.

- **A-5.1:** Back / chat.midgard.example / New account · step 2 of 7 / Agree to the terms / You agree to them once, before you can post. / Dilla’s terms, for the app / Read, Dilla’s terms / Rules of chat.midgard.example, set by the people who run it / Read, Rules of chat.midgard.example / I agree to both / Continue
- **A-5.2:** Back / chat.midgard.example / New account · step 1 of 6 / Join with an invite / Paste the link someone sent you. / Invite link, https://chat.midgard.example/i/k7f2-raid / This invite is expired, used up or unknown. Ask for a new one. / Connect / Already have an account? Sign in
- **A-5.3:** Back / chat.midgard.example / New account · step 2 of 6 / Create your account / Pick a username and a password. Your username is how people mention you. / Username, ada / That username is taken. Try another. / Password / Use at least 12 characters. / Create account
- **A-6.1:** Back / chat.midgard.example / New account · step 1 of 6 / Join with an invite / You opened an invite. Check the address before you go on. / Invite link, https://chat.midgard.example/i/k7f2-raid / chat.midgard.example is not taking new accounts, Ask the person who invited you, or the host. / Already have an account? Sign in / Use another instance
- **A-6.2:** Back / chat.midgard.example · @ada / New account · step 5 of 6 / Enter your code / Six digits from your authenticator app. / Six-digit code, 481204, 6 of 6 digits / The connection dropped. Check it and try again. / Try again / Nothing is lost. Your name, password and recovery key are kept for this sign-up. / Verify
- **A-7.1:** Dilla. Switch server / chat.midgard.example · @ada / You are not in a server yet / Join one with an invite someone sent you. / Join a server / A new server is made in the desktop app. / Home / Messages / Activity / You
- **A-7.2:** Midgard Crew. Switch server. 2 mentions in other servers / 4 online · 3 in voice / Search / Restoring your history, 3 of 10 / History restored / Lounge, voice channel, 3 in voice / general, channel · 3 new / Mira: packing list: rope, torches, snacks for Björn / Raids, expanded / loot, channel · 1 mention / Lin: @Ada which chest was it? / screenshots-and-clips-from-saturday, channel / Harbour, voice channel, 0 in voice / Home / Messages · 2 new / Activity · 3 new / You
- **Account:** Back / chat.midgard.example / New account · step 2 of 6 / Create your account / Pick a username and a password. Your username is how people mention you. / Username, ada / Password / At least 12 characters. Your phone can suggest and save one. / Create account / Already have an account? Sign in
- **Account:state=void:** Back / chat.midgard.example / New account · step 2 of 6 / Create your account / Pick a username and a password. Your username is how people mention you. / No account was made. Throw away the recovery key you saved. You will get a new one. / Username, ada / That username is taken. Try another. / Password / At least 12 characters. Your phone can suggest and save one. / Create account
- **C-6.1:** Join a server / A server invite, as a code or a link., https://chat.midgard.example/i/v4n4-heim / You join as @ada on chat.midgard.example. / Join / Cancel
- **C-6.2:** Join a server / A server invite, as a code or a link., https://chat.midgard.example/i/v4n4-heim / This invite is expired, used up or unknown. / You join as @ada on chat.midgard.example. / Join / Cancel
- **Code:** Back / chat.midgard.example · @ada / New account · step 5 of 6 / Enter your code / Add Dilla to your authenticator app, then come back and type the six digits it shows. / Open authenticator app / Or add it by hand. Setup key / DILL AFIX TURE TOTP KEYF ORDO CSHO TSAA / Copy / Six digits. The app shows a new one every 30 seconds. / Six-digit code, 481204, 6 of 6 digits / This step waits for you. Leaving to fetch the code loses nothing. / Verify
- **Code:state=again:** Back / chat.midgard.example · @ada / New account · step 5 of 6 / Enter your code / Add Dilla to your authenticator app, then come back and type the six digits it shows. / If you already added ada@chat.midgard.example to your authenticator app, delete that entry. It no longer works. Add this one. / Open authenticator app / Or add it by hand. Setup key / DILL AFIX TURE TOTP KEYF ORDO CSHO TSAA / Copy / Six digits. The app shows a new one every 30 seconds. / Six-digit code, 0 of 6 digits / This step waits for you. Leaving to fetch the code loses nothing. / Verify
- **Done:** chat.midgard.example · @ada / New account · step 6 of 6 / You’re in / Your account is ready. / Each backup code signs you in once if you lose your second factor. Keep them with your recovery key. / (ten codes, a stop each) / Save to Files / Copy / I saved my backup codes somewhere safe / Open Dilla
- **Done:state=again:** chat.midgard.example · @ada / New account · step 6 of 6 / You’re in / Your account is ready. / The backup codes you saved before for this account no longer work. Save these. / Each backup code signs you in once if you lose your second factor. Keep them with your recovery key. / (ten codes, a stop each) / Save to Files / Copy / I saved my backup codes somewhere safe / Open Dilla
- **Join:** Dilla / New account · step 1 of 6 / Join with an invite / You opened an invite. Check the address before you go on. / Invite link, https://chat.midgard.example/i/k7f2-raid / New instance / Connect to chat.midgard.example? / Only continue if you recognize this address. Your account and conversations stay with that instance. / Connect / Already have an account? Sign in
- **RecoveryKey:state=dropped:** chat.midgard.example · @ada / New account · step 3 of 6 / Save your recovery key / Shown once. You need it to add another device. / Read the recovery key aloud / (13 groups, a stop each) / Save to Files / Print / Dilla never keeps this key and cannot show it again. A password manager or a sheet of paper is a good place for it. / The connection dropped. Check it and try again. / Try again / I saved my recovery key somewhere safe / I saved it
- **RecoveryKey:state=unknown:** chat.midgard.example · @ada / New account · step 3 of 6 / Save your recovery key / Shown once. You need it to add another device. / Read the recovery key aloud / (13 groups, a stop each) / Save to Files / Print / Dilla never keeps this key and cannot show it again. A password manager or a sheet of paper is a good place for it. / Dilla does not know yet whether your account was made. Keep your recovery key, and ask chat.midgard.example again. / Try again / I saved my recovery key somewhere safe / I saved it
- **RecoveryKey:state=making:** chat.midgard.example · @ada / New account · step 3 of 6 / Save your recovery key / Shown once. You need it to add another device. / Read the recovery key aloud / (13 groups, a stop each) / Save to Files / Print / Dilla never keeps this key and cannot show it again. A password manager or a sheet of paper is a good place for it. / I saved my recovery key somewhere safe / Creating account…
- **SecondFactor:** chat.midgard.example · @ada / New account · step 4 of 6 / Add a second factor / Required for signing in on a new device. / Authenticator app, A six-digit code that changes every 30 seconds. / Passkey, Your fingerprint, your face or a security key. Opens chat.midgard.example in a sign-in sheet, then brings you back here. / Continue / Forget this device
- **Start:state=noaccount:** Dilla / Your people., Your instance. / Your account was not made. Throw away the recovery key you saved, and open your invite again to start over. / Connect to the Dilla address your community uses. Your account and conversations stay with that instance. / Invite link, https://… / Paste / The quickest way in. Tap the link someone sent you, or paste it here. / or / Instance address, chat.midgard.example / Your instances / An instance you connect to will appear here. / Connect
- **Start:state=unknown:** Dilla / Your people., Your instance. / Dilla does not know yet whether your account was made. Keep your recovery key, and ask chat.midgard.example again. / Try again / Connect to the Dilla address your community uses. Your account and conversations stay with that instance. / Invite link, https://… / Paste / The quickest way in. Tap the link someone sent you, or paste it here. / or / Instance address, chat.midgard.example / Your instances / An instance you connect to will appear here. / Connect
- **States-C-6:state=signedout:** Join a server / A server invite, as a code or a link., https://chat.midgard.example/i/v4n4-heim / Sign in to chat.midgard.example to use this invite. / Sign in / Cancel

"History restored" in A-7.2 is the bar, read with its per cent. "Read the recovery key aloud" is there only with VoiceOver on.

Walk 1: Join, Account (empty at first), RecoveryKey, SecondFactor, Code or straight to Done with a passkey, Done, Home (`Main`).

## Also with Task 7, from the re-check of 5B and 6B

- The recovery key page and the backup codes page use `.secret()`, as the code page does.
- Waiting files are one sideways row, a list from text size 1.5, on both phones. The list gets a greatest height and scrolls inside when the chat page is built.
- `Sideways` marks only a row that the sweep really moves to its end; a tile wider than the phone still fails.
- A listed page of a family that is not begun says so in the test, instead of nothing.
