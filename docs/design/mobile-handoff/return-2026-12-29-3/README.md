# Phone design: "open points 3" (2026-12-29)

What Claude Design returned for the third list of open points: 17 boards of conversation, pins and threads, a table and
ten words. It is a design of its own beside `../return-2026-12-25/`, with one board to a file. Nothing in the files is
edited; `SHA256SUMS` lists them as they were read. Only their names are ours: each has `Open3-` in front, `Main` is
`Open3-A1-threads` here and `T-words` is `Open3-T`, so that no board of the first design has the same name.

| What | File |
|---|---|
| The boards | `canvas/Open3-*.dc.html`, `canvas/canvas.json` |
| The words, what a screen reader says, and why | `canvas/Open3-T.dc.html` |
| Ten new words | `data/dilla-words-3.json` |

Where an older board disagrees with one of these, these are right. `scripts/gen-phone-design.mjs` reads the words with
those of the first return, and its tests read the boards.

## What holds beside the boards

- A pin or a reply that is removed while one looks at it keeps its row and height, and is gone at the next opening. Its words
  leave the page's state at once: what fades can be neither read by a screen reader nor pressed. The row reads what the
  conversation reads for that removal.
- "That message is no longer available" comes for every open sheet about a message that is removed.
- Opening a thread reads it, and the line "New messages" stays where the marker stood; not "once it was on the screen", as
  the table has it. With that line, a thread offers "Mark unread".
- "Loading pinned messages" is said once, and only if it takes longer than half a second.
- "The message has changed since you wrote this." is shown only where that is why "retry" is missing.
- The header with the name and the @handle is for direct conversations, from the text size on at which a header is
  the title alone.
- The number of answers is the desktop's "replies" everywhere. "The message that started this thread cannot be shown
  here.", "No replies yet." and "Nothing is pinned here yet." are the desktop's own words.
- A screen reader has the parts of a stop as on the other boards, with a pause between them, and the handle as it is written.
