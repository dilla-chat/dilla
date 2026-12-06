# The releases channel

Status: draft for Jonas's review, 2026-12-06.

## Intent

A community can turn on a `#releases` channel. The Bot posts dilla's GitHub release notes in it, for the server and for
the desktop app, styled the way GitHub shows them. Nobody else can write there. The channel is named `releases` by
default, and owners can rename it in server settings.

Why: people on a dilla server should see what changed, in the app they already use, without visiting GitHub. Discord
has announcement channels, but nothing that tells a community what its own server just gained.

## Decisions (Jonas, 2026-12-06)

1. The posts are the GitHub release notes, unchanged, and styled as GitHub styles them.
2. **The Bot is the poster.** The posts are ordinary end-to-end encrypted messages in a Bot channel. The host never
   writes plaintext into the channel.
3. Server and desktop releases are both posted automatically. The default name is `releases`, renameable in server
   settings.
4. **Long notes.** A release is one post. Only messages sent by the Bot may hold up to **16 000** characters; members
   keep the 4 000 limit.
5. **Links.** `[text](address)` shows the text as a link with the destination's host beside it, for example
   "release page (github.com)". The real destination stays visible.
6. **Server releases are posted twice:**
   - when the release is published, with its notes;
   - when this server starts running it, as a short follow-up.

   Desktop releases are posted when published.
7. **Fuller markdown for every message.** It adds headings, lists, tables and `[text](address)` links to all chat. This
   is part of 1.0's markdown item.
8. **Newcomers see past posts** through this wave's history sharing:
   - the channel's history setting defaults to All;
   - admins' and owners' devices, which hold Share history by default, hand the posts over;
   - the Bot does not share history (R74 stands).

## Goals

- A community owner turns the channel on in a single step, and from then on it fills by itself.
- Each post reads like the GitHub release page: headings, lists, tables, code blocks, links.
- No member, moderator or owner can post in it. Only the Bot can.
- Release posts never notify everyone, and never turn a name in the notes into a ping.

## Non-goals

- Release notes from anything other than dilla's own server and desktop releases.
- Per-member subscriptions, translations, or edits to a post after it's sent.
- Backfilling every past release when the channel is turned on.

## Anti-goals

These would make it a failure even if it works:

- The host writing readable text into the channel, or a second, unencrypted copy of the posts.
- A link whose text hides where it goes.
- `@everyone`, `@here` or a member's name in the notes notifying anyone.
- A community whose owner never turned the channel on receiving a channel or a post.
- The server reaching any new outside host.

## Approaches considered

1. **The Bot posts real messages into a built-in Bot channel (chosen).** The posts behave like any channel's: unread
   state, search, links to a post, reactions. The fuller markdown helps all chat.
2. **The server writes host-readable posts.** Rejected because the Bot can post encrypted messages, so there is no need
   for the host to read them (decision 2).
3. **A release page shaped like a channel, read straight from the server.** Rejected because it has no unread state,
   search or reactions, and chat gains no markdown.

## Design

### Where the notes come from: a signed release feed

- After each release is published, CI writes a signed `releases.json` to the same GitHub Pages site as the desktop
  update feed. Each entry carries the tag, the kind (`server` or `desktop`), the version, the title, `published_at`,
  and the release body exactly as GitHub holds it, from `gh release view --json body`.
- The file keeps the latest 20 releases. It is signed with the same detached Ed25519 scheme as the desktop feed, and
  verified against the same pinned keys. An unsigned, expired or badly signed file is ignored.
- **Only the existing sign-and-Pages workflow (`desktop-gpui-sign.yml`) writes it** *(my call)*.
  - The signing key stays in the `desktop-release` environment.
  - The Pages site keeps a single writer, and the `beta/` and `gpui-alpha/` files stay byte for byte.
  - The server release job (`release.yml`), which holds no secrets, starts that workflow after publishing; it does not
    sign anything itself.
- **dillad polls the file** every 30 minutes, but only while at least one community has the channel on and the Bot is
  enabled. The host is the one dillad already contacts for desktop downloads.
  - `[releases] feed_url` in dilla.toml defaults to the pinned URL.
  - An empty value turns the feature off for the whole instance, and then the setting shows as unavailable.
  - The deploy docs say what the poll reveals: the instance's address to GitHub Pages.

### When the Bot posts

| Event | When | Post |
|---|---|---|
| Server release published | A new `server` entry appears in the feed | The release notes |
| This server upgraded | dillad starts on a version it hasn't announced in this community | "This server now runs v0.1.0-gpui15", as a reply to that release's post when one exists, or with the notes when none does |
| Desktop release published | A new `desktop` entry appears in the feed | The release notes |

- **Turning the channel on** posts only the newest server release and the newest desktop release. Past releases are not
  posted.
- **Exactly once.** A server table `release_posts(community_id, channel_id, tag, event, posted_at)` records each post.
  - The Bot posts idempotently through the existing send coordinator, with an operation id derived from the community,
    the tag and the event. The pattern is `WelcomeSender`.
  - A restart mid-post never sends twice and never loses a post.
- **The hand-off** is a new Bot feed kind, `release`. It carries the community, the channel, the event, the tag, the
  title and the body.
