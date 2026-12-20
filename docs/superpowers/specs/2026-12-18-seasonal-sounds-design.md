# Seasonal sounds: design

**Status:** draft for Jonas, 2026-12-18, updated the same day against `main` (488dd5783, connection stats merged) plus
`origin/feat/settings-redesign-wave3` (c0d37f7e5; redesign Tasks 21–23 still to come). Requirements are binding as
handed over.
**Requirements:** the handover `/home/thim/.cache/dg/seasonal-sounds/HANDOVER.md` (copied into the plan's Global
Constraints), plus Jonas's answers of 2026-12-18:
1. The birthday is **23 September**, a fixed single date with the **highest** priority.
2. The activation windows stay **exactly as written**.
3. This is built **right after the settings redesign merges**, on dilla-mbp. The "Seasonal sounds" switch goes in the
   redesigned Voice & audio section's **Sounds** group (`screens/voice_settings/section.rs`, redesign Task 10).
4. The English names of `valborg` and `midsommar` are **Walpurgis Night** and **Midsummer**; Lucia stays Lucia.
   Every string, test, identifier and doc line uses them; only the asset slugs keep the handover's Swedish names.
5. Seasonal effects (which replaced the seasonal snow handoff) shares this feature's calendar and toast, by Jonas's
   later effects answers (effects spec §13.3, 9, 10, 11), which replace this morning's "two notices": one shared toast
   per holiday, `winter` (1 Dec – 6 Jan) in the shared calendar, turn-off lines "… are off until {date}", and under
   reduced motion the toast names sounds only. Two switches and separate pref and string prefixes stay (S15).
6. **About theme music** (handover `/home/thim/.cache/dg/about-theme/HANDOVER-ABOUT-THEME.md`, binding) is built in the
   same plan: no mute button of its own (the app-wide sound settings only), and it ships in this release (A1–A8).

**Release:** the first desktop alpha after the redesign's. It is client only, with no wire change and no server
release. No version bump, tag or publish until Jonas says go.

Nothing is open for Jonas. Everything below is a ruling, marked **(ruling)**, or one of Jonas's answers above.

## What changes for people

- Four call sounds get a new default set: someone joins, someone leaves, a share starts, a camera turns on.
- On ten holiday windows a year, those four play a holiday version instead.
- Voice & audio › Sounds gains a "Seasonal sounds" switch. Turning it off silences the holiday versions for **one**
  holiday, and then it turns itself back on.
- The first time you are actually at Dilla during a holiday window, a toast says so and offers **Turn off**.

Nothing else changes:
- who hears a cue, and when;
- the ring;
- the soundboard;
- the share-off and camera-off sounds.

## Today (recon on `main` 488dd5783 + `feat/settings-redesign-wave3` c0d37f7e5)

- **Cues:**
  - `screens/voice/cues.rs` (`voice_cues`, pure) decides which `SoundKind` a state change plays.
  - `ring::effects::watch_instance` (`screens/ring/effects.rs`) calls it per state of each running client and plays
    each tick with `voice_settings::sounds::play(tick, cx)`, window or not.
  - The decision already covers the "Call sounds" switch (`notify::Settings::voice_sounds_on`, key
    `notify.sound.voice`, per instance), deafened, own devices, the Bot and the baseline.
- **Playback** (`screens/voice_settings/sounds.rs`):
  - six files embedded with `include_bytes!` from `clients/desktop/assets/sounds/`: `join`, `leave`, `share-on`,
    `share-off`, `camera-on`, `camera-off` (`SoundKind::{Join, Leave, ShareOn, ShareOff, CameraOn, CameraOff}`);
  - `cue_samples(kind)` decodes each once (a `OnceLock` per kind) with `decode_wav`, which accepts **only 16-bit PCM,
    mono, 48 kHz**;
  - `Mixer::play(kind)` and `Player::play(kind)` (`Cmd::Play(kind)`); the app-wide `Player` thread mixes 10 ms frames
    into a `Speaker`; `play(kind, _cx)` does not read `cx` today;
  - a file that will not decode logs `dilla: a cue sound cannot be read ({why}); it plays nothing` and plays silence;
  - `tests/voice_settings.rs` calls `Player::play(SoundKind::Join)` directly.
- **Assets:**
  - The handover's 44 WAVs are 48 kHz, 16-bit **stereo**, and the two channels are bit-identical (checked: all 44).
  - Durations run from 0.28 to 0.81 s. Peak is 0.355 (−9 dBFS).
  - `the_cue_buffers_come_from_the_files` bounds a cue at 0.25–0.45 s with a peak in [0.15, 0.5).
- **Preferences** (`dilla-client/src/prefs.rs`):
  - `Prefs::instance` is `<data_dir>/prefs.json`, per instance; "Call sounds" lives there and Sync carries it.
  - `Prefs::app` is `<root>/desktop.json`, the device's. `OverlayPrefs` and `GlobalKeysPrefs` live there, reached
    through `voice::keys::device(cx)`.
  - Keys use dotted camelCase, one prefix per area (`clients/desktop/OWNERSHIP.md` § Preferences).
  - A key containing the word `key`, `token` or `secret` panics in debug builds (`names_a_secret`).
