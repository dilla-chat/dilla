# Where each statement comes from

The appendix to `README.md` (the phone design handoff). For the owner, not for the designer.

- Read at commit `5c5099f9c` (branch `fix/winter-followups`), 2026-12-25. Every `file:line` below is a line of that commit.
- `docs/superpowers/specs/2026-12-25-native-mobile-design.md` is the design of the phone apps ("the spec"). It is not in git yet; its lines are of today's file. Where the README recommends something, it follows the spec.
- The README was corrected after a truth review of the same day (`.superpowers/mobile-2026-12-25/review-handoff.md`, 24 findings).
- `.superpowers/mobile-2026-12-25/…` are the two research notes, the review and the ledger of the same day. They are not in git; their line numbers are of today's files.
- Section 1 gives the evidence per statement, by the README's numbering. Section 2 gives the string key of every quoted text. Section 3 lists the pictures. Section 4 lists what could not be verified. Section 5 lists texts and rules in the code that no screen shows.

## 1. Statements


### Part 1

- Friend group and self-hoster as the audience; tool's tone; colour jobs; people round, bots square; silent encryption: `docs/design/brief.md:31`, `docs/design/brief-signal.md:14`
- The host cannot read messages: `docs/design/moderation-handoff/README.md:25`
- The earlier phone client, and its removal: `docs/design/flows/12-phone-shell.md:1`, `.superpowers/mobile-2026-12-25/recon-code.md:212`
- Two native apps that share only the encryption core with the desktop: the owner's decision of 2026-12-25, `.superpowers/mobile-2026-12-25/progress.md:26`. It replaces the ledger's earlier recommendation of shared client logic: `.superpowers/mobile-2026-12-25/progress.md:21`
- v1 table: from the task. The narrower cut told to the owner earlier the same day: `.superpowers/mobile-2026-12-25/progress.md:19`
- A first version without calls is still a choice: `.superpowers/mobile-2026-12-25/recon-code.md:265`
- A group DM holds up to 25: `clients/desktop/dilla-client/src/features/dms.rs:26`
- No phone app and no push today: `README.md:136`
- Generic mockups and reskins turned down: the owner's standing preference, from the project's notes; not in a repository file
- Several instances in one app: the owner, 2026-11-05: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:35`, `.superpowers/mobile-2026-12-25/recon-code.md:240`
- v1 without calls if they prove too hard: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1081`
- The lock on a private channel; the lock on a person a moderator muted: `clients/desktop/dilla-desktop/src/screens/channel_list.rs:440`, `docs/user/voice.md:555`
- Accounts and invite links in v1, a call by the controller (marked "recommended" in the README); sharing in first, camera second; deletion in the app with store readiness: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:36`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:46`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1108`
- Sync and History backup: the texts themselves (section 2); the backup row shows only while sync is on: `clients/desktop/dilla-desktop/src/screens/user_settings/sync.rs:110`

### Part 2

- Colours: `clients/desktop/design/tokens.ts:71`, `clients/desktop/design/tokens.ts:73`, `clients/desktop/design/tokens.ts:75`
- One theme, dark; the Theme row is gone: `clients/desktop/dilla-desktop/src/screens/user_settings/appearance.rs:10`, `docs/design/brief.md:264`
- Text 4 is decorative: `docs/design/brief.md:77`
- Control edges below 3:1 by choice: `clients/desktop/design/tokens.ts:135`
- Type scale, spacing, corners, shadows, motion: `clients/desktop/design/tokens.ts:144`, `clients/desktop/design/tokens.ts:145`, `clients/desktop/design/tokens.ts:190`, `clients/desktop/design/tokens.ts:266`, `clients/desktop/design/tokens.ts:297`
- Row heights with phone values in the comments: `clients/desktop/design/tokens.ts:214`
- Reduced motion: durations become zero: `clients/desktop/dilla-desktop-ui/src/motion.rs:5`
- 16 px fields on phones, to avoid zoom: `docs/design/signal/README.md:327`
- The time beside a message is Text 4: `.superpowers/mobile-2026-12-25/review-handoff.md:57`; the value: `clients/desktop/design/tokens.ts:24`

### Part 3, A and B: sign-in and adding a device
- Password and code in the app, the sheet for the rest; the page's phone words and way back: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:247`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:693`
- No sheet without a publicly trusted certificate: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:698`
- Older account without a second factor: `clients/desktop/dilla-desktop/src/screens/factor/setup.rs:866`
- Dead ends: `clients/desktop/dilla-desktop/src/screens/sign_in.rs:140`, `clients/desktop/dilla-desktop/src/screens/sign_in.rs:161`, `clients/desktop/dilla-desktop/src/screens/sign_in.rs:165`
- Terms, for Google Play only: `.superpowers/mobile-2026-12-25/recon-external.md:228`
- Recovery key: no copy button, never kept; entered by paste, password manager or text scanner: `protocol/03-identity.md:389`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:688`
- Pairing as specified: the new device shows the code, the other enters the recovery key: `protocol/03-identity.md:348`, `protocol/03-identity.md:365`; not decided: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1084`
- Notifications asked for at the first conversation; photos picked without a permission: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:691`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:710`
- Camera for a photo, Bluetooth, full-screen calls: raised by the review; what Android needs is unverified (section 4)
- Order of account creation: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:683`. The key is 52 characters; the word form in the protocol page exists in no app: `core/dilla-core/src/identity/recovery.rs:4`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:688`

- First window, its texts, up to 32 instances: `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:11`, `clients/desktop/dilla-client/src/instances.rs:20`
- Fields drawn by the app; the second factor; the key step: `clients/desktop/dilla-desktop/src/screens/sign_in.rs:1`, `clients/desktop/dilla-desktop/src/screens/sign_in.rs:184`
- Browser only for passkey and identity provider; the page only finishes a sign-in the app began: `.superpowers/mobile-2026-12-25/recon-code.md:147`, `internal/desktopauth/http.go:19`
- iPhone apps cannot use passkeys for unknown addresses; the system sheet can: `.superpowers/mobile-2026-12-25/recon-external.md:199`, `.superpowers/mobile-2026-12-25/recon-external.md:200`
- The research advised one page on the instance for every sign-in. The spec chose otherwise, and the README follows the spec: `.superpowers/mobile-2026-12-25/recon-external.md:213`
- Six sign-up steps: `clients/desktop/dilla-desktop/src/screens/onboarding/signup.rs:1`, `clients/desktop/dilla-desktop/src/screens/onboarding/done.rs:1`
- macOS permission texts; no screen before the system's question: `clients/desktop/dilla-desktop/src/native/permissions.rs:49`, `clients/desktop/dilla-desktop/src/native/permissions.rs:53`
- The recovery key is needed on every new device; pairing by code is on paper only: `.superpowers/mobile-2026-12-25/recon-code.md:144`, `.superpowers/mobile-2026-12-25/recon-code.md:145`
- Five-minute limit: `clients/desktop/strings/desktopOverrides.ts:34`

### Part 3, C: home

- Rail, tiles, DM and mention tiles: `clients/desktop/dilla-desktop/src/screens/rail.rs:1`
- Channel list order; the AFK row last; a folded category keeps unread rows visible: `clients/desktop/dilla-desktop/src/screens/channel_list.rs:185`, `clients/desktop/dilla-desktop/src/screens/channel_list.rs:244`
- Row menus: `clients/desktop/dilla-desktop/src/screens/shell.rs:1248`, `clients/desktop/dilla-desktop/src/screens/channel_list.rs:132`
- One window per instance; the badge adds them up: `clients/desktop/dilla-desktop/src/native/badge.rs:1`, `clients/desktop/dilla-desktop/src/main.rs:181`
- Notify choices in the menu, and the defaults: `clients/desktop/dilla-desktop/src/screens/channel_list.rs:124`, `clients/desktop/dilla-client/src/features/notify.rs:179`
- Leaving a server: `clients/desktop/dilla-desktop/src/screens/server_settings/body/draw.rs:2101`, `clients/desktop/dilla-desktop/src/screens/server_settings/body/draw.rs:376`, `clients/desktop/dilla-desktop/src/screens/server_settings/body/draw.rs:2114`, `clients/desktop/dilla-desktop/src/screens/server_settings/body.rs:1125`
- An invite link while signed in: `clients/desktop/dilla-desktop/src/native/links.rs:13`, `clients/desktop/dilla-desktop/src/native/links.rs:169`, `clients/desktop/dilla-desktop/src/screens/create/flows.rs:1020`; its refusals: `clients/desktop/dilla-desktop/src/screens/create/flows.rs:1137`; already a member is no error: `protocol/09-http-api.md:747`
- Creating a server is not in v1: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1109`

### Part 3, D: a channel

- Grouping within 7 minutes; 100 rows a page; “Load earlier” is a button: `clients/desktop/dilla-desktop/src/screens/timeline.rs:62`, `clients/desktop/dilla-desktop/src/screens/timeline.rs:10`, `clients/desktop/dilla-desktop/src/screens/timeline.rs:2599`
- “From your archive” only in the spoken label: `clients/desktop/dilla-desktop/src/screens/timeline.rs:1103`
- A message written offline waits and is sent later: `docs/user/desktop.md:265`
- Message actions and toolbar: `clients/desktop/dilla-desktop/src/screens/messages/actions.rs:1`, `clients/desktop/dilla-desktop/src/screens/messages/toolbar.rs:1`
- No report from the app: `README.md:135`
- Pictures over 10 MB keep their preview: `clients/desktop/dilla-desktop/src/screens/attachments/ui.rs:1368`
- Link previews: fetched by the sender, off by default: `clients/desktop/strings/previews.ts:4`, `clients/desktop/dilla-desktop/src/screens/dms/privacy.rs:269`

### Part 3, E and F: writing, threads
- The place in a photo is removed: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:711`

