# What the iPhone builds for task 9 (the conversation and writing), after Android's

Read the files for tasks 6, 7 and 8 first: all of their rules hold here. This file grows with the parts of the task: (a) reading, (b) writing, (c) what a held message offers, (d) gaps.

## (a) Reading

### Types (`chat.dilla.conversation`)
- `ConversationState(place, content, field, connection?, callBar?, typing?, news?)`, derived `seenTyping`: **without a connection nobody is seen typing**, so the line is there only while `connection` is null.
- `Place`: `channel(name, server, members?)`, `dm(person, about)`, `group(title, people)`. `about` is finished short text ("@mira · online", "@mira · last seen online 20:12").
- `Content`: `loading(slow)`, `waitsForConnection`, `rows(rows, older, startAt, joinedLater)`. `rows` go from the oldest to the newest. Empty rows are "nothing here yet.", and with `joinedLater` also "Messages sent before this device joined are not shown."
- `Older`: `none`, `offered`, `loading`. `StartAt`: `newest`, `new`, `message(id)`.
- `ConversationRow`: `day(id, day)`, `new`, `message(MessageRow)`, `missedCall(id, time)`, `beginning`.
- `Typing`: `one(name)`, `many`. `News(id, person, title, where, time)`, `NewsPlace`: `dm`, `channel(name, server)`.
- Actions: `back`, `openThreads`, `openInfo`, `call`, `callBack(id)`, `loadOlder`, `act(id, MessageAction)`, `field(FieldAction)`, `openNews(id)`, `newsGone(id)`, `onCall(CallBarAction)`.
- `Enclosed.other` is new in the shared model: "something this app cannot show", for a message of a newer Dilla. Without it such a message looks like one that is gone.
- `PhoneHeader` has a name for the way back: "Back to {server}" from a channel, "Back to messages" from a person or a group.

### Where the list stands
- It is laid from its lower end. So nothing moves when older messages come, when the keyboard opens, or when a page has few rows.
- It opens at `startAt`, and only the first drawing asks for that. `new`: the line "New messages" near the top; if less than a page is new, the newest at the bottom. `message(id)`: in the middle, tinted for two seconds.
- Whoever is at the bottom (within one touch target of it) sees what comes there. Whoever has gone up stays where they are, to the pixel. **What a person has just sent they always see.**
- Nothing moves while a finger is on the list; what came meanwhile stands there once it is up.
- `loadOlder` is asked for by the page itself, 20 rows before the oldest, once for each oldest row, and again when the answer brought none.
- "viewing older messages · jump to present" floats over the list from three rows up. It jumps, and does not scroll by all that is between.
- Rows that were not there as the page opened fade in within 150 ms (`messages-after-waiting`), and not at all with reduced motion.
- The keys of rows are their ids. **The id of a message stays when it goes from "sending" to sent**, or the row is a new one.

### What it looks like
- Distances as on the boards: a day has 8 above and none below, "New messages" 8 and 8, a message that begins a group 10 above, one that follows 2, and each 6 below. A mention's ground therefore begins 8 under the line of the new messages.
- A window under 500 high (split, or on its side) has the header in one line at the height of a touch target, and the call bar in one line. The keyboard does not make a window low. This holds for all pages.
- Lines of text have 72 letters at most.
- The line on news lies over the list, 8 under the header, for four seconds (longer where the phone's settings ask for it). A tap opens it, a swipe up sends it away. It never says anything of the text.

### What a reader has
- The list says how many messages there are, without days and lines. While older ones are not here it says that the number is not known.
- **A new message is told once, "Mira: hello"**, only in the open conversation, and not one's own. Hidden texts are told as "Hidden text", pictures and files by what they are. Of a blocked person, a deleted or an unreadable message nothing is told. On Android a small element that is always there says it for five seconds; the iPhone announces it.
- News are told in the same way: "Mira · Direct message". In the list of orders this stop is Android's alone.
- "jump to present" and the news come before the messages.

### What the view-model owes this screen
- `startsGroup`: another person, another day, the line of the new messages between them, or more than 7 minutes after the message before. A message that answers another begins a group.
- The line "New messages" stays where it was as the page opened, until the person leaves.
- Loading is `slow` after five seconds, and the connection line comes after three.
- After a failure to load older messages it waits before it offers them again: the page asks at once.
- `typing` without oneself and without people who are blocked. `news` only for direct messages and mentions, never for the open conversation, and none of blocked people.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| The newest 100, and 100 older at a time | yes (`has_earlier`) | |
| Open at the first unread message | the place of the line (`DividerKey`) | if it is further back than 100, the rows up to it have to be loaded first: a page around a message |
| Open at a message from a search or a pin | only if it is loaded | the same |
| "The channel begins here" | `has_earlier` = false says that this phone has no more, not that there were none | whether it is the beginning. Until then `beginning` only where this device made the channel, and no row else |
| `joinedLater` | no | whether messages were there before this device came |
| Edited, pinned, replies, reactions, threads, links with a preview | yes | |
| Who reacted | at most three names | see (c) |
| Sending, not sent, waiting for the connection | yes; `TimelineItem.key` stays when a message of one's own is sent | |
| Who is typing | yes | |
| A call that was missed, in the conversation | not found | a record of it. Until then no such row |
| Last seen | not found | until then `about` is the handle, and "online" where it is known |

### How fast it is, on Android
`clients/android/scripts/measure.sh 10000` throws a conversation of 10,000 messages (reactions, links, threads and previews among them) up and down on the emulator, with an app that cannot be debugged. In three runs of 1,138 to 1,230 frames the app's own thread needed 0.5 to 0.8 ms in the middle, 2.0 to 3.6 ms for 95 of 100, and 3.0 to 6.7 ms for 99 of 100. 2, 0 and 1 frames were over 16.7 ms. 10,000 messages open as fast as 100 (0.6 to 1.2 s after the app was stopped, most of it the app's own start).
What this does not say: the emulator runs on a fast computer and paints without a graphics chip, so how long whole frames take on a phone is not known. If the thread were five times slower, 1 frame of 100 would be late in the two better runs, and more than 5 of 100 in the first. The iPhone measures its own, and both need a real, slow phone before the first release.