- **Toast** (`dilla-desktop-ui/src/components/toast.rs`):
  - one text toast at a time, `TOAST_MS` 2400, `ToastKind::{Success, Error}` (`icon_of`: a check or an alert);
  - `Toasts.current` is a tuple `(text, n, window, kind)`; `freeze` stops the timer for drawn fixtures;
  - a polite `Role::Status`;
  - `show_toast_in(Some(window), ..)` / `show_error_toast_in` are required, and `tests/toasts.rs`
    (`every_window_calls`) lists the function names it scans;
  - **no action button** today. `parity_app_toast` pins its look.
- **Presence and focus** (`app.rs`, `native/idle.rs`):
  - `should_report(idle, in_call, window_input_ago)` is the app's one definition of "here": input anywhere in the last
    60 s (`RECENT_INPUT`), or in a call.
  - `AppView::poll_presence` asks the OS every 30 s (`POLL`) and calls `report_presence(idle, cx)`, which has **no
    window** and returns early without a running client. There is no test seam for the poll.
  - `AppView::note_activity(window, cx)` sees input in the active window, throttled by `ActivityThrottle` (5 s).
  - `AppView::_activation` observes the window's focus (`observe_window_activation`).
  - `AppView` does not keep its own `WindowId`.
- **Settings, redesigned** (wave3):
  - One row grammar: label, hint, control. **No icon tiles in rows** (design README §1.3; Task 21 removes
    `SettingsRow::icon` once no caller is left).
  - A choice saves at once: `VoiceSection::change_row(row, RowChange, previous, ..)` → `notify::follow` →
    `settings_status`, which shows "Saved" in the row, or puts the control back, replaces the hint with the error and
    shows "Try again".
  - `ROWS: [&str; 16]` lists the rows that keep a status. The Sounds group (`voice-sounds`) holds
    `voice-call-sounds` (wrapped in `RevealTarget::row` for search) and `voice-ring-sound`.
  - `search/settings_index.rs` holds the anchors (`anchor(id, label_key, keywords)`); Voice & audio has
    `voice-test` and `voice-call-sounds` today, and Task 21 adds the rest of design §5 plus its test
    `every_anchor_resolves_and_none_is_a_value`. Appearance already owns the keyword "theme".
  - Strings for the redesign are `strings/settingsRedesign.ts`, flow doc 19.
- **Strings:**
  - Modules in `clients/desktop/strings/*.ts`, spread into `en.ts`, generate `dilla-desktop/src/strings.rs`
    (`node scripts/gen-gpui-strings.mjs`, `--check`).
  - Each flow doc's `## Copy` section pins keys byte for byte as `` `key='value'` `` (`strings.flowNN.test.ts`).
    **Flow 20 is connection stats** (`20-connection-stats.md`, prefix `voice.stats.`), so this feature is flow **21**.
  - `npm run check:copy` runs the `FORBIDDEN` list.
  - Style: sentence case, "Dilla" capitalised, typographic apostrophes, plain and short.
- **Env overrides:** debug-only overrides read `std::env::var("DILLA_…")` behind `cfg!(debug_assertions)` or the
  `automation` feature, e.g. `DILLA_TEST_PATTERN=1` in `voice/session.rs`.
- **Dates:** `jiff` 0.2.38 (with `tz-system`) is in `dilla-desktop` only. `format.rs` writes en-GB day-month forms
  ("Fri 30 Oct") from its private `EN` month table.
- **Seasonal effects** (`origin/feat/seasonal-effects`, Phase A in progress): `screens/effects/gate.rs` is a temporary
  winter rule (1 Dec – 6 Jan) with `EffectsGate::{Auto, On(date), Off}`, where `Auto` never uses the clock in test
  builds. It also touches `app.rs` (render) and `voice_settings/section.rs` (`ledge::begin` at the top of `render`).

## Rulings

**S1. WAV ships, converted to mono at import (ruling).**
- The cue path already decodes WAV with no decoder crate, and `decode_wav` wants mono.
- Taking the left channel of a file whose channels are identical is lossless, halves the size and keeps `decode_wav`
  and its test unchanged.
- OGG would need Vorbis on the play path (symphonia is present, but only for inline media) for a 1.4 MB saving.
- Conversion command:

  ```
  ffmpeg -i in.wav -af "pan=mono|c0=c0" -c:a pcm_s16le -ar 48000 -map_metadata -1 -fflags +bitexact out.wav
  ```

- The import runs once, on Linux, where the handover files are (plan Task 0). A test proves every committed file
  decodes.

