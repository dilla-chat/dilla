# Batch 4: daily friction (design)

Date: 2026-12-02. Loop: "make the application better than Discord". After a feature-gap survey, Jonas chose
"B now, C spec alongside". This batch (B) fixes what members of a small community hit every day. Part C, history for
new members and devices, is specified separately and is not built here.

## Intent

Dilla covers most of what a small Discord group uses. What still makes it feel worse day to day:
- You can't catch up after being away: there is no "new messages" line, no mentions inbox, and threads have no unread
  counts of their own.
- You can't start a group DM from the app.
- You can't block someone.
- Moderators can't control voice: the mute and move permissions do nothing.
- The docs contradict themselves about what "manage messages" does.

Two flaky tests found while releasing gpui8 are fixed first, because flakes are bugs.

**Goals.** Each item below behaves as described, with a test that fails without it.
**Non-goals:**
- History for new members or devices (part C).
- Syncing read state or blocks across devices (part C's encrypted account record).
- Adding members to a group DM after creation (comes with C).
- Avatars, emoji and link previews (part A).
- Phone apps.

**Anti-goals:**
- A moderation action a modified client can ignore.
- A block the blocked person can detect.
- A "fix" that hides a flaky test: no retries, no raised timeouts, no sleeps.
- Logging message content, names, keys or titles.

## Approaches considered

- **Server mute enforcement:** in the SFU, through its publish permission (cannot be bypassed), or by telling the
  client to mute (spoofable). **Jonas: the SFU.**
- **Persistence:** for this call only (escaped by rejoining), or per member until undone. **Jonas: until undone.**
- **Who moderates voice:** the permission alone, or the permission plus rank. **Jonas: permission plus rank.**
- **Blocked messages:** hidden, or collapsed with "show". **Jonas: collapsed.**
- **Group-DM membership:** fixed at creation, or members can add people later. **Jonas: fixed at creation**; adding
  people waits for the history spec.
- **Mentions:** as today, or as today plus replies to you. **Jonas: plus replies.**
- **Mention count:** a badge on Home/DMs, or an @ tile in the left rail that opens a mentions inbox.
  **Jonas: @ tile and inbox.**
- **Read state and blocks:** synced now, or per device until part C. **Jonas: per device for now.**

## Items and decisions

### 0. Flakes first

- **#221: `TestPlaybackEndVerdicts` (`internal/bot/music/playback_end_test.go:106-110`).**
  - The privacy check looks for the literal strings `"98000"`, `"97000"` and `"49000"` anywhere in the captured JSON
    log, timestamps included.
  - **Fix:** check the parsed attribute values (every key except `time`) for the secret values. Add a test that proves
    a timestamp containing the digits no longer matches, and that a real duration attribute still does.
- **#220: `TestTwoBotsDecryptEachOtherThroughTheSFU` (`cmd/dilla-mediabot`).**
  - One frame was dropped as `E_SFRAME_MALFORMED_PREFIX`, where the test allows only SFU-injected SIF frames and up to
    two incomplete key frames.
  - Root-cause it before fixing anything:
    1. Instrument the drop: per codec, the length and the first 16 bytes of the clear prefix.
    2. Reproduce it deterministically through `decryptPackets`' injectable reader, with a scripted packet sequence.
       Candidates are lost packets and LiveKit's H.264 blank frame with its SIF trailer inside a STAP-A.
    3. Fix the cause.
  - The leading hypothesis (H1): pion's H.264 depacketiser keeps a half-filled FU-A buffer across a discarded sample,
    so the next frame starts with stale bytes. The fix would reset the depacketiser per sample.
  - Whatever the cause turns out to be, the outcome is fixed:
    - a real frame is never dropped as malformed;
    - a frame the SFU injected is recognised however it was packetised;
    - the test's allow-list stays as strict as it is.
  - If no cause is found, stop and report. Never widen the allow-list.

### 1. Unread catch-up (desktop)

Read state stays per device, in the core's `app_read_state`.

- **"New messages" divider.**
  - Opening a channel with unread messages shows a divider above the first unread message.
  - Its position is captured before the channel auto-marks itself read, and it stays put until you leave the channel.
- **Jump to first unread.** A "Jump to first unread" pill appears while the divider is above the viewport. A keyboard
  shortcut does the same (builder's choice, listed in the keyboard table).
- **Mark unread.**
  - The message menu has "Mark unread", which moves the read marker back to just before that message.
  - The core needs a new `set_read_marker(channel, seq)` that may move the marker backwards. Today's `mark_read` only
    moves forward.
  - The channel stops auto-marking itself read until you leave it and come back.
- **Thread unread counts** (Jonas, builder-check round: "Opening the thread").
  - Each thread has its own read marker: a new per-(group, thread) marker in the core, added with a migration.
  - A thread's replies stay unread until you open that thread. Reading the parent channel no longer marks thread
    replies read.
  - Each thread shows its own unread count in the thread list and header. The parent channel's count covers
    top-level messages only.
  - The divider, "Jump to first unread" and "Mark unread" work inside a thread the same way, with the thread's own
    marker.
- **Mentions.**
  - A mention is any of:
    - `<@you>`;
    - a mentionable role you hold;
    - `<@everyone>` or `<@here>` when the sender may use them (all three as today);
    - **new:** a reply to one of your messages.
  - The mention flag is computed locally, as today.
- **@ tile and mentions inbox.**
  - An @ tile in the left rail shows the number of unread mentions across all servers and DMs.
  - Clicking it opens the mentions inbox (`Route::Activity`, whose strings already exist). It lists mentions newest
    first, each with its server and channel, and jumps to the message.
  - The inbox pages in time order over the window the core keeps.
  - Opening a mention marks that channel read up to it, as opening the channel does.

### 2. Group-DM creation (desktop)

- The DM picker allows choosing several people, up to the server's existing cap (`max_voice_participants`, default 25),
  and creates the group with the existing `POST /v1/dms`.
- `open_group_dm` moves out of the `testing` feature.
- Membership is fixed at creation; to change members you start a new group. The group's name in the DM list is its
  members' names (builder's choice of format and truncation).
- No server or protocol change. Opening an existing group with the same members follows today's rule: a fresh group
  each time.

### 3. Blocking a person (desktop, device-local)

- "Block" and "Unblock" in the profile card and the person menu. Unblocking is also listed in Settings → Privacy.
- While someone is blocked:
  - their calls and DM rings never ring you;
  - you get no notifications for anything they send;
  - DMs and group DMs with them leave your DM list (group DMs that include them stay, but show their messages
    collapsed);
  - in servers you share, each of their messages shows collapsed as "Blocked message — show", one click to reveal, so
    replies around them still make sense.
- My calls (builder-check round):
  - 1:1 DMs with a blocked person leave the list. Every group DM stays, with their messages collapsed.
  - Unblocking brings the 1:1 DM back, with anything they sent meanwhile.
  - Their messages never count toward unread counts, mentions, the @ tile or the mentions inbox, so the block list
    lives in the core's local store, where `activity()` and the mention query can exclude them.
- Voice (Jonas: "Hear them, marked"):
  - In a shared server voice channel you still hear them.
  - Their tile shows they are blocked, with a one-click local mute for you.
  - Rings and DM calls from them stay silenced.
- They are never told. Nothing about a block is sent to the server or to them, and nothing is logged.
- The block list is stored on this device only, in the core's local store. Syncing it comes with part C.
- New strings: "Block", "Unblock", "Blocked message — show", plus a Settings → Privacy list title and empty state,
  all through the strings catalogue. Builder's wording, in the house style.

### 4. Voice moderation (server + SFU + desktop)

- **Actions on another person in a voice channel:** server mute, server deafen, move to another voice channel,
  disconnect.
- **Scope** (my call): voice channels in a community only, the Bot included, so a moderator can silence its music.
  DM and group-DM calls have no roles and are out of scope.
- **Who may act** (my calls on how the checks map):
  - Server mute and deafen apply community-wide, so applying or undoing them needs **mute members** at community
    level: the role permission without channel overwrites.
  - Disconnect needs **move members** in the channel the target is in.
  - Move needs **move members** in both the source and the target channel.
  - The actor's top role must be higher than the target's, as for kick and ban. Nobody can act on the community's
    owner.
  - Undo controls live in the voice person menu and in the member's profile card, so a mute can be undone after they
    leave voice.
- **Deafen also mutes** (my call, as in Discord): a server-deafened member can neither publish nor subscribe.
  Undeafening restores subscribing and also lifts the mute, unless a separate server mute is still set.
- **Enforcement is in the SFU.**
  - A server-muted member's grant loses the right to publish audio. A server-deafened member's grant also loses the
    right to subscribe.
  - The server recomputes and pushes the grant live with the existing grant update, so a modified client cannot
    bypass it.
- **Persistence:**
  - Server mute and deafen are stored per member in the community and survive leaving and rejoining any voice channel,
    until a moderator with the same permission undoes them.
  - Undoing restores the grant live.
- **Move** reuses the AFK move path: the server decides, the client is told, and it rejoins the new channel. The
  server cannot add a device to an encrypted call itself. A move is refused if the target channel is full or the
  member can't connect there.
- **Disconnect** removes the member from the call (the existing remove path). They may rejoin unless they are also
  server muted or deafened, which still applies.
- **What people see:**
  - the voice member list shows a "muted by a moderator" or "deafened by a moderator" marker, distinct from self mute
    and deafen;
  - the affected member's mic (or speaker) button shows "Muted by a moderator" and can't be toggled.
- **Moderation log** (Jonas, builder-check round: "Into the visible log now"):
  - Each action is recorded where moderators see it: the Moderation log in server settings. That log is the Bot's
    sealed moderation cases (operations 60/64).
  - The server can't write sealed state, so it sends the Bot a new feed event per voice action (actor, target, action,
    channel, time; never content). The Bot seals it into a moderation case, as it does for its other cases.
  - This is a protocol change:
    - a new feed kind, which older Bots ignore;
    - the Bot's handler and sealing;
    - client rendering of the new case kinds.
  - Opus builds it and opus reviews it.
  - The server also writes the action to its own `audit_log` (instance admins), as other moderation actions do.
