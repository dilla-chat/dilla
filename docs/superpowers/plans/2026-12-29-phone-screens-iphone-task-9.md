# What the iPhone builds for task 9 (the conversation and writing), after Android's

Read the files for tasks 6, 7 and 8 first: all of their rules hold here. This file grows with the parts of the task: (a) reading, (b) writing, (c) what a held message offers, (d) gaps.

## (a) Reading

### Types (`chat.dilla.conversation`)
- `ConversationState(place, content, field, connection?, callBar?, typing?, news?)`, derived `seenTyping`: **without a connection nobody is seen typing**, so the line is there only while `connection` is null.
- `ConversationState.id`: which conversation it is, as two can have the same name. With another id the whole page begins anew (Compose `key`, SwiftUI `.id`), so that nothing written, scrolled or told in one is ever seen in another.
- `Place`: `channel(name, server, members?)`, `dm(person, about)`, `group(title, people)`, where `people` counts this person too. `about` is finished short text ("@mira · online", "@mira").
- `Content`: `loading(slow)`, `waitsForConnection`, `rows(rows, older, startAt, joinedLater)`. `rows` go from the oldest to the newest. Empty rows are "nothing here yet.", and with `joinedLater` also "Messages sent before this device joined are not shown." **`joinedLater` is true until it is known that nothing was there before**: today that is known only where this device made the channel.
- `Older`: `none`, `offered`, `loading`, `failed`. **`failed`** (before 29 December `notNow`): there are more, and the last try did not bring them; see (e) 2. `StartAt`: `newest`, `new`, `message(id)`.
- `ConversationRow`: `day(id, day)`, `new`, `message(MessageRow)`, `missedCall(id, time)`, `beginning`.
- `Typing`: `one(name)`, `many`. `News(id, person, title, where, time)`, `NewsPlace`: `dm`, `channel(name, server)`.
- Actions: `back`, `openThreads`, `openInfo`, `call`, `callBack(id)`, `loadOlder`, `atNewest(isThere)`, `act(id, MessageAction)`, `field(FieldAction)`, `openNews(id)`, `newsGone(id)`, `onCall(CallBarAction)`.
- **`Enclosed.other`, "something this app cannot show", also stands on the page itself:** a message whose text is empty or blank, without files and without a preview, has these words in the place of its text, for a reader too, and when it is told as new (`isUnknown`, `holds`). With nothing there it would look like an empty message.
- `ReplyLine` has a third case: `missing`, "the original message cannot be shown here", which leads nowhere. **`deleted` only where the engine says deleted.**
- `MessageMark.fromArchive`: nothing is drawn, and a reader hears "From your archive".
- `PhoneHeader` has a name for the way back: "Back to {server}" from a channel, "Back to messages" from a person or a group.

### Where the list stands
- It is laid from its lower end. So nothing moves when older messages come, when the keyboard opens, or when a page has few rows.
- **Who is typing is not in the list** (changed on 29 December, see (e) 1): a line of its own between the list and the field. A name in it ends after 24 characters, counted as code points (on the iPhone too, where a `Character` can be several).
- **The place that is kept while the page is put away is a message and its offset, not a number:** others may come below it meanwhile. Who was at the newest comes back to the newest.
- It opens at `startAt`, and only the first drawing asks for that. **A message that is not among the rows yet is the exception:** the page opens at the newest, waits, and goes there once the row has come; see (c2), "Led to a message". `new`: the line "New messages" near the top; if less than a page is new, the newest at the bottom. `message(id)`: in the middle, tinted for two seconds.
- Whoever is at the bottom (within one touch target of it) sees what comes there. Whoever has gone up stays where they are, to the pixel. **What a person has just sent from this phone they always see:** a new message of one's own that is on its way. One written on another device, or one that is the last because another was discarded, moves nobody.
- Nothing moves while a finger is on the list; what came meanwhile stands there once it is up.
- `loadOlder` is asked for by the page itself, 20 rows before the oldest, once for each oldest row, and again when the answer brought none.
- **While news lie over the list, the list has room above its oldest row,** so that it can be pulled out from under them (Android: the height of the news, twice that with large letters, and their shadow).
- "viewing older messages · jump to present" floats over the list from three rows or half a page up, and at once when something comes that the person does not see. It jumps, and does not scroll by all that is between.
- Rows that were not there as the page opened fade in within 150 ms (`messages-after-waiting`), and not at all with reduced motion.
- The keys of rows are their ids. **The id of a message stays when it goes from "sending" to sent**, or the row is a new one.
- **Hundreds at once** (after a long time away) move nobody further up either, also while the oldest leave the engine's page: the row in sight is found by its key wherever it now is. Android has to say so itself, as Compose looks for it only near its old number.
- What others write is heard by the last 50 messages of others that the page knows; a test holds the number. An edit that hides its words, or a removal, takes them out of what is said.

### What it looks like
- Distances as on the boards: a day has 8 above and none below, "New messages" 8 and 8, a message that begins a group 10 above, one that follows 2, and each 6 below. A mention's ground therefore begins 8 under the line of the new messages.
- A window under 500 high (split, or on its side) has the header in one line at the height of a touch target, and the call bar in one line. The keyboard does not make a window low. This holds for all pages.
- Lines of text have 72 letters at most.
- The line on news lies over the list, 8 under the header, for four seconds (longer where the phone's settings ask for it). A tap opens it, a swipe up sends it away. It never says anything of the text.

### What a reader has
- The list says how many messages there are, without days and lines. While older ones are not here it says that the number is not known.
- **What others write is told once, "Mira: hello"**, only in the open conversation, whatever row is the last: one's own message that waits or was not sent can stand below for days.
  - New is what was not there before, after the last message of others that was there. So discarding tells nothing, older ones that are loaded are not new, nor what was on this phone as the page opened. The first message in an empty conversation is.
  - Several at once are "3 new messages".
  - Hidden texts are told as "Hidden text", pictures, files and what is unknown by what they are. Of a blocked person, a deleted or an unreadable message nothing is told, and once a message is removed nothing more of it is said. An edit is not told.
  - What remembers this stands beside the list, so that it lives through the empty page. On Android a small element that is always there says it for five seconds; the iPhone announces it.
- When loading becomes slow, "checking with the server…" is told.
- News are told in the same way: "Mira · Direct message". In the list of orders this stop is Android's alone.
- "jump to present" and the news come before the messages.

### What the view-model owes this screen
- `startsGroup`: another person, another day, the line of the new messages between them, or more than 7 minutes after the message before. A message that answers another begins a group.
- The line "New messages" stays where it was as the page opened, until the person leaves.
- Loading is `slow` after five seconds, and the connection line comes after three.
- After a failure to load older messages `older` is `failed` until the page asks again (`loadOlder`) or the connection is back. `offered` asks at once, so a failure must never lead straight back to it.
- **The engine's page slides:** it holds the newest 100 messages, 100 more for each time older ones are asked for, and 100 again each time the conversation is opened. When 15 come, the 15 oldest leave, and whoever reads among those loses their place. So the view-model lets the page grow by what comes while the page has said `atNewest(false)`, and lets it shrink only after `atNewest(true)`, or when the conversation is left.
- **`atNewest(isThere)`:** whether the person is at the end, within one touch target of the newest message; who is typing does not count. The page tells it by itself, once as the list opens (also after a turn and on the way back from another page) and then at each change, never for each step of a scroll. Until it has told anything the view-model takes the person to be there.
- `own` is this person on any device: it decides the word "you" and what can be edited. What is on its way was written on this phone.
- Where the field is closed, the page that waits for the connection leaves "You can write now" out by itself.
- `typing` without oneself and without people who are blocked. `news` only for direct messages and mentions, never for the open conversation, and none of blocked people.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| The newest 100, and 100 older at a time | yes (`has_earlier`) | |
| Open at the first unread message | the place of the line (`DividerKey`) | if it is further back than 100, the rows up to it have to be loaded first: a page around a message |
| Open at a message from a search or a pin | only if it is loaded | the same |
| "The channel begins here" | `has_earlier` = false says that this phone has no more, not that there were none | whether it is the beginning. Until then `beginning` only where this device made the channel, and no row else |
| `joinedLater` | no | whether messages were there before this device came |
| Edited, pinned, reactions, threads, links with a preview | yes | |
| What a message answers | yes: there, deleted or missing (`ReplyRef.state` 0, 2, 1), each with its own words | |
| From the own archive | yes (`Provenance::Archive`): heard and not drawn | |
| Shared by a member | yes (`Provenance::Shared`): "shared by …" | |
| Earlier messages that were not shared (`E_HISTORY_GAP`) | yes; a line of its own comes with (d). Until then the page leaves the row out | |
| A removal that nobody could check (`E_REMOVAL_UNVERIFIED`) | yes; the words come with (d). Until then "message deleted" | |
| An edit that failed (`PendingAction.failed`) | yes; see (b) | |
| A deletion, a reaction or a pin that failed | yes; comes with (c). Until then it is as before the try, and says nothing | the words |
| A message of a kind that this app does not know | no mark: the core lists only rows that it can show, so none arrives | a row for it. Until then only a message without anything in it has these words |
| Who reacted | at most three names | see (c) |
| Sending, not sent, waiting for the connection | yes; `TimelineItem.key` stays when a message of one's own is sent | |
| Who is typing | yes | |
| A call that was missed, in the conversation | not found | a record of it. Until then no such row |
| When somebody was last here | no, and it is not asked for: it would tell when people are there | `about` is the handle, and "online" where it is known |

### How fast it is, on Android
`clients/android/scripts/measure.sh 10000` throws a conversation of 10,000 messages (reactions, links, threads and previews among them) up and down on the emulator, with an app that cannot be debugged. In three runs of 1,138 to 1,230 frames the app's own thread needed 0.5 to 0.8 ms in the middle, 2.0 to 3.6 ms for 95 of 100, and 3.0 to 6.7 ms for 99 of 100. 2, 0 and 1 frames were over 16.7 ms. 10,000 messages open as fast as 100 (0.6 to 1.2 s after the app was stopped, most of it the app's own start).
Again after (d), in turns with the build before it (36e34cd75), three runs each, the computer's load at 9 to 11: 1,149 to 1,237 frames, the app's own thread 0.5 ms in the middle, 1.9 to 2.0 ms for 95 of 100, 2.7 to 3.1 ms for 99 of 100, longest 6.9, no frame over 16.7 ms; the build before: 0.5, 1.7 to 2.0, 2.5 to 2.7, longest 6.5, none over. Opened in 0.55 to 0.74 s, before 0.55 to 0.77 s. Within what is written above: the middle unchanged; the slowest frames up to 0.4 ms longer, within the noise of three runs.

