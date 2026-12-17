# Dilla settings redesign: design return

For: Claude Code, working in `dilla-chat/dilla`. From: Claude Design, for Jonas. Date: 2026-12-17.
Answers the brief `settings-handoff/README.md` (state: branch `feat/emoji-previews`, desktop alpha.42).

Jonas has seen the personal side and the grouping and asked for the rest to be built out. He has **not** yet
answered the open decisions in section 11. Ask him those before planning.

## 0. What is in this bundle

| path | what |
|---|---|
| `prototypes/user-settings.html` | the whole settings frame, opened on the personal side. Self-contained, keyboard operable |
| `prototypes/server-settings.html` | the same frame opened on the server side (same file, different start) |
| `prototypes/dialogs.html`, `states.html`, `grouping.html` | static sheets: every dialog, the non-happy-path states, the nav before and after |
| `shots/you-*.png`, `shots/server-*.png` | one full-height render per section, 1280 px wide |
| `shots/dialogs.png`, `shots/states.png`, `shots/grouping.png` | renders of the three sheets |
| **`METRICS.md`** | **every padding, gap, size, radius and position, in px. Build the layout from this** |
| `shots/measurements.png`, `prototypes/measurements.html` | the same numbers drawn on the real components (yellow = padding, red = gap, dashed blue = size) |
| `shots/server-05-roles.png`, `-05b-roles-all-open.png`, `-05c-roles-all-closed.png` | the role editor's accordions: default, all open, all closed |

The prototypes are **design references, not code to port**. Take values and behaviour from them; build with the
client's own components. In the prototype: the switch at the top of the column changes audience; search works with
word-start matching; switches, segmented controls and sliders work; typing in a text field raises the draft bar;
leaving with a draft asks; Esc closes a menu, then clears search, then closes (asking if there is a draft). To
see another role or the in-call bar, edit `window.DC_PROPS` near the end of the file (`role`: `Owner` |
`Moderator` | `Member`; `inCall`: `true`). Not in the prototype: scrolling to and ringing a search result's row,
the dialogs (they are on the dialogs sheet), and the loading, empty and error states (on the states sheet).

Where this document and a prototype disagree, this document wins.

## 1. The decisions, in one screen

1. **Two lists, one frame.** The side column shows either *your* settings or *one server's*, never both. A two-part
   switch at the top ("You" | "{Server}") moves between them. Opening from the gear or Ctrl+, starts on You;
   opening from the server menu starts on that server. This is the brief's Option B with lighter merges.
2. **Named groups** in both lists (section 2).
3. **One row grammar** (section 3): label, hint, control. No icon tiles in rows; icons stay in the nav only.
4. **One save rule** (section 4): a choice applies at once and says "Saved" in its row; typed text and the Bot's
   capability set wait in a draft bar with Save and Reset.
5. **One destructive pattern** (section 7): always a confirm, red, never first focus; whole-server actions live in
   a "Danger zone" in the last, red nav item.
6. **Search in the frame** (section 8), in the slot the frame already has.
7. **One home for each split setting**: push to talk, call sounds, DJ, leave server, releases channel, updates.
8. **No hidden actions**: everything that was right-click only has a visible, focusable button.

## 2. Nav tree

Side column: 240 px. From the top: identity block, audience switch, search field, the list, and (You only) the
version line. One tab stop for the list; Up/Down/Home/End move focus, Enter/Space choose (C1).

```
YOU                                   icon            notes
  Account
    Profile                           user
    Sign-in                           lock
    Devices & sync                    monitor         merges Devices + Sync
  App
    Notifications                     bell
    Voice & audio                     mic             gains Sounds; only home of the push-to-talk key
    Keyboard                          keyboard
    Appearance                        eye
  Privacy & safety
    Privacy                           eye-off         consent switches + Blocked people
    Safety numbers                    shield-check    the contact list, split out of Privacy
  Support
    About & updates                   info            new: version, updates, start at login
    Diagnostics                       activity

{SERVER}                              icon            who sees it (unchanged gating)
  Server
    Overview                          server          manage server
    Channels                          hash            manage channels
    Emoji & GIFs                      smile           manage server         merges Emoji + GIFs
  People
    Members                           users           everyone
    Roles                             shield          manage roles
    Self-service roles                user-check      everyone
    Invites                           link            create invites
  Bot
    Bot                               bot             manage server
    Music                             music           manage server
    New members                       user-plus       manage server (join role part also needs manage roles)
  Moderation
    Bans                              ban             ban members
    Moderation log                    list            view audit log
  ───────────
    Ownership                         crown, red      owner only
    Leave server                      log-out, red    everyone but the owner
```

