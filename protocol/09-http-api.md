# 09 — HTTP API (non-delivery-service)

## Scope

This document is owned by `dillad`, not by the delivery-service contract. `02-delivery-service.md`
freezes with "DS API v1" at the end of W5; this document does **not** freeze then — it covers the
instance document and limits, accounts, devices, sessions, invites, auth ceremonies, communities and
content, rate limits and the `users.flags` bit layout, all of which stay editable as dillad grows.

The built-in community bot's installation, event, role, moderation, command, webhook and
provider-setup endpoints are specified in [10-community-bot.md](10-community-bot.md).

## Encoding

One body encoding: deterministic CBOR, fixed-position arrays, served and accepted as
`Content-Type: application/cbor` on every `/v1` request and response that has a body. A request
whose `Content-Type` is not `application/cbor` is `415`; a body that fails to decode as
deterministic CBOR is `400 E_INVALID_REQUEST`. Blob bodies are the one exception: raw octets,
`Content-Type: application/octet-stream`.

## Socket requests

From wire 6 the routes an identified session uses are request frames on its gateway connection
(op 59 request, op 60 response), not HTTP requests. This is the one place that says which routes
those are and which stay on HTTP. The rows in the sections below give each route's session class,
rate bucket, body shapes and refusals; their `socket` mark means the route has no HTTP form.

**The frame.** `request` is `[id, method, route, body, idem|null]` and `response` is `[id, status,
body]` (`02` § Gateway frames, ops 59 and 60). The instance runs the request through the same handler
chain an HTTP request would take, with the connection's own session in place of a header, and answers
by `id`, in any order. A connection has at most 64 requests in flight. A 65th, or one that would take
the connection's request and response bytes past 32 MiB, is answered `429 E_BUSY` at once and the client
queues it. A client whose socket is down queues its requests, keeps each mutation's `idem`, and sends
them in order after it reconnects. A connection that is not on wire 8 is answered `426 E_UPGRADE_REQUIRED`
to every request, and an `identify` or `POST /v1/sessions/negotiate` that offers only older wires is
refused with the same code (`07` § Versions).

**No REST form.** A moved route is not registered for HTTP: the instance answers `404` to one. The
route table lists only socket routes and the HTTP exceptions below, and every test drives the socket.

**What is on the socket.** The frame carries the method, the route with its query string, the CBOR
body and, for a mutation, an idempotency key; the response carries a status and the CBOR body, and no
headers.
The account area is `PATCH` and `DELETE /v1/accounts/me`, `PATCH /v1/accounts/me/presence`,
`POST /v1/accounts/me/presence/activity`, `GET` and `POST /v1/devices`, `PATCH` and
`DELETE /v1/devices/{device_id}`, `POST /v1/auth/password`, `POST /v1/auth/stepup` and its two
passkey legs, `POST /v1/auth/factors/remove` and `POST /v1/auth/recovery/codes`; the delivery
service's `GET /v1/devices/{device_id}/keypackage`, `GET /v1/welcomes` and
`DELETE /v1/welcomes/{welcome_id}` are socket routes too. So is the messaging area: every `/v1/groups/…` route (create, info, tree, handshakes, commit,
proposal, proposals, resync, fork-report, heal, heal-state, message, messages, cursor, the managed
Bot send and its receipts, the moderation removals of messages and of files), `/v1/dms`, `/v1/reports`, the readable channel routes (`POST`/`GET
/v1/channels/{id}/messages`, `PATCH`/`DELETE …/messages/{seq}`, `GET …/search`, `PUT …/read-state`),
the call routes (`POST /v1/channels/{id}/calls`, `GET /v1/channels/{id}/call`,
`GET /v1/communities/{id}/calls`, `DELETE /v1/calls/{call_id}`, `…/share`, `…/rtt`, `…/decline`,
`…/stats`), and the history requests (`GET /v1/history/requests`, `GET /v1/history/requests/{id}`,
`POST …/claim`, `POST …/done`; § History), and the soundboard's reference list and assets group id (`GET
/v1/communities/{id}/assets?kind=`, `GET /v1/communities/{id}/assets-group`, wire 8; § Server assets) and its edit list
(`GET /v1/communities/{id}/asset-edits?kind=0`). The blob routes
(`/v1/channels/{id}/blobs/…`) carry binary bodies above a frame and stay on HTTP, and so do the community asset body
routes (`/v1/communities/{id}/assets/{blob_id}`, its `…/confirm` and its `…/edit`). A message send's idempotency key derives from its message id and its ciphertext, so a
send written again after a reconnect to the same dillad process within four minutes of its first write
is answered from the instance's five-minute in-memory replay record and stores one message. Past four
minutes, or when the socket reaches another incarnation (another instance id, restore generation or
per-process `boot_id`, the last in `ready`; a restart changes it), the client does not write a mutation again:
it fails with `E_OUTCOME_UNKNOWN`, and the caller's own lost-answer handling (for a message, the catch-up that
proves whether the upload exists) decides. A graceful shutdown lets running requests finish and answer first.
The community area is socket-only too: communities (`/v1/communities`, `/v1/communities/{id}` and its
members, permissions, join, leave, owner, presence, AFK and `afk/settings`, channels, invites, bans, voice
moderation, member timeouts and warnings, roles, self-roles, role panels and the Bot join role), channels
(`/v1/channels/{id}`, its permissions, members and overwrites), `/v1/roles/{id}`, `DELETE /v1/invites/{id}`,
`/v1/admin/…` (audit, diagnostics, a blob purge and a user disable), the GIF picker (`GET /v1/communities/{id}/gifs`,
`…/gifs/key`, `…/gifs/rating`, `…/gifs/search`) and the human-facing Bot admin routes
(`/v1/communities/{community}/bot` and its profile, disable, restart, music-settings, command-status, actor
authority, join-role-grants, member episode, events and event ack, and the webhook admin routes under
`…/bot/webhooks`). The managed Bot's runtime routes under `/v1/bot-runtime/` are socket-only too, apart from its
enrollment: the runtime credential's `GET /v1/bot-runtime/installations`, `…/{installation}/claim`, `…/enroll` and
`…/status`, which run before and outside any device session, and the device session's `…/credential`, sent while the
installation is still enrolling, which the gateway does not admit. The retired `POST` and `DELETE
/v1/communities/{id}/afk` of web3.8 are not registered.

**Stays on HTTP, and why.** Four classes, each for one reason:

- *Before a session exists.* Sign-up and sign-in, the session ceremonies, the passkey, TOTP and
  recovery legs, device enrollment, and `POST /v1/gateway/ticket` (the one-time ticket a browser's
  socket upgrade spends). There is no socket yet to carry them.
- *Large binary bodies.* Blob upload and download (`/v1/channels/{id}/blobs/…`), the community
  asset body routes (`/v1/communities/{id}/assets/{blob_id}`, its `…/confirm` and its `…/edit`, § Server assets; the
  reference list, the edit list and `…/assets-group` are socket routes), GIF media bytes
  (`GET …/gifs/media/{gif_id}`), the webhook avatars the instance fetched (`GET
  /v1/communities/{community}/bot/webhook-avatars/{avatar_id}`) and the backup chunks
  (`/v1/backups/…`, bodies up to 4 MiB + 1 KiB, above the 197120-byte frame; their small index,
  `GET /v1/backups/index`, is a socket route). They stream, or are larger than a frame.
- *Unauthenticated or public.* `GET /v1/instance` and `/v1/instance/limits`, the invite preview
  `GET /i/{code}` and the invite landing (metered by client address), the web assets and the desktop
  downloads, `/healthz`, and incoming webhooks `POST /hooks/{webhook_id}/{secret}` (unauthenticated
  JSON; the secret in the path is the credential; metered by client address, network and webhook;
  `10` § Webhooks). They have no session to put on a socket.
- *What an owed account and a new device use before they have a socket.* `POST
  /v1/sessions/negotiate`, `DELETE /v1/devices/{device_id}/sessions`, the device lists, `GET` and
  `POST /v1/keypackages`, `GET /v1/accounts/me`, and the second-factor setup an owed account uses
  (the `F` allow-list). An owed account has no socket.

The managed Bot's enrollment routes (`GET /v1/bot-runtime/installations`, `…/claim`, `…/enroll`,
`…/status` and the device session's `…/credential`) also run before its gateway connection exists
(`10` § Bot connection and feed). Nothing a handler wrote to a response header (`X-Dilla-Generation`,
`Cache-Control`, `Retry-After`) reaches a socket client; the generation is the gateway's `ready`, and a
refusal that carried `Retry-After` carries `retry_after_ms` in its body.

## Identifiers

Path identifiers are 32 lowercase hex characters (`^[0-9a-f]{32}$`); `{blob_id}` is 64 lowercase
hex. Both are validated before the database or the filesystem is touched. A syntactically malformed
identifier is `400 E_INVALID_REQUEST`; a well-formed but unknown one is `404 E_NOT_FOUND`.

## Sessions

Session capability negotiation uses authenticated
`POST /v1/sessions/negotiate`, with request `[[wire_versions], [e2ee_versions],
[media_versions]]` and response `[wire,e2ee,media]`. Each offered list contains
1..8 distinct positive uints. The highest common versions are bound to this
bearer session. The instance supports wire 6 only: an offer whose highest wire is below 6 is `426
E_UPGRADE_REQUIRED`, and any other missing intersection is `400 E_VERSION`; neither changes anything.
Gateway identify/resume records its selected versions with the same binding.
Negotiation admits enrolled humans and live installation-bound bot sessions in
enrolling, joining or ready installation state. These bot sessions use enrolled
device scope 0 with `10`'s additional route restrictions; negotiating versions
does not grant installation or feature authority.
See `10`'s Session capability and compatibility section for bot upgrade gates;
request headers never establish negotiated capability.

Every endpoint in this document except the ones marked `—` or `R` requires a device session exactly as
`02-delivery-service.md`'s `§ Device sessions` defines: `Authorization: Bearer <token>` resolved to
a `sessions` row by `SHA-256(token)`; no cookie and therefore no CSRF surface on `/v1`. The `Auth`
column below uses these scopes:

| scope | meaning |
|---|---|
| `E` | an `enrolled` session |
| `P` | `pending` also accepted |
| `V` | `provisional` also accepted |
| `A` | an `enrolled` session whose user holds the instance-admin flag |
| `F` | an `enrolled` session whose account owes a second factor is also accepted |
| `B` | an enrolled managed-bot session bound to its live installation, account and device; additional phase/capability restrictions are in `10` |
| `R` | an operator-registered bot-runtime credential, distinct from device sessions and instance administration |
| `—` | no session required |

An account owes a second factor until it holds a confirmed TOTP secret or a passkey registered
for this instance's `rp_id` (`02` § Device sessions item 8, § Second factors). Every `E` route
not marked `E, F` answers such an account's sessions `403 E_FACTOR_REQUIRED`, as do the `E or V`
routes, for a `provisional` session too; the `P` routes admit it, and the gateway refuses it
(close `4003`). A table without an `Auth` column says its scope in the sentence
before it ("every route below is `E`").

## Accounts and devices

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/accounts` | — | `[code(tstr), username(tstr), display(tstr), umk_pub(bstr32), ssk_pub(bstr32), sig_umk_ssk(bstr64), password(tstr\|null), device(array)]` where `device = [device_id(bstr16), dsk_pub(bstr32), tier(uint), signer_tier(uint), credential(bstr)]`; a non-empty `password` has at least 12 characters (Unicode code points), else `400 E_INVALID_REQUEST` and nothing is stored | `[user_id(bstr16), device_id(bstr16), token(tstr), expires(uint)]` |
| `GET /v1/accounts/me` | E, F | — | `[user_id, username, display, kind, flags, created, presence_choice, status_msg, bio]` |
| `PATCH /v1/accounts/me/presence` | E | `[choice(uint)]` | `204`; choice: 1 Online, 2 Idle, 3 Do Not Disturb, 4 Invisible |
| `POST /v1/accounts/me/presence/activity` | E | — | `204`; refreshes this live device's activity time |
| `PATCH /v1/accounts/me` | E | `[display(tstr\|null), status_msg(tstr\|null), bio(tstr\|null)]` | `204`; a `null` leaves that field as it is and `""` clears it; `400` when a given field is refused, and then nothing is written (below) |
| `DELETE /v1/accounts/me` | E (step-up for deletion) | `[stepups([tstr])]`, at most 2 | `204`; the account is deleted (below). `403 E_FORBIDDEN` for the owner of a community and for a Bot's account, before the tokens are looked at; `403 E_STEP_UP` when the tokens do not prove enough and `403 E_FACTOR_TOO_NEW` when the factor is too new (§ Second factors); a refusal spends no token |
| `POST /v1/devices` | E | `[device_id, dsk_pub, tier, signer_tier, credential, nonce(bstr32), sig(bstr64)]` | `[device_id]`; `403 E_FORBIDDEN` when `sig` does not prove possession of `dsk_pub` (`02` § Device sessions item 7) and, `device cap reached`, at 8 live devices; `429 E_RATE_LIMITED` with `retry_after_ms` past 3 live rows created in the hour; it never evicts; `409 E_INVALID_REQUEST` when `device_id` exists or a live device of the user holds `dsk_pub` |
| `GET /v1/devices` | E | — | `[[device_id, tier, signer_tier, verified_at, revoked_at, last_seen, label\|null]]` |
| `PATCH /v1/devices/{device_id}` | E | `[label\|null]` | `204` names the device (null clears the name); the label is under the shared text rule below (NFC, trimmed, 1 to 64 characters, one line, no control, bidirectional or other invisible character), and the label is not part of the signed device list, so the server can see and change it; else `400 E_INVALID_REQUEST`; the device may be the caller's own or another live device of the same user; `404 E_NOT_FOUND` for another user's, an unknown or a removed (revoked) device; `403 E_FACTOR_REQUIRED` while the session owes a second factor; spends the device session's write bucket |
| `DELETE /v1/devices/{device_id}` | E | — | `204` for an unlisted row — revokes, deletes sessions, closes sockets; `409 E_INVALID_REQUEST` for a listed device (its `device_id` and `dsk_pub` in one unrevoked entry of the newest list), which is revoked by a signed device list, and for an unlisted row created less than 10 minutes ago unless the caller's session is that device's own; `404 E_NOT_FOUND` for another user's device |
| `PUT /v1/users/{user_id}/device-list` | E or P (own list only for P) | `[version(uint), blob(bstr), ssk_signature(bstr64), prev_hash(bstr32)]` | `204`; `400 E_INVALID_REQUEST` when `blob`'s outer elements disagree with the body or the list does not verify; `409 E_INVALID_REQUEST` when `version` is not the newest plus one or `prev_hash` does not chain |
| `GET /v1/users/{user_id}/device-list` | E or P (own list only for P) | — | `[version, blob, ssk_signature, prev_hash]`; on a wire-4 session `[version, blob, ssk_signature, prev_hash, attestation]`, the account-kind attestation of `03` § Account kind attestation (a `500 E_INTERNAL` when the instance cannot sign it, never a head without it); on a wire-6 session `[version, blob, ssk_signature, prev_hash, attestation, umk_pub(bstr32), ssk_pub(bstr32), sig_umk_ssk(bstr64)]`, the account's keys as registered (below); a tombstoned account's head is the four elements on every wire |
| `GET /v1/users/{user_id}/device-list?after=N` | E or P (own list only for P) | — | `[[version, blob, ssk_signature, prev_hash]]` of the stored versions greater than `N`, ascending, at most 64; `[]` when none; a malformed `N` is `400` |

For trust validation, the unpaged `GET /v1/users/{user_id}/device-list` supplies a signed
candidate head. Its first four elements are the history row the pages carry (the chain compares
those); a wire-4 head's fifth element, the account-kind attestation, is no part of the chain and is
handed to the core before the user's history is ingested. History pages after `N` contain at most 64 ascending versions; a page has no
authoritative head or `lastVersion`. If the candidate is the exact cached signed head, compare
its bytes and hash and skip paging; a lower version is rollback. Otherwise fetch from version 1
on first sight, or after the cached signed version, checking every signature, user, consecutive
version and `prev_hash`. Reject an empty or short page before the candidate, a gap, an extra
version, or final signed bytes/hash different from the candidate. Read the unpaged head again
after paging; if it changed, retry once within 1024 versions and 4 MiB total or leave the leaf
untrusted. A 403, 404 or malformed body also leaves it untrusted. A server that withholds all
newer history can freeze first-sight trust; the client cannot prove freshness from these routes.

On wire 6 (Bot v2 task 20b) the head's sixth to eighth elements are the account's `umk_pub`,
`ssk_pub` and `sig_umk_ssk` (`users`, as `POST /v1/accounts` or the Bot's enrolment registered
them). They carry no authority of their own: they let a member who shares no MLS group with the
community's Bot build the Bot's `device_list_push` (`[umk_pub, ssk_pub, sig_umk_ssk, history]`,
Bot v2 task 8) from the head and the history pages read from `after=0` (64 rows a page, within
the 1024-version and 4 MiB bounds above), and hand it to the core, which checks `sig_umk_ssk`
under the UMK and every list under the SSK and pins it only for an account the instance attested
as a Bot (trust on first sight; another UMK later is held until it is verified). The access rule
is the route's: an enrolled session reads any user's head, a pending session only its own. The
keys are no secret: every leaf credential and KeyPackage of the account carries them.

`POST /v1/accounts` is the sole exception to the device-session proof rule: it creates the device
and its first session in the same transaction, because the device's key is the one being
registered and there is no prior key to prove possession of. `POST /v1/devices` is not an
exception: `nonce` comes from `POST /v1/devices/{device_id}/sessions/challenge` for the new
`device_id`, and `sig` is the establish signature over it (`02` § Device sessions item 2's
preimage, purpose `0`) by the private half of the `dsk_pub` being registered.

The `credential` of the `device` sub-array is stored as sent (1 to 8192 bytes) after the instance
has verified it (both signatures over this `dsk_pub`, canonical CBOR) and bound it to the request:
it names this `device_id`, `tier` and `signer_tier`, the human kind, and the request's `umk_pub`,
`ssk_pub` and `sig_umk_ssk`; anything else is `400 E_INVALID_REQUEST`. `POST /v1/devices` binds its
credential the same way to the session's account: the account's own kind (`users.kind`), its
`umk_pub`, `ssk_pub` and `sig_umk_ssk`, this device, and a `user_id` that is the session's or the
zero placeholder (`02` § Roles, credential-kind rule). Because the instance mints `user_id` in this response,
a registering client cannot know it when it builds the credential: it sends the credential with
16 zero bytes as `user_id`, and after the response rebuilds its MLS credential with the minted
`user_id` without signing anything again (`sig_ssk_dev` does not cover `user_id` and
`sig_umk_ssk` covers `ssk_pub` only, `03` § Keys). Every leaf the device creates carries the
rebuilt credential; the placeholder never appears in a group.

A device created through a host login is registered by `POST /v1/devices/{device_id}/sessions`
with a registration array and assertion (`02` § Device sessions item 2). The establish body is at
most 8192 bytes and its credential at most 2048 bytes. Both that route and `POST /v1/devices`
keep at most 8 live devices per user and at most 3 live rows created per user in any hour (a live
first device counts; revoked and expired rows do not). For assertion registration neither limit
refuses while the user has an unlisted live row: past either, the oldest unlisted live row is
revoked, whatever its age, and the registration is admitted (`02` § Device sessions item 2); a cap
of 8 listed devices refuses with `403 E_FORBIDDEN`, and it never answers `429` for the per-user
rate. `POST /v1/devices` never evicts: past the cap it answers `403 E_FORBIDDEN` (`device cap
reached`) and past the rate `429 E_RATE_LIMITED` with `retry_after_ms`, since its enrolled caller
pays no host login and can free a slot itself, and an evicting route would let a stolen enrolled
session replace a recovering owner's new row. An unlisted row and its pending sessions expire after
24 hours. An owner with an enrolled session can also remove an unlisted row with
`DELETE /v1/devices/{device_id}` once the row is 10 minutes old; a younger one only its own session
removes (`409` otherwise), so a stolen enrolled session cannot cut a recovering owner's row before
the list `PUT` that names it. The `/v1/devices` routes spend the device session's read (`GET`)
and write (`POST`, `PATCH`, `DELETE`) buckets.

A device's `label` is the owner's own name for it. It is not part of the signed device list: the
instance stores it readable, like a display name, and could read or change it. `GET /v1/devices` returns it only to the owner, for the owner's own devices, so no other user ever
sees it. A client shows it with the first characters of the `device_id` beside it, the name isolated from the text
around it (`<bdi>`), and names a device by both wherever a person acts on it (removal); it treats the label as a
hint, never as a statement about which key the device holds.

**The text rule.** A display name (at sign-up, in `POST /v1/accounts`, and in `PATCH /v1/accounts/me`), a member `nick`, a
`status_msg` and a `bio` share one rule: valid UTF-8, NFC, counted in characters, trimmed of White_Space, and not only
whitespace or combining marks. A line break is refused except in a `bio` (where `\r\n` becomes `\n`). The rule refuses:
a control character; every Default_Ignorable_Code_Point (the bidi controls, the zero-width characters, the soft hyphen,
the Hangul fillers, variation selectors, tag characters, the invisible operators and the unassigned ones among them);
U+2028, U+2029, U+2800 and U+FFF9 to U+FFFB; an unassigned code point (General_Category Cn, noncharacters included), a
private-use one and a surrogate; and more than 8 combining marks in a row. Four things are kept by context: U+200C and
U+200D where RFC 5892 Appendix A.1 and A.2 allow them (after a virama; a ZWNJ between joining letters, so Persian, Kurdish
and Sinhala text keeps working; a ZWJ joining two emoji, which are an Extended_Pictographic with an emoji presentation),
U+FE0E and U+FE0F directly after an Emoji code point, U+180B to U+180D and U+180F directly after a Mongolian letter, and
the three RGI emoji tag sequences (the England, Scotland and Wales flags). Every character property comes from the tables
of one Unicode version (17.0.0), generated by `scripts/gen-profile-text-tables.mjs` from pinned inputs, so a client agrees
with the instance whatever its own Unicode version. Only a new or changed text is checked: **a display name stored before
this rule is kept as it is** and still reads back, and a client may change any other field without sending it.

`PATCH /v1/accounts/me` writes the profile (EOD E6; schema 22, migration `00022_profile`). `display`
is at most 64 characters, `status_msg` at most 190 and one line, `bio` at most 500 with line breaks. Each given field is
checked by the text rule before anything is written, and one `UPDATE` writes only the fields given, so
two devices that change different fields do not lose each other's edit. The route spends the device session's write bucket
like the presence writes. The server stores the text **readable**, like the display
name: it is not end-to-end encrypted, and anyone who shares a community with the account reads it. The profile picture
is not here: it is end-to-end encrypted and travels as user avatar references (below). `GET /v1/accounts/me` and each row of the member list answer `status_msg` and `bio` as the last two elements (`""`
when unset). A client written for the seven-element `me` row or the seven-element member row reads the extra elements as absent.

`DELETE /v1/accounts/me` does this in one transaction: it empties the profile and keeps the `username` taken, disables
the account, revokes every device, ends every session, takes the person out of every community, and deletes the
password, the authenticator secret, the backup codes, the passkeys and the OIDC identity. After the answer the
connection that carried the request closes like every other of the account. The other members of its communities get op
54, and a Remove of each device is proposed to every text, call and assets group it was in, direct messages included. An
owner hands each community over or deletes it first.

The same transaction deletes the record of sign-ins with their addresses, the read positions and the presence, empties the
names of the devices, and revokes the person's open invites that make an instance admin.

**What stays after a deletion:**

| What | Why, and who can see it |
|---|---|
| The account's row: its id, its username and when it was deleted | Nobody else can take the name and pass for the person |
| Messages, in communities and in direct messages | They belong to the conversation. An encrypted message stays readable for those who hold its key; the instance keeps who sent it and when. The other people in a direct message keep it, with the deleted account among its members |
| Files, sounds and emoji sent or uploaded | As the messages they came with. Somebody who may remove them still can |
| The encrypted backups | The instance cannot read them, and nobody can sign in to fetch them |
| The devices, without their names: each one's id, public key, times and when it was revoked. And the account's signed device lists, which stay readable | What the devices signed must still check: a removal, a sound |
| Bans, warnings, and that a moderator muted the person in voice, with what a moderator wrote about the person | The community's record of what was done to a member. A timeout and the person's own channel overwrites go with the account, also where the person was no member any more |
| Reports the person made, and the audit log | The record of who reported or decided something. An audit row about a report no longer names the person as the one it was about |
| Reports about a message the person wrote, with the person as its author | Still withheld from that account; deleted 90 days after the report is closed, as every report |
| The edits of sounds the person made, with the editor | As the sounds themselves |
| Invites the person made, except those that make an instance admin | They belong to the community, as after a kick |
| Requests for older messages: who asked, who answered and when | No content is in them |
| Which encrypted groups the devices were in, and the handshakes they sent there | The group needs them until the devices are out, and keeps them as its history |
| That the Bot gave the person a role for joining | Nothing reads it any more |
| The person as the owner of a community, when the operator deleted an owner | A community always has an owner in the database |

**In the encrypted groups** three things happen one after the other:

1. From the deletion on the instance opens no session for the account's devices and answers none of their requests. A
   connection that is still open gets new messages until it is closed: `DELETE /v1/accounts/me` closes the account's
   connections right after its answer. After `dillad admin user delete`, a process of its own, they close within one
   heartbeat interval.
2. The instance proposes the `Remove`s. `DELETE /v1/accounts/me` proposes them at once. After `dillad admin user delete`
   the instance's sweep does. It runs every minute and begins with the groups of deleted accounts, at most 32 of them a
   minute, so it comes to the groups of one person in its first run or, with more than 32, in the next ones. The hourly
   pass that finishes deleted accounts proposes what is still missing, also for an account that an earlier version
   deleted. A group that has to heal first waits for that. Until the proposal the group takes messages as before.
3. A member commits, which needs one of the group's members online. From the proposal until the commit the group takes
   no new messages (`02` invariant 5). In a `text` group a proposal is void after 24 hours, which lifts that stop until
   the sweep proposes the `Remove` again (`02` invariant 6).

What is sent before the commit is sent under a key that the deleted account's devices hold. They could read it if they
got it: from the connection of step 1, or from an instance that does not keep to this. What is sent after the commit
they cannot read.

The profile picture is served to nobody from the deletion on. Its file is not part of the transaction: an hourly pass drops the
reference, and the file goes after `blobs.gc_grace` (§ Profile pictures). Copies on other people's devices stay there.

A backup that the operator made of the instance holds the account as it was then, and restoring one from before the
deletion brings the account back.

`blob` is the full six-element signed list of `03` § Device list. The instance verifies it and acts
on its revocations (`02` § Device sessions item 6).

### Profile pictures

Wire 9. A user's profile picture is a sealed blob (`04`, asset kind 2) published by a **user avatar
reference**, which belongs to the user rather than to a channel or a community. The key and the picture
metadata never reach the instance: they travel in signed records (`04`). Every route is `E`. The body
routes stay on HTTP, as the asset bodies do; the reference list is a socket route. Bodies are raw octets
as in § Blobs, which the routes follow (the headers, the hash, `Range`) unless stated here.

| Method and path | Request | Response | Who |
|---|---|---|---|
| `PUT /v1/accounts/me/avatar/{blob_id}` | the ciphertext | `201 [blob_id(bstr32), size(uint)]` new, `200` already present; `413 E_TOO_LARGE` over 3 145 728 bytes; `409 E_ASSET_LIMIT` at two live references; `422 E_INVALID_REQUEST` on a hash mismatch; `403 E_FORBIDDEN` for a Bot account | the caller, for themselves |
| `POST /v1/accounts/me/avatar/{blob_id}/confirm` | — | `204`; `404` when the caller holds no such reference; `403 E_FORBIDDEN` for a Bot account | the caller |
| `DELETE /v1/accounts/me/avatar/{blob_id}` | — | `204`, also when already gone; `403 E_FORBIDDEN` for a Bot account | the caller |
| `GET /v1/users/{user_id}/avatar` | — | `200 [[blob_id(bstr32), confirmed_ts(uint), created_ts(uint)]]`, sorted by `confirmed_ts` then `blob_id` | the read rule |
| `GET /v1/users/{user_id}/avatar/{blob_id}` | — | `200` the ciphertext, `206` for `Range` | the read rule |
| `HEAD /v1/users/{user_id}/avatar/{blob_id}` | — | as `GET`, no body | the read rule |

- **Caps.** A ciphertext of at most 3 145 728 bytes, checked on `Content-Length` before the body is
  read and on the bytes read, and at most **2** live references per user, pending or confirmed (the
  current picture and the one replacing it): the third `PUT` is `409 E_ASSET_LIMIT`. The count and the
  insert happen under the user's lock, so two racing uploads cannot both take the last place. The bytes
  count against `blobs.quota_bytes_per_user` and spend the upload-rate budget, as an attachment does.
- **Pending and confirmed.** The owner confirms before sending the record; an unconfirmed reference
  expires after `blobs.pending_ttl`. `confirmed_ts` and `created_ts` are the instance's times of the
  confirm and the `PUT`.
- **The read rule**, checked on every read: the owner always reads their own. Anyone else reads when
  they are not a Bot account, the owner's account is neither deleted nor disabled, and they share with
  the owner a live community or a live DM **in which the owner has posted at least once**. Anyone can
  open a DM with a user id they know (`POST /v1/dms`), so an open DM alone admits nobody, and neither
  does a DM only the requester posted in. A post is an accepted class-0 upload (§ Upload class of `02`)
  into the DM's text group by one of the owner's sessions, as its message fingerprint records; the
  fingerprint outlives the ciphertext, so retention does not end the admission. A client therefore sends
  its own avatar record into a DM as class 1, which does not count. Everything else is
  `404 E_NOT_FOUND`, the same body as for a user that does not exist, so a refusal does not reveal
  whether a picture exists. Every refusal of a reader who shares nothing, or of a Bot, makes the same
  reads whether the owner exists or not.
- **The list** holds the confirmed references only. The owner's own list holds their pending references
  too, first, with `confirmed_ts` `0`, so a device can delete one a crashed upload left instead of
  waiting for the sweeper. A reader the rule admits who would see an empty list gets the same `404`:
  no picture and no right to see one look alike. `GET …/avatar/{blob_id}` of a pending reference is
  `404` to everyone but the owner.
- **Change notice.** After an accepted confirm or delete the instance sends op 54 `community_changed`
  for every live community the owner is in, to its members, so they re-read the owner's list. The frame
  names only the community. A DM gets no notice: there the record itself is the prompt.
- **GC.** Deleting removes the reference, not the bytes; when the last reference to a blob goes, the
  instance marks it unreferenced and unlinks it after `blobs.gc_grace`. The references of a deleted or
  disabled account are dropped by the next sweep. A deleted account's references stop counting against
  any quota at once.

