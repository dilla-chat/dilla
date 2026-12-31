# Flow 04 — the conversation says more: edit, delete, react, reply, pin, mention, attach (web-2b)

The strings and the flow rules of this document began as L-COPY-03 of the web-2b plan, quoted. From web-2b task 8 on this
document's Copy table is the record of these strings, held equal to `en.ts` by `copy.test` (task 9 adds this file to its
flow list); a change is made here and in `en.ts` together.

How a person edits, deletes, reacts to, replies to and pins messages, mentions people, roles and everyone (`@everyone`
from the autocomplete, a typed `@here` counting as everyone), and sends and opens images and files in a channel or a
direct message. Wireframed before it is built (F16). Built by web-2b task 8 (the components in `@dilla/ui`) and task 9
(the conversation in `packages/web/src/screens/conversation/` and the strings in `packages/web/src/strings/en.ts`). The
shell around it is web-1's; the badges and notifications are web-2a's.

Every user-visible string is a key of `packages/web/src/strings/en.ts`; the "Copy" table at the end is the exact English
text. `{name}` is a member's display name, else their username; `{channel}` a channel's name; `{count}` and `{n}` numbers;
`{code}` an error code such as `E_BLOB_OPEN`; `{size}` a size made by `shell.attachment.bytes`, `.kb` or `.mb`; `{id}` the
first eight hexadecimal characters of an id the device cannot name.

The wireframes write each string as the Copy table has it. Chrome labels are lower case (Q14): the toolbar, the reaction
names, the tray phases, the reply chip, the mention list, the card actions, the pins button. Dialog surfaces are sentence
case: the delete dialog, the pins dialog's heading and empty text, the lightbox's buttons, the tray's refusals. Nothing in
this flow says how messages or files are protected (F10): no lock, no "secure", no "encrypting".

## Entry

The conversation is the main pane of the shell for an open channel or DM whose group is `active` (web-1). Every control
below is offered only there; a channel in any other state shows web-1's states and none of these controls.

## Steps

| the person | the page | the worker command (L-TS-35) |
|---|---|---|
| activates `react` on a row, or the `+` of its reaction bar | opens the emoji picker next to the control | — |
| picks an emoji in the picker | closes the picker, focus back to the control that opened it | `react` with `on` = not already `mine` (a custom emoji is sent as its `<:name:id>` token) |
| activates a reaction chip | toggles it | `react` with `on` = not `mine` |
| activates `reply` | shows the reply chip above the composer, focus to the composer | — (the next `send` carries `replyTo`) |
| activates `edit` on an own row, or presses `ArrowUp` in an empty composer | replaces the body by the editor, focus in it | — |
| saves the editor (`Enter` or `save`) | closes the editor; the row shows `saving…` until the edit is folded | `editMessage` |
| activates `pin` / `unpin` | — | `pin` with `on` true / false |
| activates `delete` on an own row | opens the delete dialog | — |
| confirms `Delete` | closes the dialog; the row shows `saving…` until the delete is folded | `deleteMessage` |
| activates `pinned` in the header | opens the pins dialog | `loadPins` (and `closePins` when it closes) |
| activates `go to message` in the pins dialog | closes it, scrolls to the row and flashes it for 1.4 s | — |
| types `@` and letters in the composer | opens the mention list | — |
| picks a person (`Enter`, `Tab` or a click) | inserts `@username ` | — |
| activates `attach files`, drops files on the main pane, or pastes files into the composer | the tray lists them by phase | `attachFiles` |
| removes a tray entry | — | `discardAttachment` |
| sends | the message with its ready files; the tray empties | `send` with `attachments` and `replyTo` |
| activates an image card | opens the lightbox with the full image | `openAttachment` (`thumb` false) |
| activates `save` on a file card or in the lightbox | the browser saves the file under its shown name | `openAttachment` (`thumb` false) |
| activates the reply line of a row | scrolls to the original and flashes it | — |

Nothing is shown as done before the worker's timeline says so: an edit, a delete, a reaction or a pin in flight is the
row's state text (`saving…`), never the result. A pin is visible to everyone in the conversation and anyone in it may
unpin it; the pins dialog says who pinned. A delete removes the message, its reactions and its files for everyone,
including devices that come online later; a copy someone saved stays theirs.

## Wireframes at 1280 × 800

The main pane of the shell (rail, channel list and status bar as web-1). The second message is the active row.

