# What the iPhone builds for task 9 (the conversation and writing), after Android's

Read the files for tasks 6, 7 and 8 first: all of their rules hold here. This file grows with the parts of the task: (a) reading, (b) writing, (c) what a held message offers, (d) gaps.

## (a) Reading

### Types (`chat.dilla.conversation`)
- `ConversationState(place, content, field, connection?, callBar?, typing?, news?)`, derived `seenTyping`: **without a connection nobody is seen typing**, so the line is there only while `connection` is null.
- `ConversationState.id`: which conversation it is, as two can have the same name. With another id the whole page begins anew (Compose `key`, SwiftUI `.id`), so that nothing written, scrolled or told in one is ever seen in another.
- `Place`: `channel(name, server, members?)`, `dm(person, about)`, `group(title, people)`, where `people` counts this person too. `about` is finished short text ("@mira · online", "@mira").
- `Content`: `loading(slow)`, `waitsForConnection`, `rows(rows, older, startAt, joinedLater)`. `rows` go from the oldest to the newest. Empty rows are "nothing here yet.", and with `joinedLater` also "Messages sent before this device joined are not shown." **`joinedLater` is true until it is known that nothing was there before**: today that is known only where this device made the channel.
- `Older`: `none`, `offered`, `loading`, `notNow`. **`notNow`:** there are more, but the last try did not bring them or there is no connection. Then "Load earlier" stands there and nothing is asked for by itself. `StartAt`: `newest`, `new`, `message(id)`.
- `ConversationRow`: `day(id, day)`, `new`, `message(MessageRow)`, `missedCall(id, time)`, `beginning`.
- `Typing`: `one(name)`, `many`. `News(id, person, title, where, time)`, `NewsPlace`: `dm`, `channel(name, server)`.
- Actions: `back`, `openThreads`, `openInfo`, `call`, `callBack(id)`, `loadOlder`, `atNewest(isThere)`, `act(id, MessageAction)`, `field(FieldAction)`, `openNews(id)`, `newsGone(id)`, `onCall(CallBarAction)`.
- **`Enclosed.other`, "something this app cannot show", also stands on the page itself:** a message whose text is empty or blank, without files and without a preview, has these words in the place of its text, for a reader too, and when it is told as new (`isUnknown`, `holds`). With nothing there it would look like an empty message.
- `ReplyLine` has a third case: `missing`, "the original message cannot be shown here", which leads nowhere. **`deleted` only where the engine says deleted.**
- `MessageMark.fromArchive`: nothing is drawn, and a reader hears "From your archive".
- `PhoneHeader` has a name for the way back: "Back to {server}" from a channel, "Back to messages" from a person or a group.

### Where the list stands
- It is laid from its lower end. So nothing moves when older messages come, when the keyboard opens, or when a page has few rows.
- **Who is typing is the lowest row of the list**, and not a line below it: it is seen at the bottom, moves nobody who reads further up, and nothing under a finger. Whoever is at the very bottom sees the messages go up by its height, and down again. A name in it ends after 24 characters, counted as code points (on the iPhone too, where a `Character` can be several). Only where there are no messages it stands above the field.
  - **It is no message and counts nowhere:** not in where the page opens, not in "three rows up", not in "within one touch target of the bottom", nor in when older ones are asked for. It is never the place that is kept: whoever leaves there was at the newest.
- **The place that is kept while the page is put away is a message and its offset, not a number:** others may come below it meanwhile. Who was at the newest comes back to the newest.
- It opens at `startAt`, and only the first drawing asks for that. `new`: the line "New messages" near the top; if less than a page is new, the newest at the bottom. `message(id)`: in the middle, tinted for two seconds.
- Whoever is at the bottom (within one touch target of it) sees what comes there. Whoever has gone up stays where they are, to the pixel. **What a person has just sent from this phone they always see:** a new message of one's own that is on its way. One written on another device, or one that is the last because another was discarded, moves nobody.
- Nothing moves while a finger is on the list; what came meanwhile stands there once it is up.
- `loadOlder` is asked for by the page itself, 20 rows before the oldest, once for each oldest row, and again when the answer brought none.
- **While news lie over the list, the list has room above its oldest row,** so that it can be pulled out from under them (Android: the height of the news, twice that with large letters, and their shadow).
- "viewing older messages · jump to present" floats over the list from three rows or half a page up, and at once when something comes that the person does not see. It jumps, and does not scroll by all that is between.
- Rows that were not there as the page opened fade in within 150 ms (`messages-after-waiting`), and not at all with reduced motion.
- The keys of rows are their ids. **The id of a message stays when it goes from "sending" to sent**, or the row is a new one.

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
- After a failure to load older messages `older` is `notNow` until a person asks or the connection is back. `offered` asks at once, so a failure must never lead straight back to it.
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
- `FileCard.upload(…, isCleaned)`: `isCleaned` comes from the engine; the sentence is shown only when it is true of every picture.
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
- **A change that was not saved** leaves its text in the field, "Your change was not saved (E_…)." in the place of "Editing your message", and Send tries again. While it is saved nothing can be typed, sent or cancelled. The strip above the field is one element whose words change, and its changes are told.