## Sessions endpoints

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/devices/{device_id}/sessions/challenge` | — | `[]` | `201 [nonce(bstr32), expires(uint)]` |
| `POST /v1/devices/{device_id}/sessions` | — | `[nonce, purpose, sig, registration\|credential\|null, login\|null]` | `201 [token, scope, user_id, device_id, expires, idle_expires, generation]` |
| `DELETE /v1/devices/{device_id}/sessions` | E, F | — | `204` (all sessions of that device, sockets closed); `409 E_INVALID_REQUEST` for another device's unlisted row created less than 10 minutes ago; `404 E_NOT_FOUND` for another user's device; spends the device session's write bucket (`429 E_RATE_LIMITED`) |
| `POST /v1/gateway/ticket` | E | `[]` | `201 [ticket(tstr), expires(uint)]` — single use, 30 s |
| `POST /v1/sessions/negotiate` | E | `[[wire_versions], [e2ee_versions], [media_versions]]` | `[wire,e2ee,media]`; highest common versions persisted on this bearer session |

The full session issuance and lifetime rules — scopes, lifetimes, revocation — are
`02-delivery-service.md`'s `§ Device sessions`; this table only locates the routes.
`DELETE /v1/devices/{device_id}/sessions` keeps the grace of the key-less
`DELETE /v1/devices/{device_id}`: another device's sessions of an unlisted row younger than 10
minutes are not removed (`409`), and the caller's own device always is. Without it a stolen enrolled
session polling `GET /v1/devices` cut a recovering owner's pending session on sight, before the list
`PUT` that names the new row. A listed device's sessions, and an unlisted row's after 10 minutes,
are removed by any enrolled session of the user. A client whose own list is unpublished accepts a
`pending` answer when it re-establishes after such a cut; a second `401` on the list `PUT` is the
row's eviction, not a revocation.
An assertion registration with a native `tier` or `signer_tier` is `400 E_INVALID_REQUEST`:
assertion registration is for browser devices; `03`'s pairing ceremony is the native path.

## Community bot installation

These routes are the installation subset of `10-community-bot.md`. That document
defines the tuples, phase transitions, idempotent receipts, capability approval
and recovery semantics. Human and bot device sessions require negotiated wire 6;
runtime credentials use the explicit wire 6 provisioning contract. An ordinary
human bearer cannot call an `R` route, and a runtime credential grants no general
instance-admin authority. A `B` endpoint still applies enrolled-session middleware
before checking its managed-bot binding; it is not an exception for humans who owe
a second factor.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `GET /v1/communities/{community}/bot/command-status` | E (human, current community member, wire v3) | — | `null` when no active installation; otherwise `[1,installation_id,bot_user_id|null,state,revision]`; no-store; omits configuration, capabilities and credentials |
| `GET /v1/communities/{community}/bot` | E (human, manage_community) | — | installation or 404 |
| `GET /v1/communities/{community}/bot/webhook-avatars/{avatar_id}` | E (community member), HTTP | — | `200 image/png`, a webhook avatar the instance fetched and re-encoded (`10` § Webhooks); `nosniff`, `Cache-Control: private`; 404 for a non-member or an avatar not cached |
| `PATCH /v1/communities/{community}/bot/profile` | E (human, manage_community, wire v3) | `[display_name]` | `[normalized_display_name]`; changes only the installed bot account's display name and not its handle |
| `PUT /v1/communities/{community}/bot` | E (human, manage_community and capability approval) | `[request_id,expected_revision\|null,capabilities,step_up]` | installation; 201 new, 200 existing. Without `v=2` only bits 0–7 may be sent and Polls/Reminders (bits 8, 9) keep their value, both on for a new installation (10-community-bot.md) |
| `POST /v1/communities/{community}/bot/disable` | E (human, manage_community) | `[request_id,expected_revision]` | installation |
| `DELETE /v1/communities/{community}/bot` | E (human, manage_community) | `[request_id,expected_revision]` | 204 |
| `POST /v1/communities/{community}/bot/restart` | E (human, manage_community, wire v3) | `[installation_id]` | `[restart_requested,restart_handled]`; coalesces while a request is pending; audited (protocol/10 § Restart) |
| `PUT /v1/communities/{community}/bot/music-settings` | E (human, manage_community, wire v3) | `[installation_id,volume,idle_minutes]` | widened installation; volume 25/50/75/100, idle 5/15/30 minutes |
| `GET /v1/bot-runtime/installations` | R | — | `[installations]`; at most 100, after cursor is an installation id; `v=2` returns the widened installation; `removed=1` returns instead `[installation_id, removed_at]` of the runtime's installations that cannot come back (protocol/10) |
| `PUT /v1/bot-runtime/installations/{installation}/status` | R (owning runtime) | `[version\|null,restart_handled]` | 204 |
| `POST /v1/bot-runtime/installations/{installation}/claim` | R | `[request_id]` | `[installation,claim_id,claim_expires]` |
| `POST /v1/bot-runtime/installations/{installation}/enroll` | R | `[request_id,claim_id,umk_pub,ssk_pub,sig_umk_ssk,device]` | `[bot_user,bot_device,username]`; no bearer token |
| `PUT /v1/bot-runtime/installations/{installation}/credential` | B (enrolling; completed retries in joining/ready) | `[request_id,expected_revision,credential]` | installation |
| `POST /v1/bot-runtime/installations/{installation}/ready` | B (joining; completed retry in ready) | `[request_id,expected_revision]` | installation |
| `POST /v1/bot-runtime/installations/{installation}/keypackages` | B (joining/ready) | `[operation_id,expected_generation,upload_body]` | `201 [count]` |
| `GET /v1/bot-runtime/installations/{installation}/keypackages` | B (joining/ready) | — | `[generation,server_time,ordinary_active_count,has_current_fallback]` |
| `GET /v1/bot-runtime/installations/{installation}/keypackages/{operation}` | B (joining/ready) | — | `[expected_generation,upload_sha256,count]` or 404 |
| `POST /v1/bot-runtime/installations/{installation}/groups` | B (joining/ready) | `[operation_id,expected_generation,registration_body]` | `201` new / `200` exact replay: registration receipt |
| `GET /v1/bot-runtime/installations/{installation}/groups/{operation}` | B (joining/ready) | — | registration receipt or 404 |
| `GET /v1/bot-runtime/installations/{installation}/moderation/removals/{request}` | B (ready, removal capability, owning installation) | — | `[action_id,community_id,group_id,actor_user_id,actor_device_id,target_seq,removal_revision,accepted_at]`; accepted signed removal only; a removal in another community is `404 E_NOT_FOUND`, as an unused id is |
| `GET /v1/bot-runtime/installations/{installation}/moderation/file-removals/{request}` | B (ready, removal capability, owning installation) | — | the same eight elements and refusals for an accepted signed removal of files; the revision is that of the feed of file removals |

Bot v2 removed the private kind-3 interaction groups with their admission, context,
synchronization and heal routes, the AutoModeration grant routes and the Bot's automatic
moderation action route (`10`, Retired v1 surfaces). Members reach the Bot through sealed
commands. The server holds no kind-3 group and refuses a kind-3 registration.

Managed Bots use this scoped publication route, with the durable retry and
generation rules in `10`; their generic `POST /v1/keypackages` is refused. Human
publication is unchanged. Receipts prove historical acceptance, not current
directory availability, and remain subject to current installation authority.
The collection GET is a read-only current inventory snapshot with server Unix
time in seconds; it never consumes a package. Its fallback flag is uint 0 or 1.
A human device reads its own directory with `GET /v1/keypackages` (`02`), `[ordinary_active_count, has_current_fallback]`, the
same count and the same uint 0 or 1 flag, without the generation and the clock.

Managed Bots register groups only through the installation-scoped routes above;
their generic `POST /v1/groups` is refused with `403 E_FORBIDDEN`. Bot
registration keeps its three-field outer tuple. Human group
registration and its four-field CBOR tuple remain unchanged. `registration_body`
is a bstr of at most 65,505 bytes (the whole CBOR request is capped at 64 KiB)
containing the exact deterministic-CBOR encoding of
`[group_id(bstr16),binding(bstr),group_info(bstr),ratchet_tree(bstr)]`; the
server strictly decodes and validates it without reconstructing its bytes.
`operation_id` is a nonzero bstr16 and `expected_generation` is a uint no greater
than signed-int64 max. A fresh request is accepted only when that generation is
current; mismatch is `409 E_INVALID_REQUEST` (`expected_generation is stale`)
and writes nothing. New acceptance is
`201 [operation_id,group_id,registration_sha256,accepted_generation,
initial_epoch,next_seq]`. The hash is
`SHA-256(ASCII("dilla bot group registration v1") || 0x00 || registration_body)`.
`next_seq` is the exact initial registration response value (1), and
`initial_epoch` is the registered GroupInfo epoch. The acceptance receipt and
group row, public MLS state and initial member rows commit atomically.

The durable receipt is scoped by installation and operation and binds user,
device, community, group, body hash, acceptance generation, initial epoch and
`next_seq`. A matching retry returns `200` with the original six-field receipt,
even after later epochs or generation changes. Reuse with another group, body or
expected generation is `409 E_INVALID_REQUEST`; a different operation colliding
with a registered group is `409 E_GROUP_EXISTS`, without group metadata. Receipt
lookup requires the current B session to match the path installation and returns
the same receipt or `404 E_NOT_FOUND`; another installation's receipt is
indistinguishable from absence. Receipt lookup and historical replay require a
live installation-bound session in joining or ready state. Receipts survive
disablement and normal backup/restore and are not deleted when an installation
is disabled.

Before native group creation, the Go coordinator durably stores the operation id
and original `expected_generation`; retries reuse that generation, never a host
clock or newly sampled generation. It also retains the exact canonical
registration-body bytes returned by the native intent. After restart, the
coordinator compares the receipt's operation, group, expected/accepted
generation and body hash with that intent before calling
`bot_group_registered(operation_id,group_id,next_seq)`. Absence is conclusive
nonacceptance only when the original generation is still current, the group id
has no registered row, and managed bots have no alternate registration path. If
generation has changed, absence is `unknown`: pause that group and retain the
intent for reconciliation. A retry's stale-generation refusal does not resolve
the earlier ambiguous request. Never infer discard or create a replacement group
from a missing receipt after restore.

Managed Bot sends use the attempt and recovery contract in `10`:

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/groups/{group}/bot/messages` | B | `[operation_id,attempt_id,predecessor_attempt_id\|null,expected_generation,epoch,private_message,class]` | twelve-field send receipt |
| `GET /v1/communities/{community}/bot/receipts/{operation}?attempt=ID` | B | — | send receipt or 404 |
| `POST /v1/communities/{community}/bot/receipts/{operation}/resolve` | B | `[attempt_id,predecessor_attempt_id\|null,group_id,expected_generation,epoch,class,ciphertext_sha256]` | send receipt |

These routes require current managed identity and group access. New acceptance
also requires current send permission. Recovery returns historical acceptance,
durable nonacceptance or uncertainty after restore; a missing receipt alone never
permits another ciphertext. The existing human message upload API is unchanged.

## Community bot runtime and human-facing routes

These additional routes are mounted by `dillad`; the event, moderation-removal
and role delegation semantics are specified in `10-community-bot.md`. `B`
requires a live installation-bound managed-bot session and the route's phase,
community and capability checks. `E` requires an enrolled human session; listed
permission checks still apply.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `GET /v1/communities/{community}/bot/actors/{actor}/authority` | B (ready) | — | `[effective_permission_bits, is_owner(uint), is_administrator(uint)]`; 404 if the community, installation or actor is absent |
| `GET /v1/communities/{community}/bot/actors/{actor}/channels/{channel}/authority` | B (ready, channel visible to bot) | — | `[community_id,actor_id,channel_id,effective_permission_bits]` for the current human member; 403/404 if installation, membership or visibility checks fail; no-store |
| `PUT /v1/bot-runtime/communities/{community}/catalog` | B (ready, path community) | the command catalog (`10` § Command catalog, command key and Bot channels) | `[revision]`; a changed catalog is pushed as gateway op 61 to each connected member, filtered for that member |
| `PUT /v1/bot-runtime/communities/{community}/command-key` | B (ready, path community) | the signed command-key publication | `204`; `403` unless the installation's listed, unrevoked device signed it; `400` for another community or a `not_after` past or more than 8 days ahead; a new `key_id` bumps the catalog revision and pushes op 61 |
| `POST /v1/bot-runtime/communities/{community}/release-posts` | B (ready, path community), socket | `[channel_id(bstr16), tag(tstr, 1 to 64 bytes), event(uint 0 published, 1 running)]`, optionally followed by `outcome(uint 0 posted, 1 given_up)`; a missing outcome is `0` (`10` § Release posts) | `204`; stamps the pending release post posted, or retires it as given up without a stamp, so the Bot feed stops sending it as kind 12; idempotent: a repeat, or a post that is not pending, is also `204`; `400` for another shape; `403` for any other session |
| `GET /v1/communities/{community}/releases` | E (any member), socket | — | `[enabled(uint), channel_id(bstr16\|null), availability(uint 0 available, 1 no Bot or feed off, 2 Bot not installed and ready)]` (`10` § Release posts); `channel_id` is null when none was chosen, it is deleted, or the caller cannot view it; `404` for a non-member |
| `PUT /v1/communities/{community}/releases` | E (a human member with the rights `10` lists), socket, audited | `[enabled(uint), channel_id(bstr16\|null)]` | `204`; turning it on needs availability 0 (else `409 E_RELEASES_UNAVAILABLE`), marks and locks the channel (or creates one named `releases` when `channel_id` is null and none is live), queues the newest server and desktop release posts and sends op 54; turning it off sets enabled to 0 only |
| `POST /v1/bot-runtime/replies` | B (ready, own community) | `[device_id, request_id, seq, sealed, final]` (`10` § Sealed request, § Reply and § State hints) | `204`; gateway op 62 to that device only; `404` unless that device sent the request into the Bot's community in the last five minutes; `413 E_TOO_LARGE` past 16 replies or 256 KiB for the request; metered in the Bot device's `bot_reply` bucket (200/s, burst 400) |
| `POST /v1/bot-runtime/state-hints` | B (ready, own community) | `[scope_kind, scope_id]` | `[revision]`; gateway op 63 to the scope's audience only; `404` for a scope outside the Bot's community or a channel that is not a Bot channel |
| `PUT /v1/bot-runtime/health` | B (ready, own community), socket | `[probe_ok(0\|1), probe_at, queue_depth, oldest_wait_ms, music_start_p95_ms, failing_since\|null]`, then optionally `failed_commands` and `stored_text_kept(0\|1)` (`10` § Health) | `204`; `400` for another shape |
| `POST /v1/groups/{group}/moderation/removals` | E (a Bot is refused 403) | `[proof_bstr, signature64]` | `[action_id, removal_revision]`, also for a message that retention has pruned; `403 E_FORBIDDEN` without `manage_messages` in the channel or when the author does not rank below the caller; `404 E_NOT_FOUND` for a channel the caller cannot view, a message already deleted or removed, one the instance holds no record of and one whose author is no longer known; `400 E_REMOVAL_PROOF_EXPIRED` for a proof outside its acceptance window; `400 E_INVALID_REQUEST` when the caller's newest signed device list does not name the device, with its key, as valid at the acceptance time; `401 E_UNAUTHENTICATED` for a signature that does not verify, or whose public key or `R` has small order (`10` § Role delegation and human moderation API) |
| `GET /v1/groups/{group}/moderation/removals?after=N&limit=L` | E (a Bot is refused 403) | — | `[removal_rows, next_revision]` |
| `POST /v1/groups/{group}/moderation/file-removals` | E (a Bot is refused 403) | `[proof_bstr, signature64]` | `[action_id, revision]`; the refusals of `POST …/moderation/removals`, but the message may already be deleted or removed; a file that somebody other than the message's author uploaded stays; also `403 E_NOT_UPLOADER` when the channel references only such files, `404 E_NOT_FOUND` when the channel references none of the files, and `409 E_COMMIT_CONFLICT` for a `request_id` accepted with another proof (`10` § Removing files of a message) |
| `GET /v1/groups/{group}/moderation/file-removals?after=N&limit=L` | E (a Bot is refused 403) | — | `[file_removal_rows, next_revision]` (`10` § Removing files of a message) |
| `GET /v1/communities/{id}/self-roles` | E (community member) | — | `[[role_id, role_name, position, selected(uint)]]` |
| `PUT /v1/communities/{id}/self-roles/policy` | E (manage_roles) | `[request_id, role_ids]` | `[request_id, accepted_count]` |
| `PUT /v1/communities/{id}/self-roles/{role_id}` | E (community member) | `[request_id, enabled(uint 0 or 1)]` | `204` |
| `PUT /v1/communities/{id}/role-panels` | E (manage_roles) | `[request_id, channel_id, message_seq, options]`; each option is `[emoji, role_id]` | `[request_id, option_count]` |
| `PUT /v1/communities/{id}/bot-join-role` | E (manage_roles) | `[request_id, role_id, expected_installation_id]`; zero `role_id` clears the approval | `[request_id, installation_id]`; configuration only, no immediate role grant; 409 if the active installation changed |
| `GET /v1/communities/{id}/bot-join-role` | E (manage_roles) | Empty | `[role_id/null, installation_id]` for a ready installation; 404 when none is ready |
| `GET /v1/communities/{community}/bot/members/{member}/episode` | B (ready, wire v3, current installed bot/member) | Empty | `[member_id, episode_id]` for the current membership episode; 404 when the member is absent |
| `POST /v1/communities/{community}/bot/join-role-grants` | E (ready Bot session, wire v3, roles capability) | `[request_id, member_id, episode_id]` | `[request_id, installation_id, community_id, member_id, episode_id, role_id]` immutable grant receipt; 204 when the episode is current but no join role is configured; 404 for a stale episode; repeated identical requests return the same receipt |
| `PUT /v1/communities/{id}/role-panels` | E (current manage_roles session; ready Roles-capable Bot) | `[request_id, channel_id, accepted_message_seq, [[emoji, role_id]...]]` | `[request_id, accepted_option_count]`; requires an accepted Bot send receipt for the channel and every role must remain approved and eligible; readable rows, when present, must match the receipt |
| `POST /v1/communities/{id}/role-panels/{channel_id}/{message_seq}/reaction` | E (current human channel member; after an accepted encrypted event) | `[group_id, event_seq, emoji, enabled(uint 0 or 1)]` | `204`; actor is the session user, and only the exact approved mapping for this registered panel may change that actor's reaction grant source; an event that retention has pruned still counts, from its fingerprint row (`10` § Role delegation and human moderation API) |
| `PUT /v1/communities/{id}/members/{user_id}/timeout` | E (moderate_members) | `[request_id, expires_unix]` | `[request_id, expires_unix]`; `400` for an end more than 28 days away (`10`) |
| `DELETE /v1/communities/{id}/members/{user_id}/timeout` | E (moderate_members) | `[request_id]` | `204` |
| `GET /v1/communities/{id}/members/{user_id}/timeout` | E (member or moderate_members) | — | `[expires_unix|null]` |
| `POST /v1/communities/{id}/members/{user_id}/warning` | E (moderate_members; actor must outrank target) | `[request_id]` | `[request_id, action_id, community_revision, accepted_at]` |
| `GET /v1/bot-runtime/installations/{installation}/moderation/warnings/{request}` | B (ready installation with warnings capability; owning session) | — | `[request_id, action_id, community_id, actor_user_id, actor_device_id, target_user_id, community_revision, accepted_at]`; authoritative accepted-action lookup for encrypted case attachment |

The role-panel action route is an explicit authenticated self-service action. The
client calls it only after the corresponding encrypted reaction upload has been
accepted; the server binds `event_seq` to the current session device's accepted
application-message row in the named open channel group. MLS plaintext remains
opaque to the server, so the request's emoji and enabled flag are the action
itself, not a server-verified interpretation of ciphertext. The server rechecks
the exact registered panel, Bot send receipt, current role approval, hierarchy,
and channel membership before adding a source; removal deletes only that
session user's matching panel source and remains available if policy approval
was later withdrawn.

The warning route writes an immutable warning action and audit metadata. It does
not accept or store a plaintext reason. The request ID is idempotent for the same
actor, device, community, and target; reusing it for another action conflicts.
The server looks for that receipt before it checks the permission and the rank, so
a member who retries after a lost answer gets the original receipt even if they may
no longer warn, and a `403` means that the request recorded nothing. (Servers up to
0.5.5 checked the permission first.)
The human client stages the reason in its encrypted local outbox before posting
the action, then sends operation 61 to the Bot as a sealed command (app operation
161, `10`). The Bot attaches the case only when the authoritative receipt matches the
request, actor, device, community, and target. The encrypted case expires after
90 days; plaintext reason is never stored by the server.

Who may control the Bot's music is the role permission `control_music` (bit 25,
§ Permissions), not a per-installation list: the former DJ role routes
(`GET`/`PUT /v1/communities/{id}/music/dj-roles` and the Bot's
`GET /v1/bot-runtime/installations/{installation}/music/dj-roles`) are gone.
Migration 00048 gave `control_music` to every role the community's current,
non-removed installation had approved, then dropped the approval table; roles
approved only by a removed installation were not mapped.

Event acknowledgement advances
the installation's durable cursor; a cursor below the retained floor returns
`410 E_PRUNED`. Self-role policy is bounded to 250 role ids. A role panel must
reference a live readable-channel message authored by the installed bot, and
its options must be approved self-service roles.

## Invites

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `GET /i/{code}` | — | — | `text/html`, or CBOR when the request asks for `application/cbor`: `[instance(tstr), community_id(bstr16\|null), expires(uint), community_name(tstr\|null)]`. Never mutates; `Cache-Control: no-store`, `Referrer-Policy: no-referrer` |
| `POST /v1/communities/{id}/invites` | E | `[max_uses(uint), ttl_seconds(uint), grants_admin(uint)]` | `201 [invite_id(bstr16), code(tstr), url(tstr), expires(uint)]` |
| `GET /v1/communities/{id}/invites` | E | — | `[[invite_id, community_id\|null, created_by\|null, grants_admin, max_uses, used_count, created, expires_at, revoked_at\|null]]`, newest first, revoked and spent invites included, never a code |
| `DELETE /v1/invites/{id}` | E | — | `204` |

Errors: `410 E_INVITE_INVALID` when the invite is expired, exhausted or revoked.

- A **community invite** is an invite whose `community_id` is set. Minting and listing need
  `create_invite` community-wide (§ Permissions) and membership of the community (`404 E_NOT_FOUND`
  otherwise, as for every community route); `403 E_FORBIDDEN` without the permission.
  `max_uses` is 1–1000, or 0 for any number of uses ("∞"); `ttl_seconds` is 1–2 592 000 (thirty
  days), or 0 for an invite that never expires. An open-ended invite (either 0) also needs
  `manage_community` (owners and administrators hold it): it is a standing way in that only a
  manager can take back, so a member who holds only `create_invite` gets `403 E_FORBIDDEN` and may
  still make the finite ones. `grants_admin` is 0 or 1, and 1 is refused (`403 E_FORBIDDEN`) to
  anyone who is not an instance admin, because whoever registers with the invite becomes one; a
  `grants_admin` invite is always finite (`400 E_INVALID_REQUEST` with a 0). Anything else out of
  range is `400 E_INVALID_REQUEST`. On the wire 0 keeps its meaning everywhere an invite is read:
  the mint's `expires`, the list's `max_uses` and `expires_at`, and the landing CBOR's `expires`
  say 0 for "never" and "∞". The instance stores an open-ended invite with `max_uses = 1000` and
  an `unlimited_uses` flag, and "never" as the largest signed 64-bit second, so a reader that
  ignores the flag still stops at the old bounds. The HTML landing page reads "Never expires" and
  "No use limit". Revoking stays as it is: the creator or a `manage_community` holder.
- `code` is the invite's only plaintext, returned once, by the mint. The instance stores its
  SHA-256 and the audit row (`invite.create`) names it by the first four bytes of that hash in
  hex. `url` is the instance's base URL followed by `/i/` and the code.
- **One use per person.** `POST /v1/accounts` with a community invite spends one use, and the
  instance records which account that use registered. The first successful `join` by that account
  that presents the same invite spends no second use: it consumes the record instead, in the
  join's transaction, so a new person costs an invite one use and `max_uses = 10` admits ten
  people. A join without the invite (of an open community, say) leaves the record in place. The
  invite must still be unrevoked and unexpired (`410 E_INVITE_INVALID` otherwise). The record is
  the instance's own, written by the sign-up; no request field claims it. Once it is consumed, a
  join by that account with the invite (after a `leave`, say) spends a use as any other account's
  join does, so a used-up invite admits nobody who did not sign up with it. An invite without a
  community is spent by the sign-up alone and leaves no record.
- `DELETE` revokes: the caller must be a member of the invite's community and either its creator
  or hold `manage_community`. Revoking a revoked invite is a no-op that keeps the first time; an
  unknown invite, one without a community and one of a community the caller is not in are all
  `404`. Each revocation writes an `invite.revoke` audit row.
- `GET /i/{code}` of a community invite names the community; an invite of a deleted community
  answers as an unknown one. A code is accepted as a person types it: hyphens and spaces stripped,
  case ignored, and `0`, `8` and `1` read as `O`, `B` and `I` or `L`.
- `GET /i/{code}` and `POST /v1/communities/{id}/join` share one
  bucket, `limits.rate.invite_per_second` (0.1) with `invite_burst` (5), keyed by the client
  address, so a join is not a way round the limit on guessing codes. A refusal is `429
  E_RATE_LIMITED`; the landing page carries `Retry-After` too.