- A group whose items are all hidden is not drawn (see `shots/states.png`, "What a member sees").
- The identity block on the server side shows the server's icon, its name in DM Serif Display Italic, and
  "Server settings · {owner | moderator | member}".
- Wide sections (920 px column, was 1024): Channels, Members, Roles, Bans, Moderation log. Privacy and
  Diagnostics no longer need it.
- "Welcome messages" + "Join roles" become **New members**. If the person has manage server but not manage roles,
  the Join role group shows its control off with the reason "You need Manage roles to change this."

## 3. Frame and row grammar

Tokens only (Appendix A of the brief). Values below are the ones in the prototypes. The complete list of
measurements is in `METRICS.md`; this section explains what changed and why.

**Frame.** Unchanged: full window on `bg`, grid max 1280 px, side column 240 px with a `hairline` right border,
close button 36 px circle at 22/16 with "ESC". Changed:

| part | was | now |
|---|---|---|
| side column padding | 28 / 14 | 20 / 12 / 12, 12 px between its blocks |
| nav item | 34 px | 32 px, same radius 6, same current style (`surface-hi`, 2 px `accent` bar) |
| nav group heading | none drawn | `text-micro` uppercase, `fg-3`, 14 px above, 6 px below |
| content padding | 36 / 40 / 60 | 36 top, 44 left, 96 right (clears the close button), 110 bottom (clears the draft bar) |
| content column | 720 / 1024 | 720 / 920 |
| section header | title, optional intro | group name as a `text-micro` crumb, title `text-heading` 700, intro `text-ui` in `fg-2`. **Every section has an intro.** |
| block rhythm | 22 under header, 14 between | 22 under the header, **28 between groups**, 8 between a group's heading and its card, 12 between two cards of one group |

**Group.** A `text-micro` uppercase heading in `fg-2` (outside the card), an optional right slot on the same line
(a count, a select, an "Add" button), an optional one-line note in `fg-2` under the heading, then one or more
cards. Card: `surface`, 1 px `hairline-2`, radius `r-xl` 10, rows divided by `hairline`.

**Row.** One family for everything (replaces `SettingsRow`, Profile's bare fields, Voice's own primitives):

- min height 58 px, padding 13 / 16, 20 px between text and control.
- Optional leading visual (avatar, server icon, emoji) only where the row *is* a thing with a picture.
- Label `text-sm` 600 in `fg`; tags sit on the label line. Hint 11.5 px in `fg-2`, line height 17, max 460 px.
- Control at the right, 8 px between controls. A "Saved" status slot sits just left of the control.
- **Stacked** variant for text fields and the mic test: label and hint above, control full width below, padding
  14 / 16 / 16.
- **Tight** variant for lists of things with icon buttons (Channels): min height 46, label weight 400.
- An action-only row (Make invite link, Post role panel) holds just the button, left aligned, padding 12 / 16.

**Controls**, one per kind of setting:

| kind | control |
|---|---|
| on / off | Toggle (36×20). Also for role display options, which were checkboxes |
| one of 2 to 5 short options | Segmented |
| one of many, or long labels | Select. "Corner" becomes a Select |
| a number in a range | Slider with a readout; the visible label is the specific one ("Input volume") |
| text | Text field 38 px; 32 px "small" inline variant for short values (releases channel name, reaction) |
| an action | Button 30 px: default, primary (accent), ghost, danger |
| reorder, edit, delete on a list row | 30 px icon buttons, each with a name ("Move general up") |
| more actions | a 30 px `⋯` button that opens the existing menu, named "Actions for {name}" |

