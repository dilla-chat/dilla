# Server assets and the soundboard (storage and protocol)

Status: design decided by Jonas on 2026-12-13, ready to plan. Points marked **(Claude's ruling — Jonas may
overrule)** were settled by Claude inside his decisions; the rest are his.

This spec designs how a sound is stored, shared, keyed and played. The interface (the button, the picker, the add
dialog) is already decided in `2026-12-12-soundboard-design.md` and does not change here, except its limits (10 s,
not 5 s: see § Limits). The evidence, with file and line references, is in `.superpowers/sdd/soundboard-recon.md`;
this spec cites it as "recon §n".

Scope: dillad (`internal/`), the protocol documents (`protocol/01`, `02`, `04`, `07`, `09`), the Rust core
(`core/dilla-core`) and the GPUI desktop client (`clients/desktop`).

## Intent

Anyone in a call of a server can press a short sound that everyone in the call hears. A sound is a server's
**end-to-end encrypted shared asset**: every member device holds the catalog and the keys, the instance stores only
ciphertext, and a press sends a small signal. **Each client plays its own cached copy.** No audio is sent through
the SFU.

Dilla has no encrypted asset that belongs to a server today (recon §1): attachments are tied to one channel, and no
MLS group spans a server. Server icons, avatars and custom emoji (roadmap W3, W6) need the same thing. So the
soundboard builds a **general server-assets store**: a server-wide MLS group that carries asset keys, and community
blob references that hold the ciphertext. Only the soundboard is built on it now.

## Goals

- A member with "Manage sounds" adds a sound in the add dialog; within seconds every online member device has it.
- A member with "Use soundboard" in a call presses a sound; everyone in the call hears it, about as fast as a chat
  message travels.
- The instance never learns a sound's audio, name or icon, nor which sound was played.
- The instance enforces every rule it can without reading content: permission, server mute, server deafen, timeout,
  the 3 s cooldown, the size cap and the 48-sound cap.
- Receivers enforce cooldown and mute themselves too, so a modified sender cannot make an honest client play.
- The store is shaped so server icons, avatars and custom emoji can use it later without another wire bump.

## Non-goals

- Server icons, avatars and custom emoji themselves. Only their constraints on the store are written here (§ Reuse
  constraints).