- Limit of 4,000 bytes (one byte for a plain letter, up to four for an emoji): `clients/desktop/dilla-desktop/src/screens/composer.rs:11`
- Ten files, 25 MB each: `clients/desktop/dilla-client/src/features/attachments.rs:31`, `clients/desktop/strings/en.ts:529`
- Upload stages are drawn; the key is put together at run time: `clients/desktop/dilla-desktop/src/screens/attachments/mod.rs:611`, `clients/desktop/dilla-client/src/state/attachments.rs:13`; words on a file's card only, the line on every card: `clients/desktop/dilla-desktop-ui/src/components/attachments/tray.rs:135`, `clients/desktop/dilla-desktop-ui/src/components/attachments/tray.rs:47`
- The field in a thread has no attach or emoji button: seen in the picture `gpui-thread-open.png`. It does offer `@` and `/`: `clients/desktop/dilla-desktop/src/screens/threads/view.rs:34`
- October's thread as a sheet: `docs/design/signal/README.md:649`

### Part 3, G: DMs, activity, search
- Second line of a DM row: status text, else @handle; a group's members: `clients/desktop/dilla-desktop/src/screens/dms/home.rs:132`, `clients/desktop/dilla-desktop/src/screens/dms/home.rs:153`
- The history switch: `clients/desktop/dilla-desktop/src/screens/dms/home.rs:305`
- A key fills in the channel for a search: `clients/desktop/dilla-desktop/src/screens/search/scope.rs:1`

- DM row shows the status, not the last message: `clients/desktop/dilla-desktop/src/screens/dms/home.rs:92`, `docs/user/getting-started.md:1032`
- The call is in the row's menu, not in the header: `clients/desktop/dilla-desktop/src/screens/shell.rs:2094`
- Activity is the mentions inbox; reminders and unread rows undrawn: `clients/desktop/dilla-desktop/src/screens/activity.rs:1`, `clients/desktop/dilla-desktop/src/screens/activity.rs:146`
- Search is on this device; messages from two characters: `clients/desktop/dilla-desktop/src/screens/search/mod.rs:350`, `clients/desktop/dilla-desktop/src/screens/search/providers.rs:653`

### Part 3, H: people, block, report, contact
- Unblock, and a list that cannot be read: `clients/desktop/dilla-desktop/src/screens/members/mod.rs:678`, `clients/desktop/dilla-desktop/src/screens/dms/privacy.rs:201`, `clients/desktop/dilla-desktop/src/screens/dms/privacy.rs:185`
- Your own status; its key is put together at run time: `clients/desktop/dilla-desktop/src/screens/user_panel.rs:142`, `clients/desktop/dilla-desktop/src/screens/user_panel.rs:166`; the failure: `clients/desktop/dilla-desktop/src/screens/user_panel.rs:399`
- Reports are read on the desktop by the host's administrators, not on the phone; the place and the readers are open in the moderation handoff: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1121`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:755`, `docs/design/moderation-handoff/README.md:418`, `docs/design/moderation-handoff/README.md:414`

- Profile card and person menu: `clients/desktop/dilla-desktop/src/screens/members/mod.rs:1154`, `clients/desktop/dilla-desktop/src/screens/members/mod.rs:1239`
- Blocking asks nothing first: `clients/desktop/dilla-desktop/src/screens/members/mod.rs:889`
- Blocks: DM leaves the list, still heard in voice, follow you with sync: `docs/user/getting-started.md:1823`, `docs/user/getting-started.md:1825`, `docs/user/getting-started.md:1827`
- The text in Settings that says otherwise: `clients/desktop/dilla-desktop/src/screens/dms/privacy.rs:181`
- What a report holds, who reads it: `internal/api/reports.go:49`, `docs/design/moderation-handoff/README.md:185`, `docs/design/moderation-handoff/README.md:193`, `docs/design/moderation-handoff/README.md:204`
- The time limit, DMs and groups only; a server's channel keeps a record: `docs/design/moderation-handoff/README.md:197`, `docs/design/moderation-handoff/README.md:199`, `docs/design/moderation-handoff/README.md:200`, `internal/store/message_origin.go:39`
- A deleted message cannot be reported any more (inferred there, not tested): `docs/design/moderation-handoff/README.md:195`
- Account deletion exists on the host, needs a fresh sign-in, keeps the username: `internal/api/accounts.go:387`, `internal/api/accounts.go:369`
- No contact field in the instance's public description (nothing named contact in the file): `internal/api/instance.go:1`

### Part 3, I: notifications
- Channels start at mentions, and the host cannot know who is mentioned: `clients/desktop/dilla-client/src/features/notify.rs:149`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:563`; Apple's permission, DMs and calls only until then: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:576`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1036`
- Encrypted on the way: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:590`
- Waits while another device is active; not taken back when read elsewhere: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:600`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:598`
- "New activity" after a restart: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:502`
- A click opens the conversation; none while that conversation is on screen: `clients/desktop/dilla-desktop/src/native/notifier.rs:639`, `clients/desktop/dilla-client/src/features/notify.rs:426`; the only words for a lost target are in search: `clients/desktop/dilla-desktop/src/screens/search/mod.rs:230`
- What an iPhone shows when it may not hide: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1036`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1039`; not sent while another device is active: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:600`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:605`
- Do Not Disturb stops all pushes, calls included: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:609`. On the desktop the banner of a call still shows in an open window; the notification and the sound do not: `docs/user/getting-started.md:1097`, `docs/user/getting-started.md:1098`, `clients/desktop/dilla-client/src/features/notify.rs:1210`, `clients/desktop/dilla-desktop/src/screens/ring/effects.rs:110`

- Who and where, never the text: November decision, still valid: `.superpowers/mobile-2026-12-25/progress.md:17`
- Desktop shows up to 200 characters: `clients/desktop/dilla-client/src/features/notify.rs:352`, `clients/desktop/dilla-desktop/src/native/notifier.rs:29`
- Settings and the refused state: `clients/desktop/dilla-desktop/src/screens/notify/mod.rs:512`, `clients/desktop/dilla-desktop/src/screens/notify/mod.rs:106`

### Part 3, J: voice
- Muted or deafened by a moderator: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:3067`, `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:3090`
- Joining failed; no microphone; a device not checked: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:2944`, `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:6922`, `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:1134`; a device that fails the check: `clients/desktop/dilla-desktop/src/screens/ring/mod.rs:432`
- Rejoining is only spoken: `clients/desktop/dilla-desktop/src/screens/shell.rs:2897`
- Networks that block calls: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:676`
- No system call screen for voice channels on an iPhone: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:666`

