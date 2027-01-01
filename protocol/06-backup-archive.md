# 06 — Backup archive

The instance stores two kinds of client-encrypted backup per user. It cannot read either.

## Keys

`K_header` and `K_backup` are derived from the recovery key as in `03-identity.md`. AEAD is
AES-256-GCM with a random 96-bit nonce per object; the nonce is stored with the ciphertext.

## Header

Two objects per user, kept separate because `UMK_priv` must never be written back to a device after
signup or recovery while the device list and pin table change often.

**Root object.** Written once, at signup, by the device performing it, and never again: the
instance stores it insert-only (`09-http-api.md` § Backups), so neither a later device nor a
recovery replaces it, and the recovery key is not rotated. A recovering device reads it:

```
plaintext = CBOR [ v = 1, umk_priv (bstr 32), ssk_priv (bstr 32) ]
stored = CBOR [ v = 1, nonce (bstr 12), ciphertext (bstr) ]
          ; ciphertext = AES-256-GCM(K_header, nonce, plaintext, aad = "dilla root v1")
```

**State object.** Written by the device performing signup and rewritten by each device that changes
the device list with the recovery key: an enrolment by recovery-key sign-in or a revocation
(`03-identity.md`, "Recovery"). Here a `native` device means one that keeps `K_backup`
(`03-identity.md`, "Custody by tier"): every device after its own signup, a recovery-key sign-in,
or a one-time recovery-key entry that turns on sync; a desktop app device counts as `native` once
it keeps the key, although its credential is browser-tier. Keeping `K_backup` lets a device open
the state object, but rewriting it also needs the next device list signed, so a device that only
turned on sync reads it and does not write it. The writing device writes the device list it published and the
`pins` of the stored object, carried through unchanged:

```
plaintext = CBOR [
  v,            ; uint, = 1
  device_list,  ; bstr: the newest signed device list (03-identity.md), as its CBOR bytes
  pins          ; array of [user_id (bstr 16), umk_pub (bstr 32), first_seen (uint), verified (uint 0|1)]
]
stored = CBOR [ v = 1, nonce (bstr 12), ciphertext (bstr) ]
          ; ciphertext = AES-256-GCM(K_backup, nonce, plaintext, aad = "dilla state v1")
```

The device performing signup writes the first state object, holding device list version 1 and
`pins = []`; under `03-identity.md` "Browser-rooted signup" that device is a `browser`.
The device performing signup keeps both stored objects in its encrypted store until it has
uploaded them (`PUT /v1/backups/0/0` and `PUT /v1/backups/1/0`, `09-http-api.md` § Backups); a
device that signed up before the instance served those routes uploads them unchanged at its first
session once they exist.

**At the instance.** One root object per user, stored insert-only: a second, different root object
is refused and the first stays; the same bytes again are accepted and change nothing. One state
object per user, replaced by each upload; the bytes it replaced are deleted at once (`09` §
Backups), never kept for `blobs.gc_grace`. A device recovering by key that cannot open the stored
state object (missing, corrupt, replaced, or sealed under another key) treats it as holding no pins and writes a sound
object in its place only while the served device list is version 1, when no device has written
another state object yet. Past version 1 it refuses (`E_CORE_INPUT`, "the backup state is missing"
or "could not be read"): the object's list is the rollback floor, and accepting its absence would let
an instance serve an older signed list and have a revoked device listed again. The repair is the
devices': at each session a `browser` reads the stored state object and, when its own sealed state
object carries the newest list it accepted (it published that list) and the stored bytes differ,
uploads its own, since the stored one is then behind that list or junk (a device that holds no
`K_backup` cannot open it; a desktop device keeps the key and can, `03` "Custody by tier"); a device revoking another with the recovery key re-seals and uploads
the object too. Both are read by the user's own `enrolled` and `pending` sessions, so a device
entering the recovery key fetches them before it holds a credential. Beside the two header objects
the instance stores, as backup kinds (`09` § Backups), the archive's chunks (kind 2, one per writing
device and `chunk_seq`, written once), its manifest (kind 3, one per user) and the account sections
(kinds 4 to 7: settings, read markers, blocks and verifications, one each per user). The manifest
and the sections carry a version and are written by compare-and-swap, so two devices writing from
the same version cannot both land; the loser fetches, merges and writes again, and the user's
other connected devices are told of each committed write (op 13 `account_changed`, `02` § Control).
Each of them is stored as `[1, nonce, ciphertext]`, the shape of the header objects. The instance
cannot open any of these objects.

**An interrupted publication.** A device that changes the device list writes the state object
naming the new list before or after it publishes that list; when the list `PUT` is lost (a failed
sign-out, a browser forgotten before its next session), the instance holds list `v` and a state
object whose list is `v + 1`. A device recovering by key that finds the state object's list to be
exactly the served list's successor, chaining from it (`prev_hash`) and verifying under the recovered
`SSK`, treats it as the newest list: it publishes that list first and signs its own change as
`v + 2` on it. A state object whose list is further on, or does not chain, or does not verify, is
refused as an older served list (the rollback floor). A browser that is told to forget itself
publishes an unpublished list it signed before it erases its store, and a browser whose sign-out
failed drops its unpublished self-revoking list together with the state object it sealed for it:
it keeps the state object it held before, never uploads the dropped one, and when the dropped one
already reached the instance it puts back the object the instance held before, so its own next
revocation does not find its sign-out as an interrupted publication. A candidate overtaken by a
list another device published is dropped with its state object in the same way.

A stolen enrolled session can upload a well-formed junk root before the owner's first upload.
The owner's first upload then gets `409`; the client fetches and compares the stored root and
raises `E_ROOT_MISMATCH` with an alert. The server does not prevent this first-writer attack.
An operator can repair that account by deleting its kind-0 backup row after verifying ownership;
there is no wire-1 DELETE route for the owner to do so.

## Account record

The account record is the personal state that follows the user between devices. Each section is
one backup kind, written by compare-and-swap (`09` § Backups): settings (4), read markers (5),
blocks (6) and verifications (7). Only devices that keep `K_backup` read or write them. Per-device
settings never leave the device.

