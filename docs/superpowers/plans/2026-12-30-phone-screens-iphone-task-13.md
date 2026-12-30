# What the iPhone builds for task 13 (You, settings, deleting the account), after Android's

Read the files for tasks 6 to 12 first: all of their rules hold here. This file grows with the parts of the task: (a) You and the account (profile, sign-in, devices, signing out, confirming it is you); then the app's settings; then deleting the account. Nothing here was run on a Mac.

**Rules for every part.** Anything that signs out, removes a device or forgets an instance asks first, says what is lost, and cannot be done by a stray tap. A secret (the recovery key, a password, a code) is typed on a page kept from captures (`SecretPage`, which goes through `SecureWindow`), never kept by the app, never printed. No setting changes a privacy default unless the person chooses it: a switch shows what is set, and changes only when it is turned. Choices save at once, with a quiet "Saved"; text fields wait for Save.

## (a) You and the account

`You`, `M-1.1` (Profile), `M-1.2` (Sign-in), `M-1.3` (Devices & sync), `M-2.1` (Sign out), `M-4.3` (Confirm it is you). From `T-M`: removing a second factor, renaming this device, removing another device.

### Types (`chat.dilla.you`)
- `YouState(me, instance, codesLeft, codesOf, devices, notify?, storage, blocked, tabs)`: counts and cases, never texts of ours. `NotifySummary`: `directAndCalls`. `YouAction`: `open(page)`, `status`, `signOut`, `deleteAccount`, `tab`.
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
- **Devices & sync:** this device with "Rename" (a sheet: "Device name", "The server can read this, like your display name.", Save); the other devices with "Remove" and when each was seen ("active now", "not used for 90 days · rejoins by itself when opened"); the note "Removing a device signs it out everywhere and needs your recovery key."; Sync, a switch that says On or Off, with "Read marks, blocks and settings follow you to your other devices."; History backup "1.2 GB of 5 GB used".
  - **Remove** opens the page that asks for the recovery key (below), titled "Remove {name}?", with the note as its text and Remove (in red) at the bottom.
- **Sign out** (`M-2.1`): "This device is removed from your account and its data here is cleared. …", the recovery key with Paste, Scan text and Passwords, the 13 groups echoed below, and **Sign out, off until all 52 characters are there**. The page is kept from captures. It is the same entry of the key as adding the phone (`KeyEntry`).

### What a reader has
- You: the person, the chip, each group's name and its rows with what they hold ("Sign-in · 8 of 10 codes left"), Sign out, Delete account, the tabs.
- A switch says its state as a word ("On", "Off") seen and spoken.

### What the view-model owes these screens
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