**Focus ring** 2 px `accent`, no offset, on every control (C2). **Targets** are at least 26 px high inside
segmented controls and 30 px elsewhere (C8 asks 24).

New visual values, with the argument the brief asks for:

- `#2A3038` keycap border: this is the brief's `control-edge-key`; no new colour.
- Swatch colours in Roles are the role colours themselves (data, not theme).
- No other new colour, size or radius.

## 4. Save model

Rule: **a choice saves at once; typed text waits for Save.**

| class | behaviour | indicator |
|---|---|---|
| Toggle, Segmented, Select, Slider (on release), swatch, reorder | immediate, optimistic | "✓ Saved" in `ok` in the row's status slot for about 2 s, in a polite live region. On failure the control goes back, the hint is replaced by the error in `danger`, and a "Try again" button appears in the row |
| Text field, textarea | section draft | the draft bar: "Unsaved changes", Reset, Save. After Save: "✓ Saved" where the bar was, polite. On failure the bar stays, bordered `danger-border`: "Changes could not be saved. Try again." |
| A set that must be sent together (Bot capabilities) | section draft | the same draft bar; Save then asks to confirm it is you |
| Anything with consequences (add or remove a factor, remove a device, revoke, delete) | button, then dialog | the dialog's busy label; then the row changes. A toast only when the row disappears ("{device} removed") |

The draft bar floats over the bottom of the content column (`surface-2`, `hairline-2`, radius 10, shadow s2). One
draft per section. The dirty-draft guard (C9) is unchanged: leaving, closing or Esc with a draft asks "Discard
unsaved changes?" with "Keep editing" / "Discard changes".

Per section:

| section | model | notes |
|---|---|---|
| Profile | draft (name, status, bio); picture immediate via the crop dialog | **changes from 700 ms autosave to Save.** See open decision 2 |
| Sign-in | button + dialog | always "Confirm it is you" first, then the action's own dialog |
| Devices & sync | button + dialog | Rename is a visible button |
| Notifications | immediate | |
| Voice & audio | immediate | no draft; sliders save on release |
| Keyboard | immediate | key capture saves on the accepted chord; a failed save shows in the row (was log only) |
| Appearance | immediate | "Applying preference…" goes; the row says Saved |
| Privacy | immediate | Unblock immediate, no confirm (it is undone by blocking again) |
| Safety numbers | dialog | unchanged compare dialog |
| About & updates | immediate / button | |
| Diagnostics | read only | "Copy codes" becomes "Copied" for 1.6 s |
| Overview | draft (name); icon immediate; AFK timeout **immediate** | AFK leaves the draft: it is a choice |
| Channels | moves immediate; everything in the Edit dialog waits for the dialog's Save | Bot channel and Advanced permissions no longer save at once inside it |
| Emoji & GIFs | button + dialog; Rating immediate | |
| Members | menu, then dialog | |
| Roles | name: draft. Everything else immediate | |
| Self-service roles | immediate; role panel is a button | |
| Invites | button; Revoke confirms | |
| Bot | capabilities: draft + confirm it is you. Releases switch immediate (off confirms). Webhooks button + dialog | Restart, Enable, Disable, Rename now say what happened in the card's hint |
| Music | immediate | "Music settings saved." is replaced by the per-row Saved |
| New members | draft (channel, message, join role together) | loads on open; no "Load welcome settings" step |
| Bans | button + dialog | |
| Moderation log | read only | the first tab loads on open |
| Ownership / Leave server | button + dialog | |

## 5. Migration table

`old section / row (exact current string)` → `new section / group / row`. Rows not listed keep their section,
label and behaviour, and only take the new row grammar.

### You