**S2. Where the 44 files live (ruling).**
- `clients/desktop/assets/sounds/sets/<theme>/<cue>.wav`, keeping the handover's names:
  - themes: `default`, `new-year`, `valentines`, `april-fools`, `easter`, `valborg`, `midsommar`, `halloween`, `lucia`,
    `christmas`, `birthday`;
  - these slugs are file and record names only and are never shown. Two are Swedish (`valborg`, `midsommar`); their
    English names, used in every string, test and doc, are **Walpurgis Night** and **Midsummer** (Jonas). Lucia stays
    Lucia;
  - cues: `voice-join`, `voice-leave`, `screenshare-start`, `webcam-start`.
- The four replaced files (`join.wav`, `leave.wav`, `share-on.wav`, `camera-on.wav`) are deleted.
- `share-off.wav` and `camera-off.wav` stay where they are, untouched.
- Every file is embedded with `include_bytes!`, so a missing file fails the build, not a run.

**S3. Binary size (ruling).**
- Measured: the 44 mono WAVs are **2,101,926 bytes**. As shipped stereo they would be 4,201,916 bytes; the OGGs are
  639,766 bytes.
- The four deleted files are 124,976 bytes.
- Net growth is about **+1.98 MB**, about 1 % of the release binary.

**S4. Who hears a cue is unchanged (ruling).**
- `cues.rs`, `ring/effects.rs` and the `sounds::play(kind, cx)` signature do not change. Only the bytes it queues do.
- `play` resolves the set **at the moment of the call** on the UI thread (`voice_settings::seasonal::current_set(cx)`)
  and sends `Cmd::Play(kind, set)` to the player.
- `Mixer::play(kind)`, `Player::play(kind)` and `cue_samples(kind)` keep their signatures and play the default set, so
  `tests/voice_settings.rs` needs no edit. The set-aware calls are new: `Mixer::play_in(kind, set)`,
  `Player::play_in(kind, set)` and `cue_samples_in(kind, set)`.