```
+------------------------------------------------------------------------------------------------------------+
| [ # general ]  | say hi                                                                   [ pinned ]       |
+------------------------------------------------------------------------------------------------------------+
|  (B) björn  web  21:03                                                                                     |
|      after nine, still on the boat                                                                         |
|                                                                                                            |
|  (A) ada  21:04  edited  pinned                            [ react ][ reply ][ edit ][ unpin ][ delete ]   |  <- active row,
|      ↳ björn  after nine, still on the boat                                                                |     toolbar shown
|      @mira bring the map, @everyone meet at the harbour                                                    |
|      +-----------------------------+   +---------------------------------------------+                     |
|      |                             |   | ▤  route.gpx           12.4 KB    [ save ]  |                     |
|      |      (thumbnail, 320×240)   |   +---------------------------------------------+                     |
|      |                             |                                                                       |
|      +-----------------------------+                                                                       |
|      ( 👍 3 )( 🦀 1 )( + )                                                                                 |
|                                                                                                            |
|  (M) mira  21:05                                                                                           |
|      count me in                                                                                           |
|      saving…                                                                                               |  <- a pending reaction
+------------------------------------------------------------------------------------------------------------+
|  replying to björn   after nine, still on the boat                                              [ × ]      |  <- reply chip
|  drawn.png   48 KB   uploading                                                                  [ × ]      |  <- tray
|  notes.txt   2 KB    ready                                                                      [ × ]      |
|  +--------------------------------------------------------------------------------------------------------+|
|  | [+] message #general                                                                        [ send ]  ||
|  +--------------------------------------------------------------------------------------------------------+|
+------------------------------------------------------------------------------------------------------------+
```

The emoji picker, opened from `react` or the composer's smile (a popover beside the control, 9 columns, 352 x 420):

```
                                   +-------------------------------------------------+
                                   | [ search emoji                                ] |
                                   | 🕘  ★  🙂  ✋  🐾  🍴  ✈  🏆  💡  ◆  ⚑            |
                                   |-------------------------------------------------|
                                   | RECENT                                          |
                                   | 👍  🎉  ❤️  😂  🔥  👀  🙏  💯  ✅                |
                                   | SERVER EMOJI                                    |
                                   | [ ] [ ] [ ]                                     |
                                   | SMILEYS AND EMOTION                             |
                                   | 😀  😃  😄  😁  😆  😅  🤣  😂  🙂                |
                                   |-------------------------------------------------|
                                   | 😄 grinning face with smiling eyes   👋👋👋👋👋👋 |
                                   | :smile:                              skin tone  |
                                   +-------------------------------------------------+
```

Editing in place (the body replaced by the editor):

```
|  (A) ada  21:04                                                                                            |
|      +--------------------------------------------------------------------------------------------------+  |
|      | meet at the harbour at nine                                                                      |  |
|      +--------------------------------------------------------------------------------------------------+  |
|      escape to cancel · enter to save                                              [ cancel ][ save ]      |
```

The mention list above the composer while typing `@mi`:

```
|  +-------------------------------+                                                                         |
|  | mira          @mira           |  <- active option                                                       |
|  | Mike Dahl     @mike           |                                                                         |
|  +-------------------------------+                                                                         |
|  | [+] message #general  @mi                                                                   [ send ]   |
```

The delete dialog:

```
                      +------------------------------------------------------------+
                      | Delete this message?                                       |
                      | It is removed for everyone in this conversation, with its  |
                      | reactions and files. Copies someone already saved stay     |
                      | with them. This cannot be undone.                          |
                      |                                       [ Cancel ] [ Delete ]|
                      +------------------------------------------------------------+
```

The pins dialog:

```
                      +------------------------------------------------------------+
                      | Pinned in #general                                         |
                      |  björn  21:03                                              |
                      |  after nine, still on the boat                             |
                      |  pinned by ada                     [ go to message ][ unpin ]|
                      |                                                   [ Close ]|
                      +------------------------------------------------------------+
```

The lightbox (the whole viewport):

```
+------------------------------------------------------------------------------------------------------------+
|                                                                                                            |
|                                   (the image, contained)                                                   |
|                                                                                                            |
| drawn.png, 48 KB                     [ Previous image ] [ Next image ]              [ Save ] [ Close ]     |
+------------------------------------------------------------------------------------------------------------+
```

The drop overlay over the main pane while files are dragged over it:

```
+------------------------------------------------------------------------------------------------------------+
|  + - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - +  |
|  |                                      Drop to attach                                                |  |
|  |                                      Up to 10 files, 25 MB each.                                   |  |
|  + - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - +  |
+------------------------------------------------------------------------------------------------------------+
```

## Wireframes at 360 × 740

The shell's narrow layout (web-1): the main pane alone. The toolbar sits in flow on its own line under the head of the
active row (never over the row above); cards fill the width; the lightbox and the dialogs fill the viewport.

```
+------------------------------------+
| [ # general ]        [ pinned ]    |
+------------------------------------+
| (A) ada 21:04 edited pinned        |
| [react][reply][edit][unpin][delete]|
| ↳ björn after nine, still on the…  |
| @mira bring the map                |
| +--------------------------------+ |
| |   (thumbnail, full width)      | |
| +--------------------------------+ |
| ( 👍 3 )( + )                      |
+------------------------------------+
| replying to björn            [ × ] |
| drawn.png 48 KB uploading    [ × ] |
| +--------------------------------+ |
| | [+] message #general  [ send ] | |
| +--------------------------------+ |
+------------------------------------+
```

## States

