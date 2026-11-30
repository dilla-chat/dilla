# Desktop polish, batch 1 — short design

Jonas, 2026-11-29: "make the application better than Discord", by polishing what exists, no new features. He chose
four groups for one branch and one PR: (1) errors and jank, (2) visual consistency, (3) voice polish, (4) the
keybinding issues #161 and #162.

Inputs: the visual audit of the 57 native goldens and the code audit (both 2026-11-29, scratchpad), each finding
checked against the code of `signal-design` at `f30e4cfef` before it entered this design. Paths are relative to
`clients/desktop/` unless they start at the repo root.

## Goals

- A failed action says so. No user action ends in silence (delete, pin, unpin, profile and appearance loads, Go AFK,
  server-settings reads).
- A long session stays smooth. Drawing the log costs a lookup per row once a row has been laid out, not a markdown
  parse. A DM no longer clones every member of every server on each frame.
- Screens read as one app. Settings pages use the design's row pattern (§5.9). Dialogs share one anatomy. Text
  ends in an ellipsis instead of being clipped. Labels use sentence case as the prototype does. Checkboxes use the
  design tokens instead of Chromium's native grey box.
- The voice UI follows §5.2, §5.4 and §5.6. The dock leaves while you look at that call's stage. The top-bar chip
  carries the meter and the ping. A paused call shows that it is paused everywhere. A share tile says it is a share,
  and a new share takes focus.
- #37: the streamer sees when a share sends no sound and can fix it in one step. A window whose application starts
  playing late is found without that step.
- #162: mute, deafen and push to talk can be rebound, and push to talk takes ordinary keys.
- #161: mute, deafen and push to talk work while another app has focus, on Windows, macOS, X11 and on Wayland
  desktops that offer the GlobalShortcuts portal. This needs Jonas's choices (D2–D6).

## Non-goals

- No new features: no friends page, no avatars, no thread grouping, no global mouse-button push to talk, no QR
  scanning, no verification sync. The README's "not there yet" list stays as it is, apart from the #161 line.
- No change to E2EE, MLS or the send gate. Trust UI changes wording and layout only. Which state a contact is in
  still comes from `state::trust::privacy_row`.
- Whole-screen share sound stays off. D21 (Jonas, 2026-11-25) holds: a share carries one chosen application's own
  playback streams and never the system mix.
- #178 (the macOS `rejoin_waits_for_pending_remove` flake) is a CI chore with its own branch. It needs a week of
  macOS runs first.

## Findings checked: kept, changed or dropped

Kept means the finding is confirmed in code and a task owns it. Dropped findings and their reasons:

