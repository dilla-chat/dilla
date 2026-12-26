# Phone design: what Claude Design returned (2026-12-25)

The return for the brief in `docs/design/mobile-handoff/` (on `main` after PR #313): the phone app for iPhone and
Android, 177 artboards on 10 pages. First read from the Claude Design canvas at version `1798229521-27be` on 2026-12-25,
and brought up to version `1798247315-f20f` on 2026-12-26 (last section). Nothing here is edited; `SHA256SUMS` lists every
file as it was read.

## Where the builders read

| What | File |
|---|---|
| Values: 43 colors, 17 type styles, 74 sizes, 24 motion values (with reduced-motion versions) | `data/dilla-tokens.json` |
| Words: 423, each with its key, where it appears, the text and its longest value | `data/dilla-words.json` |
| Screen index: 172 entries with id, name, page and states | `data/dilla-screens.json` |
| The artboards themselves, one file each, and the page layout | `canvas/*.dc.html`, `canvas/canvas.json` |

On the canvas the same content is shown as tables: `HO-1-screens-1..4` (screen index), `HO-2-colors`, `HO-2-type`,
`HO-2-sizes`, `HO-2-motion` (values), `HO-3-components` (component list), `HO-4-builders` (21 items the design leaves
"to be confirmed by the builders", each with its artboard), `HO-5-rules` (R1 to R16) and `HO-6-not-designed` (20
items that are not in the first version). `W-1..7` are the word tables, `K-1..6` the component sheet, `T-*` the
"what else happens here" tables, `States-*` the states (up to three per artboard, each under its own name), `V-*`
the earlier value boards.

The artboard files load fonts from Google Fonts when opened in a browser; they are reference material, not shipped.

## Decisions that came back with it

- The control edge on phones is `#5C636E` (3:1 or better on five surfaces) and `#767D89` on the two surfaces where
  that misses (surface high, toast). Pressed backgrounds reach 2.96 and were left: the state lasts while a finger
  is down.
- Do not disturb: no ring and no notification; the conversation keeps "Missed call" with "Call back", and the missed
  call stays in Activity without a mark on the tab.
- One local-network explainer serves both platforms. Android's permission to show a call over the lock screen is
  rule R16, explained in Notifications and again after the first missed call.
- A wrong recovery key and damaged recovery data share one screen with two texts; the first text shows until the
  core can tell the two apart (a core follow-up).
- Android has stills and rules, no clickable prototype. Camera sending is marked "later".
- Not viewed by the designer at full size: `HO-2-sizes`, `T-C`, screen index parts 2 to 4 (measured for cut-off,
  overlap and contrast only), `W-5` to `W-7` (viewed at reduced size), and the rebuilt screen index after a
  duplicated Android artboard was removed. R13 and R14 name iOS 27 and Android 17, which could not be checked.

The step-by-step reports and the rulings on them are in the session ledgers, not here.

## What the version of 2026-12-26 changed

Compared file by file with the first one: 5 files are new, 20 changed, none went away, and the other 170 are the same byte
for byte. Nothing that was there before got another value or another text.

- `States-SI-1` to `States-SI-5`: thirteen states of the last steps of sign-in that no artboard had.
- `T-413`: rows for a direct message, for a voice channel with the people under it, and for the six-digit code; the row for a
  sheet says more.
- Values: the type style `mark`, four sizes for the marks LIVE, CAM and BOT, and three for the border of an off button with
  more contrast (`HO-2-type`, `HO-2-sizes`, `V-1-type`, `V-2-space`, `dilla-tokens.json`).
- Seventeen words (`W-1` to `W-7`, `dilla-words.json`). `HO-4-builders` has three more items.
- The rest follows from these: `HO-1-screens-1`, `-3` and `-4`, `dilla-screens.json` and `canvas.json`.
