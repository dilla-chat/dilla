# 10 — Community bot

## Scope

Bot v2, wire 6. This document defines what a community's Bot is and how it is reached: the
command catalog, the Bot's command key, the sealed request a member's device sends, the replies,
the state hints, Bot channels, incoming webhooks, the Bot's connection to the instance, and its
health. The `/v1` prefix is unchanged; E2EE and media remain version 1.

There is one independently signed native Bot identity per community. dillad supervises the Bot as a
child process, under its own operating-system user; there is no public SDK and no third-party Bot
installation. A command is a request sealed to a key only the Bot holds, so the instance relays it
and never reads it. The members' commands travel on the gateway socket (`02` § Gateway frames),
the Bot's side on a local Unix socket, and nothing polls.

Bot v2 removed the per-member interaction groups (MLS group kind 3) and AutoModeration. Nothing in
this document describes them except § Retired v1 surfaces, which says they are refused. The sections
after § Health keep the operation numbers and argument shapes, the helper contract and the
installation API that the sealed request still uses. Implementation status is tracked in the Bot
plan, not inferred from this document.

## Encoding

Use the deterministic subset in `04`: uint64, bstr, tstr, arrays and null only,
minimal heads, definite lengths, no trailing bytes, at most eight nesting levels.
All identifiers in this document are nonzero bstr16, lowercase hex in URL paths.
Length limits are encoded bytes, not characters. Raw byte fields containing CBOR
are decoded separately under the same strict rules. Error responses expose stable
codes, never submitted messages, provider credentials or signing material.

## Command catalog

Bot v2 keeps, per community, the catalog of commands the Bot offers. None of it is command content.

A catalog is the CBOR array `[[name, description, operation, args_shape, permission_bit,
needs_bot_channel, handler_kind]…]`: `name` 1–64 bytes of text and unique in the catalog,
`description` at most 512 bytes of text, `operation` a uint, `args_shape` at most 16 arguments
`[name(text 1–32 bytes, unique), type_code(uint), required(uint 0|1)]` with type codes 0 text, 1
uint, 2 user, 3 channel, 4 duration (uint seconds), 5 bool (uint 0|1) — a user or channel argument
is a 16-byte id the member picks, never one the catalog carries; anything else is refused, `permission_bit` a mask of the permission bits of `09` § Permissions (0
means every member), `needs_bot_channel` uint 0 or 1 (the subset has no boolean), and
`handler_kind` a uint, kept as sent: 0 is a picker command, 1 an operation an app surface sends
(a sealed read or an app operation, § Sealed request, § Reply and § State hints; clients never
show it in the picker), the other values are reserved for outgoing integrations. At most 256
commands.

A member is shown only the commands they may use. A command is shown when `permission_bit` is 0,
or when the member's community-wide permissions hold every bit of it and, for a bit a channel
overwrite can change, at least one live text or voice channel of the community still grants it
to the member after that channel's overwrites. A Bot account is shown nothing. "Needs a Bot
channel" is a command's `needs_bot_channel` with an empty Bot channel list, not a Bot state.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `GET /v1/communities/{community}/bot/catalog` | E (community member), socket | — | `[revision, commands, publication\|null, status]`; `commands` filtered for the caller; `status` is `[state, since\|null]`, state 0 ready, 1 degraded, 2 offline, 3 disabled, 4 absent; 404 for a non-member |
| `GET /v1/bot/revisions` | E, socket | — | `[[scope_kind, scope_id, revision]…]`, the elements of gateway op 63: kind 0 the caller's own user scope in each of its communities that holds one (scope_id the community), kinds 1 channel and 2 call (scope_id the voice channel) for channels the caller can view, kind 3 each of the caller's communities' catalog revision |
| `PUT /v1/bot-runtime/communities/{community}/catalog` | B (ready, path community) | the catalog | `[revision]`; a changed catalog takes the next revision and is pushed as gateway op 61 to every connected member, filtered for that member, after the answer; an unchanged one keeps its revision |

## Command key

Each community's Bot holds a command key pair, and publishes the public half to the instance.

The command-key publication is `dilla_core::bot::command`'s `[1, community_id, key_id,
public_key, not_after, bot_device_id, sig]`, signed by the Bot device's DSK over `"dilla bot
command key v1" || CBOR([1, community_id, key_id, public_key, not_after, bot_device_id])`. The
instance stores it only when `bot_device_id` is a listed, unrevoked device of the community's
Bot user in the newest verified device list it serves, the signature verifies under that
device's key, `community_id` is the route's community, and `now <= not_after <= now + 691200`
(8 days), and `bot_device_id` is the installation's own device. Clients verify it again against
the device list before sealing to it. A publication with a new `key_id` gives the catalog the next
revision and is pushed with it (gateway op 61 carries the publication), so a rotated key reaches
connected clients at once and reconnecting ones through the revision sync.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `PUT /v1/bot-runtime/communities/{community}/command-key` | B (ready, path community) | the publication | `204`; `403` when the signer is not the installation's listed, unrevoked device or the signature fails, `400` for another community or a `not_after` in the past or more than 8 days ahead; a new `key_id` bumps the catalog revision and pushes op 61 |

The Bot rotates the key weekly and keeps the previous private key for 24 hours, then deletes it. A later leak of
the current key opens no reply (reply keys are one-time) and no request older than the rotation window.
The Bot page shows the key's fingerprint.

The rotation tail: dillad keeps relaying to the previous key until the new publication lands. If the Bot rotates while
dillad is down, dillad still relays to the retired key after it comes back until the Bot's republish arrives; the Bot
answers such a command `UnknownKey` (nothing reaches a handler), which triggers its throttled republish, and the
client's next send is `410 E_BOT_KEY_STALE`, so it refetches the catalog and seals to the new key. The window heals
itself and costs at most one refused send per client.

## Sealed request

A member's device sends one sealed request per command. Its plaintext, before sealing, is the
deterministic CBOR array

```
[1, request_id, community_id, channel_id|null, operation, args, sent_at, reply_key,
 key_id, user_id, device_id, sig]
```

- `request_id` is a nonzero bstr 16, the command's stable id: a Retry reuses it.
- `operation` is the uint of the catalog entry (§ Command catalog) and `args` at most 32 arguments, each a
  uint, bstr, tstr or null.
- `sent_at` is Unix seconds on the sender's clock; the Bot refuses one more than 120 seconds before or
  after its own.
- `reply_key` is a fresh one-time X25519 public key (32 bytes). Every answer is sealed to it (§ Reply).
- `key_id` is the command key the request is sealed to (§ Command key); `user_id` and `device_id` are the
  signer's own.
- `sig` is the device identity key's Ed25519 signature (bstr 64) over the ASCII bytes
  `dilla bot command v1` followed by the CBOR of the first eleven elements.

The plaintext is sealed with HPKE (RFC 9180), base mode, DHKEM(X25519, HKDF-SHA256) (`0x0020`),
HKDF-SHA256 (`0x0001`) and AES-128-GCM (`0x0001`), the suite `CIPHERSUITE` of `00` already names. The
`info` is `dilla bot command v1`, the associated data is `request_id`, and the recipient is the command
key's public key. The sealed form, at most 16384 bytes, is the array `[1, key_id, request_id, enc(bstr 32),
ciphertext]`.

The Bot opens it under `key_id` and refuses it unless all of these hold: the signed `request_id`, `key_id`
and community equal the outer ones and the key's community; the signature verifies under the listed,
unrevoked key of `device_id` in the signer's device list, as the Bot's feed pushed it (§ Bot connection
and feed), never read per command; `user_id` and `device_id` are those dillad attached outside the seal;
`sent_at` is inside the 120-second window; and the `request_id` was not already answered (answers are kept
five minutes, and a repeat is answered from them without running the handler again). It then authorises the
operation from the member's current permissions in the same pushed feed state.

With no first answer in 5 seconds the client shows "The Bot didn't answer" and offers Retry. Retry sends the
same `request_id`, sealed again to a fresh `reply_key`, so it is idempotent. No capability read comes before
a command: the Bot answers `404 E_BOT_UNSUPPORTED` for an operation it does not offer.

The relay. A member's device sends a sealed command (`dilla_core::bot::command`, `[1, key_id(bstr 16),
request_id(bstr 16), enc(bstr 32), ciphertext(bstr)]`, at most 16384 bytes) over its gateway
socket as `POST /v1/communities/{community}/bot/commands`, body `[request_id(bstr 16), sealed]`.
The instance decodes only that outer array, strictly: deterministic CBOR, version 1, exact lengths,
non-zero ids, and the sealed `request_id` equal to the body's (else `400`). It never opens the seal.
It does check `key_id` against the command keys it holds: the published one, and, for
24 hours after a new `key_id` is published, the one it replaced (the Bot's helper keeps opening that
key for the same 24 hours). Any other `key_id`, or any at all before a key was published, is
`410 E_BOT_KEY_STALE`, nothing is relayed or remembered, and the client reads the catalog once and
resends the same `request_id` sealed to the published key. Such a command could not be answered
otherwise: a seal the Bot cannot open yields no reply key.
It pushes gateway op 64 `bot_command` `[request_id, community_id, user_id, device_id, sealed]` to
the Bot runtime's connection, where `user_id` and `device_id` are the sending connection's
authenticated session, never anything from the body, and answers `202 [0]`.

The relay's only state is an in-memory ledger of `request_id → (device_id, community_id)`, kept
five minutes after the latest relay of that id. Each device holds at most 256 entries (a device at
its quota loses its own oldest entry, never another device's), and the ledger at most 65536 in all
(the oldest is evicted first). A command whose `request_id` another device (or another community) sent within the five
minutes is `409 E_BOT_DUPLICATE`; the same device sending it again is accepted and pushed again
(the Bot de-duplicates). The socket's `idem` replay record (`02` § `request`) answers a retry of the
same request frame from its record without pushing again; a re-send with a new `idem` reaches the
handler and is pushed again. Nothing about a command is stored: no row, no log line carries the
sealed bytes. The route is metered per device in its own `bot_command` bucket at the `read` rate
(`limits.rate.read_per_second` / `read_burst`, 10/s and burst 60 by default): since wire 6 the app's Bot surfaces
(poll cards, the player and its dock, the reminders inbox) read and act through it. Clients pace it in a bucket of their own at 80 % of that rate.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/communities/{community}/bot/commands` | E (community member; also the ready Bot of `community`, for its health probe only), socket | `[request_id, sealed]` | `202 [0]`; `400` for a malformed body or sealed form; `404` for a non-member; `403` when the installation is disabled; `409 E_BOT_DUPLICATE`; `410 E_BOT_KEY_STALE` for a `key_id` that is neither the published key nor the replaced one inside its 24 hours; `503 E_BOT_OFFLINE` with no installation, an installation that is not ready, or no Bot runtime connection: none live, none parked in its resume window, and none dropped within the last 120 s (the resume window). A command relayed in that last window is carried to the Bot's next identify and answered `202` (`02` § Bot runtime) |

### App surfaces on sealed commands

The app's own Bot surfaces (the player and its dock, poll cards and the poll form, the reminders
inbox, the music provider status, scheduled announcements and role panels) send sealed commands
too; nothing in the app reads or writes the Bot through interaction groups any more.
They use catalog entries of `handler_kind` 1, which the picker never shows:

- the sealed reads: `91` poll get `[poll_id]`, `92` music state `[]` (channel: the voice channel),
  `93` reminders due `[cursor|null]`. Poll get answers the poll's voters too, as a third element
  `[previews, distinct, capped]`: per answer the first five voters (16-byte user ids), the number of distinct voters
  (counted up to 2000), and `1` when that count stopped at the bound. A card reads its poll once per hint and never
  its voters page by page. Reads of one poll by many members within 100 ms are served from one computation of the poll
  and its voters; each member is still authorised from the Bot's feed state and answered with their own choices, and a
  vote or a close ends the window for that poll;
- app operations, numbered 100 + the v1 operation they run: music `111`–`125` (search, enqueue,
  pause, resume, skip, stop, seek, volume, shuffle, repeat, remove, move, clear, provider status,
  announce; all but provider status act in the request's channel, the voice channel), role panel
  publish `131` (`manage_roles`), announcements `150`–`152` (`manage_community`), polls `170`
  create, `172` list, `173` vote, `174` close, `175` voters, reminders `180` create, `181` list, `182`
  cancel, `183` dismiss.
- the admin settings pages: Welcome settings `101` read `[5]` and `102` save `[revision, 5, document]`
  (feature Welcome, `manage_community`, which the handler checks again), and moderation evidence `161`
  `[0, receipt_id, reason, excerpt]` (any moderation feature). The Bot admits evidence from any current member, whatever
  permissions they hold, because the instance already decided the action the evidence is about. It stores the reason,
  never the excerpt, and only when the instance's receipt for `receipt_id` (an accepted removal of a message or of files, or a warning) names this community and exactly the
  sending user and device as the actor. A request with no such receipt is refused
  `503 E_UNAVAILABLE`, the same answer whoever sends it and whether or not a receipt exists for somebody else. The app's
  device sends it itself when it resumes evidence after a reload, under the request id its protected outbox reserved;
- the Bot page's status, the sealed read `94` `[]` (`manage_community`, offered whatever the features), answered by
  the Bot from its own state: `[null, [1, needs_re_add, starts]]`, `needs_re_add` the Bot channels whose group the Bot
  cannot join on its own and the caller can view (16-byte ids, ascending: its Welcome to that group went stale, never
  came or can never be applied, or its resync of its own leaf was refused for good, § Bot channels), `starts` the last
  20 music starts, oldest first, as `[first_frame_ms, cold(0|1)]`.

The moderation log reads its two pages as the app operations `160` (`moderation.cases`) and `164`
(`moderation.evidence.list`), `[cursor bstr(1..256)|null]`, offered to members with `view_audit_log`. The app operation
`166` (`moderation.manual`, v1 operation `66`) takes the same argument, is offered to the same members and answers the
manual cases of `164` with more about each (operation 66 below). A Bot that predates it answers `404 E_BOT_UNSUPPORTED`,
and the client then reads `164`.

Its voice page (batch 4) is the app operation `165` (`moderation.voice`, v1 operation `65`), `[cursor bstr(1..256)|null]`,
offered whatever the features to members with `view_audit_log`, which its reader checks again, fresh, on every page
(without it: `E_FORBIDDEN`). It answers `[1, rows, cursor|null]`, at most 8 rows, newest first, each
`[event_id(bstr 16), actor(bstr 16), target(bstr 16), action(uint 1..6), channel(bstr 16), to(bstr 16)|null,
at(uint unix s)]`, the action and channel as the feed's kind 11 `voice_moderation` (`02` § Bot runtime) carried them. The
Bot seals each kind 11 event as one voice case in its own state area 10, keyed
`vc1-<hex(2^64 - 1 - at_ms, 8 bytes big-endian)><hex(event_id)>` (an ascending scan is newest first), its value the
deterministic CBOR `[1, instance, community, installation, event_id, actor, target, action, channel, to|null, at_ms]`;
a key already present is left as it is, so the snapshot's replay adds nothing. Voice cases are kept 90 days, as the
automatic cases are. They are a page and an area of their own because a client of an earlier version decodes page
`160` strictly: one voice row there would fail its whole page. A Bot that predates the page answers `165`
`404 E_BOT_UNSUPPORTED`, and the client then hides the voice source.

The operations on existing polls and reminders (poll get, list, vote, close and voters; reminders due, list, cancel
and dismiss) are offered whatever the installation's features, as v1 kept them; only creating a poll or a reminder needs
Polls or Reminders on.

A v1 poll the Bot posted in a channel that is not a Bot channel stays as read-only history. The Bot authorises poll
reads, votes and closes from its feed state, which carries the channels it was told of, the Bot channels; in any other
channel a member holds no permission there, so `91` poll get, `173` vote, `174` close and `175` voters answer
`E_FORBIDDEN` for such a poll. Its message stays in the channel with its question and answers; a card that reads it
is refused, so it shows no live tally and takes no vote. New polls are created only in Bot channels.

An app operation's sealed arguments are the v1 operation's arguments (ids as 16-byte byte strings),
preceded for a mutation by the expected revision (uint); the Bot checks and normalises them with the
v1 request decoder and runs the same handler. A poll created through `170` must name the request's
channel, where the Bot authorised `send_messages`. The other app operations that name a channel in their arguments
authorise it in their handler, as v1 did: `131` (the role panel's channel; the Bot also requires `view_channel` and
`send_messages` there from its feed state, so only a Bot channel qualifies), `151` (an announcement's channel), `172`
(the channel whose polls are listed) and `180` (a reminder's source channel, which needs `view_channel` and
`read_message_history`). Every one of them answers `[revision uint|null,
data bstr]` with the v1 response data, or a bare code (`E_INVALID`, `E_FORBIDDEN`, `E_BOT_STALE`,
`E_CONFLICT`, `E_UNAVAILABLE`, `E_BUSY`, `E_NOT_FOUND`, `E_UPGRADE_REQUIRED`, `E_INTERNAL`). A
mutation is not a read for the Bot's timeout rule: a timed-out member's vote or dismiss is refused.
A client reconciles a mutation that went unanswered by sending the same request again: the Bot
answers what it did, from its five-minute answer cache, and never runs it twice.

## Reply

The Bot answers through `POST /v1/bot-runtime/replies`, body `[device_id(bstr 16), request_id(bstr
16), seq(uint ≤ 2^32−1), sealed(bstr 1..65536), final(uint 0|1)]` (the subset has no boolean).
The instance delivers gateway op 62 `bot_reply` `[request_id, seq, sealed, final]` to that device
only, and answers `204`; a `request_id` the ledger does not hold for that device in the replying
Bot's own community is `404`. One request takes at most 16 replies and 256 KiB of sealed replies
in all; a reply past either is `413 E_TOO_LARGE` and is not delivered. A device whose socket dropped holds the reply in its suspended
connection's replay ring for at most two minutes (`02` § Ephemeral).

A reply is sealed to the request's `reply_key`: HPKE as above with `info` `dilla bot reply v1` and
associated data `request_id` followed by `seq` as four bytes, big-endian, so an answer cannot be moved to
another request or position. The sealed form, at most 65536 bytes, is `[1, enc(bstr 32), ciphertext]`.
The plaintext is `[status, body, final]`: `status` a uint up to 65535 (200 ok), `body` a bstr, `final`
a uint 0 or 1. The client acts only on the sealed `final`; a `status` of 400 or more is a refusal whose
`body` may be a bare error code. A command may stream several answers ("Searching…", then "Now
playing"). The Bot's own refusals are:

| status | code | when |
|---|---|---|
| 401 | `E_BOT_SIGNATURE` | a bad signature, the wrong device, an unlisted or revoked device, or a user whose device-list ingest failed (retry) |
| 403 | `E_FORBIDDEN` | the member lacks the catalog entry's `permission_bit` in the command's channel, or is timed out and the command is not a sealed read |
| 404 | `E_BOT_UNSUPPORTED` | the operation is not in the catalog |
| 408 | `E_BOT_STALE` | `sent_at` outside the 120-second window |
| 409 | `E_BOT_REPLAY` | the `request_id` belongs to another user or device |
| 503 | `E_BOT_OFFLINE` | no feed bound or no snapshot applied yet (retry) |

A seal that does not open has no reply key, so it gets no reply; the client times out. A device that is
offline when a reply arrives loses it after two minutes, so a result that must outlive that (a reminder, a
poll) lives in the Bot's state and is read from any of the user's devices. Redelivery after a Bot
reconnect never runs a command twice.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/bot-runtime/replies` | B (ready, own community) | `[device_id, request_id, seq, sealed, final]` | `204`; `404` for a request not relayed from that device into the Bot's community in the last five minutes; `413 E_TOO_LARGE` past 16 replies or 256 KiB for the request |

## State hints

The Bot raises a scope's revision with `POST
/v1/bot-runtime/state-hints`, body `[scope_kind(uint 0 user, 1 channel, 2 call), scope_id(bstr
16)]`, raises the scope's stored revision in the Bot's community and answers `200 [revision]`. The scope
must be the Bot's own community's: a member (user), one of its Bot channels (channel: the only
channels the Bot keeps channel state in) or a live voice channel (call; the scope id is the voice
channel, as `GET /v1/bot/revisions` reads it); any other scope is `404` and nothing is bumped. A
user scope's revision is that user's in this community only, so one community's Bot learns
nothing of another's hints. Gateway op 63 `bot_state_changed` `[scope_kind, scope_id, revision]`
goes to the user's live connections (with `scope_id` the **community**: the user is the receiving
connection's own), to the connections subscribed to the Bot channel's text group, or to the online
devices of the call group of the channel's live call. State hints are metered per Bot device in a `bot_runtime`
bucket at the `read` rate (10/s, burst 60 by default). Replies have their own `bot_reply` bucket per Bot device,
200/s with a burst of 400: every member command and every app-surface read is answered once,
so the budget is the community's (about one answer a second for each of 200 members, and one hint's worth of reads
from every member's surfaces at once), and it cannot outrun the members' own `bot_command` budgets, since each reply
needs a request the relay took within five minutes. The Bot paces itself below it (180/s, burst 360), apart from its
own reads and its hints.

A client that sees a newer revision fetches once, with a sealed read (`91` poll get, `92` music state, `93`
reminders due). It coalesces bursts, at most one fetch per scope per 250 ms, and fetches nothing for a
scope it is not showing, except the user scope that carries reminders. A device that was offline compares
the revisions of `GET /v1/bot/revisions` at connect and fetches once if behind.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/bot-runtime/state-hints` | B (ready, own community) | `[scope_kind, scope_id]` | `200 [revision]`; `404` for a scope outside the Bot's community or a channel that is not a Bot channel; `400` for another scope kind |

## Bot channels

An admin marks a text channel as a Bot channel, in the channel's settings or on the Bot page. The Bot is a member of
Bot channels and posts only there.

The Bot lives only in Bot channel groups. The rule is kept in seven places:

- Marking a channel runs that channel's membership sync at once. It proposes the Bot's devices into the
  channel's text group, a member of the group (the marking admin's device first) commits the Add, and the Bot
  applies the Welcome.
- Unmarking voids the Bot's outstanding Adds in the group and proposes out a leaf it holds there.
- The commit-time access check refuses the community's Bot user for the text group of any channel that is not a
  Bot channel, so a commit that carries its Add is refused.
- The membership sync leaves the Bot out of the Adds of a channel that is not a Bot channel, and proposes out a
  stray leaf the Bot holds there (a commit in flight across an unmark, or a stale read, can carry one in). When
  the Bot-channel rule cannot be read, the sync fails closed for the Bot alone: it is left out of the Adds, no
  Bot leaf is proposed out on that guess, and the Removes of members who lost access still run.
- The Bot's resync of its own leaf in a `text` group (`POST /v1/groups/{id}/resync` from a managed Bot's session,
  `02` invariant 5) needs its leaf and a Bot channel. With no leaf in the group the request would be a join by
  external commit, and it is refused however eligible the Bot is. With a leaf it is refused once the access check
  no longer admits the Bot: the group's channel is not a Bot channel the Bot can view, or the Bot's installation is
  neither joining nor ready. Both are `404 E_NOT_FOUND`. `call` groups are not narrowed: the Bot joins a call by
  external commit.
- A heal (`02` invariant 11) cannot join the Bot to a `text` group: a Bot's external join in a replayed tail is
  `422 E_COMMIT_INVALID` with `rule = "add_acl"`. A Bot's own-leaf resync in a tail is replayed as it was accepted,
  whatever the channel is now, because a tail is history and refusing it would strand the heal of the whole group;
  a leaf this leaves the Bot outside a Bot channel is the stray leaf the membership sync proposes out. A heal that
  reseeds the group asks the access check for every leaf of the tree it adopts.
- The Bot registers a `text` group (§ Managed Bot group registration and recovery) only for a Bot channel it can
  view. For any other text channel the registration is `403 E_FORBIDDEN` and nothing is written. A registered
  group starts at its registrant's own leaf, with no Add and no Welcome.

On its side the Bot forgets its local MLS state of a text group it was removed from or that is not a Bot channel's
(helper op 27 `group_forget`). A Welcome into the text group of a channel that is not a Bot channel is acknowledged
without being applied; a Welcome into a Bot channel's text group is applied, also after the Bot was removed from it. A
Bot whose history in a Bot channel's text group was pruned before it read it (its catch-up answers `410 E_PRUNED`,
`02` § Retention) rejoins by resyncing its own leaf: the external commit gives it the new epoch only, never a pruned
one, and it reads on from that commit. A Bot channel's text group that the Bot's helper holds as `NEEDS_RESYNC` (group
state 3) recovers the same way, once the Bot has checked that the instance still counts its leaf.

