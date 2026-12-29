# What the iPhone builds for task 8 (Home, Messages, Activity and search), after Android's

Read `2026-12-25-phone-screens-iphone-after-task-6.md` and the file for task 7 first: all of their rules hold here. This file grows with the parts of the task. Nothing here was run on a Mac.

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
- Nobody in a voice channel is not counted in the header: "2 online".
- A long list draws only the rows in sight, and still tells a reader how many there are and which row this is (`collectionInfo` and `collectionItemInfo` on Android).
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