- The embedded and decoded tables are slices indexed by a sounds slot. A `match` maps each `Theme` to its slot; a theme
  without sounds (`has_sounds() == false`, effects' later `Winter`) plays `default`.
- An app left open over midnight switches with no timer.
- `ShareOff` and `CameraOff` ignore the set and play today's files.
- The existing `cues.rs`, `tests/voice.rs` and `tests/call_sounds.rs` cue tests must pass unedited.

**S5. Missing-asset fallback (ruling).**
- Cues decode once per (set, cue) into a static `OnceLock` table, as today.
- A seasonal cue that does not decode plays the same cue from `default`. The pure `fallback(decoded, default) ->
  Vec<i16>` picks the samples; the log line sits in `cue_samples_in`, inside `get_or_init`, so it is written once per
  (set, cue): `dilla: a seasonal sound cannot be read ({why}); the default plays`. `{why}` is
  `decode_wav`'s static reason, never a theme, name or path.
- `default` failing keeps today's behaviour (warn, silence). The asset test makes that unreachable.

**S6. The calendar is data, in a shared module (ruling).**
- It lives in **`clients/desktop/dilla-desktop/src/seasonal/`**, an app-wide module beside `motion.rs`, not under a
  screen, because seasonal effects reads it too. This feature creates and owns it:
  - `calendar.rs`: pure; the table, Easter, Midsummer Eve, `theme_for`, `window_of`, and runs;
  - `switch.rs`: pure; the one-holiday switch rule;
  - `announce.rs`: pure; whether a toast is due, and the announced list;
  - `mod.rs`: the date seam (S13).
- Sound-specific glue (prefs, the current set, the row, the toast) lives in `screens/voice_settings/seasonal.rs`.
- One table holds the ten themes. Each entry is `Theme`, `Rule` and `Tier`:
  - `Rule::Fixed { month, day, days }`, where `new-year` is 31 Dec for 2 days;
  - `Rule::Easter { from: -2, to: 1 }`;
  - `Rule::MidsummerEve` (the Friday on 19–25 June, plus the Saturday after), for `Theme::Midsummer`;
  - `birthday` is `Fixed` 23 Sep for 1 day.
- Tiers, highest first: Birthday, then SingleDay, then MultiDay. The enum's declaration order is the priority, so a
  lower tier can be appended later without touching the others. Two themes of one tier on one day go by table order
  (none collide today).
- `Theme::has_sounds()` is true for all ten today. The set, the switch and the toast go through it, so effects Phase B
  adds `Winter` (a `Season` tier below MultiDay, `has_sounds() == false`) as one table row and one enum variant, with
  no change to any function (S15).
- `theme_for(Date) -> Option<Theme>` is pure and never reads the clock. `None` means `default`.
- Easter uses the handover's anonymous Gregorian algorithm.
- A theme's **window** is its own rule's span, whatever wins a day by priority.
  - Example: Easter 2029 is 30 Mar to 2 Apr, even though 1 Apr resolves to April Fools'.
- A **run** is a maximal stretch of days on which a predicate holds. `run_containing` and `next_run_after` take that
  predicate (`active: impl Fn(Date) -> bool`); sounds passes `|d| theme_for(d).is_some()`. Effects can pass its own
  (with or without winter) without a second implementation.

**S7. Where the state is kept (ruling).**
- The state goes in the **device's** `desktop.json`, beside the overlay switch, under a new `sounds.*` prefix.
- It is read and written through a new `dilla_client::prefs::SeasonalPrefs`:
  - `sounds.seasonalOffThrough`: `"YYYY-MM-DD"`, or absent;
  - `sounds.seasonalAnnounced`: a JSON array of `"<slug>:<window start>"`, for example `["christmas:2027-12-24"]`.
- Why the device's file:
  - The player, the theme and the toast are app-wide, not per account.
  - One switch and one toast must serve every instance window.
  - Like the overlay, it does not sync. A one-holiday choice need not follow you.
- Why a list and not one "last announced" value:
  - The handover's own 2029 case needs it. With one value, Easter resuming on 2 Apr would not match
    `april-fools:2029-04-01` and would toast again.
  - Entries whose window has ended are dropped at each write, so the list holds at most two entries.
- An in-memory `Local` (a `Global`) always mirrors both values for the session:
  - every switch change and every shown toast is written to `Local` first, then to the device file;
  - if the device-file write of the **switch** fails, `Local`'s switch value reverts to what it was, so the switch,
    the row and the cues agree with the file ("Try again" resends). The announced list is **not** reverted: the toast
    was shown, and the session must not repeat it;
  - `due` reads the persisted list **and** `Local`'s, so a refused write still gives one toast per window per session,
    not one every 5 s;
  - without a device file (a fixture window with no root), `Local` is all there is;
  - **while the `DILLA_SEASONAL_DATE` audition is set** (a debug build, read from the env), both values live in
    `Local` only, so auditioning a date never writes fake-date state to the person's `desktop.json`. A `DateOverride`
    set by a test (under `test-hooks`) is a date seam only and persists normally, to the test's own temp data root.
    `DateOverride { date, from_env }` keeps the two apart; only `from_env` skips persistence.
- Values that cannot be right are ignored, so a stale audition or a clock change cannot stick:
  - `is_on` treats an `off_through` more than 400 days after today as absent;
  - `record` drops entries whose window starts after today, as well as those that ended.
- `OWNERSHIP.md` § Preferences gains the row `` `sounds.*` | seasonal sounds ``. Effects takes `effects.*`.

**S8. The switch (ruling).**
- It is **on** when `off_through` is absent, before today, or more than 400 days ahead (S7).
- Switching it off sets `off_through` to the last day of the run containing today, or else of the next run. The next
  run is found by scanning forward at most 400 days; the birthday guarantees one every year.
- Switching it on clears `off_through`.
- While it is off, all four cues play `default`.
- It is a row of the redesign's grammar in Voice & audio › **Sounds**, after "Ring for calls":
  - `SettingsRow::new("voice-seasonal-sounds", t("seasonal.row.label"))` with `.hint(..)` and
    `.status(status("voice-seasonal-sounds"))`, **no icon**, wrapped in `RevealTarget::row` like "Call sounds" so a
    search result opens and rings it;
  - the control is `Toggle::new("voice-seasonal-sounds-switch", ..).fit(Fit::Row)` in
    `tracked_box("voice-seasonal-sounds-box", ..)`;
  - it reports `RowChange::Seasonal(bool)` through `change_row`, like the other Sounds rows: "Saved", or the switch
    goes back, the error replaces the hint and "Try again" sends the same change again;
  - `ROWS` gains the id (17 entries);
  - its write honours the section's existing `refuse_writes` test seam, as the other rows do. `turn_off` from the toast
    has no section, so it honours a `test-hooks` global `seasonal::RefuseWrites` that the Seasonal arm also reads.
- The hint names when it comes back (handover: "for example 'Seasonal sounds: off until 27 Dec'"): see S11.
- A search anchor `voice-seasonal-sounds` with the keywords `holiday`, `seasonal`, `christmas`, `easter`, `halloween`
  and `sound`. Not `theme`: Appearance owns that word.

**S9. Active, and when the toast is considered (ruling).**
- "Active" reuses the app's presence definition: the window is the active window, **and** the person is here by
  `should_report(idle, false, window_input_ago)`. The `in_call` argument is `false` on purpose: `should_report` is true
  for anyone in a call, so the poll would toast a person who is idle in a call over midnight.
- The check (`voice_settings::seasonal::on_active(window, call_sounds_on, cx)`) runs at these moments, and only in a
  window that shows a running instance:
  - **Window activation**: gaining focus is input, so no OS probe is needed.
  - **The window's client starts running while the window is active** (where `AppView` sets `instance`): at launch
    the window is often active before sign-in ends, when there is no instance to check. Whether
    `observe_window_activation` fires for the first activation at open is verified by a test; this hook covers it
    either way.
  - **Input in the active window**, on `note_activity`'s existing 5 s throttle.
  - **Each 30 s presence poll whose `should_report` is true** while this window is the active one. This is the return
    from idle, and it is also how a person who is active across midnight sees the toast. `AppView` keeps its
    `WindowId` from `new` and compares it with `cx.active_window()`, because `report_presence` has no window.
  - Nothing runs from a timer of its own.
- `announce::due(today, announced)` knows only the calendar: a theme resolves on the active date (S13), and
  `"<slug>:<window start>"` is not in the persisted or session list. It reads no switch.
- `on_active` then builds `Parts { sounds: switch_on && call_sounds_on && theme.has_sounds(), effects: false }`, and
  `notice_key(&a, parts)` picks the text. When it returns `None` (sounds off, "Call sounds" off), nothing shows and
  nothing is recorded, so nobody hears of sounds they never get. Effects Phase B fills `effects` (S15).
- The window is recorded **when the toast is shown**, never before.
- A missed window is never toasted later. Once the theme no longer resolves, nothing is due.
- One app-wide record covers every window, so a second instance window never repeats the toast.

**S10. The toast: the existing component, extended (ruling).**
- The handover asks for the existing toast with a "Turn off" action, and the existing toast has no action. Extend
  `toast.rs`; add no new component:
  - `ToastKind::Info` (icon `Sparkles` in `color::FG_2`, no new colour);
  - an optional `ToastAction { id, label, on_press }` drawn as a ghost `Button` after the text;
  - `show_toast_with_action_in(Some(window), text, kind, action, cx)`; `tests/toasts.rs` learns the name.
- An actioned toast stays **8 s** (`ACTION_TOAST_MS`), and longer while the pointer is over it or its button has focus.
  `freeze` stops it like any toast.
  - Reason: 2.4 s is too short to reach a button.
  - The settings row remains the full keyboard path, so the toast is a shortcut, not the only way.
- It never takes focus. The button is a named, Tab-reachable `Role::Button` inside the polite status, so a screen
  reader hears the sentence once.
- The toast is silent: it plays no sound.
- **Turn off** does what the switch does. It replaces the toast with "{theme} sounds are off until {date}." (Success),
  the wording of effects spec §13.10 so Phase B only adds "and effects". If the write fails, an Error toast says so and
  points to Voice & audio.
- Plain text toasts (`Success`, `Error`) and `parity_app_toast` are unchanged.

**S11. Copy: new keys, exact English (ruling).**
- The keys go in a new string module `clients/desktop/strings/seasonal.ts`, pinned by a new flow doc
  `docs/design/flows/21-seasonal-sounds.md` and its `strings.flow21.test.ts`.
- `{date}` is en-GB day and short month ("26 Dec", from a new `format::day_month`).
- Dates:
  - the toast's "on until" date is the theme window's **last day**;
  - "off until" and "On again from" are the **day after** `off_through`, the first day back.

| key | English |
|---|---|
| `seasonal.row.label` | `Seasonal sounds` |
| `seasonal.row.hint` | `Holiday versions of the call sounds on a few days a year. Turning them off lasts one holiday.` |
| `seasonal.row.hintOffNow` | `Off for this holiday. On again from {date}.` |
| `seasonal.row.hintOffNext` | `Off for the next holiday. On again from {date}.` |
| `seasonal.toast.until` | `{theme} sounds are on until {date}.` |
| `seasonal.toast.today` | `{theme} sounds are on today.` |
| `seasonal.toast.turnOff` | `Turn off` |
| `seasonal.toast.turnedOff` | `{theme} sounds are off until {date}.` |
| `seasonal.toast.turnOffFailed` | `Seasonal sounds could not be turned off. Try again in Voice & audio.` |
| `seasonal.theme.newYear` | `New Year` |
| `seasonal.theme.valentines` | `Valentine’s Day` |
| `seasonal.theme.aprilFools` | `April Fools’` |
| `seasonal.theme.easter` | `Easter` |
| `seasonal.theme.walpurgisNight` | `Walpurgis Night` |
| `seasonal.theme.midsummer` | `Midsummer` |
| `seasonal.theme.halloween` | `Halloween` |
| `seasonal.theme.lucia` | `Lucia` |
| `seasonal.theme.christmas` | `Christmas` |
| `seasonal.theme.birthday` | `Dilla’s birthday` |

- A single-day window (Valentine’s Day, April Fools’, Walpurgis Night, Halloween, Lucia, Dilla’s birthday) uses
  `toast.today`. Every other window uses `toast.until`.
- Examples:
  - "Christmas sounds are on until 26 Dec."
  - "April Fools’ sounds are on today."
  - "Christmas sounds are off until 27 Dec."
- There are no exclamation marks, and the copy never mentions encryption.
- The key prefix is `seasonal.*`; seasonal effects uses `effects.*` (flow 22).

**S12. Logging (ruling).** Only S5's fallback line (and the About music's A6 line) is logged. Nothing is logged for a theme, a toast, the switch or the
date override.