| Finding | Verdict | Why |
|---|---|---|
| V4 Glenn "offline"/"idle" flips between shots | dropped | Fixture: `fixture/members.rs` marks only "running" bots idle, and the parity world has no input. |
| V4 own panel "online" vs Members "idle" | Jonas decides (D9) | Partly fixture: the world has no input, so the gateway reports idle. In real use the same gap opens whenever the server auto-idles you while your chosen status is Online. |
| V4 "0 online" with a green dot | kept (T9) | Real: `dms/home.rs` and `channel_list.rs` always draw the `--live` dot. |
| V3 "— ms" | kept, small (T10) | Mostly fixture: fixtures have no ping. In a real call it shows for a few seconds until the media reads the first ping (`features/voice.rs::set_ping`). Fix: show no ping until one is read. |
| V8/V9 bot names "dilla"/"Dilla Bot"/"Glenn"; Glenn's round avatar in the feed | dropped | Fixture: the music fixture's post has no Bot credential claim (`item.bot`). `timeline::is_community_bot` needs that claim, and real Bot posts carry it. The bot names are fixture names. |
| V10 "announcement list command" filler copy | dropped | Fixture: `fixture/announcements.rs` builds the catalog with no descriptions and lists the app-only `announcement rows`. The real catalog (`internal/bot/catalog/catalog.go`) has descriptions. |
| V14 time centred on the message block | dropped | This is the design: the prototype's `timePad` and MessageRow.css put the time 18px down (`timeline.rs::GUTTER_TOP`). The design wins. |
| V18 boot reset uses the accent, "no confirmation" | dropped | `boot.rs::confirm_keys` already asks for confirmation. Forget or Reset is the screen's only way forward, so it is the primary. T5 checks that the confirmation's button uses the danger tone. |
| V21 ASCII glyphs ("? not heard yet") | mostly dropped | They fit the terminal look and come from the design. Only "[ ] show qr" changes, in T6, because it imitates a checkbox. |
| V12 settings nav "cut off" | dropped | `settings/frame.rs` scrolls the nav. A scroll cue is general GPUI infrastructure for a later batch. |
| V22 thread pane grouping and composer toolbar; V25 profile card position; V28 the BOT tag on a channel | deferred | Feature-sized or ambiguous. Listed for a later batch. |
| V1, V2, V5, V6, V7, V11, V13, V15–V17, V19, V20, V23, V24, V26, V27 | kept | Confirmed in code. See the task table. |
| C1 log prep O(all rows) per frame | kept (T2) | Confirmed: `timeline.rs` prep loop at 1605–1680. The parse memo holds 200 entries (`messages/cache.rs`), so a log longer than 200 rows parses again on every frame. |
| C2 DM `log_members` | kept (T2) | Confirmed: `timeline.rs:330-351`, an O(n²) clone per frame. |
| C3 silent delete, pin and unpin | kept (T1) | Confirmed: `messages/dialogs.rs:229-234,253-259` and `messages/actions.rs:61-66`. |
| C4 silent profile, appearance and AFK results | kept (T1) | Confirmed: `user_settings/section.rs:258-282`, `ring/mod.rs:517-523`, `server_settings/body.rs:564`. |
| C5 #37 | kept (T12) | Scope below. |
| C6 #161/#162 | kept (T13–T15) | Research below. Correction to the brief: push to talk is not system-wide today. `voice_prefs/ptt.rs` says "only while … this window has the focus", and README:146 lists system-wide push to talk as missing. |
| C7 #178 | out | CI chore (see Non-goals). |
| C8 thumbnail cache, `picture()` on the UI thread | kept (T3) | Confirmed: `attachments/ui.rs:1329` keeps every thumbnail, and `picture()` copies up to 25 MB on the UI thread. |
| C9 per-channel `Timeline` kept in memory | deferred | Not measured, size M. |
| "{n} in voice" hard-coded in English (`channel_list.rs`, found in this check) | kept (T9) | Real: `format!("{} in voice")` bypasses `strings`. |
| The dock's paused and reconnecting lines are never drawn (found in this check) | kept (T10) | Real: `voice.dock.paused` exists in `strings.rs`, but `dock_line` only knows In and connecting. |

## Approach

1. **One branch, sixteen tasks, two builders in parallel (chosen).** A voice lane (T10–T15, sequential, because
   they share `voice/mod.rs`) runs beside a lane for everything else. Any task that changes copy edits
   `packages/web/src/strings/*` and regenerates `strings.rs`, so no two such tasks run at once.
2. Three PRs, one per group. Rejected: Jonas asked for fewer PRs, and the Mac runners are scarce.
3. Visual fixes only, with #161 as its own batch. That is the fallback if Jonas answers D2 with "later".

### Golden policy

The parity harness compares 153 screens with browser frames and 57 with native goldens. Many of the fixes here make
the app deliberately differ from the old web client: checkboxes, dialog offsets, copy, the dock on the stage. Per D1,
every frame a task changes is handled this way:

- A native golden is re-blessed (`DILLA_PARITY_BLESS=1`) and checked by eye against the README row, and the row's
  text is updated if the state it describes changed.
- A web-referenced frame moves to `native/` the way `native/dms-home` did in Task 42 and the open-source pass did.
  The test moves to `assert_native_screen`, the frame is blessed, the README row moves to the native table with
  "a GPUI reference since desktop polish 1 (Jonas 2026-11-29)", and the browser PNG and its sidecar are deleted.
- A task whose change should leave pixels untouched (T1, T2, T3) proves it: the whole parity suite passes without
  blessing anything.

## Voice (T10–T12)

- The dock (`voice::dock`) is drawn while a call is not idle and the route is not that call's own stage (§5.4).
  Glenn's now-playing row moves into the dock card, after a 1px `rgba(124,255,142,.15)` rule (prototype line 178).
  When there is no call, it keeps its own row.