| old | new | change |
|---|---|---|
| Profile / "Profile picture" | Profile / "Profile picture" | hint added: "Choose an image, or drop one here." |
| Profile / "Display name", "Status message", "Bio" | same | stacked rows in one card; Save model changes (section 4) |
| Sign-in / loose intro line | Sign-in / header intro | "Password and second factors for new devices." |
| Sign-in / "Password" | Sign-in / Password / "Password" | own group |
| Sign-in / "Authenticator app", "Passkeys", passkey rows, "Backup codes" | Sign-in / Second factors / same labels | group note added (section 6) |
| Devices / device rows | Devices & sync / This device, Other devices | split into two groups; meta line sentence case ("Active now · {id6}") |
| Devices / context menu "Rename" | Devices & sync / row button "Rename" | visible button |
| Sync / status row (title was the status sentence) | Devices & sync / Sync / "Sync" + tag "On" or "Off" | status moves to the hint and a tag |
| Sync / "History backup" | Devices & sync / Sync / "History backup" | usage shown as the row's value |
| Sync / footnote | Devices & sync / footnote | unchanged text |
| Notifications / "{Server name}" row, hint "Notify me for" | Notifications / Servers / "Notify me for" | a Server select in the group heading chooses which server (fixes "one server only") |
| Notifications / "@everyone and @here" | Notifications / Servers / same | |
| Notifications / "Desktop notifications" | Notifications / This device / same | |
| Notifications / Sounds / "Call sounds" | **Voice & audio** / Sounds / "Call sounds" | moved; new hint (section 6) |
| Notifications / Sounds / "Ring for calls" | **Voice & audio** / Sounds / "Ring for calls" | moved |
| Voice / Devices / "Input device" + "Volume" | Voice & audio / Devices / "Input device", "Input volume" | two rows; visible label is the specific one |
| Voice / Devices / "Output device" + "Volume" | Voice & audio / Devices / "Output device", "Output volume" | hint: "Your speakers or headphones. Dilla’s sounds play here too." |
| Voice / "Mic test" group | Voice & audio / Microphone / "Microphone test" row | stacked row with the meter; status pill on the label line |
| Voice / "Set sensitivity automatically" | Voice & audio / Microphone / same | |
| Voice / "Input mode" (heading and label) | Voice & audio / Microphone / "Input mode" | one label, hint "How Dilla knows you are talking" |
| Voice / "Shortcut" | Voice & audio / Microphone / "Push to talk key" | renamed; button reads "Set key" when none, "Change" when set |
| Voice / "Release delay" | Voice & audio / Microphone / same | |
| Voice / Processing rows | Voice & audio / Processing / same | |
| Voice / Overlay / "Corner" (Segmented) | Voice & audio / Overlay / "Corner" (Select) | |
| Keyboard / "Push to talk" (Change/Reset) | Keyboard / Voice keys / "Push to talk" | **read only here**: shows the key and a button "Voice & audio" that opens that section |
| Keyboard / "Shortcuts work in other apps" (above the table) | Keyboard / Voice keys / "Work in other apps" | last row of the group it governs; accessible name stays "Shortcuts work in other apps" |
| Keyboard / "Open search" | Keyboard / Fixed shortcuts / "Search in the open conversation" | renamed; see open decision 5 |
| (none) | Keyboard / Fixed shortcuts / "Open settings" Ctrl+, | added row for an existing shortcut |
| Appearance / "Theme" | removed | one option, no handler |
| Appearance / "Density" | Appearance / Layout / "Density" | hint added |
| Appearance / "Reduced motion" (Use system setting, On, Off) | Appearance / Motion / "Animations" (Match system, Reduce, Full) | renamed so the options are not On/Off of a negative |
| Privacy / "GIFs in direct messages", "Link previews" | Privacy / What leaves this device / same | |
| Privacy / contact list (no heading) | **Safety numbers** / People | own section |
| Privacy / "Compare safety numbers with {name}" | Safety numbers / button "Compare" | accessible name keeps the long form |
| Privacy / "Blocked people" | Privacy / Blocked people | |
| Tray: "Check for updates" etc. | **About & updates** / Dilla / "Updates" | the tray rows stay as well |
| Tray: "Start Dilla at login" | About & updates / Startup / "Start Dilla at login" | string moves into the string pipeline |
| (none) | About & updates / Dilla / "Version" | new row: "Dilla {version} · {os}", Copy |
| Diagnostics / "Devices" | Diagnostics / Connection / "Devices on this account" | renamed |
| Diagnostics / "Connection" (offline, connecting, online) | same | value becomes a tag, Sentence case, localised |
| Diagnostics / row "Copy codes" | Diagnostics / Recent errors / heading button "Copy codes" | no longer a row |