The Bot posts at most one group's resync on a pass. What it does with the answer:

- **A final refusal** forgets the group at once: any `404` or `403`, `E_REMOVE_PENDING`, `E_GROUP_CLOSED`, or
  `E_COMMIT_INVALID` with a `rule` other than `epoch`. The same answers are final when the Bot reads the GroupInfo and
  the tree for the commit. A leaf the instance no longer counts is final too.
- **No verdict** keeps the upload staged, and a later pass posts the same bytes again: `E_BUSY`, `E_UNAVAILABLE`,
  `E_RATE_LIMITED`, `E_COMMIT_REQUIRED`, any `5xx`, `429` or `408`, or no answer. If the group's current GroupInfo is
  the staged one, the instance took the upload and the Bot has rejoined. A try that fails before its post has no
  verdict either.
- **Any other answer** drops the upload, and the Bot tries again later. The third such answer before the group has
  rejoined is final. A stale epoch (`E_COMMIT_INVALID`, `rule = "epoch"`) is first tried once more on fresh state in
  the same pass, unless the instance answered another try within the last hour; the answer that leads to that second
  try is not counted.

After any verdict, an acceptance included, the Bot stages no new resync of that group for an hour, apart from that one
second try. The staged upload, the start of that hour and the count of refused tries survive a restart of the Bot.

The Bot also forgets the group when it holds a join with no staged upload to resume, or when the channel stopped being
a Bot channel it can view by the time the resync landed.

A Bot whose Welcome to a Bot channel went stale, or whose resync was refused for good, says so in its status read
(`94`), and the Bot page's re-add (below) proposes its old leaf out and then its devices in.

A Bot channel is unmarked in the same transaction when its channel stops being an end-to-end text
channel (a channel PATCH to readable), when the channel is deleted (which also deletes the webhooks
that target it), and when the community is deleted (which also drops the community's catalog,
command key and webhooks).

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `PUT /v1/communities/{community}/channels/{channel}/bot-channel` | E (manage_community and `view_channel` in the channel), socket | — | `204`; `400` unless the channel is a live end-to-end text channel that is not the AFK channel; `404` for a channel outside the community or one the caller cannot view |
| `DELETE /v1/communities/{community}/channels/{channel}/bot-channel` | E (manage_community and `view_channel` in the channel), socket | — | `204`, also when the channel was not marked; `404` for a channel the caller cannot view; `403` for the live releases channel while releases are on. An unmark voids the Bot's outstanding Adds in the channel's text group and proposes out a leaf it holds there |
| `GET /v1/communities/{community}/bot/channels` | E (any human member), socket | — | `[[channel_id, marked_at, marked_by]…]` of the Bot channels the caller can view (`view_channel`), oldest mark first; 404 for a non-member |
| `POST /v1/communities/{community}/channels/{channel}/bot-channel/re-add` | E (manage_community and `view_channel`), socket, audited (`bot.channel_readd`) | — | `[state]`: `1` while the Bot still holds a leaf in the channel's text group (each such leaf is proposed out; ask again once that commit lands), `0` once the Bot's devices are proposed in; `409 E_NOT_BOT_CHANNEL` for a channel that is not a Bot channel, `404` with no Bot |
| `GET /v1/communities/{community}/releases` | E (any member), socket | — | `[enabled(uint), channel_id(bstr16\|null), availability(uint)]`: availability `0` available, `1` no Bot on this instance or its releases feed is off, `2` the Bot is not installed and ready; `channel_id` is null when none was chosen, it is deleted, or the caller cannot view it; `404` for a non-member |
| `PUT /v1/communities/{community}/releases` | E (a human member; the rights below), socket, audited | `[enabled(uint), channel_id(bstr16\|null)]` | `204`. Rights, checked under the community lock: turning it on into the stored live releases channel (`channel_id` null or that channel) needs `manage_channels` **in that channel**, overwrites applied; `channel_id` null with no live releases channel makes the server **create** a fresh end-to-end text channel named `releases` in the same transaction, on community-wide `manage_channels` (a member's client then creates its group, as for any new channel); any other existing channel also needs `manage_community`, the Bot-channel mark's authority; every overwrite bit the turn-on changes must be one the caller holds in the channel (`403` otherwise); turning it off needs `manage_channels` in the stored live channel, else community-wide. Turning it on needs availability `0` (else `409 E_RELEASES_UNAVAILABLE`) and a live end-to-end text channel of the community that is not the AFK channel (`400`; `404` outside the community or unviewable) while no other live channel is the releases channel (`409 E_CONFLICT`). It writes the server-only marker, the Bot-channel mark, an `@everyone` overwrite denying `send_messages`, the Bot role's overwrite allowing `view_channel` and `send_messages` and the history policy All, then sends op 54. Turning it off sets enabled to 0 only. In a releases channel only the Bot posts a class-0 upload; no overwrite's `send_messages` bit changes, the Bot role's `view_channel` bits stay, no overwrite on the Bot's user denies it `view_channel` or `send_messages` (`403`), and the mode and visibility stay |

### The Bot's membership pass

The Bot keeps its groups current in passes, and a pass that left work to do asks for the next one. A pass reads the
community's channel list, then does three steps in this order. Until the Bot has its first feed snapshot it does not
know its Bot channels: it forgets no `text` group in step 1, reads no Welcome and syncs no `text` group.

**1. Forget.** The Bot first forgets each call group of its community whose voice channel is gone from the list, unless
it is using that call. The list has only what the Bot may view, so a voice channel hidden from the Bot counts as gone;
if the Bot can view it again, it joins the next call there as it joins any other. A call group that the Bot's helper
refuses to forget is kept, and the refusal is that group's own (step 3). A list that could not be read ends the pass,
and nothing is forgotten. A Bot that then still holds more than 64 groups ends every pass here and logs
`error_class=too_many_groups`.

Before any Welcome is applied, the Bot also forgets each `text` group of its community that it still holds and whose
channel is gone, is not a Bot channel, or now names another `text` group. A group that is still its Bot channel's
`text` group is never forgotten here. A Welcome cannot join a channel's new group while the Bot still holds the old one.

**2. Welcomes.** The Bot reads one page of Welcomes a pass, after a cursor it stores (32 a page). The cursor moves past
the page only once every Welcome in it is handled, so a Welcome that ended the pass is read again. A full page asks for
another pass. The Bot sorts each Welcome by its group:

- *The `text` group of a channel that is not a Bot channel:* acknowledged, never applied.
- *The `text` group of a Bot channel, or a call group the Bot is active in:* applied. If the Bot has a resync of that
  `text` group staged, it discards the staged upload first and the Welcome is judged on its own.
- *Any other group:* the Welcome proves no membership and is never applied. The Bot reads the channel list once more.
  If a channel now names the group as its `text` group, the pass ends with the Welcome unacknowledged and the next
  pass sorts it again. Otherwise the Bot forgets what it holds for the group, if anything, and acknowledges the
  Welcome. It keeps a call it is using, as below.

The Bot's helper can refuse a Welcome **for good**: no later try of the same Welcome could succeed. That is a refusal
with `E_CORE_INPUT`, `E_CORE_MLS` or `E_CORE_STATE`, or with `E_BINDING` unless the Bot's own registration of that
group is still open. The Bot then forgets the group and acknowledges the Welcome, in that order, and the pass goes on.
A `text` group's channel is then reported in `needs_re_add`. A call group needs no re-add, because the Bot joins a
call by external commit when music needs it. Three things are kept, and the Welcome is still acknowledged:

- the join of a later Welcome to the same group that the helper accepted from the same page;
- a call the Bot is using: it has a call session in use for that voice channel, and its row of the call group is
  active or joining. The Bot joined that call by its own commit, so the Welcome is redundant;
- a `text` group the Bot holds as active at the Welcome's epoch or a later one, while the instance still counts the
  Bot's leaf in it. The Bot has resynced past the Add that the Welcome belongs to. When the instance gives no verdict
  on the leaf, the pass ends and the Welcome is not acknowledged.

The Bot acknowledges an accepted Welcome only after it has read the community and the channel list again and the
channel still names the group (for a call: the Bot is still active in that voice channel's group, with no commit of its
own pending). A failure of that check, or any other failure to apply, forget or acknowledge a Welcome, ends the pass.
That Welcome is not acknowledged, so the instance serves it again.

Then the Bot sets `needs_re_add` anew, on every pass that knows the Bot channels: every Bot channel that names a `text`
group which the Bot does not hold as active and is not rejoining by a resync.

**3. Sync.** The Bot reads each group on from its cursor, and resyncs its own leaf where that is needed (above). What
a failure means depends on its cause:

| Failure of one group's sync or resync | Effect |
|---|---|
| A refusal the instance answered with a 4xx other than `429`, a refusal of the helper's, or the Bot's own verdict on what it read | The group's own. It is reported and the pass goes on to the next group |
| The instance failed: a `5xx`, no answer, an unknown outcome, or a `429` other than `E_RATE_LIMITED` | Ends the pass, except in a retry turn (below) |
| `429 E_RATE_LIMITED`, no gateway connection, a cancel or a stop, or a helper that is gone or did not answer in time | Always ends the pass |

Three refusals are not failures of the pass: a sync's `404 E_NOT_FOUND`, on which the Bot forgets a `text` group because
its leaf was removed; a call group's `403 E_FORBIDDEN`; and a final refusal of a resync, which forgets the group
(above). When the forget after a sync's `404` fails, the pass ends.

A pass that ran to its end counts as completed even when groups failed alone: such a group does not keep the
installation from becoming ready. A pass that ended early does. After a completed pass a joining Bot asks the instance
to mark it ready (`POST /v1/bot-runtime/installations/{installation}/ready`), and the instance decides (§ Installation
and enrollment API): for groups, its device must hold a leaf in the `text` group of every end-to-end Bot channel it can
view. While that is pending the answer is `409`, and the Bot asks again after a later pass.

**Groups in trouble.** A group is in trouble when the instance failed its last sync, or when its last resync try got
no verdict. A failure of the instance's that puts a group in trouble still ends its pass. From then on:

- The pass syncs every other group first and leaves the groups in trouble alone. Then each of them takes a turn, the
  one that has waited longest first. Its sync and its resync both run in that turn.
- When the instance fails a group in its turn and another group has synced on this pass, the failure is that group's
  own. The pass still completes, but no further group in trouble is tried on it. When no group has synced on the
  pass, the failure ends the pass. Either way a group whose sync hangs costs a pass one client timeout (30 seconds by
  default).
- Each failure in a row lengthens the group's back-off: 5 seconds, then twice the last one, up to one hour, where it
  stays. A failure during the back-off does not lengthen it. The back-off holds the resync only: the sync is tried on
  every pass that reaches the group's turn. Failed syncs and tries without a verdict count alike, but a try that had
  no gateway connection, or that a stop of the pass cut off, before or after its post, does not count. A sync answered `410 E_PRUNED`, or one whose events
  leave the group `NEEDS_RESYNC`, ends a back-off that only failed syncs built, so the first resync does not wait for
  it.
- The Bot asks for a pass when the back-off ends, and when the hour after a verdict ends. A group whose turn was not
  reached asks for a pass at once when its back-off is over, and otherwise for when it ends. So a group the instance
  serves again can stay unread for up to an hour when no other pass runs sooner.
- A sync that is served, a resync that gets a verdict, a Welcome that joins the group, a call sync's `404 E_NOT_FOUND`
  or `403 E_FORBIDDEN`, and forgetting the group each end the trouble. The Bot keeps the trouble and the back-off in
  memory only, so a restart clears them.

### Release posts

While a community has the releases channel on, its Bot posts dilla's release notes there. The instance decides what
is owed and records it in `release_posts`, one row per `(community, channel, tag, event)`: that key is the
exactly-once guarantee. `event` is `0` for a release published and `1` for the version this instance now runs;
`kind` is `0` for a server release (tag `v<version>`) and `1` for a desktop release (tag `desktop-gpui-v<version>`).

What is queued:

- **Turning the channel on, or moving it,** queues the newest server release and the newest desktop release the
  instance's verified releases feed lists (the first feed after the turn-on does, when none was fetched yet). It also
  writes the running version's row already posted, so the version that is running when it is turned on is never
  announced.
- **A verified feed** (polled every 30 minutes, only while a community has the channel on and the instance's Bot is
  enabled, and at once on a turn-on) queues, for each community whose channel is on and live, every entry published at
  or after the moment the channel was last turned on, and the newest of each kind. Older entries are not backfilled.
- **A start on a release version** queues the running post for tag `v<version>` in each such community, once: a second
  start on the same version queues nothing. A dev build (`0.0.0-dev`, or any prerelease naming `dev`) queues nothing.
- A community whose channel is off, was never on, or is deleted gets nothing queued; a channel deleted and recreated
  gets the newest posts again, because the key includes the channel. Turning it on into another channel retires the
  old channel's pending rows.

The hand-off is Bot feed kind 12 `release` (`02` § Bot runtime): every pending post the Bot should post now, live when
the community's pending posts change and in every snapshot, until the Bot confirms it. A published post goes out only
while the verified feed lists its tag; a running post waits while its release's published post is pending, so the Bot
can post it as a reply to that post, and carries an empty title and body when the feed does not list its tag (the Bot
posts the upgrade line alone). Nothing is posted while the Bot is uninstalled: the rows wait and go out after its next
identify. The Bot posts each idempotently, with an operation id derived from `(community, channel, tag, event)`, then
confirms it:

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/bot-runtime/communities/{community}/release-posts` | B (ready, path community), socket | `[channel_id(bstr16), tag(tstr, 1 to 64 bytes), event(uint 0\|1)]` or `[channel_id, tag, event, outcome(uint 0 posted\|1 given_up)]`; a missing outcome is `0` | `204`; posted stamps the pending row posted; given_up retires it without a stamp. Either way it is not sent again, and a running post held behind it goes out; a repeat, or a row that is not pending, is also `204`; `400` for another shape; `403` for a human session or another community's Bot |

The Bot confirms a post `given_up` when it can never send it: after 8 attempts the instance closed without accepting,
or when its receipt is unknown after a restore. The row keeps its key, so the post is never queued or handed over
again; that release is missing from the channel. A published post given up no longer holds its running post, which
then carries the notes itself. `dillad doctor`'s `release_posts` leg counts the given-up rows, as a warning.

## Webhooks

An incoming webhook lets anything that can send an HTTPS POST (a game server, a weather feed,
`curl`) post into one Bot channel through the Bot. An admin creates it on the socket and is shown its
address once: `https://<instance.domain>/hooks/<webhook_id>/<secret>`, where `webhook_id` is 32
lowercase hex characters and `secret` is 32 random bytes in unpadded base64url (43 characters). The
instance stores only `SHA-256(secret)` and never the secret; no read returns either. Rotating
replaces the hash in one statement, so the old address stops working at once.

The admin routes take the authority `PUT /v1/communities/{community}/bot` takes (a human member
holding `manage_community`), on the socket only. A webhook's channel must be a Bot channel of the
community when it is created (else `409 E_NOT_BOT_CHANNEL`); unmarking the channel later keeps the
webhook but makes every POST `409 E_NOT_BOT_CHANNEL` until the channel is marked again, and deleting
the channel deletes its webhooks. A community holds at most 50. `name` is 1 to 80 characters under
the text rule of `09` § Accounts and devices; `avatar_blob` is null or an opaque 32-byte blob id that the
instance never dereferences; `allow_everyone` is uint 0 or 1.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/communities/{community}/bot/webhooks` | E (manage_community), socket | `[channel_id, name, avatar_blob\|null, allow_everyone]` | `201 [webhook_id, url]`, the only time the URL is shown; `409 E_NOT_BOT_CHANNEL`; `409 E_INVALID_REQUEST` past 50 webhooks |
| `GET /v1/communities/{community}/bot/webhooks` | E (manage_community), socket | — | `[[webhook_id, channel_id, name, avatar_blob\|null, allow_everyone, created_at, rotated_at\|null]…]`, oldest first; never the secret or its hash |
| `POST /v1/communities/{community}/bot/webhooks/{webhook}/rotate` | E (manage_community), socket | — | `200 [url]` with a new secret; `404` for a webhook the community does not hold |
| `PATCH /v1/communities/{community}/bot/webhooks/{webhook}` | E (manage_community), socket | `[name, avatar_blob\|null, allow_everyone]` | `204`; `404` |
| `DELETE /v1/communities/{community}/bot/webhooks/{webhook}` | E (manage_community), socket | — | `204`; `404` |
| `POST /hooks/{webhook_id}/{secret}` | none (the secret), HTTP only | JSON, below | `204` once the Bot posted it; refusals below |
| `GET /v1/communities/{community}/bot/webhook-avatars/{avatar_id}` | E (community member), HTTP only | — | `200 image/png`, the cached avatar; `404` otherwise |

**The POST.** `Content-Type: application/json`, a body of at most 8192 bytes (more is `413` before
anything is parsed), valid UTF-8, one JSON object. The fields are Discord's: `text` (string, 1 to 4000
bytes of UTF-8; Discord's `content` is read when `text` is absent), `username` (string, at most 80
bytes) and `avatar_url` (string, an absolute `https://` URL with a host and no credentials, at most
2048 bytes, port 443 only; empty or null means none). Any other field is ignored, so an integration that also sends
`embeds` or `tts` still works; a known field of another JSON type is `400`, and so is a control
character (Unicode Cc) in `text` other than tab, line feed and carriage return. Control characters
(Unicode Cc), format characters (Cf: bidi overrides, zero-width joiners) and U+2028/U+2029 are
stripped from `username` and its white space is collapsed; an empty result shows the webhook's
`name`. The text is posted as plain text with links; the Bot labels it "via webhook <name>" and
neutralises `@everyone` unless `allow_everyone` is 1.