| state | what the row or control shows |
|---|---|
| an edit, delete, reaction or pin in flight (an outbox fold, pending) | the target row's state text `saving…` (`shell.message.saving`); nothing else changes until the fold arrives |
| the same, failed | `not saved` (`shell.message.notSaved`) with `retry` and `discard` (web-1's `shell.message.retry`, `.discard`) |
| edited | `edited` in the head; the body is the latest edit |
| pinned | `pinned` in the head |
| a reply whose original is held | the reply line `↳ {name} {excerpt}`; activating it jumps |
| a reply whose original is further back than the loaded page | the jump shows `shell.message.replyNotLoaded` as an info banner above the log, with a dismiss action |
| a reply whose original cannot be shown here (never received, or not readable on this device) | the reply line says `the original message cannot be shown here`; it is not a button |
| a reply whose original was deleted | the reply line says `the original message was deleted`; it is not a button |
| an attachment-only message | the cards with no body line |
| an image card before its thumbnail is opened | a neutral box of the image's proportions |
| a GIF card (`image/gif`, 8 MiB or less, not too large, sent) first at least half visible | `openAttachment` (`thumb` false) once; the full GIF replaces the thumbnail in the same `img` (same size and alt text) for five minutes from that first sighting, then the thumbnail is back and the blob is released; scrolling out and in, or a re-mount, keeps the first deadline and never fetches again; a failed open keeps the thumbnail with no error text |
| a GIF card, playing or still (still before it plays, after the five minutes, over 8 MiB, or with `prefers-reduced-motion: reduce`, which never plays one) | a small `shell.attachment.gif` badge at its top left (6/6 px in, 9px/700 on the dark tag scrim), as the Signal prototype draws it on every GIF card (desktop, Jonas 2026-11-30; the web client showed it on a still card only), visual only (`aria-hidden`); the card's name stays `shell.attachment.open`; activating it opens the lightbox with the full, animated file |
| an image card whose open failed | the box or thumbnail and `could not open ({code})` |
| an attachment over 25 MB received in a browser | the card with `too large to open in a browser` and no button |
| a file picked over 25 MB | a failed card stays with `Over 25 MB`; a toast says `Files over 25 MB can’t be sent from a browser` once per pick; its bytes are never read or uploaded |
| an eleventh file | nothing is added; the alert says `A message carries at most 10 files.` |
| send while a file is not ready | nothing is sent; the toast says `Waiting for uploads to finish` |
| a tray entry that failed | `failed ({code})` and, under it, `Remove it and attach it again.` (`shell.tray.failedHint`) |
| one picture or video in the tray that could not be cleaned | its card is wide and says `shell.tray.notCleaned` beside a small mark, in plain grey; nothing is asked and nothing is blocked (Claude Design 2026-12-29, B6) |
| several files in the tray, some of them such pictures or videos | a small mark on each such card, and `shell.tray.notCleanedMany` once under the cards, with their number and names; other kinds of file (a PDF, a text, a sound) carry no mark. A picture or video is one by its own bytes, its name or its type |
| more cards in the tray than one line holds | the cards wrap; higher than half of the window they scroll, so the message box stays in it |
| a message failed because a file is no longer on the server | `shell.message.attachmentGone` (`A file of this message is no longer on the server. Discard it and attach the file again.`), discard only |
| a mention of me, of a role I hold, `@everyone` or a received `@here` | the pill in the mention colour; the row has the mention bar |
| a mention of someone else | a quiet pill with their `@name` |
| a mention of an id this device cannot name | `@{id}` with its first eight hex characters |
| a role mention | `@role` |

## Keyboard and focus

No single-character key anywhere (WCAG 2.1.4) and no new modifier shortcut (Q14).

- Shell order (web-1): skip link → rail → channel list → header (the `pinned` button after the topic) → log → composer → status bar.
- The log is one tab stop. Entering it focuses the active row (initially the newest). `ArrowUp` / `ArrowDown` move the active row; `Home` / `End` go to the first and last loaded row; `Escape` on a row goes to the composer.
- Inside the active row, after the row itself: the toolbar (one stop; `ArrowLeft` / `ArrowRight`, `Home` / `End`), the reply line's button, each attachment card's button, the reaction bar (one stop; `ArrowLeft` / `ArrowRight` across the chips and `+`). `Escape` inside any of them returns focus to the row. The controls of every other row are not in the tab order; pointers still reach them.
- The toolbar is hidden while the person types in the composer (it never floats over the row above). Shift+Tab from the composer enters the active row at its last visible stop; the toolbar appears once focus is in the log.
- The emoji picker: opens in its search field; `Tab` walks search, the category bar, the grid and the skin-tone row; in the grid the arrows move in two dimensions (9 columns, no wrapping), `Home` / `End` go to the ends, `Enter` or `Space` picks, and typing goes to the search; the category bar and the tone row take `ArrowLeft` / `ArrowRight`; `Escape` closes; focus returns to the control that opened it. A search says how many emoji it found.
- What is open on a message is that message's: its menus and its emoji picker close when another conversation opens, an
  open editor waits with what was typed until its conversation is open again, or the settings are closed. An editor
  nothing was typed in follows its message: it shows a change from another device, and closes when the message is
  deleted. With something typed it stays: `message deleted` (`shell.message.deleted`) stands in the hint's place and
  `save` is off. When the focus was in something that went
  away with its conversation, it is in the next conversation's log.
- The editor: `Enter` saves, `Shift+Enter` breaks the line, `Escape` cancels; never during an IME composition; focus returns to the row.
- The composer: `ArrowUp` with an empty value and no open mention list edits the newest own sent message. With the mention list open, `ArrowUp` / `ArrowDown` move, `Enter` or `Tab` picks, `Escape` closes it; with no list open and a reply chip, `Escape` cancels the reply.
- The composer's textarea keeps its `textbox` role and its name at all times. While the mention list is open it carries `aria-controls` (the list's id), `aria-activedescendant` (the active option) and `aria-autocomplete="list"`; the list is a `listbox` of `option`s and none of them takes focus.
- The delete dialog: focus to the dialog, `Escape` cancels; `Delete` is the last button.
- The pins dialog: focus to the dialog; `Escape` closes; focus returns to the `pinned` button.
- The lightbox: focus to `Close`; `ArrowLeft` / `ArrowRight` move between the images of the same message; `Escape` closes; focus returns to the card.
- Dropping files is pointer-only; `attach files` and pasting into the composer are the keyboard paths.