- The dock line reads `connecting`, then "paused in {where}" in `--warn` while `OwnCall::paused()`, then the ping
  and the rate. With no ping yet, the line shows the rate alone, or nothing. "— ms" is never drawn.
- The top-bar chip has three 2×12px `--live` meter bars, then "{room} · {ms} ms". While the call is paused, the bars
  stop and the chip is drawn in the warn colours. The call bar uses the same line as the dock.
- A share tile's caption reads "{name} · screen" and carries the LIVE tag. A new remote share takes focus unless
  you focused a tile yourself during this call (§5.6). Your own share never takes focus.
- The speaking edge becomes a 1px inset `rgba(124,255,142,.6)`, per §5.6. A camera tile's frame keeps the tile's
  rounded corners. A test already exists for that, and the golden is re-checked against it.

## #37: stream sound (T12)

What exists: the viewer side works (`dilla-media/src/room.rs:2143-2205`), and a remote share without sound shows
"no sound". On the sender side, a shared window brings its application's sound only if, at the moment of the pick,
the window's owner process (or one of its parents) is listed as playing (`app_audio::sound_of_window`). A screen
share, or a pick made in the system dialog (Wayland portal, macOS), has no owner to look up. In those cases the
sound row in the share panel is the only way to add sound, and nothing tells the streamer that it is needed.

The fix, streamer side only:

1. **Hint.** While your own share is live, application audio is supported on this system, and
   `session.app_sound()` is `None`, your own share tile and the share panel's sound row say "Sharing without
   sound", with **Add sound**. Add sound opens the existing application chooser. Where application audio is
   unsupported (macOS before 14.2, Windows before build 19041), the line says "This system can't share an app's
   sound" and has no action.
2. **Re-resolve.** For a window share whose first lookup found nothing, and while `ShareSound` is still `Unset`,
   the lookup runs again every 2 s for 20 s, off the UI thread. It stops on the first app found, on a choice by the
   person, at the end of the share, or at the next share.

What stays impossible:

- A whole-screen share has no sound unless the streamer picks an application (D21).
- An application whose audio comes from a process outside the window owner's process tree is never found
  automatically. Examples: some launchers, some Wine and Proton set-ups, sandboxed apps whose PID the window does not
  expose. Matching by executable name was rejected: it could send the wrong application's sound. The person picks
  the app from the list, which shows every application that is playing.
- An application that starts playing more than 20 s after the share started is not found automatically. The hint
  stays up.
- Sound the streamer never sent cannot be recovered on the viewer side. Protected audio may be captured as silence.

## Keybindings: research and design (T13–T15)

What exists today. Mute and deafen are GPUI `KeyBinding`s with no context (`screens/voice/keys.rs`), so they work
only while a dilla window has focus. Push to talk is the dock's key listener and works only with focus
(`dilla-client/src/features/voice_prefs/ptt.rs`). Its key must be F13–F24, Pause, Scroll Lock or Insert, with no
modifiers. Most keyboards have none of these keys. Settings → Keyboard is a read-only table
(`user_settings/keyboard.rs`, `user_settings/keys.rs::SHORTCUTS`). The codebase has no global hotkey code at all.
`voice/keys.rs::bind` also registers global `cx.on_action` handlers, so calling it twice would toggle mute twice.
Rebinding must separate the two.

Per platform, for a GPUI app:

