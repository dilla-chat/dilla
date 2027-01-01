# Getting started with dilla

This page is for a person who has been sent an invite to a dilla instance, and for the first person on a new
one. It describes the desktop app with the Signal design: starting a server, inviting people and adding
channels, roles, slow mode, announcement channels and threads, signing up, the second factor every account has, using the account on a second device, devices, channels,
direct messages, badges and notifications, saying more (edits, deletes, reactions, replies, pins, mentions,
images and files), contacts and safety numbers, search, settings, and what the
client cannot do yet. Every quoted line is the text the screen shows;
`{instance}` stands for the instance's address, `{username}` for yours and `{server}` for a server's name.

If you were sent an invite, go to [1. Open the invite](#1-open-the-invite). If you are the first person on a new
instance, start with [Start a server](#start-a-server).

If you run the instance yourself, start with the [operator guide](../deploy/README.md). For voice channels, calls
in direct messages, camera and screen share, push to talk, sounds, and audio and video files, read
[Voice, calls and media files](voice.md) next.

## Start a server

This section is for the first person on a new instance. Whoever installed it got a bootstrap invite link from
`dillad init` (or from the install script), shown once. It looks like `https://chat.example.org/i/<code>`, is valid
for 24 hours and can be used once. It is an invite to the instance, not to a server.

1. Open Dilla, connect to the instance and paste the bootstrap link into the first step of the sign-up: the same six
   steps as [an invited person](#2-sign-up-six-steps).
2. **Open dilla** opens the app, which has no server in it yet:

   ![The app on a new instance: the main pane says "You are not in a server yet" with the buttons Start a server
   and Join a server, the sidebar is Direct messages with "no direct messages yet", and the rail has the messages
   tile, the @ tile and the + tile](screenshots/create-empty.png)

   "You are not in a server yet" "Start a server and invite your friends, or join one with an invite someone sent
   you." The sidebar stands on **direct messages**: it says "no direct messages yet" and offers **message someone**.
   Pressing that opens a picker which says "There is no one to message yet: direct messages are with people you share
   a server with. Start a server and invite someone, or join one."
3. Press **Start a server**, or the **+** tile ("add a server") in the server rail and then **new server**. With the
   keyboard, Tab to the rail, which is one stop, then press the Down arrow (or End) until **add a server** has focus,
   and press Enter. The dialog
   "Start a server" says "You own it: you add its channels and invite people. It starts with a text channel and a
   voice channel, both called general."

   ![The dialog "Start a server": "You own it: you add its channels and invite people. It starts with a text channel
   and a voice channel, both called general.", the Server name field, "Up to 255 characters (fewer for some
   letters)." and the buttons Close and Create](screenshots/create-server.png)

4. Type a name under "Server name" ("Up to 255 characters (fewer for some letters).") and press **Create** or Enter. While it works the button
   says "Creating…"; a second press sends nothing more.
5. The dialog closes, the server is selected and `#general` opens with the cursor in its message field. The server
   also has a voice channel called general. You are its owner.

The server rail is now: the messages tile for your direct messages at the top, the **@** tile for your mentions, a
line, your servers, and one dashed **+** tile ("add a server") under them. The **+** opens one window, "add a server",
with two choices: **join a server**, for an invite someone sent you, and **new server**. Beside the server's name sits
the **⌄** server menu (settings, mute, notifications), and the owner has a **+** ("new channel") at the top of the
channel list. Invite links are made in server settings, under **invites** ([Invite people](#invite-people)).

![The dialog "add a server", opened from the dashed + tile in the rail, with join a server, new server and Close, over
Midgard Crew's #general](screenshots/create-rail-menu.png)

If the server is not created, the name field says why:

| The dialog shows | What to do |
|---|---|
| "Give the server a name." | Type a name; spaces alone are not a name |
| "That name is too long. A server name is up to 255 characters (fewer for some letters)." | Shorten it. The limit is counted in bytes: letters such as å or ü take two each, and an emoji four or more |
| "A name cannot hold control characters such as tabs or line breaks." | Take them out |
| "That name was refused. Try another." | The instance refused it; choose another |
| "Could not start the server ({code}). Try again." | Press **Create** again. After E_NETWORK the server may have been made anyway: the dialog reads your server list again, and if the server is there it carries on with it. **Create** with the same name reads the list again before it makes anything, so it never makes a second server |
| "{server} is ready, but #general was not added ({code}). Try again, or close this and add it from the channel list." | The server exists. **Try again** adds only what is missing; the same message names the voice channel general, or both channels, when those are missing. Closing the dialog keeps the server as it is. If you closed the dialog while the channels were still being added and one of them failed, the next time you open "Start a server" it shows this message once, with **Try again** |

## Invite people

Anyone whose roles allow it can make an invite link to a server; by default that is every member. Open the **⌄** server menu beside the server's name and choose **Server settings**
(or press the settings button in the top bar). It opens on the first section you may use, so a member who may only invite lands
on **invites** ("Anyone with a link can join {server}."). Choose "Expires after" (1 hour, 1 day, 7 days or never) and
"Uses" (1, 10 or ∞; 7 days and 10 to start with) and press **Make invite link**. **never** and **∞** are offered only
to people who may manage the server: a link that never runs out is a standing way in. The link shows once, with
**Copy** and "It can be used 10 times and expires in 7 days. The link is shown only once."; **Copy** puts it on your
clipboard and files it under "Active links", where each link shows its uses and expiry and has **Revoke**.

![Server settings → Invites: "Anyone with a link can join Midgard Crew.", Expires after (7 days) and Uses (10), Make invite link, and under "Active links" one link with "2 of 64 uses", "expires in 1 hour" and Revoke](screenshots/server-settings-invites.png)

The **/invite** command, typed in the message field, makes a quick link (7 days, 10 uses) in a dialog:

- The dialog says "It can be used 10 times and expires in 7 days. Anyone who has it can join {server}." Send the link
  only to the people you want in the server. It cannot be shown again: make a new one to share.
- **Copy link** puts it on your clipboard, and the dialog says "Invite link copied."
- Each person who joins with the link uses it once, whether they sign up through it or already have an account. So
  a link of 10 uses brings in up to ten people. Every **/invite** makes a new link.
- "You cannot invite people to this server." or "Could not make an invite link ({code})." means no link was made;
  **Try again** asks again.

Your friend opens the link and sees the instance's invite page ([1. Open the invite](#1-open-the-invite)), signs
up in six steps, and lands in your server with its channels. They can message you from **direct messages**.

**Your friends may not see what you wrote before they joined.** Their app was not a member when those messages were
sent, so it cannot read them by itself. A member's device sends them the recent past when it is online ([History for
new members](#history-for-new-members)). Until then their `#general` is empty and says "nothing here yet. Messages
sent before this device joined are not shown." Everything sent after that reaches them.

## Add a channel

The owner, and anyone whose roles let them manage channels, sees a **+** ("new channel") at the top of the channel
list while the server has no categories. Once it has categories, each category has its own **+** ("new channel in
{name}"), which shows when you point at the category or tab to it, and the new channel starts in that category. The
**+** is never on the direct messages list, and a person who may not manage channels has none. Press it.

![The dialog "New channel in Midgard Crew": text selected beside voice and announcement, the Channel name field,
and under it the chips "Owner and admins · always" and "crew · 1" with "Add role or person" and the line "Only the
roles and people you add can see it"; Close and Create](screenshots/create-channel-private.png)

1. Under "Kind", choose **text**, **voice** or **announcement** ([Announcement channels](#announcement-channels)). The
   arrow keys move between them. Under the name, the chips say who can access the channel: it starts open to
   **Everyone**, and taking that chip away makes it private, kept to the owner, administrators and whoever you add
   ([Private channels](#private-channels)).
2. Type a name under "Channel name". The line under the field shows how it will look: "Shown as #{name}. Up to 100
   characters (fewer for some letters)." for a text channel. A text or announcement channel's name is a slug, made as you type: lower-case letters (any alphabet),
   numbers, `-` and `_`, with spaces turned into `-`. "Fika på Fredag" becomes `#fika-på-fredag`, and "Jimbo's Guns"
   becomes `#jimbos-guns`. A voice channel or a category keeps the name as you typed it. A channel made before keeps its
   name until someone renames it.
3. Press **Create** or Enter ("Creating…"). A new text channel opens with the cursor in its message field and says
   "nothing here yet."; a new voice channel is listed among the others, in the server's order.

The dialog does not add a second channel of the same kind and name. If the name is taken, it says "There
is already a text channel called #{name}. Try another." (or "There is already a voice channel called {name}. Try
another.") and nothing is created.

The others in the server see a new channel within about a second, in any dilla app they have open; a renamed
server's new name shows the same way. The dialog says "Give the channel a name.", "That name is too long. A channel name is up
to 100 characters (fewer for some letters).", "A name cannot hold control characters such as tabs or line breaks.", "You cannot add channels to
this server.", "That name was refused. Try another." or "Could not add the channel ({code}). Try again." when the
channel was not added.

## Run your server

Once a server has people in it, you run it from **server settings** and from the member list. Both are for people
whose roles allow it; the owner can do everything here.

### Server settings

Open the **⌄** server menu beside the server's name and choose **Server settings**, or press the settings button
in the top bar and switch the list at the top from **You** to **Server**. Server settings is the full-screen
settings workspace, the same one as your own settings, with the server's sections in its list, under these groups:

- **Server**: Overview, Channels, and Emoji & GIFs.
- **People**: Members, Roles, Self-service roles and Invites.
- **Bot**: Bot, Music and New members.
- **Moderation**: Bans and Moderation log.
- Last, after a line: **Ownership** for the owner (hand over or delete the server), or **Leave server** for everyone else.

A section shows only to someone whose roles allow it, and a group with nothing in it is left out. It opens on the first
section you may see. Leaving a server lives here, not in the sidebar. The search field above the list finds a setting by
name ([Search in Settings](#search-in-settings)). Escape closes the workspace and focus goes back to where you came from.

**Overview** renames the server. Type under "Server name" ("Up to 255 characters (fewer for some letters). Everyone in
the server, and the host, can read it.") and press **Save**: "Saving…", then "Saved." The field says why when it did
not work: "Give the server a name.", "That name is too long. A server name is up to 255 characters (fewer for some
letters).", "That name was refused. Try another.", "You cannot rename this server." or "Could not save ({code}). Try
again."

Above the name, **Overview** has a **Server icon** row, for people who may manage the server. **Change** opens the same
crop dialog ("Crop the server icon"), and **Remove** clears the icon. Everyone in the server sees the icon on the server
rail and in the server header. The same file rules as for a profile picture apply ([Profile](#profile)). Without the
permission the row is not there.

![Server settings → Overview: the Server icon row with Change](screenshots/server-settings-overview-icon.png)

![The server rail with server icons](screenshots/shell-rail-icons.png)

Under the name, **Overview** holds the **Inactive timeout** ("Idle computers in voice move to AFK after"): how long someone
can sit idle in a voice channel on a computer before the server disconnects them and lists them as away in the server's AFK
channel. Choose 1 min, 5 min (the default), 15 min, 30 min or 1 hour. The name, the icon and the timeout wait for **Save**
in the bar that opens over the section. **Leave server** is not here any more: it has its own item at the end of the list
("You can rejoin with a new invite"), and it asks first. An owner sees **Ownership** there instead, to hand the server
over or delete it.
There is no AFK channel to pick: every server has one called "AFK" ([Voice, calls and media
files](voice.md#afk-channels)).

![Server settings → Overview: the Server icon row, the server name Midgard Crew, and the Inactive timeout at 5 min](screenshots/gpui-server-settings.png)

The field says why when saving did not work: "Someone else changed the server at the same time. Check the name and save
again." means you should look at the name that is there now and save again.

**Channels** lists the channels under their categories ("no category" holds the rest). Each row has **edit**, **move
up**, **move down** and **delete** as buttons you can see. A move applies at once, and the screen announces "{name} moved."

- **new category** asks for a "Category name" ("Up to 100 characters (fewer for some letters). A category groups channels in the list; it holds no
  messages.") and **Create**.
- **edit** opens "Edit #{name}" (or "Edit {name}" for a voice channel, "Edit category {name}" for a category). You
  can change the "Channel name" ("Up to 100 characters (fewer for some letters)."; a text channel's name becomes a slug as you type, as in [Add a channel](#add-a-channel)), the "Topic" of a text channel ("Shown under the channel name.
  Up to 1024 characters (fewer for some letters). The host can read it.") and its "Category". A category has only a name. The channel's row menu in the channel list has the same
  **edit channel** for whoever may manage channels; it opens this dialog for that channel.
- The **AFK** channel is in the list too. It has **edit** (its name and category only, with "This is the server’s AFK
  channel. Nobody is connected here; people who are away are listed."), and no **delete** and no move up or down: it can be renamed and moved to another
  category, but it always stays last in its list.
- **delete** asks "Delete #{name}?". A text channel "is removed for everyone, with its messages and files. Copies
  someone already saved stay with them. This cannot be undone." A voice channel is removed too and a call in it
  ends. Deleting a category keeps its channels, without a category. Focus starts on **Cancel**.

**Emoji & GIFs** (for people who may manage the server) holds the server's own emoji under **Custom emoji**: "{n} of 250", and "This server has no
custom emoji yet." when it has none. "Members use these in messages and reactions in this server only. A PNG, JPEG, WebP or GIF
image up to 2 MB." **Add emoji** opens a dialog: choose an image, type a **Name** ("Members type it between colons"; 2
to 32 letters, digits or underscores, and not one the server already has), see the **Preview at 20, 28 and 48 pixels**,
and **Save**. A still image may be up to 1024 × 1024. An animation may have up to 120 frames and last up to 10 seconds. **Remove** asks "Remove :{name}:?
Messages that use it will show its name instead." Everyone in the server sees the change in their picker. At 250
the dialog says "This server has 250 emoji. Remove one to add another."

Under **GIFs**, the **Giphy key** and the **Rating** decide whether members can search GIFs in this server's channels. A
key you set is never shown again; **Replace** sets a new one, and **Remove** asks "Remove the Giphy key?" first.

![Server settings → Emoji & GIFs: the custom emoji with who added each and Remove, Add emoji, and under GIFs the Giphy key and Rating](screenshots/emoji-server-settings.png)

![The Add emoji dialog with an image chosen, its name, and the preview at three sizes](screenshots/emoji-add-dialog.png)

**Invites** makes and lists invite links, as in [Invite people](#invite-people). Under "Active links" each live
link shows its uses ("3 of 10 uses", or "3 uses, no limit"), its expiry ("expires in 6 days", or "never expires") and
who made it, with **Revoke**. **Invites** is open to everyone whose roles allow them to invite, not only to the owner.

A link that never expires or has no use limit keeps working after the person who made it loses the right to make
one, or leaves the server: revoke it from "Active links" if it should stop. Such links say "no limit" or "never
expires" in the list.

"A link is shown in full only once, when it is made." Copy a link when you make it; if it is lost, revoke it and make
another.

**Members** lists everyone in the server, grouped by role, with a count and a search field ("Search members"). The menu on
each row has **Warn**, **Kick** and **Ban**, as far as your permissions allow. Kick and ban work as in
[Members](#members) above.

**Warn** (here, in the menu on a person, or as **/warn**) asks for a reason. A warning is a note for the moderators: the
server records that you warned the member and when, and the reason goes to the **Moderation log**, encrypted, where members
who may view the audit log can read it for 90 days. The member is not told. The log does not show who was warned or by
whom, so write it in the reason if it matters.

If the Bot cannot take the reason at that moment, the app says "Warning accepted for {name}; case delivery is pending
and will retry." and sends it again the next time it connects, for up to 90 days. It holds the reasons of at most 32
warnings this way. After that the oldest gives way to the next, first among those the server has recorded, then among
those it never answered. A reason that gave way is lost: the warning still counts, but nobody can read why it was
given, and the app does not say so. "Warning accepted for {name}; case delivery is pending and will retry." also shows
when the Bot's **Warnings and timeouts** switch is off while another moderation switch is on. The Bot takes no reasons
then, and the app cannot tell, so those reasons are lost too unless the switch is turned on in time.

A server without the Bot, or whose Bot has none of its moderation switches on, keeps no moderation log for warnings, and
the question says so: the warning is recorded for the instance's administrators, and the reason is not kept.

**Bans** lists who is banned from the server, with "banned by {name} on {date}", when it ends ("ends {date}" or
"until lifted"), and the reason or "no reason given". A ban that has run out says "ended {date}; can join again". A
moderator who has since left the server shows as "a former member", and an account the instance no longer names as
"a deleted account". **unban** asks "Unban {name}?": "{name} can join {server} again with an invite. This does not add them
back." An empty list says "Nobody is banned from {server}." If the list does not load, **Try again** loads it
again.

### Bot channels, webhooks and the Bot section

The server's Bot answers commands and posts for features such as music, polls, reminders and welcome messages. It
joins only the text channels you mark as **Bot channels**, and it posts only there. In **Server settings → Channels**,
**edit** a text channel and turn on **Bot channel**. The channel then shows a **Bot** tag. Nothing is marked for you:
the features that post (welcome messages, announcements, role panels, polls, the music card) wait until you pick a
Bot channel for them. A welcome for a new member that arrives while its channel is busy is posted once the channel
settles, and never twice.

**Server settings → Bot** is the Bot's section. It has a switch for each part of the Bot under **Capabilities**, a health line ("Commands
are working", "Commands failing since 06:24" or "The Bot is offline since 06:24") with the Bot's command key, the list
of Bot channels, and **Webhooks**. A webhook lets a script or a game server post into one Bot channel with a
`curl` command. Its address is shown once when you create it. How to create one, what to send and what the answers
mean are in [Bot commands](bot-commands.md#webhooks).

The capability switches are one draft. Nothing is sent until you press **Save**, and saving asks for your second
factor. **Disable** (in the Bot's menu) asks "Disable {bot}?" and only that, with no second factor. **Restart** shows
"Restarting…", then says the Bot has not picked the restart up yet, and then says it restarted once it has. The
**Releases channel** row is in this section too. While the Bot is not ready, **Music** says so and its settings stay
locked.

A command you cannot run yet stays in the picker, greyed, with the reason. See [Greyed
commands](bot-commands.md#greyed-commands).

![Server settings → Bot: Glenn, "Managed bot · online", with Restart and ⋯, "Commands are working", and under Capabilities a switch for each part of the Bot (Polls, Reminders and Welcome messages on)](screenshots/bot-admin-installed.png)

### The releases channel

A server can have a channel where the Bot posts the release notes of dilla itself, so everyone sees what changed
when the server or the app is updated. Nobody else can write in it. It needs the Bot to be installed in the server
and ready, and your host to have left the feature on.

![Server settings → Bot, scrolled to Channels: #releases with the tag BOT, then "Releases channel", "The Bot posts
dilla's release notes here. Nobody else can write in it.", the name "releases" and the switch on](screenshots/server-settings-releases.png)

- **Turning it on.** In **Server settings → Bot**, under **Channels**, the **Releases channel** row has a name field
  and a switch. Type the name you want (it starts as "releases") and turn the switch on. The server makes the channel,
  the Bot joins it, and within a short while the newest server and desktop notes appear there. The switch is held, with
  the reason under it, when the Bot is not installed ("Install the Bot in this server to turn this on.") or your
  host has turned release posts off ("Release posts aren’t available on this server."). You need the right to
  manage channels in that channel; choosing a channel that already exists also needs the right to manage the server.
- **What it looks like.** A release is a post from the Bot with headings, lists and links, like a release page. Each
  new release is posted once, and a release that has already been posted is not posted again.
  A desktop app from before alpha.16 cannot read a release post longer than 4 000 bytes and shows it as a message it
  could not read ([A message could not be read](#a-message-could-not-be-read)); update the app.

![#general with a release post from the Bot: a paragraph and a list of changes, scrolled
down from the top](screenshots/messages-release-post.png)

- **Renaming it.** Type another name in the row and press Enter while the switch is on. It is renamed like any channel.
- **Turning it off.** Turn the switch off and confirm "Stop release posts?": "#{name} stays as a read-only channel.
  You can delete it like any channel." **Stop posting** confirms. The Bot stops posting; the channel and the old posts
  stay.
- **Who sees it.** Everyone can read it by default. Nobody but the Bot can post, whatever their role, and the Bot can
  always see and post in it. You can hide it from a role or person like any channel
  ([Private channels](#private-channels)).

### Members

The **members** button in the channel header opens the list of the people who can see the channel, in groups with a count
("{name} — {count}"): the people online in each role shown apart, highest role first, then everyone else online, the
Bots, and the people who are offline. A row is the avatar with its status
dot and the name, centred in the row; there are no "owner" or "you" tags in it, and a bot keeps a small "bot" tag after its name, as in Discord. A person's name is drawn in the colour of their highest
coloured role (in the normal text colour when that colour would be hard to read in your theme), and the owner has a small
crown after the name. A person who has set a status line shows it under the name, and then the row is two lines tall. On a
wide window the list is a column beside the conversation. In a window narrower than 64 rem it is a panel
over the screen: focus moves into it, and **close members**, Escape or a click outside it closes it. Focus goes back to
**members**.

![The member list beside #general with Björn's profile card open: his name, "@bjorn · offline", Message and the
buttons beside it](screenshots/members-profile-card-native.png)

A whole row is one button. Click it or press Enter on it, and it opens that person's **profile card**. Right-click it, or
press Shift+F10 or the Menu key with the row focused, for the person's menu. The card is a popover beside the row; it closes on a click outside it or on Escape, and its banner follows the round corners. A long name wraps and a long bio scrolls. **Message** opens the direct message and the shield button opens the safety-number comparison. The card shows a large avatar, the name, the @username, the status ("online", "idle", "do not
disturb" or "offline", then the person's status message if they set one), their bio under it, "owner" and "you" where they apply (these two words are only in
the card, never in the list), the person's roles as coloured chips, and the actions. Escape or **close** shuts the card and
puts focus back on the row; Tab stays inside it. Only one card is open at a time.

The actions are **message** and **compare safety numbers** (neither on your own card), **edit roles** if your roles let you
manage roles, and **kick** and **ban**. Kick and ban follow rank: they are offered only if your roles allow kicking or
banning and the person's highest role is below yours. The owner is never offered them, and you are not offered them on
yourself. The server still checks every kick and ban.

A mention of a person in a message, and a message's author name or avatar, open the same card, in channels and in
threads. The card sits under the mention or the name. Tab reaches the mention and the author name inside the message,
Enter opens the card and Escape closes it and returns to where you were. A mention of someone who has left the server
opens nothing. Role mentions and @everyone are not clickable. In direct messages a mention is plain text for now.

**Kick** and **Ban** ask you to confirm. For a ban, choose its length and, if needed, a reason. A kicked person
can join again with an invite; a banned person must wait until the ban ends or is lifted. Messages they already
received stay on their devices. The server checks your permission and rank again.

A **timeout** lasts 28 days at most, and runs until its end or until a moderator lifts it. Leaving the server and joining again does not end it,
and neither does a kick. A ban does: when the ban is over, the person comes back without the timeout.

The **/kick** and **/ban** commands have a confirmation with the person’s avatar and a Logged row; Ban also shows
Duration and Reason. Cancelling one of those command confirmations adds a private **Not confirmed** row. Actions
opened from a profile card do not add a command result. See [Bot commands](bot-commands.md).

### Leave, hand over and delete

Anyone but the owner can leave: open **Server settings** (from the **⌄** menu beside the server's name), then **Leave
server** at the end of the list. It asks "Leave {server}?", "You leave every channel and call of {server}. To come
back you need an invite." and says "You left {server}." The owner sees "You own {server}, so you cannot leave it. Hand
it to another member or delete it."

**hand over server** ("Hand {server} to another member") makes someone else the owner. Choose the "New owner", type
the server name under "Type the server name to confirm" and press **Hand over**. The new owner gets every permission
and you stay as a member who can no longer delete the server. You cannot undo it yourself. With nobody else in the
server it says "There is no other member to hand the server to yet." The app says "{name} now owns {server}."

**delete server** ("Delete {server}?") removes every channel, message and file for everyone and ends every call in
it. **Delete server** stays off until you type the server name under "Type the server name to confirm"; "That is not
the server name." shows while it differs. "{server} was deleted." Copies someone already saved stay with them. Only
the owner can do it, and it cannot be undone.

### What a removed person sees

A person who is kicked, banned, or whose server is deleted sees a banner, "You are no longer in {server}.", with
**dismiss**.

![Mira after the owner removed her from Midgard Crew: the banner "You are no longer in Midgard Crew." with the button dismiss at the top, and her other server, Bridge Watch, open](screenshots/shell-removed.png)

The server leaves their rail, the app moves to their first other server (or to "You are not in a server yet"), and any
dialog open for that server closes. A banned person who tries an invite link again sees "This server does not let your account join."
until the ban ends or is lifted. See also
[You are no longer a member](#you-are-no-longer-a-member).

## Roles and private channels

Roles decide what people may do and, with private channels, who can see what. You need **manage roles** to make and
edit roles, and **manage channels** to change a channel. The owner can do everything here.

### Make and edit roles

In **server settings**, **Roles** is in the **People** group, under **Members** ("Members get the permissions of every
role they hold."). Everyone can see every role, its permissions and who holds it; changing them needs manage roles.
On the left is the list of roles, each with its colour dot and member count: "@everyone" first, then the others from
the highest down, and **New role** under them. Picking a role opens it on
the right:

- "Role name": up to 100 characters (fewer for some letters). It saves when you leave the field or press Enter.
  "@everyone" cannot be renamed.
- "Colour" ("Shown on names and in the member list"): six swatches (pink, blue, amber, green, orange, grey; a role
  with another colour keeps it as a seventh, "current colour"), then **no colour**. The colour shows on the names of
  people who hold the role in the member list, and on the role's chip in their profile card. The arrow keys move
  between swatches. A swatch saves at once.
- Two switches under the name and colour, for every role except "@everyone": **Show separately in the member
  list** (the role gets its own group in the member list, for its members who are online; offline members stay under
  Offline; without it its holders are listed under their highest separate role, or under Online) and **Anyone can mention this role** (anyone can mention a role marked
  mentionable; other roles can be mentioned only by members allowed to mention @everyone). A switch saves at once. On a
  role at or above your highest role, or without the manage roles permission, they show but cannot be changed.
- "Permissions": four groups (General, Moderation, Voice, Music), each one a section you open and close, with a
  summary like "3 of 9 on" (or "1 did not save"). **Expand all** opens every group, then **Collapse all** closes them.
  Each permission is a switch with a hint, and a switch saves at once. A permission that does nothing yet is marked
  "No effect yet" and can still be switched; in this version that is only **manage nicknames**
  ([What each permission does](#what-each-permission-does)). Music has **Control music (DJ)**: "Play, queue, skip, stop and set volume with Glenn in voice". A
  permission you do not hold cannot be switched: "You do not hold this permission, so you cannot give or take it." A
  role at or above your highest role cannot be changed at all.

![Server settings → Roles: the roles crew and @everyone with New role on the left; crew open on the right with Move up,
Move down and Delete role, Name and display (the name crew, the Colour swatches with blue chosen and "no colour" last,
Show separately in the member list and Anyone can mention this role), then Permissions with Collapse all and General
open, "4 of 9 on"](screenshots/settings-roles.png)

**New role** makes "new role" (grey, with view channels and send messages) and opens it. A change says "Saving…",
then "{name} saved."; a refusal says why under the editor ("Give the role a name.", "You cannot change this role.
It is at or above your highest role, or it carries a permission you do not hold.", "This server already has 250
roles, the most it can hold." …).

An open role's **Move up**, **Move down** and **Delete role** are buttons beside its name. Its menu (right-click, a
long press, or Shift+F10 on the role) has them too, with the same two options as the switches (**Show separately in the member
list**, **Anyone can mention this role**). **Delete** asks "Delete {name}?": "Everyone who holds it loses it, and with it any channel it opened
for them. This cannot be undone." The screen announces "{name} moved." after a move.

### What each permission does

Each permission in the role editor has a hint under its name. This is what each one lets the holders of a role do.

General:

- **view channels**: see text and voice channels.
- **send messages**: post in text channels. The host checks it: it refuses a post from a person without it.
- **pin messages**: pin for everyone in a conversation.
- **mention @everyone and @here**: notify the whole server. Pins and @everyone are checked only by members' apps
  ([Who checks the rules](#who-checks-the-rules)).
- **attach files**: send images and files.
- **add reactions**: has no effect in channels the host cannot read.
- **read message history**: open the files sent in a channel. It does not show someone messages sent before they
  joined the channel; those reach a new member only when a member's device shares them
  ([History for new members](#history-for-new-members)).
- **share history**: lets a person's devices send a channel's recent history to people who have just gained it. It is
  directly below read message history. The owner and administrators hold it; a new server does
  not give it to @everyone, and the Bot never holds it. Give it to a role only for people you would trust with what
  the channel has said. A role saved from an older version of the app loses this permission, so update the apps of the
  people who edit roles.
- **create invites**: make invite links to the server.

Moderation:

- **manage channels**: create, edit and move channels.
- **kick members** and **ban members**: remove members whose highest role is below theirs. A kicked member can come
  back with an invite; a banned member is kept out ([Members](#members)).
- **manage messages**: remove a message sent by a member whose highest role is below theirs, for everyone and with a
  reason ([Delete for everyone](#delete-for-everyone)), and close anyone's poll. It is decided for the channel the
  message is in ([Moderation permissions in a channel](#moderation-permissions-in-a-channel)).
- **warn and time out members**: warn members ([Server settings](#server-settings)), or block their messages and reactions
  for a while.
- **manage nicknames**: nothing yet. It is in the editor so that a later version can use it, and it is the only
  permission marked "No effect yet": no route changes another member's nickname.
- **bypass slow mode**: send without waiting in channels with slow mode. The host checks it: in a channel with slow
  mode it makes everyone without this permission wait
  ([Slow mode, announcement channels and threads](#slow-mode-announcement-channels-and-threads)).
- **manage roles**: make, edit and give out roles below their own highest role, and set channel permissions.
- **manage server**: rename the server, and open **Overview**, **Emoji & GIFs**, **Bot**, **New members** and
  **Music** in the server settings.
- **view audit log**: read **Moderation log** in the server settings: the Bot's sealed log of moderation cases, with
  voice actions. A case shows the reason, whatever channel it was about, and no words of a removed message. **/modlog**
  shows the same log over the conversation: an automatic case names the person and the channel there, and **Go to
  message** opens the conversation at the message, or says that the message is not in it. A channel that you cannot see,
  or that was deleted, reads "a hidden or deleted channel". Its
  entries come from the Bot, so a server without the Bot has none. The instance's own audit log is for the instance's
  admins.
- **administrator**: every permission in every channel, whatever the channel's settings say. Give it only to people
  you would trust with the whole server.

Voice:

- **connect**: join voice channels.
- **speak**: be heard in voice.
- **share screen**: share a screen in calls.
- **video**: turn on a camera in calls.
- **mute members**: use **Server mute** and **Server deafen** on members whose highest role is below theirs. Only
  a role gives it, because the mute follows the person into every channel. A channel's settings can take it away in
  that channel, and cannot give it.
- **move members**: move members whose highest role is below theirs to another voice channel, or disconnect them. It
  is decided per channel: a move needs it in the channel the person is in and in the channel they go to, a disconnect
  only in the channel they are in.
  See [Moderating voice](voice.md#moderating-voice) for both, and
  [Moderation permissions in a channel](#moderation-permissions-in-a-channel) for what a channel's settings change.
- **use soundboard**: play sounds in a channel's calls.
- **manage sounds**: add and remove the server's sounds.

Music:

- **control music (DJ)**: play, queue, skip, stop and set the volume with the Bot in voice.

### Self-service roles

**Server settings → Self-service roles** lists the roles members can give themselves. A switch on a role turns it on
or off and saves at once, with "Saved" beside it; if it did not save, the switch goes back and offers **Try again**. Only
roles below your own highest role and with no moderation permission can be offered.

**Role panel** posts a message in a Bot channel, and members react to it to get a role. Give each role you want on the
panel a reaction, choose the text channel, and press **Post role panel**. When something is missing, the panel says what:
"Choose a text channel for the panel first." or "Give at least one role a reaction first."

Members can change their picks quickly: the app applies them in the order they were made. A pick that cannot be sent
is tried again for up to 24 hours.

### Give roles to people

Open the member list, open the person's profile card and press **edit roles**. The dialog "Roles of {name} in {server}" says "Tick a
role to give it to {name}, untick it to take it away. Each change applies at once." A role at or above your highest
role is switched off: "{role} is at or above your highest role." Each change is announced: "{role} given to
{name}." or "{role} taken from {name}." If there is nothing you can give, it says "There are no roles you can give
yet. Make one in Server settings, under roles." A refusal shows in the dialog and the box returns to how it was:
"You cannot give or take {role}. …", "{name} needs a second sign-in factor before they can hold a moderator role in
this server." or "{name} is no longer in this server." **Done** closes it. Between the opening text and the list of
roles, the dialog says "Roles decide who can see private channels. People who lose a channel keep the messages they
already have; people who gain one see only messages sent after they join it." (Someone who gains a channel also sees as
much of its recent past as [History for new members](#history-for-new-members) allows.)

### Private channels

A private channel can be seen only by the owner, administrators, and the roles and people you name. The host still
knows who is in it.

- **Who can access a channel is a row of chips.** In the new-channel dialog, and in **Permissions** in a channel's
  settings (**edit channel** in its row menu), each role or person who can see the channel is a chip: a role shows
  how many members it has ("crew · 4"), a person shows their name, and the first chip, "Owner and admins · always",
  cannot be removed. A chip that says "1 can't see" has a member who is hidden by another rule; point at it for the
  reason. A channel open to everyone has one chip, **Everyone**. **Add role or person** opens a list you can search
  (type, paste, or use your keyboard's input method) and pick from; the arrow keys move, Enter picks, and each add or remove is read out. Only roles below your own
  and people below you can be added, and a private channel can be opened to at most 98 roles at creation.
![Edit #dev, Permissions: the chips "Owner and admins · always", "crew · 1" and "Björn", then "Add role or
person", the line "Only the roles and people you add can see it, with the owner and administrators", and a collapsed
Advanced permissions](screenshots/server-settings-channel-access-private.png)

- **Making it private.** Remove the **Everyone** chip and add the roles and people who may see it. In the edit
  view this asks "Make #{name} private?": "When you save, people who are not given access leave the channel. They keep
  the messages they already have." Putting **Everyone** back asks "Open #{name} to everyone?": "When you save, everyone
  in {server} joins the channel. They see only messages sent after they join." (They also see as
  much of the recent past as [History for new members](#history-for-new-members) allows.) Both start on **Cancel**.
- **Nothing is changed until you press Save.** In the edit view the chips are a draft: removing a chip or adding one
  changes only what you see, and **Cancel** throws it away.
- **Hide someone from a channel that is open to everyone.** Under the chips, **Except** lists roles and people the
  channel is hidden from, and "Hide from a role or person" adds one. The row shows only when the channel has such an
  exception or you start one.

  ![Edit #dev for a channel open to everyone: the chips "Owner and admins · always" and "Everyone · 2", and under
  them "Except", the chip "muted · 1" and "Hide from a role or
  person"](screenshots/server-settings-channel-access-exceptions.png)
- **Advanced permissions.** The per-person grid of allow, default and deny ([Per-channel settings](#per-channel-settings))
  sits under a collapsed **Advanced permissions** heading, for anything beyond who can see the channel.
- In server settings, under **channels**, a private channel carries the tag "private". In the sidebar channel list it
  shows a lock after its name. The AFK channel is open to everyone and cannot be changed: it has no add.
- **A change that would hide the channel from you** is refused unless you are the owner or an administrator. The
  edit view says "Saving this would hide #{name} from you. Add a role you hold first." and Save waits. It also waits if
  you would keep the channel only through a role you are adding now, and somebody with that role cannot see the channel
  yet: let the role in first and save, then make the other changes.
- **A save that is interrupted** never shows the channel to anybody who may not see it before or after the change. Whoever
  sees the channel and stays keeps it. What closes the channel is saved first, then its name, topic and other settings, and
  what opens it last, so a new topic does not reach somebody the same save shuts out. In a few cases somebody who stays
  loses the channel for a moment and gets it back: when only a role lets them in that also lets in somebody new. The dialog
  stays open and says what was saved and what was not, and Save tries the rest again. If the connection was lost, the app
  looks at the channel again, and says so if it could not find out whether something was saved.
- **Two people change the permissions of one channel.** If somebody else changed them while your dialog was open, Save
  changes nothing and says "Somebody else changed this channel’s permissions. Look at them again before you save." **Show
  the changes** shows them as they are now, with what you changed on top, so your save cannot let somebody back in whom the
  other person took out. If the change comes while your save runs, the save stops and says what is saved already (this needs
  server 0.7.0). If one of your changes can’t be kept, because the other person gave a right that you do not have, the
  dialog names it. It also says when a role was deleted whose exception took something away: that no longer applies to its
  people. After every save the app looks once more, and tells you if somebody changed the permissions
  meanwhile. A new name or topic alone is saved at once.

People who lose a channel keep the messages they already have. Someone who gains one gets its recent past from a
member's device, as the channel's setting allows ([History for new members](#history-for-new-members)). A channel that
is hidden from you or deleted leaves your list without a message.

### Per-channel settings

Under **Advanced permissions**, a channel's settings have a list, "Custom permissions": the entries that change what
the channel's defaults allow, each a role (or "@everyone") or a person ("member"). **add a role or person** ("Role or
person") adds an entry; **remove** drops it ("No role or person has settings of their own here yet."). For each
permission an entry chooses **allow**, **default** or **deny**; default leaves the permission to the server's roles and to
the channel's other entries. Each role or person row opens with a chevron. Where a choice would do nothing, the row says so:

- **mute members** has only **default** and **deny**, marked "deny only". When an entry that counts before this one denies it
  (a lower role's, or for a person one of their roles'), there is an **allow** too: it lifts that deny, and gives nothing to
  somebody whose roles do not have the permission.
- **create invites** has no choices, marked "not per channel": an invite is to the whole server. **Set in Roles** opens the
  server's roles, and asks first if something in the dialog is not saved.
- A choice of that kind that was stored earlier shows "A stored Allow does nothing here." with **clear it**.
- A permission you do not hold in the channel is locked, and the row says why. If something is stored for it, you can only
  put it back to **default**. Until you do, the entry's other rows are locked too: the server takes an entry as a whole. If
  there are two such permissions, put both back to default, or remove the entry.
- In the releases channel **send messages** is locked for everybody: only the Bot posts there.
- An entry for the owner, for administrators or for the Bot says above its rows what they keep, or cannot be given.
- Permissions for messages are folded in a voice channel, and those for calls and music in a text channel. Press the
  heading to open them. The heading counts what is set inside ("2 set"). Music is folded in a Bot channel too: set it in the
  voice channel where the music plays.

It saves
with "Saving…", then "Permissions of #{name} saved." A refusal shows in the section: "You cannot change this. The role
or person is at or above your highest role, or the change names a permission you do not hold here.", "This channel no
longer exists." or "Could not read who can see this channel. Close this and open it again."

When a person leaves, or is kicked or banned, what an entry **denied** them stays for when they come back, and what it
**allowed** them is gone. Until then only people who may manage the channel's permissions see the entry, as "Somebody who
left". They can **remove** it, or take the person out of **Except**, but cannot change its choices. Anyone who may manage the channel's permissions and has a role can do
that, whoever set the deny and whatever role the person had. A role the person held does not come back, and neither does
what that role denied. To keep somebody from writing, deny it to the person.

### Moderation permissions in a channel

Three moderation permissions are rows of a channel's **Advanced permissions**
([Per-channel settings](#per-channel-settings)) as well as of a role. What a channel's setting does depends on what
the permission acts on.

**manage messages** and **move members** act in a channel, so the server decides them for that channel:

- **manage messages**: the channel the message is in.
- **move members**: the voice channel the person is in, and for a move also the channel they go to.

For these two, **deny** takes the permission away in that channel from someone whose roles give it, and **allow**
gives it in that channel to someone whose roles do not, but they can use it only if they hold a role above that of
the message's author or the person they move. Nobody uses them in a channel they cannot see: there the
server answers as if the channel did not exist.

**mute members** is different, because a server mute or deafen follows the person into every channel of the server.
Only a role gives it. A channel's **deny** takes it away while the person sits in that voice channel: the moderator
can then neither mute nor unmute them there. The deny counts only in a channel the moderator can see. A channel hidden
from them is not asked at all, so that the server's answer never tells them where a person is. A channel cannot give it:
an **allow** is offered only where it lifts another entry's deny.

The owner and administrators keep every permission in every channel. The rank applies everywhere: a moderator acts
only on people whose highest role is below their own. The app offers **remove for everyone**, **Server mute**,
**Server deafen**, **Move to** and **Disconnect** from the same settings.

### History for new members

![#general: yesterday says "restored" and a line reads "Up to here: restored from your history backup"; under Today Björn's two messages each carry "Shared by Mira", followed by the note "Some earlier messages weren’t shared"](screenshots/messages-shared-history.png)

Someone who gains a channel, by joining the server, by getting a role that opens a private channel or by being
added to a conversation, is shown the channel's recent past. A member's device sends it to them, so the messages come
from a person and not from the server. They appear in the timeline with the line "Shared by {name}", and while they
arrive the channel says "Getting earlier messages…". In an open thread the line stands once, over the first of the replies
that one person shared, and "Up to here: shared by {name}" where they end. A message from a member who has since left says it was shared too,
under a former member's name. A file in shared history that the server no longer keeps says "This file is no longer
available."

**Who shares.** The devices of people who hold **share history** in that channel ([Make and edit roles](#make-and-edit-roles)):
the owner and administrators, unless you gave the permission to another role. The device has to be online: a newcomer
who joins while every sharer is offline sees "Getting earlier messages…" until one of them opens the app, and the
history then arrives. A device sends only what it holds itself, so the past it shares can have holes.

**Gaps.** Where a stretch of earlier messages could not be shared, the timeline says "Some earlier messages weren’t
shared". That is not a failure of the new member's device: the sharing device never had those messages, or the
history setting stopped short of them.

![Server settings, Edit #dev: Slow mode, then "History for new members" set to "Last 7 days", and the Bot channel switch](screenshots/server-settings-channel-history.png)

**The setting, per channel.** **Edit channel** (in the channel's row menu, or **server settings** → **channels** →
**edit**) has **History for new members**: **Off**, **Last 7 days**, **Last 30 days** or **All**. New members see
this much history and no more. You need the right to manage channels. A new channel starts at 30 days, and so does
every channel that existed when your instance was upgraded to this version, so a server that never changes the
setting shares 30 days. Choose **Off** and nothing is shared. A voice channel and a category have no such setting.

**Direct messages.** A direct message or group conversation shares its history only when everyone in it agrees. Under
the list of direct messages, in the Home sidebar, a switch reads "Share this conversation’s history with people added
later" ("History is shared only if everyone here turns this on."). Each person has their own switch, which starts off.
Nothing is shared with a person added later unless every person already in the conversation has it on.

A person you have never compared safety numbers with still receives history, but a person whose safety number has
changed, or is still waiting to be accepted, does not
([Contacts and safety numbers](#contacts-and-safety-numbers)). Turning your switch off also cancels a share your device
has prepared but not sent yet; a share already on its way cannot be called back.

### A channel you cannot post in

Without **send messages** in a channel, the message box stays but is read-only, with the reason: "You cannot send
messages in #{name}." Your draft stays in the box.

### Role mentions

Type `@` and the start of a role's name: the list offers the roles you may mention, each with the note "role". A
role mention shows as the role's name. It notifies the people who hold the role. Anyone can mention a role marked
mentionable; other roles can be mentioned only by members allowed to mention @everyone.

### Pins, @everyone and @here

Who may pin, and who may notify everyone, follows the sender's rights **now**:

- **Pins** follow the pinner's current right to pin messages in that channel. A pin shows only while the person who
  pinned it may pin there: "A pin shows while the person who pinned it may pin in this channel." If someone loses the
  right, their pins and unpins stop counting, and an earlier pin by someone else can come back.
- **@everyone and @here** notify you only when the sender may mention them. A message that mentions you directly,
  by `@` and your name, notifies you unless the server or channel is muted or set to nothing (see
  [Notifications for a server](#notifications-for-a-server)).

### Who checks the rules

Who may **send messages**, and slow mode, are checked by the host: it refuses a post from a person without the
right, and makes everyone else wait in a channel with slow mode. To do this it learns whether something you send is a
new post or a change to one (an edit, a reaction, a pin); it does not read what the message says. Direct messages are
not checked. Pins and mentioning everyone are checked only by members' apps, and so is the view of who holds which
role. The host does not see your messages and cannot read or change them, but it carries each server's role
information. A host that behaves badly could hide pins and @everyone, or show different members different views of
who holds which role. Nothing in the group checks or signs the role view. The
[threat model](../../protocol/08-threat-model.md#residual-trust) describes what the host can still see and do.

### Notifications for a server

Open **Settings → Notifications** and pick the server beside "Servers". Under "Notify me for", choose **All**,
**Mentions** or **Nothing**. With **All** every message notifies you, and with **Mentions** only the messages that
mention you. A channel's own setting beats the server's.

With **Mentions**, switch **@everyone and @here** off to get no desktop notification for them in this server. With
**All** they notify you like every other message. The mention badge and the highlighted row still count one that the
sender was allowed to send. A direct `@` mention of you (by your name or one
of your roles) is not affected by this switch: it notifies you unless the server or channel is muted, or the mode that
applies is **Nothing**.

To silence a whole server, choose **Mute server** in the **⌄** menu beside its name.

### Upgrading from an earlier version

In older versions anyone could pin and anyone could write @everyone. Now the default @everyone role has neither
**pin messages** nor **mention @everyone and @here**, and a server made earlier keeps that stored default. After the
upgrade, in an existing server:

- only the owner, administrators and members with a role that grants **pin messages** can pin and unpin;
- pins that other members made earlier are hidden until the owner grants the right through a role; they come back when
  it is granted, because a pin shows while the person who pinned it may pin;
- @everyone and @here from members without **mention @everyone and @here** do not notify.

To give everyone the old behaviour back, the owner opens
**server settings**, **roles**, picks "@everyone" and switches on **pin messages** and **mention @everyone and @here**
under **General**; each switch saves at once. To give them to some people only, make a role with them and give it
from the member list.

## Slow mode, announcement channels and threads

### Slow mode

Slow mode makes each person wait between their messages in one text channel. It is for a busy channel, and it does
not slow reactions, edits or deletes.

To set it, open **server settings** → **channels** → **edit** on a text channel (or **edit channel** in the channel's
row menu). Under the topic, **Slow mode** ("How long each person waits between messages. People who may bypass slow
mode do not wait.") offers off, 5 seconds, 10 seconds, 30 seconds, 1 minute, 5 minutes, 15 minutes, 1 hour and 6 hours.
It is off to begin with. You need the right to manage channels. A channel with slow mode shows the badge "slow mode" in
the channel list.

Who waits: everyone, except the owner, people with **administrator** and people whose role grants **bypass slow
mode**. They send as often as they like and see no countdown. In a channel with slow mode, after you send, the message
box says "Slow mode is on. You can send again in {time}." and counts down. If you send again before it reaches zero,
the message is kept and sent when the wait is over ("Waiting for slow mode, then sending."), so you need not come back
to it. Direct messages have no slow mode. The wait is the same on every device you use, because the host counts it.

### Announcement channels

An announcement channel is a text channel where only some roles can post. Everyone in the server can read it and react.

In **new channel**, choose **announcement** under "Kind". You are offered it only when you may manage channels and roles.
"Roles that can post" lists the server's roles ("Only the roles you tick can post. Everyone can read and react."); tick
the ones that may post. The owner and administrators can always post. If you are not the owner, tick a role you hold
that is below your highest role, so that you can post too, or the dialog says "Tick a role of yours that is below your
highest role, so that you can post here too." A server with no roles says "No roles yet. Make one in Server settings,
under roles." and you can still create the channel; then only the owner and administrators post. Everyone else sees
the channel with a read-only message box: "Only some people can post in #{name}." Change who can post later in the
channel's permissions ([Private channels](#private-channels)).

### Threads

A thread keeps the replies to one message together, out of the channel's main conversation.

- To start one, point at a message and choose **reply in thread** in its toolbar. To open a thread that exists, press
  the chip under its first message: "1 reply" or "{count} replies". Only a message that is not itself a reply can
  start a thread.
- On a wide screen the thread opens in the side column, where the member list was; closing it gives the member list
  back. In a narrow window it is an overlay with the same head as the side column: "Thread", the channel's name and the
  **close thread** ×. Opening a thread puts the cursor in its message box ("reply in thread") in the side column, and on
  the × in the narrow overlay.
  A thread with no replies yet says "No replies yet." The first message is at the top; type your reply at the bottom.
- In a thread you can react to a message, and edit or delete your own. Pin and reply stay in the channel.
- **close thread** (the ×) or Escape closes it, and the cursor returns to the message or chip you
  opened it from.
- **Threads** in the channel header opens the channel's thread list, latest reply first. Each row shows the thread's
  first message, who wrote it when your device has it, the number of replies and the time of the last one; a thread
  with unread replies is bold with a dot. Up and Down move between the rows and Enter opens a thread. Escape in a
  thread you opened from the list goes back to the list, on the same row; Escape in the list, its ×, or **Threads**
  again closes it and puts the cursor on **Threads**. With no threads, the list says “No threads yet” and “Reply to a
  message in a thread and it shows up here.” A thread whose first message is unavailable says “The message that
  started this thread cannot be shown here.”
- Replies in a thread do not appear in the channel, but they still count as unread and as mentions. Opening the channel
  does not read the threads: each thread has its own unread count and mention count in the thread list, and stays unread
  until you open it. A channel's unread count counts top-level messages only, and its mention badge includes mentions
  in its threads. **Mark unread** is in a thread reply's menu too.
- **Threads** also works in a direct message and a group direct message. Open a thread from its reply chip, from
  **reply in thread** or from a search result; on a computer it opens in the side column, and a direct message has no
  member list beside it. The header of a direct message stays the name and topic, with no buttons.
  Direct messages sent before this release stay unthreaded, so their replies show in the conversation.

## Second factor

Every account on an instance has a second factor, and the instance enforces it: an account without one cannot use
dilla until it adds one. The factor is what a new device has to show when it signs in to your account. It does
not guard your messages, and it is not your recovery key.

You choose one of two kinds, and can have both:

- **An authenticator app** on your phone, which shows a new six-digit code every 30 seconds. Signing in on a new
  app then takes your password and a code from the app.
- **A passkey**: your phone, a security key or the computer confirms it is you with a fingerprint, your face or a
  PIN. A passkey signs you in on its own. Keep a passkey on a computer only if no one else uses it. The desktop app
  makes and uses a passkey through your system's browser, which opens for it.
  A passkey works only at the address the instance is set up for; if it is not, the screen says "Passkeys do not
  work at this address of {instance}. Use an authenticator app, and tell the operator." An account that has no
  password can only use a passkey.

### Setting it up

At sign-up the choice is [step 4 of 6](#step-4-of-6-add-a-second-factor) and the set-up step 5. The same screens
appear when an account has none (for example after an operator reset it) and in Settings → Sign-in.

For an app: "In the app, add an account and scan this code. If you cannot scan it, type the setup key instead." The
**setup key** is the same secret as text, with a **Copy** button. Type the code the app shows now into the six boxes. A wrong one says
"That code did not match. Type the code the app shows now, and check that your phone sets its clock automatically."
(a phone whose clock is off by a minute or more makes every code wrong). For a passkey the button is **Add passkey**, which
opens your system's browser. If no passkey was made there, the app says why:

| The app shows | What happened |
|---|---|
| "No passkey was added. Try again, or use an authenticator app." | The browser's question was closed, or nobody answered it in time |
| "This passkey is already on your account." | You chose a phone, key or computer that holds a passkey of this account. Choose another one |
| "Passkeys do not work at this address of {instance}. Use an authenticator app, and tell the operator." | The instance is not set up for this address |
| "That did not work ({code}). Try again." | Something else went wrong, or the instance is older than this app and does not say what |

### Backup codes are not the recovery key

After the factor you get your backup codes, with **Copy** and **Print** (at sign-up they are on the last step,
["You’re in"](#step-6-of-6-youre-in), folded until **Show**). Each code signs you in once in
place of your second factor, which is what you reach for when you lose your phone or your passkey. "Backup codes are
not your recovery key. You still need the recovery key to add a device." The recovery key (step 3 of the sign-up)
is what adds a device to your account; a backup code never does. Keep both away from this computer. The codes are shown once. A code is 26 letters and digits; hyphens and spaces do not matter when you type one. The number of
codes is the instance's setting (10 unless the operator changed it).

### Signing in on a new device

[Section 6](#6-use-your-account-in-a-second-device) is the whole sign-in. In short, after your username and password,
step 2 asks for the factor you set up, and the recovery key comes last, as step 3:

- an authenticator app: the six-digit code;
- a passkey: **Use passkey** opens your system's browser for it. Under the password field of step 1 there is also
  **Sign in with a passkey**, which takes a passkey instead of the password. If the passkey did not check that it is
  you, the instance also asks for your code;
- a backup code: **Use a backup code**, instead of the code or the passkey. It works once, and the last
  screen says how many you have left.

**Devices that are already set up do not ask again.** A device that has been added to your account signs in with
its own device key and does not ask for a code, so this device is not asked again when you restart the app or come back.
The factor guards signing in on a **new** app, not message content.

### Settings → Sign-in

![Settings → Sign-in: Password with Change, Authenticator app with Remove, the passkey Work laptop with Remove, Add
passkey, and Backup codes "8 of 10 left" with New codes](screenshots/user-settings-sign-in.png)

Open **Settings** (the settings button in the top bar), then **Sign-in** under **Account**: "Password and second
factors for new devices." The rows are in two groups, **Password** and **Second factors** ("You need at least one.
Changing any of these asks you to confirm it is you first."):

- **Password**: "Changed" and the date (from the first change after this release; a password set earlier shows no date),
  with **Change** (or **Set password** when it has none). "Password changed." or "Password set." confirms it. When you
  set a first one the app looks at the instance before it says how it went, and "Dilla could not find out whether the
  password was set" means that it got no answer: press **Set password** again, and the app looks first.
- **Authenticator app**: "Added {date}" with **Remove**, or **Add authenticator app** when it is not set up.
- **Passkey**: one row per passkey, its name under it, each with its own **Remove**; then **Passkeys** with **Add passkey**.
- **Backup codes**: how many are left ("8 of 10 left"), and **New codes**. New codes make the old ones stop working at
  once, so it asks "Make new backup codes?" first; the new list is shown once. When none are left it says "No backup
  codes left. Make new ones so you are not locked out."

- **Recent changes**, when there are any: what changed in how you sign in during the last 90 days, when, and on which of
  your devices ("the host" is whoever runs the instance). A change that you have not answered on this device has **Not
  me** and **It was me** beside it. After **Not me** it says "You said this was not you." until you have dealt with it on
  this device, for example removed the passkey. A password that was reset or changed keeps the mark until you change your
  password on this device: one chosen at a sign-in does not count, since that could have been somebody else. If you do not
  know the password any more, [ask for a reset](#you-forgot-your-password) first. The last row, **Not you?**, says what to do about a change
  that you did not make, and leads to **Devices & sync**.

![Settings → Sign-in, further down: Recent changes, with a passkey added by another device, Not me and It was me beside it, and
"Not you?" with Devices & sync](screenshots/user-settings-sign-in-changes.png)

Every change asks "Confirm it is you" first: **Use passkey**, or **Use a code instead** with a code from your
authenticator app or a backup code. Your password is not enough, so somebody who knows it cannot change how you sign in.
Changing the password asks the same, and for the old password too. **Remove** is disabled while it is your only second
factor: "This is your only second factor. Add another one before you remove it." The instance refuses it as well.

!["Confirm it is you" with Use passkey and Use a code instead](screenshots/user-settings-sign-in-confirm.png)

### When your sign-in changes

![The line at the top of the window: The passkey “Work laptop” was added to your account, with Not me and It was
me](screenshots/shell-sign-in-changed.png)

After a change all your devices say so in a line at the top of the window, for example "The passkey “Work laptop” was
added to your account" with the day and the time. If you use more than one instance, it says on which one. If it was you,
press **It was me**: the line goes on this device, and stays on the others until you answer it there.

If it was not you, press **Not me**. That opens **Recent changes**, and the line goes; the change stays marked there.
Remove the factor you do not know, make new backup codes, change your password, and sign out devices you do not know.

When there is more than one change, the line names the one to look at first and counts the others, and **See the
changes** opens the list, where you answer each of them.

![The line with three changes: it names the passkey, says "and 2 more changes to your sign-in", and has See the
changes](screenshots/shell-sign-in-changed-several.png)

The device you made a change on tells you as well, the next time it connects, with **OK** in place of **It was me**.

### A lost phone or passkey

**Keep the backup codes.** Without them and without your phone or passkey, only whoever runs the instance can help you:
your password alone does not let you add a new factor.

There are three ways back, in this order of ease:

1. **A device that is still set up**, with a passkey, your authenticator app or a backup code at hand. Open
   Settings → Sign-in there, add a new authenticator app or passkey, then remove the old one.
2. **A backup code.** On the new device, step 2 of the sign-in has **Use a backup code**. Then add a new
   factor in Settings → Sign-in, which takes a second backup code, and make new backup codes.
3. **The operator.** Ask whoever runs {instance} to reset your second factor. They check that it is you before they
   do (by a means other than dilla), and the reset removes your authenticator app, passkeys and backup codes.
   You stay signed in where you were, and every device then asks for a new factor before anything else. A new
   app still needs your password and your recovery key.

### You forgot your password

Ask whoever runs {instance} to reset it. They check that it is you before they do (by a means other than dilla), and
give you a **one-time password**. It works for 24 hours, for one sign-in, and your old password stops at once. Your other
devices stay signed in. You need version 0.2.0-alpha.53 of the app or a newer one.

Sign in with it as with any password. You still need your second factor and your recovery key: whoever runs the instance
knows the one-time password, and gets no further with it. After the recovery key the app asks you to choose a new
password, before the device is added.

![The sign-in with a one-time password: "Choose a new password", who reset it, New password and New password again, and Save
and go on](screenshots/sign-in-new-password.png)

"That is the one-time password. Choose another one." means what it says. "That did not go through. Sign in again: with your new
password, or with the one-time password if that does not work." means that the app got no clear answer.

All your devices say "Your password was reset by whoever runs {instance}" at the top of the window. If you did not ask
for it, press **Not me** and talk to them: somebody else may have been given your one-time password, and yours has stopped
working. Once they are sure that it is you, they reset it again and give you a new one-time password. Enter that as the
current password in **Settings → Sign-in → Change password** on this device, with your second factor. The newest reset ends
the ones before it, and the change takes the mark "You said this was not you." away. Then look through **Devices & sync**
for a device that you do not know.

## 1. Open the invite

An invite is a code or a link. A link to an instance looks like `https://chat.example.org/i/<code>`.
Opening it shows a page from the instance, in the light or dark scheme your device asks for.
It names the server the invite is for (the page calls it a community) and the instance, and shows the code, when the
invite expires and how many more times it can be used ("Expires on {date} (UTC) · {n} uses left"). The page has no
form and no script; it never asks for a password ("This page never asks for a password."). Opening the page does not
use the invite. The page is for Dilla desktop only: **Open Dilla desktop** opens the app on the invite, a "Download
Dilla desktop" link goes to the download page, and "Connect to {instance} and paste this invite code." covers the
rest. The desktop app is the only way in. You can also open the app and paste the code or the whole link in the first
step.

## 2. Sign up: six steps

All six steps happen in the instance's window. The button under each step (or Enter in a field) moves forward.
**Back** returns to the preceding step before account creation. After creation you cannot return to the key or
Sign in; the authenticator code screen has **Back** to change your factor choice. Nothing is created on the instance
until you press **I saved it** on step 3, after you saved your recovery key.

You reach step 1 from "Dilla - your instances", the first window of the desktop app: type the instance's address to
connect, or paste the invite there ([Dilla desktop](desktop.md)). Clicking a `dilla://invite` link opens the app on
the invite.

### Step 1 of 6: Join with an invite

![Step 1 of 6: "Join with an invite", the Invite link field, Continue, and "Already have an account? Sign in" under
it](screenshots/sign-in-welcome.png)

"Paste the link someone sent you." The field ("Invite link") takes the link or just its code. If the invite is refused
when the account is created, you are brought back here with "This invite is expired, used up or unknown. Ask for a
new one." An instance that takes no new accounts shows "{instance} is not taking new accounts" instead of this step.
"Already have an account? Sign in" under the button starts the sign-in instead
([section 6](#6-use-your-account-in-a-second-device)).

### Step 2 of 6: Create your account

![Step 2 of 6: "Create your account" with the fields Username and Password ("at least 12 characters"), Create
account, Back and "Already have an account? Sign in"](screenshots/onboarding-identity.png)

"Pick a username and a password. Your username is how people mention you."

- **Username**: 3 to 32 characters: a–z, 0–9, dot, underscore or hyphen. Capital letters are turned into lower case.
  Anything else says "Use 3 to 32 characters: a–z, 0–9, dot, underscore or hyphen, with no dot at the start or end."
- **Password**: "at least 12 characters". Keep it: a second device asks for this password, the code of your second
  factor and, last, your recovery key.

There is no display name here. Until you set one in Settings → Profile, people see your username.

**Create account** makes your keys on this device. The account itself is created on step 3.

### Step 3 of 6: Save your recovery key

![Step 3 of 6: "Save your recovery key", the key in thirteen groups of four characters, Print, Save as file, the box
to tick and I saved it](screenshots/gpui-onboarding-recovery-key.png)

"Shown once. You need it to add another device." The key is 13 groups of 4 characters. **Save as file** asks where to
save a small text file with the key (it starts in your Downloads folder), and dilla keeps no copy. Move it somewhere
safe off this computer and delete it here. **Print** opens the system's print dialog with one page: the key and the
name of the instance it is for. If printing cannot start, the step says "That did not work ({code}). Try again."; save
the key as a file or write it down instead. There is no copy button, on purpose: the clipboard is readable by other programs.

The key is the only way to get your account back or to add another device. If every device you use loses its data
and you do not have the key, the account and its history are gone, and the host cannot bring them back.

Tick "I saved my recovery key somewhere safe", then press **I saved it**. That creates the account on the instance
("Creating your account on {instance}…").

- If the username is taken, you are back on step 2 with "That username is taken. Try another." Other refusals bring
  you back to step 2 too, with the reason. The recovery key you were shown stays the same for the next try: choose
  another name and press **Create account** again. If you did not save it, press **Start over**: no account has that key,
  so Dilla does not ask, and the next **Create account** makes a new one. If you close the app here, you get a new key
  the next time too.
- **Back** throws the key away, and so does closing the app before **I saved it**: nothing was created, and the next
  visit starts at step 1.
- If no answer comes while the account is created, the step says "Dilla could not find out whether your account was
  made." Keep the key you saved and press **Try again**: Dilla asks the instance.
  - If the account was made, the sign-up goes on with it, and your key is the right one.
  - If the instance says that it does not know the account, you are back on step 2. Enter a username and a password
    again. The key stays the same.
  - You can also close the app. Connect with the same invite link later, and Dilla asks then.
- If the account was made and only the last part failed, the step says "Your account was made, but this device has not
  finished it yet." Press **Try again**. Nothing is lost, and you do not enter anything again.
- If it is not clear which of your tries made the account, Dilla tells you its name before it goes on: "Your account was
  made as {name}". Only one try counted. If your password is refused later, use the one from another try.
- **Start over** is also there while the account is in doubt or not finished. Use it if you no longer have the recovery
  key, if the instance is gone for good, or if another instance answers at its address. Dilla asks first, because only
  this device can finish the account. After you start over nobody can sign in to it, and its name may stay taken.
  If the app says "This instance has a window of its own.", open that window and start over there.

### Step 4 of 6: Add a second factor

![Step 4 of 6: "Add a second factor" with the choices Authenticator app and Passkey, the button Continue, and "Forget
this device" at the foot of the window](screenshots/factor-choose.png)

"Required for signing in on a new device." Choose **Authenticator app** ("A six-digit code that changes every 30 s")
or **Passkey** ("Touch ID, Windows Hello or a security key"), then **Continue**. The step is described in full under
[Second factor](#second-factor).

There is no way to skip this step and no way back to the key: the account exists now. If you close the app here, the
next time you open this instance it asks for the second factor before anything else.

### Step 5 of 6: Enter your code

![Step 5 of 6, "Enter your code": the QR code, the setup key with Copy, "Six digits. The app shows a new one
every 30 seconds.", the six code boxes, Verify and Back](screenshots/factor-app.png)

For an authenticator app: scan the QR code with the app on your phone, or type the setup key, then type the six digits
the app shows. The sixth digit sends the code; **Verify** does the same. Pasting the code works too. For a passkey,
your system's browser opens to make it and asks where to keep it, and you can name it ("Passkey name").
**Back** returns to the second-factor choice; it does not return to the recovery key.

### Step 6 of 6: You’re in

![Step 6 of 6: "You’re in", "Your account is ready.", "10 backup codes" with Copy, Print and Show, the box to tick and
Open dilla](screenshots/onboarding-done.png)

"Your account is ready." If the invite was for a server, a green panel says "{server} is waiting in #{channel}." Under it:
"Messages sent before another device joins are not shown there."

Under it are your backup codes: "Each backup code signs you in once if you lose your second factor. Keep them with
your recovery key." The list stays folded until **Show**; **Copy** and **Print** work either way. Tick "I saved my
backup codes somewhere safe"; **Open dilla** opens the app once the box is ticked. The codes are shown once; if you
close the app before you saved them, make new ones in Settings → Sign-in.

If the invite was for a server, you land in that server. The invite counts once: creating the account records the
use, and joining its server takes that recorded use, so an invite with one use left both creates the account and
joins you.
If the invite was for the instance only, the app shows "You are not in a server yet" with **Start a server**
([Start a server](#start-a-server)) and **Join a server**.

## 3. What "this device holds your key" means

Each device you add is a device of your account. When you sign up, the app makes a key for itself (a
"device" key) and keeps it in its own store for that instance, whose database key is in the operating system's
keychain (one per instance; see [Dilla desktop](desktop.md)). The messages of a text channel are
encrypted end to end between the members' devices (with an open standard, MLS, RFC 9420), and the instance stores and
forwards them encrypted. This device decrypts them and keeps a copy in that same store, itself encrypted with a key
that only this device can unwrap. The next time you open the instance in the app, it signs in with
its device key, without a password. (Nothing here has had an independent security review yet. Each device of
a contact is checked against that person's signed device list, but the first key this device sees for a person
is only "Not compared yet" until you compare safety numbers; see [section 10](#10-privacy-search-and-settings).)

What follows from that:

- **Removing the app's data** (deleting the profile folder, or the instance from "Your instances…") deletes this
  device's key and kept messages. You can add a fresh device with your password and recovery key, but messages from
  before it joins are not shown there, unless Sync was on, which brings your history back ([History backup and a new
  device](#history-backup-and-a-new-device)).
- **If only the key is gone** and the stored data is still there, the app says "This device can no longer
  open its saved data" and offers **Reset this device**, which, after "Reset this device?", deletes dilla's
  data for this instance so you can sign up again.
- **One window per instance.** Starting dilla again brings the running app forward; two copies never run on one profile.
- **Signed out by the server.** If the server no longer accepts this device, the app says "This device was signed out".
  Most often another device removed it in Settings → Devices & sync, but a server that was put back to an older copy of
  itself does not know the newest devices either. See [Devices](#7-devices). It says so while you use it too, and
  leaves the call you are in. **Forget this device** deletes dilla's data for this instance here; if you
  wrote something that was not sent, **Copy unsent text** copies it first.
- **The account was deleted.** "This account was deleted" means that the server said so. The account cannot be brought
  back, and nobody can sign in to it. What dilla keeps for this instance on this device stays until you press **Forget
  this device**, and **Copy unsent text** is there too.
- **The server was restored.** "This host does not know this device" means that the server was put back to an older
  backup, from before you added this device. Nobody need have removed it, and it may hold the only copy of your newer
  messages, so ask the people who run the host first. **Try again** asks the server once more.

## 4. The app

![The app: the server rail with Midgard Crew, the channels random and general and AFK, a conversation in #general,
the message field and the members](screenshots/gpui-shell-conversation.png)

From left to right:

- **The server rail.** It is 56 pixels wide. At the top is the messages tile, your direct messages ([Home and direct
  messages](#home-and-direct-messages)), and under it the **@** tile, your mentions ([Catching up](#catching-up));
  under a line come your servers, one tile each with its initials, and under them one dashed **+** tile, "add a
  server". The **+** opens "add a server" with two choices: **join a server**, where you paste a server invite ("A
  server invite, as a code or a link.") and press **Join**, and **new server** ([Start a server](#start-a-server)). A
  number on a server tile counts your mentions there, and the number on the **@** tile counts all of them. The rail
  has no settings button: settings are the button in the top bar.
- **The channel list.** The server's name with the **⌄** server menu beside it (**Server settings**, **Mute server**
  and the notification choices; leave server is at the end of the server's settings; see [Run your
  server](#run-your-server) and [Invite people](#invite-people)), and under it the channels, in
  [categories](#servers-and-categories), with a **+** at the top for people who may manage channels ([Add a
  channel](#add-a-channel)). Text channels open here. Voice channels sit in the same list ([One channel
  list](#one-channel-list)), and one click opens one to show who is there; a double-click joins it ([Voice, calls and
  media files](voice.md)). An unread channel has a badge, and mentions have their own count. Opening a channel marks
  it read, and the channel opens with a **New messages** line above the first message you had not read ([Catching
  up](#catching-up)).
- **The conversation.** The channel's name at the top, with **Threads** and **Members** buttons at the right ([The header](#the-header)), the messages, and the message field
  ("message #general") with **send**. Each message shows the author's display name, and the time. Click the author's name or
  avatar to open their profile card ([Members](#members)). A message is at most 4000 bytes; in the last 400 the field shows
  how many are left. While a message is on its way it shows "sending…"; one that could not be sent shows "not sent" with
  **retry** and **discard**. You can also send without a connection: the message goes when the connection is back. If you
  quit Dilla while it still waits for its channel, Dilla asks first, and the text is in that channel's message field the
  next time. If a message is refused in that time, its text is back in the channel's message field, and the app offers
  **Copy unsent text**. Its files are not kept: add them again.
- **The side panel.** The member list, a thread or the pins, in a column on the right while the window is wide.
- **There is no status bar.** The instance, the connection and the generation number are in [Settings →
  Diagnostics](#diagnostics). When the connection drops, a line at the top of the app says "Offline. Reconnecting…",
  or "Connecting to {node}…" while it comes back, and goes away when the link is back.
  At a start Dilla shows your servers and channels as they were the last time, until the server has confirmed them. If
  that takes longer than about ten seconds, a second line says so, and the message field of a server's channel says that
  sending waits. You can write and send: the message goes once the server has answered. In a channel that this device
  cannot read yet, the text is back in the message field if the server has not answered after about a minute. With files
  in the message, send is off until the server has answered. A dashed circle in place of the # means that Dilla does not
  know yet whether that channel is private.

![The app while the connection is down: a line under the top bar says "Offline. Reconnecting…" above the whole
app](screenshots/shell-reconnecting.png)

### Home and direct messages

The first tile of the rail (the messages glyph) opens your direct messages. The sidebar then lists
your direct messages instead of a server's channels, and the tile stays selected until you pick a server. A direct
message with unread messages has a dot in that list. A link to a direct message opens it with that tile selected too.
The **@** tile under it is your mentions inbox ([Catching up](#catching-up)).

Nothing you were sent goes away when its writer does, but the name does. A person whose account was deleted reads "a
deleted account", in direct messages and in a server's old messages. In a server, any other person who is not in it any
more reads "a former member". Both have a grey picture with a person on it, without initials. Somebody who joined a
moment ago can read "a former member" until the app has read the list of members again, which it does by itself.

In a direct message with a deleted account, the message box says "This account was deleted." and takes nothing: nobody
is left to read it. A group goes on as long as another account in it is there.

![Home: the messages tile selected and the list of direct messages, Mira with an unread dot and Björn](screenshots/dms-home.png)

### Servers and categories

Channels sit in categories. Click a category's name to collapse it, and again to open it. A collapsed category still
shows the channel you are in, channels with new messages and the voice channel you are in, so nothing you need is hidden.
Which categories are collapsed is remembered in this device only, not in your account. People who manage channels add a
channel to a category with the **+** at its right ("new channel in {name}"); make categories in server settings → channels
([Run your server](#run-your-server)).

![The channel list of Midgard Crew: lounge and general, then the category Boats with harbour and the category Raids
with loot, and AFK last](screenshots/shell-categories.png)

### The header

The top of a conversation has two buttons: **Threads** and **Members** with the number of members (named "Members, {n}").
In a channel the member list, and the number on **Members**, count only the people who can see that channel, so a
private channel lists only the people it is shared with.
Point at one, or Tab to it, to see its name and its shortcut. There is no row of icons and no **more** menu: pins and
**edit channel** are in the channel's row menu in the channel list, and search is the field in the top bar (Control+K).

![The Members button in the channel header with its name, Members, shown in a tooltip](screenshots/shell-header-tooltip.png)

A long conversation groups messages from one person within a few minutes under one name and time, and puts a divider at
each new day ("today", "yesterday", then the date). When you have scrolled up, "viewing older messages" shows with **jump
to present**; Control+End does the same.

### Desktop layout

![The app with the channel list dragged wider and the conversation narrower](screenshots/shell-panes-resized.png)

Drag the borders between the channel list, the conversation and the side panel to give a pane more room. The same
works with the keyboard: Tab to a border (it is named "resize the channel list" or "resize the side panel"), then
press Arrow Left or Arrow Right (1 rem a press, 4 rem with Shift), Home or End for the smallest or largest width, or
Enter to reset it. A double-click on a border resets it too. The border between the channel list and the conversation runs the full height of
the window, beside the call panel and your user panel as well, and you can drag it from anywhere along that line. The conversation never gets narrower than 24 rem. The
side panel has a border only while it is a column, which is when the window is at least 64 rem wide; narrower than
that it opens over the conversation. The widths are kept in this device only, not in your account.

### One channel list

![The channel list with a live voice channel: Lounge with five people nested under it, Sam LIVE, Björn muted, and
the call panel above the user panel at the bottom left](screenshots/voice-stage-group.png)

Text and voice channels are in one list, in the order the server gives them (and its categories). A voice channel has
a speaker icon. While people are in it, it shows how many, and the people in the call are listed under it, each with
small icons for what they are doing (muted, deafened, camera, screen share) and a ring around the avatar of whoever is
speaking. There is no separate "voice" section and no "active voice" list. One click on a voice channel opens it, and
a double-click joins it ([Voice, calls and media files](voice.md)). The server's "AFK" channel is in the list too,
always the very last row, below every category ([AFK channels](voice.md#afk-channels)).

### The user panel

The bottom left of the app is yours, across the rail and the channel list:

- your name and, under it, your status or custom status; while you are in a call it says where, for example "in harbour";
- **mute** and **deafen**. Outside a call they decide how your next call starts: press **mute** and you join muted,
  press **deafen** and you join deafened. In a call they act on the live microphone and on what you hear
  ([Mute, deafen and push to talk](voice.md#mute-deafen-and-push-to-talk)). Control/⌘+Shift+M and Control/⌘+Shift+D
  press them, in a call or out of one;
- there is no settings button here: settings is the button in the top bar;
- **your status**: a small dot on your avatar shows it. Click your name (or Tab to it and press Enter) to open the status menu and choose online, idle, do not disturb or invisible; there is no status select in the sidebar. It follows your account to your other devices. online
  becomes idle after ten minutes without activity on any of your connected devices (a status you chose yourself
  stays). On the desktop app, activity means using your computer, even with Dilla in the background, or being in a
  call; the app learns only how long ago the computer last had input, never what it was. A Bot shows online while it
  is connected. do not disturb stops desktop notifications and the ring sound on every device; messages, badges and the
  in-app banner for a call still show. invisible hides your status from other members, though not that you are typing
  or in a call. The member list groups people by role and shows who is online; offline and invisible people sit
  together at the bottom, and the headings of roles shown apart carry the role's colour.

While you are in a call, [the call panel](voice.md#the-call-panel) sits above the user panel, with the call's
connection, noise suppression, **leave**, camera and share screen. It stays there on the call's own stage too, where
the stage's call bar, along the bottom, has mute, deafen, camera, share and leave as well.

![The call panel in the sidebar while Ada reads #general: the link bars, "Voice connected" over "Lounge · 3 ms",
noise suppression and leave, and the camera and share screen buttons, above Ada's user panel ("in Lounge") with mute
and deafen](screenshots/voice-dock.png)

### Keyboard

| Key | What it does |
|---|---|
| Enter | Sends the message |
| Shift+Enter | Starts a new line in the message |
| Alt+Arrow Up, Alt+Arrow Down | Opens the previous or next channel, from anywhere in the app |
| Escape | In the message list: back to the message field. In a dialog: closes it |
| Tab, Shift+Tab | Moves between the regions: the server rail, the server's actions (each its own stop), the channel list, the border between the channel list and the conversation, the user panel (with the call panel above it, in a call), the channel header, the messages, the message field |
| Arrow keys | Move within the server rail (the messages tile, the @ tile, your servers, then add a server) and the channel list, which are one Tab stop each. On a border between panes they resize it ([Desktop layout](#desktop-layout)) |
| Ctrl+End | Jumps the open conversation to its newest message, from anywhere in the window except a text field (there it moves the cursor to the end of the text) |
| Control+K (⌘+K on a Mac) | Opens search across everything this device holds |
| Control+/ | Opens the same search (Control on a Mac too) |
| Control+F (⌘+F on a Mac) | Opens search on the open channel only |
| Control/⌘+Shift+P | Opens or closes the member list, beside a channel or a call's stage (unless you chose that key for Mute, Deafen or push to talk) |
| Control/⌘+Shift+T | Opens or closes the threads beside a channel, or the call's chat beside its stage (unless you chose that key for Mute, Deafen or push to talk) |
| Control/⌘+Shift+M, Control/⌘+Shift+D | Mute or unmute, deafen or undeafen: in a call, or before one to set how the next call starts ([Voice, calls and media files](voice.md#mute-deafen-and-push-to-talk)) |

Settings uses Arrow Up, Arrow Down, Home and End to move between sections; Escape closes it.
Settings → Keyboard lists the shortcuts as the design draws them: ⌘ stands for Control off a Mac (either works), and Esc
("Close a window") closes the topmost dialog, sheet or Settings.

Every step of the sign-up works with the keyboard alone: Tab to a field or button, Space ticks the
recovery-key box, Enter submits a step.

### Restarting

Close the app and come back: the app opens without the sign-up, with your servers,
your channels and the messages this device has received. They are read back from this device's storage,
not from the instance, and the newest 100 messages of a channel are shown first; **load earlier** shows more.
"nothing here yet. Messages sent before this device joined are not shown." is what an empty channel says:
a channel's history starts when this device joined it, unless a member's device shares the earlier messages with it
([History for new members](#history-for-new-members)).

### In December Dilla snows a little

From 1 December to 6 January, except on New Year's Eve and New Year's Day, snow falls over the desktop app and settles in a thin layer on the tops of things: the
message box, call tiles, link cards, attachments and code blocks, reactions, and avatars in messages and the member list. It never covers the top
bar or the server rail, and it never gets in the way of a click or the keyboard. Shake the window (drag its title bar
quickly back and forth) or move the pointer through a pile to brush the snow off; it falls and settles again. On
Wayland the system does not tell the app where the window is, so dragging cannot shake the snow off there. It works
on X11, Windows and macOS. On Wayland, brush the snow with the pointer or choose **Shake it off** in Ctrl+K (see below). With Reduce Motion on (Settings → Appearance →
Motion, or your system's setting) the snow is turned off entirely and the app looks as it does outside winter. Battery
saver, your own camera or screen share shown full screen, and a minimised window pause it, and an image or video shown
full screen is always on top of it.

You can switch the snow off in three places. **Seasonal effects** in Settings → Voice & audio → Sounds turns it off until
7 January. The snowflake button in the top bar, left of the bell (a tree at Christmas), does the same with one click and
turns it back on with another; it shows all season, on or off. The one notice that says "It snows in Dilla until 6 January." has a **Turn off**
button too. With Reduce Motion on, the top bar's button is hidden, and the notice then mentions only the sounds.

While it snows, press Ctrl+K (⌘K on a Mac) and choose **Shake it off** to knock the snow off the window's piles four
times in a row, without moving the window.

Two things you may notice: snow thrown off a wide card may sink into it for a moment before it fades, and the snow
on a box that scrolls away falls off over the next seconds.

### Holiday effects

On some holidays the season brings something of its own. Turn it off like the snow.

- **Christmas** (24–26 December): Santa hats on avatars and a string of lights under the top bar. Shake the window and
  some hats fly off, or move the pointer across a hat to knock it off; they come back by themselves.
- **New Year** (31 December – 1 January): confetti and silent fireworks instead of snow. The snow piles are thrown off at midnight. The confetti settles on the same
  tops of things as the snow does, and shaking the window or moving the pointer through it throws it up again.

## 5. When something is wrong

### You are no longer a member

If you were removed from the server while the app was open, the app moves to your first other server and shows "You
are no longer in {server}." ([What a removed person sees](#what-a-removed-person-sees)). Ask whoever runs the server
for a new invite. Once you have joined again, restart the app: the channel opens again and new messages arrive.
Messages sent while you were out are not shown.

### A message could not be read

A message this device could not decrypt is shown as "This message could not be read on this device." with
a short code (for example `E_CORE_MLS`) instead of its text. Nothing in this version can recover it.

### Other messages

| The app shows | What to do |
|---|---|
| "That did not work ({code}). Try again." | Try again; the code in brackets says what failed |
| "This server needs a newer client. Update the app." | The instance was upgraded past this app: update the app |
| "Dilla could not start" | Restart the app |
| "Too many attempts from this network." | Wait as long as it says, then try again |

## 6. Use your account in a second device

Dilla on another computer is a new device of your account. You need your password, your second factor (a code, a
passkey or a backup code) and the recovery key you saved at sign-up. Sign-in has four steps, in this order: your
username and password, then your second factor, then your recovery key, then done. The recovery key comes last on
purpose: the password and the code say who you are, and the key is what adds this device to your account, so nothing
is added until you give it. The key is never written to the app's storage.

On the new computer, open the instance from "Dilla - your instances" and choose **Already have an account? Sign in**
under the Continue button of [step 1 of the sign-up](#step-1-of-6-join-with-an-invite).

### Step 1 of 4: Sign in to {instance}

![Sign-in step 1 of 4: "Sign in to dilla.test" with the fields Username and Password, Continue, and "Have an invite?
Create an account"](screenshots/sign-in-form.png)

"Use your dilla username and password." **Continue** checks them ("Checking…"). A wrong pair says "That username and
password did not work." **Have an invite? Create an account** goes back to the sign-up. A window that is not yet tied
to one instance asks for the instance's address above the username.

When the instance offers them, links under the password take another way in, each through your system's browser:
**Sign in with a passkey** signs in with a passkey instead of the password (it goes on to the recovery key, or to the
code when the passkey did not check that it is you), and **Sign in with your identity provider** ("Finish signing in
in your browser…") uses the instance's identity provider.

An account that has no second factor (one reset by the operator, or an older one) goes from step 1 to the recovery
key, as step 2 of 3, and is then asked to add a second factor; see [Second factor](#second-factor). There is no skip.

### Step 2 of 4: Enter your code

![Sign-in step 2 of 4: "Enter your code", "Six digits from your authenticator app.", six code boxes, "Use a backup
code", Verify and Back](screenshots/sign-in-factor.png)

For an authenticator app: "Six digits from your authenticator app." Type or paste the code; the sixth digit submits
it, and **Verify** does the same. A wrong code sends you back to step 1 with "That code did not work. Sign in again
with a fresh code.", because the instance has used up that login; type the password again and then a new code. A right
code goes on to the recovery key. If the account also has a passkey, **Use a passkey** is offered beside **Use a
backup code**.

For an account whose factor is a passkey, step 2 is "Use your passkey": "This account signs in with a passkey. Your
browser asks for it when you continue." The button is **Use passkey**, and your system's browser opens for it. A
passkey from another account says "That passkey belongs to another account." Choose the right key, your app code or
a backup code. If the passkey did not check that it is you, the screen asks for your code as well: "This passkey did
not check that it is you, so {instance} also asks for your code." A passkey the instance does not know says
"{instance} does not know this passkey. It may belong to another account or another server."

**Use a backup code** replaces either with one of your backup codes: "Type one of the backup codes you saved when you
added your second factor. Each code works once." The app keeps the code until the key step and does not use it up
before: it is checked, and spent, when you give the recovery key. A backup code does not replace the recovery key. A
code that did not work says "That backup code did not work. Sign in again and try another one." and takes you back to
step 1. **Back** returns to the code or the passkey.

### Step 3 of 4: Add this device

![Sign-in step 3 of 4: "Add this device", a recovery key typed into the Recovery key field, "52 of 52 characters"
and Add device](screenshots/sign-in-key.png)

"This device is new. Paste your recovery key to read your conversations here." Spaces and hyphens do not matter. The
line under the field counts what you typed ("{n} of 52 characters"); **Add device** works once it reads 52 ("A
recovery key has 52 characters."). A key of another account is refused once the instance has answered, and this step
shows again with what you typed and "This is not the recovery key of this account. Check every character." Adding
the device says "Adding this device to your account…".

If you type a backup code here, the step recognises it: "That looks like a backup code, not the recovery key. This
step needs the 52-character recovery key you saved when you created the account." A backup code is not the recovery
key ([Backup codes are not the recovery key](#backup-codes-are-not-the-recovery-key)).

You have five minutes from the second factor to give the key. If reading it off paper takes longer, the sign-in runs
out: "Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again." You land on step 1, and
nothing was used up, not even a backup code.

### Step 4 of 4: You’re in

![Sign-in step 4 of 4: "You’re in", "This device is now one of your devices." and Open dilla](screenshots/sign-in-done.png)

"This device is now one of your devices." **Open dilla** opens the app. A device that signed in with the recovery key
brings your history back from your backup ([History backup and a new device](#history-backup-and-a-new-device)). Without
the key, a device sees new messages, not what was said before it joined.

### If the sign-in stops

| The app shows | What it means and what to do |
|---|---|
| "This is not the recovery key of this account. Check every character." | The key is wrong (a typo, or another account's key). Correct it and continue. If you are sure of the key, the backup on the instance may be damaged: ask whoever runs it |
| "Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again." | The five minutes after the second factor ran out while you read the key. Sign in again from step 1; nothing was used up |
| "Someone else is signing in to this account. Change your password from a device you still have, or ask the operator." | Another sign-in with your password took this device's place before it was added. If that was not you, someone else has your password: change it in Settings → Sign-in on a device you still have, or tell whoever runs the instance. Meanwhile your other devices keep working, and a device that signed in with the password alone cannot read anything |
| "The account’s devices changed while you were signing in. Sign in again." | Another of your devices changed the account's devices meanwhile. Start again from **Already have an account? Sign in** |
| "This account already has as many devices as {instance} allows. Remove one in Settings on another device first." | Remove a device in Settings → Devices & sync on a device you still have, then continue |
| "Too many sign-in attempts. Try again in {seconds} s." | Wait that long, then continue |
| "This device cannot use passkeys here. Use a backup code instead, or sign in from a device that can." | The account's factor is a passkey and this device cannot use one at this address. Type a backup code, or use another device |
| "This account has no recovery data on {instance}. It was created before recovery existed, and its first device has not been online since. Open it there first." | Open dilla on the account's first device and let it connect; then sign in here again |
| "This account’s backup on {instance} is missing or damaged. Your key is not the problem. Open Dilla on the device you added last and let it connect, then try again. If that does not help, ask whoever runs {instance}." | Do what it says, then sign in here again. Only the device that made the last change to the account’s device list can mend a damaged one: that is the device you added last, or, if you removed a device after that, the one you removed it with. If that device signed itself out or is gone, no device can: ask whoever runs the instance |
| "The connection dropped. Check it and try again." | Check the network and continue |

## 7. Devices

Open **settings**, then **Devices & sync** under **Account**. "Every device that holds your keys, and what follows you
between them." The page has **This device**, **Other devices** and **Sync**, the switch for [Sync](#sync). Each row is a device, named by the name you
gave it or, without one, by the first eight characters of its id. Under the name, this device's row says "this device
· active now · {id}" and carries the tag "this device"; another device's row says when it was last active and its id,
for example "active 2 days ago · 8b20ce". The id stays on every row, because a name is held by the server and can be
changed there. "not yet in the device list" marks a device that signed in with your password but was never added;
"removed" marks one that was removed. **Rename** is a button on each row, and in its menu too (right-click, a long press, or Shift+F10). With the keyboard,
Tab to the row's actions and press Enter.

![Settings → Devices & sync: under This device, "Dilla on Linux" with the tag THIS DEVICE, "Active now" and its id, Rename and Sign out; under Other devices, "Ada's laptop" with its id, Rename and Remove; then Sync, off](screenshots/user-settings-devices-named.png)

- **remove** on another device: "Remove this device?" "The device is signed out everywhere and leaves every
  conversation. Enter your recovery key to confirm." **Remove** does it. A wrong key says "This is not the
  recovery key of this account." A device that is "not yet in the device list" is removed without the key:
  "This device signed in with your password but is not in the device list, so it cannot read anything.
  Removing it needs no recovery key."
- **rename**: every device that is not removed has one. "Name this device" starts this device on a suggestion such as
  "Dilla on Linux" and another device on its current name. Under the field, "The server can change it, so check a
  device by its id before you remove it." and a quiet line "The server can read this, like your display name."
  **Save** stores it (up to 64 characters), and saving an empty field clears the name. A named device shows its name,
  with the first six characters of its id on the line under it, and the remove dialogs show the name and the first
  eight. Your other devices see the new name the next time they open Devices.
- **Sign out** on this device's row: "Sign out and remove this device?" "This device is removed from your account
  and its data here is cleared. You can sign in again later with your password and recovery key. Enter the key to
  confirm." **Sign out** removes it and returns to the first screen.

![The dialog "Sign out and remove this device?" with the Recovery key field, "0 of 52 characters", Close and Sign
out](screenshots/user-settings-devices-sign-out-named.png)

**If the recovery data is not yours.** If the instance holds recovery data that this account did not make, your
recovery key does not work: adding a device fails, and so does removing a device with the key. A red warning then stays
above the conversation and at the top of **Devices & sync**: "The recovery data stored for this account on {instance}
is not this account’s. Your recovery key will not work until the people who run this host reset it. Keep the devices you
have signed in." It cannot be dismissed; **Open devices** goes to this list. While it stays, the questions for removing a
device with the key and for signing out this device show the same text in place of the key field, and their button does
nothing. Keep using the devices you have, and ask whoever runs the instance to reset the account's recovery data. On each
device the warning ends the next time it connects after that.

**If a device you don't know uses your account.** Your own devices are checked like a contact's. If a device in
one of your conversations uses your account but is not on your device list, a red warning stays above the
conversation: "A device that is not on your device list is using your account in some
conversations. Sending is paused there. Remove it in Devices." If it presents a different identity for your
account: "A device using your account under a different identity is in some of your conversations. Sending is
paused there. Open Devices and remove any device you don’t recognise." Neither can be dismissed; **Open devices**
goes to this list. There is nothing to compare for your own account: the warning ends when that device is removed.
If you changed your account's identity key from another device, a device still on the old key must sign in again
(section 6).

## 8. Badges, direct messages and notifications

![Mira in #general: the channel loot under Raids shows "1 new"](screenshots/notify-unread-badge.png)

A channel with unread messages shows how many are new ("1 new"), and mentions have their own count. A server's tile in
the rail shows a count only for mentions. A direct message with unread messages has a dot in the direct-message list
([Home and direct messages](#home-and-direct-messages)). The **@** tile carries the number of unread mentions across
all your servers and direct messages. Opening a channel or a
direct message marks it read, and the bold row and the unread count clear. Your own messages, from any of your devices, never count as unread. With
[sync](#sync) on, reading on one device marks it read on your others too; without it, read state stays on each device.

### Catching up

- **New messages.** When you open a channel or a direct message with unread messages, a line "New messages" sits above
  the first one you had not read.
- **Jump to first unread.** A pill "Jump to first unread" appears while the line is out of sight; press it, or press
  **Shift+Page Up**, to go there.
- **Mark unread.** A message's menu has **mark unread**: the conversation counts as unread from that message on. It is
  in a thread reply's menu too.
- **Threads.** Each thread has its own unread count and stays unread until you open it. A channel's unread count counts
  top-level messages only; its mention badge includes mentions inside its threads.
- **Mentions.** A reply to one of your messages counts as a mention.
- **The @ tile and the mentions inbox.** The **@** tile in the rail shows the number of unread mentions across your
  servers and direct messages. It opens the mentions inbox, newest first, 25 at a time (**Show older mentions** loads
  the next page). Opening a mention opens its channel or thread, at the message, and reads it.

![The mentions inbox: the @ tile selected, mentions from #general and a direct message, the newest first](screenshots/activity-inbox.png)

![A channel with the New messages line above the first unread message](screenshots/messages-new-divider.png)

Under the direct-message tile, choose **message someone** ("Pick a member of this server."), choose **message** next
to a person and write. A direct message someone else starts appears at once. Direct messages stay
reachable when you are in no server, or when a server did not load: the direct-message tile is still
there. Starting a new one needs a server, because the list of
people comes from it.

![A direct message with Mira: her name, @mira and her status in the header, the conversation, and the message field
with GIF](screenshots/dms-conversation.png)

**Group direct messages.** In the picker, choose several people (Space, or a click, ticks a row; "{n} chosen" counts
them) and press **Start group**. A group holds up to 25 people, you included, and its members are fixed when it is made.
It is named after its members, "A, B, C +n" when the names do not fit.

![The direct-message picker with two people chosen and Start group](screenshots/dms-picker-group.png)

Settings → **Notifications** ("What reaches you, and how.") has a list to pick a server from, and for that server
"Notify me for" with **All**, **Mentions** or **Nothing**; **@everyone and @here** ("Notify when someone allowed to
use them"); **Desktop notifications** on this device, which says "Blocked by the system. Allow notifications for dilla
in the system settings." while the operating system blocks them. **Call sounds** (joins, leaves, shares and cameras)
and **Ring for calls** (silent while your status is do not disturb) moved to Settings → **Voice & audio**, where your
speakers are chosen. A channel's own notify mode is in its row menu in the channel list. A muted channel still shows
its mention badge ([Notifications for a server](#notifications-for-a-server)).

What raises a notification, what it says and what a click does are in
[Notifications](desktop.md#notifications) in the desktop guide.

![Settings → Notifications: under Servers, Midgard Crew set to Mentions and @everyone and @here on; under This device, Desktop notifications blocked by the system; and the line that call sounds and ringing moved to Voice & audio](screenshots/notify-settings.png)

## 9. Saying more

A message can be edited, deleted, answered, reacted to and pinned, it can mention people, and it can carry images
and files. This works the same in channels and in direct messages.

### Times and dates

The time beside a message is always 24-hour, such as 20:27, whatever your computer's region says. Date dividers, and
other dates and times in the app such as a ban's or the Bot's status times, follow your system's region and language,
and those times are 24-hour too. The desktop app reads the system region from the operating system.

### The message toolbar

![Mira's view of #general with the toolbar on her own message: react, reply, reply in thread and more
actions](screenshots/messages-conversation-actions.png)

Point at a message, or move to it with the keyboard, and its toolbar appears ("actions for this message"): **react**,
**reply**, **reply in thread** and **more actions** (⋯), which holds **pin** (**unpin** on a pinned message) and, on
your own messages, **edit** and **delete**, and last on other people's messages **report** ([Reporting a
message](#reporting-a-message)). A change shows once it has gone through; until then the message says
"saving…", and a change that could not be made says "not saved" with **retry** and **discard**. All of this works in
direct messages and in threads too, except that a thread reply has no **pin** and no **reply**.

### Edit

![Mira's last message open for editing, with "escape to cancel · enter to save", cancel and save under
it](screenshots/messages-edit.png)

**edit** opens the message in place ("edit your message"); Arrow Up in an empty message field does the same for
your last message. Enter saves, Shift+Enter starts a new line, Escape cancels ("escape to cancel · enter to save").
An edited message shows "edited". Only the latest version is shown; there is no history of earlier ones. An edit
never notifies anyone, even when it adds a mention. You can edit your messages from any of your devices, and
nobody else can edit them.

### Delete for everyone

**delete** asks first: "Delete this message?" "It is removed for everyone in this conversation, with its reactions
and files. Copies someone already saved stay with them. This cannot be undone." **Delete** removes the message
from every device in the conversation, also from devices that come online later, and the instance deletes its copy
of the message and the message's files. Where the message was, the conversation shows "message deleted". A delete
cannot reach a copy that someone saved or a screenshot someone took. The app you deleted from asks the instance to
delete its copies. If it can no longer do that, because you left the conversation, were kicked or banned, can no
longer see the channel, or signed that device out first, the encrypted files stay on the instance, and its copy of the
message stays until the instance's retention removes it. If you get back into the conversation, the app asks again,
unless that device was signed out in between.

Only the author can delete a message this way. In a server channel, a person who holds **manage messages** in that
channel, from a role or from the channel's own settings ([Moderation permissions in a
channel](#moderation-permissions-in-a-channel)), can remove someone else's message: **remove for everyone**, among the
message's actions, asks "Remove this message for everyone?" and for a reason, which it needs. The dialog says what
happens to the message's files. "Copies someone already saved stay with them. This cannot be undone." It also shows the
start of the message, so that you see it is the right one. If the message is removed meanwhile, its words leave the
dialog, and nothing is left to remove. Those words are shown there only: they are not sent to the moderation log. If
the author edits the message while the dialog is open, **Remove** removes nothing the first time: the dialog shows how
the message reads now and asks again. The app offers it only on messages whose author's highest role is below the
remover's, and the **/delete** command refuses the others too. The server checks both the permission in that channel
and the roles again. The message is hidden for everyone at once, and the remover's app then takes its files off the
server too. If the connection is lost in between, or the server refuses it, the app tries again each time it connects,
for seven days. After that, or if the remover signs out or loses the channel before it is done, the files stay on the
server until the author's app connects and removes them. If it never does, they stay. A file that somebody other than
the author uploaded stays. One that another message of the same person in the channel still shows waits until that
message is gone too, and the seven days start then. On a server older than 0.7.0 the files leave when the author's app
next connects, if the author can still see the channel. If the author was kicked or banned, left, or signed that device
out before then, the encrypted files stay on such a server. They also stay for a removal that the author's app already
knew of before it was updated to a version that does this, and when the message was removed before the author's app had
learned that it was sent (the connection was lost just then). The reason goes to the moderation log when the server has
the Bot. Without one a reason would not be kept anywhere: the dialog says so and asks for none. What it said when you
pressed **Remove** holds, even if a Bot comes later. A reason holds about a thousand letters; the dialog says how much
room is left when little is. Once the message is removed the dialog says so at once, and then, on a line below, when your
reason is in the moderation log. You need not wait for that: press **Done** and the app goes on sending it. The app holds the reasons of the newest 32 removals until the Bot has taken them; an
older one is lost.

![The box between the conversation and the message field: "Your reasons for 4 removals are not confirmed in the moderation log", and a row for each message or its files with Try again, and Dismiss where Dilla does not know](screenshots/messages-remove-reasons.png)

If a reason has not arrived when you have closed the dialog, a box between the conversation and the message field says
so while the app stays open. Dilla goes on sending the reason also after a restart, when the box is gone. The box names
each message by its author and time; a removed file is "A file in {author}’s message from {time}", without its name.
**Try again** sends the reason once more, and a second copy is not kept. When the answer was lost on the way, the row
says "Dilla does not know whether it arrived" and also has **Dismiss**, which puts away that line only: the message
stays removed, and Dilla still sends the reason when it can. When there is nothing more to try, because the log did not
take the reason or the server keeps no log, the row says why and has **Done**.

Removed for everyone is not gone everywhere. Copies someone saved stay with them. And if somebody reported the message
before you removed it, the report keeps the message as it was reported, and the people who run the host can still read
it there. An open report stays. From server 0.7.0 a closed one is deleted 90 days after it was closed. See [If you run
the host: Reports](#if-you-run-the-host-reports).

If the server refuses, nothing is removed: the question stays open with your reason in it and says
why. When the message is already gone, there is nothing left to ask, and it only closes.

Where the message was, everybody then sees "message removed by a moderator", and a reply to it says the same of the
original. The app says so only when this device checked the signed removal: it knows who signed it, and has the server's
word that they were allowed to. If it could not check who signed, it says "message removed. This device could not check
who removed it." and names no moderator. A message that its author deleted says "message deleted", and so does one that a
moderator removed when the app does not know that: when the server did not pass the removal on, or when this device learned
of it with a version of the app from before this one.

![The dialog "Remove this file for everyone?" over #general: the file's name and size, that saved copies stay, the field "Reason (required)", what the moderation log keeps, Cancel and Remove](screenshots/messages-remove-file.png)

**One file.** Whoever can remove a message for everyone can also remove one of its files and leave the rest (server
0.7.0 or later). Press **more actions** (`⋯`) on the file, right-click it, or focus it and press the menu key or
Shift+F10, and choose **remove for everyone**. In an image's full-size view the button is beside **Save**. The app asks
"Remove this file for everyone?" and handles the reason the same way as a message's; the file's name is not in
the moderation log. The file is then deleted from the server, stops playing wherever it plays, and the message says "file
removed by a moderator" in its place, for everyone, also on devices that come online later. If a device could not check
who removed it, it says so and names no moderator. While a device cannot tell whether a file was removed, it does not
show it. A file that somebody other than the author uploaded, or that another message of the author in the channel still
shows, cannot be removed by itself, and the app says which of the two it is.

If the app cannot tell what the server did (the answer was lost on the way, the server was too busy or had an error,
or it wants your second factor first), the app says "Dilla could not confirm whether the message was removed."
and offers **Check again**. That sends the same removal again, so nothing is removed twice. If it went through, now or the
first time, the app says so and sends the reason on. If the server refuses it, the question comes back and says why,
and you can remove the message again. The app also checks by itself the next time it connects, and **Check again**
then tells you what it found. If too many of your removals still wait for an answer, the app sends no more:
"Too many of your removals still wait for the server’s answer, so this one was not sent. Dilla checks them each time
it connects. Try again after that."

### Replies

**reply** puts "replying to {name}" and the start of that message above the message field; **cancel reply** or
Escape takes it away. The reply is shown with a line that names the original's author and its first words.
Selecting that line ("go to the original message") scrolls to the original and highlights it for a moment (with
reduced motion, an outline instead of the animation). When the original is further back than what is loaded:
"The original message is further back. Load earlier messages to reach it." When this device never had it or
cannot read it: "the original message cannot be shown here". When it was deleted: "the original message was
deleted".

### Formatting a message

A message can use a few markdown marks. They are shown when you read the message; the box where you write, and
the editor, always show what you typed.

- `**bold**`, `*italic*` or `_italic_`, and `~~struck through~~`.
- `` `code` `` inside a line, and a block between two lines of three backticks. Write the language after the first
  three, as in `` ```rust `` or `` ```python ``, and the block is coloured; [the desktop
  guide](desktop.md#what-the-app-does) lists the languages.
- `> ` at the start of a line makes a quote.
- A web address that starts with `http://` or `https://`, or an email address written `mailto:name@example.com`, becomes
  a link. It shows the address it opens (a name with letters outside a to z is shown in its `xn--` form, so a lookalike
  cannot pass for the real site) and opens outside dilla, in your system's browser. dilla never loads the page by itself. A `mailto:` link is the
  bare address; anything after a `?` is not linked.
- A line that starts with `#`, `##` or `###` and a space is a heading; `####` and deeper show as `###`.
- A line that starts with `- ` or `* ` is a bullet, and one that starts with `1. ` is a numbered item. A list can
  nest one level (indent the inner line).
- A table is a header row, a row of `---` marks, and rows below, with the cells split by `|`. Marks work inside a
  cell. A table wider than the message scrolls sideways inside it, and you can scroll it with the arrow keys when it
  has focus.
- `[text](address)` shows the text as a link with the address's site beside it in a muted colour, and opens like a
  plain link. Only `http://`, `https://` and `mailto:` addresses become links.
- A backslash before a mark (`\*`) shows the mark as it is. A mark that is never closed is shown as typed.
- Anything else stays as typed, including raw HTML and `![image](address)`. Other kinds of address, such as
  `javascript:`, are never links.

Screen readers hear a heading as a heading with its level, a list with its item count, a table cell with its
column header, and a link as "text, site".

Mentions still work inside bold or a quote, and not inside code.

### Emoji

The **emoji** button in the message field, and **react** on a message, open the picker. The arrow keys move through it,
Enter picks, Escape closes and puts the focus back where it was.

![The emoji picker: search, a category bar, the grid, and the focused emoji's name and shortcode](screenshots/emoji-picker.png)

- **Search** takes what you type, by name or keyword ("party" finds the party popper). The picker says how many it found,
  or "No emoji found".
- **Categories.** **Recent** comes first (the last 32 you picked), then **Server emoji** (the server you are in), then
  Smileys and emotion, People and body, Animals and nature, Food and drink, Travel and places, Activities, Objects,
  Symbols and Flags. Recent shows a server's own emoji only in that server.
- **Skin tone.** The button beside the search field sets one tone, from Light to Dark or No skin tone, for every
  emoji that has tones. It is remembered, and follows you to your other devices when Sync is on, like your recent emoji.

![The emoji picker with a skin tone chosen beside the search field, and the Recent, Server emoji and Smileys groups](screenshots/emoji-picker-tone.png)

**Shortcodes.** In the message field, type `:` and two letters of a name, like `:smi`, and a list offers up to eight
emoji, the server's own first. Arrow Up and Arrow Down move, Enter or Tab inserts, Escape closes. A whole `:smile:`
turns into the emoji when you type the closing colon, though not inside code.

![Typing :pa in the message field: the list offers the server's own :party: first, then the partying face and six more](screenshots/emoji-shortcodes.png)

**Custom emoji.** A server can have its own emoji. Pick one from **Server emoji**, or type `:name:`, and it is drawn in
the message at the size of the text (larger when the message is only emoji), and in reactions. An animated one plays
when you point at its message row, and shows its first frame under Reduce Motion. Where a person cannot see it, it says
what happened: "Custom emoji from another server", or "This emoji was removed", with its name. Server emoji work in that
server only, and not in direct messages. The server stores them encrypted and never sees a link.

![A message with two of the server's own emoji in it](screenshots/emoji-custom-in-message.png)

To add and remove them, see **Emoji** in [Server settings](#server-settings).

### Spoilers

Put `||` on both sides of text on one line, like `||the butler did it||`, and it is hidden in the message: a plain block
with no text. Click it, or Tab to it and press Enter or Space, to reveal it (for the rest of this session). Formatting, mentions and emoji work inside it; a link inside only opens once the spoiler is shown. Where a
message is quoted or summarised, such as a reply line, a notification, a search result or what a screen reader reads
aloud, hidden text shows as "spoiler". Copying a message keeps the `||` marks. A backslash before a bar (`\|`) shows it as it is.

![A message with a spoiler hidden](screenshots/spoiler-hidden.png)

![The same message with the spoiler revealed](screenshots/spoiler-revealed.png)

### Link previews

A link preview is a small card under your message with the page's title, a short description and a small picture.
**It is off by default**, per device: turn it on in **Settings → Privacy → Link previews**.

With it on, when you paste or write a plain `https://` link, a card appears above the message field after a moment,
with an **x** ("Remove preview") to drop it. Send does not wait: a card that is not ready goes without it. At most two
cards go with a message. A link written as `[text](address)` makes no preview, nor does a link inside code or a spoiler,
a link to your own server, or an address that is not a public website.

![The message field with a preview card above it and its x](screenshots/link-preview-draft.png)

![A sent message with its preview card](screenshots/link-preview-card.png)

**Who opens the page.** Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it:
the people who read your message, and the server, never open the link for the preview, and a card they receive is
drawn from the message alone. A card shows only while its link is still in the message, so an edit that takes the
link out hides it. Click the card to open the link in your browser; right-click it for **Open link** and **Copy link**.

### Reactions

**react**, or **add a reaction** under a message that already has reactions, opens the emoji picker ("Pick an
emoji"); see [Emoji](#emoji). Each reaction shows its emoji and how many people chose
it; yours is highlighted, and selecting it again takes yours back. Each person counts once per emoji, whichever of
their devices they use. A server's own emoji work as reactions too, and show in the server's picker.

![A message with the reactions 👍 5 and 🎉 1; the pointer rests on 👍 and a tooltip shows three faces and "You, Sven
and 3 others reacted with 👍"](screenshots/reactions-who-reacted.png)

**Who reacted.** Point at a reaction, or tab to it, and a tooltip names who chose it: "Mira reacted with 👍", "Mira
and Ana reacted with 👍", or "Mira, Ana and 3 others reacted with 👍". You come first, as "You", when you reacted.
The tooltip is large, with faces and a sentence that are easy to read. It lists at most three people. A screen reader reads the same with the reaction: "👍, 5 reactions, Mira, Ana and 3
others".

### Pins

![The dialog "Pinned in #general": "A pin shows while the person who pinned it may pin in this channel.", Mira's
packing list, "pinned by Mira", go to message and unpin, and Close](screenshots/messages-pins.png)

**pin** pins a message for everyone in the conversation, and it shows "pinned". **pinned** in the channel's row menu in the channel list
opens "Pinned in #{channel}": each pinned message with its author, its
time, its first words and "pinned by {name}", with **go to message** and **unpin**. With nothing pinned it says
"Nothing is pinned here yet." While the list loads it shows placeholder rows, and if it can't load it says so with **Try again**. In a channel, who may pin follows the pinner's current right ([Pins, @everyone and @here](#pins-everyone-and-here)); the
list says who pinned each one.

### Mentions

![The message field with "see you @b" typed and the list headed Members offering Björn
(@bjorn)](screenshots/messages-mention.png)

Type `@` and the first letters of someone's username or display name: the list ("people to mention", headed
Members) offers up to
eight members who match and, in a channel, "everyone in this channel". Arrow Up and Arrow Down move, Enter or Tab
picks, Escape closes the list. Typing a member's whole `@username` works too. The message carries the person, not
the text you typed, so it always shows their current name. A message that mentions you is marked, counts in the
mention badge and notifies you as your notification settings say (section 8). `@everyone` mentions everyone in the
channel; typing `@here` does the same (the client does not know who is online, so it offers no separate entry);
direct messages offer neither. A mention of a role shows as the role's name and counts as a mention of you once this device has loaded the
server's member list ([Role mentions](#role-mentions)). A mention of a person is a button: click it, or Tab to it and press Enter, to open
their profile card ([Members](#members)); role mentions and @everyone are not.

### Images and files

![Björn's message "the map from saturday, coffee stain included" with an image and the file card of loot-list.txt
(39 B · TXT) with its save button](screenshots/attachments-cards.png)

**attach files** next to the message field, dropping files on the conversation ("Drop to attach", "Up to 10 files, 25
MB each.") or pasting them into the message field adds them to "files to send". Each file goes through "reading",
"preparing", "uploading" and "ready", or shows "failed ({code})"; **remove {name}** takes it off the list. A message
carries at most ten files ("A message carries at most 10 files."), each at most 25 MB (26,214,400 bytes) in a device.
A message with the largest files and link previews can be too large for the server to accept; the send then says "This
message is too large to send. Send fewer files or remove a link preview." An oversized card says “Over 25 MB” and the
toast says “Files over 25 MB can’t be sent”. The message goes when its uploads are ready, with or without text.
Pressing Send while an upload is pending shows “Waiting for uploads to finish”. Failed cards stay visible; remove one
and attach the file again to retry. They do not stop your text and ready files from being sent. Files are uploaded as
soon as you add them and become part of the conversation only when the message is sent; a file that is never sent is
removed by the instance after a while (after 24 hours, unless the instance is set otherwise). If a file you attached
is no longer on the server when the message is sent (an upload left for more than a day), the message says so and
offers only discard; attach the file again.

Pictures, videos and sounds are sent without the place they were taken: the app takes that, the camera and its serial
number, the date, titles and comments out of the file before it is encrypted, and the name of your screen out of a
screenshot's colour profile. A song loses its title, artist and cover, and a film its subtitles, since some cameras write
their position there. This is done for JPEG, PNG, WebP, GIF, HEIC and AVIF pictures and for MP4, MOV and M4A files. The
picture and the sound themselves are not changed; what is needed to show them right, such as the direction a photo is
turned and its colours, stays. A JPEG photo with an HDR, depth or motion part goes out as the plain photo. The file on your
device stays as it is.

What stays: the app cleans the file around the picture and the sound, not the coded picture or sound itself. A few cameras
also write the date or the place in there, and that stays, as does what can be seen or heard. The file's name is sent too.
Any other file goes out as it is, with all it says of itself: PDFs and other documents, RAW and TIFF photos, WebM videos,
MP3 and other sound files, and a picture or video that is damaged, locked or built in a way the app does not know. A video
in fragments, one made of JPEG pictures (Motion JPEG) and one with notes of the program that made it in its coding are
cleaned in part only. A 3D or 360° video goes out as a flat one. When a picture
or a video goes out with some of this in it, the app says so where the files
wait to be sent; you can send it all the same.

PNG, JPEG, WebP and GIF images show as a small preview made by the sender's app ("open {name}"). An image of up to
10 MB then sharpens in place: once its card is on screen, the app downloads the whole file and shows it at the card's
size (its middle, for a very wide or tall one), and the card does not move; the preview shows until the sharp picture
is ready, and at most two cards download at once. A larger image, or one of more than 24 megapixels, keeps the small
preview until you open it; a GIF follows its own rules (below). Audio and
video files of the common types play in the conversation with **play {name}** ([Audio and video
files](voice.md#audio-and-video-files)). Every other file, SVG included, shows as a card with its name, its size and
**save**.

A GIF plays in the conversation, only while it is at least half on screen; with reduced motion it stays still until
you open it, and a GIF that is standing still carries a small "GIF" mark.

![map.png open full size, with its name and size, Save and Close](screenshots/attachments-lightbox.png)

Opening an image shows it full size: **previous image** and **next image** (Arrow Left and Arrow Right) move between
the images of the same message, **Save** saves it, **Close**, Escape or a click outside the picture closes it. A
received file over 25 MB shows "too large to open here"; one that could not be opened shows "Could not open this file. Try again.".
The app downloads a file each time you open or save it (and an image of up to 10 MB when its card first shows) and
keeps no copy of opened files on disk; the small previews come with the message. When a message with files is deleted,
its files are deleted from the instance too, as long as its author's app can still ask for it ([Delete for
everyone](#delete-for-everyone)).

### GIFs

When the server's managers have entered a Giphy key (server settings → Emoji & GIFs), a **gif** button
(named "add a gif") sits next to **attach files** in that server's channels. It opens a small picker above the message
field: type to search (or leave it empty for what is trending), use the arrow keys or Tab to move over the results, and
press Enter, Space or click to pick one. **more** loads the next page. The search row says "Search Giphy" with "VIA GIPHY" beside it. Escape closes
the picker and puts focus back on the **gif** button.

The results are a grid of three columns , each GIF shown whole at its own proportions, so tall and wide ones sit
side by side without being cropped. Arrow Left and Arrow Right go through them in reading order, Arrow Up and Arrow Down to
the one above or below.

Picking a GIF sends it at once, alone, as its own message with no text. The picker closes, focus goes back to the
message field and "gif sent." is read out. Your draft and any files already in "files to send" stay as they were. A GIF
that could not be sent goes back into "files to send" and the card says "not sent", so nothing is lost. GIFs animate in
the picker, in messages and in the preview; with reduced motion they stay still. In the desktop app a GIF in a message
plays only while it is on screen and shows its still after you scroll it away.

In direct messages, GIFs are opt-in for each account on each device. Opening a DM makes no GIF requests.
Pressing **gif** checks only which shared server has a Giphy key, starting with the one where you were most recently
active. It then shows: “GIF searches and picks in direct messages go through {server name} and Giphy. They are not
end-to-end encrypted.” **Use GIFs** saves your choice on this device and opens the picker. **Not now** closes the notice
without searching or loading GIFs and asks again next time. With no usable shared server, the picker stays closed and
says “GIFs aren't available here”. A thread's reply box has no **gif** button.

The choice is kept in the client's local settings store, not on a server and not synced to your other devices.
**Settings → Privacy → GIFs in direct messages** shows the choice and lets you turn it off. Turning it back on asks for
the named-server notice before the next use. If a different shared server must be used later, the notice names that
server and asks again. Revoking consent closes an open picker, stops further searches and media requests, and discards
a GIF download still in flight. A file already added to the tray stays there until you send or remove it; requests
already sent cannot be recalled.

For a server manager: in server settings → Emoji & GIFs, under "GIFs", the **Giphy key** row takes the server's key
(get one at developers.giphy.com). Type it, press **save**, and the dialog confirms a key is set: the key is never
shown again, only **replace** (type a new one) or **remove**. The **rating** select (pg-13 by default) limits what
search returns.

Two things to know about privacy. Your searches go to {instance}, which asks Giphy for you using the server's key, so
Giphy sees the instance and not your client; the instance and Giphy see the search text and GIF requests. The instance
can also correlate the pick with a later encrypted DM upload by timing and size, and infer which GIF was sent. The GIF is
downloaded by the instance and sent to the conversation as an ordinary file, protected like any other, so the people who
read it never contact giphy.com.

### Keys in the conversation

| Key | What it does |
|---|---|
| Arrow Up, Arrow Down | In the messages: move to the previous or next message; the toolbar of that message appears |
| Home, End | In the messages: the first or last loaded message |
| Tab | From a message: its toolbar, its reply line, its files and its reactions, in that order |
| Arrow Left, Arrow Right | In a toolbar or in the reactions: the previous or next button. In a full-size image: the previous or next image |
| Escape | In a toolbar, the reactions or a file: back to the message. On a message: to the message field. In the message field: closes the mention list, or else cancels the reply |
| Arrow Up | In an empty message field: edits your last message |
| Enter, Shift+Enter, Escape | While editing: save, new line, cancel |

## 10. Privacy, search and settings

### Profile

Settings → **Profile** is the first section: "How people see you across your servers." It has a **Profile picture**
(below) and three fields: **Display
name** (up to 64 characters, and never empty), **Status message** (one line, up to 190 characters) and **Bio** (up to 500
characters, with line breaks), and beside them a preview of your profile card as you type. Your changes wait for **Save**
in the bar over the section ("Unsaved changes"), which says "Saving…" and then "Saved". Only what you changed is sent;
emptying the status message or the bio clears it, and spaces at either end are dropped. Your name, status and bio change at once in the member list and on your profile card. Text the
server would refuse is named under its field as you type or paste: "That has characters dilla can’t show." (a tab, an
invisible or direction-changing character, or a line break in the status message), "Too long.", or "Write something, or
leave it empty." for only spaces; nothing is saved until it is fixed, and leaving the section asks first. If the save fails,
"Could not save your profile. Try again." shows, and what you typed stays, so you can press Save again.

The status message shows on your profile card after your handle, and the bio shows under your name, with its line breaks.
Both show to everyone who shares a server with you. "Name, status and bio are stored readable by the host, unlike
messages.": they are not end-to-end encrypted, so do not put anything in them that the host should not read.
Other people's changes show in your member list the next time it is read, which is when you open the server.

**Profile picture.** The row at the top of the section shows your picture, or your initials when you have none. Press
**Change** and choose an image, or drop an image onto the avatar. The crop dialog ("Crop your picture") opens: drag the
picture or move it with the arrow keys, zoom with **+** and **−** or the **Zoom** slider, then **Save** (or **Cancel**).
**Remove** appears once a picture is set. While it saves, the row says "Preparing…", then "Uploading…", then "Sharing…".

![Settings → Profile: the Profile picture row with Change and Remove](screenshots/user-settings-profile-picture.png)

![The crop dialog: the picture under a round mask, the Zoom slider, Cancel and Save](screenshots/user-settings-crop-dialog.png)

- **Which files.** PNG, JPEG, WebP or GIF, up to 10 MB. A still picture may be up to 4096 × 4096. An animated one may be
  up to 1024 × 1024, 300 frames and 15 seconds. A file that does not fit says why under the row, for example "That image
  is over 10 MB." or "That animation is longer than 15 seconds."
- **Animated pictures** play when you hover over them, and always in the profile card and in the settings preview. With
  Reduce Motion on (Settings → Appearance → Motion, or your system's setting) they show their first frame.
- **Who sees it.** People who share a server with you, and people in a direct message where you have sent at least one
  message. Strangers do not see it, and a Bot never shows a picture. Where a picture is missing or still arriving, you
  see the initials.
- **It is private.** Your picture is encrypted: the server stores it and cannot see it.
- **A new device** shows your own picture from your encrypted backup when Sync is on ([Sync](#sync)).

![The member list with profile pictures beside the names](screenshots/members-pictures.png)

### Contacts and safety numbers

![Settings → Safety numbers with three people, a state beside each name: Björn "Verified", and Lin and Mira "Not compared yet" ("Safety number changed" shows the same way when a key changes), each with Compare](screenshots/privacy-section.png)

Before this device shows a message, it checks that the device which sent it is on its owner's signed device list.
The first key it sees for a person is kept as that person's key. **Settings → privacy** lists the people you share
a conversation with:

- "Not compared yet": you have not compared numbers with this person. This is the first key this device saw for
  them, and the server could have shown a different one. First sight is not verification: an instance can show this
  device a different key, or hold back a newer device list, the first time it meets a person, and nothing here can
  tell.
- "Verified": you compared numbers with this person.
- "Safety number changed": the person's key is not the one this device had. A shield banner says "{name}’s safety
  number changed. Compare before sending." and sending pauses until you compare the new number (see "When a contact's
  safety number changes" below).
- "This device is not on the contact’s list.": a device of this person is not on their list, or their list could
  not be read yet. Its messages are not shown, and there is no **Compare** until the list is read.

A contact whose account was deleted reads "a deleted account" in this list, and one who is in no server with you any
more reads "a former member". Two such people read alike.

Verification belongs to this device: a second device of your account keeps its own list and starts again at
"Not compared yet".

To verify someone:

1. Open **Settings → privacy** on your device, and ask the other person to do the same on theirs.
2. Press **Compare with {name}**. "Compare safety numbers" shows a number of 12 blocks of five digits ("Working out
   the number…" while it is worked out). The person's exact public key is behind "public key", closed at first; the
   12 blocks are what you compare.
3. Read the 12 blocks to each other "in person or on a call you started yourself": a voice call that one of you
   started independently, not a link or a message the instance delivered. **Copy number** only copies it; copying
   approves nothing.
4. Only when all 12 blocks match, tick "Yes, all 12 blocks match" and press **Mark as verified**. The dialog
   closes and the person shows as "Verified" with the key you compared. **Close** leaves without approving.

![The dialog "Compare safety numbers" for Mira: "Mira · Safety number changed", public key (closed), the 12 blocks of five digits, Copy number, show qr, the box "Yes, all 12 blocks match",
Close and Mark as verified](screenshots/privacy-compare.png)

If the key changes while the dialog is open, it says "The key changed while you compared. Close this and compare
the new number." and approves nothing.

A number needs a conversation you share: for someone you share none with, Privacy says "Open a conversation with
this person to compare numbers." and shows no number.

### When a contact's safety number changes

![A direct message with Mira after her safety number changed: the alert "Mira’s safety number changed. Compare before
sending." with Compare safety numbers with Mira at the top, and "This contact’s safety number changed. Compare before
sending." under the message field](screenshots/dms-identity-changed.png)

When a contact's identity key changes, their safety number changes, and the app shows the alert "{name}’s safety
number changed. Compare before sending." with **Compare safety numbers with {name}**, and sending pauses in every
conversation you share with that person: the message field and a reply in a thread say "This contact’s safety number
changed. Compare before sending." instead of sending, and an edit of your own message
does not open while the conversation is paused. A
send is refused before it leaves this device, so nothing reaches the conversation. Nothing you received before is
removed. What they send under the new key waits, and shows once you compare the new number and approve it. Sending in
a conversation starts again when you compare the new number (the steps above), or, in that one conversation only,
when that person's changed device is removed from it ("You can send in this conversation after this member leaves.
Their changed safety number is still unverified elsewhere."). **Compare safety numbers with {name}** on the alert
opens the comparison; so does **Compare safety numbers with {name}** in Settings → Safety numbers.

![Settings → Safety numbers with Mira's safety number changed: her row says "Safety number changed", with Compare](screenshots/privacy-changed.png)

If no device list shows the new key, there is nothing to compare yet: the alert says "This contact’s safety number
changed, but no device list shows the new key, so there is nothing to compare yet. Sending is paused where their
changed device is a member until it’s removed." and has no **Compare**.

A device that fails the checks pauses sending in the conversations that hold it: the message field says "A device in
this conversation failed the identity check. Sending is paused here until it’s removed."

### Blocking

Block someone from their profile card or the person menu (**Block**, **Unblock**), or see everyone you have blocked in
Settings → **Privacy**, under "Blocked people".

- Their calls never ring you, they raise no notification, and their messages count nowhere: not as unread, not as
  mentions.
- A one-to-one direct message with them leaves your list, and comes back when you unblock. A group direct message stays,
  with their messages collapsed as "Blocked message — show".
- In a voice channel you share, you still hear them. Their tile is marked "Blocked", and its menu has a one-click
  **Mute for me**. Unblocking does not undo that mute: unmute them yourself if you want to hear them.
- They are not told. With [sync](#sync) on, your other devices block them too, and the server cannot read who is on the
  list; without sync, the list stays on this device and another device of yours has its own.

![Settings → Privacy with the Blocked people list](screenshots/user-settings-privacy-blocked.png)

### Reporting a message

**report** is the last entry in the menu of somebody else's message, in channels, threads and direct messages. It sends
that one message to the people who run your host. Your own messages, the Bot's posts and removed messages have no such
entry.

![The report dialog on a message of Björn's, with who can read the report and what is sent](screenshots/messages-report.png)

The dialog says everything that is sent before it is sent, and opens on **Cancel**, so one press of Enter never reports.

- **Who reads it:** only the people who run the host. A server's moderators are not told and cannot read it. A person who
  helps run the host can read a report about their own message too, with your name, unless the host says that it does not
  show them those; the dialog tells you which.
- **What is sent:** the whole message as it reads now, also when the dialog shows only the first lines of a long one; its
  files' names, types, sizes and small previews, with the keys, so that the people who run the host can open the files
  for as long as the host still has them; its link previews; and where the message is. If the message was edited and has
  files or link previews, its first version is sent too, because those belong to it. Your account and the time are
  recorded with the report.
- **What is not sent:** any other message, also not the one it answers or the rest of its thread, reactions, and who is in
  the conversation. A report has no field for a note.
- **What the host knows by itself:** the people who run it can also see who wrote the message, and the names of the
  channel and the server, or that it is a direct message.

A report cannot be taken back. Dilla does not tell you what the host decides, and nothing about your report is shown in
the conversation.

If the message was edited while the dialog was open, that press sends nothing: the dialog shows how it reads now, and you
decide again. "Couldn’t reach the server" means that this press sent nothing. "Dilla can’t tell if the report was sent"
means that the answer was lost: the report may have arrived, or may still be sent in the next few minutes. You can try
again, but the host may then have it twice. Whatever a later try says, the dialog adds "An earlier try may have arrived."
If this device has reported the message before, the dialog says when. A message that was removed cannot be reported any
more. You can also [block](#blocking) the person.

### If you run the host: Reports

People who run the host have a third side in Settings, **Host**, with one page: **Reports**. The number beside it counts
the open ones, and nobody is notified of a new one. **Open**, **Resolved**, **Dismissed** and **All** choose what is
listed, newest first, 100 at a time. With a server older than 0.7.0 you reach at most the newest 1 000.

The account made with the invite from `dillad init` is one of these people. For another person, make an invite on the host
with `dillad admin invite create --grants-admin`. It counts only when a new account is made with it: an account that exists
already cannot be changed.

![Lin's report on the Reports page: the message with a picture, a text file and a link preview, where it was written with Go to message, and the note with Resolve and Dismiss](screenshots/host-reports.png)

A row opens the report: who filed it and when, the message with what came with it, where it was written, and whether the
host could confirm it. From server 0.7.0 it also says who wrote the message. **Confirmed as sent** means that the host compared the message with what it recorded
when it was sent. **Not confirmed** comes with the reason, which is often nobody's fault.

- **Show it.** The words of a message show at once only when the host could check them and this device shows the message
  in its conversation, word for word as it came with the report. Words that the host could not check, and a message that
  was removed or edited, or that this device does not have, has otherwise or cannot check, wait behind a button, with a
  line that says why: **Show it**, **Show the earlier words** of an edited message, or **Show the reported words** when
  this device is not in the conversation. Press it again to hide them. That is so in closed reports too, and the list
  never shows such words.
- **Go to message** opens the conversation at the message, when this device shows it there. For an edited message it
  leads to the text as it reads now.
- **Files.** A picture opens over the window, any other file is saved where you choose. Both come from the host, for as
  long as it still has them. A file that a moderator removed since, or that this device cannot check, waits
  behind **Show files**, with a line that says why. The button for the words does not show such a file.
- **Resolve**, **Dismiss** and **Open again** change the report's status and nothing else: no message is removed and
  nobody is told. The note is optional and goes to the host's audit trail with your name. If somebody else decided first,
  your choice is not saved and the page says so. From server 0.7.0 a report is deleted 90 days after it was closed, and the
  audit trail then keeps who decided and when, without the note. An open report stays.

Who can read what:

- Everybody who runs the host sees every report, from every server and from direct messages, with one exception: from
  server 0.7.0 nobody is shown a report about a message they wrote themselves. The person who filed it
  is not told when that is so.
- A message that somebody made the Bot or a webhook post counts as the Bot's. If a person who runs the host did that, they
  are shown a report about it. The same goes for a few old messages whose author the host no longer knows.
- **Anyone with access to the server's disk can read every report**, those about themselves too. A report is a readable
  copy of one message; it is not end-to-end encrypted.

### Search

![The search window with "bridge" typed: three messages from #general, each with its author and time, and
"Searches messages held on this device"](screenshots/gpui-search.png)

Search opens as a window over the app. It finds channels, people (your direct messages), settings, a few actions, and
messages. Messages are looked up only in what this device holds and has decrypted; nothing is sent to the instance. Each
message result shows the #channel (or the person, in a direct message), the author and the time under the message.

1. Press **Control+K** (⌘+K on a Mac) or **Control+/**; both open the same search.
2. Type into "Search channels, people and messages". With nothing typed it lists your channels, people and actions; from
   two characters it also searches messages and lists the 50 newest that match, whatever their channel, with those of the
   open conversation at the top. Matching settings appear under "Settings" and open their section.
3. Arrow Down and Arrow Up move through the results while the cursor stays in the field; Enter or a click opens the
   result (a message gets the focus). The window's footer reminds you: arrows to move, Enter to open. Escape
   closes search from anywhere in it, and gives the focus back to where it was. While search is open, the rest of the app cannot be reached with Tab.

**To search one channel**, press **Control+F** (⌘+F on a Mac) while it is open: search opens with the channel already
written, as in `in:#general`, and you type what to look for after it. You can also write `in:#` and a channel's whole
name yourself, before or after the words. Only that channel's messages are listed then, the newest 50 that match. If two
servers have a channel of that name, the one you have open is searched, then the open server's. While you are still
typing the name at the end of the text, and it is the start of one of your text channels' names, nothing is searched
yet. A name that is not one of the text channels in your list, or that you left half typed and wrote on after, searches
nothing, and search says "No channel named #…". In a direct message or a voice channel, Control+F opens search empty; a
search cannot be limited to a direct message yet.

"Searching your messages" shows while it searches; when this device holds a great many messages, the ones found so far
are listed above it until the search ends. "Nothing on this device matches “{query}”." shows when nothing matched,
"Your messages could not be searched" when the app could not read the messages it keeps on this device, and "That
message is no longer available" when the message was deleted or its conversation is gone. The text of people you
have [blocked](#blocking) is not found, in channels or in direct messages, until you unblock them. The "Search or jump
to…" field in the top bar opens it too.

### Sync

![Settings → Devices & sync: this device and another one, then Sync on, "Synced 5 minutes ago" with Sync now, the History backup row, and the note that audio devices, window layout and system-wide shortcuts stay on this device](screenshots/user-settings-sync-on.png)

Sync keeps the small things that make the app yours the same on every device you use. It is off until you turn it on,
and the server cannot read any of it: it only keeps what your devices put there, in a form it cannot open.

**What follows you:**

- what you have read, in channels and in threads;
- the people you have blocked;
- the safety-number checks you have done ("Verified"). A check only ever carries over when it is still safe: if
  their safety number changes, the check is cleared everywhere. Once you check the new safety number on one device,
  your other devices take that check too when they see the same new number, and ask again for any other;
- notification settings: the mode for each server and channel, mutes, the @everyone switch, and the join, leave and ring
  sounds;
- appearance: density and motion;
- the keys for push to talk, mute and deafen. If a key from another device is already used for something else here, the
  app says so and this device keeps its own.

**What stays on each device:** your microphone, speaker and camera, the window layout, the "Shortcuts work in other apps"
switch, how the app starts and shows notifications on this device, drafts, and the theme.

**Turn it on.** Open **Settings → Devices & sync** and press **Turn on sync**. "Enter your recovery key once to turn
on sync on this device." The app does not store your recovery key. A wrong key is refused in the dialog and sync stays
off. A device you set up before this feature, or that signed in without the key, asks for it once; every device you
want in sync needs turning on this way. The first time you open the app after updating, a one-time line (once per
account on each device) says "Turn on sync to keep your settings the same on every device." with **Not now**; **Not
now** hides it on this device only.

**While it is on,** the row says "Synced {when}" and **Sync now** checks straight away. Changes reach your other devices
within about a minute. If a sync cannot finish, the row says "Sync didn’t finish. It’ll try again." and the app tries
again by itself. When you turn it on, what a device already has is added to your account without replacing what the
account has; a block or a mute you set on one device never undoes what you set later on another.

If you remove a device in **Settings → Devices & sync**, it can no longer change your synced settings.

### History backup and a new device

![The last step, "You’re in", with "Restoring your history", its bar and the count "3 of 10", above the backup codes and Open Dilla](screenshots/onboarding-restoring.png)

Your devices keep your message history in an encrypted backup on your instance, so a new device can bring it back. A
device backs up when Sync is on ([Sync](#sync)). The instance cannot read the backup; only your recovery key opens it.

**What gets backed up.** The messages your device has received, in the channels and direct messages you are in. Each of
your devices with Sync on backs up its own messages. A device signed in without your recovery key, and so with Sync off,
does not back up. The backup runs in the background, about once a day or sooner when there is a lot.

**Your newest messages.** When you add a device, each of your other devices with Sync on sends what it had not backed up
yet, within minutes and once for that device. The new device keeps following the backup for 72 hours, and joins the
direct messages and text channels that its history names, so that their messages can be shown. The others in them see
your new device join.

**On a new device.** Sign in with your recovery key. When the sign-in is done the app shows "Restoring your history"
with a count ("3 of 10"), and you can use the app meanwhile: newest messages come back first. Restored messages are
history, not news: they never count as unread, never count as a mention and never make a notification. The line above a day
that came back says "restored", and "Up to here: restored from your history backup" stands where restored messages end.
Press either one to read what it means and to open the backup's settings. An open thread has such lines of its own. Screen
readers say "restored" on each message.

**If some of it cannot come back.** A piece of the backup can be missing or unreadable, for example when another device
never finished uploading it. The app says so once, in a message: "Some of your history couldn’t be restored." The rest
still comes back.

**Deleted stays deleted.** A message you or a moderator deleted is not brought back, even if an older copy is in the
backup, and also when it was deleted before this device had received it.

**How much it can hold.** Your backup has a size limit on your instance, 2 GiB by default (the person who runs the
instance can change it). **Settings → Devices & sync** has a **History backup** row, shown when Sync is on: "Your
messages are backed up, so a new device can restore them. Only your recovery key opens the backup." Once the instance
has told your device its limit, the row also shows "{used} of {quota} used". When your backup reaches the limit, your
device removes just enough of its own oldest backed-up messages from the backup to make room (they stay on the device)
and tries once more. If that is not enough, it stops backing up until you next start the app.

**Removing a device.** A device you remove with the recovery key can no longer add to your backup, but your history
still restores on a new device.

### Appearance

**Settings → Appearance** has **Layout**, the density (compact fits more messages and channels on screen), and
**Motion**, **Animations**: "Match system", "Reduce" or "Full". "Reduce turns off movement across Dilla, except the
microphone level." A choice applies at once and says "Saved". There is no theme to pick any more. Density and animations
follow you to your other devices when [sync](#sync) is on.

### Keyboard

**Settings → Keyboard** has two groups. **Voice keys** ("Kept on this device."): **Mute** (Control/⌘+Shift+M) and
**Deafen** (Control/⌘+Shift+D), each with **Change** and **Reset**; **Push to talk**, which shows its key and a **Voice &
audio** button (the key is set only there, with its release delay); and last **Work in other apps** (the switch
"Shortcuts work in other apps").
**Fixed shortcuts**: **Open search** (Control/⌘+K), **Open search (alternate key)** (Control+/), **Search this
channel** (Control/⌘+F), **Open settings** (Control+, or ⌘+, on a Mac), then closing a window, jumping to the present,
calling the open direct message, opening the members (Control/⌘+Shift+P), opening the threads or a call's chat
(Control/⌘+Shift+T) and jumping to the first unread message. A row
whose key you chose for Mute, Deafen or push to talk says so: your choice wins. There are no single-key shortcuts.

### Diagnostics

![Settings → Diagnostics: Connection online, Generation 1, Instance dilla.test, Devices 2, Key packages, "No errors
recorded" and Copy codes](screenshots/diagnostics-section.png)

**Settings → Diagnostics** (under **Support**) shows the connection (online, connecting or offline), the instance's generation, the
instance's name and the number of your devices. The app has no status bar, so these facts live here, and the line
at the top of the app tells you when the link drops. Under them come the codes of the last 20 errors with the time each happened ("No errors recorded" when there are
none). **Copy codes** copies those codes, one per line, and nothing else: no message, key or name, so you can paste
them into a report.

`E_MEDIA_MISROUTE` among them means a person's audio in a call was briefly lost and was reconnected
automatically: you heard them again about four seconds after they joined or came back.

`E_BOT_CAPABILITIES` means the app could not load the Bot's command list for a community. It tries again by itself
(after 2, 5 and 10 seconds while it has no list yet, otherwise every 30), and opening the command picker tries at once.

### Typing

While you type in a conversation, the others in it see "{name} is typing", or "Several people are typing". Only the
members of that conversation get it, and it stops a few seconds after you stop typing.

### Two copies of the app

One window and one client run per instance. Starting dilla again brings the running app forward; it does not open a
second copy, so two copies never fight over one conversation.

## 11. Known limits (2026-12-25)

- No phone app yet. A second device needs the recovery key and the password, and the second factor every account has
  (a code, a passkey or a backup code). The factor guards signing in on a new device, not message content, and a
  device that is already set up is not asked again. A new device gets your earlier messages from your [history
  backup](#history-backup-and-a-new-device), which needs Sync on. A device name is stored readable by the server,
  which could change it (see [Devices](#7-devices)).
- The server can read your display name, status message and bio, but not your picture ([Profile](#profile)). A former
  member's mention opens a card only while one of their messages is held in this device. Invite links are made under
  server settings → invites, with the expiry and uses you choose ([Run your server](#run-your-server)). A ban cannot
  be changed once made, only lifted, and a kick or ban gives no way to tell the person why.
- Roles and private channels: the host refuses posts from people without **send messages** and enforces slow mode, but
  pins and mentioning everyone are checked only by members' apps, and the role view is not verified by the group ([Who
  checks the rules](#who-checks-the-rules)). People who gain a channel see as much of its past as its setting allows
  and a member's device can share ([History for new members](#history-for-new-members)). One permission, manage
  nicknames, has no effect yet ([What each permission does](#what-each-permission-does)).
- A thread cannot start on a reply. Direct messages sent before this release have no threads. An older desktop app
  (before 0.1.0-beta.3) shows thread replies in direct messages flat, and a message of more than four files, until it
  is updated.
- Voice, calls and audio and video files have limits of their own: see [Voice, calls and media
  files](voice.md#known-limits).
- A server holds at most 250 custom emoji, and they work in that server only. Link previews are off by default, take
  the first two links of a message, and an edit keeps the cards the message had.
  Only the latest version of an edited message is shown. A device sends and opens files of at most 25 MB, and
  plays only the listed audio and video types.
- Pins and mentions are checked only by members' apps ([Who checks the rules](#who-checks-the-rules)). A message
  is deleted by its author. In a server channel a person with **manage messages** can also remove someone else's;
  in a direct message nobody else can.
- Your status is shared only inside the servers you are in. Notifications require the app to be running and its permission.
- Search finds only text this device holds, never files.
- Messages from before this device joined a channel show only when your history backup or a member's device brings
  them.
- The first key seen for a person is trusted as first seen until you compare numbers, and an instance can hold back
  a newer device list at that moment. Numbers are compared by reading them aloud (the QR code is shown for reading, nothing scans it), and there is no number for
  someone you share no conversation with. Privacy shows no date for a verification. With [sync](#sync) on, a verification follows you to
  your other devices; without it, it belongs to the device that made it and the others start again at "Not compared yet".
- If your account's identity key changes on another device, a device still on the old key shows the "different
  identity" warning in your conversations and must sign in again (section 6); it cannot be compared.
- After a restart, Privacy forgets that a changed contact left a conversation (the contact still shows as changed
  until you compare).
- No server-readable channels. Sync covers only what [Sync](#sync) lists; audio devices, the window layout and the theme stay on each device, and sync is off until you turn it on.
- If the app is restarted while the account is being created, the account is finished but the server the
  invite named is not joined; paste the invite into **Join a server**.

## Fullscreen settings and drafts

Open the settings button in the top bar, or press Control/⌘+,. Settings has two lists and a switch at the top: **You**
and, when a server is open, **Server**. **You** holds:

- **Account**: Profile, Sign-in, and Devices & sync.
- **App**: Notifications, Voice & audio, Keyboard and Appearance.
- **Privacy & safety**: Privacy and Safety numbers.
- **Support**: About & updates and Diagnostics.

The server's list is in [Server settings](#server-settings). A call's bar stays at the top of the pane while you
are in one, with **Return to call**.

### Search in Settings

The field above the list ("Search settings") finds a setting by its name or a related word, in both lists at once.
Try "ring": it takes you to the call sounds and ringing in Voice & audio. Each result shows where it is, such as
"You / Voice & audio", and Enter or a click opens it and rings the row. Escape clears the field; Escape again closes
Settings. Search lists only what you are allowed to use. It does not search member names, account data or what you
have typed or set.

![Search settings with "ring" typed: "1 result", Ring for calls, under it "You / Voice & audio"](screenshots/settings-search.png)

### Save, and saved at once

Text you type waits for **Save**. A bar appears over the section with "Unsaved changes", **Save** and **Reset**, and says
"Saving…", then "Saved". If you leave a changed form, choose **Keep editing** or **Discard changes**. If part of a server
save fails, only the failed part stays to save. A choice such as a switch, a list or a key saves at once, and its row says
"Saved". If it did not save, the row says it is back to what it was, with **Try again**. Profile saves with Save too; it no
longer saves as you type.

### What moved

- Call sounds and ringing are in **Voice & audio**, where your speakers are chosen. Notifications links there. Beside
  them, **Seasonal sounds** plays holiday versions of the call sounds on a few days a year; switching it off lasts one
  holiday ([Seasonal sounds](voice.md#seasonal-sounds)).
- The push-to-talk key is set only in **Voice & audio**. **Keyboard** shows it.
- The Releases channel is in **Bot**.
- **Leave server** has its own item, at the end of the server's list.
- The Theme row is gone: Dilla has one theme.

### About & updates and Safety numbers

**About & updates** shows the Dilla version and your system, with **Copy**. It tells you whether Dilla is up to date and
when it last checked, and **Check for updates** looks again. **Start Dilla at login** opens Dilla in the background when
you sign in to the computer. A short tune plays while About is open, quieter in a call and silent with Call sounds off. In a call it plays with
the call's sound, so the echo cancellation keeps your microphone from sending it to the others.
**Safety numbers** lists the people you share conversations with. **Compare** opens the
comparison for a person ([Contacts and safety numbers](#contacts-and-safety-numbers)).

### Music and the Bot

Music contains who can DJ (the roles with **Control music (DJ)**, set in **Roles**),
the bot's default volume and idle-leave time, and YouTube provider status. Its changes are one draft with **Save**,
and they stay locked until the Bot is ready.
Playback setup reports **Configured**, **Missing requirements** or **Unknown**.
Refresh reads the runtime; observations older than a minute are stale. An older or
offline bot may leave status unavailable while configuration remains usable.

Playback uses music commands from the command picker. Join a voice channel first.
See [Music](music.md) for setup and the Control music (DJ) permission.

Participant volume and screen-share volume remain beside the participant/share.
Channel collapse and conversation-search scope remain in their contextual controls.

![Settings → Profile: the You list on the left (Account, App, Privacy & safety, Support) with Search settings above it, then Profile picture, Display name, Status message and Bio, and the card others see](screenshots/gpui-user-settings.png)