What this does not say: the emulator runs on a fast computer and paints without a graphics chip, so how long whole frames take on a phone is not known. If the thread were five times slower, 1 frame of 100 would be late in the two better runs, and more than 5 of 100 in the first. The iPhone measures its own, and both need a real, slow phone before the first release.

## (b) Writing

### Types (`chat.dilla.model`, `chat.dilla.conversation`)
- `FieldState.Open(text, place, reply?, editing?, files, suggestions, left?, slowFor?, fetchesPreview, writing, returned, filesAreFull)`, derived `canSend` and `waits`. `FieldState.Closed(reason)`.
- `Editing`: `open`, `saving`, `failed(code)`.
- `Written(text, cursor?, writing, returned)`: all that stands in the field. `FieldAction`: `edit(Written)`, `send(Written)`, `pick(suggestion, at, Written)`, `cancel(writing)` (the reply or the edit), `attach`, `removeFile(id)`, `retryFile(id)`, `removePreview`.
- `Returned(number, text)`: words that the view-model gives back to the field.
- `Suggestion`: `someone(person)`, `everyone`, `channel(id, name, about?)`, `ofEmoji(emoji, typed)`, each with `typed`, what stands in the field once it is picked. `about` is there where two channels have one name, and says where this one stands.
- **Every action of the page says for which conversation it is** (`onAction(of: RemoteId, action)`), not only those of the field: the phone's own picker comes back long after it was opened.
- **`cursor` and `at` are numbers of code points**, not of UTF-16 units and not of `Character`s. `cursor` is null while a piece of the text is marked.
- `FileCard.upload(…, isCleaned, kind)`: `kind` is `picture`, `video` or `file`, **whether its preview has come or not, and is given every time: it has no default** (a default guessed from the preview would bring the lie back) (a photo whose preview has not come is a picture all the same). `isCleaned` comes from the engine and is true only where the hidden details are known to be removed. **The sentence is shown only when every picture and video in the tray is known to be cleaned, and not while any is unknown**: a cleaned photo beside an uncleaned video, or beside a photo without its preview, says nothing.
- `ConversationState.sheet`: `attach(cameraIsOpen)`, `tooLarge(file, name, size, smaller?)`, `pickEmoji(id, state)`. The sheet stands in the state, so a turned phone still has it.
- Actions: `closeSheet`, `attach(photos | camera | files)`, `openSettings`, `sendSmaller(file)`, `ofEmoji(EmojiPickerAction)`.

### No word is lost
- **Each letter goes out as `edit` when it is typed.** The screen saves nothing itself, neither in what the system keeps of a page nor in a log, and has nothing left to save when the app is put aside.
- **The words belong to the field, and the view-model follows.** `text` in the state is what the field begins with, and until the first letter the field shows whatever `text` says. From the first letter on the field does not look at it again: a text that comes back late, twice, shortened or otherwise changed leaves the field, its cursor and what the keyboard or a dictation is in the middle of alone.
- **The field does itself, in the same moment as the tap,** what changes the text, and tells the result:
  - `send`: the field is empty at once, and what is typed next is the next message. Only a changed message, and files, stay until the state shows something else; two quick taps are one `send` there too, and a later tap is another.
  - `pick`: only the word that begins with the sign goes, from the sign to the first space or line break, and never beyond the cursor. It is the last such word that the cursor was in, and once a name was picked there is none until the next sign: a list that is late takes no other name away, and a second tap does nothing. A sign begins a word at the start, after a space and after one of `( [ { " '`. The list can be older than the words: "hi @mira are you there" keeps "are you there". A sign inside of a word ("a@b.se") is none. Without such a word `typed` goes in at the cursor and nothing goes. A space that is there already is not doubled.
  - Whether Send is on goes by the words in the field, and by the rest of the state.
- **The view-model can change the text in two ways only:**
  - `writing` goes up by one: another text begins, such as a message that is changed, or the draft after that. The field takes `text`, the cursor at its end.
  - `returned` gets a new entry: a draft that was read late, or a message that could not be sent. The field puts it before its own words with an empty line between, once for each number. **Several that wait together stand oldest first, as they were written.** It leaves the cursor where one was writing, and tells with an `edit` whose `returned` is the highest number that is in it. While an old message is changed it waits: it belongs to the draft. **It also waits while the keyboard has a word marked** (Compose `composition`, UIKit `markedTextRange`; whether a dictation sets that on the iPhone has to be tried first): it would break the word off, and a dictation could write it again.
- So no letter is ever on its way to a text that is no longer there, and nothing has to be merged or dropped.
- Each conversation has its own draft, by `ConversationState.id`.
- `Closed` shows the reason in the place of the field. When it opens again the draft is there again, from the view-model.
- With a sheet open the field keeps its text and takes no letters.
- **A change that was not saved** leaves its text in the field, "Your change was not saved (E_…)." in the place of "Editing your message", and Send sends it as a new edit, never as `retryChange`; see (f) 3. While it is saved nothing can be typed, sent or cancelled. The strip above the field is one element whose words change, and its changes are told.

### What it looks like
- From the top: names to pick from, the strip of the reply or of the edit, the files, the preview that is fetched, the count of characters, slow mode, the field. The names lie above the call bar, over nothing.
- **What is written comes first, and what gives way in which order stands in (e) 8**, for this part as well.
- With the keyboard open the header has no second line, and the files are small: one line of pictures, or with large letters their count.
- The likeliest name is the first.
- "jump to present" is left out where the list is lower than three touch targets, or six with large letters.
- With the largest letters the hint in the empty field is "Message", and a reader still hears "Message Mira".
- Slow mode holds back only sending, and not the change of an old message.
- Enter on the phone's own keyboard makes a new line, and only the button sends. For a connected keyboard see (e) 9.
- Over the limit the count is red and Send is off. The text is never cut.

### What a reader has
- The field's name stays when something stands in it. "3 characters too many" is also its error.
- Send is off, and says so, while a file is not ready; the files say why.
- When a list of names comes, "3 to pick from" is told, once for each list and not again as it gets shorter.
- "Remove map.jpg" and "retry" are stops of their own.