### Server

| old | new | change |
|---|---|---|
| Overview / "Server icon", "Server name" | Overview / Identity | |
| Overview / "Inactive timeout" (1m 5m 15m 30m 1h) | Overview / Voice / "Inactive timeout" (1 min … 1 hour) | immediate |
| Overview / "Leave server" | **Leave server** (own nav item) | removed from Overview |
| Channels / "Releases channel" | **Bot** / Channels / "Releases channel" | moved |
| Channels / category blocks, row buttons | Channels / same | the four row buttons get full names |
| GIFs / "GIFs (Giphy)" card | **Emoji & GIFs** / GIFs / "Giphy key", "Rating" | two rows; Sentence case throughout |
| Emoji / list, "Add emoji" | Emoji & GIFs / Custom emoji | count and Add in the group heading |
| Members / list | Members / groups by role and presence | search field and count added; `⋯` on every row opens the person menu |
| Members menu / "Warn member", "Kick {name}", "Ban {name}" | "Warn", "Kick", "Ban" | the menu already names the person in its head |
| Roles / list ("@everyone" first) | Roles / list, highest first, @everyone last | |
| Roles / row menu "Move up", "Move down", "Delete role" | Roles / editor header buttons | visible |
| Roles / checkboxes | Roles / Toggles | the duplicate menu items go |
| Roles / 5 permissions "Has no effect in this version." | same rows, tag "No effect yet", hint "Kept for later. It changes nothing in this version." | still switchable |
| Roles / status line under the grid | per-row "Saved" | |
| Self-service roles / "Allow members to assign these roles" | Self-service roles / "Roles members can give themselves" | renamed; note explains which roles are listed |
| Self-service roles / "Publish a role panel", "Publish role panel" | Self-service roles / Role panel, "Post role panel" | |
| Invites / "ACTIVE LINKS — n" | Invites / "Active links — n" | empty state added |
| Bot / capability switches + inline "Save capabilities" | Bot / Capabilities + the draft bar | |
| Bot / "Voice access" + button "Roles" | Bot / Voice / "Voice access" + "Edit in Roles" | own group |
| Bot / health row | Bot / Glenn card, second row | next to the status it explains |
| Music / "Who can DJ" | Music / Who can DJ / "Roles with Control music" | roles shown as chips |
| Music / "Default volume" (25 50 75 100) | same (25% … 100%) | units |
| Music / "Leave voice when idle" (5m 15m 30m) | same (5 min … 30 min) | hint no longer hard-codes 30 minutes |
| Welcome messages / everything | **New members** / Welcome message | |
| Join roles / "Role to configure" | New members / Join role / "Role given to new members" | |
| Moderation log / three "Load …" buttons | Moderation log / Segmented "Automatic", "Manual", "Voice" | first loads on open; rows become a table |
| Bans / rows | Bans / same, as standard rows | search and count added |
| Ownership / Leave ("delete server", "hand over server", "leave server") | Ownership (owner) or Leave server (others) / Danger zone | Sentence case |

### Search anchors and keywords for new and moved rows

Every row in the prototypes registers an anchor (the prototype's `index` array is the full list: label, section,
breadcrumb, keywords). New or changed ones:

