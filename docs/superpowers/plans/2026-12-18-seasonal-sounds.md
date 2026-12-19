# Seasonal sounds and the About theme: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to carry out this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- A new default set for four call sounds: join, leave, share start and camera on.
- Ten holiday sets, picked by the local date at the moment a cue plays.
- A "Seasonal sounds" switch in Voice & audio › Sounds that turns off for one holiday and then back on by itself.
- One silent toast per holiday window, shown only to someone who is actually at Dilla, with **Turn off**.
- A short looping tune while You › About & updates is open (the About theme), in this same release.
- Who hears a cue, and when, does not change.

**Architecture:**
- **New shared module `clients/desktop/dilla-desktop/src/seasonal/`** (owned here; seasonal effects Phase B joins it):
  - `calendar.rs`: pure; the theme table, Easter, Midsummer Eve, `theme_for`, windows and runs;
  - `switch.rs`: pure; on or off, and the off-through date;
  - `announce.rs`: pure; whether a window is due, the announced list, and `notice_key`, the one place toast text is
    chosen;
  - `mod.rs`: the date seam: the debug override, today, and the active date that test builds keep at `None`.
- **New `screens/voice_settings/seasonal.rs`:** the sounds' glue: `Local` (the session mirror), the device prefs,
  `current_set`, `turn_off`/`turn_on`, the row hint and `on_active`.
- **`screens/voice_settings/sounds.rs`:** the (slot, cue) sample tables with fallback to `default`; `play_in`;
  one loop slot with a fade (the About theme).
- **New `screens/user_settings/about_theme.rs`:** decode once, the `Playing` handle (stop on drop), the silence rules.
- **`dilla-client/src/prefs.rs`:** `SeasonalPrefs`, two keys in the device's `desktop.json`.
- **`dilla-desktop-ui/src/components/toast.rs`:** gains `ToastKind::Info` and an optional action.
- **`screens/voice_settings/section.rs`:** one row in the redesigned Sounds group; **`search/settings_index.rs`:** its
  anchor.
- **`app.rs`:** calls `on_active` from window activation, client start, window input and the presence poll.
- **Strings:** a new `strings/seasonal.ts`, pinned by flow doc **21** (20 is connection stats). The About theme adds
  none.

**Tech Stack:**
- Rust 2024: GPUI (gpui-pre 0.3.12) and the crates `dilla-desktop`, `dilla-desktop-ui` and `dilla-client`;
- `jiff::civil::Date` (0.2.38); `symphonia` 0.5.5 (already a dependency, `ogg` + `vorbis`) for the About theme;
- the `automation` test feature (it implies `test-hooks`);
- TypeScript string modules tested with `node --test`;
- parity goldens (`clients/desktop/parity`, Linux references only);
- `ffmpeg` (import only, on Linux).

**Spec:** `docs/superpowers/specs/2026-12-18-seasonal-sounds-design.md` (committed in Task 0 from
`.superpowers/seasonal-sounds/`). Its rulings S1–S16 and A1–A8 are binding. Behind it: the handovers
`/home/thim/.cache/dg/seasonal-sounds/HANDOVER.md` and `/home/thim/.cache/dg/about-theme/HANDOVER-ABOUT-THEME.md`,
Jonas's answers of 2026-12-18, and effects spec §13.3, 9, 10, 11 for the sharing with seasonal effects (S15). Nothing is
open for Jonas.

**Prerequisites and release:**
- Start only after the settings redesign (wave3 and Tasks 21–23) has merged to `main`. Task 21 has merged when
  `grep -rln every_anchor_resolves_and_none_is_a_value clients/desktop/dilla-desktop/tests` finds a file.
- Branch `feat/seasonal-sounds` from `origin/main`.
- Client only, with no wire change. No version bump, tag or publish in this plan (Jonas: hold releases until go). The
  PR waits until the previous desktop release is published.
- Seasonal effects (`docs/superpowers/plans/2026-12-18-seasonal-effects.md` on `feat/seasonal-effects`):
  - Phase A is independent. If it merges first, rebase: the overlaps are `app.rs` (put the `seasonal_check` calls
    beside its `effects::wake` calls) and the head of `VoiceSection::render` (its `ledge::begin`).
  - Phase B starts after this plan merges. It adds `Winter`, the effects switch and the shared-toast texts as data and
    match arms on what Tasks 2, 3, 4 and 7 build (S15).
  - **Build no Phase B part here:** no `Winter`, no effects strings, no effects switch.