- One click opens; a double-click joins; “Join voice”: `clients/desktop/dilla-desktop/src/screens/channel_list.rs:392`, `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:7063`
- Panel states: `clients/desktop/dilla-desktop/src/screens/voice/panel.rs:118`
- Words on tiles: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:5026`
- What is said when a call ends: a moderator's move and disconnect, AFK, taken over: `clients/desktop/dilla-desktop/src/screens/ring/mod.rs:539`, `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:1094`; removed from the server: `clients/desktop/dilla-desktop/src/screens/diagnostics/removed.rs:30`; a lost connection or a closed call, no line: `docs/user/voice.md:719`
- Phones are never moved to AFK: `clients/desktop/dilla-desktop/src/screens/voice/afk.rs:9`, `docs/design/flows/14-layout-grammar-and-afk.md:9`
- Return to call in settings: `clients/desktop/dilla-desktop/src/screens/settings_host.rs:385`

### Part 3, K: DM calls
- Only DM calls ring, as a recommendation; the phone's own call list; a blocked caller; 30 seconds: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:632`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1068`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:659`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:656`
- A ring in a DM paused by a changed safety number is dropped without a word: `clients/desktop/dilla-client/src/features/ring.rs:122`
- A refused microphone on a locked phone, and an instance that needs an update or is signed out: raised by the review; nothing exists to cite

- Banner, answer, decline: `clients/desktop/dilla-desktop/src/screens/ring/mod.rs:6`
- 30 seconds; once in 15 seconds; no ringback; only a running app is reached: `docs/user/voice.md:459`, `docs/user/voice.md:469`, `docs/user/voice.md:449`, `docs/user/voice.md:461`
- The call's box over the conversation: `clients/desktop/dilla-desktop/src/screens/shell.rs:2098`
- No trace of a missed call: no text and no code found by searching for “missed”; see section 4
- Only DM calls ring; a call wake-up must show a call: `.superpowers/mobile-2026-12-25/recon-external.md:117`, `.superpowers/mobile-2026-12-25/recon-code.md:272`

### Part 3, L to N

- Quality tag, watcher count, crossed-out speaker: `clients/desktop/strings/stage.ts:94`, `docs/user/voice.md:434`
- Settings groups: `clients/desktop/strings/settingsRedesign.ts:5`
- Data versions always 0 and 0: `clients/desktop/dilla-desktop/src/screens/boot.rs:159`
- The update banner's button answers that no update is ready: `clients/desktop/dilla-desktop/src/screens/diagnostics/banner.rs:72`
- Password, second factors, backup codes: `clients/desktop/dilla-desktop/src/screens/factor/settings.rs:756`, `clients/desktop/dilla-desktop/src/screens/factor/settings.rs:528`, `clients/desktop/dilla-desktop/src/screens/factor/step_up.rs:334`, `clients/desktop/dilla-desktop/src/screens/factor/settings.rs:861`
- Rename a device: `clients/desktop/dilla-desktop/src/screens/user_settings/section.rs:955`, `clients/desktop/dilla-desktop/src/screens/user_settings/section.rs:959`
- Storage: only the backup's use, and only once the instance has refused an upload: `clients/desktop/dilla-desktop/src/screens/user_settings/sync.rs:116`
- Deleting an account does nothing about a server it owns (read in the code, not tried): `internal/api/accounts.go:387`, `internal/store/sqlite/sqlitedb/accounts.sql.go:287`
- Deleting an account: the page (to be built) until store readiness, then in the app: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:753`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:989`

### Part 4

- Banners: `clients/desktop/dilla-desktop/src/screens/diagnostics/banner.rs:147`, `clients/desktop/dilla-desktop/src/screens/diagnostics/banner.rs:182`
- Catching up costs several requests per conversation; 90 days: `.superpowers/mobile-2026-12-25/recon-code.md:124`
- One version at a time: `.superpowers/mobile-2026-12-25/progress.md:10`
- The safety number comes from the two people's identity keys, and a new device must carry the account's own: `protocol/03-identity.md:425`, `internal/api/devices.go:97`; nothing replaces an account's keys, only deletion clears them: `internal/store/sqlite/queries/accounts.sql:30`
- Changed safety numbers: banner and own-account banners: `clients/desktop/dilla-desktop/src/screens/dms/conversation.rs:81`, `clients/desktop/dilla-desktop/src/screens/dms/conversation.rs:54`
- The square code is shown: `clients/desktop/dilla-desktop/src/screens/dms/compare.rs:357`. That nothing can scan it rests on finding no code reader anywhere in the desktop app's source
- The recovery-data warning: in the guide, which says the app shows no warning, and in the state: `docs/user/getting-started.md:1321`, `clients/desktop/dilla-client/src/state/profile.rs:95`
- A full disk is only tested as a general start failure: `clients/desktop/dilla-desktop/src/screens/boot.rs:420`
- Screen-reader support: `clients/desktop/dilla-desktop-ui/src/a11y.rs:1`
- Server channels wait for the check for removed messages: `clients/desktop/dilla-client/src/client.rs:2723`, `docs/user/desktop.md:268`; the line: `clients/desktop/dilla-desktop/src/screens/timeline.rs:1282`. The rule on phones, the owner's to change: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:529`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1096`
- 90 days: out of the groups, not off the account, and it rejoins: `protocol/01-groups.md:331`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:538`
- Own account under another identity; nothing to compare: `clients/desktop/dilla-desktop/src/screens/dms/conversation.rs:54`, `clients/desktop/dilla-desktop/src/screens/dms/conversation.rs:83`
- No update ready: `clients/desktop/dilla-desktop/src/screens/diagnostics/banner.rs:34`
- Increased contrast: required by the spec: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:720`. The desktop: one theme, `clients/desktop/dilla-desktop/src/screens/user_settings/appearance.rs:10`; no code that reads the system's contrast setting was found. What changes when it is on is this brief's suggestion

### Part 5 (R1 to R15)
- Conventions marked "should", or "must by dilla's own rule" (finger size, text size): `docs/superpowers/specs/2026-12-25-native-mobile-design.md:720`
- Hiding a notification needs Apple's permission: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:96`
- No notification for a voice channel: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:632`

- R1: `.superpowers/mobile-2026-12-25/recon-external.md:265`
- R2, R3: `.superpowers/mobile-2026-12-25/recon-external.md:263`
- R4, R5: `.superpowers/mobile-2026-12-25/recon-external.md:266`
- R6: `.superpowers/mobile-2026-12-25/recon-external.md:264`
- R7: `.superpowers/mobile-2026-12-25/recon-external.md:276`
- R8 to R8c: `.superpowers/mobile-2026-12-25/recon-external.md:267`
- R9: `.superpowers/mobile-2026-12-25/recon-external.md:268`
- R10, R12: `.superpowers/mobile-2026-12-25/recon-external.md:270`
- R11: `.superpowers/mobile-2026-12-25/recon-external.md:124`
- R13: `.superpowers/mobile-2026-12-25/recon-external.md:275`
- R14: `.superpowers/mobile-2026-12-25/recon-external.md:271`
- R15: `.superpowers/mobile-2026-12-25/recon-external.md:272`
- Of the 16 constraints in the research, five change no screen and are left out: Apple's push key and relay, a demo account for reviewers, encryption paperwork, Android developer verification, F-Droid: `.superpowers/mobile-2026-12-25/recon-external.md:260`
- 5.2 Habits of each platform: general platform knowledge, not checked in this session (section 4)

### Part 6

- Q1, Q2, Q5, Q12: October's three tabs, before that four; one pane; rail of 56 beside the list; actions on tap; call bar: `docs/design/signal/README.md:319`, `docs/design/flows/12-phone-shell.md:3`, `docs/design/signal/README.md:328`, `docs/design/flows/12-phone-shell.md:21`
- Q9: 40 characters is arithmetic: JetBrains Mono is 0.6 em wide, so 7.8 px at 13 px, in about 310 px beside the picture
- Q19: icon looked at: `clients/desktop/assets/brand/icon.png`
- Q20: title formats: `clients/desktop/strings/en.ts:438`, `clients/desktop/dilla-client/src/features/notify.rs:352`

### Part 7

- Oldest systems: `.superpowers/mobile-2026-12-25/recon-external.md:217`
- Open decisions: `.superpowers/mobile-2026-12-25/recon-code.md:260`
- Recommended answers in 7.3: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1077`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1036`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:247`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1084`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1073`, `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1090`
- The system call screen and the call list: `docs/superpowers/specs/2026-12-25-native-mobile-design.md:1068`. The recommended answers on a light theme, smaller photos, reporting a person, answering from a notification, a line for a missed call, video on mobile data and scanning are this brief's own proposals; the spec does not settle them

## 2. Quoted texts and their keys

The table the app ships is `clients/desktop/dilla-desktop/src/strings.rs`, generated from `clients/desktop/strings/*.ts`; a key in `desktopOverrides.ts` replaces the same key elsewhere, so that line is given. A text with several keys lists them all; the first is not always the one on the screen named in the README.

