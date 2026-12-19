# Settings redesign: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to carry out this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild desktop Settings to Claude Design's return. That means:
- two side-column lists (You, or one server) with an audience switch;
- grouped roving nav and in-frame search;
- one row family and a floating draft bar with per-row "Saved";
- the merged and moved sections, visible actions and the roles accordions;
- loss of no setting value, keyboard path or accessible name.

**Architecture:**
- **UI crate.** `dilla-desktop-ui/src/components/settings/` gains these parts, all in GPUI and all reading `tokens.rs`:
  - the row family: `row.rs`, `group.rs` and `states.rs`;
  - the frame parts: `frame.rs`, `nav.rs`, the draft bar in `footer.rs`, and the accordion `accordion.rs`.
- **App crate.**
  - The section map lives in `router.rs`, `slots.rs`, `server_settings/model.rs` and `search/settings_index.rs`.
  - Both hosts share one `Workspace<Dest>`: `settings_host.rs` and `server_settings/view.rs`. Slot sections (Roles,
    Bot, Music) then get the draft bar too.
  - Each section is rebuilt in its own screen module on the new components.
  - A per-row Saved/failed store, `screens/settings_status.rs`, carries the "a choice saves at once" model.
- **Strings.** Every new or changed string lives in one new module, `strings/settingsRedesign.ts`, pinned by a new flow
  doc and its byte test.

**Tech stack:**
- Rust 2024: GPUI (gpui-pre 0.3.12), the crates `dilla-desktop`, `dilla-desktop-ui` and `dilla-client`, and the
  `automation` test feature;
- TypeScript string modules, tested with `node --test`;
- parity goldens (`clients/desktop/parity`).

**Spec:** `docs/superpowers/specs/2026-12-17-settings-redesign-design.md`, approved 2026-12-17. Jonas's decisions in
it override the design return.
- Design authority: `docs/design/settings-redesign/` (`README.md`, `METRICS.md`, `prototypes/*.html`,
  `shots/*.png`). Where `METRICS.md` and a prototype differ, METRICS wins.
- Code inventory: `docs/design/settings-handoff/README.md`, a snapshot of alpha.42.

**Versions:**
- The latest desktop release is 0.2.0-alpha.42 (wire 10). This ships as **desktop 0.2.0-alpha.43**. It is client
  only, with no wire change and no server release.
- The PR waits until alpha.42 is published.

---

## Global constraints

Every task follows these. A task's own text never relaxes them.

### Binding measurements (METRICS.md, verbatim; CSS px = GPUI px)

**Frame**
- Settings surface: whole window, fill `bg`.
- Frame: max width 1280, full height, centred.
- Grid: two columns, 240 then the rest.
- Side column: width 240, full height, 1 px `hairline` right border.
- Content pane: fills the rest and scrolls vertically.
- Content padding: top 36, **left 44**, **right 96**, **bottom 110**.
- Content column: max width **720**; wide sections **920**. Left aligned in the pane, never centred.
- Wide sections: Channels, Members, Roles, Bans, Moderation log.
- Close button: 36 × 36 circle, 1 px `hairline-2`, fill `bg`, 16 px icon, at **top 22, right 16** of the frame. It does
  not scroll.
- "ESC" caption: `text-chip` 9.5, tracking 0.08em, `fg-3`, centred 4 below the button.
- Return to call bar:
  - max width 720, padding 8 / 8 / 8 / 12, radius 8, 1 px `ok-border`, fill `ok-soft`;
  - the first thing in the pane, with **20** between it and the header;
  - it scrolls with the content.
