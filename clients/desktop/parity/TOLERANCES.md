# Parity tolerances

Source: `experiments/gpui-pixel-proof` (Task 3), Linux, scale 2 (2560x1600), GPUI render against the Chromium "nohint" reference. Fixtures copied to `tests/fixtures/`.

## Linux

| gate | delta | percent | covers |
|---|---|---|---|
| whole frame | 64 | 0.5 | every pixel; catches wrong text colour, layout shift, fallback font |
| chrome | 16 | 0.2 | only pixels outside the text mask (percent of unmasked pixels); catches border and fill shifts |

Whole-frame margins (Task 3): good 0.296 %, nearest wrong 0.699 %. A 1px border-only shift scores the same as good (0.296 %): below the whole-frame gate's resolution, hence the chrome gate.

Chrome gate, fixture text mask = pixels of the reference with a channel >= 70, grown by 3 px (`TextMask::from_bright_pixels_fixture_only(reference, 70, 3)`; about 5 % of the frame). Share of unmasked pixels over delta 16, measured by the Rust path (`chrome_margins_measured_in_rust`, printed as `CHROME ...`):

| render | % over 16 |
|---|---|
| good | 0.0344 |
| (b1) border-only shift | 1.0414 |
| (b2) layout shift | 1.1698 |

(a) wrong colour and (c) fallback font change only text, so the chrome gate does not see them; the whole-frame gate does.

Chosen: `chrome_max_delta = 16`, `chrome_max_pct = 0.2`. Good passes with 0.0344 % (5.8x headroom), the border-only shift fails with 1.0414 % (5.2x over the limit). The tests assert good < limit/2 and b1 > 4x limit. Compared with the whole-frame scan (good 1.268 %, b1 2.224 % at delta 8, a 1.75x ratio), masking text lifts the ratio to about 30x.

Delta 16 sits above the residual non-text noise (good drops from 0.045 % at 8 to 0.034 % at 16) and far below the border contrast (~40). Delta 24 would also work (0.026 % vs 1.029 %); 16 keeps more sensitivity for fills.

Limits: one fixture, one Linux GPU, one Chromium. Anti-aliased glyph fringes wider than the 3 px grow would leak into chrome. The chrome gate fails with `ParityFailure::Mask` if the mask covers more than 50 % of the frame.