### What the view-model owes this screen
- **It takes the actions one after the other, each before `onAction` returns, on the main thread,** and `text` is then what the last one said. So a page that is made anew finds in the state all that the one before had.
- **An action for a conversation that is not shown any more is taken all the same,** by the draft of that conversation. A quick last letter comes after the next page is open.
- **What is stored for a conversation is always one text, written in one write:** what waits in `returned`, oldest first, then the draft, with an empty line between. While a message is changed the draft is the one that was put aside. It is written with a short delay, and at once when the app is put aside (`flush`). An entry never leaves in a write of its own.
- **What `send` does while a message is changed, and what becomes of its failed edits, stands in (f) 3.** What the row of a failed edit offers stands in (f) 2.
- **`send` of a new message goes through the engine's `hold`,** which keeps the text until it is in the outbox and takes the draft away in the same write. A delayed write from before it is dropped, or the sent text would be the draft again.
- **When a conversation is opened, all that is stored is `text`, and `returned` is empty.**
- `writing` and the numbers in `returned` only go up **as long as the page lives**, also under another page. Numbers that begin again would never be taken. The numbers in `returned` go in the order in which the messages were written. An entry leaves `returned` when an action comes whose `returned` is as high.
- **A draft that is read late:** until it is read, nothing is written over it. Then it goes into `returned`. A draft that is known as the page opens is simply `text`.
- **A message that was refused,** also one whose `send` came as sending had just become impossible (too long, slow mode, closed): it goes into `returned`, and only its own text. The engine's `take_back` gives it together with what the field holds: put in as it is, a person's own words would stand there twice.
- **To change a message** puts the draft aside and raises `writing`; saving and cancelling raise it again and bring the draft back. An action with the number from before belongs to the text from before: letters for the draft go to the draft that was put aside, and letters for a change that was cancelled go with it.
- **A `send` that comes late or twice is what it was.** One of a new message with the number from before is still that message: it is sent, or given back, and the draft that was put aside is empty then; the old message that is changed by now stays as it is. One of a change does nothing while it is `saving` or once its number is past, and it never goes into `returned`. **The number alone does not say which of the two it was,** as another change may have begun since: the view-model remembers which numbers were changes. To be tested once there is a view-model.
- **The text of a change is never stored as the draft.** After the app was ended it would stand there as a new message. The draft is stored, and the change is gone.
- `saving` ends by the engine's time limit, as `failed`: nobody can write meanwhile.
- **What a pick becomes.** The field has the words, and the message has the id:

  | Picked | In the field | In the message |
  |---|---|---|
  | A person | `@handle`, never the name that is shown | `<@id>` |
  | Everyone | `@everyone` | `<@everyone>` |
  | A channel | `#name` | `<#id>` |
  | An own emoji | `:name:`, and `:name~2:` for the second of a name | `<:name:id>` |
  | Another emoji | the emoji | the emoji |

  `pick` says which one it is and where it stands (`at`). The view-model keeps that place while the text changes around it, and lets go of it when somebody writes into it. What was typed by hand is looked up by its handle or its name, and where that fits two, it stays text.
- `left` comes only near the limit.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| A draft for each conversation, also after the app was ended | yes, encrypted (`features/drafts.rs`, `flush`) | the message it answers, the message it changes and its files are not kept |
| A message that was not in the outbox yet as the app was ended | yes (`hold`): the next start makes it the draft (`features/sending.rs`), and it is never sent by itself | |
| A message that was refused comes back into the field | yes (`take_back`), but joined with what stands there, and stored as the draft at once | the refused texts alone, oldest first, and one write for them and the draft |
| A change that failed | the failure, yes | the desktop closes its field before the answer comes, so its text is lost there. A phone keeps it until the change is saved |
| Names, channels and emoji to pick from, and what they become in the message | in the desktop's window (`composer.rs`, `EmojiPicks`), not in the engine | the same rules for both, from the engine |
| Which channel or own emoji was picked, after the app was ended | no: a stored draft has only its words | to store the ids with it. Until then `#name` and `:name:` in such a draft are looked up again, and where two have the name they stay text |
| "120 characters left" | the limit counts bytes | the board counts characters. The number must be one that is true: with "å" or an emoji it goes down by more than one |
| Files that are too many | more than 10 at once are refused together | the board leaves out only those over 10 |
| Files: reading, preparing, uploading, waiting, failed | yes | |
| "Send a smaller version" | no | until then `smaller` is null, and the sheet has only "Don’t send it" |
| "The place it was taken and other hidden details are removed." | `isCleaned` comes from the engine; the sentence is shown only when it is true of every picture and video in the tray that will be sent, by its kind and not by its preview; one that is too large (`TooLarge`) will not be sent and does not count, as E-2.1 draws the line beside it (30 December) | |
| Slow mode, read only, a break until a time, a stop for a safety number | yes | |

## (c1) What a held message offers

### Types
- `ConversationSheet` has four more: `actions(id, recent)`, `askDelete(id)`, `whoReacted(id, emoji?)`, `askThrowAway(writing)`. Actions: `delete(id)`, `throwChangeAway(writing)`. `writing` is the number of the text in the field.
- `Reaction(emoji, count, yours, people)`, `Reactor(person, isYou)`. `people` are those who are known; the others are only counted.
- `MessageActionKind.unpin`, after `pin`.
- `MessageRow.changes`: what of this person's is not with the others yet; see (f) 2. It replaces `MessageMark.saving` and `.notSaved`, which are gone.
- `MessageAction.retryChange(id)` and `.discardChange(id)`, with the id of the change. **`do(retry)` and `do(discard)` mean the message itself, one that was not sent, and never a change of one.**

### Rules
- **A sheet about a message holds its id, and shows the message as it is now.** Rows may come and go behind it. When the message is gone or was deleted, or has no reaction left, the sheet goes too and nothing is sent. This holds for `pickEmoji` as well.
- In the sheet two quick taps are one, on whichever rows they are: a second tap on an emoji would take the reaction away again.
- Over the sheet's emoji stands who wrote it and how it begins. What is hidden in it, or is from somebody blocked, is not in that line.
- **Every list of actions is as high as what it holds,** and scrolls where that is more than there is room for; see (f) 5. "Delete" is always in sight, or it is seen that the list goes on.
- A message that is not sent offers "Copy text", "Retry" (if it failed) and "Discard". Whoever may not write or react has "Copy text", "Mark unread" and "Report this message", and no row of emoji. The page shows what `actions` holds, in its order.
- **After "Copy text", from the sheet or a reader's action, "copied" is said once.** Nothing is drawn: the sheet closes.
- "Delete" in the sheet asks first (`askDelete`), and only the button of the question is `delete(id)`.
- **Who reacted:** what was held stands first, then the others by how many they are. The page changes between them by itself. If the one that is looked at is taken back, the first is shown.
  - "Mira, Björn and you reacted with 👍", this person last. "Mira, Björn and Ada reacted" is for three in all: of more, two are named and the others counted as "2 others", where all are known. Where not all are known, see (f) 4.
  - They keep the places in which they stood as the sheet opened. A new one stands behind them.
- **A change that would be lost is asked about first;** see (f) 3.
- A change on its way or not saved has a row under the message, also under one that this device cannot read; see (f) 2. Its buttons are not in the message's sheet, where a "Discard" beside "Delete" would read as if it were about the message.
- After a tap, and after a row has come or gone, the buttons of all of these rows take none for a moment; see (f) 2. Not dimmed: it is over before anybody would see why.
- After "Reply" or "Edit", from the sheet, a swipe or a reader, the field has the cursor once it holds the answer or the change, and the keyboard opens. **Only the tap does that:** not a draft that answered something before, and not when its original is changed or deleted.

### What the view-model owes this screen
- It answers each action of a sheet with another state of `sheet`: null, or the next question. It also clears `sheet` when the message is gone; the page only hides it.
- `retryChange(id)` and `discardChange(id)` go to that change alone. **If it is not failed any more, or not there, nothing happens,** and nothing else is taken in its place. The same for `retry` and `discard` of a message that is on its way or has arrived.
- `people` without anybody who is blocked; they stay counted.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| Who reacted | up to three: this person first, then the newest (`Reaction.reactors`) | everybody; until then "and {n} more" |
| A removal, a reaction or a pin on its way, or failed | yes (`PendingAction`: its own `msg_id`, `kind`, `failed`, `reason`); `retry` and `discard` take that id. `retry` refuses one that has not failed, but `discard` also drops one that is still on its way | the view-model looks whether that change has failed before it calls `discard` |
| Retry of a message whose file is gone | a sentence on the desktop (`shell.message.attachmentGone`) | not on this page yet |
| The five recent emoji | yes: the engine keeps up to 32, newest first, in the account's record (`emoji.recent`), the same on every device. The sheet shows the first five; what is picked is told to the engine (`picked`). The phone keeps no list of its own | the desktop shows no row to a new account. The phones show the five of the board then, `firstEmoji` in `clients/phone-core/design/values.json`, and they fill the row while fewer than five were picked, without one that stands there already |
| Sound and video in place | not part of this | comes with the viewer, (c2) |