- New strings go through the catalogue.

### 5. Docs: what the permissions do

- "Manage messages" works: a member with it can remove anyone's message with a reason. "Bypass slow mode" also works.
- Fix `README.md`'s known limitations and `docs/user/getting-started.md`'s "Permissions that do nothing yet" to match
  the code.
- Recheck "view audit log" and "manage nicknames" against the code and describe them correctly.
- After this batch, "mute members" and "move members" also work; document them in `docs/user/voice.md`.

## Constraints

- Flakes are bugs: no retries, raised timeouts or sleeps in tests.
- Never log E2EE content, drafts, names, keys, chords, pixels or window titles.
- New user-visible strings go through the strings catalogue (blocking, voice moderation, unread).
- Opus builds and reviews #220 (SFrame), voice moderation (authz, SFU and protocol) and the block ring path. Sonnet
  takes the rest, haiku the docs.
- ci:local before push. One PR. User docs and screenshots are updated where a person sees a change (the README
  "what works" list, `docs/user`, re-shot screens).
- Server: any schema change, for persisted moderator mutes, is a migration with a test. Voice state gains moderator
  bits without breaking older clients: unknown bits are ignored.

## Left to the builder

- The divider's look and the jump shortcut.
- Inbox paging.
- The group-DM name format.
- String wording, in the house style.
- The migration shape.
- How #220 is instrumented.
