# What the iPhone builds for task 8 (Home, Messages, Activity and search), after Android's

Read `2026-12-25-phone-screens-iphone-after-task-6.md` and the file for task 7 first: all of their rules hold here. This file grows with the parts of the task. Nothing here was run on a Mac.

**For every list of the app:** of rows with the same id only the first is shown, counted and told. That is a net: the view-model gives each id once, in its newest state. They come from several instances and lists. In Activity a row that is new is not among the earlier ones as well.

## Part (a): the list of servers, the sheets of Home, leaving

### Shared data that changed
- Words, only added: `admin.leave.error.other`, `signalSettings.menu.muteServer`, `settingsRedesign.danger.leave` ("Leave {server}"), `settingsRedesign.danger.leaveHint`; our own `c2.all_messages`, `c2.mentions_only`, `c2.nothing` (the value of the row "Notify"), `c2.you_own_server`, `c2.hand_it_to_another_member` (the board parts the desktop's one text into a title and a text).
- The cast has the category "Officers". Five sizes: `dropdown-instance`, `dropdown-line-gap`, `dropdown-add`, `dropdown-overlap`, `unreachable-tile-opacity`.
- `K-1-navigation:part=servers`: the line under the server's name is no stop while the list is open, and a row says who is there before what is unread: "Bridge Watch · 1 online · 3 in voice · 5 new". Both as the list has it for `Servers`.
- The ten ids of this part have a reading order, and all screens of the family have the contrast look.

- Own words of the review round: `c2.no_answer_yet`, `c3.cant_be_reached`, `c3.what_this_phone_holds`, `c3.key_was_not_deleted`, `c3.removal_is_not_finished`; the desktop's `factorSettings.removeBusy`. `C-5.2` says what goes and what stays, not "signs out".
- Six screens that no board draws: `States-C-4:state=actions`, `:state=owner`, `:state=noanswer`, `States-C-5:state=never`, `:state=failed`, `:state=unfinished`.
- The heading of an instance has the action "Remove" for a reader.

### Types
- **`RemoteId(instance: Host, id)`, for every family.** Each instance picks its own ids, so what leads to a server, channel, person or conversation, or names it in a state, an action or a sheet, has both: `Person.id`, `Span.Mention.id`, `Span.ChannelLink.id`, `MessageAction.OpenChannel` and `OpenPerson`, and every `id` of Home. `key` ("host id") is what a list keeps of a row. It prints the id and the host's length.
- `HomeState` has three more: `removedFrom` (a name, until the person closes the notice), `servers: ServersState?` (the list, while it is open) and `sheet: HomeSheet?` (over everything, also over that list).
- **`ServerHead.id: RemoteId`:** which server is open, as two can have the same name. The list of its channels is keyed by it: another server begins at its top, and not where the last one was scrolled to, also when no loading page comes between them. A new count or a new row changes nothing of the place.
- `ServerHead.writesAs`: the handle, for five seconds after a server of another instance was opened. The view-model takes it away. It stands in the place of the line under the name: "as @ada_bw".
- `ServersState(groups)`, `InstanceGroup(instance: Host, handle, servers, reachable, lastSeen)`. Not reachable and without `lastSeen`: it was never seen, or nobody knows when. Then "Can’t be reached right now." stands without a time.
- `ServerRow.muted`.
- `HomeSheet`: `Channel(id, name, server, isUnread, muted, notify)`, `Server(id, name, isUnread, muted, isOwner, reachable)`, `Notify(id, state, failed)`, `Leave(id, state)`, `RemoveInstance(instance, state)`.
- `NotifyChoiceState`: `Channel(name, server, choice, serverChoice)`, where no `choice` means "as the server", and `Server(name, choice)`. The plan's one type could not say "default", which the board has as its first row.
- `LeaveState`: `Asked`, `Leaving`, `Failed(code)`, `NoAnswer`, `Owner`. `RemoveState`: `Asked`, `Removing`, `KeyKept`, `Unfinished`.
- Actions: `CloseServers`, `OpenServer`, `ServerActions`, `AddInstance`, `CloseRemoved`, `CloseSheet`, `Mute(id, on)`, `AskNotify`, `Notify(id, choice)`, `OpenPins`, `CopyLink`, `AskLeave`, `Leave`, `AskRemoveInstance`, `RemoveInstance`; `MarkRead` is also for a whole server.

### Rules
- With one instance neither its name nor the handle is shown. Of several, neither is ever cut: where they do not fit beside each other the handle goes below.
- While the list is open, nothing below it is read or pressed, there is no Search, and the header has no mark: the list says which server the mentions are in. A tap beside it, the header and the way back close it.
- An instance that does not answer: the sentence under its name, its tiles at half their strength, "direct messages stay readable" in the place of who is there. The others are as ever.
- A sheet of a channel or a server offers "Mark as read" only while something is unread, and "Unmute" in the place of "Mute".
- While the phone leaves a server, both buttons are off and the sheet stays: what was asked for cannot be taken back. A failure is told in the same sheet, over the button.
- **What became of leaving is told.** All states of `Leave` are one and the same sheet whose words change, so that a reader keeps their place. When it turns to "No answer yet. Dilla does not know whether you left." the sentence is announced, as a failure is.
- Nobody in a voice channel is not counted in the header: "2 online". **With a failed list there is no count and no dot under the name:** the last count is no longer true.
- The heading of an instance is held as a whole, together with "Can’t be reached right now." under it. For one that cannot be reached that is at least 48 high.
- **On Android only:** a long list draws only the rows in sight, and still tells a reader how many there are and which row this is (`collectionInfo` and `collectionItemInfo`). Lists on iOS do not say it by themselves, and the iPhone adds nothing.
- `channelGone` is on neither phone.
- **A button that turns busy is the same button for a reader,** who keeps their place on it: when the spinner comes, when it goes, and also where it looks different while it waits ("Forget" in a question).
- "slow" is a small tag behind the name of a channel; "muted" stands at the right.

- The round arrow beside the server's name stays at every size of text. Where the name needs its whole line, the arrow goes below with the mark.
- The name of a server with a mention has weight 700, with something new 600, else 400 (`K-1-navigation`).
- **An owner** is not offered to leave: in the place of the row stands "You own {server}, so you cannot leave it." and what to do, one stop and nothing to press.
- **A server whose instance is not reachable** cannot be left: the row is off, and its second line says "Can’t be reached right now."
- **"Remove this instance?"** opens by a long press on the instance's heading, and for a reader by its action "Remove". The heading is no button. The second way in is under You, also for somebody with one instance: it comes with that family.
- While an instance is being removed nothing closes the sheet and nothing is pressed twice. A failure stands over "Remove" and "Cancel".

### What the view-model owes these screens
- The five seconds of `writesAs` begin once the channels of the server are shown, not at the tap.
- "Notify" opens its sheet once the settings are read, so that no choice is shown that does not hold. Where a choice could not be kept, `state` goes back to what holds and `failed` has the code.
- `Leaving` always ends: by the answer, or as `NoAnswer` at the engine's time limit. `NoAnswer` is neither success nor failure; the list says what is true at the next answer. "Try again" there sends `Leave` again. A refusal because the person has become the owner meanwhile leads to `Owner`.
- When the person is removed from the open server, any sheet of it closes, the rows of the next server take its place (or the page without a server), and `removedFrom` has the name. Of several removals one is shown after another. While the list of channels has failed, that is said and the removal waits.
- Removing an instance: `KeyKept` when the phone's store of keys refused, and then nothing was deleted; `Unfinished` when the key is gone and the rest is not. The instance stays in the list for as long as anything of it is left, so that it can be removed again. The instance itself is told nothing.

### For the design
- `C-5.1` leaves out "Join a server", "Add an instance" and the sentence below them, and draws the header as if the list were closed. Android has both as on `Servers`.
- `Servers` and `K-1-navigation` draw the same rows in two ways (the ring around the open tile, the colour of the names, the padding). Android follows `K-1-navigation`.
- No board says where "Remove this instance?" is opened from. The long press is what stands until the design answers.
- `C-4` offers an owner "Leave"; Android does not, as above.
- A voice channel's sheet comes with the voice screens.

## Part (b): Messages, and whom to write to

### Shared data that changed
- Words from the desktop: `members.loading`, `settingsRedesign.members.noMatch`, `shell.dms.alone`, `shell.dms.open`, `shell.banner.commandError`. Our own: `g1.loading_conversations`, `g1.n_picked`, `g1.no_answer_yet`, `g1.cannot_receive`, `g1.one_cannot_receive`, `g1.too_many`. Size: `pick-person-row`.
- Nine screens that no board draws: `DMs:state=loading`, `:state=failed`, `:state=actions`, `:state=notify`, `States-G-1:state=alone`, `:state=nomatch`, `:state=refused`, `:state=noanswer`, `:state=noserver`. The ids of the part have a reading order.

### Types
- `DmsState(rows: Loadable, online, connection?, callBar?, tabs, sheet?)`; `DmSheet`: `Actions(id, title, isUnread, muted, notify?)`, `Notify(id, state, failed?)`. Actions: `Open`, `Actions`, `MarkRead`, `Mute(id, on)`, `AskNotify`, `Notify(id, choice?)`, `CloseSheet`, `New`, `Search`, `TryAgain`, `Tab`, `OnCall`.
- `NotifyChoiceState.Conversation(title, choice?, phoneChoice)`: no `choice` means "as the phone's own setting".
- `NewDmState(query, people: Loadable, chosen, opening, failure?, hasServer, most = 10)`. `isFull` and `button` (off, message, start a group) follow from `chosen`; `canStart` from it and the failure; `hidesChosen`: more are ticked than are in sight.
- `NewDmFailure`: `NoAnswer`, `CannotReceive`, `TooMany`, `Failed(code)`. **The next pick takes it away, and so does `opening`:** the same failure twice then comes into sight twice, and is told once each time. Actions: `Back`, `Search(query)`, `Pick(id, on)`, `Start`, `TryAgain`.

### Rules
- **A list whose rows change places stays still under a finger:** a press opens the row it began on. Whoever is at the top sees what comes there; whoever has gone down stays where they are. **Also when the highest row in sight is one that goes up,** to the top or below a row that stands there already: the list must not follow it, and the rows below it stay to the pixel. The same holds for Activity. The rows of Home do not change places by themselves.
- Loading: grey bars, and the header says "Loading conversations…". Without a connection the rows stay as they were, below the line that says so. With nobody online the header has only the number of conversations and no dot.
- The two buttons of the header are read after the title and its line, "Search" first.
- `most` counts the person too: nine others at most. Then the rows that are not ticked are off. `chosen` counts also those that the search does not show now.
- A person is told by name, handle and presence, and is a checkbox.
- A search without a match says so under the field, politely, and the field keeps the keyboard. The page is another one where there is nobody to write to at all, and where the person is in no server: "You are not in a server yet" and "Join one with an invite someone sent you." (`shell.noServer.title`, `a4.join_one_with_an_invite`), without a field and without a button. The way to an invite is on Home.
- "2 picked" stands over the button when the search hides somebody who is ticked. The button without anybody is off and says "Message".
- The button stands under the list. Where that leaves no room for the rows, as beside a keyboard, it comes after them. On its side beside a keyboard the line under the title also goes from the header to the top of the list. The field stays in sight.
- **What went wrong**, and what the person is told, over the button:

  | The engine | Case | Sentence | Button |
  |---|---|---|---|
  | `Network`, or any error after the instance had said yes (the list could not be read again) | `NoAnswer` | group: "No answer yet. Dilla does not know whether the group was made. Look in your conversations before you start it again."; one person: "Couldn’t reach the server. Try again.", as it is the same conversation at every try | on |
  | `E_FORBIDDEN`, `E_NOT_FOUND` | `CannotReceive` | one: "The person you picked cannot receive messages. Pick somebody else."; more: "One of the people you picked …". The instance does not say who | off until the choice changes |
  | `E_INVALID_REQUEST` | `TooMany` | "The group is too large. Pick fewer people." | off until the choice changes |
  | any other code, for a group | `NoAnswer`, as the engine gives the same `Sync(code)` for a refusal and for a list that did not load afterwards. **Open:** the engine is to tell them apart (backlog, with the key) | as above | on |
  | the rest | `Failed(code)` | the desktop's sentence with the code, never the server's words | on |

- **A try again for a group makes a second group today:** the engine takes a new key for each request. It is to keep one key for one choice (backlog, desktop and phones). Then `NoAnswer` may say "Try again" for a group as well: only `NewDmFailure.words` changes, no type.
- **When it fails, the sentence and the button are in sight,** also on 360 x 640 beside the keyboard, where they are the last row of the list and the sentence has made that row higher: the list goes to its end, once. Where the two do not both fit, with large letters, **the beginning of the sentence is in sight, right below the search field, and not the button:** it warns of a second group.
- **An error before anything was sent is no answer in doubt:** the engine's own errors of that kind mean that there is no group, so they are `Failed(code)`, not `NoAnswer`.
- While the conversation is opened nothing is pressed twice.
- **Under a title (`PhoneHeader`) stands a sentence, `sub`, or names, `about`.** A sentence wraps and is never cut; the header grows with it. Names, as "Midgard Crew · 5 members", take two lines at most and then end in "…". The title itself is one line.
- **Every sheet with a field needs a button that leaves:** where the title is dropped, its action "Close" is gone with it.
- **A small sheet beside a keyboard on its side** drops its title where there is no room for it and for what the person is at; for a reader the sheet keeps its name.

### What the view-model owes these screens
- The conversation with one person who is blocked is not in `rows`. A group with them in it stays.
- `online`: how many people are online, and not idle, of the conversations with one person. Nobody of a group is counted.
- `people` is everybody of the open server but the person, the bots, and those they have blocked: the conversation with them would not be in the list. (The desktop still offers them.)
- Somebody who is ticked and then leaves the server is no longer in `chosen`: there is no row to take the tick from.
- `most` is what the instance allows (`livekit.max_voice_participants`). No instance tells its clients today; until then it is 10, the board's number, and an instance that allows fewer answers with `TooMany`. The desktop takes 25.

### For the design
- The titles take the tokens: 32/36, where `DMs` draws 30/32 and `States-G-1` 30/36.
- `G-1.1` draws the tab without a mark beside "0 conversations"; Android does the same.
- `T-C` and `T-G` have the sentence "Couldn’t reach the server. Try again." and beside it the button "Try again". So have both phones: the last two words are there twice.
- "2 picked", over the button when the search hides somebody who is ticked, is drawn on no board. Is it right, and should it stand there always?
- "That did not work ({code}). Try again." is the desktop's own sentence, without its "or reload the page". A code tells a person nothing: a wish for both.

## Part (c): Activity

### Shared data that changed
- Words: the desktop's `activity.dm`; our own `g4.loading_activity`. The cast has one more message, `rotaLooksRight`.
- Three screens that no board draws: `Activity:state=failed`, `Activity:state=kinds`, `Activity:state=gone`. The six ids have a reading order. In part (b) `DMs:state=notext` came with them.
- Words for these: the desktop's `mention.unknownUser`, `shell.attachment.gif`; our own `g1.a_file`, `g1.a_poll`, `g1.n_pictures`, `g4.replied_to_you`, `g4.mentioned_everyone`, `g4.wrote_to_you`, `g4.no_longer_see_that_channel`.

### Types
- `ActivityState(fresh: Loadable, earlier, older, connection?, callBar?, tabs)`. A row is unread because it is in `fresh`; there is no field for it. `older`: `None`, `Offered`, `Loading`.
- `ActivityRow`: `Entry(id, person?, place, time, what)`, `Gone(id, channel?)`. `ActivityPlace`: `Channel(name, server)`, `Direct`, `Group(name)`. `What`: `Mentioned(excerpt, how)`, `Wrote(excerpt)`, `MissedCall`, `Deleted`.
- `Addressed` (`how`): `ByName` "mentioned you:", `Reply` "replied to you:", `Everyone` "mentioned everyone:", `Unknown` "wrote to you:", which is true of all three.
- `Excerpt.Holds(what: Enclosed, count)` is new **in the shared model, for every place that shows a line of a message** (quotes, Home, Messages, Activity, search): a message without a text is named by what it holds: "a picture", "2 pictures", "GIF", "a file", "3 files", "a poll". `Enclosed`: `Picture`, `Gif`, `File`, `Poll`; pictures and other files together are files. `excerpt(opened, holds)` gives it where the text is empty or blank; what is hidden or blocked stays that. The words are made in one place, `Excerpt.words()`.
- Actions: `Open(id)`, `CallBack(id)`, `Dismiss(id)`, `ShowOlder`, `TryAgain`, `Tab`, `OnCall`.

### Rules
- "Nothing new" stands only where there is nothing at all: no new rows, no earlier ones and none to ask for. Else the earlier ones stand there without the label "New".
- A row is one stop: "unread", who, where, what, when. The "#" is drawn and not read. "Call back" is a stop of its own after the row.
- What is new has a dot and the word "unread"; a missed call is told by its words, and its colour only adds to that.
- **A deleted message:** the sentence in its place, and a tap still opens the conversation at that time.
- **A channel that the person can no longer see:** neither who wrote nor what. A tap does nothing; a swipe to the left takes the row away, and a reader has the action "Dismiss". If the server refuses, the view-model brings the row back in its place, and nothing else happens.
- The first line: the name at its own width, but no more than 0.6 of the line; the place has the rest and ends in "…"; the time stands at the right edge.
- While they load, the grey bars are one stop: "Loading activity…". A channel that is gone is one stop as well. On Android a name alone did not make them one.
- With the largest text the name, the place and the time stand under each other, and "Call back" under the row.
- The list stays still under a finger, as the conversations do. Its count for a reader is of the rows, without the two labels and "Show older".
- "Show older" is off while they are on their way.

### What the view-model owes this screen
- Rows of people who are blocked are in neither list.
- Whether a message is deleted or a channel is gone is known when the list is made, not at the tap. Nothing of what was said there is handed to the screen.
- **The excerpt is made by the engine from the whole message, never by the phone from a cut one.** Today the inbox gives the first 120 characters of the raw text: a hidden passage that ends after the cut is no longer known as hidden, and would be shown. Until the engine gives an excerpt with what is hidden in it, the view-model takes the whole message by its id, and `Excerpt.Hidden` where it cannot.
- The latest row stands first. A row is in one of the two lists, never in both: the lists take its id as their key.
- A row is seen once the channel, thread or conversation has been read, not when the tab is opened. A gone one cannot be read: it stays new, and in the number on the tab, until it is taken away.
- `person` has the last name that this phone knew, also of somebody who has left; null where it never knew one ("@unknown user"). `channel` of a gone row in the same way ("You can no longer see that channel.").
- In a group the row has the group's name in the place of "Direct message", and "Call back" calls the group.
- `Failed` only where this phone holds nothing. Else the rows stay, with the line on the connection. Where "Show older" fails, `older` is `Offered` again.

### What the engine gives today, and what it has to learn
| Row | Today | Open |
|---|---|---|
| A mention, a reply, a message to everyone | all three in one inbox, without saying which | which of them it is. Until then `Unknown` |
| An unread direct message | yes, from the conversations | |
| Pictures, GIFs, files, a poll without a text | an empty excerpt | what the message holds |
| A channel that can no longer be seen | the row is left out | the row with the channel's last name, and a way to take it away for good |
| A deleted message | the row is left out | the row with who, where and when |
| A missed call | nothing found that keeps them | all of it |
| Somebody who has left | an id | the last name known |

**The phone shows none of the open rows until the engine gives them.** The screens are ready for them.

### For the design
- The title takes the token 24/30; `Activity` draws that, `States-G-2` 22/28.
- The sentence at the top of an empty page has no full stop, as on the desktop; the board has one.

## Part (d): search

### Shared data that changed
- Words: the desktop's `search.loading`, `search.failed`, `settingsRedesign.search.results.other` ("3 results"), and two of our own: "This search text is too long. Use fewer words." and "The newest 50 messages are shown." Colour `tint-found`, sizes `found-row` 52 and `found-row-gap` 10. The cast has one more channel (`maps`) and one more message (`mapInLoot`).
- Five screens that no board draws: `States-G-3:state=searching`, `:state=failed`, `:state=gone`, `:state=conversation`, `:state=toolong`. All seven ids have a reading order, and with them the family `home` is complete: the generator's test holds it to one from now on.

### Types
- `SearchState(query, scopes, scope, channels, people, answer: SearchAnswer, since?)`. `SearchAnswer(query, scope, hits, stage)` with the stages `Searching`, `Ended`, `Failed`: **the hits and the stage together**, as the engine gives hits while it still searches and keeps them when it fails. From these follow `messages` (the answer, if it belongs to what stands there now), `asks`, `isTooLong`, `found`, `foundNothing`. `since` is the day of the oldest message on this phone, if it does not hold all of them.
- `SearchScope`: `Everywhere`, `Channel(id, name)`, `DirectMessages`, `ThisConversation(id)`. The screen draws the ones it is given: from a channel the second is chosen already, from a conversation it is "In this conversation".
- `FoundChannel(id, name, server, isVoice)`: a voice channel has no "#". `Hit(id, author: HitAuthor, place: HitPlace, time, excerpt?)`; no excerpt is a message that is gone. `HitAuthor`: `You`, `Named(name)`, `Unknown`. **`You` only where the engine says that it is this account**; without a name it is `Unknown`, "@unknown user". `HitPlace`: `Channel(name)`, `Direct`, `Group(name)`.
- Actions: `Cancel`, `Search(query)`, `Choose(scope)`, `OpenChannel`, `OpenPerson`, `OpenMessage`, `TryAgain`.
- `matches(text, query)`: what is marked. Each word of the query is the beginning of a word of the text, whatever its capitals and accents, as the engine finds it.

### Rules
- **Nothing that is typed leaves the phone**, and it is never printed.
- Channels and people are there at once. Messages follow as they are found, under "Searching your messages" with a spinner. "Nothing on this device matches" stands only once all three have answered. After a failure the banner stands over what was found by then.
- **An answer counts only for the text and the filter it was asked with** (spaces around the text aside). The state compares them itself: until the right answer is there, the page searches. An old answer that comes late does nothing.
- More than 128 bytes (UTF-8, trimmed) or more than eight words, **counted as the engine counts them**: the page says that the text is too long, and nothing of matches. The view-model asks nothing then. Signs without a letter or a digit are treated as nothing typed.
  - What a word is: the text in small letters; loose accents (U+0300-036F, 1AB0-1AFF, 1DC0-1DFF, 20D0-20FF, FE20-FE2F) are left out and end no word; a word is a run of characters that Unicode calls Alphabetic, which has the vowel signs of Hindi, Arabic and Thai, or that are numbers (Nd, Nl, No). Swift: `scalar.properties.isAlphabetic` and `numericType`/`generalCategory`, by scalars and not by `Character`. `clients/phone-core/cases/search-words.json` has the rule and the examples; the tests of both phones read it. The marks in a found text use the same words.
- With 50 messages, the most that an engine gives, "The newest 50 messages are shown." stands under them.
- **A reader hears "Searching your messages", and once how many were found ("3 results"), of all three groups together.** Nothing for each hit, and not again when a row goes later. It is said by one small element that is always there, over the list and before it in the order, whose words change: one that lies under the list, or comes and goes, is not surely heard. "Nothing on this device matches …" and "This search text is too long. …" are said by the same element, and stand on the page as well. **These go from the element after five seconds,** so that whoever goes through the page later meets them once. **All this is Android's way. The iPhone announces the same sentences at the same moments, with no element for it**: the list has the page as it is after those five seconds.
- **"Your messages could not be searched" is told wherever one is in the list,** by the same element, as its banner is the first row and can be far out of sight. The banner itself tells nothing. It is one of the sentences that go after five seconds.
- **What is found for another text, or with another filter, begins at the top of the list.** A space before or after the text asks for nothing else, and what still comes for the same text moves nothing.
- The pictures have the filter "Direct messages", as the board does. The app does not offer it yet (see the table).
- The line with the spinner comes and goes over the rows, but not while a finger is on them.
- Before something is typed there is only the sentence on what is searched.
- A message that is gone leads nowhere, and its row says so.
- What was found is marked by a ground. With high contrast it is also underlined. A reader hears the text without a word on the mark.
- The count for a reader is of the rows of all three groups, without their labels.
- Under a keyboard on its side the filters and the last sentence scroll with the rows. The field stays, and keeps the keyboard.

### What the view-model owes this screen
- Rows of people who are blocked are not among the messages.
- An excerpt is a piece around the match, cut after what is hidden was taken out of the whole message. The row has no limit of lines.
- Channels and people are found as on the desktop: by any part of the name, a channel also by its server's name. The filter is for the messages only.
- Each instance has a store of its own. "Everywhere" asks all of them; it has ended when the last one has, and it failed when one of them did.

### What the engine gives today, and what is open
| What the page shows | Today | Open |
|---|---|---|
| The hits while it searches, and after a failure | yes | |
| The newest 50 | yes, of one instance | more than that |
| "Direct messages" as a filter | no: everywhere, or one conversation | a search over all direct messages. **Until then this filter is not offered**: to sort the 50 newest afterwards would hide older matches |
| "This phone holds messages since …" | no | the day of the oldest message, and whether there are older ones. Until then `since` is null |
| A result that is gone, in its place | no: it leaves the list | nothing needed; the row is for a tap that comes too late |
| The text of a hit | the first 160 characters | a piece around the match, with what is hidden taken out before. Until then a match further on shows no mark |
| Only signs, or more than eight words | an error | nothing: the page does not ask |
| What a word is, and what is too long | the engine counts, and refuses with an error that does not say why | that it can be asked for the count, or refuses with a code of its own. Then the rule stands in one place, and the phones drop theirs |

### In the gallery
- `ConnectedHome`: Home, Messages and Activity by the tabs, search and whom to write to from there, and back. **A page is where it was scrolled to when another tab, the search or whom to write to was over it. "Cancel", and the way back, end a search: the next one is empty.** This is a rule for the app too. **The way back from a message, channel or person that was opened from the results leads to the same results**, with the text, the filter and the place on the page: that is no end of the search. Both ways in end there. "You" has no screen yet and does nothing.