## (c2) Pins and threads

Pages: `D-6.2`, `F-1.1`, `F-1.2`. The states that were on no board are drawn now, see (g). Path 3 can be walked: a message, a reply, back to Home.

### Types
- `ConversationSheet.Pins(pins: Loadable<List<Pin>>)`. `Pin(id, author, time, excerpt?)`: `id` is the message's, `time` a finished short text with its day, no `excerpt` where this phone cannot read it. Actions: `ToMessage(id)`, and `LoadPins` for "Try again".
- `Place.Thread(channel, server)`: a thread is the same page as a conversation. Two rows are its own: `Replies(count)`, how many answers there are, also of those that have not come yet, and `FirstMissing`, in the place of the first message.
- `ThreadsState(id, channel, server, threads: Loadable<List<ThreadRow>>)`, `ThreadRow` as in (g), `ThreadsAction`: `Back`, `Open(id)`, `TryAgain`. `ThreadsState.id` is the channel's, `ThreadRow.id` that of the message that started the thread.
- `StartAt.Message(id, number)`: another `number` while the page is open leads there again.

### Pins
- A sheet of half the height, over the conversation: "Pinned in #general", in a conversation "Pinned with Mira". Each row is a stop for a reader ("Lin, today 19:41 · rota for the week is up") and "Go to message" the next. With large letters the time and the button have lines of their own.
- **"Go to message" closes the sheet, brings the message to the middle and tints it for two seconds,** as from a search. If it has not come yet, see "Led to a message". New messages meanwhile lead nobody anywhere.
- Three states that are not the same: loading, "Nothing is pinned here yet.", and that they did not come, with "Try again". They look as in (g) A2.
- Whoever is blocked is not named and has no picture. What is hidden stays hidden here.
- "Unpin" is in the message's own sheet, not here.
- A pinned message without words is called by what it holds, `excerpt.holds(picture)`: "a picture". Without an `excerpt` the row says "This message cannot be shown here.", which is true of one that this phone cannot read and of one that the app knows nothing about.
- **One that is removed while the list is open keeps its place and its height.** The rows are `Pinned`: `Pin`, or `PinRemoved(id)`, which has no words, no name and no time. The row then reads what the conversation reads for that removal ("message deleted"), and "Go to message" is gone. It is a row like every other, but nothing is told. At the next opening it is not among the rows. One that is only unpinned meanwhile stays as it is until then. **One whose author is blocked meanwhile is followed in the same way:** its words, name and time are gone at once, and it keeps its place and height. "Go to message" stays. A pin of somebody who was blocked before the sheet was opened has no name and no time either.
- **The words are out of reach at once.** They fade for the eye in 220 ms (`toast`; with reduced motion they are gone at once), as a picture that no reader finds and no finger can use. After that the page has them nowhere.
- An answer that is removed in the open thread keeps its height in the same way, as long as it is drawn. **The fade and the height are only for the thread and the pins:** in a conversation the words are gone in the next frame and the row gets lower, as before.

### Led to a message
For a search, a notification, a pin, a reply and an answer in a thread alike, when the page opens and while it is open:
- The row is there: it goes to the middle, and is tinted for two seconds.
- It is not there and `older` is not `none`: the page stays where it is, and goes there once the row has come.
- **Whoever scrolls or writes meanwhile has given it up,** also with a reader's scrolling, and is not taken away later. Another `number` leads there again.
- It is not there and `older` is `none`: it never comes. "That message is no longer available" stands over the foot of the list for the time of a toast, and is told once. The page stays where it is. So `older` is `none` only once all of them have come.
- A message that was removed has its row, and one is led to it.

### Threads
- The header says "Thread", and under it "# general · Midgard Crew". **It is a button that leads back, like the arrow** ("Back to #general"), and stays a heading for a reader, who hears no "#". With large letters only "Thread" is drawn.
- **A short thread begins under the header, not over the field.** A longer one opens at its last answer.
- Under the first message: "2 replies" and a line, or "No replies yet." While older answers are still to come (`older` is not none), neither the first message nor this line is among the rows.
- "The message that started this thread cannot be shown here." stands in its place; the answers stay, and one can answer.
- The field says "Reply in thread" and **has no button for files**, also in the sheet of the components (`K-3-messages:part=field`).
- The messages of a thread offer no "Reply in thread" and have no chip.
- **`ConversationState.id` of a thread is the id of its first message, never the channel's.** The draft and every action belong to that id: with the channel's, an answer could be sent to the channel.
- "Mark unread" is among the actions of an answer, but not of the first message.
- The list of threads is drawn in (g) A1. The whole row is one button. Whoever is blocked is not named. With 50 rows "The newest 50 threads are shown." stands below them, as in the search.

### What the view-model owes this screen
- **Each id once, and in its newest state,** in every list. Android's lists drop the later ones, but that is only a net: the first may be the older state.
- The way back from a thread leads to its channel, at the message that started it. A new `number` for each `ToMessage`, and the older messages, if the one that is meant has not come.
- What is pinned can be an answer in a thread: then `ToMessage` opens that thread, at the answer. The engine says which thread.
- "Pinned messages" in the sheet of a channel in Home opens the conversation with this sheet over it.
- The pins and the threads anew each time they are opened, **and from then on they follow what changes**:

**Every open page follows each removal and each edit of a message that it shows**, whoever made it: the thread, the pins, the list of threads, Activity, the results of a search, and in a conversation also the quote of a reply and whatever lies over the page. A removal by a moderator is no new message and does not raise the group's number, so **the number is no signal**: take the engine's word for the change itself, or read again what is open whenever a message of that channel was changed or removed. The pages keep nothing of their own, except the order of the rows under a finger until it lifts, and what fades for the eye.

**Blocking somebody, or hiding their messages, while a page is open is followed like a removal,** and so is the way back: the state has the new `excerpt` (or `body`) at once, on every open page.

**Under a finger the rows keep their order and nothing else** (`StillList` on the iPhone). Each is drawn in its newest state. One that is no longer in the list keeps its height and is empty: nothing to see, to read or to tap, **neither for the finger that lies on it as it lifts nor for another one**. No press begins there, short or long, and no swipe to answer; a finger that moves still moves the list. What is new comes in once the finger is up.

| Open | After a removal | After an edit |
|---|---|---|
| Conversation, and an answer in a thread | the row says "message deleted" (`body: deleted`), without actions, reactions, files and changes. `Replies(count)` goes down at once: it counts only the answers that are left | the new text |
| The first message of the open thread | the same row, and the answers and the field stay. `FirstMissing` is only for one that this phone does not have | the new text |
| Pins | `PinRemoved(id)` in its place, until the list is opened again | the new beginning |
| List of threads | `ThreadStart.removed`: "message deleted"; the thread stays and opens. If its newest answer was removed, `newest` is the one before it | the new beginning |
| Activity | `What.deleted`: "That message is no longer available" | the new beginning |
| Results of a search | the hit without its `excerpt`: the same sentence, and nothing to tap | the new text, or no hit any more if it does not match |
| The quote of a reply | `ReplyLine.deleted`: "the original message was deleted" | the new beginning |
| A sheet for that message, or the viewer | it goes by itself, and the page says once as a toast "That message is no longer available". So whatever the person does in a sheet closes it (`sheet: null`) before the message changes. **When it is somebody else who removes the message, the view-model leaves `sheet` as it is until the toast has been shown** (five seconds, or until another sheet opens): the page closes it by itself, and knows from `sheet` that the toast is due | it stays |
| The strip "Replying to …" over the field | `reply` becomes null, and the draft stays | it stays |

The pages have a test for each removal, with the words there and then nowhere, neither to see nor for a reader. The viewer has one too, and the strip is only what the state says.

### What the engine gives today, and what is open

| The page shows | The engine has it | Until then |
|---|---|---|
| Who wrote what is pinned, when, and the beginning of it | yes, as text only | |
| That a part of it is hidden, or that it is a picture or a poll | not surely: the beginning comes as plain text | the text as it comes. Where it is empty: what the message holds, if it is among the rows that this phone has loaded, else no `excerpt`. For the engine's list: the kind, beside the text |
| Threads, the last one answered first, how many answers and when | yes, 50 at most | the page says that it stops there |