| anchor (label) | section | keywords |
|---|---|---|
| Call sounds | Voice & audio | join leave share camera sound |
| Ring for calls | Voice & audio | ring ringtone incoming |
| Push to talk key | Voice & audio | ptt shortcut key |
| Microphone test | Voice & audio | mic test check level sensitivity |
| Compare safety numbers | Safety numbers | verify contact trust key |
| Version | About & updates | version build about |
| Updates | About & updates | update upgrade release |
| Start Dilla at login | About & updates | autostart startup login boot |
| Sync, History backup | Devices & sync | sync settings; backup history restore |
| Releases channel | Bot | releases release notes channel |
| Roles with Control music | Music | dj music control |
| Welcome channel, Message, Role given to new members | New members | welcome greeting; join role auto role |

The dead anchor `notify-sounds` is removed.

## 6. Copy changes

Unchanged strings are not listed. Sentence case everywhere; "Dilla" capitalised; "…" not "...".

| where | old | new |
|---|---|---|
| nav | "Devices", "Sync" | "Devices & sync" |
| nav | "Voice" | "Voice & audio" |
| nav | "GIFs", "Emoji" | "Emoji & GIFs" |
| nav | "Welcome messages", "Join roles" | "New members" |
| nav | "Ownership / Leave" | "Ownership" (owner), "Leave server" (others) |
| Devices & sync intro | "Every device that holds your keys." | "Every device that holds your keys, and what follows you between them." |
| Sign-in, Second factors note | (none) | "You need at least one. Changing any of these asks you to confirm it is you first." |
| Other devices note | (none) | "Removing a device signs it out everywhere and needs your recovery key." |
| Notifications footnote | (none) | "Call sounds and ringing moved to Voice & audio, where your speakers are chosen." (link; remove after two releases) |
| Voice & audio intro | "Input, output and processing." | "Your microphone and speakers, how your voice is sent, and the sounds calls make." |
| Call sounds hint | "A sound when you or someone else joins or leaves your call" | "A sound when someone joins or leaves your call, or starts or stops a share or camera" |
| Mic test hint | "…Your voice plays back so you hear what others hear, so wear headphones." | "…Your voice plays back, so wear headphones." |
| PTT button, no key | "Change" | "Set key" |
| Keyboard, PTT row hint | (none) | "Set with its release delay in Voice & audio" |
| Appearance intro | (none) | "How Dilla looks and moves on this device." |
| Density hint | (none) | "Compact fits more messages and channels on screen." |
| Animations hint | (none) | "Reduce turns off movement across Dilla, except the microphone level." |
| Privacy intro | "People you share conversations with. Compare safety numbers…" | "What leaves this device, and who you have blocked." (the old intro moves to Safety numbers, with "in person or on a call you started" added) |
| About & updates intro | (none) | "The version you are running, and how it starts and updates." |
| Start at login hint | (none) | "Opens Dilla in the background when you sign in to this computer." |
| Diagnostics intro | (none) | "Facts about this device’s connection. Useful when you report a problem." |
| Overview intro | (server name) | "The name and icon everyone sees, and when idle people move to AFK." |
| Channels intro | (none) | "Categories and channels, in the order people see them. Moves apply at once." |
| Emoji & GIFs intro | (none) | "Custom emoji for this server, and GIF search in its channels." |
| Giphy key, set | "a giphy key is set", "replace", "remove" | "A key is set. It stays on this instance and is never shown again.", "Replace", "Remove" |
| Rating hint | (none) | "The highest rating members can find" |
| Members intro | (none) | "Everyone in {server}. The menu on each row holds what you are allowed to do." |
| Roles intro | "Members get the permissions of every role they hold." | adds "A higher role outranks the ones below it, and you can change only roles below your own highest role." (from the unused `roles.body`) |
| Roles list note | (none) | "Highest first. @everyone is what every member has." |
| New role name | "new role" | "New role" |
| Self-service roles intro | (none) | "Roles members can give themselves." |
| Self-service roles note | (none) | "Only roles below your own highest, with no moderation permissions, can be offered. Others are not listed." |
| Self-service roles, empty, member | "No roles are self-service yet. Choose them below." | "No roles are self-service yet." |
| Invites note | (hint on the made link) | "A link is shown in full only once, when it is made." |
| Bot capability hints | "…logged in modlog" | "…logged in the moderation log" |
| Bot capabilities note | (intro) | "Switch off what you don’t use and its commands leave the picker. Changes are saved together, and saving asks for your second factor." |
| Releases channel hint | "The Bot posts dilla’s release notes here…" | "The Bot posts Dilla’s release notes here…" |
| Music idle hint | "After Stop, {bot} stays silent at most 30 minutes" | "After Stop, {bot} stays silent at most this long" |
| New members intro | (none) | "What {bot} does when someone joins." |
| Welcome status lines | "Request uploaded. Waiting for the bot response; changes are not saved yet." and the rest | the draft bar's "Saving…", then "Saved", or "Changes could not be saved. Try again." |
| Bans intro | (none) | "People who cannot join {server}. Ban someone from their menu in Members." |
| Bans button | "unban" | "Unban" |
| Moderation log intro | (none) | "What moderators and the Bot did. Cases are private to moderators and kept for 90 days." |
| Moderation log, empty | "No manual moderation evidence was returned." (all kinds) | "No automatic cases yet." / "No manual cases yet." / "No voice actions yet." |
| Ownership rows | "hand over server", "delete server", "leave server" | "Hand over server" / "Hand over", "Delete server", "Leave {server}" / "Leave server" |
| Unlisted device confirm, cancel | "Keep editing" | "Cancel" |
| Emoji remove dialog title | "Remove" | "Remove :{name}:?" |
| Errors with codes | "That did not work (E_BAD_INPUT). Try again." and similar | a plain sentence for the known cases; otherwise "That did not work. Try again." with the code recorded in Diagnostics |

