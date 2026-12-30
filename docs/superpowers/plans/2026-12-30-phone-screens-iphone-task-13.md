# What the iPhone builds for task 13 (You, settings, deleting the account), after Android's

Read the files for tasks 6 to 12 first: all of their rules hold here. This file grows with the parts of the task: (a) You and the account (profile, sign-in, devices, signing out, confirming it is you); then the app's settings; then deleting the account. Nothing here was run on a Mac.

**Rules for every part.** Anything that signs out, removes a device or forgets an instance asks first, says what is lost, and cannot be done by a stray tap. A secret (the recovery key, a password, a code) is typed on a page kept from captures (`SecretPage`, which goes through `SecureWindow`), never kept by the app, never printed. No setting changes a privacy default unless the person chooses it: a switch shows what is set, and changes only when it is turned. Choices save at once, with a quiet "Saved"; text fields wait for Save.

## (a) You and the account

`You`, `M-1.1` (Profile), `M-1.2` (Sign-in), `M-1.3` (Devices & sync), `M-2.1` (Sign out), `M-4.3` (Confirm it is you). From `T-M`: removing a second factor, renaming this device, removing another device.

### Types (`chat.dilla.you`)
- `YouState(me, instance, codesLeft?, codesOf, devices, notify?, storage, blocked, tabs)`: counts and cases, never texts of ours. **`codesLeft` is null until the factors have come**, and then nothing is said of the codes: never "0 of 10" before they are known (the same on Sign-in). `NotifySummary`: `directAndCalls`. `YouAction`: `open(page)`, `status`, `signOut`, `deleteAccount`, `tab`.
- `ProfileState(me, displayName, status, bio, saving)`, `Saving`: `idle`, `busy`, `saved`, `failed`. `ProfileAction`: `back`, `changePicture`, `edit(field, text)`, `save`.
- `SignInSettingsState(password, factors, codesLeft, codesOf, sheet?)`; `Factor(id, isPasskey, name?)`; `SignInSheet`: `removeFactor(factor, isLast)`, `confirm(ConfirmState)`; `ConfirmState(password, wrong, tookTooLong, busy)`. `SignInAction`: `back`, `changePassword`, `remove(id)`, `removeForGood(id)`, `addApp`, `addPasskey`, `backupCodes`, `typePassword`, `confirm`, `otherWay`, `closeSheet`.
- `DevicesState(own, others, sync, backup?, sheet?)`; `Device(id, name, seen)`, `DeviceSeen`: `addedToday`, `now`, `longAgo`; `BackupUse(used, of)`; `DevicesSheet.rename(name)`. `DevicesAction`: `back`, `renameOwn`, `rename(name)`, `saveName`, `remove(id)`, `sync(on)`, `backup`, `closeSheet`.
- `KeyAskState(device?, key, helpers, problem?, busy)`: signing this phone out (`device` null) or removing another device. `KeyAskAction`: `back`, `edit(key)`, `keyLeft`, `use(helper)`, `go`.

### What it looks like
- **You:** the person (face, name, @handle, instance: one stop) and the status chip ("online", named "Status: online. Change status", opening the status sheet). Account: Profile; Sign-in "8 of 10 codes left"; Devices & sync "2 devices". App: Notifications "Direct messages, calls"; Voice & audio; Appearance; Storage "412 MB". Privacy & safety: Privacy "2 blocked"; Safety numbers. Support: About, host and diagnostics. Then **Sign out** and **Delete account** side by side (under each other at the largest text). **Neither does anything by itself**: each opens its page, which asks. The tabs below.
- **Profile:** face and "Change picture"; Display name, Status message, Bio (a few lines); the note "Name, status and bio are stored readable by the host, unlike messages."; Save at the bottom. **A save that fails keeps what was typed** and says "Dilla could not save this."; a save that worked says "Saved" quietly.
- **Sign-in:** Password ("Change"); second factors, each with "Remove" ("Passkey · Remove" for a passkey); "Add authenticator app", "Add passkey" as links with a plus; Backup codes "8 of 10 left"; the note "Any change here first asks you to confirm it is you." **No row changes anything by itself.**
  - Remove: a question, "Remove the authenticator app?" or "Remove {name}?", with "You can no longer sign in on a new device with it. Devices that are already set up keep working.", Remove (in red) and Cancel. **The last second factor stays**: the sheet says "This is your only second factor. Add another one before you remove it." and offers only Cancel.
  - Every change then asks **Confirm it is you** (`M-4.3`): "Type your password to change how you sign in.", the password, Continue (off until something is typed), "Use a code or a passkey". "That password did not work." under the field; after five minutes "That took too long. Confirm it is you again." **The sheet is kept from captures** while it is open, and the password goes with it.