**S13. The date seam and the debug override (ruling).**
- `DILLA_SEASONAL_DATE=YYYY-MM-DD` replaces "today" for the resolver, the switch and the toast.
- It is honoured only in a debug build without `test-hooks` (`cfg!(debug_assertions) && !cfg!(feature =
  "test-hooks")`); release builds ignore it, and under `test-hooks` (so `automation` too) `install` reads no env var.
- It is read once into a `Global` (`DateOverride`) by `seasonal::install`, called from `lib.rs::install` (once per
  app) with `from_env: true`. Tests set that `Global` directly (`from_env: false`); persistence follows S7.
- Real "today" is `jiff::Zoned::now().date()`, the local zone.
- **Tests never go seasonal by the real clock.** `seasonal::active_date(cx)` is the override; else `None` under
  `cfg!(any(test, feature = "test-hooks"))`; else today. The current set and the toast resolve on `active_date`, so a
  CI run on 24 Dec plays the default set and shows no toast in any golden. This mirrors effects' `EffectsGate::Auto`.
- `seasonal::date_override(cx)` and `seasonal::active_date(cx)` are public for seasonal effects (S15).

**S14. Share-off and camera-off (ruling).** Their files, their `SoundKind` arms and their test bounds (0.25–0.45 s)
are unchanged.