- **The body is defanged.** The Bot runs the webhook path's mention neutralising (`neutralizeEveryone` /
  `webhookMentions` in `cmd/dillabot/webhook_post.go`), so `@everyone`, `@here` and `<@user>` tokens are inert. It also
  runs `DefangMarkers` on `[dilla-` markers.

### The channel

- **The setting** lives in Server settings → Channels: a "Releases channel" switch with a name field (default
  `releases`).
  - It is off by default.
  - Only the owner, or someone with `manage_channels`, can change it.
  - The switch is disabled with a one-line reason in three cases: the instance has no Bot, the Bot isn't installed in
    this community, or the feed is turned off *(my call: no new Bot capability bit; installation is enough)*.
  - If the Bot is removed while the channel is on, the channel stays and the posting stops. The switch then shows the
    reason.
- **Turning it on** runs on the owner's client, because the channel's encrypted group has to be created by a member's
  client:
  - the client creates the text channel and its group, as any channel is created;
  - it marks the channel as a Bot channel (the owner is the human actor), and the existing flow adds the Bot;
  - the server then sets the built-in marker `{"releases":"builtin"}` through a releases route, and no other route can
    write it. The model is the AFK channel's marker;
  - an `@everyone` overwrite denies `send_messages`;
  - the Bot's managed role gets an allow overwrite for `send_messages`;
  - reactions stay allowed.

  - the channel's history setting is set to All.

  The server restores drift the AFK way, by putting back the overwrites and the Bot-channel mark. The name is never
  reset. A lost group is repaired the way any channel's is; this design adds nothing for it.
- **Renaming** works from the setting's name field and from the ordinary channel edit form.
- **Turning it off** stops the posting. The channel stays as an ordinary read-only channel, which the owner can delete
  as usual. This avoids losing anything on a mis-click. The channel keeps its marker and its Bot-channel mark.
- **Turning it on again** reuses the marked channel if it still exists. If it was deleted, a new one is made, and it gets
  the newest server and desktop posts again, because the exactly-once key includes the channel.
- **The channel's default notification level** is "mentions only", so a release never pings, and the defanging means it
  never mentions anyone.

### Message size

- The limit counts UTF-8 bytes, as today's does *(my call; Jonas's "16,000 characters" is read as bytes)*. Members keep
  4 000 bytes. A message whose sender is the community's Bot may hold up to 16 000 bytes, which fits the gpui14 notes
  (about 7 000) more than twice over.
- **Enforcement is in the core only.** The server never sees a Bot channel's bodies. The core accepts more than 4 000
  bytes on receipt only when the sender is the Bot, from what it already knows about Bot accounts. It refuses a
  member's send over 4 000, and a receiving core refuses a member's message over 4 000.
- `protocol/04` and its vectors gain the rule.

### Markdown

These are added to the message markdown, in both the parser and the renderer:

- **Headings.** `#`, `##` and `###` at the start of a line. `####` and deeper render as `###`.
- **Lists.** Bullet lists with `-` or `*`, and numbered lists with `1.`, one level of nesting.
- **Tables.** GitHub pipe tables with a header row and a separator row. Cells hold inline markdown. A table wider than
  the message column scrolls sideways inside the message.
- **Links.** `[text](address)` renders the text as a link, followed by the destination's host in muted text.
  - Only http, https and mailto addresses become links; any other address stays literal.
  - The host follows the existing link rule: normalised, with non-ASCII hosts shown as punycode.

Unchanged:

- Images (`![…](…)`), raw HTML, and everything else stay literal.
- The parse stays O(n log n) on 16 000 characters.

WCAG:

- Headings are exposed as headings, at their level.
- Lists are announced with their item count.
- Table cells are read with their column header.
- A link's accessible name is "text, host".

### Copy

The strings live in `packages/web/src/strings/` and are generated into the desktop:

- the switch label, its hint, the name field, the two disabled reasons, and the turn-off confirmation;
- the upgrade line.

No crypto words. The hint says the Bot posts dilla's release notes here and nobody else can write in it.

## Left to the builder

- The exact Bot feed frame layout, and the migration number.
- How the core recognises a Bot sender, using the existing Bot identity signals.
- Whether the web client's markdown, which is deprecated, gets the same grammar. Keep any shared parity vectors passing.
- Poll jitter, and retries on a failed fetch (the next poll).
- Where the upgrade reply points when the publish post was never made.

## Testing

- **Feed:** signature, expiry and key pinning, and the rejection of an unsigned or tampered file.
- **Exactly once:** across a restart mid-post, two dillad starts on the same version, and turning the channel off and on.
- **Permissions:** a member, a moderator and the owner can't send in the channel; the Bot can. Drift is restored, and a
  rename survives the restore.
- **Size:** the Bot at 16 000 bytes is accepted. A member at 4 001 bytes is refused on send and on receipt.
- **Newcomers:** a member who joins after a post gets it through history sharing from an admin's device.
- **Markdown:** parser vectors for each new construct; mixed and malformed input stays literal; a link shows its host.
  Plus a golden of a rendered gpui14 release post.
- **End to end:** turn the channel on, publish a fake feed entry, see the post; start a new version, see the follow-up
  reply.