```
plaintext = CBOR [
  v,              ; uint, = 1
  kind,           ; uint: the section, 4..7, the backup kind it is stored under
  version,        ; uint: the compare-and-swap version it is written at
  writer_device,  ; bstr 16: the writing device
  hlc_wall_ms,    ; uint: the writer's hybrid logical clock, wall time in ms
  hlc_counter,    ; uint: and its counter
  body,           ; bstr: the section's content
  pad,            ; bstr: zeros
  sig             ; bstr 64
]
sig = Ed25519(DSK_priv of writer_device,
              "dilla account v1" || CBOR [v, kind, version, writer_device, hlc_wall_ms, hlc_counter, body])
stored = CBOR [ v = 1, nonce (bstr 12), ciphertext (bstr) ]
          ; ciphertext = AES-256-GCM(K_backup, nonce, plaintext, aad = "dilla account v1" || kind (1 byte))
```

**Padding.** `pad` fills the plaintext to exactly the smallest bucket of 4, 16, 64 or 256 KiB that it
can fill, so the instance learns only the bucket. The pad's own CBOR head grows with its length, so a
few totals cannot be met exactly; such a plaintext takes the next bucket. A body that fits no bucket
is refused (`E_CORE_INPUT`). A reader refuses a plaintext of any other length, or a pad that is not
zeros.

**Signing.** The writing device signs with its own device key (DSK); no device holds `SSK_priv` for
this. A reader verifies `sig` under the `dsk_pub` that the newest own device list it accepted
(`03-identity.md` § Device list) gives `writer_device`, and only when that entry is not revoked. A
device the user removed may still hold `K_backup` (a known gap until the account key rotates), but
its sections are refused once the reader has accepted the list that revokes it. A section that
opens and verifies under the `dsk_pub` of an entry the list marks revoked is refused with its own
code, `E_CORE_WRITER_REVOKED` (nothing changed); every other refusal of the writer or signature,
including an unlisted writer, stays `E_CORE_INPUT`. No listed device will ever open that copy, so a
device whose accepted own device list revokes the writer writes its own section over it at the
served version + 1, under the usual compare-and-swap, instead of waiting for a copy that never
comes.

**Opening.** The reader refuses, with nothing changed, an object that does not open under `K_backup`
and the kind it was served under, whose inner `kind` differs, whose inner `version` is not the
version the instance served, whose writer is not listed and unrevoked, or whose signature does not
verify.

**The floor.** Each device keeps, per kind, the newest `(version, hlc_wall_ms, hlc_counter)` it
opened, compared in that order. A section exactly at it (the copy the device last took or wrote,
served again) is ignored; one below it is refused, `E_CORE_ROLLBACK`, and never merged, so an
instance that serves an older copy cannot roll a section back. Opening a newer section raises the
floor in the same transaction.

**The clock.** Each device keeps one hybrid logical clock `(wall_ms, counter)`. Writing a section
ticks it: a wall time above the clock's takes that time with counter 0; otherwise the clock keeps
its wall time and raises its counter, so it never goes backwards when the system clock does. Opening
a section whose stamp is ahead of the clock moves the clock up to it, so this device's next write
orders after it. Merging section contents (last writer wins per key, maximum for read markers)
uses these stamps.

**Clock bounds.** A reader opening a section at its own time `now` refuses it (`E_CORE_INPUT`,
nothing changed) when its stamp is outside these bounds, however validly signed:

- `hlc_wall_ms` at most `now` + 24 hours (the skew rule), and never above 2^53;
- `hlc_counter` at most 2^32 − 1.

A writer keeps to the same caps: it does not write a wall time above 2^53, and when its counter
reaches 2^32 − 1 at one wall time it writes nothing (`E_CORE_STATE`) until its real time passes that
wall and the counter starts again at 0. So a writer never produces a stamp its readers refuse.

The bound on the wall is relative because any fixed pair of caps can be planted: a device that
merged a stamp at both caps could never write a later stamp. Since the floor does not move on a
refusal, a section from a device whose clock runs fast opens on a later fetch, once the reader's
time is within 24 hours of it.

Residual: one listed device, even one revoked later, can plant a stamp 24 hours ahead with the
largest counter. Each device that opens it can then write no section until its real time passes the
planted wall, for at most 24 hours. The same bounds apply to every stamp inside a section's body.

**Section bodies.** Each body is CBOR, its entries in key order:

```
settings (4) = [[key (tstr), hlc_wall_ms, hlc_counter, value (tstr) / null]…]
read (5)     = [ [[group_id (bstr 16), last_read_seq, last_read_at]…],
                 [[group_id (bstr 16), root (bstr 16), last_read_seq, last_read_at]…] ]
blocks (6)   = [[user_id (bstr 16), hlc_wall_ms, hlc_counter, since / null]…]
verified (7) = [[user_id (bstr 16), umk_pub (bstr 32), verified (0 / 1), hlc_wall_ms, hlc_counter]…]
```

Each entry's stamp is the clock tick of the device that made the change, at that device's real time.
A `null` value is a tombstone (a cleared setting, a lifted block). A device writes only the synced
settings: `density`, `reduceMotion`, `notify.default`, `notify.sounds`, `notify.sound.voice`,
`notify.sound.ring`, `keys.mute`, `keys.deafen`, `voice.pttChord`, and keys under
`notify.mute.channel.`, `notify.mute.community.`, `notify.channel.`, `notify.community.` and
`notify.everyone.community.` (each followed by the lowercase hex of a channel's or community's
id), and, from wire 8, keys under `soundboard.fav.`: one per starred sound,
`soundboard.fav.<community id hex>.<asset_id hex>` (80 bytes), value `"1"`, and a `null`
tombstone when unstarred or when the device drops the sound's catalog entry; and, from wire 9,
the key `avatar.record`: the owner's current profile-picture record (`04` § Asset envelope, kind
2), its deterministic CBOR in unpadded base64url (one record is about 300 bytes encoded), and a
`null` tombstone when the picture is cleared. A new device restores it, reads the owner's
reference list (`GET /v1/users/{user_id}/avatar`) and shows the picture only when the record
names the list's current reference; on start, a device whose newest reference it made itself and
never sent a record for resends the record; and, from wire 10, the keys `emoji.tone` (the
default skin tone: `"1"` to `"5"`, light to dark; the tombstone means none) and `emoji.recent`
(the recently picked emoji: a CBOR list, newest first, distinct and at most 32 entries, of `tstr`
Unicode emoji of at most 32 bytes and `bstr` 16 custom emoji `asset_id`s, stored as the unpadded
base64url of that CBOR, the encoded value at most 1024 bytes, trimmed from the oldest end; a custom
entry of a server the device cannot see is kept but not shown). A device ignores a stored value of
either key that does not decode as this, as if it were unset. Per-device
settings (other `voice.*`, `layout.*`, `keys.global*`, `notify.desktop`, `drafts.*`) are never
written, stored or relayed. A key is at most 128 bytes and a value at most 1024.

