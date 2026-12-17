# dilla desktop: settings redesign handoff

For: Claude Design. From: Jonas (dilla's author). State described: branch `feat/emoji-previews`, shipping as desktop alpha.42.
This document and the images in `shots/` are everything you get. It is self-contained; where it says "the code" it is only citing evidence, you never need to open it.

Jonas's ask, verbatim: **"make the settings much better and maybe rearrange some."**

---

## 1. Purpose and ask

dilla is an end-to-end encrypted, Discord-like chat app. The desktop app (Rust, GPUI, Linux/macOS/Windows) is the only client. Its look is called **Signal**: terminal/mono feel (JetBrains Mono everywhere, a serif italic only for server names), dark first, keyboard first, encryption kept silent.

Settings grew section by section over about twenty waves. It now has **25 sections** in one full-window frame (10 personal, 15 per server), plus a few settings-like things that live nowhere in Settings (updates, autostart, version). They work, but they are inconsistent in four ways that you should fix:

1. **Structure.** One flat nav column holds everything. All ten personal sections sit under a single group "You"; all server sections sit under the server's name. Groups that were designed (Account, Preferences, Privacy & support; Server, People, Automation, Moderation, Actions) are defined in the copy and never drawn.
2. **Row grammar.** Three families of row exist (bare labelled field, `SettingsRow` card row, custom panel), and the same kind of setting (on/off, pick one of N, destructive action) is drawn with different controls in different sections.
3. **Save model.** Four save models coexist, sometimes inside one card (autosave, footer Save/Reset draft, immediate on change, per-action buttons with dialogs). Nothing on screen tells you which one a row uses.
4. **Findability.** Settings search is only reachable through the global palette (Ctrl+K), there is no search box inside Settings, several related settings are split across sections (Push to talk in two places, DJ permission in Roles but described in Music, Leave server in two places), and updates/autostart are only in the tray menu.

**Redesign the settings for clarity, and reorganise where it helps.** You may move rows between sections, merge, split, rename and regroup sections. Section 5 offers three candidate information architectures as options, not decisions; argue for your own if it is better. Section 4 is an honest list of what hurts today.

### Constraints that must survive

| # | Constraint | Detail |
|---|---|---|
| C1 | **Keyboard first** | Every control reachable by Tab / Shift+Tab and arrow keys, in a sensible order. The nav column is one tab stop (roving focus: Up/Down move focus, Home/End jump, Enter/Space choose). Lists are one tab stop with arrows. Today some actions are reachable only by right-click, Shift+F10 or the Menu key (device Rename, role Move/Delete, member moderation); a redesign must give those a visible, keyboard-reachable affordance too. |
| C2 | **Focus rings** | A 2 px `--accent` ring on every focusable element (no outline offset). Never remove it, never rely on colour alone to show a selected state. |
| C3 | **Screen-reader names** | Every control has an accessible name. Where the visible label differs from the name today (sliders show "Volume" but are named "Input volume"/"Output volume") keep the more specific name. The settings frame is a modal dialog named by the open section's title. Status text that changes (saving, saved, errors) should be a polite live region; errors an assertive alert. |
| C4 | **Search in Settings, word-start matching** | A query term matches only at the start of a word (`sto` does not find "custom"; `cust` does). Every term must match. Ranking: exact label, then label prefix, then the rest, in registry order. It matches the label, the breadcrumb ("You / Voice") and curated keywords, never a value, a name or a secret. Results can point at a row inside a section (an "anchor"), not only at a section. Server sections only appear if the person's permissions allow them. Today this lives in the palette's Settings group (max 8 results); you may add a search field to the settings frame (the frame already has an unused slot for it, between the identity block and the nav) as long as the palette keeps working. See section 2.4. |
| C5 | **Fullscreen settings layout** | Settings covers the whole window on `--bg`. A fixed 240 px side column plus a scrolling content pane inside a grid of at most 1280 px, centred; a circular close button (36 px) at the top right with "ESC" under it; content column 720 px (1024 px for "wide" sections); sticky footer for drafts; an activity bar with "Return to call" while the person is in a call. Phone is out of scope (the desktop app has no phone layout). |
| C6 | **Signal tokens** | Colours, type scale, spacing, radii and motion only from the token table in Appendix A. No new colours unless you argue for them in writing. |
| C7 | **Encryption stays invisible** | No padlock decoration, no "end-to-end encrypted" badges. The only places where a person must act on cryptography are: the **recovery key** (typed to remove a device, sign out, turn on sync), the **devices list**, **sign-in factors** (password, authenticator, passkeys, backup codes), and **safety numbers** (comparing a contact). Keep exactly those visible and plainly worded. Honest disclosure lines stay (for example "Name, status and bio are stored readable by the host, unlike messages."). |
| C8 | **WCAG 2.2 AA** | 4.5:1 text, 3:1 for interactive boundaries (that is what `--edge` is for), 24 px minimum targets, reduced motion respected (Appearance has a Reduced motion setting). `--fg-4` is decorative only. |
| C9 | **Dirty-draft guard** | Leaving a section, closing, or pressing Esc with an unsaved draft asks "Discard unsaved changes?" with "Keep editing" / "Discard changes". One prompt at a time. Keep this safety net whatever save model you choose. |
| C10 | **Permission-limited views** | Server sections appear only when the person's permissions allow (table in 2.2). While permissions load nothing server-side is listed. If access changes while the settings are open, the open section falls back to the first allowed one and says "Your access changed. These are the settings you can use now." Design this state. |

### What is out of scope

The shell (rail, sidebar, conversation, call stage), the member card and moderation dialogs *except where they are reached from Server Settings > Members*, the onboarding/sign-in screens, and the phone layout. Playback commands for music are chat commands, not settings.

---

## 2. The containers

There are not three separate containers. There is **one settings frame** with two hosts that render the same frame and the same combined nav, and "Voice settings" is a section of it, not a separate window. Be precise about this in your prototypes.

### 2.1 How settings open and close

| What | How it opens | How it closes | Notes |
|---|---|---|---|
| **User Settings** (host `UserSettingsHost`, `settings_host.rs`) | Ctrl+, (macOS: ⌘+,); the gear at the right of the title bar; a result in the Ctrl+K palette; cross-links from elsewhere (changed-key banner opens Devices or Privacy; the "Turn on sync" banner opens Sync; the voice panel's "set a key" opens Voice; Bot page / Welcome / Join roles pages link "Open Bot settings"). Opens on Profile unless a section was asked for. | The close button, Esc, or choosing a destination that leaves Settings ("Return to call"). Closing returns to the screen Settings was opened from. | Covers the shell; the shell stays mounted underneath, voice calls keep running. While this device is in a call a bar over the content offers **Return to call**. |
| **Server Settings** (host `ServerSettingsView`, `server_settings/view.rs`) | The server name's dropdown menu in the sidebar, item "Server settings"; a palette result under the server's name; cross-links ("Open Bot settings", "Edit in Roles", the Voice access row's "Roles" button). Opens on the first section the person may see. | Same close button and Esc. Closing also happens by itself if the server is left or deleted from inside the settings. | Same frame, same nav. Choosing one of the person's own sections in the nav hands over to the User Settings host (the frame does not re-animate on this handoff). Each server has its own settings; the nav always shows exactly one server's group. |
| **Voice settings** | It is the **Voice** section of User Settings (nav item 6). Palette: "microphone", "push to talk", "test". There is no separate voice-settings window or overlay. | As User Settings. | While in a call the section stays usable except the mic test, which says "Microphone testing is unavailable during a call." In-call volume sliders and per-person menus on the call panel are not settings and are out of scope. |

Entering a section moves focus to the section (the frame holds focus on open; Tab stays inside the frame, it is a modal trap). Closing hands focus back to what opened Settings.

### 2.2 The nav column

Left column, 240 px wide, scrolls on its own. Items are 34 px high, radius 6 px, 12.5 px text in `--fg-2`, a 16 px glyph before the label; the current item is `--fg` on `--surface-hi` with a 2 px `--accent` bar at the left; group headings are 10 px uppercase micro labels with 0.12em tracking. One tab stop for the whole nav; Up/Down move focus without selecting; Enter/Space choose.

Today's order (identical in both hosts). **Group "YOU" (10 items, no sub-grouping):**

1. Profile 2. Sign-in 3. Devices 4. Sync 5. Notifications 6. Voice 7. Keyboard 8. Appearance 9. Privacy 10. Diagnostics

**Group "{Server name}" (only sections the person may use; permission in brackets):**

1. Overview (manage server) 2. Roles (manage roles) 3. Invites (create invites) 4. Bot (manage server) 5. Music (manage server) 6. Channels (manage channels) 7. GIFs (manage server) 8. Emoji (manage server) 9. Members (everyone) 10. Self-service roles (everyone) 11. Welcome messages (manage server) 12. Join roles (manage server **and** manage roles) 13. Moderation log (view audit log) 14. Bans (ban members) 15. Ownership / Leave (everyone)

Facts worth knowing:

* The server's order is **not** its group order. The code defines groups Server (Overview, Channels, GIFs, Emoji), People (Members, Roles, Invites, Self roles), Automation (Bot, Welcome, Join roles, Music), Moderation (Moderation log, Bans), Actions (Ownership / Leave) and uses them for search breadcrumbs ("Server / Channels"), but the nav ignores them and lists the five "prototype" sections first (Overview, Roles, Invites, Bot, Music) then the rest in registry order, all under the server's name. Members therefore sits after Music.
* Three more group names exist in copy and are never drawn: "Account", "Preferences", "Privacy & support".
* A person with no server permissions still sees Members, Self-service roles and Ownership / Leave. A server owner sees all 15.
* Two sections are marked "wide" for the user side (Privacy, Diagnostics) and four for the server side (Channels, Members, Moderation log, Bans): they use the 1024 px column.
* Sync (user) and Emoji (server) exist only on desktop.
* Section glyphs today: Profile user, Sign-in lock, Devices monitor-and-phone, Sync repeat, Notifications bell, Voice mic, Keyboard keyboard, Appearance palette, Privacy fingerprint, Diagnostics activity; Overview server, Channels hash, GIFs smile, Emoji smile-plus, Members users, Roles shield, Invites link, Self-service roles user, Bot bot, Welcome megaphone, Join roles user-plus, Music note, Moderation log scroll, Bans ban, Ownership / Leave triangle-alert.

![Nav column and Profile section](shots/user-profile.png)

### 2.3 Page frame of a section

Header: title 20 px / 700 in `--fg`, optional one-line intro 12 px `--fg-3`, 22 px gap before the first block, 14 px between blocks. Content padding 36/40/60 px. Some sections have no intro (Appearance, Diagnostics, Members, Moderation log, Bans, Channels, GIFs, Welcome, Overview, Self-service roles); Sign-in has its intro as a loose line instead of a header intro.

**Footer** (sticky, only while a draft exists): status text left ("Unsaved changes", "Not saved yet", or "Changes could not be saved. Try again."), **Reset** (default button) and **Save** (accent button) right. Used only by: Overview (name + AFK timeout), Join roles, Welcome messages, and Profile when its autosave cannot proceed (invalid or failed). Every other section applies changes at once or has its own named buttons.

**Esc.** Esc is handled in this order: (1) a nested dialog, menu, tooltip or key-capture consumes it first and closes only itself (never the frame; a busy dialog ignores it); (2) otherwise the frame's close handler runs, which asks the dirty-draft guard; with no draft it closes at once; with a draft the "Discard unsaved changes?" dialog opens (Esc inside that dialog means "Keep editing"). The close button is announced "Close settings" with shortcut Escape. The Ctrl+K palette is a separate overlay with its own Esc.

### 2.4 Search

* Today: only the Ctrl+K palette. Typing a query shows a **Settings** group, at most 8 rows, each "label" over "breadcrumb" (for example "Voice / You / Voice"; server results read "{Server name} / Roles"), gear glyph; Up/Down move, Enter opens, Esc closes. User sections are always searched; server sections only for the currently selected server and only when its access is loaded. Entering a result opens the section (the row anchor is not scrolled to or highlighted yet).
* The frame has an optional search slot (between identity and nav) and copy for it already exists but is unused: "Search settings", "Settings search results", "Clear search", and the empty state "No matching settings. Try a setting name, such as notifications or voice." Design an in-frame search if you think it earns its place; keep word-start matching and the permission filtering.
* Index today (registry): every section with 3-8 keywords, plus a few anchors: Profile (Display name, Status message, Bio), Sign-in (Password, Authenticator app, Passkeys, Backup codes), Notifications (server default, @everyone, Desktop notifications, Sounds), Voice (the microphone test), Appearance (Theme, Density, Reduced motion), Music (Music provider status). Sections with no anchors at all: Devices, Sync, Keyboard, Privacy, Diagnostics and every server section except Music.
* Known gap: the Notifications "Sounds" anchor does not match any row id, so it cannot scroll to anything.

![Settings found from the palette: "microphone test"](shots/search-settings-palette.png)

### 2.5 How a section's content is built

**Row anatomy** (`SettingsRow`, the standard row): at least 56 px high, 10 px/16 px padding, wraps when narrow. Optional 32 px icon tile (radius 8, accent glyph), label 12.5 px / 600 over a hint 11 px `--fg-2`/`--fg-3`, control at the right (inline) or under the text at full width (stacked: fields, lists). Consecutive rows form one **group**: 10 px radius, 1 px hairline border and hairline dividers. A group of n rows is 56n+2 px tall. A row can have a context menu (right-click, Shift+F10, Menu key; a label button adds a visible `⋯`).

**Group heading**: 10 px uppercase micro label ("Sounds", "BLOCKED PEOPLE", "ACTIVE LINKS — 3").

**Three families in practice** (this is the inconsistency to resolve):
1. *SettingsRow groups*: Appearance, Notifications, Sync, Sign-in, Privacy toggles, Devices (a variant, `DeviceRow`), Overview, GIFs, Bot, Music, Invites card.
2. *Bare labelled fields, no card*: Profile (label above a 38 px field, 260 px preview card on the right).
3. *Custom panels with their own layout*: Voice (its own group, heading and field primitives, no row icons, five groups), Keyboard (a table), Roles (200 px list plus editor), Channels (category blocks), Members (the aside's list), Moderation log (plain text lines), Bans (card list), Welcome (card with a textarea).

**Controls in use today:**

| Control | Look | Used for |
|---|---|---|
| Toggle | 36x20 track, 16 px knob, accent when on | Desktop notifications, Call sounds, GIFs in DMs, Link previews, Echo cancellation, role permissions, bot capabilities, "Show who's speaking over other apps" |
| Segmented | radius 7, picked option `--accent` | Notify mode, Density, Reduced motion, Theme (one option), Input mode, Noise suppression, Corner, AFK timeout, invite expiry/uses, music volume/idle |
| Select | popup list | Input/Output device, channel Category, Slow mode, History for new members, Rating, "Ban length", welcome channel, join role |
| Slider | accent fill | Input/Output volume (0-200 %), Release delay (0-1000 ms), Zoom (1.0-4.0) |
| Text field | 38-40 px, `--edge` border, inline error under it | Display name, status, server name, role name, device name, recovery key (40 px, unmasked), passwords (masked), codes |
| Textarea | resizable | Bio, welcome message |
| Button | 30 px, radius 6; default, ghost, accent (primary), danger (red border and text) | everywhere |
| Key capture | keycaps (22 px, 2 px bottom border) + "Change"/"Cancel" | Mute, Deafen, Push to talk |
| Check list | boxes | Roles of a member, self-service roles |
| Access picker | chips + search | channel access |
| Meter | 50 segments, draggable threshold line | microphone sensitivity |

**Helper text**: 11 px under the label (inline rows) or under the field (stacked rows); disabled controls replace their hint by the reason (Desktop notifications, Overlay, "Shortcuts work in other apps").

**Destructive zones**: there is no consistent zone. Today: danger buttons inline in the row (Devices Remove, Sign-in Remove, Emoji Remove, Invites Revoke, Overview Leave, GIFs remove), a whole section "Ownership / Leave" (Delete server, Hand over, Leave) and per-row icon buttons (Channels delete). Some destructive actions confirm, some do not (Section 4.4).

**Dialogs** (modal, scrim `--scrim`, focus trapped, Esc closes unless busy, focus returns to the opener): `ConfirmDialog` (title as question, body, Cancel + confirm; tone Danger red, Accent blue); form dialogs (rename device, add emoji, crop picture, edit channel, category, webhook); recovery-key dialog (a 52-character field with a live "n of 52 characters" count); step-up "Confirm it is you" (password, authenticator code/backup code, or passkey); safety-number comparison. A confirm button is never the initial focus for destructive actions. Many dialogs say "Cancel"; a few say "Close"; one says "Keep editing" by mistake (Section 4).

**Feedback**: banners (danger, warn, info) at the top of a section; inline error lines under fields; polite "Saving…"/"Saved" lines; toasts for successes of moderation actions; announcements for screen readers only.

---

## 3. Inventory

One subsection per section, in **today's nav order**. Sections 3.1 to 3.10 are personal ("You" group); 3.11 to 3.25 are the server's group (the nav order puts Overview, Roles, Invites, Bot, Music first). "Observed" notes at the end of each subsection are the pain points of part 4 in context.

Conventions: strings in quotes are the exact English UI text. `{x}` is a placeholder filled at runtime. "Immediate" means the change is applied the moment the control changes with no Save. Defaults are stated where the code has one. File references are to `clients/desktop/dilla-desktop/src/` unless prefixed. Gating "everyone" means any signed-in member. Platform gating is stated where it exists. Where a string key is shown it is only for traceability.

Global facts that apply to every section:

* Footer Save/Reset, "Unsaved changes" and the dirty-draft prompt exist only for Profile (when invalid), Overview, Welcome messages and Join roles.
* Dialog buttons: Esc cancels; a busy dialog ignores Esc; destructive confirms never take initial focus.
* User sections draw nothing server-related; server sections need the permissions listed per section.

### 3.1 Profile

![Profile](shots/user-profile.png)
![Crop dialog](shots/user-profile-picture-crop.png)

Layout: header, optional banners, then 2 columns: form (flex) | 260px preview card, 24px gap (`profile.rs:19-29`).
Header: title `profile.title` "Profile"; intro `profile.body` "How people see you across your servers."
Banners (above form, Danger, no action): read failure `settings.error.other` "That did not work ({code}). Try again."; save failure by code (`draft.rs:62-79`): E_INVALID_REQUEST / E_BAD_INPUT -> `profile.error.chars` "That has characters Dilla can’t show." (DO; en.ts says "dilla"); E_RATE_LIMITED -> `profile.error.wait` "Too many saves. Wait a moment, then save again."; anything else -> `profile.error.save` "Could not save your profile. Try again."

Rows in on-screen order (one column, 14px gap, label above field, no SettingsRow card):
1. Profile picture (`picture.rs`). Label `avatar.row.label` "Profile picture" (XS, fg-2). Control line: circular avatar (also a file drop target; tint on drag-over), button "Change" (`avatar.change`, default), button "Remove" (`avatar.remove`, Ghost; shown only when a picture is set), progress text (XS fg-3, polite live region): `avatar.saving.processing` "Preparing…" / `avatar.saving.uploading` "Uploading…" / `avatar.saving.sending` "Sharing…" (also "Preparing…" while a file is read or a removal runs). Change/Remove disabled while busy. Error line under the row (SM, Danger, assertive alert): `avatar.error.format` "Use a PNG, JPEG, WebP or GIF image."; `tooLarge` "That image is over 10 MB."; `serverTooLarge` "This server won’t accept a picture that large. Try a smaller one."; `pixels` "That image is too big. Use one up to 4096 × 4096, or 1024 × 1024 if it’s animated."; `frames` "That animation has more than 300 frames."; `long` "That animation is longer than 15 seconds."; `animatedTooLarge` "That animation can’t be made small enough. Try a shorter one."; `undecodable` "That image couldn’t be read."; `offline` "You’re offline. Try again when you’re connected."; `limit` "Another change is still finishing. Try again in a few minutes."; `failed` "That didn’t work. Try again." (`forbidden` "You can no longer change this server’s icon." is server-icon only.) Saves: crop dialog Save; Remove is immediate, no confirmation.
   - Change opens the system file picker (one file); dropping a file on the avatar is equivalent. File read (max 10 MiB), probed, then the crop dialog opens.
   - Crop dialog (`picture_flow.rs:255-300`; `dilla-desktop-ui/src/components/crop_dialog.rs`): form-kind Dialog, title `avatar.crop.title` "Crop your picture" (server variant `avatar.crop.titleIcon` "Crop the server icon"). Body: square view with circle mask (server: rounded square) the picture is dragged under; animated pictures play unless Reduce Motion (then the still). Zoom slider labelled `avatar.crop.zoom` "Zoom", 1.0 to 4.0 in 0.1 steps; hint under the view `avatar.crop.hint` "Drag or use the arrow keys to move. + and − zoom." Footer: Cancel (`avatar.crop.cancel`, Ghost) and Save (`avatar.crop.save`, accent). No header X. Not destructive. Input: drag, arrows (2 % of square side), `+`/`=` zoom in, `-`/`−` zoom out, slider. Busy disables Cancel, Esc and scrim. Initial focus: the crop view; Tab order view, slider, Save, Cancel; Esc cancels.
2. Display name: single-line TextField (38px), label `profile.display.label` "Display name", no placeholder; starts as stored display name, or the username when empty; max 64 chars. Inline errors once edited: `profile.error.display` "Enter a display name." (emptied, on save attempt), `profile.error.chars`, `profile.error.long` "Too long.", `profile.error.blank` "Write something, or leave it empty." Enter = save now.
3. Status message: single-line TextField, label `profile.status.label` "Status message", starts empty, max 190; pasted line breaks become spaces. Same inline errors. Enter = save now.
4. Bio: multiline TextField, 3 rows, vertical resize grip, label `profile.bio.label` "Bio", starts empty, max 500, Enter = newline (no save). Same inline errors.
5. Footnote (XS fg-3, wrapping): `profile.footnote` "Name, status and bio are stored readable by the host, unlike messages."
6. Save status line (XS fg-3, empty by default): `profile.saving` "Saving…" while pending; `profile.saved` "Profile saved" once clean after a landed save. Not a live region.
Preview card (right, 260px): colour band (hue from name), avatar with your picture, name (MD bold; username if display empty), handle line `@{username}` or `you.line` "@{handle} · {status}", bio paragraph if set. Updates live as you type. `profile.preview` "Your profile card" and `profile.card.about` exist but are not drawn here.
Mechanics: only changed fields sent, trimmed; a valid change saves 700 ms after the last key; one save in flight, newer text re-armed after it lands; a field changed on another device replaces the form copy unless being edited; invalid / blank / failed state holds the section (guard prompt + footer Reset/Save).
States: no loading indicator (stored values or username show at once; read failure = banner); no client -> save fails as E_NETWORK banner `profile.error.save`.
Keyboard: tab order display, status, bio (`section.rs profile_focus_order`); no explicit initial focus.

### 3.2 Sign-in

![Sign-in](shots/user-signin.png)
![Choose a second factor](shots/user-signin-factor-choose.png)
![Authenticator step](shots/user-signin-factor-app.png)

Header: `factorSettings.title` "Sign-in"; NO intro passed to `section_header(.., None)`. The intro is a separate loose SM fg-2 line `factorSettings.body` "Password and second factors for new devices." (DO; en.ts "...new browsers.") as the first element of `rows()`. Section rhythm 12px (`GAP`), not the frame's 14px.
States: loading = plain unstyled div `factorSettings.loading` "Loading…" until first read; read error = Danger Banner `factorSettings.error.load` "Could not load your sign-in settings ({code})." + action `factorSettings.retry` "Try again"; section re-reads on every open. Result line (SM, default colour, below list, not cleared until the next action replaces it): `factorSettings.added.totp` "Authenticator app added." / `added.passkey` "{name} added." / `removed.totp` "Authenticator app removed." / `removed.passkey` "{name} removed." / `codesMade` "New backup codes made." / `settings.password.changed` "Password changed." / `settings.password.added` "Password set."
One bordered group of SettingsRows (icon tile, title, hint, action at right), in order:
1. Password (icon Lock): title `factorSettings.password` "Password"; hint `factorSettings.password.changed` "Changed {when}" (relative time via `crate::format::relative`; empty hint if no date) or `factorSettings.password.none` "This account has no password."; button (default) `settings.password.change` "Change", or with no password `settings.password.add` "Set password".
2. Authenticator app (icon Smartphone): title `factorSettings.totp` "Authenticator app". Not set up: hint `factorSettings.totp.off` "Not set up."; button `factorSettings.totp.add` "Add authenticator app". Set up: hint `factorSettings.totp.on` "Added {date}" (+ " · " + `factorSettings.only` "This is your only second factor. Add another one before you remove it." when it is the only factor); button `factorSettings.totp.remove` "Remove" (Danger; disabled when only factor, no tooltip).
3. Passkeys head row (icon Key): title `factorSettings.passkeys` "Passkeys"; hint `factorSettings.passkeys.none` "No passkeys yet." only when empty; button `factorSettings.passkeys.add` "Add passkey" drawn ONLY when the instance allows passkeys, silently absent otherwise.
3b. One row per passkey (icon Fingerprint): title = passkey name; hint = created date (`crate::format::day`) (+ only-factor text); button `factorSettings.passkeys.remove` "Remove" (Danger; disabled if only factor). The `removeLabel` accessible-name strings (`factorSettings.totp.removeLabel`, `passkeys.removeLabel`) are not wired.
4. Backup codes (icon Shield): title `factorSettings.codes` "Backup codes"; hint `codes.none` "No backup codes left. Make new ones so you are not locked out." / `codes.one` "1 of 10 left" / `codes.other` "{count} of 10 left"; button `factorSettings.codes.make` "New codes".
Dialogs:
- Step-up "Confirm it is you" (`step_up.rs`, ConfirmDialog `stepup`, Accent). Title `factorSettings.stepUp.title` "Confirm it is you". Proof by account (`settings.rs proof()`): has password -> Password; no password + passkeys -> Passkey; else Code. Password: body `stepUp.body` "Type your password to change how you sign in."; masked field `stepUp.password` "Password"; confirm `stepUp.confirm` "Confirm". Code: body `stepUp.codeBody` "Type the code from your authenticator app, or a backup code, to change how you sign in."; field `stepUp.code` "Code" (6-digit TOTP or 26-char backup code); confirm "Confirm". Passkey: body `stepUp.passkeyBody` "Use one of your passkeys to change how you sign in."; no field; confirm `stepUp.usePasskey` "Use passkey" (system browser ceremony). Busy `stepUp.working` "Checking…"; cancel `factorSettings.cancel` "Cancel". Warn banner on re-ask: `stepUp.expired` "That took too long. Confirm it is you again." or `stepUp.again` "Nothing was added. Confirm it is you again to try once more." Errors: `factor.error.required` "Fill in this field."; `stepUp.failed` "That password did not work."; `stepUp.codeFailed` "That code did not work."; `stepUp.passkeyFailed` "Your passkey did not confirm it is you. Try again."; `stepUp.passkeyUnsupported` "This Dilla instance needs an update before the desktop app can use passkeys. Use a backup code, or do this from your browser."; `factor.error.rateLimited` "Too many attempts. Wait a moment, then try again."; `factor.error.tooMany` "Too many attempts. Try again in {seconds} s."; `factor.error.network` "The connection dropped. Check it and try again."; `factorSettings.error.other` "That did not work ({code}). Try again." Enter in the field submits; field cleared after each submit. Same dialog is used app-wide via `ask_step_up` (Bot capability saves).
- Add authenticator app (`setup.rs`, form Dialog `factor-dialog`, Origin::Settings; skips the choice step): title `factor.totp.title` "Set up your authenticator app"; loading `factor.totp.loading` "Making a setup key…"; body `factor.totp.body` "In the app, add an account and scan this code. If you cannot scan it, type the setup key instead."; QR (132px), label `factor.totp.key` "Setup key", mono grouped key, "Read the setup key aloud" button (`readAloud.setupKey`), button `factor.totp.copyKey` "Copy"; six-box code field (autosubmits 350 ms after the 6th digit; Enter submits; paste works), hint `factor.totp.codeHint` "Six digits. The app shows a new one every 30 seconds."; errors `factor.error.required`, `factor.error.codeFormat` "A code has six digits.", `factor.error.code` "That code did not match. Type the code the app shows now, and check that your phone sets its clock automatically."; footer primary `factor.totp.submit` "Continue" (busy `factor.totp.working` "Checking…"); close label "Cancel". Then Codes step, then dialog closes and the result line shows.
- Add passkey (same dialog): title `factor.passkey.title` "Add a passkey"; body `factor.passkey.body` "Your system asks where to keep the passkey: on this computer, your phone or a security key. Keep it on this computer only if no one else uses it." (DO); field `factor.passkey.name` "Passkey name", prefilled `factor.passkey.defaultName` "Passkey {n}", hint `factor.passkey.nameHint` "So you can tell your passkeys apart later. Up to 64 characters."; errors `factor.error.required`, `factor.error.nameLong` "That name is too long. Try a shorter one."; footer `factor.passkey.submit` "Add passkey" (busy `factor.passkey.working` "Waiting for your passkey…"); Enter in the name submits; ceremony runs in the system browser. Dialog banner (Danger): `factor.error.desktopUnsupported` "This Dilla instance needs an update before the desktop app can use passkeys. Do this from your browser.", `factor.error.rateLimited`, `factor.error.other`. The step-up token is single use: a retry re-asks step-up with `stepUp.again`.
- Codes step (inside the add dialog): title `factor.codes.title` "Your backup codes"; body `factor.codes.body` "If you lose your phone or your passkey, each of these codes signs you in once in its place. Keep them with your recovery key, away from this computer."; `factor.codes.notKey` "Backup codes are not your recovery key. You still need the recovery key to add a device." (DO); list label `factor.codes.label` "Backup codes"; Copy `factor.codes.copy`; checkbox `factor.codes.ack` "I have written down or printed my backup codes"; hint while unticked `factor.codes.ackHint` "Tick the box to continue."; primary `factor.codes.next` "Continue" disabled until ticked; close label here `dialog.close` "Close" (other steps "Cancel").
- Remove factor (ConfirmDialog `signin-confirm`, Danger): title `factorSettings.removeTitle.totp` "Remove the authenticator app?" / `removeTitle.passkey` "Remove {name}?"; body `removeBody` "You can no longer sign in on a new device with it. Devices that are already set up keep working." (DO); confirm `removeConfirm` "Remove"; busy `removeBusy` "Removing…"; cancel "Cancel". Errors: `factorSettings.error.only` "You cannot remove your only second factor." (409), `error.changed` "Your sign-in settings changed on another device. Check them and try again." (404 / 403), else network/rate copies or `error.other`.
- New backup codes (ConfirmDialog `signin-confirm`, Accent): title `codes.makeTitle` "Make new backup codes?"; body `codes.makeBody` "Your old backup codes stop working at once."; confirm `codes.makeConfirm` "Make new codes"; busy `codes.makeBusy` "Making codes…"; cancel "Cancel". After confirm -> step-up -> Dialog `signin-codes-dialog`: title `codes.newTitle` "Your new backup codes"; body `codes.newBody` "Your old backup codes no longer work. Each of these signs you in once in place of your second factor. Keep them with your recovery key, away from this computer."; code list + Copy; close label "Close". No Print (`factor.codes.print` unused), no download.
- Password (ConfirmDialog `password-dialog`, Accent): with password: title `settings.password.titleChange` "Change your password", body `bodyChange` "Signing in on a new device will ask for the new password. Devices that are already set up do not ask again." (DO), confirm `confirmChange` "Change password"; without: `titleSet` "Set a password", `bodySet` "With a password you can sign in on a new device with it and your second factor." (DO), confirm `confirmSet` "Set password"; busy `settings.password.busy` "Saving…"; cancel `settings.password.cancel` "Cancel". Masked fields 12px apart: `settings.password.old` "Current password" (only when a password exists); `settings.password.new` "New password" with hint `newHint` "At least 12 characters."; `settings.password.confirm` "New password again". Errors: `error.oldRequired` "Type your current password.", `error.short` "Use at least 12 characters.", `error.mismatch` "The two passwords do not match.", `error.wrong` "That password did not work.", `error.other` "That did not work ({code}). Try again.", plus network/rate copies. A first password on an account that holds a factor goes through step-up first; changing uses the old password as proof. No Enter-to-submit on these fields. `settings.password.username` and `error.stale` are unused.
Forced / required second-factor screen (outside Settings; `forced.rs`, `app.rs:1111-1131`): full-page auth card (`AuthFrame`, `Origin::Required`). Step Choose: title `factor.choose.title` "Add a second factor"; body `factor.choose.required` "Your account needs a second factor before you can continue. {instance} asks every account for one."; no-password line `factor.choose.noPassword` "Your account has no password, so its second factor is a passkey."; ChoiceCards: "Authenticator app" (`choose.app`; hint `appHint` "A six-digit code that changes every 30 s"; hidden when the account has no password) and "Passkey" (`choose.passkey`; hint `passkeyHint` "Touch ID, Windows Hello or a security key"; disabled with `passkeyOff` "Passkeys cannot be used here. Use an authenticator app." when the instance disallows it); primary `factor.choose.next` "Continue". Then Totp / Passkey / Codes steps as above (with `factor.back` "Back" link under the action), then Done: title `factor.done.title` "Second factor added", body `factor.done.totp` "Signing in on a new device now takes your password and a code from your authenticator app." or `done.passkey` "You can now sign in on a new device with this passkey.", primary `factor.done.next` "Open Dilla". Under the card a link `devices.forget` "Forget this device" opens ConfirmDialog `factor-forget-confirm` (Danger): title `devices.forgetTitle` "Forget this device?", body `devices.forgetBody` "This clears Dilla’s data from this device and signs it out. The device stays in your account’s device list until you remove it from another device.", confirm `devices.confirmForget` "Forget", busy `devices.working` "Working…", cancel `signin.cancel` "Cancel". Sign-up variant (`Origin::Signup`): choose body `factor.choose.bodySignup` "Required for signing in on a new device."; totp title `factor.totp.titleSignup` "Enter your code"; primary `factor.totp.verify` "Verify"; code hint sits above the boxes.
Not in this section: recovery key (cannot be viewed or regenerated in user settings; only typed into Devices/Sync dialogs).
Keyboard: step-up Enter submits; code field takes digits, Backspace, Ctrl/Cmd+V paste, Enter submit; passkey name Enter submits; password dialog no Enter.

### 3.3 Devices

![Devices](shots/user-devices.png)
![Recovery-key dialog](shots/user-devices-sign-out-dialog.png)

Header: `devices.title` "Devices"; intro `devices.body` "Every device that holds your keys." (DO). Read failure: Danger Banner `settings.error.other` "That did not work ({code}). Try again." (no retry). Read once per opening; no loading text, no empty state (this device's row is synthesized from the local identity if the list is missing, so Sign out stays reachable).
List: one grouped card (10px radius, hairlines). Order: this device first, then live devices newest-seen first, then removed devices. Row (`DeviceRow`): 32px tile with MonitorSmartphone icon; name (SM semibold): stored label, else for this device `devices.renameSuggestion` "{browser} on {os}" -> "Dilla on Linux/macOS/Windows", else `devices.unnamed` "Unnamed device"; uppercase tag chips: platform tag on own row "Desktop · {os}" (`devices.platform.desktop`) and `devices.thisBrowser` "This device" (DO; accent chip). Meta line (XS fg-2): optional state + " · " + seen. State: `devices.revoked` "removed" or `devices.unlisted` "not yet in the device list". Seen: own `devices.subOwn` "active now · {id6}" (DO); other `devices.subOther` "active {when} · {id6}" (when from local `time_ago`: "now", "N minutes ago", "yesterday", "N days ago", "last week", "N weeks ago", "last month", "N months ago", "last year", "N years ago"); never seen = id6 only (first 6 hex chars of the device id).
Row actions (right): own live row: "Sign out" (`workspace.signOut`, default variant) -> key dialog. Other live device in the signed list: "Remove" (`devices.revoke`, Danger) -> key dialog. Live but not in the signed list: "Remove" (Danger) -> plain confirm. Removed: no button. "Rename" is only in the row's context menu (right-click, Shift+F10 or Menu key; row is one Tab stop, a11y group = name + tag + state; menu label `signalSettings.menu.device` "{name} menu", item `devices.rename` "Rename"); not offered on removed rows. Removal toast `devices.removed` "{device} removed" (not after sign out or rename).
Dialogs (`section.rs dialogs()`):
- Rename (Dialog `devices-rename`, close label `dialog.close` "Close"; not destructive): title `devices.renameTitle` "Name this device"; TextField label `devices.renameLabel` "Device name"; hint `devices.renameBody` "The server can change it, so check a device by its id before you remove it."; note `devices.renameServerReads` "The server can read this, like your display name."; prefilled with current name (own without label: the suggestion); max 64; empty clears the name; footer button `devices.renameSave` "Save" (accent; busy `devices.working` "Working…"). Errors: invalid name (over 64 or control characters) -> "That did not work (E_BAD_INPUT). Try again."; server refusal -> `settings.error.other`; offline -> "Couldn’t reach the server. Try again." Enter saves. No initial focus set. Esc / Close blocked while busy.
- Remove with recovery key (`recovery_key_dialog`, `devices-key-dialog`): title `devices.revokeTitle` "Remove this device?"; first line = device name + first 8 id chars; body `devices.revokeBody` "The device is signed out everywhere and leaves every conversation. Enter your recovery key to confirm."; field `devices.keyLabel` "Recovery key" (40px, unmasked, no placeholder), live hint `signin.key.hint` "{n} of 52 characters" (separators and case not counted); confirm `devices.confirmRevoke` "Remove" (Danger; blocked until 52 characters; busy "Working…"); close label "Close". Errors: field `signin.error.keyLength` "A recovery key has 52 characters." (short submit or E_KEY_LENGTH) / `devices.error.wrongKey` "This is not the recovery key of this account."; any other refusal = Danger banner above the field (`settings.error.other` or "Couldn’t reach the server. Try again."). Initial focus: key field. Enter submits. Typed key kept after refusal, emptied on close.
- Sign out and remove this device (same key dialog, no subject line): title `devices.signOutTitle` "Sign out and remove this device?" (DO); body `devices.signOutBody` "This device is removed from your account and its data here is cleared. You can sign in again later with your password and recovery key. Enter the key to confirm."; confirm `devices.confirmSignOut` "Sign out" (Danger). Leaves any call first.
- Remove unlisted device (ConfirmDialog `devices-remove-unlisted`, Danger): title `devices.removeUnlistedTitle` "Remove this device?"; subject line name + id8; body `devices.removeUnlistedBody` "This device signed in with your password but is not in the device list, so it cannot read anything. Removing it needs no recovery key."; confirm `devices.confirmRevoke` "Remove"; busy "Working…"; cancel = `settings.editing.keepEditing` "Keep editing". Error under fields. Initial focus: Cancel.
Strings that exist but are not in this desktop section: `devices.forget` (only forced screen / boot), `devices.refresh`, `devices.platform.note`, `devices.rootMismatch`, `devices.cap.*`, `devices.lastSeen`.

### 3.4 Sync

![Sync off](shots/user-sync-off.png)
![Sync on](shots/user-sync-on.png)

Header (`Section`): title `sync.section` "Sync"; intro `sync.intro` "Your settings, read positions, blocks and verifications follow you to your other devices."
Block 1 (SettingsRow, icon Repeat): the row TITLE is the status sentence (no separate label, no hint): off `sync.off` "Sync is off on this device."; on `sync.on` "Synced {when}" (local `time_ago`); `sync.syncing` "Syncing…"; `sync.failed` "Sync didn’t finish. It’ll try again." (no code). Control: off -> button `sync.turnOn` "Turn on sync" (accent); on -> button `sync.now` "Sync now" (default, blocked while syncing). No switch.
Block 2 (only while sync is on/syncing/failed): SettingsRow title `sync.archive` "History backup", hint `sync.archiveIntro` "Your messages are backed up, so a new device can restore them. Only your recovery key opens the backup." + (only when the quota is known) " {used} of {quota} used" (`sync.archiveUsage`, e.g. "2.0 MB of 100 MB used"). No control.
Footnote block `sync.perDevice` (UI size, fg-2): "Audio devices, window layout and system-wide shortcuts stay on this device."
Dialog "Turn on sync" (shared recovery-key dialog, ids `sync-key-*`, Accent confirm): title `sync.turnOn` "Turn on sync"; body `sync.keyPrompt` "Enter your recovery key once to turn on sync on this device."; no subject line; field, count hint, errors, Enter, focus identical to the Devices key dialog; confirm `sync.turnOn` "Turn on sync". Success closes silently (status row changes).
Related, outside the section: shell prompt banner (Info) `sync.banner` "Turn on sync to keep your settings the same on every device." with "Turn on sync" (opens /settings/sync) and "Not now" (`sync.bannerDismiss`; dismissal stored on this device, `sync.bannerDismissed`; focus returns to composer). Other sync strings: `sync.muteKeyRefused`, `sync.deafenKeyRefused`, `sync.keysRefused`.
States: no loading/error state; before the sync check finishes the section reads as Off with "Turn on sync".

### 3.5 Notifications

![Notifications](shots/user-notifications.png)

Header: title `notify.title` "Notifications"; intro `notify.sub` "What reaches you, and how." Everything saves immediately on change to this device's prefs: no confirmation, toast, loading state or footer.
Group 1 (one grouped card):
1. (only if the account has at least one server; shows only the selected server, else the first) Row title = server name (icon Bell), hint `notify.server.hint` "Notify me for"; Segmented [All | Mentions | Nothing] (`notify.mode.all` / `mentions` / `nothing`); default Mentions unless the device default says otherwise.
2. (same condition) Row `notify.everyone.label` "@everyone and @here" (icon AtSign), hint `notify.everyone.hint` "Notify when someone allowed to use them"; Toggle, default ON.
3. Row `notify.desktop.label` "Desktop notifications" (icon MonitorSmartphone), hint `notify.desktop.hint` "Only while Dilla is running" (DO); Toggle, ON only if OS permission is granted and not switched off; disabled, with the hint replaced by `notify.permission.denied` "Blocked by the system. Allow notifications for Dilla in the system settings." or `notify.permission.unsupported` "This system cannot show notifications." Permission undecided = off but enabled.
Group heading `settings.notify.sounds` "Sounds", then group 2:
4. Row `settings.sound.voice` "Call sounds" (icon Volume2), hint `notify.voice.hint` "A sound when you or someone else joins or leaves your call"; Toggle, default ON.
5. Row `settings.sound.ring` "Ring for calls" (icon Bell), hint `notify.ring.hint` "Silent while your status is do not disturb"; Toggle, default ON.
Keyboard: nothing section-specific (standard toggle / segmented focus). Search anchors (`screens/search/settings_index.rs:226-256`): notify-server, notify-everyone, notify-desktop, notify-sounds.

### 3.6 Voice

![Voice](shots/user-voice.png)
![Mic test running](shots/user-voice-mic-test.png)
![Input device select open](shots/user-voice-input-menu.png)
![Overlay on](shots/user-voice-overlay-on.png)
![Voice during a mic test](shots/user-voice-enhanced-unavailable.png)

Gating: all platforms. Platform-dependent: Overlay switch (see 1.5), device lists (Linux lists PipeWire/Pulse devices, else one entry per sound card per docs/user/voice.md). Mic test unavailable while in a call.

Title: "Voice" (`settings.voice.section`). Intro: "Input, output and processing." (`signalSettings.voice.body`).

Layout: one panel with FIVE groups in this order: Devices, Mic test, Input mode, Processing, Overlay; then a status line + warning banners below the panel. Uses its own `voice_settings::layout` group/heading/field primitives (not `SettingsRow`), no row icons.

Every control writes immediately (no Save button). A device or processing change during the mic test stops the test; volume/threshold/mode apply live (`section.rs:392-400`). Slider/meter writes happen on commit (pointer release or key step), not while dragging (`section.rs:585-597`).

#### Top error banner
Danger Banner `voice-error` under the title when a write is refused/fails: "That did not work ({code}). Try again." (`settings.error.other`), code `E_INVALID` or `E_UNAVAILABLE` (`section.rs:103-106,527-536`). Raw error codes shown to user.

#### 1.1 Group "Devices" (`signalSettings.voice.devices`)
Two side-by-side fields:
1. Label "Input device" (`settings.voice.input`): Select, options "System default" (value "", default) + each microphone name. Hint text: none. Below it: slider row:
   - "Input volume" (a11y label; visible row label is "Volume", `signalSettings.voice.volume`), Slider 0-200, default 100, value readout "{n}%". Writes on commit.
2. Label "Output device" (`settings.voice.output`): Select, same options for speakers. Slider "Output volume" (visible "Volume"), 0-200, default 100, readout "{n}%".
States: devices re-listed every 1 s via `watch_host` (`voice_settings/devices.rs`, POLL=1s). No loading state (list is just "System default" until first poll), no "no devices" string, no permission-denied string (none found in voice_settings code). Device lost/reset handled by notices (1.7).

#### 1.2 Group "Mic test" (`signalSettings.voice.test`)
Header row: heading "Mic test" + right-aligned CheckButton (toggle button): "Let’s check" (`testStart`) / "Stop testing" (`testStop`). Disabled while in a call (and not already testing).
Description line under header (one of, in priority):
- test failed: "The microphone test could not start." (`settings.voice.testFailed`)
- in call: "Microphone testing is unavailable during a call." (`settings.voice.testCall`)
- else: "Talk normally. The bar is your level; the white line is where Dilla starts sending your voice. Your voice plays back so you hear what others hear, so wear headphones." (`testHint`)
Extra line only if Echo cancellation is off: "Echo cancellation is off: use headphones, or your speakers will feed back into the mic." (`testEchoOff`)
Then: SensitivityMeter (label "Sensitivity threshold"; draggable white line; arrow keys 1 dB, Page Up/Down 10 dB, `sensitivity_meter.rs:278`, docs voice.md); commit on release.
Readout row: StatusPill ("Not testing" / "You’re being heard" / "Too quiet to send") + "level {value}" ("level —" when idle) + "threshold {value}" (dB).
Switch row: "Set sensitivity automatically" (`signalSettings.voice.auto`), default ON; hint ON: "Dilla picks the threshold from your room noise. Turn off to drag the line yourself." / OFF: "Drag the white line on the meter to set the threshold." Manual default -50 dB.
Test runs max 10 s loopback (`mic_test.rs:30`, 15 s setup timeout `:28`). Processor status line below panel (1.7).

#### 1.3 Group "Input mode" (`signalSettings.voice.inputMode`)
- Segmented (tall) label "Input mode": "Voice activity" (`vad`, DEFAULT) | "Push to talk" (`ptt`).
- Only when "Push to talk" is chosen, two fields appear (grid):
  a. Label "Shortcut" (`settings.voice.pttKey`): KeyCapture button. Shows the chord ("Ctrl+Space", "F13") or "No key set" (`pttNone`, default; there is no default key). Button text "Change" (`settings.voice.pttSet`; also when no key is set) / "Cancel" while listening. Listening shows "Press a key…". Footnote under it (`keyboard::ptt_hint`): "Works only while the Dilla window is active. Any key that doesn’t type text, such as F5, Insert or Ctrl+Space." or, when Keyboard > "Shortcuts work in other apps" is on: "Works in other apps too. Any key that doesn’t type text, such as F5, Insert or Ctrl+Space."
  b. Label "Release delay" (`signalSettings.voice.release`): Slider 0-1000 ms, step 20, page 100, default 200, readout "{n} ms". Footnote: "Keeps sending this long after you let go, so word endings aren’t cut."
- While capturing, a prompt line under the group: "Press the key or keys to use. Escape cancels. It works only while the Dilla window is active." (`settings.voice.pttPrompt`) or global variant "Press the key or keys to use. Escape cancels. It works in other apps too." (`pttPromptGlobal`). Refusals replace it: "That key types text. Use one that doesn’t, such as F5 or Insert, or hold Ctrl with it." (`settings.voice.pttRefused`) or "Already used for {action}" (`signalSettings.keyboard.usedBy`, action = Search/Mute/Deafen/"text editing"/"another shortcut in Dilla").
Capture keyboard behaviour (`section.rs:~422-470`, `ptt::capture`): the capture button grabs focus; keys are taken via `voice_keys::listen` before bindings; Escape, Enter, or Space alone = Cancel (`dilla-client/.../ptt.rs:275`); a modifier alone = wait; Tab/blur ends capture (`on_blur`); clicking the button again cancels; another capture starting cancels this one. Accepted chord is saved at once (`Setting::PttChord`).
Saved PTT key = instance pref (docs: "kept for the instance"), whereas mute/deafen keys are per device.

#### 1.4 Group "Processing" (`signalSettings.voice.processing`)
1. Row "Noise suppression" (`settings.voice.noise`), Segmented: "Automatic" | "Lightweight" (DEFAULT) | "Off". Row hint changes with value: Automatic "Picks the best processor this device can run. Falls back to RNNoise." / Lightweight "Lower CPU, removes less" / Off "Raw microphone, nothing removed".
2. Row "Echo cancellation" switch, default ON; hint "Stops your speakers from feeding back into the mic".
3. Row "Automatic gain control" switch, default ON; hint "Evens out loud and quiet speech".
(Docs say a switch the system cannot apply is not shown; code always shows both.)

#### 1.5 Group "Overlay" (`signalSettings.voice.overlay`)
- Row "Show who’s speaking over other apps" switch (`overlayShow`), default OFF (device pref, `OverlayPrefs`). Hint when available: "Shows over games and other apps while you’re in a call and Dilla isn’t in front. Anyone who sees your whole screen, in a stream or a screen share, sees it too."
- When unavailable the switch is forced off + disabled and the hint is the reason: "Not available on this desktop: it doesn’t let apps draw over other windows (GNOME doesn’t). KDE Plasma, Hyprland and Sway do." (`overlayNoLayerShell`, Linux Wayland without layer-shell) or "Not available in an X11 session. Log in to a Wayland session to use it." (`overlayNoX11`). Set by `overlay/controller.rs:202-206,242`. Windows/macOS use their own overlay window path (`overlay/platform.rs`), so this gating is Linux-specific.
- Only when switch is on: row "Corner" Segmented: "Top left" (DEFAULT) | "Top right" | "Bottom left" | "Bottom right".
- Overlay write failure uses the same top banner E_UNAVAILABLE.

#### 1.6 What is NOT in the Voice section
- No "Call sounds" / "Join and leave sounds" / "Ring for calls" / soundboard switches. `voice_settings/sounds.rs` is audio synth/player only (no UI). Sounds switches live in Settings > Notifications under heading "Sounds" (`screens/notify/mod.rs`, strings `settings.notify.sounds`="Sounds", `settings.sound.voice`="Call sounds", `settings.sound.ring`="Ring for calls"). Docs voice.md:553-567 correctly say "Settings -> notifications -> sounds -> call sounds", but docs/user/voice.md:226 says Voice has "five groups" (true) and docs/superpowers/plans/2026-12-16-stream-camera-cues.md:22 says "add 'Call sounds' to Settings > Voice" (stale/wrong).
- No camera/screen-share device settings, no per-user volumes (those are call-panel; `volumes` live in `VoiceValues` only).
- Output device also governs where sounds play (`sounds::set_output_device`).

#### 1.7 Notices, status (below panel; not part of a group)
- Status line (muted text), only during/after a test: "Microphone processing: {processor}." where processor = "Suppression off" / Standard / Enhanced names; may append "Enhanced suppression could not start; using Lightweight." (`settings.voice.processor`, `.fallback.enhanced-failed`).
- Warn Banners (one per distinct notice, never auto-dismissed; cleared when the matching device is re-picked):
  - MicLost: "Microphone processing failed. Reconnect or select your microphone again."
  - EnhancedFailed: "The audio processor stopped. A fallback processor is in use."
  - SpeakerLost: "The speaker was disconnected and no other is available. Nothing is played until one is connected." (const `voice_settings/mod.rs:60`)
  - InputReset: "Your saved microphone isn’t available any more, so Dilla uses System default. Choose another in the list above." (`mod.rs:64`)
  - OutputReset: "Your saved speaker isn’t available any more, so Dilla uses System default. Choose another in the list above." (`mod.rs:68`)
  - MicSwitched: "Your microphone was disconnected. Dilla switched to System default." (`mod.rs:73`)
  - SpeakerSwitched: "Your speaker was disconnected. Dilla switched to System default." (`mod.rs:81`)
  - (SPEAKER_NOT_OPENED "Your speaker could not be opened. Dilla is using System default." exists, `mod.rs:86`, used by call code, not rendered by this section.)
- "list above" wording in InputReset/OutputReset assumes the select sits above the notice (true).

#### Voice oddities (file:line)
1. Sound switches are in Notifications, not Voice, yet use the Voice output device; the user-facing name changed: code/tests/release notes/TOLERANCES.md say "Join and leave sounds" (`dilla-client/src/features/notify.rs:41,208,1556`; `docs/releases/desktop/0.2.0-alpha.30.md:33`; `docs/superpowers/plans/2026-12-04-live-bugs.md:142`; `parity/TOLERANCES.md:184`), shipped label is "Call sounds" (`strings/en.ts:820`, `strings.rs:1865`). Doc voice.md:561 lowercases it "call sounds".
2. Slider label mismatch: visible row label is "Volume" for both, a11y label "Input volume"/"Output volume" (`section.rs:587-589` vs `616,637`).
3. Same-kind control inconsistency: Noise suppression is a 3-way Segmented with a hint in the left column (control_row), Echo/AGC are switch_rows, Input mode is a standalone tall Segmented with a heading AND a label of the same text ("Input mode" appears as heading and as segmented label, `section.rs:781,789`); Overlay "Corner" is a Segmented of 4 (long, could be a select).
4. Mic-test "Auto sensitivity" switch sits in the Mic test group while its twin "Input mode" PTT gate behaviour (docs: PTT turns the gate off) is not signalled in the UI (threshold meter stays active in PTT mode).
5. "Change" is the button label even when no key is set (`settings.voice.pttSet`="Change"), where Keyboard has the same label; the string key says "Set".
6. PTT key lives in two places: Voice (label "Shortcut") and Keyboard (label "Push to talk"); the PTT chord is an instance pref but mute/deafen are device prefs (`keyboard.rs:318-326`), so one table mixes two scopes.
7. PTT row is hidden entirely unless mode = Push to talk, so Keyboard > Push to talk can be edited while Voice's field is hidden.
8. Raw `E_*` codes in the error banner; no friendly strings (`section.rs:534`).
9. Several strings live only as Rust consts (`voice_settings/mod.rs:60-86`), not in `strings/*.ts` ("native-only copy"), so they are outside the string pipeline.
10. Docs claim "Automatic (beta)" and "a switch the system cannot apply is not shown"; code shows plain "Automatic" and always shows both switches.
11. Section has no Save; but PTT release/volume use commit-on-release while Segmented/switch apply instantly (no pending indicator anywhere, unlike Appearance which shows "Applying preference…").

---------------------------------------------------------------------------

### 3.7 Keyboard

![Keyboard](shots/user-keyboard.png)

Gating: all platforms; the "other apps" switch depends on platform/session (see 2.1). `Cmd` glyphs on macOS, "Ctrl"/"Alt" elsewhere (`platform_keys`, `keyboard.rs:79-96`).

Title: "Keyboard" (`keyboard.title`). Intro (`section_body`): "Shortcuts work while the Dilla window is active." or, when the global switch is on: "Mute, deafen and push to talk work in other apps too; the other shortcuts work while the Dilla window is active."

#### 2.1 Above the table: switch row (`global_switch`, `keyboard.rs:219-238`)
- Label "Shortcuts work in other apps", Toggle, default OFF (per device, `native::global_keys`). Hint: "Mute, deafen and push to talk work while another app has focus." or, when the session cannot do it, the disabled reason replaces the hint:
  - "This desktop doesn’t offer system-wide shortcuts" (NoPortal)
  - "Your system didn’t allow system-wide shortcuts" (PortalRefused)
  - "System-wide shortcuts aren’t available here" (NoBackend)
  - "Dilla isn’t allowed to see keys pressed in other apps" (PermissionDenied, non-mac) / macOS: "Allow Dilla in System Settings → Privacy & Security → Input Monitoring"
  - "This key isn’t on your current keyboard layout" (NotOnLayout)
  - "Another shortcut uses this key on your current keyboard layout" (TakenOnLayout)
- Disabled only when unsupported AND currently off (an ON switch can always be turned off, `keyboard.rs:235`).

#### 2.2 Table (one grouped list, rows in on-screen order; `SHORTCUTS`, `keys.rs`)
Row label | keys shown (non-mac) | editable
1. "Search" | Ctrl+K | no
2. "Mute" | Ctrl+⇧+M (default ctrl-shift-m) | Change/Reset
3. "Deafen" | Ctrl+⇧+D (default ctrl-shift-d) | Change/Reset
4. "Push to talk" (inserted after Deafen, `keyboard.rs:rows`) | "No key set" (no default) | Change/Reset
5. "Close a window" | Esc | no
6. "Jump to present" | Ctrl+End | no
7. "Open search" | Ctrl+/ | no
8. "Call the open direct message" | Ctrl+⇧+Enter (string chord "⌘+⇧+Enter") | no
9. "Jump to the first unread message" | Shift+Page Up (literal, `keyboard.jumpUnread`) | no
Fixed rows show a KeyHint (one keycap per key). Voice rows show keycaps or "No key set" (muted) or "Press a key…" while listening, plus buttons: [Reset (ghost, only when changed and not listening)] [Change | Cancel while listening].
Row hints (under label): for a dropped key: "Your key {key} types text, so it no longer works. Change it or reset it." (`signalSettings.keyboard.dropped`; also forces Reset to show); else, if the other-apps switch is on, the registration state: "Works in other apps" / "Waiting for your system’s permission" / "In other apps: {trigger}. Change it in your system settings." / "No key assigned in other apps. Set one in your system settings." / one of the unsupported reasons above.
Prompt line under the table while capturing: "Press the key or keys to use. Escape cancels." (`signalSettings.keyboard.prompt`) or the refusal ("That key types text. Use one that doesn’t, such as F5 or Insert, or hold Ctrl with it." / "Already used for {action}").
Capture behaviour (`keyboard.rs:318-380`): Change grabs focus on that row's button; Escape/Enter/Space alone cancels; Tab/blur ends capture; pressing the button again cancels; only one row at a time; refused chord keeps listening; accepted chord saves immediately (no confirm). Reset sets default (mute/deafen) or clears (PTT). Save failure is only logged (`log::warn`, `keyboard.rs:~405`), no UI error.
Empty/loading/error states: none (static table). No fixed-row editing; no "reset all".

#### Keyboard oddities
1. Push to talk is editable here AND in Voice (labels differ: "Push to talk" vs "Shortcut"); capture prompts differ (Keyboard prompt omits the scope sentence the Voice prompt has).
2. Mixed scopes in one table: mute/deafen per device (ruling R20, synced record), PTT per instance; no UI says so.
3. Label pairs are confusing/overlapping: "Search" (Ctrl+K) vs "Open search" (Ctrl+/); "Mute"/"Deafen" short vs `keyboard.muteAction` "Mute or unmute" unused here.
4. Row order puts Push to talk between Deafen and "Close a window" (inserted code-side, not in `SHORTCUTS`; `keyboard.rs:rows`), and "Jump to the first unread message" is the only row whose key string is a literal ("Shift+Page Up") rather than a ⌘/Ctrl pair.
5. Save failure silent (log only).
6. The "other apps" switch is the only switch above a table; its reasons are about several unrelated causes in the same hint slot.
7. Intro string key changed meaning: `signalSettings.keyboard.body` was "...while the dilla tab is active" (web), overridden to "window".

---------------------------------------------------------------------------

### 3.8 Appearance

![Appearance](shots/user-appearance.png)

Gating: all platforms. Same entity as Profile/Devices (`UserSettings`); reads `load_appearance()` on entry.
Title: "Appearance" (`appearance.title`); NO intro text (`section_header(..., None)`).

Rows (one grouped list of three SettingsRows, each with an icon):
1. "Theme" (`appearance.theme.label`, icon Eye): Segmented with the single option "Signal" (selected; no on_change, effectively a static label). Default Signal.
2. "Density" (`workspace.density`, icon LayoutGrid): Segmented "Regular" (DEFAULT) | "Compact". Applies at once to the whole window (`crate::density::set`). Not "Cozy" (web parity; comment `appearance.rs:7-8`).
3. "Reduced motion" (`workspace.motion`, icon Activity): Segmented "Use system setting" (DEFAULT) | "On" | "Off". Applies at once.
No helper/hint text on any row.
States: while saving a line "Applying preference…" (`workspace.preference.pending`); failure Danger banner "Could not keep this preference. Try again." (`workspace.preference.error`, id `appearance-failed`); load failure Danger banner "That did not work ({code}). Try again." (`settings.error.other`, id `appearance-load-error`). Without a client (fixtures) choice is held locally.

Oddities:
1. Theme is a one-option Segmented (non-functional control) - pretend choice.
2. Row label "Reduced motion" but option "On" means reduced motion on; "Off" means full motion; "Use system setting" - ambiguity of On/Off wording.
3. Rows have icons; Voice rows do not; Keyboard rows do not; Privacy toggle rows do (Link, Image).
4. Intro missing (every other section here has one except Diagnostics).
5. No font size / zoom / language here (not in the app at this commit).

---------------------------------------------------------------------------

### 3.9 Privacy

![Privacy](shots/user-privacy.png)
![Changed key and blocked list](shots/user-privacy-changed-key.png)
![Compare dialog](shots/user-privacy-compare.png)

Gating: all platforms. Wide frame. Two toggle rows only render with a running client (`dm_gif_privacy` needs `ctx.client`, `attachments/mod.rs:1193`; `link_previews_row` needs `previews::source_for(client)`, `privacy.rs:link_previews_row`). Entering the section calls `client.trust().start()`.
Title: "Privacy" (`privacy.section`) as an a11y level-1 heading that receives focus after a verification. Intro: "People you share conversations with. Compare safety numbers with someone to verify them." (`privacy.body`).

On-screen order:
#### 4.1 Toggle row "GIFs in direct messages" (`gif.dm.title`, icon Image)
Toggle (Row fit). Hint: "Searches and picks go through a shared server and Giphy, outside end-to-end encryption. This choice applies to this account on this device. Turning it on asks for confirmation before using a new server." Applies at once; on write failure a toast "Could not keep this preference. Try again." (`workspace.preference.error`). (Toast here vs banner in Appearance for the same string.)
#### 4.2 Toggle row "Link previews" (`previews.setting`, icon Link)
Toggle, default OFF. Hint: "Show a preview of links you write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it." Applies at once; no error path.
#### 4.3 Contacts list (no heading; one grouped list of TrustRows, avatar + name + state)
Per contact (`row_text`, `privacy_row` rules in `dilla-client/src/state/trust.rs:206`):
- State line: "Verified" (label tone) / "Not compared yet" (muted) / "Safety number changed" (danger) / "This device is not on the contact’s list." (warn, for unlisted).
- Action: ghost button "Compare safety numbers with {name}" (shown when shared, not changed, not unlisted; or changed+shared+comparable key) -> opens the compare dialog.
- Else if no shared conversation: note "Open a conversation with this person to compare numbers."
- Detail line when changed with no key to compare: "This contact’s safety number changed, but no device list shows the new key, so there is nothing to compare yet. Sending is paused where their changed device is a member until it’s removed."
Empty state: NOTHING is rendered when there are no contacts (no empty string; heading-less gap).
#### 4.4 "Blocked people" (`block.listTitle`, group heading)
Body: "Blocked people can’t ring you, and their messages don’t notify you or count as unread. They are not told. This list is kept on this device only." Rows: person name (sorted case-insensitive) + ghost button "Unblock" (applies at once via `members::set_blocked`, no confirm). Empty: "You haven’t blocked anyone." / unreadable list: "This device could not read your blocked list, so no blocks apply right now. Restart Dilla to read it again."

#### 4.5 Dialog: safety-number compare (`compare.rs`, drawn over the window by shell and settings host)
- Title "Compare safety numbers"; close button/label "Close" (`dialog.close`); Escape closes and returns focus to the opener; focus trapped (shared `Dialog`). After successful verify, dialog closes and focus goes to the Privacy heading.
- Header line: "{name} · {Verified|Not compared yet|Safety number changed|This device is not on the contact’s list.}"
- Instructions: "Open Privacy on both devices. Read the 12 blocks of five digits to each other in person or on a call you started yourself."
- Loading: "Working out the number…"
- Twelve groups of five digits; button "Copy number" (copies, approves nothing).
- First-seen only: "This is the first key this device saw for {name}. The server could have shown a different one. Compare numbers to verify."
- Disclosure "Public key" (shows 64-hex key); "Show QR code" / "Hide QR code"; QR label "safety number as a qr code".
- Check box "Yes, all 12 blocks match" (must be ticked for exactly this comparison).
- Footer primary (Accent) button "Mark as verified", disabled until permitted (shared, listed, current key not moved, valid 12 groups, key shown, confirmed).
- Errors: "The number could not be worked out. Close this and try again." (`privacy.loadFailed`); "The key changed while you compared. Close this and compare the new number." (`privacy.keyMoved`, also on key change while open or stale device list); "This could not be marked as verified. Close this and compare again." (`privacy.verifyFailed`).
- Changed-key alerts elsewhere (not settings): banners/composer pause in `dms/conversation.rs` (strings `privacy.changedAlert`, `privacy.ownChanged`, "Open devices"); not in this section.

#### Privacy oddities
1. Section holds unrelated things: two feature-consent toggles (GIFs, link previews) above the trust list, then trust list, then blocked list; only the blocked list has a heading.
2. Trust list has no heading and no empty state.
3. Blocked-list copy says "kept on this device only" while GIF consent says "this account on this device" - both device-local but blocklist is under "Privacy" with no sync note.
4. Dialog string casing inconsistent: "Public key" vs QR label "safety number as a qr code" (lowercase, `privacy.qrLabel`); button "Mark as verified" vs checkbox "Yes, all 12 blocks match" vs web legacy `privacy.verify`="All 12 blocks match" (overridden).
5. Same error string "Could not keep this preference. Try again." appears as banner (Appearance), toast (GIF toggle); link-previews toggle has no error handling.
6. Row action label "Compare safety numbers with {name}" is long and repeated per row; web string `privacy.compare` was "Compare with {name}" (overridden).
7. Doc: voice.md also covers "A contact's safety number changed" (voice stops) - cross-reference only.

---------------------------------------------------------------------------

### 3.10 Diagnostics

![Diagnostics](shots/user-diagnostics.png)

Gating: all platforms, all users (no developer flag). Wide frame. Read-only except Copy.
Title: "Diagnostics" (`diagnostics.title`); no intro.

On-screen order:
1. Grouped fact list (SettingsRows, value right-aligned, SM text):
   - "Connection": literal lowercase English "offline" | "connecting" | "online" (NOT localized strings, `section.rs:connection_word`)
   - "Generation": number, or empty string when none
   - "Instance": instance name or "–"
   - "Devices": count or "–"
   - "Key packages": "{count|–} · {clock time of last attempt} · {stable E_ code of last error}" (parts omitted if unknown)
2. If any slow routes: heading "Slowest requests" + table (columns "Request", p50, p95, "Count"; cells "{n} ms"). Column header strings for p50/p95 = `diagnostics.slowRoutes.p50/.p95` (not matched in the Rust string dump; literal keys). Max 5 routes (`SHOWN_ROUTES`).
3. Errors: last 20 recorded error codes, each "{E_CODE} {HH:MM...}"; empty: "No errors recorded" (`diagnostics.empty`).
4. Row "Copy codes" (`diagnostics.copy`) with button "Copy codes": copies the last-N codes, newline separated, to the clipboard. No confirmation toast/state.
No loading state; values are live state.
Keyboard: Copy button is a tab stop (`diag-copy-focus`).

Oddities:
1. Connection words are hard-coded lowercase English, unlike all other strings.
2. Row label "Devices" duplicates the "Devices" settings section name but means device count.
3. Row label and button both "Copy codes" (label-in-row duplicates button).
4. No feedback after Copy; no "Copied".
5. No app version, build, log path or update status here (see 6): "Diagnostics" is server/connection facts only.
6. "Generation" is jargon; empty value displays nothing, not "–", inconsistent with the other facts.

---------------------------------------------------------------------------

### 3.11 Overview

![Overview](shots/server-overview.png)
![Overview, AFK row](shots/server-overview-afk.png)

- Gating: manage_community (model.rs:101). Nav/frame title "Overview"; h2 `admin.overview.title` "Overview", sub-line = the server's name (draw.rs:157). No intro paragraph.
- Rows (one grouped card, draw.rs:163-304):
  1. **Server icon** (avatar.icon.label), Image icon. Control: picture + drop target + "Change" + "Remove" buttons (picture_flow::Row). Progress text "Preparing…" / "Uploading…" / "Sharing…". Refusal on its own line (avatar.error.*): "Use a PNG, JPEG, WebP or GIF image." / "That image is over 10 MB." / "This server won’t accept a picture that large. Try a smaller one." / "That image is too big. Use one up to 4096 × 4096, or 1024 × 1024 if it’s animated." / "That animation has more than 300 frames." / "That animation is longer than 15 seconds." / "That animation can’t be made small enough. Try a shorter one." / "That image couldn’t be read." / "You’re offline. Try again when you’re connected." / "Another change is still finishing. Try again in a few minutes." / "You can no longer change this server’s icon." / "That didn’t work. Try again." Opens crop dialog: title "Crop the server icon", "Zoom", hint "Drag or use the arrow keys to move. + and − zoom.", "Save" / "Cancel". Saves immediately (not part of the footer draft).
  2. **Server name** (row label and field accessible name "Server name"; the field's own label is visually hidden), Server icon, hint "Up to 255 characters (fewer for some letters). Everyone in the server, and the host, can read it." Text field. Draft, saved by footer. Errors under field: "Give the server a name." / "That name is too long. A server name is up to 255 characters (fewer for some letters)." / "That name was refused. Try another." / "You cannot rename this server." / "Someone else changed the server at the same time. Check the name and save again." / "Could not save ({code}). Try again."
  3. **Inactive timeout**, Moon icon, hint "Idle computers in voice move to AFK after". Segmented: "1m" "5m" "15m" "30m" "1h" (60/300/900/1800/3600 s), default 5m until read; disabled until read or while saving. Draft, footer. Errors under row: "Could not load AFK settings. Reopen server settings to try again." and "Could not save AFK settings ({code}). Try again."
  4. **Leave server**, LogOut icon, hint "You can rejoin with a new invite". Danger button "Leave", immediate. If you are the owner the button instead shows a dim note under the row: "You own {server}, so you cannot leave it. Hand it to another member or delete it."
- Save: footer Save/Reset covers name + AFK only (rename first, then AFK; Reset restores both). Partial failure announces "The server name was saved. The AFK timeout still needs to be saved." and shows the AFK error under row 3.
- Dialog **Leave** (draw.rs:320): title "Leave {server}?", body "You leave every channel and call of {server}. To come back you need an invite.", confirm "Leave" (busy "Leaving…"), "Cancel". Error "Could not leave ({code}). Try again." Success announce "You left {server}."
- Not here: Releases channel (it lives in Channels), AFK channel choice (built-in channel; admin.afk.channel/disabled/save/saved/timeout/minutes/title strings are unused on desktop).
- Oddities:
  - Mixed save models in one card: icon + Leave immediate, name + AFK footer-draft.
  - Name field label hidden by clipping (draw.rs:208-218); the clip is dropped when an error shows, so the row grows.
  - Leave is in Overview and in Ownership/Leave (non-owners); both rows have element id `leave-row` (draw.rs:275, 2036).
  - Leave hint "You can rejoin with a new invite" vs dialog "To come back you need an invite."
  - `admin.overview.save/saving/saved` unused; footer says generic "Save".
  - `if access.loaded && access.manage_community` at draw.rs:163 is always true (section already gated by it), so the AFK row's `GroupPosition::First` branch is dead.

### 3.12 Roles

![Roles](shots/server-roles.png)

- Gating: `manage_roles`. Title "Roles"; full-width intro (`serverSettings.roles.body`): "Members get the permissions of every role they hold." (`members/roles.rs:section`)
- Layout: 200px role list on the left, editor on the right. Every edit saves at once, queued one request after another. No footer.
- Loading (roles not read yet): "Loading roles…" under the head. There is no error/retry state (`roles.error.load`, `roles.retry` unused).

#### 2a. Role list
- Order: "@everyone" first, then other roles highest to lowest (ties by id). Row = colour dot (neutral if none), name (ellipsis), member count. Selected row highlighted. Default selection: first non-@everyone role, else @everyone. Screen-reader label "{name}, {count}".
- Last row "+ New role" (`serverSettings.roles.new`, accent; only with manage_roles). Click creates a role named **"new role"** (lowercase), grey (#B0BEC5), with View channels and Send messages, and selects it; status "new role created." One click = one role. Errors (red status line): 403 "You cannot change this role. It is at or above your highest role, or it carries a permission you do not hold."; 400 "This server already has 250 roles, the most it can hold."; other "Could not save the role ({code}). Try again."
- Keyboard: rows and New role are one roving group, Up/Down wrap. Shift+F10/Menu opens the row menu under the row; right-click too.
- Row menu (named "Role {name}"), only for roles you may edit (not @everyone, manage_roles, below your top role unless owner), in order: "Move up" (hidden at the top), "Move down" (hidden at the bottom), "Show separately in the member list" (checkable), "Anyone can mention this role" (checkable), rule, "Delete role" (danger). Move error: "Could not move {name} ({code}). Try again." Moving is one step by position; "up" = higher rank.
- A role at or above your top role (non-owner) is read-only and has no menu.

#### 2b. Editor, top to bottom
1. Text field "Role name". Saves on Enter and on blur, not per keystroke. Disabled for @everyone (shows "@everyone") and read-only roles. No helper text. Errors under the field: "Give the role a name."; "That name is too long. A role name is up to 100 characters (fewer for some letters)." (limit is 100 bytes, NFC, trimmed).
2. "Colour" swatch row (hidden for @everyone): pink, blue, amber, green, orange, grey, plus a 7th "current colour" swatch if the role's colour is outside those six. Radio semantics, tooltip = name, each a tab stop. Click saves. No "no colour" option.
3. Checkboxes (hidden for @everyone, disabled when read-only): "Show separately in the member list"; "Anyone can mention this role" with hint "People who may mention @everyone can mention any role." (Same two switches also live in the row menu.)
4. Permission grid, 4 groups with uppercase titles, each row = label + hint + switch (immediate, optimistic). A switch is disabled when the role is read-only, or when you do not hold that permission, in which case the row says "You do not hold this permission, so you cannot give or take it." (owner/administrator hold all).
   - General: View channels "See text and voice channels"; Send messages "Post in text channels"; Pin messages "Pin for everyone in a conversation"; Mention @everyone and @here "Notifies the whole server"; Attach files "Send images and files."; Add reactions "Has no effect in channels the host cannot read in this version."; Read message history "Open the files sent in a channel. Messages from before someone joined reach them only if a member’s device shares them, within the channel’s history setting."; Share history "Their devices can send a channel’s history to new members."; Create invites "Make invite links to the server."
   - Moderation: Manage channels "Create, edit and move channels"; Kick members "Remove members whose highest role is below theirs. They can come back with an invite."; Ban members "Remove members whose highest role is below theirs, and keep them out."; Manage messages "Has no effect in this version."; Warn and time out members "Warn members or temporarily block their messages and reactions."; Manage nicknames "Has no effect in this version."; Bypass slow mode "Send without waiting in channels with slow mode."; Manage roles "Make, edit and give out roles below their own highest role, and set channel permissions."; Manage server "Rename the server."; View audit log "Has no effect in this version."; Administrator "Every permission in every channel, whatever the channel’s settings say. Give it only to people you would trust with the whole server."
   - Voice: Connect "Join voice channels"; Speak "Be heard in voice"; Share screen "Share a screen or a tab in calls."; Video "Turn on a camera in calls."; Mute members "Has no effect in this version."; Move members "Has no effect in this version."; Use soundboard "Play sounds in this channel’s calls."; Manage sounds "Add and remove this server’s sounds."
   - Music: Control music (DJ) "Play, queue, skip, stop and set volume with {bot} in voice".
   29 permissions. Strings `perm.group.members` and `perm.group.text` exist but are not used here.
5. Status line under the grid (small): "Saving…", "{name} saved." (muted) or a red refusal: 403 "You cannot change this role. It is at or above your highest role, or it carries a permission you do not hold."; 409 "Someone else moved this role at the same time. Check it and save again."; 404 "This role no longer exists."; other "Could not save the role ({code}). Try again." A refusal reverts the optimistic value.

#### 2c. Delete role (row menu only)
Red ConfirmDialog: "Delete {name}?" / "Everyone who holds it loses it, and with it any channel it opened for them. This cannot be undone." / "Delete" ("Deleting…") / "Cancel". Toast "{name} deleted."; inline error "Could not delete {name} ({code}). Try again."

#### 2 oddities
- Move, Delete, and the two display options (duplicated by the checkboxes) are reachable only from the right-click / Shift+F10 / Menu menu. No visible affordance, no drag.
- Hierarchy is unexplained on screen. Strings written for it are never drawn: `roles.body` ("A higher role outranks the ones below it, and you can change only roles below your own highest role…"), `roles.everyoneHint`, `roles.locked`, `serverSettings.roles.locked`, `roles.editor.nameHint`. A locked role simply has disabled controls and no reason; the only reason text is the per-switch NotHeld line.
- "@everyone" is listed first though it is the lowest role.
- `roles.color.*` names 12 colours + "no colour" but only 6 swatches (+ custom) render; a colour cannot be cleared.
- New role name is lowercase "new role", so the status reads "new role created."
- One shared status line below a very long grid (can be off-screen) is the only save feedback.
- The DJ permission is in this editor's Music group while the Music page only links here.
- Five permissions say "Has no effect in this version." yet are live switches.

### 3.13 Invites

![Invites](shots/server-invites.png)

- Gating: create_invite. Nav "Invites"; h2 `admin.invites.title` "Invites", full-width sub-line "Anyone with a link can join {server}."
- Order (draw.rs:1555):
  1. Load error: alert "Could not load the invite links ({code})." + button "Try again".
  2. **Make-link card**: segmented "Expires after": "1 hour" / "1 day" / "7 days" / "never" (default 7 days); segmented "Uses": "1" / "10" / "∞" (default 10). "never" and "∞" only for manage_community; others see dim "Links that never expire or have no use limit need Manage server." and fall back to the defaults. Accent button "Make invite link" (Plus icon; busy "Making an invite link…"), hidden while a made link is shown. Made link row (label "Invite link", hint "It can be used {1 time | N times | any number of times} and expires {in 1 hour | in 7 days | never}. The link is shown only once."): full URL + button "Copy"; Copy removes the card and announces "Invite link copied."; a refused copy shows "Dilla could not copy the link. Press Copy link to try again, or select the link and copy it yourself." Message line: "You cannot invite people to this server." / "Could not make an invite link ({code})." / "You cannot revoke this link. Only its maker or someone who manages the server can." / "That did not work ({code}). Try again."; announce "Invite link revoked."
  3. Micro-heading "ACTIVE LINKS — {count}" (uppercased).
  4. Live-links card (not drawn when empty): "{host}/i/••••", "{used} / {max} uses" (∞ for unlimited), "expires in N days|hours|minutes" or "expires never", danger "Revoke" (maker or manage_community). Rows are hidden until members are read.
- Save: all immediate; Revoke has no confirm.
- Empty: nothing drawn (heading reads "ACTIVE LINKS — 0"); `admin.invites.empty` ("No live invite links.") unused.
- Oddities:
  - Two vocabularies: legacy `admin.invites.*` (30 min…30 days, 1000 uses, limitsNote, "make link", "revoke") vs current `serverSettings.invites.*`; desktop mixes (title/errors/revoked from admin.*).
  - Error text says "Press Copy link" but the button reads "Copy".
  - Revoke destructive and immediate; Emoji Remove/channel delete confirm.
  - Form and made link share one card; link shown once and replaces the Make button.

### 3.14 Bot

![Bot](shots/server-bot.png)

- Gating: `manage_community` (so `manager` is always true on this page; its `!manager` disables never fire). Title "Bot"; full-width intro: "{bot} runs commands for {server}. Switch off what you don’t use and its commands leave the picker." `{bot}` = the Bot member's display name else username, fallback "Glenn". (`screens/bot_admin/bot_page.rs`, `bot_admin/mod.rs`)
- Reads installation, webhooks and status once per community. No loading state: until the installation arrives it reads as not installed.
- Group 1, the card: title = bot name, bot icon, tag "bot", hint "Managed bot · {presence}" or "Managed bot · {presence} · v{version}". Presence: state 3 "online", state 4 (disabled) "offline", else the lowercase state word (pending, joining, failed). No installation: hint "No bot is installed for this server."
  - Kebab (label "More actions for {bot}"; menu "{bot}"): "Rename" (once the Bot is a member), "Refresh status" (once installed), rule, "Disable {bot}" (danger, while enabled).
  - Right button: while enabled "Restart" (small; "Restarting…"), otherwise "Enable" (accent).
- Group 2 (one grouped list): 10 capability switches (icon, label, hint, switch). Disabled only while busy or when the installation failed (state 5+).
  1. Music: "Play, queue, skip and volume in voice channels"
  2. Polls: "Poll cards with named voters, 2–10 answers"
  3. Reminders: "Private one-time reminders for each member"
  4. Welcome messages: "Greet new members in a channel you pick"
  5. Roles: "Join roles and self-service role panels"
  6. Announcements: "Scheduled posts in announcement channels"
  7. Warnings and timeouts: "Warn and timeout, logged in modlog"
  8. Message removal: "Remove messages, logged in modlog"
  9. Kick: "Kick members, logged in modlog"
  10. Ban: "Ban members, logged in modlog"
  Default for no installation / first enable: Polls and Reminders ON, others off; an installation keeps its saved mask. Toggling edits a local draft only.
  Then, same group: row "Voice access" (lock icon), hint "{bot} can connect and speak. It can’t hear microphones or see screens.", button "Roles" which opens the Roles section. Then, while enabled with a known status: health row "Commands are working" / "Commands failing since {time}" / "Commands are failing" / "The Bot is offline since {time}" / "The Bot is offline" / "This device can't check the Bot yet" / "This server's Bot account changed, so its commands are paused", hint "Command key {fingerprint}".
- Draft actions: when the installation is in state 0-3 and the mask differs, an inline row (not the frame footer) shows "Save capabilities" (accent) and "Cancel capability changes". Saving, and "Enable", ask for a fresh second factor (step-up dialog); if unavailable: "Sign-in security details are still loading. Try again shortly." Success status: "Bot capabilities updated."
- Disable: card menu only, no confirm dialog, no step-up, sends at the held revision, drops the draft, no success message.
- "Bot channels" heading (enabled): rows "#channel" with tag "Bot"; stale: hint "The Bot needs adding to this channel again." + button "Add the Bot again" ("Adding the Bot…"); notes "Still adding the Bot. Check again in a minute." / "Could not add the Bot ({code}). Try again."; empty "No Bot channels yet. Mark a text channel as a Bot channel in its settings."
- "Webhooks" (enabled, installed): first row "Webhooks" with button "Create webhook" (disabled, hint "Mark a Bot channel first." when no Bot channel; hint "No webhooks yet. A webhook posts into one Bot channel." when none). One row per webhook: name, hint "Posts in #{channel}", switch "Allow @everyone" (saves immediately, failures swallowed), buttons "Rotate address" (small) and "Delete webhook" (small, danger).
- Dialogs:
  - Rename: title "Rename {bot}"; text field "Bot display name"; footer "Save bot name" (accent; disabled while blank); close "Cancel"; blank -> inline "Enter a bot display name."; failures inline (shared error line); closes on success, no toast.
  - New webhook: title "New webhook"; text "Name"; select "Bot channel" (first Bot channel preselected, shown as "#name"); switch "Allow @everyone"; footer "Create webhook" (accent, disabled until a name); close "Cancel"; cannot close while busy.
  - Webhook address (after create or rotate): title "Webhook address"; body "Copy this address now. It is shown only once." + webhook name + the secret URL; footer "Copy address" (becomes "Address copied.") and "Done"; no x; the secret is dropped on close.
  - Delete webhook (red): title "Delete webhook", body "Anything still posting to {name} stops working.", confirm "Delete webhook", busy label also "Delete webhook", "Cancel".
- Errors and status: plain unstyled lines at the bottom of the page (after webhooks), not coloured: "You cannot manage the bot for this server." / "The installation changed elsewhere. Reload this section and try again." / "Could not update the bot installation ({code}). Try again." / "Could not change the webhook ({code}). Try again." / network text; status "Bot capabilities updated."
- Oddities:
  - Four save models on one page: inline Save/Cancel with second factor (capabilities), immediate (webhook @everyone, Disable with no confirm), dialog (rename, create webhook). Overview, Welcome and Join roles use the frame footer instead.
  - Disabled shows as "offline"; "Enable" and "Save capabilities" send the same mask from different buttons.
  - Unused feedback strings: `serverSettings.bot.restarted|restartPending`, `admin.bot.enabledNotice|disabledNotice|name.saved`. Restart, Enable, Disable and Rename give no confirmation.
  - Permission requirements per capability (`admin.bot.capability.requires.*`, e.g. "Requires Ban Members.") and `admin.bot.capabilities.permissionCeiling` are not drawn.
  - The "Voice access" action row ("Roles" button) and the health row sit inside the capability group.
  - Errors and status are unstyled and far from the control that caused them.

### 3.15 Music

![Music](shots/server-music.png)

- Gating: `manage_community`. Title "Music"; full-width intro "Playback, sources and how long {bot} stays in voice. Who can DJ is a role permission." (`screens/bot_admin/music_page.rs`)
- When the installation is not ready (state != 3): a leading button "Open Bot settings".
- One grouped list, in order:
  1. "Who can DJ": hint "Roles with Control music: {roles}. Owners and admins always can." (@everyone named "@everyone", comma-joined) or "No role has Control music yet. Owners and admins always can."; button "Edit in Roles" (opens Roles with the first non-@everyone DJ role selected; if none has it, just opens Roles).
  2. "YouTube": tag "ready" when configured; hint by state: "yt-dlp found on the host · playback ready" / "yt-dlp missing on the host · playback unavailable" / "Not checked yet" / "Checking provider status…" / "This observation is out of date. Refresh for current status." / "The bot answered, but has not reported provider status yet. Check again." / "Provider status is unavailable. The bot may be offline or may need an update."; button "Check again" (disabled with no installation or while checking).
  3. "Last 20 music starts" (only after a status read returned starts; stacked): lines "{ms} ms" or "{ms} ms, first lookup"; none: "No music started yet."
  4. "Default volume", hint "For new sessions", segmented 25 | 50 | 75 | 100 (bare numbers), default 50 without an installation.
  5. "Leave voice when idle", hint "After Stop, {bot} stays silent at most 30 minutes", segmented 5m | 15m | 30m, default 15m without an installation.
- Save: volume and idle save the moment a segment is clicked (one request carries both values); no confirmation (`serverSettings.music.saved` "Music settings saved." never shown). Failures: unstyled line under the group, same texts as the Bot page. Controls disabled without an installation.
- Oddities:
  - DJ is a role permission edited in Roles; the Music page only describes and links to it (permission split across two sections).
  - Idle hint hard-codes "30 minutes" whatever segment is selected.
  - Volume has no unit; idle uses "5m" short form.
  - If the Music capability is switched off on the Bot page the controls stay live; only a not-ready installation triggers the "Open Bot settings" button.
  - Bot name logic duplicated from `community_bot_name`.
  - `workspace.providers.*` strings (configured, missing, observed, refresh, title, youtubeSetup) exist, but only one YouTube row is shown.
  - Start timings are a diagnostics list without timestamps.

### 3.16 Channels

![Channels](shots/server-channels.png)
![Releases channel](shots/server-overview-releases.png)
![Edit channel dialog](shots/server-channel-permissions.png)
![Private access](shots/server-channel-access-private.png)
![History setting](shots/server-channel-history.png)

- Gating: manage_channels. Wide (1024px) column. No intro/sub-line; h2 "Channels". Creating channels is not here (only "New category").
- On-screen order (draw.rs:339-470):
  1. "New category" button (override) -> category dialog.
  2. **Releases channel** row (draw.rs:475): label "Releases channel"; hint "The Bot posts dilla’s release notes here. Nobody else can write in it." (replaced by the reason when held: "Release posts aren’t available on this server." / "Install the Bot in this server to turn this on."). Controls: text field (accessible name "Channel name", default "releases" or the current channel name) + switch. Off->on immediate (channel created and named as typed). On->off opens confirm. Rename = press Enter in the field (body.rs:1276), only while on, no Save. Both disabled while unread, held or busy. Assertive error under row: "Could not change the releases channel ({code}). Try again." Confirm: title "Stop release posts?", body "#{name} stays as a read-only channel. You can delete it like any channel.", confirm "Stop posting" (busy label identical), "Cancel", tone Accent.
  3. Move error line: "Could not move {name} ({code}). Try again." Success only announced: "{name} moved."
  4. One block per group: heading "No category" (uncategorised first) or the category name (categories have controls in the heading); then a bordered card of rows sorted by position then id. Row: "#name" (text) or plain name; accent chip "PRIVATE" (chperm.privateTag, uppercased) when @everyone cannot view (only once overwrites are read); four fixed slots: up ("move {name} up"), down ("move {name} down"), edit ("edit {name}"), delete ("delete {name}"). Up/down disabled at group ends; categories reorder among categories; the AFK channel has no up/down/delete. Moves are immediate.
- Empty/loading: an empty category still draws an empty card; no empty-server text; no spinner. Section re-reads access and releases on every open (body.rs:743-751); a failed read leaves previous state silently.
- **Category dialog** (draw.rs:1346): title "New category in {server}"; field "Category name", hint "Up to 100 characters (fewer for some letters). A category groups channels in the list; it holds no messages."; accent "Create" (busy "Creating…"). Errors: "Give the category a name." / "That name is too long. A channel name is up to 100 characters (fewer for some letters)." / "A name cannot hold control characters such as tabs or line breaks." / "Could not add the category ({code}). Try again."
- **Delete confirm** (draw.rs:1302): title "Delete #{name}?" / "Delete {name}?" (voice) / "Delete category {name}?"; body text channel "It is removed for everyone, with its messages and files. Copies someone already saved stay with them. This cannot be undone."; voice "It is removed for everyone, and a call in it ends. This cannot be undone."; category "The category is removed; its channels stay, without a category. This cannot be undone."; confirm "Delete" (busy "Deleting…"); default tone. Error "Could not delete ({code}). Try again."
- **Edit channel dialog** (draw.rs:665; Form; body scrolls, footer pinned: "Cancel" + accent "Save", busy "Saving…"). Title "Edit #{name}" / "Edit {name}" / "Edit category {name}". Save sends only what changed, in order: fields, history depth, access draft; nothing changed just closes. Fields:
  1. **Channel name**, hint text "Lowercase letters, numbers, - and _. Spaces become -." (slugs while typing), voice/category "Up to 100 characters (fewer for some letters)." Errors: "Give the channel a name." / "That name is too long. A channel name is up to 100 characters (fewer for some letters)." / control-char line.
  2. **Topic** (text only): hint "Shown under the channel name. Up to 1024 characters (fewer for some letters). The host can read it." Errors "That topic is too long. A topic is up to 1024 characters (fewer for some letters)." / "A topic cannot hold control characters other than line breaks and tabs."
  3. **Category** select (not categories; omitted when the server has no category): "No category" + each category.
  4. **Slow mode** select (text only), hint "How long each person waits between messages. People who may bypass slow mode do not wait." Options: Off, 5 seconds, 10 seconds, 30 seconds, 1 minute, 5 minutes, 15 minutes, 1 hour, 6 hours.
  5. **History for new members** select (text only, needs manage_channels, shown only once the depth is read), hint "New members see this much history, checked against the server’s fingerprints." Options: Off, Last 7 days, Last 30 days, All. Saved by dialog Save.
  6. **Bot channel** row + switch (readable text channel, not AFK, only with manage_community, model.rs:12): hint "The Bot joins this channel and can post here." (becomes "Could not change the Bot channel ({code}). Try again." on failure). Immediate on toggle.
  7. AFK channel only: dim note "This is the server’s AFK channel. Nobody is connected here; people who are away are listed."
  8. **Permissions panel** (non-category, only with manage_roles; draw.rs:957): h3 "Permissions"; if overwrites unread: "Could not read who can see this channel. Close this and open it again." Else the **access picker** (label "Who can access #{name}"), a private hint when the draft is private "Only the roles and people you add can see it, with the owner and administrators. The host still knows who is in it.", then (not for AFK) ghost disclosure **Advanced permissions** (closed). Open: h4 "Custom permissions"; empty "No role or person has settings of their own here yet."; per entry a disclosure button (person entries get suffix "member") + ghost "remove" button (not @everyone; disabled if locked/busy), expanding to a tri-state grid "Allow" / "Inherit" / "Deny" by permission group (View channel excluded; cells disabled when you lack the permission or the entry is above you); then select "Role or person" + ghost "add a role or person". Every grid change and remove is saved immediately and announced "Permissions of #{name} saved." Errors: "You cannot change this. The role or person is at or above your highest role, or the change names a permission you do not hold here." / "That change would hide the channel from you. Give access to a role you hold first." / "This channel no longer exists." / "Could not save the permissions ({code}). Try again."
  9. Dialog error line: "You cannot change this channel." / "This channel no longer exists." / "That change was refused. Check the fields and try again." / "Could not save the channel ({code}). Try again."
  10. If the draft would hide the channel from you: danger text "Saving this would hide #{name} from you. Add a role you hold first." and Save is disabled.
- **Access picker** (draw.rs:857; SS/../access_chips.rs; widget dilla-desktop-ui/src/components/access_picker.rs). Draft saved by dialog Save; each draft change announced "{name} can now see #{channel}" / "{name} can no longer see #{channel}". Chips: fixed "Owner and admins · always" (AFK: "Everyone · always"); role chip "crew · 4", person chip just the name; detail "N members" / "1 member", "1 can’t see" / "{n} can’t see"; tooltip lists names ("and {n} more") and reasons ("{name}: a server-wide role hides it" / "…a higher role hides it" / "…hidden from them here"); locked chip (at or above your top role) has no remove, tooltip "This is at or above your highest role."; accessible name "{name}, {count}, remove". "Except" row (hide from a role or person) opened by "Add exception"; add buttons "Add role or person" and "Hide from a role or person"; search note "Search is limited to 100 characters". Removing the Everyone chip asks **Make #{name} private?** (body "When you save, people who are not given access leave the channel. They keep the messages they already have.", "Make private", busy "Saving…", "Cancel", tone Accent). Adding Everyone back asks **Open #{name} to everyone?** (body "When you save, everyone in {server} joins the channel. They see only messages sent after they join.", "Open to everyone"). Both only edit the draft.
  - Keyboard (access_picker.rs header): Tab walks chips; Backspace/Delete removes a focused removable chip; Escape closes tooltip/search and returns to Add; Enter opens Add; typing filters (roles before people); Up/Down move; Enter chooses.
  - Same chips are reused in create-channel (chperm.create.*: "Private channel", "Only you, the owner, administrators and the roles you tick can see it.", "Roles that can see it").
- Keyboard: row controls are icon buttons in tab order; Escape closes dialogs unless busy.
- Oddities:
  - Releases channel (Bot integration) switch + text field sits above the channel lists; commit-by-Enter with no Save, unlike any other field.
  - Edit dialog has four save models: fields/history/access draft = dialog Save; Bot channel = immediate; Advanced grid + remove = immediate, even though Cancel/Save sit beneath (body.rs:1331, 1842, 1899).
  - Same-kind controls differ: Category/Slow mode/History = selects; Bot channel = switch in a SettingsRow; Releases = switch beside a text field.
  - "Permissions" heading holds both the access picker and Advanced permissions; "private" is signalled three ways (PRIVATE chip, Everyone chip, private hint).
  - Confirm tones: delete default; stop-release and make private/public Accent.
  - Category too-long error reuses "A channel name is up to 100 characters" (body.rs:1578).
  - Rows shown differ by admin (History needs manage_channels + async read; Bot channel needs manage_community; Permissions needs manage_roles) with no explanation.
  - Unused: admin.channels.edit/up/down/delete.

### 3.17 GIFs

![GIFs](shots/server-gifs.png)

- Gating: manage_community. Nav "GIFs"; h2 "GIFs" (workspace.gifs); no sub-line (draw.rs:1392).
- One SettingsRow (Stacked): label `gif.settings.title` "GIFs (Giphy)"; hint "Members can search and send GIFs in this server’s channels. The key stays on this instance, is never shown again and is used only to ask Giphy for GIFs. Direct-message GIFs use a shared server only after a privacy notice and consent."
- Inside, in order:
  1. Link-coloured plain line "get a key at developers.giphy.com" (not a button).
  2. Key set and not editing: line "a giphy key is set" + button "replace" + danger button "remove". Otherwise (no key, or replacing): text field "giphy api key" + accent "save" (+ "cancel" when a key exists). Key is wiped from the field when taken.
  3. **rating** select (only once settings are read): "g: everyone", "pg", "pg-13", "r".
- Save: all immediate. Validation "a giphy key is 8 to 64 letters and digits". Announces "giphy key saved" / "giphy key removed" / "rating saved". Errors: "only people who manage this server can change this" / "could not save ({code})". Remove has no confirm.
- Empty/loading/error: before the read only the link shows (no field, no rating, no text); `gif.settings.loadError` ("could not read the gif settings") is never drawn; `gif.settings.masked` unused.
- Oddities:
  - Lowercase fragments with no full stops ("save", "cancel", "replace", "remove", "rating", "giphy api key") in a Sentence-case settings UI.
  - h2 "GIFs" vs row title "GIFs (Giphy)" (not rendered as a heading).
  - Remove key is a destructive one-click; rating is immediate while key is an explicit Save button.
  - Failed read gives a near-empty page with no message.

### 3.18 Emoji

![Emoji](shots/server-emoji.png)

- Gating: manage_community (nav); Add/Remove additionally require `manages_emoji()` (emoji.rs:334). Nav and h2 "Emoji" (`emoji.section`, special-cased in model.rs:label_of); sub-line "Members use these in messages and reactions in this server only. A PNG, JPEG, WebP or GIF image up to 2 MB." (emoji.rs:608).
- Rows: count "{n} of 250" at left, accent "Add emoji" at right (disabled at 250). Empty: "This server has no custom emoji yet." Else a bordered list: picture, ":name:", uploader name (blank until members read), danger "Remove" (row size). Row accessible name "custom emoji {name}".
- **Add** (immediate, no footer): button opens the OS file picker, then dialog title "Add emoji": file name line; "Reading the image..." then previews at 20/28/48 px (accessible name "Preview at 20, 28 and 48 pixels"); field "Name" prefilled from the file name, hint "Members type it between colons."; error line (assertive); "Cancel" + accent "Save" (busy "Saving...", disabled until image ready). Taken name flagged while typing. Success announces "Added :{name}:". Focus starts in Name; Escape/Cancel closes unless saving. Errors: "Use 2 to 32 letters, digits or underscores." / "This server already has an emoji with that name." / "This server has 250 emoji. Remove one to add another." / "Use a PNG, JPEG, WebP or GIF image." / "That image is over 2 MB." / "That image is too big. Use one up to 1024 × 1024." / "That animation has more than 120 frames." / "That animation is longer than 10 seconds." / "That animation can't be made small enough. Try a shorter one." / "You're offline. Try again when you're connected." / "You can no longer change this server's emoji." / "That didn't work. Try again." A refused image leaves the dialog open, no preview, Save disabled.
- **Remove**: ConfirmDialog tone Danger: title "Remove", body "Remove :{name}:? Messages that use it will show its name instead.", confirm "Remove" (busy "Removing..."), "Cancel". Success announces "Removed :{name}:". Failure shows the error strings above.
- Oddities:
  - Remove dialog title is the bare word "Remove" while other destructive dialogs are questions (emoji.rs:741).
  - Three ASCII dots ("Reading the image...", "Saving...", "Removing...") vs "…" elsewhere; straight apostrophes in emoji.error.* vs curly in avatar.error.*.
  - Limits differ from icon/avatar flow (2 MB, 1024 px, 120 frames, 10 s vs 10 MB, 4096 px, 300 frames, 15 s) with near-identical wording.
  - No rename, no search; section title is not a `workspace.*` key.

### 3.19 Members

![Members](shots/server-members.png)

- Gating: everyone. Title "Members" (`members.toggle`). No intro. (`members/mod.rs:2121`)
- Body = the same `MemberList` as the channel aside (`list_with_overlays`, mod.rs:526) without its head/close (`in_settings_section`).
- Groups in order: role groups (hoisted roles, role colour bar), then "ONLINE — n", "BOTS — n", "OFFLINE — n" (uppercase; titles from `layout.members.online|bots|offline`; format `{title} — {count}`). Empty groups hidden.
- Row: avatar, name, owner mark, "bot" tag, one status line (custom status, else presence word online / idle / do not disturb / invisible / offline; your own row never shows a custom status), presence dot. Offline avatars desaturated.
- Loading: "Loading members…" (also until presence is read). Empty: "No one else is in this server yet." No error state (a failed read is silently retried on the next draw, mod.rs:315).
- No search, filter, sort or count in the settings section.
- Keyboard (`ui:members/mod.rs:400-425`, `members/keys.rs`): list is ONE tab stop; Up/Down/Home/End move; Enter opens the profile card under the row; Shift+F10 or Menu key opens the person menu under the row; right-click opens the menu; click opens the card at the pointer. Escape closes card, then menu. Tab/Shift+Tab are trapped inside an open card, which has a keyboard-only close x ("close").

#### 1a. Profile card
Name, `@username · {custom status | presence word}`, bio, role chips (never @everyone, highest first), owner/bot marks. Buttons, in order (`mod.rs:1130`):
- "Message" (not yourself).
- Action buttons: "Compare safety numbers" (not yourself), **"edit roles"** (lowercase, `layout.profile.manageRoles`; manage_roles), "Block"/"Unblock" (not yourself), "Undo server mute", "Undo server deafen" (only when the person is currently server-muted/deafened).
- No moderation on the card (mod.rs:604: moderation lives only in the menu).

#### 1b. Person menu (aria-label "actions for {name}")
Head: avatar, name, `@username`. Items in order (mod.rs:1206):
1. "Profile" (opens the card at the menu's anchor)
2. "Message" (not yourself)
3. "Mention" (only when a channel composer context exists and not yourself; absent in Server settings)
4. "Copy username" (toast "@{name} copied")
5. "Edit roles" (manage_roles) -> role dialog (1d)
6. "Block" / "Unblock"
7. rule, then danger items, each only when you outrank the target (`rank::can_moderate`: owner always; target's top role must be below yours) and hold the permission: "Warn member" and "Text timeout" (moderate_members), "Kick {name}" (kick_members), "Ban {name}" (ban_members).
Not in the menu: Compare safety numbers; starting server mute/deafen (voice person menu).

#### 1c. Moderation dialogs (`dialog_overlay` mod.rs:1464, `confirm` mod.rs:1378)
All are `ConfirmDialog`: target avatar + name, red confirm, "Cancel" (`mod.cancel`), busy text replaces the confirm label, confirm ignored while busy, refusal shown inside the dialog, success = toast + dialog closes. Request has a 15 s unsent deadline. Reason is checked locally first (512 bytes, no control characters other than line breaks and tabs).

| Dialog | Title | Body | Inputs | Confirm / busy | Success toast |
|---|---|---|---|---|---|
| Warn | "Warn {name} in {server}" | "The warning will be added to the moderation log. Its case is private to moderators and retained for 90 days." | text field "Reason" (required, single line, no hint) | "Warn" / "Sending warning…" | "Warning sent to the moderation log for {name}." or "Warning accepted for {name}; case delivery is pending and will retry." (same request id on retry) |
| Text timeout | "Text timeout for {name}" | "{name} can still read, join voice, and use direct messages. They cannot post, react, edit, or pin in {server} while timed out." | select "Action": "Timeout for 10 minutes" (default), "Timeout for 1 hour", "Timeout for 1 day", "Clear existing timeout" | "Apply" / "Applying…" | "Text timeout updated for {name}." |
| Kick | "Kick {name} from {server}?" | "{name} leaves every channel and call of {server} at once. They can join again with an invite. Messages they already received stay on their devices." | none | "Kick" / "Kicking…" | "{name} was kicked." |
| Ban | "Ban {name} from {server}?" | "{name} leaves every channel and call of {server} at once and cannot join again until the ban ends or is lifted. Messages they already received stay on their devices." | text field "Reason" (optional) with hint "Optional. Shown to moderators in the ban list, not to {name}. Up to 512 characters (fewer for some letters)."; select "Ban length": "1 hour", "1 day" (default), "7 days", "30 days", "until lifted" | "Ban" / "Banning…" | "{name} was banned." |
| Unban (from Bans) | "Unban {name}?" | "{name} can join {server} again with an invite. This does not add them back." | none | "Unban" / "Unbanning…" | "{name} was unbanned." |

Error text:
- Warn: empty "Enter a reason for this warning."; long "That reason is too long. A reason is up to 512 characters (fewer for some letters)."; control "A reason cannot hold control characters other than line breaks and tabs."; E_FORBIDDEN "You cannot warn {name}. Check your moderator permission and role rank."
- Ban: reason long/control (same two sentences); E_FORBIDDEN "You cannot ban {name}. Their highest role is at or above yours, or your roles do not allow banning."; 400 "The ban length was refused. Check this device’s clock and try again."
- Kick: E_FORBIDDEN "You cannot kick {name}. Their highest role is at or above yours, or your roles do not allow kicking."; E_NOT_FOUND "{name} is no longer in {server}."
- Timeout: E_FORBIDDEN "You cannot time out {name}. Check your moderator permission and role rank."; 400 "The timeout expiry was refused. Check this device’s clock and try again."
- Anything else (Unban has no specific mapping): "That did not work ({code}). Try again."; network: the generic failure text.

#### 1d. Role dialog ("Edit roles", `mod.rs:2449`)
- Title "Roles of {name}"; one button "Done". Body: "Tick a role to give it to {name}, untick it to take it away. Each change applies at once." then "Roles decide who can see private channels. People who lose a channel keep the messages they already have; people who gain one see only messages sent after they join it." then a check list labelled again "Roles of {name}".
- Rows: all roles except @everyone, highest first, colour dot; a tick grants/revokes at once, one at a time (the row shows busy). Locked rows are disabled with detail "{role} is at or above your highest role." (rank) or "You do not hold this permission, so you cannot give or take it." (role carries a permission you lack).
- Empty: "There are no roles you can give yet. Make one in Server settings, under roles." (lowercase "roles", shown from inside Server settings).
- Toasts: "{role} given to {name}." / "{role} taken from {name}." Inline red errors: "You cannot give or take {role}. It is at or above your highest role, or it carries a permission you do not hold."; "{name} needs a second sign-in factor before they can hold a moderator role in this server."; role gone "This role no longer exists."; "{name} is no longer in this server." (also closes the dialog with an error toast); other "That did not work ({code}). Try again."

#### 1 oddities
- Same action, two labels: "Edit roles" (menu, `members.menu.roles`) vs "edit roles" (card, `layout.profile.manageRoles`) (mod.rs:649-652).
- Moderation menu naming is mixed: "Warn member", "Text timeout" are generic, "Kick {name}", "Ban {name}" carry the name. Selects differ: "Ban length" vs "Action".
- Moderation is reachable only by right-click, Shift+F10 or Menu; no visible kebab on the row or card.
- Block uses the Ban icon, Ban uses Lock (mod.rs:611, 621).
- Reason policy varies: Warn required, Ban optional, Kick and Timeout none. Timeout always offers "Clear existing timeout" and never shows the current timeout.
- Warn, Apply, Unban are red Danger confirms.
- The Members section has no intro line and no count, unlike the aside.

### 3.20 Self-service roles

![Self-service roles](shots/server-self-roles.png)

- Gating: everyone (members opt in; managers also configure). Title "Self-service roles" (`admin.bot.selfRoles.title`). No intro. Fixed 720px measure. (`members/self_roles.rs`)
- Loading: "Checking bot installation…" (`admin.bot.loading`, wrong string for a role list) until the list is read.
- Blocks, top to bottom:
  1. (manage_roles) check list "Allow members to assign these roles". Candidates: not @everyone, below your top role (owner: all), and carrying only View, Send, Attach, Reactions, Read history, Connect, Speak, Video, Share screen. Each tick saves at once. Roles excluded by the rule are just missing, unexplained.
  2. (if any approved role; managers too) check list "Your roles": approved roles, tick = you hold it, saves at once.
  3. (manage_roles) "Publish a role panel" (h3). Help: "Enter a reaction emoji beside each approved role to include. Leave a role blank to skip it. The ready bot posts a message in the selected channel." Rows "Emoji {role}" (free text field, 120px, aria "Reaction for {role}"), row "Text channel" (select, first option "Choose a channel", then Bot channels only), button "Publish role panel" ("Publishing…"). Disabled unless the Bot is ready with the Roles capability and nothing is pending.
     Caveat (first that applies): "A ready bot installation with the Roles capability is required to publish a panel." / "Create a text channel before publishing a panel." (it actually needs a Bot channel).
     Notice: "The bot has not confirmed the post yet. Keep this panel open while it finishes." then "The bot published and registered the role panel." or "The send result is uncertain. Retry with the same request to safely continue." (button becomes "Retry publishing", same request id).
     Errors (red, bottom): "Choose a text channel and at least one approved role with a unique emoji."; "Could not publish the role panel ({code}). Try again."
  4. Empty (no approved role, no error): "No roles are self-service yet. Choose them below." (override of web "No roles are currently available for self-service.").
- Both lists are disabled while a save or publish is in flight. Tick failure = error toast "That did not work ({code}). Try again."
- Oddities: (a) the empty text says "Choose them below" to non-managers who see no chooser; (b) managers see two adjacent check lists differing only by label; (c) role-panel publishing (a Bot "Roles" capability job) lives on a roles page while "Join roles" is a separate section; (d) the emoji is a free text field, no picker; (e) the desktop nav and title say "Self-service", the web/doc name is "Self-assignable"; (f) the web page has no design reference, check lists are the design system's `CheckList`.

### 3.21 Welcome messages

![Welcome messages](shots/server-welcome.png)

- Gating: manage_community. Page is "unavailable" (controls disabled) without a ready Bot with the welcome capability, can_manage, or any Bot channel (welcome.rs:103). Nav and h2 "Welcome messages"; no sub-line. Footer Save/Reset.
- Order:
  1. If Bot not ready: button "Open Bot settings" (jumps to Bot).
  2. Help: "Choose a text channel and the message the bot posts when a member joins."
  3. Conditional paragraphs: "Enable the welcome messages capability on a ready bot installation first." / "Welcome settings are read-only because you need Manage Server." / "Create a text channel before configuring welcome messages." / "Needs a Bot channel" (saved target no longer a Bot channel).
  4. Before first read: button "Load welcome settings" (busy "Waiting for the bot…"). Reading is manual.
  5. After read: card row 1 "Welcome channel" select ("Choose a text channel" + Bot channels); row 2 "Welcome message" multi-line mono textarea (default "Welcome {member} to {server}!"; typing capped at 2000 UTF-16 units, save refused past 2000 UTF-8 bytes), "Available placeholders: {member}, {server}, {channel}.", button "Reload settings".
  6. Status: "Request uploaded. Waiting for the bot response; changes are not saved yet." / "Upload status is uncertain. Waiting for the bot response." / "Welcome settings saved."; unanswered: button "Retry the same welcome settings request".
  7. Errors: "Could not upload the welcome settings request." / "The bot could not apply this welcome settings request." / "Welcome settings changed elsewhere. Reload before saving again." / "Could not read the Bot response yet. The request remains pending." / "Choose a text channel and enter a message of at most 2,000 UTF-8 bytes."
  8. When draft equals saved: "The bot will post this message for future joins."
- Save: footer Save/Reset (draft = channel + template). Never-configured server shows its default as "Not saved yet" and offers Save unedited. Reset restores saved values (or default + Load button).
- Oddities:
  - No in-page Save; the footer Save is distant from Load/Reload/Retry; Load-before-edit gate is unique.
  - `admin.bot.welcomeSettings.title` unused for the h2 (workspace.welcome used); `.save/.saving` unused.
  - Status copy is protocol-speak ("Waiting for the bot…", "Request uploaded…").
  - Row anatomy mixed: SettingsRow for the channel, custom card for the template with Reload inside.
  - Placeholders are plain text, not insertable chips; renaming the server makes a saved draft dirty.

### 3.22 Join roles

![Join roles](shots/server-join-roles.png)

- Gating: manage_community AND manage_roles (model.rs:105; body.rs:148). Nav "Join roles"; h2 `admin.bot.joinRole.title` "Join role" (singular) and the panel repeats an h3 "Join role" (draw.rs:1897) so the heading appears twice. Footer Save/Reset.
- Order: "Open Bot settings" if Bot not ready; h3 "Join role"; "A ready bot assigns this role on future joins. Existing members are unchanged."; if no installation or permissions: "A ready bot installation is required to configure this setting."; reading: "Checking bot installation…"; error alert "You cannot manage the bot for this server." / "The installation changed elsewhere. Reload this section and try again." / "Could not update the bot installation ({code}). Try again."; then row "Role to configure": bare select, "No role" + every role above @everyone you may hand out (owner any, others below their top role), sorted by position desc.
- Save: footer Save (enabled when differs, permitted, not busy), Reset. Announce "Join role setting saved." Read is automatic (unlike Welcome).
- Oddities: duplicate singular heading vs nav "Join roles"; generic row label "Role to configure"; two permissions plus ready Bot but the unmet case just says "installation required" (does not name Manage roles); `admin.bot.joinRole.save/saving` unused.

### 3.23 Moderation log

![Moderation log](shots/server-moderation-log.png)

- Gating: `view_audit_log`. Title "Moderation log". No intro. Wide column. (`members/mod.rs:2016`, `members/modlog.rs`.) The same body is also shown in the `/modlog` dialog (which supplies its own title).
- Nothing loads automatically. Buttons in a row, 8px apart: "Load automatic cases", "Load manual evidence", "Load voice actions" (voice hidden once an older Bot refuses it with E_BOT_UNSUPPORTED). While a request is out the clicked button reads "Sending request…" and all three are disabled. One source at a time; loading another clears the list.
- Before any click: blank under the buttons (no hint).
- Rows are plain muted text lines, no card, avatar or table:
  - Case (automatic or manual): `{action} · {reason} · {date}` then the excerpt (120 chars / 512 bytes, spoilers hidden). Date "Date unavailable" if not a unix second.
  - Voice: sentence + date: "{actor} server-muted {target}", "{actor} undid the server mute of {target}", "{actor} server-deafened {target}", "{actor} undid the server deafen of {target}", "{actor} moved {target} from {from} to {to}", "{actor} disconnected {target} from {channel}". Unknown channel "a deleted channel".
- Max 100 rows. "Load more" appears for manual evidence and voice only when a next page exists and under the cap. Automatic cases never page: a ready load with more available adds "More automatic cases are available." with no way to reach them.
- Empty: "No manual moderation evidence was returned." (also used for automatic cases); voice "No voice actions were returned." Denied: "Reading the moderation log needs View audit log. The Bot refused." Error: "Could not load manual moderation evidence. Try again." / bot unavailable "The bot could not load manual moderation evidence. Try again." / voice "Could not load voice actions. Try again." / voice unavailable "The bot could not load voice actions. Try again." No retry control beyond clicking the source again.
- Oddities: automatic-case empty/error text names "manual evidence"; rows show no actor/target/channel for cases; no search, filter, or retention note (the Warn dialog promises 90 days); log is a sealed Bot read, so it needs the Bot installed and online, with no explicit "Bot offline" line; the thin text rows contrast with the Bans card list.

### 3.24 Bans

![Bans](shots/server-bans.png)

- Gating: `ban_members`. Title "Bans". No intro. Wide column. (`members/mod.rs:1766`)
- Loading "Loading bans…". Empty "Nobody is banned from {server}." Error (red) "Could not load the ban list ({code})." with button "Try again" (re-reads). At most 10,000 bans.
- One bordered card list, rows min 48px with hairlines. Left: name (or "a deleted account") and three muted detail lines:
  1. "banned by {name} on {date}" (only once members are read; unknown banner "a former member")
  2. "until lifted" | "ends {date}" (with time when within 2 days) | "ended {date}; can join again"
  3. the reason or "no reason given"
  Right: button "unban" (lowercase, row size; aria "unban {name}") on every row -> Unban dialog (1c).
- Oddities: lowercase "unban" button vs capitalised "Unban" dialog/confirm (red); no way to add a ban here (only via the member menu); no search/sort/bulk; no avatar; no intro.

### 3.25 Ownership / Leave

![Ownership / Leave](shots/server-danger.png)

- Gating: everyone. Nav "Ownership / Leave" (group Actions). h2 depends on role (draw.rs:1991): owner "delete server" with sub-line "You own {server}, so you cannot leave it. Hand it to another member or delete it."; non-owner "leave server", no sub-line.
- Owner rows: "hand over server" (Crown icon; button "hand over server"; only if other human members exist, else dim "There is no other member to hand the server to yet.") and "delete server" (Trash2; danger button "delete server"). Non-owner: row "leave server" (LogOut) with danger button "leave server" (admin.leave.open).
- Dialogs (all immediate, no footer):
  - **Delete**: "Delete {server}?"; "Every channel, message and file of {server} is removed for everyone, and every call in it ends. Copies someone already saved stay with them. This cannot be undone."; field "Type the server name to confirm", mismatch hint "That is not the server name."; confirm "Delete server" (disabled until name matches; busy "Deleting…"). Errors "Only the owner can delete this server." / "Could not delete the server ({code}). Try again." Announce "{server} was deleted."
  - **Transfer**: "Hand {server} to another member"; "The member you choose becomes the owner, with every permission. You stay in {server} as a member and can no longer delete it. This cannot be undone by you."; select "New owner" (default first other member) + "Type the server name to confirm"; confirm "Hand over" (busy "Handing over…"). Errors "Only the owner can hand over this server." / "That member is no longer in {server}. Choose another." / "Could not hand over the server ({code}). Try again." Announce "{name} now owns {server}."
  - **Leave**: as Overview.
  Confirm buttons use default tone (no explicit Danger, draw.rs:2095-2118).
- Oddities:
  - Nav "Ownership / Leave" vs owner page titled "delete server"; owners cannot leave from here, only read a sentence.
  - Lowercase row/button labels ("hand over server", "delete server", "leave server") vs dialog "Hand over", "Delete server", "Leave".
  - Leave duplicated in Overview and here (non-owners), duplicate `leave-row` id.
  - Type-the-name for delete/transfer only; Leave and other destructive actions do not need it.

### 3.26 Not in Settings: About, updates, autostart, version

Nothing in Settings shows the app version, an About block, a "Check for updates" row or autostart. Where they live:
- Strings `strings/desktopUpdate.ts` are used only by `D/updater/mod.rs` (tray menu / application-menu rows and OS notifications) and `D/native/autostart.rs`.
- Tray / app-menu rows (`updater/mod.rs:476-535,856-860`): "Check for updates" / "Checking for updates…" / "Update failed — retry" / "Restart to update" / "Dilla {version} is available. Update using your package manager." (+ action "Update using your package manager") / "Dilla {version} is available. Download it from the release page." (+ "Open the release page") / Store package: "Updates come from the Microsoft Store"; old Windows installer: "Get Dilla from the Microsoft Store".
- OS notifications after a user-requested check: "Dilla is up to date."; failure title "Could not update Dilla" + body "Dilla could not reach the update server. Try again later." / "The update did not pass its checks, so Dilla did not install it." / "The update could not be installed. Check for updates to retry."; moved notice at launch: "Dilla for Windows moved to the Microsoft Store" / "This copy no longer updates. Get Dilla from the Microsoft Store to keep getting updates. The Store app signs in as a new device."
- "Start Dilla at login" is a tray row with a hard-coded English constant (`native/autostart.rs:30`); Store-package variant disabled text: "Turn this on in Windows Settings › Apps › Startup." (`desktop.autostart.windowsSettings`).
- Version-too-old banners (client/instance) are shell banners from `diagnostics/banner.rs` ("Update required..." keys `shell.banner.clientTooOld`, `shell.banner.instanceTooOld`, `update.requiredAction`), not in the Diagnostics section.
Oddity: update/startup settings are tray-only (tray-less GNOME users have no UI for them; docs/user/desktop.md:329 notes GNOME shows no tray without an extension).

### Dead or unused copy and anchors, for reference

The following exist in the string files but are not drawn: user groups "Account", "Preferences", "Privacy & support"; "Search settings" and the other three `workspace.search*` strings; Roles hierarchy strings (`roles.body`, `roles.locked`, ...); `admin.invites.empty` ("No live invite links."); `gif.settings.loadError`; `serverSettings.music.saved`; the web-era AFK-channel strings; `devices.forget` outside the forced-factor screen.

---

## 4. Known pain points

Ordered by how much a redesign could gain. File references are to `clients/desktop/dilla-desktop/src/` (`D/`) and `clients/desktop/dilla-desktop-ui/src/components/` (`UI/`). Each section in part 3 also ends with its own "observed" notes.

### 4.1 Structure and findability

1. **One flat list of 25.** The nav holds 10 personal items under "You" and up to 15 server items under the server's name, with no sub-grouping (`D/screens/settings_host.rs:122-133`, `D/screens/server_settings/view.rs:327-343`). The designed groups exist and are dropped: user groups Account / Preferences / Privacy & support (`strings/settingsWorkspace.ts`, `workspace.group.account|preferences|support`, never referenced), server groups Server / People / Automation / Moderation / Actions (`D/screens/server_settings/model.rs:127 group_key`, used by search breadcrumbs and tests only).
2. **Server nav order contradicts its own groups.** `nav_sections` (`model.rs:168`) puts Overview, Roles, Invites, Bot, Music first, then Channels, GIFs, Emoji, Members, Self-service roles, Welcome messages, Join roles, Moderation log, Bans, Ownership / Leave. People/Automation items are interleaved; Members is the 9th item.
3. **No search inside Settings.** Search is the palette's "Settings" group (max 8 rows, `D/screens/search/providers.rs:171-208`). The frame has a search slot that no host fills (`UI/settings/frame.rs:92,141,349`) and four search strings that exist but are unused (`workspace.search*`). The old flow doc 18 describes an in-frame search that desktop never got. Selecting a row-level hit does not scroll to or highlight the row. The `notify-sounds` anchor matches no row id (`D/screens/search/settings_index.rs:252`). Devices, Sync, Keyboard, Privacy, Diagnostics and 14 of 15 server sections have no row anchors.
4. **Settings-like things live outside Settings.** Updates ("Check for updates", "Restart to update"), "Start Dilla at login" and the app version are tray/app-menu rows and OS notifications only (`D/updater/mod.rs:476-535,856-860`, `D/native/autostart.rs:30`). On GNOME without a tray extension there is no UI for them. "Start Dilla at login" is a hard-coded English constant. Diagnostics shows no version, build or log path.
5. **Related settings split across sections.**
   * Push to talk key: Voice ("Shortcut", only visible when Input mode = Push to talk) and Keyboard ("Push to talk"). Different labels, and the capture prompts differ (`voice_settings/section.rs`, `user_settings/keyboard.rs`). The Keyboard table mixes scopes: Mute/Deafen are per device, Push to talk is per instance, no UI says so.
   * Call sounds / Ring for calls are in **Notifications** ("Sounds") but follow the **Voice** output device (`notify/mod.rs`; a plan doc still says "add to Voice").
   * DJ (who may control music) is the "Control music (DJ)" switch in the Roles editor; Music only describes it and links ("Edit in Roles"). Bot's "Voice access" row is a button into Roles. Role panels (a Bot capability) are published from Self-service roles; Join roles is its own section.
   * Leave server is in Overview and again in Ownership / Leave (both rows use element id `leave-row`, `D/screens/server_settings/body/draw.rs:275,2036`).
   * The releases channel (a Bot feature) is a switch + text field at the top of **Channels**, not in Bot.
   * Server icon is in Overview; the personal profile picture is in Profile; both share one crop dialog.
6. **Overloaded sections.** Privacy = two consent toggles (GIFs in DMs, Link previews) + the contact trust list (no heading) + Blocked people. Notifications = one selected server's rows + desktop permission + sounds. Channels = releases switch + category blocks + a four-model edit dialog with access picker and permission grid. Voice = five groups, one of them a live meter. Bot = card, ten capability switches, voice access, health, Bot channels, webhooks.
7. **Notifications show one server only**: the selected one, else the first, with no way to choose another there (`D/screens/notify/mod.rs` `server_of`). Per-server and per-channel overrides live in the sidebar menus.

### 4.2 Save model is invisible and mixed

Four models; none is labelled:

| Model | Where |
|---|---|
| Autosave, 700 ms after the last keystroke (and on Enter, and on leaving) | Profile text fields |
| Footer Save / Reset draft | Overview (name + AFK), Welcome, Join roles; Profile only if invalid/failed |
| Immediate on change, no confirmation | Notifications, Appearance, Voice, Keyboard, Privacy toggles, role permissions, GIFs, Emoji, Invites, Channels moves, Music |
| Named button, often with a dialog | Sign-in, Devices, Sync, Bot capabilities (inline Save/Cancel + second factor), webhooks, rename |

Collisions inside one surface: Overview mixes immediate (icon, Leave) with footer-draft (name, AFK) in one card; the Edit channel dialog has a Save button for fields, history and access, while the Bot-channel switch and the Advanced permission grid beneath it save immediately (`body.rs:1331,1842,1899`); Voice mixes commit-on-release (sliders, meter) with instant (switches); Profile has autosave, a crop-dialog Save and an occasional footer. "Saving…/Profile saved" is not a live region. There is no "applied" feedback in Voice, Keyboard (a failed save is only logged), Bot (Restart, Enable, Disable, Rename say nothing) or Music (`serverSettings.music.saved` is never shown), while Appearance shows "Applying preference…".

### 4.3 Same kind of setting, different control

* On/off: Toggle everywhere, except Theme/Density/Reduced motion (Segmented with On/Off options, where "On" means reduced motion on), "Allow @everyone" (Toggle), role "Show separately" / "Anyone can mention" (Checkbox in the editor and checkable menu items), Welcome/Join roles (select + footer).
* Choose one of N: Segmented for 2-5 options, Select for devices, history, slow mode, rating; "Corner" is a 4-option Segmented that is long enough to wrap; Notification mode is Segmented but a server's default notify lives in a menu too.
* **Theme is a Segmented control with a single option ("Signal") and no handler** (`D/screens/user_settings/appearance.rs:84-90`). It does nothing.
* Destructive: red button inline (Devices Remove, Sign-in Remove, Emoji Remove, Invites Revoke, GIFs remove, Overview Leave), whole-section (Ownership / Leave), icon button (Channels delete), menu item (Role delete, Bot disable).
* Section anatomy: Profile (bare fields) vs Sign-in (SettingsRows but 12 px gap instead of 14, intro as a loose line, unstyled "Loading…" and result lines that are never cleared, `factor/settings.rs`) vs Sync (the row *title* is the status sentence, `user_settings/sync.rs:178`) vs Voice (own primitives, no icons) vs Moderation log (plain text lines, no card) vs Bans (card list). Row icons: Appearance, Notifications, Privacy toggles, Sign-in have them; Voice, Keyboard do not.
* Headings: Bans and Moderation log use a plain text "section head" rather than the h2 header node every other section uses (`D/screens/members/mod.rs:1675`).
* Missing intro line: Appearance, Diagnostics, Members, Channels, GIFs, Welcome, Moderation log, Bans, Overview, Self-service roles.

### 4.4 Destructive actions and confirmation are inconsistent

* Confirm exists for: channel delete, emoji Remove, stop release posts, role delete, device Remove, Leave, Delete server, Hand over, Kick, Ban.
* No confirm: Invite Revoke, GIF key remove, profile picture Remove, Unblock, webhook "Allow @everyone", Bot **Disable** (no dialog, no step-up, no message), Sync turn-on silently succeeds.
* Dialog tone is wrong in places: `ConfirmDialog` defaults to the red Danger style, so Warn, Text-timeout "Apply" and Unban are red; the delete/leave/transfer confirms in Ownership / Leave are the default tone with no explicit danger (`draw.rs:2095-2118`); "New codes" is accent although the old codes die at once.
* Wording: two different dialogs are titled "Remove this device?" (listed vs unlisted device); the unlisted device's Cancel button reads **"Keep editing"** (`user_settings/section.rs`, key `settings.editing.keepEditing`); Devices row "Sign out" is a default button but also removes the device, and its confirm says only "Sign out"; the emoji removal dialog is titled just "Remove".
* Proof order for sign-in changes varies: Add factor = step-up then dialog; Remove = step-up then confirm; New codes = confirm then step-up then codes; Change password = old password, no step-up; the password dialog has no Enter-to-submit while every other dialog has.

### 4.5 Hidden affordances (keyboard and mouse)

* **Rename device** is reachable only through the row's context menu (right-click, Shift+F10, Menu key); nothing visible says so (`user_settings/device_row.rs`).
* **Role Move up/down, Delete role** and the two display options are only in the role row's context menu, no drag, no visible handle.
* **Member moderation** (Warn, Text timeout, Kick, Ban) and Block are only in the person menu; no kebab on the row or on the profile card. Labels are mixed ("Warn member", "Text timeout" generic; "Kick {name}", "Ban {name}" named; "Edit roles" in the menu vs "edit roles" on the card).
* Rename dialog sets no initial focus; the key dialog focuses its field.
* ConfirmDialog is given a field list for the password and step-up dialogs, so initial focus likely lands on Cancel instead of the first field (to be verified).
* Role hierarchy ("you can only change roles below your highest") is not explained anywhere on screen. The strings written for it are never drawn (`roles.body`, `roles.everyoneHint`, `roles.locked`, `serverSettings.roles.locked`, `roles.editor.nameHint`). A locked role shows disabled controls with no reason. 5 permissions say "Has no effect in this version." and are live switches. @everyone is listed first although it is the lowest role. 12 colours are named, 6 swatches drawn, no way to clear a colour.
* Disabled "Remove" (only second factor) explains itself only in the hint; the passkey "Add" button silently disappears when the instance forbids passkeys.

### 4.6 String and copy inconsistencies

* **"Call sounds".** The label is now "Call sounds" (alpha.42), but its hint still reads "A sound when you or someone else joins or leaves your call", although the switch also covers the share and camera start/stop sounds. Search keywords are still "join", "leave", "ring", "sound". Propose a hint that covers joins, leaves, shares and cameras.
* Casing and voice: GIFs and Ownership / Leave use lowercase fragments with no full stops ("save", "cancel", "replace", "remove", "rating", "giphy api key", "hand over server", "delete server", "leave server", "unban", "edit roles", "new role"); the rest is Sentence case. Brand case "dilla" vs "Dilla" (`profile.error.chars` in en.ts vs the desktop override).
* "..." (three dots) in Emoji vs "…" elsewhere; straight vs curly apostrophes between emoji errors and avatar errors.
* Titles that disagree with their nav label: nav "Join roles" vs page title "Join role" shown twice; nav "Ownership / Leave" vs owner page "delete server"; nav "GIFs" vs row "GIFs (Giphy)"; nav "Self-service roles" vs web "Self-assignable roles".
* Raw codes leak: "That did not work (E_BAD_INPUT). Try again." for an invalid device name; Voice's error banner "That did not work (E_UNAVAILABLE)…"; Diagnostics "Connection" shows hard-coded lowercase "offline / connecting / online".
* The Voice sliders show "Volume" but are named "Input volume" / "Output volume"; "Input mode" is both a heading and a label; the PTT button says "Change" even when no key is set (the key is `pttSet`, "Set").
* Seven Voice notices exist only as Rust constants, outside the string pipeline (`D/screens/voice_settings/mod.rs:60-86`).
* Doc drift: `voice.md` says unavailable switches are hidden (the code shows both, disabled), says Noise suppression is "Automatic (beta)" (code: "Automatic").
* Two pairs of error strings for the same fact: "Could not keep this preference. Try again." appears as a banner (Appearance) and a toast (GIFs in DMs), nowhere for Link previews.
* Bot and Music errors, Join roles status etc. are plain unstyled lines at the bottom of the page, far from the control that caused them.
* "Self-service roles": the empty text says "Choose them below" to members who cannot choose; the loading text "Checking bot installation…" is the wrong string for a role list.
* Moderation log: automatic cases borrow the "manual evidence" empty/error strings, cannot page, and nothing loads until one of three buttons is clicked.

### 4.7 Missing or silent states

* Silent (nothing drawn) when loading or empty: GIFs (a failed read leaves only a link), Channels, Invites (the heading reads "ACTIVE LINKS — 0"), Privacy contact list (no empty state, no heading), Sync, Devices (no loading text, banner on failure has no retry), Profile (no loading state), Moderation log before any click.
* Overview "Leave" while you are the owner becomes a dim note instead of a disabled control.
* Welcome messages needs a manual "Load welcome settings" click before anything can be edited; its status copy is protocol speak ("Request uploaded. Waiting for the bot response; changes are not saved yet.").
* No pending or "Copied" feedback: Diagnostics "Copy codes", Sync "Sync now", Keyboard save failure.

### 4.8 Visual inconsistency worth a look

* Row heights, gaps and icon use differ between families (Section 2.5).
* Diagnostics and Privacy use the wide column; Voice, which has the densest layout (side-by-side fields), does not.
* The profile preview card is the only live preview in Settings.
* The nav icon set is good, but the 15 server icons and 10 personal icons are visually identical in weight, giving no group signal.

---

## 5. Rearrangement ideas (options, not decisions)

Three candidates. Each keeps the same 25 capabilities. Cost notes assume implementation in the existing frame (side column plus pane).

### Reference: how Discord groups things (from general knowledge, not from dilla)

*User Settings* (left rail, one scroll): **User Settings** (My Account, Content & Social, Data & Privacy, Family Centre, Authorised Apps, Devices, Connections, Clips), **Payment Settings** (Nitro, Server Boosts, Subscriptions, Gift Inventory, Billing), **App Settings** (Appearance, Accessibility, Voice & Video, Chat, Notifications, Keybinds, Language, Streamer Mode, Advanced), then Activity Settings, What's New, Log Out. *Server Settings* (opened from the server menu, separate rail): Overview, Roles, Emoji, Stickers, Soundboard, then **Apps** (Integrations, App Directory), Moderation (Safety Setup, AutoMod, Audit Log), Community, Engagement, Access (Invites, Bans), Server boost, **User Management** (Members, Roles/Invites), Delete Server at the bottom in red. Lessons: account vs app preferences are separated; "Voice & Video" and "Notifications" and "Keybinds" are app-level, not account-level; the destructive item is last and isolated; server settings is a distinct surface from user settings. Discord also has an in-rail search box.

### Option A: "Keep two containers, group the rail" (smallest change)

Keep the combined frame, but replace "You" and the server group by labelled groups, in this order:

```
YOU
  Account            Profile · Sign-in · Devices · Sync
  App                Notifications · Voice · Keyboard · Appearance
  Privacy & support  Privacy · Diagnostics · (new) About & updates
{SERVER NAME}
  Server             Overview · Channels · Emoji · GIFs
  People             Members · Roles · Invites · Self-service roles
  Automation         Bot · Music · Welcome messages · Join roles
  Moderation         Moderation log · Bans
  Actions            Ownership / Leave
```

Uses group names that already exist in copy. Adds an "About & updates" section (version, check for updates, restart to update, start at login) so the tray is no longer the only home. Row anchors for search everywhere.
*Trade-offs:* lowest risk and cheapest; the rail is still 25 long and the server half still appears under personal settings for people who never administer anything (mitigated: non-admins see only 3 server items). Does not fix mixed save models or row grammar by itself.

### Option B: "Split by audience" (two entry points, like Discord)

Separate the frame into **My settings** (rail of ~10) and **Server settings** (opened only from the server menu; rail of ~12). Both live in the same full-screen frame; the nav shows a segmented switch ("You" / "{Server}") at its top rather than appending the server group below.

```
MY SETTINGS
  Account         Profile · Sign-in & recovery (password, factors, backup codes) · Devices & sync (devices, recovery key, sync, history backup)
  Preferences     Notifications (incl. call sounds) · Voice & audio (devices, mic test, PTT, processing, overlay, call sounds link) · Keyboard · Appearance & accessibility
  Privacy         Privacy (contacts, blocked, GIF and link-preview consent) · Diagnostics & about (connection, version, updates, start at login)
SERVER SETTINGS
  General         Overview (icon, name, AFK, Leave) · Channels · Emoji & GIFs
  Access          Members · Roles · Invites · Bans · Self-service roles
  Automation      Bot (with Music and Welcome and Join roles as sub-pages, DJ permission mirrored) · Moderation log
  Danger          Ownership / Leave
```

Merges Devices and Sync (both are "your keys on other devices"), Sign-in with the password dialog, Appearance with Reduced motion as "Appearance & accessibility", Music/Welcome/Join roles into Bot as tabs, Emoji + GIFs. Reduces 25 to about 18.
*Trade-offs:* cleaner mental model, mirrors Discord and the flow-18 doc's old "Account / Preferences / Privacy & support" groups; moving a server's settings away from "You" removes the oddity of always seeing both. Costs: the personal/server handoff animation and the single nav model (`nav_items_with`) change; some people expect one settings place; merged sections are larger, so section-internal navigation (tabs or in-page headings with a mini index) is needed.

### Option C: "Task-oriented, search-first" (largest change)

Organise around what a person is trying to do, with a prominent search field at the top of the rail and a landing page (Settings home) of cards showing the state of the important things (Sign-in factors set up, Devices count, Recovery key, Sync on/off, Notifications mode, Mic and speaker in use).

```
HOME                 (search + status cards, no settings of its own)
SECURITY & SIGN-IN   Password · Second factors · Backup codes · Devices · Recovery key · Safety numbers & contacts · Sync & history backup
PEOPLE & PRESENCE    Profile · Blocked · Notifications · Call sounds
AUDIO & VIDEO        Devices · Mic test · Input mode & PTT · Processing · Overlay · Keybinds (voice keys only)
THE APP              Appearance · Accessibility · Shortcuts (all) · Updates · Start at login · Diagnostics
─────────────
{SERVER}             Basics (name, icon, AFK, leave) · Channels · People & roles (Members, Roles, Invites, Bans, Self-service) · Bot & automation · Safety (Moderation log) · Emoji & GIFs · Danger
```

Here Push to talk and the voice keys live only in Audio & Video (Keyboard becomes a read-only reference plus the global-shortcuts switch). Security and sign-in, a sensitive cluster that the code spreads over Sign-in, Devices, Sync and Privacy, becomes one place with the recovery key finally visible as a concept.
*Trade-offs:* biggest findability gain and the best home for "encryption only where acting is needed"; also biggest migration (many rows move, many anchors change, docs and screenshots to redo) and the risk that a task-oriented grouping disagrees with the muscle memory Discord users bring. The Home page is new surface to maintain.

### Cross-cutting decisions you should make whichever option you pick

1. One row grammar: label, hint, control, and a status slot; one standard for stacked fields.
2. One save model rule per control class, plus a visible indicator ("Saved" / "Saving…" / "Unsaved changes").
3. One destructive pattern: a shared danger zone at the end of a section (or section), and a rule for which ones confirm.
4. One place for each of: Push to talk, call sounds, DJ, leave server, updates.
5. A rule for context-menu-only actions (a visible `⋯` button).
6. Search anchors for every row, including scrolling to and highlighting the target row.

---

## 6. What Claude Design should return

1. **HTML prototypes in the style of `docs/design/signal/prototype/Dilla Signal Prototype.dc.html`** (the existing Signal prototype, JetBrains Mono, token CSS variables, dark theme), **one HTML file per container**: `user-settings.html` (the whole My/You side, including Voice), `server-settings.html`, and, if your IA introduces one, `settings-home.html` or `settings-search.html`. Each file should be self-contained and keyboard operable (real Tab order, roving nav, Esc, focus rings, a dirty-draft prompt).
2. **Every state, not only the happy path.** For each section: default, empty, loading, error, permission-limited (what a Member sees vs a moderator vs the owner), disabled-with-reason (Desktop notifications blocked by the system, Overlay unavailable, "Shortcuts work in other apps" unavailable, Remove disabled because it is the only factor), and long-text/narrow-window behaviour (down to the 720 px column; the smallest supported window). Also: search results (some, none, permission-filtered), the unsaved-changes prompt, the call "Return to call" bar, and every dialog listed in part 3 (recovery key, step-up, crop, rename, make-private, delete server with type-the-name, etc.).
3. **The nav tree** as a standalone artefact (a short text tree plus the visual), with groups, labels, icons, order, and which items are permission-gated.
4. **Token usage only.** Use the Appendix A variables. Any new colour, size or radius must come with a written argument (what it is for, why no token works, contrast numbers).
5. **A migration table of every moved row**: `old section / row label (exact current string) -> new section / row label`, including renamed rows, merged and split sections, and rows deleted or added. Include search anchors and keywords for new rows. Implementation will use this table to map code.
6. **A per-section save-model declaration** ("autosave" / "footer draft" / "immediate" / "button + dialog") and the indicator you chose for each.
7. **Copy.** Keep exact strings unless you propose a change; list every changed string with old and new. Sentence case, no marketing tone, brand name "Dilla" capitalised in UI copy. "Call sounds", not "Join and leave sounds".
8. **A short rationale** (one page) naming which pain points in part 4 each change addresses, and which you chose not to address and why.

Do not design: a phone layout, a light theme, new features (for example language or font-size settings), or anything that shows encryption state outside the places listed in C7.

---

## Appendix A. Signal tokens

Source: `docs/design/signal/tokens/signal-theme.ts`, `docs/design/signal/README.md` section 10, and the desktop token module (`dilla-desktop-ui/src/tokens.rs`), which is the authoritative implementation. Names are CSS custom properties without the leading `--` (so `fg-2` is `--fg-2`).

### A.1 Colour (dark, the only shipped theme)

| token | value | use |
|---|---|---|
| `bg` | `#08090B` | page, main pane, settings frame |
| `bg-2` | `#0B0D10` | rail, sidebar, top bar |
| `bg-3` / `surface` | `#0D1014` | cards, inset areas |
| `surface-2` | `#0F1216` | popovers, menus, dialogs, inputs |
| `surface-hi` | `#171B22` | selected row, current nav item |
| `hairline` | `#1A1D23` | dividers, side-column border |
| `hairline-2` | `#232831` | card and decorative control borders |
| `edge` | `#5C636E` | interactive boundaries that need 3:1 (input borders, toggle-off outline) |
| `fg` | `#E4E8EE` | primary text |
| `fg-body` | `#D5DAE1` | message body |
| `fg-strong` | `#B9BFC8` | strong secondary text |
| `fg-2` | `#8C939E` | secondary text, hints, idle icons |
| `fg-3` | `#767D89` | muted labels, intros |
| `fg-4` | `#5C636E` | decorative only, never text that carries meaning |
| `fg-link` / `accent` | `#5AA8E6` | links, selection, primary buttons, focus ring |
| `accent-2` | `#8CC4F0` | accent text on tints, keys |
| `accent-ink` | `#03121E` | text on accent |
| `accent-soft` | `rgba(90,168,230,.12)` | pressed toggles, own reactions |
| `brand` | `#005799` | D-tile, caret, Glenn avatar only |
| `ok` | `#7CFF8E` | live, speaking, online, success |
| `danger` | `#FF6E6E` | destructive, failed, mute/deafen on |
| `warn` | `#FFD16A` | idle, due, owner crown |
| `mention` / `mention-ink` | `#FFD16A` / `#1A1300` | mention chip |

Derived tokens already used in components (tints and borders): `danger-soft` rgba(255,110,110,.10), `danger-border` .45 alpha, `danger-edge` .40, `ok-soft` .04, `ok-tint` .08, `ok-border` .25, `warn-soft` .05, `warn-tint` .14, `accent-tag` .14, `accent-faint` .07, `accent-hover` .08, `control-edge` `#232831`-family (`hsl(220,16%,19.6%)`), `control-edge-key` for keycaps, `track-off` toggle track, `knob` white, `scrim` rgba(8,9,11,.6)-family. Contrast pairs that must hold: fg-2/surface-hi, fg-3/bg, bg2, surface, surface-2; fg-body/bg; fg-strong/surface-2; accent-ink/accent and accent-2; fg-link/bg; mention-ink/mention; ok/bg-2 for text; for UI boundaries accent/bg, bg-2; edge/bg, surface-2; danger/surface-2; ok/bg-2.

### A.2 Type

Family: **JetBrains Mono** (variable) for all UI. **DM Serif Display Italic** only for server names. Weights: display 700, semibold 600, body 400.

| token | px | typical use in settings |
|---|---|---|
| `text-title` | 19 | (frame title is `text-heading`) |
| `text-heading` | 20 | section title (700) |
| `text-md` | 14 | card name |
| `text-base` | 13.5 | |
| `text-input` | 13 | field text |
| `text-sm` | 12.5 | row label (600), nav item, secondary |
| `text-ui` | 12 | intro line, body in dialogs |
| `text-btn` | 11.5 | button label |
| `text-xs` | 11 | hint, footnote |
| `text-meta` | 10.5 | |
| `text-micro` | 10 | uppercase group heading, tracking 0.12em |
| `text-chip` | 9.5 | "ESC", tags |
| others | 6.5-9 | tag, badge, pico |

Labels in uppercase micro text use tracking `0.12em`. Line heights are set per token pair; body about 1.5.

### A.3 Spacing and sizes (settings-specific, as built)

| name | value |
|---|---|
| frame max width | 1280 px |
| side column | 240 px, padding 28/14, item gap 2 |
| nav item | 34 px high, radius 6, 2 px accent bar when current |
| content padding | 36 / 40 / 60 (top / sides / bottom) |
| content column | 720 px; wide 1024 px |
| section gap | 14 px between blocks; 22 px under the header; field air 12 px |
| settings row | min 56 px (58 alone), padding 10 / 16, icon tile 32 px radius 8 |
| row group | radius 10 (`r-xl`), hairline borders |
| buttons | 30 px, radius 6; small row size for table rows |
| toggle | 36 x 20, knob 16 |
| text field | 38-40 px high |
| close button | 36 px circle, `control-edge` border, "ESC" caption under it, 22 px from the top, 16 px from the right |
| focus ring | 2 px `accent` spread, no offset |
| list row (shell) | `rowH` 28, `rowH2` 44 |

### A.4 Radii

`r-sm` 4, `r-md` 6 (buttons, nav item, inputs), `r-lg` 8 (icon tile), `r-xl` 10 (row group), `r-xxl` 12, `r-pill` 999, `r-seg` 7 (segmented), `r-row` 5, `r-tag` 3, `r-tile` 14.

### A.5 Shadow and motion

Shadows: s1 `0 8px 20px rgba(0,0,0,.4)` (menus), s2 `0 20px 50px rgba(0,0,0,.55)` (dialogs), s3 `0 30px 80px rgba(0,0,0,.65)`.
Motion: press 120 ms, fast 150, normal 220, slow 300, enter 380, badge 450, easing `cubic-bezier(.16,1,.3,1)`; settings frame enter ("modal") about 260 ms, none on the user/server handoff; **all motion is 0 ms under reduced motion** except the microphone level meter.

---

## Appendix B. Shot index

All shots are 2560x1600 renders of the real app (Linux, seeded fixture: user "Ada", server "Midgard Crew", contacts Björn, Lin, Mira) from the parity references (`clients/desktop/parity/references/linux/native/`). Fixture names are fake. The nav column is visible on every shot; the server group lists the Midgard Crew sections Ada can see. The Ctrl+K palette shot shows search. **None shows the "Call sounds" label of this release** (the Notifications shot predates the rename and may read "Join and leave sounds"). **No shots exist** for: Notifications with a blocked permission, passwords/step-up dialogs, Roles' empty state, phone.

| file | shows |
|---|---|
| `shots/user-profile.png` | Profile section; also the whole nav ("YOU" group then "MIDGARD CREW"), preview card at right |
| `shots/user-profile-picture-crop.png` | Crop dialog for the profile picture |
| `shots/user-signin.png` | Sign-in section: password, authenticator, passkeys, backup codes rows |
| `shots/user-signin-factor-choose.png` | Choose a second factor (the required-factor screen, outside Settings, same dialogs used in Sign-in) |
| `shots/user-signin-factor-app.png` | Authenticator setup key and six-digit code step (same screen family) |
| `shots/user-devices.png` | Devices list |
| `shots/user-devices-sign-out-dialog.png` | Sign out and remove this device: the recovery-key dialog |
| `shots/user-sync-off.png` | Sync, off: "Turn on sync" |
| `shots/user-sync-on.png` | Sync, on: status, History backup, per-device footnote |
| `shots/user-notifications.png` | Notifications (server mode, @everyone, desktop, Sounds) |
| `shots/user-voice.png` | Voice section: devices, mic test, input mode, processing |
| `shots/user-voice-mic-test.png` | Voice with the microphone test running (meter, "Too quiet to send") |
| `shots/user-voice-input-menu.png` | Voice with the input device select open |
| `shots/user-voice-overlay-on.png` | Voice, Overlay on, Corner chosen |
| `shots/user-voice-enhanced-unavailable.png` | Voice during a mic test (the parity case concerned the enhanced noise suppression being unavailable; the processing group is lower on this page) |
| `shots/user-keyboard.png` | Keyboard shortcuts table |
| `shots/user-appearance.png` | Appearance (Theme, Density, Reduced motion) |
| `shots/user-privacy.png` | Privacy section |
| `shots/user-privacy-changed-key.png` | Privacy list with Verified, Not compared, Safety number changed rows, and Blocked people |
| `shots/user-privacy-compare.png` | Safety-number comparison dialog |
| `shots/user-diagnostics.png` | Diagnostics facts, errors, Copy codes |
| `shots/search-settings-palette.png` | Palette showing Settings results for "microphone test" |
| `shots/server-overview.png` | Server Overview: icon, name, AFK timeout, Leave (the nav shows the server group) |
| `shots/server-overview-afk.png` | Overview with the AFK timeout row in view |
| `shots/server-overview-releases.png` | Releases channel setting (Channels page) |
| `shots/server-channels.png` | Channels: categories and channel rows |
| `shots/server-channel-permissions.png` | Edit channel dialog (name, topic, category, slow mode, ...) |
| `shots/server-channel-access-private.png` | Channel access picker on a private channel |
| `shots/server-channel-history.png` | "History for new members" in the channel editor |
| `shots/server-gifs.png` | GIFs (Giphy key and rating) |
| `shots/server-emoji.png` | Emoji list |
| `shots/server-members.png` | Members |
| `shots/server-roles.png` | Roles: list and editor |
| `shots/server-invites.png` | Invites |
| `shots/server-self-roles.png` | Self-service roles |
| `shots/server-bot.png` | Bot page (installed) |
| `shots/server-music.png` | Music page |
| `shots/server-welcome.png` | Welcome messages after Load |
| `shots/server-join-roles.png` | Join roles |
| `shots/server-moderation-log.png` | Moderation log |
| `shots/server-bans.png` | Bans |
| `shots/server-danger.png` | Ownership / Leave |

The retired web-client Signal prototype (`docs/design/signal/prototype/Dilla Signal Prototype.dc.html`) is your style reference for HTML; it predates several of the sections above (Sync, Emoji, Call sounds).