| Text | Key and line |
|---|---|
| Your settings, read positions, blocks and verifications follow you to your other devices. | `sync.intro` sync.ts:4 |
| Your messages are backed up, so a new device can restore them. Only your recovery key opens the backup. | `sync.archiveIntro` sync.ts:21 |
| Regular | `workspace.density.regular` settingsWorkspace.ts:32 |
| Compact | `workspace.density.compact` settingsWorkspace.ts:33 |
| {n} new | `activity.newCount` activity.ts:11; `layout.row.new` layout.ts:21 |
| {count} replies | `thread.summary.other` thread.ts:5 |
| last {time} | `thread.summary.last` thread.ts:7 |
| Your people. | `HEADING_1`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:11` |
| Your instance. | `HEADING_2`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:12` |
| Connect to the Dilla address your community uses. Your account and conversations stay with that instance. | `LEAD`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:13` |
| Instance address | `ADDRESS_LABEL`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:14` |
| Invite link | `invite.link` en.ts:807; `onboarding.connect.invite` en.ts:199; `serverSettings.invites.link` serverSettings.ts:23 |
| Connect | `perm.connect` perm.ts:35 |
| Join | `join.submit` en.ts:369 |
| Your instances | `LIST_TITLE`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:22` |
| An instance you connect to will appear here. | `EMPTY`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:23` |
| Connect to {host}? | `CONFIRM_TITLE`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:34` |
| Only continue if you recognize this address. | `CONFIRM_DETAIL`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:36` |
| Could not connect. Enter a complete HTTPS instance address, then try again. | `ERROR_CONNECT`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:39` |
| Could not join. Paste a complete invite link, such as https://chat.example.com/i/code, then try again. | `ERROR_INVITE`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:42` |
| Sign in to {instance} | `signin.login.title` en.ts:259 |
| Use your Dilla username and password. | `signin.login.body` desktopOverrides.ts:137 |
| Enter your code | `factor.totp.titleSignup` factor.ts:16; `signin.totp.title` en.ts:267 |
| Six digits from your authenticator app. | `signin.totp.body` en.ts:268 |
| Sign in with a passkey | `factorSignin.usePasskey` factorSignin.ts:5 |
| Use a backup code | `factorSignin.backup.title` factorSignin.ts:20; `factorSignin.useBackup` factorSignin.ts:18 |
| Sign in with your identity provider | `factorSignin.oidc.submit` factorSignin.ts:3 |
| Waiting for your passkey… | `factor.passkey.working` factor.ts:34; `factorSignin.passkey.working` factorSignin.ts:9 |
| Finish signing in in your browser… | `factorSignin.oidc.working` factorSignin.ts:4 |
| That username and password did not work. | `signin.error.loginFailed` en.ts:283 |
| That code did not work. Sign in again with a fresh code. | `signin.error.totpFailed` en.ts:284 |
| Too many sign-in attempts. Try again in {seconds} s. | `signin.error.tooMany` en.ts:291 |
| The connection dropped. Check it and try again. | `factor.error.network` factor.ts:60; `signin.error.network` en.ts:294 |
| Add a second factor | `factor.choose.title` factor.ts:3 |
| Your account needs a second factor before you can continue. {instance} asks every account for one. | `factor.choose.required` factor.ts:6 |
| This account has no recovery data on {instance}. It was created before recovery existed, and its first device has not been online since. Open it there first. | `signin.error.noBackup` desktopOverrides.ts:53 |
| That passkey belongs to another account. | `factorSignin.passkey.otherAccount` factorSignin.ts:15 |
| {instance} does not know this passkey. It may belong to another account or another server. | `factorSignin.passkey.unknown` factorSignin.ts:16 |
| New account · step {n} of {total} | `onboarding.step` en.ts:193 |
| Join with an invite | `onboarding.connect.title` en.ts:196 |
| Paste the link someone sent you. | `onboarding.connect.body` en.ts:197 |
| Create your account | `onboarding.identity.title` en.ts:205 |
| at least 12 characters | `onboarding.identity.passwordPlaceholder` en.ts:209 |
| Save your recovery key | `onboarding.keys.title` en.ts:211 |
| Shown once. You need it to add another device. | `onboarding.keys.body` desktopOverrides.ts:50 |
| Print | `factor.codes.print` factor.ts:40; `onboarding.keys.print` en.ts:216 |
| Save as file | `onboarding.keys.save` en.ts:228 |
| I saved my recovery key somewhere safe | `onboarding.keys.acknowledge` en.ts:214 |
| Authenticator app | `factor.choose.app` factor.ts:8; `factorSettings.totp` factorSettings.ts:13 |
| Passkey | `factor.choose.passkey` factor.ts:10; `factorSettings.passkey` factorSettings.ts:21 |
| Setup key | `factor.totp.key` factor.ts:19 |
| You’re in | `onboarding.done.title` en.ts:236; `signin.done.title` en.ts:278 |
| Your account is ready. | `onboarding.done.body` en.ts:237 |
| I saved my backup codes somewhere safe | `onboarding.done.codesAck` en.ts:243 |
| {instance} is not taking new accounts | `onboarding.closed.title` en.ts:203 |
| This invite is expired, used up or unknown. Ask for a new one. | `onboarding.error.inviteInvalid` en.ts:248 |
| That username is taken. Try another. | `onboarding.error.usernameTaken` en.ts:250 |
| Use at least 12 characters. | `onboarding.error.passwordShort` en.ts:252; `settings.password.error.short` password.ts:19 |
| Touch ID, Windows Hello or a security key | `factor.choose.passkeyHint` factor.ts:11 |
| You are not in a server yet | `shell.noServer.title` en.ts:298 |
| Start a server and invite your friends, or join one with an invite someone sent you. | `shell.noServer.body` en.ts:299 |
| Start a server | `create.server.title` en.ts:768; `shell.noServer.create` en.ts:761 |
| Join a server | `join.title` en.ts:366; `layout.add.join` desktopOverrides.ts:89; `shell.noServer.action` en.ts:300 |
| Restoring your history | `restore.title` restore.ts:4 |
| {done} of {total} | `restore.progress` restore.ts:5 |
| Your history is restored. | `restore.done` restore.ts:6 |
| Some of your history couldn’t be restored. | `restore.gaps` restore.ts:7 |
| Dilla uses your microphone in encrypted calls. | `clients/desktop/dilla-desktop/src/native/permissions.rs:49` |
| Dilla uses your camera when you enable video in a call. | `clients/desktop/dilla-desktop/src/native/permissions.rs:53` |
| Add this device | `signin.key.title` desktopOverrides.ts:55 |
| This device is new. Paste your recovery key to read your conversations here. | `signin.key.body` desktopOverrides.ts:54 |
| {n} of 52 characters | `signin.key.hint` en.ts:275 |
| Add device | `signin.key.submit` desktopOverrides.ts:56 |
| Adding this device to your account… | `signin.key.working` desktopOverrides.ts:57 |
| A recovery key has 52 characters. | `signin.error.keyLength` en.ts:289 |
| This is not the recovery key of this account. Check every character. | `signin.error.wrongKey` en.ts:288 |
| That looks like a backup code, not the recovery key. This step needs the 52-character recovery key you saved when you created the account. | `signIn.key.isBackupCode` signInHint.ts:3 |
| This account already has as many devices as {instance} allows. Remove one in Settings on another device first. | `signin.error.deviceCap` en.ts:290 |
| Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again. | `enrol.expired` desktopOverrides.ts:34 |
| This device is now one of your devices. | `signin.done.body` desktopOverrides.ts:52 |
| Open Dilla | `factor.done.next` desktopOverrides.ts:130; `onboarding.done.next` desktopOverrides.ts:131; `signin.done.next` desktopOverrides.ts:135 |
| {n} online | `layout.sidebar.online` layout.ts:22; `shell.dms.online` en.ts:343 |
| {n} in voice | `layout.sidebar.inVoice` layout.ts:23; `voice.count` en.ts:586 |
| slow mode | `slow.badge` slow.ts:16 |
| You are no longer in {server}. | `removed.notice` moderation.ts:59 |
| Dismiss | `reminder.dismiss`; `shell.banner.dismiss` desktopOverrides.ts:86 |
| Mark as read | `shell.channels.markRead` en.ts:354 |
| Mute | `callStage.bar.mute` stage.ts:7; `notify.mute` en.ts:437; `search.action.mute` en.ts:151; `signalSettings.keyboard.mute` signalSettings.ts:62 |
| Pinned messages | `shell.pins.open` desktopOverrides.ts:85 |
| Copy link | `invite.copy` desktopOverrides.ts:92; `messages.link.copy` batch4.ts:50 |
| Notify: default | `signalSettings.menu.notifyDefault` signalSettings.ts:51 |
| Notify: all messages | `signalSettings.menu.notifyAll` signalSettings.ts:52 |
| Notify: mentions only | `signalSettings.menu.notifyMentions` signalSettings.ts:53 |
| Notify: nothing | `signalSettings.menu.notifyNothing` signalSettings.ts:54 |
| Mute server | `serverNotify.mute` serverNotify.ts:9; `signalSettings.menu.muteServer` signalSettings.ts:50 |
| Leave {server} | `settingsRedesign.danger.leave` settingsRedesign.ts:348 |
| You can rejoin with a new invite. | `settingsRedesign.danger.leaveHint` settingsRedesign.ts:350 |
| Leave {server}? | `admin.leave.title` admin.ts:257 |
| You leave every channel and call of {server}. To come back you need an invite. | `admin.leave.body` admin.ts:258; `settingsRedesign.danger.introLeave` settingsRedesign.ts:342 |
| Leave | `admin.leave.confirm` admin.ts:259; `callStage.bar.leave` stage.ts:14 |
| Could not leave ({code}). Try again. | `admin.leave.error.other` admin.ts:262 |
| You own {server}, so you cannot leave it. Hand it to another member or delete it. | `admin.leave.owner` admin.ts:261; `settingsRedesign.danger.introOwner` settingsRedesign.ts:341 |
| Remove this instance? | `REMOVE_TITLE`, `clients/desktop/dilla-desktop/src/screens/instances/copy.rs:27` |
| Add a server | `layout.add.title` desktopOverrides.ts:88; `layout.rail.add` desktopOverrides.ts:87 |
| New server | `layout.add.create` desktopOverrides.ts:90 |
| A server invite, as a code or a link. | `join.inviteHint` en.ts:368 |
| Joining… | `join.joining` en.ts:370 |
| This invite is expired, used up or unknown. | `join.error.invalid` en.ts:372 |
| This server does not let your account join. | `join.error.forbidden` en.ts:374 |
| This invite is for the instance, not for a server. Ask for a server invite. | `join.error.notCommunity` en.ts:373 |
| That is not an invite code. | `join.error.malformed` en.ts:375 |
| Could not join ({code}). Try again. | `join.error.other` en.ts:376 |
| Threads | `layout.header.threads` layout.ts:24 |
| today | `layout.log.today` layout.ts:16 |
| yesterday | `layout.log.yesterday` layout.ts:17 |
| New messages | `messages.newDivider` batch4.ts:4 |
| viewing older messages | `layout.log.older` layout.ts:14 |
| jump to present | `layout.log.jump` layout.ts:15 |
| Jump to first unread | `messages.jumpUnread` batch4.ts:5 |
| Load earlier | `shell.log.earlier` desktopOverrides.ts:83 |
| Welcome to #{channel} | `shell.log.welcome` en.ts:306 |
| loading messages… | `shell.log.loading` en.ts:302 |
| waiting for the connection… | `shell.log.waiting` en.ts:303 |
| nothing here yet. | `shell.log.emptyMade` en.ts:309 |
| nothing here yet. Messages sent before this device joined are not shown. | `shell.log.empty` desktopOverrides.ts:61 |
| sending… | `shell.message.pending` en.ts:312 |
| not sent | `shell.message.failed` en.ts:313 |
| retry | `shell.message.retry` en.ts:317 |
| discard | `shell.message.discard` en.ts:318 |
| edited | `shell.message.edited` en.ts:466 |
| pinned | `shell.message.pinned` en.ts:467 |
| message deleted | `shell.message.deleted` en.ts:316 |
| the original message was deleted | `shell.message.replyDeleted` en.ts:470 |
| This message could not be read on this device. | `shell.message.cannotRead` en.ts:315 |
| Blocked message — show | `block.collapsed` batch4.ts:15 |
| Shared by {name} | `history.sharedBy` sharedHistory.ts:4 |
| Some earlier messages weren’t shared | `history.gap` sharedHistory.ts:5 |
| Getting earlier messages… | `history.loading` sharedHistory.ts:7 |
| From your archive | `archive.label` archive.ts:4 |
| Delete this message? | `shell.delete.title` en.ts:501 |
| It is removed for everyone in this conversation, with its reactions and files. Copies someone already saved stay with them. This cannot be undone. | `shell.delete.body` en.ts:502 |
| {who} reacted with {emoji} | `shell.message.reactedWith` en.ts:479 |
| Save | `admin.channel.save` admin.ts:194; `admin.overview.save` admin.ts:30; `avatar.crop.save` avatars.ts:11; `botCommand.save` botCommand.ts:2; `devices.renameSave` en.ts:410; `emoji.dialog.save` emoji.ts:54; `roles.editor.save` roles.ts:36; `settings.editing.save`; `shell.lightbox.save` en.ts:578 |
| Close | `dialog.close` en.ts:192; `media.control.closePip` en.ts:722; `poll.dismiss`; `shell.lightbox.close` en.ts:577; `shell.pins.close` en.ts:548; `voice.stats.close` connectionStats.ts:11; `voice.unsupported.close` en.ts:690 |
| Open | `common.open` en.ts:212 (added after that commit) |
| Previous image | `shell.lightbox.previous` en.ts:579 |
| Next image | `shell.lightbox.next` en.ts:580 |
| This file is no longer available. | `history.attachmentExpired` sharedHistory.ts:6 |
| Dilla cannot play this file. | `media.error` desktopOverrides.ts:64 |
| too large to open here | `shell.attachment.tooLarge` desktopOverrides.ts:62 |
| Show a preview of links you write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it. | `previews.settingHelp` previews.ts:4 |
| Remove preview | `previews.dismiss` previews.ts:6 |
| Pinned in #{channel} | `shell.pins.title` en.ts:541 |
| Go to message | `shell.pins.jump` desktopOverrides.ts:84 |
| Unpin | `shell.message.unpin` desktopOverrides.ts:119 |
| Nothing is pinned here yet. | `shell.pins.empty` en.ts:543 |
| Message | `botCommand.announcement.message` botCommand.ts:9; `members.menu.message` members.ts:14; `settingsRedesign.newMembers.message` settingsRedesign.ts:314; `shell.dms.open` desktopOverrides.ts:124 |
| Replying to {name} | `shell.composer.replying` en.ts:527 |
| escape to cancel · enter to save | `shell.edit.hint` en.ts:524 |
| {n} left | `shell.composer.remaining` en.ts:321 |
| {n} bytes over the limit | `shell.composer.over` en.ts:322 |
| Slow mode is on. You can send again in {time}. | `slow.wait` slow.ts:14 |
| Only some people can post in #{name}. | `announce.readOnly` announce.ts:6 |
| You cannot send messages in #{name}. | `chperm.cannotSend` chperm.ts:35 |
| You cannot post messages in this community until {time}. | `shell.composer.timedOut` moderation.ts:56 |
| {name}’s safety number changed. Compare before sending. | `privacy.changedAlert` privacy.ts:33 |
| {name} is typing… | `typing.one` en.ts:171 |
| Several people are typing… | `typing.many` en.ts:172 |
| everyone in this channel | `shell.composer.mentionEveryone` en.ts:531 |
| Attach files (25 MB each) | `shell.composer.attach` en.ts:529 |
| Files over 25 MB can’t be sent | `shell.tray.overLimitToast` desktopOverrides.ts:63 |
| A message carries at most 10 files. | `shell.tray.tooMany` en.ts:564 |
| Waiting for uploads to finish | `shell.tray.notReady` en.ts:565 |
| reading | `shell.tray.reading` en.ts:552 |
| preparing | `shell.tray.preparing` en.ts:553 |
| uploading | `shell.tray.uploading` en.ts:554 |
| failed ({code}) | `shell.tray.failed` en.ts:556 |
| Over 25 MB | `shell.tray.overLimit` en.ts:561 |
| Thread | `thread.title` thread.ts:8 |
| Reply in thread | `thread.composer` thread.ts:10 |
| No replies yet. | `thread.noReplies` thread.ts:11 |
| No threads yet | `shell.thread.empty` en.ts:563; `thread.list.empty` thread.ts:13 |
| Reply to a message in a thread and it shows up here. | `thread.list.emptyHint` thread.ts:14 |
| The message that started this thread cannot be shown here. | `thread.rootMissing` thread.ts:18 |
| Direct messages | `shell.dms.title` en.ts:342 |
| {n} conversations | `shell.dms.count` en.ts:344 |
| No direct messages yet | `shell.dms.empty` desktopOverrides.ts:122 |
| Pick a conversation or start one | `home.empty.title` home.ts:5 |
| Direct messages stay between you and the people in them. | `home.empty.body` home.ts:6 |
| Message someone | `search.action.dm` en.ts:153; `shell.dms.new` desktopOverrides.ts:123; `shell.dms.newTitle` en.ts:348 |
| Pick a member of this server. | `shell.dms.newBody` en.ts:349 |
| Start group | `shell.dms.startGroup` batch4.ts:43 |
| A group holds up to {max} people, you included. | `shell.dms.groupLimit` batch4.ts:45 |
| No one else is in this server yet. Invite people first, then message them here. | `shell.dms.alone` en.ts:763 |
| This is the start of your conversation. | `shell.log.welcomeDmBody` en.ts:308 |
| Share this conversation’s history with people added later | `history.dmOptIn` sharedHistory.ts:14 |
| History is shared only if everyone here turns this on. | `history.dmOptIn.hint` sharedHistory.ts:15 |
| Activity | `activity.title` activity.ts:4 |
| mentioned you: {text} | `activity.mention` activity.ts:7 |
| Show older mentions | `activity.more` batch4.ts:11 |
| Nothing new. Mentions and direct messages show up here. | `activity.empty` activity.ts:6 |
| Direct message | `activity.dm` activity.ts:9 |
| Search channels, people and messages | `search.placeholder` en.ts:137 |
| Channels | `admin.channels.title` admin.ts:164; `search.group.channels` en.ts:143; `settingsRedesign.bot.group.channels` settingsRedesign.ts:280; `shell.composer.channelsTitle` en.ts:539; `workspace.channels` settingsWorkspace.ts:20 |
| People | `search.group.people` en.ts:144; `settingsRedesign.nav.group.people` settingsRedesign.ts:10; `settingsRedesign.safety.group.people` settingsRedesign.ts:139; `workspace.group.people` settingsWorkspace.ts:8 |
| Settings | `search.group.settings` en.ts:146; `settings.title` en.ts:377 |
| Messages | `search.group` en.ts:142 |
| Actions | `search.group.actions` en.ts:145; `workspace.group.actions` settingsWorkspace.ts:11 |
| Searches messages held on this device | `search.note` desktopOverrides.ts:23 |
| Searching your messages | `search.loading` en.ts:156 |
| Nothing on this device matches “{query}”. | `search.empty` desktopOverrides.ts:24 |
| That message is no longer available | `search.unavailable` en.ts:155 |
| Loading members… | `members.loading` members.ts:31; `settingsRedesign.state.loading.members` settingsRedesign.ts:51 |
| Block | `block.block` batch4.ts:13 |
| online | `layout.members.online` layout.ts:3; `presence.online` members.ts:8; `serverSettings.bot.online` serverSettings.ts:42 |
| idle | `presence.idle` members.ts:9 |
| do not disturb | `presence.dnd` members.ts:10 |
| offline | `layout.members.offline` layout.ts:4; `presence.offline` members.ts:12; `serverSettings.bot.offline` serverSettings.ts:43 |
| invisible | `presence.invisible` members.ts:11 |
| Could not change your status. Try again. | `presence.error` members.ts:13 |
| {name} is blocked. | `block.blocked` batch4.ts:18 |
| Blocked people can’t ring you, and their messages don’t notify you or count as unread. They are not told. This list is kept on this device only. | `block.listBody` batch4.ts:17 |
| You haven’t blocked anyone. | `settingsRedesign.privacy.blockedEmpty` settingsRedesign.ts:137 |
| Unblock | `block.unblock` batch4.ts:14 |
| {name} is unblocked. | `block.unblocked` batch4.ts:19 |
| This device could not read your blocked list, so no blocks apply right now. Restart Dilla to read it again. | `block.listUnreadable` batch4.ts:16 |
| #{channel} · {server} | `notify.title.channel` en.ts:438 |
| Notify me for | `notify.server.hint` en.ts:442; `settingsRedesign.notify.mode` settingsRedesign.ts:86 |
| All | `history.setting.all` sharedHistory.ts:12; `notify.mode.all` en.ts:444 |
| Mentions | `nav.mentions` batch4.ts:9; `notify.mode.mentions` en.ts:445; `serverNotify.mode.mentions` serverNotify.ts:7 |
| Nothing | `notify.mode.nothing` en.ts:446; `serverNotify.mode.nothing` serverNotify.ts:8; `voice.stats.held.none` connectionStats.ts:56 |
| @everyone and @here | `notify.everyone.label` en.ts:447 |
| Desktop notifications | `notify.desktop.label` en.ts:449; `notify.permission.label` en.ts:430 |
| Only while Dilla is running | `notify.desktop.hint` desktopOverrides.ts:66 |
| Blocked by the system. Allow notifications for Dilla in the system settings. | `notify.permission.denied` desktopOverrides.ts:67 |
| Nobody is here yet | `callStage.preview.nobody` stage.ts:24 |
| {name} is here | `callStage.preview.one` stage.ts:21 |
| {names} are here | `callStage.preview.many` stage.ts:22 |
| Join voice | `callStage.preview.join` stage.ts:20 |
| This voice is full. | `voice.full` en.ts:682 |
| That voice channel is gone, or you can no longer see it. | `voice.gone` en.ts:684 |
| {name}’s safety number changed. Compare safety numbers in Privacy before joining. | `voice.blockedChanged` desktopOverrides.ts:108 |
| A device in this voice failed the identity check. Joining is paused until it is removed. | `voice.blockedJoin` en.ts:669 |
| Could not join voice. Try again. | `voice.failed` en.ts:685 |
| Deafen | `callStage.bar.deafen` stage.ts:9; `signalSettings.keyboard.deafen` signalSettings.ts:64 |
| Camera | `callStage.bar.camera` stage.ts:11 |
| Share | `callStage.bar.share` stage.ts:12 |
| Connecting… | `voice.dock.connecting` strings.test.ts:175 |
| Voice connected | `voice.dock.connected` strings.test.ts:176 |
| Weak connection | `voice.dock.weak` strings.test.ts:177 |
| Bad connection | `voice.dock.bad` strings.test.ts:178 |
| Call paused | `voice.dock.pausedLabel` strings.test.ts:179 |
| connecting | `voice.state.connecting` en.ts:643; `voice.why.joining` en.ts:633 |
| not heard yet | `voice.state.notHeard` en.ts:641 |
| unverified stream | `voice.state.unverified` en.ts:642 |
| User volume | `callStage.menu.volume` stage.ts:28 |
| Mute for me | `callStage.menu.muteForMe` stage.ts:31 |
| Profile | `members.menu.profile` members.ts:15; `profile.title` profile.ts:3; `settings.nav.profile` profile.ts:2; `workspace.profile` settingsWorkspace.ts:12 |
| Muted by a moderator | `voiceMod.mutedMarker` batch4.ts:27 |
| Deafened by a moderator | `voiceMod.deafenedMarker` batch4.ts:28 |
| No microphone found. You can listen. | `voice.micMissing` en.ts:688 |
| The microphone could not be connected. You can listen. | `voice.micFailed` en.ts:689 |
| The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk. | `voice.micDenied` desktopOverrides.ts:74 |
| {name}’s safety number changed, so this call is paused for you: nothing you say is sent and nothing is played. Compare safety numbers in Privacy to continue, or wait until {name} leaves. | `voice.paused` desktopOverrides.ts:109 |
| A device in this call could not be checked yet, so this call is paused for you: nothing you say is sent and nothing is played. It continues once the check is done. | `voice.held` en.ts:675 |
| A moderator moved you to {room}. | `voiceMod.moved` batch4.ts:29 |
| A moderator disconnected you. | `voiceMod.disconnected` batch4.ts:30 |
| Voice moved to your other device. | `afk.takenOver` afk.ts:26 |
| You went AFK on another device. | `afk.elsewhere` afk.ts:25 |
| Rejoining {where}. This can take up to 30 seconds. | `voice.announce.rejoining` en.ts:649 |
| After {minutes} minutes without transmitting in voice, a computer is moved here. Phones are never moved. | `afk.explain` afk.ts:21 |
| Return to call | `settingsRedesign.call.return` settingsRedesign.ts:47 |
| {name} is calling | `call.ring.incoming` en.ts:692; `call.ring.notifyTitle` en.ts:696 |
| answer | `call.ring.answer` en.ts:694 |
| decline | `call.ring.decline` en.ts:695 |
| {name} is calling. Answering leaves {where}. | `call.ring.busy` en.ts:693 |
| ringing {names} | `call.outgoing.ringing` en.ts:698 |
| {name} declined. | `call.outgoing.declined` en.ts:699 |
| No answer. | `call.outgoing.noAnswer` en.ts:700 |
| {names} not rung: called too recently. | `call.outgoing.notRung` en.ts:701 |
| {name} · screen | `callStage.screenOf` stage.ts:17 |
| Grid | `callStage.grid` stage.ts:6 |
| Stream volume | `callStage.menu.streamVolume` stage.ts:29 |
| Account | `settingsRedesign.nav.group.account` settingsRedesign.ts:5 |
| App | `devices.tier.native` en.ts:387; `settingsRedesign.nav.group.app` settingsRedesign.ts:6 |
| Privacy & safety | `settingsRedesign.nav.group.privacy` settingsRedesign.ts:7 |
| Support | `settingsRedesign.nav.group.support` settingsRedesign.ts:8 |
| Search settings | `settingsRedesign.search.placeholder` settingsRedesign.ts:30 |
| Saved | `settingsRedesign.draft.saved` settingsRedesign.ts:38; `settingsRedesign.row.saved` settingsRedesign.ts:40 |
| Keyboard | `keyboard.title` en.ts:131; `settings.nav.keyboard` en.ts:126; `workspace.keyboard` settingsWorkspace.ts:16 |
| Display name | `profile.display.label` profile.ts:9 |
| Status message | `profile.status.label` profile.ts:10 |
| Bio | `profile.bio.label` profile.ts:11 |
| Name, status and bio are stored readable by the host, unlike messages. | `profile.footnote` profile.ts:6 |
| Password | `factorSettings.password` factorSettings.ts:10; `factorSettings.stepUp.password` factorSettings.ts:45; `onboarding.identity.password` en.ts:208; `settingsRedesign.signin.group.password` settingsRedesign.ts:64; `signin.login.password` en.ts:263 |
| Second factors | `settingsRedesign.signin.group.factors` settingsRedesign.ts:65 |
| Backup codes | `factor.codes.label` factor.ts:39; `factorSettings.codes` factorSettings.ts:25 |
| {count} of 10 left | `factorSettings.codes.other` factorSettings.ts:27 |
| This device | `devices.thisBrowser` desktopOverrides.ts:27; `settingsRedesign.devices.group.this` settingsRedesign.ts:72; `settingsRedesign.notify.group.device` settingsRedesign.ts:84 |
| Other devices | `settingsRedesign.devices.group.other` settingsRedesign.ts:73 |
| Rename | `devices.rename` en.ts:405; `serverSettings.bot.menu.rename` serverSettings.ts:52 |
| Remove | `avatar.remove` avatars.ts:7; `devices.confirmRevoke` en.ts:422; `devices.revoke` en.ts:404; `emoji.remove` emoji.ts:46; `factorSettings.passkeys.remove` factorSettings.ts:23; `factorSettings.removeConfirm` factorSettings.ts:37; `factorSettings.totp.remove` factorSettings.ts:17; `settingsRedesign.emojiGifs.remove` settingsRedesign.ts:204; `shell.moderation.removeConfirm` en.ts:507; `shell.tray.removeTip` en.ts:560 |
| Removing a device signs it out everywhere and needs your recovery key. | `settingsRedesign.devices.other.note` settingsRedesign.ts:75 |
| Sync | `settingsRedesign.devices.group.sync` settingsRedesign.ts:74; `settingsRedesign.sync.label` settingsRedesign.ts:79 |
| History backup | `sync.archive` sync.ts:20 |
| This device is removed from your account and its data here is cleared. You can sign in again later with your password and recovery key. Enter the key to confirm. | `devices.signOutBody` desktopOverrides.ts:33 |
| Microphone test | `settingsRedesign.voice.micTest` settingsRedesign.ts:101 |
| Input mode | `settings.voice.mode` en.ts:728; `signalSettings.voice.inputMode` signalSettings.ts:4 |
| Noise suppression | `settings.voice.noise` en.ts:736; `voice.stats.row.noise` connectionStats.ts:43 |
| Call sounds | `settings.sound.voice` en.ts:748 |
| Ring for calls | `settings.sound.ring` en.ts:749 |
| Density | `workspace.density` settingsWorkspace.ts:31 |
| Animations | `settingsRedesign.appearance.animations` settingsRedesign.ts:129 |
| Match system | `settingsRedesign.appearance.animations.system` settingsRedesign.ts:130 |
| Reduce | `settingsRedesign.appearance.animations.reduce` settingsRedesign.ts:131 |
| Full | `settingsRedesign.appearance.animations.full` settingsRedesign.ts:132 |
| Blocked people | `settingsRedesign.privacy.group.blocked` settingsRedesign.ts:136 |
| Verified | `privacy.state.verified` privacy.ts:30 |
| Not compared yet | `privacy.state.notCompared` privacy.ts:31 |
| Compare | `settingsRedesign.safety.compare` settingsRedesign.ts:142 |
| {used} of {quota} used | `sync.archiveUsage` sync.ts:22 |
| Confirm it is you | `factorSettings.stepUp.title` factorSettings.ts:43 |
| Type your password to change how you sign in. | `factorSettings.stepUp.body`, a phone-only word: `clients/phone-core/design/words.json` (no longer a desktop key) |
| That password did not work. | `factorSettings.stepUp.failed` factorSettings.ts:50; `settings.password.error.wrong` password.ts:21 |
| That took too long. Confirm it is you again. | `factorSettings.stepUp.expired` factorSettings.ts:51 |
| Change your password | `settings.password.titleChange` password.ts:5 |
| Current password | `settings.password.old` password.ts:10 |
| New password | `settings.password.new` password.ts:11 |
| New password again | `settings.password.confirm` password.ts:13 |
| Signing in on a new device will ask for the new password. Devices that are already set up do not ask again. | `settings.password.bodyChange` desktopOverrides.ts:42 |
| Password changed. | `settings.password.changed` password.ts:24 |
| The two passwords do not match. | `settings.password.error.mismatch` password.ts:20 |
| Set a password | `settings.password.titleSet` password.ts:6 |
| Add authenticator app | `factorSettings.totp.add` factorSettings.ts:16 |
| Add passkey | `factor.passkey.submit` factor.ts:33; `factorSettings.passkeys.add` factorSettings.ts:22 |
| Remove the authenticator app? | `factorSettings.removeTitle.totp` factorSettings.ts:34 |
| Remove {name}? | `factorSettings.removeTitle.passkey` factorSettings.ts:35; `soundboard.remove.title` soundboard.ts:58 |
| You can no longer sign in on a new device with it. Devices that are already set up keep working. | `factorSettings.removeBody` desktopOverrides.ts:41 |
| This is your only second factor. Add another one before you remove it. | `factorSettings.only` factorSettings.ts:33 |
| Make new backup codes? | `factorSettings.codes.makeTitle` factorSettings.ts:30; `settingsRedesign.signin.newCodes.title` settingsRedesign.ts:68 |
| Your old backup codes stop working at once. | `factorSettings.codes.makeBody` factorSettings.ts:31 |
| Your new backup codes | `factorSettings.codes.newTitle` factorSettings.ts:59 |
| No backup codes left. Make new ones so you are not locked out. | `factorSettings.codes.none` factorSettings.ts:28 |
| Device name | `devices.renameLabel` en.ts:408 |
| The server can read this, like your display name. | `devices.renameServerReads` en.ts:409 |
| Starting Dilla | `boot.loading.status` desktopOverrides.ts:127 |
| Dilla could not start | `boot.error.status` desktopOverrides.ts:126 |
| Reload | `boot.error.action` en.ts:189; `boot.storeNewer.action` storeNewer.ts:6 |
| This device can no longer open its saved data | `boot.storeLost.status` desktopOverrides.ts:16 |
| Reset this device | `boot.storeLost.action` desktopOverrides.ts:18 |
| This version of Dilla is too old for the data saved on this device | `boot.storeNewer.status` desktopOverrides.ts:21 |
| That did not work ({code}). Try again. | `admin.invites.error.other` admin.ts:237; `factor.error.other` factor.ts:63; `factorSettings.error.other` factorSettings.ts:54; `mod.error.other` moderation.ts:57; `roles.assign.error.other` roles.ts:81; `settings.error.other` en.ts:428; `settings.password.error.other` password.ts:23; `shell.banner.commandError` desktopOverrides.ts:60 |
| Couldn’t reach the server. Try again. | `shell.banner.unreachable` en.ts:327 |
| Offline. Reconnecting… | `nav.link.offline` nav.ts:6 |
| Connecting to {node}… | `nav.link.connecting` nav.ts:7 |
| This server needs a newer client. Update the app. | `shell.banner.clientTooOld` desktopOverrides.ts:59 |
| Update Dilla to continue | `update.required` desktopOverrides.ts:138 |
| Update | `update.requiredAction` en.ts:330 |
| No update is ready for this app yet. Try again later. | `update.requiredUnavailable` en.ts:332 |
| This server needs an update before this app can connect. Ask its admin. | `shell.banner.instanceTooOld` en.ts:325 |
| This device was signed out | `boot.revoked.status` desktopOverrides.ts:11 |
| Your account no longer accepts this device. Ask the host if you did not expect this. To start over here, forget this device. | `boot.revoked.detail` desktopOverrides.ts:12 |
| Forget this device | `boot.revoked.action` desktopOverrides.ts:13; `devices.forget` desktopOverrides.ts:29 |
| Safety number changed | `privacy.state.changed` privacy.ts:32 |
| Copy number | `privacy.copy` privacy.ts:13 |
| Show QR code | `privacy.showQr` desktopOverrides.ts:101 |
| Yes, all 12 blocks match | `privacy.confirm` privacy.ts:20 |
| Mark as verified | `privacy.verify` desktopOverrides.ts:81 |
| A device that is not on your device list is using your account in some conversations. Sending is paused there. Remove it in Devices. | `privacy.ownUnlisted` privacy.ts:45 |
| A device using your account under a different identity is in some of your conversations. Sending is paused there. Open Devices and remove any device you don’t recognise. | `privacy.ownChanged` privacy.ts:44 |
| Open devices | `privacy.ownAction` privacy.ts:46 |
| This contact’s safety number changed, but no device list shows the new key, so there is nothing to compare yet. Sending is paused where their changed device is a member until it’s removed. | `privacy.changedNoKey` desktopOverrides.ts:106 |
| First seen here — not verified | `privacy.firstSeenLabel` privacy.ts:22 |
| Connecting to {where}. | `voice.announce.connecting` strings.test.ts:188 |
| Voice connected. | `voice.announce.connected` strings.test.ts:189 |
| Microphone muted. | `voice.announce.muted` en.ts:650 |
| You left {where}. | `voice.announce.left` en.ts:648 |
| Read the recovery key aloud | `readAloud.recoveryKey` en.ts:219 |
| Search or jump to… | `topbar.search` en.ts:130 |