**The bright-pixel mask is fixture-only.** It treats every pixel with a channel >= 70 as text. That holds for the pixel-proof fixture (borders and fills peak at ~58) but not for real screens: Signal accent (#5AA8E6), brand, ok/warn/danger fills, focus rings, avatar fills, selected rows and icons are all brighter, so they and a 3 px fringe are masked and NOT checked by the chrome gate. A wrong border or fill on an accent button passes under that mask (`bright_pixel_mask_hides_accent_chrome_but_rect_mask_catches_it` demonstrates it). Screens must use `TextMask::from_rects` with real text bounds.

## macOS

Measured on macos-15 (Metal) against the **Linux web references** (macOS CI plan, decision D-A: no macOS goldens), over
119 honest screens (run 43838350768), with the deliberate defects on `shell/channel-view` and `-b` (run 43847238361):

Note: the web frames of `commands/reminders` and `shell/channel-view` named below were retired in the open-source pass (2026-11-28; GPUI goldens `native/commands-reminders`, `native/shell-channel-view` replace them). The figures are the measurements of 2026-11 and are kept as history; `shell/channel-view-b` still has its web frame.

| gate (`[macos]`) | honest median | honest worst | limit | defect it must catch |
|---|---|---|---|---|
| whole frame, delta 96 | 0.12 % | 0.36 % (`commands/reminders`) | 0.8 % | fallback font 1.78 / 2.14 %; 1 px shift 1.59 / 1.76 % |
| chrome, delta 16 | 0.056 % | 0.185 % (`sign-in/factor`) | 0.4 % | 1 px shift 0.73 / 0.61 % |
| colour, 2 px radius, delta 2 | 0.087 % | 0.68 % (avatar and picture screens) | 0.3 % | hairline recoloured 0.58 / 0.60 %; surface recoloured 27.6 / 24.8 % |

The eight avatar and picture screens get their own colour limit in `[macos_screens."<fixture>"]`, 2x their honest score.
`polls/card` gets its own chrome limit too, 1.17 %: 2x its honest macOS score, 0.586 % (run 44883563855). That is the
same half-pixel row-top snap Jonas accepted on Linux (Task 40, see "Linux per-screen").
Batch 4 retired the web frames of `polls/card`, `members/profile-card` and `members/profile-card-b` ("Retired web frames"),
so they are compared with their GPUI goldens and look their limits up as `native/<golden>`; the release macOS run
47173835760 failed the two profile-card screens because their limits still sat under the old fixture keys (0.3 % default
applied: 0.6273 and 0.4737 %). The limits moved unchanged to `native/members-profile-card` (colour 0.86 %),
`native/members-profile-card-b` (colour 0.73 %) and `native/polls-card` (chrome 1.17 %); none was raised. The test
`no_per_screen_limit_names_a_retired_fixture` (tests/screen.rs) fails on any per-screen key that names a retired fixture.
The GPUI-only golden `native/voice-camera-tile` (made on Linux, four camera pictures) gets its own colour limit,
0.72 %: 2x its honest macOS score, 0.3604 % (run 46504892931, desktop polish 1, once the stage's tiles grew). Native
goldens look up their own limits as `native/<golden>`.
The GPUI-only golden `native/soundboard-open` (made on Linux, the soundboard's picker open over a community call,
alpha.38) gets its own colour limit, 0.64 %: 2x its honest macOS score, 0.3176 % (run 49204635376). The same run failed
twenty other voice screens at 0.30 to 0.35 %; those were not honest scores. The soundboard added a third button to the
voice panel's action row (camera and share narrowed), and their Linux goldens still showed two. Linux passed them anyway
(the moved glyphs are 0.11 % of the frame, under its 0.3 %), and macOS's own raster difference took them over. Their
goldens were made again with three buttons; none got a per-screen limit.
The GPUI-only golden `native/reactions-picker-search` (made on Linux, the emoji picker filtered to "par", alpha.42) gets
its own whole-frame limit, 1.64 %: 2x its honest macOS score, 0.8170 % (run 50041989052), from Apple Color Emoji's bitmaps
in a grid of emoji. It sits under the 1.78 % fallback-font defect but by less than the plan's 2x margin (controller ruling,
alpha.42). The same run found two harness gaps on macOS, both fixed rather than tolerated: CoreText shapes an emoji ZWJ
sequence into zero-advance glyphs before the one that draws it, which the text probe dropped (it read a kiss as its last
person; `a_zero_advance_glyph_shows_with_the_glyph_its_cluster_ends`), and text of two sizes centred on one row sat
more than 2 px apart, so the macOS text rule groups boxes into rows within 4 px (Linux keeps 2 px;
`another_os_reads_a_row_of_two_sizes_as_one_row`).
With the emoji read whole, `native/reactions-emoji-grid-b` (the picker's full grid, wire 10's emoji set) reached its
pixel gate on macOS and scored 1.1925 % (run 50063196880). It gets a whole-frame limit of 2.39 %, twice that: over the
1.78 % fallback-font defect, so on that one screen the whole-frame gate cannot catch a fallback font on macOS; the text
sidecar and the glyph-presence gate still do (controller ruling, alpha.42).

The GPUI-only goldens `native/members-profile-card-native` and `native/members-profile-card-picture` (made on Linux,
Björn's profile card as the native app draws it, without and with a picture) get their own colour limit, 1.27 %: 2x
the higher honest macOS score, 0.6331 % (0.6309 % for the picture; measured on a macOS 27 Mac in the settings redesign's
Task 22, the coordinator's macOS run 0.6273 %). Both failed the shared 0.3 % at the merge-base as well: the avatar's
scaled circle and the band, as on the other profile screens above, not a change of the redesign.

The voice room's GPUI-only goldens (made on Linux, server 0.7.0 and desktop alpha.53) `native/sound-edit-icons`,
`native/sound-menu`, `native/sound-menu-other`, `native/stage-900-members` and `native/stage-900-twelve` met macOS first on
the release PR (#334, run 52943514096) and scored 0.3453, 0.3088, 0.3056, 0.3260 and 0.3239 % there, from the sound
glyphs and the tile avatars. Unlike soundboard's twenty voice screens above, these are honest scores: Linux scores
0.0000 % on all five against the same goldens (measured on the joined tree, `DILLA_PARITY_MEASURE`), so nothing the
goldens show is out of date. Each gets a colour limit of twice its score: 0.70, 0.62, 0.62, 0.66 and 0.65 %.

**Margins.** The plan asks every limit to sit at least 2x above the worst honest screen and 2x below the defect. Whole
frame clears both (2.2x / 2.2x). Chrome is 2.16x above honest but 1.5–1.8x below the shift; colour is 1.9x below the
recoloured hairline, and the screens that score above 0.3 % honestly carry their own per-screen limits. **Jonas, 2026-11-16: accepted as measured; tighten later
with more data.** Every screen passes under these limits (run 43847238361).

CI never sets `DILLA_PARITY_MEASURE` (it turns every check into a measurement): `check-ci-workflow.mjs` refuses it.

### Glyph presence (macOS CI plan, Task 1)

`text_draws_glyphs` (tests/harness.rs, `glyph_coverage` in src/glyphs.rs): every line box `text-bounds` reports on
`shell/channel-view` must hold ink, a pixel whose largest channel is more than 48 off the box's most common colour, on
at least 2 % of the box. A line is inked at that share; the test asks for at least 30 lines, 90 % of them inked.
`noop_text_system_draws_no_glyphs` draws the same screen with GPUI's `NoopTextSystem`
(`DILLA_AUTOMATION_TEXT_SYSTEM=noop`), which is what a macOS build without gpui-pre-platform's `font-kit` gets: the
"no text at all" bug of 2026-11-16.

| frame | lines | inked | ink % |
|---|---|---|---|
| Linux (lavapipe), honest | 66 | 66 | 15.2 |
| macOS (Metal, macos-15), honest | 66 | 66 | 17.2 |
| either OS, `NoopTextSystem` | 66 | 0 | 0.0 |

The Noop text system still lays the lines out (its metrics are fixed), so the boxes come back and stay empty.

### Traffic-light clearance (macOS CI plan, Task 2)

`macos_header_clears_the_traffic_lights` (macOS only) draws `shell/channel-view` and `-b` with the shipping title bar
(`DILLA_AUTOMATION_WINDOW_CONTROLS`) and asks that no text line and no tracked element but the window's root, the bar
and the drag strip intersect `dilla_desktop::MAC_TRAFFIC_LIGHTS` (12, 16, 54 x 16: the three AppKit button frames at
`MAC_WINDOW_BUTTONS`). On macos-15 nothing does. Its control, `a_bar_without_the_inset_is_under_the_traffic_lights`
(every OS), draws the web bar 14 px in and finds the brand mark (`topbar-brand` 14,13 18x18) and two text lines there.

## Windows

All four values are exact placeholders (0 / 0.0): PENDING-CI. GPUI's headless mode has no renderer on Windows, so
Windows parity is measured with a real window later.

## Linux per-screen

Eight screens carry their own Linux limits in `[linux_screens."<fixture>"]` (Jonas 2026-11-19: "fix crop, tolerate emoji"),
each 2x its honest score, the way the macOS ones are. (`user-settings/appearance-compact` carried a limit of 0.26 until desktop polish 1
moved it to a native reference.) Scores are the `DILLA_PARITY_MEASURE` lines of the Linux run.

| screen | gate | before the crop fix | after | limit | reason |
|---|---|---|---|---|---|
| `attachments/cards-b` | chrome | 1.4499 | 0.4162 | 0.84 | as cards, over nine tiles |
| `attachments/cards-b` | colour | 2.6966 | 1.0786 | 2.16 | as cards, over nine tiles |
| `reactions/many-wrapping` | chrome / colour | 0.2392 / 0.2719 | unchanged | 0.48 / 0.54 | colour emoji bitmap scaled to 15 px otherwise than Skia's (raster) |
| `reactions/many-wrapping-b` | chrome / colour | 0.2331 / 0.2545 | unchanged | 0.47 / 0.51 | as many-wrapping |

All of it is raster resampling, invisible to the eye at the screen's size: the trip crops (reference, GPUI, difference > 24)
show the same pictures, the same rounded 8 px corners and the same chip and cell positions.

**The emoji advance is the web's.** Chromium's `layout.json` (shot with `shoot.mjs --out`) gives every reaction chip a width of
42.67 px (a pitch of 46.67 with the 4 px gap) and its count at x 422.36, 469.03, 515.70, 562.38, ...; GPUI's `text-bounds` put
the same counts at x 422, 469, 516, 562, 609, 655, 702, 749, 795, 842, 889, 935 (whole pixels), the same pitch to rounding.
The 12 picker emoji sit in fixed 38.5 px cells (the web's emoji span is 23.72 px wide at 19 px, every one alike), and both
frames put every glyph in the same cell. So the advances match and the residue is the bitmap face's raster alone.

macOS does not use these entries; the five tests stay `#[ignore]`d there until its own limits are measured.

**`voice-settings/mic-test-running{,-b}`: the automatic threshold (Task 33, no limit raised).** The web's frame shows the line at
-70 dB and "threshold -70 dB", GPUI's at -38 dB. The rule is the same on both sides (start at -38 dB, then the room's noise floor plus 18 dB, held between -38 and -30 dB; the native gate's test is
`automatic_starts_at_minus_38_then_follows_the_floor_plus_18`). The web fixture's microphone is silence (`silence.wav`), so by the
shot its floor has fallen to the dead-silent end and the line sits on the -70 clamp; GPUI's headless test has measured no frame yet
when it captures and shows the resting -48. It is the fixture's noise floor at capture time, not a drawing difference: the line is
`left: ${threshold - MIN}%` of the meter's width on both sides (`SensitivityMeter::line_fraction`, `threshold_x_is_proportional`).
The screens pass the shared gate (chrome 0.1638 / 0.0877).

## Retired web frames (the rail change, Jonas 2026-12-02)

The desktop rail gained the `@` tile (the unread mention count, opening the mentions inbox) under the DMs tile, and the DMs
tile's glyph became messages-square (Jonas approved both). The web client's frames have one tile and the old glyph, so every
screen whose rail is in the shot now misses its web reference by the rail's pixels. Jonas, 2026-12-02 ("Retire web frames"):
those screens drop the web comparison and are held to their own GPUI golden, as `commands/reminders` and `shell/channel-view`
were in the open-source pass. **No limit was raised.**

Each name below fails its Linux gate only because of the rail. The check: the rail column (x < 112 px, below the top bar) holds
12 000 to 14 000 pixels over the gate's delta against the web frame, 0.22 to 0.34 % of the frame; the screen's measured
score less that (an estimate: the gates mask text, the rail count does not) is 0.03 to 0.19 % for the chrome gate (limit 0.2 %), 0.21 to 0.31 % for the whole-frame gate (limit 0.5 %) and
0.14 % for `polls/card`'s colour gate (limit 0.3 %), which is what each passed with before. The list is
`parity/retired-web-frames.txt` (one fixture name a line); `assert_screen` sends each name to
`assert_native_screen_of_fixture`, which replays the fixture's own steps and compares with `native/<name, / as ->-2x.png`
under the `native/<name>` limits of this file (the Linux ones, none set per screen). The web frames and their sidecars are
deleted (`polls/card-b`'s sidecar stays: `fixture/polls.rs` reads its time shift). A golden is blessed with
`DILLA_PARITY_BLESS=1` and looked at by eye.

Retired later (ruling R28, extending "Retire web frames", batch 4 final wave): `members/context-menu`,
`members/context-menu-b`, `members/profile-card`, `members/moderation-dialog` and `members/moderation-dialog-b`. Their web
frames missed by more than the rail, and every difference beyond it was looked at (web frame against native render) and is an
approved batch-4 feature, which the scrapped web client can never show:

- `members/context-menu`, `members/context-menu-b`: the person menu's **Block** item (batch 4 Task 15) under Edit roles,
  which lengthens the menu by one row.
- `members/profile-card`: the profile card's **Block** button (Task 15) beside Message, Roles and Edit, which narrows the
  Message button.
- `members/moderation-dialog`, `members/moderation-dialog-b`: the same Block item moved the fixture's keyboard path (seven
  Downs from Profile) from **Kick** to **Text timeout**, so the new frame showed the timeout dialog. Each fixture takes one more
  Down, so the native golden shows the Kick dialog its web frame showed; the dialog itself is unchanged.
- Present before batch 4 and within the gates then, so not new: the own user panel reads "idle" where the web frame reads
  "online" (the native golden of `members/profile-card-native` at the batch's base has it too), and the long server name is
  cut with "…" where the web frame clipped it.

Their web frames and sidecars are deleted and each is held to `native/members-<name>` (blessed, looked at). No limit was
raised.

Re-blessed in the same wave (no web frame involved): `native/commands-modlog-dialog` (the rail, and the **Load voice
actions** button of Task 10) and `native/user-settings-sign-in` (its PNG had been blessed outside the fixture's UTC pin in
polish batch 2: it read 13:08 where its sidecar and every run read 11:08).

Retired in a last step (ruling R28), after CI's gpui-linux-x64 failed it (chrome 0.5109 % against 0.5 %; 0.4087 % locally; 0.2812 %
before batch 4): `reactions/emoji-grid`. Web frame against native render, viewed: the rail column (x < 112 px; 12,671 of the
17,403 pixels over 64 differ there) is the whole growth, the batch-4 rail (the DMs tile's glyph, the new `@` tile with its
hairline, which moves the server tiles down) that the web frame can never show. The 4,732 pixels outside the rail are the
picker's colour emoji (the raster difference its old row named), the own user panel's "idle" where the web frame reads "online"
and the server header's text, none of them new. Web frame and sidecar deleted, held to `native/reactions-emoji-grid` (blessed,
looked at). No limit raised.

Retired by live bug T9 (Jonas, 2026-12-04, two sound switches): `notify/settings` and `notify/settings-b`. The web section has
one switch for the join, leave and ring sounds; the desktop now has a "Sounds" heading over two, "Call sounds"
and "Ring for calls", which the scrapped web client can never show. Web frames and sidecars deleted, held to
`native/notify-settings` and `native/notify-settings-b` (blessed, looked at). No limit raised. The GPUI-only
`native/notify-sounds-in-call` shows the section in a call, with the close button inside the "Return to call" bar.

Linux per-screen limits of retired fixtures (`attachments/cards`, `reactions/emoji-grid`, `polls/card`) were deleted as dead:
they excused the raster and half-pixel differences against the web frame, and the native golden is a GPUI frame made on
Linux, so the shared limits apply (its Linux native lookup reads `[linux_screens."native/<golden>"]`, none set). The
history rows of those limits are gone from the "Linux per-screen" table; the figures above stay as the record.

Retired (109): `app/toast`, `attachments/cards`, `attachments/media-player`, `attachments/media-player-b`, `commands/private-result`, `commands/reminders-b`, `members/pane`, `members/pane-b`, `members/profile-card-b`, `messages/code-block`, `messages/code-block-b`, `messages/compact`, `messages/conversation-actions`, `messages/conversation-actions-b`, `messages/edit`, `messages/edit-b`, `messages/log-earlier`, `messages/log-earlier-b`, `messages/mention`, `messages/mention-b`, `messages/moderate-remove`, `messages/moderate-remove-b`, `messages/reply-compose`, `messages/reply-compose-b`, `messages/slow-mode`, `messages/slow-mode-b`, `messages/typing`, `messages/typing-several`, `notify/dm-badge`, `notify/dm-badge-b`, `notify/unread-badge`, `polls/card`, `polls/card-b`, `polls/dialog`, `polls/fallback`, `polls/fallback-b`, `reactions/bar`, `reactions/emoji-grid-b`, `ring/afk`, `ring/banner`, `search/palette`, `search/palette-b`, `search/results`, `search/results-b`, `search/scope-settings`, `search/scope-settings-b`, `shell/categories`, `shell/categories-b`, `shell/conversation`, `shell/conversation-b`, `shell/header-tooltip`, `shell/header-tooltip-b`, `shell/panes-resized`, `shell/panes-resized-b`, `shell/reconnecting`, `threads/count`, `threads/count-b`, `threads/pane-compact`, `threads/pane-open`, `threads/poll-card`, `threads/reply-chip`, `threads/reply-chip-b`, `threads/reply-compact`, `voice/stage-b`, `shell/channel-view-b`, `members/context-menu`, `members/context-menu-b`, `members/moderation-dialog`, `members/moderation-dialog-b`, `members/profile-card`, `reactions/emoji-grid`, `notify/settings`, `notify/settings-b`, `bot-admin/health-channels`, `bot-admin/health-channels-b`, `bot-admin/music`, `bot-admin/music-b`, `diagnostics/section`, `diagnostics/section-b`, `server-settings/afk`, `server-settings/afk-b`, `server-settings/channels`, `server-settings/danger-b`, `server-settings/gifs`, `server-settings/gifs-b`, `server-settings/invites`, `server-settings/invites-b`, `server-settings/join-roles-b`, `server-settings/overview`, `server-settings/overview-b`, `user-settings/appearance`, `user-settings/appearance-b`, `user-settings/devices`, `user-settings/devices-b`, `user-settings/profile`, `user-settings/profile-b`, `user-settings/profile-short-wide`, `user-settings/profile-short-wide-b`, `voice-settings/enhanced-unavailable`, `voice-settings/enhanced-unavailable-b`, `voice-settings/mic-test-running`, `voice-settings/mic-test-running-b`, `voice-settings/section`, `server-settings/bans-b`, `server-settings/members`, `server-settings/members-b`, `server-settings/moderation-log-b`, `server-settings/roles`, `server-settings/roles-b`.

Retired later (ruling R24, Part C wave 2): 30 settings frames (bot-admin health-channels and music, diagnostics/section,
server-settings afk, channels, danger-b, gifs, invites, join-roles-b and overview, user-settings appearance, devices and
profile with their B frames and profile-short-wide, voice-settings section, mic-test-running and enhanced-unavailable). The
settings nav gained **Sync** after Devices (the desktop's account sync section, which the scrapped web client never shows), so
every settings frame missed its web gate on the nav column. The check, per frame: the native golden's text holds "Sync" once,
and the pixels over the 64-level delta outside the nav column are 0.008 to 0.300 % of the frame, under the whole-frame gate's
0.5 % (task-10-report.md, "Golden rebless"). The four profile macOS colour limits moved unchanged to `native/<golden>`.

Retired with them (the same ruling, a follow-up): 6 member-area settings frames that live in `tests/members.rs` and so
were not in that run (server-settings members, roles and their B frames, bans-b, moderation-log-b). They failed their web
gate on the same Sync nav item. With Sync taken out of the nav, all of them passed their web gates again. The shot without
Sync and the shot with it differ by 0 pixels outside the nav column, at a threshold of 0 (task-10-report.md, "Member
settings frames"). `server-settings/bans` and `server-settings/moderation-log` still pass their web gates and keep them.
The native goldens `server-settings-self-roles{,-b}` were reblessed on the same check (text gains "Sync" only; -a loses
"Welcome messages" below the window's edge).

**Anti-aliasing drift found in the same rebless (ruling R25).** Five native goldens (`bot-admin-installed`,
`server-settings-bot-channel`, `server-settings-channel-permissions{,-b}`, `voice-settings-section-b`) differed from today's
render outside the nav as well: 5 to 202 pixels over 4 levels, at most 19, all on the round edges of toggles, their knobs and
slider thumbs. A shot of today's code with the Sync nav item taken out differs from those goldens by exactly the same
pixels, and from the shot with Sync by none outside the nav, so it is drift of the renderer's round-shape anti-aliasing since
those goldens were blessed (well under every gate's delta), not this change. They were reblessed with it.

## Text sidecars (desktop polish 2)

The gates above all mask the pixels inside text boxes, so a wrong or missing string passes them. A native golden
(`references/linux/native/<golden>-2x.png`) therefore has a `<golden>-2x.txt` beside it, the strings the app drew
(`parity/src/text_check.rs`): one line per box in reading order, a box's wrapped lines joined with a tab. The text check
has no tolerance on the words. Linux compares every line byte for byte (`TextRule::Exact`), except for a cut. macOS, and the
one-system-font control run, use `TextRule::WholeLines`: spaces and tabs are removed from both sides of a box, so wrap points
are free, and the box must then be equal, except for a cut.

**A cut is compared by prefix on every OS** (ruling R15, after CI cut "to your mess…" at "messa…" where the golden had "mess…":
where the text system cuts a line with "…" follows the fonts on the machine, here the fallback face of ¯\\_(ツ)_/¯): when
either side ends in "…", the text before it must be a prefix of the other side's (both cut: the shorter of the two a prefix of
the longer; one cut: its text a prefix of the other, whole, line), and never an empty prefix. Uncut lines stay exact.

**Platform labels** (ruling R16): a golden says "Ctrl K" and "Dilla on Linux" because Linux made it. On macOS the golden's
labels are put through the pairs the app derives from its own key-label formatter (`dilla-desktop/src/key_labels.rs`, the
automation command `platform-labels`, `parity::map_platform_labels`): "Ctrl K" reads "⌘ K", "Ctrl⇧M" "⌘⇧M", "Linux" "macOS".
No table of labels lives in the harness; a new label that differs by platform goes through `key_labels` with the platform as an
argument and is mapped with no change here.

**Time zone**: a drawn fixture runs in UTC (the web shooter's zone), pinned in the app (`format::pin_utc`, set with the locale
pin) so `TZ` and the machine's zone decide nothing a frame draws. Spec: desktop polish 2 §5. Details and the bless variables:
`references/linux/README.md`, "Native goldens carry a text sidecar since desktop polish 2".

## How screens supply the mask

The automation interface reports text element bounds (`ElementInfo`); a screen test converts them to device pixels (logical x scale) and builds `TextMask::from_rects`. `TextMask::from_bright_pixels_fixture_only` must not be used by screen tests.

## Colour gate (Task 5)

The chrome gate's delta of 16 cannot see a fill or border one design token off: the dark ladder steps by 3 to 5 (BG 8,9,11;
BG_2 11,13,16; BG_3 13,16,20; HAIRLINE 26,29,35; HAIRLINE_2 35,40,49). The colour gate (`colour_*` in `tolerance.toml`, only
outside the text mask) asks for each pixel: is its colour within `colour_max_delta` (2) of some reference pixel within
`colour_radius` (2 device px) of it? A line or edge a pixel out of place still finds its colour; a wrong colour does not.
Measured on the two shell fixtures, share of unmasked pixels with no such neighbour:

| frame | % |
|---|---|
| channel-view, honest | 0.118 |
| channel-view-b, honest | 0.092 |
| channel-view, BG_2 surface recoloured to BG_3 | 27.6 |
| channel-view-b, the same | 24.8 |
| channel-view, hairlines recoloured to HAIRLINE_2 | 0.586 |
| channel-view-b, the same | 0.614 |

Chosen: `colour_max_pct = 0.3` (honest 2.5x under, a recoloured border 2x over, a recoloured surface 80x over). The
honest numbers are the layout's real 1 px differences beyond the radius and anti-aliased curves; a border recoloured on
only part of a screen moves the share less, so the gate sees whole-class errors (every hairline, every panel), not one
divider. macOS: see "macOS" above; Windows is a placeholder (PENDING-CI).

The Task 3 evidence images in `tests/fixtures/` are cropped to the bottom 1000 rows (y 600..1600) of the 2560x1600 renders:
the margins above were measured on the full frames, and the tests still hold on the crop.

## Motion (Task 36b)

The references are shot with reduced motion, so the parity fixtures run the app with GPUI's `reduce_motion` set: no entrance
(`d-up`) and the equaliser bars at full height, as the web's zeroed `--duration-*` tokens leave them. Accepted differences
from the web's animation, none visible in a reference:

- `d-bar`'s first beat: CSS keeps the second and third bar at rest height until their delay (beat/4, beat/2) has passed;
  the desktop draws them at the phase they would have, once, at the start.
- "Reduced motion: Use system setting" follows the OS (Windows animation setting, macOS Reduce motion, GNOME `enable-animations`
  through the portal on Linux; other Linux desktops animate), read again at most every 10 s on a state change, not on the
  OS's own notification.
- The dock's compact row draws no equaliser, as the web's does not (the task brief named it by mistake).

### Live indicators (Task 36e)

The speaking meter, typing sweep, pending spinner, ring wave and jump-to flash all draw their reduced-motion form in the
references (the same `reduce_motion` as above): full meter bars, a still sweep gradient, an upright spinner, the plain 2px
`--ok` ring, and MessageRow.css's own reduced form of the flash (the tint plus an inset 2px `--accent` edge).

The top bar has no brand caret (Jonas, 2026-11-25, over the prototype's TopBar `d-caret`). This one is a visible difference:
the web references still draw the caret, and the desktop's top bar passes them only because the missing caret is within the
shared limit.

Accepted differences from the web's animation, none visible in a reference:

- The speaking meter and the typing sweep fade as the web's `opacity` transitions do (`--duration-fast`, `--duration-turn`,
  `ease`); one difference: the fade-out of the sweep is drawn at rest, centred, as the web's (its animation is removed when
  typing stops), and the meter's keeps bouncing while it fades.
- Typing again while the sweep fades out starts its fade-in from 0 (a new transition, a one-frame dip); the web's `opacity`
  transition reverses from where it is. Brief, and not in a reference (Task 36e).
- `d-row-flash`'s tint is a layer in the row, under its content, standing in for the row's background (the row has no fill of
  its own and no hover style while it flashes, as a CSS animation beats both). A focused flashing row under reduced motion
  loses its focus ring to the flash's edge, as the CSS's `box-shadow` replaces the other shadows.

### Overlays, toasts and badges (Task 36d)

Menus, dialogs, pickers, the toast, the tooltip, the scrims and the badges all draw their reduced-motion form in the
references (the same `reduce_motion`): in place, opaque, full size. Accepted differences from the web's animation, none
visible in a reference:

- `d-modal` and `d-toast` also scale (`0.985` and `0.96` from the first frame). GPUI cannot scale an element and what is in
  it, so the desktop draws their fade and their 8px (modal) or 10px (toast) settling and not the scale: a 300px menu is 2px
  narrower for the first frames on the web. `d-pop` (the channel-row pill, the rail badge, the bell's count) is only a scale,
  so it is drawn: the badge is rebuilt at each scale about its centre (every length and its text multiplied), over a hidden
  full-size copy that keeps the layout, so its text is laid out at fractional sizes for the pop (the web scales the
  rasterised glyphs).
- The dialog's and the search palette's backdrops are a layer of their own over the window (`d-fade` on that layer), the panel
  above it entering by itself, as the web's `::backdrop` and `<dialog>` do.
- The share picker is a `Dialog` here (the web's is a popover above the Share button), so its panel enters with the
  popover's `--duration-popover` but a scrim fades in behind it.
- The video player's ⋮ menu is the app's `ActionMenu`, so it enters with `d-modal` over 160 ms; the web reference's is
  Chromium's native overflow menu, which has none. The shot is taken still (every shot through the automation driver and the
  video-player test sets reduced motion), so it compares the end state.
- Overlays repaint at the display's frame rate while they enter (at most 450 ms).
- Entrances of Task 36c (Jonas 2026-11-21, "Fade + slide is enough"): `d-up`, `d-invite-up`, `d-poll-card-entry`,
  `d-poll-answer-entry`, `d-log-fade`/`d-log-rise` and `d-fade` are drawn as their opacity and offset, which GPUI can put on
  a subtree. The log's 6px rise moves the log's content, not its scroll box. `d-pop` (the reaction chip, the poll voters) is
  only a scale, so it is drawn with the rebuild-at-scale helper, as the badges are. No entrance of 36c has a `scale(...)`
  part on a subtree; `d-sheet-up` and `d-in` have no desktop site (phone sheets; `d-in` is used nowhere on the web).
- The message log remembers each row's entrance by the message's key (the web's row is a DOM node that mounts once), so
  scrolling a row out of the drawn range and back, or any redraw, never plays it again. A file card, a poll card, a reaction
  chip and a poll voter, which live in a row the log may not draw, start at their first draw instead of at the row's mount (a
  row that arrives off screen plays them when it is first scrolled to).
- Entrances ask for a frame at the display's rate while they run (a message row: at most 380 ms plus its stagger, the first
  paint's last row 1.14 s); nothing asks once they are over.
