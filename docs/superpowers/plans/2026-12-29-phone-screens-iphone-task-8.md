# What the iPhone builds for task 8 (Home, Messages, Activity and search), after Android's

Read `2026-12-25-phone-screens-iphone-after-task-6.md` and the file for task 7 first: all of their rules hold here. This file grows with the parts of the task. Nothing here was run on a Mac.

## Part (a): the list of servers, the sheets of Home, leaving

### Shared data that changed
- Words, only added: `admin.leave.error.other`, `signalSettings.menu.muteServer`, `settingsRedesign.danger.leave` ("Leave {server}"), `settingsRedesign.danger.leaveHint`; our own `c2.all_messages`, `c2.mentions_only`, `c2.nothing` (the value of the row "Notify"), `c2.you_own_server`, `c2.hand_it_to_another_member` (the board parts the desktop's one text into a title and a text).
- The cast has the category "Officers". Five sizes: `dropdown-instance`, `dropdown-line-gap`, `dropdown-add`, `dropdown-overlap`, `unreachable-tile-opacity`.
- `K-1-navigation:part=servers`: the line under the server's name is no stop while the list is open, and a row says who is there before what is unread: "Bridge Watch · 1 online · 3 in voice · 5 new". Both as the list has it for `Servers`.
- The ten ids of this part have a reading order, and all screens of the family have the contrast look.

### Types
- `HomeState` has three more: `removedFrom` (a name, until the person closes the notice), `servers: ServersState?` (the list, while it is open) and `sheet: HomeSheet?` (over everything, also over that list).
- `ServerHead.writesAs`: the handle, for five seconds after a server of another instance was opened. The view-model takes it away. It stands in the place of the line under the name: "as @ada_bw".
- `ServersState(groups)`, `InstanceGroup(instance: Host, handle, servers, lastSeen)`. The plan had `reachable` and `lastSeen`; one says both: `lastSeen` is null while the instance answers.
- `ServerRow.muted`.
- `HomeSheet`: `Channel(id, name, server, isUnread, muted, notify)`, `Server(id, name, isUnread, muted)`, `Notify(id, state)`, `Leave(id, state)`, `RemoveInstance(instance)`.
- `NotifyChoiceState`: `Channel(name, server, choice, serverChoice)`, where no `choice` means "as the server", and `Server(name, choice)`. The plan's one type could not say "default", which the board has as its first row.
- `LeaveState`: `Asked`, `Leaving`, `Failed(code)`, `Owner`.
- Actions: `CloseServers`, `OpenServer`, `ServerActions`, `AddInstance`, `CloseRemoved`, `CloseSheet`, `Mute(id, on)`, `AskNotify`, `Notify(id, choice)`, `OpenPins`, `CopyLink`, `AskLeave`, `Leave`, `RemoveInstance`; `MarkRead` is also for a whole server.

### Rules
- With one instance neither its name nor the handle is shown. Of several, neither is ever cut: where they do not fit beside each other the handle goes below.
- While the list is open, nothing below it is read or pressed, there is no Search, and the header has no mark: the list says which server the mentions are in. A tap beside it, the header and the way back close it.
- An instance that does not answer: the sentence under its name, its tiles at half their strength, "direct messages stay readable" in the place of who is there. The others are as ever.
- A sheet of a channel or a server offers "Mark as read" only while something is unread, and "Unmute" in the place of "Mute".
- While the phone leaves a server, both buttons are off and the sheet stays: what was asked for cannot be taken back. A failure is told in the same sheet, over the button.
- Nobody in a voice channel is not counted in the header: "2 online".
- A long list draws only the rows in sight, and still tells a reader how many there are and which row this is (`collectionInfo` and `collectionItemInfo` on Android).
- "slow" is a small tag behind the name of a channel; "muted" stands at the right.

### For the design
- `C-5.1` leaves out "Join a server", "Add an instance" and the sentence below them, and draws the header as if the list were closed. Android has both as on `Servers`.
- `Servers` and `K-1-navigation` draw the same rows in two ways (the ring around the open tile, the colour of the names, the padding). Android follows `K-1-navigation`.
- No board says where "Remove this instance?" is opened from. Nothing on Home opens it yet.
- A voice channel's sheet comes with the voice screens.