- **Each device and each second factor reads as a row** (name, and when it was seen or that it is a passkey: one stop), **with its button after it** (Rename, Remove), a stop of its own; with the largest letters the button stands under the row.
- **Devices & sync:** this device with "Rename" (a sheet: "Device name", "The server can read this, like your display name.", Save); the other devices with "Remove" and when each was seen ("active now", "not used for 90 days · rejoins by itself when opened"); the note "Removing a device signs it out everywhere and needs your recovery key."; Sync, a switch that says On or Off, with "Read marks, blocks and settings follow you to your other devices."; History backup "1.2 GB of 5 GB used".
  - **Remove** opens the page that asks for the recovery key (below), titled "Remove {name}?", with the note as its text and Remove (in red) at the bottom.
- **Sign out** (`M-2.1`): "This device is removed from your account and its data here is cleared. …", the recovery key with Paste, Scan text and Passwords, the 13 groups echoed below, and **Sign out, off until all 52 characters are there**. The page is kept from captures. It is the same entry of the key as adding the phone (`KeyEntry`).

### What a reader has
- You: the person, the chip, each group's name and its rows with what they hold ("Sign-in · 8 of 10 codes left"), Sign out, Delete account, the tabs.
- A switch says its state as a word ("On", "Off") seen and spoken.

### What the view-model owes these screens
- **The clipboard:** after a whole key is pasted (Paste), the clipboard is cleared. A key that Dilla copies itself (none in this part) is marked sensitive: `ClipDescription.EXTRA_IS_SENSITIVE` on Android; on the iPhone local only (`UIPasteboard` with `.localOnly` and an expiry).
- **Its own tests:** the confirm password and the typed key are emptied after the sheet or page closes, after Continue (or Remove, Sign out) whatever the answer, and after the five minutes run out.
- The counts as they are; `saving` as the save goes; what was typed stays in the state through a failure.
- Every change to sign-in only after a confirm that worked (a step-up token), at most five minutes old; then the change asked for goes on.
- Remove a device and sign out only with the whole key; the key is never kept.
- **Turning Sync on needs the recovery key in the engine** (`Sync::turn_on(typed_key)`); the board draws only the switch: on the design list. Until it is drawn, turning it on opens the same page that asks for the key.

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Name, status, bio, saving them | `features/profile` `Profile::load`, `Profile::update(ProfilePatch)` | |
| The status chip | `Profile::set_presence_choice` | |
| Second factors, removing one | `features/factors.rs` `Factors::refresh`, `Factors::remove(stepup, kind)` | |
| Confirm it is you | `Factors::step_up`, `step_up_passkey_begin`/`finish` (a `StepUpToken`) | |
| Add an authenticator app, a passkey | `Factors::totp_begin`, `totp_confirm`, `passkey_begin`, `passkey_finish` | |
| New backup codes | `Factors::regenerate_backup_codes(stepup)` | |
| Change the password | `Factors::change_password` | |
| The devices, renaming, removing | `features/devices.rs` `Devices::refresh`, `rename`, `revoke`, `sign_out_and_remove` | |
| Signing this phone out | `Factors::sign_out_device` | |
| Sync | `features/sync.rs` `Sync::status`, `Sync::turn_on(typed_key)` | |
| The history backup's use | `state/restore.rs` `ArchiveUsage { used, quota? }`: the quota is known only after the instance refused an upload (`507 E_STORAGE_FULL`) | `backup` is null until both are known; the row shows no size |

## (b) The app's settings

`M-2.2` (Voice & audio), `M-2.3` (Appearance), `M-3.1` (Privacy), `M-3.2` (Safety numbers), `M-3.3` (About, host and diagnostics), `M-4.1` (Storage), `M-4.2` (Diagnostics), `I-2.1` and `I-2.2` (Notifications, with do not disturb on and with notifications blocked by the system), `410-2.1` (You at the largest text, held as showing the same as `You`).

