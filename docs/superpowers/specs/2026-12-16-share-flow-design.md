# Sharing your screen: one dialog

Status: design asked for by Jonas on 2026-12-16 ("neither buttons are active? redo it to a much better ux"). The open
decision is answered in "Answers" at the end.

Scope: the GPUI desktop client (`clients/desktop`). It changes how a screen share is started, set up and changed.
Capture, the wire and what viewers see do not change.

References (design files, not production code): `docs/design/signal/share/png/share.png` and `share.html` (six
frames: the dialog and the popover), and `png/share-stop.png` and `share-stop.html` (stopping; its last frame is
live in the HTML). Where this spec and a reference disagree, the spec wins.

## What is wrong today

1. **Two buttons, two flows.** The voice panel's share button (`voice-dock-share`, `toggle_share`) opens the picker
   at once. The call bar's Share (`voice-share`) first opens a small "Share your screen" menu with resolution, frame
   rate and "Go live" (`share_menu`), and the picker only comes after. The same action has two shapes.
2. **A dialog where nothing can be pressed.** On the Screens tab, with a screen selected, Share stays disabled until
   a sound is chosen (#37, 2026-12-04: "a whole screen's Share waits for a choice"), and Cancel is a quiet button.
   The only hint is one grey line. It reads as broken.
3. **The sound choices look like text.** "[ ] No sound" is drawn with brackets, none is selected, and they do not
   read as a choice.
4. **Up to three steps** where the system picks the source: the quality menu, "Sound for your share", then the
   system's dialog.
5. **No thumbnails.** In Jonas's build on 2026-12-16 (KDE, Linux) every window tile showed only the window glyph, so
   the windows could be told apart by name alone. This is a bug to find, not a design change: the design depends on
   thumbnails. Reproduce it first; if a window gives no frame, keep the glyph for that tile only.

## Design

### One way in

Both buttons open the same dialog, "Share your screen". The call bar's Share no longer opens a menu first, and
"Go live" goes away. Quality moves into the dialog.

### The dialog

700px wide (was 680), the existing `Dialog`. From top to bottom:

1. **Title** "Share your screen" and a close button.
2. **Tabs**: Windows, then Screens, each with its count in `color::FG_3`. It opens on Windows (Jonas, 2026-11-29).
3. **The grid**: unchanged in size and behaviour (three to a row, 16:9 thumbnails refreshed every 2 s, arrows move,
   a double press shares). Two additions: each name has a 13px glyph before it (window or monitor), and the selected
   tile has an 18px `color::ACCENT` check at its top right as well as its edge.
4. **Sound others hear**: always visible, always has exactly one choice selected, and never blocks sharing.
5. **Footer**: the quality button on the left; Cancel and the primary button on the right.

### Sound others hear

A radio group of pills (30px tall, fully rounded, 6px apart, wrapping). Each has a radio dot, a speaker or
speaker-off glyph and a label. Selected: `color::ACCENT_SOFT` fill, 1px `color::ACCENT` edge, filled dot. Not
selected: 1px `color::LINE` edge, `color::FG_STRONG` label, hollow dot. No brackets.

| selection | choices, the default first | the line under them |
|---|---|---|
| nothing yet | "No sound" (selected) | "Pick a window or a screen first. Dilla’s own call audio is never shared." |
| a window whose app can carry sound | "{app}’s sound" (selected), "No sound" | "Others hear what {app} plays. Dilla’s own call audio is never shared." |
| a window, where app sound does not exist | "No sound" (selected) | today's `soundUnsupported` line |
| a screen | "No sound" (selected), then each app that is playing | "A screen is shared without sound unless you pick an app. Dilla’s own call audio is never shared." |

This **reverses #37's rule** that a screen's Share waits for a sound choice. A screen now defaults to "No sound",
which is the safe default (nothing is heard that was not chosen), and it is stated in the line under the pills and
again on the live tile ("Sharing without sound · Add sound", unchanged).

Changing the selected tile resets the sound to that tile's default.

### The primary button says what it will do

| state | button |
|---|---|
| nothing selected | disabled, labelled "Choose what to share" |
| a tile selected | enabled, `color::ACCENT`, labelled "Share {name}" (ellipsis past 24 characters) |
| the system picks the source | enabled, labelled "Continue" |

It is never disabled for any reason other than "nothing is selected", and its label always says why or what.
Enter presses it. Cancel stays a ghost button.

### Quality

A button at the footer's left shows the current setting, "1080p · 30 fps", with a sliders glyph and a chevron. It
opens a small popover above it (300px): Resolution (720p, 1080p, 1440p, Source) and Frame rate (15, 30, 60) as the
existing `Segmented`, and the estimate line ("About 4 Mb/s up", `color::WARN` with "may drop frames on your link"
when heavy). A change applies to the button at once; there is no Apply. The setting is remembered for the next
share, as `share_options` is today.

### Where the system picks the source

Where Dilla cannot list sources (`share_picker::portal`), the same dialog opens without tabs or grid. In their place:
a monitor tile, "Your system picks the window or screen", and "On this desktop the choice is made in the system’s
own dialog, which opens next. Set the sound and quality here first." Sound and quality are as above; the sound's
line reads "The system does not tell Dilla which window you pick, so choose the app whose sound others hear." The
primary button is "Continue" and opens the system's dialog. This replaces the separate "Sound for your share" step.

### macOS without Screen Recording

The grid's place shows today's permission message with a button "Open System Settings". The primary button stays
disabled as "Choose what to share".

### While sharing

- **Voice panel**: the share button is on (`color::ACCENT_SOFT`, `color::ACCENT` glyph), as it is today.
- **Call bar**: the control is two parts on `color::ACCENT`, 1px apart.
  - **The label part** reads "Sharing {name}" with the share glyph. Under the pointer or with keyboard focus it
    turns `color::DANGER` and reads "Stop sharing" with an x glyph (Jonas, 2026-12-16). The swap takes 120ms and the
    part keeps its width, so nothing in the bar moves. One press stops the share, the control goes back to "Share",
    and a toast says "Stopped sharing {name}". Its accessible name is always "Stop sharing {name}", and its tooltip
    says the same.
  - **The arrow part** opens the "Your share" popover and is pressed while it is open.
- **The popover** ("Your share", 320px, above the control; the panel's share button opens the same one, above the
  panel, as an icon alone cannot say "stop"): a live thumbnail with a LIVE tag, the source's name with "Change" (opens the dialog again; the share
  switches when a new source is shared, and keeps running if the dialog is cancelled), the sound pills, the two
  quality `Segmented`s with the estimate and "Changes apply at once.", and a full-width "Stop sharing" in
  `color::DANGER` on `color::DANGER_SOFT`.