## Auth ceremonies

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/auth/password/login` | — | `[username(tstr), password(tstr)]` | `[assertion(tstr), needs(uint)]`, or `[assertion(tstr), needs(uint), passkey(uint)]` when `needs` is not 0 (`needs`, `passkey`: § Second factors) |
| `POST /v1/auth/password` | E (step-up) | `[old(tstr\|null), new(tstr), stepup(tstr\|null)]`; the third element may be left out (a null `stepup`) | `204`; a `new` shorter than 12 characters (Unicode code points) is `400 E_INVALID_REQUEST`, answered before `old` or `stepup` is checked; a stored password set before this minimum still logs in; a wrong `old` is `403 E_FORBIDDEN`, counted on the step-up ledgers (§ Second factors), so past their free attempts every attempt, the right one included, is `429 E_RATE_LIMITED`; `429` too, before any guess, while the client address's login failure budget is spent. A **first** password (the account has none, `old` is null) needs a session established within `auth.session.reauth_window` (`403 E_FORBIDDEN` otherwise) and, when the account holds a second factor, a step-up token, checked after the window check and before the new password is hashed (`403 E_STEP_UP` without a valid one) and spent once it is hashed, so a failed hash leaves it unspent. A **changed** password needs `old` and, when the account holds a second factor, a step-up token too, checked before `old` is looked at: without any it is `403 E_STEP_UP_FACTOR`, the same whether `old` is right or wrong, and one that is not valid is `403 E_STEP_UP`; it is spent as for a first password, so a wrong `old` leaves it |
| `POST /v1/auth/password/new` | — | `[assertion(tstr), new(tstr)]` | `[assertion(tstr)]`: the step after a sign-in with a one-time password (§ Second factors, "A password that the operator made"). `new` as for `POST /v1/auth/password`, and not the one-time password itself (`400 E_INVALID_REQUEST`); `401 E_UNAUTHENTICATED` for an assertion that is unknown, expired, spent, still owes a factor or was not made with a one-time password, and when that password is over or was replaced meanwhile; it spends the assertion only when it writes, and the tokens of the second step's limit |
| `POST /v1/auth/totp/enroll` | E, F | `[stepup(tstr\|null)]` | `[secret(tstr), otpauth_url(tstr)]` (§ Second factors) |
| `POST /v1/auth/totp/confirm` | E, F | `[code(tstr)]` | `[backup_codes([tstr])]` (§ Second factors) |
| `POST /v1/auth/totp/verify` | — | `[assertion(tstr), code(tstr)]` | `[assertion(tstr)]`; accepts an assertion owing `needs` 1 only; `429 E_RATE_LIMITED` while the account is locked out (the assertion is spent) |
| `POST /v1/auth/recovery/verify` | — | `[assertion(tstr), code(tstr)]` | `[assertion(tstr)]`; accepts an assertion owing `needs` 1 or 2 |
| `POST /v1/auth/passkey/register/begin` | E, F | `[stepup(tstr\|null)]` | `[ceremony_id(bstr16), options(tstr)]` (the library's JSON, opaque to the client's CBOR layer) |
| `POST /v1/auth/passkey/register/finish` | E, F | `[ceremony_id(bstr16), response(tstr), name(tstr)]` | `[cred_id(bstr), backup_codes([tstr])]` (§ Second factors) |
| `POST /v1/auth/passkey/login/begin` | — | `[]` | `[ceremony_id(bstr16), options(tstr)]`; metered per address on its own `passkey_begin` bucket (`limits.rate.passkey_begin_per_second` / `_burst`, default 0.2 / 10) and per network (IPv4 /24, IPv6 /48) on `passkey_begin_net` (default 1 / 40), never on `login`: a begin spends no password attempt. `429 E_RATE_LIMITED` past either. The ceremony lives 120 s (the options' `timeout`). Past `auth.webauthn.max_open_logins` (default 10000) open discoverable ceremonies the oldest (by creation second) is evicted with the write, so a begin always succeeds; a finish on an evicted ceremony fails as an expired one does. Registration and step-up ceremonies are capped per user (`auth.webauthn.max_open_per_user`, default 5, oldest evicted). Expired ceremonies are pruned on the maintenance tick |
| `POST /v1/auth/passkey/login/finish` | — | `[ceremony_id(bstr16), response(tstr)]`, or `[ceremony_id(bstr16), response(tstr), assertion(tstr)]` binding it to a password or OIDC (first-factor) login | `[assertion(tstr), needs(uint 0\|1)]` (§ Second factors) |
| `GET /v1/auth/oidc/start` | — | — | with `desktop_request` (and `desktop_ticket`): `302` to the IdP, PKCE `S256`, state cookie `__Secure-dilla-desktop-oidc`; without it `403 E_FORBIDDEN` (§ Web client and content manifest) |
| `GET /v1/auth/oidc/callback` | — | — | hands the one-time `assertion` to the pending desktop request and `302`s the browser to its `/desktop-auth/…/?done=1` page; the assertion is never in the redirect |

The `assertion` is a short-lived one-time **enrolment assertion**: it proves host login and is spent
by `POST /v1/devices/{device_id}/sessions`, sent as the token's UTF-8 bytes in a bstr (element 4).
With a registration array in element 3 it registers the device; either way the minted session is
`pending`. It is never a session token and never reaches `/v1` beyond that one endpoint.

### Second factors

Every human account holds a second factor: a TOTP authenticator, or a passkey. The routes below
enrol, use, list and remove them. Where a row repeats one of § Auth ceremonies, this one is the
full contract.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /v1/auth/password/login` | — | `[username, password]` | `[assertion(tstr), needs(uint)]`: `0` nothing owed; `1` a TOTP code or a backup code (`/totp/verify`, `/recovery/verify`); `2` the account has passkeys and no TOTP: a passkey login, or a backup code. When `needs` is 1 or 2 a third element `passkey(uint)` follows: `1` when the account holds at least one passkey for this instance's `rp_id` (a passkey login would find one), else `0`. It is written only after the password verified, on an answer that already says a factor is owed; a refusal, and a login owing nothing, never carry it. An older server leaves it out, and a client reads its absence as `0` |
| `POST /v1/auth/totp/enroll` | E, F | `[stepup(tstr\|null)]` | `[secret(tstr), otpauth_url(tstr)]`; `403 E_STEP_UP` when the account holds a factor and `stepup` is missing or not valid; `403 E_FORBIDDEN` over a confirmed secret (unchanged) |
| `POST /v1/auth/totp/confirm` | E, F | `[code(tstr)]` | `[backup_codes([tstr])]`: `auth.totp.recovery_codes` of them (1–16, default 10) when the account held no unused code, else `[]` (the same for `register/finish`); clears `factor_owed` in the same transaction; `403 E_STEP_UP` when a factor appeared since an enroll that carried no step-up; `404 E_NOT_FOUND` with no pending enrolment (none, or already confirmed); `400 E_INVALID_REQUEST` for a code that does not match |
| `POST /v1/auth/recovery/verify` | — | `[assertion, code]` | `[assertion]`; accepts an assertion owing `needs` 1 **or 2**; `429 E_RATE_LIMITED` while the account is locked out (the assertion is spent) |
| `POST /v1/auth/passkey/register/begin` | E, F | `[stepup(tstr\|null)]` | `[ceremony_id(bstr16), options(tstr)]`; the user's credentials are excluded; `409 E_INVALID_REQUEST` when the account already holds 1024 passkeys (checked before the step-up token is spent) |
| `POST /v1/auth/passkey/register/finish` | E, F | `[ceremony_id, response(tstr), name(tstr)]` | `[cred_id(bstr), backup_codes([tstr])]`; `name` is 1–64 bytes of UTF-8 without control characters (`400` otherwise, the ceremony kept); an unknown, spent or expired ceremony, another account's, or a response that does not verify is `400 E_INVALID_REQUEST` (another account's ceremony is not spent); clears `factor_owed`; `403 E_STEP_UP` as for confirm; `409 E_INVALID_REQUEST` at 1024 passkeys |
| `POST /v1/auth/passkey/login/finish` | — | `[ceremony_id, response]` or `[ceremony_id, response, assertion(tstr)]` | `[assertion(tstr), needs(uint 0\|1)]`: 0 when the authenticator verified the user, else 1; `401 E_PASSKEY_UNKNOWN` for a passkey this instance does not hold. The optional third element binds the passkey to a first-factor login: it must be a live assertion that `/password/login` or the OIDC callback (browser or desktop) issued and that still owes a factor, else `401 E_UNAUTHENTICATED` before the ceremony runs, alike for unknown, expired, spent, complete and other assertions; a passkey of another account than that assertion's is `403 E_PASSKEY_OTHER_ACCOUNT` and issues nothing (counted as a failed login); a matching one spends the bound assertion. Without it nothing changes, so older clients are unaffected; a finish whose ceremony is absent (expired, evicted, spent or unknown) is `401 E_UNAUTHENTICATED` and is not counted on the address's login failure budget, while a present ceremony with an assertion that does not verify is; `429 E_RATE_LIMITED`, and no assertion, when it would owe 1 while the account is locked out. Each finish spends one `login` token, and a refused one is recorded on the address's login failure budget as a wrong password is, so a passkey is no way around the login throttle |
| `GET /v1/auth/factors` | E, F | — | `[owed(uint), totp(uint\|null), passkeys([[cred_id(bstr), name(tstr), created(uint), last_used(uint\|null)]]), backup_codes_left(uint), password(uint), password_changed(uint\|null), changes([[id(uint), kind(uint), name(tstr\|null), device_id(bstr16\|null), at(uint), passkey(bstr\|null)]])]`: `changes` are the changes to how the account signs in (§ Second factors), `password_changed` is when the password was last changed (`POST /v1/auth/password`), null when unknown (set before migration 00052) or there is none; an account marked as owing that holds a factor is cleared first and answers `owed` 0 (§ Second factors) |
| `POST /v1/auth/stepup` | E | `[method(uint 0 password\|1 totp\|2 backup code), secret(tstr), act(uint 0 sign-in\|1 deletion)]`; `act` may be left out (0) | `201 [stepup(tstr), expires(uint)]`; a wrong secret is `403 E_STEP_UP`; method 0 with `act` 0 is always `403 E_STEP_UP_FACTOR`, before the password is looked at and without counting a guess (the password confirms a deletion only); `429 E_RATE_LIMITED` with `retry_after_ms` from the failure that crosses the step-up ledger's free attempts on, or while the client address's login failure budget is spent; `400 E_INVALID_REQUEST` for another method or `act`; with `act` 1 `403 E_FORBIDDEN` for the owner of a community, before the secret is looked at, so that no backup code is used up. With `act` 1 a right backup code of a set that is too new (§ below) is `403 E_FACTOR_TOO_NEW`; the code stays good and no guess is counted |
| `POST /v1/auth/stepup/first` | E, F | `[password(tstr)]` or `[password(tstr), new(tstr)]` | `201 [stepup(tstr), expires(uint)]`: a token that begins the enrolment of the account's first factor and opens nothing else. `403 E_STEP_UP_FACTOR` when the account holds a factor, whatever the password, before it is looked at; `400 E_INVALID_REQUEST` for an account without a password; a wrong password is `403 E_STEP_UP` and counts as a step-up guess, with the `429` of the row above; more than one a second for the account is `429 E_RATE_LIMITED`, a right password too. `new` goes with a one-time password that the operator made and only with that: without it such a password is `409 E_NEW_PASSWORD`, with it `new` is written in its place first; beside any other password `new` is `400 E_INVALID_REQUEST`. It stays on HTTP, since an account that owes a factor has no socket |
| `POST /v1/auth/stepup/passkey/begin` | E | `[]` | `[ceremony_id, options]` (this user's credentials only; UV required; it does not name the act, only `finish` does); `400 E_INVALID_REQUEST` for an account that holds no passkey |
| `POST /v1/auth/stepup/passkey/finish` | E | `[ceremony_id, response, act(uint)]`; `act` as for `/stepup` | `201 [stepup, expires]`; `403 E_STEP_UP` for a login's ceremony, another account's, or an assertion that does not verify; `429` and the owner's `403 E_FORBIDDEN` as for `/stepup` |
| `POST /v1/auth/factors/remove` | E | `[stepup(tstr), kind(uint 0 totp\|1 passkey), cred_id(bstr\|null)]` | `204`; `409 E_INVALID_REQUEST` when it is the account's last factor; `404 E_NOT_FOUND` for a credential that isn't the caller's; `403 E_STEP_UP` |
| `POST /v1/auth/recovery/codes` | E | `[stepup(tstr)]` | `[backup_codes([tstr])]`; every earlier code stops working |

- **"Holds a factor"** means a confirmed TOTP secret, or at least one passkey registered for this
  instance's `rp_id`. Backup codes are not a factor. The wire and the server call them recovery
  codes; people are shown them as **backup codes**, and they are never the recovery key of
  `03-identity.md`.
- An account that holds no factor **owes** one (`factor_owed`, § Sessions). The TOTP confirm and
  the passkey finish write the factor, clear `factor_owed` and mint backup codes in one
  transaction under the account's lock.
- **`factor_owed` follows what the account holds.** At every start, before it serves, `dillad`
  reconciles it both ways: it marks every live human account that holds no factor and clears it
  from every one that holds one. A passkey counts only under the current `rp_id`, so changing
  `rp_id` marks an account whose only factor is a passkey, and putting it back (and restarting)
  clears it. `GET /v1/auth/factors` also clears it, and answers `owed` 0, when it finds the
  account holds a factor (checked and written in one transaction under the account's lock). An
  operator reset deletes the factors and sets the mark in one transaction under that lock, so
  neither clears a mark a reset set.
- **Step-up:** required by enroll, register/begin, remove and codes, and by a first or a changed password
  (`POST /v1/auth/password`), exactly when the caller's account
  holds a factor; a token is single-use, bound to the session that minted it, and lives 300 s;
  only these routes spend one, and the installation of the Bot in a community (`10`). It is made with a factor: a code,
  a backup code or a passkey, never the password. It ends when the password, the authenticator, the passkeys or the
  set of backup codes change, from whichever session, so each change needs its own; using a backup code is no such
  change. An account that holds no factor may give enroll and register/begin a token of
  `POST /v1/auth/stepup/first`, which they use up; the confirm and finish are then refused (`403 E_STEP_UP`) when the
  sign-in changed since. A token that is used up, expired or of another session or kind is `403 E_STEP_UP`. Without one
  (`null`) they work as well. A later version will require it of an account that has a
  password. A first password needs it because a browser can establish a fresh
  session from its device key at will: the session's freshness alone would let a stolen browser
  set a password, and with it half the proof for a deletion. The confirm and finish re-check the rule under the
  account's lock: when a factor appeared since a begin that carried no valid step-up, they write
  nothing and answer `403 E_STEP_UP`. The record of what a begin carried lives in memory, so after
  a restart the person confirms again. Step-up guesses (the step-up routes and the old password of
  `POST /v1/auth/password`) are counted on two step-up ledgers of their own, never on the account's
  password lockout: one per account, whatever the address, and one per account **and** client
  address. A request that ends before its guess is decided (a store or hasher failure) is not
  counted. A success refunds its own guess and clears only the per-address count; the
  account-wide count ages out over `auth.lockout.observation_window`, so no success, the owner's
  included, resets a thief's guesses. A step-up also respects the address's login failure budget
  (§ Rate limits), which its failures spend.
- **Changes to the sign-in.** Each one is a row, written in the transaction that makes it and kept 90 days: `kind`
  0 authenticator app added, 1 app removed, 2 passkey added, 3 passkey removed, 4 new backup codes, 5 password set or
  changed, 6 every factor removed by the operator, 7 the password reset by the operator. `name` is the passkey's and null for the other kinds, `device_id` is
  the device that made it and null for the operator and for a password that was chosen at a sign-in, which has no session yet, `at` is unix seconds.
  `passkey` is the first 16 bytes of the passkey's `cred_id` and null for the other kinds: a name is free, so only `passkey`
  tells which one a removal means. Two passkeys can share it, so a client takes none for gone while `passkeys` lists one
  whose `cred_id` starts with it. The answer has the newest first, at most 100;
  new codes take only the places that the other kinds leave. A first factor has its row too. A client keeps a kind it
  does not know and says that something changed. The account's other devices hear of a change at once
  (`account_changed`, `02` § Control); each device reads the list after every `ready`, and remembers by itself what it
  has shown: no request puts a notice away for another device.
  - `id` grows, and is counted over the whole instance. Whoever sees two of their own rows can estimate how many changes
    the instance had between them, but learns no name and no account. After a restore the numbers may come again, so a
    client compares `at` as well.
  - A passkey's name is chosen by whoever added it, perhaps the one the notice warns of. A client shows it as a quotation
    that can end neither its marks nor its line.
  - An instance that lies can leave rows out. It decides who signs in anyway, so that gives it nothing new.
- **A password that the operator made** (§ Admin, `reset-password`) takes the place of the account's own, works for 24
  hours and lets the person do one thing: choose a new one.
  - `/password/login` takes it and answers as for any password, and the second factor is owed as always. Then
    `POST /v1/devices/{device_id}/sessions` gives no session but `409 E_NEW_PASSWORD`, and leaves the assertion good.
    `POST /v1/auth/password/new` writes the new password and answers the assertion that makes the session. The one-time
    password ends in that write and not at its first use, so a broken connection strands nobody; of two sign-ins that
    both hold it, the second is `401`.
  - `/recovery/verify` only checks a backup code after such a password, and `/password/new` spends it, in the one write
    with the new password. So an app that does not know `E_NEW_PASSWORD` spends no code by trying again. The code works
    once in the end: if it was used or replaced in between, `/password/new` answers `401` and changes nothing. A wrong
    code counts as always, and a right one that is not spent takes no earlier wrong one off the count; the new password
    does, as every finished sign-in.
  - After a login with a password that is no longer the account's, `/recovery/verify` answers `401` without a look at the
    code: a right one is not spent, and a wrong one is not counted.
  - An assertion remembers the password it was made with. A sign-in that began with a password that is no longer the
    account's gets no session (`401`). This holds after a reset, a later reset and a change alike.
  - Whoever is still signed in gives it to `/stepup/first` with `new`, or to `POST /v1/auth/password` as `old`, beside
    the step-up token.
  - It is no proof for a deletion: `/stepup` answers `403 E_STEP_UP`, as for a wrong password.
  - After 24 hours it is answered like a wrong password. The account still counts as one that has a password.
- **Step-up for deletion:** `DELETE /v1/accounts/me` takes only tokens made with `act` 1, and no other
  route takes those. An account with a password gives two: one made with the password and one made
  with a factor (a code, a backup code or a passkey). An account without a password gives the factor.
  All are of the session that sends the request. They stop counting when the password, the
  authenticator, the passkeys or the set of backup codes change, from whichever session; using a
  backup code is no such change.
  The instance reads all this once more inside the deletion's transaction, while it holds the account. A
  change that comes after the proofs were taken and before that deletes nothing: `403 E_STEP_UP` when
  the sign-in changed, `401 E_UNAUTHENTICATED` when the session ended or the account was disabled,
  `403 E_FORBIDDEN` when the person has become an owner. Only then does a refusal spend the tokens.
- **What the proof for a deletion does not show:** an account that signs in through an outside provider and
  has no password proves its second factor only. The provider is not asked again.
- **A factor counts for a deletion 72 hours after it was added** (the authenticator's confirmation,
  the passkey's registration, the making of the set of codes). After an operator reset any session
  that the account still has sets up the first factor, and nothing is asked for it; without the wait
  whoever sits there and knows the password would have both halves of the proof. On an account younger than 72 hours every factor counts; an
  account whose date of creation lies in the future, because the server's clock was or is wrong, does
  not count as young. When the tokens prove everything and only this is missing, the answer is
  `403 E_FACTOR_TOO_NEW` with the time from which the factor counts; every other lack is
  `403 E_STEP_UP`. A backup code works once, so for one the step-up itself gives this answer, to who
  has a right code, and does not use it up.
- **Limits:** an account holds at most 1024 passkeys for this `rp_id`, and
  `auth.totp.recovery_codes` is 1–16 (the client's decode bounds).
- **TOTP codes.** A code is accepted at the lowest unused counter within the skew window
  (`auth.totp.skew` time steps either side of now, default 1), and a counter at or below the last
  accepted one is refused, so each code signs in, confirms or steps up once.
- **A guess is counted before its secret is checked,** in one step with the lockout check, at
  every step-up route (`/stepup`, `stepup/passkey/finish`, the old password of
  `POST /v1/auth/password`) and at `/totp/verify` and `/recovery/verify`: concurrent guesses
  count against each other, so a burst in flight cannot all reach the comparison. The password
  login is bounded instead by its per-handle bucket.
- **The account lockout covers the second step:** a password or passkey login that still owes a
  factor does not clear the account's failed-login ledger; wrong codes at `/totp/verify` and
  `/recovery/verify` are counted on it; and while it is locked those routes answer `429`, as does a
  passkey login that would owe a code. The code that completes a login clears it.
- **A step-up passkey ceremony is not a login ceremony,** nor the reverse: `login/finish` refuses a
  step-up's ceremony (`401`), and `stepup/passkey/finish` refuses a login's or another account's
  (`403 E_STEP_UP`).
- **The last factor** cannot be removed (`409`), also when two devices remove the last two at once.
- **OIDC callback:** the assertion owes a factor whenever the account holds one (`needs` as for the
  password login).
- **Passkeys count alone only with user verification** (`auth.webauthn.user_verification`, default
  `required`), read from each assertion's own authenticator data.

## Communities and content

| Area | Routes |
|---|---|
| communities | `POST/GET /v1/communities`, `GET/PATCH/DELETE /v1/communities/{id}`, `GET /v1/communities/{id}/members`, `GET /v1/communities/{id}/members/{user_id}`, `DELETE /v1/communities/{id}/members/{user_id}`, `POST /v1/communities/{id}/join`, `POST /v1/communities/{id}/leave` |
| channels | `POST/GET /v1/communities/{id}/channels`, `GET/PATCH/DELETE /v1/channels/{id}`, `PUT /v1/channels/{id}/overwrites/{kind}/{target_id}`, `DELETE` the same, `GET /v1/channels/{id}/members`, `PUT/DELETE /v1/channels/{id}/members/{user_id}` |
| roles | `POST /v1/communities/{id}/roles`, `PATCH/DELETE /v1/roles/{id}`, `PUT/DELETE /v1/communities/{id}/members/{user_id}/roles/{role_id}` |
| bans | `PUT /v1/communities/{id}/bans/{user_id}`, `DELETE` the same, `GET /v1/communities/{id}/bans` |
| voice moderation | `PUT /v1/communities/{id}/voice-moderation/{user_id}` `[muted, deafened]`, `GET /v1/communities/{id}/voice-moderation`, `POST /v1/channels/{id}/voice/{user_id}/move` `[to_channel_id]`, `POST /v1/channels/{id}/voice/{user_id}/disconnect` `[]`; see § Voice moderation |
| invites | `POST /v1/communities/{id}/invites`, `GET /v1/communities/{id}/invites`, `DELETE /v1/invites/{id}` |
| DMs | `POST /v1/dms` `[recipients([bstr16])]` → `[channel_id]`; `GET /v1/dms` |
| readable | `POST /v1/channels/{id}/messages` `[envelope(bstr)]` → `[seq, franking_tag, recv_ts]`; `GET /v1/channels/{id}/messages?from=`; `PATCH`/`DELETE /v1/channels/{id}/messages/{seq}`; `GET /v1/channels/{id}/search?q=&limit=&before=`; `PUT /v1/channels/{id}/read-state` |
| gifs | `GET /v1/communities/{id}/gifs`, `PUT/DELETE …/gifs/key`, `PUT …/gifs/rating`, `GET …/gifs/search`, `GET …/gifs/media/{gif_id}`; see § GIFs |
| blobs | `PUT/GET/HEAD/DELETE /v1/channels/{cid}/blobs/{blob_id}` (raw octets, `201` new / `200` already present, `422 E_INVALID_REQUEST` on a hash mismatch, `507 E_STORAGE_FULL`), `DELETE /v1/admin/blobs/{blob_id}`, `POST /v1/channels/{cid}/blobs/{blob_id}/confirm` |
| backups | `PUT /v1/backups/{kind}/{chunk_seq}` `[object(bstr)]` → `[blob_id, size]` (kinds 0–1) or `[blob_id, size, version]` (kinds 2–7, compare-and-swap for 3–7), `GET /v1/backups` (kinds 0–1), `GET /v1/backups/index` (kinds 2–7, socket), `GET /v1/backups/{kind}/{chunk_seq}` → `[object, created]` or `[object, created, version]`, `DELETE` a kind 2 chunk (`501` for every other kind); see § Backups |
| reports | `POST /v1/reports` `[group_id, seq, envelope(bstr), k_f(bstr32)]`, `GET /v1/reports`, `PATCH /v1/reports/{id}` |
| voice | `POST /v1/channels/{id}/calls` → `[call_id, group_id, livekit_url, token, ice_servers]`, `DELETE /v1/calls/{call_id}`, `GET /v1/channels/{id}/call` → `[group_id, call_id, participants]`, `GET /v1/communities/{id}/calls` → `[[channel_id, call_id, participants]]`, `POST /v1/calls/{call_id}/decline` `[expires_ts]` → `204` |
| admin | `GET /v1/admin/diagnostics`, `GET /v1/admin/audit`, `POST /v1/admin/users/{id}/disable` |

The blob delete rule: a `DELETE` on `/v1/channels/{cid}/blobs/{blob_id}` removes the **reference**,
only for the uploading user; the file is unlinked by the sweeper when the last reference is gone and
`unref_since` is older than `blobs.gc_grace`. Global removal is the admin verb and writes a
tombstone, because content addressing otherwise lets anyone re-`PUT` the same bytes.

### Communities

Every route below is `E`. A community a caller is not a member of answers `404 E_NOT_FOUND`
exactly as an unknown one does, so a non-member does not learn that it exists; a soft-deleted
community answers `404` to everyone.

| Method and path | Request | Response |
|---|---|---|
| `POST /v1/communities` | `[name(tstr), policy(bstr), min_account_age_seconds(uint), require_mod_2fa(uint)]` | `201 [community_id(bstr16), role_everyone(bstr16), policy_version(uint)]` |
| `GET /v1/communities` | — | `[[community_id(bstr16), name(tstr), owner(bstr16), policy_version(uint)]]`: the live communities the caller is a member of, ordered by `community_id`, unpaginated; `[]` for none |
| `GET /v1/communities/{id}` | — | `[community_id, owner, name, policy, policy_version, min_account_age_seconds, require_mod_2fa, created]` |
| `PATCH /v1/communities/{id}` | `[name(tstr\|null), policy(bstr\|null), min_account_age_seconds(uint\|null), require_mod_2fa(uint\|null)]` | `[policy_version(uint)]` |
| `DELETE /v1/communities/{id}` | — | `204` |
| `GET /v1/communities/{id}/members?after=` | — | `[[user_id, joined, nick, [role_id], username(tstr), display(tstr), kind(uint), status_msg(tstr), bio(tstr)]]`, at most 200 per page, ordered by `user_id`; `after` is the last `user_id` of the previous page |
| `GET /v1/communities/{id}/members/{user_id}` | — | `[user_id(bstr16), nick(tstr), username(tstr), display(tstr)]` for a current member; `404 E_NOT_FOUND` if the target is absent. The caller must also be a current member; names are read only from that community's current membership and the user's current account row |
| `GET /v1/communities/{id}/presence` | — | `[[user_id, status]]` for all current members; membership required; status 0 Offline, 1 Online, 2 Idle, 3 Do Not Disturb |
| `GET /v1/communities/{id}/permissions` | — | `[bits(uint), top(uint)]`: the caller's community-wide permissions (§ Permissions; no channel overwrite applied) and the position of the caller's highest role, `0` for `@everyone` alone and `2147483648` for the owner |
| `DELETE /v1/communities/{id}/members/{user_id}` | — | `204` |
| `POST /v1/communities/{id}/join` | `[invite(tstr\|null)]` | `[community_id]` |
| `POST /v1/communities/{id}/leave` | `[]` | `204` |
| `POST /v1/communities/{id}/owner` | `[user_id(bstr16)]` | `204`, and the new owner's timeout, if any, ends; `403` for anyone but the owner, `404` when the target is not a member, `400` for the caller themself, a bot account, or a disabled or deleted account |
| `PUT /v1/communities/{id}/members/{user_id}/roles/{role_id}` | `[]` | `204` |

- The creator is the **owner** and the first member, and the community starts with one role,
  `@everyone`, at position 0, whose id is `role_everyone`. The owner can neither leave nor be
  removed. `PATCH` needs `manage_community` (§ Permissions); `DELETE` is the owner's alone
  (`403 E_FORBIDDEN` for any other member). Removing a member is the **kick** of § Bans. Role
  grants are § Roles'. The owner may hand the community to another member (`POST …/owner`); then
  they are an ordinary member and may leave. They keep their roles, the hand-over writes a
  `community.transfer` audit row, and the members are sent `community_changed` (`02`).
- Any member reads their own permissions (`GET …/permissions`). A client uses it to offer only what the instance allows and still handles every refusal.
- `leave` removes the caller's leaves from every `text` and `call` group of the community's
  channels, as a kick does (§ Bans). `DELETE` closes every such group after the community and its
  channels are tombstoned.
- `name` is 1–255 bytes of UTF-8 with no control character. `require_mod_2fa` is 0 or 1.
  `min_account_age_seconds` is at most 3 153 600 000 (a century); 0 means no gate.
- `policy` is the **policy document** below, and `policy_version` starts at 1 and grows by one on
  every `PATCH` that carries a policy; a `PATCH` without one leaves it. Two concurrent policy
  changes cannot share a version: the loser is `409 E_INVALID_REQUEST` and re-reads.
- `join` refuses (`403 E_FORBIDDEN`) an account the community has banned (§ Bans; a ban whose
  `expires` has passed no longer refuses), a disabled or deleted account and an account younger
  than `min_account_age_seconds`. Joining a community the caller is already a member of is a no-op that
  answers `[community_id]`.
- `join` with `invite = null` on a community whose policy says `"join": "invite"` is
  `403 E_FORBIDDEN`. With a code it spends one use of that community's invite (§ Invites): a
  malformed code is `400 E_INVALID_REQUEST`, and an unknown, expired, exhausted or revoked one, or one
  minted for another community, is `410 E_INVITE_INVALID`. The gates above run first, so a join
  they refuse spends no use, and the use and the membership are written together. An open community
  spends an invite it is given all the same. `max_uses` holds under concurrent joins: exactly that
  many succeed.
  The one exception is the join that follows a sign-up with the same invite, which spends nothing
  (§ Invites, one use per person).
- `require_mod_2fa = 1` refuses (`403 E_TARGET_NO_FACTOR`) a grant of a role whose `allow` carries any
  moderation bit (manage messages, kick, ban, manage channels, manage roles, manage community,
  administrator) to a user who holds neither a confirmed TOTP secret nor a passkey for this
  instance's relying party.
  It gates role grants only. A channel overwrite that allows a moderation bit is not checked, and
  needs no such check: every person whose session reaches a moderation route holds a second factor.
  A person who still owes one is refused `403 E_FACTOR_REQUIRED` on every route outside the short
  list for adding a factor and signing in (the `F` and `P` routes), and nobody can remove their last
  factor (§ Second factors). A managed Bot holds no factor, and its session reaches only the Bot's
  own routes (`10`).
- A member's `nick` is a **display name**, not a handle: free Unicode, NFC, at most 64 characters,
  under the text rule above (no control, bidi, zero-width or other invisible character). The handle rules do not apply to it. An empty `nick` means the
  member's own display name shows.
- `GET /v1/communities` lists the caller's own memberships and nothing else: a community the
  caller left or was removed from, or one that is soft-deleted, is not listed. It names no
  community in its path, so it has no `404`.
- A member row's `username`, `display`, `kind` (`0` user, `1` bot), `status_msg` and `bio` are the member's account
  fields, as `GET /v1/accounts/me` answers them to that user; a member whose account row is gone
  answers `""`, `""`, `0`, `""`, `""`. Only a member of the community reaches the route, so these names are
  visible exactly to the people the member shares the community with.

The **policy document** is a UTF-8 JSON object of at most 16 KiB. The instance stores the bytes the
owner sent and serves them back unchanged, but refuses (`400 E_INVALID_REQUEST`) a document that is
not one object, carries a key this table does not list, or has a value out of range. Every key is
optional; `{}` is every default.

| key | type | default | meaning |
|---|---|---|---|
| `join` | `"open"` or `"invite"` | `"open"` | whether a join needs a community invite |
| `screening` | bool | `false` | membership screening; stored and served, **not enforced** by this version |
| `retention_days` | uint ≤ 36500 | `0` | **archival** retention (`02` § Retention): days an application message every cursor has passed is kept; `0` keeps it indefinitely. In this version it is enforced for attachments only (§ Blobs expires a reference older than it); no message is deleted by it yet |
| `delivery_retention_days` | uint ≤ 30 | `0` | **delivery** retention: `0` is the instance's 30 days; a community may shorten it, never lengthen it. In this version it is stored and served but not enforced: every community gets the instance's 30 days |

### Channels

Every route below is `E`. A channel the caller may not view (§ Permissions: `view_channel` in that
channel, overwrites applied), a channel of a community the caller is not a member of included,
answers `404 E_NOT_FOUND` exactly as an unknown or deleted one does. Creating a channel needs
`manage_channels` community-wide; changing and deleting one need it in that channel
(`403 E_FORBIDDEN` otherwise).

| Method and path | Request | Response |
|---|---|---|
| `POST /v1/communities/{id}/channels` | `[kind(uint), mode(uint), visibility(uint), parent_id(bstr16\|null), name(tstr), topic(tstr), position(uint), slowmode_seconds(uint)[, overwrites]]`, `overwrites` = `[[kind(uint), target_id(bstr16), allow(uint), deny(uint)]]` | `201 [channel_id(bstr16), mode(uint), visibility(uint)]`; `404 E_NOT_FOUND` when `parent_id` names a category the caller cannot view, ahead of the `400` parent rules, as for a hidden channel |
| `GET /v1/channels/{id}` | — | `[channel_id, community_id(bstr16\|null), kind, mode, visibility, parent_id(bstr16\|null), name, topic, position, slowmode_seconds, seq, text_group_id(bstr16\|null)]`; `parent_id` is null when the caller cannot view the category |
| `GET /v1/channels/{id}/permissions` | — | `bits(uint)`: the caller's effective current permissions in the channel, after role and member overwrites (§ Permissions); `404 E_NOT_FOUND` when the caller cannot view the channel |
| `GET /v1/communities/{id}/channels` | — | `200 [[channel_id, kind, mode, visibility, parent_id(bstr16\|null), name, topic, position, slowmode_seconds, seq, text_group_id(bstr16\|null)]]`: the live channels the caller may view (`view_channel`, overwrites applied) by `position` then `channel_id`; a channel whose category the caller cannot view is listed with `parent_id` null; a category is listed only when the caller can view it; `404` for a non-member |
| `PATCH /v1/channels/{id}` | `[name(tstr\|null), topic(tstr\|null), mode(uint\|null), visibility(uint\|null), parent_id(bstr16\|null), position(uint\|null), slowmode_seconds(uint\|null)]` | `204`; `404 E_NOT_FOUND` when `parent_id` names a category the caller cannot view, ahead of the `400` parent rules, as for a hidden channel |
| `DELETE /v1/channels/{id}` | — | `204` |
| `GET /v1/channels/{id}/history-policy` | — | `200 [depth_days(uint)]`: the channel's history policy (below); `404 E_NOT_FOUND` when the caller cannot view the channel |
| `PUT /v1/channels/{id}/history-policy` | `[depth_days(uint)]` | `204`; `manage_channels` in that channel; `403 E_FORBIDDEN` on a DM or group DM; `400 E_INVALID_REQUEST` on a voice channel or a category (no text history; `GET` still answers) and for any other `depth_days` |

| field | values |
|---|---|
| `kind` | `0` text, `1` voice, `2` category, `3` DM, `4` group DM. `3` and `4` are not created through a community (`400`) |
| `mode` | `0` end-to-end encrypted, `1` server-readable |
| `visibility` | `0` private, `1` invite, `2` discoverable |

- **Created with overwrites.** The optional ninth element gives the channel its overwrites
  (§ Roles) in the same transaction that creates it, so a channel can be private from its first
  moment: no member it excludes ever lists it, holds a `channel_members` row for it or is proposed
  to its groups. A body of any length but 8 or 9 is `400`. `overwrites` holds 1 to 100 entries
  (`400` otherwise), and each follows § Roles' overwrite rules against the caller's
  **community-wide** permissions, rank included; a second entry for the same `(kind, target_id)` is
  `400`. Three more rules hold:
  - the caller also needs `manage_roles` community-wide (`403`);
  - a category never takes overwrites at creation (`400`);
  - the creator must still see the channel with the overwrites applied (`400` otherwise). The one
    exception to the rank rule makes this possible for a non-owner: a kind `1` entry naming the
    creator themself, allowing `view_channel`, `send_messages` or both and denying none, is
    allowed, provided the creator holds every bit it allows (`403` otherwise). Any other entry on
    oneself, one that allows another bit or denies any, takes the rank rule (`403`). The exception
    exists only at creation: a later overwrite `PUT` on oneself takes the rank rule as always.
    Such an entry is an ordinary member overwrite afterwards. After a demotion it keeps only the
    bits it allows (seeing the channel, posting in it) for its holder, and only while they still
    hold `view_channel` community-wide (without it they hold no bit at all, § Permissions), until
    someone who outranks them removes it; and it goes with the membership like every member
    overwrite (§ Roles).

  The create's audit records `channel.create` and one `channel.overwrite.put` per entry, and
  `community_changed` (`02`) is sent once.

- **Announcement channels** (informative) have no kind of their own: the web client creates one as
  a text channel whose overwrites deny `send_messages` to `@everyone` and allow it to each role
  chosen to post, and labels any text channel whose `@everyone` overwrite denies `send_messages`
  as one. The instance enforces it like any other overwrite (§ Readable channels, and `02` § Upload
  class for an end-to-end encrypted one). A creator who is neither the owner nor an administrator
  keeps the right to post through a kind `1` entry on themself allowing `send_messages`, sent in
  the create (the exception above), since the `@everyone` deny would otherwise take it and an
  entry for their own role takes the rank rule.

- A channel whose visibility is `invite` or `discoverable` is **server-readable**. Creating one
  with `mode = 0` is not an error: the instance stores `mode = 1` and answers it, and the client
  labels the channel from the answer. A `PATCH` that would make a visible channel end-to-end
  encrypted is `400 E_INVALID_REQUEST`; make it private first. `mode` and `visibility` may not
  change in the same `PATCH` (`400`), because the order they were applied in would decide the
  outcome. This is the rule `02`'s invariant 1 enforces on registration: an MLS `text` group is
  refused for such a channel (`403 E_MODE_READABLE`), while a voice channel's `call` groups exist
  whatever its mode. A `PATCH` that takes an end-to-end-encrypted text channel out of end-to-end
  encryption (to `mode = 1`, or to a visibility that forces it) closes the channel's open `text`
  group after the change commits, and from then on no `Add` or join is admitted to it; its `call`
  group, if any, is untouched.
- A category is always top level. `parent_id` names a live category of the same community; a text
  or voice channel under a text channel, a nested category and a foreign or deleted parent are
  `400`. In a `PATCH`, null leaves the parent alone and the all-zero id moves the channel to the top
  level. Deleting a category moves its channels to the top level.
- `name` is 1–100 bytes and `topic` at most 1024 bytes of UTF-8, with no control character (a
  topic may carry line breaks and tabs). `position` is at most 2 147 483 647 and
  `slowmode_seconds` at most 21 600. A community's channels are ordered by `position`, ties broken
  by `channel_id` (bytewise), the same on every engine. Position `2^30` and above belongs to the
  built-in AFK channel (§ Voice): a `POST` or `PATCH` that puts any other channel there is `400
  E_INVALID_REQUEST`, a `PATCH` that names a position other than `2^30` for the AFK channel itself
  is `403 E_FORBIDDEN` `the AFK channel keeps its position`, and the next start moves any other
  channel found there (one an older release created) below `2^30`, keeping their order. When they do
  not fit after the highest position below `2^30`, it renumbers every channel of the community
  except the AFK channel `0..n-1` in that order instead.
- `seq` is the channel's own sequence, which the server-readable message path advances.
- The **history policy** (Part C wave 4) is how far back a device holding `share_history`
  (§ Permissions) reaches when it shares the channel's history with a newcomer: `depth_days` is
  `0` (off), `7`, `30` or `4294967295` (all; the CBOR subset has no negative integers, so the
  store's `-1` is sent as the largest 32-bit day count). The instance stores and serves it, and the
  sharing client enforces it. A channel that never had one set reads `30`, existing channels
  included (no row is written at upgrade). A DM or group DM reads `30` too, and shares only when
  every participant has opted in; nobody manages its policy, so a `PUT` on one is `403`. A `PUT`
  records a `channel.update` audit row with detail `history.depth:<n>` (`-1` for all) and sends
  `community_changed` (`02`) once. The policy goes with its channel.
- `text_group_id` is the `group_id` of the channel's oldest open `text` group (`01` § Group kinds),
  an epoch-unknown one included (`02` invariant 11), for a channel that carries one: kind `0`, `3`
  or `4` in mode `0`. It is `null` while no such group is open — the client then registers one
  (`02`, `POST /v1/groups`) — and always `null` for a server-readable channel, a voice channel and
  a category. A client joins the group it names (`01` § Joining) and does not register another
  while it is not `null`.
- Deleting a community deletes its channels in the same transaction. Deleting a channel, or its
  community, closes the channel's open `text` and `call` groups (`02`) once the deletion has
  committed.

### Roles

Every route below is `E`, and every one needs `manage_roles` community-wide (for an overwrite, in
that channel), except the two `GET`s, which any member may read; a caller who is not a member of the
community answers `404 E_NOT_FOUND`.

| Method and path | Request | Response |
|---|---|---|
| `GET /v1/communities/{id}/roles` | — | `[[role_id(bstr16), name(tstr), color(uint), position(uint), allow(uint), deny(uint), hoist(uint), mentionable(uint)]]`: every role ordered by `position` then `role_id`, `@everyone` first; bits outside § Permissions are cleared |
| `GET /v1/communities/{id}/overwrites` | — | `[[channel_id, kind, target_id, allow, deny]]`: every overwrite of every channel (categories included) the caller may view, ordered by `channel_id`, `kind`, `target_id`; bits outside § Permissions are cleared. An overwrite of somebody who is no member is listed only to a caller who holds `manage_roles` in the channel |
| `POST /v1/communities/{id}/roles` | `[name(tstr), color(uint), position(uint), allow(uint), deny(uint), hoist(uint), mentionable(uint)]` | `201 [role_id(bstr16)]` |
| `PATCH /v1/roles/{id}` | the same seven fields, each `\|null`; null leaves a field alone | `204` |
| `DELETE /v1/roles/{id}` | — | `204` |
| `PUT /v1/communities/{id}/members/{user_id}/roles/{role_id}` | `[]` | `204` |
| `DELETE /v1/communities/{id}/members/{user_id}/roles/{role_id}` | — | `204`; `404` when the member does not hold the role |
| `PUT /v1/channels/{id}/overwrites/{kind}/{target_id}[?expect=<allow>,<deny>]` | `[allow(uint), deny(uint)]` | `204`; `409 E_CONFLICT` over another overwrite than the expected one; a change that would hide the channel from its author, unless the author is the owner or holds `administrator`, is `400` |
| `DELETE /v1/channels/{id}/overwrites/{kind}/{target_id}[?expect=<allow>,<deny>]` | — | `204`; `404` when there is no such overwrite; `409 E_CONFLICT` over another overwrite than the expected one; a change that would hide the channel from its author, unless the author is the owner or holds `administrator`, is `400` |

- **Rank.** A role's `position` orders it; higher is more senior. The owner is above every role;
  anyone else acts only on roles strictly below their own highest role. Creating, changing,
  moving, deleting, granting and revoking a role at or above it is `403 E_FORBIDDEN`.
- **No new authority.** A role's `allow` and `deny`, and an overwrite's, may name only bits the
  caller holds (for an overwrite, in that channel); a grant or revoke of a role that carries a bit
  the caller does not hold is refused the same way, and so is a grant or revoke of a role whose
  overwrite in any channel names a bit the caller does not hold in that channel (a role that opens
  a private channel the caller cannot see is not the caller's to hand out). `403 E_FORBIDDEN`.
- **`@everyone`** is the role at position 0, created with the community and held by every member.
  No other role may be created at or moved to position 0, `@everyone` is never moved, deleted,
  granted or revoked, and all of these are `400 E_INVALID_REQUEST`; its fields and bits may be
  changed like any other role's.
- `name` is 1–100 bytes of UTF-8 with no control character, `color` is at most `0xFFFFFF`
  (24-bit RGB), `position` is 1 to 2 147 483 647, `hoist` and `mentionable` are 0 or 1, and a
  community holds at most 250 roles. A bit outside § Permissions' table is `400`.
- `require_mod_2fa` (§ Communities) additionally gates a grant.
- **Overwrites.** `{kind}` is `0` (the target is a role of the channel's community) or `1` (the
  target is a member of it); anything else is `400`, and an unknown target is `404`. An overwrite
  may not allow and deny the same bit, nor carry a community-wide bit (§ Permissions), both `400`.
  A second `PUT` for the same target replaces the pair.
- **`expect`** names the two masks, in decimal, that a `PUT` or a `DELETE` was worked out from, as `GET …/overwrites` lists
  them; `0,0` is no overwrite. When the stored pair is another one, the answer is `409 E_CONFLICT` and nothing is written. The
  instance compares in the transaction that writes. A value of any other form, or two of them, is `400`. Without `expect`
  the last write wins. An instance older than this ignores it, so a client that sends it still compares the list with what
  it started from before its first write, and once more after its last. After a `409` it reads the list and goes on only if
  every overwrite of the channel is as its writes leave them. For somebody who is no longer a member only the second mask
  is compared, as leaving clears the first (below), and what cannot be set for them is `404` before it is a `409`.
- **Overwrites and the end of a membership.** In the transaction of a kick, a ban or a leave, the
  person's own overwrites (kind `1`) in every channel of the community lose their `allow` and keep
  their `deny`; one that denies nothing is deleted. So rejoining opens no channel again and escapes
  no deny, after a lifted ban too. While the person is away, `DELETE` removes the overwrite, and
  `PUT` may only take denies out of it: an `allow`, a deny it does not hold, or a person without an
  overwrite is `404`. The caller must hold the bits it takes out, not those that stay
  denied. A `PUT` that leaves no deny deletes the overwrite. The person ranks below every role
  while away, whoever set the deny. A deny that came from a role ends with the
  membership, as the role does. All of a person's overwrites are deleted with their account, and
  everybody's with the community; a deleted account is no member here, and gets no new overwrite.
  (Before server 0.7.0 the denies went too.)
- **No self-lockout.** A `PUT` or `DELETE` after which its author, neither the owner nor a holder
  of `administrator`, would no longer hold `view_channel` in the channel is `400`. It is checked
  after every rule above, so their `403` comes first, and an overwrite on oneself is no exception
  (the rank rule refuses it anyway).
- **Reading overwrites.** A client uses them with § Permissions to fold pins and `@everyone` (`04`).

### Bans

Every route below is `E`. A caller who is not a member of the community answers `404 E_NOT_FOUND`
exactly as an unknown community does. The three ban routes need `ban_members` community-wide and
the kick needs `kick_members` (§ Permissions); `403 E_FORBIDDEN` otherwise.

| Method and path | Request | Response |
|---|---|---|
| `PUT /v1/communities/{id}/bans/{user_id}` | `[reason(tstr), expires(uint\|null)]` | `204` |
| `DELETE /v1/communities/{id}/bans/{user_id}` | — | `204`; `404` when there is no such ban |
| `GET /v1/communities/{id}/bans` | — | `[[user_id, reason, by_user, created, expires(uint\|null), username(tstr), display(tstr)]]`, newest first; `username` and `display` are both `""` for a deleted account, and a client says so in words |
| `DELETE /v1/communities/{id}/members/{user_id}` (kick) | — | `204`; `404` when the target is not a member |

- **Rank.** Nobody may ban or kick the owner, and anyone but the owner acts only on a user whose
  highest role is strictly below their own; a caller who holds no role but `@everyone` acts on
  nobody, and nobody acts on themself. `403 E_FORBIDDEN`.
- A **ban** needs an account of this instance (`404` otherwise) but not a member: a ban may
  precede a join. It removes the membership, and `join` refuses the account while the ban stands.
  A second `PUT` replaces the reason, the moderator, the time and the expiry.
- `reason` is at most 512 bytes of UTF-8 with no control character but line breaks and tabs.
  `expires` is a unix second in the future and at most 3 153 600 000 seconds (a century) away, or
  null for a ban that stands until it is lifted; anything else is `400 E_INVALID_REQUEST`. A ban
  whose `expires` has passed no longer refuses a join but stays listed, as the moderation history,
  until it is lifted.
- A ban ends the target's timeout, whether they are a member or had left. A leave or a kick does
  not: it stands when they join again (`10` § Role delegation and human moderation API).
- A **kick** removes the membership and writes no ban: the user may join again at once. A kick,
  or a ban of a member, removes the membership and, after the commit, the instance sends
  `community_changed` (`02`) to the remaining members and once to the removed user.
- Lifting a ban re-adds the user to nothing; they join again.
- After a ban, a kick or a `leave` has committed, the instance, as the external sender (`02`
  § Roles), issues one `Remove` proposal for every live leaf of the user in every `text` and `call`
  group of the community's channels. Each freezes its group (`02` invariant 5) until a member
  commits it, so a user kicked while offline cannot read past the epoch that removes them; a
  `Remove` whose leaf is already gone is dropped (`02` invariant 6). The user's channel membership
  rows and what their own (kind 1) channel overwrites allow go in the same transaction as
  the membership, so a later rejoin starts from `@everyone` and the person's own denies. A kind-1
  overwrite whose target is not a member can still be deleted (the target's rank counts as 0);
  writing one still needs a member. The `Remove`s do not depend
  on the request: a client that disconnects after the `204` (or before it) does not cut them short,
  and a `Remove` that is still never issued is proposed by the instance's sweep, which, a page of
  groups at a time, proposes a `Remove` for every live leaf of an open `text` or `call` group whose
  user the channel ACL no longer admits and that no outstanding instance `Remove` targets.
- Every ban, lift and kick writes an audit row naming the moderator (`ban.create`, `ban.delete`,
  `member.kick`).

### Voice moderation

A moderator can server mute and server deafen a member of a community. Both are stored per member
and community, apply in every voice channel of the community, and are enforced by the SFU through the
member's call grant, so a modified client cannot get around them. DM and group-DM calls have no roles
and are out of scope. Every route below is `E`; a caller who is not a member of the community answers
`404 E_NOT_FOUND` exactly as an unknown community does.

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `PUT /v1/communities/{id}/voice-moderation/{user_id}` | `[muted(uint), deafened(uint)]`, each `0` or `1` | `204`; sets both flags (`[0, 0]` lifts both); `400 E_INVALID_REQUEST` for any other body; `404 E_NOT_FOUND` when the target is not a member; `403 E_FORBIDDEN` without the permission or the rank, and while the member is in a voice channel the caller views that denies the caller the permission | `mute_members` community-wide, and the rank rule of § Bans; a channel's overwrites can only take it away (below) |
| `GET /v1/communities/{id}/voice-moderation` | — | `200 [[user_id(bstr16), flags(uint)]]`: every member who is server muted or deafened, sorted by `user_id`; `flags` is `1` muted, `2` deafened, `3` both | community membership |
| `POST /v1/channels/{id}/voice/{user_id}/move` | `[to_channel_id(bstr16)]` | `204` once the member's devices are cut from `{id}`'s call (below); `404 E_NOT_FOUND` for a channel the caller cannot see, a target who is not a member, or a member with no device in `{id}`'s live call; `400 E_INVALID_REQUEST` for any other body, and unless `{id}` and `to_channel_id` are two different voice channels of one community; `403 E_FORBIDDEN` without the permission or the rank, and when the member could not view or connect in the destination (the built-in AFK channel's grant counts); `409 E_CALL_FULL` when the destination's live call is full; `409 E_BOT_NOT_MOVABLE` when the target is the managed Bot | `move_members` in `{id}` and in the destination, each with its channel's overwrites, and the rank rule of § Bans |
| `POST /v1/channels/{id}/voice/{user_id}/disconnect` | `[]` | `204` once the member's devices are cut from `{id}`'s call; `404 E_NOT_FOUND`, `400 E_INVALID_REQUEST` and `403 E_FORBIDDEN` as for a move, without the destination's | `move_members` in `{id}`, with its overwrites, and the rank rule of § Bans |

- **Who may.** Mute and deafen apply community-wide, so setting or lifting either needs
  `mute_members` at community level: the roles' permission as § Permissions resolves it without
  any channel overwrite (an overwrite that grants `mute_members` in one channel does not count).
  The rank rule is the one bans and kicks follow: nobody acts on the owner, anyone but the owner
  acts only on a member whose highest role is strictly below their own, and nobody acts on themself.
  Both checks are repeated under the community lock in the transaction that writes the row.
- **A channel's deny.** A channel's overwrites can only take the right away. A request that passed
  the body, the permission and the rank is refused `403 E_FORBIDDEN` while the member has a device
  in the live call of a voice channel (the devices whose identity, before any `#`, the call's SFU
  room lists, as for a move) that the caller can view and whose permissions, resolved with that
  channel's overwrites as § Permissions does, leave the caller no `mute_members`. A channel the
  caller cannot view is never consulted and its room is never listed, so the answer does not depend
  on whether the member is in one. The SFU is asked only about a channel that denies the caller; while
  it cannot list that room, the answer is `503 E_UNAVAILABLE` with `retry_after_ms` and nothing
  changes. This is read once, before the transaction.
- **Persistence.** The flags belong to the member's place in the community, not to a call or a
  membership: they survive leaving and rejoining any voice channel, and leaving and rejoining the
  community, until a moderator lifts them. A deleted community takes them with it.
- **The grant.** A member's call grant (the token a start mints, the `/rtc` admission, and every grant
  push) is computed from `speak`, `video` and `screen_share` as before and then: a server-muted
  member has neither the microphone source nor `screen_share_audio`; a server-deafened member has
  neither of them and `canSubscribe` false. The camera and the shared screen's picture stay. This
  holds in a listen-only grant too (a device penalised for media that is not dilla's, or in the AFK
  channel): a deafened device there may not subscribe either. Deafen implies mute, so lifting a deafen restores subscribing and also the microphone, unless a
  server mute is still set. The Bot is in scope: a muted Bot publishes nothing. A `PUT` that changes
  a flag recomputes and pushes the grant of every device of the target in every live call of the
  community after the commit; the SFU drops the audio tracks, or every subscription, at once,
  without a reconnect, and resubscribes the device by itself when subscribing is restored. Because
  the `/rtc` admission answers the moderated grant, a token minted before a mute cannot bring the
  microphone back on a rejoin: the client starts the call again for a new token. A read failure of
  the flags fails closed: no token is minted, the admission is refused, and a push falls back to the
  empty grant (neither publish nor subscribe) as a pending repair.
- **Telling clients.** Moderator state never rides op 50 `voice_state`: its flags stay within
  `0..31`, which the alpha.8 desktop requires (it drops a frame with a higher bit). After a change the
  instance sends op 54 `community_changed` (`02`) to the community's members, and clients read the
  list again with `GET …/voice-moderation`.
- **Move and disconnect.** Both act on one member's devices in the live call of a community voice
  channel `{id}`: the devices whose identity (before any `#`) the call's SFU room lists. Disconnect
  needs `move_members` in `{id}`; move needs it in `{id}` and in the destination, each resolved with
  that channel's overwrites as § Permissions does; the rank rule is the one above. Both checks are
  repeated under the community lock before anything is cut. A move is refused before anything is
  cut when the destination's live call is full (the advisory count of `POST …/calls`) or when the
  member could not view or connect there. The server cannot add a device to an end-to-end encrypted
  call group, so it decides and the client carries the move out, as for the AFK sweep (§ Voice): each
  device gets its pending reason (`4` moved, with `moved_to` the destination; `5` disconnected) before
  its removal from the room with its `#` shadows, a removal that fails puts back the reason it had,
  and then its relay is revoked and op 54 `community_changed` goes to the member's live connections.
  A moved device's client joins `moved_to`; a disconnected one stays out until its user joins again.
  Nothing stops that rejoin with a token minted after the action: a stored server mute or deafen is
  untouched by either action and still applies to the new grant. A token minted before it, by
  instance time, no longer admits the device to that call (from server 0.7.0): the `/rtc` admission
  refuses it with `403 E_FORBIDDEN`, a resume too, and a join that the admission let through just
  before the action is cut again when the SFU reports it joined. So a client's own retry with the old
  token does not bring the device back; starting the call again does. Three limits: the mark is the
  device's, not the call's, so until it ends (a new start, any admission, or 24 hours) a token for
  another call minted before the action is refused too; a start whose read of the call group's members
  failed, or an instance clock that stepped back, can make a new token count as an old one until the
  next start; and a device of the member that the SFU did not list at the action is not marked; a
  moderator who sees it there can cut it like any device. A move into the built-in AFK channel is the sweep's move: that channel
  hosts no call (`POST …/calls` there stays `403`), so the user is marked away in the community as
  the sweep marks one (§ Voice), and a client whose `moved_to` is the snapshot's `channel_id` joins
  nothing and shows the user in AFK. The managed Bot can be disconnected and muted like any member,
  but its runtime does not follow a move, so a move of it is refused `409 E_BOT_NOT_MOVABLE` before
  anything is cut. While the SFU cannot list `{id}`'s room, the answer to a move or a disconnect is
  `503 E_UNAVAILABLE` with `retry_after_ms`, and nothing is cut. When no removal goes through the
  answer is `500 E_INTERNAL` and nothing is recorded; when some but not all do, the action is
  recorded and the answer is still `500 E_INTERNAL`.
- **Records.** Each flag that changes writes, in the same transaction, one audit row naming the
  moderator (`voice.mute`, `voice.unmute`, `voice.deafen`, `voice.undeafen`; the target user, the
  community id as the detail) and one event of the community's voice moderation feed, which the
  managed Bot seals into a moderation case. A move or disconnect that cut a device writes, after
  the cut, one audit row (`voice.move` with the detail `<community> <from> <to>`, `voice.disconnect`
  with `<community> <channel>`, ids in hex) and one feed event. A feed event carries the actor, the
  target, the action (`1` mute, `2` unmute, `3` deafen, `4` undeafen, `5` move, `6` disconnect), the
  channel (all zero for the community-wide mute and deafen), the destination channel of a move (all
  zero otherwise), and the time; never content. Events are kept 30 days. A `PUT` that changes
  nothing writes nothing and answers `204`.

### DMs

A DM (`kind = 3`, two participants) or group DM (`kind = 4`, three or more) is a channel with no
community: `community_id` is null, `mode` is always `0` (end-to-end encrypted) and `visibility`
`0` (private). Its participants are the only users who see it; to anyone else every route below
and `GET /v1/channels/{id}` answer `404 E_NOT_FOUND`, exactly as an unknown channel does. Every
route is `E`.

| Method and path | Request | Response |
|---|---|---|
| `POST /v1/dms` | `[recipients([bstr16])]` | `201 [channel_id(bstr16)]` new; `200 [channel_id]` the existing 1:1 DM |
| `GET /v1/dms` | — | `[[channel_id, kind(uint), members([bstr16]), deleted([bstr16])]]`, newest first, ties broken by `channel_id`; `deleted` is the part of `members` whose accounts are deleted, in the same order, `[]` for none. A client that reads three elements is unaffected, and an older instance sends three. A participant who shares no community with the caller and is not marked has no name here |
| `GET /v1/channels/{id}/members` | — | `[[user_id(bstr16)]]`, ordered by `user_id` (bytewise) |
| `PUT /v1/channels/{id}/members/{user_id}` | — | `204` |
| `DELETE /v1/channels/{id}/members/{user_id}` | — | `204`; `404` when the user is not a participant |

- The participants of `POST /v1/dms` are the caller and `recipients`, duplicates dropped. Fewer
  than two (no recipient but the caller) is `400 E_INVALID_REQUEST`, and so is more than the
  instance's group-DM cap, `livekit.max_voice_participants` (so that every participant fits in the
  DM's call). An unknown account is `404`; a disabled or deleted one is `403 E_FORBIDDEN`
  (a disabled account is v1's block). `GET /v1/dms` marks only deleted accounts, but this does not
  keep a disabled one secret: who gets that `403` for somebody who is not marked can tell that the
  operator disabled the account.
- A **1:1 DM** is idempotent: its `channel_id` is derived, not random, as the first 16 bytes of
  `SHA-256("dilla dm v1" || lo || hi)`, where `lo` and `hi` are the two user ids sorted bytewise
  and the label is its 11 ASCII bytes. Either participant opening it again, from either side, gets
  `200` and the same id, which is also the `target_id` of its `text` and `call` groups
  (`01` § dilla_binding). The id is a name, not a capability: it opens nothing to a
  non-participant. A group DM's `channel_id` is random, because its membership changes.
- A DM's `text` and `call` groups are registered by a participant (`02` invariant 1) with a
  binding whose `community_id` is null and whose `target_id` is the `channel_id`; the instance
  proposes the `Add` of every other participant's devices (below). A participant's client never
  `Add`s anyone to a DM's `text` group (`01` "Client policy for proposals from members"): a device
  enters it by the Welcome of the commit that carries the instance's `Add`, or by its own external
  commit.
- The member routes set a **group DM**'s participants; any participant may add or remove any
  other, and themself. A 1:1 DM's pair is fixed, and a community channel's membership follows its
  permissions: `PUT` and `DELETE` on either are `403 E_FORBIDDEN`. `GET` lists a community
  channel's members for anyone who may view it. Adding past the cap is `400`; adding an unknown
  account `404`, a disabled or deleted one `403`; adding a participant again changes nothing.
- After a participant is added or removed and the change has committed, the instance, as the
  external sender (`02` § Roles), proposes an `Add` for every device of every participant that
  holds an available KeyPackage and is not already in the DM's `text` group, and a `Remove` for
  every live leaf of a user who is no longer a participant in its `text` and `call` groups. An
  `Add` or `Remove` the instance already has outstanding is not proposed again. A device with no
  available KeyPackage is not proposed; it is added by a later change once it has published one.
- Opening a DM and every add and remove write an audit row (`dm.create`, `channel.member.add`,
  `channel.member.remove`).

### Readable channels

A server-readable text channel (`kind = 0`, `mode = 1`; every `invite` or `discoverable` channel
is one) carries its messages through the routes below instead of an MLS group. The instance
stores each envelope (`04`) as sent and indexes its text for search. Every route is `E`. A caller
who may not view the channel gets `404 E_NOT_FOUND`, as for an unknown channel; for any other
channel — an end-to-end encrypted one, a voice channel or a category — every route answers
`403 E_CHANNEL_MODE`, and an end-to-end encrypted channel's messages go through
`POST /v1/groups/{id}/message` (`02`).

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `POST /v1/channels/{id}/messages` | `[envelope(bstr)]` | `[seq(uint), franking_tag(bstr 32), recv_ts(uint)]` | `send_messages`; `pin_messages` for a type 5 or 6 envelope, `add_reactions` for a type 3 or 4 |
| `GET /v1/channels/{id}/messages?from=&limit=` | — | `[[seq, sender(bstr16), envelope(bstr), franking_tag(bstr 32), created, edited\|null, deleted\|null]]` | `read_history` |
| `PATCH /v1/channels/{id}/messages/{seq}` | `[envelope(bstr)]` | `204` | the author, with `send_messages` |
| `DELETE /v1/channels/{id}/messages/{seq}` | — | `204` | the author only (`403 E_NOT_UPLOADER` for anyone else) |
| `GET /v1/channels/{id}/search?q=&limit=&before=` | — | `[[channel_id, seq, sender, snippet(tstr), score_micros(uint), created]]` | `read_history` |
| `PUT /v1/channels/{id}/read-state` | `[last_read_seq(uint)]` | `204` | `view_channel` |

- **Posting.** `seq` is the channel's own sequence (`GET /v1/channels/{id}` element 10), one step
  per message; `recv_ts` is the instance's clock and is the message's `created`. The instance is a
  receiver in `04`'s sense and refuses exactly what a client refuses, storing nothing partial: an
  envelope that is not a nine-element deterministic CBOR array, or any element of the wrong major
  type or length — `msg_id` and a non-null `thread_id` or `reply_to` 16 bytes, `k_f` 32, an
  attachment's `blob_id` 32, `key` 32 and `nonce` 12, an attachment a nine-element and a preview a
  four-element array — and an envelope of type 1 to 6 whose `reply_to` is null or that carries an
  attachment or a preview (`04` § Envelope), or a type 7 or 8 that breaks `04` § History envelopes,
  is `400 E_ENVELOPE_SHAPE`; a type 7 or 8 that passes `04`'s rules, or a `type` above 8, is
  `400 E_ENVELOPE_TYPE` (a readable channel stores no history envelope); and any bound of `04`'s § Envelope limits (`body` per type, 10 attachments,
  2 previews, `mime`, `name`, `thumb`, `url`, `title`, `description`, preview `image`) is
  `400 E_ENVELOPE_LIMIT`. The envelope of a `PATCH` is refused by the same rules. The body cap is
  `max_ciphertext_bytes` (§ Rate limits). Only a message's (type 0) or an edit's (type 1) `body` is search content,
  and only there does the instance count mentions: the number of distinct `<@…>` targets (a
  32-hex-digit user or role id, `everyone` or `here`), stored with the message for moderation.
- **Message references.** On a server-readable channel an envelope's `reply_to` and `thread_id`
  carry the target's channel `seq` as a big-endian uint64 in the low eight bytes, with the high
  eight bytes zero; in an end-to-end encrypted group they carry the target's `msg_id` unchanged,
  because there the server has no key to resolve (`04` § Envelope).
- **Envelope types.** A reaction (3, 4) needs `add_reactions` and a pin or unpin (5, 6) needs
  `pin_messages`; both are appended like a message, and clients fold them. An edit (1) or a delete
  (2) on `POST` is the alias of `PATCH` or `DELETE` on the `seq` its `reply_to` names: it is applied
  in place, not appended, and answers `204` with no body. A `reply_to` whose high eight bytes are
  not zero is `400 E_ENVELOPE_SHAPE`; a missing one is refused for every type 1 to 6 under Posting.
  An alias delete, being a `POST`, also needs `send_messages`.
- **Editing** is the author's alone (`403 E_FORBIDDEN` for anyone else) and takes a type 0 or 1
  envelope (`400 E_ENVELOPE_TYPE` otherwise). The instance re-franks the new envelope: `T` is
  recomputed over its `C`, the editing device and the edit's time, which the message records as
  `edited`, under the current franking key, and the key id is recorded with it. A tag over the
  replaced bytes could never verify.
- **Slow mode.** Inside `slowmode_seconds` of the caller's previous message in the channel, a post
  is `429 E_RATE_LIMITED` with `retry_after_ms` the time left; `bypass_slowmode` exempts the caller
  from slow mode only, never from `send_messages`. A
  deleted message still counts, so deleting and reposting does not reset the wait. Slow mode and
  `send_messages` apply to end-to-end encrypted posts too, through the upload class (`02` § Upload
  class): an end-to-end encrypted upload of class 1 (an edit, delete, reaction or pin) is neither
  checked for `send_messages` nor slowed; a two-element upload that names no class is refused
  (`400 E_INVALID_REQUEST`) from wire version 2.
- **Franking.** A readable envelope carries its `k_f` in the clear, so the instance computes `04`'s
  commitment `C` itself, unchanged. The tag `T` is `04`'s with two substitutions, because a
  readable channel has no MLS group: `channel_id` in place of `group_id`, and `0` for the epoch. The
  instance records which of its franking keys made the tag, so a report still verifies after a
  rotation.
- **Deleting** tombstones the message: its envelope becomes empty, it leaves the search index, and
  `GET` lists it with its `deleted` time; the franking tag stays for a report. Delete-for-everyone is
  the uploader's alone: anyone else, `manage_messages` or not, is `403 E_NOT_UPLOADER` (moderator
  deletion needs a signed moderation event, which this version does not define). An unknown or
  already deleted `seq` is `404`, and so is an edit of a deleted message. `{seq}` that is not a decimal uint
  is `400 E_INVALID_REQUEST`.
- **Live delivery.** Every accepted post, edit and delete is sent as `message.plain` (op 32, `02`)
  to every live connection of every user who may view the channel and is still a member of its
  community, the author included; `edited` and `deleted` are `1` on an edit's and a delete's frame,
  and a delete's `envelope` is empty.
- **Listing.** `from` is the first `seq` wanted (default: the first message); `limit` defaults to
  50 and is capped at 256.
- **Search.** `q` is words: a trailing `*` makes a word a prefix, text in double quotes is a phrase
  (`""` inside it is a quote), and a leading `-` excludes the word or phrase after it; every other
  character separates words. Matching folds case and diacritics (`haller` finds `håller`) and does
  not stem. A query with no word at all is `400 E_INVALID_REQUEST`; a query of exclusions only
  answers every message in scope without them. The scope is every server-readable text channel of
  `{id}`'s community the caller may view and read the history of. Hits are best first, ties broken
  by the newer `seq`; a `limit` outside 1 to 100 is 50; `before` returns only hits whose `seq`
  is below it. The snippet marks each match with `[` and `]`, and `score_micros` is the relevance
  score times 10^6, rounded, because deterministic CBOR carries no floats.
- **Read state** never moves backwards and never past the channel's newest `seq`: a lower value
  is ignored and a higher one is lowered to it.

### Blobs

An attachment's ciphertext (`04` § Envelope, `attachments`) is stored under its own SHA-256, `blob_id`, and
published into a channel by a **reference**. The reference is the access rule: a blob is read only
through a channel that holds a reference to it and that the caller may read. Every route is `E`,
works for a text channel of either mode, a voice channel and a DM, and answers `404 E_NOT_FOUND`
to a caller who may not view the channel, as for an unknown one; a category holds no attachments
(`403 E_FORBIDDEN`). `{blob_id}` is 64 lowercase hex characters (§ Identifiers). Bodies are raw
octets, `Content-Type: application/octet-stream`, never CBOR; the `PUT` answer and every refusal
are CBOR as everywhere else.

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `PUT /v1/channels/{id}/blobs/{blob_id}` | the ciphertext | `201 [blob_id(bstr 32), size(uint)]` when the bytes are new, `200` with the same body when they were already stored | `attach_files` (`409 E_NOT_UPLOADER` when the channel's reference to the blob is another user's) |
| `GET /v1/channels/{id}/blobs/{blob_id}` | — | `200` the ciphertext, or `206` for a `Range` request | `read_history` |
| `HEAD /v1/channels/{id}/blobs/{blob_id}` | — | `200` with the `GET` headers and no body | `read_history` |
| `DELETE /v1/channels/{id}/blobs/{blob_id}` | — | `204` | `view_channel`, and the uploading user only (`403 E_NOT_UPLOADER` for anyone else) |
| `POST /v1/channels/{id}/blobs/{blob_id}/confirm` | — (no body) | `204` | `view_channel`, and the uploading user only (`403 E_NOT_UPLOADER` for anyone else) |
| `PUT /v1/channels/{id}/history-blobs/{blob_id}?request=<hex>` | a history bundle part | `201 [blob_id(bstr 32), size(uint)]` when the bytes are new, `200` with the same body when they were already stored | the device holding the live claim on `request` in this channel (below) |

- **Uploading.** The instance hashes the body while it writes it and keeps it only when the digest
  equals `{blob_id}`; otherwise the answer is `422 E_INVALID_REQUEST` and nothing is stored. The
  body is hashed even when the blob is already stored: the upload is the proof that the caller
  holds the bytes, so knowing a `blob_id` is never enough to publish it into another channel, and
  a forward re-uploads. A body over `blobs.max_blob_bytes` is `413 E_TOO_LARGE`; a `Content-Type` other than
  `application/octet-stream` is `415 E_INVALID_REQUEST`; bytes an instance administrator removed
  are `410 E_PRUNED`, because content addressing would otherwise hand the removed name straight
  back. The reference a `PUT` creates is **pending**: it is read and deleted like any other, and
  its uploader confirms it before sending the message that names it. A channel holds one reference
  to a blob and it belongs to the user whose device made it: a `PUT` by that user into a channel
  that already holds their reference adds nothing and leaves it as it is, pending or confirmed
  (`200`); a `PUT` into a channel whose reference another user made is `409 E_NOT_UPLOADER` and
  leaves that reference as it is, so nobody else's upload can take over, or make expire, a
  reference a user confirmed or still has to. A forwarded attachment is therefore re-encrypted
  under a fresh key and re-uploaded as new bytes, never re-`PUT` as the same ciphertext. A
  client that uploads bytes for any reason — a forward, a restore, a readable-channel client, a
  test peer — confirms its reference; an unconfirmed reference expires after `blobs.pending_ttl`.
- **Quota.** `blobs.quota_bytes_per_user` bounds the ciphertext bytes of the distinct blobs a user
  references, from any of their devices, and of their backup objects (§ Backups); a blob in several
  channels counts once. An upload that
  would pass it is `507 E_STORAGE_FULL`, and so is any upload once it is reached; an upload that
  announces a `Content-Length` taking the user past the quota is refused before its body is read.
  `blobs.store_max_bytes` bounds the whole instance the same way (every stored blob counts,
  including one no channel references any more), `507 E_STORAGE_FULL` before the body is read.
- **Upload rate.** Each user may start `blobs.uploads_per_minute` uploads a minute and upload
  `blobs.upload_bytes_per_day` bytes a day (both refill continuously), attachment `PUT`s and the
  root backup `PUT` (§ Backups) drawing on the one budget; over either the answer is
  `429 E_RATE_LIMITED` with its `retry_after_ms`, before the body is read. Every byte the instance
  reads spends the day's budget, whether the upload is stored, refused or later deleted: deleting
  an attachment frees quota, never budget.
- **Reading.** `GET` answers `404 E_NOT_FOUND` whenever this channel holds no reference, even when
  the bytes exist, so the answer never says that an unreachable blob exists; `HEAD` has the same
  rule. The response carries `Content-Type: application/octet-stream`,
  `Content-Disposition: attachment`, `X-Content-Type-Options: nosniff`,
  `Content-Security-Policy: default-src 'none'; sandbox`, `Cross-Origin-Resource-Policy:
  same-origin`, `Cache-Control: private, max-age=31536000, immutable`, `Accept-Ranges: bytes`,
  `ETag: "<blob_id hex>"` and `Repr-Digest: sha-256=:<base64 of blob_id>:`, and no
  `Last-Modified`. `Range`, `If-Range`, `If-Match` and `If-None-Match` follow RFC 9110; an
  unsatisfiable range is `416` with a plain-text body, without the `ETag` and `Cache-Control`.
  A blob an instance administrator purged is `410 E_PRUNED` on `GET` and `HEAD` too.
- **Confirming.** `POST /v1/channels/{id}/blobs/{blob_id}/confirm` reads no body and answers `204`; confirming a confirmed reference is `204` again. No reference in this channel is `404 E_NOT_FOUND`; a reference another user's device made is `403 E_NOT_UPLOADER`; bytes an instance administrator purged are `410 E_PRUNED`. A pending reference older than `blobs.pending_ttl` (default 24 h; `0` turns this off) is removed by the instance as retention removes one, and the blob then follows the deletion rule below; references stored before this rule existed count as confirmed. What the instance learns of which message names a blob is in `08` § Residual trust.
- **Deleting.** `DELETE` removes this channel's **reference**, never the bytes. Only the user
  whose device made the reference may delete it, from any of their devices; anyone else —
  including a holder of `manage_messages` and the community owner — is `403 E_NOT_UPLOADER`.
  In a community's end-to-end encrypted text channel a moderator removes a file with a signed file
  removal instead (`10` § Removing files of a message). Deleting
  a reference that is already gone is `204`, so a retry is harmless. When the last reference to a
  blob anywhere goes, the instance marks the blob unreferenced, and unlinks the file once
  `blobs.gc_grace` (default 24 h) has passed with no reference created in between; a `PUT` that
  re-uploads the bytes inside that window keeps them.
  A client deletes the references of a message it discards before sending it and of a message it
  deletes for everyone (`04` § Semantics).
- **History blobs** (Part C wave 4). A part of a sealed history bundle (`06` § History bundle) is
  stored by `PUT /v1/channels/{id}/history-blobs/{blob_id}?request=<request_id hex>` from the
  device holding a claim on that history request (§ History) that has not lapsed, in this channel,
  by a user who may answer it: `share_history` and `view_channel` in a community channel,
  participation in a DM or group DM, and not under a timeout. A missing or malformed `request` is
  `400 E_INVALID_REQUEST`; any other caller, request, channel or a lapsed claim is
  `403 E_FORBIDDEN`, before a byte of the body is read. Hashing, `blobs.max_blob_bytes`, the
  `Content-Type`, purged bytes, `blobs.store_max_bytes` and the upload rate are as for an
  attachment. The reference is **confirmed** at once and expires **30 days** after it was stored,
  when the instance removes it and the blob follows the deletion rule above. A part whose claim
  lapsed without `done` (§ History) is removed sooner, at the instance's first sweep after the
  claim's expiry: a part is kept past its claim only when its device reported that request done
  under the claim it was stored in. A part counts toward its uploader's
  `blobs.quota_bytes_per_user` exactly as an attachment does (`507 E_STORAGE_FULL` past it, before
  the body is read when the `Content-Length` says so, and the part is not referenced), and its size
  also spends the claim's daily volume (§ History, `429 E_RATE_LIMITED` past
  `history.share_bytes_per_day`, and the part is not referenced). A re-`PUT` by the same device of
  a part it already stored in the channel is `200`, spends nothing again, and makes the part the
  live claim's, stored now and expiring 30 days on; bytes the channel already references as an
  attachment, or another device's part, are `409 E_NOT_UPLOADER`. The joiner reads the part through `GET
  /v1/channels/{id}/blobs/{blob_id}` (`read_history`), like an attachment.
- **Retention.** An attachment's retention is its community's archival retention: a reference
  older than the community policy's `retention_days` (§ Communities) is removed, and the blob then
  follows the deletion rule above. A community without `retention_days`, a DM and a group DM keep
  attachments indefinitely. Deleting a channel removes its references. Attachment retention never
  follows `02`'s 30-day delivery window, because an archive restore needs attachments far older.

### Server assets

Wire 8. A community's shared end-to-end encrypted assets (the soundboard's sounds) are stored like
attachments: the ciphertext under its own SHA-256, `blob_id`, published by a **community asset
reference**, which belongs to a community instead of a channel. Keys and metadata never reach the
instance: they travel in the community's `assets` group (`01` § The assets group, `04` § Asset
envelope). Every route is `E`. The body routes (`PUT`, `GET` and `DELETE …/assets/{blob_id}` and
`POST …/confirm`) stay on HTTP, as the channel blob routes do (§ Socket requests): the upload and
download carry binary bodies above a frame. `PUT …/assets/{blob_id}/edit` stays beside them. The reference
list (`GET …/assets?kind=`), the edit list (`GET …/asset-edits?kind=0`) and the
assets-group route are socket routes, as every list the app reads with its socket up. Bodies are raw
octets as in § Blobs, except the edit's, which is CBOR.

The **asset kind** is shared with the asset records of `04`: `0` is a sound, `1` a server icon
(wire 9) and `3` a custom emoji (wire 10). Kind `2`, a profile picture, is user-authored and lives
in the user avatar references (§ Accounts and devices), not here. Every other kind, `2` included,
is `400 E_INVALID_REQUEST` on every route that names a kind. Caps and the add and remove permission are per kind, in one table, so a later
kind adds a row, not a route:

| kind | stored ciphertext | live references per community | add and remove |
|---|---|---|---|
| 0 sound | at most 2 097 152 bytes | 48 | `manage_sounds` |
| 1 server icon | at most 3 145 728 bytes | 2 (the current icon and the one replacing it) | `manage_community` |
| 3 custom emoji | at most 262 144 bytes | 250 | `manage_community` (add; remove: only `manage_community`, not the uploader) |

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `PUT /v1/communities/{id}/assets/{blob_id}?kind=0\|1\|3` | the ciphertext | `201 [blob_id(bstr32), size(uint)]` new, `200` already present; `413 E_TOO_LARGE` over the kind's cap; `409 E_ASSET_LIMIT` at the kind's count cap; `422 E_INVALID_REQUEST` on a hash mismatch | kind 0: `manage_sounds`, kinds 1 and 3: `manage_community`; and not under a timeout |
| `POST /v1/communities/{id}/assets/{blob_id}/confirm` | — | `204` | the uploading user, not under a timeout |
| `GET /v1/communities/{id}/assets/{blob_id}` | — | `200` the ciphertext, `206` for `Range` | community membership, not a Bot |
| `HEAD /v1/communities/{id}/assets/{blob_id}` | — | as `GET`, no body | community membership, not a Bot |
| `DELETE /v1/communities/{id}/assets/{blob_id}` | — | `204`, also when already gone | the uploading user, or the kind's bit (kind 0: `manage_sounds`, kind 1: `manage_community`); kind 3: `manage_community` only; either way not under a timeout |
| `GET /v1/communities/{id}/assets?kind=0` | — | `200 [[blob_id(bstr32), uploader_user(bstr16), uploader_device(bstr16), created_ts(uint), size(uint), confirmed(uint)]]`, sorted by `created_ts` then `blob_id` | community membership, not a Bot |
| `PUT /v1/communities/{id}/assets/{blob_id}/edit` | `[base_rev(uint), sealed(bstr)]` | `200 [rev(uint)]`, `rev = base_rev + 1`; `404 E_NOT_FOUND` no confirmed reference; `400 E_INVALID_REQUEST` a reference of kind 1 or 3; `409 E_CONFLICT` `base_rev` is not the stored one; `413 E_TOO_LARGE` `sealed` over 512 bytes; `429 E_RATE_LIMITED` | the uploading user, or `manage_sounds`; not under a timeout |
| `GET /v1/communities/{id}/asset-edits?kind=0` | — | `200 [[blob_id(bstr32), rev(uint), editor_user(bstr16), editor_device(bstr16), edited_ts(uint), sealed(bstr)]]`, sorted by `blob_id`; `400 E_INVALID_REQUEST` for any other kind | community membership, not a Bot |
| `GET /v1/communities/{id}/assets-group` | — | `200 [group_id(bstr16)\|null]`: the community's open `assets` group, or `null` when it has none | community membership, not a Bot |

The routes follow § Blobs (the body, the headers, the hash, the quota, the upload rate and `Range`)
unless stated here:

- **Caps for kind 0.** A ciphertext of at most 2 097 152 bytes, checked on `Content-Length` before
  the body is read and on the bytes read (`413 E_TOO_LARGE`), and at most **48** live references,
  pending or confirmed, in the community: the 49th `PUT` is `409 E_ASSET_LIMIT` (`02` § Errors). The
  count and the insert happen under the community lock, so two racing uploads cannot both take the
  48th place.
- **Kind 1, the server icon.** A ciphertext of at most 3 145 728 bytes and at most **2** live
  references, pending or confirmed, so an icon can be replaced without first removing the old one; the
  third `PUT` is `409 E_ASSET_LIMIT`. Adding one needs `manage_community`, and every accepted delete
  writes the audit row `community.icon`. Everything else below holds for icons as for sounds.
- **Kind 3, custom emoji** (wire 10). A ciphertext of at most 262 144 bytes and at most **250** live
  references, pending or confirmed (at most 64 MB per community); the 251st `PUT` is
  `409 E_ASSET_LIMIT`. Adding one needs `manage_community`, and **only `manage_community` removes
  one**: an uploader who has lost the bit cannot delete their own (`403 E_FORBIDDEN`). Every
  accepted delete writes the audit row `community.emoji`. The list is `GET …/assets?kind=3`.
  Everything else below holds for emoji as for sounds.
- **Timeouts.** A member under a timeout cannot add, edit or remove sounds: `PUT`, confirm, `…/edit` and `DELETE`
  answer `403 E_FORBIDDEN`, as class 5 does (`02` § Upload class). Reading stays open to them.
  Server mute and deafen are voice penalties: they gate plays, not adds or removes.
- **One reference per blob.** A community holds one reference per `blob_id`, as a channel does, and
  receivers keep one catalog entry per `blob_id`, so the 48 references the instance counts are at
  most 48 sounds.
- **Reading** answers `404 E_NOT_FOUND` whenever the community holds no reference to the blob, as
  for channels, and `404` to a non-member exactly as to an unknown community. A Bot account reads
  nothing here (`404`).
- **Pending and confirmed** work as for channels: the uploader confirms before sending the add
  envelope; an unconfirmed reference expires after `blobs.pending_ttl`. Receivers ignore unconfirmed
  references (`04` § Asset envelope).
- **Deleting** removes the reference, not the bytes. Unlike a channel reference, a holder of
  `manage_sounds` may delete another user's sound reference: the instance enforces it as an ACL, reads
  no content and needs no signed moderation event. Every accepted delete writes an audit row
  `sound.delete` naming the actor and the uploader, and no id. After a delete the instance sends op 54
  `community_changed` to the community's members, so a client that missed the remove envelope still
  reconciles.
- **Editing** (migration 00072). The instance keeps at most **one edit per confirmed kind-0 reference**: a
  sealed new name and icon (`04` § Asset edit), which it cannot read. It checks only that `sealed` is 1 to 512
  bytes; an empty one is `400 E_INVALID_REQUEST`.
  - `base_rev` is the stored `rev` the editor saw in the list, `0` when there was no edit. If it is not the
    stored one, the answer is `409 E_CONFLICT` and nothing changes; else the new bytes replace the old ones
    under `rev = base_rev + 1`. The check and the write happen under the community lock, so of several edits
    made on one `base_rev` exactly one is stored.
  - The refusals come in this order, after those of the session and of a malformed path: `404` for a non-member
    and for a Bot, exactly as for an unknown community; `429`; the body's, which are `415` for a content type
    other than `application/cbor`, `408` for a body that stalls, `413` and `400`; `404` for no confirmed
    reference; `400` for a reference of another kind; `403 E_FORBIDDEN` for a member who is neither the uploader
    nor a `manage_sounds` holder, or who is under a timeout; `426 E_UPGRADE_REQUIRED` for a session below the
    wire version the community needs; `409`. So the uploader of a sound that was removed reads `404`, not `403`.
    The list answers the same `404` and `426`, and `400` for another kind.
  - Edit requests come out of a bucket per user, over all communities and devices: at most 20 at once, and one
    more every 3 seconds. A refused request counts too, except the `404` for a non-member.
  - An accepted edit writes an audit row `sound.edit` naming the actor and the uploader, and no id, and sends
    op 54 `community_changed`.
  - The list is one answer, never paged, with at most 48 rows in strictly ascending `blob_id`. A receiver refuses
    any other whole (`04` § Asset edit, which also says when it reads the list).
  - `edited_ts` is the instance's time of the edit, in seconds as `created_ts` is, and is the time a receiver
    judges the editor's key at. The instance reads its clock under the community lock, not when the request
    begins. `editor_user` and `editor_device` are those of the session.
  - An edit goes with its reference: a delete, a purge and the community's deletion remove it. It stays when its
    editor leaves or deletes their account; a device that joins after that cannot check it and shows the
    record's name until the sound is edited again (`04` § Asset edit). A backup holds it.
  - An instance from before the edits answers both routes `404` without a CBOR error body. A client then offers
    no editing. As after every status other than `200` it keeps what it held (`04` § Asset edit), which is
    nothing if the instance never had edits: then it shows the records' names.
- **The reference list is the authority.** Receivers accept a catalog entry only while its
  `blob_id` has a live, confirmed reference of the right kind (`04`), so a removal is final even if
  a remove envelope is lost, and a snapshot cannot bring back a removed sound. `created_ts` is the
  instance's time of the `PUT` and is the add time a receiver judges the uploader's key at (`03`
  § Device list).
- **GC.** When the last reference to a blob goes, the instance marks it unreferenced and unlinks it
  after `blobs.gc_grace`, as for every blob.
- **Retention.** Community references are outside the community retention sweep, which applies to
  channel content. They live until deleted, until the community is deleted, or until an instance
  administrator purges the blob (`410 E_PRUNED`).
- **Quota.** A sound counts against its uploader's `blobs.quota_bytes_per_user` and spends the
  upload-rate budget, as an attachment does.
- **A leaver's sounds stay.** Leaving, a kick or a ban does not touch that user's community
  references. A deleted account's references stay too and stop counting against any quota.
  "Manage sounds" holders can remove them.
- **The assets group route.** `GET /v1/communities/{id}/assets-group` names the community's open
  `assets` group. A client that reads `null` creates it with `POST /v1/groups` (`01` § The assets
  group); the loser of a creation race gets `409 E_GROUP_EXISTS` and reads this route again.

### GIFs

An optional GIF picker, per server. A server manager enters that server's Giphy API key in its settings; a server
without a key has no GIFs (every search and media route answers `404 E_NOT_FOUND`), and the web client shows no
picker. A DM client may use a shared community's existing routes after explicit consent; there is no DM GIF route,
and the existing community membership checks still apply. Every route is `E`.

| Method and path | Request | Response | Errors |
|---|---|---|---|
| `GET /v1/communities/{id}/gifs` | — | `[gifs(uint 0 or 1), rating(tstr)]`: whether the server has a key, and the rating (`g`, `pg`, `pg-13` or `r`). Never the key | `404` to a non-member |
| `PUT /v1/communities/{id}/gifs/key` | `[key(tstr)]`, 8 to 64 letters and digits | `204` | `403 E_FORBIDDEN` without Manage Server (the owner holds it), `400 E_INVALID_REQUEST` |
| `DELETE /v1/communities/{id}/gifs/key` | — | `204` | `403 E_FORBIDDEN` |
| `PUT /v1/communities/{id}/gifs/rating` | `[rating(tstr)]` | `204` | `403 E_FORBIDDEN`, `400 E_INVALID_REQUEST` |
| `GET /v1/communities/{id}/gifs/search?q=&offset=` | `q` is at most 100 bytes of text and may be empty (trending); `offset` is `0..4999` | `[[[gif_id(tstr), title(tstr), width(uint), height(uint), path(tstr)]], next_offset(uint or null)]`; 24 results a page, `path` is this server's own media path | `400 E_INVALID_REQUEST`, `404`, `429 E_RATE_LIMITED` (per member across all servers, 10 then 1 a second), `503 E_UNAVAILABLE` with `Retry-After` |
| `GET /v1/communities/{id}/gifs/media/{gif_id}?r=preview` | `gif_id` is a Giphy id (letters and digits, at most 64); `r` is `preview` or `full` | `200` the GIF, `Content-Type: image/gif` (a preview is at most 5 MiB, a full GIF at most 25 MiB) | `400 E_INVALID_REQUEST`, `404`, `429 E_RATE_LIMITED` (per member across all servers, 60 then 20 a second), `503 E_UNAVAILABLE` with `Retry-After` |

- **The key is write-only.** It is stored in the instance's settings table, never read back out by any route, and is in
  no reply, header, log line, audit detail or diagnostics line. Setting, replacing and removing it, and changing the
  rating, each write an audit row (`community.gifs.key_set`, `community.gifs.key_remove`, `community.gifs.rating`)
  whose detail is empty. Deleting the server forgets the key.
- **What each party sees.** Search and the picked GIF go through the instance, so Giphy sees the instance and never a
  person. The instance sees the search terms and which GIF a member picked and when, and can probably link a pick to
  the attachment that follows from its timing and size; it cannot read the message or learn who reads it. The GIF
  is sent as an ordinary encrypted attachment (`04` § Envelope), so a reader's client never contacts Giphy.
- **Client privacy in DMs.** Opening a DM performs no GIF status, search or media request. Only an explicit GIF-button
  press may check shared communities' status, most recently active first, to find a key. That status request contains
  no DM id, peer, content or search text. The client then names the selected server in a privacy notice; no search
  (including trending), preview or full media request is permitted before **Use GIFs**. **Not now** stores no consent.
  No available key leaves the picker closed. Consent and the last disclosed proxy are persisted only in the existing
  client settings store, scoped to instance, account and device, never sent as a server setting or synced to another
  device. Settings → Privacy reflects and revokes it; enabling there still requires the named-server notice before
  loading GIFs. A different selected proxy requires a fresh notice. Revocation stops subsequent requests and discards
  pending downloads; a file already added to the attachment tray remains there, and an already dispatched request
  cannot be recalled. The proxy and Giphy observe search text and media
  identifiers outside DM E2EE. Correlating a full fetch with the following encrypted upload's timing and size can let
  the instance infer which GIF was attached to the DM; encryption does not hide that correlation.
- **No URL comes from the caller.** The instance builds the one upstream URL from the checked `gif_id` and a host on a
  fixed allow-list of Giphy's own hosts, over HTTPS; a redirect off the list, a non-GIF content type or magic, a body
  over the cap (counted on the bytes, not the header), a timeout, a connection to a non-public address, or no free
  fetch slot is `503 E_UNAVAILABLE`.
- **Fetch slots.** A media or search request holds one of eight instance-wide slots (at most three per member and four per server) from
  before the upstream request until its reply is written; a request waits briefly for a slot before the `503`. The
  rating filters search; a media route fetches any Giphy id a member asks for.

### Backups

The sealed objects of `06-backup-archive.md`, for the session's own user: no route names a user.
The instance stores each object under `SHA-256(object)` in its blob store and cannot open it.

| kind | object | scope | `chunk_seq` | body cap | written |
|---|---|---|---|---|---|
| `0` | root (`06` "Header") | the user | `0` | 256 bytes | once |
| `1` | state (`06` "Header") | the user | `0` | 1,048,640 bytes (1 MiB + 64) | replaced by each `PUT` |
| `2` | archive chunk (`06` "Archive") | the writing device | `> 0` | 4,195,328 bytes (4 MiB + 1 KiB) | once per device and `chunk_seq` |
| `3` | archive manifest | the user | `0` | 1,048,640 bytes (1 MiB + 64) | compare-and-swap |
| `4` | settings section | the user | `0` | 262,208 bytes (256 KiB + 64) | compare-and-swap |
| `5` | read-marker section | the user | `0` | 262,208 bytes | compare-and-swap |
| `6` | blocks section | the user | `0` | 262,208 bytes | compare-and-swap |
| `7` | verifications section | the user | `0` | 262,208 bytes | compare-and-swap |

`{kind}` is one digit `0`–`7` and `{chunk_seq}` a plain decimal path segment without a leading zero
that fits a signed 64-bit integer: positive for kind `2` and `0` for every other kind. Any other
value of either (kind `8`, chunk `0` of kind `2`, chunk `1` of a section) is `404 E_NOT_FOUND`. A
chunk is stored under the session's own device and read or deleted by naming its device in the
query, `?device=<32 lowercase hex>`; the user is always the session's. A chunk read or delete
without exactly one well-formed `device` is `400 E_INVALID_REQUEST`, and so is a `device` on any
other route here.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `PUT /v1/backups/{kind}/{chunk_seq}` | E | `[object(bstr)]`; kinds `3`–`7` also `If-Match: "<version>"` or `If-None-Match: *` | kinds `0`–`1`: `201 [blob_id(bstr 32), size(uint)]` when the user had no object of this kind, `200` with the same body when it was replaced or already held these bytes. Kinds `2`–`7`: `201` or `200 [blob_id(bstr 32), size(uint), version(uint)]` |
| `GET /v1/backups` | E or P | — | `[[kind(uint), chunk_seq(uint), size(uint), created(uint)]]` for kinds `0` and `1` only, kind `0` first; `[]` when none |
| `GET /v1/backups/index` | E or P (socket) | — (optional cursor `?after_kind=&after_device=&after_seq=`) | `[rows, next]`: `rows` is `[[kind(uint), device_id(bstr 16), chunk_seq(uint), size(uint), created(uint), version(uint)]]` for kinds `2`–`7` after the cursor, ordered by kind, then device, then `chunk_seq`, at most 1,000; `device_id` is all zero for kinds `3`–`7`. `next` is `[kind(uint), device_id(bstr 16), chunk_seq(uint)]`, the last row's key, when more rows follow, and `null` when this page holds the last row; `[[], null]` when none |
| `GET /v1/backups/{kind}/{chunk_seq}` | E or P | — (kind `2`: `?device=`) | kinds `0`–`1`: `[object(bstr), created(uint)]`; kinds `2`–`7`: `[object(bstr), created(uint), version(uint)]`; `404 E_NOT_FOUND` when none is stored |
| `DELETE /v1/backups/2/{chunk_seq}?device=` | E | — | `204`; `404 E_NOT_FOUND` when the user holds no such chunk (another user's device included) |
| `DELETE /v1/backups/{kind}/{chunk_seq}`, any other kind | E | — | `501 E_INTERNAL`: not served |

- **Shape.** `object` is a stored object of `06`, `[1, nonce(bstr 12), ciphertext(bstr)]` in
  deterministic CBOR with at least 16 bytes of ciphertext, for every kind; anything else is
  `400 E_INVALID_REQUEST`. A root object is exactly 103 bytes (`400 E_INVALID_REQUEST` otherwise).
  The body is at most the kind's cap in the table above (`413 E_TOO_LARGE`).
- **Two lists.** `GET /v1/backups` keeps its wire-6 shape, the root and the state object only,
  because an alpha.9 client decodes it strictly. Kinds `2`–`7` are listed by `GET /v1/backups/index`,
  a socket route with no HTTP form (§ Socket requests); the objects themselves stay on HTTP (large
  bodies, and the compare-and-swap rides on request headers, which a socket request does not carry).
- **Index pages.** The index is paged so its response stays far inside the gateway frame
  (`max_frame_bytes`, 197,120 bytes by default; a frame over it takes the connection down): at most
  1,000 rows, whose worst case is 55 bytes each, about 55 KiB a page. A first request names no cursor.
  The next one passes the previous page's `next` as `after_kind` (one digit `2`–`7`),
  `after_device` (32 lowercase hex) and `after_seq` (decimal, no leading zero) and gets the rows
  strictly after that key. All three appear once each or none does; anything else is
  `400 E_INVALID_REQUEST`. A client reads until `next` is `null`, never stopping on a short page.
- **Compare-and-swap (kinds `3`–`7`).** Each object carries a `version`, the count of its writes. A
  `PUT` names the version it read, `If-Match: "<version>"` (decimal, quoted, no leading zero), or
  `If-None-Match: *` for the first write; exactly one of the two. Neither is `428 E_INVALID_REQUEST`;
  both, another value, or a malformed one is `400 E_INVALID_REQUEST`. These are checked before a byte
  of the body is read. When the condition does not hold (`If-None-Match: *` and an object is stored,
  or `If-Match` naming a version other than the stored one, or naming one when none is stored) the
  answer is `409 E_BACKUP_CONFLICT` whose extra element is the stored version, `0` when there is
  none (`02` § Errors); nothing is stored and the refused bytes are removed at once. The client
  fetches that version, merges, reseals and sends it again. On success the stored version is the
  previous one plus 1 (`1` for the first write) and the answer names it. The replaced bytes go
  at once, as for the state object below. One user's writes of kinds `1`–`7` are serialised, so of
  two devices writing from the same version exactly one gets `200` and the other `409`.
- **Archive chunks (kind `2`) are written once** per user, writing device and `chunk_seq`, and carry
  version `1`. The same bytes again answer `200`; different bytes answer `409 E_INVALID_REQUEST`
  and the stored chunk stays. A chunk `PUT` takes no precondition. Any device of the user reads any
  of the user's chunks. `DELETE /v1/backups/2/{chunk_seq}?device=` removes one chunk of the user,
  written by any of the user's devices, and lets go of its bytes as a replacement does.
- **Account changed.** After a committed `PUT` of kinds `3`–`7`, the instance sends op 13
  `account_changed [kind, version]` (`02` § Control) to every connection of the user's other
  devices, never to the writing device. It is not replayed: a device that was offline reads
  `GET /v1/backups/index` when it connects and fetches each kind whose version is newer than its own.
  After an accepted `PUT` of the user's own device list it sends op 13 `[1, list_version]` the
  same way: kind `1` there means "your own device list changed; read it" (`02` § Control).
- **The root object is written once.** The first `PUT` of kind `0` stores it; the same bytes again
  answer `200` and change nothing; different bytes answer `409 E_INVALID_REQUEST` and the stored
  object stays. A stolen enrolled session can upload a junk root before the owner's first upload;
  the owner's first upload then gets `409`, fetches the stored root, compares it, and raises
  `E_ROOT_MISMATCH` with an alert. The server's `409` detail reveals nothing about stored bytes.
- **The state object is replaced.** Each `PUT` of kind `1` replaces it; the replaced bytes, when
  nothing else names them, are deleted at once (their blob row in the replacing transaction, their
  file right after it, after a re-check that no reference or backup object names them again),
  never kept for `blobs.gc_grace`. One user's state replacements are serialised, so concurrent
  `PUT`s from two devices leave the last committed object and no other. An upload of the same bytes
  (a backup or an attachment `PUT`) racing that delete either records before it and keeps the
  bytes, or finds them gone in its own transaction and answers `503 E_UNAVAILABLE` with a short
  `retry_after_ms`, recording nothing; sent again, the bytes are stored anew.
- **Storage.** Backup objects count against `blobs.store_max_bytes` (new bytes that would pass it
  are `507 E_STORAGE_FULL` and nothing is stored). Kinds `0`, `1` and `4`–`7` count toward the
  uploader's `blobs.quota_bytes_per_user` together with their attachments, each distinct blob once
  (§ Blobs); an upload that would take the user past it is `507 E_STORAGE_FULL` and the stored
  object stays. The archive (kind `2` chunks of every device of the user, and the kind `3`
  manifest) counts instead toward `backups.archive_quota_bytes_per_user` (`0` turns it off; unset,
  it is 2 GiB, or `blobs.store_max_bytes` when that is set and smaller; only a value the operator
  writes above a set `blobs.store_max_bytes` is refused at startup), each distinct blob once, and not toward
  `blobs.quota_bytes_per_user`. An archive upload that would take the user past it is
  `507 E_STORAGE_FULL` carrying two extra elements, `[code, detail, null, used(uint), quota(uint)]`
  (`02` § Errors): `used` is what the user's archive stores without the refused object and `quota`
  the bound; nothing is recorded and the stored objects stay. Every other `E_STORAGE_FULL` carries
  no extra element. A device over the archive quota frees room by deleting chunks
  (`DELETE /v1/backups/2/{chunk_seq}`): a deleted chunk leaves the count at once, its bytes deleted
  as a replaced object's are. A replaced object (kinds `1` and `3`–`7`) leaves its count, and the
  quota check for a replacement is the delta over the object it replaces: a replacement no larger
  than its predecessor never fails its quota, even for a user already at or past it, so re-sealing
  the state object (which revoking another device starts with) is never refused for storage, and
  neither is a manifest that drops chunks. A chunk is checked whole, as the root is. An object whose bytes an instance administrator removed (§ Admin) is `410 E_PRUNED` and nothing
  is stored, as for a blob: content addressing would otherwise hand the removed name straight back.
- **Pending.** The reads (the two lists and `GET /v1/backups/{kind}/{chunk_seq}`) admit a
  `pending` session (`02` § Device sessions item 4), so a device entering the recovery key reads
  the objects before it holds a credential; `PUT` and `DELETE` need an `enrolled` one
  (`403 E_FORBIDDEN`).
- Every route spends the device session's `read` or `write` bucket (§ Rate limits). A `PUT` of the
  root (kind `0`) or of the archive (kinds `2` and `3`) also spends the user's blob upload budget
  exactly as an attachment upload does (§ Blobs, "Upload rate"): one upload of
  `blobs.uploads_per_minute` and the bytes it reads of `blobs.upload_bytes_per_day`,
  `429 E_RATE_LIMITED` with its `retry_after_ms` over either, before the body is read. A `PUT` of
  the state object (kind `1`) or of an account section (kinds `4`–`7`) does not touch that shared
  budget: on it, a stolen session of the same user could keep it empty and so refuse the owner the
  state `PUT` that revoking the thief's device starts with, or stop the owner's devices syncing. It
  spends the device session's `write` bucket and a per-device daily byte budget (refilling
  continuously, every byte read counted, a compare-and-swap `PUT` refused `409` included),
  `429 E_RATE_LIMITED` with `Retry-After` and its `retry_after_ms` past it, before the body is read
  and with nothing stored; another device of the same user keeps its own. The two kinds have
  separate budgets, so no amount of section traffic can refuse a device its state `PUT`:
  - **State object (kind `1`):** 64 MiB a day (67,108,864 bytes), 64 objects at the body cap.
  - **Account sections (kinds `4`–`7`):** `blobs.section_bytes_per_device_per_day`, default
    256 MiB (268,435,456 bytes, about 182 KiB a minute of refill), floor 1 MiB. A device's sync loop
    uploads a section only when it is dirty, padded to 4, 16, 64 or 256 KiB, on a 60 s tick. The
    section that changes all day, the read markers, at the 64 KiB bucket on every tick for a day is
    1,440 × 64 KiB = 90 MiB, 180 MiB if every upload is retried once after a `409`, which leaves
    76 MiB for the other three sections. The worst case, all four sections at 256 KiB on every tick,
    is 4 × 256 KiB × 1,440 = 1,440 MiB (about 1.4 GiB) a day and is not budgeted: such a device
    drains a full budget in about five hours and is then held to the refill rate. A client answered
    `429` keeps the section dirty, waits `retry_after_ms` before its next section upload (its tick
    backs off), and then uploads the section as it stands; its state `PUT` is never waited on.

  With the replaced object deleted at once, one device's `PUT`s hold at most one object of each
  replaced kind on disk.

### History

A person who gains an end-to-end encrypted text channel they did not already have asks its members
for its recent history (Part C wave 4). The instance raises a **history request** per device and
picks no sharer: it tells the members who may answer, and the first of their devices to claim the
request seals a bundle of what it holds (`04`, envelope types 7 and 8) to the joiner, within the
channel's history policy (§ Channels). The instance stores ids, an epoch and a state, never content.

**Who may answer.** In a community channel, the members who hold `view_channel` and
`share_history` (§ Permissions). In a DM or group DM, every current participant but the joiner: no
one there holds `share_history`, and the instance cannot read the participants' opt-ins (type 8 is
end-to-end encrypted), so the sharing client shares only when every member has opted in.

**Raising.** A request is raised in the transaction of the commit that adds the device to the
channel's text group, for each device the commit adds that was not a current member before it, when
all of these hold (`02` § Gateway frames, op 22):

- the channel is a community text channel, a DM or a group DM, in E2EE mode, and its history policy
  is not `0` (a channel with no stored policy reads `30`);
- the device's person is not a Bot, and holds `view_channel` and `read_history` in the channel;
- the person gained the channel with this membership. The **membership start** is the person's
  `channel_members` row for the channel when there is one (taken no earlier than their community
  membership), else when they joined the community. It must be no earlier than the creation of the
  text group (someone who held the channel before its group existed already had it), and later than
  the conversation's creation for a DM or group DM (its founding participants had it from the
  start). And no other device of the person held a leaf of the group before the commit, unless
  this membership already raised a request: a sibling device of the same new membership joins it;
- the device existed when its person gained the channel: its creation is no later than the
  membership start. A device added later beside a sibling device that still holds a leaf is a new
  device of a member, which holds the history there or restores it from its own archive (`06`).

**A returning device** (alpha.30) raises a request though its person's membership is older than
the group or the device: in a community text channel, never a DM or group DM (there the sharer's
own check that the joiner is new is the protection), the device is unrevoked, not quarantined and
created after the group (a device older than the group is a founding member's of a new channel and
raises none), its person is not a Bot and holds `view_channel` and `read_history`, and no other unrevoked device
of theirs held a leaf of the group before the commit. It is the member who signs in on a fresh
install and has no archive to restore. Its request is dated by the commit (the membership key is
the time it was raised, not the membership start), and it is raised only while no request of that
device in the channel is dated at or after the person's membership start: one per device and
membership, so a resync or a re-sent `Add` raises nothing more. It stands while the person keeps a
membership that started no later than the request. Its fingerprint rows never start before the
person's membership start (below). A stolen password and second factor that enrol a device get the
same history as the member's own new device would.

The commit that raises a person's first request in a community channel whose audience is derived
from roles writes their `channel_members` row at the membership start, so a later re-derivation of
the channel's members, which stamps a missing row with its own time, does not move it. At most one
request exists per channel, device and membership: a resync, a heal, a re-sent `Add` or a role
granted to many people at once, split over several commits, raises one request per device and
channel; leaving the community and joining again, or losing a channel and regaining it, is a new
membership and raises a new one.

**States.** `0` open, `1` claimed, `2` done, `3` expired. A claim lasts
`history.claim_seconds` (default 600); a claim that lapsed is open again, and the device that held
it can no longer report it done. A request still open or claimed 30 days after it was raised
expires, and so does one whose joiner no longer holds the membership it was raised for (left the
community or the conversation, lost `view_channel` or `read_history`, or lost the channel and
regained it), one whose channel was deleted, and every open or claimed request of a channel whose
policy is set to `0`. The instance sweeps them hourly; a claim also checks the policy and the
joiner first.

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `GET /v1/history/requests` | E | — | `200 [[request_id(bstr16), channel_id(bstr16), joiner_user(bstr16), joiner_device(bstr16), join_epoch(uint), depth_days(uint)]]`: at most 100 open requests (a lapsed claim's included), in channels the caller may answer (above) and whose policy is not `0`, never the caller's own; `depth_days` is the channel's current policy, `4294967295` for all |
| `GET /v1/history/requests/{id}` | E | — | `200 [state(uint), claimant_user(bstr16\|null), claimant_device(bstr16\|null), depth_days(uint)]`, to the joiner's own device only, while the joiner holds the membership it was raised for; every other caller, and an unknown request, is `404 E_NOT_FOUND`. A lapsed claim reads `0` with no claimant |
| `POST /v1/history/requests/{id}/claim` | E | — | `200 [claim_expires(uint)]`, a unix second. `404 E_NOT_FOUND` for an unknown request or a channel the caller cannot view; `403 E_FORBIDDEN` to a caller who may not answer it (above) and to the joiner; `409 E_CONFLICT` when another device holds a live claim, or the request is done or expired, or the channel's policy is `0` or the joiner no longer holds the membership (both expire it here); `429 E_RATE_LIMITED` with `retry_after_ms` when the channel already has `history.max_claims_per_channel` (default 2) live claims, the wait until the first lapses, or when the claims the caller took in the channel over the last 24 hours, a lapsed claim's included, reach `history.shares_per_day` (default 20) or the bytes the instance measured on them (history envelopes and history blobs, below) reach `history.share_bytes_per_day` (default 256 MiB), the wait until its oldest counted claim is a day old. The limits and the claim are one step: of racing claims exactly one is answered `200`, and concurrent claims never pass a limit |
| `POST /v1/history/requests/{id}/done` | E | `[parts_bytes(uint)]`: the bytes of the bundle the claimant sent, as information only (no limit counts it) | `204`, from the claimant device of a live claim. `403 E_FORBIDDEN` from any other device or a caller who may not answer it; `409 E_CONFLICT` when the request is done or expired, or the caller's claim lapsed; `400 E_INVALID_REQUEST` for any other body |
| `GET /v1/history/requests/{id}/fingerprints?group=<hex>&from=<seq>&limit=<n>` | E | — | `200 [[seq(uint), epoch(uint), uploader_user(bstr16), uploader_device(bstr16), C(bstr32), T(bstr32), recv_ts(uint)]]`, the fingerprint rows (`02` § Retention) the joiner checks a bundle against (`04` § Joiner check), to the joiner's own device only, while the request is claimed with a claim that has not lapsed, or done, and the joiner holds the membership it was raised for; every other caller, an unknown request, an open or expired one, and a channel whose policy is `0` get `404 E_NOT_FOUND`. `group` is the request's text group, whose rows stop below the join commit's epoch, or an earlier text group of the channel that closed before the request was raised; any other group is `404 E_NOT_FOUND`, a missing or malformed one `400 E_INVALID_REQUEST`. The rows start at the channel's depth counted back from when the request was raised (`recv_ts` ≥ that time − `depth_days` days; every row for all), and for a returning device's request never before the joiner's membership start (`recv_ts` ≥ the later of the two), from seq `from` (default 0), at most `limit` (1 to 1000, default 1000) in seq order. Rows of history envelopes (class 2) are left out. The rows outlive the ciphertext |

**Volume.** A claim's daily volume is spent by what the instance measures: the size of each class-2
upload the claimant makes (`02` § Upload class) and of each history blob it stores (§ Blobs), never
by `parts_bytes`. A class-2 upload or a history blob that would take the sharer's bytes in the
channel over the last 24 hours past `history.share_bytes_per_day` is `429 E_RATE_LIMITED` with
`retry_after_ms` until the oldest counted claim is a day old, and spends nothing.

**Quota.** A history blob also counts toward its uploader's `blobs.quota_bytes_per_user`, with
their attachments and backup objects, exactly as an attachment does (§ Blobs, `507
E_STORAGE_FULL`); the daily volume above is spent on top of it. A sharer at their quota therefore
cannot share until they free room. The parts of a claim that lapsed without `done` are removed at
the instance's first sweep after the claim's expiry, which frees their quota; the parts of a done
request stay for their 30 days. A history envelope (class 2) is a group message, not a blob, and
counts toward no quota.

A sharer that was not connected when op 22 went out reads `GET /v1/history/requests` after its next
`ready`. The joiner's device learns its request id from the bundle (`04`, the bundle's
`request_id`) and reads `GET /v1/history/requests/{id}` to follow the request; nothing it reads
there is needed to open the bundle.

### Voice

A call happens in a voice channel, a DM or a group DM, and its media keys come from the channel's
**call group** (`01`, group kind 1), which its clients register as for any group. A call is keyed by
the call group's call id (`mls_groups.call_id`, the channel id for a call group the instance
registered), so every device of the group lands in the same call. Every route below is `E`; a
caller who may not view the channel gets `404 E_NOT_FOUND`, as for an unknown one.

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `POST /v1/channels/{id}/calls` | `[]` or `[vdec(tstr)]` | `201 [call_id(bstr16), group_id(bstr16), livekit_url(tstr), token(tstr), ice_servers([[urls([tstr]), username(tstr), credential(tstr)]]), caps([max_audio_bitrate_bps(uint), max_share_bitrate_bps(uint), vp9(uint)])]` when the call is opened, `200` with the same body when it is already live; a `201` that opens a DM or group-DM call carries a seventh element, `rung([user_id(bstr16)])`, the users this start rang (see **Ringing**); `409 E_CALL_FULL`; `429 E_RATE_LIMITED` with `retry_after_ms` (a few milliseconds, transient) when the device was cut from the relay in the same millisecond or while the request was served; after the relay credential is minted, the refusal its gate would have given (`403 E_FORBIDDEN` barred, `403 E_LEAF_NOT_CURRENT`, `404 E_NOT_FOUND` without `view_channel`, `403 E_FORBIDDEN` without `connect`) when that changed while the request was served; `503 E_UNAVAILABLE` with `retry_after_ms` when the call ended as the request opened it (see **Ending**) | `connect`, and a current leaf of the call group |
| `POST /v1/calls/{call_id}/share` | `[]` | `204` once the device holds a sharing slot and the SFU holds its new permission; `409 E_CALL_SHARERS_FULL`; `404 E_NOT_FOUND` when the call has ended or the device is not in its room; `403 E_FORBIDDEN` while the device's removal or demotion in the call is pending or the device is barred | `connect`, `video` or `screen_share`, and a current leaf of the call's group |
| `DELETE /v1/calls/{call_id}/share` | — | `204`, also when the device held no slot or the call has ended | `view_channel` |
| `POST /v1/calls/{call_id}/rtt` | `[ms(uint)]` or `[]` | `204` once the SFU carries `ms` (0..5000, the device's round-trip time to the SFU in whole milliseconds) as the device's participant attribute `dilla.rtt`, or, with `[]`, no longer carries one (the client is paused or reconnecting; a clear is never rate limited and is a no-op when nothing is set); only the caller's own identity and only that key are written, through the SFU's admin API; `400 E_INVALID_REQUEST` for any other body; `429 E_RATE_LIMITED` with `retry_after_ms` for a second value within 1.5 s; `404 E_NOT_FOUND` when the call has ended or the device is not in its room | `view_channel`, and a current leaf of the call's group |
| `POST /v1/calls/{call_id}/stats` | `[candidate_type(uint), relay_protocol(uint\|null), rtt_ms(uint), fraction_lost_permille(uint), decrypt_failures(uint), frames_encrypted(uint)]` | `204`; `429 E_RATE_LIMITED` above one report per device per 5 s; `404 E_NOT_FOUND` once the call has ended; `403 E_FORBIDDEN` for a barred device; `400 E_INVALID_REQUEST` for `decrypt_failures` or `frames_encrypted` above 1048576 | `view_channel` and `connect`, and a current leaf of the call's group |
| `DELETE /v1/calls/{call_id}` | — | `204`, also when the call has already ended or its call group is closed; `403 E_FORBIDDEN` for a barred device and for a device that is listen-only in the call's room for media that is not dilla's | `view_channel` and `connect`, and a current leaf of the call's group while that group is open |
| `DELETE /v1/calls/{call_id}?if_alone=1` | — | as `DELETE /v1/calls/{call_id}`, but a live call ends only while the caller's device holds a current leaf and no other non-bot member remains (managed-bot leaves are ignored), checked under the group lock that every commit takes; `409 E_CALL_NOT_ALONE` otherwise, and nothing ends; `400 E_INVALID_REQUEST` for any other value of `if_alone` | as `DELETE /v1/calls/{call_id}` |
| `GET /v1/channels/{id}/call` | — | `200 [group_id(bstr16\|null), call_id(bstr16\|null), participants([[user_id(bstr16), device_id(bstr16), flags(uint)]])]`; `400 E_INVALID_REQUEST` for a text channel or a category | `view_channel`, or a participant of the DM or group DM |
| `GET /v1/communities/{id}/calls` | — | `200 [[channel_id(bstr16), call_id(bstr16), participants]]`, the live calls of the voice channels the caller may view, sorted by `channel_id`, unpaginated; `404 E_NOT_FOUND` for a non-member | membership |
| `POST /v1/calls/{call_id}/decline` | `[expires_ts(uint)]` | `204`, also when the user was no longer ringing or `expires_ts` names no ring; `400 E_INVALID_REQUEST` for a call of a community voice channel or a malformed body; `404 E_NOT_FOUND` for an unknown or ended call | a participant of the call's DM or group DM |
| `GET /v1/communities/{id}/afk/settings` | — | `200 [channel_id(bstr16\|null), timeout_seconds(uint)]`: the built-in AFK channel and its timeout (default `300`) | `manage_community` |
| `PUT /v1/communities/{id}/afk/settings` | `[timeout_seconds(uint)]`, or `[channel_id(bstr16), timeout_seconds(uint)]` when `channel_id` is the built-in AFK channel | `204`; timeout is one of `60, 300, 900, 1800, 3600` (there is no "off"); the channel is never chosen here: `400 E_INVALID_REQUEST` `the AFK channel is built in; send [timeout_seconds]` for any other `channel_id`, `null` included, and `400 E_INVALID_REQUEST` for any other timeout | `manage_community` |
| `GET /v1/communities/{id}/afk` | — | `200 [channel_id(bstr16\|null), timeout_seconds(uint), [], pending(uint), away([[user_id(bstr16), since_ts(uint)]]), moved_to(bstr16\|null)]`: the built-in AFK channel; the third element is always the empty array (web3.8's retired occupant list, kept so a web3.8 parser still reads it); `pending` is the calling device's pending cut, a reason code (the dilla CBOR subset has no booleans): `0` none, `1` the sweep moved the device, `2` the device was cut because its user chose AFK (`PUT …/afk/away`), `3` another device of the same user joined voice and took it over (§ Voice, one device in voice), `4` a moderator moved the device to `moved_to` (§ Voice moderation), `5` a moderator disconnected the device; it is device-scoped, so every community's snapshot reports it to that device, a read does not consume it, and it lasts through gateway disconnects until an admission of that device clears it, at most 24 hours (held in memory; a restart drops it with the calls); a client reads any value it does not know as pending; `away` is the community's away roster (below), sorted by `user_id`, at most 1024 entries, `since_ts` the unix second each member became away; `moved_to` is the voice channel a moderator moved the device to while `pending` is `4`, and `null` otherwise (it is device-scoped like `pending`, so every community's snapshot carries it). A client that reads four or five elements is unaffected, and one that knows only `0` to `3` reads `4` and `5` as pending. A community with no live AFK channel gets one here first; `channel_id` is `null` only if that fails. `away` is empty whenever `channel_id` is `null` for the caller, so the roster goes only to those who may reach the AFK channel, the audience of `afk_away` | community membership |
| `PUT /v1/communities/{id}/afk/away` | `[]` | `204`; the caller's user goes to the AFK channel: the user is first marked away in this community (a member already away keeps the earlier `since_ts`; a user who holds no gateway connection, or one of whose devices was admitted to a call meanwhile, is not marked), then every device of the user is cut from every call room it is in (a community's or a DM's, in any community). Each device it cuts gets pending `2` (the snapshot above) before its removal, so its first read already says why; so does every other device of the user that was admitted to a call in the last 2 minutes and that no room lists now (a call recovering after the media server dropped it), so that its recovery does not rejoin. A cut that fails is logged, the device keeps pending `2`, and the answer is still `204`. `400 E_INVALID_REQUEST` for any other body; `404 E_NOT_FOUND` for a non-member (also when a kick lands during the request) and for a community whose AFK channel the caller cannot reach. There is no `DELETE`: only the instance clears away | community membership |
| `POST /v1/communities/{id}/afk/activity` | `[channel_id(bstr16)]` or `[channel_id(bstr16), exempt(uint)]` | `204`; records this authenticated device's activity in that live community voice call. `exempt` is `0` or `1` (`400 E_INVALID_REQUEST` otherwise, and for a CBOR boolean); with `1` the device is never moved out of that call's room, even when the report precedes its admission | community membership |

- **The built-in AFK channel.** Every community has exactly one AFK channel, written by the
  instance: a voice channel named `AFK`, end-to-end encrypted and private, at the top level, at
  position `2^30` (clients skip it when they compute the next position), with no topic, no slow
  mode and no overwrites. A new community gets it in the transaction that creates the community; an
  existing one (a web3.8 community, or one whose pointer went missing) gets it once when the
  instance starts, and the snapshot creates it lazily if it is still missing. A web3.8 community
  whose administrator had picked an AFK channel gets a new built-in channel with the stored timeout,
  and the old channel becomes an ordinary voice channel (its name, overwrites and live call stay).
  An overwrite left on the built-in channel (by a rollback to an older release) is removed at the
  next start, which also puts back its built-in mode, visibility, topic and slow mode.
- **What may change.** Administrators may rename it and move it to another category (under the
  category rule of § Channels); its position stays `2^30` (§ Channels), and the next start puts it
  back there if it is anywhere else. `DELETE /v1/channels/{id}` on it is `403 E_FORBIDDEN` `the AFK
  channel cannot be deleted`; a `PATCH` that names its topic, mode, visibility or slow mode is
  `403 E_FORBIDDEN` `the AFK channel keeps its kind, mode, visibility, topic and slow mode`; `PUT`
  and `DELETE /v1/channels/{id}/overwrites/{kind}/{target_id}` on it are `403 E_FORBIDDEN` `the AFK
  channel takes no permission overwrites`. A category delete leaves it at the top level, and a
  community transfer leaves it as it is.
- **Permissions and no calls.** Every member holds `view_channel` and `connect` in the AFK
  channel whatever their roles say (the owner and administrators keep every bit), so every member is
  in its `channel_members` and its call group. The AFK channel never hosts a call (R-AW1): `POST
  /v1/channels/{id}/calls` on it is `403 E_FORBIDDEN` `nobody joins a call in the AFK channel`, and
  so is the `/rtc` admission of a token minted for it, so no token for it is minted or admitted. A
  call an earlier release left live there ends when the instance starts, and every user with a
  device in its call group becomes away (below). The listen-only grant stays as a backstop: a grant
  re-push in such a room gives no source to publish, `POST /v1/calls/{call_id}/share` is `403
  E_FORBIDDEN` `nobody shares in the AFK channel`, and when the instance cannot read the AFK pointer,
  the grant is listen-only.
- **Away (AFK means disconnected).** A member who is *away* is listed under the community's AFK
  channel and has no voice connection. The instance stores away per community and user, and away and
  calls never overlap: if a user is away in any community, no device of that user is in any call
  (R-AW2). A user becomes away in a community (R-AW3):
  - by the sweep: its cut of an idle device (below) marks the user away there, `since_ts` the cut,
    unless another device of the user is in a call (listed in any room, or admitted to one within the
    last 30 seconds), an admission of the user came after the sweep decided, or the user holds no
    gateway connection; otherwise the idle device is only cut;
  - by choosing AFK: `PUT /v1/communities/{id}/afk/away`, which the client sends after it has left
    its call; the instance marks the user away and then cuts any device of the user still in a
    room.

  Away is cleared (R-AW4) by any admission of any device of the user to any call room, which clears
  every community; by a message upload (an end-to-end encrypted upload into a text group of one of
  the community's channels, or an accepted `POST /v1/channels/{id}/messages` in a readable one) or a
  `typing_set` on by the user in
  a channel of that community, which clears that community; by the user holding no gateway
  connection for 30 continuous seconds, which clears every community: a second open connection
  keeps it, a connection that comes back within the 30 seconds (a page reload, a short network
  drop) keeps it, and a later close starts the 30 seconds again; nothing is cleared this way while
  the instance shuts down; and by
  leaving the community, a kick or a ban (the row goes with the membership, and the remaining
  audience is sent `afk_away` with `since_ts` `0`). No client route clears it. Every change is announced with
  `afk_away` (`02` § Gateway frames, op 55) to every user who may view the AFK channel; a change that
  changed nothing is not. The roster is stored, so a restart keeps it for users who stay connected;
  60 seconds after the instance starts, the rows of users with no gateway connection are cleared and
  announced.
- **AFK lifecycle.** The instance keeps a server-side activity time for each device in community
  voice. Browser keyboard, pointer and touch input, and microphone speech report activity; listening
  alone does not. A device that cannot be idle-detected (a phone) reports `exempt` `1` once per join
  and is never moved. Every retry tick moves a device that exceeded the community's timeout, even
  when its browser timers are suspended; the AFK channel's own calls are never tracked. The server
  decides a move and the client carries it out, because the server cannot add a device to an
  end-to-end encrypted call group: the instance removes the device from its SFU room, revokes its
  relay, marks a pending move for that device alone (`pending` `1`; it lasts through disconnects and
  reads until an admission of that device, at most 24 hours), marks the user away as above, and
  sends `community_changed` (`02`) to that user's live connections. The client reads `pending` from
  the snapshot to tell the user why the device left its call (`1` moved by the sweep, `2` chose
  AFK, `3` voice moved to another device, `4` moved by a moderator, `5` disconnected by a
  moderator), and joins nothing on it except a moderator's move, whose `moved_to` it joins; any
  admission of that device to a room clears it. Only the sweep (`1`), `PUT …/afk/away` (`2`, for
  each device it cuts), the voice takeover (`3`, below) and a moderator's move (`4`) or disconnect
  (`5`, § Voice moderation) set `pending`. Settings changes send `community_changed` to the
  members.
- **One device in voice per user.** A user is in voice on one device at a time: the device that
  joined last keeps it. When the media server reports a device of a user joined a call room (it is
  connected, not only admitted by the `/rtc` gate), the instance removes every other device of the
  same user that any call room lists (a community's call or a DM's, in any community), with its
  `#` shadows, and revokes its relay. Each device it cuts gets pending `3` before its removal, so its
  first read already says why and its recovery does not rejoin; so does every other device of the
  user that no room lists and that was not admitted after the device that keeps voice (a device
  recovering from a lost connection, or an idle one), unless it already holds a pending reason. The device admitted last keeps voice,
  compared by the order of each device's latest fresh admission at the `/rtc` gate (a signal resume
  is no newer join): a join reported late for a device admitted before another of the user's devices
  that is already connected cuts that late device itself and nothing else, and a device admitted but
  not yet connected cuts nothing until it joins. A removal the media server refuses is logged, the
  device keeps pending `3`, and the instance retries it on its next maintenance passes (at most 5)
  unless the device is admitted again meanwhile. Managed Bots are never part of a takeover. The cut
  device leaves its call group as on any other leave of a call room, and its op 50 `voice_state`
  (`02`, per device) announces it out.

- **Discovery and snapshot.** `GET /v1/channels/{id}/call` tells a client which call group to join
  or register and who is in the channel's call. `group_id` is the live call's group; with no live
  call, the channel's newest open `call` group; `null` when there is none, which means "register
  one". `call_id` is the live call, or `null`. `participants` are the devices in the live call's
  room with their current `voice_state` flags (`02` § Gateway frames), sorted by `user_id` then
  `device_id`, at most `livekit.max_voice_participants`. A caller who may not view the channel, or
  is no participant of the DM or group DM, gets `404 E_NOT_FOUND`; a text channel or a category is
  `400 E_INVALID_REQUEST`. `GET /v1/communities/{id}/calls` gives the same `call_id` and
  `participants` for every live call of a voice channel of the community that the caller may view,
  sorted by `channel_id` and unpaginated; a non-member gets `404 E_NOT_FOUND`. Both are on the
  `read` bucket. A client reads the snapshot first and then applies the `voice_state` frames it
  received during the read, in order (`02` § Gateway frames).
- **Ringing.** A start that **opens** a call (`201`) in a DM or group DM rings every other
  participant who has no device in the call: each of that user's online devices receives
  `call_ring` state 1 (`02` § Gateway frames, op 53) with `expires_ts` 30 seconds ahead. A `200`
  start of a live call rings no one, and there is at most one ring per (call, user). A user's ring
  stops — state 0 to every device of that user — at the first of: a device of that user is
  admitted to the call's room, the call ends, 30 seconds pass on the instance clock, or the user
  declines. `POST /v1/calls/{call_id}/decline` carries the `expires_ts` of the ring it answers,
  because a call id is the channel id for every call of that channel: a late decline of an earlier
  ring must not stop the next ring of the same DM or tell its caller "declined". The decline acts
  only on the ring whose `expires_ts` equals the body's; any other value is `204` with no effect.
  It stops that user's ring (state 0 to every device of the user) and sends state 2, naming the
  decliner, to every device of the caller. It is idempotent and on the `write` bucket; only a
  participant of the call's DM or group DM may call it (anyone else, an unknown call and an ended
  call get `404 E_NOT_FOUND`), and a call of a community voice channel is `400 E_INVALID_REQUEST`.
  **The pair bound.** Any user may open a DM with any account on the instance (§ DMs), and any
  group-DM participant may add anyone, so the instance rings a given (caller user, recipient user)
  pair at most once per 15 seconds and at most 20 times per rolling hour, across all channels. A
  start beyond the bound still opens the call (`201`) but sends that recipient no `call_ring`, and
  the instance logs one `INFO` line per suppressed pair per hour. The start's `rung` element names
  exactly the users it rang, so a recipient the bound (or a cap below) held back is absent from it
  and the caller's client never shows that recipient as ringing (added 2026-10-14). The bound is keyed by the pair
  only, never by the recipient alone, so no third party can spend a recipient's budget and silence
  honest callers. The state lives in memory, at most 65 536 pairs: a pair whose hour has passed is
  dropped first, one caller user holds at most 1 024 live pairs (a new recipient beyond that is not
  rung, for that caller only), and only a table full of live pairs evicts the oldest live pair. One
  caller user has at most 8 calls ringing at once; a further start by that caller opens the call
  but rings nobody. Every end of a call stops its rings, and of two starts that race to open the
  same call only the one whose write opened it rings.
  Rings reach only a device with an open gateway session; nothing is pushed to a closed client.
- **The leaf gate.** A token is minted only for a device whose leaf is in the call group's
  **current epoch**: added at or before it and not removed. Any other device — a removed one, one
  whose leaf the instance records only from a later epoch, one with no leaf, or any device while
  the group is epoch-unknown after a restore — is `403 E_LEAF_NOT_CURRENT`, so a device that
  cannot derive the call's media keys cannot join its room either. A channel of another kind is
  `400 E_INVALID_REQUEST`; a voice channel whose call group is not registered yet is
  `404 E_NOT_FOUND`. While a call is live, "the call group" is the one the call was opened on,
  never merely the newest open call group of the channel: a leaf of any other call group is
  `403 E_LEAF_NOT_CURRENT` for that call. A closed call group holds no leaf at all: no commit of it
  can land, so no device is admitted to a call on it. A live call whose group has been closed ends
  at the next start that passes the gate, which opens a fresh call on the channel's current call
  group, or at the room sweep (below), whichever comes first.
- **Capacity.** A start that finds `livekit.max_voice_participants` other devices already in the
  call's room is `409 E_CALL_FULL`. The count leaves out the caller's own device (a rejoin replaces
  its old session), disconnected participants and non-device participants; it is advisory and
  fails open when the SFU cannot answer. The SFU's own room cap is authoritative: a device that
  passes the count in a race with another is refused by the SFU's WebSocket upgrade (HTTP 500), and
  a client shows "could not join the call" for that.
- **The token.** `token` is a LiveKit room-join JWT for the call's room whose identity is the device
  id. It carries the **base grant** only: subscribe, never data, and publish for the microphone when
  the device holds `speak` — never the camera or the screen, even for a device that holds a sharing
  slot. A human device without `speak` is listen-only. Managed Bot devices never receive the
  subscribe grant and cannot receive other participants' media; their current permission updates
  remain limited to microphone publication, and lookup failures never restore subscription.
  The camera and screen sources (`video` the camera,
  `screen_share` the screen and its audio) reach a session only as the permission the instance pushes
  after `POST …/share` (below), so a token can never be replayed for video after the device stopped
  sharing; a client that reconnects with a fresh token while it shares POSTs `…/share` again, which
  is idempotent for a slot it holds. When the request carries `vdec` — the device's video decoders,
  comma-separated from `vp8`, `h264` and `vp9`, each at most once (any other spelling is
  `400 E_INVALID_REQUEST`) — the token carries it as the participant attribute `dilla.vdec`, which
  the other devices read to choose a codec every subscriber can decode. No call token carries LiveKit's
  own-metadata right (`canUpdateOwnMetadata`), human or bot, and the `/rtc` gate refuses one that
  does: LiveKit bounds the size of one attribute update but neither the merged map nor the rate, so
  any participant with the right could flood the room. A device's round-trip time to the SFU
  reaches the others through `POST …/rtt` (below), which the instance writes as that device's
  participant attribute `dilla.rtt`.
  The token is valid for one
  hour, but its lifetime bounds neither a session nor a rejoin: the SFU re-issues a connected
  participant's token every five minutes from its current grants, valid for at least ten more
  minutes, so a client that stays connected always holds a token it could rejoin with. What bounds
  access is the signalling proxy, which checks every join and resume against the device's current
  state (below), and the cuts in "Losing access". `livekit_url` is where the client connects with it: `wss://` and the
  instance's own host (its public IP in `acme_ip`), whose `/rtc` paths the instance proxies to its
  in-process SFU, which listens only on `livekit.bind_address`, a loopback IP literal (the
  instance refuses any other value at start). Every start opens the call's room in
  the SFU first and the SFU never opens one on a join, so a token for a room the instance has closed
  is refused by the SFU (HTTP 404). A call gets a fresh room each time it is opened, so a device of
  the previous call cannot remain in the next one. `caps` is what the client applies to its publish
  options: `livekit.max_audio_bitrate_kbps` and `livekit.max_share_bitrate_kbps` in bits per second,
  and `vp9` 1 when `livekit.vp9` is on, else 0 (the instance refuses `livekit.vp9 = true` at start
  until VP9 has a frame test vector and a measured run through the SFU, so `vp9` is 0 today). An instance that runs no SFU (`livekit.enabled =
  false`) still answers every refusal above, and a start that passes them is `501 E_INTERNAL` with
  no call recorded.
- **Sharing.** A device takes a **sharing slot** before it publishes its camera or its screen: one
  slot per device covers camera, screen and screen audio together, screen audio never needs one of
  its own, and the microphone never does. At most `livekit.max_publishers` devices of a call hold a
  slot; the next `POST …/share` is `409 E_CALL_SHARERS_FULL`, decided by the instance alone, so of
  two devices racing for the last slot exactly one wins. The instance pushes the device's complete
  new permission to the SFU before it answers `204`; the client publishes only after the SFU's
  permission update shows the new source. `DELETE …/share` takes the camera and screen sources away
  first and frees the slot after. The slot is also freed when the device loses both `video` and
  `screen_share`, when it is cut from the call, when a share or a permission push finds it no longer
  in the room, and when the call ends; a slot belongs to the room it was taken in and never carries
  into a later call. The instance also frees the slot when its SFU reports that the device stopped
  its last camera and screen track (the camera and screen sources are taken away first) — unless
  the SFU shows the device publishing a camera or screen track again by the time the report is
  handled, as when it switches from one to the other — or left the room; those reports can be late
  or lost, so a device that stops sharing sends `DELETE …/share` itself, and the room sweep frees
  the slot of a device its room no longer holds, so a device that crashed or whose leave report was
  lost holds its slot no longer than the room sweep's bound (below); one whose removal or demotion is
  pending keeps it until that repair lands. A permission change during a call is pushed to the SFU
  immediately after it (below).
- **Losing access.** A device is **barred** from every call when the device is revoked or
  quarantined (`02` invariant 9) or its user is disabled or deleted: a start answers it
  `403 E_FORBIDDEN` and mints nothing, a share and an end (`DELETE /v1/calls/{call_id}`) answer
  `403 E_FORBIDDEN`, and the signalling proxy refuses it. A device that is barred, or whose user
  loses `view_channel` or `connect` in the channel, is disconnected from the call's room with every
  `"<device>#…"` participant of it, before the call group's `Remove` of its leaf is committed, and
  its sharing slot is freed. No request waits on the SFU for that: a role or overwrite change, a
  kick, a leave, a ban, a group-DM removal, a channel's visibility change, a device revocation
  through `DELETE /v1/devices/{id}` or an account deletion, a user disable through the admin route,
  a fork quarantine and a commit that removes a device from a call group each **queue** the cut once
  their change has landed, and the instance's background loop, woken by the request, makes it
  immediately after on its own; the request answers without waiting for it. "Immediately after" is
  at once when the loop is idle; when the loop is in one of its passes (a retry pass, at most 15
  seconds; a room sweep, at most 20; the closing of ended calls' rooms, at most 15), the queued cut
  is made between two calls or rooms of that pass, after at most one call's work (2 seconds of
  waiting for the call's serialisation and its bounded SFU calls). A cut that has to visit many
  calls (a role change in a large community) runs for at most 15 seconds and leaves every call it
  did not reach to the next retry pass, at most five seconds later. Meanwhile the device is
  refused everywhere, since the start, share and signalling-proxy checks re-read its state, its
  permissions and its leaf on every request. The queue is bounded (1024 entries) and coalesces
  repeats; a request that does not fit makes the loop run the room sweep (below) at once, so its
  cut waits for the room sweep's bound. A change written to the database by another process —
  `dillad admin user disable` or `delete`, an admin device revoke — and a device admitted by the signalling proxy just
  before it lost access are caught by the **room sweep**: on the loop's five-second tick, at most
  every 30 seconds, the instance lists its SFU's rooms and, for each live call's room, applies the
  same rule to every participant. **The room sweep's bound**: one pass visits at most 64 rooms,
  going on from where the last pass stopped, lasts at most 20 seconds (the rooms it does not reach
  wait for the next pass), and skips a call whose serialisation stays busy for 2 seconds (it is
  visited again at the next pass); a pass starts after the tick's queued work and retry pass. So a
  room is reached within about 30 seconds per 64 live call rooms when the SFU answers promptly,
  and one more period for each pass cut short or call skipped. The sweep also closes every room that belongs to no
  live call — a room whose close failed when its call ended, an older room of a call, a name that is
  no call's — and ends a live call whose channel is deleted or whose call group is closed, closing
  its room. When the instance cannot resolve a participant's permissions or state, it takes every
  publish grant away from that participant rather than leave the old one in place. A participant
  whose identity is no device of the instance is removed from a call's room. A removal or demotion
  the SFU does not take stays **pending**: the device keeps counting against
  `livekit.max_publishers`, a start of the call answers it `403 E_FORBIDDEN` and the signalling proxy
  refuses it, and the instance retries every five seconds and at that device's next start, share or
  signalling request until the SFU holds a permission within the device's entitlement or the device
  has left. Every slot transition and every permission the instance pushes for a call is serialised
  per call, so the devices that may publish a camera or screen source are always among the slot
  holders. A start, a share, an unshare or the signalling proxy that cannot take that serialisation
  within two seconds — the SFU is stuck on the call — answers `503 E_UNAVAILABLE` with
  `retry_after_ms`; the client retries after the delay. Once it has it, a request holds it for at most
  six seconds and the instance's own background work for at most ten per call.
- **The signalling proxy.** The `/rtc` paths admit only `GET` (anything else is `405`). The access
  token — a non-empty `Authorization` header, which must then be `Bearer`, else the `access_token`
  query parameter — must be one the instance minted (`403 E_FORBIDDEN` otherwise), for a device, and
  that device must be a current leaf of the live call whose room the token names
  (`403 E_LEAF_NOT_CURRENT` otherwise), so a device the call group has removed cannot rejoin with a
  token the SFU re-issued to it. The device must not be barred, its user must still hold
  `view_channel` and `connect` in the channel, and no removal or demotion of it may be pending
  (`403 E_FORBIDDEN`), and the token may
  confer nothing beyond the device's current base grant (`403 E_FORBIDDEN`): a token minted while
  the device held `speak` is refused once `speak` is revoked, and a token the SFU re-issued while the
  device shared (it carries the camera) is refused for a fresh join — the client starts the call
  again for a base token and POSTs `…/share`. A resume of a session is exempt from the per-source
  comparison only, because the SFU keeps a resumed participant's own permission and never reads the
  token's, and refuses a resume of a participant it does not hold; every other check applies. The
  instance reads a resume exactly as its SFU does: without `join_request`, `reconnect` `1` or
  `true`; with `join_request` (the `/rtc/v1` form), the `reconnect` field of the base64url
  `WrappedJoinRequest`'s `JoinRequest`, uncompressed or gzip. A `join_request` the SFU would refuse —
  not base64url, not protobuf, or larger than 1 MiB raw or once decompressed — is
  `400 E_INVALID_REQUEST`. A join the checks above admit must also name signalling protocol 17
  (the Go SDK) or 18 (the desktop client's LiveKit Rust SDK) — the `protocol`
  query parameter without `join_request`, the `JoinRequest`'s `client_info.protocol` with it —
  and, with `join_request`, a `client_info.sdk` the SFU's enum names; any other value,
  including none, is `400 E_INVALID_REQUEST`, because the SFU labels its metrics with both. The
  paths are metered per client address on the `unauth` bucket of
  `[limits.rate]` (`429 E_RATE_LIMITED` with `retry_after_ms`). The instance removes a `publish`
  query parameter and the `CF-Connecting-IP` and `X-Real-IP` headers before the request reaches the
  SFU, and `X-Forwarded-For` carries only the client address the instance resolved.
- **Relays.** `ice_servers` is the `RTCIceServer` list for the client's peer connection: one entry
  when the instance runs its TURN relay, with a fresh ephemeral credential — `username` is
  `"<expiry>:<device_id>:<issued>"` — the expiry in unix seconds, `turn.credential_ttl` ahead
  (default one hour), and the time it was minted in unix milliseconds, never ahead of the
  instance's clock — and
  `credential` is `base64(HMAC-SHA1(turn shared secret, username))`, the time-limited REST form
  TURN servers validate — and an empty array when it runs none. A client passes this list to its
  peer connection even when it is empty, so the SFU's own server list never reaches it, and sets
  `bundlePolicy: 'max-bundle'`. The relay is `turns:` on the instance's 443, where the instance
  tells a STUN stream from HTTP by its first bytes after the TLS handshake; in `behind_proxy` it is
  a separate operator-configured TCP port, and without one the list is empty and the client's
  "relay unavailable" dialog applies: the call is direct UDP or nothing. That relay is plain `turn:`
  on the listen port, because the instance terminates no TLS for it there (a recorded deviation
  from the spec, plan dillad-2 **D25**): its credential username and allocation traffic cross the
  network in cleartext unless a TLS front the operator runs carries it, while the media itself stays
  DTLS-SRTP with SFrame. When `turn.public_url` is set, in any mode, it is the one URL in `urls`,
  verbatim — for a proxy that terminates TLS for the relay (`turns:`) or publishes it on another
  port. The credential's expiry is checked on `Allocate` only: an allocation made before it keeps
  refreshing and permitting after it, until `turn.max_allocation_age` (default two hours, never
  shorter than `turn.credential_ttl`) has passed since the credential was issued (the issue time it
  carries), when every request made with that credential is refused and the client's next ICE
  restart allocates anew. The bound is per credential: a refresh made with a newer credential of the
  same device keeps the allocation, and channel data, which is never authenticated, flows until its
  permission or channel binding lapses (at most five and ten minutes). A device that is cut — revoked,
  quarantined, logged out, of a user who is disabled, or removed from a call's room for any reason
  (barred, no longer a leaf of the call group, without `view_channel` or `connect`, evicted, or
  disconnected for media that is not dilla's) — loses the relay at once: every credential of it
  issued at or before the cut's millisecond (never later than the instance's clock) is refused on
  every request, and its allocations end. Its `Allocate`s whose relay pion was still creating as the
  cut landed are refused with STUN error 508 — and so may be every `Allocate` of that device for up
  to 5 seconds after the last of them, a fresh credential's included, so a client retries a refused
  `Allocate` after more than 5 seconds. A device that may still take part in a call gets a credential
  issued after the cut from its next `POST /v1/channels/{id}/calls`; a client whose relay refuses it
  (a failed relayed pair, an allocation the relay dropped, an `Allocate` refused 400, 401 or 508)
  re-POSTs that route and ICE-restarts with the new list. A start whose device was cut in the same
  millisecond, or while the start was served, is answered `429 E_RATE_LIMITED` with a
  `retry_after_ms` of a few milliseconds and no credential; it changes no cut, and the retry's own
  gates answer whether the device may still call. The instance's wall clock stepping backwards
  stretches that wait: until the clock passes a device's cut again, its starts are answered
  `429 E_RATE_LIMITED` with a `retry_after_ms` that names the remaining time (a credential issued at
  or before the cut would be refused by the relay anyway), and a step back past the process start
  refuses every device's start the same way until the clock passes the start. A start whose gates changed after the credential
  was minted (barred, no longer a leaf, without `view_channel` or `connect`) is refused with that
  gate's code, and the device is cut as of then, which covers the credential just minted. The
  relay refuses every credential issued before its process started: the cuts are held in memory
  only, and a restart ends every call anyway (the SFU runs in the same process), so every client
  re-POSTs the calls route for a fresh credential. Should the instance ever hold more live cuts than
  it can store (65 536), the cut that does not fit refuses every device's credentials issued up to
  it, so every relayed client re-fetches its servers rather than any revocation being forgotten. A
  device another process bars (`dillad admin`) is found by the relay itself on its next
  authenticated request — which can be up to 30 seconds late, because a lookup that found the device
  not barred is trusted for 30 seconds — or, while it holds an allocation and sends only channel data, by a re-check
  every 30 seconds that trusts a lookup for 30 seconds: within 62 seconds of the revocation at worst
  (two periods and a 2-second lookup); while the database cannot answer, such a device stays bounded
  by `turn.max_allocation_age` only. A user disabled in the instance's own process loses every
  device's relay when the call cut queue processes the user, at once while the SFU runs and the
  queue (1024 pending cuts) has room; otherwise, as for a revocation by another process, through the
  relay's own lookup, and the room sweep removes such a device from every call room within its
  period. A client keeps fresh servers by repeating `POST /v1/channels/{id}/calls` before
  `turn.credential_ttl` runs out and handing the new list to its peer connection for that restart.
  The relay checks the username strictly: exactly three fields, both numbers unsigned decimal
  digits without a leading zero, the device a device id, the issue time no more than 2 seconds
  ahead of its clock, and a lifetime no longer than `turn.credential_ttl` and those 2 seconds
  (`turn.credential_ttl` is at least one minute). An `Allocate` is accepted while the relay's clock,
  in milliseconds, is at most the expiry times 1000 — that millisecond included, the next one
  refused — so a credential never works for an `Allocate` past its
  issue time plus `turn.credential_ttl`. `dillad doctor` mints its probe credential in its own
  process: run from another host, it needs that host's clock within 2 seconds of the instance's, or
  the relay refuses the probe. At most
  `turn.allocations_per_device` relay allocations are live per device (default 4); another is
  refused with STUN error 486 until one ends, and the instance counts the refusals. An allocation
  the relay cannot create (STUN error 508 — a relay of an address family the relay address is not,
  say) holds no slot. Four is two
  networks through one ICE-restart overlap: a browser holds about `T × N × U` allocations — T = 1
  gathering transport under `max-bundle` (seven during the first offer under the default
  `balanced`), N = the networks it gathers on, U = 1 relay URL. Whatever the devices, at most 8192
  relay allocations are live on the instance; another is refused with STUN error 486 until one
  ends. The relay reaches only the instance's own SFU, at addresses the SFU both offers and
  receives media on: `livekit.node_ip` when it is an address the SFU listens on in the instance's
  host, or when `livekit.advertise_internal_ip` is false (it is then the SFU's only candidate, and
  relayed media leaves the host for it and comes back), and with `livekit.advertise_internal_ip`
  the host's interface addresses the SFU listens on — none inside `livekit.ips_excludes`. A
  `CreatePermission` or `ChannelBind` for any other peer is refused with STUN error 403, and with
  LiveKit off every one is. On an admitted address the relay exchanges datagrams only with the
  SFU's media port (`livekit.udp_port`, or the SFU's 50000-60000 range when it is 0) and never
  with another relay allocation: a datagram a client sends to any other port, or one that arrives
  from any other port, is dropped without an error. With `livekit.udp_port` 0 that range is a range
  of ports, not the SFU's sockets alone: any UDP service bound in 50000-60000 on an admitted address
  is reachable through the relay too. The relay offers UDP relays only: an `Allocate`
  with `REQUESTED-TRANSPORT` TCP (RFC 6062) is refused with STUN error 508, so no `Connect` can open
  a TCP connection through it; an `Allocate` with `EVEN-PORT` or `RESERVATION-TOKEN` is refused with
  STUN error 508 too. A connection to the relay that has created no allocation within 30 seconds of
  connecting is closed, and so is one that has gone 61 minutes since its allocation was created or
  since its last authenticated request while it held one; other bytes, an `Allocate` refused after
  authentication, and requests that fail authentication (a revoked device, an expired credential)
  keep no connection open.
- **Call stats.** A device in a call reports its connection about every 10 seconds, once the path
  its media takes and its round-trip time are known: the selected candidate's type (0 host, 1 srflx,
  2 prflx, 3 relay), the relay's transport when it is a relay (0 udp, 1 tcp, 2 tls; null for any
  other type), the round-trip time in milliseconds (at most 60 000), the fraction of packets lost in
  thousandths (at most 1000), and the others' frames it failed to decrypt and the frames it encrypted
  since its previous report (each at most 1 048 576). A device sends no report when it leaves, so what
  it counted after a call's last report is never reported: the desktop client offers a report every 2
  seconds and sends one at most every 10, so the sums fall short by up to about 12 seconds of frames
  for each call. That holds while its gateway is connected and the path and the round-trip time are
  known: without one of them it sends no report, and what it counted meanwhile is reported only if a
  later report of that call goes out. Anything else is `400 E_INVALID_REQUEST`. The
  leaf gate and `connect` apply as for a share (`403 E_FORBIDDEN` without `connect`), and a barred
  device is `403 E_FORBIDDEN`. The instance
  keeps the reports in memory only, for the admin's diagnostics (§ Admin) and counters that name no
  device, and accepts one per device per 5 seconds (`429 E_RATE_LIMITED` with `retry_after_ms`); a
  report sent sooner is refused before anything else is checked.