When the focused control goes away, focus never falls to the page:

- un-reacting the last chip of a row (the reaction bar goes away) → the row;
- removing a tray entry → the next entry's remove button, else the composer's textarea;
- `cancel reply` → the composer's textarea;
- `unpin` in the pins dialog: the dialog stays open and the focus is on no other item's button; `Tab` goes to the first;
- dismissing the `shell.message.replyNotLoaded` banner → the log's active row;
- `discard` on the `shell.message.attachmentGone` line (the message leaves the log) → the row web-1 hands focus on to (`handOnFromRow(1)`);
- a click outside the emoji picker closes it without moving focus.

## Announcements

- The log is `role="log"`, polite, with `aria-relevant="additions"` (web-1 plus this flow): a new message is announced;
  a changed reaction count, a pin or an edit's text change is not (they are reflected in the row). A newly inserted node
  inside a row — a first reaction chip, the inline editor, a pending-action line — may be read once as an addition. The
  emoji picker is a popover outside the log and is never read as log content.
- A tray entry's phase is a polite live region: `reading`, `preparing`, `uploading`, `ready`, `failed ({code})`; a failed
  entry adds `Remove it and attach it again.`
- A picture or video that could not be cleaned is read out once, politely: `{name}, {size}.` and the sentence for the only
  file, the line under the cards for several. That is when no file is being read any more, and again only for a file added
  later. Each such card is named by its file, its size and the sentence; the line under the cards is not in the tree a
  second time. It is cut after two lines on the screen and read out whole.
- A tray refusal (`shell.tray.tooMany`) is an alert (`role="alert"`) above the tray in the
  composer; `shell.message.replyNotLoaded` is an info banner above the log with a dismiss action. Neither is shown by
  colour alone.
- A pending action is announced through the row's state text, never by colour alone.

## Markdown in message bodies (E5)

- Parsed on the reader's device, from the decrypted text; the wire body, editing and search stay raw text.
- Shown: `**strong**`, `*em*` or `_em_`, `~~strike~~`, `` `code` ``, fenced code blocks, `> quote` lines, and bare `http://`, `https://` and `mailto:` links. Anything else, including `[text](url)` and raw HTML, is literal text. A fence whose opening line says more than a language word, or that is never closed, is literal text. A code span is outlined, never filled, so it cannot pass for a mention pill.
- A body is rendered as React elements from a parsed tree. There is no `dangerouslySetInnerHTML` and no HTML parsing.
- A link shows exactly the address it opens (the normalised address: a trailing `/` is added, and a host with non-ASCII letters is shown as punycode, `xn--...`, so a lookalike cannot pass for the real domain). It is a left-to-right isolate, opens in a new tab with `rel="noopener noreferrer nofollow"`, and loads nothing by itself. In a message that holds a link, bidi control characters are removed from the text around it. A `mailto:` link is the bare address only (a query such as `?attach=` or `?body=` is not linked). Other schemes (`javascript:`, `data:`, `blob:`, `file:`), addresses with a user name or password, and addresses holding a control, format, bidi, zero-width or filler character are plain text.
- Mentions stay pills inside formatting; code never makes a pill. Unclosed markers and backslash escapes (`\*`) stay literal.
- Links are underlined and keep the text colour; a link is a tab stop only while focus is in its row, like the author name and the mention pills.

## What is not offered, and why