What the list of threads and a reaction need beyond that is in the table of (g).

## (e) The design's answers of 29 December

The numbers are those of `Open-T`, which has the words and what a reader hears. This part holds what the page and the view-model do. Points 3, 4 and 10 come with the screens they belong to. Of point 6, 6a (the title of a conversation at the largest text: one line, shortened, in a header 64 high without a second line; a reader has the full name) and 6c (the title of a sheet wraps and is never shortened) belong to this page and stand at the end of this part; 6b (the name of a server) belongs to Home and comes after Task 9.

### 1 Who is typing
- One line, and never more: `typing-line-height` (22), or where that is higher one line of the text at this size and the space below it. Where a name is too long for the line, the name is shortened and "is typing…" stays whole; a reader has the sentence as one stop. It stands between the list and what is over the field, with and without messages, fades in and out in 120 ms, and is not announced.
- **Nothing but the list changes when somebody types.** The height of the line is kept free in every sum of point 8, whether anybody types or not; while nobody does, the list has it. So the header, the call bar, the files and the field stay where they are.
- **At the newest message the list rises by its height, and goes down again. Whoever has gone up sees nothing move:** the list gets lower at its lower end, and in the same frame it is scrolled by as much. It never changes while the list moves or a finger is on it.
- "At the newest" is as before: within one touch target of the end.

### 2 The states of a conversation
- The field works during the first load and in an empty conversation.
- **Nobody has written there yet**, known for sure (`joinedLater` is false). At the foot of the list, one stop: in a channel the sign, "Welcome to #general", "This is where the channel begins.", "nothing here yet."; with a person their picture, name, handle and "This is the start of your conversation."; in a group its title and that sentence. The first message comes below these lines, and they stay as the oldest row (`beginning`). With `joinedLater` it stays "nothing here yet." and "Messages sent before this device joined are not shown.", in the middle.
- **The first load:** "loading messages…" is one quiet line beside the spinner, in the middle, and is told once. After five seconds as before.
- **Older ones could not be loaded:** "Older messages could not be loaded." and "Try again" are the first row, told once as it comes. The list stays where it is. Asked again by the button, or by itself when the row has been out of sight and comes back, but not by pulling at the top again and again. Without a connection it is the same: `offered` until the page asks, and then `failed`.
- `FieldClosed.hasLeft(name)`: they left the last server that both were in, or their account is gone; the words fit both. The header then has no call button and no presence, whatever `place` says.
- `FieldClosed.waitsToBeLetIn`: this phone is waiting to be let back in. The page draws the banner with the spinner at the foot of the list (told once as it comes), and "You can write here again when this phone is back in." in the place of the field. When the field opens after that, once: "This phone is back in. You can write here again." It is told for that waiting only: a field that is closed later for another reason opens without it.
- In every closed state the draft is kept, and the field comes back by itself when the state says so.
- **What failed is told, once and politely, in the words that the message shows:** "not sent", or "Delete · not saved". Several that fail together are one: "2 failed". What had failed before the page opened is not told, and what fails again after "retry" is.

### 5 Several files
- `FieldState.Open.mostFiles`: how many a message takes, from the engine. From two files on "2 of 10 files" stands at the top left of the tray. Without the number there is no count.
- A reader has "Attachments, 2 of 10 files", then each card: "picture, 1 of 2, 2.1 MB", or for what is no picture "troll-fight.mov, 2 of 2, 18 MB". While it is on its way or failed, that stands in the place of the size. The cross stays a stop of its own, "Remove map.jpg". A single file is said as before.
- "2 files added" once, when files come into the tray: not for those of a draft as the page opens, and not after one was removed. So the view-model puts all that were picked together into one state.

### 7 A sheet that leaves
- The dimming is as strong as the sheet is far up, also under a finger, and both take 220 ms down (`scrim-out`, `sheet-down`) and 280 up. With reduced motion both cross-fade in 120. The page takes touches when both are gone, and not before.

### 8 Little height
- **What gives way, first to last:** the header, the typing line, the conversation down to one line, the names to pick from down to one, the files down to their count, the call bar down to one line of 28 (`call-bar-one-line-height`). What stands over the field besides these scrolls. **Never gone:** the call bar, the strip of the reply or the change, one line of text, and Send. `Open-T` begins with the tabs; this page has none.
- **How that is reckoned:** first look whether all of them fit in their least form together with the header and the typing line, as `48-1.1` draws on 360 x 640. If not, the header goes, and if that is not enough the typing line too. The room that is left over the least forms is then given back: first to the field, up to its lines, then to the call bar, the files, the names, and last the conversation. A field of several lines shrinks to one line before anything of the least forms goes.
- The call bar as one line of 28 is the step after the one line at the height of a touch target that a low window has, see (a). It stands at the top, under the status bar: "Voice connected · Lounge", or in a call that is no room "Voice connected · Mira", and at its end "microphone on" or "muted"; while it comes back "Rejoining Lounge…". It is one stop and no button: 28 is too low for a finger.
- Where the conversation has less than one and a half touch targets, whatever took the height (a low window or the keyboard), **whoever is at the newest message** has the newest messages there with one line each: the name and how it begins. **Whoever has gone up keeps the list and their place in it,** however little of it is seen, and so does a list that moves or has a finger on it. Hidden texts, and people who are blocked, are as in every other excerpt. Nothing can be tapped on these lines. One that is not whole is left out, and if there is room for none there is none. In the catalogue this is so for `48-1.1` on 360 x 640 at both text sizes, although the board draws a row there, and on 412 x 915 at the largest text; and on 360 x 640 at the largest text for `E-2.1` and `Open-2.6`. Heights on the iPhone differ, so there it may be other pages.

