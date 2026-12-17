# Dilla settings: measurements

Every size, padding, gap and position in the redesign, in CSS pixels. Read with `shots/measurements.png`, where the
same numbers are drawn on the real components. Values come from the prototype's stylesheet and were checked by
measuring the rendered page. Token names are the brief's Appendix A.

If a number here and the prototype differ, this file wins.

## 1. The frame

| what | value | position |
|---|---|---|
| Settings surface | whole window, fill `bg` | covers the shell |
| Frame | max width 1280, full height | centred horizontally |
| Grid | two columns: 240, then the rest | |
| Side column | width 240, full height, 1 px `hairline` right border | left edge of the frame |
| Content pane | fills the rest, scrolls vertically | right of the side column |
| Content padding | top 36, **left 44**, **right 96**, **bottom 110** | right clears the close button; bottom clears the draft bar |
| Content column | max width **720**; wide sections **920** | left aligned in the pane, never centred |
| Close button | 36 × 36 circle, 1 px `hairline-2`, fill `bg`, 16 px icon | **top 22, right 16** of the frame; does not scroll |
| "ESC" caption | `text-chip` 9.5, tracking 0.08em, `fg-3` | centred, 4 below the button |
| Return to call bar | max width 720, padding 8 / 8 / 8 / 12, radius 8, 1 px `ok-border`, fill `ok-soft` | first thing in the pane; **20** between it and the header; scrolls with content |
| Draft bar | height 52, padding 10 / 10 / 10 / 16, radius 10, 1 px `hairline-2`, fill `surface-2`, shadow s2 | fixed to the frame: **bottom 20**, left 284 (= the column's left edge), right at least 40, max width 720 |
| Scrim | `scrim`, whole window | under dialogs |

Wide sections: Channels, Members, Roles, Bans, Moderation log.

Narrow window (below 860 px wide): content padding 28 / 64 / 110 / 24; the Profile preview drops under the form;
a row's control wraps under its text; the draft bar's left becomes 264 and right 20.

## 2. Side column

Padding **20 top, 12 sides, 12 bottom**. Its blocks are stacked with a **12** gap, in this order:

| block | size | inside |
|---|---|---|
| Identity | min height 36, padding 0 / 6 | avatar 32 × 32 (circle; server: radius 9, fill `accent`), 10 gap, name 13 / 600 over handle 11 `fg-2`. Server name: DM Serif Display Italic 17 |
| Audience switch | height **32** (2 border-box padding + 26 buttons + border), radius 7, 1 px `hairline-2`, fill `bg-2` | two equal buttons, 26 high, radius 5, 2 apart, label 11.5 centred. Chosen: fill `surface-hi`, 1 px inset `hairline-2`, weight 600 |
| Search field | height **32**, radius 6, 1 px `edge`, fill `surface-2`, text 12 | 13 px icon 10 from the left; text starts 32 from the left; 10 right padding |
| List | fills the remaining height, scrolls | items stacked with a **2** gap |
| Version line (You only) | 1 px `hairline` top border, **10** above the text | `text-meta` 10.5, `fg-3` |

List parts:

| part | value |
|---|---|
| Group heading | `text-micro` 10 / 600, uppercase, tracking 0.12em, `fg-3`; padding **14 top, 10 sides, 6 bottom** (first heading: 4 top) |
| Item | height **32**, radius 6, padding 0 / **10**, 15 px icon, **10** between icon and label, label `text-sm` 12.5, `fg-2` |
| Item, hover | fill `bg-2`, label `fg` |
| Item, current | fill `surface-hi`, label `fg` 600, and a bar: 2 wide, `accent`, radius 2, at the item's left edge, **7 from its top and bottom** |
| Rule before the danger item | 1 px `hairline`, margin 10 / 6 |
| Danger item (Ownership, Leave server) | same as an item, label and icon `danger` |
| Search result | padding 7 / 10, two lines: label 12.5, breadcrumb 10.5 `fg-3`; line height 1.35 |
| Results heading | as a group heading: "2 results" |

## 3. Section header and groups

| part | value |
|---|---|
| Crumb (group name) | `text-micro` 10 / 600 uppercase, tracking 0.12em, `fg-3` |
| Title | `text-heading` 20 / 700, line height 28, **4** under the crumb |
| Intro | `text-ui` 12, line height 18, `fg-2`, max width 560, **4** under the title |
| Header to first group | **22** |
| Group to group | **28** |
| Group heading line | min height 22; `text-micro` 10 / 600 uppercase, `fg-2`; right slot (count 11 `fg-2`, select, or button) on the same line, 8 between its parts |
| Heading to card | **8** |
| Heading to note | 6; note 11.5, line height 17, `fg-2`, max width 600; **10** from note to card |
| Card | fill `surface`, 1 px `hairline-2`, radius 10 (`r-xl`) |
| Card to next card in one group | **12** |
| Footnote | 11.5, line height 17, `fg-2`, max width 600, **10** under the card |
| Banner in a section | **16** above; padding 10 / 12; radius 8; 14 px icon, 10 gap; text 12, line height 18 |

## 4. Rows

| part | value |
|---|---|
| Row | min height **58**; padding **13 top and bottom, 16 sides**; items vertically centred |
| Row divider | 1 px `hairline` between rows of a card |
| Text block to control | **20** |
| Label | `text-sm` 12.5 / 600, `fg`; tags on the label line, 8 from the label |
| Label to hint | **2** |
| Hint | 11.5, line height 17, `fg-2`, max width 460 |
| Controls in a row | **8** apart, right aligned |
| "Saved" slot | 11, `ok`, 11 px check + 5 gap; sits **8** left of the control; fades in 220 ms, shows about 1.8 s |
| Leading picture | 20 before the text block: avatar 32, profile picture 44, server icon 44 (radius 12), emoji tile 32 (radius 8) |
| Stacked row | padding **14 top, 16 sides, 16 bottom**; **10** between the text and the full-width control |
| Tight row (Channels) | min height 46; padding 8 / 10 / 8 / 16; label weight 400 |
| Action-only row | padding 12 / 16; button left aligned |
| Sub-row inside a group (a passkey under Passkeys) | an ordinary row |

A row with a label and a one-line hint is about 65 high; a label alone is 58.

## 5. Controls

| control | size | details |
|---|---|---|
| Toggle | **36 × 20**, fully rounded | off: fill `hairline-2`, 1 px inset `edge`; on: fill `accent`. Knob 16, white, 2 from the edge, travels 16 in 150 ms |
| Segmented | **30** high overall (2 padding + 26 options), radius 7, 1 px `hairline-2`, fill `bg-2` | option: 26 high, radius 5, padding 0 / 11, label 11.5 `fg-strong`; chosen: fill `accent`, label `accent-ink` 600; 2 between options |
| Select | **34** high, radius 6, 1 px `edge`, fill `surface-2`, text 12.5 | padding 0 / 30 / 0 / 10; 12 px chevron 10 from the right; widths used: 150, 160, 170, 220 |
| Text field | **38** high, radius 6, 1 px `edge`, fill `surface-2`, text 13 | padding 0 / 12; placeholder `fg-3` |
| Small field | **32** high, text 12.5, padding 0 / 10 | inline in a row: releases name 150, reaction 72 |
| Textarea | padding 9 / 12, line height 1.5, 3 rows, resizes vertically | |
| Button | **30** high, radius 6, padding 0 / 12, label 11.5, 13 px icon with a 7 gap | default: fill `surface-2`, 1 px `hairline-2`; hover `surface-hi` |
| Primary button | as button | fill `accent`, label `accent-ink` 600; hover `accent-2` |
| Ghost button | as button | no fill or border, label `fg-strong`; hover `surface-hi` |
| Danger button | as button | no fill, 1 px `danger-border`, label `danger`; hover `danger-soft` |
| Icon button | **30 × 30**, 14 px icon `fg-2` | delete variant turns `danger` on `danger-soft` on hover |
| `⋯` button | 30 × 30, 15 px icon | opens a menu |
| Slider | track **180** wide, accent fill | readout 52 wide, right aligned, 11.5 tabular, 10 from the track |
| Keycap | **22** high, min width 22, padding 0 / 6, radius 4, 1 px `control-edge-key` with a 2 px bottom edge, 11 | 4 between keycaps |
| Tag | about 18 high: 9.5 / 600 uppercase, tracking 0.08em, padding 1 / 6, radius 3 | neutral: 1 px `hairline-2`, `fg-2`. Tinted: `accent-tag` + `accent-2`, `ok-tint` + `ok`, `danger-soft` + `danger`, `warn-tint` + `warn` |
| Chip (a role) | **22** high, fully rounded, padding 0 / 9, 1 px `hairline-2`, 11 | 8 px colour dot, 6 gap |
| Status pill | **22** high, fully rounded, padding 0 / 9, 11 | 6 px dot, 6 gap; live: `ok` text and dot, 1 px `ok-border` |
| Colour swatch | **22 × 22**, radius 6 | chosen: 2 px `surface` gap then 2 px `accent` ring; "no colour": 1 px `edge` with a 12 px ban icon; 8 between swatches |
| Mic meter | 26 high, 50 segments, 2 apart, radius 1 | threshold line 2 wide, white, 4 taller than the meter above and below; scale labels 10.5 `fg-3`, 6 under |
| Focus ring | 2 px `accent`, no offset | on every control |

## 6. Accordions (Roles)

| part | value |
|---|---|
| Accordion | fill `surface`, 1 px `hairline-2`, radius 10; **8** between accordions |
| Header | a button, full width, min height **48**, padding 0 / 16, **10** between chevron, title and summary |
| Chevron | 14 px, `fg-2`; points right when closed, down when open; turns in 150 ms |
| Title | 12.5 / 600, `fg` |
| Summary | 11 tabular, `fg-2`, right aligned: "6 of 9 on", or a short description |
| Body | starts with a 1 px `hairline` rule; then ordinary rows |
| "Permissions" bar | micro heading left, ghost button "Expand all" / "Collapse all" right; **22** above, **8** below |
| Role editor header | colour dot 10, name 14 / 600, then Move up, Move down (icon buttons) and "Delete role"; 8 apart; **12** under it |
| Roles layout | two columns: list **220**, editor the rest, **24** apart, tops aligned |
| Role list item | height **38**, padding 0 / 12, 9 px colour dot, 10 gap, count 11 `fg-3` right; current: `surface-hi`, 600, 2 px inset `accent` bar at the left |

## 7. Things that float

| thing | size | position |
|---|---|---|
| Dialog | width **420** (never wider than the window minus 40), padding **20**, radius 12, 1 px `#252A33`, fill `surface-2`, shadow s3 | centred in the window on the scrim |
| Dialog contents | title 14 / 700; body 12, line height 18, `fg-2`; **10** between parts | |
| Dialog field | label 11 `fg-2`, **6** above the field; hint 11 `fg-2` under | |
| Dialog buttons | **18** above (10 gap + 8 margin), right aligned, **8** apart; cancel is a ghost button | confirm is the rightmost |
| Menu | min width **190**, padding **6**, radius 8, 1 px `#252A33`, fill `surface-2`, shadow s1 | under its button: **top 34** (4 below a 30 px button), **right edges aligned** |
| Menu item | height **30**, padding 0 / 10, radius 5, 12; 1 between items; hover `surface-hi`; danger items `danger` | |
| Menu rule | 1 px `hairline`, margin 4 / 2 | |
| Select popup | the existing popup | under the select, same width |
| Icon picker, key capture, crop | unchanged | |
| Toast | unchanged | |

## 8. Section-specific layouts

| section | layout |
|---|---|
| Profile | two columns: form (the rest) and preview card **248**, **24** apart, tops aligned, 22 under the header. Preview: radius 10, band 52 high, picture 44 overlapping the band by 22 with a 4 px `surface` ring, padding 0 / 16 / 16, name 14 / 600 8 under the picture |
| Notifications | the Server select (170 wide) sits in the Servers group's heading line |
| Voice & audio | mic test is one stacked row: text and the test button on one line (12 apart), then the meter, then the scale |
| Channels | "New category" button 18 under the header; one group per category with its four icon buttons in the heading line |
| Emoji & GIFs | count and "Add emoji" in the Custom emoji heading line |
| Members, Bans | search field **260** wide and the count on one line, 12 apart, 18 under the header |
| Moderation log | Segmented 18 under the header; table card 12 under it |
| Tables (Diagnostics, Moderation log) | cell padding **10 / 16**; header cells `text-micro` uppercase `fg-2`; 1 px `hairline` between rows; numbers right aligned, tabular |
| Danger zone | group heading in `danger`; card border `danger-border` |

## 9. Motion

| what | value |
|---|---|
| Toggle knob, accordion chevron | 150 ms, `cubic-bezier(.16, 1, .3, 1)` |
| "Saved" | fades in and out over 220 ms |
| Button and row hover | no transition |
| Reduced motion | all of the above 0 ms |