**Bodies and stores are bounded.** Every body holds at most 192 KiB of entries, so it always fits
the largest bucket. Entries are ranked by tier, then within a tier by stamp (read markers: by
read time) descending, then key ascending, with live entries and tombstones in one ranking, so a
newer unblock or unmute outranks an older block or mute. The body holds the leading entries while
their encoded sizes fit, emitted in key order, and is deterministic for the same state. The
tiers, first kept first:

- read markers: groups and threads of groups the device holds; then the others;
- settings: the exact synced keys; mute and notification-mode keys and `soundboard.fav.` keys
  naming a channel or community the device knows (a group of that channel or community); everything
  else, including those of channels or communities it does not know;
- blocks: the device's own explicit blocks and unblocks; users it has pinned; then the others;
- verifications: contacts the device has pinned (a pending change included); then the others.

The store is held to the same budget: after each merge, every stored entry outside it is dropped,
live ones included, so a listed device that floods a section cannot grow another device's store
or make its body unsealable. Dropping an entry does not undo its local effect (a block or a mute
stays applied on the device). A marker or entry left out deletes nothing elsewhere: read markers
only rise, and the entry's writer still holds it.

**The pruned watermark.** For settings, blocks and verifications each device keeps the newest
stamp it ever dropped; a device that never dropped one has no watermark. A merge takes no entry for a key the device holds no entry for when its
stamp is at or below that watermark: it may be an entry the device dropped (an unblock, an
unmute, an unverify), and an older relay must never bring the earlier state back, nor a stale
verification upgrade trust. After a flood the watermark can be high, up to the reader's time plus
the 24-hour skew. Entries written since stay above it on this device, since merging raises the
local clock to the newest stored stamp and local changes tick above it, and on other devices once
they have merged the flood; older entries for keys the device never held are not taken until they
are written again.

**Effects wait until the device knows their subject.** A synced entry is always kept and relayed,
but takes effect on the device only once it knows what the entry names, so a flood cannot grow
the device's own lists:

- A block gates at once: the effective block list is the device's own block table together with
  every live block entry it stores (which the budget bounds). Only for a pinned user is it also
  written to the device's own table; for anyone else that waits, and happens in the same
  transaction that pins them. An unblock only shrinks the list and always applies. The device's
  own blocks and unblocks rank first in its body and are never displaced by a flood (a
  local-only mark on the stored entry, never sent; a newer entry from elsewhere clears it).
- A verification takes effect as described under Merging, and one for a contact not yet pinned
  when they are pinned.
- A mute or notification mode is handed to the client only for a channel or community the device
  knows (a group of it that it has not left); any other waits at the lowest tier. When such a
  group appears or returns, its stored live mutes and modes are queued by key, and the client takes them with
  `account_sync_take_applied` after group changes, as it applies what a merge returns; each is
  handed out with the value its entry holds at that moment (`null` once unmuted), so a newer
  change made since is never reverted.
- A read marker becomes a local marker only for a group the device holds; when the group
  appears, the stored markers for it and its threads become its local markers (the higher one
  wins). A read time from sync is taken as at most the reader's own time.

**Applying.** A fetched section is opened and merged in one transaction with the floor raise: a
body that is malformed, repeats a key, or holds any entry stamp outside the clock bounds is refused
whole (`E_CORE_INPUT`), and the floor does not move, so the same version can apply on a later
fetch. When a device's own upload of a section succeeds, its floor for that kind rises to the
uploaded section's stamp, so a stale copy the instance serves later is not applied; confirming an
upload again for a version at or below the floor changes nothing.