### 9 Enter on a connected keyboard
- **Enter sends only if the key comes from a real keyboard.** Android: the event's device is there, is not virtual and has an alphabetic keyboard, and the event has no flag of a soft keyboard. So a barcode reader or a remote control does not send, unless it says of itself that it is such a keyboard. iPhone: a `UIKeyCommand` or `pressesBegan`, never `\n` in the text. The Enter of the number block counts. In doubt it is a new line.
- **A word that the input method has open: the two phones differ, because they give the key to the app at different times.**
  - iPhone: while there is a `markedTextRange`, Enter, the arrows, Tab and Escape belong to the input method. The app has the key first there, and would send a word that is not chosen yet.
  - Android: the input method always has the key first, whether the field knows of a word or not, as some show it in their own bar only. What it hands on counts as the press at once, and so does a line that it writes for Enter within half a second, if the text is then exactly the old text with that one line at the cursor: the line is taken out again. Anything else that it does with the key was its own, and nothing is sent. So where a letter was still on its way, or the last word was corrected by that Enter, the press becomes a new line: it cannot be told from a word that was taken, and half a message is worse than a second press.
  - Tried in an emulator (Android 15, Google's keyboard, English, key events of its hardware keyboard): letters and Enter, also in one quick run, Enter held down, and Enter with a word open from the keyboard on the screen. It hands on the arrows and Tab, and with its keys on the screen the first Escape closes those. Not tried: Japanese, Chinese and Korean (the image has none; tests stand for them), other makers' keyboards, a real phone.
- **One press does one thing.** Only its first event counts and never a repeat, and the press must have begun while the field had the cursor. So Enter that takes a name, or that was still held down from a button or a row before the field had the cursor, does not also send.
- Shift and Enter make a new line. Enter with another key held is not ours.
- Where Send is off, Enter does nothing, and it makes no new line either.
- While a message is changed Enter saves and Escape cancels, as the cross does, and like it asks first where a change would be lost. Escape also takes a reply away.
- Enter and Escape go to the open list of names first, and only then to the change or the reply.
- While names to pick from are open, one of them is marked, the first at the beginning; the arrows go through them and around, Enter and Tab take the marked one, and Escape closes the list until another word begins, also one at the same place in the next message. For the keys there is a list only while the cursor is in such a word and none was picked for it: a list that the app has not taken away yet takes no Enter. The mark is only drawn once such a key was used or a keyboard is connected.
- With a connected keyboard "Enter sends · Shift + Enter makes a new line" stands below the field, unless the height is short, and the field's hint is "Enter sends".

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| Nobody has written there yet | only where this device made the channel | see (a) |
| Somebody has left | not looked up yet | how the view-model knows it: no server in common, or the account is gone |
| Waiting to be let back in | yes, the desktop has the state | how long it can last |
| How many files a message takes | yes (`MAX_ATTACHMENTS`) | |
| What failed | yes | |

### 6a and 6c Titles at the largest text
`Open-3.1` and `Open-3.3`.
- **From text factor 1.5 on, the header of a conversation has the title alone:** one line of 30 on 38, ended by "…" where it is too long, in a header 64 high. What stood below it (the server and its members, `@name` and presence, how many people) is not drawn. A reader has it as before: the whole name, then that, in one stop.
- **In a conversation with one person the `@name` stands under the title,** see (g) C1.
- The board draws only the button for the channel's info. The one for the threads stays beside it here, as nothing else leads to them.
- A second line that is a sentence, as in "New message", stays with large letters too, and wraps.
- **The title of a sheet wraps and is never shortened,** at any text size: 34 on 42 at the largest. If the sheet gets too high for it, its content scrolls, and the buttons with it.

## (f) The design's second answers of 29 December (`Open2-1`)

`Open2-1.2` (the viewer) is in (h), and `Open2-1.11` (the sentence about signing in again) with Home's other answers after this task.

### 1 Report
- "Report this message" is plain, like every other action. Red is what takes something away or stops it: Discard, Delete, Block.

### 2 A change on its way, or not saved
- `Change(id, what, step, emoji?, text?, offers)`, with `step` `saving` or `failed`. `MessageRow.changes`: the oldest first. `id` is that of the change itself, not of the message; `what` is the action that was asked for, and taking a reaction away is `react` too. Actions: `retryChange(id)`, `discardChange(id)`, `copyChange(id)`.
- **The message shows what everybody has**, which is what the engine's state shows, as on the desktop. The change stands only in its row.
- One row for each, below everything else of the message, 44 high (Android 48): "Edit · saving…", or "Edit" in the text's colour, " · not saved" in red, "retry" and "discard". A reaction is "Reaction 🎉", for a reader "Reaction party". **Without `emoji` it is "Reaction".** With large letters the buttons stand below the words.
- **A row is shown once its change has been on its way for a second, and at once if it has failed.** The second is the page's own, for each `id`; the engine's state is not held back.
- **A row that is tried again keeps its place and its height,** says "saving…" at once and has no buttons, neither for a finger nor for a reader.
- Under a failed "Edit" stands `text` in quotes, two lines and then shortened, also while it is tried again. Not while it is on its way for the first time. Without `text` there is no such line.
- **Nothing newer is ever overwritten by one tap.** What a row offers once it has failed is `offers`:
  - `retry`: "retry" and "discard". For an edit only while the message reads as it did **when that edit was sent**: the view-model remembers that text then, not when it sees the failure, as something newer may have come before it. A removal, a reaction and a pin always offer it, also those from before the start.
  - `overtaken`: "copy the text" and "discard", and the sentence that says why (g) B2. The message does not read as it did then, be it by somebody's other device or by an earlier edit of one's own that arrived later.
  - `discard`: the same without the sentence. The app cannot know, as after a new start, until the engine says it. **Without a `text` there is only "discard".** Copying leaves the change where it is. For a reader the action is "Copy the unsaved text". **Once it is copied "copied" stands there with a tick for two seconds, as wide as before, and is no button; it is said once,** also after the action of the message: older phones show nothing of their own.
  - `nothing`: no buttons and no actions. The field is open with that message, and there it is decided.
- **The buttons of all rows take no tap** for one second after a tap on one of them, and for half a second after a row has come or gone, also by itself and also if nobody has tapped before. The first row that comes to a message counts too, also one that comes already failed. Rows that are there from the start wait for nobody, and a change that is not shown yet counts for nothing.
- **A deleted message has no rows but those of failed edits that have a `text`,** with "copy the text" and "discard", as the text is the person's own. The view-model discards the other failed changes with the message, but not where the removal could not be checked (`E_REMOVAL_UNVERIFIED`): there they are only hidden.
- For a reader: the message's stop ends with "1 change not saved" or "2 changes not saved"; those on their way are not counted and not told. Each row is a stop, and "Retry Delete" and "Discard Delete" are actions of the message too, for the first four that failed. What fails is told once, as in (e) 2. **The same words twice within the five seconds in which they stand there** ("copied" for one edit and then for another) are said twice: they are taken away for a moment first.
- A message that was not sent has its own row and none of these.

### 3 Leaving a change
- "Throw your change away?", "The message stays as it was.", "Throw away" as the red button and "Keep editing" below it. Pulling the sheet down, a tap beside it and the way back all keep the change.
- **The view-model asks** (`askThrowAway(writing)`): on `back`, on `cancel` (the cross and Escape) and on anything that opens another place, and only if the text differs from what the field began with. Not from the message: the two write a mention in different ways. Leaving the app asks nothing.
- **`throwChangeAway(writing)`** also discards the failed edit that the field stood for, and then goes where the person wanted to go.
- **Send after a failure is a new edit** with what stands in the field, never `retryChange`. So that the words are always in one place at least:
  1. Before it sends, the view-model notes the ids of the failed edits of that message.
  2. Once the engine's `edit` has answered `Ok`, the new one is in the outbox, and exactly the noted ones are discarded. It may have failed itself by then, and is not among them.
  3. If `edit` answers with an error, nothing is discarded and `editing` is `failed`.
- **An edit has arrived when its entry is gone and the message has changed.** If the entry is gone and the message has not, the field stays open with its words. An entry that the view-model discarded itself says nothing.
- **Leaving while the edit is saved** (`editing` is `saving`) asks nothing. It goes on, and if it fails its row says so.
- The sheet stands while `editing` is `open` or `failed` with that number. If the message is deleted meanwhile, it goes, and the draft that came back is not touched.

### 4 Who reacted
- Not all are known: up to three names and "and 4 more", in the sentence ("Mira, Lin, Kari and 4 more reacted with 🧌") and as the last row, 44 high and no button. Nobody is known: no sentence, and one row "4 people". The number is all of them less those named.

### 5 How high a sheet is
- **Small sheets, all of them, are as high as what they hold, until 8 below the bar at the top of the page.** The 50 % of the token holds no more. If the bar takes more than half of a low page, the sheet has half. Beside a keyboard it may cover the bar, on both phones: there is no room to spare.
- **If a list does not fit,** the handle and what stands above the list stay, the list scrolls, and the sheet is made lower until its edge cuts a row in the middle. A mark 3 wide stands at the right while there is more below. This is for lists of actions and for who reacted; other small sheets scroll whole, with the mark.
- If less than one and a half rows would be left, what stands above scrolls along.
- **The first stop says how long the list is: "Message actions, 7 actions"**, for every list of actions, also Home's and what can be attached. It counts the rows, not the emoji above them. The name of the pane itself stays "Message actions". The catalogue has this for all pages.
- Not done yet: that the sheets which open at half height also end within a row.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| Several changes of one message | yes, one entry each, and a newer one replaces none (`PendingAction`) | |
| Which reaction, and the text of an edit | not in `PendingAction` | on the list for the desktop's next release. Until then the view-model fills in `emoji` and `text` from what it sent itself since the start; else they are null. `text` is in the form of the field (`@mira`), and the outbox has another one |
| That a later change of the same thing has arrived | not said | on the same list. Until then an edit that was sent since the start offers `retry` by the text that the view-model remembers, and one from before the start `discard`. The other kinds always offer `retry` |
| Who reacted | up to three names and the number | everybody |

## (g) The design's third answers of 29 December (`Open3-*`)

Seventeen boards in `docs/design/mobile-handoff/return-2026-12-29-3/`. Its README has the rulings, which go before the boards.

### Types
- `ThreadRow(id, first, newest?, replies, last, unread)`. `first` is `ThreadStart`: `said(author, time, excerpt)`, `missing` (this phone does not have it) or `removed`. `newest` is `Newest(by, excerpt)`, and `by` is `you` or `named(name)`. **It is there only where both are known,** who wrote it and what: an author that this phone does not know is never "You". `unread`: how many answers of others are new, **or null where that is not known.** It has no default, and neither null nor 0 is ever drawn or said as a number.
- `threadStart(message, time)` makes `first` from the message as this phone has loaded it: null or unreadable is `missing`, deleted is `removed`, and one without words is called by what it holds ("a picture", "a file"), as elsewhere. **Never `said` with an empty text.**
- `ThreadChip(replies, last, unread)` under a message, and `Place.channel(…, newThreads)`: in how many threads of the channel something is new.
- `Change.removes`: a reaction that was to be taken away. `ChangeOffer.overtaken` beside `discard`.

### A1 The list of threads (`Open3-A1-threads`)
- Avatar, name and time in one line and "2 new" at its end; the first message in two lines; the newest answer in one, "Sam: …" or "You: …"; "4 replies · last 20:32". The time stands in a line of its own at the largest text, with "2 new" behind it.
- For a reader one stop: "Mira, 20:11 · packing list … · Newest reply, Sam: … · 4 replies · last 20:32 · 2 new".
- **The rows keep their order as long as the page is open, also through a turn of the phone.** They are put in order as it opens. A thread that begins meanwhile stands below the others. `rememberOrder` does it: the state has the newest order at any time.
- A thread that loses its last answer stays, with "No replies yet.", until the page is opened again.

### A2 The three states of the pins
- **The sheet is as high in all of them,** and nothing moves when the rows come. Loading has three grey rows, which a reader does not find.
- **"Loading pinned messages…" is told once, and only after half a second:** else a quick sheet speaks twice. When the rows come nothing is told.
- "Pinned messages could not be loaded." with "Try again" below it. The pin in a ring belongs only to "Nothing is pinned here yet."

### A3 A thread
- `FirstMissing` has a dashed frame. If the message comes after all, it takes that place, and nothing is told.
- A first message that was removed says "message deleted" there.

### A4 What is new in a thread
- **Opening a thread reads it.** It opens at "New messages" (`startAt: new`), and the line stays where it was for as long as the page is open, also once everything is read. `Mark unread` puts it before that answer.
- In the channel: the chip has a blue edge and "2 new", the button for the threads a dot. A reader hears "4 replies · last 20:32 · 2 new" and "Threads, 1 with new replies". Without something new it is "Threads".
- The state of the channel that lies below follows: after the way back the chip has no "2 new".

### A5 Removed while one looks at it
Built already, see "Pins" above.

### A6 The header at the largest text
As it was: the name of the channel in one line, and both buttons. Their signs are 28 there.

### B1 A reaction that was not saved
- A plus or a minus in a small frame before "Reaction 🎉". A reader hears "Add reaction party" or "Remove reaction thumbs up", in the row, in its actions and in what is told. While it is on its way it is the same.
- Without `emoji` the eye has the sign and "Reaction", and a reader "Add reaction" or "Remove reaction".

### B2 An edit that something newer has overtaken
- "The message has changed since you wrote this." under the row, **only with `overtaken`**. For a reader it belongs to the stop of the row.
- **"discard" stays where it is as "copy the text" becomes "copied":** the first has at least `copy-button-width` (124), and "copied" as much as "copy the text" had. At the largest text too.

### C1 Two people of one name
- From text factor 1.5 on: the name in one line, the `@name` below it in one, **which loses its middle and not its end where it is too long** (`truncationMode(.middle)`), in a header 92 high (`largest-header-of-two-lines`), without the picture. Presence is not drawn. For a reader as before: "Kari Nordmann · @kari · online".
- Only for a conversation with one person.

### What the engine gives today, and what is open
By the names in `dilla-client`: `state/threads.rs`, `features/threads.rs`.

| The page shows | The engine has it | Until then |
|---|---|---|
| Threads by their last answer, how many answers, when the last came | `ThreadState::list` of `ThreadListEntry { root, count, last_ts, excerpt }`, at most 50, by `Threads::list(channel)` and followed until `unlist` | |
| Who began a thread, and when | not in the entry | from the message `root`, if it is among those that this phone has loaded. Else the view-model has to load it: `said` needs a name and a time |
| A thread whose first message this phone does not have | not in the list at all | such a thread is missing there, and `ThreadStart.missing` never comes. The thread itself opens, with `ThreadData::root` as `None` |
| That the first message was removed | as an empty `excerpt`, and a thread that begins with a picture alone has one too | `threadStart` with the loaded message, never the `excerpt` by itself. Empty and the message not loaded: `missing` |
| The newest answer: who, and what | not in the entry | `newest` null, and the line is not there |
| What is new in a thread | `ThreadSummary { count, last_ts, unread, mentions }` in `ThreadState::summaries`, for the channels given to `Threads::track`, **and there only for the first messages on the page of the conversation that is loaded** | the chip is right. In the list only for threads whose first message is on that page, else null. `newThreads` counts those that are known, so the dot can be missing and is never wrong |
| Read by opening, and where the new ones begin | `Threads::open` and `ThreadData { channel, root, replies, has_earlier, count }` | the view-model looks at `unread` before it opens, and puts "New messages" before the last `unread` answers of others |
| Mark unread | `Threads::mark_unread(channel, root, seq)` | |
| An answer that was removed | the engine takes it out of `replies` | the view-model keeps its row, as `deleted`, until the thread is opened again. `count` is right at once |
| Whether a reaction was to be added or taken away | `PendingAction.kind`: 3 and 4 | |
| Which reaction | not in `PendingAction` | as in (f): `emoji` from what was sent since the start, else null |
| That a later edit has arrived | not said | as in (f). `overtaken` only where the view-model has seen the message change itself; else `discard` |

For the engine's list: threads without their first message; in `ThreadListEntry` the author and the time of the first message, whether it was removed, the newest answer with its author, and `unread`; in `PendingAction` the emoji.

## (h) The viewer, and sound and video in their place

Pages: `D-5.3`, `44-2.2`, `Open2-1.2` (the same as `D-5.3`), `D-5.2`, and on no board `States-D-5:viewer=failed` and `States-D-5:media=playing`.

### Types
- `ConversationSheet.Viewer(id, file, time, save?)`: the picture or the video `file` of the message `id`. `time` has its day ("today 20:21"). `save`: `saved`, `blocked`, `failed` or null.
- `ConversationAction.View(id, file)`: another one of the same message is in sight. The view-model puts it into `file`, with `save: null`.
- `FileCard.File.media`: `Media(kind, step, picture?)`, only for what this phone can play. `kind` is `sound` or `video`; `step` is `stopped`, `loading`, `playing(at, part)` or `paused(at, part)`, with `at` a finished short text and `part` from 0 to 1. `picture`: what the video shows.
- `PictureState.failed(code)`. New actions of a message: `shareFile`, `play`, `pause`, each with the file's id.

### The viewer
- Black, over the whole page. Above "2 of 4" and the cross; below who, when and where, and Save, Share and Report, each as wide as the others and at least 56 high. **Report is plain** and reports the message; it is not there for one's own. A single picture has no count above it.
- Its pictures are those of the message, and the videos that play here. A finger to the side goes to the next one and does not go round.
- **Two fingers make it larger, up to five times,** around the place where they are. While it is larger one finger moves it, no further than its edge, and neither turns nor closes. The next picture is as large as the page again. A double tap does nothing: no board has it, and it is on the design list.
- **A finger pulls it down to close it,** from 96 on or thrown. The black gets lighter meanwhile. Let go before that, it stays; upwards nothing happens. The way back closes it too.
- On its side the three buttons stand in a column at the right.
- For a reader: Close, then **one stop for the picture**, "Picture 2 of 4, from Lin · today 20:21 · #general", with the actions Next, Previous, Zoom in, and once it is larger Zoom out and Fit. A video is called by its name. Then the buttons.
- **`save: blocked`** stands over the lower edge with "Settings" until the page or the picture is left, as only the person can change it. "Saved to your photos." and "This could not be saved." are toasts, told once. For the same result twice in a row `save` is null in between.
- **A picture that did not come** says "could not open (…)" with "Try again" below it. One that is large says "14 MB · tap to load". Both stops have the place of the picture in front, and Next and Previous.
- **If the message is removed the viewer goes,** and the page says why, as for every sheet. If its author is blocked it goes without a word.

### Sound and video in the conversation
- The row of a file has a sign for play or pause, and **the sign and the name are one button.** For a reader "war-horn.ogg · Play" is an action of the message. While it plays: "0:18 / 0:42 · 310 KB", and a blue line along the lower edge. None of that is told, and the row has no second stop.
- A video has its picture above the row, 16 to 9. A tap there opens the viewer, where it goes on playing; the row plays it in its place, without the viewer.
- A file that this phone cannot play, that is too large or gone has no `media`, and a warning sign.

### What the view-model owes this screen
- **One plays at a time.** Another one begins, and the first is `paused`. It goes on while one scrolls and in the viewer, and it stops when the conversation is left, when the message is removed or its author is blocked, when a call begins, and **when the app goes to the background or the screen is locked**. The page sends `pause` for all that plays or loads as that happens; the view-model stops it also where no page is there to say so. Turning the phone is not leaving. It does not go on by itself afterwards.
- **What is shown and played comes only from `Attachments::open`, and stays in memory.** No address from a message is loaded or given to a player. Nothing keeps it on the disk: no cache of a loader for pictures or of a player (Coil and Glide, `SimpleCache`; `URLCache`, `AVAssetDownloadTask`). A player that can read only a file gets a copy in the app's own folder, by the rule for copies below.
- **The phone is not told what plays.** No media session, no notification, nothing on the lock screen, in Now Playing, on a watch or in a car: the name of a file is somebody's message. Two defaults of the platforms do it by themselves and are out:
  - Android: `MediaSession`, with Media3's `MediaSessionService`.
  - iPhone: `AVPlayerViewController`, and SwiftUI's `VideoPlayer`, which is one. Use an `AVPlayerLayer`, and no audio session that goes on in the background. Now Playing for a call is M3, and has no name of a file.
- **Copies.** A decrypted file is written only for what cannot read memory, as the share sheet. It lies in a folder of the app's own that holds nothing else and is in no backup, in a folder with a random name. **The file is named as Dilla shows it,** as another app shows that name: `safeName`, so without signs that turn letters round (U+202A to U+202E, U+2066 to U+206F, U+200E, U+200F, U+061C), without controls, and with `_` for what divides a path. **`safeName` also drops what nobody sees,** on the pages and on copies alike, as it could carry a text: all format characters, selectors, fillers and tag characters (U+2060 to U+2065, U+180E, U+200B, U+FEFF, U+00AD, U+3164, U+E0000 to U+E0FFF and the like; the list is `HIDDEN` in `OthersWords.kt`). A name that begins with a right-to-left letter shows its ending on the left: that is its script, not a trick, and it stays as it is. Only these stay: U+200D and U+200C, U+FE0E and U+FE0F, tag characters that make a whole flag (U+1F3F4, three to six letters or digits, U+E007F), and the few signs of that kind that are drawn (U+0600 to U+0605, U+06DD and so on). Then no dot, blank or invisible sign in front, also not after it was shortened; at most 255 bytes, where the middle goes and the ending stays, up to 16 characters with its dot, counted without the hidden ones, which are dropped from it then; "file" if nothing is left that can be seen. It goes when the sheet is closed, when it stops playing, when the message is removed or its author is blocked, when the conversation is left, and at every start. On Android that is `OpenCopies` and `fileName`, with their tests; the iPhone needs the same. Only Save puts something elsewhere.
- `at` and `part` change once a second at most.
- `play` first loads the file if it is not there: `loading`, and `pause` then gives it up.
- Save: a picture or a video goes to the photos, another file where the person says. **The permission is asked for only at the tap.** Share is the phone's own sheet. For what is written for it, see the copies above.

### Held by tests
- `node scripts/check-phone-sources.mjs` refuses the names above in the sources of both phones, and with them `PlayerNotificationManager`, `DownloadService`, Fresco and picture in picture. It reads what Gradle and Swift packages bring in, `Info.plist` and `project.yml` (no `audio` in `UIBackgroundModes`), and the manifests. A call needs that mode (M3): then it is allowed by name, and what plays a file still stops.
- A long press, and a swipe, do not begin on a row that has gone. A viewer that has nothing to show closes itself.
- **Owed with the view-model,** on both phones, for a file that plays and one that is shared: after each of removal, block, leaving the conversation, background, screen lock and a new start, nothing plays, no copy is left in the folder, no session is open, and no notification was posted. In the background and behind a lock the copy for an open share sheet may stay until the sheet is closed.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| What a file is, and whether it can play | `attachment_kind`: by the type that the sender gave, for the desktop's formats | the phone asks its own player too, and gives `media` only if that takes it |
| The file itself | `Attachments::open`, whole, up to `ATTACHMENT_CAP` (25 MB) | what is larger is `tooLarge` |
| How far a download is | not said | the spinner without a number |
| How long a sound is | not in the descriptor | only the size, until it has been opened once |
| A picture of a video | only if its sender sent one | the sign for a video |
| Play, pause, how far | no: that is the desktop's own player | each phone's own, without `MediaSessionService` and without `AVPlayerViewController`: see above |
| Save to a path | `Attachments::save` | the photos and the share sheet are the phone's |

## (i) Gaps and honesty

`41-3.2`, `41-4.3`, `D-3.2`, `I-3.1`, and on no board: `States-41-4:old=app`, `States-D-3:message=unchecked`, `States-C-2:lost=channel`. The page says what is missing, and why only as far as this phone knows it.

### Types
- `ConversationState.wasAway`: this phone was away for more than 90 days. Actions `closeAway`, `openUpdate`.
- `Content.waitsForUpdate(instance, old)`, `old` is `app` or `instance`: which of the two has to be updated.
- Rows, all of them no messages: `notOnThisPhone(date)` and `gettingEarlier` (the oldest row), `sharedBy(id, name)` before a run of shared messages, `gap(id, why)` with `why` `notShared` or `unchecked`, one for each run.
- `MessageBody.deleted(isChecked)`, `ThreadStart.removed(isChecked)`, `PinRemoved(id, isChecked)`. True is "message deleted". False is "message removed. This device could not check who removed it.", and then it nowhere says "deleted".
- `HomeState.lostChannel`: "You can no longer see #…". `removedFrom`, of a whole server, comes before it. A tap on Dismiss sends `closeRemoved`, which clears only `removedFrom` while that is set, so that the line about the channel can come after it; then `lostChannel`.
- None of these prints a name, a date or an address.

### The news above the messages
- Under the header, and **one at a time:** an update that is needed, then that somebody was led to a message that is gone, then that this phone was away. What has to wait is not lost.
- It has room only where four touch targets (192) are left for it and the messages, and it leaves the messages one and a half (72). If it is higher than its part it scrolls, and its button can be reached. With the keyboard open there is often no room: it comes once the keyboard has gone.
- **The messages do not move** as it comes or goes: it takes its room at their upper end.
- "That message is no longer available" is made by the page itself: somebody was led to a message (from a pin, a search, a reply), and its row is a deleted one. It goes for good once its place is scrolled out of sight, as "This is where it was" is true only there. Without being led there the row alone says it.
- `waitsForUpdate`: the news says which of the two is old, with "Details"; the page has "waiting for an update…" and the field only "You can write here again after the update." Where the messages can be read, there is no news and the field says all of it.

### What a reader has
- Each of the news is told as it comes, and is one stop with its button behind it.
- A gap, `sharedBy`, `gettingEarlier` and `notOnThisPhone` are one stop each, without actions, and are not counted as messages of the list.
- What nobody can see of a hidden text stays hidden in what is spoken: "Hidden text. Tap to show", as an action of its message too.

### What the view-model owes this screen
- `wasAway` is for the first conversation that is opened after it, and is false for all of them after `closeAway`. **A test holds that it comes only once**: not again in the next conversation, nor after a turn or a new start.
- A run of messages that are missing for one reason is one row, and its `id` stays the same while the run grows or shrinks at an end.
- An `unchecked` row goes by itself as soon as its messages can be checked: nobody has to ask again.
- A channel that is gone, or that this account can no longer see: leave its page, open Home of its server, and set `lostChannel`. Which of the two it was is not said.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| Some earlier messages weren't shared | `TimelineItem::is_history_gap` | |
| Some messages could not be checked yet. | not given yet | no such row |
| Shared by … | `TimelineItem::shared_by`, a user's id | the view-model finds the name, and puts the line where the person changes |
| Getting earlier messages… | `AppState::shared_imports`: `SharedImport::Importing`, `Done`, `Failed` | |
| This message could not be read on this device. | `TimelineItemState::CannotRead` that is no gap | |
| message removed. This device could not check who removed it. | `TimelineItem::is_unverified_removal` | for a pin and the first message of a thread only if that message is loaded; else "message deleted" |
| Who removed it | not said | "message deleted" |
| Which of the two is too old | `AccountPhase::VersionRefused { upgrade, instance }`, for the whole account | the same for all channels of that instance |
| That this phone was away for 90 days | not said | `wasAway` is false |
| Messages before … are not on this phone | the date is not said | no such row; `joinedLater` as in (a) |
| That a channel is gone | it is no longer among the channels, and a send fails with `E_CHANNEL_GONE` | the view-model compares, and keeps the last name that it knew |

For the engine's list: since when this phone has the messages of a channel, that it was away for too long, and for a pin or a thread whether its removal was checked.