**Metering.** Client addresses are keyed by IPv4 address or IPv6 /64, networks by IPv4 /24 or IPv6
/48, and `X-Forwarded-For` is read only from a trusted proxy.

- Every POST spends one token of its address's `webhook_address_all` bucket (10 per second, burst 50)
  and of its network's `webhook_prefix_all` bucket (50 per second, burst 250), before any work. They
  bound the work any one address or network causes, valid secrets included; the network ceiling is far
  above what valid senders on one network send, so junk must be very heavy to throttle them.
- Every POST then reserves one token of its address's `webhook_address` failure bucket (2 per second,
  burst 20); an address with none left is refused before any work. The token is given back once the
  secret matched, so a valid sender spends nothing of it, and requests in flight at once (slow bodies)
  each hold their own token, so they cannot all pass on the last one.
- A POST that fails before or at the secret check (an unknown or malformed id, a wrong secret, a body
  over the cap) keeps its address token and also spends one token of its network's `webhook_prefix`
  failure bucket (20 per second, burst 100); a network whose failure bucket is empty has its failures
  answered `429` instead of `401`. A bad id and a bad secret spend the same buckets after the same work,
  so they still look alike.
- A POST whose secret matched never keeps a failure token, so junk from a network cannot throttle a
  valid sender on it. It spends one token of the webhook's own `webhook` bucket (30 a minute, burst
  5: the sixth POST at once waits 2 s).

Every refusal is `429` with `Retry-After` in whole seconds. The instance serves `/hooks/` on its
public listener only, never on the Bot's local socket, where every peer would share one address.

**Authentication.** A secret has one spelling: strict unpadded base64url (the unused low bits of the
last character are 0), and a path that carried any percent escape is refused. A malformed id, an
unknown id, a malformed or otherwise-spelled secret and a wrong secret are one answer: `401 {"code":"E_UNAUTHENTICATED","message":"unknown webhook or wrong secret"}`. Each does the
same work, one store lookup, one SHA-256 of the presented secret and one constant-time compare (with
a per-process random hash when there is no stored one), so none is told apart by timing either.