- Threads, quote reply, forward, "mark unread", "save message", "copy link", a right-click menu: later cards (the toolbar's five actions only).
  - Desktop (native GPUI client), Jonas 2026-12-04: a click on a link in a message opens it in the browser at once, and only an address the link parser gives back unchanged at the click (the one the link shows). A right-click on a link, or the menu key or Shift+F10 on it, opens **Open link** and **Copy link**. A code block's **Copy** copies the code and says "Copied" for a moment, read out to a screen reader. While focus is in the row, Tab reaches each link and the code block's Copy; Enter opens a link, and Enter or Space copies. A link's press is not the row's. Every rule of "Markdown in message bodies" above still holds.
- Edit history: only the latest edit, marked `edited`.
- Message bodies show a small markdown subset (below), never raw HTML; there is no formatting toolbar, and `[text](url)` links are not links.
- Byte progress for uploads: `fetch` reports none; the tray shows phases.
- Deleting someone else's message: only its author can.
- Files over 25 MB in a browser: retained as a failed tray card without reading or uploading bytes; shown as too large on receipt.
- An `@here` option in the mention list: the client has no presence (ruling 29 as amended); a typed `@here` is still sent and counts as everyone.

## Copy

`@everyone` and `@here` are protocol tokens shown verbatim (a mention pill's text, the `everyone` option's primary text in
the mention list): they are not keys of `en.ts` and have no row in this table.

| key | text | where |
|---|---|---|
| `shell.message.toolbar` | `actions for this message` | the toolbar's accessible name |
| `shell.message.react` | `react` | toolbar button |
| `shell.message.reply` | `reply` | toolbar button |
| `shell.message.edit` | `edit` | toolbar button, own rows |
| `shell.message.pin` | `pin` | toolbar button |
| `shell.message.unpin` | `unpin` | toolbar button on a pinned row; pins dialog button |
| `shell.message.delete` | `delete` | toolbar button, own rows |
| `shell.message.edited` | `edited` | row head |
| `shell.message.pinned` | `pinned` | row head |
| `shell.message.replyLabel` | `reply to {name}` | the reply line's description (first part) |
| `shell.message.replyMissing` | `the original message cannot be shown here` | the reply line, original not received or not readable here |
| `shell.message.replyDeleted` | `the original message was deleted` | the reply line, original deleted |
| `shell.message.replyBlocked` | `Blocked message` | the reply line, original by somebody this person blocked: no name, no picture, no words (as on the phones) |
| `shell.message.replyJump` | `go to the original message` | the reply line's description (second part); the button is named by its visible text |
| `shell.message.replyNotLoaded` | `The original message is further back. Load earlier messages to reach it.` | info banner above the log after a jump, with dismiss |
| `shell.message.caseNotFound` | `This message is not in the conversation here. It may be in a thread, further back, or removed.` | the same banner, after "Go to message" in the moderation log |
| `history.unchecked` | `Some messages could not be checked yet.` | one line where shared messages wait for their sender's device list; gone once they show or are refused |
| `shell.send.textBack` | `Your text is back in the message field of {place}.` | after the reason a message was not sent. Words of our own; the drawing follows (desktop round 4). |
| `shell.send.placeGone` | `{place} is gone. Copy your text to keep it.` | the same, when its channel is gone. Words of our own; the drawing follows (desktop round 4). |
| `shell.send.filesGone` | `The files were not kept. Add them again.` | the same, for a message with files. Words of our own; the drawing follows (desktop round 4). |
| `privacy.notLoaded` | `This conversation could not be opened on this device, so nothing can be sent here right now.` | in place of the message field's use, where the conversation's group does not load. Words of our own; the drawing follows (desktop round 4). |
| `shell.message.reactions` | `reactions` | the reaction bar's name |
| `shell.message.reaction` | `{name}, {count}` | a reaction chip's name |
| `shell.message.reactionAdd` | `add a reaction` | the reaction bar's `+` |
| `shell.message.saving` | `saving…` | row state text, a fold in flight |
| `shell.message.notSaved` | `not saved` | row state text, a fold failed |
| `shell.message.mentionUnknown` | `@{id}` | a mention of an id this device cannot name |
| `shell.message.mentionRole` | `@role` | a role mention |
| `emoji.picker.label` | `Pick an emoji` | the emoji picker's name |
| `emoji.picker.search` | `Search emoji` | the picker's search field |
| `emoji.picker.empty` | `No emoji found` | the grid when a search finds nothing |
| `emoji.picker.count` | `{n} emoji` | read out after a search |
| `emoji.picker.tone` | `Skin tone` | the tone row's name |
| `emoji.tone.none` | `No skin tone` | the tone row, no tone |
| `emoji.tone.1` to `emoji.tone.5` | `Light`, `Medium-light`, `Medium`, `Medium-dark`, `Dark` | the tone row's five tones |
| `emoji.toned` | `{name}: {tone} skin tone` | a cell's name for an emoji with a tone |
| `emoji.custom` | `custom emoji {name}` | a custom emoji's name (a cell, a chip) |
| `emoji.category.recent` | `Recent` | the first category |
| `emoji.category.custom` | `Server emoji` | this server's custom emoji |
| `emoji.category.smileys` to `emoji.category.flags` | `Smileys and emotion`, `People and body`, `Animals and nature`, `Food and drink`, `Travel and places`, `Activities`, `Objects`, `Symbols`, `Flags` | the nine Unicode groups |
| `emoji.suggestions` | `Emoji` | the composer's `:shortcode` list |
| `shell.delete.title` | `Delete this message?` | delete dialog heading |
| `shell.delete.body` | `It is removed for everyone in this conversation, with its reactions and files. Copies someone already saved stay with them. This cannot be undone.` | delete dialog body |
| `shell.delete.confirm` | `Delete` | delete dialog, danger button |
| `shell.delete.cancel` | `Cancel` | delete dialog, close button |
| `shell.edit.label` | `edit your message` | the editor's name |
| `shell.edit.hint` | `escape to cancel · enter to save` | under the editor |
| `shell.edit.save` | `save` | editor button |
| `shell.edit.cancel` | `cancel` | editor button |
| `shell.composer.replying` | `Replying to {name}` | the reply bar (Signal §5.5, the prototype's case) |
| `shell.composer.replyCancel` | `cancel reply` | the reply chip's `×` |
| `shell.composer.attach` | `Attach files (25 MB each)` | the composer's paperclip (Signal §5.5, the prototype's tooltip) |
| `shell.composer.mentions` | `people to mention` | the mention list's name |
| `shell.composer.mentionEveryone` | `everyone in this channel` | the `everyone` option's secondary text |
| `shell.pins.open` | `pinned` | header button |
| `shell.pins.title` | `Pinned in #{channel}` | pins dialog heading, channel |
| `shell.pins.titleDm` | `Pinned with {name}` | pins dialog heading, DM |
| `shell.pins.empty` | `Nothing is pinned here yet.` | pins dialog, no pins |
| `shell.pins.by` | `pinned by {name}` | pins dialog item |
| `shell.pins.jump` | `go to message` | pins dialog item button |
| `shell.pins.close` | `Close` | pins dialog close |
| `shell.drop.title` | `Drop to attach` | drop overlay |
| `shell.drop.body` | `Up to 10 files, 25 MB each.` | drop overlay |
| `shell.tray.label` | `files to send` | the tray's name |
| `shell.tray.reading` | `reading` | tray phase |
| `shell.tray.preparing` | `preparing` | tray phase |
| `shell.tray.uploading` | `uploading` | tray phase |
| `shell.tray.ready` | `ready` | tray phase |
| `shell.tray.failed` | `failed ({code})` | tray phase |
| `shell.tray.failedHint` | `Remove it and attach it again.` | beside a failed tray entry |
| `shell.tray.remove` | `remove {name}` | a tray entry's `×` |
| `shell.tray.removeTip` | `Remove` | the `×`'s tooltip (Signal §6.8) |
| `shell.tray.overLimitToast` | `Files over 25 MB can’t be sent from a browser` | toast once per pick |
| `shell.tray.overLimit` | `Over 25 MB` | failed oversized card meta |
| `shell.tray.tooMany` | `A message carries at most 10 files.` | alert above the tray in the composer |
| `shell.tray.notReady` | `Waiting for uploads to finish` | toast |
| `shell.tray.notCleaned` | `Dilla could not take the place, camera and date out of this file. They may still be in it.` | on the card of the one file; in the card's name |
| `shell.tray.notCleanedMany` | `Dilla could not take the place, camera and date out of {n} of these files: {names}. They may still be in them.` | once under several cards |
| `conversation.waitingRejoin.title` | `This device is waiting to be let back into this conversation.` | at the end of the log while this device waits to be let back in; read out politely with the next as it appears |
| `conversation.waitingRejoin.body` | `Until then it cannot read new messages or send any. It happens by itself once another device in the conversation is online, which can take seconds or days. Messages sent meanwhile may not be readable here.` | under it |
| `conversation.waitingRejoin.field` | `You can write here again once this device is let back in.` | in the empty message field, which takes no text meanwhile; under it when it holds a draft |
| `shell.composer.unavailable` | `Message field, unavailable. {why}` | the name of that field for a screen reader; `{why}` is the sentence above |
| `shell.attachment.open` | `open {name}` | image card button |
| `shell.attachment.save` | `save {name}` | file card button |
| `shell.attachment.opening` | `opening…` | card state while opening |
| `shell.attachment.failed` | `could not open ({code})` | card state after a failed open |
| `shell.attachment.tooLarge` | `too large to open in a browser` | card state over 25 MB |
| `shell.attachment.unnamed` | `file` | the shown name of a file sent without one |
| `shell.attachment.gif` | `GIF` | badge on every GIF card, playing or still |
| `shell.message.attachmentGone` | `A file of this message is no longer on the server. Discard it and attach the file again.` | a sent message that failed with `E_ATTACHMENT_MISSING`; only discard is offered |
| `shell.attachment.bytes` | `{n} B` | size under 1 KB |
| `shell.attachment.kb` | `{n} KB` | size under 1 048 576 bytes, one decimal under 10 |
| `shell.attachment.mb` | `{n} MB` | size from 1 048 576 bytes, one decimal under 10 |
| `shell.lightbox.close` | `Close` | lightbox button |
| `shell.lightbox.save` | `Save` | lightbox button |
| `shell.lightbox.previous` | `Previous image` | lightbox button |
| `shell.lightbox.next` | `Next image` | lightbox button |
| `shell.lightbox.label` | `{name}, {size}` | the lightbox's name and caption |

`@here` counts as everyone in the conversation until presence exists (ruling 29); the mention list offers only `@everyone`, and a received `<@here>` renders as `@here`.

## Removing for everyone

The dialog that removes a message or one of its files for everyone, its end, and the box under the log for a reason that
did not arrive. Where no reason was asked for, no sentence mentions one. The box names what was removed by its message's
author and time only: neither the words nor a file's name come back. The files of one message that ended alike share a row,
and what is pressed there is done for each. Each button's name ends in the row it is for.

Where the answer about a reason was lost, the reason may be in the log: the heading then says that the reasons are not
confirmed, and each row how it is. Such a row has `Dismiss` from the start. It puts away the line only; Dilla still sends the
reason again by itself. Once an answer was lost, only the answer that the reason is there ends the doubt.

Deviation from the drawing: its other button stays `Try again`, not `Check again`, since it sends the reason once more.
Where nothing is left to try (no moderation log, or it refused the reason) the row says why and has `Done`.

Our own, not the drawing's: a single removal is told in one sentence, as before; the rows scroll in the box when there are
many; and a row that goes by itself while it has the focus gives it to the next one, the last to the log.

Deviation from the drawing: "This server keeps no moderation log, so nothing about this removal is kept" is not true, as the
host keeps the signed record of every moderator's removal. What stands is `This server keeps no moderation log.`

| Key | String |
| --- | --- |
| `shell.moderation.removeTitle` | `Remove this message for everyone?` |
| `shell.moderation.removeBody` | `The message is removed from {channel} for everyone.` |
| `shell.moderation.removeBody.version` | `Remove takes this version away from {channel} for everyone.` |
| `shell.moderation.removeBody.files` | `The files its author uploaded are then deleted from the host, unless another message still shows them. Files somebody else uploaded stay.` |
| `shell.moderation.removeBody.filesStay` | `Its files stay on the host, where Dilla no longer shows them, until the author’s app next connects and deletes them.` |
| `shell.moderation.copies` | `Copies someone already saved stay with them. This cannot be undone.` |
| `shell.moderation.removeConfirm` | `Remove` |
| `shell.moderation.doneTitle` | `Message removed` |
| `shell.moderation.goneTitle` | `Nothing was removed` |
| `shell.moderation.unknownTitle` | `Not confirmed yet` |
| `shell.moderation.reason` | `Reason (required)` |
| `shell.moderation.reason.said` | `Reason, required` |
| `shell.moderation.reason.placeholder` | `What was wrong with it` |
| `shell.moderation.reason.room` | `room for about {n} more characters` |
| `shell.moderation.reason.room.one` | `room for one more character` |
| `shell.moderation.reason.full` | `The reason is full.` |
| `shell.moderation.reason.kept` | `Kept in the moderation log for 90 days, for people with View audit log. The message’s words are not kept.` |
| `shell.moderation.reason.noLog` | `This server keeps no moderation log, so neither your reason nor the message’s words are kept.` |
| `shell.moderation.reason.noLog.unasked` | `This server keeps no moderation log.` |
| `shell.moderation.reason.add` | `Add a reason to remove.` |
| `shell.moderation.reason.shorten` | `The reason is too long. Shorten it to remove the message.` |
| `shell.moderation.excerptLabel` | `The message, so you can see it is the right one` |
| `shell.moderation.shownHere` | `Shown here only.` |
| `shell.moderation.emptyExcerpt` | `(no text)` |
| `shell.moderation.submitting` | `Removing…` |
| `shell.moderation.removed` | `Message removed.` |
| `shell.moderation.evidenceSending` | `Sending your reason to the moderation log…` |
| `shell.moderation.evidenceSent` | `Your reason is in the moderation log.` |
| `shell.moderation.evidencePending` | `Your reason has not reached the moderation log yet. Try again to check or send it again.` |
| `shell.moderation.evidenceRejected` | `The moderation log did not take your reason, so it was not kept.` |
| `shell.moderation.fileHeld` | `One of its files stays for now: another message in this channel still shows it. It goes when that message is removed too.` |
| `shell.moderation.fileAnothers` | `One of its files was uploaded by somebody else, so that file stays on the host.` |
| `shell.moderation.fileHeld.later` | `A file of a message you removed stays on the host until another message in this channel, which still shows it, is removed too.` |
| `shell.moderation.fileAnothers.later` | `A file of a message you removed stays on the host, because somebody else uploaded it.` |
| `shell.moderation.evidenceUnknown` | `Dilla could not confirm that your reason reached the moderation log. Try again to check or send it again.` |
| `shell.moderation.notArrived` | `{what} was removed, but your reason did not reach the moderation log.` |
| `shell.moderation.notArrived.many` | `{n} removals: your reasons did not reach the moderation log.` |
| `shell.moderation.notKnown` | `Your reason for 1 removal is not confirmed in the moderation log.` |
| `shell.moderation.notKnown.many` | `Your reasons for {n} removals are not confirmed in the moderation log.` |
| `shell.moderation.notArrived.message` | `{author}’s message from {time}` |
| `shell.moderation.notArrived.file` | `A file in {author}’s message from {time}` |
| `shell.moderation.notArrived.files` | `{n} files in {author}’s message from {time}` |
| `shell.moderation.notArrived.state` | `did not arrive` |
| `shell.moderation.notKnown.state` | `Dilla does not know whether it arrived` |
| `shell.moderation.dismiss` | `Dismiss` |
| `shell.moderation.dismiss.what` | `Dismiss puts only that line away. The removal itself stands either way.` |
| `shell.moderation.notArrived.action` | `{action}, {message}` |
| `shell.moderation.removalUnknown` | `Dilla could not confirm whether the message was removed. Check again with this same request; do not start another removal.` |
| `shell.moderation.retryEvidence` | `Try again` |
| `shell.moderation.retryRemoval` | `Check again` |
| `shell.moderation.refusedNotAllowed` | `You can’t remove this message. Your role must be above the author’s, and you need Manage messages in this channel.` |
| `shell.moderation.refusedGone` | `This message is already gone, or you can no longer see the channel. Nothing was removed.` |
| `shell.moderation.changed` | `The message was edited while this was open, so nothing was removed. This is how it reads now.` |
| `shell.moderation.changed.waiting` | `The message was edited while this was open, so nothing was removed. Dilla cannot show how it reads now. Close this and try again in a moment.` |
| `shell.moderation.refusedNotTheAuthors` | `Somebody else uploaded this file, so it stays on the host. Nothing was removed.` |
| `shell.moderation.refusedShownElsewhere` | `Another message in this channel shows this file too, so it stays. Remove that message first, or remove this whole message.` |
| `shell.moderation.fileStays` | `This file cannot be removed by itself.` |
| `shell.moderation.refusedClock` | `This device’s clock was ahead when you signed in, so it can’t remove messages yet. Nothing was removed. If the clock was an hour ahead, try again an hour after you signed in.` |
| `shell.moderation.refusedOther` | `The server refused this. Nothing was removed. Try again.` |
| `shell.moderation.removeTitle.file` | `Remove this file for everyone?` |
| `shell.moderation.removeBody.file` | `{name} ({size}) is removed from {author}’s message in {channel} for everyone and deleted from the host. The rest of the message stays.` |
| `shell.moderation.doneTitle.file` | `File removed` |
| `shell.moderation.removed.file` | `File removed.` |
| `shell.moderation.reason.kept.file` | `Kept in the moderation log for 90 days, for people with View audit log. The file’s name is not kept.` |
| `shell.moderation.reason.noLog.file` | `This server keeps no moderation log, so neither your reason nor the file’s name is kept.` |
| `shell.moderation.reason.shorten.file` | `The reason is too long. Shorten it to remove the file.` |
| `shell.moderation.removalUnknown.file` | `Dilla could not confirm whether the file was removed. Check again with this same request; do not start another removal.` |
| `shell.moderation.refusedNotAllowed.file` | `You can’t remove this file. Your role must be above the author’s, and you need Manage messages in this channel.` |
| `shell.moderation.refusedGone.file` | `This file is already gone, or you can no longer see the channel. Nothing was removed.` |
| `shell.moderation.refusedClock.file` | `This device’s clock was ahead when you signed in, so it can’t remove files yet. Nothing was removed. If the clock was an hour ahead, try again an hour after you signed in.` |
| `shell.moderation.done` | `Done` |

## Restored history

A day that came back whole from the history backup says so on its divider; one line shows where restored history ends or
begins inside a day, or under the last message. Both open the same popover. A restored message says "restored" in its
spoken name only. "The messages above this line" is said only where every message above it came back.

The Tab key stops only at the marks in view. A mark that gets the focus, or whose popover opens, is scrolled into view.
When it goes, the log has the focus, not the message field: an Enter that was meant for the mark would send the draft.
The thread pane has no days: `Restored from your history backup` stands over a thread that came back whole, else a line at
each change, without a popover.

Replies that another member shared have one line over their run in the thread pane, `Shared by {name}`, and one where the run
ends and other replies follow. The replies carry no caption there. Each says who shared it in its spoken name, so a screen
reader is not given the lines.

| Key | String |
| --- | --- |
| `archive.label` | `restored` |
| `archive.restored.word` | `restored` |
| `archive.restored.day` | `restored from your history backup, what is this` |
| `archive.restored.upTo` | `Up to here: restored from your history backup` |
| `archive.restored.from` | `From here: restored from your history backup` |
| `archive.restored.what` | `{line}, what is this` |
| `archive.restored.title` | `Restored from your history backup` |
| `archive.restored.body` | `When you signed in on this device, Dilla brought back your earlier messages from your history backup.` |
| `archive.restored.where` | `The messages above this line, and the days marked “restored”, came from there.` |
| `archive.restored.quiet` | `Restored messages are history. They never count as unread and never notify you. Nothing else about them is different.` |
| `archive.restored.settings` | `History backup settings` |
| `archive.restored.close` | `close` |
| `history.sharedBy` | `Shared by {name}` |
| `history.sharedBy.upTo` | `Up to here: shared by {name}` |
