# Seasonal effects, Phase B (winter: calendar, setting, toast, title-bar button, command) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship winter snow for real: the shared seasonal calendar decides when it snows, a "Seasonal effects" switch
turns it off for one run, the shared holiday toast names it, a title-bar button toggles it, and "Shake it off" in the
Ctrl+K palette knocks the snow down.

**Architecture:**
- Phase A's temporary gate (`screens/effects/gate.rs`, `EffectsGate`, `scene_at`, `DILLA_EFFECTS`) goes. `Winter` becomes
  one row and one tier of seasonal sounds' `seasonal::calendar::CALENDAR`, and effects reads the day through
  `seasonal::active_date`, so `DILLA_SEASONAL_DATE` and a test's `DateOverride` drive both features.
- The effects switch is seasonal sounds' switch rule with its own pref key (`effects.seasonalOffThrough`) and the same
  run predicate (`calendar::has_theme`). Its glue (`screens/effects/prefs.rs`) mirrors `screens/voice_settings/seasonal.rs`.
- The toast stays the one in `voice_settings/seasonal.rs::on_active`; Phase B fills `Parts.effects` and adds the arms
  of the pure `announce::notice_key`. `toast.rs` is not touched.

**Tech Stack:** Rust 2024, GPUI (vendored), `jiff::civil::Date`, crates `dilla-desktop`, `dilla-desktop-ui`,
`dilla-client`; strings in `clients/desktop/strings/*.ts` generated into `strings.rs`; features `test-hooks`,
`automation`; parity goldens (Linux references).

**Spec:** `docs/superpowers/specs/2026-12-18-seasonal-effects-design.md` on `feat/seasonal-effects` (§2, §3, §8.3, §9,
§10, §11, §13; §13 is binding), plus the sounds spec S13/S15 (`docs/superpowers/specs/2026-12-18-seasonal-sounds-design.md`).
Jonas's later decisions, binding: Reduce motion hides the season (= Off, no "Still"); the sounds toast still shows under
Reduce motion; no CPU measurement work; inactive windows keep snowing; Phase C is parked until the winter release ships.

**Branch and machines:** `feat/seasonal-effects` after B0. Code tasks run on dilla-mbp (GitHub branch handoff). Parity
goldens and docs shots are Linux references: bless and re-shoot only on Linux; a Mac only checks that nothing new fails
against `origin/main` on the same machine. CI on Linux is the final gate. The PR waits until the previous desktop release
is published; nothing is released until Jonas says go.

**Models:** B0 sonnet; **B1, B2 opus** (calendar and switch logic); B3, B4, B5 sonnet. Reviews of B1, B2, B4 on opus.

## Outline corrections (against plan.md l.709-751)

1. `Navigate` is in `screens/search/mod.rs`, not `providers.rs`. `providers.rs` holds `Inputs` and the `actions()` list;
   the target is run in `screens/shell.rs::open_target`. Today every action variant falls to `_ => NavOutcome::Gone`.
2. `Scene::from(Theme)` cannot be total while Phase C is parked: it is `Scene::for_theme(Theme) -> Option<Scene>`. Only
   `Winter` maps. A day whose winning theme has no scene yet, inside 1 Dec – 6 Jan, draws `Scene::Winter` (Lucia,
   Christmas, New Year; Jonas question 1).
3. The effects run predicate is `calendar::has_theme`, not `|d| scene_for(d).is_some()`. With Phase C parked the latter
   has no Easter run, and the spec's vector "off on 30 Mar 2029 → through 2 Apr" (§11) would fail. The two agree once every
   theme has a scene.
4. Spec §10 keys are renamed to the shipped grammar: `seasonal.notice.*` → `seasonal.toast.*`, `{holiday}` → `{theme}`,
   one "Turn off" (`seasonal.toast.turnOff`), `seasonal.command.shake` → `effects.command.shake`,
   `settings.seasonalEffects.*` → `effects.row.*`. The rendered English is the spec's, word for word.
5. "Reduced motion passes `effects: false`" is still true, and more is hidden: under Reduce motion there is no layer, no
   title-bar button and no palette command. "Still" no longer exists.
6. B5 does not re-bless title-bar or palette goldens. A test build has no date, so it has no scene, no button and no
   command: every existing golden must come out **unchanged**. New behaviour is pinned by targeted tests.
7. Also needed, and missing from the outline:
   - `VoiceSection`'s `ROWS: [&str; 17]` becomes 18, and `RowChange` gains `Effects(bool)`;
   - `voice_settings/sounds.rs::slot` needs a `Some(Theme::Winter) => 0` arm;
   - there is no `IconName::Snowflake`, so B5 adds Lucide 1.57.0 `snowflake`;
   - automation's `DILLA_AUTOMATION_EFFECTS` sets `seasonal::DateOverride`.
8. The once-per-winter id needs no code: `Announcement::id()` gives `"winter:2027-12-01"`, and `record` keeps it for the
   whole window.
