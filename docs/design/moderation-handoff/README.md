# dilla desktop: moderation handoff

For: Claude Design. From: Jonas (dilla's author). State described: branch `fix/winter-followups` at commit `34694ba56`, read on 2026-12-25.
**No published release behaves like this yet.** What is described here ships with desktop 0.2.0-alpha.49 and server 0.6.0. With the latest published app, desktop 0.2.0-alpha.48, and the servers published so far, a refused removal says nothing, "remove for everyone" also shows on messages where it will be refused, a message everyone has fetched can no longer be removed, a removed message's files stay on the host, and the hints for Manage messages, Move members and Mute members (2.9) read "Has no effect in this version."
This document and the images in `shots/` are everything you get. It is self-contained; where it names a source file and a line it is only citing evidence, you never need to open it. Where the code did not settle something, it says "not established".

The design came back on 2026-12-25: `return-2026-12-25/`, with what was decided.

**There is no verbatim ask from Jonas for this one.** It opens with four problems, each with its evidence. Treat the four problems as the brief. For the first two the obvious assumption about how the app works is wrong; those places are marked **as built**, because several of your decisions hang on them.

---

## 1. Purpose and the problems

dilla is a self-hosted, end-to-end encrypted, Discord-like chat app. The desktop app (Rust, GPUI; Linux, macOS, Windows) is the only client. Its look is called **Signal**: terminal/mono feel (JetBrains Mono everywhere, a serif italic only for server names), dark first, keyboard first, dense but calm, encryption kept silent.

"Moderation" here is four small things around the message log and one settings dialog: reporting a message, a moderator removing someone else's file, the marker on a message restored from a person's own history, and the grid where a channel's permissions are set.

**Four words, used the same way throughout.** The **host** is one installation of dilla that a group of people runs for themselves; the people who run it are its **host admins** (the code says "instance" and "instance admin", the UI says "the host"). A **server** is one community on that host, with its own channels, roles and members (a few strings as built still say "community"). A **moderator** is a member of a server whose role gives a moderation right there, such as **Manage messages**; a moderator of one server has no say in another, and none over the host. The **Bot** is a helper account a server can switch on; it keeps the server's moderation log.

### 1.1 The four problems

**P1. A member cannot report a message from the app.**

* Evidence, the README's "What is not there yet": "Reporting a message from the app. The server takes reports, but the app has no control for it." (`README.md:135`).
* Evidence, the code: the host has three report routes: file a report, list the queue, set a report's status (`internal/api/reports.go:107-109`). Nothing in the app calls them. A message's menu has no report entry (2.1) and the app has no screen for a queue.
* What it costs: a member who sees a message that should not be there can only tell someone about it in their own words. The host cannot read messages, so nobody outside the conversation can check what was said. A report answers exactly that: the reporting member's device hands over the one message, with a proof that it is what was sent (2.4).
* What to draw: the entry in a message's menu, the dialog, the confirmation, and the queue with a report opened and its actions.
* **As built, five things differ from what "report it to the moderators" suggests.** Each is an open question in section 5.
  1. A report carries no reason and no note. It is the message, its proof, and nothing the reporter typed (2.4).
  2. The queue is read by the host admins only. A server's moderator, whatever their rights there, is refused (2.4).
  3. A queue entry does not say who wrote the message and does not name the server or the channel. It holds who reported, the conversation and the message as numbers, the revealed message, whether the proof held, a status and a time (2.4).
  4. The only actions on a report are resolve, dismiss and open again, each with a note that the queue does not show back. Nothing in the queue removes a message or acts on a person (2.4).
  5. In a direct conversation a report can come too late. The host drops a message once every active device in the conversation has fetched it, and after 30 days at most; from then on it can no longer be reported. In a server's text channel there is in practice no such limit (2.4).

**P2. A moderator cannot remove someone else's file.**

* Evidence, the code, where a stored file is deleted: "at v1 only the uploading user may delete, from any of their devices. There is NO moderator fallback — a channel's manage-messages holder is refused here like anyone else." (`internal/api/blobs.go:813-815`).
* What a moderator can do today: remove the whole message (2.2). The text goes with the file, and the row reads "message deleted" (2.3).
* What it costs: a message with a fair question and one picture that must go can only be removed whole. And the removal is weaker than it looks: it hides the message on every device at once, but the file leaves the host later. Only the uploader's own devices may delete it (`blobs.go:835-837`), so the author's app asks for it, at once if it is connected and otherwise the next time it connects, if the author can still see the channel (`client/features/purge.rs`). If the author has left, was removed or signed that device out first, the file stays, sealed, until the host's own rules or a host admin remove it. The author's own delete works the same way. Whether a moderator's removal should take the files away directly is an open decision of its own (Q25); this problem is about removing one file from a message that stays.
* What to draw: where the action sits on an attachment, what the removed file leaves behind in the log for everyone, and how that differs from a removed message.
* **As built, two more facts.** An attachment has no menu of its own to hang an action on (2.5). And nobody, the sender included, can remove one file from a sent message: the app's only tools are deleting or removing the whole message.

**P3. A restored message says "From your archive" only to a screen reader.**

* Evidence, the user guide: "Screen readers read "From your archive" on restored messages. A visible marker comes later." (`docs/user/getting-started.md:1909-1910`).
* Evidence, the code, where the spoken name of a row is built: "the painted row carries no label" (`screens/timeline.rs:1101-1104`). Two tests pin that nothing is painted (`timeline.rs:3369`, `:3469`).
* What it costs: a sighted person cannot tell a restored row from one this device received. A screen-reader user hears three extra words on every restored row, and nothing anywhere says what they mean.
* What to draw: a quiet visible marker, and the place where its explanation appears.
* The description of this one holds as written. Section 2.7 has the detail, 2.8 its visible sibling.

**P4. The channel permission grid offers choices that do nothing.**

* Evidence, the code. **Mute members:** Server mute and Server deafen are granted by a server's roles only (`internal/api/voicemod.go:85`); a channel's setting can refuse them (`voicemod.go:198-241`) and can never grant them. So in a channel's grid, **Allow** on this row does nothing. **Create invites:** both invite routes check the server's roles and never a channel (`internal/api/invites.go:337`, `:434`), because an invite is to the server, not to a channel. So the whole row does nothing: Allow, Default and Deny alike.
* The grid draws every row with the same three live choices and saves whichever is chosen (2.9).
* What it costs: an owner sets **Mute members** to Allow for a role in one voice channel, saves, and sees "Permissions of #name saved." Nothing changed for that role, and nothing told them.
* What to draw: how a row that can only take away (deny-only) and a right a channel cannot change at all look and explain themselves.
* **Jonas's condition: no row is removed.** Each right stays listed where it is.
* The description of this one holds as written. Section 2.9 adds three things you will want: a row can only be switched off whole today, a switched-off row is barely different to look at, and there is no room for an explanation where the hint sits.

### 1.2 Constraints that must survive

Each has its reason, because a constraint without one gets traded away.

| # | Constraint | Detail and reason |
|---|---|---|
| C1 | **The host cannot read messages. A report is the one exception, and the member chooses it.** | A report is the only place where a member decides to show a message to people outside the conversation. The dialog must say exactly what leaves the device (the list is in 2.4), who will be able to read it, and that their own account and the time are recorded with it. One report reveals one message, never the conversation. *Reason:* that nobody outside a conversation reads it is the product's promise. Breaking it knowingly, once, for a stated purpose is acceptable; a dialog that says "Report" and sends more than the person thinks is not. |
| C2 | **Nothing about who reported is shown to the reported person.** | Not a name, not a count, not "someone reported this", not a changed look on their message. *Reason:* people do not report when they fear being found out. As built this holds, because nothing about a report is shown to anyone but the queue's readers. It breaks in one case you must design for: the reported person is one of the queue's readers, who sees the reporter's name (Q8). |
| C3 | **Keyboard first** | Every action reachable by Tab / Shift+Tab and arrow keys. Lists and menus are one tab stop with roving focus (Up/Down, Home/End; Enter chooses). Anything on a right-click menu also opens with Shift+F10 and the Menu key. Nothing may live on hover alone. *Reason:* it is the design system's first rule and how its users work; a moderation action that needs a mouse is one a keyboard user cannot take. |
| C4 | **Visible focus** | A 2 px `--accent` ring hugging the box (no offset) on every focusable element, drawn inside the row in a menu. Never removed; a chosen state is never colour alone. *Reason:* a keyboard user must see where they are before pressing Remove. |
| C5 | **Screen-reader names for everything** | Every control, row and region has a name; part 2 quotes today's. Status that changes is a polite live region; errors are alerts. A marker a sighted person sees has the same words for a reader, and the reverse (that is P3). *Reason:* the app already works with a screen reader, and moderation is where a wrong guess costs most. |
| C6 | **Targets at least 24 px; WCAG 2.2 AA** | 24 x 24 px minimum for anything pressed. 4.5:1 for text, 3:1 for the boundary of a control (`--edge`). `--fg-4` is decorative only. *Reason:* AA is the project's bar. The message toolbar's buttons are 26 x 24, already at the limit; nothing new may go under it. |
| C7 | **One dark theme, Signal tokens only** | Colours, type, radii, shadows and motion only from Appendix A. No new colour without a written argument. *Reason:* one theme is what is built and tested; a colour outside the tokens has no checked contrast. The Remove dialog's text box is off-token today (2.2); it is a defect, not a precedent. |
| C8 | **Wording is plain and never blames. No protocol terms in the UI.** | Say what happened and what the person can do, in everyday words, to whoever reads it: the reporter, the reported, the moderator. No "violation", no "offender", no "you must". None of the system's own words: envelope, franking, commitment, group, blob, epoch, ciphertext, instance, evidence, error codes. *Reason:* these screens are read by someone who is upset or worried; jargon and blame make both worse. Three strings as built break it and are yours to replace: "could not open ({code})" on a file (2.5), "Moderation evidence was submitted." (2.2) and "this community channel" (2.2). |
| C9 | **A removed message or file never shows its content again anywhere, including logs and notifications.** | Not in the log, a thread, a reply's quote, search, a pin, the moderation log, a report's confirmation or a notification. *Reason:* removal is a promise to the person harmed and to the person who posted by mistake; a place that repeats the content undoes it. **Two places break it today,** and you need to know: the moderation log's dialog shows the first 120 characters of a removed message to its readers for 90 days (2.6), and a system notification already on screen keeps up to 200 characters of the message and is not taken back (section 3). Draw no new place that shows removed content, and answer Q13 about the first. |
| C10 | **Encryption stays invisible** | No padlocks, no "encrypted" badges, no cryptographic words. The report dialog is where the product has to speak about who can read what; it does so in plain words ("the people who run this host will be able to read this message"). *Reason:* Signal's rule: the app is private by default and does not decorate the fact. |
| C11 | **An action is offered only to those who may take it** | A menu leaves out what the person may not do; it is not greyed. "remove for everyone" shows only on someone else's message, to a holder of Manage messages in that channel, from a role or from the channel's own setting, whose highest role is above the author's (the server's owner is above everyone, and nobody is above the owner). The app and the host use the same rule (`client/features/moderation.rs:709-769`; `internal/api/moderation_removal.go:248-289`), so a refusal is left for what changed in the meantime (2.2). *Reason:* the host enforces every right; a control that will be refused teaches people the app is broken. |
| C12 | **A removed message keeps its place** | The row stays, with its author, its time and one muted line (2.3). *Reason:* replies, threads and unread marks point at it; a log that closes up silently makes the messages around it read wrong. |
| C13 | **Removal cannot be undone, and copies already saved stay** | Both dialogs say so today: "Copies someone already saved stay with them. This cannot be undone." Keep saying it wherever something is removed. *Reason:* it is true: a device that is offline or has saved a file keeps what it has, and promising more would be a lie. |
| C14 | **Restored messages are history, not news, and the marker is not a warning** | A restored row never counts as unread or as a mention and never raises a notification (`docs/user/getting-started.md:1907-1910`). Where a row came from "never changes trust" (`client/state/messages.rs:72-82`). So the marker must not look like a caution, an error or a seal of approval. *Reason:* it answers "why is this here", not "can I believe this". |
| C15 | **No permission row is removed** | Every right keeps its row in the grid, in today's order. A choice that does nothing is shown and explained, not hidden. *Reason:* Jonas's decision. The roles page and the channel grid list the same names; a row that is missing in one makes people doubt they are in the right place. |
| C16 | **Reduced motion** | With reduced motion every entrance and fade is off: a dialog, a menu, a removed row and a marker appear at once. Design each motion with its still state. *Reason:* the app honours the system setting everywhere else. |