### Types (`chat.dilla.you`)
- `VoiceSettingsState(noiseSuppression, callSounds, ring)`, `VoiceSettingsAction.turn(setting, on)`.
- `AppearanceState(animations)`, `Animations`: `system`, `reduce`, `full`.
- `PrivacyState(blocked, previews)`; `PrivacyAction`: `unblock(id)`, `previews(on)`.
- `SafetyNumbersState(people: [PersonTrust(person, trust)])`; `compare(id)`.
- `AboutState(version, instance, connected, contact?)`; `licences`, `contactHost`, `diagnostics`.
- `StorageState(total, instances: [Used(name, size)], pictures, oldMessages, backup?, backupState, ask?)`, `BackupState`: `off`, `catchingUp`, `upToDate`; `StorageAsk`: `pictures`, `oldMessages`; `free(what)` (asks), `freeForGood(what)`, `closeSheet`, `backup`.
- `DiagnosticsState(connected, delay?, node?, inVoice, errors: [LastError(code, time)])`; `copy`.
- `NotificationSettingsState(doNotDisturb, blockedBySystem, servers: [NotifyGroup(id, server, choice, everyone)], direct)`; `turnOffDoNotDisturb`, `systemSettings`, `server(id, choice)`, `everyone(id, on)`, `direct(choice)`.

### What it looks like
- **Voice & audio:** In a call: Noise suppression, Call sounds ("A sound when someone joins or leaves."), Ring for calls, each a switch that says On or Off; the note that the phone picks the microphone.
- **Appearance:** Animations: Match system, Reduce, Full (one chosen); the note that text size and contrast follow the phone.
- **Privacy:** Blocked people, each a row (face, name, @handle) with Unblock after it; the note (Android's words: without the iPhone's sentence about "New message"); Links: **Preview links I write, off until the person turns it on**, with what turning it on does ("… the site sees your IP address …").
- **Safety numbers:** the note; each person with how it stands ("Safety number changed" in the colour of a warning, "Verified", "Not compared yet", "First seen here — not verified") and Compare after it, **but for the verified**.
- **About:** Version; Licences; the instance, "connected" or "Not connected"; Contact the host with the address, or "The host has given no contact."; Diagnostics. The iPhone's "Updates come through the App Store." has no Android line yet (on the design list).
- **Storage:** the total and "used by Dilla on this phone"; by instance; can be freed, **each with Free, and each asks first** (a question with Free in red and Cancel): Pictures and files, with true words, "Files your server still keeps come back when you open them. Older ones may not." (no promise that they are fetched again: nothing on main tells the phone which files the host still keeps); Messages older than 30 days, whose line follows the history backup, **turned on is not saved**: "Your history backup still holds them." only when it is up to date; while it catches up or is full, "Your history backup keeps messages once it has saved them."; when it is off, "They will not come back: no history backup holds them." (Free in red whenever it is not up to date). On the instance: History backup.
- **Diagnostics:** State ("connected · 24 ms", "Not connected"), Node, Voice ("idle", "In a call"), the last errors by code and time, and "Copy for the host". **Nobody is named**: no handle, no server, no device, no instance. **"Copy for the host" copies exactly what is shown**, and no instance, device or account identifier besides.
- **Notifications:** do not disturb on: the banner "Do not disturb is on · Nothing notifies and no call rings, on any of your devices." with Turn off. Blocked by the system: its banner with Settings, and "Dilla works without them: …". On this phone: Sounds, badges and banners (System settings). **Nothing about calls over the lock screen before M4**: Android's "Show calls on the lock screen" row comes with calls. Each server: "Midgard Crew · Notify me for" All, Mentions, Nothing side by side (a list at the largest text), and @everyone and @here; Direct messages likewise. The iPhone's line about mentions that may not reach a closed iPhone is the iPhone's only.
- **At the largest text** what a row holds goes under its name, at its start (`410-2.1`).

### What a reader has
- A switch says On or Off, seen and spoken; the chosen segment is selected.
- **A row's button is named with its row**: "Unblock · Tor", "Remove · Ada’s MacBook", "Rename · Ada’s phone", "Compare · Mira", "Free · Pictures and files", never a row of "Remove".

### Rules
- No switch is on that the person did not turn on, beyond what the instance and the boards set: previews off.
- Freeing anything asks first.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| Voice & audio | `features/voice_prefs` (its values) | |
| Animations | `Profile::set_reduce_motion`, `load_appearance` | |
| Blocked people, Unblock | `features/blocks.rs` `Blocks::load`, `Blocks::unblock` | |
| Link previews | `features/preview` (`enabled`), off by default | |
| Safety numbers | `features/trust.rs` | |
| Diagnostics | `features/diagnostics.rs` `Diagnostics`, `record_error` (codes only), `stable_code` | |
| Notifications, per server, @everyone | `features/notify.rs` `key_community_mode`, `key_community_everyone`, `effective_notify_mode` | |
| Do not disturb | the presence choice `dnd` (`state/profile.rs` `PresenceChoice::Dnd`, `Profile::set_presence_choice`), on all devices | Turn off sets the choice back |
| Storage, freeing | not on main for the phone | the sizes are the phone's own |