All 378 were compared by script with the table at `5c5099f9c`.

Not in the table: “Message #general” (the field's placeholder) is put together in code: `clients/desktop/dilla-desktop/src/screens/composer.rs:1459`. The words “LIVE” and the quality such as 1080p60 are drawn as tags: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:92`, `clients/desktop/strings/stage.ts:94`.

## 3. Pictures

All 64 were opened and looked at on 2026-12-25; the one that changed since then (`voice-settings-section.png`) was opened again. People shown: Ada, Mira, Björn, Lin, Sam, Kari, Liv, Sven. Servers: Midgard Crew, Bridge Watch, Vanaheim. Hosts: `dilla.test`, `valheim.example`, `docs.example`. Keys and codes shown are fixture values. No real name, address or host was seen. The numbering is that of README 7.4.

- S01 `docs/user/screenshots/gpui-shell-conversation.png`
- S02 `docs/user/screenshots/shell-rail-icons.png`
- S03 `docs/user/screenshots/shell-categories.png`
- S04 `docs/user/screenshots/shell-reconnecting.png`
- S05 `docs/user/screenshots/shell-removed.png`
- S06 `docs/user/screenshots/create-rail-menu.png`
- S07 `docs/user/screenshots/create-empty.png`
- S08 `docs/user/screenshots/sign-in-form.png`
- S09 `docs/user/screenshots/sign-in-factor.png`
- S10 `docs/user/screenshots/sign-in-key.png`
- S11 `docs/user/screenshots/sign-in-done.png`
- S12 `docs/user/screenshots/sign-in-welcome.png`
- S13 `docs/user/screenshots/onboarding-identity.png`
- S14 `docs/user/screenshots/gpui-onboarding-recovery-key.png`
- S15 `docs/user/screenshots/factor-choose.png`
- S16 `docs/user/screenshots/factor-app.png`
- S17 `docs/user/screenshots/onboarding-done.png`
- S18 `docs/user/screenshots/onboarding-restoring.png`
- S19 `docs/user/screenshots/messages-conversation-actions.png`
- S20 `docs/design/moderation-handoff/shots/message-menu.png`
- S21 `docs/user/screenshots/messages-edit.png`
- S22 `docs/user/screenshots/messages-mention.png`
- S23 `docs/user/screenshots/messages-pins.png`
- S24 `docs/user/screenshots/messages-new-divider.png`
- S25 `docs/user/screenshots/messages-shared-history.png`
- S26 `docs/user/screenshots/reactions-who-reacted.png`
- S27 `docs/user/screenshots/emoji-picker.png`
- S28 `docs/user/screenshots/attachments-cards.png`
- S29 `docs/user/screenshots/attachments-lightbox.png`
- S30 `docs/user/screenshots/attachments-media-player.png`
- S31 `docs/user/screenshots/link-preview-card.png`
- S32 `docs/user/screenshots/spoiler-hidden.png`
- S33 `docs/user/screenshots/gpui-thread-open.png`
- S34 `docs/user/screenshots/threads-command-list.png`
- S35 `docs/user/screenshots/dms-picker-group.png`
- S36 `docs/user/screenshots/dms-home.png`
- S37 `docs/user/screenshots/dms-conversation.png`
- S38 `docs/user/screenshots/dms-identity-changed.png`
- S39 `docs/user/screenshots/activity-inbox.png`
- S40 `docs/user/screenshots/notify-unread-badge.png`
- S41 `docs/user/screenshots/notify-settings.png`
- S42 `docs/user/screenshots/gpui-search.png`
- S43 `docs/user/screenshots/members-pictures.png`
- S44 `docs/user/screenshots/members-profile-card-native.png`
- S45 `docs/user/screenshots/user-settings-privacy-blocked.png`
- S46 `docs/user/screenshots/privacy-section.png`
- S47 `docs/user/screenshots/privacy-compare.png`
- S48 `docs/design/voice-room-handoff/shots/voice-channel-not-joined.png`
- S49 `docs/user/screenshots/gpui-voice-stage.png`
- S50 `docs/user/screenshots/voice-stage-group.png`
- S51 `docs/design/voice-room-handoff/shots/stage-tile-states.png`
- S52 `docs/user/screenshots/voice-dock.png`
- S53 `docs/user/screenshots/voice-join-blocked.png`
- S54 `docs/user/screenshots/ring-afk.png`
- S55 `docs/user/screenshots/ring-banner.png`
- S56 `docs/user/screenshots/share-watching-count.png`
- S57 `docs/user/screenshots/user-settings-profile-picture.png`
- S58 `docs/user/screenshots/user-settings-sign-in.png`
- S59 `docs/user/screenshots/user-settings-devices-named.png`
- S60 `docs/user/screenshots/user-settings-sync-on.png`
- S61 `docs/user/screenshots/user-settings-devices-sign-out-named.png`
- S62 `docs/user/screenshots/voice-settings-section.png`
- S63 `docs/user/screenshots/diagnostics-section.png`
- S64 `clients/desktop/assets/brand/icon.png`

