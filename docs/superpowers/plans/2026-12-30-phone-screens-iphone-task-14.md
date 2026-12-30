# What the iPhone builds for task 14 (explainers and whole-screen messages), after Android's

Read the files for tasks 6 to 13 first: all of their rules hold here. Nothing here was run on a Mac.

**Every explainer says only what is true of this app today.** Where a board promises what the engine on main does not give, the line goes (and is on the design list), or the explainer waits for what needs it.

Android builds: `A-9.1`, `A-9.2`, `AN5-2.3`, `41-4.1`, `41-4.2`, `44-1.1`, `44-6.1`, `N-1.1`, `N-1.2`, `N-2.1`, `N-2.2`. Later, with what needs them:
- `A-8.1` (notifications) waits for notifications on the phone (M3/M4). Its board line "A notification says who and where, never what was written." is not what main gives: the desktop's notifications carry an excerpt of the message (`features/notify.rs` `Notification`, its body "a decrypted excerpt"). On the design list.
- `44-3.1`, `44-3.2`, `AN5-1.3` (the home network) wait on Android until the app targets Android 17, the first to ask for the local network; the app targets 36. The iPhone asks today: there they are built, with the same words.
- `AN5-2.1` (calls over the lock screen) waits for calls (M4); `AN5-3.1` (a phone without a push service) waits for push.

## Types
- `chat.dilla.notices`: `ExplainerState(need, refusedForGood)`; `Need`: `microphone(room)`, `camera`, `savePictures`, `headset` (Android); `ExplainerAction`: `continue`, `without`, `openSettings`.
- `WholeScreenState(screen, ask, hostContact)`; `WholeScreen`: `starting`, `couldNotStart(code, nothingWritten)`, `dataUnreadable(instance)`, `appTooOld(instance, updateReady)`, `instanceTooOld(instance)`, `signedOut(instance)`, `appOlderThanData`; `WholeScreenAction`: `update`, `tryAgain`, `contactHost`, `openAnother`, `copy`, `reload`, `clear` (asks), `clearForGood`, `closeQuestion`.
- `chat.dilla.model.Notice`: `actionFailed(code)`, `unreachable`, `couldNotSave`; on `HomeState.line` (above the tabs) and `ConversationState.notice` (above the field, or the banner of a failed save). `ConversationAction.openStorage`.

## What it looks like
- **An explainer** is a sheet over the page it was needed on: a sign in a ring, the title, the text, Continue (the system's question comes next) and the way on without it.
  - Microphone (`A-9.1`, over the voice channel before joining): "Talk in Lounge", **"Dilla uses the microphone only while you are in a voice channel or a call. You can join and listen without it."** (the board's "and never while you are muted" goes: muting on main sets the call's state, and nothing on main says the microphone is closed then; on the design list), "Join and listen only".
  - Camera: "Take a photo to send", "Dilla uses the camera only while you take a photo or video here. Choosing from your photos needs no permission.", "Not now".
  - Saving to the photos: "Save to your photos", "Dilla adds this picture to your photos. It cannot see the others.", "Not now". (Android asks only up to Android 9.)
  - Headset (Android, `AN5-2.3`, the first time a Bluetooth headset is chosen): "Use your headset", "To send the call to a Bluetooth headset, Android asks whether Dilla may find nearby devices. Dilla uses it for sound output only.", "Not now".
  - **Refused for good**, the main button reads "Open Settings" and opens Dilla's page in the system settings (Android: `Settings.ACTION_APPLICATION_DETAILS_SETTINGS` with the data `package:` and the app's package; iPhone: `UIApplication.openSettingsURLString`), and the text says what still works: "The microphone is blocked. You can listen; …", "The camera is blocked. …, or choose from your photos.", "Saving to photos is blocked. …, or share the picture to another app." A headset has no words of its own for it: the same text.
  - In the voice channel the microphone refused for good is the room's banner (`A-9.2`), as task 11 has it.
- **A whole screen** stands in the place of an instance or of the app: the app's name, the instance in capitals where it is about one, the title, the text, and the buttons at the bottom. **Whatever concerns one instance leaves the others one tap away** ("Open another instance", "Use another instance").
  - The app too old (`41-4.1`): "Update Dilla to continue", "This server needs a newer client. Update the app.", and while the store has none yet "No update is ready for this app yet. Try again later."; Update, Open another instance. **The board's "Your direct messages stay readable. Channels of this instance wait for the update." goes**: nothing on main says what stays readable (design list).
  - The instance too old (`41-4.2`): "This server needs an update", why, Try again, Contact the host, Open another instance (the same line goes).
  - Signed out from elsewhere (`44-1.1`): "This device was signed out", why, "Forgetting clears what Dilla saved for chat.midgard.example on this phone. Your other instances stay.", Forget this device (red), Contact the host, Open another instance.
  - Starting (`N-1.1`): on the ground, the mark in the middle, where the phone's own launch screen has it, and "Starting Dilla" under it. Only the words are read.
  - Could not start (`N-1.2`): "Dilla could not start", **"Nothing was lost. Reloading usually helps." only where nothing had been written** (`couldNotStart(code, nothingWritten)`), else "Reloading usually helps."; the code with Copy, Reload, Use another instance.
  - The saved data unreadable (`N-2.1`, about one instance: `dataUnreadable(instance)`): "This device can no longer open its saved data", why, Reset this device (red), Contact the host, Open another instance.
  - The app older than its data: "This version of Dilla is too old for the data saved on this device", "Update Dilla to open it.", Update.
  - **Forget this device and Reset this device ask first**: a question with what goes, the red answer, and Cancel.
  - **"Contact the host" only where the host has given a contact** (`WholeScreenState.hostContact`, given every time: it has no default).
- **A small line** says what went wrong once, above the tabs (`N-2.2`: "That did not work (E_STORE). Try again.") or above the field ("Couldn’t reach the server. Try again."), never over the field; a reader is told it once. **It goes with a swipe, by a reader's action "Dismiss", or after the time the system recommends** (six seconds as the base, lengthened by the accessibility settings: `calculateRecommendedTimeoutMillis` on Android, the iPhone's own reading time). `HomeAction.dismissLine`, `ConversationAction.dismissNotice`.
- **A failed save** (`44-6.1`): the banner "Dilla could not save this." with **"This phone is almost full."** and Storage. The board's "New messages are kept only while the app is open." goes: main does not say so (design list).

## What the view-model owes these screens
- Show an explainer only before the system asks, and `refusedForGood` once the system will not ask again; coming back with the permission given continues where the person was.
- Take the small line away when it is dismissed.
- Clear only after the question's red answer.

## What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| The app or the instance too old | the version checks of the instance's answers (`HomeNotice.appTooOld`, `instanceTooOld` on the phone) | |
| Whether the store has an update | the phone's own store | |
| Signed out from elsewhere | the instance refusing this device's session | |
| Starting, could not start, the code | the app's own start | |
| The saved data unreadable | the phone's own keystore refusing the saved key | |
| An action failed, its code | `features/diagnostics.rs` `stable_code` | |
| The server out of reach | the connection's state | |
| A failed save, the phone almost full | the phone's own storage | |
| Notifications, the home network on Android, calls over the lock screen, no push service | not on the phone yet | later, as listed above |
