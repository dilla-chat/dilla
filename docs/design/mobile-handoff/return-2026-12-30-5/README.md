# Phone design: "open points 5" (2026-12-30): reading a conversation on a real phone

What Claude Design returned for the fifth list of open points: 33 boards and four tables (type, spacing, colours and words),
the words as data (15 keys) and the values as data. It is a design of its own beside the earlier returns, with one board to
a file. Nothing in the files is edited; `SHA256SUMS` lists them as they were read. Every board's name starts with `R5-`.

| What | File |
|---|---|
| The boards | `canvas/R5-*.dc.html`, `canvas/canvas.json` |
| The tables of type, spacing, colours and words | `canvas/R5-V-type.dc.html`, `R5-V-spacing`, `R5-V-colours`, `R5-T-words` |
| Fifteen new words | `data/dilla-words-5.json` |
| Every value of the tables | `data/dilla-type-5.json` |

Where an older board disagrees with one of these, these are right. `scripts/gen-phone-design.mjs` reads the words with those
of the earlier returns; `clients/phone-core/design/values.json` holds the values (its `type` and the sizes read from
`R5-V-spacing`), and its catalogue names every board with what only the board shows.

## The rulings of 31 December

- Built as drawn on both phones: the system face (SF Pro, Roboto) for what people write and JetBrains Mono for Dilla's own
  words, the type scale, the rail with avatars, own messages with "›" and "You" in the accent and no avatar, the spacing,
  the DM list, code blocks, links, the four states of a conversation that shows no messages, the restore and no-archive
  cards, and the 15 words.
- Dark only. The light boards are a proposal, and are not built.
- Grouping follows the engine's `startsGroup` (the desktop's rule), not the board's "5 minutes, a reply starts a group";
  a difference goes on the design list.
- A link with words of its own shows its host in brackets after them.
- Code blocks have no syntax colours, scroll sideways, and "copy" copies the code alone.
- Code, links and emphasis come from the engine's markdown spans.

## What holds beside the boards

- The reply quote moved under the author's name; "Shared by" moved from after the time to under the group.
- "· you" after the time is gone; the name on one's own messages is "You".
- "copied" shows for 2 s.
- An address drops "https://" and "www." and shows at most 40 characters (the first 39 and "…"); the host is never cut.
  Copying and opening use the whole address.