## 7. Destructive actions and dialogs

See `shots/dialogs.png`. Rules:

1. Every destructive action confirms. New confirms: Invite Revoke, Giphy key Remove, Bot Disable, webhook Delete
   (already had one), "New codes". Not confirmed, because one click undoes them: Unblock, profile picture Remove
   (Change puts one back), turning off a capability (it is in a draft).
2. The confirm button is `danger` for anything that removes, ends or cannot be undone, and `accent` for anything
   one click undoes (Warn, Text timeout "Apply", Unban, Stop release posts, Make private / Open to everyone).
   `ConfirmDialog`'s default tone should be neutral, with the tone always passed.
3. A destructive confirm never has first focus. In a dialog with a field, focus starts in the field.
4. The other button reads "Cancel", except "Keep editing" in the unsaved-changes prompt.
5. Titles are questions that name the thing.
6. Sign-in changes: "Confirm it is you" always comes first, then the action's own dialog. Enter submits in every
   dialog, the password one included.
7. Type-the-name stays for Delete server and Hand over only.
8. Within a section, a destructive button sits in its row, red-bordered. Actions against the whole server are the
   only ones that get a "Danger zone" card (red heading, `danger-border`).

## 8. Search

- A field in the frame's existing slot, between the audience switch and the list: "Search settings".
- While it has text, the list is replaced by results: label over breadcrumb ("You / Voice & audio",
  "{Server} / Roles"), with the count as the heading ("2 results"), up to 12.
- Word-start matching, every term, ranking exact label, then label prefix, then the rest (C4, unchanged). It
  searches both audiences at once; server results appear only for sections the person may see.
