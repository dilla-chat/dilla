# What the iPhone builds for task 10 (people, reporting, blocking and safety numbers), after Android's

Read the files for tasks 6 to 9 first: all of their rules hold here. This file grows with the parts of the task: (a) members, a profile, one's own status and a DM's info; (b) reporting and blocking; (c) safety numbers. Nothing here was run on a Mac.

## (a) Members, a profile, one's own status, a DM's info

`H-1.1`, `H-1.2`, `H-1.3`, `G-2.1`. Where the plan's types and the boards differ, the boards win; the differences are named below.

### Types (`chat.dilla.people`)
- `MembersState(channel, server, groups: Loadable<[MemberGroup]>, sheet?)`. `MemberGroup(title, members)`, `title` one of `role(name)`, `online`, `offline`, `bots`. `Member(person, isOwner, isYou)`. A group is drawn with its count, "Officers · 1", the count being that of `members`: **the view-model gives each group whole.** An empty group is not drawn.
- `PeopleSheet.profile(ProfileState)`: the profile lies over the page where a person was tapped. A tap and a long press on a member both open it.
- **`Presence` has `unknown`** (the engine's `Presence::Unknown`, as for somebody with whom one shares no server): no dot, no word, and the line says only the handle. Where somebody has left a DM, the header has it too.
- **`Trust?` without a default:** null where `TrustState::contact` gives nothing. The safety number's row then has no second line. A state is never assumed.
- `ProfileState(person, server, trust?, isOwner, roles, moreRoles, bio?, relation, muted?)`. `muted` is of the DM with that person: **null where there is no DM, and then Mute is not offered**; nobody makes a DM only to mute it. `Role(name, color)`: `color` is red, green and blue in one number as the instance keeps it, 0 for none (then the quiet colour of a decoration). At most three roles are given; `moreRoles` is drawn as "+7".
- `Relation`: `you`, `other`, `blocked`, `left`, `bot`. **What a profile offers follows from it**, in this order (`offers`):
  - `other`: Message, Call, Mute (only with a DM), Safety number, Report a message…, Block.
  - `blocked`: the same, with Unblock in the place of Block.
  - `bot`: Message, Safety number, Report a message…, Block. **No Call and no Mute:** a bot answers no call, and the desktop offers none.
  - `left`: only Block, and "no longer in {server}" in the place of the status.
  - `you`: **nothing.** T-H takes away Message, Call, Report and Block; Mute goes as muting oneself means nothing, and the safety number as the engine has none of oneself (the desktop never offers it either). On the design list.
- `StatusState(chosen, failed)`; `StatusChoice`: `online`, `idle`, `doNotDisturb`, `invisible`. The plan had a status text here; the board has none, so it is not built. **That is open:** others see a status text (the engine's `status_msg`), and nowhere on the phone can one write one's own. On the design list.
- `DmInfoState(id, person, trust?, status?, muted, notify?, history, blocked)`. The plan had no `notify` and no `status`; the board has both. `notify` null is "default". `HistorySharing`: `off`, `onForYou(waitingFor)`, `onForEveryone`.

### Where somebody stands whose status nobody knows
At the end of the list, under no heading, without a mark or a word, and not counted as offline: `MemberGroup(unknown, members)`, given last. It has no title row, as the desktop does it.

### What it looks like
- The members page: the header "Members" with "# general · Midgard Crew"; the rows of task 6 (`MemberRow`): a crown for the owner, "you", and a bot with its mark and without a status.
- The profile: a band in the colour of the person's avatar ground, 56 high and from edge to edge of the sheet; the avatar, 64 with a 4 ring in the sheet's colour, 32 over the band. Name, status and handle, the bio (left out where there is none), the roles as chips with a dot, and the three buttons, 56 high and equally wide, Message filled. Then the rows: Safety number with what is known, Report a message… with "You choose one of Björn’s messages.", and Block in red. Muted, Mute reads Unmute.
- One's own status: a small sheet with four choices; do not disturb and invisible say what they do. Where the last choice was not kept, "Could not change your status. Try again." stands above them in red, and the old choice stays ticked.
- A DM's info: avatar with its status dot, name, "@mira · online · “feeding the troll”"; Call, Mute, Notify; the history switch with "On for you. Not yet for Mira." before the sentence that history is shared only if everyone turns it on; the safety number; Block; and at the end "To report something, press and hold the message."

### What a reader has
- A group's title is a heading. A member is one stop with "Member actions".
- The profile's name is the sheet's title, with Close. The status line, the bio, each role, each button and each row are stops of their own.
- In the status sheet each choice is a radio button with what it does.

### What the view-model owes these screens
- Groups by the roles the instance shows apart, then online, offline and bots, each with whom it holds, without anybody twice.
- The profile of the person tapped, with `relation` as it is now: a block or an unblock changes it while the sheet is open.
- "Report a message…" closes the sheet, and the conversation shows that person's messages to choose one of (T-H). No board draws that, so it is not built here; it is on the design list.
- A status choice is shown as chosen at once; a refusal gives `failed` with the choice that holds.
- **Do not disturb is a rule for the phone's push service too:** no notification reaches this phone and no call rings, as the sheet promises. The engine hides them on the desktop (`features/notify.rs`, also at an unknown presence); on a phone the service that shows pushes has to keep the same rule.

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Members, their names, kind, status text and bio | `state/members.rs` `Member { user_id, username, display, kind, role_ids, status_msg, bio }`, in pages of `MEMBERS_PAGE` | |
| Online, idle, do not disturb, offline, not known | `Presence` by user, with `Unknown` | |
| Groups by role | `state/roles.rs` `RoleSummary { name, color, position, hoist }`: a role with `hoist` is a group | |
| The owner | `state/channels.rs` `owner` of the community | |
| One's own status, and that it was not kept | `Profile::set_presence_choice(PresenceChoice)`: shown once the instance took it, a refusal leaves the held choice | |
| Block, Unblock | `features/blocks.rs` `Blocks::block`, `unblock` | |
| Mute in a profile | a person's mute is not given; the DM's is (`set_channel_muted` on the DM's channel) | Mute mutes the DM with that person, and is not offered without one |
| Notify of a DM | the notify preferences of `features/notify.rs`, by channel | |
| The history switch, and who has not turned it on | `Dms::set_history_opt_in(channel, on)`; `state/dms.rs` `DmState::opt_ins` by channel | |
| What is known of a safety number | `state/trust.rs` `TrustSummary { first_seen, verified, changed_umk, … }` by user, `TrustState::contact`, which can give nothing | `trust` null |
| That a person has left the server | not said by the member list | `relation` is never `left` |

## (b) Reporting and blocking

`ChannelReport:*` (12 states), `H-2.1` to `H-2.3`, `H-3.1` to `H-3.3`, `H-4.1`, `H-4.2`, `ReportLate`. The `H-` boards draw states of `ChannelReport`; both ids show the same.

### Types
- `ConversationSheet.report(ReportState)`: the sheet lies over the conversation where the message was held, or the viewer's Report opened it. **It stays when its message goes, and says that it was deleted at the removal, not after Send:** where the pressed message's row reads deleted, the page draws that step by itself, and none of the words stay, for the eye or for a reader. It is never drawn for one's own message: nobody reports their own.
- **What it shows of the message is the row as it is now,** with its newest words after an edit; where the conversation has not loaded it, the copy from the press. What is sent is the message, by its id.
- `ReportState(id, author, message?, channel, server, instance, alsoBlock, step)`. `id` is the pressed message's. `author(id, name, isBlocked)` is for Block; `isBlocked` from `blocks::is_blocked`, so that Block is never offered for somebody blocked already, also where the page finds the deletion by itself. **`message`, the copy from the press, only while asking and sending; after that null,** so that nothing of the words is kept once the report is answered. `alsoBlock` is never ticked by the page.
- `ReportStep`: `asking`, `sending`, `sent(blocked)`, `deleted(blocked)`, `refused(code)`, `offline`, `tooLate(blocked)`. `blocked`: the author is blocked now; then Block is not offered again.
- A message of a picture alone says what it holds in the card ("a picture").
- `ReportAction`: `alsoBlock(on)`, `send(id, alsoBlock)` with the pressed message's id, `tryAgain`, `block(person)`, `close`.
- `MessageMark.reported`: "You reported this message", after the time, as "Blocked message" is.
- `ConversationState.justBlocked(person, name)`: "Tor is blocked." with Unblock, in the place for news above the messages, after an update and a message one was led to, before "away for 90 days". **It goes by itself after the time the phone asks for** a text with a button (Android `calculateRecommendedTimeoutMillis`, from `toastStay`, 6 s), as a toast with a button does: the page sends `closeBlocked`. `unblock(person)`.

### What it looks like
- Asking: "Report this message"; "What is sent" with the message as a card (avatar, name, "20:02 · #general", its words), and that nothing else is sent; "Who reads it": the people who run the instance, not the server's moderators, and that the author is not told; the switch "Also block Tor", off; the main button "Send report", or "Send report and block Tor" while the switch is on; Cancel.
- Sending: in the button's place a box with a spinner and "Sending…", told once. Nothing can be sent twice: two quick taps are one, and while it is on its way there is no button.
- Sent: "Report sent", that the people of the instance can now read it and that there is no answer in the app; with a block, "**Tor is blocked.** In a voice channel you still hear Tor until you mute Tor for yourself."; Done.
- Deleted: "This message was deleted", "Block Tor" (outlined, only if not blocked), Close.
- Refused: "The report was not accepted" with the instance and the code, Try again, which goes back to the question. Offline: "Not sent: no connection", that nothing is kept, Try again.
- Too late (in a DM, `ReportLate`): "This message can no longer be reported", why, "You can still block Tor." with Block Tor, Close, and below a line: blocked people can't ring you, their messages don't count as unread, they are not told. **The board's sentence about the iPhone and "New message" is the iPhone's only.**
- A blocked person's message folds to "Blocked message — show" (task 9).

### What a reader has
- Each sheet's title is its name, with Close. The text of a result is a live region, so the step it came to is told.

### What the view-model owes this screen
- The message the person pressed, by its id, whatever came or went in the list meanwhile; the report of it, or the step with the reason. An edit while it asks changes nothing of that: the sheet shows the newest words, and what is sent is the message by its id.
- After the asking and sending steps, `message` null: only `id` and `author` stay.
- `tooLate` where the host no longer holds the message: common in a DM, where it is kept until every device has it, 30 days at most.
- After Block from the sheet: the sheet closes, the author's messages fold, and `justBlocked` is set. After Unblock: as before, and `justBlocked` goes.
- A refusal's code only from the phones' list of codes.
- A report in a DM while the host still holds the message: the place-specific sentences ("nothing else from #general", "Not the moderators of …") have no words for a DM. No board draws it; it is on the design list, and until then a DM gives `tooLate` or nothing.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| Sending a report of one message, and what became of it | not given yet | the sheet can be opened and shows its states from fixtures; Send does nothing that leaves the phone |
| That the host no longer holds a message | not given yet | no `tooLate` |
| Block, and that somebody is blocked | `Blocks::block`, `blocks::is_blocked` | |
| Unblock | `Blocks::unblock` | |
| "You reported this message" | not given yet | never shown |

## (c) Safety numbers

`44-4.1` to `44-4.3`, `44-5.1`, `44-5.2`. **A warning is a thing to check, never an accusation** (T-44): the texts are the boards', and no other word is added to them.

### Types
- `CompareState(person, key, blocks, ticked?)`: `blocks` are twelve groups of five digits made of `key`. **A tick belongs to its key:** `ticked` is the key the person ticked for, so a new key, while the page is open, is not ticked. **Mark as verified only with twelve blocks, ticked for that key** (`canVerify`); where the engine gives no blocks (a number that is not 60 digits), nothing can be ticked. `CompareAction`: `back`, `copy(text)`, `tick(key?)`, `verify(key)`.
- `TrustStop.leafFailed`: a device in the conversation failed the identity check for another reason, or one the app does not know. The field says "A device in this conversation failed the identity check. Sending is paused here until it’s removed." (the desktop's `privacy.leafFailed`); there is no banner and nothing to press, and it is never called a change.
- The stops of a conversation are task 9's `FieldClosed.paused(TrustStop)`; the page draws their banner from it. `OwnTrust`: `unknownDevice`, `otherIdentity`, in `HomeState.ownTrust` and `DmsState.ownTrust`, with `HomeAction.openDevices` and `DmsAction.openDevices`. `ConversationAction.compare`.

### What it looks like
- Compare, a pushed page: "Safety number" with "Mira · @mira"; that Mira sees the same twelve blocks and how to compare them; the blocks in a card, **four in a row at every size of the text**, in the key's letters, and from a text factor of 1.5 in the interface's, a little smaller, so that four stay in a row; "Copy number" (outlined); at the end the tick box "Yes, all 12 blocks match" and "Mark as verified", **off until ticked**. By eye in the first version: no code to scan (7.3), and the board's note about it is not drawn.
- In a DM whose person's number changed: the warning "Mira’s safety number changed. Compare before sending." with "This is rare. …" and Compare, above the messages (first after an update, before every other news); the field says sending is paused and reading still works.
- Nothing to compare yet: the warning without a button; the field says there is nothing to do yet.
- About one's own account: one of two warnings on Home and on Messages, with "Open devices". On Home it comes after an error and before the news that a server or a channel is gone.

### What a reader has
- Each block is a stop of its own, in the order of reading. The tick box is a checkbox; Mark as verified is a button that says it is off.

### What the view-model owes this screen
- `blocks` for exactly the key that is compared, with that `key`; a new key gives a new state, not ticked. `verify(key)` calls `Trust::verify(user, umk)` with that key, never the newest one. After it the field returns, with what was typed still there (task 9's draft).
- Copy puts exactly the twelve blocks as drawn on the clipboard, in their order with one space between them, and nothing else (`copy(text)` carries it). It is no secret, and not marked as one.
- The stops lift by themselves when the engine says so: a device removed, a list that comes.
- **Owed with the view-model:** nothing is sent before the gate has first answered, and nothing while the engine could not read its trust state; a test holds both, as for (h) and (i).

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| The twelve blocks | `Trust::safety_number(user, umk)`, `state/trust.rs` `safety_groups` | |
| Mark as verified | `Trust::verify(user, umk)` | |
| Whether a conversation may send | `TrustState::gate(channel, audience)`: closed for every conversation with a changed member until the core has first answered (`loaded`); after that `send_blocks`. **The view-model takes the gate, never `send_blocks` alone** | **The view-model's own rule:** also closed while the engine could not read its trust state (`TrustState::failed`), which the gate does not check |
| A person's number changed, with something to compare | `TrustSummary::is_changed`, `comparison_key`; `SendBlock { code, own }` | |
| Any other failed check | the other codes of `TrustBlock`, and any unknown one | `leafFailed` |
| Nothing to compare yet | `TrustSummary::unlisted` | |
| One's own account | `TrustState::own`: `OwnTrust::Unlisted`, `Changed` | |
| Scanning a code | not in the first version (7.3) | by eye |