**After a rollback.** An instance restored from an older database serves copies below the floors
its devices hold, and its next version numbers are below them too: a copy stored there is refused
by every device that took the newer one. A device that meets one (`E_CORE_ROLLBACK`, or its own
upload stored at or below its floor) keeps its changes dirty, shows sync as failed, and writes the
kind until a copy lands above its floor: the versions at or below the floor carry an empty body (a
device that applies one changes nothing), at most 32 a tick, and the first above it carries the
device's whole section. A rollback deeper than 1024 versions is not climbed: the kind stays failed.
Devices' floors can differ, so a copy one device wrote above its own floor can be refused by
another, which then climbs and writes without it. Merging a copy that lacks something the merging
device holds (an entry it has newer, or at all) therefore makes that kind dirty again, so every
device's changes reach the others above all floors; a copy that holds everything the device would
send changes nothing. A device sends again only what the previous copy it merged did not lack: when
a copy written after its answer still lacks the same entries (or some of them), the writer cannot
keep them (over its body's budget, or below its pruned watermark), and only a newly lacking entry or
a newer stamp is sent again. A device remembers this in memory: after a restart it answers once
more. A device that meets a rollback (a copy below its floor, or its own write stored at or below
it) forgets it, since what it sent may be lost with the rolled-back versions. A device that never
meets the rollback itself (another device climbed over it first) still holds back what it
remembers, until its next upload of that kind or a restart. A write the instance answers with another version than the one sealed is not taken as
uploaded.

**Relaying.** Each upload is the writer's whole section and replaces the instance's copy, so a
device keeps every well-formed entry it merges, last writer wins, whether or not the entry takes
effect on it: a verification for a contact it has not pinned, a setting key its release does not
know. Only the local effect is gated, and the entries travel on in its next upload. Merging moves
the clock up to the newest stamp it stored, so a later local change orders after it.

**Merging.**

- Read markers take the maximum per group and per thread. A marker never moves back through sync,
  and a local move back ("Mark unread") is not synced: a device syncs a marker only above the
  highest marker it has synced for that group or thread, and a synced marker moves the local one
  only when it is above that highest synced marker.
- Settings and blocks: last writer wins per key by `(hlc_wall_ms, hlc_counter)`; at an equal stamp,
  by the value (a tombstone lowest, then the value's bytes), so every device settles on the same
  entry. Equal stamps arise from two devices' ticks in the same millisecond, or from a counter
  saturated at 2^32 − 1 (a local change is never refused for the clock; while the counter is at
  its cap, each change takes the same stamp and the value order settles it). The changed synced
  settings are handed to the client to apply.
- Verifications move only in the safe direction (security-monotone trust). A remote entry is taken
  only when its stamp is strictly newer than the stored one; at an equal stamp the stored entry
  stays, since a value order must never turn a verification on.
  - Un-verifying is always safe: a newer `verified = 0`, for any key, clears the local flag.
  - A newer `verified = 1` takes effect only when its `umk_pub` is the pinned one and no key
    change is pending. One for a contact not yet pinned takes effect when the contact is pinned
    under exactly that key with no change pending.
  - A local key change writes `verified = 0` for the new key with a fresh stamp, and so un-verifies
    on every device. While it is pending, a newer `verified = 1` for any other key never crosses
    it: the device writes its `verified = 0` for the pending key again, stamped above that entry.
    Every `verified = 0`, and a `verified = 1` for the pending key itself (another device's
    decision), is kept and relayed unchanged, with no local effect while the change is pending.
    Since a re-assertion answers only a `verified = 1` and only ever writes a `verified = 0`, two
    devices with different pending keys settle on the newer unverify instead of answering each
    other.
- Entries naming the own account are skipped.

Blocks and verifications a device held before account sync are seeded once at stamp `(0, 0)`, so
any change made since on any device orders after them. The device's synced settings are seeded the
same way, once per store before its sync first starts (a device that kept `K_backup` at signup or
recovery) and again when sync is turned on, and only for keys the device holds no entry for, so it
never overwrites the account's settings; two seeds of one key settle by value, as any equal stamps
do.

## Archive

Decrypted message history, not MLS keys: restoring MLS group state would clone a leaf (sender
ratchet and nonce reuse) and hand current epoch secrets to anyone with the recovery key. No MLS
state and no epoch secret is ever archived. Each device that keeps `K_backup` writes immutable
**chunks** of the messages it has decrypted (backup kind 2), and the user's devices keep one
**manifest** listing every chunk (backup kind 3, compare-and-swap, `09` § Backups). This is
version 2. Version 1 (a manifest signed with `SSK_priv`) was never served and is not read.

```
entry = CBOR [
  group_id,       ; bstr 16
  channel_id,     ; bstr 16: the channel (the group's target)
  epoch,          ; uint
  seq,            ; uint: the delivery seq in the group
  sender_user,    ; bstr 16, or null on a deletion entry whose row never named its user
  sender_device,  ; bstr 16
  recv_ts,        ; uint: when the instance received it
  envelope,       ; bstr: the 04 envelope CBOR, with k_f; null: a deletion entry
  provenance,     ; uint: 0 live, 2 shared (see Provenance)
  shared_by       ; bstr 16: the sharer's user id when provenance = 2; null otherwise
]
chunk plaintext = CBOR [
  v,              ; uint, = 2
  device_id,      ; bstr 16: the writing device
  chunk_seq,      ; uint >= 1, per device, increasing
  entries,        ; array of entry
  pad,            ; bstr: zeros
  sig             ; bstr 64
]
sig = Ed25519(DSK_priv of device_id, "dilla archive v2" || CBOR [v, device_id, chunk_seq, entries, pad])
chunk stored = CBOR [ v = 1, nonce (bstr 12), ciphertext (bstr) ]   ; the header objects' shape
               ; ciphertext = AES-256-GCM(K_backup, nonce, plaintext,
               ;                          aad = "dilla archive v2" || device_id || chunk_seq (8 bytes, big-endian))

manifest plaintext = CBOR [
  v,              ; uint, = 2
  user_id,        ; bstr 16
  version,        ; uint: the compare-and-swap version it is stored at
  chunks,         ; array of [device_id (bstr 16), chunk_seq (uint), blob_id (bstr 32 = SHA-256 of the stored chunk)],
                  ; ascending by (device_id, chunk_seq), no repeats
  writer_device,  ; bstr 16
  sig             ; bstr 64
]
sig = Ed25519(DSK_priv of writer_device, "dilla manifest v2" || CBOR [v, user_id, version, chunks, writer_device])
manifest stored = CBOR [ v = 1, nonce (bstr 12), ciphertext (bstr) ]
                  ; ciphertext = AES-256-GCM(K_backup, nonce, plaintext, aad = "dilla manifest v2")
```

`device_id` and `chunk_seq` are the chunk's key on the instance (`09` § Backups) and are bound by
its aad. The chunk layout has no `msg_id_range` field: each entry's `envelope` carries its own
`msg_id`.

**Signing.** Chunks and manifests are signed by the writing device's own key (DSK); no device holds
`SSK_priv` for this (`03-identity.md` § Custody by tier). The pad is inside the signed part.

**Chunks.** A device takes, in `(group_id, seq)` order, the rows it holds with an envelope that no
uploaded chunk of its own carries yet, whose provenance is live or shared, up to its plaintext budget
(at most 4 MiB). An edit is taken only while the device shows its message. Until then it waits, and
does not count as a new entry. A row restored from the archive is never archived again. Each chunk
takes a fresh `chunk_seq`, even when an earlier chunk's upload went unconfirmed, because the instance keeps the
first bytes stored under one; its rows count as archived once a manifest listing that chunk is
accepted. The device keeps the last chunk's rows in its store, so that confirmation survives a
restart; a chunk built again before it (after a crash) may repeat rows, which a restore merges.
A row with no `sender_user` (stored by a legacy release) is never archived as content.

**Deletion entries.** Chunks are immutable, and a new device's catch-up starts at its join point,
so a deletion that reached the instance after a row was archived would otherwise never reach a
restore. A row deleted or removed on the writing device (status deleted, any provenance) is
therefore taken as a deletion entry: its envelope is null, its sender fields are as the row
stores them (`sender_user` may be null), and its provenance is the original one (a restored row's
goes as 0, since it was live in the archive; a shared row's stays 2 with its `shared_by`). A row
whose content was archived becomes un-archived again when this device deletes or removes it, so
its deletion goes into a later chunk; a deleted row that was never archived goes as a deletion
entry the first time. So does the deleted marker that a restore stores for a message whose deletion
came before it (§ Restore, "Merging"): the account's next device may not hear of that deletion in any
other way. A deleted message's author edits are deleted with it (their bodies are
dropped, `04-envelope-and-franking.md` § Semantics), so their drop travels the same way; a deleted
repeat of a `msg_id` (not its resolved target) leaves the original's edits alone. A row that only an unverified
removal hides (`10-community-bot.md` § Role delegation and human moderation API) is not deleted: it gives no
deletion entry, and its content is not archived while it is hidden. A confirmation
marks a row archived only in the state and provenance its entry carried: a row whose content went
into a chunk and that was deleted before that chunk was confirmed stays un-archived, and its
deletion goes into the next chunk; so does a live row that replaced a shared copy in between. A null envelope is accepted only as a deletion entry, and only a deletion
entry may carry a null `sender_user`. A row whose stored
values are malformed stops archiving (fail closed) until it is repaired, and so does a single row
that fits no bucket exactly.

**Padding.** `pad` fills the chunk plaintext to exactly the smallest bucket of 64 KiB, 256 KiB,
1 MiB or 4 MiB that it can fill, so the instance learns only the bucket. The pad's own CBOR head
grows with its length, so a few totals cannot be met exactly; such a plaintext takes the next
bucket, or leaves its last entry for the next chunk. A reader refuses a plaintext of any other
length, or a pad that is not zeros. The manifest is not padded.

**Provenance.** An entry keeps the trust of its row: 0 for a message this device received live, 2
for history another member shared (with `shared_by`). Restoring an entry never raises it: a
restored row is "your archive" (1), or stays shared (2).

**Opening the manifest.** A reader accepts a manifest only when all of these hold, and refuses it
with nothing changed otherwise: it opens under `K_backup` and the manifest aad; it is version 2 of
this user at the version the instance served; `writer_device` is listed in the newest own device
list the reader accepted (`03-identity.md` § Device list) and `sig` verifies under that entry's
`dsk_pub`; that entry is not revoked; and its version is above the reader's floor. A manifest that
verifies under the `dsk_pub` of a revoked entry is refused with `E_CORE_WRITER_REVOKED`; every other
refusal of the writer or signature stays `E_CORE_INPUT`.

**The floor.** Each device keeps the manifest it holds: the newest one it accepted, or whose upload
it confirmed. Its version is the floor. A manifest at the floor is the same copy and changes nothing;
one below it is a rollback (`E_CORE_ROLLBACK`) and is never used.

**Writing.** A writer appends only its own chunks and keeps every other device's entries exactly as
the manifest it holds lists them; it writes at the served version + 1 under compare-and-swap, and on
`409` fetches, opens and merges again. A device that holds no manifest writes only version 1
(`If-None-Match: *`); any other version names a manifest it never took, so it opens that one
first. A manifest whose sealed object exceeds the kind-3 cap is not written (`E_CORE_LIMIT`). A
write is confirmed by its version and the SHA-256 of the exact object uploaded, because a seal, a
restage and a revocation share one pending copy.

**On `409`.** The client fetches the newer manifest and opens it first. It merges and writes again
when that open succeeds. It reseals the chunk list it holds at the served version + 1 only when
the open is refused because the writer was revoked (`E_CORE_WRITER_REVOKED`) or because the copy
is below its floor (`E_CORE_ROLLBACK`); never for any other refusal. A reseal goes at most one
rollback episode (1024 versions) past the version it holds.

**Climbing back.** After the instance rolls the manifest back below a device's floor, the device
still writes at the served version + 1. A confirmed write at or below the floor moves nothing,
because the devices that took the newer copy refuse it; the device keeps writing until one lands
above its floor, which then rises to it. When the served manifest cannot be taken (its writer was
revoked) or a staged upload meets `409`, the device reseals the chunk list it holds at the served
version + 1.

**Vouching.** A device revoking another with the recovery key rewrites the manifest it holds in the
same pass: the same chunk list, the revoked device's chunks included, at the held version + 1,
signed by its own DSK, for upload under compare-and-swap. The revoked device's chunks up to then
stay vouched for by a current device; a manifest the revoked device writes is refused. With no
manifest held, a revocation writes none. Removing a device never fails because of the archive: a
held record that does not decode is dropped, and one whose rewrite would pass the cap, or whose
version has no successor, is kept and nothing is written. A storage fault reading the record fails
the revocation and changes nothing.

A device uploads a chunk when it has 1 MiB of new entries, or at its daily slot, whichever is
first. The daily slot is a fixed second of the UTC day that the device derives locally from its
device id and never sends. The slot trigger fires at the first slot that comes at least 24 hours
after the first new entry since the device's previous upload, and only on the fixed sync tick.

**A new own device.** A device also uploads a chunk at the first sync tick after it accepts an own
device list (`03-identity.md` § Device list) that adds an unrevoked device other than itself,
whose `added_at` is within the last 48 hours by the instance's clock, and that it has not answered
before. A device listed with an `added_at` earlier than the answering device's own entry is never
answered: no list the answering device accepted added it. It answers each such device once, and only
while it has new entries: with none, nothing is
uploaded and the device counts as answered. That upload, and the ones after it, drain its new
entries one chunk a tick, at most 8 chunks; after that the 1 MiB and daily-slot rules apply again,
from the next new entry. The answered device ids are kept in the device's encrypted local store, so a
restart, a second refresh or a replayed list never fires it again, and a list that only revokes
never fires it. Beside them the device keeps a cutoff that only ever rises: the latest instance
time it answered at, less 48 hours. A device whose `added_at` is at or before the cutoff is never
answered, so the ids it keeps are only those added after it, and an instance that sets its clock
back cannot make a device it answered before look new again. With the 48-hour window, the first start of a release that has this rule does not
fire for devices added long before.

What the instance learns from it, beyond what it knew: the trigger is the user's own signed
device-list `PUT`, which the instance stores and times itself, so an upload a minute later says
nothing about when messages were written. Only the user can cause it: a list needs the `SSK`
signature and the device checks its chain, so the instance can neither forge nor replay one. It
learns one bit per added device and answering device, "this device had at least one un-archived
entry since its last upload", over a window of at most about two days: a little finer than the
slot rule's "an entry 1 to 2 days before". The buckets are those the next slot would have shown,
only sooner. The drain after it tells a little more: each later chunk of the answer, at most 7,
says that new entries came within the last sync tick, so for up to 8 minutes the instance learns
at tick resolution whether the device stored anything new (mostly messages it delivered itself).
The 48-hour window is kept by the instance's own clock (the `added_at` stamps come from it too), so
it bounds nothing against a dishonest instance: one that sets its clock back can have each own
device added since the answering one answered once, at a moment it picks, and never a second time.
This is accepted. An empty padded chunk to hide the bit would cost 64 KiB per device
added for almost nothing, and jitter would hide nothing, since the instance knows the trigger. Someone
holding the recovery key and a session gets the last 1 to 2 days at once instead of within 2 days,
which is no new ability: their device reads the archive and joins channels live anyway.

## Restore

1. With `RK`: derive `K_header` and `K_backup`, download and decrypt the root object under
   `K_header` to recover `UMK_priv` and `SSK_priv`, download and decrypt the state object under
   `K_backup`, enrol this device (`03-identity.md`, "Recovery"), download the manifest and open it
   (§ Archive, "Opening the manifest"), download every chunk, verify
   `blob_id`, decrypt, merge entries by `(group_id, seq)` ("Merging" below; of a message's edits the
   one with the highest `seq` counts, and a deletion wins).
2. With another signed-in device: pair (`03-identity.md`), receive `K_backup` (a device that keeps it),
   then steps from "download the manifest".
3. A chunk that fails to decrypt or whose `blob_id` mismatches is reported to the user as a gap
   with its `device_id` and `chunk_seq`; restore continues with the rest.
4. A device that restored keeps following the manifest for 72 hours after its sign-in: whenever it
   learns that the manifest moved (op 13 `account_changed` of kind 3, `02` § Control, or the
   backup index read after a `ready`), it opens the served copy (§ Archive, "Opening the
   manifest") and imports, newest first, each chunk it lists that the device has not tried. After
   72 hours it follows no more; entries that wait for a group stay as "Merging" says. Other
   devices of the account upload early for a new device (§ Archive, "A new own device"), so the
   chunks it follows arrive within minutes, not at their writers' daily slots.

The device records the restore in a local marker, kept in its encrypted local store (never in a
plaintext file beside it) and never sent; a marker an earlier version kept in a file is moved into
the store at the next start and the file deleted. Version 2 of the marker
carries a version byte, the chunks still pending, the chunks it tried, and the time the following
ends. A marker with no version byte (the earlier layout) is read as a whole restore that has not
finished: the device restores from the whole manifest again, which the merge makes harmless.

**Importing a chunk.** The reader imports chunks named by the manifest it holds: the `blob_id`
gives the chunk's `device_id` and `chunk_seq`, and a `blob_id` that manifest does not list is
refused. Each chunk is imported on its own, with the result
`[imported, skipped, unheld_group, gap, waiting]`, where `gap` is null or `[device_id, chunk_seq]`,
and `waiting` is `[[channel_id, newest recv_ts]…]`, one per channel of the entries counted in
`unheld_group`, with the newest `recv_ts` among them. The result is local only and never sent; a
reader that knows only the first four elements ignores the fifth. A chunk
is a gap, `[0, 0, 0, [device_id, chunk_seq], []]`, and nothing from it is stored, when any of these
fails:

- its stored bytes are at most the largest bucket plus the object's frame, and their SHA-256 is the
  `blob_id`;
- it opens under `K_backup` and its aad;
- its plaintext has the exact layout: a bucket's length, `v = 2`, the listed `device_id` and
  `chunk_seq`, entries strictly ascending by `(group_id, seq)`, each a 10-element entry whose
  provenance and `shared_by` agree (0 with null, 2 with a 16-byte sharer; any other provenance is
  refused), a pad of zeros, a 64-byte `sig` and nothing after it;
- `sig` verifies under the `dsk_pub` the newest own device list the reader accepted lists for the
  writer. A revoked entry keeps its key there, so the chunks a since-revoked device wrote before
  its revocation still verify; the manifest's writer vouches for which of them are listed.
  Verifying under any listed key is safe because only chunks the held manifest lists are imported,
  that manifest was accepted from an unrevoked writer, and a writer keeps every other device's
  entries exactly as it holds them: a revoked device's later chunks can never be listed.

**Merging.** An entry whose group the reader does not hold is counted in `unheld_group`: nothing
is stored, and importing the chunk again after joining the group takes it. An entry is skipped
(`skipped`) when the group's channel is not the entry's, when a moderator's removal took its `(group_id, seq)`
(its tombstone is held: a removed message is never restored; so is a `seq` that `message.deleted` named while no
live row was held; an unverified removal keeps a message, a reaction or
a pin out the same way, but not an edit, a delete, a taken back reaction or an unpin), when its envelope does not decode
strictly, or when a row of equal or higher rank is held at its `(group_id, seq)`. Where a deletion that
this device could check keeps an entry out and no row is held at its seq, a deleted marker is stored there as
provenance 1, not yet archived (§ Archive, "Deletion entries"). It is shown as a deleted message only if the entry is a
message. A device that holds only the deletion entry cannot tell its kind, so it may show a deleted message in the
place of a deleted edit or reaction. Live (0) beats archive (1), which beats shared (2);
an equal or lower rank never replaces a row. A restored entry is stored as provenance 1, or keeps
2 (and its `shared_by`) when it was shared: restoring never raises trust. The only replacement is
of a shown shared row by an archived live entry, and only when the commitment `C` recomputed from
each envelope and its `k_f` is the same and the held row names the entry's `sender_user`,
`sender_device` and `epoch` (else the entry is skipped). A live row delivered later replaces a
restored or shared copy at its seq only when it was decrypted and authenticated (a member's row
validated against its MLS leaf, or this device's own upload), and never at a `seq` whose deletion the
device remembers; a pruned row or a row that failed
brings no content to trust, so the copy stays, with its provenance. A row that this device
uploaded and that carries the commitment `C` of one of its outbox entries settles that entry, also when the row is
deleted, when its `seq` is remembered as deleted and when a copy is held there. So does an entry with that `C` from the
archive or from another member that names this user and this device as the sender. From any other sender it settles
nothing: whoever received the envelope can upload it again as their own. The client never sends a settled message again,
since the server would store it as a new one, and it deletes the files of one that is deleted. Deletion wins at every rank
(as in `04-envelope-and-franking.md` § Semantics, "Delete wins"): a
sender's deletion (delivered in catch-up or reported by the server) and a moderator's removal (its
tombstone, or a live row arriving at a removed seq) blank a restored or shared copy as they blank a
live row. A live row held for its sender's list that a kept copy keeps out records no pending
evidence, so the copy is never released as live. A replaced or blanked copy's fold target is
folded again. A deletion entry blanks a held restored or shared copy at its seq and folds again,
or, at a seq not held, stores a deleted marker as provenance 1: content for that seq from an older
chunk then meets an equal rank and is skipped, so the deletion holds in either import order. A long
post at its seq that waits for its sender's attested account kind is dropped with its text. A
deletion entry never touches a live row, and a row already deleted stays as it is (both `skipped`). Restored rows
are marked archived, so they are never archived again, and folded as they land, in any order (an edit or a delete may arrive before its target).
When every listed chunk was tried and none waits for a group, the device removes the restored and shared edits whose
message, by the same author and with a lower `seq`, it neither shows nor keeps waiting for its sender's list or
attestation.
A fold row (an edit, delete, reaction or pin) counts only when it is at least as trusted as its
target (its provenance number at most the target's): restored or shared history never changes a
live row, and shared history never changes a restored one. With the target not yet held, a delete
blanks only the edits at its own rank or a less trusted one. They are history, not news: they never
count as unread or as a mention and raise no notification.

**Joining for waiting entries.** After each round of imports, a device that restored joins the
channels whose entries wait for a group: the channels the `waiting` of its results name, less
those it holds a group for. It joins no other channel, and only while it follows the manifest
(Restore step 4): after the 72 hours it joins nothing, and the entries wait for the user to open
their channel. DMs and group DMs go first, then community
text channels, each by the newest `recv_ts`, newest first. It only joins an existing group
(`01-groups.md` § Joining) and never registers one: a channel with no active text group is
skipped, and waits until the user opens it. Only channels that carry history are joined; a voice
channel is dropped, and so is a channel whose join is refused because the user is no longer a
member or may not read it: the instance answers a device its access rules do not admit `404
E_NOT_FOUND` (`02` § Errors: it never says that the group exists), and a `403 E_FORBIDDEN` or a
closed group count the same. A dropped channel is not asked again while the app runs. A join that
fails otherwise is asked again after the channels not asked yet, after a wait that doubles from a
minute up to an hour; a channel not known yet, or with no group, is looked at again only when a
group appears, never on a timer.
Each external join is a commit that every member of the channel receives, so the pass is capped:
one join at a time on the channel's lane, a 2-second pause between joins, at most 40 joins a pass
and 200 from each start of the app, and a `429` is obeyed for its `retry_after_ms` up to 60 seconds
(a longer one ends the pass). Importing a chunk again after
its group was joined takes the entries that waited (above); a DM's group is usually there already,
because the instance proposes the new device into the user's DMs after its list `PUT`.

Trust pins and the validated device-list cache are local to each device. A restored archive does
not transfer another device's trust verdict: before displaying restored group messages, this
device revalidates the served signed list history against each current authenticated MLS leaf and
retracts rows from any leaf that fails or remains pending (`03-identity.md`, "Device list").
A restored or shared row carries no MLS leaf, so its sender is judged by the user's own signed
word on the device: the newest list the reader cached for that user under the pinned key (its own
accepted list for the account's own devices). A row whose device that list does not name is
retracted with `E_DEVICE_UNLISTED`, and one it revokes with `E_DEVICE_REVOKED`, both as the row
lands and at every later list ingest under the pinned key, whether or not the device still has a
leaf; for the account's own devices, also when this device revokes one or adopts its own newer
list. With no such list cached, a restored row stays shown until a list decides: it comes from
the account's own archive, signed by one of its own devices and sealed under `K_backup`, and its
sender was checked when the message first arrived.

## History bundle

A sharing member's device sends a channel's recent history to a new member's device as a
**bundle** (`01-groups.md` § Joining, "History after the join"). The bundle reuses the archive's
entry layout (§ Archive) and is sealed like an attachment (`04-envelope-and-franking.md` §
Attachments), never under `K_backup`:

```
bundle plaintext = CBOR [
  v,              ; uint, = 1
  request_id,     ; bstr 16: the history request it answers
  channel_id,     ; bstr 16: the channel (the groups' target)
  entries         ; array of entry (§ Archive), newest first; never a deletion entry
]
part stored = AES-256-GCM(key, nonce, aad = "dilla attachment v1", plaintext = one slice of the
              bundle plaintext), as ciphertext ‖ tag; blob_id = SHA-256(part stored)
```

**Entries.** The sharer takes the rows of the channel's groups that it holds readable (status
ok, with an envelope and a sender user) and received at or after `now − depth` (no bound for a
depth of all), newest first by `recv_ts`, then `seq`. Each is the original envelope with its
`k_f`, `epoch`, `seq`, sender and `recv_ts`, so the joiner can recompute its franking commitment
and compare sender, epoch and time with the instance's fingerprint row. Edits, deletes, reactions
and pins are rows of their own and go as their own entries. An edit goes only when its message goes
in the same bundle. The sharer may hold an edit of a message that was removed before it read it, and
then cannot know that it was. A message with a file that a moderator removed (`10` § Removing files
of a message) goes with its original envelope, so that the joiner can check its commitment. The
envelope still holds the file's name, key and small picture. The joiner's client reads the feed of
file removals and shows none of them; a changed client can. The instance no longer serves the file
through this channel, unless somebody uploads the same bytes there again. A deleted row (its
envelope is gone), a purged one (the sharer's own delete whose blobs it is removing), a row held or
refused, and a history envelope or opt-in (types 7 and 8) never go. A row the sharer received live, or restored
from its own archive, goes as provenance 0; a row it holds as shared history keeps provenance 2
and its original `shared_by`. The joiner cannot verify that claim and ignores it: it labels every
imported row with the sharer that sent the type 7 (`04` § Franking, the joiner's check). A
shared row with no sharer stops the build (fail closed).

**Caps.** A bundle holds at most **10 000 entries** and **64 MiB** of plaintext, frame included.
The sharer stops at the first entry that would pass either cap, so a bundle is one unbroken run of
the newest rows, less the edits left out above. It is never empty: with no row inside the depth,
nothing is built or sent.

**Parts.** The plaintext is cut into consecutive slices of at most `blobs.max_blob_bytes − 16`
bytes, so every stored part is at most `blobs.max_blob_bytes` (`09` § Blobs). Each slice is sealed
under its own fresh random key and nonce. A history envelope carries 1 to 10 parts, so the
plaintext also stops at ten slices; a limit too small for the newest entry in ten parts builds
nothing. The parts are uploaded as history blobs that expire after 30 days, and the type-7
envelope lists them in order as its attachments (`mime = "application/vnd.dilla.history"`, `name`
empty, no `w`, `h` or `thumb`), with `size` each slice's length. Its body's `lo_seq` and `hi_seq`
are the least and greatest `seq` among the entries, and `entries` their count.

## Operator note: the instance backup

Informative. Everything above is the per-user backup, which clients encrypt and the instance
cannot read. `dillad backup` is a different thing: the operator's archive of the whole instance,
written by the server for `dillad restore`, and it carries the objects above only as the
ciphertext the instance already stores.

> Backups hold no end-to-end-encrypted plaintext: they contain ciphertext, server-readable channel content, revealed report envelopes, TLS material and the instance keys.

The archive is one gzip-compressed PAX tar whose member order is part of the format (format
version 1): `dilla-backup/MANIFEST.json` first, then the database snapshot
(`db/dilla.sqlite`, a `VACUUM INTO` copy, or `db/dilla.dump`, the Postgres logical dump),
`config/dilla.toml`, `keys/instance.json` (the instance keys of `03-identity.md` and the ACME
account key), `README.txt`, and the attachment blobs as `blobs/<aa>/<bb>/<blob_id hex>` in byte
order. The manifest records every other member's path, size and SHA-256 in that order, plus the
format, goose schema version, engine and instance `generation`; `dillad backup verify` checks all
of them, and an archive whose schema is newer than the binary is refused. Headers and the gzip
header carry no host state, so two backups of an unchanged instance at the same instant are
byte-identical.

## Operator note: restore

Informative. `dillad restore --from=PATH [--dry-run] [--force] [--remove-old]` replaces the
instance with an archive written by `dillad backup`. Run `--dry-run` first: it verifies the whole
archive and prints the generation before and after, the blob count and the archived rows per
table, and writes nothing.

- **The instance must be stopped.** `restore` takes the data directory's lock exclusively and exits
  75 while `dillad serve` or a `dillad backup` holds it. `serve` holds it shared, beside an
  exclusive lock of its own, so a backup runs against a live instance and a second `serve` does
  not.
- **Nothing is written before the archive verifies.** The manifest and every member's size and
  SHA-256 are checked as the archive streams into `<data_dir>/.restore-<hex>`. An archive whose
  schema is newer than the binary, or written for the other database engine, exits 78; a damaged
  one exits 65. Without `--force`, so does an archive whose manifest names gaps (65) or one written
  by a different instance (78).
- **The data directory's entries are swapped, not overwritten.** The live entries move into
  `<data_dir>/.old-<hex>` and stay there unless `--remove-old` is given; the restored ones move in.
  The directory itself is never renamed and nothing is created beside it, because it may be a
  mount point (a container volume) or the only writable path under `/var/lib` (systemd's
  `StateDirectory=`). Files the archive does not carry (issued certificates, secrets, the
  operator's `dilla.toml`) are carried into the restored entries as hard links; the archive's
  `dilla.toml` is written as `dilla.toml.restored`, and the configuration in use is never replaced.
  While the swap runs, `RESTORE-IN-PROGRESS` in the data directory names both halves; if it is ever
  found afterwards the swap was interrupted, and `serve` and `restore` refuse (65) until the
  operator has moved the entries back. A move that fails during the swap is undone and the marker
  removed; if the undo itself cannot move an entry back, the marker stays with one line per entry
  left out of place, the staging directory is kept, and `restore` exits 74 asking for that manual
  repair.
- **Invariant 11 (`02-delivery-service.md`) runs in one transaction on the restored database.** The
  instance `generation` is set above both the live and the archived one, so it never moves
  backwards; every open group becomes epoch-unknown with a heal deadline 24 hours out; live calls
  end; every KeyPackage that is not last-resort is purged. The next `dillad serve` start finishes
  the restore and measures the 24 hours from that start. On Postgres, where the database is loaded
  in place, the load and these statements are one transaction: a failure in either leaves the
  database as it was, never holding the archive without its new generation and heal.
- **What the operator will see:** live calls ended, every client resyncs on its next request, and a
  group whose members upload no member-signed GroupInfo within 24 hours is closed and re-created by
  the channel owner's device.
- **An older archive is migrated by `serve`.** The restored database keeps the archive's schema,
  and `dillad serve` migrates it at start after its pre-migration backup. A migration that fails
  restores that backup and exits 65, and says whether a restore's heal is still pending.
- **Databases created by earlier builds of this development branch cannot be restored.**
  `00002_mls.sql` was edited in place during development to add `mls_groups.handshakes_pruned_through`,
  so such a database records schema 2 or later without the column, and no migration adds it.
  `restore` refuses one (exit 65); recreate the instance with `dillad init` instead.