- Draft bar:
  - height 52, padding 10 / 10 / 10 / 16, radius 10, 1 px `hairline-2`, fill `surface-2`, shadow s2;
  - fixed to the frame: **bottom 20**, left 284 (the column's left edge), right at least 40, max width 720.
- Narrow window (below 860 px wide):
  - content padding 28 / 64 / 110 / 24;
  - the Profile preview drops under the form;
  - a row's control wraps under its text;
  - the draft bar's left becomes 264 and its right 20.

**Side column**
- Padding **20 top, 12 sides, 12 bottom**. Blocks are stacked with a **12** gap: identity, audience switch, search,
  list, version line.
- Identity:
  - min height 36, padding 0 / 6;
  - avatar 32 × 32 (circle; a server's has radius 9 and fill `accent`), then a 10 gap;
  - name 13 / 600 over handle 11 `fg-2`;
  - a server name is DM Serif Display Italic 17.
- Audience switch:
  - height **32**, radius 7, 1 px `hairline-2`, fill `bg-2`;
  - two equal buttons, 26 high, radius 5, 2 apart, label 11.5 centred;
  - chosen: fill `surface-hi`, 1 px inset `hairline-2`, weight 600.
- Search field:
  - height **32**, radius 6, 1 px `edge`, fill `surface-2`, text 12;
  - 13 px icon 10 from the left; text starts 32 from the left; 10 right padding.
- List: items with a **2** gap.
- Version line (You only): 1 px `hairline` top border, **10** above the text, `text-meta` 10.5 `fg-3`.
- Group heading: `text-micro` 10 / 600, uppercase, tracking 0.12em, `fg-3`. Padding **14 top, 10 sides, 6 bottom**;
  the first heading has 4 top.
- Item:
  - height **32**, radius 6, padding 0 / **10**;
  - 15 px icon, **10** between icon and label, label `text-sm` 12.5 `fg-2`;
  - hover: fill `bg-2`, label `fg`;
  - current: fill `surface-hi`, label `fg` 600, plus a bar 2 wide in `accent`, radius 2, at the left edge, **7 from top
    and bottom**.
- Rule before the danger item: 1 px `hairline`, margin 10 / 6. The danger item's label and icon are `danger`.
- Search result: padding 7 / 10, two lines (label 12.5 over breadcrumb 10.5 `fg-3`), line height 1.35.
- Results heading: styled as a group heading.

**Header and groups**
- Crumb: `text-micro` 10 / 600 uppercase, tracking 0.12em, `fg-3`.
- Title: `text-heading` 20 / 700, line height 28, **4** under the crumb.
- Intro: `text-ui` 12, line height 18, `fg-2`, max width 560, **4** under the title. Every section has an intro.
- Spacing:
  - header to first group **22**;
  - group to group **28**;
  - heading to card **8**;
  - heading to note 6, then note to card **10**;
  - card to card in one group **12**.
- Group heading line: min height 22; `text-micro` 10 / 600 uppercase `fg-2`. A right slot (count 11 `fg-2`, select or
  button) sits on the same line, 8 between its parts.
- Note: 11.5, line height 17, `fg-2`, max width 600.
- Card: fill `surface`, 1 px `hairline-2`, radius 10.
- Footnote: 11.5 / 17, `fg-2`, max width 600, **10** under the card.
- Banner in a section: **16** above, padding 10 / 12, radius 8, 14 px icon, 10 gap, text 12 / 18.

**Rows**
- Row: min height **58**; padding **13 top and bottom, 16 sides**; items vertically centred.
- 1 px `hairline` between rows of a card.
- Text block to control: **20**.
- Label: `text-sm` 12.5 / 600 `fg`. Tags sit on the label line, 8 from the label.
- Label to hint: **2**. Hint: 11.5 / 17, `fg-2`, max width 460.
- Controls in a row: **8** apart, right aligned.
- "Saved" slot:
  - 11 `ok`, with an 11 px check and a 5 gap;
  - **8** left of the control;
  - fades in over 220 ms and shows about 1.8 s.
- Leading picture: 20 before the text block. Avatar 32; profile picture 44; server icon 44 (radius 12); emoji tile 32
  (radius 8).
- Row variants:
  - Stacked: padding **14 / 16 / 16**, **10** between the text and the full-width control.
  - Tight (Channels): min height 46, padding 8 / 10 / 8 / 16, label weight 400.
  - Action-only: padding 12 / 16, button left aligned.
- A label with a one-line hint is about 65 high; a label alone is 58.

**Controls**
- Toggle:
  - **36 × 20**, fully rounded;
  - off: `hairline-2` with a 1 px inset `edge`; on: `accent`;
  - knob 16, white, 2 from the edge, travels 16 in 150 ms.
- Segmented:
  - **30** overall (2 + 26), radius 7, 1 px `hairline-2`, fill `bg-2`;
  - option: 26 high, radius 5, padding 0 / 11, label 11.5 `fg-strong`, 2 between options;
  - chosen: `accent`, label `accent-ink` 600.
- Select:
  - **34** high, radius 6, 1 px `edge`, fill `surface-2`, text 12.5;
  - padding 0 / 30 / 0 / 10, 12 px chevron 10 from the right;
  - widths used: 150, 160, 170, 220.
- Text field: **38** high, radius 6, 1 px `edge`, fill `surface-2`, text 13, padding 0 / 12, placeholder `fg-3`.
- Small field: **32** high, text 12.5, padding 0 / 10. The releases name field is 150 wide; the reaction field is 72.
- Textarea: padding 9 / 12, line height 1.5, 3 rows, resizes vertically.
- Buttons:
  - **30** high, radius 6, padding 0 / 12, label 11.5, 13 px icon with a 7 gap;
  - default: `surface-2` with 1 px `hairline-2`, hover `surface-hi`;
  - primary: `accent`, label `accent-ink` 600, hover `accent-2`;
  - ghost: no fill or border, label `fg-strong`, hover `surface-hi`;
  - danger: no fill, 1 px `danger-border`, label `danger`, hover `danger-soft`.
- Icon button: **30 × 30** with a 14 px `fg-2` icon. The delete variant turns `danger` on `danger-soft` on hover.
- `⋯` button: 30 × 30 with a 15 px icon.
- Slider: track **180**, accent fill; readout 52 wide, right aligned, 11.5 tabular, 10 from the track.
- Keycap: **22** high, min width 22, padding 0 / 6, radius 4, 1 px `control-edge-key` with a 2 px bottom edge, text 11;
  4 between keycaps.
- Tag:
  - about 18 high: 9.5 / 600 uppercase, tracking 0.08em, padding 1 / 6, radius 3;
  - neutral: 1 px `hairline-2`, `fg-2`;
  - tinted pairs: `accent-tag` + `accent-2`, `ok-tint` + `ok`, `danger-soft` + `danger`, `warn-tint` + `warn`.
- Chip (a role): **22** high, fully rounded, padding 0 / 9, 1 px `hairline-2`, text 11, an 8 px dot and a 6 gap.
- Status pill: **22** high, padding 0 / 9, text 11, a 6 px dot and a 6 gap. Live: `ok` text and dot, 1 px `ok-border`.
- Colour swatch:
  - **22 × 22**, radius 6, 8 between swatches;
  - chosen: a 2 px `surface` gap, then a 2 px `accent` ring;
  - "no colour": 1 px `edge` with a 12 px ban icon.
- **Focus ring: 2 px `accent`, no offset, on every control** (`metrics::focus_ring()`).

**Accordions (Roles)**
- Accordion: `surface`, 1 px `hairline-2`, radius 10, **8** between accordions.
- Header:
  - a button, full width, min height **48**, padding 0 / 16, **10** between chevron, title and summary;
  - chevron 14 `fg-2`, pointing right when closed and down when open; it turns in 150 ms;
  - title 12.5 / 600;
  - summary 11 tabular `fg-2`, right aligned.
- The body starts with a 1 px `hairline` rule.
- "Permissions" bar: 22 above, 8 below.
- Editor header: dot 10, name 14 / 600, then Move up, Move down and Delete role, 8 apart, with **12** under it.
- Roles layout: list **220**, editor the rest, **24** apart.
- Role list item: **38** high, padding 0 / 12, 9 px dot, 10 gap, count 11 `fg-3`. Current: `surface-hi`, 600, and a
  2 px inset `accent` bar.

**Floating parts**
- Dialog:
  - width **420** (never more than the window minus 40), padding **20**, radius 12, 1 px `#252A33`, `surface-2`,
    shadow s3;
  - title 14 / 700; body 12 / 18 `fg-2`; **10** between parts;
  - field label 11 `fg-2`, 6 above the field;
  - buttons **18** above, right aligned, **8** apart, confirm rightmost, cancel ghost.
- Menu:
  - min width **190**, padding **6**, radius 8, 1 px `#252A33`, `surface-2`, shadow s1;
  - placed at **top 34** under its button, right edges aligned;
  - item **30** high, padding 0 / 10, radius 5, text 12;
  - rule: 1 px `hairline`, margin 4 / 2.

**Section layouts**
- Profile: form plus a preview card of **248**, 24 apart. The preview has a band 52 high and a picture 44 overlapping it
  by 22 with a 4 px `surface` ring.
- Notifications: the Server select (170) sits in the Servers heading line.
- Members and Bans: search **260** and the count, 12 apart, 18 under the header.
- Moderation log: the Segmented 18 under the header; the table card 12 under it.
- Tables: cell padding **10 / 16**, header cells `text-micro` uppercase `fg-2`, numbers right aligned and tabular.
- Danger zone: group heading in `danger`; card border `danger-border`.

**Motion**
- Toggle knob and accordion chevron: 150 ms, `cubic-bezier(.16, 1, .3, 1)` (`motion::EASE_OUT`).
- "Saved" fades in and out over 220 ms.
- Hover has no transition.
- **Reduced motion: all 0 ms** (`cx.reduce_motion()`).

### Rules the code already enforces (keep them green)

**Pixels**
- No `px(<digit>)` literal under `dilla-desktop/src/screens/`. The test `no_window_coordinates_in_screens` checks this,
  and `screens-px-baseline.txt` is never raised.
- New sizes are tokens:
  - add them to `clients/desktop/design/tokens.ts` under a new `settings` group;
  - run `node scripts/gen-gpui-tokens.mjs` to write `dilla-desktop-ui/src/tokens.rs`;
  - or keep them as UI-crate constants.
- Generated files (`tokens.rs`, `strings.rs`) are never hand-edited.

**Strings**
- Every visible or spoken string goes through `t(key)`.
- New keys go only in `clients/desktop/strings/settingsRedesign.ts`, written in Task 1 and grown only by Task 21.
- After a string change:
  - regenerate with `node scripts/gen-gpui-strings.mjs`;
  - check with `node scripts/gen-gpui-strings.mjs --check`;
  - run `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`;
  - run `npm run check:copy`.
- Copy style: Sentence case, "Dilla" capitalised, "…" not "...", typographic apostrophes as in the prototypes, and no
  `FORBIDDEN` words (`scripts/check-ui-copy.mjs`).

**Encryption and search**
- Encryption stays silent. It is named only for the recovery key, devices, sign-in and safety numbers.
- No value, name, key, code or E2EE text ever enters the search index or a log line.

**Accessibility**
- Keyboard first: every control is reachable by Tab.
- Lists use the existing `Roving::List`.
- Every icon-only control has a name.
- Every new row needs `Tree::lint` to stay clean in `tests/a11y.rs`.

### Build, test and git (house rules)

**Cargo**
- Run cargo through the wrapper: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- <args> --locked`.
- One cargo command at a time. Never `cargo clean`.
- Task test commands below are written as `npm run cargo -- test …`, always with the prefix above.
- Before a build, check `df -h /home`.
- After each task, run `npm run target:cap` and `bash /home/thim/.cache/dg/prune-dg.sh`.

**App tests**
- Form: `npm run cargo -- test -p dilla-desktop --features automation --test <file> --locked`.
- UI crate tests: `npm run cargo -- test -p dilla-desktop-ui --locked <filter>`.
- Each task writes its tests in **its own new test file** (named in the task), so parallel tasks never edit one test
  file. Shared test files (`settings_host.rs`, `server_settings.rs`, `user_settings.rs`) are edited only by the task
  that names them.

**Git**
- Stage: `git add <paths>`.
- Commit: `git commit -s --only <paths> -F /home/thim/.cache/dg/<plan-task>.msg`.
- The message ends with:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG
  ```

- Never `&&` chains, `git add -A`, `git stash`, or `--no-verify`.

**Pre-push and failures**
- Before any push, run `npm run ci:local`.
- On CI, act on the first failing job.

### Rulings this plan makes

- **R1 New keys, not overrides.**
  - Changed copy gets a new key in `settingsRedesign.ts`, and the section switches to it.
  - Old keys stay where an older flow doc (`docs/design/flows/08`, `09`, `14`, `17`) pins them, so those flow tests
    and their pair counts are untouched.
  - Task 21 deletes old keys that no code uses and no flow doc pins.
  - This keeps `desktopOverrides.ts` out of every parallel task.
- **R2 One workspace type.**
  - `ServerSettingsView` drops `Workspace<Leave>` for the host's `Workspace<Dest>`: `Dest::Close` replaces
    `Leave::Close`, and `Dest::Section(SectionId::User(_))` replaces `Leave::User`.
  - `SlotCx.workspace` is then `Some` in both hosts.
- **R3 Ctrl+K and Ctrl+/ rows.**
  - Ctrl+K reads "Open search" (today `signalSettings.keyboard.search` "Search").
  - Ctrl+/ reads "Open search (alternate key)" (spec decision 7; today `searchSlash` "Open search").
  - "Open settings" Ctrl+, is a new row (the binding is in `screens/shell/keys.rs:81`).
- **R4 Overview and Music drafts.**
  - Overview's Inactive timeout is part of the Overview draft (spec decision 5).
  - Music's rows share one section draft.
  - The return's "immediate" for both is void.
- **R5 Access loss.**
  - Today `follow_access` (`server_settings/view.rs:254`) clears the workspace, so the lost section's draft goes, and
    announces the loss once. That is kept.
  - The banner is added, shown once per loss alongside that announcement.
- **R6 Old routes.**
  - `/settings/sync` opens Devices & sync at the Sync group.
  - `gifs` opens Emoji & GIFs at GIFs.
  - `welcome` and `joinRoles` open New members at their groups.
  - Saved links and the palette's old `set:` ids keep working.
- **R7 No-server switch.** With no server open (DMs or home), the switch shows only "You". The server tab is not drawn,
  and the tablist then has one tab. *Open question O2.*

---

## Review focus

Reviewers check these five first. Each has a named test in the task that owns the code.

1. **Draft guard with the new Save bar.** Every way out with a dirty draft must ask "Discard unsaved changes?" first:
   - a nav item, the close button, Esc, the audience switch, a search result, a "Voice & audio" or "Open Bot" link
     button, and a `settings:` route.
   - Profile no longer autosaves after 700 ms.
   - Slot sections (Roles name, Bot capabilities, Music) now attach to the workspace.
   - Tests:
     - `every_way_out_of_a_dirty_draft_asks_first` (Task 5);
     - `profile_waits_for_save_and_never_autosaves` (Task 7);
     - `role_name_draft_holds_the_switch_to_another_role` (Task 18);
     - `bot_capabilities_draft_asks_for_step_up_on_save` (Task 20).
2. **Search never indexes values or secrets.**
   - The index is static data: labels and keywords from `t()`, sections and anchors.
   - The test fills a fixture with a display name, a server name, a Giphy key, an invite code, a backup code, a
     recovery key, a device name and safety-number digits. It then asserts that every one of them gets 0 results in
     the frame and in the palette, and that no log line holds the query.
   - Tests:
     - `search_finds_no_values_or_secrets` (Task 6);
     - `every_anchor_resolves_and_none_is_a_value` (Task 21).
3. **Permission-gated server sections, and groups that hide when empty.**
   - A member sees Members, Self-service roles and Leave server, under People (and the danger rule); Server, Bot and
     Moderation are not drawn.
   - Search returns no server section the person may not open.
   - Tests:
     - `nav_follows_access_and_hides_empty_groups` (Task 4);
     - `server_results_follow_access` (Task 6);
     - `member_sees_people_and_leave_only` (Task 5).
4. **Access-changed fallback.**
   - When the open section is lost, the frame moves to the first section still allowed and draws the info banner once
     at its top.
   - The loss is announced politely, once.
   - The lost draft is cleared (R5).
   - A second render or a re-grant does not repeat the banner.
   - Test: `losing_access_moves_on_with_one_banner` (Task 5).
5. **Screen-reader names for the audience switch and the accordions.**
   - The switch is `Role::TabList` named "Whose settings". Its two `Role::Tab`s are "You" and the server name, with
     selected state.
   - An accordion header is a `Role::Button` named "{title}, {summary}", for example "Moderation, 0 of 11 on", with
     `aria_expanded`.
   - Rows of a closed group are absent from `tab_walk`.
   - Tests:
     - `audience_switch_is_a_named_tablist` (Task 3);
     - `accordion_header_names_title_and_summary_and_expands` (Task 18).

---

## Parallelism map

| Wave | Tasks | Parallel |
|---|---|---|
| 1 Frame and shared parts | 1, 2, 3, 4, 5, 6 | **1, 2, 3, 4 in parallel** (disjoint files). 5 after 1–4. 6 after 5. |
| 2 You sections | 7, 8, 9, 10, 11, 12, 13 | Chain **7 → 8 → 11**, since all three edit `user_settings/section.rs`; 11 also waits for 10. **9, 10, 12 and 13 in parallel** with that chain and with each other. |
| 3 Server sections | 14, 15, 16, 17, 18, 19, 20 | Chain **14 → 15 → 16**, since all three edit `server_settings/body.rs` and `body/draw.rs`. **20 after 15**, because it needs `releases_row`. **17, 18 and 19 in parallel** with the chain. |
| 4 Finish | 21, 22, 23 | 21, then 22 (goldens need final copy), then 23 (docs need the goldens). |

Waves 2 and 3 may overlap: wave 3 needs only wave 1.

---

## Wave 1: frame and shared components

### Task 1: strings for the whole redesign

**Files:**
- Create:
  - `clients/desktop/strings/settingsRedesign.ts`, holding every new key below;
  - `docs/design/flows/19-settings-redesign.md`, with a "## Copy" section listing every key as `` `key='value'` ``;
  - `clients/desktop/strings/strings.flow19.test.ts`.
- Modify:
  - `clients/desktop/strings/en.ts`: spread `settingsRedesign`;
  - `scripts/gen-gpui-strings.mjs`: nothing, unless the module list is explicit (check it);
  - `clients/desktop/dilla-desktop/src/strings.rs`, regenerated.

**Interfaces:**
- Consumes: the copy tables in design `README.md` §6, §7 and §9, plus the prototype copy.
- Produces: keys under `settingsRedesign.*`. Every later task uses only these, through `t()`. The groups are:

**Nav and frame**
- `nav.group.{account,app,privacy,support,server,people,bot,moderation}`:
  - "Account", "App", "Privacy & safety", "Support";
  - "Server", "People", "Bot", "Moderation".
- `nav.{devicesSync,voiceAudio,emojiGifs,newMembers,safetyNumbers,about,ownership,leave}`:
  - "Devices & sync", "Voice & audio", "Emoji & GIFs", "New members";
  - "Safety numbers", "About & updates", "Ownership", "Leave server".
- Audience switch:
  - `audience.label` "Whose settings";
  - `audience.you` "You".
- Server identity:
  - `identity.server` "Server settings · {role}";
  - `identity.role.{owner,moderator,member}`.
- `version.line` "Dilla {version}".
- Search:
  - `search.placeholder` "Search settings";
  - `search.results.one` "1 result" and `search.results.other` "{n} results";
  - `search.empty` "No matching settings. Try a setting name, such as notifications or voice.";
  - `search.crumb.you` "You / {section}";
  - `search.crumb.server` "{server} / {section}".
- Draft bar:
  - `draft.unsaved` "Unsaved changes";
  - `draft.saving` "Saving…";
  - `draft.saved` "Saved";
  - `draft.failed` "Changes could not be saved. Try again.".
- Row status:
  - `row.saved` "Saved";
  - `row.failed` "Couldn’t save that. It is back to {previous}.";
  - `row.retry` "Try again";
  - `row.actions` "Actions for {name}".
- Return to call:
  - `call.bar` "In a call in {channel}";
  - `call.return` "Return to call".
- `access.changed`: the info banner sentence. Copy it from `prototypes/server-settings.html`, states panel; see O4.

**States**
- `state.loading.{devices,bans,members,invites,log,welcome}` "Loading devices…" and so on;
- `state.couldNotLoad.{bans,…}` "Could not load the ban list." and so on;
- `state.retry` "Try again".

**Per-section intros, group headings, notes, row labels and hints, and empty states**

The text is taken verbatim from §6 and the prototypes. Each item lists its section and the key names. The prototypes
can be dumped with `/tmp/claude-1000/s/733882895697/scratchpad/extract.py`, or read by hand.

- Sign-in:
  - `signin.intro` "Password and second factors for new devices.";
  - `signin.group.{password,factors}`;
  - `signin.factors.note` "You need at least one. Changing any of these asks you to confirm it is you first.";
  - `signin.passkeyOff` "This Dilla instance doesn’t allow passkeys.";
  - `signin.newCodes.body` "Your {count} remaining codes stop working at once.".
- Devices & sync:
  - `devices.intro` "Every device that holds your keys, and what follows you between them.";
  - `devices.group.{this,other,sync}`;
  - `devices.other.note` "Removing a device signs it out everywhere and needs your recovery key.";
  - `devices.meta` "Active now · {id}";
  - `devices.rename` "Rename";
  - `devices.renameNamed` "Rename {name}";
  - `sync.label` "Sync";
  - `sync.on` and `sync.off` (tag text);
  - `sync.offHint` "Your settings, read positions, blocks and verifications stay on this device.".
- Notifications:
  - `notify.group.{servers,device}`;
  - `notify.server` "Server";
  - `notify.mode` "Notify me for";
  - `notify.moved` "Call sounds and ringing moved to Voice & audio, where your speakers are chosen.";
  - `notify.movedLink` "Voice & audio".
- Voice & audio:
  - `voice.intro`;
  - `voice.group.{devices,mic,processing,sounds,overlay}`;
  - `voice.inputVolume` "Input volume";
  - `voice.outputVolume` "Output volume";
  - `voice.inputHint` "Your microphone";
  - `voice.outputHint` "Your speakers or headphones. Dilla’s sounds play here too.";
  - `voice.micTest` "Microphone test";
  - `voice.micTestHint` "…Your voice plays back, so wear headphones." (the full sentence from the prototype);
  - `voice.modeHint` "How Dilla knows you are talking";
  - `voice.pttKey` "Push to talk key";
  - `voice.setKey` "Set key";
  - `voice.change` "Change";
  - `voice.callSoundsHint` "A sound when someone joins or leaves your call, or starts or stops a share or camera";
  - `voice.cornerHint` "Where the overlay sits on your screen".
- Keyboard:
  - `keyboard.group.{voice,fixed}`;
  - `keyboard.voiceNote` "Kept on this device.";
  - `keyboard.pttHint` "Set with its release delay in Voice & audio";
  - `keyboard.openVoice` "Voice & audio";
  - `keyboard.otherApps` "Work in other apps";
  - `keyboard.otherAppsName` "Shortcuts work in other apps";
  - `keyboard.openSearch` "Open search";
  - `keyboard.openSearchAlt` "Open search (alternate key)";
  - `keyboard.openSettings` "Open settings";
  - `keyboard.saveFailed`.
- Appearance:
  - `appearance.intro` "How Dilla looks and moves on this device.";
  - `appearance.group.{layout,motion}`;
  - `appearance.densityHint` "Compact fits more messages and channels on screen.";
  - `appearance.animations` "Animations", with options `appearance.animations.{system,reduce,full}` "Match system",
    "Reduce", "Full";
  - `appearance.animationsHint` "Reduce turns off movement across Dilla, except the microphone level.".
- Privacy and Safety numbers:
  - `privacy.intro` "What leaves this device, and who you have blocked.";
  - `privacy.group.{leaves,blocked}`;
  - `privacy.blockedEmpty` "You haven’t blocked anyone.";
  - `safety.intro`: today's Privacy intro, plus "in person or on a call you started";
  - `safety.group.people`;
  - `safety.count.{one,other}` "{n} people";
  - `safety.compare` "Compare";
  - `safety.empty` "Nobody to compare with yet.";
  - `safety.emptyHint` "Open a conversation with someone first.".
- About & updates:
  - `about.intro` "The version you are running, and how it starts and updates.";
  - `about.group.{dilla,startup}`;
  - `about.version` "Version";
  - `about.versionValue` "Dilla {version} · {os}";
  - `about.copy` "Copy" and `about.copied` "Copied";
  - `about.updates` "Updates";
  - `about.upToDate` "Dilla is up to date. Checked today at {time}.", plus the other phases' sentences, one per
    `updater::Phase`;
  - `about.check` "Check for updates";
  - `about.startAtLogin` "Start Dilla at login";
  - `about.startAtLoginHint` "Opens Dilla in the background when you sign in to this computer.".
- Diagnostics:
  - `diag.intro` "Facts about this device’s connection. Useful when you report a problem.";
  - `diag.group.{connection,slowest,errors}`;
  - `diag.devices` "Devices on this account";
  - `diag.state.{offline,connecting,online}`;
  - `diag.copyCodes` "Copy codes" and `diag.copied` "Copied";
  - `diag.col.{request,count,p50,p95}`.
- Overview:
  - `overview.intro`;
  - `overview.group.{identity,voice}`;
  - `overview.iconHint` "PNG, JPEG, WebP or GIF, up to 10 MB";
  - `overview.timeout.{1m,5m,15m,30m,1h}` "1 min", "5 min", "15 min", "30 min", "1 hour".
- Channels:
  - `channels.intro`;
  - the four row-button names `channels.{up,down,edit,delete}Named` "Move {name} up" and so on.
- Emoji & GIFs:
  - `emojiGifs.intro`;
  - `emojiGifs.group.{emoji,gifs}`;
  - `emojiGifs.count` "{n} of 250";
  - `emojiGifs.gifsNote` (the Giphy sentence);
  - `emojiGifs.giphyKey` "Giphy key";
  - `emojiGifs.keySet` "A key is set. It stays on this instance and is never shown again.";
  - `emojiGifs.replace` and `emojiGifs.remove`;
  - `emojiGifs.rating` and `emojiGifs.ratingHint` "The highest rating members can find";
  - `emojiGifs.removeEmoji.title` "Remove :{name}:?";
  - `emojiGifs.removeEmoji.body` "Messages that use it will show its name instead.";
  - `emojiGifs.removeKey.title` and `emojiGifs.removeKey.body` (O1).
- Members:
  - `members.intro`;
  - `members.search`;
  - `members.count.{one,other}`;
  - `members.group` "{role} — {n}";
  - `members.menu.{warn,kick,ban}` "Warn", "Kick", "Ban".
- Roles:
  - `roles.intro`, which adds the hierarchy sentence;
  - `roles.listNote` "Highest first. @everyone is what every member has.";
  - `roles.newName` "New role";
  - `roles.group.{display,general,moderation,voice,music}`;
  - `roles.summary` "{on} of {total} on";
  - `roles.summary.failed` "1 did not save" and `roles.summary.failedOther` "{n} did not save";
  - `roles.expandAll` and `roles.collapseAll`;
  - `roles.noEffect` "No effect yet";
  - `roles.noEffectHint` "Kept for later. It changes nothing in this version.";
  - `roles.moveUpNamed`, `roles.moveDownNamed` and `roles.deleteNamed`;
  - `roles.shownSeparately` "shown separately".
- Self-service roles:
  - `selfRoles.intro` "Roles members can give themselves.";
  - `selfRoles.group.{yours,offer,panel}`;
  - `selfRoles.offerNote`;
  - `selfRoles.empty` "No roles are self-service yet.";
  - `selfRoles.panelNote`;
  - `selfRoles.reaction` "Reaction that gives this role";
  - `selfRoles.reactionHint` "Leave empty to skip this role";
  - `selfRoles.channel` "Text channel";
  - `selfRoles.channelHint` "A Bot channel";
  - `selfRoles.post` "Post role panel".
- Invites:
  - `invites.group.{make,active}`;
  - `invites.activeCount` "Active links — {n}";
  - `invites.note` "A link is shown in full only once, when it is made.";
  - `invites.empty` "No active links.";
  - `invites.emptyHint` "Make one above.";
  - `invites.revoke.title` "Revoke this invite link?";
  - `invites.revoke.body` "Nobody can join with it any more. People who already joined stay.";
  - `invites.revoke.confirm` "Revoke".
- Bot:
  - `bot.group.{caps,voice,channels,webhooks}`;
  - `bot.capsNote`;
  - `bot.channelsNote` "Mark a text channel as a Bot channel in its settings, under Channels.";
  - `bot.editInRoles` "Edit in Roles";
  - `bot.notReady` "{bot} is not ready, so these can’t be changed yet.";
  - `bot.openBot` "Open Bot";
  - `bot.disable.title` "Disable {bot}?";
  - `bot.disable.body` "Its commands stop working in {server} until you enable it again.";
  - `bot.disable.confirm` "Disable";
  - `bot.releasesHint`, with "Dilla’s" capitalised;
  - the capability hints, with "…logged in the moderation log".
- Music:
  - `music.group.{dj,playback,sources}`;
  - `music.djLabel` "Roles with Control music";
  - `music.volume.{25,50,75,100}` "25%" to "100%";
  - `music.idle.{5,15,30}` "5 min", "15 min", "30 min";
  - `music.idleHint` "After Stop, {bot} stays silent at most this long".
- New members:
  - `newMembers.intro` "What {bot} does when someone joins.";
  - `newMembers.group.{welcome,join}`;
  - `newMembers.joinNote` "Needs the Bot’s Roles capability.";
  - `newMembers.channel` "Welcome channel";
  - `newMembers.message` "Message";
  - `newMembers.messageHint`;
  - `newMembers.joinRole` "Role given to new members";
  - `newMembers.joinRoleHint` "Existing members are unchanged.";
  - `newMembers.needsManageRoles` "You need Manage roles to change this.".
- Bans:
  - `bans.intro`;
  - `bans.group` "Banned";
  - `bans.unban` "Unban";
  - `bans.reason` "Reason (optional)".
- Moderation log:
  - `modlog.intro`;
  - `modlog.tab.{auto,manual,voice}`;
  - `modlog.empty.{auto,manual,voice}`;
  - `modlog.footnote`;
  - `modlog.col.{when,member,action,by,reason}`.
- Danger zone:
  - `danger.group` "Danger zone";
  - `danger.handOver` "Hand over server" and `danger.handOverButton` "Hand over";
  - `danger.handOverHint`;
  - `danger.delete` "Delete server";
  - `danger.deleteHint`;
  - `danger.leave` "Leave {server}";
  - `danger.leaveButton` "Leave server";
  - `danger.leaveHint` "You can rejoin with a new invite.".
- Moderation dialogs:
  - `timeout.length` "Length";
  - `timeout.clear` "Clear the timeout".
- Errors:
  - `error.generic` "That did not work. Try again.".

**Steps**

- [ ] **Step 1: write the failing test.** In `strings.flow19.test.ts`, following `strings.flow17.test.ts`:
  - read the pairs from `docs/design/flows/19-settings-redesign.md` "## Copy";
  - assert each one equals `en[key]` byte for byte;
  - assert that every key starting `settingsRedesign.` is in the doc, and that the doc has no other keys;
  - assert the pair count equals `Object.keys(settingsRedesign).length`;
  - assert no value matches `FORBIDDEN` (import it from `scripts/check-ui-copy.mjs`);
  - assert no value contains `...` or a straight `'` where the prototype has `’`;
  - assert every value starts with an upper-case letter or a `{`, apart from the listed lower-case fragments
    (`roles.shownSeparately`).
- [ ] **Step 2: run it.** Run `node --test clients/desktop/strings/strings.flow19.test.ts`. Expected: FAIL (no module,
  no doc).
- [ ] **Step 3: implement.** Write the doc and the module, spread the module in `en.ts`, then run
  `node scripts/gen-gpui-strings.mjs`.
- [ ] **Step 4: run the checks.**
  - `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `npm run check:copy`;
  - `npm run cargo -- check -p dilla-desktop --locked`.

  Expected: all pass. The flow 08, 09, 14 and 17 counts are unchanged.
- [ ] **Step 5: commit** the five paths, subject "strings: the settings redesign's copy (flow 19)".

---

### Task 2: the row family, groups, states and controls (UI crate)  [parallel with 1, 3, 4]

**Files:**
- Modify in `clients/desktop/dilla-desktop-ui/src/components/`:
  - `settings/row.rs`;
  - `settings/mod.rs` (Task 2 owns it in wave 1: it declares `group`, `states` and, empty for now, `accordion`);
  - `toggle.rs`, `segmented.rs`, `select.rs`, `button.rs`, `confirm_dialog.rs`, `tag.rs`.
- Modify: `clients/desktop/design/tokens.ts` (a new `settings` group); `dilla-desktop-ui/src/tokens.rs`, regenerated.
- Create:
  - `settings/group.rs`: `SettingsGroup`, `Card`, `Note`, `Footnote`, `Banner`;
  - `settings/states.rs`: `Skeleton`, `CouldNotLoad`, `EmptyCard`, `ReasonHint`, `SavedSlot`;
  - `settings/accordion.rs`, a stub with `pub struct Accordion;` that Task 18 fills;
  - the test file `dilla-desktop-ui/tests/settings_rows.rs`.

**Already there; don't rebuild:**
- `SettingsRow` already has `Layout::{Inline,Stacked}`, `GroupPosition`, `.hint`, `.tag`, `.menu(..)` and
  `.full_measure`.
- `Toggle` is already 36×20 with knob 16.
- `metrics::focus_ring()` is already the 2 px accent ring.
- `a11y::announce` is the polite live region.

**Interfaces:**
- Consumes: tokens; `a11y::{announce, aria_expanded, Live}`.
- Produces:

```rust
// settings/row.rs
pub enum Layout { Inline, Stacked, Tight, ActionOnly }
pub enum Leading { Avatar(AnyElement), Picture(AnyElement), ServerIcon(AnyElement), Emoji(AnyElement) }
impl SettingsRow {
    pub fn leading(self, l: Leading) -> Self;
    pub fn status(self, s: RowStatus) -> Self;          // Saved slot, or the failed state
    pub fn reason(self, text: SharedString) -> Self;    // "off with a reason": hint replaced, `warn`
    pub fn menu(self, label, items, button_label: Option<&str>, on_select) -> Self; // now always a visible ⋯ button
}
pub enum RowStatus { Idle, Saved { since: Instant }, Failed { message: SharedString, on_retry: Rc<dyn Fn(&mut Window, &mut App)> } }
// settings/group.rs
pub struct SettingsGroup; // ::new(id, heading).right(el).note(text).card(rows).card(rows).footnote(text).danger(bool)
pub fn card(id, rows: Vec<AnyElement>) -> Div; // dividers between rows, no GroupPosition math needed
// segmented.rs / select.rs / button.rs
impl Segmented { pub fn settings(self) -> Self }    // 30 overall, 26 options, padding 0/11, 11.5
impl Select { pub fn settings(self, width: Pixels) -> Self } // 34 high, 12 chevron, 0/30/0/10
pub enum ButtonSize { Sm, Md, Row }                  // Row: 30 high, 0/12, 11.5, 13 icon, gap 7
pub fn icon_button(id, icon, name: SharedString) -> Button; // 30×30, 14 icon; .danger_hover()
// confirm_dialog.rs
pub enum Tone { #[default] Danger, Accent, Neutral } // default flips in Task 21
```

- `.position(GroupPosition)` and `.icon()` stay, so the app crate compiles. `.icon()` stops drawing (rows have no icon
  in the design), and Task 21 removes both.
- A card of n plain rows is `58·n + (n−1)` high plus 2 border px.
- Changes outside settings:
  - the default `Segmented`, `Select` and `ButtonSize::Md` are unchanged;
  - only `.settings()` and `Row` take the new sizes;
  - the toggle knob animation becomes 150 ms for every toggle, through the new token `motion::KNOB` = 150 (today
    `motion.toggle` 240 stays for whatever else reads it).

**Steps**

- [ ] **Step 1: write the failing tests** in `tests/settings_rows.rs`. Use `TestAppContext` and
  `vcx.debug_bounds(..)`, as in `component_layout.rs`.
  - Inline row:
    - `row_is_58_high_with_13_16_padding`: a label-only row is 58 high; the label is 16 from the left.
    - `row_with_hint_is_about_65`: 64 ≤ h ≤ 66; the hint is 2 under the label, and its width ≤ 460.
    - `row_text_to_control_gap_is_20_and_controls_8_apart`.
  - Row variants:
    - `stacked_row_pads_14_16_16_and_puts_control_10_under`.
    - `tight_row_is_46_with_weight_400`.
    - `action_only_row_left_aligns_its_button`.
  - Status slot:
    - `saved_slot_sits_8_left_of_control_and_hides_after_1800ms`. Advance the clock by 1 799 ms (still visible), then
      2 020 ms (gone, after the 220 ms fade).
    - `saved_slot_has_no_fade_under_reduced_motion`.
    - `failed_status_replaces_hint_in_danger_with_try_again`. The button is named "Try again" and is reachable by Tab.
  - `reason_replaces_hint_in_warn`.
  - Menu:
    - `menu_draws_a_visible_named_dots_button`: a 30×30 element named "Actions for Ada", present without hover.
    - `menu_opens_with_enter_on_the_dots_button`: Tab to the button, press Enter, and a menu with the items opens. Its
      top is 34 below the button's top, and its right edge matches the button's.
  - Group:
    - `group_heading_to_card_is_8_note_6_and_10`.
    - `two_cards_in_a_group_are_12_apart`.
    - `card_has_radius_10_and_dividers_between_rows`: a card of 3 rows is 58·3 + 2 + 2 = 178 high.
    - `danger_group_has_danger_heading_and_border`.
  - Controls:
    - `toggle_is_36_by_20_knob_travels_16_in_150ms`: knob left goes from 2 to 18.
    - `segmented_settings_is_30_with_26_options`.
    - `select_settings_is_34_with_12_chevron_10_from_right`.
    - `row_button_is_30_high`.
    - `icon_button_is_30_square_and_named`.
  - States:
    - `skeleton_card_announces_its_line_politely`: `last_announcement` is "Loading devices…".
    - `empty_card_centres_one_sentence`.
  - Dialog: `confirm_dialog_neutral_tone_uses_accent_free_confirm`.
  - `every_settings_control_has_the_focus_ring`: focus each control and assert a 2 px accent ring.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop-ui --test settings_rows --locked`. Expected:
  FAIL (the types are missing).
- [ ] **Step 3: implement.**
  - Add the tokens to `tokens.ts`, regenerate, then build the components.
  - Use `a11y::announce` for Saved, once per change and never per frame. Gate on `since` and remember it.
- [ ] **Step 4: run the tests.**
  - Run the test file above, `npm run cargo -- test -p dilla-desktop-ui --locked`, and
    `npm run cargo -- test -p dilla-desktop --features automation --test component_layout --locked`.
  - Expected: pass. Any golden that moves outside settings is a bug: only `Toggle` motion may change.
- [ ] **Step 5: commit**, subject "ui: the settings row family, groups, states and controls".

---

### Task 3: frame, nav, audience switch, in-nav search and draft bar (UI crate)  [parallel with 1, 2, 4]

**Files:**
- Modify in `clients/desktop/dilla-desktop-ui/src/components/settings/`: `frame.rs`, `nav.rs`, `footer.rs`.
- Create the test file `dilla-desktop-ui/tests/settings_frame.rs`.

**Already there; don't rebuild:**
- `SettingsNav` with `Roving::List`, `NavItem.group`, `group_headings()` and the current bar.
- `Section` builder methods: `.identity`, `.search`, `.activity`, `.footer`, `.wide`, `.on_close`.
- `mark_handoff`, the close button with "ESC", and Escape → `on_close`.

**Interfaces:**
- Consumes: Task 2's tokens (Task 3 adds its own frame tokens to a separate `settingsFrame` group in `tokens.ts`; the
  merge with Task 2's group is trivial).
- Produces:

```rust
// nav.rs
impl NavItem { pub fn danger(self) -> Self }          // rule before, `danger` label and icon
pub struct AudienceSwitch;  // ::new(id, you_label, server_label: Option<SharedString>, chosen: Audience).on_change(..)
pub enum Audience { You, Server }
pub struct NavSearch;       // ::new(id, value, placeholder).on_input(..).on_key(..) ; results: Vec<NavResult>
pub struct NavResult { pub id: SharedString, pub label: SharedString, pub crumb: SharedString }
pub struct IdentityBlock;   // ::person(avatar, name, handle) | ::server(icon, name, role_line)
// frame.rs
pub fn section_header(crumb: SharedString, title: SharedString, intro: SharedString) -> Div; // replaces header_at
impl Section { pub fn audience(..), pub fn version_line(..), pub fn call_bar(..), pub fn draft_bar(..), pub fn narrow(bool) }
// footer.rs
pub struct DraftBar;  // ::new(id).state(DraftState).on_reset(..).on_save(..)
pub enum DraftState { Unsaved { can_save: bool }, Saving, Saved, Failed }
```

- Keep `SettingsFooter` until Task 5 switches both hosts. Task 21 deletes it.

**Steps**

- [ ] **Step 1: write the failing tests** in `settings_frame.rs`.
  - Frame:
    - `frame_grid_is_240_then_content_max_1280_centred`.
    - `content_padding_is_36_44_96_110`.
    - `column_is_720_and_920_wide_left_aligned`.
    - `close_button_stays_at_22_16_when_scrolled_and_in_a_call`. The call bar is in the content, and the close button
      no longer moves into a top bar.
    - `call_bar_is_first_in_pane_20_above_header_and_scrolls`.
    - `narrow_below_860_pads_28_64_110_24_and_moves_draft_bar_to_264_20`.
  - Side column:
    - `side_column_pads_20_12_12_with_12_gaps`.
    - `nav_item_is_32_high_padding_10_icon_15_gap_10`.
    - `current_item_bar_is_7_from_top_and_bottom`.
    - `group_heading_pads_14_10_6_and_first_is_4`.
    - `danger_item_has_rule_10_6_and_danger_label`.
    - `version_line_has_border_and_10_above`.
  - Audience switch:
    - `audience_switch_is_32_with_two_26_buttons_2_apart`.
    - **`audience_switch_is_a_named_tablist`** (Review focus 5). The a11y tree holds a `TabList` named "Whose
      settings" with two `Tab`s, "You" and "Hollow Pines", and the chosen one is selected. Left and Right move
      between them; Enter and Space choose. With `server_label: None` there is one tab.
  - Search field:
    - `search_field_is_32_with_icon_10_and_text_32_from_left`.
    - `results_replace_the_list_with_count_heading_and_two_line_items`.
  - Section header:
    - `section_header_crumb_title_intro_spacing_4_4_and_22_to_first_group`.
    - `intro_max_width_560`.
  - Draft bar:
    - `draft_bar_is_52_high_bottom_20_left_284_max_720`.
    - `draft_bar_saved_state_announces_politely`.
    - `draft_bar_failed_state_has_danger_border_and_keeps_buttons`.
    - `draft_bar_save_is_disabled_when_cannot_save`.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop-ui --test settings_frame --locked`. Expected:
  FAIL.
- [ ] **Step 3: implement.**
  - The switch uses `Role::TabList` and `Role::Tab`, as `share_picker/mod.rs:332` and `:352` do.
  - The danger rule is an element of the list. It is not a tab stop.
- [ ] **Step 4: run the tests.** Run the file above and `npm run cargo -- test -p dilla-desktop-ui --locked`. Expected:
  pass.
- [ ] **Step 5: commit**, subject "ui: the settings frame, audience switch, nav search and draft bar".

---

### Task 4: the section map (app crate)  [parallel with 1, 2, 3]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/`:
  - `router.rs`;
  - `slots.rs`;
  - `screens/server_settings/model.rs`;
  - `screens/search/settings_index.rs` (sections only; anchors are Task 21);
  - the merged-section call sites:
    - `screens/server_settings/{body.rs,body/draw.rs,view.rs}`;
    - `screens/settings_host.rs`;
    - `screens/user_settings/{mod.rs,section.rs,sync.rs}`;
  - `tests/scaffold.rs` and `tests/server_settings.rs`, the existing variant uses: 2 and 4 lines.
- Create:
  - `screens/settings_map.rs`: nav entries as data, groups and labels by audience;
  - `screens/user_settings/about.rs` and `screens/dms/safety_numbers.rs`, as header-only hooks Tasks 12 and 13 fill;
  - `tests/settings_map.rs`.

**Already there; don't rebuild:**
- The `sections!` macro.
- `model::visible`, `active_of` and `nav_sections`.
- `sections_match_the_web_registry` with its `desktop_only` lists.
- The `settings_index` `Need` gating.

**Interfaces:**
- Produces:
  - `UserSection`: Profile, Signin, Devices, Notifications, Voice, Keyboard, Appearance, Privacy, SafetyNumbers
    (`"safetyNumbers"`), About (`"about"`), Diagnostics. `Sync` is gone.
  - `ServerSection`: Overview, Channels, Emoji, Members, Roles, SelfRoles, Invites, Bot, Music, NewMembers
    (`"newMembers"`), Bans, ModerationLog, Danger. `Gifs`, `Welcome` and `JoinRoles` are gone.
  - `router::parse` keeps the old ids as aliases that also carry an anchor (R6):
    - `sync` → `(Devices, "sync")`;
    - `gifs` → `(Emoji, "gifs")`;
    - `welcome` → `(NewMembers, "welcome")`;
    - `joinRoles` → `(NewMembers, "join-role")`.
  - `settings_map`:

```rust
pub struct NavEntry { pub section: SectionId, pub group: &'static str /* string key */, pub icon: IconName, pub danger: bool }
pub fn you_entries() -> &'static [NavEntry];                   // design §2 order and groups
pub fn server_entries(access: &Access, is_owner: bool) -> Vec<NavEntry>; // gated, empty groups dropped, Danger last
pub fn label(section: SectionId, is_owner: bool) -> &'static str; // Danger: "Ownership" | "Leave server"
pub fn wide(section: SectionId) -> bool; // Channels, Members, Roles, Bans, ModerationLog
```

  - `model::wide` delegates to `settings_map::wide`. Privacy and Diagnostics are no longer wide.
  - Composite bodies:
    - `Devices` draws the devices view, then the sync view (today's `sync.rs`), as groups.
    - `Emoji` draws custom emoji, then today's GIFs body.
    - `NewMembers` draws today's Welcome, then Join roles. At this stage, before Task 16, they are stacked as-is.
    - The look is fixed by the wave 2 and wave 3 tasks. Task 4 only keeps every row reachable.
  - Gating:
    - `Emoji` keeps Manage server.
    - `NewMembers` keeps Manage server; its join-role group additionally needs Manage roles (the reason is shown in
      Task 16).
    - `Danger` is listed for everyone: the owner gets Ownership, others get Leave server.

**Steps**

- [ ] **Step 1: write the failing tests** in `tests/settings_map.rs`.
  - Routes:
    - `you_sections_in_design_order_with_groups`: Account (Profile, Sign-in, Devices & sync), App (Notifications,
      Voice & audio, Keyboard, Appearance), Privacy & safety (Privacy, Safety numbers), Support (About & updates,
      Diagnostics).
    - `old_ids_route_to_merged_sections_with_anchor`: each of the four aliases. `settings_route(UserSection::Devices)`
      round-trips.
  - Server nav:
    - `owner_server_entries_in_design_order`: Server (Overview, Channels, Emoji & GIFs), People (Members, Roles,
      Self-service roles, Invites), Bot (Bot, Music, New members), Moderation (Bans, Moderation log), then the danger
      entry "Ownership" with `danger: true`.
    - **`nav_follows_access_and_hides_empty_groups`** (Review focus 3). With a member's access (no permissions):
      - the entries are Members, Self-service roles and Leave server;
      - the groups drawn are People only, plus the danger rule;
      - no Server, Bot or Moderation heading appears.
      - With only Ban members: Moderation (Bans) appears and Moderation log does not.
  - Layout: `wide_sections_are_the_five`.
  - Old values survive the merge:
    - `sync_rows_keep_their_prefs_in_devices`: the History backup and Sync rows render inside Devices and toggle the
      same client calls as before. Use the existing `sync.rs` fixture.
    - `gifs_rows_keep_their_api_in_emoji`.
    - `welcome_and_join_rows_keep_their_api_in_new_members`.
  - Update `sections_match_the_web_registry`: the merged ids move into `desktop_only` as removed, and the new ids are
    added. Explain this in the test's comment.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop --features automation --test settings_map
  --locked`. Expected: FAIL.
- [ ] **Step 3: implement.** Replace the removed variants at every call site (listed above). The match arms move to
  the composite bodies.
- [ ] **Step 4: run the tests.**
  - The file above, plus `--test scaffold`, `--test server_settings`, `--test user_settings`, `--test search` and
    `--test settings_host`.
  - Expected: pass. Section-count assertions are updated to 11 You and 13 Server, with a comment naming this plan.
- [ ] **Step 5: commit**, subject "settings: the redesign's section map (merged sections, old routes kept)".

---

### Task 5: both hosts on the new frame  [after 1–4]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/`:
  - `screens/settings_host.rs`;
  - `screens/server_settings/view.rs`;
  - `slots.rs` (`SlotCx.workspace` is always `Some`);
  - `edit_state.rs`, which gains the `Saved` flash: `fn saved_at(&self) -> Option<Instant>`, set when `save()`
    succeeds.
  - `screens/shell.rs`: the call sites that open settings. The gear and Ctrl+, open You; the server menu opens that
    server.
- Create:
  - `screens/settings_status.rs`, the per-row status store;
  - `tests/settings_frame_app.rs`.
- Modify: `tests/settings_host.rs`. Only its `host()` helper changes, plus the two assertions that read
  `SettingsFooter` text.

**Already there; don't rebuild:**
- The dirty-draft `Workspace` (`request`, `prompt`, `discard`, `keep_editing`) and the leave `ConfirmDialog` with
  `Tone::Accent`.
- `access_change` and `follow_access`.
- The `OpenHosts` global.
- The call route (`screens::voice::call_route`).
- `a11y::announce_once`.

**Interfaces:**
- Consumes: Tasks 2, 3 and 4.
- Produces:

```rust
// settings_status.rs — window-global, keyed by (SectionId, row id)
pub fn mark_saved(w: WindowId, row: RowKey, cx: &mut App);
pub fn mark_failed(w: WindowId, row: RowKey, previous: SharedString, retry: Rc<dyn Fn(&mut Window,&mut App)>, cx: &mut App);
pub fn status(w: WindowId, row: RowKey, cx: &App) -> RowStatus;
pub fn track<T>(rx: oneshot::Receiver<Result<T>>, row: RowKey, previous: SharedString, retry, window, cx); // the one helper every immediate control uses
// the host
pub enum Dest { Section(SectionId), Close, Server(CommunityId), Call, Audience(Audience) }
```

- One frame component serves both audiences.
  - `UserSettingsHost` draws You.
  - `ServerSettingsView` draws a server.
  - The switch emits `SettingsEvent::Navigate(Dest::Audience(..))`, which goes through `workspace.request`, then
    re-opens the other host on that audience's first allowed section. The guard runs first.
- Identity block:
  - You: avatar, display name, handle.
  - Server: icon, name, and "Server settings · {owner|moderator|member}". Owner means owner. Moderator means any of
    Manage server, Manage roles, Ban, Kick or View audit log. Anyone else is a member.
- The version line reads `env!("CARGO_PKG_VERSION")`.
- The return-to-call bar is shown while a call is active and routes to `Dest::Call`.
- The draft bar replaces `SettingsFooter` in both hosts. Its states map from `Workspace::footer()` and `saved_at()`.
- The access banner is the info `Banner` at the top of the first allowed section, while `announced_loss` is set. The
  first navigation after that clears it.

**Steps**

- [ ] **Step 1: write the failing tests** in `tests/settings_frame_app.rs`.
  - Opening:
    - `gear_and_ctrl_comma_open_you`.
    - `server_menu_opens_that_server_on_its_first_allowed_section`.
    - `switch_moves_between_audiences_with_the_server_name`.
    - `no_server_open_shows_you_only`.
  - Draft guard:
    - **`every_way_out_of_a_dirty_draft_asks_first`** (Review focus 1). In a Profile draft and an Overview draft,
      each of these, one at a time, opens the prompt "Discard unsaved changes?" with "Keep editing" / "Discard
      changes":
      - a nav item, the close button, Esc, the audience switch;
      - `open_settings_route(..)` to another section;
      - Enter on a search result (after Task 6, this case is added there: see Task 6 step 1).
    - In each case Keep editing leaves the draft, the section and the field focus. Discard goes to the destination.
    - `draft_bar_shows_unsaved_then_saving_then_saved_then_hides`. The Saved state lasts about 1.8 s, and is announced
      once.
    - `failed_save_keeps_bar_with_danger_border_and_text`: "Changes could not be saved. Try again."
    - `slot_sections_get_the_workspace_in_the_server_host`: `SlotCx.workspace.is_some()` for Roles, Bot and Music.
  - Access:
    - **`member_sees_people_and_leave_only`** (Review focus 3): the rendered nav of a member, and Tab/arrow walking
      reaches only those items.
    - **`losing_access_moves_on_with_one_banner`** (Review focus 4). Start on Roles with a dirty name. Revoke Manage
      roles. Then:
      - the frame shows the first allowed section;
      - the info banner with `settingsRedesign.access.changed` is drawn once, at its top;
      - `last_announcement` equals the same sentence, with `announcement_seq` up by exactly 1;
      - the draft is gone, and no prompt is shown (R5);
      - a further render leaves the sequence unchanged; navigating clears the banner; re-granting draws no new banner.
  - Call bar and identity:
    - `return_to_call_bar_routes_to_the_call`.
    - `identity_role_line_is_owner_moderator_or_member`.
  - Row status:
    - `row_status_saved_then_failed_with_retry`: drive `settings_status::track` with an ok and then an error
      receiver. The error restores the control and shows "Couldn’t save that. It is back to off." with Try again,
      and Try again re-sends.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop --features automation --test
  settings_frame_app --locked`. Expected: FAIL.
- [ ] **Step 3: implement**, using the Interfaces above.
- [ ] **Step 4: run the tests.**
  - The file above, plus `--test settings_host`, `--test server_settings`, `--test user_settings` and `--test a11y`.
  - Expected: pass. In `a11y.rs`, `tab_walk` now starts at the switch: update only the expected sequence, with a
    comment.
- [ ] **Step 5: commit**, subject "settings: both hosts on the redesigned frame (switch, draft bar, row status, access
  banner)".

---

### Task 6: search in the frame  [after 5]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/`:
  - `screens/search/settings_index.rs`: `search_both`, cap 12, and a `crumb()`;
  - `screens/search/providers.rs`: the palette keeps cap 8 and reads `search_both`;
  - `screens/settings_host.rs` and `screens/server_settings/view.rs`: the field, results, Enter, Esc and the ring;
  - `dilla-desktop-ui/src/components/settings/row.rs`: `.ring(bool)`, a 2 px accent ring for 1.2 s.
- Create: `tests/settings_search.rs`.

**Already there; don't rebuild:**
- `REGISTRY`, `search(server_scope, query, access)` with word-start matching and its ranking.
- `Found{section,label,breadcrumb,anchor}`.
- The palette group's `set:` ids.

**Interfaces:**
- `pub fn search_both(query: &str, server: Option<(&str /*name*/, &Access)>) -> Vec<Found>`:
  - every term must match at a word start;
  - results are ranked exact label, then label prefix, then the rest;
  - You results come before server results within a rank;
  - capped at 12;
  - server results are only for sections `Need` allows.
- `Found.breadcrumb` is "You / {section}" or "{server} / {section}" (Task 1's keys).
- Opening a result:
  - goes through `workspace.request`, then opens the section;
  - scrolls the anchor's row into view and focuses its control;
  - rings it for 1.2 s, unless reduced motion is on, which only scrolls and focuses;
  - an anchor inside a closed roles accordion opens that accordion first (the hook is `roles_ui::open_for_anchor`,
    filled in Task 18).

**Steps**

- [ ] **Step 1: write the failing tests** in `tests/settings_search.rs`.
  - Results:
    - `typing_replaces_the_list_with_results_and_count`: "voi" shows the heading "2 results", or whatever the
      registry gives. Assert the count heading equals `results.len()`, and that each item has a label over its
      breadcrumb.
    - `search_covers_both_audiences_from_either_side`: from You, "roles" finds "{server} / Roles"; from a server,
      "profile" finds "You / Profile".
    - **`server_results_follow_access`** (Review focus 3): as a member, "bans" finds nothing and "members" finds
      Members.
    - `results_cap_at_12_and_palette_at_8`.
    - `word_start_only`: "ound" finds nothing; "sou" finds Call sounds.
  - Opening a result:
    - `enter_opens_scrolls_focuses_and_rings_for_1200ms`.
    - `reduced_motion_focuses_without_ring`.
    - `enter_on_a_result_with_a_dirty_draft_asks_first` (completes Review focus 1).
  - Esc and empty state:
    - `escape_clears_then_second_escape_closes_through_the_guard`.
    - `empty_query_result_shows_the_hint_sentence`.
  - **`search_finds_no_values_or_secrets`** (Review focus 2):
    - Fixture: display name "Zebracorn Ulm", server "Quuxville", Giphy key "gk_SECRET_93", invite code "inv-7Q2Z",
      backup code "4f3a-9c21", a recovery key from the fixture, device "Ulmtop", and a safety number's first group.
    - Each query returns `[]` from `search_both`, from the frame field and from the palette group.
    - A log capture during the queries holds none of the strings.
    - A source check asserts that `settings_index.rs` has no `client`, `state` or `prefs` import.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop --features automation --test settings_search
  --locked`. Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above, plus `--test search` and `--test settings_frame_app`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: search inside the frame (both audiences, ring, Esc order)".

---

## Wave 2: You sections

Each task rebuilds one or two sections with the row family. Each section:
- calls `frame::section_header(crumb, title, intro)`, then `SettingsGroup`s;
- saves immediate controls through `settings_status::track`.

Each task adds an a11y lint for its sections to its own test file (`Tree::lint` clean, and a `tab_walk` that matches
the visual order).

### Task 7: Profile and Appearance  [chain start: 7 → 8 → 11]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/user_settings/`:
  - `profile.rs`, `picture.rs`, `draft.rs` (delete `SAVE_AFTER_MS` and the timer path; keep `Fields`);
  - `section.rs` (the Profile and Appearance parts only);
  - `appearance.rs`.
- Create: `tests/settings_profile_appearance.rs`.

**Interfaces:**
- Profile:
  - Profile publishes `Flags{dirty, busy, can_save, offer_save:false}` and implements `Section::save`.
  - `flush` returns `None`: no more autosave flush.
- Appearance:
  - The Theme row is deleted.
  - Animations is a Segmented with `MotionSetting::{System, On, Off}`, shown as Match system, Reduce and Full. The
    pref and the client call `profile().set_reduce_motion` are unchanged.
  - "Applying preference…" goes; the row shows Saved or failed.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Profile:
    - **`profile_waits_for_save_and_never_autosaves`** (Review focus 1). Type in Display name and advance 5 s: no
      `set_profile` call is made, and the draft bar shows Unsaved. Save then sends one call with all three fields.
    - `profile_two_columns_preview_248_gap_24_and_drops_under_below_860`.
    - `picture_row_hint_and_immediate_change`: "Choose an image, or drop one here." The crop dialog's result saves at
      once and is not part of the draft.
  - Appearance:
    - `appearance_has_no_theme_row`.
    - `animations_options_map_to_the_same_motion_pref`. Choosing Reduce calls `set_reduce_motion(MotionSetting::On)`;
      Full calls `Off`; Match system calls `System`. A pre-set `On` shows Reduce as chosen.
    - `density_keeps_its_pref_and_shows_saved`.
    - `appearance_failure_restores_and_offers_try_again`.
  - `profile_and_appearance_a11y_lint_clean`.
- [ ] **Step 2: run them.** Run `npm run cargo -- test -p dilla-desktop --features automation --test
  settings_profile_appearance --locked`. Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above and `--test user_settings`. Expected: pass. The `user_settings` parity
  goldens may differ; they are re-blessed in Task 22, so mark them `#[ignore = "re-blessed in settings Task 22"]`
  only if they fail.
- [ ] **Step 5: commit**, subject "settings: Profile saves with the draft bar; Appearance loses Theme, gains
  Animations".

### Task 8: Devices & sync  [after 7]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/user_settings/`: `devices.rs`, `device_row.rs`, `sync.rs`, and
  the Devices part of `section.rs`.
- Create: `tests/settings_devices.rs`.

**Already there:**
- Remove device with recovery key.
- The unlisted-device confirm.
- The History backup row and usage.
- Rename in the context menu.

**Interfaces:**
- Groups: This device, Other devices (with its note), and Sync.
- Each device row:
  - shows the meta line "Active now · {id6}";
  - has a visible "Rename" button named "Rename {name}", which opens today's rename dialog;
  - keeps the context menu.
- Sync row: "Sync", with an On or Off tag. The status sentence moves into the hint.
- History backup: its usage is the row value.
- The unlisted-device confirm's cancel reads "Cancel".

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Groups and rows:
    - `devices_split_into_this_and_other_with_note`.
    - `rename_is_a_visible_named_button`.
    - `meta_line_is_sentence_case`.
    - `unlisted_confirm_cancel_reads_cancel`.
  - **`rename_reachable_by_keyboard`**: Tab from the section header reaches "Rename Ulmtop", Enter opens the dialog
    with focus in its field, typing a name and pressing Enter calls the same `rename_device` as the menu path.
  - `sync_row_has_tag_and_hint_and_toggles_the_same_call`. Value survives: the same client call and pref as `sync.rs`
    today.
  - `history_backup_shows_usage_value`.
  - `old_sync_route_lands_on_sync_group`: `/settings/sync` scrolls to the Sync group.
  - `devices_a11y_lint_clean`.
- [ ] **Step 2: run them.** Run the new test file. Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Devices & sync, with a visible Rename".

### Task 9: Sign-in  [parallel with 7, 8, 10, 12, 13]

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/factor/settings.rs`.
- Create: `tests/settings_signin.rs`.

**Already there:**
- Step-up ("Confirm it is you"), the passkey list, Backup codes and New codes.

**Interfaces:**
- Groups: Password; Second factors, with its note.
- A passkey is an ordinary sub-row.
- When the instance disallows passkeys, the reason "This Dilla instance doesn’t allow passkeys." replaces the hint in
  `warn`, and the control stays, off.
- The "New codes" confirm:
  - title unchanged;
  - body `settingsRedesign.signin.newCodes.body` with `{count}`;
  - `Tone::Danger`, with focus on Cancel.
- Enter submits the password dialog.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `signin_groups_and_intro`.
  - `passkey_reason_when_disallowed`.
  - `new_codes_confirm_is_danger_with_count_and_focus_on_cancel`.
  - `every_factor_change_asks_step_up_first`.
  - `enter_submits_password_dialog`.
  - `signin_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Sign-in groups, passkey reason, New codes confirm".

### Task 10: Notifications and Voice & audio  [parallel]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/`:
  - `notify/mod.rs`;
  - `voice_settings/{section.rs,mod.rs}`;
  - `dilla-desktop-ui/src/components/voice_settings/{layout.rs,controls.rs,slider.rs}`.
- Create: `tests/settings_notify_voice.rs`.

**Already there:**
- `notify::apply` / `Change::{VoiceSounds,RingSound}` with `KEY_SOUND_VOICE` / `KEY_SOUND_RING`.
- The voice `Setting` enum.
- `set_overlay_corner`.
- Capture of the PTT chord.
- The meter.

**Interfaces:**
- Notifications:
  - Group Servers:
    - the heading's right slot is a Select of width 170 listing every joined server;
    - choosing a server re-reads `notify::model(state, selected, src)` for it;
    - rows: "Notify me for" (Segmented), "@everyone and @here".
  - Group This device: Desktop notifications.
  - A footnote holds the "moved" sentence, whose link opens Voice & audio through the guard.
- Voice & audio:
  - Groups: Devices, Microphone, Processing, Sounds, Overlay.
  - The Sounds rows "Call sounds" and "Ring for calls" call `notify::apply(client, Change::VoiceSounds/RingSound)`
    exactly as Notifications did.
  - Input and Output volume are their own rows, and save on slider release.
  - Microphone test is a stacked row: text and button on one line, 12 apart, then the meter, then the scale.
  - The "Push to talk key" button reads "Set key" with no chord and "Change" with one.
  - Corner is `Select::settings(160)` over the same corner values.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Notifications:
    - `notifications_server_select_switches_the_server_shown`: two servers, choose the second, and the row reflects
      its mode. Choosing a mode calls `Change::ServerMode` for that server.
    - `notifications_has_no_sounds_rows_and_shows_moved_footnote_link`.
  - **`call_sounds_and_ring_keep_their_keys_in_voice`** (moved-row value): pre-set `notify.sound.voice=false` and
    `notify.sound.ring=true`. Voice & audio shows them off and on. Toggling writes the same keys.
  - Voice & audio:
    - `volumes_are_two_rows_and_save_on_release_only`.
    - `mic_test_is_a_stacked_row_with_button_12_from_text`.
    - `ptt_key_button_reads_set_key_then_change`. `voice.pttChord` is unchanged.
    - `corner_is_a_select_with_the_same_values`: `overlay.corner` "middle" round-trips.
    - `voice_rows_show_saved_and_failed`.
  - `notify_voice_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test voice_settings`, `--test notify` and `--test call_sounds`.
  Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Notifications per server; Voice & audio gains Sounds".

### Task 11: Keyboard  [after 8 and 10: it focuses Task 10's "Push to talk key" row]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/`:
  - `user_settings/keyboard.rs`;
  - the Keyboard part of `user_settings/section.rs`;
  - `search/keys.rs`: no binding change; only the `SHORTCUTS` labels.
- Create: `tests/settings_keyboard.rs`.

**Already there:**
- The `SHORTCUTS` table.
- The global switch (`keys.global`).
- Chord capture.
- The PTT row.

**Interfaces:**
- Voice keys:
  - "Push to talk" is read only: keycaps of `voice.pttChord`, the hint, and a "Voice & audio" button that requests
    `Dest::Section(User(Voice))` through the guard and focuses the "Push to talk key" row.
  - The mute and deafen chords stay editable here.
  - "Work in other apps" is the last row of Voice keys. Its accessible name is "Shortcuts work in other apps".
- Fixed shortcuts rows (R3):
  - "Open search" Ctrl+K;
  - "Open search (alternate key)" Ctrl+/;
  - "Open settings" Ctrl+,.
- A failed chord save shows in the row (`settings_status::mark_failed`) instead of only the log.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `ptt_is_read_only_here_and_button_opens_voice_at_the_row`: there is no Change control, and Enter on "Voice &
    audio" lands with focus on "Push to talk key".
  - `work_in_other_apps_is_last_and_keeps_its_name`: `keys.global` round-trips.
  - Fixed shortcuts:
    - `fixed_shortcut_labels_and_keys`: three rows with the exact labels and keycaps, Cmd on mac.
    - `open_settings_row_matches_the_binding_in_shell_keys`.
  - `failed_chord_save_shows_in_row`.
  - `keyboard_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Keyboard voice keys and fixed shortcuts".

### Task 12: Privacy and Safety numbers  [parallel]

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/dms/privacy.rs`.
- Fill: `screens/dms/safety_numbers.rs`, created empty by Task 4.
- Create: `tests/settings_privacy.rs`.

**Already there:**
- The consent toggles (`preview.links`, GIFs in DMs).
- The blocked list with Unblock.
- The compare dialog.

**Interfaces:**
- Privacy has two groups:
  - What leaves this device: GIFs in direct messages, and Link previews;
  - Blocked people, with an empty state.
- Unblock is immediate and has no confirm.
- Safety numbers:
  - the group People, with the count "{n} people";
  - each contact row has a "Compare" button. Its accessible name keeps today's long form, "Compare safety numbers
    with {name}".
  - empty state: "Nobody to compare with yet." / "Open a conversation with someone first."

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Privacy:
    - `privacy_groups_and_intro`.
    - `link_previews_keeps_preview_links_pref`.
    - `blocked_empty_state`.
    - `unblock_has_no_confirm`.
  - Safety numbers:
    - `safety_numbers_lists_contacts_with_count`.
    - `compare_button_keeps_long_accessible_name_and_opens_dialog_by_keyboard`.
    - `safety_numbers_empty_state`.
  - `privacy_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Privacy, and Safety numbers as its own section".

### Task 13: About & updates and Diagnostics  [parallel]

**Files:**
- Fill: `clients/desktop/dilla-desktop/src/screens/user_settings/about.rs`.
- Modify:
  - `src/updater/mod.rs`: add `pub fn phase(cx: &App) -> Phase`; keep `start_check(manual, cx)`;
  - `src/native/autostart.rs`: `START_AT_LOGIN` becomes `t("settingsRedesign.about.startAtLogin")` at the call site,
    and the tray uses the same key;
  - `screens/diagnostics/section.rs`.
- Create: `tests/settings_about_diag.rs`.

**Already there:**
- `updater::{rows, start_check, current_version, installed}`.
- `autostart::{enabled, set_enabled}`.
- Diagnostics' rows, slowest requests and recent errors.

**Interfaces:**
- About & updates:
  - Group Dilla:
    - "Version": "Dilla {version} · {os}", with Copy, which reads "Copied" for 1.6 s;
    - "Updates": the phase sentence and "Check for updates" (`start_check(true)`).
  - Group Startup: "Start Dilla at login", a toggle over `autostart::set_enabled`.
  - The tray rows stay.
- Diagnostics:
  - Groups: Connection, Slowest requests (a table), Recent errors.
  - "Copy codes" moves into the Recent errors heading, and reads "Copied" for 1.6 s.
  - The Connection value is a localised tag.
  - "Devices" is renamed "Devices on this account".

**Steps**

- [ ] **Step 1: write the failing tests.**
  - About & updates:
    - `version_row_reads_cargo_version_and_os_and_copies`: the clipboard holds "Dilla 0.2.0-alpha.43 · Linux" (or
      the current version).
    - `updates_row_follows_phase_and_checks`.
    - `start_at_login_toggles_autostart_and_tray_shares_the_string`.
  - Diagnostics:
    - `diagnostics_connection_tag_is_localised_sentence_case`.
    - `copy_codes_in_heading_reads_copied_for_1600ms`.
    - `slowest_table_cells_pad_10_16_numbers_right`.
  - `about_diag_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test diagnostics`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: About & updates; Diagnostics groups".

---

## Wave 3: Server sections

### Task 14: Overview, Invites and Ownership / Leave server  [chain start: 14 → 15 → 16]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/server_settings/`: `body.rs` and `body/draw.rs` (Overview,
  Invites and Danger parts).
- Create: `tests/settings_overview_invites.rs`.

**Already there:**
- The `OverviewSection` draft.
- The icon crop.
- The type-the-name confirms for Delete and Hand over.
- The leave confirm.
- Invite make and revoke.

**Interfaces:**
- Overview:
  - Groups: Identity (Server icon, with the hint, immediate; Server name, in the draft) and Voice.
  - Voice holds "Inactive timeout", a Segmented with "1 min" to "1 hour", **in the Overview draft** (R4).
  - The Leave row is removed from Overview.
- Invites:
  - Group "Make a link", with an action-only row.
  - Group "Active links — {n}", with its note and an empty state.
  - Revoke confirms: `Tone::Danger`, focus on Cancel, the new copy.
- Danger:
  - For the owner: "Ownership", a Danger zone with Hand over and Delete. Their buttons are red-bordered and in their
    rows.
  - For others: "Leave server", a Danger zone with "Leave {server}" and "Leave server".

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Overview:
    - `overview_groups_and_no_leave_row`.
    - `inactive_timeout_is_in_the_overview_draft`: a change shows the draft bar, Reset restores it, and Save sends the
      same AFK field as today.
    - `server_icon_saves_at_once_outside_the_draft`.
  - Invites:
    - `invites_active_heading_counts_and_empty_state`.
    - `revoke_asks_first_danger_with_focus_on_cancel`.
  - Danger zone:
    - `owner_sees_ownership_danger_zone`.
    - `member_sees_leave_server_danger_zone`.
    - `danger_card_has_danger_border`.
  - `leave_and_delete_keep_today_confirms`.
  - `overview_invites_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test server_settings`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Overview, Invites and the Danger zone".

### Task 15: Channels and Emoji & GIFs  [after 14]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/server_settings/`:
  - `body/draw.rs` and `body.rs` (Channels, GIFs, releases);
  - `emoji.rs`.
- Create: `tests/settings_channels_emoji.rs`.

**Already there:**
- Channel move up and down, the edit dialog, and delete.
- Emoji add and remove.
- The Giphy key and rating.
- The releases switch (`switch_releases`).

**Interfaces:**
- Channels:
  - Tight rows.
  - One group per category, with the four icon buttons in the heading line.
  - The row buttons are named "Move {name} up", "Move {name} down", "Edit {name}" and "Delete {name}".
  - The Edit dialog saves everything on its Save, Bot channel and Advanced permissions included.
  - Moves apply at once.
- `pub fn releases_row(community, window, cx) -> AnyElement` is exported from `server_settings` through `OpenHosts`,
  for Task 20. The releases row leaves Channels.
- Emoji & GIFs:
  - Custom emoji: the count "{n} of 250" and "Add emoji" sit in the heading.
  - The remove confirm: "Remove :{name}:?" with its body.
  - GIFs: the note, "Giphy key" (set: a "key is set" hint with Replace and Remove; Remove confirms (O1)), and Rating
    (immediate).

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Channels:
    - `channels_rows_are_tight_with_named_buttons`.
    - `channel_buttons_reachable_by_keyboard`: Tab reaches "Move general up", and Enter moves the channel.
    - `edit_dialog_saves_bot_channel_and_permissions_only_on_save`: toggling inside sends nothing; Save sends one
      batch.
    - `releases_row_is_not_in_channels`.
  - Emoji & GIFs:
    - `emoji_heading_counts_and_add`.
    - `emoji_remove_title_names_the_emoji`.
    - `giphy_key_remove_confirms`.
    - `rating_saves_at_once_with_saved`.
    - `gifs_route_lands_on_gifs_group`.
  - `channels_emoji_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test server_settings`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Channels with named actions; Emoji & GIFs".

### Task 16: New members  [after 15]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/server_settings/`:
  - `welcome.rs`;
  - `body.rs`, for the join-role draft;
  - the New members composite from Task 4.
- Create: `tests/settings_new_members.rs`.

**Already there:**
- `WelcomeSection` and `JoinRoleSection` drafts with `offer_save`.
- The Bot readiness check.

**Interfaces:**
- One `NewMembersSection` draft holds the channel, message and join role, and saves them together.
- The section loads on open; the "Load welcome settings" step is gone.
- The draft bar's Saving, Saved and failed states replace the old status lines.
- Groups:
  - Welcome message: Welcome channel, with the hint "A Bot channel"; Message, a textarea, with its hint.
  - Join role: its note, and "Role given to new members".
- Without Manage roles, the join role control stays, off, with the reason "You need Manage roles to change this."
- When the Bot is not ready: a warn banner with "Open Bot" (through the guard), and the controls dimmed and off.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `new_members_loads_on_open_without_a_load_step`.
  - `channel_message_and_role_save_together`: one save; Reset restores all three.
  - `join_role_reason_without_manage_roles`.
  - `bot_not_ready_banner_open_bot_goes_through_guard`.
  - `welcome_and_join_values_survive`: an existing welcome channel, message and join role show unchanged.
  - `new_members_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: New members in one draft".

### Task 17: Members, Bans and Moderation log  [parallel with 14–16, 18, 19]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/members/`: `mod.rs` (`settings_section`, `bans_section`,
  `menu_overlay`, `section_head`) and `modlog.rs`.
- Create: `tests/settings_members.rs`.

**Already there:**
- The person menu (Warn, Kick, Ban and timeouts), opened by right-click.
- The ban dialog.
- Unban.
- The modlog loaders.

**Interfaces:**
- Members:
  - A search field (260) and the count, 18 under the header.
  - Groups by role and presence: "Crew — 2". Reuse `member_groups` in `dilla-client/src/features/members.rs:379`.
  - Every row has a visible `⋯` (`SettingsRow::menu`) named "Actions for {name}", which opens the same menu. Its items
    read "Warn", "Kick" and "Ban".
  - The text-timeout select label is "Length", with the option "Clear the timeout".
- Bans:
  - Search and count; standard rows; "Unban" (`Tone::Accent` confirm).
  - The ban dialog field is "Reason (optional)".
  - Loading and could-not-load states.
- Moderation log:
  - A Segmented of Automatic, Manual and Voice. The first loads on open.
  - A table: When, Member, Action, By, Reason.
  - Per-kind empty states, and the footnote.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Members:
    - `members_search_and_count_line`.
    - `members_grouped_by_role_with_counts`.
    - **`member_menu_reachable_by_keyboard`**: Tab to "Actions for Ada", Enter opens the menu, Down to "Kick", Enter
      opens the kick confirm. Right-click still opens the same menu.
    - `menu_items_read_warn_kick_ban`.
  - Bans:
    - `bans_loading_then_could_not_load_with_try_again`.
    - `unban_is_accent_and_reachable_by_keyboard`.
  - Moderation log:
    - `modlog_first_tab_loads_on_open_and_tabs_switch_by_arrows`.
    - `modlog_table_columns_and_empty_states`.
  - `members_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test server_settings`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Members with a visible menu; Bans; Moderation log table".

### Task 18: Roles accordions  [parallel]

**Files:**
- Fill: `clients/desktop/dilla-desktop-ui/src/components/settings/accordion.rs`.
- Modify:
  - `dilla-desktop-ui/src/components/members/role_editor.rs`;
  - `dilla-desktop/src/screens/members/roles.rs`: `order_roles`, `RolesView`, `roles_ui`, the name draft, and
    `open_for_anchor`.
- Create: `tests/settings_roles.rs`.

**Already there:**
- `permission_patch`, `option_patch`, `color_patch` and `name_patch`.
- `SIGNAL_SWATCHES`.
- The window-global `roles_ui`.
- The "above your highest role" lock.
- The perm group strings (`perm.group.*`).

**Interfaces:**

```rust
pub struct Accordion; // ::new(id, title, summary).open(bool).failed(Option<SharedString>).on_toggle(..).child(rows)
// role_editor: five accordions — Name and display (open), General (open), Moderation, Voice, Music (closed)
pub fn summary(on: usize, total: usize) -> String; // "6 of 9 on"
// roles_ui: open set per window, kept while settings stays open, reset when it opens again; never persisted
pub fn open_for_anchor(w, anchor: &str, cx);
```

- List:
  - Highest role first, @everyone last. `order_roles` is reversed, with a test.
  - The list note.
- Editor header: Move up, Move down (icon buttons named "Move {role} up" and "Move {role} down") and "Delete role",
  all visible. The duplicate menu items go.
- Permissions:
  - All rows use toggles.
  - The five "Has no effect" permissions keep their toggle, with the tag "No effect yet" and its hint.
  - The "Permissions" bar has Expand all, which becomes Collapse all once all four groups are open.
  - Rows of a closed group are absent from the tab order.
  - A row that failed while its group is closed turns the summary `danger`: "1 did not save".
- The name is a draft; everything else saves at once with per-row Saved.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Accordion behaviour:
    - **`accordion_header_names_title_and_summary_and_expands`** (Review focus 5):
      - the header is a `Role::Button` named "Moderation, 0 of 11 on", with `aria_expanded == false`;
      - Enter opens it (`true`) and Space closes it;
      - closed rows are absent from `tab_walk`;
      - its height is ≥ 48 and the chevron turns in 150 ms (0 under reduced motion).
    - `default_open_is_display_and_general`.
    - `summary_counts_update_live`.
    - `expand_all_then_collapse_all_acts_on_four_permission_groups_only`.
    - `open_state_survives_role_and_section_switch_and_resets_on_reopen`.
  - Ordering and editor header:
    - `roles_highest_first_everyone_last`.
    - **`move_and_delete_reachable_by_keyboard`**: Tab to "Move Crew up", Enter moves it, focus stays on the button,
      and Delete opens the confirm.
  - Permissions:
    - `no_effect_permissions_stay_switchable_with_tag`.
    - `failed_permission_in_closed_group_marks_header`.
  - Name draft:
    - **`role_name_draft_holds_the_switch_to_another_role`** (Review focus 1): a dirty name, then choosing another
      role, opens the prompt.
  - Search: `search_result_inside_closed_group_opens_it_and_rings`.
  - Layout: `roles_layout_220_list_24_gap`.
  - `roles_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test server_settings`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Roles as accordions with visible move and delete".

### Task 19: Self-service roles  [parallel]

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/members/self_roles.rs`.
- Create: `tests/settings_self_roles.rs`.

**Interfaces:**
- Groups:
  - "Your roles";
  - "Roles members can give themselves", with its note;
  - "Role panel", with its note.
- Role panel rows: "Reaction that gives this role" (a 72-wide small field), "Text channel" (hint "A Bot channel"), and
  the action-only row "Post role panel".
- The member empty state reads "No roles are self-service yet."
- Choices save at once.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - `self_roles_groups_and_notes`.
  - `member_empty_state`.
  - `offer_toggle_saves_at_once_same_call`.
  - `post_role_panel_is_an_action_row_reachable_by_keyboard`.
  - `self_roles_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Self-service roles".

### Task 20: Bot and Music  [after 15]

**Files:**
- Modify in `clients/desktop/dilla-desktop/src/screens/bot_admin/`: `bot_page.rs`, `music_page.rs`, `mod.rs`.
- Create: `tests/settings_bot_music.rs`.

**Already there:**
- The capability switches with the inline "Save capabilities".
- Step-up.
- Webhooks, with the delete confirm.
- Restart, Enable, Disable and Rename.
- `dj_roles` and `dj_hint`.

**Interfaces:**
- Bot:
  - Groups:
    - `{bot}`: the status card, with the health row second;
    - Capabilities, with its note;
    - Voice: "Voice access" and "Edit in Roles";
    - Channels: its note, plus `server_settings::releases_row` from Task 15;
    - Webhooks: "Create webhook" in the heading.
  - Capabilities are a section draft on the workspace (`SlotCx.workspace`). Save asks for step-up and then sends the
    set.
  - Disable confirms (`Tone::Danger`), then sends; no client-only step-up, since the disable route takes no token
    (server-side step-up for Bot disable is a follow-up for Jonas).
  - Restart, Enable, Disable and Rename report their result in the card's hint.
  - The releases switch is immediate; turning it off confirms (`Tone::Accent`).
- Music:
  - Groups: Who can DJ ("Roles with Control music" as chips, edited in Roles), Playback and Sources.
  - The rows share one section draft (R4).
  - Labels with units.
  - The idle hint has no hard-coded 30.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - Bot capabilities:
    - **`bot_capabilities_draft_asks_for_step_up_on_save`** (Review focus 1): toggling shows the draft bar and sends
      nothing; Save opens step-up; confirming sends one set; leaving with the draft asks first.
    - `bot_disable_confirms_then_sends`.
    - `bot_actions_report_in_card_hint`.
  - Releases:
    - `releases_row_lives_in_bot_channels_and_keeps_its_value`: today's releases channel name and switch show
      unchanged.
    - `releases_off_confirms_accent`.
  - Music:
    - `music_rows_share_one_draft`: change volume and idle, one Save, one call. "Music settings saved." no longer
      appears.
    - `dj_roles_show_as_chips_and_edit_in_roles_goes_through_guard`.
  - `bot_music_a11y_lint_clean`.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.** The file above plus `--test server_settings`. Expected: pass.
- [ ] **Step 5: commit**, subject "settings: Bot capabilities as a draft; Music in one draft".

---

## Wave 4: copy, anchors, goldens, docs

### Task 21: copy cleanup, search anchors, tone default, dead API  [after waves 2 and 3]

**Files:**
- Modify:
  - `clients/desktop/strings/*.ts`, deleting only keys that no code uses and no flow doc pins (R1);
  - `clients/desktop/strings/settingsRedesign.ts` and `docs/design/flows/19-settings-redesign.md`, for keys found
    missing;
  - `dilla-desktop/src/strings.rs`, regenerated;
  - `dilla-desktop/src/screens/search/settings_index.rs`, the full anchor list.
- Modify in `dilla-desktop-ui/src/components/`:
  - `confirm_dialog.rs`: the default becomes `Tone::Neutral`;
  - the 11 `ConfirmDialog::new` sites without a tone get an explicit `.tone(Tone::Danger)`:
    - `motion.rs:361`;
    - `bot_admin/bot_page.rs:1202`;
    - `commands/announcement_form.rs:1186`;
    - `factor/forced.rs:166`;
    - `members/mod.rs:1586` and `:2332`;
    - `server_settings/body/draw.rs:321`, `:1323`, `:2102` and `:2164`;
    - `soundboard/picker.rs:1179`.
    - Line numbers will have moved; find them again with the grep in step 1.
  - `settings/row.rs`: remove `.icon()` and `GroupPosition` once no caller is left;
  - `settings/footer.rs`: remove `SettingsFooter`.
- Create: `tests/settings_copy_anchors.rs`.

**Interfaces:** anchors follow design §5 "Search anchors and keywords", plus one per row in the prototypes' `index`
arrays. `notify-sounds` is removed.

**Steps**

- [ ] **Step 1: write the failing tests.**
  - **`every_anchor_resolves_and_none_is_a_value`** (Review focus 2). For every REGISTRY entry:
    - the section opens;
    - an element with the anchor's id exists in the rendered section;
    - the label is a `t()` key's value;
    - the keywords are static.
    - No anchor is named `notify-sounds`.
  - `new_anchors_found_by_their_keywords`: each row of design §5's anchor table, by one keyword, e.g. "ringtone" →
    Ring for calls.
  - `every_confirm_dialog_passes_a_tone`: a source scan of `dilla-desktop/src`. Every `ConfirmDialog::new(` is followed
    by `.tone(` before the builder's end.
  - `no_code_uses_a_superseded_key`: a scan for the keys R1 retired.
  - `strings.flow19.test.ts` still passes, and `npm run check:copy` is green.
- [ ] **Step 2: run them.** Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run the tests.**
  - The file above, plus `--test search`, `--test settings_search` and `--test a11y`, plus
    `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`.
  - Expected: pass.
- [ ] **Step 5: commit**, subject "settings: search anchors, explicit dialog tones, copy cleanup".

### Task 22: goldens and fixtures  [after 21]

**Files:**
- Modify:
  - `clients/desktop/parity/fixtures/{user-settings,server-settings,voice-settings,notify,search,diagnostics,trust,members,bot-admin}/*`,
    with new sections and the about and safety-numbers states;
  - `clients/desktop/parity/references/linux/native/*`, re-blessed;
  - `clients/desktop/parity/tolerance.toml`, only for a measured anti-alias delta;
  - `tests/user_settings.rs` and `tests/server_settings.rs` parity entries: drop any `#[ignore]` added in wave 2 or 3.
- Create: parity entries for every section in both audiences, plus the states the design shows:
  - loading, could-not-load and empty;
  - off with a reason;
  - Saved, failed and draft-failed;
  - access changed;
  - Bot not ready;
  - the in-call bar;
  - search results and no results;
  - narrow width;
  - accordions open and closed;
  - the member's server view.

**Steps**

- [ ] **Step 1: add the parity tests.** For each frame, name the matching `docs/design/settings-redesign/shots/*.png`
  in a comment. Run them. Expected: FAIL (no reference yet).
- [ ] **Step 2: bless.** Run them with `DILLA_PARITY_BLESS=1` and look at every new golden by eye against the shot:
  layout, spacing and copy must match.
  - Browser-rendering differences are accepted.
  - Any structural difference is a bug in the owning task. Fix it there, not in the golden.
- [ ] **Step 3: run the parity tests.** Run the full parity set without bless. Expected: pass.
- [ ] **Step 4: run `npm run ci:local`.** Expected: green. Then run `npm run target:cap` and the prune script.
- [ ] **Step 5: commit**, subject "settings: parity goldens for the redesign".

### Task 23: user docs, screenshots and release notes  [after 22]

**Files:**
- Modify:
  - `README.md` "what works": Settings now has two lists with a switch, search inside Settings, About & updates,
    Safety numbers, and visible Rename, member menu and role move and delete;
  - `docs/user/getting-started.md`: § Server settings and the You sections, with the new names and places;
  - `docs/user/screenshots/manifest.json`: point `gpui-user-settings.png`, `gpui-server-settings.png`,
    `notify-settings.png`, `diagnostics-section.png` and `gpui-welcome-settings.png` at their new tests. The last one
    becomes the New members test. Add `settings-search.png` and `settings-roles.png`;
  - `docs/user/screenshots/*.png`, re-shot with `npm run docs:shots:desktop`;
  - `scripts/docs-shots-desktop.mjs`, for the new shots;
  - `clients/desktop/dilla-desktop/Cargo.toml:3` (`version = "0.2.0-alpha.43"`) and `Cargo.lock`.
- Create: `docs/releases/desktop/0.2.0-alpha.43.md`, in the shape of `0.2.0-alpha.42.md`.
  - The first line says it works with server v0.5.0 (wire 10), with no server update needed.
  - Bullets:
    - "**Settings, rearranged.**" (two lists, the switch, groups);
    - "**Search in Settings.**";
    - "**Save bar.**" (typed text waits for Save, choices save at once with "Saved", including that Profile no
      longer saves as you type);
    - "**Moved.**" (Call sounds and ringing are in Voice & audio; the push-to-talk key is set only there; Releases
      channel is in Bot; Leave server has its own item);
    - "**Visible actions.**" (Rename, the member menu, role move and delete);
    - "**About & updates.**";
    - "**Roles.**" (accordions).
  - "Please check" items:
    - a setting you had changed shows the same value after the update;
    - search for "ring";
    - rename a device by keyboard;
    - open Roles and expand all.
  - It ends with "Wire: 10".
- Test: `npm run check:release-notes`, `npm run check:docs`, `npm run check:docs-shots`.

**Steps**

- [ ] **Step 1: run `npm run check:release-notes`.** Expected: FAIL (alpha.43 has no notes).
- [ ] **Step 2: write** the docs, the notes and the version bump. The copy says what people can do and where things
  moved. It does not mention encryption.
- [ ] **Step 3: run the checks.**
  - `npm run check:release-notes`, `npm run check:docs` and `npm run check:docs-shots`;
  - `df -h /home`;
  - `npm run ci:local`.

  Expected: all green. Then run `npm run target:cap`.
- [ ] **Step 4: commit.**
  - Run `git add README.md docs/user scripts/docs-shots-desktop.mjs clients/desktop/dilla-desktop/Cargo.toml Cargo.lock docs/releases/desktop/0.2.0-alpha.43.md`.
  - Then `git commit -s --only <same paths> -F /home/thim/.cache/dg/settings-task23.msg`, subject "docs and release:
    the settings redesign (desktop alpha.43)".
  - The PR is opened only after alpha.42 is published.

---

## Spec coverage

| Spec / design section | Task |
|---|---|
| Decision 1: two lists and the switch; the gear, Ctrl+, and server menu entry points | 3, 5 |
| Decision 2: Profile on the Save bar | 7 |
| Decision 3: "No effect yet" stays switchable | 18 |
| Decision 4: Theme removed | 7 |
| Decision 5: Overview timeout and Music as drafts (R4) | 14, 20 |
| Decision 6: 920 wide column | 3, 4 |
| Decision 7: Ctrl+/ row (R3) | 11 |
| §2 Nav tree, gating, empty groups, identity, wide list | 4, 5 |
| §3 Frame, groups, rows, controls, focus ring, targets | 2, 3 |
| §4 Save model, per-row Saved and failed, draft bar | 2, 3, 5, each section task |
| §5 Migration table, You | 7–13 |
| §5 Migration table, Server | 14–20 |
| §5 Search anchors, `notify-sounds` removed | 21 |
| §6 Copy | 1, 21 |
| §7 Destructive actions and dialogs, tone rule | 2, 9, 14, 15, 17, 18, 20, 21 |
| §8 Search | 6 |
| §8b Roles accordions | 18 |
| §9 States | 2, 5, 8, 16, 17 |
| METRICS §1–§9 | Global constraints; asserted in 2, 3 and per section |
| Anti-goals: values kept, keyboard paths, no secrets in search, GPUI only | value tests in 4, 7, 8, 10, 11, 12, 15, 16, 20; keyboard tests in 8, 11, 12, 15, 17, 18, 19; search in 6, 21 |
| Release: alpha.43, client only | 23 |

## Open questions (not settled by the spec)

- **O1.** The design names no copy for the Giphy key Remove confirm. The plan uses the title "Remove the Giphy key?"
  and the body "Members can’t search GIFs until a new key is set." in Task 1, flagged for Jonas.
- **O2.** The audience switch when no server is open (DMs or home). R7 draws "You" alone.
- **O3.** The design's Keyboard row "Search in the open conversation" is void, per spec decision 7. Ctrl+K's label
  changes from "Search" to "Open search" (R3), which the design implies but does not state.
- **O4.** Not every string has copy in the prototypes:
  - the access-changed banner sentence;
  - some loading and could-not-load lines (members, invites, welcome);
  - the Updates row's non-up-to-date phases.

  Task 1 writes them in the house style and marks them in flow 19 as "plan copy, not design copy".

## Rulings (controller, 2026-12-17)

- **O1:** Accept "Remove the Giphy key?" with the body "Members can’t search GIFs until a new key is set.", and a danger
  confirm. This follows design §7: the title is a question that names the thing. If it is wrong, it is a one-line copy
  change.
- **O2:** Accept. With no server open, the switch shows "You" alone, because there is no server to switch to.
- **O3:** Accept. Ctrl+K is labelled "Open search" and Ctrl+/ "Open search (alternate key)", per spec decision 7.
- **O4:** Accept. The plan writes the missing copy in the house style and marks it "plan copy". Jonas sees every such
  line in the release notes' check list.