- Enter on a result opens the section, scrolls the row into view and rings it with the focus ring for 1.2 s
  (none of that under reduced motion: it just scrolls and focuses the row's control).
- Esc in the field clears it; a second Esc closes Settings.
- Empty: "No matching settings. Try a setting name, such as notifications or voice."
- The Ctrl+K palette keeps its Settings group, fed from the same index.

## 8b. Roles: accordions

The role editor was one long run of 33 rows. It is now five collapsible groups (see `shots/server-05*.png`;
sizes in `METRICS.md` section 6).

- **Name and display** (name, colour, "Show separately in the member list", "Anyone can mention this role"):
  open by default. Summary: the colour's name and "shown separately" when that is on.
- **Permissions**, four accordions: **General** (9), **Moderation** (11), **Voice** (8), **Music** (1).
  General is open by default; the other three are closed.
- Each header shows a live count on the right, "6 of 9 on", so a closed group still tells you what it grants.
  It updates as switches change.
- The "Permissions" heading line carries one button: **"Expand all"** when any permission group is closed,
  **"Collapse all"** when all four are open. It acts on the four permission groups only, not on Name and display.
- Any number of groups can be open at once; opening one does not close another.
- Which groups are open is remembered while settings stays open (switching role or section and coming back keeps
  it) and resets to the default the next time settings opens. Nothing is persisted.
- The header is a button: Enter or Space toggles it, `aria-expanded` says which, and its accessible name is the
  title followed by the summary ("Moderation, 0 of 11 on"). Rows of a closed group are not in the tab order.
- Search: a result inside a closed group opens that group, then scrolls to and rings the row.
- A row that failed to save inside a group that is then closed keeps the group's header marked: the summary turns
  `danger` and reads "1 did not save".
- Opening and closing does not animate height (rows appear at once); only the chevron turns, 150 ms.
- The role name is still the only draft field here; the draft bar behaves as everywhere else, whether or not
  Name and display is open.

Not in the prototype: the remembered state across roles (there is one role), search opening a group, and the
"did not save" header.

## 9. States

See `shots/states.png`. One pattern each, used everywhere:

- **Loading**: skeleton rows in a card, plus one polite line ("Loading devices…"). No blank sections.
- **Could not load**: danger banner with "Try again".
- **Empty**: one centred sentence in the card; the heading keeps its count.
- **Off with a reason**: the control stays, off; the hint is replaced by the reason in `warn`.
- **A change that did not save**: section 4.
- **Access changed**: info banner at the top of the first section still allowed.
- **The Bot is not ready**: warn banner with "Open Bot"; the section's controls dimmed and off.
- **In a call**: the "Return to call" bar above the section title.

## 10. Which pain points this addresses

Numbers are the brief's (part 4).

| pain point | answer |
|---|---|
| 4.1.1 flat list of 25, 4.1.2 order | two lists, grouped (section 2) |
| 4.1.3 no search in Settings, anchors | section 8 |
| 4.1.4 updates and autostart outside Settings | About & updates |
| 4.1.5 split settings | PTT, call sounds, DJ (mirrored, edited in Roles), Leave, releases, each in one place |
| 4.1.6 overloaded sections | Privacy split; Voice regrouped into six groups; Channels loses releases |
| 4.1.7 notifications show one server | Server select in the group heading |
| 4.2 save models | section 4 |
| 4.3 same setting, different control | section 3; Theme removed; headings and intros everywhere |
| 4.4 destructive and confirmation | section 7 |
| 4.5 hidden affordances | visible Rename, role move and delete, member `⋯`, reasons for disabled controls, hierarchy line |
| 4.6 copy | section 6 |
| 4.7 silent states | section 9 |
| 4.8 visual inconsistency | one row family, one rhythm |

**Not addressed, on purpose:**

- Server icon and profile picture stay in two places; they are different things that share a dialog.
- Per-channel notification overrides stay in the sidebar menus.
- Role reordering by drag is not added; the buttons are enough and are keyboard reachable.
- No emoji picker for the role panel's reaction field (a new feature).
- The Edit channel dialog's access picker and Advanced permissions keep their layout; only their save moment
  changes.
- Light theme, phone layout, language and font size, per the brief.

## 11. Open decisions for Jonas

1. **Two lists or one.** The prototypes split by audience. The cheaper option keeps one list and only adds the
   group headings. Confirm the split.
2. **Profile autosave becomes Save.** It makes the save rule uniform, at the cost of an extra click on the section
   people edit most. Keep autosave for Profile alone?
3. **Theme row removed** until there is a second theme.
4. **AFK timeout saves at once**, and so does everything in Music.
5. **"Open search" renamed "Search in the open conversation".** This assumes Ctrl+/ searches the open
   conversation. If it does something else, give the right name.
6. **"No effect yet" permissions stay switchable.** The alternative is to hide them until they work.
7. **Wide column is 920 px, not 1024**, so the close button always has room.