| Platform | Grab (exclusive, no permission prompt) | Observe (passes the key on, like Discord) | Notes |
|---|---|---|---|
| Windows | `RegisterHotKey` on a message-only window thread. It reports presses only, so release is found by polling `GetAsyncKeyState` while the key is held. Fails with `ERROR_HOTKEY_ALREADY_REGISTERED` when another app has the key. | `WH_KEYBOARD_LL` low-level hook: sees every key system-wide. | `windows-sys` is already a dependency; the `Win32_UI_Input_KeyboardAndMouse` feature is needed. |
| macOS | Carbon `RegisterEventHotKey`: pressed and released events, no Accessibility or Input Monitoring prompt. `eventHotKeyExistsErr` when taken. | `CGEventTap` listen-only: needs the Input Monitoring permission (a system prompt). | Build and test on dilla-MacBook (headless). |
| Linux X11 | `XGrabKey` on the root window, for each lock-modifier variant (NumLock, CapsLock), with `XkbSetDetectableAutoRepeat` so a held key gives one release. `BadAccess` when taken. | XInput2 raw key events on the root window (any X client may read them). | `x11rb` 0.13.2 is already in the lockfile through gpui-pre-linux. |
| Linux Wayland | none: Wayland gives no client a global grab. | none outside the portal. | **xdg-desktop-portal GlobalShortcuts**: `ashpd` 0.13.13 is already a dilla-desktop dependency and has `desktop::global_shortcuts` behind the `global_shortcuts` feature. The app binds named shortcuts with a *preferred* trigger. The compositor shows its own dialog, the person confirms or assigns the trigger there, and `Activated`/`Deactivated` give press and release, so push to talk works. The current trigger is read back as `trigger_description`; changing it happens in the system's settings (portal v2 `ConfigureShortcuts`). A non-sandboxed app first registers its app id with `org.freedesktop.host.portal.Registry` (`ashpd::registry`), using the desktop file id `window_app_id()`. Known support: KDE Plasma 5.27+, GNOME 48+, Hyprland (xdph). Not on sway and other wlroots portals. Support is detected at run time from the portal's presence, never from the desktop's name. Reading `/dev/input` (evdev) was rejected: it needs the `input` group and works like a keylogger. |

The design, subject to D2–D6:

- **Model.** The rebindable actions are Mute, Deafen and Push to talk (D5). Each is a GPUI keystroke string stored
  in the instance's prefs: `keys.mute`, `keys.deafen`, and `voice.pttChord`, which is widened. When unset, the
  current defaults apply. Every other shortcut stays fixed.
- **Rebind UI.** Settings → Keyboard: the three voice rows get **Change** (a capture: "Press a key…", Escape
  cancels) and **Reset**. A chord that another dilla shortcut uses is refused with "Already used for {action}"
  (D6). Settings → Voice's push-to-talk key row opens the same capture.