- Changes to sound and quality apply to the running share at once. There is no Apply button.

## What changes in the code

Read first: `dilla-desktop/src/screens/voice/mod.rs` (`toggle_share`, `share_menu`, `call_bar`'s share control,
`sound_row`, `panel_after_pick`), `dilla-desktop/src/screens/share_picker/` (`mod.rs`, `view.rs`, `apps.rs`),
`dilla-desktop-ui/src/components/share_picker/mod.rs` (`shareable`, `SoundRow`, `sound_choices`), and
`dilla-desktop/tests/share.rs`.

- `toggle_share(ShareKind::Screen)` and the call bar's Share both call `share_picker::open`; where the system picks,
  it opens in its no-grid form instead of `apps::open_before_share`.
- `share_menu` before a share goes away. While sharing it becomes the "Your share" popover.
- `ScreenSourcePicker::shareable` is `selected.is_some()` only. `SoundRow` loses "required" and gains a default.
- The sound row is drawn as radio pills and is present with no selection.
- The picker carries `ShareOptions`, edited by the quality popover, and passes them with the pick.
- Strings: add "Sound others hear", "Choose what to share", "Share {name}", "Sharing {name}", "Stop sharing {name}",
  "Stopped sharing {name}", "{app}’s sound", the
  three lines of the sound table, the system-picks title and body, "Changes apply at once.", "Change", "Your share".
  Remove `callStage.share.go`, `soundStepTitle`, `soundStepNote`, `soundChoose` once nothing uses them.
- Thumbnails: find why window tiles come up empty on KDE (see "What is wrong today", 5) and fix it or report what
  blocks it.
- Parity: the `share-sound-*` and `voice-share-*` goldens all change. Regenerate them and list which.

## Accessibility

- The dialog's focus starts on the first tile of the open tab. Tab order: tabs, grid (one stop, arrows inside),
  sound (one stop, arrows inside, a radio group named "sound others hear"), quality, Cancel, the primary button.
- The disabled primary button is still reachable by a screen reader and its name is "Choose what to share".
- The selected tile is announced as selected; the check mark is decoration.
- The "Your share" popover is a dialog; focus returns to the control that opened it.

## Tests

- Both entry points open the same dialog, and neither opens the old menu.
- The primary button's label and enabled state for: nothing selected, a window, a screen, the system-picks form.
- The sound default for each row of the sound table, and that changing the tile resets it.
- A screen can be shared without touching the sound row, and it is shared without sound.
- Quality chosen in the popover reaches the share, and is remembered.
- While sharing: the bar's label reads "Stop sharing" under the pointer and with focus, keeps its width, and one
  press stops the share; the arrow opens the popover; the popover's "Stop sharing" stops it; "Change" then Cancel
  leaves the share running; the panel's share button opens the popover and does not stop the share.

## Open decision (ask Jonas)

1. **Whole-system sound** exists on some platforms (`callStage.share.audioScreen`). It is not offered as a pill for
   a screen here. Add "Whole system" as a choice where it exists?

## Answers (Jonas, 2026-12-16)

- Superseding the share-sound change on `feat/emoji-previews` (commits 74768f35b..8bac569fe): this spec wins. Its
  Proton/Wine owner matching, the late re-lookup and the echo-safe capture stay and serve the pills.
- Whole-system sound: yes, as an "All apps" pill for a screen, after "No sound" (still the default) and before the
  playing apps, only where the platform supports it. It never carries Dilla's own call audio (on Linux: every app's
  output except Dilla's process tree, routing streams, daemon streams and re-emitters).
- A window always offers "{name}’s sound" (selected) and "No sound", where `{name}` is the tile's name. If the
  window's app is silent when the share starts, Dilla keeps looking and adds its sound once it plays (the existing
  late lookup).
- "All apps" shows only on Linux for now; Windows and macOS support is a later task.