- Soundboards in DM and group-DM calls: they have no server **(Claude's ruling — Jonas may overrule)**. The DS refuses
  a play in such a call.
- Sounds from other servers.
- Renaming a sound and the tile menu (not drawn in the interface spec). Removing has a protocol here; its UI is left
  to the builder (§ Left to the builder).
- Re-keying sounds. A sound's key never changes; a removed member keeps what it already had.

## Anti-goals

- **No server-readable assets** (plaintext like webhook avatars). It would contradict "a sound is an E2EE asset".
- **No audio over the SFU** and no LiveKit data packets: call tokens keep `CanPublishData: false`
  (`internal/sfu/grants.go:56`) and DEV-61 stays green.
- **No sound keys carried in call groups.** The catalog must not vanish when no holder is in the call.
- **No new logging of content.** Names, icons, sound ids, blob ids and play ids never appear in logs, metrics labels or
  audit rows.

## Constraints

- **Privacy.** What the instance may see: who uploaded a blob of what size, who fetched it, the community's count of
  sound references, and that a device in a call sent a padded 256-byte message of class 3 or 4 at a time. Nothing
  else. The Bot is never in an assets group and never holds either new permission.
- **Logging.** dillad logs no name, icon, `asset_id`, `blob_id`, `play_id` or ciphertext, at any level. Errors name
  the route and the code only. The desktop logs none of them either (its log may name the community, as today).
- **Wire rules** (`protocol/07-versioning.md`): a pull request changes the protocol documents, adds a row to the `07`
  table and regenerates vectors. This work bumps `wire_version` to **8** (§ Wire 8). `e2ee_version` stays 1 and
  `media_version` stays 1: the new group kind, payloads and classes are added inside e2ee 1, as envelope types 7
  and 8 were.
- **Permissions** are numbered bits and never renumbered (`09` § Permissions).
- **Design wins** on anything the interface spec draws.

## Limits

| limit | value | enforced by |
|---|---|---|
| clip length | at most 10 s (10 000 ms) | clients (the add dialog; receivers refuse a longer `duration_ms` or a longer decoded clip) |
| stored clip | at most 2 MiB of ciphertext (2 097 152 bytes) | the instance, on the community reference `PUT` |
| picked input file | at most 50 MB and 10 minutes decoded | the uploading client only; see below |
| sounds per server | 48 live sound references | the instance, on the `PUT` |
| name | 1 to 24 characters, unique in the server | clients |
| input formats | MP3, OGG (Vorbis or Opus), WAV, FLAC | the uploading client |

The 2 MB cap applies to the **stored** clip, not the picked file: the client trims, downmixes and levels locally, so
a larger file is fine. The client-side input cap of 50 MB and 10 minutes decoded is there only so that decoding
cannot exhaust memory **(Claude's ruling — Jonas may overrule)**. The interface spec's "5 seconds" strings and the
"0:02.4 – 0:06.0 / 3.6 s of 5 s" examples become 10 seconds; the builder updates that spec's text and the strings.

## Approaches considered

All three share the permissions, the caps, the client-side name and length checks, receiver enforcement and
playback into the call's `PlayoutSink` (recon § Approaches).

**A. A server assets group, and the play as an MLS message in the call group. Chosen.** A new group kind holds every
member device of the community; sounds are attachment-shaped blobs under community references; the catalog travels
in the assets group; a play is an encrypted application message in the call's own group. It is the only option that
keeps "an end-to-end encrypted asset" true through to the play: the instance never learns which sound was played. It
still lets the instance enforce permission, mute, timeout and cooldown at upload, by upload class. It costs a new
group kind, lifting L-CORE-52 (`core/dilla-core/src/client/sync.rs:849`, `messages.rs:1906`) and a wire-8 bump, all
paid once for icons, avatars and emoji too.

**B. The same assets group, with the play sent through a server route** (`POST /v1/calls/{call_id}/sounds/play`, fanned
out as a new op). Not chosen: the instance learns which sound id each person played and when, and Jonas ruled that
it must not. It is the fallback if lifting L-CORE-52 turns out unsafe: only the play leg changes.

**C. A hidden system text channel holding sounds as attachments, played through a server route.** Not chosen: joiners
get the catalog only through history sharing, which needs a `share_history` holder online (owners and admins by
default); "Manage sounds" would need to delete other users' channel references, which `09` forbids; every place that
lists, counts, archives or retains channels needs a special case, including the retention sweep that would delete
sounds; it does not extend to icons and avatars; and it still needs a wire bump for new envelope types.

## Design

### 1. The assets group and its membership

A new MLS group kind in `protocol/01-groups.md` § Group kinds:

| kind | value | one per | members (leaves) | external sender |
|---|---|---|---|---|
| `assets` | 4 | community | every device of every member of the community, never a Bot account | the instance |

- **Binding.** `dilla_binding` with `kind` 4, `community_id` the community, `target_id` the community id again,
  `media_version` 0. Clients accept kind 4 under binding rule 1 as they accept 0 to 2.
- **Readable communities** get an assets group too: `E_MODE_READABLE` does not apply to kind 4.
- **Creation.** One per community, created lazily. The instance answers a new member-only route
  `GET /v1/communities/{id}/assets-group` → `200 [group_id(bstr16)|null]`. A client that reads `null` creates the
  group with `POST /v1/groups` (kind 4 binding). The instance accepts it from any non-Bot member device of the
  community while the community has none, records it as the community's assets group under the community lock,
  and answers `409 E_GROUP_EXISTS` to the loser of a race, which then reads the route again and joins the winner by
  external commit. After the `201`, the instance issues Add proposals for every other eligible device, at most 256 per
  commit, exactly as for creating a private channel (`01` § Joining). A new community creates its assets group with
  its first channel groups, from the creator's device.
- **Who is eligible.** Every unrevoked device of every member of the community whose account kind is not Bot. The
  instance's eligibility check (`02` invariant 4) gains this rule for kind 4; a client's role snapshot check for an
  external sender's `Add` accepts a member of the community who is not a Bot.
- **Joining and leaving follow community membership, driven by the instance:**
  - a member joins the community (invite, rejoin after a lift): the instance proposes an `Add` for each of their
    devices, or an online device joins by external commit;
  - a member enrols a new device: that device joins by external commit, as it joins its channels' groups;
  - a member leaves, is kicked or banned, or revokes a device: the instance proposes a `Remove` of each leaf, and the
    sweep that removes stale text-group leaves (`09` § Bans) covers kind 4 with "the community no longer admits the
    user" as its rule;
  - a community deleted closes its assets group.
- **Member proposals** follow the text-group policy: a member may `Remove` only its own leaves; member `Add`,
  `GroupContextExtensions`, `ReInit` and `PreSharedKey` are refused.
- **Past epoch secrets:** 300 seconds, as in text groups.
- **Send policy for unverified leaves** **(Claude's ruling — Jonas may overrule)**. Every assets-group send (all four
  ops of § 3) goes through the send gate text groups use today, large open channels included:
  `send_block` (`core/dilla-core/src/client/trust.rs:1083`, applied at `core/dilla-core/src/client/messages.rs:1916`).
  A member leaf with a stored failed or changed-key verdict blocks sending into the group (a changed UMK wins as the
  reason). A leaf only pending its signed device list does not block. The code has no separate policy for large
  channels: this one gate applies to every text group, and kind 4 uses it unchanged, with nothing stricter.
  Trade-off: one member's unverified identity change stops adds and snapshots from every device that holds that
  verdict, until the change is verified or that leaf leaves. The § 4 timeout lets a device that is not blocked
  answer a joiner in the meantime. Members are entitled to the sounds anyway, so a pending leaf receiving keys
  leaks nothing they are not owed.
- **Retention** **(Claude's ruling — Jonas may overrule)**. Kind-4 groups are exempt from the community's archival
  retention sweep (`02` § Retention), so a community policy never deletes catalog messages. Delivery retention is
  unchanged: a row stays until every cursor has passed it, or for 30 days. The catalog's source is the snapshot (§ 4),
  not the log, so a device that comes back to a pruned log (`E_PRUNED`) asks for a snapshot.
- **Restore** **(Claude's ruling — Jonas may overrule)**. Invariant 11 (`02` § Invariants) applies as to every group:
  a member device heals the assets group by `POST /v1/groups/{id}/heal`. If no heal succeeds within 24 hours, or
  the group is missing, the instance closes it, `GET …/assets-group` answers `null`, and the group is re-created by
  the normal creation path above: any non-Bot member device, not the owner's alone. After joining a re-created
  group, each member device that holds cached records re-announces them: after a random wait of 0 to 10 s, it sends
  op 2 snapshots (§ 4) of the records the new group has not yet carried. The records keep their original
  uploaders' signatures, and receivers accept them by § 3 rule 2, so only sounds whose references still exist come
  back. The device that re-creates the group gets no "complete" status from that: completeness is judged against
  the reference list (§ 4).
- **Mode changes** leave the assets group alone. dilla has no community-wide mode: `mode` is a field of a channel
  (`09` § Channels, the `mode` row). A `PATCH` that takes a text channel out of end-to-end encryption closes that
  channel's `text` group only (`09` § Channels: "closes the channel's open `text` group … its `call` group, if any,
  is untouched"). A kind-4 group belongs to no channel, so no mode change closes or replaces it.
- **Size.** The group is as large as the community's member device count, the same as the text group of a public
  channel today. It adds one commit per membership change to every member device.

### 2. The blob store, community references and GC

A sound's audio is stored like an attachment: ciphertext under its own SHA-256, published by a **reference**. A new
reference kind belongs to a community instead of a channel: `community_blob_refs(blob_id, community_id, kind,
uploader_user, uploader_device, created_at, confirmed_at, …)`, Postgres and SQLite, in a new migration.

`kind` is the **asset kind**, shared with the envelopes (§ 3): `0` sound. Values `1` and up are reserved for later
kinds (server icon, custom emoji, avatar) and are refused with `400 E_INVALID_REQUEST` until a later spec defines
them.

New routes in `protocol/09-http-api.md`, beside the channel blob routes and with the same body, header, hash, quota,
upload-rate and `Range` rules unless stated:

| Method and path | Request | Response | Permission |
|---|---|---|---|
| `PUT /v1/communities/{id}/assets/{blob_id}?kind=0` | the ciphertext | `201 [blob_id(bstr32), size(uint)]` new, `200` already present; `413 E_TOO_LARGE` over the kind's cap; `409 E_ASSET_LIMIT` at the kind's count cap; `422 E_INVALID_REQUEST` on a hash mismatch | kind 0: `manage_sounds`, and not under a timeout |
| `POST /v1/communities/{id}/assets/{blob_id}/confirm` | — | `204` | the uploading user, not under a timeout |
| `GET /v1/communities/{id}/assets/{blob_id}` | — | `200` the ciphertext, `206` for `Range` | community membership, not a Bot |
| `HEAD /v1/communities/{id}/assets/{blob_id}` | — | as `GET`, no body | community membership, not a Bot |
| `DELETE /v1/communities/{id}/assets/{blob_id}` | — | `204`, also when already gone | the uploading user, or kind 0: `manage_sounds`; either way not under a timeout |
| `GET /v1/communities/{id}/assets?kind=0` | — | `200 [[blob_id(bstr32), uploader_user(bstr16), uploader_device(bstr16), created_ts(uint), size(uint), confirmed(uint)]]`, sorted by `created_ts` then `blob_id` | community membership, not a Bot |

- **Caps for kind 0:** a ciphertext of at most 2 097 152 bytes (checked on `Content-Length` before the body is read,
  and on the bytes read), and at most **48** live references (pending or confirmed) in the community. The 49th `PUT`
  is `409 E_ASSET_LIMIT`, a new code. The count and the insert happen under the community lock, so two racing uploads
  cannot both take the 48th place.
- **Timeouts** **(Claude's ruling — Jonas may overrule)**. A member under a timeout cannot add or remove sounds:
  `PUT`, confirm and `DELETE` answer `403 E_FORBIDDEN`, and so does class 5 (§ 5). This matches how a timeout gates
  a play. Reading stays open to them. Server mute and deafen are voice penalties: they gate plays, not adds or
  removes.
- **One reference per blob.** A community holds one reference per `blob_id`, as a channel does, and receivers keep one
  catalog entry per `blob_id` (§ 3 rule 2). So the 48 references the instance counts are at most 48 sounds.
- **Reading** answers `404 E_NOT_FOUND` whenever the community holds no reference to the blob, as for channels, and
  `404` to a non-member exactly as to an unknown community.
- **Pending and confirmed** work as for channels: the uploader confirms before sending the add envelope; an
  unconfirmed reference expires after `blobs.pending_ttl`. Receivers ignore unconfirmed references (§ 3).
- **Deleting** removes the reference, not the bytes. Unlike channel references, a holder of `manage_sounds` may
  delete another user's sound reference: the instance enforces it as an ACL, it reads no content, and it needs no
  signed moderation event. Every accepted delete writes an audit row `sound.delete` naming the actor and the
  uploader, and no id **(Claude's ruling — Jonas may overrule)**. After a delete the instance sends op 54
  `community_changed` to the community's members, so a client that missed the remove envelope still reconciles.
- **The reference list is the authority.** It is what a sound may be: receivers accept a catalog entry only while its
  `blob_id` has a live, confirmed reference of the right kind (§ 3). So a removal is final even if a remove envelope
  is lost, and a snapshot cannot bring back a removed sound.
- **GC.** When the last reference to a blob goes, the instance marks it unreferenced and unlinks it after
  `blobs.gc_grace`, as for every blob. A sound's key is random per sound, so its ciphertext is never shared with
  another reference in practice.
- **Retention.** Community references are outside the community retention sweep (`09` § Retention), which applies to
  channel content. They live until deleted, until the community is deleted, or until an instance administrator purges
  the blob (`410 E_PRUNED`).
- **Quota.** A sound counts against its uploader's `blobs.quota_bytes_per_user` and spends the upload-rate budget, as
  an attachment does.
- **A leaver's sounds stay** **(Claude's ruling — Jonas may overrule)**: leaving, a kick or a ban does not touch
  that user's community references. A deleted account's references stay too and stop counting against any quota.
  "Manage sounds" holders can remove them.

### 3. The envelopes

The assets group carries its own application payload, not the nine-element text envelope of `04` (that format
stays text-group only). Deterministic CBOR, padded to 256 bytes like all application data (`01`). Every upload into
an assets group is **upload class 5** (§ 5).

**Asset envelope:**

```
[
  v,       ; uint, = 1
  op,      ; uint: 0 add, 1 remove, 2 snapshot, 3 snapshot request
  body     ; per op, below
]
```

**An asset record** (used by add and snapshot):

```
[
  asset_id,         ; bstr 16: derived, SHA-256("dilla asset id v1" || community_id || blob_id)[0..16]
  kind,             ; uint: the asset kind, 0 sound
  blob_id,          ; bstr 32: SHA-256 of the stored ciphertext
  key,              ; bstr 32: random per asset
  nonce,            ; bstr 12: random per asset
  size,             ; uint: plaintext bytes
  meta,             ; array: kind-specific, below
  uploader_device,  ; bstr 16
  created_ms,       ; uint: the uploader's clock, for ordering only
  sig               ; bstr 64: Ed25519 under the uploader device's signature key (dsk) over the
                    ;   deterministic CBOR of ["dilla asset v1", community_id, the record's first nine elements]
]
```

The ciphertext is `AES-256-GCM(key, nonce, aad = "dilla sound v1")` over the canonical clip (§ 6). Later kinds use
their own `aad`.

`asset_id` is never chosen: it is the first 16 bytes of
SHA-256(`"dilla asset id v1"` ‖ community_id (16 bytes) ‖ `blob_id`). A `blob_id` belongs to exactly one
uploader's confirmed reference, so two records with the same `asset_id` name the same reference, and no member can
claim another member's `asset_id`. A receiver refuses a record whose `asset_id` is not that derivation as malformed
(`E_ASSET_STRUCTURE`). **(Ruling T2-I2, 2026-12-13: replaces an uploader-chosen random `asset_id`, under which the
first record accepted for an `asset_id` let a member hijack another member's sound on a device still catching up.)**

**Sound meta** (kind 0):

```
[
  name,         ; tstr: 1 to 24 Unicode scalar values after NFC and trimming, at most 96 bytes, no control characters
  icon,         ; tstr: at most 32 bytes, an icon name of the add dialog's 24 (e.g. "megaphone"); unknown shows "volume-2"
  duration_ms,  ; uint: 1 to 10 000
  format        ; uint: 0 = WAV, PCM 16-bit little-endian, mono, 48 kHz; others reserved
]
```

**Bodies:**

| op | body | sent by |
|---|---|---|
| 0 add | `asset` (one record) | the uploader's device, after confirming the reference |
| 1 remove | `[asset_id(bstr16), kind(uint)]` | the device that deleted the reference |
| 2 snapshot | `[epoch(uint), part(uint), parts(uint), [asset, …]]` | the committer of an Add commit, or the answerer of a request (§ 4) |
| 3 snapshot request | `[for_device(bstr16)]` | a member device whose catalog is incomplete or stale |

**The snapshot format is frozen by wire 8 as above.** A snapshot is an application message to the whole group, so it
names no device. It covers every device that holds the epoch it was sent in: `epoch` is the group epoch the sender
was in when it sent it, which is the epoch its Add commit created, or the epoch in which it answered a request.
Every device added by that commit, and every device that sent a request before it, is served by the one message.
Limits: a snapshot part carries at most 48 records. A sound catalog of 48 records of about 250 bytes each is one
part of about 13 KB. `part` counts from 0 and `parts` is at most 64, so later kinds with larger catalogs fit
without a new op. A receiver merges parts as they come and needs no reassembly.

**Receiver rules** (the core, before anything reaches the app):

1. The MLS sender's leaf passes the `01` § Joining checks, and the sender is not a Bot.
2. A record is accepted only if all of these hold:
   - `asset_id` is derived from the community and `blob_id` (above); any other is refused as malformed;
   - `sig` verifies under the `dsk_pub` that `uploader_device` had **when the sound was added** (below);
   - the community's reference list holds `blob_id` with that `uploader_device`, confirmed, of the same kind;
   - the meta passes the kind's limits;
   - for an **add**, the MLS sender is `uploader_device` itself;
   - no entry the receiver holds already names the same `blob_id` or the same `asset_id` (rule 4).

   A record that fails is dropped silently (counted in a debug counter, never logged with ids).

   **Add-time key validity** **(Claude's ruling — Jonas may overrule).** The uploader's signed device list is
   hash-chained, and each entry carries `added_at` and `revoked_at` (`03-identity.md` § Device list). A verifier can
   fetch the whole validated history with `GET /v1/users/{user_id}/device-list?after=n` (`09`). The receiver takes
   the reference's `created_ts` (the instance's time, from the reference list) as the add time. It accepts `sig` if
   some validated version of the uploader's list names `uploader_device` with that `dsk_pub`, with
   `added_at ≤ created_ts`, and either no `revoked_at` or `revoked_at > created_ts`. Revoking, unlisting or
   quarantining the device later does not remove the sound: this extends "a leaver's sounds stay" to devices. It is
   a deliberate exception to `03`'s rule that a revoked device's messages are final, and it applies to asset records
   only. A later quarantine of the uploader's leaf (for example a changed UMK) does not retract records already
   accepted. A "Manage sounds" holder can remove any sound. Trade-off: the instance supplies `created_ts`, so it
   could backdate a reference to before a revocation. It would still need a record signed by that device's key, so
   only a stolen and later revoked device key, working with the instance, gains anything from it.
   A deleted account's list is still served today (`DELETE /v1/accounts/me` only tombstones the account, `09`
   § Accounts), so its records keep verifying. If a later purge stops serving a list, devices that already hold the
   entry keep it while the reference exists. A joiner that cannot fetch the list refuses the record (fail closed),
   and a "Manage sounds" holder can add the sound again.
3. A **remove** is a hint: the receiver re-reads the reference list and drops every catalog entry whose `blob_id` has
   no live reference. A forged remove therefore removes nothing.
4. **One entry per `blob_id`.** The receiver refuses a second record naming a `blob_id` or an `asset_id` it already
   holds, so one uploader cannot spread many names over one reference. The first record accepted wins. A snapshot
   merges by these keys, and records already held are kept as they are. Records are re-checked against the reference
   list read after the snapshot arrives.
5. Name uniqueness is the clients' job. The add dialog refuses a name already in the catalog, compared after NFC,
   trimming and case folding. If two adds race and both land, both sounds stay; the one whose reference is later in
   the list's order is shown with " (2)" after its name, locally, until one is removed **(Claude's ruling — Jonas may
   overrule)**.
6. A record the receiver accepts is stored in the core's per-community catalog with its key; the blob is prefetched
   (§ 6).

**Reconciliation.** On every op 54 `community_changed` for the community, and on start, the client re-reads
`GET …/assets?kind=0` and drops entries without a live reference. A live confirmed reference with no catalog entry
older than 60 s makes the client send a snapshot request (§ 4).

**Removing a sound** (by the uploader or a `manage_sounds` holder): `DELETE` the reference, then send op 1. Every app
drops its catalog entry and deletes its cached ciphertext and decoded samples **(Claude's ruling — Jonas may
overrule)**. A copy someone already kept outside the app, or an old device's store, is out of reach; the spec does
not pretend otherwise.

### 4. Joiner snapshots

A device that joins the assets group (by Welcome or external commit) holds keys from its join epoch on and so has no
catalog. It gets one as a **snapshot**.

- **Complete catalog.** A device's catalog is complete when it holds an accepted entry for every live, confirmed
  reference in the reference list (`GET …/assets?kind=0`). It stays complete while it applies every group message
  without a gap. So a device that joins while the list is empty is complete from the start, with an empty catalog,
  and has nothing to wait for. A device that hits `E_PRUNED` or a gap reads the list again and sends a request if
  entries are missing.
- **Only the committer answers an Add.** The device that made an Add commit sends **one** snapshot after it, if it
  has read the reference list since joining and its catalog is not empty. A sound whose reference has no add is only
  missing from the snapshot; completeness decides a joiner's wait and the `soundboard.arriving` line, nothing else. The snapshot is an application message to the whole group, so it covers every
  device that commit added (§ 3, the snapshot format). When the group is first created, the creator's catalog is
  empty, so it sends no snapshot, and the devices its creation batches add are complete because the list is empty
  (or will be once they read it). A committer that has not read the list, or whose send is blocked (§ 1, send
  policy), sends nothing; the joiner's timeout covers that.
- **An external commit has no answering committer.** The joiner is its own committer and holds no catalog. So after
  an external join, the joiner sends op 3 at once if the reference list holds a live sound.
- **Requests and the timeout.** A joiner whose catalog is still incomplete **30 s** after joining sends op 3; a
  snapshot that leaves it incomplete does not end the wait. Any device that has read the list since joining, with a
  non-empty catalog, that reads an op 3 waits a random **0 to 5 s**. It then sends one snapshot unless a whole
  snapshot (every part, from one sender) read since the request carried exactly the records it holds for every
  live, confirmed reference; a narrower or altered one cancels nothing.
  A device that comes online later catches up the log, sees a request with no snapshot after it, and answers by the
  same rule, so a joiner gets the list once another member device is online. This needs no new instance state.
  Duplicates from the backoff race are harmless (rule 4).
- **When nobody is online** **(Claude's ruling — Jonas may overrule):** the joiner gets the list once another member
  device is online. Until then the picker shows, in place of "No sounds yet", the line "Sounds are on their way.
  They arrive when another member is online." (string `soundboard.arriving`), shown while the reference list holds
  at least one live sound and the catalog is incomplete. The joiner may still add sounds: an add needs no catalog,
  but the name check is then against what it holds, and rule 5 settles a clash.
- **Repeat requests.** A device whose catalog stays incomplete, after the timeout or because reconciliation finds
  references without entries, sends op 3 at most once a minute.
- **Volume.** A joining wave costs one snapshot per Add commit, and commits come at most one in flight per device
  (`02` § API). Requests cost one snapshot per backoff race, plus at worst a few duplicates. That fits the class-5
  limiter of § 5. A creation batch of 256 Adds costs one snapshot, or none at creation.
- **Prefetch.** After accepting entries, the joiner downloads every blob in the background, at most 4 at a time.
- **What leaks.** Every current member receives the snapshot's keys; they already hold them, so nothing new leaks.
  There is no `share_history` gate and no depth policy, because every member holds the catalog anyway.

### 5. The play message and DS enforcement

A press sends a **play payload**, an MLS application message in the call's own `call` group. This lifts L-CORE-52 for
this payload only: the core decrypts a call group's application message, accepts it only as a play payload, and
still skips anything else.

```
[
  v,         ; uint, = 1
  op,        ; uint: 0 play, 1 stop
  play_id,   ; bstr 16: random per press; a stop names the play it stops
  asset_id,  ; bstr 16 for a play; null for a stop
  sent_ms    ; uint: the sender's clock, for ordering and the progress line only
]
```

Padded to 256 bytes. A play is **upload class 3**; a stop is **upload class 4**. Receivers drop a payload whose class
disagrees with its `op` (3 with play, 4 with stop).

**Upload classes after this work** (`02` § Upload class):

| class | meaning | groups that take it |
|---|---|---|
| 0, 1, 2 | as today | `text` only |
| 3 | sound play | `call` of a community voice channel only |
| 4 | sound stop | `call` of a community voice channel only |
| 5 | asset message | `assets` only |

Any other class in a group of a given kind, and a class 3 or 4 in a DM or group-DM call, is `403 E_FORBIDDEN`.
`GET /v1/instance` advertises the new list. `hello` does not: it keeps its nine elements, because the shipped wire-7
desktop decodes it strictly and must still reach its version check and update prompt.

**DS checks for class 3**, in `PostPolicy.check` (`internal/api/postpolicy.go`), after the current-leaf check and
under the group lock, reading no content:

1. The uploader is not a Bot.
2. The uploader's user holds `use_soundboard` in the call's voice channel, overwrites applied (§ 7).
3. The user is not server muted, not server deafened (`09` § Voice moderation) and not under a timeout. A timed-out
   or server-deafened member cannot play **(Claude's ruling — Jonas may overrule)**. A failed read of these flags fails
   closed.
4. The user's last accepted class-3 upload in this call, from any device, is at least **3 s** old; otherwise
   `429 E_RATE_LIMITED` with `retry_after_ms`. The mark is per call and user, in memory beside the call (calls are
   in memory already), raised only by an accepted class-3 upload. Replacing your playing sound is a new play and
   counts **(Claude's ruling — Jonas may overrule)**.

Any failure of 1 to 3 is `403 E_FORBIDDEN`. Nothing is stored or relayed for a refused upload.

**DS checks for class 4:** current leaf and not a Bot. A stop is **free** of the cooldown **(Claude's ruling — Jonas
may overrule)**, and of the mute and timeout rules (stopping is always allowed). It is bounded by a per-user limiter
of 10 stops per 10 s against floods (`429 E_RATE_LIMITED`).

**DS checks for class 5:**
- the group is an assets group;
- the uploader is a current leaf and not a Bot;
- the uploader is not under a timeout **(Claude's ruling — Jonas may overrule)**: `403 E_FORBIDDEN`, as for a play
  and the reference routes;
- a per-user limiter of 60 messages a minute.

The limiter is checked against § 4's volume. It sees one snapshot per Add commit, one per answered request, and
during a restore one re-announcement burst per device of at most `parts` messages. That stays far below 60 a
minute, so the limit stands. "Manage sounds" is enforced on the reference routes (§ 2), and receivers bind adds to
references (§ 3 rule 2), so the class needs no permission check of its own.

**Retention of plays.** Play rows are stored like any call-group message and go with the call group. Receivers never
play a stale one (§ 6).

### 6. The client playback path

**Adding (the uploader's client).** Decode the picked file with the decoders the desktop already has (`rodio`,
`symphonia`, `opus-pure`; recon §4), trim to the selection, downmix to mono, resample to 48 kHz, level to voice
loudness, and write the **canonical clip**: a WAV file, PCM 16-bit little-endian, one channel, 48 000 Hz, at most
480 000 samples (about 960 KB, inside the 2 MiB cap) **(Claude's ruling — Jonas may overrule; Ogg Opus would be about
60 KB but needs an encoder nobody has checked yet, and `format` leaves room for it)**. Then: random `key` and `nonce`;
encrypt, and derive `asset_id` from the community and the sealed blob's `blob_id` (§ 3); `PUT` the reference; confirm; send op 0. The dialog's "Adding…" covers all four steps; any
failure keeps the dialog open with its reason (`E_ASSET_LIMIT`: "This server already has 48 sounds."; `E_TOO_LARGE`:
"This sound is too large to add."; `403`: "You can no longer add sounds here.").

**Caching.** The core keeps the catalog per community; the desktop keeps the decrypted, validated samples on disk
under the app's data directory, keyed by `asset_id` and encrypted at rest as the core's store is, plus a decoded copy
in memory for the communities in a live call. A receiver validates the clip before first use: the GCM tag, the WAV
header's fixed shape (RIFF, `fmt ` PCM 1, 1 channel, 48 000 Hz, 16 bits) and at most 480 000 samples. A blob that
fails is marked bad, never retried for the same `asset_id`, and its tile is shown unavailable.

**Pressing a tile.** The client sends a class-3 play. On `200` it starts its own sound locally and drives its own
speaking ring; on `429` or `403` it plays nothing and says why under the grid for 3 s ("Wait a moment before playing
another sound." or "You can't play sounds right now."). Pressing the playing tile sends a class-4 stop and stops
locally at once. Pressing another tile while one plays sends a new play, which replaces the first everywhere.

**Receiving a play.** The core surfaces a play only if all hold, and drops it silently otherwise:

1. It arrived **live** (`message.ct` while this device is in the call). A play read from a backfill page is folded
   as seen and never played.
2. Its `recv_ts` is no more than 5 s behind the instance clock as the client estimates it from its own uploads'
   `recv_ts`.
3. The sender's user is not on the community's server mute or deafen list the client holds (op 54 and
   `GET …/voice-moderation`).
4. The sender's last accepted play on this client is at least 2.5 s older, by local receive time (3 s minus jitter
   slack).
5. The `asset_id` is in the catalog with a validated cached clip. A play of a sound not cached yet is skipped: a
   sound arriving late is worse than one missed. Nothing a play does starts, reorders or retries a fetch; the
   background prefetcher (at most 4 at a time, its own backoff) is the only thing that downloads blobs, so the
   instance cannot match a class-3 upload to the GETs of one blob right after it and learn which sound was played.

The app then plays it unless: this client is deafened; the soundboard slider is at 0 (the clip is not even decoded);
or the sender is muted locally on this client **(Claude's ruling — Jonas may overrule)**.

**Mixing.** Each playing sound is pushed into the call's own `PlayoutSink` (`clients/desktop/dilla-media/src/playout.rs`)
as source `sound:<user_id>`, in one gain group `soundboard` whose gain is the picker's slider (0 to 100 % mapped to
0.0 to 1.0). Per-person volume does **not** apply to sounds: only the soundboard slider scales them **(Claude's ruling
— Jonas may overrule)**. Using the call's sink means the echo canceller sees the clip as render reference, so nobody's
microphone sends it back. One sound per person: a new play from the same user replaces the queued samples of
`sound:<user_id>`; a stop naming the current `play_id` clears them. Sounds take free source slots and never evict a
voice; with no free slot the play is skipped.

**Moderation mid-sound.** When op 54 brings a new server mute or deafen for a user whose sound is playing, every client
stops it at once. When this client deafens, the sink's deafen already silences it.

**Preview** (picker and add dialog) plays only to you, through the same sink as source `sound:preview`, under the
soundboard gain group.

**The speaking ring** on the sender's avatar is driven locally from the accepted play for the clip's length, not from
an audio level.

**Favourites** **(Claude's ruling — Jonas may overrule)** are stored per account in the existing account-record
settings section: backup kind 4 (`06-backup-archive.md` § Account record; `core/dilla-core/src/client/account_record.rs`).
That section is sealed under `K_backup` with `aad = "dilla account v1" || kind`, signed by the writing device's DSK,
padded to a size bucket and merged last-writer-wins per key. The instance never sees a favourite in plaintext. One
key per starred sound: `soundboard.fav.<community id hex>.<asset_id hex>` (80 bytes, inside the 128-byte key cap),
value `"1"`, and a `null` tombstone when unstarred. One key per sound, rather than one list value, is needed because
48 ids would pass the 1024-byte value cap, and per-key merging lets two devices star different sounds at once. `06`
§ Section bodies gains the `soundboard.fav.` prefix in its list of synced keys, in the tier of keys "naming a
channel or community the device knows". A device that does not keep `K_backup` keeps favourites in its local
settings only, as the other synced keys work there. A removed sound's favourite key is tombstoned by the next
device that drops the entry.

### 7. Permissions and migration

Two new bits in `09` § Permissions:

| bit | name | scope | default |
|---|---|---|---|
| 27 | `manage_sounds` ("Manage sounds"): add and remove the server's sounds, any uploader's | community bit: channel overwrites cannot grant or remove it | on for `@everyone` |
| 28 | `use_soundboard` ("Use soundboard"): play sounds in a voice channel's call | channel-scoped, like `connect`, `speak` and `control_music`: an overwrite can grant or deny it per voice channel | on for `@everyone` |

"Use soundboard" follows the existing channel-overwrite model because the voice bits it sits beside (`connect`,
`speak`, `video`, `screen_share`) are channel-scoped: they are not in `communityBits` (`internal/api/perm.go:69-75`)
**(Claude's ruling — Jonas may overrule)**.

Places to change (recon §2):

- `internal/api/perm.go`: `PermManageSounds = 1 << 27`, `PermUseSoundboard = 1 << 28`, both in `PermAll`;
  `PermManageSounds` in `communityBits`; both in `botNeverBits`.
- `internal/permbits/permbits.go` (`All = 1<<29 - 1`) and `internal/bot/intake/authz.go` (fix its stale `PermAll`
  to all 29 bits while there).
- `internal/api/communities.go`: add both to `everyoneRoleAllow`.
- **Migration 00063** (Postgres and SQLite twins): `UPDATE roles SET allow = allow | 402653184 WHERE position = 0`
  (bits 27 and 28), idempotent, so every existing server's `@everyone` gets both. Down leaves the bits; an older
  binary masks them away.
- `protocol/vectors/permissions.json` and the regenerated vectors.
- Desktop: `clients/desktop/dilla-client/src/features/roles.rs` (`PERM_ALL = 0x1fff_ffff`, two `PermKey`s, the grid,
  strings "Manage sounds" and "Use soundboard" with one-line descriptions) and `features/server_admin.rs` (its copy of
  the bits, and the overwrite validator allowing bit 28 and refusing 27).
- The picker reads both: "Add sound" shows with `manage_sounds`; the tiles play with `use_soundboard` in the call's
  channel, otherwise they are shown disabled with the tooltip "You can't play sounds in this channel."

### 8. Wire 8

The assets group forces the bump: an older core would be handed Welcomes for a kind it does not know, and with one
wire only, a bump is the clean way to keep old devices out (recon §5). The forced update of every client is accepted.

- `hello`'s `wire_versions` becomes `[8]`; an `identify` offering nothing at or above 8 gets `E_UPGRADE_REQUIRED` and
  close 4006 (`internal/auth/session.go`). `GET /v1/instance` says the same.
- What wire 8 adds (and freezes): group kind 4 and its binding; asset kinds and community references with their routes; upload
  classes 3, 4 and 5; the asset envelope (the snapshot's `[epoch, part, parts, records]` included) and play payload;
  `E_ASSET_LIMIT`; the assets-group route; the `soundboard.fav.` synced settings prefix in `06`. Bits 27 and 28
  are additive and would not need a bump on their own.
- `07` gets one row: "Wire 8: server assets group (kind 4), community asset references, call-group play messages
  (classes 3–5). Forced: old cores cannot join kind-4 groups."
- The managed Bot ships in the same release and speaks wire 8, though it is never in an assets group and sends no
  class 3 to 5.
- Vectors: a kind-4 binding, an asset record with its signature, each asset envelope op, a play and a stop payload.

### Reuse constraints (for server icons, avatars and custom emoji later)

These keep the later kinds wire-compatible; none of them is built now.

- Asset kinds are a shared number space for references and records; `kind` is in the reference path's query, the
  reference row and the record, and unknown kinds are refused today, not ignored.
- Caps (size, count) and the add/remove permission are per kind, in one table on the instance, so a kind adds a row,
  not a route.
- `meta` is kind-specific; the record's other nine elements never change meaning.
- Snapshots carry `part` and `parts` already, for catalogs larger than 48.
- Reading a community reference needs community membership only, so an icon or emoji can be read by every member,
  which channel references cannot offer.
- An avatar is a user's, not a community's: a later spec decides whether it rides every community the user shares or
  a per-user reference. Nothing here may assume a record is community-authored beyond `sig`'s `community_id`.

## Failure modes and edge cases

| case | what happens |
|---|---|
| A joiner with no other member device online | No catalog yet; the picker says sounds are on their way (§ 4). The joiner's op 3 waits in the log; the first complete member device to come online answers it. Plays of uncached sounds are skipped meanwhile. |
| The committer of the joiner's Add is incomplete or send-blocked | It sends no snapshot; the joiner's 30 s timeout sends op 3, answered by another device after its backoff. |
| The uploader's device is revoked, unlisted or quarantined later | The sound stays: its record is judged by the key valid at the reference's `created_ts` (§ 3 rule 2). A "Manage sounds" holder can remove it. |
| Two records name one `blob_id` (a misbehaving uploader) | The first accepted wins; the second is refused (§ 3 rule 4). |
| A timed-out member tries to add, remove or play | The reference routes, class 5 and class 3 answer `403 E_FORBIDDEN`. A stop is still allowed. |
| An instance restore, or the assets group missing | Healed by invariant 11; otherwise re-created by any member device, and members re-announce their cached, originally signed records (§ 1). |
| A text channel switched to readable | No effect on the assets group (§ 1, mode changes). |
| A remove races a play | The DS cannot see which sound a play names, so it relays it. A receiver that has already dropped the entry skips the play (rule 5). One that has not yet plays it once, from its cache. Both converge on the next reconciliation. A sound playing when its entry is dropped plays out; the cached file is deleted after. |
| A play of a sound one receiver does not have yet (just added) | Skipped on that receiver; its background prefetcher fetches the new entry on its own, and a press after that plays. |
| The 48 cap is reached | `PUT` is `409 E_ASSET_LIMIT`; the dialog says so. The cap counts pending references, so an abandoned upload holds a place until `blobs.pending_ttl`; the uploader's client deletes a reference it did not confirm. |
| Two adds race for the 48th place | The community lock admits one; the other gets `409 E_ASSET_LIMIT`. |
| A reference with no add (uploader crashed after confirming) | Receivers ignore it (no record). The uploader's client retries op 0 on restart from its outbox; after 24 h unsent it deletes the reference. Reconciliation's snapshot request finds nothing to send, harmlessly. |
| A corrupt or wrong blob (bad tag, bad WAV shape, too long) | Marked bad on that receiver, tile shown unavailable, never played, never retried for that `asset_id`. A `manage_sounds` holder can remove it. |
| A forged add, snapshot or remove from a malicious member | Adds and snapshot records need the uploader device's signature and a matching reference; removes are only hints checked against the reference list. A member can withhold a snapshot, not falsify one. |
| A member removed mid-call (kick, ban, revoke) | The instance removes their leaves from the call and assets groups. A play already relayed may still play once; nothing after the removal commit is accepted. They keep the sounds they had cached; new sounds use keys they never receive. Their own sounds stay in the server. |
| A member server muted mid-sound | Its sound stops on every client (§ 6); further plays are refused by the DS and dropped by receivers. |
| A modified sender that skips the cooldown or mute | The DS refuses the upload; a receiver drops it anyway (rules 3 and 4). |
| Clock skew | `sent_ms` drives no rule; freshness uses the instance's `recv_ts` against an offset each client learns. |
| A play delivered late (reconnect, backfill) | Never played (rule 1). |
| The assets group creation race | One `POST /v1/groups` wins; the other gets `E_GROUP_EXISTS` and joins it. |
| A long-offline member whose assets-group log was pruned | `E_PRUNED` marks the catalog incomplete; it sends op 3 and gets a fresh snapshot. |
| A self-deafened sender | The soundboard button is disabled (interface spec). A server-deafened member is refused by the DS. |
| DM and group-DM calls | No soundboard button; class 3 and 4 are refused there. |

## Testing strategy

- **Protocol vectors** for everything listed in § Wire 8, checked by Go and Rust.
- **dillad (Go):**
  - the assets-group route, creation race (`E_GROUP_EXISTS`), Adds in batches of 256, and Removes on leave, kick, ban
    and device revoke, through the existing sweep;
  - eligibility: a Bot device is never added, and an external commit from a Bot is refused;
  - community reference routes: permission per route, `manage_sounds` deleting another user's reference, the 2 MiB
    cap on `Content-Length` and on bytes, the 48 cap under concurrency, pending expiry, GC after `gc_grace`, retention
    leaving references alone, and `404` for non-members;
  - upload classes: each class in each group kind; class 3 refused without `use_soundboard` (with an overwrite deny
    in one channel and allow in another), when muted, deafened or timed out, from a Bot, in a DM call, and within 3 s
    (`retry_after_ms` correct); class 4 free of the cooldown but limited; class 5 limited;
  - timeouts: reference `PUT`, confirm, `DELETE` and class 5 refused while timed out;
  - kind 4 exempt from the archival retention sweep, delivery retention unchanged; re-creation through the
    assets-group route after a closed group;
  - migration 00063 on both stores: every position-0 role gains both bits, idempotent on a second run;
  - a log check: no route of this work logs ids or names (assert on captured logs in the tests).
- **Core (Rust):** kind-4 binding acceptance; asset envelope parsing and every receiver rule (bad signature, no
  reference, add from a non-uploader device, forged remove, snapshot merge, duplicate snapshots, a second record for
  one `blob_id`, `E_PRUNED` leading to op 3); add-time key validity against list history (a device revoked after the
  reference's `created_ts` still verifies, one revoked before does not, an unlisted device found in an older version
  verifies); the kind-4 send gate (a failed or changed leaf blocks, a pending one does not); the complete-catalog
  rule, only the committer answering an Add, no snapshot at creation, the external-join request, the 30 s timeout
  and the 0 to 5 s backoff; restore re-announcement; favourites as `soundboard.fav.` keys in the settings section; play payloads decrypted in call groups while any other
  call-group payload is still skipped; class mismatch dropped; backfilled plays never surfaced; the receiver cooldown
  and mute rules.
- **Testkit chaos scenarios** (`02` § Testkit scenario DSL): a joiner while every other device is offline, then one
  comes online and answers; a remove racing a play; a kick during a call with a play in flight.
- **Desktop:** canonical clip writing from MP3, OGG Vorbis, OGG Opus, WAV and FLAC fixtures, trimmed to 10 s and within
  2 MiB; clip validation rejecting each bad shape; mixing into `PlayoutSink` under the soundboard gain group, replace
  and stop semantics, slider at 0 not decoding, local mute and deafen silencing; the picker's "on their way" state;
  the dialog's error strings.
- **Two-client e2e** against a local dillad: A adds a sound, B (online) sees it in the picker and hears A's press
  (assert on B's sink receiving `sound:<A>` samples); B joins later and gets the snapshot; a moderator removes it and
  both caches are gone.

## Left to the builder

- The exact Go and Rust module layout, table and index names, and the core API the desktop calls.
- How the instance-clock offset for rule 2 is estimated, within "5 s behind the instance clock".
- The levelling target and resampler for the canonical clip ("voice loudness", interface spec).
- The remove UI (the tile menu is not drawn); the protocol is § 3. Ask Jonas before inventing a design.
- Where the desktop's cache lives and how it is encrypted at rest, following the core's store.
- Whether `GET …/assets-group` also folds into the community snapshot under wire 8.
- Whether `PlayoutSink`'s 16 source slots need raising for busy calls.
- Updating `2026-12-12-soundboard-design.md`'s "5 seconds" text, its "Not designed yet" section (now answered here),
  and the user docs and screenshots as every plan's closing task requires.