## (c) Deleting the account

`Delete` (first version), `DeleteApp:start=1`, `DeleteApp:start=2` (store version), `DeleteOwner`, `Deleted`. `DeleteWeb:*` is the instance's own page in a browser: the app ends at the button that opens it. Walk 9 twice: the first version up to "Continue on {instance}", then `Deleted`; the store version inside the app.

### Types (`chat.dilla.you`)
- `DeleteState(handle, instance, goes, stays, way)`; `DeleteLine`: `accountRemoved`, `devicesRemoved`, `nameStaysTaken` (cases, as each line is still to be confirmed).
- `DeleteWay`: `instancePage`; `inApp(understood)`; `confirm(password, code, wrong, busy, hasApp, passkeyDone)`; `ownsServer(server, members, checking)`.
- `DeleteAction`: `cancel`, `continueOnInstance`, `understood(ticked)`, `next`, `typePassword`, `typeCode`, `usePasskey`, `deleteForGood`, `checkAgain`.
- `DeletedState(handle, instance, others: [OtherInstance(name, host, handle)])`; `DeletedAction`: `open(host)`, `connectAnother`.

### What it looks like
- **Every way says first what goes and what stays**: "What goes": "Your account @ada is removed.", "Its devices are removed, this phone included."; "What stays": "The name @ada stays taken." The boards mark each line to be confirmed by the builders; the phones draw the lines, not the marks.
- **First version** (`Delete`): "Delete @ada?", "on chat.midgard.example", the lines, "It is done on the instance’s own page. You sign in there once more. It cannot be undone.", "Continue on chat.midgard.example" (red), Cancel. The app ends there.
- **Store version, step 1** (`DeleteApp:start=1`): "Delete account · step 1 of 2", the same, "I understand that this cannot be undone" (a tick), Continue (**off until ticked**), Cancel.
- **Step 2** (`DeleteApp:start=2`): "Confirm it is you", "Type your password to delete this account.", the password, the six digits of the authenticator app, "Use a passkey instead", **"Delete account for good" (red), off until the password and all six digits are there, or a passkey has stood in for both, and taken once per try**: a second tap does nothing, and while it goes neither Cancel nor the way back takes it back; **after a refusal ("That password did not work.") the button works again, once**. **A passkey replaces the password and the code**, and the last press is still needed. An account with a passkey and no authenticator app has no six-digit code: its way is the passkey alone (the board draws no page for it; on the design list). **The page is kept from captures**; the password and the code go with it.
- **An owner** (`DeleteOwner`): "Hand over Midgard Crew first", why, the server ("5 members · you are the owner"), "Ownership is handed over in the desktop app. Come back here when it is done.", Check again, Cancel. **Nothing here deletes.**
- **After** (`Deleted`): "This account is deleted", "@ada on chat.midgard.example and its devices are removed. This phone is signed out of it.", "Still on this phone" with each other instance and its Open, "Connect to another instance".

### What a reader has
- The lines one by one (the drawn dash is not said); the tick as a checkbox; "Open · Bridge Watch" named with its row.

### What the view-model owes these screens
- Clear the password and the code after the page closes, after "Delete account for good" whatever the answer, and after a refusal.
- Which way: the first version by the instance's page; the store version in the app; `ownsServer` when the account owns a server.

### What the engine gives today, and what is open
By the names in `dilla-client` on main. **The server on main has the route; `dilla-client` on main has no call for it**: everything below that is not named is not given yet.

| The page shows | The engine has it | Until then |
|---|---|---|
| What goes and what stays | the server on main: `DELETE /v1/accounts/me` tombstones the account keeping its username, and revokes every session of every device (`internal/api/accounts.go` `DeleteMe`) | the boards' three lines agree with it |
| What happens to the person's messages | not given yet | no line about them |
| Deleting on the instance's own page (first version) | not given yet; the app opens the instance's address | |
| Deleting in the app (store version), its confirmation | the server has `DELETE /v1/accounts/me` on main, and asks for a session made within its re-authentication window; **`dilla-client` has no call for it yet** | the screens are built; nothing is sent |
| Whether the account owns a server, Check again | not given yet | |
| Signed out of the account here | `Factors::sign_out_device` | |
| The other instances on this phone | the phone's own list of its instances | |

