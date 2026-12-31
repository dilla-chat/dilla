# Flow 10: second factor (v0.1.0-web3.6)

Every human account on an instance has a second factor, and the server enforces it. This flow covers choosing and setting one up (at sign-up, on a new browser, or forced for an account that has none), signing in with a passkey or a backup code, and managing the factors in Settings. The factor guards signing in on a new browser. It does not guard messages, and no copy says it does. Backup codes are not the recovery key. Related: `01-onboarding.md` (step 5 of 6), `03-sign-in.md` (step 3), `09-roles-and-private-channels.md` (`roles.assign.error.twoFactor`).

## States

| State | What shows | Copy keys |
|---|---|---|
| 1. Choose, for sign-up | Step 4 of 6 of onboarding (wave B task 3b; its code step is step 5 and the backup codes are on the done step, 6), in `OnboardingFrame`. `ChoiceCards` with the authenticator app and the passkey, and `Button` Continue. | `factor.choose.title`, `factor.choose.body`, `factor.choose.label`, `factor.choose.app`, `factor.choose.appHint`, `factor.choose.passkey`, `factor.choose.passkeyHint`, `factor.choose.next` |
| 2. Choose, when forced | The same screen, mounted by App for an account that owes a factor. It adds the required paragraph. There is no skip and no cancel control. The one way out is the ghost button `devices.forget` under the frame (all three set-up views have it): it opens a confirm (`devices.forgetTitle`, `devices.forgetBody`, `devices.confirmForget`, `devices.working`, `signin.cancel`) that sends `forgetBrowser` and nothing else. It clears this browser; it never marks the factor as set and never reaches the shell. | `factor.choose.required`, `devices.forget`, `devices.forgetTitle`, `devices.forgetBody`, `devices.confirmForget`, `devices.working` |
| 3. Passkey unusable | The passkey card is disabled and shows its reason. The app card stays selectable. | `factor.choose.passkeyOff` |
| 4. No-password account | Only the passkey card, preselected, with its reason. | `factor.choose.noPassword` |
| 5. TOTP loading | The app step while the setup key is made. | `factor.totp.loading` |
| 6. TOTP shown | The QR code and the setup key beside each other, a Copy button for the key (copied: a polite announcement), a code field, `Button` Back and Continue. | `factor.totp.title`, `factor.totp.body`, `factor.totp.qr`, `factor.totp.key`, `factor.totp.copyKey`, `factor.totp.keyCopied`, `factor.totp.code`, `factor.totp.codeHint`, `factor.totp.submit`, `factor.back` |
| 7. TOTP checking | The Continue button is busy while the code is checked. | `factor.totp.working` |
| 8. Wrong or malformed code | A field error on the code field, focus on the field. A refused code, a code that is not six digits, or an empty field. A dropped connection or any other refusal shows a banner. | `factor.error.code`, `factor.error.codeFormat`, `factor.error.required`, `factor.error.network`, `factor.error.other` |
| 9. Passkey naming | A name field with its hint and a default name, `Button` Back and Add passkey. | `factor.passkey.title`, `factor.passkey.body`, `factor.passkey.name`, `factor.passkey.nameHint`, `factor.passkey.defaultName`, `factor.passkey.submit`, `factor.error.nameLong` |
| 10. Passkey waiting | Add passkey is busy while the browser asks for the passkey. | `factor.passkey.working` |
| 11. Passkey cancelled, wrong address, exists, refused | A banner with the matching text. Focus goes back to the button that started the ceremony. A dropped connection or any other refusal shows `factor.error.network` or `factor.error.other`. | `factor.error.cancelled`, `factor.error.wrongAddress`, `factor.error.exists`, `factor.error.refused`, `factor.error.network`, `factor.error.other`, `factor.error.desktopUnsupported`, `factor.error.rateLimited` |
| 12. Backup codes | An ordered list of codes (a real `<ol>`) with Print and Copy. The checkbox is unticked and Continue is disabled with its hint. Ticked: Continue is enabled. Copied: a polite announcement. | `factor.codes.title`, `factor.codes.body`, `factor.codes.notKey`, `factor.codes.label`, `factor.codes.print`, `factor.codes.copy`, `factor.codes.copied`, `factor.codes.ack`, `factor.codes.ackHint`, `factor.codes.next` |
| 13. Forced done | The last step of the forced set-up, after the backup codes. The announcement is spoken when the factor is in place. | `factor.done.title`, `factor.done.totp`, `factor.done.passkey`, `factor.done.next`, `factor.added` |
| 14. Sign-in with a passkey | The username field's autofill offers passkeys (WebAuthn conditional mediation, wave B task 3 fix round 1; in a browser without it, the button `factorSignin.usePasskey`), or a passkey screen after the password. The browser asks for the passkey on Use passkey. A failure and an unknown passkey are banners. | `factorSignin.passkey.title`, `factorSignin.passkey.body`, `factorSignin.passkey.submit`, `factorSignin.passkey.working`, `factorSignin.passkey.failed`, `factorSignin.passkey.unknown`, `factorSignin.passkey.unusable`, `factorSignin.passkey.unsupported`, `factorSignin.passkey.rateLimited` |
| 14a. Desktop identity provider | When the instance offers OIDC, the desktop login opens a short-lived system-browser ceremony. Return to the same factor or recovery-key steps; cancelling leaves sign-in unchanged. | `factorSignin.oidc.submit`, `factorSignin.oidc.working`, `factorSignin.oidc.unsupported` |
| 15. Sign-in needs a code after a passkey | The passkey did not check the person, so step 3 turns into the code form with a note above it. | `factorSignin.passkey.needsCode` |
| 16. Backup-code sign-in, a failure, codes left | A link under the code boxes (wave B task 3: "Use a backup code", beside "Use a passkey" for an account that just used one) leads to a backup-code field. A refused code is a banner. After signing in with a backup code the shell says how many remain. | `factorSignin.useBackup`, `factorSignin.code.usePasskey`, `factorSignin.backup.title`, `factorSignin.backup.body`, `factorSignin.backup.label`, `factorSignin.backup.failed`, `factorSignin.backup.format`, `factorSignin.left.one`, `factorSignin.left.other` |
| 16b. A new password at the sign-in | Only when the host reset the password (`dillad admin user reset-password`): the instance gives no session before a new one is chosen. The app finds out when it sends the recovery key, so the page comes after the key step, which stays the step that is counted, and the key is not asked for again. Two password fields with the rules of Change password, Save and go on, and Back to the login. The one-time password again is refused at the field. A login that ran out goes back to the start and says which password to try. | `factorSignin.newPassword.title`, `factor.password.newBody`, `settings.password.new`, `settings.password.newHint`, `settings.password.confirm`, `settings.password.error.short`, `settings.password.error.mismatch`, `factor.password.same`, `factorSignin.newPassword.submit`, `factorSignin.newPassword.over` |
| 17. Settings loading and error | Settings → Sign-in while the factors load, then on a failed load a message and a Try again button. | `factorSettings.loading`, `factorSettings.error.load`, `factorSettings.retry` |
| 18. Settings with the app only | `SettingsFrame` section with grouped `FactorRow`s: password, authenticator app, passkeys (none), backup codes. Remove is disabled while it is the only factor, with the reason beside it. (Task 11: no closing paragraph; the prototype's copy.) | `factorSettings.nav`, `factorSettings.title`, `factorSettings.body`, `factorSettings.password`, `factorSettings.password.changed`, `factorSettings.password.none`, `factorSettings.totp`, `factorSettings.totp.on`, `factorSettings.totp.off`, `factorSettings.totp.add`, `factorSettings.totp.remove`, `factorSettings.totp.removeLabel`, `factorSettings.only`, `factorSettings.codes`, `factorSettings.codes.one`, `factorSettings.codes.other`, `factorSettings.codes.none`, `factorSettings.codes.make` |
| 19. Settings with the app and passkeys | The passkeys are one group under a `factorSettings.passkeys` heading: one row per passkey, "Passkey" over its name (Task 11), each with its own remove button, then add passkey after the rows. The group sits between the app and the backup codes. | `factorSettings.passkeys`, `factorSettings.passkeys.none`, `factorSettings.passkey`, `factorSettings.passkeys.add`, `factorSettings.passkeys.remove`, `factorSettings.passkeys.removeLabel` |
| 20. Step-up | A dialog before any change, a changed password too. It never asks for the password (server 0.7.0 refuses it with `E_STEP_UP_FACTOR`). It opens on Use passkey when the account has a passkey, else on a code field (an authenticator code or a backup code); one text button goes from one to the other, and the way to a passkey is there only for an account that has one. Under the code field one line says whom to ask when neither is at hand. The keyboard is on Use passkey or in the code field when it opens, after each switch and after a refusal. Failed: the proof did not work, and the field is emptied. Expired: the step-up token ran out. Too many: the attempts are throttled. | `factorSettings.stepUp.title`, `factorSettings.stepUp.passkeyBody`, `factorSettings.stepUp.usePasskey`, `factorSettings.stepUp.usePasskeyInstead`, `factorSettings.stepUp.codeBody`, `factorSettings.stepUp.code`, `factorSettings.stepUp.useCode`, `factorSettings.stepUp.neither`, `factorSettings.stepUp.confirm`, `factorSettings.stepUp.working`, `factorSettings.stepUp.codeFailed`, `factorSettings.stepUp.passkeyFailed`, `factorSettings.stepUp.expired`, `factor.error.tooMany`, `factorSettings.stepUp.passkeyUnsupported` |
| 20b. The password before a first factor | Only when the server refuses the begin or the finish with `E_STEP_UP` and the account still owes its factor (a server after 0.7.0). The set-up page, forced or in a sign-up, shows the password field and why, then goes on with what the person had chosen. A wrong password is said and asked for again; a line under the field says whom to ask who forgot it; Back returns to the choice. For a one-time password that the host made (`E_NEW_PASSWORD`) two fields for a new one take the field's place, and both go together. | `factorSettings.stepUp.title`, `factor.password.body`, `factor.password.forgot`, `factorSettings.stepUp.password`, `factorSettings.stepUp.confirm`, `factorSettings.stepUp.working`, `factorSettings.stepUp.failed` |
| 21. Remove and make-codes confirms and results | A confirm dialog per action, opening on Cancel. Both step up first, then confirm; the confirm makes the change with no second press. A removal says what it costs. Results are polite announcements. A refusal because it is the only factor, or because the factors changed on another device, is shown in the dialog. | `factorSettings.removeTitle.totp`, `factorSettings.removeTitle.passkey`, `factorSettings.removeBody`, `factorSettings.removeConfirm`, `factorSettings.removeBusy`, `factorSettings.cancel`, `factorSettings.removed.totp`, `factorSettings.removed.passkey`, `factorSettings.codesMade`, `factorSettings.codes.makeTitle`, `factorSettings.codes.makeBody`, `factorSettings.codes.makeConfirm`, `factorSettings.error.only`, `factorSettings.error.changed`, `factorSettings.error.other` |
| 22. Assigning a moderator role to an account without a factor | A cross-reference row. `E_TARGET_NO_FACTOR` shows the role dialog's refusal; the key lives in flow 09. | `roles.assign.error.twoFactor` |
| 23. Recent changes | The last group of Settings → Sign-in, only when the instance lists a change of the last 90 days: one row each, newest first, with what, when and which device ("this device", its name, "another device" for one that the list does not name, "a device that is gone" for one signed out, "the host"). A change that nobody answered on this device has its own Not me and It was me (OK for one that this device made); after Not me the row says so and keeps only It was me, until what it calls for was done on this device: the unknown passkey removed, the password changed, and so on. No button answers for several at once. The last row says what to do about a change that is not one's own, with a button to Devices & sync. | `factorSettings.changes`, `factorSettings.change.row.*`, `factorSettings.change.by`, `factorSettings.change.by.*`, `factorSettings.change.notMe`, `factorSettings.change.wasMe`, `factorSettings.change.ok`, `factorSettings.changes.notYou`, `factorSettings.changes.note`, `factorSettings.changes.devices` |
| 24. A changed sign-in, over the conversation | A banner on every page of the shell, after the warnings of the account's keys, until it is answered on this device. It names the weightiest change that this device did not make and counts the others: the host's reset of the factors or the password, then an added factor, a changed password, a kind the app does not know, a removed factor, new backup codes; the newest within one weight. One change: Not me, the bordered button, opens state 23, and once that shows the banner is gone here while the row stays marked; It was me, the quiet one, answers it here. Several: only See the changes, which opens state 23, so that no press answers for a change that the banner does not name. The other devices go on in each case. Somebody with more than one instance reads which account it is. When this device made every one of them, the words are calm, the button is OK, and it waits for the next connect. The end of a sign-up is not told. A passkey's name is one line of at most 64 bytes in quotation marks it cannot close. | `factorSettings.change.one`, `factorSettings.change.andOne`, `factorSettings.change.andMore`, `factorSettings.change.*`, `factorSettings.change.own.*`, `factorSettings.change.notMe`, `factorSettings.change.wasMe`, `factorSettings.change.ok`, `factorSettings.change.seeAll`, `factorSettings.change.account`, `factorSettings.change.accountOn`, `factorSettings.change.here`, `factorSettings.change.hereOn` |

## 1280×800

The factor steps sit in `OnboardingFrame`, centred in the column the other onboarding steps use. The QR code is 192 px, beside the setup key and its Copy button. The backup codes are in at most two columns, two only when each column holds one whole code on one line (otherwise one). Settings → Sign-in is a section of `SettingsRow`s in one card: password, authenticator app, each passkey, the passkeys' add row, backup codes; each row's action is its button at the right. Dialogs are centred.

## 360×740

The QR code is above the setup key at 160 px. The backup codes are in one column. The ChoiceCards stack. The `FactorRow` actions wrap under the row text. Dialogs are full width. Nothing scrolls sideways at 200 % zoom, and every target is at least 24 px.

## Keyboard map

| Key | Where | Effect |
|---|---|---|
| Arrow keys | ChoiceCards | Move and select the card, wrapping at the ends. Tab leaves the group. |
| Enter | Each step's form | Submits the step. |
| Enter or Space | Copy, Print | Activates the button. |
| Space | The codes checkbox | Toggles it. |
| Enter | Step-up dialog | Confirms. |
| Escape | Step-up dialog, confirm dialogs | Cancels and closes only that dialog, never the Settings frame under it. |

## Focus rules

- Each step focuses its heading when it appears. A field error focuses the field.
- After a cancelled or refused WebAuthn ceremony, focus goes to the button that started it.
- Dialogs open on their first field, else Cancel, never the destructive button. They close to the row button that opened them.
- After a removal, focus goes to that group's add button.
- `devices.forget` on a set-up view: Cancel, Escape or the close button return focus to it; the confirm opens on Cancel; a refused wipe shows `factor.error.other` in the dialog and focus goes to Cancel.
- A refused `factorSetupDone` (state 13) is read by status and code: 429 is `factor.error.tooMany`, a dropped connection `factor.error.network`, anything else `factor.error.other` with the code. It is a `role="alert"` banner above the frame; focus stays on the button that was pressed.
- `E_FACTOR_REQUIRED` (the account still owes a factor: the worker's fresh read found none, as after an operator reset) shows no banner: the set-up goes back to the choice, whose own copy says a factor is owed, and the title takes focus.
- The set-up skips to its end unasked (a reload after the factor was confirmed) only when the `factors` slice says the account owes nothing; a slice that still says owed shows the choice.

## Announcements

Polite, through the screen's `useAnnouncer` (it queues, so two in a row are both spoken): `factor.added`, `factor.totp.keyCopied`, `factor.codes.copied`, `factorSettings.removed.totp`, `factorSettings.removed.passkey` and `factorSettings.codesMade`. Errors are `role=alert`.

## Copy

- `factor.choose.title='Add a second factor'`
- `factor.choose.body='Every account on {instance} needs a second factor. Signing in on a new browser then takes your password and a code from an authenticator app, or a passkey on its own.'`
- `factor.choose.bodySignup='Required for signing in on a new browser.'` (wave B task 3b: the sign-up's step 4, the prototype's subtitle)
- `factor.choose.required='Your account needs a second factor before you can continue. {instance} asks every account for one.'`
- `factor.choose.label='Second factor'`
- `factor.choose.app='Authenticator app'`
- `factor.choose.appHint='A six-digit code that changes every 30 s'`
- `factor.choose.passkey='Passkey'`
- `factor.choose.passkeyHint='Touch ID, Windows Hello or a security key'`
- `factor.choose.passkeyOff='Passkeys cannot be used here. Use an authenticator app.'`
- `factor.choose.noPassword='Your account has no password, so its second factor is a passkey.'`
- `factor.choose.next='Continue'`
- `factor.totp.title='Set up your authenticator app'`
- `factor.totp.titleSignup='Enter your code'` (wave B task 3b: the sign-up's step 5, the prototype's title; the QR code, the setup key and the hint stay)
- `factor.totp.body='In the app, add an account and scan this code. If you cannot scan it, type the setup key instead.'`
- `factor.totp.qr='QR code to add {username} on {instance} to an authenticator app'`
- `factor.totp.key='Setup key'`
- `factor.totp.copyKey='Copy'`
- `factor.totp.keyCopied='Setup key copied.'`
- `factor.totp.code='Code from the app'`
- `factor.totp.codeHint='Six digits. The app shows a new one every 30 seconds.'`
- `factor.totp.loading='Making a setup key…'`
- `factor.totp.submit='Continue'`
- `factor.totp.verify='Verify'` (wave B task 3b: the sign-up's code step, the prototype's button)
- `factor.totp.working='Checking…'`
- `factor.passkey.title='Add a passkey'`
- `factor.passkey.body='Your browser asks where to keep the passkey: on this computer, your phone or a security key. Keep it on this computer only if no one else uses it.'`
- `factor.passkey.name='Passkey name'`
- `factor.passkey.nameHint='So you can tell your passkeys apart later. Up to 64 characters.'`
- `factor.passkey.defaultName='Passkey {n}'`
- `factor.passkey.submit='Add passkey'`
- `factor.passkey.working='Waiting for your passkey…'`
- `factor.back='Back'`
- `factor.codes.title='Your backup codes'`
- `factor.codes.body='If you lose your phone or your passkey, each of these codes signs you in once in its place. Keep them with your recovery key, away from this computer.'`
- `factor.codes.notKey='Backup codes are not your recovery key. You still need the recovery key to add a browser.'`
- `factor.codes.label='Backup codes'`
- `factor.codes.print='Print'`
- `factor.codes.copy='Copy'`
- `factor.codes.copied='Backup codes copied.'`
- `factor.codes.ack='I have written down or printed my backup codes'`
- `factor.codes.ackHint='Tick the box to continue.'`
- `factor.codes.next='Continue'`
- `factor.done.title='Second factor added'`
- `factor.done.totp='Signing in on a new browser now takes your password and a code from your authenticator app.'`
- `factor.done.passkey='You can now sign in on a new browser with this passkey.'`
- `factor.done.next='Open dilla'`
- `factor.added='Second factor added.'`
- `factor.error.required='Fill in this field.'`
- `factor.error.codeFormat='A code has six digits.'`
- `factor.error.code='That code did not match. Type the code the app shows now, and check that your phone sets its clock automatically.'`
- `factor.error.cancelled='No passkey was added. Try again, or use an authenticator app.'`
- `factor.error.wrongAddress='Passkeys do not work at this address of {instance}. Use an authenticator app, and tell the operator.'`
- `factor.error.exists='This passkey is already on your account.'`
- `factor.error.refused='{instance} did not accept the passkey. Try again, or use an authenticator app.'`
- `factor.error.desktopUnsupported='This Dilla instance needs an update before the desktop app can use passkeys. Do this from your browser.'`
- `factor.error.rateLimited='Too many attempts. Wait a moment, then try again.'`
- `factor.error.nameLong='That name is too long. Try a shorter one.'`
- `factor.error.tooMany='Too many attempts. Try again in {seconds} s.'`
- `factor.error.network='The connection dropped. Check it and try again.'`
- `factor.error.other='That did not work ({code}). Try again.'`
- `factorSignin.oidc.submit='Sign in with your identity provider'`
- `factorSignin.oidc.working='Finish signing in in your browser…'`
- `factorSignin.oidc.unsupported='This Dilla instance needs an update before the desktop app can use this sign-in. Sign in from your browser.'`
- `factorSignin.usePasskey='Sign in with a passkey'`
- `factorSignin.passkey.otherAccount='That passkey belongs to another account.'`
- `factorSignin.passkey.title='Use your passkey'`
- `factorSignin.passkey.body='This account signs in with a passkey. Your browser asks for it when you continue.'`
- `factorSignin.passkey.submit='Use passkey'`
- `factorSignin.passkey.working='Waiting for your passkey…'`
- `factorSignin.passkey.failed='The passkey did not sign you in. Try again, or use a backup code.'`
- `factorSignin.passkey.unusable='This browser cannot use passkeys here. Use a backup code instead, or sign in from a browser that can.'`
- `factorSignin.passkey.unsupported='This Dilla instance needs an update before the desktop app can use passkeys. Use a backup code, or sign in from your browser.'`
- `factorSignin.passkey.rateLimited='Too many attempts. Wait a moment, then try again.'`
- `factorSignin.passkey.unknown='{instance} does not know this passkey. It may belong to another account or another server.'`
- `factorSignin.passkey.needsCode='This passkey did not check that it is you, so {instance} also asks for your code.'`
- `factorSignin.useBackup='Use a backup code'`
- `factorSignin.code.usePasskey='Use a passkey'`
- `factorSignin.backup.title='Use a backup code'`
- `factorSignin.backup.body='Type one of the backup codes you saved when you added your second factor. Each code works once.'`
- `factorSignin.newPassword.title='Choose a new password'`
- `factorSignin.newPassword.submit='Save and go on'`
- `factorSignin.newPassword.over='That did not go through. Sign in again: with your new password, or with the one-time password if that does not work.'`
- `factorSignin.backup.label='Backup code'`
- `factorSignin.backup.failed='That backup code did not work. Sign in again and try another one.'`
- `factorSignin.backup.format='A backup code has 26 letters and digits. Hyphens and spaces do not matter.'`
- `factorSignin.left.one='You have 1 backup code left. Make new ones in Settings, under sign-in.'`
- `factorSignin.left.other='You have {count} backup codes left. Make new ones in Settings, under sign-in.'`
- `factorSettings.nav='Sign-in'`
- `factorSettings.title='Sign-in'`
- `factorSettings.body='Password and second factors for new browsers.'`
- `factorSettings.loading='Loading…'`
- `factorSettings.error.load='Could not load your sign-in settings ({code}).'`
- `factorSettings.retry='Try again'`
- `factorSettings.password='Password'`
- `factorSettings.password.changed='Changed {when}'` (Task 11: hidden while the date is unknown)
- `factorSettings.password.none='This account has no password.'`
- `factorSettings.totp='Authenticator app'`
- `factorSettings.totp.on='Added {date}'`
- `factorSettings.totp.off='Not set up.'`
- `factorSettings.totp.add='Add authenticator app'`
- `factorSettings.totp.remove='Remove'`
- `factorSettings.totp.removeLabel='Remove the authenticator app'`
- `factorSettings.passkeys='Passkeys'`
- `factorSettings.passkeys.none='No passkeys yet.'`
- `factorSettings.passkey='Passkey'` (Task 11: each passkey row is "Passkey" over its name)
- `factorSettings.passkeys.add='Add passkey'`
- `factorSettings.passkeys.remove='Remove'`
- `factorSettings.passkeys.removeLabel='Remove {name}'`
- `factorSettings.codes='Backup codes'`
- `factorSettings.codes.one='1 of 10 left'`
- `factorSettings.codes.other='{count} of 10 left'`
- `factorSettings.codes.none='No backup codes left. Make new ones so you are not locked out.'`
- `factorSettings.codes.make='New codes'`
- `factorSettings.codes.makeTitle='Make new backup codes?'`
- `factorSettings.codes.makeBody='Your old backup codes stop working at once.'`
- `factorSettings.codes.makeConfirm='Make new codes'`
- `factorSettings.only='This is your only second factor. Add another one before you remove it.'`
- `factorSettings.removeTitle.totp='Remove the authenticator app?'`
- `factorSettings.removeTitle.passkey='Remove {name}?'`
- `factorSettings.removeBody='You can no longer sign in on a new browser with it. Browsers that are already set up keep working.'`
- `factorSettings.removeConfirm='Remove'`
- `factorSettings.removeBusy='Removing…'`
- `factorSettings.cancel='Cancel'`
- `factorSettings.removed.totp='Authenticator app removed.'`
- `factorSettings.removed.passkey='{name} removed.'`
- `factorSettings.codesMade='New backup codes made.'`
- `factorSettings.stepUp.title='Confirm it is you'`
- `factorSettings.stepUp.password='Password'`
- `factorSettings.stepUp.passkeyBody='Use one of your passkeys to change how you sign in.'`
- `factorSettings.stepUp.usePasskey='Use passkey'`
- `factorSettings.stepUp.confirm='Confirm'`
- `factorSettings.stepUp.working='Checking…'`
- `factorSettings.stepUp.failed='That password did not work.'`
- `factorSettings.stepUp.expired='That took too long. Confirm it is you again.'`
- `factorSettings.error.only='You cannot remove your only second factor.'`
- `factorSettings.error.changed='Your sign-in settings changed on another device. Check them and try again.'`
- `factorSettings.error.other='That did not work ({code}). Try again.'`
- `factorSettings.stepUp.passkeyFailed='Your passkey did not confirm it is you. Try again.'`
- `factorSettings.added.totp='Authenticator app added.'`
- `factorSettings.added.passkey='{name} added.'`
- `factorSettings.codes.newTitle='Your new backup codes'`
- `factorSettings.codes.newBody='Your old backup codes no longer work. Each of these signs you in once in place of your second factor. Keep them with your recovery key, away from this computer.'`
- `factorSettings.codes.makeBusy='Making codes…'`
- `factorSettings.stepUp.codeBody='Type the code from your authenticator app, or a backup code, to change how you sign in.'`
- `factorSettings.stepUp.code='Code'`
- `factorSettings.stepUp.codeFailed='That code did not work.'`
- `factorSettings.stepUp.passkeyUnsupported='This Dilla instance needs an update before the desktop app can use passkeys. Use a code instead.'`
- `factorSettings.stepUp.useCode='Use a code instead'`
- `factorSettings.stepUp.usePasskeyInstead='Use a passkey instead'`
- `factorSettings.stepUp.neither='Neither at hand? Ask whoever runs {instance} to reset your second factor.'`
- `factor.password.body='Your account has no second factor, so {instance} asks for your password before it adds one.'`
- `factor.password.forgot='Forgot your password? Ask whoever runs {instance} to reset it.'`
- `factor.password.newBody='Whoever runs {instance} reset your password. Choose a new one to go on.'`
- `factor.password.same='That is the one-time password. Choose another one.'`
- `factor.password.over='That did not work. Your new password may already be saved: try it, or the one-time password.'`
- `factorSettings.stepUp.again='Nothing was added. Confirm it is you again to try once more.'`
- `factorSettings.change.one='{change}.'`
- `factorSettings.change.andOne='{change}, and 1 more change to your sign-in.'`
- `factorSettings.change.andMore='{change}, and {count} more changes to your sign-in.'`
- `factorSettings.change.notMe='Not me'`
- `factorSettings.change.wasMe='It was me'`
- `factorSettings.change.ok='OK'`
- `factorSettings.change.seeAll='See the changes'`
- `factorSettings.change.account='your account'`
- `factorSettings.change.accountOn='your account on {host}'`
- `factorSettings.change.here='this device'`
- `factorSettings.change.hereOn='this device for your account on {host}'`
- `factorSettings.change.appAdded='An authenticator app was added to {account}, {when}'`
- `factorSettings.change.appRemoved='The authenticator app was removed from {account}, {when}'`
- `factorSettings.change.passkeyAdded='The passkey {name} was added to {account}, {when}'`
- `factorSettings.change.passkeyRemoved='The passkey {name} was removed from {account}, {when}'`
- `factorSettings.change.newCodes='New backup codes were made for {account}, {when}'`
- `factorSettings.change.password='The password of {account} was changed, {when}'`
- `factorSettings.change.hostReset='The host removed every second factor of {account}, {when}'`
- `factorSettings.change.hostPassword='Your password was reset by whoever runs {instance}, {when}'`
- `factorSettings.change.other='Your sign-in changed, {when}'`
- `factorSettings.change.otherOn='Your sign-in on {host} changed, {when}'`
- `factorSettings.change.own.appAdded='You added an authenticator app on {device}, {when}'`
- `factorSettings.change.own.appRemoved='You removed the authenticator app on {device}, {when}'`
- `factorSettings.change.own.passkeyAdded='You added the passkey {name} on {device}, {when}'`
- `factorSettings.change.own.passkeyRemoved='You removed the passkey {name} on {device}, {when}'`
- `factorSettings.change.own.newCodes='You made new backup codes on {device}, {when}'`
- `factorSettings.change.own.password='You changed your password on {device}, {when}'`
- `factorSettings.changes='Recent changes'`
- `factorSettings.changes.notYou='Not you?'`
- `factorSettings.changes.note='Remove what you do not know, make new backup codes, change your password, and sign out devices you do not know.'`
- `factorSettings.changes.devices='Devices & sync'`
- `factorSettings.change.row.appAdded='Authenticator app added'`
- `factorSettings.change.row.appRemoved='Authenticator app removed'`
- `factorSettings.change.row.passkeyAdded='Passkey {name} added'`
- `factorSettings.change.row.passkeyRemoved='Passkey {name} removed'`
- `factorSettings.change.row.newCodes='New backup codes made'`
- `factorSettings.change.row.password='Password changed'`
- `factorSettings.change.row.hostReset='Every second factor removed'`
- `factorSettings.change.row.hostPassword='Password reset'`
- `factorSettings.change.row.other='Sign-in changed'`
- `factorSettings.change.by='{when}, {device}'`
- `factorSettings.change.by.notMe='{when}, {device}. You said this was not you.'`
- `factorSettings.change.by.notMePassword='{when}, {device}. You said this was not you. Change your password here. If you do not know it, ask whoever runs {instance} to reset it first.'`
- `factorSettings.change.by.this='this device'`
- `factorSettings.change.by.host='the host'`
- `factorSettings.change.by.signIn='at a sign-in'`
- `factorSettings.change.by.gone='a device that is gone'`
- `factorSettings.change.by.another='another device'`
- `factorSettings.change.by.unknown='an unknown device'`