9. The spec copy committed on `feat/seasonal-effects` lost §13 items 9–12 (replaced by "Known limits"). B0 restores them.
10. `DILLA_EFFECTS=off` (A6's CPU switch) goes with the gate: no CPU work any more.

---

## Global Constraints

- Calendar: `winter` is active **1 Dec to 6 Jan** (local date), effects only, no sound set, the lowest priority (`Tier::Season`,
  appended after `MultiDay`). Its window is `Rule::Fixed { month: 12, day: 1, days: 37 }`.
- Everything resolves on `seasonal::active_date(cx)`: the override, else `None` in a test build, else today. **No test or golden
  ever snows by the real clock.** Scene and switch are read when the layer draws, never from a timer.
- The effects switch: on by default, local to the device (`desktop.json`), `effects.seasonalOffThrough` = `"YYYY-MM-DD"`.
  It is off while `today <= off_through` (`switch::is_on`; a value over 400 days ahead, or not a date, reads as on).
  Off sets it to `switch::off_through_for(today, has_theme)`, and on removes it. Under the env audition (`DateOverride::from_env`)
  nothing is written to the file.
- The toast: one per holiday window, shown only to an active user in the active window, silent, takes no focus, recorded only
  when shown. Call sounds gate the sounds half only. Reduce motion makes the effects half false (§13.11). The sounds toast is
  unchanged under Reduce motion.
- Copy: no `!`, no `...`, curly apostrophes, no word from `scripts/check-ui-copy.mjs` `FORBIDDEN`. `{date}` is `format::day_month`
  ("7 Jan"). Every new key in the flow doc's `## Copy` byte for byte.
- Ids follow the redesign: row and anchor `voice-seasonal-effects`, switch `voice-seasonal-effects-switch`, box
  `voice-seasonal-effects-box`, title-bar button `topbar-seasonal`, palette item `act:shake`.
- Prefs prefix `effects.*` (device file only); string prefixes `seasonal.*` (flow 21, the shared toast) and `effects.*` (flow 22).
- `toast.rs` is not edited. No CPU measurement. An inactive window keeps snowing.
- Screenshot tests outside automation-only files carry
  `#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]`.
- Commits end with the session's attribution lines; one commit per task step 5 unless a task says otherwise.

## Review Focus

1. **Midnight into 7 January.** A layer that is drawing on 6 Jan must be gone on the first draw on 7 Jan: no layer, no frames,
   no button, no command. Test: `winter_ends_after_6_january` (B1).
2. **A stale or odd `effects.seasonalOffThrough`.** A value that is not a date, or one more than 400 days ahead, reads as on.
   The env audition never writes the key. Tests: `a_garbled_or_far_effects_value_reads_on` and
   `the_env_audition_never_writes_the_effects_key` (B2).
3. **"Turn off" for both, where one write fails.** The half that worked stays off, and the error toast names the half that failed.
   No success text is shown. Test: `turn_off_both_with_a_refused_effects_write` (B4).
4. **Reduce motion switched mid-winter.** Under Reduce motion the winter toast is neither shown nor recorded, and the button and
   command are gone. Turning Reduce motion off later in the same winter shows the winter toast once. Tests:
   `reduce_motion_hides_the_winter_toast_until_it_is_off` (B4) and `no_button_or_command_under_reduce_motion` (B5).
5. **A release build in December** (the macOS UI CI job, `scripts/desktop-gpui-mac-ui.sh`, runs on the real clock). Snow, an
   extra top-bar button and, with `--connected`, the winter toast may appear. The script must not click through the toast or
   count top-bar buttons. Check (B5 Step 7): read every `pick`/`tap` in the script for top-bar or bottom-right targets, and
   watch the first mac-ui CI run of the PR.

---

### Task B0: Merge `origin/main` (with seasonal sounds) into `feat/seasonal-effects`

**Model:** sonnet. **Machine:** dilla-mbp (the merge, the build); Linux for Step 6.

**Files:**
- Modify (conflicts expected): `README.md` (the "what works" table: sounds' edits and the "Winter snow" row),
  `docs/user/getting-started.md` (keep both sounds' edits and "### In December Dilla snows a little"),
  `clients/desktop/dilla-desktop/src/app.rs` (the activation, input and presence-poll hooks: keep both features' calls),
  `clients/desktop/dilla-desktop/src/screens/voice_settings/section.rs` (keep the redesign's `render`, with
  `dilla_desktop_ui::ledge::begin(window, cx);` as its first line and `window` no longer `_window`),
  `clients/desktop/dilla-desktop/src/screens/titlebar.rs` (the `ledge::region(RegionKind::TopBar)` child after the menu
  button), and any other file git reports.
- Modify: `docs/superpowers/specs/2026-12-18-seasonal-effects-design.md`. Restore §13 items 9–12 verbatim from
  `.superpowers/seasonal-effects/docs/superpowers/specs/2026-12-18-seasonal-effects-design.md` l.358-361, above "## Known limits".
- Create: `docs/superpowers/plans/2026-12-19-seasonal-effects-phase-b.md` (this plan).

- [ ] **Step 1: wait for sounds.** `gh pr view 278 --json state,mergeCommit`. Expected: `"state":"MERGED"`. Until then, stop.
- [ ] **Step 2: merge.** `git fetch origin && git switch feat/seasonal-effects && git merge origin/main`. Resolve as listed
  above. README: one table, with both the sounds row edits and the winter row. getting-started: both texts, in file order.
- [ ] **Step 3: CI lessons.**
  - (a) For each file in `git diff --name-only origin/main...HEAD -- clients/desktop/dilla-desktop/tests` without
    `#![cfg(feature = "automation")]`: every `#[test]` calling `dilla_parity::screen::assert_native_screen` or
    `Driver::launch_fixture` carries the `cfg_attr` line from Global Constraints.
  - (b) Every module or `pub use` that only automation reads is gated (`#[cfg(feature = "automation")]` or
    `#[cfg(any(test, feature = "automation", feature = "test-hooks"))]`). Both of these must pass with no warnings:
    `npm run cargo -- clippy -p dilla-desktop --locked -- -D warnings` and
    `npm run cargo -- clippy -p dilla-desktop --features automation --tests --locked -- -D warnings`.
  - (c) For every `string_key <k>` in `scripts/desktop-gpui-mac-ui.sh`,
    `grep -c "^    (\"<k>\"," clients/desktop/dilla-desktop/src/strings.rs` prints `1`. Fix any key the redesign renamed.
    Also check every `rust_const` read the same way.
- [ ] **Step 4: verify (Mac).**
  - `npm run cargo -- test -p dilla-desktop --lib --locked` passes.
  - `npm run cargo -- test -p dilla-desktop --features automation --test effects --test seasonal --test a11y --locked` passes.
  - `npm test` passes.
  - Nothing new fails against `origin/main` on the same machine.
- [ ] **Step 5: commit** the merge, message "Merge origin/main (settings redesign, seasonal sounds #278) into
  feat/seasonal-effects", with the spec restore and the plan copy in a second commit, "docs: Phase B plan; restore spec
  §13.9-12". Push.
- [ ] **Step 6: Linux goldens.** Pull. Run the parity suite (`--features automation`). If a golden that shows a ledge host
  differs only because of the merge, re-run it with `DILLA_PARITY_BLESS=1`, look at the frame, re-run without bless
  (PASS), and commit "parity: Linux goldens after the merge".

---

### Task B1: Winter in the shared calendar; the gate goes

**Model:** opus.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/seasonal/calendar.rs` (`Theme::Winter` appended to the enum and `ALL`;
  `slug` `"winter"`; `name_key` `"seasonal.theme.winter"`; `has_sounds` false; `Tier::Season` appended; one `CALENDAR`
  row appended; tests).
- Modify: `clients/desktop/dilla-desktop/src/seasonal/switch.rs` (tests only), `src/seasonal/announce.rs` (tests only).
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/sounds.rs` (`slot`: `Some(Theme::Winter) => 0`).
- Create: `clients/desktop/dilla-desktop/src/screens/effects/season.rs`. Delete: `src/screens/effects/gate.rs`.
- Modify: `src/screens/effects/mod.rs` (`install`, `scene`, `mode`; remove `gate_from_env`, `today`, `scene_at`, `set_gate`,
  `impl Global for EffectsGate`, and their tests), `src/screens/effects/hooks.rs` (`set_date`), `src/automation.rs`
  (`EFFECTS_VAR` sets the override).
- Modify: `clients/desktop/dilla-desktop/tests/effects.rs` (12 `EffectsGate` uses), `tests/seasonal.rs` (December
  vectors), `clients/desktop/strings/seasonal.ts` + `strings.flow21.test.ts` + `docs/design/flows/21-seasonal-sounds.md`
  (the `seasonal.theme.winter` key; the switch example), `docs/user/voice.md` (l.~625 example), generated `strings.rs`.

**Interfaces:**
- Consumes (sounds): `calendar::{CALENDAR, Theme, Tier, Rule, theme_for, has_theme, window_of, run_containing, next_run_after}`,
  `switch::{off_through_for, set_for, is_on}`, `seasonal::{active_date, DateOverride}`.
- Produces:
  - `pub fn effects::season::scene_for(date: jiff::civil::Date) -> Option<Scene>`. It is pure.
  - `impl Scene { pub fn for_theme(theme: Theme) -> Option<Scene> }`, with `Winter → Some(Scene::Winter)` and every other theme
    `None` until its Phase C slice.
  - `pub fn effects::season(cx: &App) -> Option<Scene>`: the calendar's scene for `active_date(cx)`. It ignores the switch and
    Reduce motion.
  - `effects::scene(cx)` keeps its signature (B2 adds the switch). `effects::mode(cx)` keeps its signature.
  - Under `cfg(any(test, feature = "automation", feature = "test-hooks"))`:
    `pub fn effects::set_date(date: Option<Date>, cx: &mut App)`. It sets `DateOverride { date, from_env: false }` and calls
    `cx.refresh_windows()`. It replaces `set_gate`.

`scene_for` resolves in this order:

```rust
let theme = theme_for(date)?;
Scene::for_theme(theme).or_else(|| window_of(Theme::Winter, date).map(|_| Scene::Winter))
```

- [ ] **Step 1: write the failing tests.**
  - `calendar.rs`:
    - `the_section_2_sequence`: for 2027-12-12, 2027-12-14, 2027-12-23, 2027-12-27, 2027-12-30, 2028-01-02 and 2028-01-06,
      `theme_for` is `Some(Winter)`. 2027-12-13 is `Some(Lucia)`. 2027-12-24 and 2027-12-26 are `Some(Christmas)`. 2027-12-31
      and 2028-01-01 are `Some(NewYear)`. 2027-11-30 and 2028-01-07 are `None`. 2029-04-01 is `Some(AprilFools)`, and
      2029-03-31 and 2029-04-02 are `Some(Easter)`.
    - `winter_is_one_window_across_the_year`: `window_of(Winter, d)` is `Some((2027-12-01, 2028-01-06))` for 2027-12-01,
      2027-12-24 and 2028-01-06.
    - `the_handover_vectors_resolve` changes these three rows to `Some(Theme::Winter)`: (2028,1,2), (2027,12,23) and
      (2027,12,27). `has_theme` follows.
    - `runs_merge_adjacent_themes`: `run_containing(2027-12-23, has_theme)` and `next_run_after(2027-11-10, has_theme)` are both
      `Some((2027-12-01, 2028-01-06))`.
    - `the_year_end_is_one_run`: both dates give `Some((2027-12-01, 2028-01-06))`.
    - `the_calendar_is_one_table`: every theme but `Winter` `has_sounds`. `!Winter.has_sounds()`. `tier(Winter) == Some(Tier::Season)`.
      `Tier::MultiDay < Tier::Season`. `Theme::from_slug("winter") == Some(Winter)`.
  - `switch.rs`:
    - `switching_off_lasts_one_run` (§13.9): `off_through_for(2027-12-24, has_theme) == 2028-01-06`.
      `!is_on(2028-01-06, Some(off))` and `is_on(2028-01-07, Some(off))`. `set_for(2027-12-31, Some(off)) == None`. Off on
      2027-11-10 is also `2028-01-06`. 2029-03-30 is still `2029-04-02`.
    - `new_year_is_one_run_across_the_year`: off on 2027-12-31 or 2027-12-28 gives 2028-01-06.
    - `default_vectors_with_no_switch`: the `CALENDAR` loop skips `!has_sounds` and asserts `set_for(day, None) == None` on a
      winter day.
  - `announce.rs`:
    - `a_missed_window_is_never_due_later`: 2027-12-14 is now `due` as `Winter` with `(2027-12-01, 2028-01-06)` and id
      `"winter:2027-12-01"`.
    - `nothing_is_due_on_a_plain_day`: the days become 2027-11-30, 2028-01-07, 2027-06-24 and 2027-03-03.
    - `winter_is_announced_once_per_winter`: record on 2027-12-02, and then `due` is `None` on 2027-12-20 and on 2028-01-05.
      On 2027-12-24 `due` is `Christmas`, and its record keeps `"winter:2027-12-01"`.
    - `notice_key(winter, Parts { sounds: true, effects: false }) == None`.
  - `effects/season.rs`:
    - `scene_for_follows_the_calendar`: `Some(Winter)` on 2027-12-01, 2027-12-13, 2027-12-24, 2027-12-31 and 2028-01-06.
      `None` on 2027-11-30, 2028-01-07 and 2029-04-01.
    - `only_winter_has_a_scene`: for every theme in `Theme::ALL`, `Scene::for_theme(t).is_some() == (t == Theme::Winter)`.
  - `tests/effects.rs`:
    - Replace `fn dec(day) -> EffectsGate` with `Option<Date>` (`Some(date(2026, 12, day))`). `snow*` takes `date: Option<Date>`
      and calls `effects::set_date`. `EffectsGate::Auto` and `EffectsGate::Off` become `None`.
      `gate_off_creates_no_layer_and_no_frames` is renamed `no_date_creates_no_layer_and_no_frames`.
    - New, `winter_ends_after_6_january`: `snow(cx, "messages/link-preview", Some(date(2027, 1, 6)), true)`, then
      `frames(vcx, 16, 3)` gives `count(vcx, id).is_some()`. `effects::set_date(Some(date(2027, 1, 7)))` and
      `frames(vcx, 16, 3)` give `count == None`, `layers_len == 0` and `pending(vcx) == 0`.
    - New, `the_seasonal_override_drives_effects`: set `DateOverride` directly (not through `set_date`) to 2026-12-24, and a
      layer exists.
  - `tests/seasonal.rs`:
    - `the_switch_comes_back_on_by_itself`: the hint reads "Off for this holiday. On again from 7 Jan.", and `set_day` is
      2028-01-07.
    - `off_outside_a_holiday_covers_the_next_one`: the hint reads "Off for the next holiday. On again from 7 Jan."
    - `while_off_every_cue_plays_default`: on 2027-12-31, `current_set == None`. Then `set_day` 2028-01-07, still `None`.
  - Strings: `strings.flow21.test.ts` counts **20** keys, adds `seasonal.theme.winter`, and asserts its value is `Winter`.
- [ ] **Step 2: run and see them fail.**
  - `npm run cargo -- test -p dilla-desktop --lib --locked seasonal:: effects::season` fails: no `Winter`, no `season` module.
  - `node --test clients/desktop/strings/strings.flow21.test.ts` fails.
- [ ] **Step 3: implement.**
  - The calendar row, the tier, the theme arms, `slot`'s arm, `season.rs` and the `mod.rs` changes.
  - `effects::scene(cx)` is `season(cx)`.
  - `mode` keeps its Reduce-motion rule (`rules::mode`).
  - Delete `gate.rs`, `gate_from_env` and its test `the_debug_env_only_turns_effects_off`, `scene_at` and its test, and the
    `DILLA_EFFECTS` read in `install`. `install` keeps `SessionBudget` and `Layers`.
  - `automation.rs`: `EFFECTS_VAR` sets `DateOverride { date: Some(date), from_env: false }`, then
    `force_motion` as before.
  - Strings: add `'seasonal.theme.winter': 'Winter'` to `seasonal.ts` and to flow 21's `## Copy`.
  - Flow 21 doc: add a "Winter | 1 Dec – 6 Jan | (effects only, no sound set)" row, change the switch example to "7 Jan", and
    add one sentence: "Winter counts as a holiday for the switch, so turning sounds off in December lasts until 6 January."
  - `docs/user/voice.md`: the same example and the same sentence.
  - Run `node scripts/gen-gpui-strings.mjs`.
- [ ] **Step 4: verify.**
  - Step 2's commands pass.
  - `npm run cargo -- test -p dilla-desktop --features automation --test effects --test seasonal --test a11y --locked` passes.
    In `a11y.rs`, `effects_add_no_accessibility_node` still passes through `DILLA_AUTOMATION_EFFECTS`.
  - `node scripts/gen-gpui-strings.mjs --check`, `npm run check:copy` and `npm run check:docs` all pass.
  - `git grep -n 'EffectsGate\|set_gate\|scene_at\|DILLA_EFFECTS\b' -- clients` prints nothing.
- [ ] **Step 5: commit.** Message: "effects: winter in the shared calendar; the temporary gate goes".

---

### Task B2: The effects switch (`effects_off_through`)

**Model:** opus.

**Files:**
- Modify: `clients/desktop/dilla-client/src/prefs.rs` (`EffectsPrefs` after `SeasonalPrefs`, plus its round-trip test).
- Modify: `clients/desktop/OWNERSHIP.md` (row `| \`effects.*\` (device file only) | seasonal effects B2 |` under `sounds.*`).
- Create: `clients/desktop/dilla-desktop/src/screens/effects/prefs.rs`. Modify: `src/screens/effects/mod.rs` (`pub mod prefs;`,
  `scene` checks the switch, `reduced`, `effects_on_at`).
- Test: `clients/desktop/dilla-desktop/tests/effects.rs`.

**Interfaces:**
- `dilla_client::prefs::EffectsPrefs`:
  - `const OFF_THROUGH: &str = "effects.seasonalOffThrough"`;
  - `fn off_through(&Prefs) -> Option<String>`;
  - `fn set_off_through(&Prefs, Option<&str>) -> Result<(), PrefsError>`, where `None` removes the key.
- `screens::effects::prefs`. It mirrors `voice_settings/seasonal.rs`: the session mirror `Local { off_through }` first, then
  the device file through `voice_keys::device(cx)`, nothing written under `from_env`, and a refused write puts `Local` back.
  - `pub fn off_through(cx: &App) -> Option<Date>`;
  - `pub fn is_on(cx: &App) -> bool` = `switch::is_on(today(cx), off_through(cx))`;
  - `pub fn is_on_at(day: Date, cx: &App) -> bool`;
  - `pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError>` uses `switch::off_through_for(today(cx), has_theme)`, then
    `cx.refresh_windows()`;
  - `pub fn turn_on(cx: &mut App) -> Result<(), PrefsError>` also refreshes the windows;
  - `#[cfg(feature = "test-hooks")] pub struct RefuseWrites(pub bool)` (a `Global`).
- `screens::effects`:
  - `pub fn scene(cx: &App) -> Option<Scene>` = `season(cx).filter(|_| prefs::is_on(cx))`;
  - `pub fn reduced(cx: &App) -> bool`, the Reduce-motion check `mode` already makes, with the `force_motion` hook;
  - `pub fn effects_on_at(day: Date, cx: &App) -> bool` = `prefs::is_on_at(day, cx) && !reduced(cx) && season::scene_for(day).is_some()`.
    B4 uses it.

- [ ] **Step 1: write the failing tests.**
  - `prefs.rs` in `dilla-client`, `effects_prefs_round_trip_and_keep_other_keys`. It is modelled on
    `seasonal_prefs_round_trip_and_keep_other_keys`: `"2028-01-06"` round-trips; `None` removes the key; the `sounds.*` keys
    survive; `!names_a_secret("effects.seasonalOffThrough")`.
  - `effects/prefs.rs` unit tests (§11), each with a `DateOverride` and no device file:
    - `off_on_24_december_lasts_through_6_january`: `turn_off` on 2027-12-24 gives `Ok(2028-01-06)`. `is_on` is false on
      2028-01-06 and true on 2028-01-07.
    - `off_in_november_lasts_through_6_january`: 2027-11-10 gives `2028-01-06`.
    - `off_on_30_march_2029_lasts_through_2_april`: gives `2029-04-02`.
    - `on_again_clears_it`: after `turn_on`, `off_through == None` and `is_on`.
    - `effects_and_sounds_switch_apart`: `effects::prefs::turn_off` leaves `voice_settings::seasonal::off_through == None`, and
      the reverse also holds.
  - `tests/effects.rs` (client):
    - `switch_off_creates_no_layer_and_no_frames` (§11): on 2026-12-24, `prefs::turn_off`, then `count == None`,
      `pending == 0` and `ledge::held == 0`.
    - `switching_on_again_starts_fresh`: a layer exists again after `turn_on`.
    - `a_garbled_or_far_effects_value_reads_on`: write `"nope"`, then `"2031-01-01"` while the date is 2027-12-24, into a temp
      device file. Both read on, and a layer exists.
    - `the_env_audition_never_writes_the_effects_key`: `DateOverride { from_env: true }`, `turn_off` gives `Ok`, the file has no
      `effects.seasonalOffThrough`, and `is_on` is false for the session.
    - `a_refused_write_keeps_the_switch`: with `RefuseWrites(true)`, `turn_off` gives `Err` and the switch stays on.
- [ ] **Step 2: run and see them fail.**
  - `npm run cargo -- test -p dilla-client --lib --locked effects_prefs` fails.
  - `npm run cargo -- test -p dilla-desktop --lib --locked effects::prefs` fails.
  - `npm run cargo -- test -p dilla-desktop --features automation --test effects --locked switch_ garbled env_audition refused`
    fails.
- [ ] **Step 3: implement** the code in the Interfaces block. Reuse `switch::{is_on, off_through_for}` and
  `calendar::has_theme`. Write no second rule.
- [ ] **Step 4: verify.** Step 2's commands pass. The whole `--test effects` and `--test seasonal` pass.
- [ ] **Step 5: commit.** Message: "effects: Seasonal effects off for one run, on the device".

---

### Task B3: Strings (flow 22) and the "Seasonal effects" row

**Model:** sonnet.

**Files:**
- Create: `clients/desktop/strings/effects.ts`, `clients/desktop/strings/strings.flow22.test.ts` (modelled on
  `strings.flow21.test.ts`, `PREFIX = 'effects.'`), `docs/design/flows/22-seasonal-effects.md` ("What happens" + `## Copy`).
- Modify: `clients/desktop/strings/en.ts` (import and spread `effects` after `seasonal`), generated `strings.rs`.
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/section.rs` (`ROWS` 18 with `"voice-seasonal-effects"`
  after `"voice-seasonal-sounds"`; `RowChange::Effects(bool)`; `fn set_effects(&mut self, on: bool, cx) -> bool` beside
  `set_seasonal`, with the same `refuse_writes` seam; the arm in `change_row`; the row pushed onto `sounds_rows` after
  the seasonal-sounds row).
- Modify: `clients/desktop/dilla-desktop/src/screens/effects/prefs.rs` (`pub fn row_hint(cx: &App) -> String`).
- Modify: `clients/desktop/dilla-desktop/src/screens/search/settings_index.rs` (anchor after `voice-seasonal-sounds`).
- Test: `clients/desktop/dilla-desktop/tests/seasonal.rs` (new tests beside the sounds row's), parity references.

**Interfaces:**
- `effects.ts` keys. The values come from spec §10, except where marked † for Jonas's approval:

  | key | English |
  |---|---|
  | `effects.row.label` | `Seasonal effects` |
  | `effects.row.hint` | `Snow in December, and something small on holidays. Never covers what you read.` (†Q3) |
  | `effects.row.hintOffNow` | `Off for this holiday. On again from {date}.` (†Q2, mirrors sounds; the spec has "off until {date}") |
  | `effects.row.hintOffNext` | `Off for the next holiday. On again from {date}.` (†Q2) |
  | `effects.command.shake` | `Shake it off` |
  | `effects.saveFailed` | `Seasonal effects could not be changed. Try again in Voice & audio.` (†Q4, new) |

  `strings.flow22.test.ts`: six pairs, byte for byte. No key is missing from the flow. Placeholders: `{date}` only, in the two
  `hintOff*` keys. No `FORBIDDEN` word, `...`, straight apostrophe or `!`.
- `row_hint`. While on, it returns `t("effects.row.hint")`. While off, it returns `hintOffNow` if `has_theme(today)`, else
  `hintOffNext`, with `{date}` = the day after `off_through`. It mirrors `seasonal::row_hint`.
- The row:
  `SettingsRow::new("voice-seasonal-effects", t("effects.row.label")).hint(prefs::row_hint(cx)).status(status("voice-seasonal-effects")).child(tracked_box("voice-seasonal-effects-box", Toggle::new("voice-seasonal-effects-switch", t("effects.row.label"), prefs::is_on(cx)).fit(Fit::Row)…))`.
  It is wrapped in `RevealTarget::row("voice-seasonal-effects", …)`. No icon. A change goes through
  `report("voice-seasonal-effects", RowChange::Effects(on), on_off(!on))`, so the row says "Saved", or "Try again".
- The anchor: `anchor("voice-seasonal-effects", "effects.row.label", &["holiday", "seasonal", "snow", "winter", "effects", "animation"])`.

- [ ] **Step 1: write the failing tests.**
  - `strings.flow22.test.ts`.
  - `tests/seasonal.rs`, opened as the sounds row's tests are (`open(cx, &dir, Some((date, false)))`):
    - `the_effects_switch_is_on_by_default_and_reads_saved`: the switch is on, a click gives "Saved", and it is off.
    - `effects_off_on_24_december_says_7_jan`: the hint reads "Off for this holiday. On again from 7 Jan.", and on
      2028-01-07 the switch is on by itself.
    - `effects_off_in_november_names_the_next_holiday`: on 2027-11-10, "Off for the next holiday. On again from 7 Jan."
    - `a_refused_effects_write_says_try_again`: with the section's `refuse_writes`, the switch is back on and "Try again" is
      present.
    - `search_finds_seasonal_effects`: "snow" finds the anchor, and opening it rings the row.
    - `effects_row_follows_sounds_and_is_a11y_clean`: the toggle is named "Seasonal effects", Tab reaches it right after
      "Seasonal sounds", there is no icon tile, and `Tree::lint` is clean.
  - The existing `every_anchor_resolves_and_none_is_a_value` (`tests/settings_copy_anchors.rs`) covers the new anchor.
- [ ] **Step 2: run and see them fail.**
  - `node --test clients/desktop/strings/strings.flow22.test.ts` fails.
  - `npm run cargo -- test -p dilla-desktop --features automation --test seasonal --locked effects_` fails.
- [ ] **Step 3: implement.** The strings, the flow doc, the generator run (`node scripts/gen-gpui-strings.mjs`), `row_hint`,
  the row and the anchor.
- [ ] **Step 4: verify (Mac).**
  - Step 2's commands pass.
  - `--test settings_copy_anchors`, `--test settings_redesign` and `--test a11y` pass.
  - `node scripts/gen-gpui-strings.mjs --check` and `npm run check:copy` pass.
  - Commit (Step 6) and push.
- [ ] **Step 5: goldens (Linux).**
  - Pull. Run `--test voice_settings parity_voice_settings`, and every test from
    `grep -rln "voice-settings" clients/desktop/dilla-desktop/tests`.
  - If one fails **only** because the new row moved what is below it (`parity/references/linux/native/voice-settings-overlay-{off,on,unavailable}-2x.txt`
    and any PNG of Voice & audio), re-run it with `DILLA_PARITY_BLESS=1`. Look at the golden: the row sits under "Seasonal
    sounds" and has no icon. Re-run without bless and it passes. Any other difference is a Step 3 bug.
- [ ] **Step 6: commit.**
  - Mac: subject "settings: Seasonal effects in Voice & audio, off for one run".
  - Linux: `clients/desktop/parity/references/linux/native`, subject "parity: Voice & audio with Seasonal effects".
- [ ] **Step 7: docs shot (Linux).**
  - Run `npm run check:docs-shots`. For each stale Voice & audio shot (`voice-settings-section.png`, `voice-settings-overlay.png`):
    run `npm run docs:shots:desktop -- <name>`, look at it, then run `npm run check:docs-shots` and see it pass.
  - Commit `docs/user/screenshots/*.png`, subject "docs: the Voice & audio shots with Seasonal effects".

---

### Task B4: One shared toast for sounds and effects

**Model:** sonnet.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/seasonal/announce.rs` (`notice_key` arms; `turned_off_key`).
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/seasonal.rs` (`on_active`: `Parts.effects`;
  `turn_off_from_toast`: what was on goes off).
- Modify: `clients/desktop/strings/seasonal.ts`, `docs/design/flows/21-seasonal-sounds.md` (the toast section and `## Copy`),
  `strings.flow21.test.ts` (count 28, placeholders), generated `strings.rs`.
- Test: `announce.rs` unit tests, `clients/desktop/dilla-desktop/tests/seasonal.rs`.

**Interfaces:**
- New `seasonal.*` keys. The texts are spec §3 and §13.10 verbatim, with `{holiday}` written as `{theme}`:

  | key | English |
  |---|---|
  | `seasonal.toast.bothUntil` | `{theme} sounds and effects are on until {date}.` |
  | `seasonal.toast.bothToday` | `{theme} sounds and effects are on today.` |
  | `seasonal.toast.effectsUntil` | `{theme} effects are on until {date}.` |
  | `seasonal.toast.effectsToday` | `{theme} effects are on today.` |
  | `seasonal.toast.winter` | `It snows in Dilla until 6 January.` |
  | `seasonal.toast.bothTurnedOff` | `{theme} sounds and effects are off until {date}.` |
  | `seasonal.toast.effectsTurnedOff` | `{theme} effects are off until {date}.` |
  | `seasonal.toast.winterTurnedOff` | `Snow is off until {date}.` |

- `announce::notice_key(a: &Announcement, parts: Parts) -> Option<&'static str>`. Same signature, decided in this order:
  1. if `a.theme == Theme::Winter`: `parts.effects` gives `"seasonal.toast.winter"`, otherwise `None`;
  2. sounds and effects: `bothToday` for a single day, else `bothUntil`;
  3. sounds only: today/until, as now;
  4. effects only: `effectsToday`/`effectsUntil`;
  5. neither: `None`.
- `pub fn announce::turned_off_key(a: &Announcement, parts: Parts) -> Option<&'static str>`:
  - Winter with effects gives `winterTurnedOff`;
  - both give `bothTurnedOff`;
  - sounds only gives `"seasonal.toast.turnedOff"`;
  - effects only gives `effectsTurnedOff`;
  - neither gives `None`.
- `on_active`:
  - `Parts { sounds: <as now>, effects: crate::screens::effects::effects_on_at(today, cx) }`;
  - the toast's press closure captures `due` and `parts`;
  - `call_sounds_on` still gates only the sounds half.
- `turn_off_from_toast(window, a: &Announcement, parts: Parts, cx)`:
  - turns off each half that `parts` has on: first `voice_settings::seasonal::turn_off`, then `effects::prefs::turn_off`;
  - if every write worked, it shows `turned_off_key` with `{theme}` and `{date}` = the day after the later `off_through`;
  - if the sounds write failed, it shows the error toast `seasonal.toast.turnOffFailed`;
  - otherwise, if the effects write failed, it shows the error toast `effects.saveFailed`;
  - it shows one toast, never a success text after a failure.

- [ ] **Step 1: write the failing tests.**
  - `announce.rs`:
    - `notice_key_names_what_is_on` covers Christmas, Lucia and Winter against all four `Parts` combinations:
      - Christmas: both gives `bothUntil`, sounds gives `until`, effects gives `effectsUntil`, neither gives `None`;
      - Lucia: both gives `bothToday`, effects only gives `effectsToday`;
      - Winter: effects gives `winter` whatever `sounds` is, and `None` without effects.
    - `turned_off_key_names_what_went_off`: the same grid for `turned_off_key`.
  - `tests/seasonal.rs`:
    - The `app(…)` helper switches **effects off** (`effects::prefs::turn_off`) before the first activation, so every existing
      sounds-toast test keeps asserting the sounds-only text. Add a parameter `effects: bool`, which existing callers pass as
      `false`.
    - `the_toast_names_sounds_and_effects`: on 2027-12-24 with effects on, the toast reads "Christmas sounds and effects are
      on until 26 Dec."
    - `call_sounds_off_names_effects_only`: `TestInstance { call_sounds_on: false }` gives "Christmas effects are on until
      26 Dec."
    - `the_winter_toast_shows_once_per_winter`: on 2027-12-02 the toast reads "It snows in Dilla until 6 January.", and is
      recorded as `"winter:2027-12-01"`. On 2027-12-20, a new activation shows nothing.
    - `turn_off_both_from_the_toast`: on 2027-12-24, Turn off. Both `off_through`s are 2028-01-06, and the toast reads
      "Christmas sounds and effects are off until 7 Jan."
    - `turn_off_winter_from_the_toast`: on 2027-12-02 the toast reads "Snow is off until 7 Jan.", and the sounds switch is
      untouched (`None`).
    - `turn_off_both_with_a_refused_effects_write` (Review Focus 3): with `effects::prefs::RefuseWrites(true)`, the sounds are
      off, the effects are on, and the error toast reads "Seasonal effects could not be changed. Try again in Voice & audio."
    - `reduce_motion_hides_the_winter_toast_until_it_is_off` (Review Focus 4): Reduce motion on, 2027-12-02, activate. No
      toast, nothing recorded. Reduce motion off and activate again: the winter toast shows once.
    - `reduce_motion_names_sounds_only` (§13.11): on 2027-12-24, "Christmas sounds are on until 26 Dec."
  - `strings.flow21.test.ts`: 28 keys. Placeholders: `{theme}` and `{date}` in each `*Until` and `*TurnedOff` except
    `winterTurnedOff` (`{date}` only); `{theme}` in each `*Today`; none in `winter`.
- [ ] **Step 2: run and see them fail.**
  - `npm run cargo -- test -p dilla-desktop --lib --locked seasonal::announce` fails.
  - `npm run cargo -- test -p dilla-desktop --features automation --test seasonal --locked` fails.
  - `node --test clients/desktop/strings/strings.flow21.test.ts` fails.
- [ ] **Step 3: implement.** Add the arms, `turned_off_key`, the `on_active` and `turn_off_from_toast` changes, the strings and
  the flow-21 toast section, and add the examples "It snows in Dilla until 6 January." and "Snow is off until 7 Jan." to the
  flow doc. Run the generator.
- [ ] **Step 4: verify.**
  - Step 2's commands pass.
  - `--test toasts` passes, and `parity_app_toast` is unchanged.
  - `npm run cargo -- test -p dilla-desktop-ui --lib --locked toast` passes, and `toast.rs` has no diff.
  - `npm run check:copy` passes.
- [ ] **Step 5: commit.** Message: "seasonal: one toast for sounds and effects, and the winter toast".

---

### Task B5: The title-bar seasonal button and "Shake it off"

**Model:** sonnet.

**Files:**
- Modify: `clients/desktop/design/icons.ts`. Add Lucide **1.57.0** `snowflake` (children only, from
  `https://github.com/lucide-icons/lucide/tree/1.57.0/icons/snowflake.svg`) with its SHA-256 line in the header.
- Modify (generated by `node scripts/gen-gpui-tokens.mjs`): `clients/desktop/dilla-desktop-ui/src/icon_names.rs` and
  `clients/desktop/dilla-desktop-ui/assets/icons/snowflake.svg`.
- Modify: `clients/desktop/dilla-desktop/src/screens/effects/mod.rs` (`button`, `icon_of`, `can_shake`, `shake_off`),
  `src/screens/effects/sim/shake.rs` (`COMMAND`), `src/screens/effects/layer.rs` (a queue of command knocks, stepped in the frame).
- Modify: `clients/desktop/dilla-desktop/src/screens/titlebar.rs`. Changes:
  - add `pub struct SeasonalButton { pub icon: IconName, pub on: bool }`;
  - add `TitlebarModel.seasonal: Option<SeasonalButton>` and `TitlebarHandlers.on_seasonal: super::shell::Action`;
  - add `fn seasonal_button(..)`, the first child of `end`, before the bell.
- Modify: `clients/desktop/dilla-desktop/src/screens/shell.rs`. Changes:
  - fill the model and the handler at `TitlebarModel {` (~l.2565);
  - the handler calls `effects::prefs::turn_on`/`turn_off`, and on `Err` calls
    `show_error_toast_in(Some(window_id), t("effects.saveFailed"))`;
  - add `Navigate::ShakeItOff => { effects::shake_off(self.window_id, cx); NavOutcome::Done }` in `open_target`.
- Modify: `clients/desktop/dilla-desktop/src/screens/search/mod.rs`. Add `Navigate::ShakeItOff` ("The 'Shake it off' action:
  four knocks of the window's snow"). The palette's `Inputs` gets `shake: effects::can_shake(wid, cx)`.
- Modify: `clients/desktop/dilla-desktop/src/screens/search/providers.rs`. Add `Inputs.shake: bool`. In `actions()`, while
  `inputs.shake`, add the item `("shake", t("effects.command.shake"), None, IconName::Snowflake, "snow shake winter seasonal", Navigate::ShakeItOff)`.
  Add the field to the tests' `Inputs` literals (l.~505, ~726) and to `search/mod.rs` l.~519.
- Modify: `docs/user/getting-started.md` ("### In December Dilla snows a little"), `README.md` (the "Winter snow" row).
- Test: `clients/desktop/dilla-desktop/tests/effects.rs`, `tests/search.rs`, `screens/effects/sim/shake.rs` unit tests,
  `dilla-desktop-ui` icon test.

**Interfaces:**
- `pub fn effects::button(cx: &App) -> Option<(Scene, bool)>` = `season(cx).filter(|_| !reduced(cx)).map(|s| (s, prefs::is_on(cx)))`.
  It is shown for the whole season, on or off, and hidden under Reduce motion.
- `pub fn effects::icon_of(scene: Scene) -> IconName`, with `Scene::Winter → IconName::Snowflake`.
- `pub fn effects::can_shake(window: WindowId, cx: &App) -> bool` = the window has a layer `&& mode(cx) == Mode::Moving`.
- `pub fn effects::shake_off(window: WindowId, cx: &mut App)`. It queues `sim::shake::COMMAND` on that window's layer and wakes
  it. A paused layer does nothing (A5 ruling).
- `pub const sim::shake::COMMAND: [(f32, Knock); 4]` =
  `[(0.0, Knock { share: 0.6, push: 3.2 }), (110.0, Knock { share: 0.6, push: -3.2 }), (230.0, Knock { share: 0.6, push: 3.2 }), (350.0, Knock { share: 0.6, push: -3.2 })]`.
  These are from `seasons.reference.js` l.628: §8.3's "110 to 120 ms apart, alternating". The window does not move.
- The button:
  - `interactive(div().id("topbar-seasonal")).a11y(Role::Button, t("effects.row.label")).toggled(on)`, with the tooltip
    `t("effects.row.label")`, `tab_index(0)` and the focus ring;
  - glyph `css::BUTTON_GLYPH` in a `css::BUTTON` square;
  - on: `color::ACCENT` on `color::ACCENT_SOFT`; off: `color::FG_2` on no background (`seasons.reference.js` l.624);
  - `bounds_probe("topbar-seasonal")` under `automation`;
  - it is never a ledge (the top bar is a snow-free region).

- [ ] **Step 1: write the failing tests.**
  - `shake.rs`, `the_command_is_four_alternating_knocks`: the four delays are 0, 110, 230 and 350; each gap is in [110, 120];
    every share is 0.6; the push signs alternate, starting positive.
  - `tests/effects.rs`:
    - `the_seasonal_button_shows_only_in_the_season`: on 2026-12-24, `debug_bounds("topbar-seasonal")` is `Some`, and the
      a11y node is a Button named "Seasonal effects" with toggled true. On 2026-11-30 and with no date, it is `None`.
    - `the_button_toggles_seasonal_effects`: a click turns it off (`prefs::is_on == false`, the layer is gone, the button still
      shows with toggled false); another click turns it on again (a layer exists).
    - `the_button_and_the_switch_agree`: after the switch in Voice & audio is turned off, the button reads toggled false.
    - `a_refused_button_write_shows_the_error`: with `RefuseWrites(true)`, a click leaves the button on and shows the error toast
      "Seasonal effects could not be changed. Try again in Voice & audio."
    - `no_button_or_command_under_reduce_motion` (Review Focus 4): with `snow_with(.., reduce: true)` on 2026-12-24, there is no
      `topbar-seasonal`, and `can_shake` is false.
    - `shake_it_off_knocks_four_times`: seed, run frames until a pile on the link card is over 4 px, call `effects::shake_off`,
      and then run frames 16 ms apart. Read the layer's knock counter, a test hook next to `layer::frames`. It reads 1 after
      the first frame, at most 3 until 350 ms have passed, and 4 after `frames(vcx, 16, 30)`. The pile's total is below its
      start.
    - `shake_it_off_does_nothing_while_paused`: `set_hidden`, `shake_off`, resume. The pile is unchanged.
  - `tests/search.rs`:
    - `shake_it_off_is_listed_only_while_it_snows`: on 2026-12-24 with motion forced, "shake" lists `act:shake` labelled
      "Shake it off". With no date, or with the switch off, it is not listed.
    - `choosing_shake_it_off_closes_the_palette`: Enter on it gives `NavOutcome::Done`, and the palette closes.
  - `dilla-desktop-ui`: `the_snowflake_icon_is_vendored`: `IconName::Snowflake` resolves to `icons/snowflake.svg`. It is covered
    by `scripts/gen-gpui-tokens.test.mjs`.
- [ ] **Step 2: run and see them fail.**
  - `npm run cargo -- test -p dilla-desktop --lib --locked effects::sim::shake` fails.
  - `npm run cargo -- test -p dilla-desktop --features automation --test effects --test search --locked seasonal_button shake_it_off button_ no_button`
    fails.
- [ ] **Step 3: implement.** The icon (`node scripts/gen-gpui-tokens.mjs`), the effects functions, the layer queue (each
  frame applies the knocks whose time has come through `piles.knock_all(k.share, k.push, ..)` and `throw_knocked`), the
  title-bar button, the shell wiring and the palette item.
- [ ] **Step 4: verify (Mac).**
  - Step 2's commands pass, and the whole of `--test effects --test search --test shell --test a11y --test seasonal` passes.
  - `node --test scripts/gen-gpui-tokens.test.mjs` passes.
  - `npm run cargo -- test -p dilla-desktop-ui --lib --locked icon` passes.
  - Commit and push.
- [ ] **Step 5: goldens unchanged (Linux).** Pull, then run the parity tests with the top bar and the palette, from
  `grep -rln "topbar\|palette" clients/desktop/dilla-desktop/tests`. Expected: **PASS with no bless**, because a test build has no
  date. Any difference is a bug, not a re-bless.
- [ ] **Step 6: user docs.**
  - Rewrite "### In December Dilla snows a little" in `docs/user/getting-started.md`. Keep the existing text and add:
    - the "Seasonal effects" switch in Voice & audio › Sounds, which turns snow off until 7 January;
    - the snowflake button in the top bar;
    - "Shake it off" in Ctrl+K / ⌘K;
    - the one toast "It snows in Dilla until 6 January." with Turn off;
    - that Reduce motion hides both the button and the toast's effects part.
  - The README "Winter snow" row says the same in one sentence.
  - `npm run check:docs` and `npm run check:copy` pass.
  - There is no new shot: a shot would draw random snow.
  - Commit: "docs: winter snow's switch, toast, button and command".
- [ ] **Step 7: macOS UI script check** (Review Focus 5). Read `scripts/desktop-gpui-mac-ui.sh` for top-bar or bottom-right
  targets and AX counts. If a step could hit the toast or the new button, make it wait for or dismiss the toast (by its
  `seasonal.toast.turnOff` text), and commit "ci: the mac UI script tolerates the winter toast and button". Note in the PR
  description that the first mac-ui run is to be watched.
- [ ] **Step 8: show Jonas.** On dilla-mbp, run a debug build with `DILLA_SEASONAL_DATE=2026-12-24`. Show:
  - the button on and off;
  - the Voice & audio row;
  - the shared toast;
  - "Shake it off" from ⌘K.
  Send shots and a short recording. Wait for his reaction before the PR.

---

## Spec coverage

| Spec | Task |
|---|---|
| §2 calendar, winter lowest, the December sequence, 1 Apr 2029, debug override drives both | B1 |
| §3 switch, `effects_off_through`, runs include winter, "off until" in the row | B2, B3 |
| §3 one toast: both, one, single-day, winter once, all sounds-toast rules | B4 |
| §8.3 "Shake it off", only while an effect is on, four knocks 0.6 | B5 |
| §9 Reduce motion = Off (and no button or command); goldens with the setting off | B1 (mode), B4, B5 |
| §10 strings | B1 (theme name), B3, B4 |
| §11 resolver vectors; `effects_off_through` vectors; toast texts; client "setting off creates no layer"; "the command exists only while an effect is on" | B1, B2, B4, B2, B5 |
| §13.3 two switches, one toast; §13.7 title-bar button; §13.9 sounds vectors change; §13.10 turn-off lines; §13.11 reduced motion names sounds only | B2–B4; B5; B1; B4; B4 |

## Questions for Jonas (block only B3's copy and B5's button visibility; the plan proceeds with the recommendations)

1. **Lucia, Christmas and New Year while Phase C is parked:** (a) it keeps snowing on those days, or (b) no effect on those
   days. Recommended: (a).
2. **The row hint while off:** (a) mirror the sounds row ("Off for this holiday. On again from 7 Jan."), or (b) the spec's
   "off until 7 Jan". Recommended: (a).
3. **The row hint while on:** (a) the spec's "Snow in December, and something small on holidays. Never covers what you read.",
   or (b) "Snow from 1 December to 6 January. Never covers what you read." until Phase C ships. Recommended: (b).
4. **New copy:** `effects.saveFailed` "Seasonal effects could not be changed. Try again in Voice & audio."; the button's
   name "Seasonal effects"; `seasonal.theme.winter` "Winter" (never shown). Approve, or reword.
5. **The title-bar button under Reduce motion:** (a) hidden, or (b) shown so it can still be toggled. Recommended: (a).

## Jonas answers (2026-12-19, binding)

1. Lucia, Christmas and New Year show plain winter snow while Phase C is parked (option a). The effects resolver falls back to Winter on any day inside 1 Dec - 6 Jan.
2. The off-state hint matches the sounds row, "On again from {date}." (my ruling, for consistency).
3. The on-state hint is exactly: "Winter: 1 December – 6 January." (en dash).
4. Approved as written: "Seasonal effects could not be changed. Try again in Voice & audio." The title-bar button name is "Seasonal effects".
5. The title-bar button is hidden under Reduce motion.
