# Phone design: what Claude Design returned (2026-12-25)

The return for the brief in `docs/design/mobile-handoff/` (on `main` after PR #313): the phone app for iPhone and
Android, 182 artboards on 11 pages. First read from the Claude Design canvas at version `1798229521-27be` on 2026-12-25,
and brought up to version `1798247315-f20f` and then `1798250314-640e` on 2026-12-26, and to the two returns of 2026-12-29 (last
four sections). Nothing here is edited; `SHA256SUMS` lists every file as it was read.

## Where the builders read

| What | File |
|---|---|
| Values: 43 colors, 17 type styles, 79 sizes, 28 motion values (with reduced-motion versions) | `data/dilla-tokens.json` |
| Words: 468, each with its key, where it appears, the text and its longest value | `data/dilla-words.json` |
| Screen index: 177 entries with id, name, page and states | `data/dilla-screens.json` |
| The artboards themselves, one file each, and the page layout | `canvas/*.dc.html`, `canvas/canvas.json` |

On the canvas the same content is shown as tables: `HO-1-screens-1..4` (screen index), `HO-2-colors`, `HO-2-type`,
`HO-2-sizes`, `HO-2-motion` (values), `HO-3-components` (component list), `HO-4-builders` (22 items the design leaves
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

## Our answers to `HO-4-builders`

The first version of 2026-12-26 asked these three. The design has taken the first two in, and its list no longer has any.

- **How many wrong codes send the person back to step 1: none, after a sign-in with a password.** The page of `SI-1.1` stays,
  with the digits cleared. The server spends the proof of the first step on every code, on purpose (`verifySecondFactor` in
  `internal/api/auth.go`). So the client signs in again with the password that it still holds in memory, before it sends the
  next code. Someone who came through an outside provider goes back to step 1.
- **The words of the backup-code step:** the desktop's. A code has 26 characters of A-Z and 2-7, in groups of five
  (`internal/auth/recovery.go`), and the field takes any dashes and spaces. For a refused code the phones say the design's
  "Try another one." (`SI-1.4`), as the page stays; the desktop says "Sign in again".
- **A second try must not add the phone twice:** open, it needs a look in the core.

## What version `1798247315-f20f` changed

Compared file by file with the first one: 5 files are new, 20 changed, none went away, and the other 170 are the same byte
for byte. Nothing that was there before got another value or another text.

- `States-SI-1` to `States-SI-5`: thirteen states of the last steps of sign-in that no artboard had.
- `T-413`: rows for a direct message, for a voice channel with the people under it, and for the six-digit code; the row for a
  sheet says more.
- Values: the type style `mark`, four sizes for the marks LIVE, CAM and BOT, and three for the border of an off button with
  more contrast (`HO-2-type`, `HO-2-sizes`, `V-1-type`, `V-2-space`, `dilla-tokens.json`).
- Seventeen words (`W-1` to `W-7`, `dilla-words.json`). `HO-4-builders` has three more items.
- The rest follows from these: `HO-1-screens-1`, `-3` and `-4`, `dilla-screens.json` and `canvas.json`.

## What version `1798250314-640e` changed

18 files, none new and none gone. All of it is about backup codes, a wrong code at sign-in, and the notes to the builders.

- `States-SI-1` has a fourth state, a refused backup code, and a wrong six-digit code has a text of its own. `T-A`
  says that a fresh code can be typed as often as the host allows.
- `Done`, `States-SI-1` and `States-SI-4` draw codes of 26 characters. `Done` has one to a line, breaking after a hyphen
  (`V-1-type`).
- Four words are new and two are gone. The tables `W-1` to `W-7` have 424 of the 425: `a2_code_step.that_code_did_not_work` is
  only in `dilla-words.json`.
- `HO-4-builders` and `States-SI-2` lost the notes that asked us something.
- The rest follows from these: `HO-1-screens-3`, `dilla-screens.json` and `canvas.json`.

## What the return of 2026-12-29 changed

Ten points that the builders had left open, drawn for both phones. 4 files are new, 17 changed, none went away. Nothing that
was there before got another value, and no word of the list got another text.

- `Open-1` to `Open-3` draw 29 states: who is typing, the states of a conversation that no board had, searching, removing an
  instance, several files, hidden details that stay, titles at the largest text, a sheet that leaves, the conversation on its
  side with the keyboard open, and Enter. `Open-T` has for each point the words, what a screen reader says, and the answer.
- 28 words (`W-1` to `W-7`, `dilla-words.json`). Two sizes, `typing-line-height` and `call-bar-one-line-height`, and three
  motion values, `scrim-in`, `scrim-out` and `typing-line` (`HO-2-sizes`, `HO-2-motion`, `dilla-tokens.json`).
- `T-A` has the words for a wrong code that `States-SI-1` had already.
- `HO-4-builders` has four more items: what lets a waiting phone back in, whether a left server can be told from a deleted
  account, which files keep hidden details, and whether a connected keyboard's Enter can be told from the phone's own.
- The rest follows from these: `HO-1-screens-1` and `-4`, `dilla-screens.json` and `canvas.json`.
- Ours: a message takes as many files as the instance allows, so "{n} of 10 files" has a place for that number. "You can sign
  in again later with your password and recovery key." is drawn on `Open-2`, is in no word table and leaves out the second
  factor that every account needs: it is not a word of the phones, and another one is asked for.
- In `clients/phone-core/design/catalogue.json` the new states have the kind `next`: drawn and not built. **Whoever builds one
  makes it a `screen` in the same commit**, with its looks and its reading order; only then a phone's list and tests know it.

## What the second return of 2026-12-29 changed

Six points from building, all on `Open2-1`. One file is new, 18 changed, none went away. No value and no word that was there got
another one.

- `Open2-1` draws 11 states and has a table of the words, what a screen reader says, and the answers: "Report this message"
  without red, a row for each change that is on its way or did not arrive, leaving a changed edit, more people than the phone
  knows by name, how high a sheet is, and the sentence about signing in again.
- 15 words (`W-1` to `W-7`, `dilla-words.json`). Two sizes for sheets, `sheet-content-gap-under-top-bar` and
  `sheet-cut-row-share`, `change-row-height`, and the time `change-row-appears-after` (`HO-2-sizes`, `HO-2-motion`,
  `dilla-tokens.json`). `sheet-small-max` is still in the list and is not used any more.
- `HO-4-builders` has more items. The rest follows from these: `HO-1-screens-1` to `-4`, `dilla-screens.json` and `canvas.json`.
- Where an older board disagrees with `Open2-1`, `Open2-1` is right. "Report" is still red on some of them.
- Ours: a newer change does not take the place of an older one that failed, as the engine keeps both; so both have a row. The
  sentence about signing in again is true: a new phone needs the recovery key.
- "Reaction" without its emoji is our word, for a change of which the phone does not know the emoji.