### 1.3 What is out of scope

The Bot's automatic moderation and its rules; warnings, timeouts, kicks and bans and their dialogs; voice moderation beyond the one row of the grid; the roles page (context only, 2.9); the chips that set who can see a channel; the settings frame itself; how history is restored or shared (only the marker is in scope); the "Shared by" caption, except where you argue it should match the new marker (Q17); search; phones (the app has no phone layout); a light theme. The host's command-line tools are context only.

---

## 2. The current state

Sizes are logical px. Colours are tokens from Appendix A. Quoted strings are what the screen shows or what a screen reader hears. Icons are Lucide 1.57 outlines (24 px grid, 2 px stroke, round caps).

Short paths: `screens/…` and `slots.rs` are under `clients/desktop/dilla-desktop/src/`; `strings.rs` is the file of that name there; `ui/…` is `clients/desktop/dilla-desktop-ui/src/`; `client/…` is `clients/desktop/dilla-client/src/`. Line numbers are the branch's on 2026-12-25.

### 2.1 A message's actions: the toolbar and the menu

A message has one set of actions, shown two ways (`slots.rs:192-206`).

**The toolbar** (`shots/message-toolbar.png`). It floats over the row's top edge, 12 px above it and 16 px from the right, while the pointer is on the row, the row has keyboard focus, or its menu is open (`screens/messages/toolbar.rs:1-4`). 2 px padding, 1 px between buttons, `surface-2` in a 1 px `line-strong` edge, `r-md`, shadow s1. A button is 26 x 24 with a 14 px icon, `r-sm`, hover `hover-hi` (`toolbar.rs:27-29`, `:78-104`). In order: "react" (a smile), "reply" (an arrow), "reply in thread" (two speech bubbles), then `⋯`, named "more actions", which opens the menu. With the row focused, Tab walks the buttons.

**The menu** (`shots/message-menu.png`). It opens from `⋯`, from a right-click on the row, and from Shift+F10 or the Menu key while the row has focus (`screens/messages/row_menu.rs:1-4`). It is named "message actions". Each entry is one word or phrase, **with no icon**: the actions carry icons in the code, but neither menu draws them (`row_menu.rs:104-107`; `toolbar.rs:121-131`). The entries (`screens/messages/actions.rs:116-217`):

| entry | shown when |
|---|---|
| copy | text is selected in this row (the right-click menu only) |
| copy text | the message has text |
| edit | your own message, sent from any of your devices |
| Pin / Unpin | you hold Pin messages here |
| delete (red) | your own message, sent from any of your devices |
| remove for everyone (red) | someone else's message, you hold Manage messages in this channel, and your highest role is above the author's (`actions.rs:189-200`; `client/features/moderation.rs:709-769`) |
| mark unread | always |
| reply, reply in thread, react | the right-click menu only; the `⋯` menu leaves them out because they are on the toolbar |

The words are lowercase except "Pin" and "Unpin" (`strings.rs:2274-2316`): an inconsistency as built. There is no entry for a report. An entry the person may not use is left out, not greyed (C11). The frame shows a member's menu on someone else's message, opened by a right-click with text selected: no edit, delete, pin or remove. A message in the thread pane has the same moderation entry (`screens/threads/view.rs:140`). A row that is still sending, failed to send, could not be read on this device, or was removed has none of the table's entries at all (`actions.rs:125-127`).