**S15. Shared with seasonal effects (ruling, per effects spec §13.3, 9, 10, 11).**
- **Decided by Jonas (§13):** one shared toast per holiday (3); `winter`, 1 Dec – 6 Jan, in the shared calendar, so the
  sounds' runs stretch through winter and switching sounds off on 24 Dec lasts until 6 Jan (9); turn-off lines read
  "{holiday} sounds and effects are off until {date}." and the like (10); under reduced motion the shared toast names
  sounds only (11). This replaces the "two notices" line of this morning.
- **Separate still:** two switches (rows `voice-seasonal-sounds` and `voice-seasonal-effects`, side by side), pref
  prefixes `sounds.*` / `effects.*`, string prefixes `seasonal.*` (flow 21) / `effects.*` (flow 22).
- **Order:** seasonal sounds is built first, right after the redesign merges, **without** any Phase B part: no `Winter`
  row, no effects text, the handover's test vectors as written. Effects Phase A is independent; whichever lands second
  rebases (`app.rs`'s three hooks, the head of `VoiceSection::render`). Phase B starts once sounds is on `main`.
- **Ownership:** this feature owns `dilla-desktop/src/seasonal/` and the toast extension (S10). Effects consumes
  `seasonal::{active_date, date_override, DateOverride}`, `switch::off_through_for(today, active)` with its own
  predicate, and the toast extension; nothing in `toast.rs` names either feature.
- **Built so Phase B adds, not rewrites:**
  - the calendar: `Winter` is one row plus one `Tier` (S6); `has_sounds()` keeps it out of the sound sets;
  - the switch: the sounds' predicate is `calendar::has_theme`, so winter joins the sounds' runs as data; Phase B then
    updates the December vectors (off on 2027-11-10 or 2027-12-24 lasts through 2028-01-06) as §13.9 says;
  - the toast: `due(today, announced)` reads no switch (S9); the text comes from one pure
    `announce::notice_key(&Announcement, Parts) -> Option<&'static str>`,
    with `Parts { sounds: bool, effects: bool }`; this build always passes `effects: false` and has only the sounds
    arms. Phase B adds the "and effects", effects-only and winter arms (flow 21), the once-per-winter id and the
    reduced-motion rule (`effects: false`), and passes the effects switch. `on_active`, the announced list and the
    hooks stay as they are;
  - the turn-off line already has §13.10's shape ("{theme} sounds are off until {date}.").

**S16. Built on a Mac, gated on Linux (ruling).**
- The tasks run on dilla-mbp. The asset import (Task 0), the golden re-bless and the docs screenshots run on Linux:
  - the handover files and `ffmpeg` are on the Linux machine;
  - parity goldens are Linux references (`parity/references/linux/native/`, TOLERANCES.md decision D-A: no macOS
    goldens); a Mac compares against them at the `[macos]` limits and cannot bless them;
  - `npm run docs:shots:desktop` copies frames from the Linux parity run.
- CI on Linux is the final gate for goldens; the macOS CI job checks the Mac limits.

## About theme music (A1–A8)

Requirements: the handover `/home/thim/.cache/dg/about-theme/HANDOVER-ABOUT-THEME.md` (binding) and Jonas's answers of
2026-12-18 (requirement 6). It shares the sounds `Player`, not the seasonal code.

**Recon.** You › About & updates is `screens/user_settings/about.rs` on wave3: a plain `view(ctx, window, cx)`
function, no entity of its own; it keeps keyed state with `window.use_keyed_state` (the Copy flag). The player only
plays one-shot cues and the ring. Dilla's own sounds have no master volume or mute: cues play as authored, "Call sounds"
(per instance) is their switch, and "Output volume" (`VoicePrefs::output_volume`, per instance) applies to call audio.
`symphonia` 0.5.5 with `ogg` and `vorbis` is already a `dilla-desktop` dependency (inline media).

**A1. OGG ships (ruling).** The handover lets us pick. The WAV is 7,188,524 bytes (3.6 MB as mono); the OGG is
854,679 bytes, and its decoder is already linked, so no dependency is added.
- `clients/desktop/assets/music/about-theme.ogg`, embedded with `include_bytes!`, decoded once with symphonia
  (`FormatOptions { enable_gapless: true }`) into 48 kHz mono `i16` (the left channel; both are identical).
- The decoded length must be exactly 1,797,120 samples, or the loop has a gap. A test pins it. If symphonia cannot
  give the exact length, ship the mono WAV instead (+3.6 MB) rather than trim by hand; say so in the task report.
- No MP3 (handover).

**A2. Looping with a stop handle (ruling).**
- `Mixer` gains one loop slot: `start_loop(samples: Arc<[i16]>, gain: f32) -> u64` and `stop_loop(id)`. The loop reads
  `samples[i % len]`, so the last sample is followed by the first with no gap and no crossfade. A stop fades linearly
  to silence over 200 ms (9,600 samples), then frees the slot. A new start replaces the slot at once, cutting any
  fading tail, so only one copy ever plays.
- `Player` sends `Cmd::StartLoop` / `Cmd::StopLoop`. The speaker stays open while a loop runs.
- `about_theme::Playing` is the handle; `Drop` sends `StopLoop`. It lives in a keyed state entity of the About view
  (`window.use_keyed_state("about-theme", ..)`), so it is dropped when the section stops drawing: navigating away,
  closing Settings, closing the window. On quit the process ends; a fade cut by the exit is accepted.
- Each open starts from sample 0.

**A3. Level (ruling).** Gain is `0.5 × output_volume / 100` of the window's instance, read when it starts. Cues keep
their authored level (S4).

**A4. When it is silent (ruling; Jonas: no mute button of its own).**
- "Muted" is the window's instance "Call sounds" switch off (`notify::Settings::voice_sounds_on`), the one app-wide
  switch for Dilla's own sounds. No running instance (a fixture window): local prefs, as the section reads them.
- ~~Any running instance in a call (`CallPhase` other than `Idle`) at open: it does not start. A call starting while it
  plays (any running instance leaves `Idle`): it stops, with the fade, and does not restart while About stays open.~~
  Replaced 2026-12-19 (Jonas): the theme is no longer silent in a call.
- **In a call (2026-12-19, Jonas).** Any running instance in a call (`CallPhase` other than `Idle`): the loop plays at
  `IN_CALL_GAIN_FACTOR = 0.4` times its normal gain (about -8 dB: faint on speakers, audible on a headset). A call
  active when About opens starts at that level. A call starting while it plays does not stop it: the gain ramps down
  over 300 ms (`sounds::set_loop_gain`, a live gain on the loop slot, so the tune never restarts), and back up over
  300 ms when the call ends. "Call sounds" off is still silent, in a call or not.
- Calls on instances started after About opened are not watched (as before, review M1): they do not lower it.
- **Echo-cancelled in a call (2026-12-20, follow-up to PR #285).** The sounds player has its own output stream and
  its own echo canceller, so the call's microphone could pick the tune up from the speakers and send it. While a call
  runs, the tune plays in the call's own speaker mix instead (the `PlayoutSink` that is the call's echo-cancellation
  render reference), as the soundboard's clips do. The loop is a `sounds::SharedLoop`: one position, gain ramp and
  fade, read under a lock by whichever side plays it. The app's player publishes it (`sounds::current_loop`, a watch);
  the call's loop offers it to its `SoundFeeder`, which claims it at the next sample and keeps 100 ms of it queued
  ahead of the call's speaker as the source `about-theme` (no gain group: its gain is the loop's own). The player then
  plays none of it, and the call's mix first waits out what the player's own stream still has queued (the player
  reports it after each frame, capped at 200 ms), so the two streams never overlap and the call starts at the sample
  after the player's last. The theme's slot is outside the soundboard's share (it takes one of the voices' reserve), so
  the two never starve each other. When the call ends the feeder gives it back at the first sample the call's speaker
  has not played, by what the mix actually consumed (`PlayoutSink::queued`, a read-only count added to dilla-media's
  playout for this; the publish path is untouched), not by the wall clock. Position, gain, ramp and fade go back to
  that sample together (a mark per take), so a leave mid-ramp keeps the level and a leave mid-fade finishes the fade on
  the player without a click; a gain change or stop asked for since is kept. The tune never restarts, never plays
  twice and never skips. About reopened in a call reaches the call's mix within
  one 10 ms tick. While a call is up the tune never plays outside the call's mix: with every slot of the mix taken
  the player holds it silent (its position, fade and ramp go on; logged once per stall, `about theme: call mix full,
  held silent`), and the feeder claims it at that position when a slot frees. A new start (About reopened) ends the old
  loop wherever it plays. "Call sounds" off starts nothing, so neither speaker plays it. Deafen silences the call's
  mix, and the tune with it. This is local playout only: the call's speaker mix is never published (only the
  microphone's capture is), so the tune reaches the call only acoustically, where the echo canceller removes it.

