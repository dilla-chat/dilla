# Soundboard (interface)

Status: interface design only, asked for by Jonas on 2026-12-12 ("Can we include a soundboard?"). **Not ready to
plan.** The roadmap lists the soundboard as W7, "encrypted shared assets … played on each client"
(`2026-10-14-discord-parity-roadmap.md`, `2026-10-14-discord-parity-inventory.md`). How a sound is stored,
shared, keyed and played is not designed here and needs its own spec first.

References, in `docs/design/signal/voice-panel/`: `png/soundboard.png` and `soundboard.html` (open, playing a sound,
no sounds yet); `png/add-sound.png` and `add-sound.html` (choose a file, trim with icon and name, choosing an icon, selection too long, added).

## Intent

Anyone in a call can play a short clip that everyone in the call hears. The way in is the third button of the voice
panel (`2026-12-12-voice-panel-design.md`), so it is there whenever you are in a call and nowhere else.

## Design

### The button

The third button of the panel's action row: a 2×2 pads icon (new icon `layout-grid`), named "soundboard". It is
pressed (`color::ACCENT_SOFT` fill, `color::ACCENT` icon) while the picker is open. It is disabled while you are
deafened: you would not hear what you play.

### The picker

A popover above the panel, anchored to the sidebar's left edge with an 8px gap on the left and above the panel. It
is 380px wide, so it overlaps the conversation; `Esc` or a press outside closes it. Use the existing popover (fill
`color::SURFACE_2`, 1px `#252A33` border, `radius` 10px, shadow `s2`, `sModal` entrance over `motion::POPOVER`).
10px padding, 12px between its parts.

1. **Search**: 30px tall, "Search sounds". Focused when the picker opens. Typing filters both sections by name.
2. **Favourites**: a micro label, then the sounds you starred, in the same grid. Hidden when you have none.
3. **The server's sounds**: a micro label with the server's name, then every sound, by name. The list scrolls inside
   the popover past about six rows.