The menu as built (`ui/components/action_menu.rs:1-8`, `:302-312`, `:478-496`, `:640-680`): 176 to 300 px wide, 4 px padding, `surface-2` in a 1 px `line-strong` edge, `r-menu`, the menu shadow. A row is 32 px high, 8 px in from each side, `r-row`, the word `text-ui` in `fg`, cut with an ellipsis. (Other menus built from the same part, such as a person's, do draw a 14 px icon, 10 px before the word.) Pointer and focus both fill the row `surface-hi`; focus adds the 2 px `accent` ring inside the row. A red row is `danger` text and fills `danger-soft`. A separator, where a menu has one, is a 1 px `hairline` with 4 px above and below. Keys: Up and Down wrap, Home and End jump, Enter or Space choose, Esc closes and returns focus to where it was, Tab closes and moves on.

### 2.2 Removing someone else's message: the dialog

![Remove this message for everyone? with an empty reason, so Remove is dimmed](shots/remove-for-everyone-dialog.png)

Choosing "remove for everyone" opens a modal dialog: 520 px wide (the window's width less 24 if that is smaller), its top at 12 % of the window's height, `surface` in a 1 px `line-strong` edge, `r-xxl`, shadow s3 over the `scrim` (`ui/components/dialog.rs:1-2`, `:156-164`). Tab stays inside; Esc, Cancel and a press on the scrim close it.

* **Head:** "Remove this message for everyone?" in `text-base`, 16 px at the sides and 14 px above and below, over a 1 px `hairline`.
* **Body,** 16 px padding, `text-ui` in `fg-2`, the three parts 12 px apart (`screens/messages/moderation.rs:88-107`):
  1. "The message is removed from this community channel for everyone. Copies someone already saved stay with them. This cannot be undone."
  2. "Reason (required)", and on the same line a text box. **The box is not a Signal field.** It is 201 x 42, filled `#3b3b3b` in a `#858585` edge, with white 13.3 px text: the default look of an unstyled text area, carried over from the retired web client (`moderation.rs:24-46`, `:139-175`). It is off-token and needs drawing.
  3. "**Message excerpt:**" in bold, then the first 120 characters of the message (text marked as a spoiler stays hidden), or "(empty message)" (`moderation.rs:179-214`; `client/features/moderation.rs:696-700`).
* **Footer,** 16 px at the sides and 12 px above and below, over a `hairline`; buttons at the right, 8 px apart, 34 px high, `text-ui`, `r-seg` (`ui/components/button.rs:35-37`): **Cancel** (plain, `fg-chip`) and **Remove** (filled `danger`, bold). Remove is blocked while the reason is blank or over 1 024 bytes: dimmed, reported as unavailable, and a press does nothing (`moderation.rs:216-232`; `client/features/moderation.rs:772-774`). Nothing says why it is blocked or counts the length.

After Remove the body becomes "Submitting…" and the dialog cannot be closed. Then one line, and one button (`screens/messages/ui.rs:172-189`; `strings.rs:2317-2334`):

| the line | the button |
|---|---|
| "Message removed. Moderation evidence was submitted." | Done |
| "Message removed. Evidence upload is pending; retry to check or resubmit it." | Retry evidence |
| "Message removed. The evidence upload was refused; retry to submit it again." | Retry evidence |
| "Message removed. The evidence upload could not be confirmed; retry to check or resubmit it." | Retry evidence |
| "The removal outcome could not be confirmed. Check or retry this same request; do not submit another removal." | Check or retry removal |

If the dialog is closed before that settles, the same line and button sit as plain text over the composer until it does (`moderation.rs:256-287`). No frame shows any of these results.

**When the host says no, the dialog says why.** It goes from "Submitting…" back to the question. The reason is still there as typed, and under the excerpt stands a red line: a 14 px warning triangle, 8 px, and one sentence that wraps, in `text-sm`, weight 600, `danger`. A screen reader is alerted at once. Typing in the reason or pressing Remove again takes the line away; Remove is the way to try again (`screens/messages/moderation.rs:109-134`; `screens/messages/ui.rs:195-207`, `:1012-1021`). There are three sentences (`strings.rs:2325-2327`):

| the line | when |
|---|---|
| "You can’t remove this message. Your role must be above the author’s, and you need Manage messages in this channel." | the right was taken away, or a role changed, while the dialog was open. Otherwise the entry is not offered (C11) |
| "This message is already gone, or you can no longer see the channel. Nothing was removed." | someone else removed or deleted it first; the moderator can no longer see the channel; or, rarely, the host no longer knows who wrote a very old message |
| "The server refused this. Nothing was removed. Try again." | every other definite no, such as a request that arrived too late |

The same line appears when "Check or retry removal" is refused, and the `/delete` command answers with the same three sentences. No frame shows it. **This state is built; it is here so that you know it, not as a request.** Removing a file needs a refused state too: reuse this one, or argue for another.

**Only in a server's channels.** In a direct conversation, a group one included, there is no moderator: nobody can remove another person's message, the entry is not there, and a person can only delete their own (`internal/api/moderation_removal.go:81-84`).

**Age is not a reason for a no.** A moderator can remove a message in a server's channel long after the host dropped its content, as long as the host still knows who wrote it (`internal/api/moderation_removal.go:241-289`; 2.4, "The time limit").

**When nothing could be sent,** the dialog also goes back to the question, and a toast says why (`ui.rs:1098-1109`): "Couldn’t reach the server. Try again." when there is no connection (`strings.rs:2200`), or, when 32 of this moderator's removals still have no answer, "Too many of your removals still wait for the server’s answer, so this one was not sent. Dilla checks them each time it connects. Try again after that." (`strings.rs:1174`; `screens/messages/actions.rs:73-77`).

**What "evidence" is.** Removing does two things. The device tells the host, with the moderator's signature, to remove the message; that request carries no reason (`internal/api/moderation_removal.go:22-26`, `:42-43`). Then it sends the reason and the excerpt, sealed, to the server's Bot, which files them in the moderation log (2.6) (`client/features/moderation.rs:1346-1468`). The five lines above are about that second step. A moderator reads them as system noise; they are yours to reword (C8).

**For comparison, deleting your own message** uses a dialog with no reason field: "Delete this message?", then "It is removed for everyone in this conversation, with its reactions and files. Copies someone already saved stay with them. This cannot be undone.", then **Cancel** and a red **Delete** (`screens/messages/dialogs.rs:40-63`; `strings.rs:2225-2228`). While it is being sent the dialog cannot be closed.

### 2.3 What a removed message leaves behind

![The first row under TODAY is a removed message with a thread on it](shots/message-deleted-tombstone.png)

The row stays: avatar, author's name, time, and in place of the body the words "message deleted" in `fg-3` (`screens/timeline.rs:955`, `:2468-2474`; `strings.rs:2275`). Its files, link previews, reactions and pin are gone. A thread started on it keeps its chip under the row ("1 reply · last 11:08"), and in the Threads list its entry reads "The message that started this thread cannot be shown here." (`strings.rs:2587`).

**As built, a moderator's removal and the author's own delete look exactly the same.** A row has five states: fine, sending, failed, could not be read, deleted (`client/state/messages.rs:19-25`). There is no sixth for "removed by a moderator", so nothing tells the author, or anyone, that it was not the author who took it away. A removed row offers none of the entries in 2.1's table (`screens/messages/actions.rs:125-127`).

### 2.4 Reports: what the host takes, and what the app has

The app has nothing: no entry, no dialog, no queue (P1). What follows is the host's side, which exists and is what your design has to be honest about (`internal/api/reports.go`; `protocol/09-http-api.md:2178-2230`; `protocol/04-envelope-and-franking.md:5-24`, `:713-738`).

**Filing.** Anyone who can see the channel, or has a device in the conversation, can file a report on a message in it, and it is filed whatever the check of its proof says. Anyone else, such as someone removed from the server since, can file only a report whose proof holds; any other report of theirs is answered as if there were no such message, and is not kept (`reports.go:219-247`, `:291-348`). In a direct conversation the host must also still store the message ("The time limit", below). The device sends four things:

| part | in plain words |
|---|---|
| the conversation | which channel or direct conversation, as an id the host already knows |
| the message's number | its place in that conversation |
| the message as sent | the list below |
| the message's proof | a key, made at random for that one message, with which the host can check that the message is exactly what was sent |

The host itself adds the reporter's account, the time, and its finding on the proof. It answers with the report's id and that finding.

**"The message as sent" holds:**

* its text;
* for each file: its name, size, type, a picture's width and height, its small preview picture, **and the key that opens the stored file** (`protocol/04-envelope-and-franking.md:18-20`). The key is what makes the file readable, so a report gives away the files and not only their names. As built a reader's app still has to fetch the file, and the host hands it only to someone who can see that channel and read its history (`internal/api/blobs.go:346-377`, `:700-715`). So a host admin outside the channel gets the names, sizes and preview pictures, and could be refused the files themselves;
* for each link preview: the address, title, description and preview picture;
* which message it answers and which thread it is in, as ids. Not those messages;
* the message's own random id, and a mark that says what kind of message it is.

**A report does not hold:** any other message; the message it answers; the thread; reactions; later edits (an edit is a message of its own, and a report reveals one message, see section 3); who is in the conversation; the conversation's name; anything typed by the reporter. **There is no reason and no note:** the request has four parts and no fifth (`reports.go:249-283`).

**The message must still be on the reporter's device.** The host would accept a report on a message deleted a moment ago (`reports.go:169-171`), but a device erases a message's content when it is deleted or removed (`core/dilla-core/src/client/removals.rs:249`), so it has nothing left to send. (Inferred from those two facts, not tested.)

**The time limit: only in direct conversations.** Every minute the host drops each message that all active devices in the conversation have fetched, and any message older than 30 days (`internal/ds/retention.go:94-161`; `internal/ds/watchdog.go:246-260`; 30 is the default and the most a host can set, `internal/config/defaults.go:76`, `validate.go:311`). A device that has not been seen for 90 days does not count.

* **In a server's text channel** that does not matter. The host keeps a small lasting record of each message there, without its content, until the channel is deleted (`protocol/02-delivery-service.md:1434-1444`), and checks a report against it, so an old message can be reported and still be found to be exactly what was sent (`reports.go:165-211`; `internal/store/message_origin.go:34-73`). The exception is a message so old that the host never made such a record.
* **In a direct conversation, a group one included,** there is no such record. Once the host has dropped the message, a report is refused with "no such message" and is not filed. When everyone is online that can be about a minute after it was sent; when someone is away it is up to 30 days. The app does not know that it has happened until it asks (Q23).

**The proof.** The host checks the message against what it recorded when the message was first sent, and, when the reporter can see the conversation, files the report **whatever the result**: "A report that does not verify is FILED, not refused, when the reporter is inside the channel: it is evidence about them" (`reports.go:21-24`). The finding is one of seven words, of which one means "this is exactly what was sent" (`verified`) and six mean "this could not be confirmed", for reasons from "the message handed over is not the one that was sent" to "the host no longer has what it needs to check" (`reports.go:25-46`). The reader of the queue has to be told which, in plain words (Q6).

**The queue.** Only a host admin can read it or change a report; anyone else is refused (`reports.go:372`, `:414`). It is one list for the whole host, newest first, 100 at a time and at most 1 000 (`reports.go:59-61`, `:366-396`). An entry has exactly eight parts (`reports.go:353-363`):

| part | note |
|---|---|
| the report's id | |
| who reported | an account id; the app can show a name for it |
| the conversation | an id. **Not a name, and not which server it belongs to** |
| the message's number | |
| the message as sent | the list above |
| the finding on the proof | one of the seven words |
| status | open, resolved or dismissed. **Not** who changed it, when, or their note |
| when it was filed | |

**Who wrote the message is not among them.** The message as sent does not name its sender; the host keeps a record of which device uploaded each message, but the queue does not carry it. The protocol says the queue shows these eight parts "and nothing else about the group: no other message and no member list" (`protocol/09-http-api.md:2221-2222`). Whether a host admin's app could look the names up some other way was not established; assume a first version shows what the eight parts give.

**Actions.** One: set the status to resolved, dismissed or back to open, with a note of at most 1 024 bytes (`reports.go:50-54`, `:58`, `:403-458`). Each change, with its note and who made it, is written to the host's own audit trail and nowhere else: the queue does not return the note (`reports.go:353-363`, `:445-451`), so a closed report shows only that it is closed (Q24). The finding on the proof never changes. Nothing in the host deletes a report or lets the reporter take one back. How long a report is kept was not established; no code was found that expires one.

**The host admin has no place in the app.** Being one is a flag on the account, given only by the first invite that setting up a host makes (`internal/api/accounts.go:207-213`; checked at `internal/api/admin.go:110-125`). The app has no screen for host admins at all: the host's other admin tools (delete a stored file for everyone, switch an account off, read the audit trail) have no control in the app either (`admin.go:65-68`). So the queue has no home yet (Q5).

### 2.5 An attachment in the log

![A picture tile and a file card on one message](shots/attachment-cards.png)

A message carries up to 10 files, 25 MB each. They sit under the text, 4 px below it, side by side while they fit and then on a new line, 4 px apart. A file card beside a picture stretches to the picture's height, as the frame shows (`screens/attachments/mod.rs:84-125`).

* **A picture** is a tile 280 px wide (a GIF 240), 4:3, `r-lg`, in a 1 px `hairline-2` edge. The whole tile is one button named "open {name}"; it opens the picture large, with Save, Close, Next and Previous (`ui/components/attachments/card.rs:22-26`, `:132-189`). A GIF has a small "GIF" tag in its top left corner.
* **Any other file** is a card 300 px wide: 10 / 12 px padding, `bg-3` in a 1 px `hairline-2` edge, `r-lg`. A 32 px glyph box (a 15 px file icon in `accent-2`), the name in `text-sm` `fg` cut with an ellipsis, under it the size and type in `text-meta` `fg-3` ("39 B · TXT"), and at the right a 28 px button with a 14 px download icon, named "save {name}" (`card.rs:26-37`, `:234-312`).
* **A line under a card** when there is something to say, 11 px, `fg-3`, or `danger` with an x (`card.rs:365-376`; `screens/attachments/mod.rs:129-147`): "opening…", "too large to open here", "could not open ({code})" where the code is the system's raw word for the failure, and, only on shared history, "This file is no longer available."

**A picture tile and a file card have no menu of their own.** Their only controls are open and save. (A video's player has a small "more" menu and a link's card a right-click menu; neither holds anything about removal.) So there is nowhere today for "remove this file" to sit (Q9).

**A file that is gone has no state of its own.** If the host no longer has a file (a host admin deleted it, or its time on the host ran out), the card stays, looking like any other, and says "could not open (…)" with a code only after someone presses it. Nothing in the log says beforehand that the file is not there, by whose doing, or that it was on purpose.

### 2.6 The moderation log

Two places show the same log, which the server's Bot keeps. Reading it needs the right **View audit log**; cases are kept 90 days.

**Server settings → Moderation → Moderation log** (`shots/moderation-log-settings.png`; `screens/members/pages.rs:525-690`). A line of introduction: "What moderators and the Bot did. Cases are private to moderators and kept for 90 days." Three tabs as one segmented choice named "Moderation log": **Automatic**, **Manual**, **Voice**. A table with the columns **Action** 16 %, **Member** 18 %, **By** 16 %, **Reason** 32 %, **When** 18 % (`pages.rs:478-482`); the head row in `text-xs`, cells in `text-ui`, the first two in `fg` and the rest in `fg-2`. Under it "Load more" when there is more, and the footnote "The newest 100 entries of each kind. Entries come from the Bot, so it needs to be online." States: "Loading the moderation log…" over a skeleton (what the frame shows), "Could not load the moderation log." with a retry, "Reading the moderation log needs View audit log. The Bot refused.", and "No automatic cases yet." / "No manual cases yet." / "No voice actions yet."

A removed message is a row of the **Manual** tab. **Its By column is empty:** "manual evidence does not say who filed it" (`pages.rs:642`). So the log does not say which moderator removed a message. The table does not show the excerpt.

**The `/modlog` command's dialog** (`shots/moderation-log-dialog.png`; `screens/members/mod.rs:1921-2055`). Three buttons, "Load automatic cases", "Load manual evidence", "Load voice actions", and Close. Each case is two plain lines: "{action} · {reason} · {date}", and under it **the removed message's excerpt** (`members/mod.rs:2021-2040`). This is the one place where a removed message's words are shown again (C9, Q13).

No frame shows either with rows in it.

### 2.7 A restored message, and the marker only a screen reader gets

When a person signs in on a new device, the app brings back their own earlier messages from their account's backup; the last step of signing in shows "Restoring your history" with a bar and "3 of 10", then "Your history is restored." (`shots/restoring-history.png`, a fixture's frame, headed as a new account; `screens/onboarding/done.rs:132-135`, `:208-230`; `strings.rs:1540-1544`). If part of it could not be brought back, a toast says "Some of your history couldn’t be restored." (`screens/shell.rs:2960-2974`).

Every row remembers where it came from, one of three (`client/state/messages.rs:72-82`): received by this device as it happened; restored from the person's own history; or shared by another member (2.8).

* **Spoken.** A screen reader reads a row as author, time and text. For a restored row it adds " (From your archive)" at the end (`screens/timeline.rs:1101-1104`; `strings.rs:355`).
* **Painted.** Nothing. A restored row looks exactly like any other (`timeline.rs:3369-3389`, `:3469-3484`). No frame shows one, because there is nothing to see.
* **Explained.** Nowhere in the app. The user guide has one sentence (P3).

Restored rows never count as unread or as a mention and never raise a notification (C14). A removed message is never restored (`protocol/06-backup-archive.md:510`). The word "archive" is in no other string of the app. Settings calls the same thing "History backup" ("Your messages are backed up, so a new device can restore them. Only your recovery key opens the backup.", `strings.rs:2562-2564`), and the restore screens say "your history".

### 2.8 Its visible sibling: "Shared by {name}"

![Two messages shared by another member, and the line where the shared history stops](shots/shared-history-caption.png)

Messages from before a person joined a channel can be sent to them by another member's device. Those rows carry a visible caption, and it is the nearest thing to P3 that exists:

* On a row with a head it follows the author's name on the same line, 8 px after it: "Shared by Mira", in `text-meta` (10.5 px) `fg-3`, the same style as the head's other marks, "edited" and "pinned" (`screens/timeline.rs:1490-1505`, `:1611-1631`; `strings.rs:1025`).
* On a follow-up row by the same author, which has no head, the caption is a line of its own above the text (the frame's second message).
* A sharer who has left reads "Shared by a former member".
* A screen reader hears the same words, in brackets after the row.
* Where the shared history stops short there is one muted line in the log, "Some earlier messages weren’t shared" (`strings.rs:1017`).

The caption is plain text: no icon, no tooltip, nothing to press, no explanation.

### 2.9 The channel permission grid

![A voice channel's edit dialog, with Advanced permissions folded](shots/channel-edit-permissions.png)

The frame shows the dialog with the grid still folded away; `shots/role-permission-rows.png` shows the roles page, for how a permission row reads there (a switch, its own grouping). **No frame shows the grid open;** this section is from the code.

**Where it is.** Server settings → Channels → a channel's edit dialog, titled "Edit #name" for a text channel and "Edit name" for a voice channel. Under the channel's own fields (for a voice channel its name and category; a text channel has more) comes the heading "Permissions" and a row of chips that set who can see the channel ("Owner and admins · always", "Everyone · 3", "+ Add role or person", "+ Add exception"). Under the chips a plain text button with a chevron, "Advanced permissions", opens the rest (`screens/server_settings/body/draw.rs:995-1085`). Then:

* a bold line "Custom permissions";
* one plain text button per role or person that has settings of its own in this channel ("@everyone", a role's name, or "{name} member"), with "remove" at its right; pressing it opens that entry's grid, one at a time. With none: "No role or person has settings of their own here yet.";
* a select named "Role or person" and a button "add a role or person";
* nothing is saved until the dialog's **Save**; then the confirmation "Permissions of #name saved." A refusal reads "You cannot change this. The role or person is at or above your highest role, or the change names a permission you do not hold here." (`draw.rs:1086-1215`; `strings.rs:594-627`).

**The grid** (`ui/components/server_settings/permission_grid.rs:72-140`). Group titles in capitals, `text-micro` `fg-3`, weight 600, tracked 0.12em, 22 px above and 8 px below. Under each, rows: at the left the right's name (`text-sm`, `fg`) over its hint (`text-xs`, `fg-2`); at the right, 12 px away, one segmented choice of three: **Allow**, **Default**, **Deny**. 8 px above and below each row.

The segmented choice (`ui/components/segmented.rs:120-256`): a group with 2 px padding, `surface-2` in a 1 px `control-edge-field` edge, `r-seg`; each option at least 24 px wide and 26 px high, 10 px at the sides, `text-btn`, `r-row`. The chosen one is `accent-ink` on `accent`; the others `fg-strong`, on hover `hover` and `fg`. It is a radio group: one tab stop on the chosen option, Left and Right move and choose (wrapping), Home and End jump.

**The rows.** The same 19 for every channel, text or voice (`client/features/server_admin.rs:546-599`, `:1025-1027`):

| group | rows |
|---|---|
| General | Manage channels · **Create invites** |
| Text | Send messages · Attach files · Add reactions · Read message history · Share history · Pin messages · Mention @everyone and @here · Manage messages · Bypass slow mode |
| Voice | Connect · Speak · Video · Share screen · **Mute members** · Move members · Use soundboard |
| Music | Control music (DJ) |

The rights that only make sense for a whole server (kick, ban, manage roles and so on) are already left out of this grid, with the right to see the channel, which the chips set.

**The two rows with dead choices, and the two that work** (hints from `strings.rs:1353-1374`):

| row | its hint today | what each choice really does |
|---|---|---|
| **Mute members** | "Use Server mute and Server deafen on members whose highest role is below theirs; a channel’s settings can take this away there, but cannot give it." | **Deny** works: the person cannot server-mute or server-deafen, or undo either, while the target is sitting in this voice channel. It counts only for a moderator who can see the channel. **Default** leaves it to the server's roles. **Allow does nothing.** A server mute follows a person through every channel of the server, so one channel cannot hand it out (`internal/api/voicemod.go:85`, `:198-241`) |
| **Create invites** | "Make invite links to the server." | **Nothing, whichever is chosen.** An invite is to the server, not to a channel; only the server's roles decide (`internal/api/invites.go:337`, `:434`). The hint does not say so |
| Manage messages | "Remove messages sent by members whose highest role is below theirs and close anyone’s poll, unless a channel’s settings say otherwise." | all three work here: Allow gives it in this channel, Deny takes it away. **Removing still goes by rank:** apart from the server's owner, a person can only remove messages of someone whose highest role is below their own. So Allow for a person who has no role lets them remove nobody's message, and the hint's "below theirs" is the only sign of it (`internal/api/moderation_removal.go:248-289`) |
| Move members | "Move members whose highest role is below theirs to another voice channel or disconnect them, unless a channel’s settings say otherwise." | all three work here |

In every case the grid saves what was chosen, and shows it again next time: an Allow on Mute members stays lit as Allow.

**Four things about the grid as built that bear on your drawing.**

1. **A row can be switched off only whole.** The grid knows one "off" per row, used today for a right you do not hold yourself or an entry at or above your own rank (`draw.rs:1176`; `permission_grid.rs:1-3`). It cannot switch off Allow alone, which is what a deny-only row needs.
2. **A switched-off row hardly looks different.** Its three options are drawn at 80 % opacity with a "not allowed" pointer, and a reader hears that they cannot be changed (`segmented.rs:248-253`). They keep their colours, the chosen one stays lit, and focus still lands on them. Nothing says why.
3. **There is no room for an explanation where the hint is.** The hint is one line that does not wrap and is not cut with an ellipsis (`permission_grid.rs:128-133`). Beside the control, in a 520 px dialog, roughly 40 to 45 characters fit; the Mute members hint is 147 characters, and three others are over 130. What the app draws for the rest was not established: there is no frame, and the arithmetic says it cannot fit.
4. **A reader hears the choice without the right.** The three options are named "Allow", "Default" and "Deny" and the group has no name, so moving through the grid sounds the same on every row (`permission_grid.rs:98-103`; `segmented.rs:132`).

Two rows already carry an honest hint that you can treat as a precedent for tone: Add reactions says "Has no effect in channels the host cannot read in this version." (`strings.rs:1381`), and on the roles page Manage nicknames says "Has no effect in this version."

One more thing was not established and you should not assume it either way: the grid lists the Voice rows in a text channel and the Text rows in a voice channel. A text channel has no call and a voice channel no messages, so most of those choices likely do nothing there, but that was not tested row by row (Q22).

---

## 3. Things worth knowing before you draw

Facts that follow from part 2 and bear on more than one problem. They are observations, not requests.

1. **The people who read a report and the people who can act on the message are different people today.** Host admins read reports; a server's moderators remove messages. A host admin is not necessarily a member of the server the message is in, and then cannot open the channel, see the message in its place or remove it. A moderator who could act never learns of the report. What the queue can offer (Q7) hangs on who reads it (Q1).
2. **A report reveals more than a line of text.** With the message come the keys to its files and its link previews. Someone who thinks they are sending one sentence may be giving access to five pictures. "What is sent" has to say "its files" in so many words.
3. **Nothing the reporter types is sent, because there is nowhere to send it.** A reason list or a note box drawn on today's host would be decoration. If you argue for one (Q2), mark it as new work on the host, and count it among what leaves the device: a note is the reporter's own words.
4. **An edited message is two messages.** The original and each edit were sent separately, each with its own proof, and a report reveals one. Which one the app would send is not decided and not built. If your wording depends on it, say which you assumed.
5. **The queue cannot say who wrote the message, or where.** A first version can show who reported, the revealed message, the finding, the status and the time (2.4). Draw that honestly first; then, separately, what an author's name and a channel's name would add.
6. **A report that could not be confirmed is still in the queue.** Six of the seven findings mean "not confirmed", and most of them are no fault of the reporter (the host no longer has what it needs to check, for one). The reader has to tell "confirmed as sent" from "not confirmed" at a glance, without the queue calling the reporter a liar (C8).
7. **The Remove dialog repeats the message, and the log keeps that.** The excerpt lets a moderator see they picked the right message, and lets the log say what was removed. It is also the breach of C9. The two pull against each other (Q13).
8. **A notification already on screen is not taken back.** A system notification for a channel message is titled "#channel · Server" and carries the text cut at 200 characters (`docs/user/desktop.md:426`). The app takes a notification back for a ring that ended, a closed window, a newer message in the same conversation, and to stay under 64 at once (`clients/desktop/dilla-desktop/src/native/notifier.rs:14-23`); nothing was found that takes one back because its message was removed. Notifications are not yours to redesign, but your removal copy must not promise more than happens.
9. **The author's delete and a moderator's removal are one state, and a removed file would be a third thing.** Telling the first two apart needs a new state for the row (Q11). A removed file is different again: the row around it is alive, with text, other files and reactions.
10. **A removed file must not look like a failed one.** Today the only "not there" a card can say is a red failure line after a press (2.5). A removal on purpose is not an error: no `danger`, no code, and seen without pressing.
11. **After a restore, almost every row is a restored row.** A person who signs in on a new device sees their whole past as restored; the rows received from that day on are the exception. A per-row marker in the style of "Shared by" would sit on thousands of rows, and on a follow-up row it costs a line of height each time (2.8). The boundary between restored and received is usually one place per channel (not established that it is always one).
12. **Three names for one thing.** The spoken marker says "archive", Settings says "History backup", the restore screens say "your history" (2.7). A visible marker makes the mismatch visible too (Q16).
13. **"This choice does nothing here" will be needed again.** Add reactions and, on the roles page, Manage nicknames already carry "Has no effect…" hints (2.9). What you draw should work for a whole row, for one option of a row, and for the roles page's switches (`shots/role-permission-rows.png`).
14. **The settings frame already has a place called Moderation.** Server settings lists Bans and Moderation log under a MODERATION heading, and the frame's top switches between **You** and **Server** (`shots/role-permission-rows.png`, the left column). There is no third side for the host.
15. **Reporting in a direct conversation has a clock nobody sees.** The host drops a message there once every active device has it, and then a report cannot reach it (2.4). The app does not know when that happens until it asks. Design the "too late" answer, in words that do not blame the person for being slow. In a server's channel neither a report nor a moderator's removal has this limit in practice; the exception is a few very old messages (2.4).
16. **Removing is not the same as erasing the file.** As built a removed message's files stay sealed on the host until the author's app connects and asks for their delete; if it never can, they stay until the host's own rules or a host admin remove them (P2, 4.3, Q25). A file removal that says "removed for everyone" needs the file to leave the host as well; count it among the new work.

## 4. Options, not decisions

Argue for your own where it is better. Each problem may also be answered with "leave it", except that P4's rows stay (C15).

### 4.1 P1, the entry and the dialog

* **A. One step, nothing to fill in.** "report" in the message's menu opens a dialog that says what will be sent and who will read it, with Cancel and Report; then a confirmation. This is exactly what the host takes today.
* **B. With a reason.** The same, plus a short list of reasons and perhaps a note. Helps whoever reads the queue; needs new work on the host, and the note is more of the reporter's words leaving the device.
* **C. Report, then help yourself.** A or B, and the confirmation also offers what the reporter can do alone, such as blocking the person (Block exists on a member's card today).

For each, say where the entry sits among the menu's others, whether it is red, and whether it appears on your own messages.

### 4.2 P1, the queue

* **A. A page for the host.** A new place that only host admins see: the list, newest first; a report opens beside or over it; Resolve, Dismiss and Open again, each with a note. This is what the host serves today, except that it does not hand the notes back.
* **B. A page for the server.** Under Server settings → Moderation, next to the Moderation log, read by that server's moderators, where an opened report leads straight to "remove for everyone". Needs new work on the host, and widens who reads revealed messages from a few host admins to every moderator of the server.
* **C. A now, B later.** Draw A in full and B as a sketch of what changes.

### 4.3 P2, removing a file

Where the action sits:

* **A. On the file.** The tile or card gets a menu of its own (right-click, Shift+F10, and something visible to press) with "remove for everyone".
* **B. In the message's menu.** One entry that asks which file. All moderation stays in one menu; awkward with ten files.
* **C. In the large view of a picture,** beside Save. Covers pictures only, so file cards still need A or B.

What it leaves:

* **(i) A placeholder in the file's place,** the size of a file card or smaller, saying it was removed.
* **(ii) The card goes, and one muted line** under what remains of the message says a file was removed.
* **(iii) The card goes, and a mark in the row's head** says so, in the style of "edited".

For each, show the message whose only content was that file.

**Open, and Jonas's to decide (Q25): when a moderator removes a whole message, does the moderator's device delete its files too?** This is not the file removal you are asked to draw. P2 is one file taken from a message that stays; that needs new work on the host whichever way Q25 goes. Q25 is only about what happens to the files when the whole message goes:

* **(a) As today.** The removal hides the message at once, and the files leave when the author's app connects, if the author can still see the channel. Only the author's own app may ask for that; if it never does, the files stay until the host's own rules or a host admin remove them.
* **(b) The moderator's device deletes them at once.** It does not wait for the author. It is new work on the host: today only the person who uploaded a file may delete it, and letting someone else do so needs a signed, recorded request (`internal/api/blobs.go:813-820`).

On what the host learns, the two differ little. Today the author's app asks for the message and then for its files, one after the other (`client/features/purge.rs`), so the host can already work out which went together. Under (b) it could work that out at once, and also when the author never comes back.

Until it is decided, assume (a), and let no sentence promise that the files are gone at once.

### 4.4 P3, the marker

* **A. On each row,** a mark in the head like "Shared by", in the same muted style.
* **B. On each run,** one line in the log where restored history ends and received messages begin; the rows themselves stay clean.
* **C. A small glyph by the row's time,** with the words on focus and in the row's spoken name.
* **D. B for the eye and A's words for the ear,** which is A's spoken half as built.

The explanation can live in a popover opened from the marker, in the run's line itself, in a note shown once when a restore finishes, or in Settings beside "History backup".

### 4.5 P4, the grid

* **A. Keep three options and switch off what does nothing.** Mute members: Allow is there, unavailable, and says why. Create invites: the whole row is unavailable and says where the right is really set. Needs the control to switch off a single option, which it cannot do today.
* **B. Change the control on those rows.** A deny-only row gets a two-way choice (Default, Deny). A row a channel cannot change keeps its name and hint and shows, in place of the control, where it is set. The row stays (C15).
* **C. Leave the controls live and mark the rows.** A short visible note on the row ("Deny only", "No effect in a channel"), and a warning at Save when a choice that does nothing is set.

For each, say where the longer explanation is read: a second line that wraps, a button that opens a note, or a line under the group.

## 5. Open questions

Each needs an answer in your return; the options are a start, not a limit.

| # | Question | Options |
|---|---|---|
| Q1 | **Who reads a report?** | (a) The host's admins, as built. (b) The moderators of the server the message is in. (c) Both. The dialog's sentence about who will read the message depends on this, and (b) and (c) need new work on the host |
| Q2 | **Does a report carry a reason, a note, both or neither?** | Neither, as built; a fixed list of reasons; a list and an optional note. Anything but "neither" is new work on the host and more leaving the device |
| Q3 | **On which messages is "report" offered, and where in the menu?** | Other people's only, or your own too; in direct conversations or only in servers; not on a row that is removed, still sending or unreadable (they have no entries today). In a direct conversation a report can come too late, in a server's channel it cannot, but for a few very old messages (2.4). Above or below "mark unread"; red or not; no toolbar button, or one |
| Q4 | **What does the reporter see afterwards?** | (a) A confirmation and nothing more. (b) A private mark on the message that only they see. (c) The outcome, when the report is closed. And: what happens on a second report of the same message, which the host accepts today |
| Q5 | **Where does the queue live in the app?** | A third side of Settings for the host; a page under Server settings → Moderation (only with Q1 b or c); a window of its own. No screen for host admins exists today |
| Q6 | **How does an opened report say whether the message was confirmed as sent?** | Two plain states, "confirmed" and "not confirmed", with the reason behind a detail; or the reason always shown. Words for all seven findings, none blaming the reporter |
| Q7 | **What can be done from an opened report?** | (a) Resolve, Dismiss, Open again with a note, as built. (b) Also go to the message. (c) Also remove the message or a file, or act on the person, for a reader who holds that right there. Say what a reader without the right sees |
| Q8 | **What if the reported person is one of the queue's readers?** | They see the report like any other, reporter included (as built); they see it without the reporter; they do not see reports about their own messages. C2 says which of these cannot stand |
| Q9 | **Where does "remove this file" sit?** | 4.3 A, B or C, or a mix. A picture tile and a file card have no menu today |
| Q10 | **What does a removed file leave in the log, for everyone?** | 4.3 (i), (ii) or (iii); the words; whether it says a moderator did it; what a message looks like when that was all it had |
| Q11 | **Should a moderator's removal read differently from the author's own delete, and for whom?** | The same for everyone, as built ("message deleted"); different for everyone; different only for the author and for moderators. The same question for a removed file |
| Q12 | **Does removing a file ask for a reason, in the same dialog as removing a message?** | The same dialog with its words changed; a lighter one with no reason; one dialog that offers "this file" or "the whole message" |
| Q13 | **What becomes of the excerpt?** | Keep it in the Remove dialog only, so the moderator sees what they picked, and stop keeping it; keep it in the log as built (C9 stays broken for 90 days); keep it but show it only on request. For a file: its name, or nothing |
| Q14 | **Is the restored marker on each row, on each run, or both?** | 4.4 A, B, C or D. Show a channel where every row is restored, and a follow-up row |
| Q15 | **Where is the marker explained, and how is that reached by keyboard?** | A popover from the marker; the run's own line; a note once after a restore; Settings |
| Q16 | **What are the words?** | Keep "From your archive"; follow Settings ("backup"); follow the restore screens ("your history"). One name in all three places, or say why not |
| Q17 | **Should "Shared by {name}" and the restored marker be one family?** | Yes, and "Shared by" changes to match; yes, and the new marker copies "Shared by" as it is; no, they answer different questions |
| Q18 | **How does a deny-only row look and explain itself?** | 4.5 A, B or C. The grid can only switch off a whole row today, and a switched-off row is drawn at 80 % opacity |
| Q19 | **How does a right that a channel cannot change look, and how is it told apart from a row that is off because you lack the right?** | The same "off" with different words; two different looks; a link to where the right is set (Roles) |
| Q20 | **Where does the explanation go?** | The hint, allowed to wrap; a second line; a button that opens a note; a line under the group. Today the hint is one line with room for about 40 characters |
| Q21 | **What happens to a stored choice that does nothing?** | Shown as stored (an old Allow on Mute members stays lit); shown as Default with a note; flagged so the owner can clear it |
| Q22 | **Should a text channel's grid show the Voice rows, and a voice channel's the Text rows?** | As built, all 19 everywhere; all 19, with the rows that do not apply marked like Q19's; folded away under their group's title. No row is removed (C15) |
| Q23 | **What does the app say when a message in a direct conversation can no longer be reported?** | In a server's channel this in practice no longer comes up: the host checks reports and removals against its lasting record (2.4), which is built. The exception is a few very old messages the host kept no record of; a report of one gets the same answer. For direct conversations what is left is: the entry is always there and the dialog says it is too late, since the app cannot know beforehand. Argue for another answer if you have one. And: the words, and whether the dialog mentions the limit before the person presses Report |
| Q24 | **What does a closed report show?** | Only its status, as built; the status with who closed it, when and their note (new work on the host). And: whether closed reports stay in the same list or behind a filter |
| Q25 | **When a moderator removes a whole message, how do its files leave the host?** Jonas decides this one; it is not settled | (a) As today, when the author's app connects. (b) The moderator's device deletes them at once, which needs new work on the host: a signed, recorded way for someone other than the uploader to delete a file. What the host learns differs little between the two. Both are described in 4.3. Not the same as removing one file from a message that stays (P2, Q9, Q10, Q12) |

## 6. What Claude Design should return

1. **HTML prototypes in the style of the existing Signal ones** (`docs/design/settings-redesign/prototypes/dialogs.html` and `server-settings.html` are the nearest relatives for dialogs and settings pages; `docs/design/signal/prototype/Dilla Signal Prototype.dc.html` for the message log: JetBrains Mono, the token CSS variables, dark). One self-contained file per problem area, for example `report.html`, `report-queue.html`, `file-removal.html`, `restored-marker.html` and `permission-grid.html`. Keyboard operable: real Tab order, roving menus, Esc, focus rings.
2. **Every state, not only the happy path.** Jonas rejects generic mockups and reskins; a good return shows:
   * report: the menu with the entry, for a member, a moderator and on your own message; the dialog for a message of text only, for one with files and a link preview, and for a very long one; sending; sent; could not be sent (offline, refused, and in a direct conversation too late because the host no longer has the message); a second report of the same message;
   * queue: loading, empty, could not load, refused (not one of its readers), one report, a hundred; an opened report confirmed as sent and one not confirmed; one with a picture and a file; one whose files are no longer on the host; one whose message has since been removed; resolved and dismissed, as built and with the note if you argue for it (Q24); opening again; a note at its 1 024-byte limit; a reporter who has left;
   * file removal: the action for a moderator and its absence for a member; the dialog, submitting, done, and each way it can fail, a refusal included (the message dialog's red line exists, 2.2; reuse it or argue for another); what is left for one file of several, for the only file of a message with text, and for the only file of a message without; a picture and a file card; a picture removed while someone has it open large; what the author sees and what everyone else sees; beside them, a removed message and an author's own delete;
   * restored marker: a head row and a follow-up row; a row that is also edited and pinned; the place where restored history ends; a channel that is all restored; the explanation open;
   * grid: Mute members with Default, with Deny and with an old Allow; Create invites with each stored choice; next to them a row that is off because the viewer lacks the right; focus on each; a text channel and a voice channel;
   * the narrow window (900 x 600), long names (a 60-character display name, a 100-character channel name, a long file name), and reduced motion.
3. **A keyboard map:** tab order, roving stops, any new shortcut, and where focus goes when a menu, a dialog, a popover or an opened report closes, and after a row or a file is removed under the focus.
4. **A screen-reader name for every new control, region and state,** in the app's voice: lowercase names on icon buttons and menu entries ("remove for everyone"), sentence case for words drawn on buttons and titles. In particular: what a row with a removed file says, what a restored row says, and each grid option named with its right.
5. **Tokens only** (Appendix A). Any new colour, size or radius comes with what it is for, why no token works, and its contrast numbers. Draw the Remove dialog's reason field as a Signal field.
6. **Copy:** every new or changed string, old and new, including replacements for the three strings C8 names and for the Remove dialog's five result lines. Sentence case, no marketing tone, no blame, "Dilla" capitalised in UI copy.
7. **An answer to each of Q1 to Q24,** and for Q1 and Q2 a plain choice first. Q25 is Jonas's: say only what in your design would change with (b).
8. **A list of what needs new work on the host:** every element you draw that the host cannot serve today (a reason, an author's name in the queue, moderators reading reports, a moderator removing a file, the removed file leaving the host, a report in a direct conversation after the host dropped the message), so Jonas can weigh each. A row that says a moderator removed the message is not on that list: the host already tells every device in the channel which removals were a moderator's (`internal/api/moderation_removal.go:293-360`), so that is work in the app only.
9. **A one-page rationale:** which problem each change answers, and what you chose not to do.

Do not design: the Bot's automatic moderation, the dialogs for warning, timing out, kicking or banning, the roles page, the chips that set who can see a channel, how a report is checked or stored, a phone layout, a light theme, or anything that shows encryption beyond C10.

---

## Appendix A. Signal tokens

Source of truth: `clients/desktop/design/tokens.ts` (it generates `tokens.css` and the app's `clients/desktop/dilla-desktop-ui/src/tokens.rs`), checked against both generated files for this handoff on 2026-12-25. Names are CSS custom properties without the leading `--`. Dark is the only theme.

### A.1 Colour

| token | value | use here |
|---|---|---|
| `bg` | `#08090B` | the message log, a settings page |
| `bg-2` | `#0B0D10` | rail, sidebar, top bar, asides; the track of a settings segmented choice |
| `surface` (= `bg-3`) | `#0D1014` | dialogs, settings cards, a file card |
| `surface-2` | `#0F1216` | menus, the message toolbar, the grid's segmented choice |
| `surface-hi` | `#171B22` | a menu row under the pointer or focus, the open row in a list |
| `surface-tile` | `#11151A` | small tiles, such as a call button at rest |
| `hover` / `hover-hi` / `hover-action` | `#14171C` / `#1A1E25` / `#1F242C` | an option under the pointer, a file card's glyph box / a toolbar button / an action button |
| `hairline` / `hairline-2` | `#1A1D23` / `#232831` | dividers in a dialog or menu / the edge of a tile, a file card, a settings card |
| `line-strong` | `#2A303A` | the edge of a dialog, a menu and the message toolbar |
| `edge` | `#5C636E` | interactive boundaries that need 3:1 |
| `control-edge` / `-field` / `-key` | `#2A303A` / `#252A33` / `#3A404A` | button, field and keycap borders; the segmented choice uses `-field` |
| `card-edge` | `#252A33` | popover edge |
| `track-off` / `knob` | `#2A303A` / `#FFFFFF` | a switch's off track / its knob |
| `fg` | `#E4E8EE` | primary text, menu words, a right's name |
| `fg-body` / `fg-strong` / `fg-chip` | `#D5DAE1` / `#B9BFC8` / `#C9CED6` | message text / an option not chosen / chips, a dialog's Cancel |
| `fg-2` | `#8C939E` | a dialog's text, hints, idle icons |
| `fg-3` | `#767D89` | "message deleted", "Shared by", "edited", group titles, a file's size and type |
| `fg-4` | `#5C636E` | decorative only |
| `accent` (= `fg-link`) | `#5AA8E6` | focus ring, the chosen option, primary buttons |
| `accent-2` / `accent-ink` | `#8CC4F0` / `#03121E` | a file card's glyph, accent text on tints / text on `accent` |
| `accent-soft` / `accent-chip` | `rgba(90,168,230,.12)` / `.16` | pressed fill / the BOT tag |
| `ok` / `ok-text` / `ok-tint` / `ok-border` | `#7CFF8E` / `#9EF5AC` / `rgba(124,255,142,.08)` / `.25` | done, online / text on a done tint / its fill / its edge |
| `danger` / `danger-ink` / `danger-hover` | `#FF6E6E` / `#1A0606` / `#FF8585` | Remove, Delete, a failed file / text on `danger` / hover |
| `danger-soft` / `danger-border` | `rgba(255,110,110,.1)` / `.45` | a red menu row's fill / the edge of a red outlined button |
| `warn` / `warn-soft` / `warn-line` | `#FFD16A` / `rgba(255,209,106,.05)` / `.3` | a caution, never the restored marker (C14) / its fill / its edge |
| `scrim` | `rgba(3,4,6,.6)` | behind dialogs |

Text pairs that hold 4.5:1: `fg`, `fg-2`, `fg-strong`, `danger`, `warn`, `ok` and `accent` on `bg`, `surface`, `surface-2` and `surface-hi`; `fg-3` on `bg` (4.8), `surface` (4.6) and `surface-2` (4.5), **not** on `surface-hi` (4.2); `danger-ink` on `danger` (7.2); `accent-ink` on `accent` (7.4). `edge` holds 3:1 on `bg`, `surface` and `surface-2` and not on `surface-hi`. The three `control-edge` borders are exempt from 3:1 by Jonas's decision of 2026-10-27; use `edge` where a boundary must be seen to work the control.

These ratios are for text at full strength. A row or option drawn at 80 % opacity, as a switched-off choice is today, has less.

### A.2 Type

**JetBrains Mono** for all UI; **DM Serif Display Italic** only for server names. Weights: 700 display, 600 label, 400 body and button words. Capital labels track 0.12em (0.08em on small tags).

| token | px | use here |
|---|---|---|
| `text-heading` | 20 | a settings page's title |
| `text-title` | 19 | the server's name |
| `text-lg` / `text-preview` / `text-card` | 17 / 16 / 15 | not used by the four surfaces |
| `text-md` | 14 | an empty state's title |
| `text-base` | 13.5 | a dialog's title |
| `text-input` | 13 | field text |
| `text-sm` | 12.5 | a right's name, a file's name |
| `text-ui` | 12 | menu words, a dialog's text and buttons, table cells |
| `text-btn` | 11.5 | the words of a segmented choice, buttons |
| `text-xs` | 11 | hints, table heads, a file's state line |
| `text-meta` | 10.5 | "Shared by", "edited", a file's size and type |
| `text-micro` | 10 | group titles, keycaps |
| `text-chip` / `text-badge` | 9.5 / 9 | small corner text / the BOT tag |

### A.3 Sizes, as built

| what | value |
|---|---|
| window | at least 900 x 600; the frames are 1280 x 800 |
| dialog | 520 wide (a short confirmation 440), at most the window less 24; top at 12 % of the height; body padding 16; footer buttons 34 high, 8 apart |
| menu | 176 to 300 wide, 4 padding, rows 32 |
| message toolbar | buttons 26 x 24, icon 14, 1 between, 2 padding; 12 above the row, 16 from the right |
| attachment | picture 280 wide (GIF 240), 4:3; file card 300 wide, glyph box 32, save button 28 |
| channel grid | rows padded 8 above and below, 12 between text and control; group title 22 above, 8 below; option at least 24 x 26, padded 10 at the sides |
| settings row | at least 58 high, padded 13 / 16; settings button 30; select 34; segmented choice 30 with 26 options |
| focus ring | 2 px `accent`, hugging the box; inside the row in a menu |

### A.4 Radii

`r-tag` 3, `r-sm` 4 (a toolbar button), `r-row` 5 (a menu row, a chosen option), `r-md` 6 (the toolbar), `r-seg` 7 (dialog buttons, the segmented choice), `r-lg` 8 (a picture, a file card), `r-menu` 9, `r-xl` 10, `r-xxl` 12 (dialogs), `r-tile` 14, `r-sheet` 16, `r-pill` and `r-avatar` 999, `r-bot` 6.

### A.5 Shadow and motion

Shadows: s1 `0 8px 20px rgba(0,0,0,.4)` (the toolbar); s2 `0 20px 50px rgba(0,0,0,.55)`; s3 `0 30px 80px rgba(0,0,0,.65)` (dialogs); menu `0 18px 48px rgba(0,0,0,.6)`; popover `0 20px 50px rgba(0,0,0,.6)`; profile `0 24px 60px rgba(0,0,0,.6)`; toast `0 12px 30px rgba(0,0,0,.5)`.

Motion, in ms, easing `cubic-bezier(.16,1,.3,1)`: press 120, hover 140, fast 150, scrim 160, rise 180, popover 200, normal 220, toast 220, dialog 240, modal 260, slow 300, enter 380, flash 1400 (the highlight on a message jumped to). Under reduced motion all of it is off (C16).

---

## Appendix B. Shot index

All shots are frames of the real app on Linux with seeded fixtures: the server is "Midgard Crew", the user "Ada" or "Mira", the third member "Björn". Every name and message is made up; the checked picture is a test pattern. Frames are 2560 x 1600 (a 1280 x 800 window at scale 2) unless noted.

They are byte-for-byte copies of the repository's reference frames for its screen tests (`clients/desktop/parity/references/linux/native/`); some of the same files are also in the user guide. They were not shot again for this handoff.

| file | shows | used in |
|---|---|---|
| `shots/message-menu.png` | Mira, a member, has right-clicked Björn's message with text selected: "copy", "copy text", "mark unread", "reply", "reply in thread", "react", with no icons; the toolbar over the same row | 2.1 |
| `shots/message-toolbar.png` | The toolbar over the last message, which has keyboard focus (an `accent` line at its left edge): react, reply, reply in thread, `⋯` | 2.1 |
| `shots/remove-for-everyone-dialog.png` | Ada, the owner, removing Björn's message: the sentence, "Reason (required)" with the off-token grey box, the excerpt, Cancel and a dimmed Remove | 2.2 |
| `shots/message-deleted-tombstone.png` | #general with the Threads list open. The first row under TODAY is "message deleted" with its thread chip; the third thread in the list reads "The message that started this thread cannot be shown here." | 2.3 |
| `shots/attachment-cards.png` | A message with a picture tile and a file card ("loot-list.txt", "39 B · TXT") side by side; the card is stretched to the picture's height | 2.5 |
| `shots/moderation-log-settings.png` | Server settings, Moderation log: the Manual tab while it loads (a skeleton), the introduction and the footnote; the left column with its MODERATION group | 2.6 |
| `shots/moderation-log-dialog.png` | The `/modlog` dialog before anything is loaded: three buttons and Close | 2.6 |
| `shots/restoring-history.png` | "Restoring your history", "3 of 10", on the last step of a new account's setup. The fixture draws it there; a person meets it when signing in on a new device | 2.7 |
| `shots/shared-history-caption.png` | "Shared by Mira" after a name and on a line of its own above a follow-up message; "Some earlier messages weren’t shared"; then two ordinary messages | 2.8 |
| `shots/channel-edit-permissions.png` | 2880 x 1800. The edit dialog of the voice channel Lounge: name, category, the chips, and "Advanced permissions" still folded | 2.9 |
| `shots/role-permission-rows.png` | The Roles page of server settings: the role "crew", and the first rows of its General group, each a name, a hint and a switch | 2.9, section 3 |

**No frame exists** for these, so they are described in words only:

* anything about a report: the entry, the dialog, the confirmation, the queue, an opened report (2.4). None of it is built;
* a moderator's menu with "remove for everyone" in it, and your own message's menu with "edit" and "delete" (2.1);
* the Remove dialog with a reason typed, submitting, with a result, or back at the question with the red line of a refusal; the result line over the composer (2.2);
* the "Delete this message?" dialog (2.2);
* a file's state lines, and a file the host no longer has (2.5). A removed file is not built;
* the moderation log with rows, empty, refused or failed, in either place (2.6);
* a restored message (2.7): it looks like any other;
* **the permission grid open**, with a live row or a switched-off one (2.9);
* any of this in a window narrower than 1280 px.

The reference set has no fixture that draws them, or none was found, and nothing new was built to shoot them.

The existing Signal prototypes are your style reference for HTML: `docs/design/signal/prototype/Dilla Signal Prototype.dc.html` (the whole app, from the retired web client) and `docs/design/settings-redesign/prototypes/` (the settings frame, its pages, states and dialogs).