**A5. Not seasonal (ruling).** No set, no date; the same theme all year.

**A6. A load failure (ruling).** The view opens silently and logs once, with no name or path:
`dilla: the About music cannot be read ({why}); About stays silent`. This is the one log line besides S5's.

**A7. Strings and docs (ruling).** No new string. `docs/user/getting-started.md`'s About & updates paragraph gains one
sentence: a short tune plays while About is open, quieter in a call, silent with Call sounds off (2026-12-19; it was
"silent in a call"). A second sentence (2026-12-20): in a call it plays with the call's sound, so the echo
cancellation keeps the microphone from sending it.

- "Decoded once" is pinned by a `test-hooks` decode counter.
- A call that ends while About stays open ramps the theme back to full gain (2026-12-19; it did not restart it before).

**A8. Hand checks for Jonas** (the handover's list, on the release build):
1. Open About and listen through the loop point at 37 s: no click, gap or stutter.
2. Close About mid-note: a short fade, not a hard cut.
3. Open, close and reopen quickly several times: only one copy plays, and it restarts from the beginning.
4. Turn "Call sounds" off, open About: silence.
5. Join a voice call, open About: the tune plays at the lower in-call level. Start a call while it plays: it keeps
   going from the same place (no restart, no second copy) and ramps down over 300 ms. Leave the call: it goes on from
   the same place and ramps back up.
6. In a call on speakers (not a headset), with About open: the others do not hear the tune through your microphone
   (the echo cancellation removes it).
7. Deafen in a call with About open: the tune is silent with the rest of the call's sound. Undeafen: it plays again,
   from where it would be by then.

## Testing (the vectors)

Every handover vector is a named unit test.

**Calendar** (`seasonal/calendar.rs`):
- Easter Sunday, Good Friday and Easter Monday for 2027–2030, and Midsummer Eve for 2027–2030, as tabled.
- 2029-04-01 resolves to April Fools'; 2029-03-31 and 2029-04-02 to Easter.
- 2027-12-31 and 2028-01-01 resolve to New Year; 2028-01-02 to default.
- 2027-06-25 and 2027-06-26 resolve to Midsummer; 2027-06-24 to default.
- 2027-04-30 resolves to Walpurgis Night.
- 2027-12-13 resolves to Lucia; 2027-12-23 to default; 2027-12-24 to Christmas.
- **2027-09-23 resolves to birthday.**
- Tier order: birthday beats a single-day theme, which beats a multi-day one. This is tested on the pure `pick`
  over a synthetic overlap, because no real date makes the birthday collide.

**Calendar, year end:** `run_containing(2028-01-01)` is 2027-12-31 to 2028-01-01.

**Switch** (`seasonal/switch.rs`):
- `set_for(d, None)` gives the handover's default vectors (2027-12-23, 2028-01-02, 2027-06-24 play default).
- Off on 2027-12-31 or on 2027-12-28 is off through 2028-01-01, on again 2028-01-02.
- An `off_through` 401 days ahead reads as on.
- Off on 2027-12-24 is off through 12-26 and on from 12-27, and 2027-12-31 plays the New Year set.
- Off on 2027-11-10 is off through 2027-12-13, and on from 12-14.
- Off on 2029-03-30 is off through 2029-04-02.

**Toast** (`seasonal/announce.rs`, then glue tests in `tests/seasonal.rs`):
- Two launches on 2027-12-24 toast once.
- Idle from 2027-12-23 over midnight: no toast at 00:00. Activity at 09:00 on 12-24 shows it.
- Idle for all of 2027-12-13: no Lucia toast, then or on 12-14.
- 2029: Easter toasts on 03-30 and April Fools' on 04-01. Nothing toasts on 04-02.
- New Year recorded on 2027-12-31: nothing is due on 2028-01-01, and recording on 2028-01-01 keeps
  `new-year:2027-12-31`. An entry starting after today is dropped.
- In a call, idle over midnight: no toast from the poll (`in_a_call_idle_over_midnight_shows_no_toast`).
- Refused writes (`refuse_writes`): still one toast per window per session; a refused switch write reverts the switch.
- With the env audition set, `desktop.json` is never written; with a test `DateOverride` it is.
- Switched off in advance: nothing toasts.
- "Call sounds" off: nothing toasts, and nothing is recorded.
- No override in a test build: the default set plays and nothing toasts, whatever the real date.

**Assets:**
- All 44 files decode as mono, 16-bit, 48 kHz.
- Each lasts 0.25–0.85 s, peaks in [0.15, 0.5), and is not silent.
- Join differs from leave in every set.
- Bad bytes fall back to `default`.