- **Media that is not dilla's.** Every track a device publishes must be `dilla-sframe/1` (`05`) and
  of its source's kind (audio for the microphone and screen audio, video for the camera and the
  screen). The first track the SFU reports otherwise — flagged unencrypted, or of the wrong kind,
  in the SFU's report of the publication or in its participant list as the room sweep reads it
  (one publication counts once, whichever saw it first) — makes the device listen-only for the rest of the call's room: every publish permission is taken
  away (which unpublishes its tracks), its sharing slot is freed, a start mints it a listen-only
  token, the signalling proxy admits it listen-only, and a share answers `403 E_FORBIDDEN`. A second
  such track disconnects it from the room.
- **Ending.** `DELETE` ends the call for everyone and is kept to its participants. Managed bots do
  not keep a call alive after its last non-bot member leaves: when two consecutive reconciliations
  of the whole room, at least one room-sweep interval apart, find a managed-bot leaf but no non-bot
  leaf present in the room or admitted within the 30-second join window, the instance ends
  the call with reason `bots_only` and deletes the room instead of proposing Removes that only the
  bots could commit. Any whole-room grant sync can make these observations, including a room sweep,
  room resync or channel-wide permission change. A human present or inside the join window, or an
  uncertain account, group or participant listing, resets the observations. A member whose account
  kind cannot be read is logged and skipped for absent-leaf tracking; other absent leaves still
  progress, while the call stays live. Managed bots are not eligible committers. A call also ends
  when the SFU closes its room — 20 seconds after the last participant leaves, or 300 seconds after
  it was opened when nobody joined; a report of the close of a room the SFU has since re-opened
  under the same name, for a start that came after it, ends nothing, and neither does one the
  instance cannot check against its SFU (the call then stays recorded live, with no room, until its
  next start re-opens the room) — when a start finds its call
  group closed, and when its channel, or the community of its channel, is deleted. Ending a call
  **closes its call group** first, then ends its voice session, closes its room (disconnecting
  everyone still in it), frees every sharing slot and sends `voice_state` with `flags` 0 (`02` §
  Gateway frames) for every device still in it; the next call registers a fresh call group (`01`),
  and a start before one is registered is `404 E_NOT_FOUND`. A start that read the call group open
  just before an end closed it, and so would reopen the call on a closed group, ends that call again
  at once and answers `503 E_UNAVAILABLE` with `retry_after_ms`; its retry opens the next call or is
  `404 E_NOT_FOUND`. A deleted channel's call is ended in the record within the delete request, so
  every start, share and signalling-proxy request refuses it from then on; its room is closed
  immediately after by the background loop. When the instance cannot read the channel's live calls
  in the delete request, the room sweep ends them within its bound (the signalling proxy refuses
  every join of a deleted channel's call meanwhile). A restore ends every live call (`02` invariant 11).
  **An idle call group is closed.** Every 60 seconds on the instance clock, the instance closes,
  through the delivery service as an ending call does, each open `call` group that no live voice
  session names and that was created at least 600 seconds ago: at most 1 024 groups per pass,
  oldest first, the rest at the next pass. A live call's group is never closed this way; ending a
  live call stays `DELETE /v1/calls/{call_id}` by a current leaf. A client that leaves a call it
  believes it is alone in ends it with `?if_alone=1`; managed-bot leaves are ignored, while another
  non-bot device whose external commit has just landed keeps the call (`409 E_CALL_NOT_ALONE`);
  the unconditional form is unchanged. A closed group answers as above
  (`403 E_LEAF_NOT_CURRENT` at a start), `GET /v1/channels/{id}/call` no longer names it, and the
  next joiner registers a fresh call group. A joiner whose external commit reaches the group after
  the close (it read the call just before the end) is refused `409 E_GROUP_CLOSED` (`02` § Errors);
  it reads the call once more and, when that names no group, registers a fresh one through the same
  steps as any first joiner, its join gate included. A start that read the group open and writes its call
  after the close is ended at once and answers `503 E_UNAVAILABLE` with `retry_after_ms`; a start whose
  call was written just before the close can instead answer `201` and see the call end at once. Either
  way the client retries with a fresh `GET /v1/channels/{id}/call`. So a call group that a member poisoned with a
  device no list names, and that no call keeps live, refuses honest joiners for at most 10 minutes.
- **Leaving.** A device leaves a call by posting its self-Remove proposal to the call group (`01`
  § Joining) and only then disconnecting from the SFU. A client whose page went away in a call
  without leaving it (a reload, a crash, a closed tab) leaves at its next ready, before it serves a
  join (a join waits for this at most 5 seconds): for each call group it still holds and is not
  joining, it reads the channel's call; when that names another group or none, or the channel
  answers `404`, it only forgets the group, and any other refusal leaves the group as it is; when
  no other device is listed, it ends the call with `DELETE /v1/calls/{call_id}?if_alone=1` and only
  forgets the group when that ended it or answered `404`; whenever the call did not end, the
  conditional end refused included (`409 E_CALL_NOT_ALONE` or any other answer), and whenever other
  devices are listed, it posts its self-Remove, then forgets the group. Offline, it sweeps at its next connection instead, and a group a join takes up
  meanwhile is left alone. The instance learns of the leave from the
  SFU — under a millisecond after a graceful disconnect on loopback, and 20–22 seconds after a crash
  or a lost network (the SFU's ICE timeout plus its cleanup; `docs/spikes/2026-10-livekit-webhooks.md`
  measured 20.4–21.9 seconds with a killed client) — and the SFU's reports can arrive up to about 45
  seconds late after the instance's receiver was briefly unavailable, or not at all. On that report
  the instance frees the device's sharing slot and proposes its own `Remove` of the device's leaf,
  whether or not the device posted one (whichever of the two is committed removes it, `02`
  invariant 6); the `Remove` is of the leaf the leaving session was admitted with by the signalling
  proxy — that leaf, taken in that epoch — and is not proposed when the device has since left the
  call group or rejoined it (at another leaf, or the same leaf added again in a later epoch), nor
  when the instance does not know the session's admission. When that membership is gone but the
  same device holds another leaf of the call group — it re-joined the group from inside the call,
  as a resync does — the `Remove` is of the leaf it holds now, provided the SFU shows the device out
  of the room and it was not admitted in the last 30 seconds; otherwise the sweep below decides.
  The admission is recorded only for a join the signalling proxy lets through to the SFU: a request
  it refuses records none. A leave is bound to the admission recorded at its session's join, else,
  when that join was not seen, to the latest admission at or before the join time the leave names;
  a leave that names no join time binds only a member recorded at its session's join, never the
  device's latest admission. When the device was **admitted again** by a fresh join after the admission a leave is
  bound to (a reload and rejoin, or a full reconnect that keeps its leaf; a signal resume of the same
  session is not a new admission), the leave is of an earlier session and never cuts the newer one:
  it proposes no `Remove`, neither of the earlier leaf nor of the one the device holds now, and
  announces nothing, and self flags the newer session has set are kept; that session's own events
  and the room sweep decide its membership. Should the newer session never join, the held-back leave
  completes once that admission is older than the 30-second join window and the SFU lists the device
  out of the room: the instance announces the device out (`voice_state` flags 0) and drops its self
  flags, and leaves its leaf to the room sweep's two-sighting rule (below). The background loop
  looks at no more than 8 held-back leaves a pass, within 4 seconds, after its repairs and never on
  their budget, so a revocation is never held up by them. A known limitation: a leave that names no
  join time still announces the device out (flags 0) when the device is already recorded under a
  later session and the SFU lists it out of the room. A
  leave of a session the device has
  already replaced by rejoining, and a leave the SFU reports after the call has ended, change
  nothing. A device that stays out of the call's room while it holds a leaf of the call group — its
  leave report lost, or disconnected by the instance and the report of that lost — loses the leaf
  too: when a room sweep (or any reconcile of the whole room: a room resync, a channel- or
  community-wide grant change) finds a current leaf whose device is not in the room, and one at
  least one sweep period (30 seconds) later finds the same leaf, taken in the same epoch, still not in it,
  the instance proposes its `Remove`, bound to that membership. A device the signalling proxy
  admitted, or a start gave a token, in the last 30 seconds is left alone while it connects. So such
  a leaf is removed within about two sweep periods, longer under the room sweep's bound (above),
  and never once the device has rejoined the group. The `voice_state` frames
  these reports cause are coalesced per device: a device's latest state is sent at most every
  250 milliseconds. A device the call group removes is
  disconnected from the room as soon as the commit is accepted (the background loop removes it, the
  committer's request does not wait for it), a removal the SFU does not take is
  retried like any other pending removal, the room sweep disconnects any participant that is no
  current leaf of the call group, and the signalling proxy refuses its rejoin.

### Reports

A report reveals one message to the instance's admins so they can verify what was sent (`04` §
Franking). Every route below is `E`: who may file what is below (**Who may file**); the queue and its
status are instance-admin only (§ Flags), `403 E_FORBIDDEN` for anyone else.

| Method and path | Request | Response |
|---|---|---|
| `POST /v1/reports` | `[group_id(bstr 16), seq(uint), envelope(bstr), k_f(bstr 32)]` | `201 [report_id(bstr 16), verification_result(tstr)]` |
| `GET /v1/reports?limit=&before=` | — | `[[report_id(bstr 16), reporter(bstr 16), group_id(bstr 16), seq(uint), revealed_envelope(bstr), verification_result(tstr), status(uint), created(uint), reporter_name(tstr)\|null, author_name(tstr)\|null, channel_id(bstr 16)\|null, [channel_name(tstr), community_name(tstr)]\|null]]` |
| `PATCH /v1/reports/{id}` | `[status(uint), result(tstr), seen(uint)]` | `204` |

- **The target.** A `group_id` that names a registered MLS group is a ciphertext message of that
  group; any other is read as a server-readable channel's `channel_id`, whose messages carry the
  same franking tuple with the channel id in the `group_id` slot and epoch `0` (§ Readable
  channels). A message the instance never stored is `404 E_NOT_FOUND`; a deleted one is still
  reportable, because the tuple outlives the content. So is a ciphertext message that retention has
  pruned: the tuple is read from its fingerprint row (`02` § Retention). A pruned message with no
  fingerprint row is `404 E_NOT_FOUND`. A malformed body, or a `k_f` that is not 32
  bytes, is `400 E_INVALID_REQUEST`. The body cap is `max_ciphertext_bytes`, as on the envelope routes, so a
  maximal legal envelope can be reported.
- **Who may file.** A caller who can view the reported message's channel, or one of whose devices
  holds a leaf in the reported group, files any report. Anyone else files only a report whose
  `verification_result` is `verified`: it takes the message's own `envelope` and `k_f`, so it proves
  that they received the message, and someone who was kicked can still report it, while the instance
  holds the franking key the message records. Every other report
  of theirs is `404 E_NOT_FOUND` with the body an unknown message gets, whether or not the message
  exists, and nothing is stored, so the answer tells an outsider nothing about a channel's messages.
  The instance computes `C` from the submitted bytes before it looks the message up, for every
  caller, so that the time of the answer does not depend on the message by more than a row read or two.
- **The same report again.** There is at most one open report with the same reporter, `group_id`, `seq`
  and `verification_result`. A second request that would file another answers `201` with the first
  one's `report_id` and result, and stores nothing, also not its own `envelope`; so a client whose
  answer was lost sends it again and makes no second row. Of two at the same moment one is stored and
  both get its answer. Once that report is closed, the next request files a new one, so the reporter can
  tell from the id that the first was closed. One limit: a message in a server-readable channel keeps its
  `seq` when it is edited, so when the same person reports it before and after an edit, the second report is
  folded into the first while that is open, and the host has only the text of the first.
- **Verification.** The instance recomputes `04`'s `C` from the submitted `envelope` and `k_f` and
  compares it with the `C` it stored at upload, then recomputes `T` from its own stored `(group_id,
  epoch, seq, uploader_device, recv_ts)` and that `C` under the franking key the message records
  (`03` § Instance keys: retired franking keys are kept for this), and compares it with the stored
  tag. On a server-readable message edited since, the stored tuple is the edit's: the editing
  device and the edit's time. A report that does not verify is still filed when the reporter is
  inside the channel (above): it is evidence about the reporter. `verification_result` is exactly one of `verified` (both equations hold),
  `envelope_malformed` (not a `04` envelope, so no `C`), `no_commitment_stored` (the instance holds
  no `C` for the message), `commitment_mismatch` (the envelope or `k_f` is not what was sent),
  `franking_key_unavailable` (the key the message names is no longer held), `franking_key_unknown`
  (a message stored before its key was recorded, and no retained key made its tag) and
  `tag_mismatch` (`C` matches but the stored tag does not).
- **What is kept and shown.** The report stores exactly the submitted `envelope` bytes, `k_f`, the
  id of the key the message was franked with, the result, the reporter and the message's author: the
  user who uploaded it, as the instance recorded it. The queue shows the twelve elements above and
  nothing else about the group: no other message and no member list. Authorship rests on the
  instance's session-to-device record, an operator attestation that is deniable to third parties.
- **Names.** `reporter_name` and `author_name` are the account's display name, or its username when
  that is empty; `null` when the account is deleted, and for an author the instance does not know.
  `channel_id` is the channel the message was sent in, `null` when the instance has none on record.
  The last element is `null` for a DM or group DM and once the channel or its community is deleted.
  A reader takes at least the first eight elements and skips any after the twelfth.
- **Withheld from the author.** An instance admin is never shown a report about a message they
  wrote. The instance leaves it out before it counts a page, so a short page, `limit` and the byte
  budget tell them nothing; as a `before` or in a `PATCH` its id answers exactly as an unknown one;
  and its audit rows are left out of `GET /v1/admin/audit` (§ Admin). The reporter is told nothing of
  this: the answer to `POST` is the same whoever wrote the message, also when nobody else can read
  the report. It is listed as soon as another instance admin asks. A report whose author the
  instance does not know is shown to every instance admin. The author is the account that uploaded the
  message: one that somebody made the Bot or a webhook post counts as the Bot's, so an instance admin
  who did that is shown a report about it.
- **The queue.** Newest first by `(created, report_id)`. `before` is a report id in hex, and the
  page holds the reports older than it; a value that is not the id of a report the caller is shown
  is `400 E_INVALID_REQUEST`, and the client starts again without it. A page ends after `limit`
  reports (default 100, at most 1000), or before the report whose envelope would take the page's
  envelopes past 8 MiB (8,388,608 bytes), but always holds at least one report when there is one. So
  a page shorter than `limit` is not the last: only an empty page is.
- **Status.** `0` open (the state a report is filed in), `1` resolved, `2` dismissed; any other
  value is `400 E_INVALID_REQUEST`, and so is a `result` over 1 024 bytes or with a NUL. An unknown
  report is `404`. A `PATCH` that would open a closed report while its reporter has another open one of the
  same message and result is `409 E_CONFLICT` and changes nothing. `seen` is the status the admin decided
  on (`0`, `1` or `2`, else `400 E_INVALID_REQUEST`): when the report has another by now, somebody else decided first, and the
  answer is `409 E_REPORT_CHANGED`, with no change and no audit row, also when both decided the same. The client reads the
  list again. An instance whose `features` lack bit `1` (§ Instance) takes `[status, result]`. `PATCH` never changes `verification_result`, which is the instance's finding and
  not a moderator's; `result` becomes the detail of an audit row whose action is `report.reopen`,
  `report.resolve` or `report.dismiss` and whose target is the report id in hex.
- **How long.** A report is closed when a `PATCH` first moves it from `0` to `1` or `2`; a change
  between those two keeps that time, and `0` clears it. A report that has been closed for 90 days
  (7,776,000 s) is deleted with its envelope and `k_f` by the instance's maintenance pass, which looks
  once an hour, and from then on answers as an unknown one. Its audit rows stay, with an empty detail:
  who decided, when and what, without the note. An open report is never deleted. Reports that were
  closed before the instance kept the time count from its upgrade. That upgrade dismisses all but the
  first of several open reports of one reporter, message and result.

### Admin

The instance-admin routes. Every one is `E` and needs a user whose `users.flags` has bit 0 set
(§ Flags); anyone else is `403 E_FORBIDDEN`. Every action is written to the audit log.

| Method and path | Request | Response |
|---|---|---|
| `DELETE /v1/admin/blobs/{blob_id}` | `[reason(tstr)]` | `204` |
| `GET /v1/admin/audit?since=&limit=` | — | `[[actor(bstr 16)\|null, action(tstr), target(tstr), detail(tstr), at(uint)]]` |
| `POST /v1/admin/users/{id}/disable` | `[disabled(uint)]` | `204` |
| `GET /v1/admin/diagnostics` | — | `[[name(tstr), status(uint), detail(tstr), fix(tstr)]]` (below) |

- **Purge.** `DELETE /v1/admin/blobs/{blob_id}` removes every reference to the blob in every
  channel, deletes it and unlinks the file at once, and records a tombstone, so a later `PUT`,
  `GET` or `HEAD` of those bytes is `410 E_PRUNED`. Without the tombstone, content addressing would
  hand the purged name straight back to anyone still holding the ciphertext. Purging bytes the
  instance does not hold still records the tombstone, so the table is also the operator's
  blocklist; a second purge of the same bytes is `204`. For bytes a stored backup object names
  (§ Backups) the purge also removes every channel reference, records the tombstone and writes its
  audit row, and answers `204`, but keeps the blob and does not unlink the file: the root object
  is written once, so removing its bytes would leave the account with no recovery, and the backup
  reads do not consult tombstones. The tombstone refuses every new attachment or backup of those
  bytes; when the state object that names them is replaced, the replacement unlinks them and the
  tombstone stays (`dillad admin blob purge` does the same and says the file was kept). Backup
  objects and attachments never share bytes: a backup `PUT` of bytes a channel references, and an
  attachment `PUT` of bytes a backup object names, are `409 E_INVALID_REQUEST`, decided in the
  transaction that would record them after it takes the per-blob lock both routes take (the blobs
  row `FOR UPDATE` on Postgres; on SQLite the one writer serialises them), so of two concurrent
  uploads of the same bytes, one of each kind, exactly one is recorded; the purge case arises only
  from data stored before the rule. `reason` is 1..1024 bytes with no NUL and
  becomes the audit row's `detail` under the action `blob.purge`, whose `target` is the blob id in
  hex. A purge removes **bytes, not content**: every attachment is encrypted under its own random
  key, so the same file sent again by anyone has a different `blob_id`.
- **Audit.** The rows whose `at` is at or after `since` (unix seconds, default 0), newest first, at
  most `limit` (default 100, at most 1000). An empty log is an empty array. A `report.*` row about a
  message the caller wrote is left out, before `limit` counts (§ Reports), and stays out after the
  report itself is deleted: the row keeps the author's user id until that account is deleted. The id is
  not in the answer. `dillad admin audit` shows every row.
- **Disable.** `[1]` sets the user's `disabled_at` and, in the same transaction, deletes every
  session of every device of that user; `[0]` clears `disabled_at`. Any other value is
  `400 E_INVALID_REQUEST`, an unknown user `404 E_NOT_FOUND`. The audit action is `user.disable`
  or `user.enable` with the user id in hex as `target`.
- **Diagnostics.** `GET /v1/admin/diagnostics` answers `200 [[name(tstr), status(uint),
  detail(tstr), fix(tstr)]]`: first the `dillad doctor` legs the running instance can answer
  itself, under doctor's names and in doctor's order — `database` (the schema version), `data_dir`
  (its mode), `wasi` (the core the delivery service validates in), `udp`, `webauthn` (the passkey
  relying party and the origins it accepts), `blobs` (every referenced
  file present, no stray files) — then two legs of the instance's own, which doctor does not have:
  `calls` (the call stats of the last 15 minutes: how many of the calls that reported are still
  live, the reports, how many had a relay selected, the median and 95th-percentile round-trip time,
  and the decrypt failures against the frames encrypted; WARN while any decrypt failure was
  reported) and `turn_relay` (the relay's live allocations and the quota refusals since start;
  WARN after any refusal). `status` is 0 OK, 1 WARN, 2 FAIL; `fix` is the operator's next step or
  `""`. The legs that probe the network or need a process of their own — the config parse, the
  SQLite pragmas, clock skew, the certificate and doctor's `turn` leg, a TURN allocation — are only
  `dillad doctor`'s, so an admin request never makes the instance dial out. The report runs only
  after the admin check.

- **Reset factors.** `dillad admin user reset-factors` removes a person's second factors and backup codes and marks the account owing one (`§ Second factors`); sessions stay, and every device sets up a factor before it is used again.
- **Reset a password.** `dillad admin user reset-password` puts a random one-time password of 100 bits in the place of the
  person's own and prints it once; the database has its hash, and neither the log nor the audit row has more than that
  there was a reset. The old password ends at once, and of several resets only the newest works. What the one-time password
  does is in `§ Second factors`. Sessions stay: a forgotten password says nothing against the devices, and a device makes
  itself a new session with its key anyway. An account without a password, a Bot's and a deleted one are refused.
  `dillad serve` finds the reset at its next tick over the connections (one heartbeat interval) and tells the person's
  devices (`account_changed`, kind 255, version 0).

Informative: the operator's own surface is `dillad admin <noun> <verb>`, run at a shell on the
instance's host and acting as the operator, who is not a `users` row. `user list|show|disable|
enable|delete|reset-factors|reset-password`, `invite create|list|revoke`, `community list|show`, `device revoke`, `blob purge`
and `audit` read and write the same tables as the routes above. Every verb that changes state
writes an audit row with a null `actor` (and the same `action` names: `user.disable`, `user.enable`,
`user.delete`, `invite.create`, `invite.revoke`, `device.revoke`, `blob.purge`); a read-only verb
writes none. `invite create` prints the link once and stores only its hash; the audit row and the
log carry the 8-hex reference. The command is a separate process from `dillad serve` and cannot
close a gateway connection; the running instance ends the connections of a disabled user or a
revoked device within one heartbeat interval (`02` § Device sessions, item 6). `user delete` does
what `DELETE /v1/accounts/me` does and asks for no proof. It also deletes the account of an owner and
names the communities that then have none; on an account that is already deleted it finishes what is
left. `dillad serve` does the same by itself, from an hour after a deletion on, for every deleted account that is not
finished, also those that an earlier version deleted, and proposes their `Remove`s. After the command the sweep proposes
them (§ Accounts), and the other members get no op 54: a member list that is open shows the person until it is read
again. The command refuses a database whose schema is not the one the binary embeds (exit 78).

## Permissions

A permission set is a 64-bit unsigned integer; `roles.allow`, `roles.deny` and a channel
overwrite's `allow` and `deny` all carry it. The values are fixed and never renumbered, because a
stored row is a number, not a name. Bit 62 and above are never used, because `allow` and `deny`
are stored in a signed 64-bit integer on Postgres. A stored bit outside this table is ignored.

| bit | name | scope |
|---|---|---|
| 0 | `view_channel` | channel |
| 1 | `send_messages` | channel |
| 2 | `manage_messages` | channel |
| 3 | `pin_messages` | channel |
| 4 | `attach_files` | channel |
| 5 | `add_reactions` | channel |
| 6 | `read_history` | channel |
| 7 | `connect` | channel |
| 8 | `speak` | channel |
| 9 | `video` | channel |
| 10 | `screen_share` | channel |
| 11 | `create_invite` | channel (the invite routes read it community-wide, and a channel's overwrites change nothing: § Invites) |
| 12 | `kick_members` | community |
| 13 | `ban_members` | community |
| 14 | `manage_channels` | channel |
| 15 | `manage_roles` | community |
| 16 | `manage_community` | community |
| 17 | `view_audit_log` | community |
| 18 | `mention_everyone` | channel |
| 19 | `bypass_slowmode` | channel |
| 20 | `administrator` | community |
| 21 | `mute_members` | channel (server mute and deafen read it community-wide, and a channel's overwrites can only take it away: § Voice moderation) |
| 22 | `move_members` | channel |
| 23 | `manage_nicknames` | community |
| 24 | `moderate_members` | community |
| 25 | `control_music` | channel |
| 26 | `share_history` | channel |
| 27 | `manage_sounds` | community |
| 28 | `use_soundboard` | channel |

`control_music` lets a member control the managed Bot's music in a voice channel: play,
queue, skip, stop, seek and volume. The Bot resolves it for the call's voice channel with
that channel's overwrites (the actor must also hold `view_channel` there and be in the
call), so an overwrite can grant or deny DJ in one channel. Owners and administrators hold
it as they hold every bit. A Bot account never holds it. New communities do not give it to
`@everyone`.

`share_history` lets a member's devices answer a newcomer's history request in a channel (Part C
wave 4): only a device whose user holds it in that channel, overwrites applied, may claim the
request and share the channel's history, as deep as the channel's history policy (§ Channels)
allows. Owners and administrators hold it as they hold every bit. A Bot account never holds it,
whatever its roles, overwrites or approved capabilities say: the instance clears it from a Bot's
resolved permissions (R74). An older client masks the bit out
when it reads a role, so an older admin client that saves a role drops it.

`manage_sounds` ("Manage sounds", wire 8) lets a member add, edit and remove the server's sounds, any
uploader's (§ Server assets). It is a community bit, so channel overwrites cannot grant or remove it.
`use_soundboard` ("Use soundboard", wire 8) lets a member play sounds in a voice channel's call
(`02` § Upload class, class 3). It is channel-scoped like `connect`, `speak` and `control_music`, so
an overwrite can grant or deny it per voice channel. New communities give both to `@everyone`, and
migration 00064 adds both (`402653184`) to every existing community's `@everyone` role, so the
all-bits value becomes `536870911` (2^29 − 1). A Bot account never holds either, whatever its
roles, overwrites or approved capabilities say. An older client masks the bits out when it reads a
role.

`moderate_members` allows warning a member and applying or removing a text timeout, also that of
somebody who left while it runs. It is a
community permission, so channel overwrites cannot grant or remove it. In a community that
requires moderator second factors, a role grant carrying this bit requires the target to hold a
confirmed TOTP secret or a passkey.

A **community** bit is about the community, not one channel: a channel overwrite can neither grant
nor remove it. `@everyone` is the role at position 0 and applies to every member; no other role may
be created at or moved to position 0. A user's permissions in a channel resolve in this order:

1. The community owner holds every bit.
2. Starting from none, `@everyone` and then each role the user holds, in ascending `position`
   (ties broken by role id, bytewise), apply their `deny` and then their `allow`.
3. `administrator` in the result means every bit; without `view_channel`, no bit at all.
4. The channel's role overwrites for the roles applied in step 2, in the same order, then the
   user's own overwrite, apply their `deny` and then their `allow`; community bits keep their
   value from step 2.
5. `administrator` means every bit; without `view_channel`, no bit at all.

A DM or group DM (§ DMs) has no community, no roles and no overwrites: each participant holds
exactly `view_channel`, `send_messages`, `pin_messages`, `attach_files`, `add_reactions`,
`read_history`, `connect`, `speak`, `video` and `screen_share` in it, and anyone else holds nothing.

## Rate limits

Every bucket is in-process, keyed by `(class, subject)` where subject is the device session, the
user, or the client address (IPv6 keyed by `/64`, not `/128`). A refusal never reserves a token it
then gives back: an `Allow`-style check mutates nothing when it refuses. `retry_after_ms` in the
error array is the bucket's actual deficit, rounded up to the next millisecond; the `Retry-After`
header carries the same value in whole seconds. The commit and proposal paths are metered
separately and loosely, so the delivery service's own throttle never becomes the reason a
device loses its committer-election rounds.

The public webhook route `POST /hooks/{webhook_id}/{secret}` has buckets of its own (`10` §
Webhooks): `webhook_address_all` (per client address, 10 per second, burst 50) and `webhook_prefix_all`
(per network, IPv4 /24 or IPv6 /48, 50 per second, burst 250), spent by every request before any work;
the failure buckets `webhook_address` (per address, 2 per second, burst 20; reserved before the work
and given back when the secret matched) and `webhook_prefix` (per network, 20 per second, burst 100;
spent only by a request that fails before or at the secret check); and `webhook`, keyed by the webhook and spent once its secret
matched (30 a minute, burst 5). Avatar fetches have `webhook_avatar` (per webhook, one per 30 s, burst
2), `webhook_avatar_community` (one per 5 s, burst 5) and `webhook_avatar_all` (the instance, 2 per
second, burst 10). Its body cap is 8192 bytes, read before anything is parsed.

The Bot's socket routes have buckets of their own (`10` § Sealed request, § Reply, § State hints), keyed by
device, and they are the one place a Bot community's limits differ from a person's:

- `bot_command` meters `POST /v1/communities/{community}/bot/commands` per device and runs at the `read`
  rate (`limits.rate.read_per_second` and `read_burst`, 10 per second with a burst of 60 by default), so a
  command does not spend a device's write allowance. A person's client paces itself below it in a bucket of its
  own (`bot`, 8 per second with a burst of 48, 80 % of the server's).
- `bot_runtime` meters the Bot's other runtime routes (state hints, health) per Bot device at the same `read`
  rate.
- `bot_reply` meters `POST /v1/bot-runtime/replies` per Bot device at 200 per second with a burst of 400,
  because one Bot answers a whole community (about one answer a second for each of 200 members). The Bot
  paces its own replies below it, at 180 per second with a burst of 360, apart from its reads and hints.

Body caps: `max_ciphertext_bytes + 4096` on `POST /v1/groups/{id}/message`; `max_ciphertext_bytes` (default 196608) on
`POST /v1/channels/{id}/messages`, `PATCH /v1/channels/{id}/messages/{seq}` and `POST /v1/reports`
(`protocol/04`'s own worst-case legal envelope, ten attachments and two previews, is ≈ 129 KiB, so a
64 KiB cap would refuse a maximal but valid envelope before the validator ever saw it); `PUT /v1/backups/0/0` 256 bytes,
`PUT /v1/backups/1/0` and `/3/0` 1,048,640 bytes (1 MiB + 64), `PUT /v1/backups/2/{chunk_seq}`
4,195,328 bytes (4 MiB + 1 KiB), `PUT /v1/backups/4/0` to `/7/0` 262,208 bytes (256 KiB + 64); 64 KiB
on every other CBOR route;
`blobs.max_blob_bytes` on a blob `PUT`.

## Instance

| Method and path | Auth | Request | Response | Errors |
|---|---|---|---|---|
| `GET /v1/instance` | — or E, F (`instance.discovery`) | — | the discovery document below | `401` |
| `GET /v1/instance/limits` | — | — | the limits array below | — |

The discovery document is a thirteen-element array, in this order. A client reads the elements it knows
and skips any after them:

```
[
  wire_versions,           ; [uint]
  e2ee_versions,           ; [uint]
  media_versions,          ; [uint]
  instance_id,             ; bstr 16
  generation,              ; uint
  name,                    ; tstr, the instance domain
  registration_mode,       ; uint
  auth_methods,            ; [uint], ascending, no duplicates
  policy_version,          ; uint
  external_sender_key_id,  ; bstr 16
  external_sender_pub,     ; bstr 32
  upload_classes,          ; [[group_kind(uint), [class(uint)]]], wire 8
  features                 ; uint, a bit field
]
```

`wire_versions` is the list the gateway's `hello` offers, from the same value: `[8]` in this
version (`02` § Gateway frames, op 0; `10` § Session capability and compatibility). `e2ee_versions` and `media_versions` are `[1]`.
`upload_classes` (wire 8) is the classes each group kind takes, the table of `02` § Upload class:
`[[0,[0,1,2]],[1,[3,4,6]],[2,[0,1,2]],[4,[5]]]` (class 6 since wire 10). This document is the only place it is advertised
(`hello` stays at nine elements). A client reads it as information only.

`features` says what this instance does beyond its wire version. Bit `1`: reports are withheld from
their author, and `GET /v1/reports` takes `before` and ends a page at its byte budget (§ Reports). Bit
`2` (the value 2, as bit `1` is the value 1): a moderator can remove files of a message (`10` § Removing files of a
message). A client ignores bits it does not know, and reads a document without the element as `0`.

`external_sender_key_id` and `external_sender_pub` are the key id and the Ed25519 public key of the
instance's current external-sender signing key (`03-identity.md` § Instance keys): the entry of
`key_history` the instance row names. A client creating a `text` or `call` group puts
`external_sender_pub` in the group's `external_senders` extension, which is how the instance can
propose into it. Only the public half is served; `key_history` itself never is. After a rotation
the document carries the new key, and the rotation proposal of `03` is how existing groups move.

`registration_mode` is **0 invite-only, 1 open, 2 closed**. Invite-only is 0 because it is the
default an instance starts in; `closed` accepts no new account by any route. `auth_methods` values
are **0 password, 1 totp, 2 passkey, 3 oidc**. Every other value of either field is reserved and a
client MUST ignore an `auth_methods` entry it does not know rather than refusing the document.

The limits array is eleven unsigned integers, in this order:

```
[
  max_ciphertext_bytes, max_blob_bytes, max_attachments, max_previews,
  max_keypackages_per_device, keypackage_refill_threshold, blob_quota_bytes,
  heartbeat_ms, max_frame_bytes, handshake_retention_days, ciphertext_retention_days
]
```

`max_frame_bytes` is `max_ciphertext_bytes + 512` and is the same number the gateway advertises in
its `hello` frame; an instance that changes `limits.max_ciphertext_bytes` moves both together.

Every HTTP response under `/v1` carries `X-Dilla-Generation: <uint>`, so an HTTP-only client notices
a restore without holding a gateway connection.

## Operational endpoints

These are not under `/v1` and carry no CBOR.

| Method and path | Auth | Response |
|---|---|---|
| `GET /healthz` | — | `200 ok` while every background worker makes progress; `500` naming the stalled ones otherwise |
| `GET /readyz` | — | `200 {"status":"ready"}`, or `503` with `"unready"` and only the failed gates named, or `"draining"` during shutdown |
| `GET <metrics.path>` (default `/metrics`) | `Bearer` token when `metrics.require_admin` | the Prometheus text exposition; `401` without the token |

The metrics token is the environment variable `DILLA_METRICS_TOKEN`, never a `dilla.toml` key: the
configuration file is diffed and copied around, and the token is a credential (systemd's
`EnvironmentFile=` is where it belongs). With `metrics.require_admin = true` and the variable unset,
the instance guards the endpoint with a random token nobody holds and logs that every scrape will be
refused, so an unset token never leaves the endpoint open.

## Web client and content manifest

**Retired (2026-11-26).** The instance no longer serves a browser client, so this section, the content
manifest and the client's CSP no longer describe a served surface. What the instance answers now:

- A request for which the instance has a route is answered by that route, as before. A path equal to or
  below one of the reserved prefixes `/v1/`, `/gateway`, `/rtc`, `/i/`, `/hooks/`, `/desktop-auth/`, `/healthz`,
  `/readyz`, `/metrics` and `/debug/` is never answered by the download pages: an unknown one is `404` with the body
  `404 page not found`, a known one asked with the wrong method `405` with `Allow`.
- Any other extensionless path (`/`, `/welcome`, `/c/<community>/<channel>`, `/index.html`) is `302` with
  `Location: /download`, `Cache-Control: no-store` and no body. The target is fixed: no query string or `Host` is
  echoed. Any other path is `404`, and a method other than `GET` or `HEAD` is `405`.
- `GET /download` is the Download Dilla page. It and its assets (`/desktop-download.css`,
  `/desktop-download-brand.png` and the embedded font `/jetbrains-mono.woff2`) are served `no-cache` with an
  `ETag`, under `Content-Security-Policy: default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self';
  base-uri 'none'; form-action 'none'; frame-ancestors 'none'` and a `Permissions-Policy` that turns every feature
  off. `/download/{platform}` redirects to the current desktop release.
- `/app-version.json` does not exist, and there is no `dilla-manifest.json`. The gateway sends no `app_build` in
  `ready`/`resumed` (`02` § Gateway frames), so a client has no web build to verify.
- Browser sign-in through OIDC is refused. `GET /v1/auth/oidc/start` without a `desktop_request` is `403 E_FORBIDDEN`
  ("this server serves no browser client: sign in from Dilla desktop") once OIDC is configured and enabled; the
  desktop flow (`/desktop-auth`) is unchanged. The callback accepts only the desktop cookie. The `403` is
  deliberately answered before the login throttle and before OIDC discovery: it stores nothing, spends no login
  token and asks the identity provider nothing, so a refused browser flow cannot drain an address's login budget.
  Keep that order.

A test-only seam, `dilla-testhost -web-root` (`dilladtest` `WebRoot`, `Options.Web`), still serves a given directory
tree, verified against its manifest, for the desktop's test harness; `dillad serve` has no way to set it.

**The invite landing page.** The invite landing page (`GET /i/{code}`, `text/html`) is desktop-only. It shows an
"Open Dilla desktop" link to a `dilla://` invite URL when one can be made, a link to `/download`, and the text
"Connect to … and paste this invite code". It links to no browser client.

## Flags

`users.flags` is a bitfield. Two bits are assigned at `wire_version = 1`:

| bit | meaning |
|---|---|
| 0 | instance admin |
| 1 | bot operator |

Every other bit is reserved, MUST be written as 0 and MUST be ignored on read.


### Wire-6 transport

Human clients and managed Bots offer `[6]` to session negotiation and the gateway, and the instance
supports only 6 (`07` § Versions). A client that offers nothing at or above 6 is `426
E_UPGRADE_REQUIRED` on `POST /v1/sessions/negotiate` and on a session's first socket request, and the
gateway closes its `identify` with 4006. The desktop app turns that into "Update dilla to continue"
with its update button.

The ephemeral ops of `02` (typing, presence activity, call statistics) are socket-only.
Presence activity and call statistics are also socket requests (`POST /v1/accounts/me/presence/activity`
and `POST /v1/calls/{call_id}/stats`). They charge the same single five-second reservation per device
as op 57 and op 58, so no path refreshes activity more than once per five seconds. Rejected or cancelled call reports release the reservation;
accepted reports update only the existing coarse in-memory counters. There is no build notice and no
`/app-version.json` any more (§ Web client and content manifest, retired). There is no HTTP telemetry fallback and no retry follows an ambiguously delivered sample.