**Machines (spec S16):**
- **dilla-mbp** builds Tasks 1–7 and the docs text of Task 8 (GitHub branch handoff).
- **Linux** (Jonas's workstation, this repo) does three steps a Mac cannot:
  - Task 0: the asset import (the handover files and `ffmpeg` are there);
  - Task 5 Step 5: re-blessing the Linux parity goldens;
  - Task 8 Step 3: the docs screenshot.
- A Linux step pulls the branch, does only that step, commits and pushes; the Mac pulls before its next task.

---

## Global Constraints

Every task follows these. A task's own text never relaxes them.

**Behaviour (handovers, binding)**
- `cues.rs`, `ring/effects.rs` and the `sounds::play(kind, cx)` signature are unchanged.
  - The `cues.rs` unit tests, the `tests/voice.rs` cue tests, `tests/call_sounds.rs` and `tests/voice_settings.rs` pass
    **unedited** (`Mixer::play(kind)`, `Player::play(kind)` and `cue_samples(kind)` keep their signatures).
- `ShareOff` and `CameraOff` keep `assets/sounds/share-off.wav` and `camera-off.wav` and their code paths.
- The ring and the soundboard are untouched.
- Dates are the **local** date. Windows are inclusive. The windows stay exactly as the handover writes them.
- The birthday is 23 Sep, single day, at the highest tier.
- Overlap priority, highest first: Dilla’s birthday, then the single-day themes, then the multi-day themes, then
  default. Ties within a tier go by table order.
- English names: `valborg` is **Walpurgis Night** and `midsommar` is **Midsummer** in every string, identifier, test and
  doc line; Lucia stays Lucia. Only the asset slugs keep the Swedish names, and they are never shown.
- The calendar is one data table. There are no scattered date conditionals. `theme_for` never reads the clock.
- The set is resolved at each play, never cached across days. No midnight timer exists anywhere.
- A toast is shown only to an active person, by `should_report(idle, false, window_input_ago)` (never the in-call
  shortcut). A window is recorded when its toast is shown, in `Local` first. Missed windows are dropped. The toast is
  silent.
- **Test builds never go seasonal by the real clock** (S13): without an override, `active_date` is `None` under
  `cfg!(any(test, feature = "test-hooks"))`; under `test-hooks` `install` reads no env var.
- **The env audition never writes the device file** (S7): while `DILLA_SEASONAL_DATE` is in force (`from_env`), the
  switch and the announced list live in `Local` only. A test's `DateOverride` persists normally to its temp root.
- **A refused switch write reverts the switch in `Local`**; the announced list is never reverted (S7).
- The About theme: decoded once, a sample-accurate loop, a 200 ms fade on stop, one copy at most, from the start on
  every open, silent when "Call sounds" is off or a call is running, stopped when a call starts, not seasonal.
- Logging: only S5's fallback line and A6's About line, with no theme, name or path.

**The redesign's rules (keep them)**
- Rows follow the one row grammar: label, hint, control; **no row icon** (design README §1.3).
- A choice saves at once through `change_row` → `notify::follow`: "Saved", or the control goes back, the error
  replaces the hint, and "Try again" resends.
- Every row a search finds is wrapped in `RevealTarget::row(<id>, ..)`, and its anchor id equals the row id.

**Rules the code already enforces (keep them green)**
- No `px(<digit>)` literal under `dilla-desktop/src/screens/` (`no_window_coordinates_in_screens`).
- Generated `strings.rs`, `tokens.rs` and `icon_names.rs` are never hand-edited.
- Every visible or spoken string goes through `t()` or `tf()`.
- After a string change, run `node scripts/gen-gpui-strings.mjs` (then with `--check`),
  `node --test clients/desktop/strings/*.test.ts` and `npm run check:copy`.
- Copy: sentence case, "Dilla" capitalised, typographic apostrophes (’), no "...", no exclamation marks, no
  `FORBIDDEN` word.
- Toasts name their window: `show_toast_in(Some(w), ..)` or the new `show_toast_with_action_in(Some(w), ..)`
  (`tests/toasts.rs`).
- Pref keys never contain the words `key`, `token` or `secret`.
- Every new control is reachable by Tab, has a name, and keeps `Tree::lint` clean (`tests/a11y.rs`).

**Build, test and git (house rules)**
- `<dg>` is `/home/thim/.cache/dg` on Linux and `$HOME/.cache/dg` on dilla-mbp (`mkdir -p "$HOME/.cache/dg"` once).
- Cargo:
  - always `CARGO_BUILD_JOBS=2 TMPDIR=<dg> npm run cargo -- <args> --locked`, written below as `npm run cargo -- …`;
    `scripts/cargo.mjs` is plain Node and runs on macOS;
  - one cargo command at a time, never `cargo clean`; check `df -h` before a build;
  - after each task, run `npm run target:cap`; on Linux also `bash /home/thim/.cache/dg/prune-dg.sh` (not on
    dilla-mbp).
- Test commands (the same on both machines):
  - lib: `npm run cargo -- test -p dilla-desktop --lib --locked <filter>`;
  - app: `npm run cargo -- test -p dilla-desktop --features automation --test <file> --locked [<filter>]`;
  - UI crate: `npm run cargo -- test -p dilla-desktop-ui --lib --locked toast`;
  - client: `npm run cargo -- test -p dilla-client --lib --locked <filter>`;
  - strings: `node --test clients/desktop/strings/*.test.ts`.
- Parity goldens are **Linux** references. On the Mac, run a parity test only to check that nothing *new* fails
  against `origin/main` on the same machine. Bless only on Linux, with `DILLA_PARITY_BLESS=1`. CI on Linux is the final
  gate; the macOS CI job checks the `[macos]` limits.
- Git:
  - stage with `git add <paths>`; commit with `git commit -s --only <paths> -F <dg>/seasonal-taskN.msg`;
  - the message ends with:

    ```
    Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
    Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG
    ```

  - never `&&` chains, `git add -A`, `git stash` or `--no-verify`.
- Before a push: `npm run cargo -- fmt --all -- --check`,
  `npm run cargo -- clippy -p dilla-desktop -p dilla-desktop-ui -p dilla-client --locked -- -D warnings`, and the task's
  tests. `npm run ci:local:changed` runs its desktop jobs on Linux only, so run it on Linux before the PR. The full
  suite runs on GitHub. Act on the first failing CI job.

---

## Review Focus

Reviewers check these first. Each has a named test.

1. **Trigger behaviour is unchanged.**
   - `git diff origin/main -- clients/desktop/dilla-desktop/src/screens/voice/cues.rs clients/desktop/dilla-desktop/src/screens/ring/`
     is empty; the cue tests, `tests/call_sounds.rs` and `tests/voice_settings.rs` are not edited.
   - `share_off_and_camera_off_ignore_the_set` (Task 3).
2. **The calendar vectors**, the year end included: `the_handover_vectors_resolve`, `easter_and_midsummer_dates`,
   `the_year_end_is_one_run` (Task 2).
3. **Off for one holiday.** `switching_off_lasts_one_run`, `new_year_is_one_run_across_the_year` (Task 2) and
   `the_switch_comes_back_on_by_itself` (Task 5).
4. **The toast reaches only an active person, once per window.**
   - `announce` unit tests (Task 2);
   - `tests/seasonal.rs`: `idle_over_midnight_toasts_on_return`, `in_a_call_idle_over_midnight_shows_no_toast`,
     `two_launches_toast_once`, `a_missed_window_is_never_toasted`,
     `easter_resuming_after_april_fools_does_not_toast`, `refused_writes_still_toast_once_per_session` (Task 7).
5. **Nothing fake persists.** `the_env_audition_never_writes_the_device_file` (Task 5),
   `a_failed_write_goes_back_with_try_again` (Task 5, the switch reverts in `Local`), `a_far_future_off_through_reads_on`
   and `record_drops_entries_that_start_later` (Task 2).
6. **A missing asset is never silence or a crash, and the log names nothing.** `a_bad_seasonal_file_plays_the_default`
   (Task 3), `a_bad_about_file_opens_silently` (Task 6); a review grep: the only new `log::` calls are S5's and A6's.
7. **No golden or test changes on a holiday.** `tests_never_go_seasonal_by_the_real_clock` (Task 3),
   `no_toast_without_an_override_in_a_test_build` (Task 7); `parity_app_toast` is unchanged.
8. **The About theme cannot outlive the view or play twice.** `the_loop_point_is_continuous`,
   `reopening_restarts_with_one_copy`, `leaving_about_by_any_route_stops_it` (Task 6).

## Parallelism map

- Task 0 (Linux) comes first.
- Tasks share one worktree and one `target/`, so **builds run one at a time** (house rule: one cargo command at a
  time). Parallel tasks may write code side by side, but a task runs its cargo steps only when no other task's build
  is running, and Tasks 1 and 4 commit before Task 3 or 5 runs its first build, so those builds see their files.
- Tasks 1 (strings), 2 (calendar, pure) and 4 (toast extension, UI crate) run in parallel: disjoint files.
- Task 3 (playback, date seam) follows Task 2.
- Task 4 also runs in parallel with Tasks 3 and 5.
- Task 5 (the setting) follows Tasks 1 and 3. Task 6 (About theme) follows Task 3 and runs in parallel with Task 5
  (disjoint files: Task 6 owns `sounds.rs`' loop slot and `user_settings/`; Task 5 owns `voice_settings/section.rs`,
  `voice_settings/seasonal.rs`, prefs and search).
- Task 7 (the seasonal toast and the hooks) follows Tasks 4 and 5.
- Task 8 (user docs) comes last.

---

### Task 0: The branch, the docs and the assets  [Linux, first]

**Files:**
- Create:
  - `docs/superpowers/specs/2026-12-18-seasonal-sounds-design.md` and
    `docs/superpowers/plans/2026-12-18-seasonal-sounds.md`, copied from `.superpowers/seasonal-sounds/`;
  - `clients/desktop/assets/sounds/sets/<theme>/<cue>.wav`, 11 × 4 files, converted to mono (S1);
  - `clients/desktop/assets/music/about-theme.ogg`, copied byte for byte (A1).
- Nothing is deleted yet: the four old files stay embedded until Task 3.

**Steps**

- [ ] **Step 1: branch.** `git fetch -q origin`, then `git switch -c feat/seasonal-sounds origin/main`. Check the
  redesign has merged (the Prerequisites grep).
- [ ] **Step 2: import.**
  - `mkdir -p clients/desktop/assets/sounds/sets/<theme>` for each theme of S2, and `mkdir -p clients/desktop/assets/music`.
  - For each `<theme>` and `<cue>`, run the S1 `ffmpeg` command with `-n` (never overwrite) from
    `/home/thim/.cache/dg/seasonal-sounds/<theme>/<cue>.wav` into `clients/desktop/assets/sounds/sets/<theme>/<cue>.wav`.
  - `cp -n /home/thim/.cache/dg/about-theme/music/about-theme.ogg clients/desktop/assets/music/about-theme.ogg`.
- [ ] **Step 3: check.**
  - `ls clients/desktop/assets/sounds/sets/*/*.wav | wc -l` is 44;
  - `du -cb clients/desktop/assets/sounds/sets/*/*.wav | tail -1` is about 2,101,926;
  - `ffprobe -v error -show_entries stream=channels,sample_rate,sample_fmt -of csv=p=0` gives `s16,48000,1` for each WAV;
  - the OGG is 854,679 bytes, `vorbis,48000,2,37.440000`; no seasonal OGG and no About WAV is copied.
- [ ] **Step 4: commit and push.**
  - `git add docs/superpowers/specs/2026-12-18-seasonal-sounds-design.md docs/superpowers/plans/2026-12-18-seasonal-sounds.md clients/desktop/assets/sounds/sets clients/desktop/assets/music`
  - `git commit -s --only <same paths> -F /home/thim/.cache/dg/seasonal-task0.msg`, subject "sounds: the seasonal
    sets (mono import), the About theme, spec and plan".
  - `git push -u origin feat/seasonal-sounds`.

---

### Task 1: Strings, flow doc 21 and `format::day_month`  [parallel with 2 and 4]

**Files:**
- Create: `clients/desktop/strings/seasonal.ts`; `clients/desktop/strings/strings.flow21.test.ts` (modelled on
  `strings.flow20.test.ts`); `docs/design/flows/21-seasonal-sounds.md`.
- Modify: `clients/desktop/strings/en.ts` (import and spread `seasonal`); `clients/desktop/dilla-desktop/src/strings.rs`
  (generated); `clients/desktop/dilla-desktop/src/format.rs` (`day_month`).

**Interfaces:**
- `seasonal.ts` exports `seasonal`, holding exactly the 19 keys and values of spec S11, byte for byte.
- The flow doc has a short "What happens" section (the switch, the toast, the windows table) and a `## Copy` section
  listing each key as `` `key='value'` ``.
- `pub fn day_month(date: jiff::civil::Date) -> String`: day, then the short month from the existing `EN` table
  (`26 Dec`, `1 Jan`, `2 Apr`); no leading zero, no year, whatever the locale.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `strings.flow21.test.ts`: every flow-21 copy key equals `en.ts`; no `seasonal.` key is missing from the flow;
    exactly 19 pairs; no value has a `FORBIDDEN` word, `...`, a straight apostrophe or `!`; every `{theme}` and
    `{date}` placeholder is spelt as in S11; `seasonal.theme.walpurgisNight` is `Walpurgis Night`,
    `seasonal.theme.midsummer` is `Midsummer`, `seasonal.theme.lucia` is `Lucia`, and no value contains `Valborg` or
    `Midsommar`.
  - `format.rs`, `day_month_is_en_gb_short`: 2027-12-26 → `26 Dec`, 2028-01-01 → `1 Jan`, 2029-04-02 → `2 Apr`.
- [ ] **Step 2: run** `node --test clients/desktop/strings/strings.flow21.test.ts` and
  `npm run cargo -- test -p dilla-desktop --lib --locked day_month`. Expected: FAIL.
- [ ] **Step 3: implement**, then `node scripts/gen-gpui-strings.mjs`.
- [ ] **Step 4: verify:** `node scripts/gen-gpui-strings.mjs --check`; `node --test clients/desktop/strings/*.test.ts`;
  `npm run check:copy`; the cargo test. Expected: PASS; flows 19 and 20 unchanged.
- [ ] **Step 5: commit** `clients/desktop/strings/seasonal.ts clients/desktop/strings/strings.flow21.test.ts clients/desktop/strings/en.ts clients/desktop/dilla-desktop/src/strings.rs clients/desktop/dilla-desktop/src/format.rs docs/design/flows/21-seasonal-sounds.md`
  (`git add`, then `git commit -s --only <same paths> -F <dg>/seasonal-task1.msg`), subject "strings: seasonal sounds
  (flow 21)".

---

### Task 2: The shared calendar, the switch rule and the announce rule (pure)  [parallel with 1 and 4]

**Files:**
- Create in `clients/desktop/dilla-desktop/src/seasonal/`: `mod.rs` (module declarations only for now), `calendar.rs`,
  `switch.rs`, `announce.rs`.
- Modify: `clients/desktop/dilla-desktop/src/lib.rs` (`pub mod seasonal;`).

**Interfaces:**

```rust
// seasonal/calendar.rs (no clock, no I/O, no gpui)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme { NewYear, Valentines, AprilFools, Easter, WalpurgisNight, Midsummer, Halloween, Lucia, Christmas, Birthday }
impl Theme {
    pub const ALL: [Theme; 10];
    pub fn slug(self) -> &'static str;          // "new-year", …, "valborg", "midsommar": asset folder and announced prefix
    pub fn name_key(self) -> &'static str;      // "seasonal.theme.newYear", …
    pub fn from_slug(s: &str) -> Option<Theme>;
    pub fn has_sounds(self) -> bool;           // true for all ten; effects' Winter (Phase B) will be false
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier { Birthday, SingleDay, MultiDay }   // declaration order = priority; appended to, never reordered
pub enum Rule { Fixed { month: i8, day: i8, days: i8 }, Easter { from: i8, to: i8 }, MidsummerEve }
pub struct Entry { pub theme: Theme, pub rule: Rule, pub tier: Tier }
pub const CALENDAR: [Entry; 10];                // the one table; birthday = Fixed 9/23, 1 day
pub fn easter_sunday(year: i16) -> Date;       // the handover's anonymous Gregorian algorithm, verbatim
pub fn midsummer_eve(year: i16) -> Date;       // the Friday on 19–25 June
pub fn window_of(theme: Theme, date: Date) -> Option<(Date, Date)>; // the rule's own span containing `date`
pub fn pick(active: &[Theme]) -> Option<Theme>; // highest tier wins; ties by CALENDAR order
pub fn theme_for(date: Date) -> Option<Theme>; // None = default
pub fn has_theme(date: Date) -> bool;          // the sounds' run predicate
pub fn run_containing(date: Date, active: impl Fn(Date) -> bool) -> Option<(Date, Date)>;
pub fn next_run_after(date: Date, active: impl Fn(Date) -> bool) -> Option<(Date, Date)>; // scans ≤ 400 days

// seasonal/switch.rs
pub const FAR_AHEAD_DAYS: i64 = 400;
pub fn is_on(today: Date, off_through: Option<Date>) -> bool;           // on if absent, < today, or > today + 400 days
pub fn off_through_for(today: Date, active: impl Fn(Date) -> bool) -> Date; // end of run_containing, else of next run, else today
pub fn set_for(today: Date, off_through: Option<Date>) -> Option<Theme>; // theme_for when on and has_sounds, else None

// seasonal/announce.rs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement { pub theme: Theme, pub start: Date, pub end: Date }
impl Announcement { pub fn id(&self) -> String; pub fn single_day(&self) -> bool; } // "christmas:2027-12-24"
pub fn due(today: Date, announced: &[String]) -> Option<Announcement>; // calendar only; reads no switch
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts { pub sounds: bool, pub effects: bool } // what is on; this plan always passes effects: false
pub fn notice_key(a: &Announcement, parts: Parts) -> Option<&'static str>; // today | until; None when nothing is on
pub fn record(announced: &[String], shown: &Announcement, today: Date) -> Vec<String>;
// + shown.id(); minus entries whose window ended before today or starts after today
```

- Phase B compatibility (S15, effects spec §13): effects adds a `Theme`, a `Tier` row, `Parts.effects` arms in
  `notice_key` and its own predicate for the run functions; no function changes shape.

**Steps**

- [ ] **Step 1: write the failing unit tests**, beside each file.
  - `calendar.rs`:
    - `easter_and_midsummer_dates`: 2027: 26/28/29 Mar, 25 Jun; 2028: 14/16/17 Apr, 23 Jun; 2029: 30 Mar, 1 Apr,
      2 Apr, 22 Jun; 2030: 19/21/22 Apr, 21 Jun.
    - `the_handover_vectors_resolve`: 2029-04-01 AprilFools, 2029-03-31 and 2029-04-02 Easter; 2027-12-31 and
      2028-01-01 NewYear, 2028-01-02 None; 2027-06-25 and 06-26 Midsummer, 06-24 None; 2027-12-13 Lucia, 12-23 None,
      12-24 Christmas; **2027-09-23 Birthday**; 2027-02-14 Valentines, 2027-04-30 WalpurgisNight, 2027-10-31
      Halloween, 2027-12-26 Christmas, 2027-12-27 None.
    - `priority_is_birthday_then_single_then_multi`: `pick(&[Easter, AprilFools]) == Some(AprilFools)`,
      `pick(&[Christmas, Birthday, Lucia]) == Some(Birthday)`, `pick(&[]) == None`.
    - `ties_go_by_table_order`: `pick(&[Christmas, Easter])` is whichever `CALENDAR` lists first.
    - `windows_follow_the_rule_not_the_priority`: `window_of(Easter, 2029-04-02)` is (03-30, 04-02);
      `window_of(NewYear, 2028-01-01)` is (2027-12-31, 2028-01-01).
    - `runs_merge_adjacent_themes`: `run_containing(2029-04-01, has_theme)` is (03-30, 04-02);
      `run_containing(2027-12-23, has_theme)` None; `next_run_after(2027-11-10, has_theme)` (12-13, 12-13).
    - `the_year_end_is_one_run`: `run_containing(2028-01-01, has_theme)` is (2027-12-31, 2028-01-01).
    - `runs_take_any_predicate`: `|d| d.month() == 12` on 2027-12-05 gives (12-01, 12-31); `|_| false` gives None.
    - `the_calendar_is_one_table`: each `Theme::ALL` once; slugs round-trip (`WalpurgisNight` ↔ `valborg`,
      `Midsummer` ↔ `midsommar`); the tiers as S6; every theme `has_sounds()`.
  - `switch.rs`:
    - `switching_off_lasts_one_run`: `off_through_for(2027-12-24, has_theme) == 2027-12-26`, off on 12-26, on 12-27,
      `set_for(2027-12-31, Some(2027-12-26)) == Some(NewYear)`; `off_through_for(2027-11-10, ..) == 2027-12-13`, off on
      12-13, on 12-14; `off_through_for(2029-03-30, ..) == 2029-04-02`; `set_for(2027-12-25, Some(2027-12-26)) == None`.
    - `new_year_is_one_run_across_the_year`: `off_through_for(2027-12-31, ..)` and `off_through_for(2027-12-28, ..)`
      are both 2028-01-01; `is_on(2028-01-02, Some(2028-01-01))`.
    - `default_vectors_with_no_switch`: `set_for(d, None)` is None for 2027-12-23, 2028-01-02 and 2027-06-24, and the
      theme for every handover holiday date.
    - `a_far_future_off_through_reads_on`: `is_on(2027-12-24, Some(2029-01-29))` (401 days) is true;
      `is_on(2027-12-24, Some(2027-12-26))` is false.
  - `announce.rs`:
    - `due_once_per_window`: `due(2027-12-24, &[])` is Christmas (12-24 to 12-26); after `record`,
      `due(2027-12-25, &rec)` None.
    - `the_2029_overlap_toasts_twice_not_three_times`.
    - `new_year_is_announced_once_across_the_year`: after recording New Year on 2027-12-31, `due(2028-01-01, ..)` is
      None, and `record(.., 2028-01-01)` of anything keeps `new-year:2027-12-31`.
    - `record_drops_ended_windows`: Lucia on 2027-12-13, then Christmas on 12-24: only Christmas is left.
    - `record_drops_entries_that_start_later`: a `christmas:2030-12-24` entry is dropped by a record on 2027-12-24.
    - `a_missed_window_is_never_due_later`: `due(2027-12-14, &[]) == None`.
    - `nothing_is_due_on_a_plain_day`.
    - `notice_key_picks_today_or_until`: a single-day window gives `seasonal.toast.today`, Christmas
      `seasonal.toast.until`, `Parts { sounds: false, effects: false }` None.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib --locked seasonal::`. Expected: FAIL.
- [ ] **Step 3: implement.** The table first; every function walks it. No date conditional outside `CALENDAR`. Easter
  is the handover's formula line for line.
- [ ] **Step 4: verify:** the same command (PASS); clippy; purity:
  `grep -rn "gpui\|Zoned\|SystemTime\|Instant\|std::env" clients/desktop/dilla-desktop/src/seasonal/{calendar,switch,announce}.rs`
  is empty.
- [ ] **Step 5: commit** `clients/desktop/dilla-desktop/src/seasonal clients/desktop/dilla-desktop/src/lib.rs`, subject
  "seasonal: the calendar, the one-holiday switch and the announce rule".

---

### Task 3: Playback with sets and fallback, and the date seam  [after 2]

**Files:**
- Delete: `clients/desktop/assets/sounds/{join,leave,share-on,camera-on}.wav`.
- Modify: `screens/voice_settings/sounds.rs`; `screens/voice_settings/mod.rs` (`pub mod seasonal;`);
  `src/seasonal/mod.rs` (the date seam); `src/lib.rs` (`seasonal::install` inside `install`).
- Create: `screens/voice_settings/seasonal.rs` (`Local` and `current_set`; the prefs read is a stub returning `None`
  until Task 5).

**Interfaces:**

```rust
// screens/voice_settings/sounds.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetCue { VoiceJoin, VoiceLeave, ScreenshareStart, WebcamStart }
impl SoundKind { pub fn set_cue(self) -> Option<SetCue>; } // ShareOff, CameraOff -> None
pub fn cue_samples(kind: SoundKind) -> &'static [i16];      // unchanged: the default set
pub fn cue_samples_in(kind: SoundKind, set: Option<Theme>) -> &'static [i16]; // logs S5 inside get_or_init, once per (slot, cue)
pub fn fallback(decoded: Result<Vec<i16>, &'static str>, default: &[i16]) -> Vec<i16>; // pure, no log
impl Mixer { pub fn play(&mut self, kind: SoundKind); pub fn play_in(&mut self, kind: SoundKind, set: Option<Theme>); }
impl Player { pub fn play(&self, kind: SoundKind); pub fn play_in(&self, kind: SoundKind, set: Option<Theme>); }
pub fn play(kind: SoundKind, cx: &mut App); // unchanged signature: with_player(|p| p.play_in(kind, seasonal::current_set(cx)))

// seasonal/mod.rs (shared)
pub struct DateOverride { pub date: Option<Date>, pub from_env: bool } // impl Global; tests set it with from_env: false
pub fn install(cx: &mut App);               // reads DILLA_SEASONAL_DATE once: debug and not test-hooks only (S13)
pub fn today(cx: &App) -> Date;             // the override, else jiff::Zoned::now().date()
pub fn date_override(cx: &App) -> Option<Date>;
pub fn active_date(cx: &App) -> Option<Date>; // the override; else None in test builds; else today

// screens/voice_settings/seasonal.rs
pub(crate) struct Local { off_through: Option<Date>, announced: Vec<String> } // impl Global: the session mirror (S7)
pub fn current_set(cx: &App) -> Option<Theme>; // active_date → switch::set_for(date, off_through)
```

- The embedded table is a slice `SETS: &[[&[u8]; 4]]` (default first, then each theme with sounds) of
  `include_bytes!("../../../../assets/sounds/sets/…")`; the decoded table a matching slice of `[OnceLock<Vec<i16>>; 4]`.
  `fn slot(set: Option<Theme>) -> usize` is one `match`; a theme without sounds maps to the default slot.

**Steps**

- [ ] **Step 1: write the failing tests** in `sounds.rs`:
  - `every_set_decodes_as_a_short_cue` (replaces `the_cue_buffers_come_from_the_files`): all 44 decode; each lasts
    0.25–0.85 s, peaks in [0.15, 0.5), is not silent; join differs from leave in every set;
    `cue_samples_in(kind, set)` equals the decoded file; `share-off` and `camera-off` keep 0.25–0.45 s.
  - `share_off_and_camera_off_ignore_the_set`.
  - `a_bad_seasonal_file_plays_the_default`: `fallback(Err("not mono"), default)` returns `default`'s samples.
  - `the_default_set_is_the_new_files`: `cue_samples(Join)` decodes `sets/default/voice-join.wav`.
  - `play_in_queues_the_set`: a `Mixer` given `play_in(Join, Some(Christmas))` plays the Christmas join.
  - In `seasonal/mod.rs` (`TestAppContext`): `the_override_replaces_today` (`DateOverride { date: Some(2027-12-24), from_env: false }` gives that
    `today`, `date_override` and `active_date`, and `current_set == Some(Christmas)`);
    `tests_never_go_seasonal_by_the_real_clock` (no override: `date_override`, `active_date` and `current_set` are
    None; `today` is real); `install_reads_no_env_under_test_hooks` (with `DILLA_SEASONAL_DATE` set in a child
    process's env, `date_override` stays None).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib --locked sounds`, then with `seasonal`. Expected:
  FAIL.
- [ ] **Step 3: implement.** The only new log line is S5's. Update `sounds.rs`' module docs (provenance, mono
  conversion, fallback).
- [ ] **Step 4: verify:** lib tests `sounds`, `seasonal`, `cues`; `--test call_sounds`; `--test voice_settings`;
  `--test voice -- switching_channels_with_a_slow_own_leave a_move_whose_join_is_cancelled`. Expected: PASS with no
  edit to those test files; `git diff origin/main -- …/voice/cues.rs …/ring` empty.
- [ ] **Step 5: commit** `clients/desktop/assets/sounds clients/desktop/dilla-desktop/src/screens/voice_settings/sounds.rs clients/desktop/dilla-desktop/src/screens/voice_settings/mod.rs clients/desktop/dilla-desktop/src/screens/voice_settings/seasonal.rs clients/desktop/dilla-desktop/src/seasonal/mod.rs clients/desktop/dilla-desktop/src/lib.rs`
  (the directory add stages the four deletions), subject "sounds: the new default set and ten seasonal sets, picked
  at each play".

---

### Task 4: The toast extension  [parallel with 1, 2, 3 and 5]

**Files:**
- Modify: `clients/desktop/dilla-desktop-ui/src/components/toast.rs`; `clients/desktop/dilla-desktop/tests/toasts.rs`
  (`every_window_calls` also scans `show_toast_with_action_in(`).

**Interfaces:**

```rust
pub enum ToastKind { Success, Error, Info }        // icon_of(Info) = (IconName::Sparkles, color::FG_2)
#[derive(Clone)]
pub struct ToastAction { pub id: SharedString, pub label: SharedString, pub on_press: Rc<dyn Fn(&mut Window, &mut App)> }
pub const ACTION_TOAST_MS: u64 = 8_000;           // re-armed while hovered or its button has focus; `freeze` holds it
pub fn show_toast_with_action_in(window: Option<WindowId>, text: impl Into<SharedString>, kind: ToastKind, action: ToastAction, cx: &mut App);
pub fn action_in(window: WindowId, cx: &App) -> Option<SharedString>; // the label, for tests
```

- `Toasts.current` becomes a struct (text, sequence, window, kind, optional action); `current_in`, `kind_in`,
  `shown_count` and `freeze` keep their behaviour. The button is a 30 px ghost `Button` with `Role::Button` inside the
  `Role::Status`. Generic: nothing in `toast.rs` names seasonal sounds or effects. Seasonal effects consumes it as is.

**Steps**

- [ ] **Step 1: write the failing tests** in `toast.rs`: `an_action_toast_has_its_button_and_lasts_eight_seconds`
  (present at 2.5 s, gone at 8.1 s); `an_action_toast_stays_while_its_button_has_focus`;
  `info_toast_draws_sparkles_not_a_check`; `the_action_runs_once_on_press`; existing tests unchanged. In
  `tests/toasts.rs`: `the_every_window_guard_reads_the_argument` gains a `show_toast_with_action_in(None, ..)` case.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop-ui --lib --locked toast`. Expected: FAIL.
- [ ] **Step 3: implement.** No `log::` call.
- [ ] **Step 4: verify:** the Step 2 command; `--test toasts` (`parity_app_toast` unchanged: on the Mac against
  `origin/main` on the same machine); clippy on `dilla-desktop-ui`. Expected: PASS.
- [ ] **Step 5: commit** `clients/desktop/dilla-desktop-ui/src/components/toast.rs clients/desktop/dilla-desktop/tests/toasts.rs`,
  subject "toast: an Info kind and one optional action".

---

### Task 5: The "Seasonal sounds" setting  [after 1 and 3]

**Files:**
- Modify: `dilla-client/src/prefs.rs` (`SeasonalPrefs`); `clients/desktop/OWNERSHIP.md` (§ Preferences: `sounds.*`);
  `screens/voice_settings/seasonal.rs` (device read and write through `Local`, `turn_off`, `turn_on`, `row_hint`,
  `RefuseWrites`); `screens/voice_settings/section.rs` (`RowChange::Seasonal`, the `change_row` arm, `ROWS`, the row);
  `screens/search/settings_index.rs` (the anchor); on Linux (Step 5) the `parity/references/linux/native/voice-settings-*`
  goldens that show the Sounds group.
- Create: `clients/desktop/dilla-desktop/tests/seasonal.rs`.

**Interfaces:**

```rust
// dilla-client/src/prefs.rs: the device's desktop.json (S7), beside OverlayPrefs
pub struct SeasonalPrefs;
impl SeasonalPrefs {
    pub const OFF_THROUGH: &'static str = "sounds.seasonalOffThrough"; // "YYYY-MM-DD"
    pub const ANNOUNCED: &'static str = "sounds.seasonalAnnounced";    // ["christmas:2027-12-24", …]
    pub fn off_through(prefs: &Prefs) -> Option<String>;
    pub fn set_off_through(prefs: &Prefs, through: Option<&str>) -> Result<(), PrefsError>; // None removes
    pub fn announced(prefs: &Prefs) -> Vec<String>;
    pub fn set_announced(prefs: &Prefs, ids: &[String]) -> Result<(), PrefsError>;
}

// screens/voice_settings/seasonal.rs
#[cfg(feature = "test-hooks")] pub struct RefuseWrites(pub bool); // impl Global; set together with the section's refuse_writes (one seam), read by turn_off, turn_on and record
pub fn off_through(cx: &App) -> Option<Date>;     // Local, else the device file; unparseable reads as None
pub fn announced(cx: &App) -> Vec<String>;         // the device file's ∪ Local's
pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError>; // Local first; then the file unless from_env; on Err the switch in Local reverts
pub fn turn_on(cx: &mut App) -> Result<(), PrefsError>;
pub fn row_hint(cx: &App) -> String;              // hint / hintOffNow / hintOffNext with day_month(off_through + 1 day)

// section.rs
pub enum RowChange { Voice(Setting), OverlayOn(bool), Corner(OverlayCorner), Sound(Change), Seasonal(bool) }
// change_row: Seasonal(on) => refused if self.refuse_writes (test-hooks); else turn_on / turn_off; then notify::follow
```

- The switch reads `switch::is_on(today(cx), off_through(cx))`; the row uses `today`, so a test sets `DateOverride` to
  see a holiday hint.
- The row, after `voice-ring-sound` in the Sounds group: `RevealTarget::row("voice-seasonal-sounds", ..)` around
  `SettingsRow::new("voice-seasonal-sounds", t("seasonal.row.label")).hint(row_hint(cx)).status(status("voice-seasonal-sounds"))`,
  **no icon**, child `tracked_box("voice-seasonal-sounds-box", Toggle::new("voice-seasonal-sounds-switch", t("seasonal.row.label"), on).fit(Fit::Row))`,
  reporting `report("voice-seasonal-sounds", RowChange::Seasonal(on), on_off(!on))`. `ROWS` becomes `[&str; 17]`.
- The anchor, in the `UserSection::Voice` entry beside Task 21's:
  `anchor("voice-seasonal-sounds", "seasonal.row.label", &["holiday", "seasonal", "christmas", "easter", "halloween", "sound"])`.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `dilla-client`, `seasonal_prefs_round_trip_and_keep_other_keys`: both keys round-trip; `None` removes
    `OFF_THROUGH`; `names_a_secret` is false for both; the overlay keys survive a write.
  - `tests/seasonal.rs` (open Voice & audio as `tests/settings_redesign/notify_voice.rs` does; a temp root):
    - `the_switch_is_on_by_default_and_reads_saved` (no override: the saved file is read).
    - `the_switch_comes_back_on_by_itself`: override 2027-12-24, switch off: "Saved" and the hint "Off for this
      holiday. On again from 27 Dec."; override 2027-12-27: on.
    - `off_outside_a_holiday_covers_the_next_one`: 2027-11-10 → "Off for the next holiday. On again from 14 Dec.".
    - `while_off_every_cue_plays_default`: `current_set` None on 2027-12-25 after switching off on 12-24.
    - `the_env_audition_never_writes_the_device_file`: `DateOverride { date: 2027-12-24, from_env: true }`, switch off
      and on: `desktop.json` is byte for byte unchanged, and the switch still reads off in between.
    - `a_test_override_persists_normally`: `from_env: false`, switch off: the temp root's `desktop.json` holds
      `sounds.seasonalOffThrough = "2027-12-26"`.
    - `a_failed_write_goes_back_with_try_again`: `section.refuse_writes = true` (the seam of
      `notify_voice.rs::a_refused_volume_release_puts_the_thumb_back`), no override; toggle: the switch is drawn as
      before, the error replaces the hint, "Try again" is present, and `off_through(cx)` is still `None` (the switch
      reverted in `Local`); `refuse_writes = false`, press it: "Saved".
    - `search_finds_seasonal_sounds`: "holiday" finds the anchor; opening it rings the row.
    - `seasonal_row_has_no_icon_and_is_a11y_clean`: the toggle is named "Seasonal sounds", Tab reaches it after
      "Ring for calls", no icon tile, `Tree::lint` clean.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-client --lib --locked seasonal_prefs` and
  `npm run cargo -- test -p dilla-desktop --features automation --test seasonal --locked`. Expected: FAIL.
- [ ] **Step 3: implement** the prefs, the glue, the row and the anchor. Point `current_set` at the real `off_through`.
- [ ] **Step 4: verify** (Mac): the Step 2 commands; `--test settings_redesign notify_voice`; Task 21's
  `every_anchor_resolves_and_none_is_a_value` (its file by the Prerequisites grep); `--test a11y`. Expected: PASS.
  Commit (Step 6) and push.
- [ ] **Step 5: goldens** (Linux): pull; run `--test voice_settings parity_voice_settings` and any Voice & audio parity
  entries Task 22 added elsewhere (`grep -rln "voice-settings" clients/desktop/dilla-desktop/tests`). Each that fails
  **only** because the new row moved what is below it: re-run with `DILLA_PARITY_BLESS=1` and look at the golden (the
  row under "Ring for calls", no icon). Any other difference is a Step 3 bug. Re-run without bless: PASS.
- [ ] **Step 6: commit.**
  - Mac: `clients/desktop/dilla-client/src/prefs.rs clients/desktop/OWNERSHIP.md clients/desktop/dilla-desktop/src/screens/voice_settings clients/desktop/dilla-desktop/src/screens/search/settings_index.rs clients/desktop/dilla-desktop/tests/seasonal.rs`,
    subject "settings: Seasonal sounds in Voice & audio, off for one holiday".
  - Linux: `clients/desktop/parity/references/linux/native` (`-F /home/thim/.cache/dg/seasonal-task5b.msg`), subject
    "parity: Voice & audio with Seasonal sounds".

---

### Task 6: The About theme  [after 3; parallel with 5]

**Files:**
- Modify: `screens/voice_settings/sounds.rs` (the loop slot in `Mixer`, `Cmd::StartLoop`/`StopLoop` in `Player`);
  `screens/user_settings/about.rs` (one keyed-state child in `view`); `screens/user_settings/mod.rs`
  (`pub mod about_theme;`).
- Create: `screens/user_settings/about_theme.rs`; `clients/desktop/dilla-desktop/tests/about_theme.rs`.

**Interfaces:**

```rust
// sounds.rs
pub const LOOP_FADE_MS: u32 = 200;                 // 9,600 samples, linear
impl Mixer {
    pub fn start_loop(&mut self, samples: Arc<[i16]>, gain: f32) -> u64; // one slot: replaces any loop at once, from sample 0
    pub fn stop_loop(&mut self, id: u64);          // fades the slot out if it still holds `id`
}
impl Player { pub fn start_loop(&self, samples: Arc<[i16]>, gain: f32) -> u64; pub fn stop_loop(&self, id: u64); }

// user_settings/about_theme.rs
pub const SAMPLES: usize = 1_797_120;              // 37.44 s at 48 kHz
pub const GAIN: f32 = 0.5;                         // × output_volume / 100 (A3)
pub fn decode(bytes: &[u8]) -> Result<Vec<i16>, &'static str>; // symphonia, enable_gapless, left channel, 48 kHz mono
pub fn samples() -> Option<Arc<[i16]>>;            // decoded once (OnceLock); Err logs A6 once and gives None
#[cfg(feature = "test-hooks")] pub fn decode_count() -> usize; // how many times `decode` ran
pub fn may_play(call_sounds_on: bool, any_call: bool) -> bool; // pure
pub struct Playing { id: u64 }                     // Drop → stop_loop(id)
pub struct AboutTheme { playing: Option<Playing>, _calls: Vec<Task<()>> } // the keyed state of the About view
pub fn child(window: &mut Window, cx: &mut App) -> AnyElement; // window.use_keyed_state("about-theme", ..): starts once per open
```

- On creation `AboutTheme` reads the window's instance ("Call sounds", output volume; local prefs without a client) and
  every running client's `voice.call.phase`; it starts only if `may_play`. It watches each running client's state, and
  the first phase other than `Idle` drops `playing` (fade). It never restarts while About stays open.
- The keyed state is dropped when the About section stops drawing, which drops `Playing`.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `sounds.rs`: `the_loop_point_is_continuous` (a 5-sample buffer looped: output frame by frame is
    `s0..s4, s0, s1, …`, no zero inserted); `a_stop_fades_over_200_ms` (after `stop_loop`, samples fall linearly to 0
    within 9,600 and the slot is free); `a_new_start_replaces_the_loop` (two starts: one loop's samples, from 0).
  - `about_theme.rs`: `the_theme_decodes_to_the_exact_loop` (`decode(include_bytes!(…ogg))` is `SAMPLES` long, peak
    0.3–0.4, `s[SAMPLES-1]` to `s[0]` steps no more than the largest step inside the buffer);
    `may_play_table` (sounds off or any call → false).
  - `tests/about_theme.rs` (fake audio host as `tests/call_sounds.rs`):
    - `opening_about_plays_from_the_start`;
    - `reopening_restarts_with_one_copy`: open, close, reopen at once: one loop, from sample 0;
    - `leaving_about_by_any_route_stops_it`: another section, closing Settings, closing the window: each fades to
      silence;
    - `call_sounds_off_is_silent`;
    - `in_a_call_is_silent_and_a_call_starting_stops_it`;
    - `about_never_restarts_while_open_after_a_call_ends`: playing, a call starts (fade), the call ends: still silent
      until About is closed and opened again;
    - `the_theme_is_decoded_once`: open, close, reopen three times: `decode_count() == 1`;
    - `the_volume_halves_and_follows_output_volume`: output volume 50 → peak about a quarter of the file's;
    - `a_bad_about_file_opens_silently`: `decode(b"junk")` is Err; the view with no samples draws, plays nothing.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib --locked about_theme`, the same with `sounds`, and
  `--test about_theme`. Expected: FAIL.
- [ ] **Step 3: implement.** If `the_theme_decodes_to_the_exact_loop` cannot pass with symphonia's gapless trim, stop
  and switch to the mono WAV per A1 (Linux import, +3.6 MB); report it.
- [ ] **Step 4: verify:** the Step 2 commands; `--test call_sounds`, `--test voice_settings`, `--test a11y`; clippy.
  Expected: PASS.
- [ ] **Step 5: commit** `clients/desktop/dilla-desktop/src/screens/voice_settings/sounds.rs clients/desktop/dilla-desktop/src/screens/user_settings clients/desktop/dilla-desktop/tests/about_theme.rs`,
  subject "about: a short theme while About is open".

---

### Task 7: The seasonal toast and the active-transition logic  [after 4 and 5]

**Files:**
- Modify: `screens/voice_settings/seasonal.rs` (`on_active`); `src/app.rs` (the window id, `seasonal_check`, four call
  sites, `presence_tick`); `tests/seasonal.rs`.

**Interfaces:**

```rust
// screens/voice_settings/seasonal.rs
/// The person is at Dilla in `window` now (S9).
pub fn on_active(window: WindowId, call_sounds_on: bool, cx: &mut App);

// app.rs
struct AppView { /* … */ window_id: WindowId }    // set in `new`
fn seasonal_check(&self, cx: &mut App);           // running client → on_active(self.window_id, Settings(&client.prefs()).voice_sounds_on(), cx)
#[cfg(any(test, feature = "test-hooks"))]
pub fn presence_tick(&mut self, idle: Option<Duration>, cx: &mut Context<Self>); // = report_presence, for tests
```

- `on_active`: `active_date` None → return. `a = announce::due(date, &announced(cx))`; `parts = Parts { sounds:
  is_on(..) && call_sounds_on && a.theme.has_sounds(), effects: false }`; `notice_key(&a, parts)` None → return, record
  nothing. Else `show_toast_with_action_in(Some(window), tf(key, theme = t(name_key), date = day_month(a.end)), Info,
  Turn off)`, then `record` into `Local`, then the file unless `from_env`. A failed file write is not retried and not
  logged, and `Local` keeps the record, so the session does not repeat the toast.
- Turn off: `turn_off(cx)`, then `show_toast_in(.., tf("seasonal.toast.turnedOff", theme, date = day_month(off_through
  + 1 day)))`, or `show_error_toast_in(.., t("seasonal.toast.turnOffFailed"))`.
- The call sites, each `self.seasonal_check(cx)`:
  1. `_activation`, when `window.is_window_active()` is true;
  2. where `AppView` sets `instance` (the client starts running), when the window is active;
  3. `note_activity`, after `self.activity.due(now)` passes;
  4. `report_presence`, when `should_report(idle, false, window_input_ago)` is true **and**
     `cx.active_window().map(|w| w.window_id()) == Some(self.window_id)`. The presence report keeps its own
     `should_report(idle, in_call, ..)` call unchanged.
  - If effects Phase A has merged, put each call beside its `effects::wake`.

**Steps**

- [ ] **Step 1: write the failing tests** in `tests/seasonal.rs`, on a running fixture instance (as
  `tests/call_sounds.rs::instance`):
  - `the_first_activation_at_launch_is_seen`: a window opened active with a running client on 2027-12-24 toasts,
    through hook 1 or hook 2 (record which fires in the test's doc comment).
  - `two_launches_toast_once`: `DateOverride { date: 2027-12-24, from_env: false }` and a temp data root; the first
    activation shows "Christmas sounds are on until 26 Dec." with "Turn off"; a fresh app on the same root, with the
    same `DateOverride`, activates: no toast (the record persisted).
  - `idle_over_midnight_toasts_on_return`: active on 2027-12-23, nothing; override 2027-12-24 with the window focused,
    run the executor: nothing; `presence_tick(Some(1 s))`: the toast.
  - `in_a_call_idle_over_midnight_shows_no_toast`: as above, but in a call and `presence_tick(Some(10 min))`: nothing,
    nothing recorded.
  - `a_missed_window_is_never_toasted`.
  - `easter_resuming_after_april_fools_does_not_toast`: 2029-03-30, 04-01, 04-02 → "Easter sounds are on until 2
    Apr.", "April Fools’ sounds are on today.", then none.
  - `no_toast_while_switched_off_or_call_sounds_off`: nothing shown, nothing recorded.
  - `no_toast_without_an_override_in_a_test_build`.
  - `refused_writes_still_toast_once_per_session`: `DateOverride { date: 2027-12-24, from_env: false }`; open Voice &
    audio and set `section.refuse_writes = true` (which sets `RefuseWrites`); activation, then input 5 s later: one
    toast, and the device file holds no record.
  - `turn_off_from_the_toast_switches_off_for_the_run`: 2029-03-30 → `off_through` 2029-04-02 (in `Local`) and "Easter
    sounds are off until 3 Apr.".
  - `turn_off_failure_shows_the_error_toast`: 2027-12-24 override; `refuse_writes = true` on the open section → "Seasonal
    sounds could not be turned off. Try again in Voice & audio.", the switch still reads on (reverted in `Local`), and
    the Christmas record stays in `Local`.
  - `the_turn_off_button_is_reached_by_tab`: Tab from the window's content reaches "Turn off"; the focused handle is
    unchanged until then.
  - `the_toast_a11y_is_lint_clean`: `Tree::lint` is clean with a `Button` inside a `Status`; the sentence is spoken
    once.
  - `the_toast_is_silent`; `the_toast_never_takes_focus`; `the_toast_names_its_window`;
    `a_poll_in_an_inactive_window_does_nothing`.
- [ ] **Step 2: run** `--test seasonal`. Expected: FAIL.
- [ ] **Step 3: implement** `on_active`, the window id, `seasonal_check`, the four calls and `presence_tick`. No
  `log::` call.
- [ ] **Step 4: verify:** `--test seasonal`, `--test toasts`, `--test a11y`, `--test shell`; clippy. Expected: PASS.
- [ ] **Step 5: commit** `clients/desktop/dilla-desktop/src/screens/voice_settings/seasonal.rs clients/desktop/dilla-desktop/src/app.rs clients/desktop/dilla-desktop/tests/seasonal.rs`,
  subject "seasonal: one silent toast per holiday, only when you are here".

---

### Task 8: User docs and the README "what works" line  [last]

**Files:**
- Modify: `docs/user/voice.md` § Sounds (as redesign Task 23 left it), and the alt text of
  `screenshots/voice-settings-section.png` in the same file (line ~224 after Task 23) gains "Seasonal sounds";
  `docs/user/getting-started.md` (the Voice & audio Sounds rows, and A7's About sentence); `README.md` ("Voice
  settings" row, and the About row); `docs/user/screenshots/voice-settings-section.png` (Linux re-shoot).

**Content:**
- `voice.md` § Sounds gains "Seasonal sounds": the four sounds have a new default; the ten holiday windows by their
  English names (Walpurgis Night 30 April, Midsummer Eve and the day after, Dilla’s birthday 23 September) and the
  priority on a shared day; the switch is off for one holiday, then on by itself; the toast the first time you use
  Dilla during a holiday, with Turn off; stopping a share or camera sounds as before.
- README "Voice settings" adds "seasonal sounds (holiday versions of the join, leave, share and camera sounds on a few
  days a year; switching them off lasts one holiday)"; the About line adds "a short tune while About is open".
- Plain copy, no exclamation marks.

**Steps**

- [ ] **Step 1: write** the text (Mac or Linux); `npm run check:docs`, `npm run check:copy`: PASS. Commit and push.
- [ ] **Step 2: check the shot** (Linux): `npm run check:docs-shots`. If current, go to Step 4.
- [ ] **Step 3: re-shoot** (Linux): `npm run docs:shots:desktop -- voice-settings-section.png`, look at it,
  `npm run check:docs-shots`: PASS. Then `npm run ci:local:changed` before the PR.
- [ ] **Step 4: commit.** Text: `docs/user/voice.md docs/user/getting-started.md README.md`, subject "docs: seasonal
  sounds and the About theme". Shot (Linux): `docs/user/screenshots/voice-settings-section.png`
  (`-F /home/thim/.cache/dg/seasonal-task8b.msg`), subject "docs: the Voice & audio shot with Seasonal sounds".
- [ ] **Step 5: hand checks for Jonas** (spec A8), in the PR description: the loop point at 37 s; a fade when About
  closes mid-note; quick open/close/reopen plays one copy from the start; "Call sounds" off is silent; in a call is
  silent, and a call starting stops it.

---

## Spec coverage

| Spec | Task |
|---|---|
| S1 WAV, mono import | 0 |
| S2 asset paths | 0, 3 |
| S3 size | 0 (Step 3) |
| S4 triggers unchanged, `play_in`, `cue_samples_in`, slots | 3, Review Focus 1 |
| S5 fallback and log | 3 |
| S6 shared calendar, predicates, ties | 2 |
| S7 device prefs, `Local`, override stays in memory, sanity rules | 2, 5, 7 |
| S8 switch and row (redesign grammar, anchor, refuse seam) | 2, 5 |
| S9 active (`should_report(.., false, ..)`), four hooks, `due` without switches | 7 |
| S10 toast extension | 4 |
| S11 copy (flow 21) | 1 |
| S12 logging | 3, 6, review grep |
| S13 date seam, override, test builds | 3, Review Focus 7 |
| S14 share-off and camera-off | 3 |
| S15 shared with seasonal effects (§13) | 2, 3, 4, 7; Prerequisites |
| S16 Mac builder, Linux goldens | 0, 5 Step 5, 8 Steps 2–3 |
| A1–A7 About theme | 0, 6, 8 |
| A8 hand checks | 8 Step 5 |
| User docs, README | 8 |
