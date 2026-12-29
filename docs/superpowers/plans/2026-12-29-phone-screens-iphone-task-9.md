# What the iPhone builds for task 9 (the conversation and writing), after Android's

Read the files for tasks 6, 7 and 8 first: all of their rules hold here. This file grows with the parts of the task: (a) reading, (b) writing, (c) what a held message offers, (d) gaps.

## (a) Reading

### Types (`chat.dilla.conversation`)
- `ConversationState(place, content, field, connection?, callBar?, typing?, news?)`, derived `seenTyping`: **without a connection nobody is seen typing**, so the line is there only while `connection` is null.
- `Place`: `channel(name, server, members?)`, `dm(person, about)`, `group(title, people)`, where `people` counts this person too. `about` is finished short text ("@mira · online", "@mira · last seen online 20:12").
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
| An edit that failed (`PendingAction.failed`) | yes; with (b) the text stays in the field and the reason stands above it | |
| A deletion, a reaction or a pin that failed | yes; comes with (c). Until then it is as before the try, and says nothing | the words |
| A message of a kind that this app does not know | no mark: the core lists only rows that it can show, so none arrives | a row for it. Until then only a message without anything in it has these words |
| Who reacted | at most three names | see (c) |
| Sending, not sent, waiting for the connection | yes; `TimelineItem.key` stays when a message of one's own is sent | |
| Who is typing | yes | |
| A call that was missed, in the conversation | not found | a record of it. Until then no such row |
| Last seen | not found | until then `about` is the handle, and "online" where it is known |

### How fast it is, on Android
`clients/android/scripts/measure.sh 10000` throws a conversation of 10,000 messages (reactions, links, threads and previews among them) up and down on the emulator, with an app that cannot be debugged. In three runs of 1,138 to 1,230 frames the app's own thread needed 0.5 to 0.8 ms in the middle, 2.0 to 3.6 ms for 95 of 100, and 3.0 to 6.7 ms for 99 of 100. 2, 0 and 1 frames were over 16.7 ms. 10,000 messages open as fast as 100 (0.6 to 1.2 s after the app was stopped, most of it the app's own start).
What this does not say: the emulator runs on a fast computer and paints without a graphics chip, so how long whole frames take on a phone is not known. If the thread were five times slower, 1 frame of 100 would be late in the two better runs, and more than 5 of 100 in the first. The iPhone measures its own, and both need a real, slow phone before the first release.