## 4. Not verified

- The words for sharing, pickers, sheets, target sizes, icon shapes and edge-to-edge in README 5.2 are general platform knowledge. They were not checked against Apple's or Google's pages in this session (no network).
- What the system lets an app show on the incoming-call screen (Q14) is described from general knowledge. The research confirms only that a call screen must be shown.
- "The desktop leaves no trace of a missed call" rests on finding no text and no code for it, and on the guide not mentioning one.
- "The desktop follows no system text size" and "no screen for a full disk" rest on finding nothing, not on a statement.
- "Blocks follow you with sync" and "this list is kept on this device only" contradict each other. The user guide and the sync text agree with the first, so the README calls the second out of date.
- Nothing has been built for a phone. The research judged calls on phones feasible by reusing the desktop's call code. It was written before the owner chose to write everything but the encryption core for each platform, so that judgement does not cover the chosen way.
- Platform rules come from the research note of the day and were not read again at the source.
- Whether Android needs its own questions for Bluetooth headsets and for full-screen calls was not looked up. The README marks both "builders to confirm".
- What becomes of a server whose owner deletes the account: the code shows no step for it. It was not tried.
- That a device rejoins by itself after 90 days is the protocol's statement; the client's code for it was not followed.
- That a deleted message can no longer be reported is inferred in the moderation handoff from two facts, not tested.
- Whose terms a person would accept, and whether the text on a card in the store covers it, was not researched.

## 5. Written but not drawn

Each key was searched for as a whole, and against every key pattern the code fills in at run time (`presence.{}`, `shell.tray.{}`, `perm.{}` and so on: 58 patterns, plus parts that end in a dot). Tests were left out. The first version of this list missed the run-time keys and wrongly named the four upload stages.

- `voice.disconnected`, `voice.ended`, `voice.removed`, `voice.removedNotMember`, `voice.leftWhileAway`, `voice.resumed`
- `activity.mentionOne`, `activity.mentionMany`, `activity.reminder`; `home.tab`; `shell.tabs.*` (labels of the desktop sidebar, not phone tabs)
- `devices.rootMismatch`, `privacy.firstSeenLabel`, `privacy.verifiedLabel`, `signin.error.noBackupState`
- `notify.permission.ask`, `appearance.theme.*`, `profile.card.about`, `layout.profile.roles`, `.you`, `.owner`, `.formerMember`, `members.region`
