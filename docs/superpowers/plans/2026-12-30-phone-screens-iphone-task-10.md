# What the iPhone builds for task 10 (people, reporting, blocking and safety numbers), after Android's

Read the files for tasks 6 to 9 first: all of their rules hold here. This file grows with the parts of the task: (a) members, a profile, one's own status and a DM's info; (b) reporting and blocking; (c) safety numbers. Nothing here was run on a Mac.

## (a) Members, a profile, one's own status, a DM's info

`H-1.1`, `H-1.2`, `H-1.3`, `G-2.1`. Where the plan's types and the boards differ, the boards win; the differences are named below.

### Types (`chat.dilla.people`)
- `MembersState(channel, server, groups: Loadable<[MemberGroup]>, sheet?)`. `MemberGroup(title, members)`, `title` one of `role(name)`, `online`, `offline`, `bots`. `Member(person, isOwner, isYou)`. A group is drawn with its count, "Officers · 1", the count being that of `members`: **the view-model gives each group whole.** An empty group is not drawn.
- `PeopleSheet.profile(ProfileState)`: the profile lies over the page where a person was tapped. A tap and a long press on a member both open it.
- `ProfileState(person, server, isOwner, roles, moreRoles, bio?, relation, trust, muted)`. `Role(name, color)`: `color` is red, green and blue in one number as the instance keeps it, 0 for none (then the quiet colour of a decoration). At most three roles are given; `moreRoles` is drawn as "+7".
- `Relation`: `you`, `other`, `blocked`, `left`, `bot`. **What a profile offers follows from it**, in this order (`offers`):
  - `other` and `bot`: Message, Call, Mute, Safety number, Report a message…, Block.
  - `blocked`: the same, with Unblock in the place of Block.
  - `left`: only Block, and "no longer in {server}" in the place of the status.
  - `you`: only Safety number. T-H takes away Message, Call, Report and Block; **Mute goes too**, as muting oneself means nothing. On the design list.
- `StatusState(chosen, failed)`; `StatusChoice`: `online`, `idle`, `doNotDisturb`, `invisible`. The plan had a status text here; the board has none, so it is not built.
- `DmInfoState(id, person, status?, muted, notify?, history, trust, blocked)`. The plan had no `notify` and no `status`; the board has both. `notify` null is "default". `HistorySharing`: `off`, `onForYou(waitingFor)`, `onForEveryone`.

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

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Members, their names, kind, status text and bio | `state/members.rs` `Member { user_id, username, display, kind, role_ids, status_msg, bio }`, in pages of `MEMBERS_PAGE` | |
| Online, idle, do not disturb, offline | `Presence` by user | |
| Groups by role | `state/roles.rs` `RoleSummary { name, color, position, hoist }`: a role with `hoist` is a group | |
| The owner | `state/channels.rs` `owner` of the community | |
| One's own status, and that it was not kept | `Profile::set_presence_choice(PresenceChoice)`: shown once the instance took it, a refusal leaves the held choice | |
| Block, Unblock | `features/blocks.rs` `Blocks::block`, `unblock` | |
| Mute in a profile | a person's mute is not given; the DM's is (`set_channel_muted` on the DM's channel) | Mute mutes the DM with that person |
| Notify of a DM | the notify preferences of `features/notify.rs`, by channel | |
| The history switch, and who has not turned it on | `Dms::set_history_opt_in(channel, on)`; `state/dms.rs` `DmState::opt_ins` by channel | |
| What is known of a safety number | `state/trust.rs` `TrustSummary { first_seen, verified, changed_umk, … }` by user, `TrustState::contact` | |
| That a person has left the server | not said by the member list | `relation` is never `left` |
