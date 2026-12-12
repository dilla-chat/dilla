# Voice panel

Status: design approved for handoff by Jonas, 2026-12-12 ("redesign the active voice to look much more like discord,
show how it animates from the bottom on join"; "now playing also needs to be incorporated"). The two open decisions at the end are **not** approved: ask Jonas
before planning.

Scope: the GPUI desktop client only (`clients/desktop`). This replaces Signal §5.4 "Voice dock".

References (design files, not production code): `docs/design/signal/voice-panel/`

| file | what it shows |
|---|---|
| `png/states.png` | the ten states, at 2x |
| `png/soundboard.png` | the soundboard picker (its own spec: `2026-12-12-soundboard-design.md`) |
| `png/storyboard.png` | the join at 0, 80, 180 and 380 ms, and the moment it connects |
| `png/join-1-idle.png`, `join-2-connecting.png`, `join-3-connected.png`, `join-4-now-playing.png` | the whole sidebar before, during and after, and with music |
| `join-animation.html` | the animation, live. `?k=4` slows it 4x, `?loop=0` stops the loop, `?auto=0` waits for a click, `?music=0` hides now playing |
| `states.html`, `storyboard.html` | the sources of the PNGs; read exact values from their inline styles |

Where this spec and a reference disagree, the spec wins.

## Intent

Today the dock is a green card that floats over the user panel: the call's name, the link line and a leave button.
It reads as a notice, not as the call's controls, and it appears with a fade that does not move the list.

The new panel sits flush on the user panel like Discord's: a status line, the two controls you reach for most, and a
row of actions. Green is kept for the status only (Signal: green means *live*). It grows out of the user panel's top
edge when a call starts.

## Design

### Layout

The panel is as wide as the sidebar (244px), with no side inset, no radius and no band under it. Its bottom edge is
the user panel's top hairline. At rest it is **95px** tall: 1px top hairline, 10px, status row 34px, 8px, action row
32px, 10px.

| part | value | token |
|---|---|---|
| fill | `#0D1014` | `color::SURFACE` |
| top hairline | 1px `#1A1D23` | `color::HAIRLINE` |
| padding | 10px top and bottom, 8px sides | new metrics, replace `DOCK_INSET`, `DOCK_PAD` |
| gap between rows | 8px | `DOCK_GAP` (unchanged) |

**Status row** (34px tall, 6px left padding, 8px gaps, centred):

- **Link bars**: a 16×14px box with three bars, each 3px wide, 5, 9 and 13px tall, 2px apart, 1px radius, bottom
  aligned. It is drawn, not an icon from the set.
- **Status block** (fills the row): the label, 12px/600, line height 16px; under it the place line, 10.5px, line
  height 16px, tabular numerals, `color::FG_2`. The block stays the button it is today (`voice-dock-name`: opens the
  call, Enter and Space press it, "open the call in {where}").
- **Controls**, 2px apart, `IconButtonSize::S28`: noise suppression (new icon `audio-lines`), then leave
  (`IconName::PhoneOff`, danger, unchanged: `voice-leave`).

**Action row** (32px tall, equal buttons, 6px apart, `radius::MD`, 16px icons): camera (`IconName::Video`), share
screen (`IconName::MonitorUp`), soundboard (new icon `layout-grid`).

The soundboard is not built yet and has its own spec (`2026-12-12-soundboard-design.md`), which is not ready to
plan. **Until it ships, the row has two buttons**, camera and share, each half the row. Do not draw a dead or
disabled third button. The references show all three.

There is no "open the call" button: pressing the status block already does that.

| button state | fill | icon |
|---|---|---|
| off | `color::SURFACE_HI` | `color::FG_STRONG` |
| hover | `#1F242C` (add a token if none matches) | `color::FG` |
| on (camera or share running, soundboard open) | `color::ACCENT_SOFT` | `color::ACCENT` |

Noise suppression has no fill: its icon is `color::ACCENT` when on and `color::FG_2` when off. Hover as an icon
button.

### States

| call | bars | label | place line |
|---|---|---|---|
| joining, or waiting to rejoin | all three `color::WARN`, pulsing (the equaliser's `bar_scale`, 600ms beat) | "Connecting…" in `color::WARN` | "{place}" |
| in, link good or not read yet | all three `color::OK` | "Voice connected" in `color::OK` | "{place} · {ping}", or "{place}" before a ping is read |
| music playing or paused | as the call's row | as the call's row | as the call's row; the now-playing section is added on top |
| in, link poor | two `color::WARN`, the third `#2A3038` | "Weak connection" in `color::WARN` | "{place} · {ping}" |
| in, link bad | one `color::DANGER`, two `#2A3038` | "Bad connection" in `color::DANGER` | "{place} · {ping}" |
| paused | all three `color::WARN`, still | "Call paused" in `color::WARN` | "{place}" |

- `{place}` is `call_place` as today (the channel, or "the call with {name}"). `{ping}` is `ping_text` as today.
- Good, poor and bad are `link_quality` as today (bad over 300 ms or 5 % loss, poor from 150 ms).
- The place truncates with an ellipsis; the ping never does.
- The place line is always `color::FG_2`. Quality is carried by the bars and the label, not by tinting the line.
- Mute, deafen and speaking do not change the panel. They show on the user panel and the avatar ring, as today.

### Connection details

Hovering or focusing the status block shows a tooltip above it (the existing `Tooltip`, 200px wide): four rows, label
left in `color::FG_2`, value right, 11px tabular.

- Ping: `3 ms`
- Upload: `2 kb/s`
- Download: `56 kb/s`
- Packet loss: `0 %`

A value not read yet is "—". The upload and download rates leave the visible line (they were "↑ 2 ↓ 56 kb/s") and
live here only.

### Now playing

While the Bot plays in your call, its compact row is a second section **on top of** the status section, in the same
panel. It is above, not below, so that the call's controls never move when a track starts or ends: only the
panel's top edge does.

The section is **58px** tall: 1px top hairline (`color::HAIRLINE`, which replaces the green divider), 10px, the row
28px, 6px, the progress bar 3px, 10px. Fill `color::SURFACE`, 8px side padding, 6px left padding inside, as the
status row has. The status section keeps its own hairline under it. With music the panel is 153px tall.

- **The row** (8px gaps, centred): the Bot's 22px square (`radius` 5px, as today), then the title (11.5px,
  `color::FG`, one line, ellipsis) over the time line (10px, `color::FG_2`, tabular, line height 14px), then
  play/pause and skip (26px buttons, 2px apart, 14px icons, as today).
- **The time line** is "{pos} / {dur}" while playing and "Paused · {pos} / {dur}" while paused. It no longer starts
  with "Now playing ·": the pause icon says that, and in today's build the longer line runs under the buttons
  (see "0:04 / 1:09" behind the pause button). The line never wraps and never runs under the controls.
- **The progress bar**: 3px, `radius` 3px, track `#1A1E25`, fill `color::ACCENT`, stepping 1s linear as today. It
  starts at the row's left edge (6px in) and ends at the padding.
- Unavailable and stopped states keep today's wording and controls in this layout.

### Motion

All durations come from tokens; add them in `clients/desktop/design/tokens.ts` and regenerate (never edit
`tokens.rs`).

| token | value | use |
|---|---|---|
| `dock` | 380ms (was 340ms) | the panel's height, entering |
| `dockOut` | 220ms | the panel's height, leaving |
| `dockRowDelay` | 60ms | delay of the status row; the action row waits 50ms more (110ms) |
| `dockRowFade` | 260ms | each row's fade |

Curve: `motion::EASE_OUT` (`cubic-bezier(0.16, 1, 0.3, 1)`) unless stated.

**Join** (the call leaves `CallPhase::Idle`, or the route leaves the call's own stage):

1. The panel's height grows from 0 to its full height over `dock`. The panel is clipped, its content is aligned to
   its **top** and keeps its full height. So the content appears to rise from behind the user panel, and the channel
   list above is pushed up in the same motion. This is the main change: today's `up_in` fades the card in place
   and the list jumps.
2. The status row starts 12px low and clear, and after `dockRowDelay` rises to its place (over `dock`) while it
   fades in (over `dockRowFade`, ease-out). The action row does the same 50ms later.
3. While joining, the bars pulse.

**Connected** (`CallPhase::In` for the first time in this call):

1. The label swaps: "Connecting…" rises 6px and fades out, "Voice connected" rises 6px into place and fades in,
   both over `motion::NORMAL` (220ms).
2. The bars turn green and pop one after another: scale Y 0.2 → 1.3 → 1 from the bottom, over `motion::BADGE`
   (450ms), 60ms apart.
3. A 1px `color::OK` line draws across the panel's top hairline from left to right, then fades: 900ms in all, the
   draw is the first 55 %.
4. Your row enters the channel's people as it does today.

**Leave**: the rows fade out over 100ms (linear) and the height shrinks to 0 over `dockOut`. The panel must stay
drawn for `dockOut` after the call goes idle, then stop being drawn (the pattern `transition_out` documents).

**Now playing** (a track starts or ends during a call): the section's height grows from 0 to 58px over
`motion::SLOW` (300ms) and shrinks over `dockOut`, clipped and top-aligned like the panel. Its row and bar start 8px
low and clear, and after 60ms rise and fade in (260ms). When a call is joined while music already plays, the
whole 153px panel grows as one over `dock`; the section does not animate on its own. This replaces the row's
present `d-up` rise.

**Reduced motion** (`cx.reduce_motion()`): the panel is drawn at full height at once and removed at once. No
stagger, no swap, no pop, no line. Connecting bars are still (all three `color::WARN`).

## What changes in the code

Read these first:

- `clients/desktop/dilla-desktop/src/screens/voice/mod.rs`: `dock`, `dock_shown`, `dock_line`, `link_text`,
  `link_quality`, `link_spoken`, `ping_text`, and the metrics `DOCK_*`.
- `clients/desktop/dilla-desktop/src/slots.rs` (`dock`) and `screens/shell.rs` (where the sidebar draws it).
- `clients/desktop/dilla-desktop-ui/src/motion.rs`: `up_in`, `transition_out`, `bar_scale`, `pop_at` and the
  `*_at` pure functions with their tests.
- `clients/desktop/design/tokens.ts` and `icons.ts` (the sources `scripts/gen-gpui-tokens.mjs` generates from).

Then:

- **`dock`** draws the new panel. Keep the ids and selectors tests use: `voice-dock`, `voice-dock-region`
  (landmark "voice controls"), `voice-dock-name`, `voice-dock-stats`, `voice-leave`. Add `voice-dock-noise`,
  `voice-dock-camera`, `voice-dock-share`.
- **Camera and share** call `toggle_share(ShareKind::Camera | ShareKind::Screen, ..)`, the same as the stage's
  controls, with the same enabled and disabled rules. This reverses the earlier rule "camera and share are the
  stage's controls; the dock holds leave only".
- **Now playing**: `slots::dock` still passes `bot_admin::now_playing` (`compact_in_dock`); `dock` draws it first, as
  its own section. The compact variant in `dilla-desktop-ui/src/components/bot_admin/now_playing.rs` gets the new
  metrics, hairline and time line; the card and the stage bar do not change.
- **`dock_shown`** is unchanged: the panel is not drawn on the call's own stage.
- **Motion**: add a height entrance and exit to `motion.rs` next to `up_in`, each with a pure `*_at` function and
  tests, as the others have. The exit needs the shell to keep drawing the panel for `dockOut` after the call ends.
- **Strings** (`dilla-desktop/src/strings.rs`, and the source they are generated from if they are):
  - add `voice.dock.connected` "Voice connected", `voice.dock.weak` "Weak connection", `voice.dock.bad`
    "Bad connection", `voice.dock.pausedLabel` "Call paused", `voice.dock.where` "{place} · {ping}",
    `voice.dock.noise` "noise suppression";
  - add the tooltip's four labels;
  - change `voice.dock.connecting` to "Connecting…" (check every other use first);
  - reuse `voice.cameraOn`, `voice.shareOn` and `voice.leave`.
- **Signal docs**: update README §5.4 and the dock in `docs/design/signal/prototype` if parity compares against it.

## Accessibility

- The region keeps its landmark. Tab order: play/pause and skip (when
  music plays), status block, noise suppression, leave, camera, share.
- The status block's name is unchanged ("open the call in {where}"). The spoken link sentence (`link_spoken`) stays
  on `voice-dock-stats`.
- Each icon button has a name. The toggles (noise suppression, camera, share) report pressed or not.
- A change of label (connecting, connected, weak, bad, paused) is announced once through the shell's call
  announcements, as the call's phases are today. Do not announce the ping.
- Contrast: add `ok/surface`, `warn/surface`, `danger/surface` and `fg2/surface` to the text pairs, and
  `accent/accentSoft on surface` to the UI pairs, in `clients/desktop/design/contrast.ts`. They must pass.

## Non-goals

- The user panel, the voice stage and the call bar do not change.
- The soundboard itself (see its spec). Activities and per-user volume in the panel.
- No change to how a call is joined, left or paused.
- Light and high-contrast themes get the same layout with their own tokens; no separate design.

## Tests

- The label, bar colours and place line for each row of the states table, from `CallPhase`, `paused()`, the ping and
  the loss.
- The place line with and without a ping, and that a long place truncates while the ping stays.
- The compact row's time line, playing and paused, and that it stays clear of the controls with a long title.
- The tooltip's four values, with "—" for an unread one.
- Camera, share and noise suppression call what they should, and the toggles report their state.
- The existing dock tests in `dilla-desktop/tests/voice.rs` still hold: shown and hidden by route, now playing
  inside the panel (now above the status row; the test's "inside the card" bounds still hold), the name opens the call, leaving releases the media.
- The new `*_at` motion functions: start, end, the row delays, and that reduced motion skips them.
- Parity: regenerate the goldens of every fixture that shows the sidebar during a call, and say which changed.

## Open decisions (ask Jonas)

1. **Noise suppression has three modes** (`NoisePreference`: Automatic, Lightweight, Off) and the button shows two.
   Proposed: a press switches between Off and the last mode that was not Off (Lightweight if there was none); the
   mode is still chosen in voice settings. Or should it open a small menu with all three?
2. **Rates only in the tooltip.** The visible line loses "↑ 2 ↓ 56 kb/s". Fine, or keep them visible?