**Delivery.** After the checks the instance confirms the channel is still a Bot channel and the
community's Bot installation is ready, then sends gateway op 66 `bot_webhook` `[delivery_id,
webhook_id, community_id, channel_id, display_name, avatar_id|null, text, allow_everyone]` to the
Bot runtime's live connection (`02` § Bot runtime) and waits at most 2 s for its op 67
`bot_webhook_ack`. `display_name` is the cleaned `username`, else the webhook's `name`. A Bot that is
offline, parked, resuming or streaming its snapshot, an installation that is not ready, an ack
timeout, an ack whose status is not 0, and a Bot device that already has 32 deliveries waiting are all
`503 E_BOT_OFFLINE` with `Retry-After: 5`. Unlike a sealed command, a webhook delivery is never carried across
a Bot reconnect: a Bot inside its resume window, or reconnecting after a drop, is offline for it, while a command
relayed then is answered `202` and carried to the Bot's next connection. Delivery
is at least once from the sender's side: a POST answered `503` after the Bot posted (its ack was lost)
and retried by the sender posts twice; a `503` before the frame was sent posts nothing.

**Avatars.** No client and no Bot ever sees or loads the sender's `avatar_url`: a viewer's address
would reach whoever runs the webhook. The instance fetches it instead, and only for a POST that
authenticated. The fetch is hardened against server-side request forgery:

- the URL is https, port 443, with no credentials, at most 2048 bytes;
- the instance resolves the host itself and refuses it unless every answer may be fetched, and dials
  the vetted address directly, so a DNS rebind cannot swap it. An IPv4 address (or the IPv4 of an
  IPv4-mapped one) must be public unicast: not loopback, private, link-local, CGNAT `100.64.0.0/10`,
  multicast, unspecified, or a documentation, benchmarking or reserved range. An IPv6 address must be
  global unicast `2000::/3`, outside the IETF protocol assignments `2001::/23` (which hold Teredo) and
  the documentation ranges; everything outside `2000::/3` is refused, including `::ffff:0:0/96` and
  the local-use NAT64 `64:ff9b:1::/48`, except 6to4 `2002::/16` and the NAT64 well-known `64:ff9b::/96`,
  whose embedded IPv4 is vetted instead. The instance's own addresses are refused too: its interfaces,
  `instance.public_ip`, and what `instance.domain` resolves to. The domain is resolved in the background
  at start-up and every 10 minutes (5 s per lookup), never while fetching; until its first lookup
  succeeds no avatar is fetched (posts go on without one), and a later failed lookup keeps the last good
  answer. Behind a
  reverse proxy, set `public_ip` to the proxy's public address as well, so the check holds even when the
  domain resolves elsewhere;
- at most 2 redirects, each checked and vetted again; no proxy; TLS verified; no cookies, credentials
  or instance identifiers; `User-Agent: dilla-webhook-avatar`; 3 s in all;
- at most 512 KiB of body; the type is sniffed from the bytes (PNG, JPEG or GIF; the header is
  ignored, and WebP is refused until a decoder is vetted); at most 512×512, checked before decoding;
  decoded and re-encoded as PNG, so the instance never serves the sender's bytes.

The result is cached in memory, content-addressed by the SHA-256 of the PNG (the `avatar_id`), scoped
to the webhook's community, for 24 h, at most 4 MiB per community, 128 MiB and 16384 images in all,
each image charged 512 bytes on top of its PNG; the oldest go first, and expired entries are swept as
the cache is used. A failed fetch is remembered for 10 minutes. The remembered URLs, successes and
failures kept apart so each expires on time, are at most 16384 and 8 MiB (each URL charged its length
plus 256 bytes), failures dropped first. Fetches are metered per webhook (one
per 30 s after a burst of 2), per community (one per 5 s after a burst of 5) and for the instance (2 a
second, burst 10), narrowest first: a fetch one bucket refuses spends nothing of the others. A POST waits at most 750 ms for a new fetch; past
that it is delivered without an avatar and the fetch, which goes on, serves the webhook's next post.
A restart forgets the cache. Members read the image with `GET
/v1/communities/{community}/bot/webhook-avatars/{avatar_id}` (an enrolled session of a member of
`community`; HTTP, like GIF media): `200 image/png` with `X-Content-Type-Options: nosniff`,
`Content-Security-Policy: default-src 'none'` and `Cache-Control: private, max-age=86400, immutable`;
`404` for a non-member, another community's avatar, or one no longer cached.

**What is kept.** Nothing of the body: the text, username and avatar URL are in no row, no log line
and no gateway ring (op 66 is never ringed). The secret is in the path, and the request log records
the route pattern (`POST /hooks/{webhook_id}/{secret}`), never the URL. An operator's reverse proxy
logs full URLs by default and must redact `/hooks/*` in its access log, or the secrets land there.

| Status | Code | When |
|---|---|---|
| 204 | — | the Bot posted it |
| 400 | `E_INVALID_REQUEST` | not `application/json`, not UTF-8, not one JSON object, a field of the wrong type, no `text`, a control character in `text`, a `username` over 80 bytes, a bad `avatar_url` |
| 401 | `E_UNAUTHENTICATED` | an unknown or malformed webhook id, a wrong, malformed or otherwise-spelled secret, or a percent-escaped path |
| 409 | `E_NOT_BOT_CHANNEL` | the webhook's channel is not a Bot channel now |
| 413 | `E_TOO_LARGE` | a body over 8192 bytes, or `text` over 4000 bytes |
| 429 | `E_RATE_LIMITED` | the address, network or webhook bucket is empty; `Retry-After` |
| 503 | `E_BOT_OFFLINE` | the Bot did not take it; `Retry-After: 5` |

### Webhook posts

The Bot posts a webhook (op 66) as an ordinary plain-text message in the webhook's Bot channel, through its normal send
path, and answers op 67 `[delivery_id, 0]` on the same connection only once the message is accepted (any other status,
or none within 2 s, is the sender's `503`). It posts nothing, and acks nonzero, when the channel is no longer a Bot
channel. The text is never parsed as a command. Mentions:

- a user or role token (`<@` + 32 hex digits + `>`) gets a zero-width space after the `@`: a webhook pings no user and
  no role;
- without `allow_everyone`, every `@everyone` and `@here`, bare or as a token, in any case, gets one too;
- with `allow_everyone`, a bare `@everyone` or `@here` at a mention boundary (the start, or after white space or one of
  `( [ { " '`, and ending where a name cannot continue) becomes the token `<@everyone>` or `<@here>`, so an integration
  that writes the bare form, as Discord's do, pings.

A `[dilla-` in the text becomes `(dilla-`, as in every free text the Bot posts (welcome messages, announcements, role
panels, poll questions and answers), so it cannot forge a player card, a poll or a label. The body ends in a label line
the client draws "via webhook <name>" from:

```
<text>
[dilla-webhook:v1:<webhook_id>:<display_name>]
[dilla-webhook:v1:<webhook_id>:<display_name>:<avatar_id>]   (when the webhook has an avatar)
```

`webhook_id` is 32 hex digits and `avatar_id` 64 hex digits, the id of dillad's proxied avatar
(`GET /v1/communities/{community}/bot/webhook-avatars/{avatar_id}`), never a URL. `display_name` is percent-escaped for
`%`, `:`, `[`, `]` and control characters (`%3A` is a colon). A text too long to fit the 4000-byte body with its label is
cut at a character boundary and ends in an ellipsis.

The ack goes only on the socket the delivery arrived on. When that socket was resumed or replaced while the message was
being posted, the Bot sends no ack: dillad has already answered the sender `503`, the sender retries with a new
`delivery_id`, and the message is posted twice. Delivery is at least once on reconnect.

Bot posts into a channel group (kind 0) are also checked by dillad: `POST /v1/groups/{group}/bot/messages` into a text
channel that is not a Bot channel of the Bot's community is `409 E_NOT_BOT_CHANNEL`.

## Bot connection and feed

The Bot is a child process of dillad (`[bot]` in `dilla.toml`), started and restarted with back-off by a
small keeper process that holds only the right to start and stop it; the serving dillad holds no such
capability. It runs as its own user, `dillabot`, in a sandbox, with no capability of its own. dillad and the
Bot talk over a Unix socket and nothing else, so there is no URL to set and no network path.

- **The socket.** dillad listens on `<bot.socket_dir>/gateway.sock` (default `/run/dillad/bot/gateway.sock`;
  the directory 0750 and the socket 0660). It accepts only the process its keeper started, by `SO_PEERCRED`.
  The first `identify` of each start carries a one-time launch token dillad passed on descriptor 3. The
  socket serves the gateway upgrade and a short list of HTTP routes (`02` § Connecting); every other call
  the Bot makes is a request frame (`09` § Socket requests).
- **Frames.** The Bot's connection receives op 64 `bot_command` (a member's sealed request, with the
  authenticated `user_id` and `device_id`), op 65 `bot_event` (the feed below) and op 66 `bot_webhook`, and
  sends op 67 `bot_webhook_ack` (`02` § Bot runtime). It answers through `POST
  /v1/bot-runtime/replies` and raises hints through `POST /v1/bot-runtime/state-hints`.
- **The feed.** Op 65 carries the changes the Bot needs and nothing else, all about its own community:
  device lists (kind 1), members (2), roles (3), channel groups (4), Bot channels (5), the owner (8),
  channel overwrites of Bot and voice channels (9) and member timeouts (10), with a bracketed snapshot
  (kinds 6 and 7) on every identify. The Bot authorises every command from this state; it makes no request
  per command. Kinds, payloads and the snapshot's order are in `02` § Bot runtime.
- **Trust.** The Bot pins a user's account key the first time dillad pushes that user's device list (trust on
  first push). A later push under another account key replaces nothing: it is held as a pending key change
  and that user's commands are refused until it is resolved. A pushed head that does not chain from the
  Bot's cache marks the user behind only when the user's own key signed it. Membership of Bot channels and
  calls is checked from the same pushed lists, for the users whose list changed, never per pass or on a
  timer.
- **Resume.** The connection has sequence numbers and a resume window of 120 seconds: a reconnect replays what
  the Bot has not acknowledged. A Bot restart is ready for commands within 5 seconds. A webhook delivery
  is not carried across a reconnect (§ Webhooks).
- **HTTP.** The Bot uses HTTP only before its connection exists (the enrollment routes of § Installation and
  enrollment API) and for one-off actions; nothing is periodic.
- **Enabled per instance and per community.** `[bot] enabled` in `dilla.toml` turns the Bot process on;
  an admin turns it on for a community on the Bot page. `dillad doctor` has a Bot leg that checks the Bot's files, user and
  state directory (`docs/deploy/README.md`); the installers check that the running Bot holds no capability.

## Health

The Bot reports its health every 15 s, `PUT /v1/bot-runtime/health`, socket only, from the community's ready Bot
(metered in the `bot_runtime` bucket): `[probe_ok, probe_at, queue_depth, oldest_wait_ms, music_start_p95_ms,
failing_since|null]`, all uints (`probe_ok` is 0 or 1; times are Unix seconds). `204`. Two more elements may follow:
`failed_commands`, the commands that failed since the last report, sent when it is not 0; and `stored_text_kept`, 1
when text that an older Bot stored could not all be cleared (§ What the Bot keeps of its channels), sent only then and
always after `failed_commands`.

- **The probe.** Every 60 s the Bot sends itself a sealed `OpProbe` (90) along the whole command path and counts it
  answered only when the answer `[200, "", 1]` comes back within 5 s. Its helper seals the probe to the community's
  current command key as the Bot's own device (helper op 25 `probe_seal [community_id, request_id, now]` →
  `[sealed, handle]`; it never mints or rotates a key, and with none it refuses) and keeps the reply secret behind
  `handle`. The Bot POSTs it to `POST /v1/communities/{community}/bot/commands` like a member's device (the ready
  Bot's own community only); dillad attaches the Bot's own session and relays it back as op 64; the Bot's intake opens
  it in the helper against the Bot's own device list as the feed pushed it, behind the feed barrier, with the Held
  check and the readiness gate, and answers through `POST /v1/bot-runtime/replies`; dillad delivers op 62 to the
  Bot's own connection, and the helper opens it (op 26 `probe_open [handle, seq, sealed, forget]` → `[body]`). A
  helper that errors or hangs, a stuck feed, a wedged delivery loop, a full queue, idle workers, and a broken relay or
  reply route each fail it. A reply that never comes is a failure. `probe_ok` and `probe_at` are the last probe's;
  `failing_since` is when the failures began by the Bot's clock (null while the last probe passed); dillad ignores it.
- **The load.** `queue_depth` is the commands relayed to the Bot and not yet answered (a command a worker holds, in a
  hanging helper call or a blocked handler, still counts), `oldest_wait_ms` how long the oldest has waited,
  `music_start_p95_ms` the 95th percentile of the first-frame time over the last 20 track starts (0 without any).
- **dillad's judgement**, in memory and from its own clock, per community. The Bot is **degraded** (catalog status
  state 1, `since` the time the judgement began) when the probe failed twice in a row (two reports with distinct
  `probe_at`, both not ok), when `oldest_wait_ms` is over 10000, or when `queue_depth` rose from each report to the
  next over the last 60 s (the reports compared start at least 60 s ago). It is **offline** (state 2, `since` the last
  report) when no report came for 150 s; a Bot that never reported is offline 150 s after dillad started. Otherwise it
  is ready. A new report ends degraded or offline at once.
- **Failing since.** When its judgement first becomes degraded, dillad stamps the time with its own clock. While the
  Bot stays degraded the catalog status's `since` is that time, and dillad keeps it in a `0600` file, `bot-health` in
  its data directory (one `<community hex> <unix seconds>` line per degraded community), written whole on each change.
  A restarted dillad reads it back: a Bot judged degraded again keeps its time, and only a passing probe drops it.
- **Old text.** `stored_text_kept` changes no judgement, since the Bot's commands work. dillad keeps the community in the
  same file, as a line `<community hex> stored_text_kept`, until a report without it.
- `dillad doctor` prints `commands failing since <time> (community <id>)` from that file, and names the communities
  whose Bot has old text left. Both are warnings, not failures. `dillabot doctor` prints `commands failing since <time>`
  from the last report the running Bot left in its state directory.

## Operations

The operations a Bot offers keep the numbers and argument shapes below. They no longer travel in a
type-0 envelope body (`dilla.bot/1:` and base64url CBOR) through an interaction group: a member's device
names the operation in a sealed request (§ Sealed request), and an app surface adds 100 to the number (§ App
surfaces on sealed commands). The Bot normalises an opened request into the internal CBOR array `[1,
request_id, community_id, channel_id|null, operation, revision|null, expires|null, args]` before its handler
runs. `request_id` is also the stable mutation operation id. The expected community comes from the key the
request was sealed to, never from the payload. The actor comes only from the signed device identity the
Bot verified; there is no actor field.

Operation, arguments, channel requirement, mutation:
- 0 overview.get: [], no channel, read
- 1 settings.get: [section 0..5], no channel, read
- 2 settings.put: [section 0..5, document bstr(1..2400)], no channel, mutation
- 10 music.state: [], channel required, read
- 11 music.search: [query tstr(1..200 UTF8 bytes)], channel required, read
- 12 music.enqueue: [input tstr(1..2048 UTF8 bytes)], channel required, mutation
- 13 music.pause: [], channel required, mutation
- 14 music.resume: [], channel required, mutation
- 15 music.skip: [] or [expected_current_item:tstr], channel required, mutation
- 16 music.stop: [], channel required, mutation
- 17 music.seek: [position_ms uint], channel required, mutation
- 18 music.volume: [percent uint 0..100], channel required, mutation
- 19 music.shuffle: [], channel required, mutation
- 20 music.repeat: [mode uint 0..2], channel required, mutation
- 21 music.remove: [queue_item_id], channel required, mutation
- 22 music.move: [queue_item_id, before_item_id|null], channel required, mutation
- 23 music.clear: [], channel required, mutation
- 24 music.providers.status: [], no channel, read; returns a fresh bounded provider snapshot
- 25 music.announce: [text_channel_id], channel required (the voice channel), mutation, revision must be 0
- 30 welcome.preview: [template tstr(1..2000 UTF8 bytes)], no channel, read; requires current `manage_community` and returns data `[1, rendered_text]` using the sample references `member`, `server`, and `channel` without posting
- 31 roles.panel.publish: [destination_channel_id, mappings_bstr], no interaction channel, mutation; requires current `manage_roles`, ready Roles-capable Bot, and a readable destination; sends a normal Bot-authored encrypted text message through the send coordinator and returns `[destination_channel_id, accepted_message_seq]` only after its accepted send receipt
- 40 roles.list: [cursor uint], no channel, read (selections use human HTTP)
- 50 announcements.list: [cursor uint], no channel, read; response revision is the scheduler document revision from the same encrypted-state read as the page
- 51 announcements.put: [schedule_id|null, document bstr(1..2200)], no channel, mutation; request revision is the expected scheduler document revision, while the document carries its own per-schedule revision
- 52 announcements.delete: [schedule_id, expected_schedule_revision], no channel, mutation; request revision is the expected scheduler document revision and the argument's positive revision must match the stored schedule
- 60 moderation.cases: [cursor bstr(1..256)|null], no channel, read; null requests the first page
- 61 moderation.evidence: `[action_request_id, reason tstr(1..1024 UTF8 bytes), excerpt tstr(0..512 UTF8 bytes)]`, for a removal of a message, a removal of files and a manual warning (the last two with an empty excerpt); no channel, mutation. The excerpt is what an older app sends of the removed message: the Bot bounds it, stores none of it, and a retry that differs only in it is the same request. An app sends it empty. The tuple names no action: the one accepted human receipt of this member's device with that request ID, a message removal's, a file removal's or a warning's, says which it is, and without exactly one the write is refused.
- 62, 63: retired (AutoModeration, § Retired v1 surfaces)
- 64 moderation.evidence.list: [cursor bstr(1..256)|null], no channel, read; null requests the first page
- 66 moderation.manual: [cursor bstr(1..256)|null], no channel, read; null requests the first page
- 3: retired (the capabilities report, § Retired v1 surfaces)
- 70 poll.create: [payload bstr(1..2200)], no channel, mutation with revision 0. Payload is canonical CBOR `[1, channel_id, thread_id|null, question, answers, multi, duration_seconds]`; channel_id is required bstr16, question is 1..300 Unicode scalar values, answers are 2..10 unique nonblank strings of 1..100 Unicode scalar values, multi is 0 or 1, and duration is one of 3600, 14400, 28800, 86400, 259200, 604800 seconds. The encoded payload is capped at 1800 bytes so a result fits the response cap.
- 71 poll.get: [poll_id], no channel, read
- 72 poll.list: [channel_id, thread_id|null, cursor bstr(1..256)|null], no channel, read
- 73 poll.vote: [poll_id, selected bstr], no channel, mutation. selected is canonical CBOR array of up to 10 unique option indexes 0..9; empty withdraws. The handler checks indexes against actual choices and enforces single choice.
- 74 poll.close: [poll_id], no channel, mutation
- 75 poll.voters: [poll_id, option 0..9, cursor bstr(1..256)|null], no channel, read
- 80 reminder.create: [payload bstr(1..2200)], no channel, mutation with revision 0. Payload is canonical CBOR `[1, when_kind, when, text, timezone, source_channel_id|null, source_thread_id|null]`; kind 0 is relative seconds 60..31536000, kind 1 is Unix seconds 1..253402300799; text is 1..1500 UTF8 bytes, timezone 1..100 UTF8 bytes, and a thread requires its source channel. Encoded payload is capped at 2200 bytes.
- 81 reminder.list: [cursor bstr(1..256)|null], no channel, read
- 82 reminder.cancel: [reminder_id], no channel, mutation
- 83 reminder.dismiss: [reminder_id], no channel, mutation
- 84: retired as a request; the due reminders are the sealed read 93

Before requesting operation 24, clients negotiate through operation 0. Its legacy
response is `[1, actor_id, effective_permission_bits, owner, administrator]`.
Runtimes that register the provider-status handler return
`[2, actor_id, effective_permission_bits, owner, administrator, [24]]` instead.
Both responses are bounded to 128 bytes; actor IDs are nonzero bstr16, permissions
are uint64, flags are uint0..1, and the capability list contains at most 32 unique
uint8 operation codes. A legacy, malformed, or unavailable response does not
authorize sending operation 24. Older runtimes therefore remain usable without
receiving an unknown operation that could block their interaction delivery.

Operation 24 returns `[version=1, installation_id, observed_at, reserved_3,
reserved_4, reserved_5, reserved_6,
youtube_playback, youtube_playback_reason]`. `installation_id` is bstr16 and
`observed_at` is a Unix timestamp in seconds. Slots 3 through 6 are reserved:
new runtimes emit zero, and clients ignore unsigned integer values retained in
older encrypted receipts. Setup values are `0 unknown`, `1 configured`, and
`2 missing_requirements`. Reason values are `0 none`, `8 dependencies_missing`,
`9 unsupported_bot`, and `10 unavailable`; values 1 through 7 are reserved.
The remaining fields keep their existing indexes and enum values. The response
contains no paths, provider errors, or credentials. The handler checks the actor's current
`manage_community` authority and recomputes the response on an exact replay.

The native client keeps unconsumed responses in its encrypted journal, with a
separate 4096-entry encrypted archive for consumed receipts. A selected ACK copies
the exact response and its source provenance into that archive and consumes the
journal row in one storage transaction. If that transaction fails, the journal row
stays pending. The archive evicts only its oldest consumed receipts when full; it
never evicts pending journal data. A read names the exact request IDs and operation
codes it expects; generic pagination never includes archived history. Exact-request
recovery rechecks the current owner/device, community membership, active Bot
installation and identity, original source message, and current cryptographic trust
before returning archived bytes. Revoked or replaced contexts receive no old result.

Pending journal reads return an opaque, read-bound ACK lease for the selected
delivery IDs. The client acknowledges only after processing the exact response,
and the lease cannot be used as a delivery cursor or to acknowledge an unselected
prefix. Leases expire when their read context is forgotten. A stale or mismatched
lease is rejected. Reads keep their normal live authorization checks; a cached
response is not new evidence of current permissions or provider state.

Operation 61 uses revision `0` and the standard mutation expiry (at most 30 seconds). For a removal it resolves `action_request_id` against an accepted, signed human receipt, a message removal's or (with an empty excerpt) that of a removal of files, checks its community and authenticated actor/device, and stores the reason, and no message text, in the Bot's encrypted state. For a warning (an empty excerpt) it resolves the request against the persisted human warning receipt and checks its community, target user, and authenticated actor/device before saving a manual warning case. A missing or conflicting receipt refuses the write. A message removal uses the immutable action request ID as the evidence key. A removal of files and a warning use the instance's action id: their request ID may be one that somebody's message removal has too, and must not take the place of that one's reason. A released Bot kept a warning under its request ID; such a case stays where it is, is listed as before, and is not stored again when its reason is sent again. In all three the revision is checked by this handler rather than against a shared settings revision. Evidence is encrypted in Bot state and retained for 90 days. The intake's `E_FORBIDDEN` (a sender who is timed out) says nothing about the evidence and passes: a client keeps a warning's reason and sends it again later. Only `E_INVALID` is final.

Operation 64 returns `[version=1, rows, cursor|null]`, where each row is
`[evidence_id, action, reason, excerpt, accepted_at_unix]`; `excerpt` is always
empty, also for a case stored with one, which the helper clears at its next open
(§ What the Bot keeps of its channels).
`action` is `remove` or `warn`. A removal of files is
answered here as `remove`, until a wire version that every app has to have: a client of
an earlier version refuses the whole page for a word it does not know. A client reads
`remove_file` here as well. The Bot also stores the case as `remove`, which every
released Bot reads: a removal of files is the one removal whose evidence key is its own
action id.
The server checks
the requesting actor's current `view_audit_log` permission before every page,
scans no more than 100 encrypted state entries per page, and returns at most
one manual case so the deterministic CBOR response remains below 2400 bytes.
The opaque cursor is bound to the installation and community. Expired and
tombstoned entries are skipped while advancing the cursor; a page with no
visible rows can still carry a continuation cursor.

Operation 66 returns `[version=1, rows, cursor|null]` with the manual cases, the checks,
the bounds and the cursor of operation 64, and each row is `[evidence_id, action, reason,
accepted_at_unix, moderator(bstr16), group_id(bstr16)|null, target_seq(uint)|null]`.
`action` is `remove`, `remove_file` or `warn`. The group and the message's `seq` are there
for both removals and null for a warning. The Bot knows a channel here only by its group, so a
client names the channel whose `text_group_id` that is (`09`), and says that it cannot
name it when it knows none: the channel is gone, or its reader may not view it. A client
shows a row whose `action` it does not know without naming the action, and ignores
elements after the seventh.

For no-channel operations channel MUST be null. For reads revision/expires MUST
be null. For mutations both MUST be uint; expiry must satisfy now < expires <=
now+30 (seconds), rejecting overflow. Feature handlers compare stale revisions
against current state at their write boundary; announcement Put/Delete compare
the scheduler document revision in the same encrypted transaction that stores
the outcome receipt. The receipt binds the request ID to the complete canonical
request and replays the same outcome for exact retries within its live expiry.
Do not enforce deadline during a structural encode/decode:
provide explicit validate_context(expected_community, now) that checks it. Decode
must still enforce presence/types and args. Context mismatch/expiry refuse.
Document bstr payloads must themselves be deterministic CBOR arrays (not arbitrary
bytes); sections' actual fields are validated by feature dispatcher. They never
contain generic SQL or executable code. Reject empty/whitespace-only query/input;
control characters U+0000..001F and U+007F disallowed in those two inputs only.

Role-panel operation 31 requires revision zero (reserved; no client policy state is
being changed). Its `mappings_bstr` is deterministic CBOR `[[emoji, role_id, role_name]...]`;
it contains 1..100 rows, each with a UTF-8 emoji (1..32 bytes), nonzero 16-byte
role ID, and plain role name (1..100 UTF-8 bytes, no controls). Emoji and role IDs
must be unique. The Bot renders these values into an ordinary encrypted channel
message and sends it via MLS; it does not forge or upload a message. A human client
may register the returned exact channel/sequence through the HTTP role-panel route.
That route rechecks the current manager session, ready Bot and Roles capability,
Bot user/device authorship of the live message, and current approved-role policy.
The registration call occurs only after the Bot's accepted send receipt is read.

`settings.get` and `settings.put` section 5 address welcome configuration. The
get response data is the encrypted configuration document
`[1, channel_id, template, server_name]`, or the empty array when no configuration
exists; its response revision is the native state revision read with that value.
Both operations require current `manage_community`. The put document has the same four fields.
The request revision is compared with welcome state area 8 and the state change
uses that revision as its atomic expected revision. Success returns the new state
revision and empty-array data; a stale write returns status 4 with the current
revision. The template is validated by the same welcome renderer used by preview.

Response CBOR (same body-prefix and encoded byte limit):
`[1, request_id, community_id, status uint0..9, revision|null, data bstr(0..2400)]`.
For `announcements.list`, data is `[1, offset, total, rows]` and response
revision is the scheduler document revision. A successful or conflicting
announcement mutation returns the resulting document revision; a stale request
returns status 4. Production registers list, Put, and Delete. The bot checks
the authenticated actor's current `manage_community` authority before each
mutation; that permission decision is the action's acceptance boundary.
For `moderation.cases`, data is `[1, rows, next_cursor|null]`; each row is
`[source_community, group_id, channel_id, actor_id, message_id, source_revision,
reason, action, excerpt, received_at_unix]`; `excerpt` is always empty, as in
operation 64. The cursor is opaque deterministic
CBOR bound to the installation community. Clients MUST pass it unchanged to the
next request and MUST stop when it is null. Each page rechecks current
`view_audit_log` permission before scanning encrypted case state. A human client may receive a
delayed encrypted page after that check; before rendering its reason, the UI/server MUST
recheck the current human moderator's `view_audit_log` authority through the authoritative human
API. MLS sender authentication and request correlation do not establish the receiving human's
current permission.

### Retired v1 surfaces

Bot v2 removed the v1 Bot machinery the sealed commands replaced. A server, a Bot
and a client of this version neither offer nor accept any of it:

- the private per-member interaction groups (MLS group kind 3), their admission, signed
  context, synchronization, heal and registration paths; a kind-3 binding is refused and
  stored kind-3 groups are deleted (dillad migration 00058, the client core at open, the
  Bot helper's one-time cleanup);
- AutoModeration (operations 62 and 63, its grant routes and its stored configuration and
  state) and the Bot's automatic moderation action route;
- the capabilities report (operation 3) and the v1 due-reminders request (operation 84).

The moderation log reads its pages, operations 60, 64 and 66, as sealed app operations 160,
164 and 166 (§ App surfaces on sealed commands), for members with `view_audit_log`; batch 4 adds
its voice page, operation 65 as app operation 165.

Nonempty data is strict deterministic CBOR array. Empty data allowed. status:
0 ok,1 invalid,2 forbidden,3 expired,4 conflict,5 unavailable,6 busy,7 not_found,
8 upgrade_required,9 internal. Validate expected community on response separately;
request correlation is caller's job. Pagination is by encoded body size.

For `music.search`, successful data is `[1, tracks]`, with at most five YouTube
track tuples. Each tuple is `[queue_item_id, provider, canonical_track_id, title,
artist, album, duration_ms, requester_id]`, matching the track tuple in
`music.state`; search tuples use the resolver's stable `yt:<video-id>` ID and an
empty requester ID. A flat search suggestion may report duration 0 when unknown;
enqueue resolves complete metadata and still requires a valid duration.
YouTube `canonical_track_id` is the raw 11-character video
ID stored in the queue; the playback adapter converts it to the validated watch
URL used by the provider. The entire data array is at most 2400 encoded bytes; if the
provider results do not fit, the server returns the largest prefix that fits.
`music.enqueue` accepts one search term, video URL, or playlist URL. It resolves
at most 500 YouTube tracks and commits all descriptors in one revision-checked
queue operation, or commits none. Queue item IDs are freshly generated per
enqueue and requester IDs come from the authenticated actor. An import that
would exceed the 500-item queue limit fails without a partial import. The
YouTube resolver accepts only its bounded search/video/playlist grammar and
runs extraction in its public-YouTube-only network sandbox; arbitrary extractor
syntax and other hosts are rejected.

`music.state` data is `[1, revision, current_track|null, queue, position_ms,
paused, volume, shuffle, repeat, can_control, position_at_ms, now_ms]`. The last
two slots: the Bot's Unix milliseconds at which `position_ms` was the playhead
(0 unknown) and the Bot's Unix milliseconds when it answered. While a track
plays, a client shows `position_ms + (now_ms - position_at_ms)` plus its own
time since receipt, clamped to the track; it never compares its clock with the
Bot's. The Bot settles the reached playhead at every mutation and restarts it at
0 when a provider starts a track (providers start from the beginning; `seek` is
validated and acknowledged but moves nothing until a provider applies seeks).
Readers accept arrays of at least 10 slots (and track tuples of at least 8),
read the stamp only when slots 10 and 11 are present, and ignore later slots.
Reading the state requires the actor's current View channel permission on the
voice channel, resolved with its overrides.

Before starting playback, clients may use the existing `music.announce` request to
register the command's text channel. While the queue is idle or paused, the Bot
loads the queue and checks its live revision, DJ authority, and the named text
channel's view, send and history permissions and MLS binding. Any authorized DJ
may register a destination for a paused track, including another member's track;
registration does not spend or require a started-announcement limiter slot. It acknowledges registration with CBOR `[]` (`0x80`)
without posting a started card. There is no new request field. A refused
registration does not block Resume or change an existing destination. Active
playback retains the normal requester, announcement-window and rate checks;
registration changes only after an accepted announcement send.

A track whose own playback broke is removed from the queue durably, at start or
while it plays, and the next item is tried, ignoring repeat for failed items. Its
own playback broke when: the provider refuses that item (HTTP 403 and the
item-specific video classes); the Bot's native helper closes under it; its media
epoch still lacks the Bot's own leaf after the one rejoin-and-retry; its call
group cannot be followed (failed catch-up checks); or its encoder or publication
fails. A track is kept, paused, without removal when there is nobody to play to
(the room was left and only a member's play joins it again), when the provider as
a whole is unavailable (sandbox unavailable, HTTP 429, bot check, provider
network, and soft refusals such as "This content isn't available, try again
later"), or when the connection merely ended or expired (server-ended call, idle
leave, transport death or a room that could not connect, connection lifetime
expiry). A track is also kept, paused, when the Bot was not admitted to publish
at that moment (the installation not ready with music, including a slow
installation read; the Bot without connect and speak in the channel; a user in
the call held by membership trust, or that trust not available yet) and when a
dillad request failed for a passing reason at a start stage (a retry-safe
deferral, or a 5xx, 409 or 429 answer). A failed call-group check during
playback is kept only when the Bot was not admitted; any other cause under it,
including a deferred or 5xx, 409 or 429 dillad answer, removes the track. A
native helper failure (the helper closed, or an op whose outcome is unknown)
anywhere in the error wins over every keep reason: the track is removed. When the removal cannot be saved because the native helper that
stores the queue failed, the Bot keeps the failed item in memory and removes it
on the replacement helper before any queue of that installation can start; an
item that is no longer current then is forgotten without change. A user's pause
or stop never removes a track. A /play whose own track
was removed answers that it could not be played and was removed, instead of a
notice.
A start run tries each item at most once and is bounded by skip count, elapsed
time and a consecutive-provider-failure circuit breaker; an exhausted queue is
empty and paused. Stop and shutdown can interrupt a run between attempts.

Skipped items from one start run produce one generic public notice through a
bounded installation worker after the supervisor lock has been released. A
single-item notice is `Couldn't play a track. Skipping.`; a batch is
`Couldn't play {n} tracks. Skipping.` with the batch count in place of `{n}`. No title, requester, URL, provider detail or
queue item identifier appears in the public message. The worker posts at most
one notice per voice channel per ten seconds, drops and safely logs the oldest
unprepared work on overflow, and posts nothing without a registered destination.
Community, voice and item-derived operation/attempt identities and per-item
tracking deduplicate repeated or overlapping batches. The in-memory dedupe cache
is bounded; durable per-item reservations preserve deduplication after eviction.
The existing encrypted
native state journals prepared notices' exact body, timestamp, destination group
and generation before sending, so timeout and restart recovery resume the same
immutable attempt. `SendAuthorized` checks current call/DJ and text-channel
authority immediately before preparation and upload. Call end, registrant leave
and installation disable clear registration and revoke its grant. A transient
voice transport disconnect, connection lifetime expiry or epoch refresh retains
the registration for a reconnect; preflight still rechecks the current call and
clears the grant when that call is definitively inactive. Registrations are bound
to the active call's MLS group, so a fresh call in the same voice channel cannot
inherit the previous destination. Server `ROOM_DELETED` and `ROOM_CLOSED`
disconnect reasons clear the registration immediately; server shutdown and media
or transport failure retain it for reconnect. An unresolved
attempt first recovers an existing receipt or uses a resolve-only request to
close the exact prepared ciphertext without uploading. Once receipt lookup has
returned not-found, a definitive resolve refusal (missing/closed group, forbidden
or leaf no longer current) drops the notice from the queue and journal with a
bounded diagnostic. Every prepared notice also has at most six send/recovery
attempts, durably reserved before each send so restarting cannot reset the bound.
Exhausted notices are dropped and logged. Ambiguous native journal
transactions retain their original transaction ID and body until their outcome
is known, before a newer notification snapshot is written. An attempt that was
closed without accepting, while the registration still stands, is followed by its
successor within the same six attempts.

After playback starts, `music.announce` posts the one public "started music" message: body
`Music started.\n[dilla-music:v1:<voice_channel>:<requester>:<queue_item>]`,
sent through the Bot's MLS group with a durable receipt, into the named text
channel's group. The Bot accepts it only from the requester of the current,
playing track that started at most 30 seconds ago, who may DJ in that call and
whose effective permissions in the named text channel (overrides included, no
owner/administrator shortcut) allow view, send and read history; at most one new
track per requester per minute. The operation id derives from (community, voice
channel, queue item), so a repeat resumes the first message instead of posting
again. An attempt that was closed without accepting is followed by a successor,
at most 16 attempts in 45 seconds; their ids derive from the operation. A conflict between live and stored state answers 4. Clients draw the live
card only for an unedited message from the community's managed Bot account
(member kind 1) and only while that queue item plays. Text other members author
for the Bot to post (announcements, welcome messages, role panels) has
`[dilla-music:` neutralized.

Upgrade order for this change: update `dillad` and its web client first, reload
open tabs, then update `dillabot`. A web client from before it rejects a snapshot
longer than 10 slots; a Bot from before it refuses operation 25 (no announcement
appears).

## Signed moderation removal

Unsigned proof: `[1, request_id, actor_user, actor_device, community_id, group_id,
 target_seq uint>0, expires uint>0]`. Signature preimage is ASCII
`dilla moderation removal v1` (NO NUL) concatenated with canonical encoded proof.
Detached Ed25519 signature64; signer is registered device key. Core signs; server
checks current session user/device, matching community/group, hierarchy/permission,
and now < expires <= now+30 on new acceptance. The native core signs this
preimage with its device key; the server verifies it against the authenticated
session and current authority.
Accepted stored proofs remain evidence after expiry; decoding never applies time.

## Signed file removal

A moderator can remove files of a message and leave the message. The proof is the canonical CBOR array of nine
elements

`[1, request_id, actor_user, actor_device, community_id, group_id, target_seq, [blob_id, ...], expires]`

- The five ids are bstr16 and a `blob_id` is bstr32 (`09` § Blobs). None of them, a `blob_id` included, is all zeros.
- `target_seq` is the message's `seq` in the group. It and `expires` are uints from 1 to 2^63 - 1.
- The list holds 1 to 10 `blob_id`s, strictly ascending as unsigned bytes, so none repeats.
- The proof is at most 446 bytes, which ten files reach at the largest `target_seq` and `expires`:
  1 (array) + 1 (version) + 5 × 17 (ids) + 9 + 1 (list) + 10 × 34 (files) + 9.

A proof that breaks one of these rules does not decode. The signature is Ed25519, 64 bytes, by the actor's
registered device key, over the 32 ASCII bytes `dilla moderation file removal v1` (no NUL) followed by the
encoded proof. The text is not the message removal's, so neither signature can be used as the other. The
acceptance window is the message removal's, `now < expires <= now+30`; a client signs `expires` 25 seconds ahead
of the instance's time. An accepted proof stays evidence after it expires.

A client names only files that the message at `target_seq` holds, as its own store has it: the instance cannot check
that. It draws a new `request_id` for each removal, of either kind. Only a fresh proof for the same files after
`E_REMOVAL_PROOF_EXPIRED` may keep it.

## Durable structural event

`[1, event_id, sequence uint>0, community_id, timestamp uint, kind uint1..8, data]`.
Data schemas (all arrays) by kind:
1 member_join [user_id, episode_id]
2 member_leave [user_id, episode_id]
3 installation [installation_id, state uint0..5, revision uint]
4 permission [target_kind uint0..3, target_id, revision uint]
5 channel [channel_id, change uint0..2, revision uint]
6 moderation [action_id, request_id, actor_user, actor_device, target_user|null,
 group_id|null, target_seq uint>0|null, action uint0..6, expires uint|null]
7 role_panel [panel_id, revision uint, active uint0..1]
8 device_list [user_id, signed_list_version uint>0]
State:0pending,1enrolling,2joining,3ready,4disabled,5error. Permission target:
0community,1channel,2role,3member. Channel change:0created,1updated,2deleted.
Moderation:0warn,1timeout,2kick,3ban,4remove,5clear_timeout,6unban. For remove,
group+target_seq required and target_user optional; other actions require target_user,
group+target_seq null. Timeout requires expires>timestamp; other actions expires
null except ban may have expires>timestamp. Identifiers and metadata only: no
message text, reasons, excerpts, names, URLs. Max encoded event4096 bytes.
Validate community separately against route/session binding. Event id survives retries. Since Bot
v2 task 12 no route serves these records to the Bot and they are no longer pruned; a signed-device-list
publication appends none (kind 8 is retired), and the Bot learns device lists, members, roles,
Bot channels, the Bot and voice channels' overwrites and member timeouts from the op 65 `bot_event`
feed (`02` § Bot runtime) instead. The Bot authorises a sealed command from that state only: the
catalog command's `permission_bit` in the command's channel (a channel it was told nothing of refuses
any non-zero bit), and a timed-out member's commands are refused.

## Send receipt

`[1, operation_id, attempt_id, predecessor_attempt_id|null, community_id,
 group_id, expected_generation, ciphertext_sha256 bstr32, class uint0..1,
 outcome uint0..2, epoch, send_response_body|null]`.

Outcome 0 closes an attempt as not accepted, 1 records acceptance, and 2 records
an unknown outcome after restore. Accepted alone requires a nonnull bstr holding
the exact original deterministic `[sequence,franking_tag32,receive_timestamp]`
response. Other outcomes require null. Sequence is positive; generation, epoch,
sequence and timestamp are uint at most signed-int64 max. The attempted epoch is
present for every outcome. All IDs, including a nonnull predecessor, are nonzero
bstr16. Max receipt 512 bytes. Decode the embedded response strictly; integer
arrays cannot substitute for byte strings, and noncanonical embedded CBOR fails.
Context validation requires expected community and group. The authenticated
caller supplies installation/device authority; no plaintext is stored here.

The logical operation ID identifies one welcome, occurrence or application
action. Each exact ciphertext has its own attempt ID. HTTP retries preserve both
IDs and all bytes. A successor may name only the immediately previous attempt
durably closed with outcome 0. Acceptance seals the entire logical operation;
outcome 2 suppresses automatic retry. A missing response or receipt is not proof
of nonacceptance. This replaces the unreleased eight-field pending/accepted
receipt without changing the E2EE or media versions.

## Helper transport envelope

Private inherited Unix socket; 4-byte BIG-ENDIAN unsigned length (excluding prefix),
1..1048576 bytes. No network listener. Request `[1, request_id, operation uint1..18,
 payload bstr]`; response `[1, request_id, status uint0..9, payload bstr]`.
Payload is encoded strict deterministic CBOR array (possibly empty array), maximum
1048480 bytes and total encoded body<=1048576. No empty raw bstr. Request operations:
1open,2bootstrap,3enroll_complete,4session,5key_packages,6group_apply,7prepare_send,
8send_receipt,9call_epoch,10sign_removal,11state_get,12state_transaction,
13cursor_ack,14key_packages_uploaded,15shutdown,16group_transfer.
17 and 18 are reserved; they answer status 1. No generic SQL or identity-key
export. The open key arrives only in this private channel or a protected
descriptor. Truncated, mismatched and oversized lengths close the connection
without allocating the announced body. Request and response decoders are distinct.

### Helper payloads

One helper opens one installation and serializes every core mutation. Its state
directory is fixed at process launch; no operation accepts a database path. Before
any schema access it applies the 32-byte database key and verifies decryption by
reading `sqlite_schema`. New directory mode is 0700, files 0600, process umask077;
symlinks and insecure existing state paths are refused. Database, WAL, temporary
files and crash diagnostics are included in this boundary. Open binds the stored
installation, instance and community; any later mismatch refuses. The key is
zeroized after configuring the connection and is never returned or logged.

In the table, `body` is a bounded byte string containing the existing core's
deterministic CBOR input/output for the named operation, validated again by that
operation; it is never SQL. A void result is `[]`. Scalar results are wrapped in
an array. Returned core bodies are `[body]` to keep the helper payload an array.
Unknown operations/suboperations fail with status1, unsupported state with5,
revision conflicts with4, and internal failures with9 plus `[]`. Error responses
never contain database, provider or decrypted-message error text.

| Op | Request payload | Successful response |
| --- | --- | --- |
| 1 open | `[instance_id, community_id, installation_id, database_key32]` | `[store_version, identity_info_body]`, or `[store_version, identity_info_body, 1]`, below |
| 2 bootstrap | `[instance_id, community_id, installation_id, external_sender_key32]` | `[umk_pub32, ssk_pub32, sig_umk_ssk64, device]` |
| 3 enroll_complete | `[bot_user, username, now]` | `[final_credential, signed_device_list_body]` |
| 4 session | `[suboperation, ...arguments]`, below | core body or void |
| 5 key_packages | `[operation_id, count, last_resort, expected_generation]`, count1..32, last_resort0..1 | `[upload_body, package_refs, greatest_expiry]` |
| 6 group_apply | `[suboperation, ...arguments]`, below | core body or void |
| 7 prepare_send | `[operation_id, attempt_id, group_id, send_request_body, original_now, expected_generation]` | `[message_id, upload_body]` |
| 8 send_receipt | `[operation_id, receipt_body]` | `[]` |
| 9 call_epoch | `[suboperation, group_id]`, below | core body or void |
| 10 sign_removal | `[request_id, group_id, target_sequence, expires, now]` | `[proof, signature64]` |
| 11 state_get | `[suboperation, ...arguments]`, below | state records |
| 12 state_transaction | `[transaction_id, changes]`, below | `[revision, ...]`, one per change |
| 13 cursor_ack | `[group_id, through_sequence, through_epoch]` | `[]` |
| 14 key_packages_uploaded | `[operation_id, package_refs, outcome, now, current_generation]`, outcome0 accepted /1 obsolete | `[]` |
| 15 shutdown | `[]` | `[]`, then close |
| 16 group_transfer | `[suboperation, ...arguments]`, below | transfer result |
| 17, 18 | reserved | status 1 |

Open also blanks the text of removed messages that an earlier Bot stored: the
excerpt of every manual and automatic case. It does so at every open, because an
earlier Bot that was put back may have stored new ones. One transaction empties
the excerpts and deletes the receipt of the write that stored each, whose digest
would confirm a guessed message. The helper then writes the database file anew
and truncates the WAL, so that no file of the store holds a piece of the text; a
mark in the store makes the next open finish this if the helper stopped before.
An open that finds no excerpt and no mark does none of it. When any of it cannot
be done, open succeeds with a third element, `1`, the Bot logs
`excerpts_not_blanked`, and the next open tries again. The limit: only an open
blanks. A Bot that is stopped or disabled, or whose instance never answers, keeps
the old text until it runs again, and so does every backup of its state.

Bootstrap is repeatable across restarts and returns the same pending identity.
It fixes Bot/Native/Native together and cannot adopt a human identity or overwrite
another installation. Enrollment completion is repeatable for the same account;
conflicting account completion fails. A bot bootstrap cannot be completed through
human signup. The helper verifies the final credential and signed device list
before any KeyPackage or group operation. Signing removal derives actor/account,
device and community from this identity and the bound group, never caller fields.
It signs the exact removal preimage above after validating the 30-second window.

Session suboperations are: 0 identity `[]`; 1 sign `[nonce32,purpose0..1]`;
2 store `[token,expires,idle_expires]`; 3 read `[]`; 4 clear `[]`;
5 device_list `[]`; 6 device_list_published `[]`; 7 stored_text_kept `[]`, whose
body is the uint 1 when the open could not clear all the text that an older Bot
stored (§ What the Bot keeps of its channels), else 0; 8 waiting_sends `[group_id|null]`, whose
body is `[[group_id, operation, attempt, predecessor|null, generation, epoch, class, ciphertext_sha256], ...]`, the
Bot's posts to that group, or with null to every group, that are sealed and have no answer from the server yet. Token text is bounded to256
bytes and exists only within protected IPC and the encrypted store. Session
responses never include an identity signing key or recovery key.

### KeyPackage publication intents

Op5 requires a fully enrolled native Bot and a nonzero bstr16 operation id.
Generations and timestamps are uint values at most signed-int64 max; generation 0
is valid. `package_refs` is the ordered array of distinct bstr32 MLS references
computed by the native core for the complete batch, including its fallback if
present. There are count plus last_resort entries, at most 33. `greatest_expiry`
is the greatest expiry of the generated packages. Go never computes MLS refs.
The canonical upload body is at most 1,047,296 bytes (1 MiB minus 1,280), reserving
space for all 33 refs, the expiry and CBOR wrappers within the existing helper
payload/frame bounds. Its ordinary package array has 1..32 nonempty byte strings;
the optional fallback is null or a nonempty byte string. The successful op5
result has exactly as many refs as packages including that fallback. Crypto
validation remains in the native core and server WASI, not the shape codecs.

A dedicated identity-scoped encrypted journal permits one unresolved batch per
installation/device. Generating MLS private material and retaining the exact
public upload body, ordered refs, expiry and canonical `[count,last_resort,
expected_generation]` hash share one native transaction. Equal pending retries
return identical output. Conflicting inputs and resolved crypto retries refuse.
This journal is separate from group upload intents below.

Op14 requires the complete ordered refs. Outcome 0 means the parent verified a
matching authenticated publication receipt, including body hash and count.
Outcome 1 records an obsolete batch whose historical acceptance remains unknown:
its stored generation is less than authenticated current_generation, or all its
packages have expired at authenticated server time now. The core checks that
condition. Capacity refusal keeps the batch pending; invalid credentials or
malformed uploads surface a service fault instead of generating replacement keys.

Resolution atomically clears public output and retains compact retry metadata;
it never deletes private MLS KeyPackage material needed for late Welcomes. Its
semantic hash covers outcome and ordered refs. now/current_generation supply
first-resolution evidence, so an identical resolution can repeat after restart
with newer evidence. Opposite outcomes or changed refs conflict. Session renewal
does not change an intent's original expected_generation.

Group suboperations are: 0 list `[]`; 1 inspect `[group_id]`;
2 create `[operation_id,group_id,target_id,kind,policy,external_sender_pub32|null]`;
3 registered `[operation_id,group_id,next_sequence]`;
4 discard `[operation_id,group_id]`;
5 external_join `[operation_id,group_id,channel_id,kind,policy,group_info,tree]`;
6 joined `[operation_id,group_id,sequence]`;
7 welcomes `[welcomes_body,expected_bindings_body]`;
8 apply `[group_id,handshakes_body,messages_body,through_sequence]`;
9 build_commit `[operation_id,group_id,proposals_body]`;
10 confirm_commit `[operation_id,group_id]`;
11 abort_commit `[operation_id,group_id]`; 12 cursor `[group_id]`;
13 revalidate_sender `[group_id,leaf_index,limit]`;
14 trust_sender `[group_id,leaf_index,requested_user,history_body,head_list,now]`;
15 proposed_adds `[group_id,proposals_body]`;
16 trust_add `[group_id,proposals_body,index,requested_user,history_body,head_list,now]`;
17 pending_leaves `[]`; 20 intent_result `[operation_id]`. 18 and 19 are reserved;
they answer status 1.
Here argument arrays expand after the suboperation number rather than adding a
nested array. Kind is the existing text or call group kind. Text and
The Bot helper admits only text (0) and call (1) group creation, external join and
Welcome expectations. Pairing (2) and the retired interaction kind (3) are refused
before MLS or durable-intent mutation. Text and call groups require this
installation's community.

### Group upload intents and recovery

Operation ids are nonzero bstr16. Create, external_join and build_commit persist
their exact public upload body and canonical input hash in the same core storage
unit as the MLS mutation. The intent binds operation id, installation, group and
suboperation. A matching pending retry returns those bytes; conflicting input
fails. This applies to both direct requests and group_transfer. The native core
must not generate another pending commit after a lost helper or HTTP response.

intent_result returns `[kind,group_id,state,result|null]`, or `[null]` if absent.
kind is2 create,5 external_join or9 build_commit; state0 pending,1 accepted or2
refused. Pending result is the exact original core upload body as bstr. Registered,
joined, confirm_commit and their matching discard/abort operations resolve only
the matching intent in the same unit as the core transition. They retain the
resolution argument hash: equal retries are no-ops, conflicting outcomes or
sequence arguments fail. Resolved intents retain input/binding/state metadata and
clear the large result. Retrying a crypto-producing operation for a resolved id
returns conflict; intent_result provides its outcome without generating crypto.

The Go client persists its operation id before requesting an intent and queries
it after restart. It resolves an intent only after determining the authoritative
server outcome from a matching binding, handshake and epoch or a conclusive
refusal. A missing response is not refusal. Group application and Welcome retries
instead recover through persisted source progress and group membership.

For first registration, the Go service also obtains the current server generation
and durably commits `(operation_id, expected_generation)` before it asks the native
core to create the group. A retry or restart reuses both values exactly; it never
substitutes a newly sampled generation or host clock. The native create intent's
pending result is the exact deterministic-CBOR registration body
`[group_id,binding,group_info,ratchet_tree]` as bstr. The Go service sends those
same bytes to the scoped HTTP route and retains them until a receipt resolves the
intent. The generation fence therefore covers the native MLS mutation that
produced the body, even though the generation is carried outside that body.

### What the Bot keeps of its channels

The Bot is a member of its channels' groups, so it receives and opens their messages, and its keys move on with them. It
acts on none of them and stores none of their text: a row keeps its place, sender, kind and id (with it the epoch and
time, the message a reply, edit or reaction names, and the franking tag, which is made with a random key the Bot does
not keep). So a removal or a deletion leaves nothing to clear in the Bot, and the Bot does not read the removal feed. A
message whose sender the Bot cannot judge yet is stored refused, without its text; the Bot's membership does not depend
on it.

What the Bot posts itself waits in its outbox, with a hash of the request, until the server has answered whether it took
the post. Then both go. A post that the helper refused before it was sealed (its channel is busy, for example) leaves
nothing: nobody can have it, and the same call may be made again with the same ids. A post that waits in a text group
goes with the commit that removes the Bot from the group, or when the Bot forgets the group. After each of these the
helper empties the database's log, which keeps pages as they were. It does not wait for another process that reads the
database, such as a backup; the next operation tries again. A retry of a post that is settled is known by its operation
id alone.

At every open the helper clears what Bots before this rule stored: text, search words, the queue of messages for a
reader (suboperations 18 and 19 of operation 6), posts that were never sealed, and the hashes of settled posts (also
those of a post that the channel's feed settled before the server's answer came). The words of removed messages in the
moderation log's rows (state areas 4 and 9) go too, and with each the receipt of the write that stored it, whose digest
would confirm a guessed message; a row that does not decode is left and stops none of the others. The
tables are cleared in one transaction. Then the database file is written anew and its log emptied, since unused space in
the file keeps pieces of old rows. A clearing that was cut short is finished by the next open.

The clearing writes about as much as the database to its log, on a disk that the instance may share. So it begins only
with room for the size of the database, a 64th of it and 16 MiB more, and one that fails gives its room back. Without
the room, or after a failure, the Bot starts all the same: it stores no new text, says in its log (`code` `E_STORED_TEXT_KEPT`) and in
its health report that old text is left, and tries again at the next open. After three clearings in a row that were cut
short (killed, or out of memory or time) one open goes without, and the next tries again. Only an open clears: a Bot that
is stopped or turned off, or whose instance never answers, keeps the old text until it runs again, and so does every
backup of its state.

### Bounded group transfer

Some server-valid group objects exceed one helper frame. Op16 retains the1MiB
frame cap while carrying a typed op6 logical request/result in bounded chunks.
Only target operation6 is allowed: no nested transfer, path, SQL, identity export
or arbitrary byte store. Input and result are each at most32MiB; existing core
and server operation limits still apply, including the256-Welcome commit limit.

| Suboperation payload | Response |
| --- | --- |
| `[0,6,input_length,input_sha256]` | `[transfer_id]` |
| `[1,transfer_id,offset,chunk_bstr]` | `[next_offset]` |
| `[2,transfer_id]` | `[target_status,result_length,result_sha256]` |
| `[3,transfer_id,offset,requested_length]` | `[chunk_bstr]` |
| `[4,transfer_id]` | `[]` |

transfer_id is a generated opaque bstr16 bound to the initiating request and
inherited socket connection. One transfer exists per helper; chunks are at most
768KiB. Validate declared lengths before allocation, exact increasing upload
offsets, full length and SHA256 before executing. Reads require execution and an
in-range slice of1..768KiB; repeated reads are allowed. Repeated execute returns
the same saved descriptor without executing again on that connection. A target
failure returns its normal sanitized status with deterministic `[]` as result.

Transfers use no disk staging. Clear and zeroize buffers on failure, release,
shutdown or disconnect. Upload has a30-second deadline from begin; completed
results expire after30 idle seconds. A silent peer must not prevent expiry.
A second connection cannot resume/read another transfer.
Unknown ids, invalid length/hash/offset/target or reads before execution fail with
status1; contention uses6. Core mutation stays serialized; unrelated mutation
requests receive6 until release rather than blocking the socket. Shutdown remains
available. Transport-owned input, result and encoding/chunk scratch stay
within96MiB in aggregate; do not multiply whole-payload copies. Core MLS working
state separately follows its existing bounds.

The Go parent enforces execution deadlines and terminates an unresponsive helper.
A transfer descriptor is not durable proof of execution: after interruption,
the client uses the typed intent or source-progress recovery rules above. It never
blindly repeats a crypto-producing operation or discards uncertain network work.

Call suboperations are: 0 media_epoch; 1 join_check; 2 leave_proposal; 3 rotate;
4 forget. Each calls the corresponding existing call-group core operation. Media
epoch material is returned only for an active, authorized call group, with its
epoch and roster. The private Go media pump owns separate key rings per call and
clears these secrets when that call stops.

Prepare-send durably associates a logical operation with its immutable input,
original timestamp, message ID and envelope. Crypto state, attempt and exact
upload result commit together before returning. Exact attempt retries return
identical bytes after reopen. Upload body is the seven-field Bot upload below;
its predecessor is derived from the native journal, never trusted from a caller.
Keep one unresolved attempt per operation and the normal one-flight-per-group
rule. A helper timeout never permits a new attempt ID or replacement envelope.
The franking commitment remains inside the existing MLS construction; neither
upload-class enforcement nor franking is bypassed.

Receipt confirmation checks operation, attempt, predecessor, community, group,
generation, epoch, class, ciphertext hash and the exact original response before
changing the outbox or timeline. Acceptance atomically confirms the outgoing
message and seals the operation, with idempotent confirmation after outbox
deletion. Outcome 0 retires only that attempt and permits the same logical
envelope/message ID to produce a successor. Outcome 2 makes the operation
visibly uncertain and terminal for automatic execution. Conflicting or opposite
outcomes fail; an old retry cannot change a newer successor. Retiring unused
ciphertext never rewinds MLS ratchets. No generic send-requeue bypass is exposed.

State areas are 0 settings,1 queues,2 schedules,3 occurrences,4 moderation,
5 processed operations,6 structural cursors,7 role-grant sources,8 send operations,
9 moderation evidence,10 voice moderation cases (batch 4).
Keys are nonempty bstr of at most128 bytes; values are deterministic CBOR arrays
of at most262144 bytes. State-get suboperation0 is `[area,key]` and returns
`[revision,value|null]`, missing revision0. Suboperation1 scans
`[area,after_key|null,limit]`, limit1..100, and returns `[rows,next_key|null]`;
rows are `[key,revision,value|null]`, sorted lexicographically and also limited by
encoded response size. Tombstones retain their revision. State never exposes
identity, session or MLS internal tables.

Changes in a state transaction are 1..64 unique `[area,key,expected_revision,
value|null]` entries, still under the whole frame limit. Every revision check and
write commits atomically; each revision advances by one and overflow refuses.
The encrypted transaction receipt binds the transaction id to the canonical
change bytes and original result. Repeating matching bytes returns the same
revisions; conflicting reuse fails. No partial writes survive a conflict or
storage failure. Structural cursor updates can share this transaction with the
resulting feature-state change; network acknowledgement occurs afterwards.

## Session capability and compatibility

Wire 6 is the only wire (`07` § Versions): people and managed Bots offer and negotiate `[6]`, and the
instance supports nothing older. There is no compatibility gate by community or by resource any more; a session
below 6 can do nothing but update. Human signup, E2EE envelopes and media formats are unchanged.

`POST /v1/sessions/negotiate` requires an enrolled device session and accepts
`[[wire_versions], [e2ee_versions], [media_versions]]`, each list of 1..8 unique positive uints. It chooses
the highest common version the instance supports and persists the selection against the authenticated bearer
session. Response: `[wire, e2ee, media]`. An offer whose highest wire is below 6 is `426 E_UPGRADE_REQUIRED`;
any other missing intersection is `400 E_VERSION`; no row changes on failure. An authenticated gateway
`identify` records its accepted versions against the same bearer session before publishing `ready`, and an
older offer closes with 4006 and the reason `E_UPGRADE_REQUIRED`. A later downgrade replaces the earlier
capability; device identity alone cannot lend capability to another session. Revocation removes the binding.
Resume verifies the current bearer and reestablishes the original connection's versions before replay.

Every Bot route, and every socket request, checks the session's negotiated wire and answers `426
E_UPGRADE_REQUIRED` unless it is 6, naming the wire it needs. A request header carrying a version is not
evidence of negotiation. The desktop app turns the refusal into "Update dilla to continue" with its update
button; a browser tab reloads once.

Runtime provisioning credentials are a separate scope, never a device session or instance-admin bearer. Bot
runtime claims and enrollment use the wire 6 body contract directly; enrolled Bot actions require the
normal negotiated session. A managed Bot connection retains the requirement that both the bearer and the
original connection selected wire 6.

## Installation and enrollment API

Auth labels E and A here mean enrolled human and instance-admin sessions. B means
a live managed bot session bound to this community's installation/account/device.
B uses the existing enrolled device-session scope (numeric 0), with additional
installation-state and route restrictions; it is not a fourth session scope.
The installation state enrolling is independent of that session scope. Such a
session may negotiate capabilities while enrolling, joining or ready, before
calling routes that require wire 6. Capability negotiation itself does not
require a previously negotiated version and cannot relax installation limits.
R means a hashed, operator-registered runtime credential with provisioning scope.
All E/A changes require existing step-up when the corresponding human operation
requires it. Installation configuration additionally checks each granted
capability's corresponding permission and role ceiling. A bit alone never grants
new authority to the runtime or bot account.

Capabilities are a uint bitmask: bit0 music,1 welcomes,2 roles,3 announcements,
4 warnings/timeouts,5 message removal,6 kick,7 ban, 8 polls, 9 reminders. Unknown
bits fail. Enabled capabilities are approved constraints in addition to normal
current permissions. Default automation actions are log-only; automatic bans are
unavailable. Polls and reminders (bits 8 and 9) need no community permission and
gate only creation (`poll.create`, op 70, and `reminder.create`, op 80): with the
bit off, op 3 omits the create operation, so `/poll` or `/remind` leaves the
picker, and the Bot refuses a create with status 5 after reading the
installation's current mask. Every other poll and reminder operation stays:
existing polls can still be voted on and closed, and members still list, cancel,
dismiss and receive due reminders. Installations from before the bits existed
have both on (migration 00050), which is how they behaved.

`installation = [installation_id, community_id, state, revision, bot_user|null,
 bot_device|null, capabilities, updated_at]`; state uses the structural event enum.
The manager's read (`GET /v1/communities/{community}/bot`) and a runtime that asks
for `GET /v1/bot-runtime/installations?v=2` get the widened installation: those
eight fields followed by `[restart_requested, restart_handled,
runtime_version|null, music_volume, music_idle_minutes]`. A runtime that does not
ask for `v=2`, and every Bot-session credential or ready answer, gets the eight
fields with only the original capability byte (bits 0..7), which every runtime
parses. A runtime that asked for `v=2` and still gets eight fields is talking to
a server that predates bits 8 and 9; it treats Polls and Reminders as on, as that
server has no switch for them.

**Restart.** `POST /v1/communities/{community}/bot/restart` (manage_community)
counts a restart request on the installation and is audited (`bot.restart`). A
request while an earlier one is still unhandled joins it, so a double click or
a repeat restarts once. The runtime sees `restart_requested` above what it last
honoured on its next poll, tears down everything it holds for the installation
(native helper, music queues and voice rooms, automatic moderation state,
gateway connection) and builds them again from durable state. Pending
interaction results recover through the usual durable outbox. A runtime that
starts counts any pending request as honoured: starting is the restart. It then
reports `PUT /v1/bot-runtime/installations/{installation}/status` (R, owning
runtime) with `[version|null, restart_handled]`: `version` is its build string
(1..32 of `[0-9A-Za-z.+_-]`), and `restart_handled` is stored as at most
`restart_requested` and never goes backwards. A runtime that never reports
leaves `runtime_version` null, and clients show no version.

**Music defaults.** `PUT /v1/communities/{community}/bot/music-settings`
(manage_community, audited `bot.music_settings`) stores the default volume (25,
50, 75 or 100) and the idle-leave time (5, 15 or 30 minutes). Installations from
before them have 100 and 30, which is today's behaviour. The Bot applies them
and enforces the same options itself: any other value, or a server that does
not send them, is 100 and 30. A new session (a track enqueued while nothing
plays or waits) starts at the default volume. Once nothing has played for the
idle time (paused, stopped or the queue finished), the Bot leaves the voice
room. Playing again cancels the timer, and the next explicit play reconnects.
The room's absolute 30-minute connection lifetime still applies.
A single non-removed installation exists per community; repeat enable with the
same request id and payload returns the original result. Removed installations
are never reactivated; a new enable creates a new identity and installation id.

**What the Bot keeps of a removed installation.** With `removed=1`, `GET
/v1/bot-runtime/installations` answers instead the runtime's own installations
that cannot come back, as `[installation_id, removed_at]` (unix seconds) and
nothing else, in the same order and paged the same way: those that were removed,
and those whose community was deleted. The instance names each for at least 60
days (dillad: for good). An installation that is on the list proper is not
removed, whatever this answer says. A server that predates `removed` ignores it
and answers installation tuples, which the Bot takes as no statement.

The Bot deletes its local state of such an installation, the store's key first,
seven days after it first saw the instance name it as removed, if the instance
still names it then, with the same instance id and restore generation and for
the same runtime credential. After a restore or with a new credential the seven
days start anew. Absence from the list says nothing: the state stays while the
instance does not name the installation, as with a new runtime, with an instance
restored from a backup older than the installation, and with a server that
predates `removed`. An answer counts only when it was read to the last page, all
pages name the same `X-Dilla-Generation`, and `GET /v1/instance` then confirms
the instance id and that generation. While state waits, the Bot asks once a day.

Soft disable retains the installation ID. Who may DJ is not installation
state: it is the `control_music` role permission (09 § Permissions), so it
survives disable, re-enable and replacing the installation.

Music playback controls require `view_channel` and `control_music` in the
target call's voice channel, resolved now by the server with that channel's
overwrites (`GET /v1/communities/{community}/bot/actors/{actor}/channels/{channel}/authority`;
owners and administrators resolve to every bit), plus membership in the
target's current voice call. The
Bot must retain connect and speak permissions and an active, ready Music-enabled
installation. These checks run again before a queue mutation is committed,
including after provider lookup. Owners and administrators may additionally
issue an emergency stop without being in the call. Instance-admin status alone
does not grant community music control. Structured music commands target the
caller's joined voice channel, including an emergency stop.

Managed Bot voice access is publication-only: tokens and current SFU permission
updates prohibit media subscription and permit only microphone-source audio
publication when Speak is granted. Camera, screen, data and receiving other
participants' tracks are unavailable. Admission checks reject older tokens
that grant subscription; grant reconciliation and fallback demotion cannot
restore that right. The music publisher also disables automatic subscriptions.

| Method and path | Auth | Request | Response |
| --- | --- | --- | --- |
| `GET /v1/communities/{community}/bot` | E, manage_community | — | installation or CBOR null when absent |
| `PATCH /v1/communities/{community}/bot/profile` | E, manage_community | `[display_name]` | `[normalized_display_name]`; only the managed bot account's display name changes |
| `PUT /v1/communities/{community}/bot` | E, manage_community | `[request_id, expected_revision|null, capabilities, step_up]` | installation, 201 new / 200 existing. With `v=2` the mask is the full ten bits and is stored as sent. Without it the mask may name only bits 0–7 (400 otherwise); bits 8 (Polls) and 9 (Reminders) keep their current value, and a new installation starts with both on. The request hash covers `v=2`. |
| `POST /v1/communities/{community}/bot/disable` | E, manage_community | `[request_id, expected_revision]` | installation |
| `DELETE /v1/communities/{community}/bot` | E, manage_community | `[request_id, expected_revision]` | 204 |
| `POST /v1/communities/{community}/bot/restart` | E, manage_community | `[installation_id]` | `[restart_requested, restart_handled]`; 409 for another, disabled or runtime-less installation |
| `PUT /v1/communities/{community}/bot/music-settings` | E, manage_community | `[installation_id, volume, idle_minutes]` | widened installation; 400 off the options, 409 for another installation |
| `GET /v1/bot-runtime/installations` | R | — | array of installation tuples, at most 100; `after` is last returned installation id; `v=2` asks for the widened tuple; `removed=1` asks instead for `[installation_id, removed_at]` of the runtime's installations that cannot come back |
| `PUT /v1/bot-runtime/installations/{installation}/status` | R, owning runtime | `[version|null, restart_handled]` | 204; 404 for an installation this runtime does not own |
| `POST /v1/bot-runtime/installations/{installation}/claim` | R | `[request_id]` | `[installation_id, claim_id, claim_expires]` |
| `POST /v1/bot-runtime/installations/{installation}/enroll` | R, matching claim | `[request_id, claim_id, umk_pub32, ssk_pub32, sig_umk_ssk64, device]` | `[bot_user, bot_device, username]` |
| `PUT /v1/bot-runtime/installations/{installation}/credential` | B, enrolling; completed retries while joining/ready | `[request_id, expected_revision, credential_bstr]` | installation |
| `POST /v1/bot-runtime/installations/{installation}/ready` | B, joining; completed retry while ready | `[request_id, expected_revision]` | installation |
| `POST /v1/bot-runtime/installations/{installation}/keypackages` | B, joining/ready | `[operation_id, expected_generation, upload_body]` | `201 [count]` |
| `GET /v1/bot-runtime/installations/{installation}/keypackages` | B, joining/ready | — | `[generation, server_time, ordinary_active_count, has_current_fallback]` |
| `GET /v1/bot-runtime/installations/{installation}/keypackages/{operation}` | B, joining/ready | — | `[expected_generation, upload_sha256, count]` or 404 |
| `POST /v1/bot-runtime/installations/{installation}/groups` | B, joining/ready | `[operation_id,expected_generation,registration_body]` | `201` new / `200` exact replay: registration receipt |
| `GET /v1/bot-runtime/installations/{installation}/groups/{operation}` | B, joining/ready | — | registration receipt or 404 |

Transport (Bot v2): every `B` route above is socket-only, a request frame on the Bot's gateway connection,
except `PUT …/credential`, which the Bot sends while its installation is still enrolling and the gateway admits
only a joining or ready Bot. The `R` routes run before and outside any device session and stay on HTTP, served
only on the Bot's Unix socket: the public listener answers 404 to them and to the credential finalize, with or
without `[bot]`. The Bot reaches them, the credential finalize, discovery, the session ceremony and its own device
list only over its Unix socket (`02` § The supervised Bot's socket); the public `/gateway` refuses a managed Bot
session. The Bot polls nothing: it reads its
installations at start, on SIGHUP from dillad's supervisor after an installation change (configure, disable,
remove, a restart request, the music defaults), after `community_changed` and after a `bot_event`.

`device` is `09`'s native registration tuple, with device tier Native and signer
tier Native. Credential kind MUST be Bot, and all key ids, key signatures, device
keys and tiers must agree. The placeholder user id is zero only in the enrollment
credential because the server creates the account id; the final credential and
signed device list MUST bind the assigned account before any group admission.
Human `/v1/accounts` cannot enroll Bot credentials. Claims last ten minutes, are
bound to the runtime credential and installation, and repeat requests return the
same unexpired claim. Enrollment stores its operation result transactionally;
repeat matching requests return the same account/device, not a second identity.

For an already committed enrollment, a live runtime credential may replay the
same operation id and exact payload for that installation after claim expiry.
The stored result is bound to the original runtime credential id; authorization
and that binding are checked before replay, and an expired claim cannot authorize
a new enrollment. A revoked runtime cannot retrieve results. Operator credential
rotation replaces the token hash on the same runtime id, invalidates outstanding
claims and keeps completed operation receipts; the old token immediately fails.
Rotation therefore preserves recovery without issuing a second bot identity.

The claim response names the installation id (bstr16), not an installation
snapshot. Claiming does not change the installation state or revision. Runtime
discovery supplies the current installation tuple after lifecycle changes.

Runtime discovery filters to that runtime's assigned installations and unassigned
pending installations before applying the page limit. Removed installations, and
those of a deleted community, are excluded; `removed=1` names them. The response is the direct array of installation tuples, with no extra
outer tuple; an empty page means no further visible installation after the cursor.
Bot enrollment refuses a device signing key already registered to any device.
Subsequent device registration also refuses reuse of an existing bot's signing
key, including a revoked bot device. These checks serialize competing inserts;
they do not impose a new uniqueness constraint on legacy human-only keys.
Enrollment creates no bearer token. The helper completes its local identity with
the assigned account, then obtains a session using the normal device-key challenge
and proof. This also recovers a lost enrollment response without retaining raw
bearer tokens. The credential route verifies the final Bot/Native/Native credential
against the already registered account, UMK, SSK and device key, and atomically
stores it before moving enrolling to joining. The original operation result is
retained for matching retries; conflicting reuse fails. Claim expiry or runtime
revocation never exposes existing private identity state.

A lost finalization response is retried with the same request id and payload
after the installation has entered joining or ready. In those phases the
credential route may return only a matching completed receipt; it cannot accept
a new credential operation. The ready route likewise permits a matching
completed retry after reaching ready. Current session and installation authority
is checked before receipt lookup, so disablement or revocation still refuses a
retry. These recovery paths never reopen enrollment or replace identity keys.

All bot sessions are bound to their installation, account and registered device.
An enrolling installation permits only capability negotiation, its credential
finalization and session termination. Joining permits normal signed device-list,
KeyPackage and authorized group synchronization operations. Ready additionally
permits enabled feature actions. Disabled or removed installations cannot mint or
use sessions, including through ordinary device-key renewal. Existing non-bot
session scopes and human factor requirements remain unchanged.

Ready is accepted only after the final credential, signed native device list,
KeyPackages and required group membership are verified. Revocation/disable stops
future actions, invalidates installation sessions/claims, issues ordinary MLS
removals and disconnects associated media publishers. A runtime credential has
no generic admin or moderation access. The managed moderator-factor exception
requires a validated live installation and explicit capability approval; a bare
Bot-kind account cannot bypass human factor requirements.

`step_up` is the existing short-lived human step-up token, bound to that bearer
session. A new enable or capability change consumes it after checking current
permissions. Its secret bytes are excluded from the durable operation digest and
receipt. A matching completed retry checks current authority and the original
actor binding, then returns the stored result without consuming another token or
applying another change. Disable and removal remain available through ordinary
current human authorization so emergency shutdown requires no bot availability.

### Managed Bot KeyPackage publication

Managed Bots publish only through the installation-scoped route above; their
generic `POST /v1/keypackages` is refused. The existing human publication API is
unchanged. All three routes require wire 6, a current credential-verified Bot
session bound to this exact installation/account/device, and joining or ready
state. Runtime credentials cannot use them. `upload_body` is a bstr containing
the existing strict deterministic `[packages,last_resort]` upload. Operation ids
are nonzero bstr16, generations are uint at most signed-int64 max (including 0),
and upload_sha256 is bstr32. Count is the number of distinct accepted refs.

An accepted publication receipt binds installation, user, device, operation,
expected generation, SHA256 of the exact canonical upload bytes, count and
acceptance time. Compact receipts remain until installation removal. Reuse of an
operation with a different body or generation conflicts. Current authority is
checked before receipt lookup. Equal accepted retries return the historical
result before expiry, capacity or fallback validation and never write packages.
This remains true after a generation change, consumption or expiry. Retrying
accepted fallback A after B cannot replace B. A receipt proves historical
acceptance only; current inventory and readiness use active package counts.

The collection GET returns a read-only inventory snapshot under the same
generation, runtime, community, installation, user and device fences. Sample one
server Unix timestamp in seconds after acquiring the locks. Count ordinary
unconsumed packages whose expiry is strictly later than that timestamp, and set
the fallback flag to 1 only when the current last-resort package is unexpired.
Never use a consuming directory operation to obtain this snapshot. Generation,
timestamp and ordinary count are uint at most signed-int64 max; the flag is uint
0 or 1. This authenticated response body, rather than the caller's wall clock or
an intermediary's HTTP Date header, can establish expiry for native obsolete
resolution. The snapshot does not reserve packages: subsequent consumption may
change availability. Responses must not be cached.

First acceptance serializes publication for the installation/device using
database locks. A locked preflight checks authority, receipts and generation;
WASI then validates every package against the registered credential outside the
database transaction. The final transaction reacquires all fences and repeats
authority, receipt, generation, credential and expiry checks. It deduplicates
refs and enforces capacity counting only newly active ordinary rows.
All package writes, fallback replacement and the receipt commit atomically.
Human publication shares device serialization and atomic capacity enforcement,
without Bot receipts. Consumed ordinary refs are never revived by a replay.

For managed Bots, matching user/device ids and the leaf signing key alone is
insufficient: the complete MLS leaf credential must equal the installation's
signature-verified final registered credential. Apply this check at publication,
group registration, Add acceptance, external join/resync and heal/reseed. A human
credential under Bot account metadata is refused. The internal WASI ABI8
`validate_key_package` success tuple is
`[0,device_id,user_id,last_resort,not_after,kp_ref,signature_key,credential_identity]`;
the final field is the validated leaf's BasicCredential identity byte string,
bounded to 8192 bytes by the host. It contains no private key.

### Managed Bot group registration and recovery

Managed Bots use only `POST /v1/bot-runtime/installations/{installation}/groups`
and `GET /v1/bot-runtime/installations/{installation}/groups/{operation}` for
first registration. A B session must be enrolled, wire 6, in joining or ready
state, and bound to the path installation, its Bot account and device, and that
installation's community. Generic human `POST /v1/groups` refuses B sessions
with `403 E_FORBIDDEN`; its human authorization, four-field request and response
remain unchanged.

The POST tuple is `[operation_id,expected_generation,registration_body]`.
`operation_id` is a nonzero bstr16, `expected_generation` is uint 0 through
signed-int64 max, and `registration_body` is a bstr of at most 65,505 bytes
(the whole CBOR request is capped at 64 KiB) containing
the exact canonical deterministic-CBOR four-element registration array
`[group_id(bstr16),binding(bstr),group_info(bstr),ratchet_tree(bstr)]`. A kind-3
(interaction) binding is refused (§ Retired v1 surfaces). The body must
decode strictly, have no trailing bytes and be byte-for-byte canonical; malformed
or noncanonical input is `400 E_INVALID_REQUEST`, a wrong media type is `415`,
and an oversized request is `413 E_TOO_LARGE`. The handler hashes the supplied
bytes directly as
`SHA-256(ASCII("dilla bot group registration v1") || 0x00 || registration_body)`;
operation id and generation are not in this hash.

The first acceptance compares `expected_generation` with the instance generation
under the same transaction/serialization fence as group creation. A stale value
is `409 E_INVALID_REQUEST` and writes nothing. A fresh acceptance applies the
current registration ACL and every existing DS group validation, then commits
the group row, serialized public MLS state, initial member rows and immutable
receipt in one transaction. The exact receipt tuple is
`[operation_id,group_id,registration_sha256,accepted_generation,initial_epoch,
next_seq]`; new acceptance returns `201`, with `next_seq = 1`, the exact value
from the original registration response. No gateway, state-cache or hook failure
after commit changes the receipt or its meaning.

Receipt identity is `(installation_id,operation_id)` and the immutable row binds
installation, operation, user, device, community, group, body hash, accepted
generation, initial epoch, next sequence and acceptance time. Operation ids are
scoped to their installation: another installation may independently use the
same 16-byte operation id, but can never read or affect this receipt. A session
whose binding does not match the path installation gets `404 E_NOT_FOUND`, with
no information about another scope. For the same installation, the exact same
operation, expected generation, group and body
returns `200` and the original receipt before checking current epoch, generation
or mutable ACL; any changed input for that operation is `409 E_INVALID_REQUEST`.
A different operation colliding with an existing group is `409 E_GROUP_EXISTS`
without group metadata. Uniqueness races roll back before the winner is read in a
new transaction; identical requests return the winner's receipt, conflicts reveal
no group metadata.

The GET requires the same current installation-bound B authority. It returns the
exact six-field receipt or `404 E_NOT_FOUND`; an installation cannot distinguish
another installation's receipt from absence. Receipts survive disablement and
normal backup/restore. A restored receipt proves original acceptance even after
the group advances. A restored backup without the receipt and with a changed
generation is an unknown outcome: pause the group and retain the native intent.
Receipt absence proves nonacceptance only when the intent's original generation
is still current, the group id has no registered row, and every bot registration
uses this scoped route. The coordinator may call `bot_group_registered` only
after authenticating and matching the exact body hash, operation, group and
generation, using the receipt's original `next_seq`. It may call
`bot_group_discard` only after a conclusive server refusal or an explicit recovery
procedure that proves the original registration cannot be accepted. Never
discard, regenerate or replay the MLS mutation solely because receipt lookup is
absent.

In particular, if generation changed after the intent was created, retrying its
old expected generation may now receive `409 E_INVALID_REQUEST`; that stale
generation refusal does not resolve the earlier ambiguous request. Without a
matching receipt, preserve the intent as unknown until an explicit recovery
procedure proves the original registration cannot be accepted.

A missing receipt after restore cannot admit an old-generation publication.
Requests waiting for a device lock recheck generation and expiry when admitted;
a delayed first acceptance cannot overwrite a later batch after releasing that
lock. A missing response or receipt is not proof of refusal. The caller retains
and retries the same pending native operation until it resolves acceptance or
the explicit obsolete condition above. Restore generation and package purge
remain one exclusive server operation.

## Durable events and receipts API

| Method and path | Auth | Request | Response |
| --- | --- | --- | --- |
| `GET /v1/communities/{community}/bot/receipts/{operation}?attempt=ID` | B | — | send receipt or 404 |
| `POST /v1/communities/{community}/bot/receipts/{operation}/resolve` | B | `[attempt_id,predecessor_attempt_id\|null,group_id,expected_generation,epoch,class,ciphertext_sha256]` | send receipt |
| `POST /v1/groups/{group}/bot/messages` | B | `[operation_id,attempt_id,predecessor_attempt_id\|null,expected_generation,epoch,private_message,class]` | send receipt |

The structural-event stream's read and acknowledgement routes are gone (Bot v2 task 12): the Bot
learns its community's device lists, members, roles, channel groups and Bot channels from the
gateway's op 65 `bot_event` feed on its own connection (`02` § Bot runtime), which resumes from the
Bot's last acknowledged `n` and starts with a snapshot on every identify.

### Send attempts and resolution

All three send endpoints return the direct twelve-field receipt above, without a
wrapper or separate response parameter. Every generation and epoch is bounded
to signed-int64 before any row is written, including resolve without ciphertext.
Attempt IDs and logical operation IDs are independent nonzero identifiers. First
attempt has a null predecessor; a successor names the immediately preceding
closed-not-accepted attempt. A logical operation is immutably bound to its
installation, account, device, community and group. Reusing an attempt with
different immutable data returns 409 and causes no write or notification.

The immutable fingerprint is SHA256 of deterministic
`[1,installation,user,device,operation,attempt,predecessor|null,community,group,
expected_generation,epoch,class,SHA256(private_message)]`. Resolve supplies that
same ciphertext hash without sending content. Under the same database locks as
upload, it returns a matching existing receipt or closes the unused attempt.
A later original upload must consult that closure and cannot accept it.

When the expected generation is current, resolve can durably record outcome 0.
When it is older and no receipt survived restore, resolve records outcome 2;
it must never claim the old message was not displayed. Future generations refuse.
Retained exact historical receipts take precedence over generation/epoch changes.
Unknown outcomes require visible recovery; no automatic re-encryption, delivered
status or skipped status may replace uncertainty. A deliberate human retry is a
new operation with the possible duplicate made clear. A trusted local accepted
record is not downgraded because a restored server lacks its receipt.

Current session, runtime, installation, account, device and group access are
checked before receipt lookup. Current members who lost send permission can
recover their accepted receipt or close an unused attempt; new acceptance still
requires current send policy. Revoked or disabled identities, removed membership
and lost group access refuse. Receipt recovery does not reapply mutable epoch,
slowmode or send permission to a historical result. Resolve takes the device's leaf
in the group or, without one, the Bot's access to the group: while its ended leaf is
removed and added again (`02` invariant 7), a refused post is closed and gets a
successor.

The helper refuses a group's next post as busy while one before it has no outcome. A caller that ran out of time and
makes the same post no more, as a webhook delivery does, or a Bot that stopped, leaves such a post. So when a post is
refused as busy, the Bot asks the helper which post waits (operation 4, suboperation 8), and the server, with resolve,
what became of it, and confirms that receipt. A welcome or a release post does not wait for that: the Bot asks the server
within its next rounds of upkeep, and makes the post again after it. The Bot uploads nothing for the post that waits, so
that one is shown once or never. It leaves a post alone that it is still making, and for 30 seconds one that the server
put off; a post it is asking about, it does not make again before the answer.

In a channel where the Bot posts nothing more, no post is refused. So the Bot also asks about the waiting posts of every
group, ten minutes after its start and then every ten minutes; not at the start, since its features take up their own
posts again then. It asks about one post at each maintenance tick and waits 5 seconds at most for the answer, since the
tick holds up the Bot's other work. When the server refuses to settle a post, a busy group waits 10 seconds before it asks
again, then twice as long each time, up to ten minutes. The Bot logs the refusal's code, and no id, once a day for each
post.

The server answers nothing about a group that the Bot is not in and has no access to. So when the Bot forgets a group (operation 27), the
helper deletes the text of a post that waits there and lists it no more. Whether the server took it stays open, so the
attempt is not closed and gets no successor. A receipt that comes after all, once the Bot is back, settles it.

### Atomic acceptance

Both databases persist a logical operation row keyed by installation/operation,
with immutable scope, current attempt, optional accepted attempt and state
active/accepted/uncertain. Attempt rows are keyed by installation/operation/attempt
with immutable predecessor, generation, epoch, class, ciphertext hash, fingerprint,
outcome and canonical receipt. Enforce one null-predecessor first attempt per
operation and one successor per nonnull predecessor with database uniqueness.
Acceptance and successor creation use compare-and-swap on the logical current
attempt and require no accepted attempt. A concurrent second branch cannot win.

Use the lock order generation → runtime → community → installation → user →
device → logical operation → MLS group. The runtime validity lock applies even
when authentication used a Bot device session. Re-read authority under these
locks. Community authorization writers share the actual community row fence;
epoch, sequence, membership and freeze writers must share the actual MLS group
row fence. An in-process mutex alone cannot serialize different server processes.
Policy and permission resolvers must read the transaction's repository, including
channel/member/role/overwrite/slowmode state. Sample one server receipt time after
locking for policy, franking, stored message and original response.

Message, sequence allocation, slowmode update, canonical receipt and logical
acceptance seal commit atomically. Notify only after a new acceptance, never on
replay. Resolve uses the same operation/attempt chain and group serialization.
If restore lost an entire operation, an outcome-2 row may retain an orphan
predecessor identifier without inventing its missing history. A conflicting
existing branch refuses and stays unresolved; unknown is never a valid successor
predecessor. Structural events retain 30 days. Compact send receipts for all
outcomes retain until installation removal, independently of message retention,
so delayed closed attempts cannot become acceptable. Removal revokes the identity
before deleting receipts. The ordinary human upload API remains unchanged.

## Role delegation and human moderation API

`moderate_members` is permission bit24; include it in known masks, role editors,
hierarchy checks and moderator-factor checks. It is community-scoped, not
channel-overwritable. Existing kick/ban/manage_messages permissions retain their
meanings. Owners and administrators are exempt from automatic moderation.

| Method and path | Auth | Request | Response |
| --- | --- | --- | --- |
| `PUT /v1/communities/{community}/bot/role-policy` | E, manage_roles | `[request_id, expected_revision, join_role|null, allowed_roles]` | `[revision]` |
| `PUT /v1/communities/{community}/bot/role-panels/{panel}` | E, manage_roles | `[request_id, expected_revision, channel_id, message_id, entries]` | `[revision]` |
| `DELETE /v1/communities/{community}/bot/role-panels/{panel}` | E, manage_roles | `[request_id, expected_revision]` | 204 |
| `PUT /v1/communities/{community}/bot/role-panels/{panel}/selection` | E, own member | `[request_id, expected_revision, selected_roles]` | `[revision, own_roles]` |
| `POST /v1/communities/{community}/bot/role-grants` | B | `[operation_id, member_id, source_kind, source_id, role_id, selected]` | 204 |
| `PUT /v1/communities/{community}/members/{member}/timeout` | E | `[request_id, expires]` | `[request_id, expires]` |
| `DELETE /v1/communities/{community}/members/{member}/timeout` | E, moderate_members | `[request_id]` | 204 |
| `GET /v1/communities/{community}/members/{member}/timeout` | E, own member or moderate_members | — | `[expires|null]` |
| `POST /v1/communities/{community}/members/{member}/warning` | E, moderate_members and actor outranks target | `[request_id]` | `[request_id, action_id, community_revision, accepted_at]` |
| `POST /v1/groups/{group}/moderation/removals` | E (a Bot session is refused 403) | `[proof_bstr, signature64]` | `[action_id, removal_revision]` |
| `GET /v1/bot-runtime/installations/{installation}/moderation/removals/{request}` | B, ready installation with removal capability | — | `[action_id,community_id,group_id,actor_user_id,actor_device_id,target_seq,removal_revision,accepted_at]`; authoritative accepted-action lookup for encrypted case attachment |
| `GET /v1/bot-runtime/installations/{installation}/moderation/file-removals/{request}` | B, ready installation with removal capability | — | the same eight elements for a removal of files (§ Removing files of a message) |
| `GET /v1/groups/{group}/moderation/removals?after=N&limit=L` | E, group access (a Bot session is refused 403) | — | `[removal_rows, next_revision]` |
| `POST /v1/groups/{group}/moderation/file-removals` | E (a Bot session is refused 403) | `[proof_bstr, signature64]` | `[action_id, revision]` (§ Removing files of a message) |
| `GET /v1/groups/{group}/moderation/file-removals?after=N&limit=L` | E, group access (a Bot session is refused 403) | — | `[file_removal_rows, next_revision]` (§ Removing files of a message) |

A removal acts in the channel the group is the text group of. The session's user
must be able to view that channel, with its overwrites applied (`09` § Permissions;
the owner and an administrator view every channel). A group whose channel the
caller cannot view, a group whose channel is gone and a caller who is not a member
of the community all answer `404 E_NOT_FOUND` with the body an unknown group gets,
before the proof is checked against the group or the session, so the route does not
reveal a private channel's group. The caller then needs `manage_messages` in that
channel, resolved with the channel's overwrites (`403 E_FORBIDDEN` otherwise): a
channel's deny removes it there and its allow grants it there. The rank rule is
the community's: the caller's highest role is strictly above the uploader's (the
owner is above every role, and a caller who holds no role is above nobody). The
view, the permission and the rank are checked under the community lock in the
transaction that accepts the removal.

Removal request IDs are idempotency keys. For a caller who can view the channel,
an exact accepted proof/signature replay returns its original receipt before
checking proof expiry, the permission or the rank. If no receipt exists and the
proof is outside its acceptance window, the server returns
`400 E_REMOVAL_PROOF_EXPIRED`; the signer may create a fresh proof with the same
request ID. Clients must preserve the exact proof after any unknown network
outcome and must not infer expiry from transport errors. With the query
`receipt_only=1` the route accepts nothing new: where it would go on to check the
expiry it answers `404 E_NOT_FOUND`.

A client reads the recovery feed in order and verifies each entry. Two kinds of fault
have two answers:

- The feed itself does not hold together: a page or a proof does not decode, a
  revision is skipped or repeated with other content, or a revision, a target or an
  acceptance time is out of range. The client fails closed. It cannot tell which
  removals it is missing, so it does not move its cursor and shows no messages of the
  channel.
- The entry names its target, but the client cannot verify who signed it, for any
  reason: the signer's user key is not pinned, the device list does not name the
  device with that key or says that it was added later or revoked earlier, the
  signature or the acceptance window does not check, or the proof names another group
  or community. The client applies the entry as an **unverified removal** and moves its
  cursor on.

Before a client judges the entries of a page, it reads the signed history of each
signer it has a trusted list of, from that list up to the newest one the instance
serves. It judges by the newest list that continues the trusted one, also when only
the older one would vouch for the signer. A request for that history that fails ends
the read before the entries, to be tried again; a history that does not continue the
trusted list changes nothing, and the client judges by the list it has.

A signer the client may still come to know is not one it cannot verify. While the
group's own backlog since the last connection is unread, or while the request for a
present member's device list fails for any reason, the client does not apply that signer's
entries as unverified. An answer that there is no such user or list is not a failure. The
client stops before the entry, shows no messages of the channel, as after any failed read
of the feed, and tries again.

A request for a signer's list or history that keeps failing has an end. Once the client
has tried for ten minutes for a signer in a group, it applies that signer's entries there
as unverified, also when an older list it has would vouch for the signer, and goes on to
do so until a request for the list is answered. It asks for the list again before each of
them, also while the backlog is unread; an answer ends this, and a later failure has its
own ten minutes. Entries applied so get a second look (below). So a
channel stays closed for ten minutes per signer and group, in practice 10 to 15, since
only a new try ends the wait. Time in which the backlog is unread is not meant to count,
but up to five minutes of each such gap can, for a signer whose user key is not pinned.

An unverified removal only hides its target. The message is not shown, found, pinned,
quoted, shared or delivered, whether it arrived before the entry or arrives after it.
The client wipes nothing on such an entry's word: it keeps the stored text and files,
does not delete its own uploaded blobs, and does not take the entry as the outcome of a
removal that is still waiting for one. It remembers that the removal is unverified and
tells the person that it could not check who removed the message. An entry whose target is
an edit, a delete, a taken back reaction or an unpin hides nothing: without that envelope
the older text, the message, the reaction or the pin would be back, so its effect stays,
and the client only remembers the entry as unverified. If a verified entry
for the same target follows, or the author's own delete does, that one applies in full:
the client then wipes the text it set aside of the message and of its edits. A delete
that does not count, for example one the instance dropped, ends nothing. The instance's
own `message.deleted`, or its deleted row in catch-up, wipes a hidden message like any
other; who removed it is still unknown. When it starts, a client does apply the author's own delete that an
older client stored for the hidden message without applying it.

A client says that a moderator removed a message only when it verified such an entry for
it itself, whichever came first, the entry or the author's delete. It stores that it did,
with the target. What an older client stored without it counts as not known. Without a
verified entry a client names nobody: it says that the message was deleted, or, while an
unverified entry hides it, that it could not check who removed it.

Verified says who signed the entry, not that they were allowed to remove the message: for
that the client has the instance's word. One case it sees itself. The remover must rank
above the author, so a client does not name a moderator for an entry that the message's
own sender signed. It removes the message as for any verified entry and says that it was
deleted. A moderator's entry for the same message, before it or after it, names one. A
client that got no more than the deleted row from the instance does not know the sender,
and says that a moderator removed the message.

**The second look.** An entry of either feed, of messages or of files, never stops hiding
because time has passed, and no choice of the reader, the community's owner or the
instance's operator ends it. After each good read of a feed that brought entries, and
after the first one of each connection, the client asks for the newest device list of
each signer of its stored unverified entries. It asks until it has an answer, a refusal
included, and then not again on that connection, unless it meets a later entry of the
signer without taking their list. When it has taken such an answer, or gets a signer's
list or their missing pinned key in another way, it judges their stored entries again,
once for each answer and group:

- An entry that **proves valid** applies as a verified one, in full.
- An entry that **proves invalid** hides nothing any more. That is one whose device the
  list names, and whose signature the listed key did not make. The message is back as it
  was, with the edits that came meanwhile, unless another entry still hides it or it was
  deleted for good since. The client remembers that the entry was refused, and a replay
  of it changes nothing.
- **Every other entry stays unverified**, since nothing proves that the person it names
  did not remove the message. A good signature by a device that the list calls revoked by
  the acceptance time, or added later, is one that only that device can have made, and
  the times in a list are written unchecked (`03` § Device list): undoing it would bring
  removed messages back to people who were away. A device that the list does not name
  proves nothing, since a newer list can drop a device instead of revoking it, and the
  client keeps no older ones. So a moderator's removals stay when their account is
  deleted or gets a new user key. A good signature on a proof for another place or time
  proves nothing against the signer either.

An answer that was not taken settles nothing, nor does a list that was taken before the
client met an entry of the signer without taking their list, nor an older list than the
newest one the client holds, nor any list while a changed user key of the signer waits
to be verified. An older list that would have vouched does not count, or a device revoked
as stolen could still remove messages. When a request gets no answer for now, or a commit
of the group is pending, the client looks again after a pause that starts at 5 seconds
and doubles up to five minutes. The second look closes no channel and withholds no files.
A copy that the archive or a member's shared history brought while the message was hidden
was skipped, and does not come by the second look; nor does a delivery to a Bot that was
withdrawn. A client from before this rule keeps such entries unverified.

Some text can outlast a deletion in the device's encrypted store. None of it is shown, but for
the known gaps named last.

- An edit names its message by the message's id, so an edit whose message was deleted
  before its id was stored here keeps its text. That is so when the instance deleted the
  message before the device had it, and when the archive brings its copy of a message
  that is already removed, since that copy is skipped whole. Such an edit never leaves the
  device: neither the archive nor shared history takes an edit whose message is not shown. A
  copy of one that came from the archive or from another member is removed once no restore is
  under way. One that came live stays, because the device cannot tell a removed message from
  one that is still to come.
- The local search index can keep single words of a deleted message until it is next filled
  anew. The app does that at each start and, while it runs, within about two hours, later while
  old messages are taken in. Hours in which the device slept count, so it is then done soon after
  the device wakes. The Bot stores no words (§ What the Bot keeps of its channels). A search does not find the
  message. The database's log can keep the message's text as it was; it is emptied each time the
  index has been filled.
- An edit that is itself waiting for its sender's device list keeps its text until the list
  comes, for good if it never does.
- A long post from the archive or from shared history, over 4,000 bytes, waits for the
  instance's attestation of its sender's account kind. The author's own delete names an id
  that is not stored while the post waits, so the text stays until the attestation comes,
  for good if it never does. If the attestation says that the sender is not a Bot, the post
  is dropped and never stored. If it says Bot, the post is stored, and a delete at least as
  trusted as the post applies in the same step. A deletion that names the message's `seq`
  (a verified removal, the instance's, or the archive's deletion entry) takes the waiting
  post at once.

Known gaps, both for a long post that waits. When the post comes from the archive and its author's
delete only from shared history, the delete is less trusted than the post and does not count (`06` § Archive,
"Merging"). The deleted post is then stored and shown. And when `message.deleted` names a post from
the archive while it waits, the device drops the waiting post and remembers the deletion, but does
not archive it, so the account's next device can store and show the post.

What waits, as in the last two points of the list, stays on the device: neither the archive nor shared
history reads it.

An instance that forges entries can therefore hide messages one by one, one entry for
each, and the client marks every message it hides so as unverified. Only an entry that
names a device of the person's newest list is ever proved forged. If one such entry closed the
channel, a single forged entry would hide all of its messages. The rule does not help an
instance to keep a removed message visible: for that it must withhold the newest
entries, which a client cannot detect, or break the feed, which closes the channel.

Clients judge the signer by the signed device list (`03` § Device list), not by the
instance's device record. So at acceptance the instance makes these comparisons
against the newest list it stores for the account: the first entry that names the
proof's `actor_device` must carry the `dsk_pub` that verifies the signature, with
`added_at <= accepted_at` and `revoked_at` null or `accepted_at < revoked_at`, where
`accepted_at` is the instance's own time that the feed carries. Otherwise, and when
the account has published no list, the answer is `400 E_INVALID_REQUEST` and nothing
is stored. The instance makes this check last, after the acceptance window. The
signature is verified strictly, as clients do: one that RFC 8032 verification alone
would take, with a public key or an `R` of small order, is `401 E_UNAUTHENTICATED`.

These checks do not cover every entry that a client cannot verify. The instance accepts
a removal that some clients apply only as an unverified removal, in these cases among
others:

- A list published after the acceptance changes the answer for a client that has not
  read the entry yet, for example with a `revoked_at` at or before `accepted_at`.
- The newest list drops an entry of an earlier list or changes its `dsk_pub`, instead
  of revoking the device. A client whose credential for the account is of that device
  goes on judging by the earlier list, which may not name the signer.
- The client has not pinned the signer's user key, or has pinned another one. The
  instance does not know what a client has pinned.
- The client's trusted list of the account is more than 1024 versions behind the newest
  one. It does not read a history that long.

Role lists have at most 100 unique ids and entries are `[role_id, emoji|null]`,
emoji at most32 UTF8 bytes. Configuring human must satisfy normal rank and
permission ceilings; privileged roles and roles above the ceiling are refused.
Panels must name an accepted bot-authored send receipt in that channel; spoofed
panels, deleted roles and inactive panels are inert, and so is a panel whose message
a moderator removed, whether retention pruned the message before the removal, after
it or not at all. A panel whose message was only pruned stays active. Human selection acts only
on the session user. In E2EE channels, the client submits an explicit
human-authenticated panel action only after the encrypted reaction upload is
accepted. The server binds its event sequence to the session device's accepted
application message, but cannot inspect the encrypted emoji plaintext; the API
action is constrained to the exact registered mapping and current self-role
policy. The bound message must be class 1, uploaded by the session's device in the
channel's open text group, and neither deleted nor removed. This holds for a reaction
and for its removal. Once retention has pruned the message (`02` § Retention), its
fingerprint row answers instead: it must show class 1, the session's device and, as
`uploader_user`, the session's user (the device's user when that is the all-zero id),
and an accepted moderator removal still refuses it. Accepted weakness: the
instance keeps no record of the author's own delete of a pruned message, so an event
deleted and then pruned is accepted, and a member can hold a self-role the panel offers
without a visible reaction on the panel. The instance keeps no order of panel actions
either: the last one it applies decides, whatever its event sequence. So a client keeps at
most one unanswered action for each emoji of a panel message, the one with the highest event
sequence of the group, and never sends an action before an older one of the same emoji is
answered or given up. It drops an action unsent once 24 hours have passed since the reaction was
accepted, so that an old choice does not undo a newer one.

Two conditions of a panel action pass by themselves and answer `503 E_UNAVAILABLE` with
`retry_after_ms`: the action takes a role and the panel's Bot is installed but not ready
(pending, enrolling, joining or in error; no instance sets the last one yet), or the
session's device, whose own accepted event the action names, has no leaf in the channel's
group although its user can view the channel and the device is neither revoked nor
quarantined, so it may join the group again. An action that gives a role back does not depend on the Bot's
state. Every `403 E_FORBIDDEN` is a refusal of the action as it stands, including for taking a
role from a Bot that was disabled or removed and for a member who can no longer view the
channel.

What a client does with a pending action after each answer:

- `204`, `404` and any other 4xx not named below: final. It drops the action.
- `403 E_FORBIDDEN`: final from this instance. A released instance also gives it for the two
  passing conditions above, and a client does not read the detail (`02` § Errors), so it may
  ask again after a reconnect and drops the action at the third such answer.
- `408`, `425`, `429`, `500`, `503` and any other 5xx, or no answer: it keeps the action and
  sends it again after a back-off of its own or `retry_after_ms`, whichever is longer. Once its
  back-offs are spent it sends it again slowly, and after a reconnect.
- `401`, `426`, `403 E_FACTOR_REQUIRED` and `403 E_PROVISIONAL_OUTSIDE_PAIRING`: about the session
  or the client, not the action. It keeps the action, sends no other one now, and tries again
  slowly and after a reconnect.

In every case the 24 hours above end the action.

Reaction grants use the authenticated session user, never the panel
author. Tracking independent sources preserves a manual grant when a panel
reaction is removed, including after the self-role approval is withdrawn. A
manual revocation clears relevant selection sources; new selection reevaluates
current policy. The bot never receives unrestricted manage_roles.

Action uses the structural-event moderation enum. Normal current permissions,
hierarchy and step-up apply; manual UI requests use the initiating human session.
The human warning endpoint above accepts no reason and stores none in plaintext;
the client seals the reason to the Bot afterwards, with operation 61.
Timeout defaults ten minutes for automation, maximum 28 days per request (more is
`400 E_INVALID_REQUEST`; the instance lets 60 seconds pass on top, for an app whose
clock is ahead). Expiry
is evaluated at request time without a cleanup dependency. Timeout blocks text,
reactions, edits and pins before encrypted class-1 shortcuts and on readable
routes; reading, DMs, voice, MLS/sync and self-deletion remain available. Private
music interactions are allowed when DJ authorization holds.

A timeout stands until its end or until it is lifted, whatever happens to the
membership: after a leave or a kick it runs on, and whoever joins again before its
end, by any way in, is in it at once. Somebody who left stands below every role, as
for a removal (§ Removing files of a message). Only the target's rank counts, not
that of who gave the timeout: any moderator who holds a role above the target's
can change or lift it, also when somebody senior to them gave it, and so any who
holds a role at all, once the person has left. The same routes read, change
and lift their timeout; `PUT` on somebody who is neither a member nor in a running
timeout is `404`. They are sent no `community_changed` for it, and the Bot hears of
the change when they come back. A ban ends a timeout, also that of somebody who had
left, and lifting the ban does not bring it back. Being handed the community ends
it, as nobody may lift the owner's. A timeout goes with the account, which gets no new
one, and with the community. An ended one is deleted by the instance's hourly sweep.

Evidence is an encrypted bot outbox item, keyed as operation 61 says. Attach details
only after matching a successful authoritative action record; forged/failed
requests cannot create completed cases. Default encrypted evidence retention90d,
no message excerpt. Structural rows never carry reason/excerpt. The bot checks
fresh view_audit_log authority before serving details. Destructive actions remain
available while the bot is offline.

Removal acceptance binds the proof to the authenticated actor/device and current
authority, then atomically writes proof/signature/action/revision/tombstone before
emitting the existing deletion wakeup. `removal_row = [revision, proof_bstr,
 signature64, accepted_at]`. The recovery feed retains markers independently of
evidence retention and includes targets a client has not downloaded. Clients sync
markers before publishing recovered timelines and exclude removed content from
late originals/edits, search, pins, replies and attachment previews. Expiry gates
new acceptance only, not interpretation of already accepted proofs.

Retention can prune the target about a minute after the last device acknowledged it
(`02` § Retention). Its removal is still accepted, under the same checks. The
instance reads the message and its author from the fingerprint row; there is no
message row left to make a tombstone of, and the rest is written and sent as above.
The author for the rank rule is the row's `uploader_user`, or the uploading device's
user when that is the all-zero id. A target with no fingerprint row, or whose author
is not known by either, is `404 E_NOT_FOUND`: a removal is never accepted without
the rank rule. A second removal of a message is `404 E_NOT_FOUND`, pruned or not
(an exact replay returns its receipt). The instance keeps no record that an author
deleted a message once that message is pruned, so it accepts a removal of one.
An author's `DELETE` reaches a device by the replayable `message.deleted` frame, and a
device that has not acknowledged the message also gets the tombstone on catch-up. A
device that acknowledged the message and then missed the frame gets neither: it still
shows the message until it reads the removal from the recovery feed.

### Removing files of a message

The two `file-removals` routes take and list signed file removals (§ Signed file removal). What this section says of
a message removal holds for them too: who sees the group, the permission and the rank, the order of the checks, the
replay and `receipt_only`, the refusal of a Bot, `E_REMOVAL_PROOF_EXPIRED`, a target that retention has pruned, and
the comparisons with the signed device list. The rest of this part is what differs.

**Acceptance.** The request body is at most 516 bytes; the instance reads at most 768. A `request_id` that this route has
accepted with another proof is `409 E_COMMIT_CONFLICT`. The request ids of the two kinds of removal live apart, since
their signed texts differ: an id used for a message removal is unused here. The target may be a message that is already
deleted or removed.

The files are checked after all of these, the device list included, in the same transaction. The instance looks for each
named file's reference in the group's channel (`09` § Blobs), pending or confirmed:

- The caller must outrank the target's author. Somebody who is no longer a member, or whose account is deleted, stands
  below everybody; a message removal ranks its target's author in the same way.
- A file whose uploader is not the author of the target is passed over: it stays, whatever the rank of its uploader. Both
  are users, not devices, and both come from the instance's own records of the target and of the upload; the request names
  neither. An uploader the instance has no record of is not the author. Without this rule somebody could post a message
  that names a file of a third person, whose id everybody in the channel can read, and a moderator who removes that message
  would delete the third person's file.
- A file without a reference there is passed over.
- If nothing is left, nothing is recorded. The answer is `403 E_NOT_UPLOADER` when a named file is somebody else's, and
  `404 E_NOT_FOUND` when no named file has a reference.
- A part of a history bundle (`06` § History bundle) goes by the same rules; its uploader is the member who shared it. So a
  moderator can remove it from a message of that member that names it, and it stays when somebody else's names it.
- Otherwise the instance deletes the references and writes the entry. From then on nobody can fetch the removed files
  through this channel, in whatever message they are named, until someone uploads the same bytes there again. The bytes
  follow the deletion rule of `09` § Blobs.

The instance cannot read the message, so it does not check that the message holds the files, only whose they are. The
entry carries the signed proof as it came, so it can name a file that the instance passed over. A client hides that one in
the target message like the others, and in no other message. A file that the message does not hold is hidden by no
client. A message can be the target of several file removals. The instance writes no structural event: none of its
moderation actions means the removal of a file.

The cost of the rule: a file that somebody uploaded from a second account and named in a message of the first stays on the
instance when that message is removed. No message shows it then, but whoever kept its key can fetch it until retention
takes it. The message itself can always be removed.

The instance does not refuse the same bytes when they are uploaded again. A client that has read the entry keeps them
removed from the message it names; an older client can open them there again. In a new message they are a file of that
message, which a moderator can remove again.

The instance has one copy of a file for a channel, and cannot know which messages show it. So a client signs no removal of a
file that another message by the same author, which it shows in the channel, still names. A message by anybody else does not
count: the file is the author's, and an app that names somebody else's cannot keep it that way. A message whose own entry
removed the file does not count either, and one that an unverified removal only hides does. For one file it says so, and a
repeat (below) of the target does not count, since the entry removes the file there too. Of a removed message's files it
leaves that one out for as long as the other message shows it, and the time it goes on asking (seven days in Dilla) starts
when no message holds the file any more. After `403 E_NOT_UPLOADER` it says that somebody else uploaded the file, so it
stays, and that the whole message can be removed; nothing is left to try. After a `404` a moderator can still remove the
whole message; the client says so, too.

**The feed.** Each group has a feed of file removals beside the recovery feed of message removals, with revisions of its
own that start at 1. A file removal changes nothing in the recovery feed. Each of `file_removal_rows` is
`[revision, proof_bstr, signature64, accepted_at]`, in revision order; `next_revision` is the last row's revision, or
`after` when there is none. `limit` is 1 to 250, and 100 without it. The instance returns fewer rows than `limit` only at
the end of the feed; such a page is how a client knows the end. After the commit the instance sends op 23
`files_removed` to the group (`02` § Gateway frames).

A client reads the feed on that frame, after each `ready`, and when a group becomes active on the device (joined, joined
again, or back after a resync). After a `ready` it reads the recovery feeds first; a file feed never holds up a message.
It has at most one read of a group's feed running; frames that arrive meanwhile cause one more read, together.

**What a client refuses.** The faults are those listed for the recovery feed above, in their two kinds, and what is said
there of a signer's history and of the wait for a signer's list holds here. A proof that breaks a rule of § Signed file
removal does not decode. This feed speaks only about files, so it only holds files up. Three things differ:

- Where the recovery feed closes the channel, this feed **withholds the files**: the client shows the channel's messages,
  and every file in them as one that could not be checked. That is so when the feed does not hold together and when it
  cannot be read.
- While the client waits for a signer's list, it withholds the files without saying that they could not be checked. A
  signer has one wait of ten minutes in a group, for both feeds.
- An unverified entry hides only the files that it removes (below).

A withheld file is not opened, saved or loaded, also from a copy the client fetched before, and its small picture is
not shown. Nothing is wiped. The client reads the feed again from its cursor, the last revision that was good: whenever
it reads the feed anyway (above), and by itself after a pause that starts at 5 seconds and doubles up to five minutes. A
failed read never shortens the pause, whatever caused it. The first read that reaches the end of the feed ends the
withholding.

The client withholds the files of a community channel until it has read that channel's feed once since the start and since
the group last became active, as it shows no messages there before it has read the recovery feed. What it knew before is
not enough, also while it is offline. It waits so, too, while it does not know the instance's `features`; without bit
`2` there is no feed to wait for. This wait is no fault, and the client does not say that the files could not be checked.
While it reads again after a reconnect, the files on the screen stay and no other file is loaded. Entries the client has
read keep their effect when the bit is gone.

**The second look** at unverified entries is the one of the recovery feed (above), by the same rule and at the same time. A
file whose entry proves invalid is shown and opened again, unless another entry removes it.

**What an entry does.** A **repeat** of a message is another type-0 envelope of the group with the same `msg_id`, whether
its `seq` is lower or higher, and whether the client holds it live, restored from the archive or shared by a member,
shown, hidden or deleted. An entry removes the files it names from the message at its `target_seq` and from every repeat
of it with the same sender: the `user_id` in the MLS credential, or for a restored or shared copy the sender that its
row names. The order in which the entry and the copies arrive does not matter. An entry removes nothing from any other
message, whoever sent it: it can name a file that the instance passed over, because somebody else uploaded it. While a
client does not hold the message at `target_seq`, the entry waits. A client that holds only a repeat goes on showing the
file's name and small picture there. A moderator who wants those gone removes the repeat as a message.

- Of a verified entry's file, the client shows only that a moderator removed it. It does not open the file, and it
  deletes the copies it fetched, unless another message it shows names the same file. A copy that a person saved
  elsewhere stays.
- Of an unverified entry's file, the client shows that it could not check who removed it. It does not open the file and
  wipes nothing. If a verified entry removes the same file later, that one applies in full.

The stored envelope does not change in either case, so it still holds the file's name, key and small picture. Without
them its commitment would no longer match (`04` § Franking), and the message could not be reported. The same envelope
goes into the account's archive and into history that a member shares. A file removal therefore takes the file from the
instance and from what clients show. It does not take the name, the key or the small picture from members who have the
message or are given it later. Removing the whole message keeps it out of history shared afterwards by a client that has
applied the removal. A report keeps what the reporter handed over. The client shows the name and small picture of a
removed file there only when the person asks for it.

**Older software.** Bit `2` of `features` (`09` § Instance) says that an instance has all of this.

| Which side is older | What happens |
| --- | --- |
| A client | It never asks for the feed and ignores op 23, an unknown opcode. The file's card and small picture stay, and it opens a copy it has fetched. Otherwise the file cannot be opened, until someone uploads the same bytes again. Its feed of message removals is as before. |
| The instance | The bit is not set. A client then offers no removal of a file and asks for no feed. |
| The Bot | It would end its connection on an opcode it does not know, so op 23 goes to no Bot connection. A Bot does not read this feed. |

## Native helper call-join operations

The local encrypted helper request envelope accepts operation codes 1 through 27.
Codes 19, 20 and 27 are private IPC operations, not Bot request operation codes:

- 19 `call_join_check`: payload `[call_group_id]`; checks a staged external call-group
  join against the native media-key and trust gate before the commit is posted.
- 20 `call_group_forget`: payload `[call_group_id]`; forgets the local MLS state of a call
  group, whatever state its row is in, so the same channel can be joined in a later call.
  Unlike 27 it refuses an unknown id; it also refuses a group that is not a call group.
- 27 `group_forget` (Bot v2): payload `[group_id]`; forgets the local MLS state of
  a text group of this installation's community, so a later Welcome can join it afresh. The Bot
  calls it for a group it was removed from, one whose channel is not a Bot channel or now names
  another group, one whose Welcome or resync was refused for good, and in the other cases
  § Bot channels and § The Bot's membership pass name. An unknown group is no error; a call
  group or another community's group is refused.

Installation reconciliation may retain local groups from calls that have ended.
A call-source `403 E_FORBIDDEN` or member-only `404 E_NOT_FOUND` leaves that
source unapplied and unacknowledged and permits unrelated installation
reconciliation to continue. It is not evidence of current call authority; a later
pass retries, and new playback still requires fresh call admission. A text-source
`403` is that group's own failure, like any other 4xx except `404 E_NOT_FOUND` (the group
is forgotten), a Bot channel's `410 E_PRUNED` (the Bot resyncs its leaf) and `429`: it is
reported and the pass goes on. A transport failure or a `5xx` ends the pass, unless the group is
taking its retry turn and another group has synced on that pass: then it is that
group's own too (§ Bot channels, The Bot's membership pass).

Call-group membership still follows the normal external-join sequence. A helper check
does not authorize a server request or mint media credentials; the server's current-leaf
gate remains in force.

### Immediate music controls

Pause (op 13) and skip (op 15) act on the current authorized queue under the
playback supervisor's state lock. Their required revision field is advisory;
clients may send 0 without first reading state. Playback advancement by the Bot
cannot cause a revision conflict for these controls. The Bot rechecks the live
call and DJ authority before applying them. Other queue mutations retain their
revision preconditions. Skip accepts an optional current item ID (32 lowercase
hex characters, nonzero), or an empty string for a visibly empty player. Under
the same state lock, a mismatched ID succeeds without advancing or writing the
queue and returns the current snapshot. Clients bind a skip to the item already
visible locally; concurrent presses or DJs targeting that item advance once.
Legacy requests with no argument remain unconditional. Immediate limiter
priority begins only after the initial CanUse and CanDJ checks pass.

A successful pause or skip may return a snapshot v1 in its response data instead
of the empty mutation receipt. The response revision must match the snapshot.
Clients use that authenticated snapshot directly; an empty receipt retains the
state-read fallback for Bots that do not return a snapshot with a control.
The production handler delegates durable reconciliation to the supervisor
without an additional handler or runtime state read. If a reload's resend
conflicts with the immutable durable request body, the client reconciles its
existing authenticated receipt; missing or failed receipt reads stay uncertain.
Provider startup runs outside the interaction drain and the supervisor state
lock, allowing controls to interrupt an in-progress start.

Snapshots that cannot fit all upcoming items within the 2400-byte response data
limit contain the largest queue prefix that fits, plus an optional slot 12 with
the total number of upcoming tracks. The stored queue is unchanged. Clients
expose that total and identify a partial queue listing; within one installation,
late snapshots cannot replace a newer authenticated revision.

## Vectors

`vectors/bot.json` is generated by `packages/protocol-vectors` and consumed by
Go `internal/bot/protocol`, Rust `dilla_core::bot`, and TypeScript client-core bot
codecs. Cases roundtrip canonical bytes; rejection cases include malformed types,
wrong context, expired mutations and noncanonical encodings. Pure validation is
not runtime authorization: enrollment, current permissions, account binding,
provider authentication and store atomicity have independent integration tests.