- **Push-to-talk keys** (#162): any key that does not type text, alone or with modifiers. Plain letters, digits,
  Space, Enter, Tab and Escape stay refused, because with D4's grab they would be taken from every other app.
- **System-wide** (#161): one switch, "Shortcuts work in other apps", per device, off by default (D3). When on, the
  backend registers the three bindings, and the Keyboard rows show the result: active, "taken by another app" (the
  in-window binding still works), or, on Wayland, the trigger the system assigned and "Change it in your system
  settings". Where no backend exists, the switch is disabled with the reason. While the switch is on, losing
  window focus no longer releases push to talk; only the key's release does.
- **Privacy.** A backend handles only its own registered chords. It never logs keys, chords, window titles or
  focus changes. The logs record only the outcome codes `global_keys: registered`, `taken` and `unsupported`.

## Jonas's answers (2026-11-29), binding

- D1: **native goldens only**, per touched screen. The Signal design stays the target; no Claude Design mockups.
- D2: in this batch; if it runs long, T13 ships and T14–T15 move to batch 2.
- D3: opt-in, one switch, off by default.
- D4: **observe, like Discord** (not grab): Windows `WH_KEYBOARD_LL`, macOS listen-only `CGEventTap` (Input
  Monitoring, asked once when the switch is turned on), X11 XInput2 raw key events. The key still reaches the game.
  The observer compares each event with the three bound chords on its own thread and passes on only
  `(action, Pressed|Released)`; no other key leaves the backend, nothing is logged. There is no "taken by another
  app" state: observing never conflicts. Push-to-talk keys still refuse plain text keys (letters, digits, Space,
  Enter, Tab, Escape), because a system-wide PTT on a typing key would fire while typing elsewhere.
- D5: mute, deafen, push to talk only. Scope (Jonas 2026-11-30, after the T13 review): the mute and deafen keys are
  per device (one set for the whole app, acting on whichever call you are in, as Discord); push to talk stays per
  instance.
- D6: a chord another dilla shortcut uses is refused, with "Already used for {action}".
- D7: **the GlobalShortcuts portal, like Discord**: speak KDE's trigger format where the portal is KDE's, and bind
  again only when a binding changed (keep the bound set per device; no dialog on every launch). Missing portal: the
  switch is disabled with the reason.
- D8: hand-written observers on dependencies already in the tree; no `rdev`/`global-hotkey`.
- D9: show idle. D10: quiet states as recommended. D11: keep the checkbox, button "Mark as verified".
  D12: "Dilla" in copy, wordmark "DILLA".

## Decisions for Jonas (asked; answers above)

| # | Question | Recommendation |
|---|---|---|
| D1 | A polish change alters a screen that is compared against a browser frame. Move it to a native golden? | Yes, per touched screen, as Task 42 and the open-source pass did. The browser client is deprecated, and "design, not pixels" applies. |
| D2 | #161 in this batch, or in its own batch? It is feature-sized: four backends, about three tasks. | In this batch, as tasks T14 and T15 at the end of the voice lane. If time runs short, the PR ships T13 (rebinding) and the rest moves to batch 2. |
| D3 | System-wide shortcuts: opt-in switch or on by default? | Opt-in, one switch, off by default. With a grab, a system-wide Ctrl+Shift+M would take that chord from every other app. |
| D4 | Grab (RegisterHotKey, Carbon, XGrabKey: exclusive, no permission) or observe (low-level hook, event tap with Input Monitoring, XInput2: passes the key on, like Discord)? | Grab. No permission prompts and no keylogger-class hook, which suits "silent". The cost is that a push-to-talk key held while gaming is not seen by the game, so recommend a key nothing else uses. |
| D5 | Which actions can be rebound? | Mute, deafen and push to talk only. Search, Escape, Ctrl+End and the rest stay fixed. Only the three voice actions can be system-wide. |
| D6 | Conflicts | A chord another dilla shortcut uses is refused, with the reason. A chord another app holds stays bound in-window and the row says "taken by another app". On Wayland the system assigns the trigger. |
| D7 | Wayland | The GlobalShortcuts portal (ashpd, already in the tree). Where the portal is missing, the switch is disabled with "This desktop doesn't offer system-wide shortcuts". No evdev, no XWayland grab. |
| D8 | Library for Windows, macOS and X11 | Hand-written backends on dependencies already in the tree (`windows-sys`, Carbon through `extern "C"`, `x11rb`). The alternative is the tauri `global-hotkey` crate: less code to own, but a new dependency that sees keystrokes, and it does not cover Wayland, so the portal backend is needed anyway. |
| D9 | Your own status when the server auto-idles you while you chose Online | The user panel shows the server's effective presence (idle) when your choice is Online, as Discord does. Members and the panel then always agree. |
| D10 | Trust wording (Privacy rows and the changed-identity banner) | One-line states: "Verified", "Not compared yet", "Identity changed". The banner reads "{name}'s safety number changed. Compare before sending." with a shield glyph, not ×. The paragraph about the first key seen moves into the compare dialog only. |
| D11 | The compare dialog's double confirmation (checkbox "Yes, all 12 blocks match" plus the button "All 12 blocks match") | Keep the checkbox as deliberate friction, and rename the button "Mark as verified" so it does not repeat the checkbox. |
| D12 | Brand casing | "Dilla" in sentences and OS-facing names (menus, tray and quit dialogs already use it). The wordmark stays "DILLA". "dilla" appears only in code and paths. |

## Calls I made (Jonas can veto)

- Changed copy goes in `packages/web/src/strings/desktopOverrides.ts`, whose header comment is widened to "the
  desktop's own copy". New keys go in the area files under `packages/web/src/strings/`. `strings.rs` is regenerated
  with `node scripts/gen-gpui-strings.mjs`, so the web client's tests do not move.
- Label casing follows the prototype: sentence case for buttons and menu items ("Dismiss", "Load earlier", "Go to
  message"). The composer's "send ↵" stays as designed.
- The DM home's empty main column gets the existing `EmptyState`: "Pick a conversation or start one", plus the
  new-DM button. This is polish of an empty state, not a Friends page.
- The danger banner glyph changes only in `TrustAlert` (the shield). The other 31 danger banners keep ×.
- Performance work is proven by counting work, not by timing: no timing threshold enters CI.