4. **Footer**, above a hairline: your soundboard volume (a slider, 0 to 100 %, yours only: it sets how loud other
   people's sounds are for you, and 0 mutes the soundboard), then "Add sound" for those allowed to.

**A sound tile**: three to a row, 6px apart, 34px tall, `radius::MD`, `color::SURFACE_HI`. The sound's icon (14px),
then the name (11px, one line, ellipsis). Favourites carry a `color::WARN` star.

| tile state | look |
|---|---|
| rest | `color::SURFACE_HI`, name `color::FG_BODY`, icon `color::FG_2` |
| hover or focus | fill `#1F242C`, name `color::FG`; a star toggle and a "preview" control appear at the right |
| playing (yours) | `color::ACCENT_SOFT` fill, 1px `color::ACCENT` border, name `color::ACCENT_2`, icon `color::ACCENT`, a 2px `color::ACCENT` line along the bottom shows how far it has played |

- A press plays the sound to the call. A second press on the playing tile stops it. Pressing another tile replaces
  it: one sound per person at a time.
- Preview plays it to you only.
- The picker stays open after a press, so sounds can be played in a row.
- While your sound plays, your avatar shows the speaking ring, in the channel's list and on the user panel.

**No sounds yet**: the pads tile, "No sounds yet", one line of explanation, and a primary "Add sound" button for
those allowed to add. Others see the first three without the button.

### Adding a sound

"Add sound" in the picker opens a dialog (the existing `Dialog`, 400px wide, 20px padding, 16px between parts)
titled "Add sound", with the line "Everyone in {server} can play it in a call." It has two steps and one button
row: Cancel, and a primary "Add sound" that is disabled until the sound can be added.

**1. Choose a file.** A dashed drop area, 168px tall: an upload icon, "Drop an audio file here" and a "Choose file"
button that opens the system's file picker. Under it: "MP3, OGG, WAV or FLAC. You trim it to 10 seconds or less in
the next step." Dropping a file anywhere on the dialog counts. A file that cannot be read keeps this step and says
"This file can't be read as audio." in `color::DANGER` under the drop area.

**2. Trim, icon and name.**

- **The file row**: a file icon, the file's name (ellipsis), its length, and "Replace", which goes back to step 1.
- **The waveform**: 76px tall, on `color::BG_2` with a hairline border. The selected part is `color::ACCENT` on an
  `color::ACCENT_SOFT` band between two handles (8×24px); the rest is `#3A4049`. Drag a handle to trim, drag the
  band to move it. A 1px playhead shows where the preview is. A file of 10 seconds or less starts fully selected; a
  longer one starts with its first 10 seconds selected.
- **Under it**: a round play button that previews the selection to you only, the selection's start and end
  ("0:02.4 – 0:06.0"), and its length against the limit ("3.6 s of 10 s").
- **Icon**: a 34px square button left of the name, showing the sound's icon. It opens a small popover under it
  with 24 icons from the app's own set, eight to a row in 30px cells; the chosen one is `color::ACCENT` on
  `color::ACCENT_SOFT` with a 1px ring. A press picks it and closes the popover; arrow keys move, Enter picks, Esc
  closes. A new sound starts with the speaker icon (`volume-2`). The icon is saved with the sound and shown on
  its tile for everyone. The 24, most of which need adding to `icons.ts`: megaphone, bell, music, drum, zap, flame,
  star, heart, smile, frown, trophy, thumbs-up, thumbs-down, clock, crown, gift, sparkles, bug, wind, disc,
  arrow-up, activity, x, check.
- **Name**: a field, focused on entry and filled from the file's name without its extension, at most 24 characters,
  with a counter. Names are unique in a server; a taken name says "There is already a sound called {name}."
- **The note**: "Levelled to voice loudness when added." with a `color::OK` check. Every clip is levelled, so no
  sound is louder than a person speaking; there is no control for it.

**Selection too long.** The band, the handles and the length turn `color::WARN`, the note becomes "Shorten the
selection to 10 seconds or less." with a warning icon, and "Add sound" is disabled.

**Adding.** The button shows a spinner and "Adding…", and the dialog cannot be closed by a press outside. On failure
the dialog stays with what was entered and says why in `color::DANGER`.

**Added.** The dialog closes, the picker is open again with the new sound in its place in the list, flashed once
(`sFlash`, `color::ACCENT` at 18 %), and a toast says "Added {name}".

Keyboard: the handles are sliders (arrow keys move 0.1 s, with Shift 1 s) named "start" and "end"; Space plays the
preview when the waveform has focus; Enter in the name field adds when it can.

### Accessibility

- The picker is a dialog named "soundboard"; focus starts in the search field and returns to the button on close.
- The grid is one Tab stop with arrow-key movement (`roving`), Enter or Space plays, `f` toggles favourite.
- A tile's name is "play {name}", or "stop {name}" while it plays. Do not announce every sound other people play.
- Reduced motion: the progress line stands still; the playing state is the fill and border alone.

## Not designed yet

The other open questions this list once held were decided in the 2026-12-13 spec,
`2026-12-13-server-assets-and-soundboard-design.md`, and are no longer listed here: the encrypted shared asset and
local playback, the limits (10 seconds, 24-character names, 48 sounds, MP3, OGG, WAV or FLAC), the two permissions
(Manage sounds and Use soundboard), the cooldown and the server mute, and sounds from other servers being out of scope.
One question is left:

- **Renaming and removing a sound.** Removing is designed (Jonas, 2026-12-13): a menu on the tile, opened by
  right-click or Shift+F10, with Favourite or Unfavourite, Preview and "Remove sound" (to the sound's uploader and to
  holders of Manage sounds). "Remove sound" asks "Remove {name}?" with "It is removed for everyone in {server}. This
  can’t be undone." and the buttons Cancel and "Remove sound". Renaming a sound and changing its icon are not designed
  yet.