### What it looks like
- From the top: names to pick from, the strip of the reply or of the edit, the files, the preview that is fetched, the count of characters, slow mode, the field. The names lie above the call bar, over nothing.
- **What is written comes first.** The field and Send are always whole. Then come the header, one line of the conversation, one name to pick from, what stands over the field (it scrolls in the height that it gets), and the rest of the names. **Before all of these comes the strip of the reply or of the change, as nobody may send without seeing what they answer or change;** a field of several lines has fewer for that, and scrolls. Upright there is always at least that one line, on 360 x 640 with the keyboard and the largest letters too (`48-1.1`). On its side with a keyboard the header goes where the line would have no room; the phone's own way back is still there. Where not even one name would have room, the call bar gives way.
- With the keyboard open the header has no second line, and the files are one line each. The files are never away. With large letters their rows still show the picture.
- The likeliest name is the first.
- "jump to present" is left out where the list is lower than three touch targets.
- With the largest letters the hint in the empty field is "Message", and a reader still hears "Message Mira".
- Slow mode holds back only sending, and not the change of an old message.
- Enter on the keyboard makes a new line; only the button sends.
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
| "The place it was taken and other hidden details are removed." | `isCleaned` comes from the engine; the sentence is shown only when it is true of every picture | |
| Slow mode, read only, a break until a time, a stop for a safety number | yes | |

## (c1) What a held message offers

### Types
- `ConversationSheet` has four more: `actions(id, recent)`, `askDelete(id)`, `whoReacted(id, emoji?)`, `askThrowAway(writing)`. Actions: `delete(id)`, `throwChangeAway(writing)`. `writing` is the number of the text in the field.
- `Reaction(emoji, count, yours, people)`, `Reactor(person, isYou)`. `people` are those who are known; the others are only counted.
- `MessageActionKind.unpin`, after `pin`.
- `MessageMark.saving`: something about the message is on its way. `MessageMark.notSaved(id, what)`: it did not arrive. **`id` is that of the change itself, not of the message**, and `what` is the action that was asked for (`edit`, `delete`, `react`, `pin`, `unpin`).
- `MessageAction.retryChange(id)` and `.discardChange(id)`, with the id of the change. **`do(retry)` and `do(discard)` mean the message itself, one that was not sent, and never a change of one.**

### Rules
- **A sheet about a message holds its id, and shows the message as it is now.** Rows may come and go behind it. When the message is gone or was deleted, or has no reaction left, the sheet goes too and nothing is sent. This holds for `pickEmoji` as well.
- In the sheet two quick taps are one, on whichever rows they are: a second tap on an emoji would take the reaction away again.
- Over the sheet's emoji stands who wrote it and how it begins. What is hidden in it, or is from somebody blocked, is not in that line.
- **Every list of actions is as high as what it holds:** of a message, a channel, a server and a conversation, and what can be attached (`ActionSheet` on Android). **It grows until the bar at the top of the page would no longer be in sight, and from there on it scrolls.** Where the bar takes more than half of a low screen, the list has half. At the token's 50 % "Delete" was below the edge, with nothing that showed it; D-4.1 draws the sheet at about 61 % itself. The other small sheets, such as questions and "Who reacted", keep the 50 %.
- A message that is not sent offers "Copy text", "Retry" (if it failed) and "Discard". Whoever may not write or react has "Copy text", "Mark unread" and "Report this message", and no row of emoji. The page shows what `actions` holds, in its order.
- "Delete" in the sheet asks first (`askDelete`), and only the button of the question is `delete(id)`.
- **Who reacted:** what was held stands first, then the others by how many they are. The page changes between them by itself. If the one that is looked at is taken back, the first is shown.
  - "Mira, Björn and you reacted with 👍", this person last. With more: "Mira, Björn and 5 others reacted with 👍", the known ones as rows, and "and 4 more". Where too few are known for a true sentence there is none. "Mira, Björn and Ada reacted" is for three in all: of more, two are named and the others counted, also when all are known.
  - They keep the places in which they stood as the sheet opened. A new one stands behind them.
- **Cancel after a change that was not saved asks first:** "Throw your change away?", "Keep writing", "Throw away". Any other Cancel does not ask. The question stands only while the change with that number is still one that failed: if the message is deleted meanwhile, it goes, and the draft that came back is not touched.
- `saving`: "saving…" under the message. `notSaved`: what it was and "not saved", as "Delete · not saved", with "retry" and "discard" beside it. Both are drawn and said on every message, also on one that this device cannot read. The two buttons are not in the message's sheet, where a "Discard" beside "Delete" would read as if it were about the message.
- **Several changes of one message can have failed.** The oldest stands there, and the next one once it is settled. Of two quick taps on the two buttons only the first counts, so a double tap gives up one change and not two.
- After "Reply" or "Edit", from the sheet, a swipe or a reader, the field has the cursor once it holds the answer or the change, and the keyboard opens. **Only the tap does that:** not a draft that answered something before, and not when its original is changed or deleted.

### What the view-model owes this screen
- It answers each action of a sheet with another state of `sheet`: null, or the next question. It also clears `sheet` when the message is gone; the page only hides it.
- `retryChange(id)` and `discardChange(id)` go to that change alone. **If it is not failed any more, or not there, nothing happens,** and nothing else is taken in its place. The same for `retry` and `discard` of a message that is on its way or has arrived.
- `people` without anybody who is blocked; they stay counted.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| Who reacted | up to three: this person first, then the newest (`Reaction.reactors`) | everybody; until then "and 4 more" |
| A removal, a reaction or a pin on its way, or failed | yes (`PendingAction`: its own `msg_id`, `kind`, `failed`, `reason`); `retry` and `discard` take that id. `retry` refuses one that has not failed, but `discard` also drops one that is still on its way | the view-model looks whether that change has failed before it calls `discard` |
| Retry of a message whose file is gone | a sentence on the desktop (`shell.message.attachmentGone`) | not on this page yet |
| The five recent emoji | yes: the engine keeps up to 32, newest first, in the account's record (`emoji.recent`), the same on every device. The sheet shows the first five; what is picked is told to the engine (`picked`). The phone keeps no list of its own | which five a new account sees, before anything was picked |
| Sound and video in place | not part of this | comes with the viewer, (c2) |
