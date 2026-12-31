# 04 — Envelope and franking

## Envelope

Every application message in a `text` or `interaction` group is one **envelope**, the MLS
`PrivateMessage` application data. Deterministic CBOR, fixed-position array of 9 elements:

```
[
  v,             ; uint, = 1
  msg_id,        ; bstr, 16: random, chosen by the sender; edits/deletes/reactions reference it
  type,          ; uint: 0 message, 1 edit, 2 delete, 3 reaction add, 4 reaction remove, 5 pin, 6 unpin,
                 ;       7 history, 8 history opt-in, 9 avatar record (§ History envelopes)
  thread_id,     ; bstr 16 or null: the msg_id that roots the thread this belongs to; null for 7/8/9
  reply_to,      ; bstr 16 or null: for type 0 the message replied to (or null); for types 1..6 the target msg_id, never null;
                 ;   null for 7/8/9
  body,          ; tstr: markdown for type 0/1; the emoji for 3/4; empty for 2/5/6; § History envelopes for 7/8/9
  attachments,   ; array of [blob_id (bstr 32, SHA-256 of the stored bytes), key (bstr 32), nonce (bstr 12),
                 ;           size (uint, plaintext bytes), mime (tstr), w (uint|null), h (uint|null),
                 ;           thumb (bstr|null: the sealed thumbnail, § Attachments), name (tstr: the file's name)]
  previews,      ; array of [url (tstr), title (tstr), description (tstr), image (bstr|null)]
  k_f            ; bstr, 32: the franking key, random per envelope (also per edit)
]
```

Limits: `body` ≤ **16 000** UTF-8 bytes for type 0 (more than 4 000 only from a Bot: the sender
rule below); ≤ 4 000 bytes for type 1; ≤ 32 bytes for type 3/4, or ≤ **68** when the whole body is one
custom emoji token (wire 10, § Custom emoji); **0 bytes for type 2/5/6**; ≤ **160** bytes for type 7; ≤ **3** bytes for type 8; ≤ **1 024** bytes for type 9. At most **10** attachments; at most
**2** previews. In an attachment: `mime` ≤ **255**
bytes, `name` ≤ **255** bytes, `thumb` ≤ **8 192** bytes. In a preview: `url` ≤ **2 048** bytes,
`title` ≤ **256** bytes, `description` ≤ **1 024** bytes, `image` ≤ **16 384** bytes. An envelope of
type 1 to 6 names its target: its `reply_to` is not null, and its `attachments` and `previews` are
empty. Types 7, 8 and 9 follow § History envelopes. A receiver rejects an envelope over any limit
(`E_ENVELOPE_LIMIT`), of the wrong length or breaking the type 1 to 6 rule or the type 7, 8 or 9 rule
(`E_ENVELOPE_SHAPE`), or with an unknown `type` (`E_ENVELOPE_TYPE`); it MUST NOT render a partially
valid envelope. The limits are checked before the shape, so a type-7 body over 160 bytes is
`E_ENVELOPE_LIMIT` and a shorter one of the wrong form `E_ENVELOPE_SHAPE`.

**Reaction bodies** (wire 10). A type-3 or type-4 `body` is either a Unicode emoji of 1 to 32
bytes or exactly one custom emoji token `<:name:id>` (§ Custom emoji) of at most 68 bytes. A
receiver checks it after every other limit, in this order: a body over 68 bytes is
`E_ENVELOPE_LIMIT`; a body that starts `<:` but is not one well-formed token is
`E_ENVELOPE_SHAPE`; any other body over 32 bytes is `E_ENVELOPE_LIMIT`; an empty body is
`E_ENVELOPE_SHAPE`. Type 0 and type 1 bodies may carry tokens anywhere in their text; there a
malformed one is plain text, never an error.

**Sender rule** (the releases channel: a release's notes). A type-0 `body` over 4 000 bytes is
accepted only from the community's Bot; from anyone else the limit stays 4 000. An edit (type 1)
stays at 4 000 bytes from every sender. Who counts as the Bot:

- **A live row** (an MLS application message): the sender's MLS credential says `kind` 1 (Bot),
  **and** the instance's account-kind attestation (03 § Account kind attestation) the receiver
  holds for the sender's user says Bot. The credential's kind alone is the user's own claim, so a
  receiver with no attestation for the sender refuses the long body (fail closed), even inside the
  attestation transition window. A refused row is kept as unreadable with reason
  `E_ENVELOPE_LIMIT`; it is final. A row held for its sender's signed list is judged by the same
  rule when it is released.
- **A shared history entry or a restored archive entry** (06): it carries no credential, so the
  receiver's attestation for the entry's sender user decides. One that says Bot stores it; one that
  says anything else drops it (a shared entry) or skips it (a restored entry), as a failed check
  is, for good. With no attestation held yet the entry, once every other check has passed, waits
  unseen (a shared entry's seq stays a gap) until the receiver holds one for that user, and is then
  stored or dropped by the same rule.
- A sender whose kind is unknown is a member.

A sender refuses to queue a type-0 body over 4 000 bytes unless its own account is a Bot
(`E_ENVELOPE_LIMIT`), and a Bot refuses one over 16 000.

### History envelopes

Part C wave 4 (wire 7) adds two envelope types that carry new-member history. Neither is a message:
a receiver accepts them from the group, and never shows, counts, notifies, searches, folds or
archives them (§ Semantics).

- **Type 7, history.** A sharer's pointer to a history bundle for one joiner device. `reply_to`
  and `thread_id` are null and `previews` is empty. `attachments` holds **1 to 10** parts, each
  with `mime = "application/vnd.dilla.history"`, `name = ""` and `w`, `h` and `thumb` null; each
  part is a sealed slice of the bundle (§ Attachments). The `body` is ASCII, at most 160 bytes:

  ```
  v1 <request_id> <joiner_device> <group_id> <lo_seq> <hi_seq> <entries>
  ```

  single spaces between seven tokens; the three ids 32 lowercase hex digits each; the three
  numbers canonical decimal uint64 (digits only, no leading zero but `0` itself), with
  `lo_seq ≤ hi_seq` and `entries ≥ 1`. It is uploaded as **class 2** (§ Semantics, `02` § Upload
  class).
- **Type 8, history opt-in.** A DM or group-DM member's consent to share the conversation's history
  with newcomers. `reply_to` and `thread_id` are null, `attachments` and `previews` are empty, and
  the `body` is exactly `on` or `off`. It is uploaded as class 1. A member's opt-in fails closed:
  it is their latest type 8 in the group by `seq` that the device can attribute to them, whatever
  became of it (accepted, deleted, retracted, or held for the sender's signed list under the user
  it claims). The member is `on` only if that row was accepted with `on` and no row whose type
  or type-8 sender the device cannot know follows it: a class lie, an unreadable or refused row,
  or one deleted before the device read it. Any of these may have been the withdrawal, so a host
  can turn sharing off but never back on by what it does to the rows it serves; it can still
  withhold a member's `off` it never serves at all (`08` § Residual trust); a member with no
  attributable type 8 is `off`.
- **Type 9, avatar record** (wire 9). A DM or group-DM member's profile-picture record, sent into
  every DM group the member is in when the picture is set or cleared, and to a DM's members when
  the DM is created or a member is added. `reply_to` and `thread_id` are null, `attachments` and
  `previews` are empty, and the `body` is the unpadded base64url (RFC 4648 § 5, no `=`, unused
  bits zero, so one encoding per value) of an asset envelope (§ Asset envelope): op 0 add of a
  kind-2 record, or op 1 remove of kind 2, `[asset_id, 2, user_id]`. It is non-empty and at most
  **1 024** bytes, and uploaded as class 1. The envelope's shape (base64url, at most 1 024 bytes)
  is the decode rule, checked by every receiver and by the instance; what the body decodes to is
  the receiver's asset rule (§ Asset envelope, kind 2): a body that does not decode to an add or a
  remove of kind 2 is dropped like a refused record. In a DM the record itself is the prompt: a
  receiver re-reads the owner's reference list (`GET /v1/users/{user_id}/avatar`) when a record
  or a remove arrives.

On a **server-readable channel** (`09-http-api.md` § Readable channels) the instance stores the
envelope in the clear and keys each message by the channel's own `seq`, not by `msg_id`. There, an
envelope's `reply_to` and `thread_id` carry the target's channel `seq` as a big-endian uint64 in the
low eight bytes, with the high eight bytes zero; in an end-to-end encrypted group they carry the
target's `msg_id` unchanged, because there the server has no key to resolve. The element's shape
(a 16-byte `bstr` or null) is the same in both. A server-readable channel keeps a type-0 `body` at
4 000 bytes from every sender (`E_ENVELOPE_LIMIT`): the Bot's 16 000 is for its end-to-end
encrypted posts.

## Attachments

An attachment is a file the sender encrypts on its device and uploads as an opaque blob (`09` §
Blobs). The envelope carries everything a receiver needs to fetch and open it; the instance learns
the blob's size and the channel it was stored for, nothing else.

- **Key and nonce.** The sender draws `key` (32 bytes) and `nonce` (12 bytes) at random for every
  attachment and never uses them for anything else.
- **The file.** `stored = AES-256-GCM(key, nonce, aad = "dilla attachment v1", plaintext = the
  file)`, written as the ciphertext followed by the 16-byte tag and nothing else: the nonce travels
  only in the envelope. `size` is the plaintext's length in bytes; `blob_id = SHA-256(stored)`.
- **The thumbnail.** Optional, for an image. Its plaintext is a WebP image (a JPEG where the
  sender's platform cannot encode WebP) whose longest side is at most 320 px and whose length is at
  most 8 176 bytes; `thumb = AES-256-GCM(key, thumb_nonce, aad = "dilla thumb v1", plaintext)`, where
  `thumb_nonce` is `nonce` with its byte 11 XORed with 0x01, so the sealed thumbnail is at most
  8 192 bytes.
- **The name.** `name` is the file's name as the sender gives it (UTF-8, `""` when none). It is
  never a path: a receiver removes control and bidirectional-control characters and path separators
  before it shows or saves a name, and refuses an envelope for a name's length only.
- **Receiving.** A receiver that downloads a blob checks, in this order: `SHA-256(stored) =
  blob_id`, else it refuses the file with `E_BLOB_HASH`; `stored` is at least 16 bytes, opens under
  `key`, `nonce` and `"dilla attachment v1"`, and the plaintext is `size` bytes long, else
  `E_BLOB_OPEN`. A thumbnail that does not open under `key`, `thumb_nonce` and `"dilla thumb v1"` is
  `E_BLOB_OPEN`. A refused attachment is not shown; the rest of the envelope is.
- **Rendering.** `mime` is the sender's claim. A receiver renders a file as an image only when its
  `mime` is `image/png`, `image/jpeg`, `image/webp` or `image/gif`, and a thumbnail only when its
  plaintext begins with `RIFF` and holds `WEBP` at offset 8, or begins with the bytes `FF D8 FF`;
  everything else is a file to save.
- **References.** The sender's client deletes its blob references when it discards a message
  before sending it and when it deletes a message (§ Semantics).

Previews are generated by the **sender**; receivers MUST NOT fetch remote resources for an
envelope.

## Semantics

Types 1 to 6 **fold** onto a target: the message whose `msg_id` their `reply_to` names, in the same
group. A receiver applies the rules below to the rows it holds, ordered by the group's `seq`, and
recomputes them whenever a row they depend on arrives or is deleted, so the outcome does not depend
on the order in which rows reach it.

- **Target.** The target of `X` in a group (in an end-to-end encrypted group; a server-readable
  channel names the `seq`, § Envelope) is the earliest (lowest `seq`) type-0 envelope with
  `msg_id = X` the receiver holds there, shown or deleted. A later repeat of it (`10` § Removing files of a
  message defines the word) is shown as its own message and is never a target. A type-0 envelope whose `msg_id` a row the
  receiver holds with a lower `seq` already names (the `reply_to` of a fold or of a reply) repeats
  an original the receiver does not hold (deleted or undecryptable when fetched, or sent before it
  joined) and is never a target either. A fold applies only to a target with a lower `seq` than its
  own; a fold whose target is not held is kept, not shown, and applied when a target with a lower
  `seq` is stored. An edit whose target the receiver does not show never leaves the device: it goes
  neither into the archive nor into a history bundle (`06`).
- **Delete wins.** A type-2 envelope from the target's author (the same `user_id` in the MLS
  credential, from any of the author's devices), or the delivery service's deletion of the target
  (`02` message delete, gateway `message.deleted`), deletes the target: its body, attachments and
  previews are no longer shown, the bodies of its edits are dropped, and its reactions and its pin
  are removed. It applies whichever of the two arrives first. A receiver that does not hold the
  message live (it holds no row, or a restored or shared copy) remembers the `seq` that
  `message.deleted` names, so neither a copy from the archive or from another member nor a live row
  that comes late brings the message back. The deletion applies also when the target
  itself is not held: a receiver then drops the bodies of the type-1 envelopes from the same author
  that name the target. A type-2 envelope from anyone else changes nothing. The sender's client also
  asks the delivery service to delete its copy, which the service does only for the uploading user
  (`02`), and deletes the message's blob references. When the deletion came from the delivery
  service (a moderator's removal, or the author's own delete through it), the author's client does
  the same once it applies it. No other member's client can: when the author's client is out of the
  group, or may no longer view the channel, before it has asked, the blob references stay, unless a
  moderator removes the files (`10` § Removing files of a message). The author's client keeps
  the request for as long as it holds its store, and asks again once it is back in. The message
  delete's `E_NOT_FOUND` is also the answer to a device outside the group, so it does not show that
  the message is gone: the client reads the message (`02`, the group's messages from its `seq`),
  counts it as gone when a member's answer has no ciphertext for it, and otherwise asks for the
  delete again. A first `E_PRUNED` to that read also has the delete asked for again; a second one
  counts as gone. When the second delete is refused too and the ciphertext is still there, the client keeps the request
  and asks again later.
- **Edit.** Of the type-1 envelopes from the target's author, the one with the highest `seq`
  replaces the shown body. An edit from anyone else changes nothing. An edit raises no mention.
- **Reactions.** A reaction is kept per user and emoji: of the type-3 and type-4 envelopes from one
  user with one **reaction key** on a target, the one with the highest `seq` decides whether that
  user's reaction is present (3) or not (4). The key is the `body` for a Unicode emoji and the `id`
  for a custom emoji token (wire 10, § Custom emoji), so the name a sender wrote never splits or
  forges a reaction. A user adds and removes only their own reactions.
- **Link previews** (wire 10). A receiver shows a preview only while its `url` is a **bare link in
  the currently shown body, outside a spoiler** (`||…||`): the same `url`, written as a link in its
  own right (not inside a code span, a fence or a Markdown link's text), in the body the receiver
  draws now, the latest edit's when there is one. This is stricter than "a link in the body": an
  edit that removes the link, or wraps it in a spoiler, hides the card, and a card can never point
  anywhere its message does not. A preview's `image` is drawn only if it sniffs as JPEG or WebP
  (the thumbnail rule, § Attachments); a click opens the `url` through the client's link check.
- **Pins.** Of the type-5 and type-6 envelopes on a target that count, the one with the highest
  `seq` decides whether it is pinned (5) or not (6). A receiver that holds the community's role
  view (`09` overwrites, roles, members) counts a 5/6 only from a sender holding `pin_messages` in
  that channel now; a receiver that holds none keeps the former rule, which counts a 5/6 from any
  member. So an unauthorized 5 is ignored and an unauthorized 6 cannot unpin. When the view
  changes, the receiver folds again by the senders' rights in the new view: a pinner who loses
  `pin_messages` unpins what they pinned, and gaining it back pins it again; an unpin by a member
  who lost `pin_messages` no longer counts, so the earlier pin returns. A client shows who pinned.
- **Broadcast mentions.** A receiver that holds the community's role view counts
  `<@everyone>`/`<@here>` only from a sender holding `mention_everyone` in that channel now, and
  recomputes the messages it holds when the view changes (§ Mentions); a receiver that holds none
  keeps the former rule.
- **Role mentions.** A receiver that holds the community's role view counts a token of a role it
  holds only when that role is marked "anyone can mention" (`mentionable`) or the sender holds
  `mention_everyone` in that channel now; otherwise the token is shown as the role's name and does
  not count. A token of a role the receiver does not hold never counts. A change of either input
  (a role's `mentionable`, a sender's `mention_everyone`) recomputes the messages it holds, as for
  broadcast mentions; a receiver that holds no view keeps the former rule.
- **The role view.** The view is served by the instance and is not authenticated by the group
  (`08` § Residual trust): it decides only which pins and mentions a receiver counts, never which
  messages it shows. A DM has no role view.
- **The upload class.** In an end-to-end encrypted group the delivery service relays each row with
  the upload class its uploader declared (`02` § Upload class): 0 for type 0, 2 for type 7 (since
  wire 7), 1 for every other type, type 8 included. A receiver that decrypts a row whose MLS sender
  is the uploading device, and whose class disagrees with its type (any class but 0 on a type 0,
  any but 2 on a type 7, any but 1 on the others), drops it before the sender's trust check: it is neither shown nor folded, raises no mention, counts toward
  no unread, is never a target or a thread root, is never released later, and leaves no
  placeholder. Unlike a sender mismatch, which stays in the timeline as a message that cannot be
  read, such a post vanishes for every other reader, the author's other devices included, while
  the device that sent it, which keeps its own copy and never decrypts its own upload, still shows
  it. A row with a null class (a legacy upload, or one served by an instance before the class) is
  never dropped for it.
- **History envelopes.** A type 7 or 8 (§ History envelopes) is never shown, in the timeline or a
  thread, never counts as unread or as a mention, raises no notification, and is never indexed for
  search. It neither folds onto a target nor is one,
  whatever its `msg_id`: a fold naming it finds no target. While it waits for its sender's signed
  device list, or is refused (a revoked device, a mis-attributed sender), it shows no placeholder
  either. A device does not back it up in its archive (`06`):
  a type 7 carries the key of a bundle meant for another device, and an opt-in counts only as the
  live row.
- A fold that breaks a rule is ignored, never an error; only § Envelope refuses an envelope.

## Mentions

The body of a type-0 or type-1 envelope may mention someone with the readable syntax of `09` §
Readable channels: `<@` followed by the 32 lower-case hexadecimal digits of a user id or a role id
and `>`, `<@everyone>`, or `<@here>`. A receiver matches the tokens literally (lower-case hex only;
no other spelling is a mention) and counts a type-0 message as mentioning it when the message comes
from another user and carries the receiver's own user id, a role id the receiver holds in that
community, `<@everyone>` or `<@here>`. A receiver that holds the community's role view (`09`
overwrites, roles, members) counts `<@everyone>` and `<@here>` only from a sender holding
`mention_everyone` in that channel now, and recomputes the count of the messages it holds when the
view changes; a receiver that holds none keeps the former rule, which counts them from any member.
The same receiver counts one of its own role ids only when the view marks that role `mentionable`
or the sender holds `mention_everyone` there (§ Semantics, Role mentions); without a view, its own
role ids count from any sender. The receiver's own user id counts from any sender. This version counts
`<@here>` as `<@everyone>`. An edit never raises a mention.
A client shows a mention as the name it stands for, never as the raw token.

## Threads

A thread is a run of type-0 envelopes under one root message (a public thread: every member of the
group reads it). Threads apply to every text group: community channel groups, DMs and group DMs.

- **Root.** A type-0 envelope's `thread_id` names its root: in an end-to-end encrypted group the
  root's `msg_id`, on a server-readable channel the root's channel `seq` (§ Envelope). The root is
  a type-0 envelope that carries no `thread_id` itself. In an encrypted group only the **first**
  (lowest `seq`) type-0 envelope with that `msg_id` the receiver holds is the root; a later one that
  repeats the `msg_id` is shown as its own message, never as a root. A root comes **before** its
  replies: a reply belongs to the root only when the root's `seq` is lower than the reply's, so an
  envelope that appears later cannot take over replies sent before it. A sender sets `thread_id`
  only on type 0 and only to a root it holds; an envelope of type 1 to 6 carries a null
  `thread_id`, and a receiver ignores one it finds there.
- **Where a reply shows.** A receiver shows a reply whose root it holds, with a lower `seq`, only
  in that thread, not in the channel. A reply whose root it does not hold, whose root is itself a
  reply (a nested thread), or whose root comes after it, it shows in the channel, as a message
  without a thread; such a reply is not listed as a thread either.
- **Summary.** A receiver shows on a root the number of its replies that are shown (neither
  deleted nor retracted after a failed identity check) and the time of the latest.
- **Folds.** Edits, deletes, reactions and pins of a reply work as on any message (§ Semantics); a
  deleted reply stays in its thread as deleted and no longer counts in the summary. A deleted root
  keeps its thread: its replies stay there and the root's tombstone carries the summary, and a
  member may still reply in it.
- **Finding a reply.** Wherever a client meets a reply outside its thread (a search hit, a pin, a
  quote in a `reply_to`), it learns the root that holds it, and opens the reply there.
- **Counts.** Replies count toward unread and mentions (§ Mentions) as any other type-0 message.
  A thread has no read marker of its own in this version: reading the channel marks its threads'
  replies read too, and a mention in a thread still counts in the channel's activity until then.

## Asset envelope

Wire 8; wire 9 adds asset kinds 1 and 2, ops 4 and 5 and the kind-2 remove body; wire 10 adds
asset kind 3 (custom emoji, § Custom emoji). A community's
`assets` group (`01` § The assets group) carries its own application payload,
the **asset envelope**, not the nine-element envelope above (that format stays `text`-group only).
It is deterministic CBOR (§ Deterministic CBOR), padded by MLS to 256 bytes like all application
data (`01`), and uploaded as **class 5** (`02` § Upload class). Every application message in a
kind-4 group carries the MLS `authenticated_data` `"dilla asset v1"` (the 14 UTF-8 bytes, the same
string as the record signature's context below), in place of a franking commitment: a receiver
refuses a kind-4 application message with any other `authenticated_data`, and the instance holds
the upload to the same string (`02` § Upload class).

**Asset envelope:**

```
[
  v,       ; uint, = 1
  op,      ; uint: 0 add, 1 remove, 2 snapshot, 3 snapshot request, 4 records request, 5 records
  body     ; per op, below
]
```

**An asset record** (used by add, snapshot and records):

```
[
  asset_id,         ; bstr 16: derived, SHA-256("dilla asset id v1" || community_id || blob_id)[0..16];
                    ;   for kind 2 the community_id is absent (§ Scopes), never chosen by the uploader
  kind,             ; uint: the asset kind, 0 sound, 1 server icon, 2 profile picture, 3 custom emoji
  blob_id,          ; bstr 32: SHA-256 of the stored ciphertext
  key,              ; bstr 32: random per asset
  nonce,            ; bstr 12: random per asset
  size,             ; uint: plaintext bytes
  meta,             ; array: kind-specific, below
  uploader_device,  ; bstr 16
  created_ms,       ; uint: the uploader's clock, informative only: it never orders anything. The
                    ;   server's times decide (a reference's created_ts, an avatar's confirmed_ts)
  sig               ; bstr 64: Ed25519 under the uploader device's signature key (dsk) over the
                    ;   deterministic CBOR of ["dilla asset v1", community_id, the record's first nine elements]
]
```

The signed bytes are the deterministic CBOR of one **eleven-element** array: the text string
`"dilla asset v1"`, the community id (bstr 16), then the record's first nine elements in place,
`asset_id` to `created_ms`, not nested in an inner array. The community id is that of the assets
group's binding, so a record signed for one community never verifies in another.

**Scopes (wire 9).** Kinds 0, 1 and 3 are **community-authored**: signed, and their `asset_id`
derived, under the community as above. Kind 2, a profile picture, is **user-authored**: one record
serves every community and DM its owner is in, so its community id is the **empty bstr** (`0x40`)
in the signed array, and its `asset_id` is the first 16 bytes of SHA-256(`"dilla asset id v1"` ‖
`blob_id`). Its signer is `uploader_device`, one of the owner's devices (`meta.user_id`), with its
device signature key.

`asset_id` is never chosen: it is the first 16 bytes of SHA-256(`"dilla asset id v1"` ‖
community_id (16 bytes) ‖ `blob_id`). A `blob_id` belongs to exactly one uploader's confirmed
reference, so two records with the same `asset_id` name the same reference, and no member can claim
another member's `asset_id`. A receiver refuses a record whose `asset_id` is not that derivation as
malformed (`E_ASSET_STRUCTURE`, receiver rule 2).

For a sound (kind 0), the stored ciphertext is `AES-256-GCM(key, nonce, aad = "dilla sound v1")`
over the **canonical clip**: a WAV file, PCM 16-bit little-endian, one channel, 48 000 Hz, at most
480 000 samples (10 s). Later kinds use their own `aad`. The stored bytes are the ciphertext followed
by its 16-byte tag, exactly as an attachment's (§ Attachments), `blob_id` is their SHA-256, and a
community asset reference publishes them (`09` § Server assets).

For a picture (kinds 1 and 2), the stored ciphertext is `AES-256-GCM(key, nonce, aad)` over the
picture's parts back to back, with `aad = "dilla icon v1"` for a server icon and `"dilla avatar
v1"` for a profile picture, so one never opens as the other; `size` is the plaintext's length and
the stored bytes are at most 3 MiB (3 145 728). A server icon's community asset reference
publishes them; a profile picture's user avatar reference does. A custom emoji (kind 3) is a
picture sealed under `aad = "dilla emoji v1"`, its stored bytes at most **262 144** (§ Custom
emoji).

**Sound meta** (kind 0):

```
[
  name,         ; tstr: 1 to 24 Unicode scalar values after NFC and trimming, at most 96 bytes, no control characters
  icon,         ; tstr: at most 32 bytes, an icon name of the add dialog's 24 (e.g. "megaphone"); unknown shows "volume-2"
  duration_ms,  ; uint: 1 to 10 000
  format        ; uint: 0 = WAV, PCM 16-bit little-endian, mono, 48 kHz; others reserved
]
```

The name's two limits apply at different points: the **96-byte limit applies to the raw `tstr`**
as it is on the wire, before any normalisation, and the 1-to-24 scalar limit applies after NFC and
trimming white space. So a name of 24 scalar values after NFC that is 97 bytes as sent (decomposed
sequences) is refused, and 24 four-byte emoji (96 bytes) are accepted. A control character is a
scalar of the Unicode general category `Cc`, anywhere in the raw string.

**Picture meta** (kind 1; wire 9):

```
[
  mime,       ; tstr: "image/png", "image/jpeg" or "image/gif", the main part's format
  animated,   ; uint: 1 for an animation, 0 for a still (the CBOR subset has no boolean)
  w,          ; uint: the main image's width
  h,          ; uint: the main image's height
  main,       ; [offset(uint), len(uint)]: the main image, in the plaintext
  still       ; [offset(uint), len(uint)] or null: an animation's 256 × 256 first frame, PNG or JPEG
]
```

**Avatar meta** (kind 2): `[user_id(bstr16), mime, animated, w, h, main, still]`, the owner's user
id followed by the picture meta's six elements in place.

**Emoji meta** (kind 3; wire 10): `[name, mime, animated, w, h, main, still]`, the emoji's name
followed by the picture meta's six elements in place, with the emoji limits of § Custom emoji.

A picture meta's limits: only a GIF is animated (`animated` is 1 exactly when `mime` is
`image/gif`), and an animation carries a still part while a still carries none; a still is at most
**256 × 256** and an animation at most **128 × 128**, and neither side is 0; every part is
non-empty, lies inside `size` (`offset + len ≤ size`, with `offset` and `len` below 2^32), and the
two parts do not overlap. An unknown `mime`, an `animated` other than 0 or 1, or a side over 65 535
is outside the limits too.

**Bodies:**

| op | body | sent by |
|---|---|---|
| 0 add | `asset` (one record) | the uploader's device, after confirming the reference |
| 1 remove | `[asset_id(bstr16), kind(uint)]`; for kind 2 `[asset_id(bstr16), 2, user_id(bstr16)]` | the device that deleted the reference |
| 2 snapshot | `[epoch(uint), part(uint), parts(uint), [asset, …]]` | the committer of an Add commit, or the answerer of a request (below) |
| 3 snapshot request | `[for_device(bstr16)]` | a member device whose catalog is incomplete or stale |
| 4 records request | `[kind(uint), [user_id(bstr16), …]]`: kind 2, 1 to 48 distinct users | a member device about to draw people whose profile-picture records it lacks |
| 5 records | `[asset, …]`: 1 to 48 records, every one of kind 2 | the owner's online device first; any other member holding a record after the snapshot backoff, if no one has answered |

A remove names the owner exactly when it removes a profile picture: a kind-2 remove of two
elements, or another kind's of three, is malformed. A snapshot carries sounds, the server icon and
the custom emoji (a full catalog of 250 emoji takes several parts), never a profile picture: late joiners ask for the profile pictures of the people on screen with
op 4, and get them back in op 5, so a large community costs only what is drawn.

**The snapshot format is frozen by wire 8 as above.** A snapshot is an application message to the
whole group, so it names no device. It covers every device that holds the epoch it was sent in:
`epoch` is the group epoch the sender was in when it sent it, which is the epoch its Add commit
created, or the epoch in which it answered a request. A snapshot part carries at most **48**
records; `part` counts from 0 and `parts` is at most **64**. A sound catalog of 48 records is one
part of about 11 KB. A receiver merges parts as they come and needs no reassembly.

**Decoding.** A receiver refuses, in this order, with these codes:

- `E_ASSET_STRUCTURE`: bytes that are not deterministic CBOR (a non-minimal integer, an
  indefinite length, trailing bytes); an envelope that is not a three-element array, or whose `v`
  is not 1, or whose `op` is not 0 to 5; a body, a record, a sound meta or a picture meta of the
  wrong element count (an emoji meta's is seven), or an element of the wrong type or length (`asset_id` and
  `uploader_device` 16 bytes, `blob_id` and `key` 32, `nonce` 12, `sig` 64; `for_device` and
  every `user_id` 16); a remove whose `user_id` is not there exactly for kind 2; an op 4 naming 0
  or more than 48 users, or one user twice; an op 5 carrying 0 or more than 48 records.
- `E_ASSET_SNAPSHOT`: a snapshot whose `parts` is over 64, whose `part` is not below `parts`, or
  whose part carries more than 48 records.
- `E_ASSET_KIND`: a record, or a remove, of an asset kind other than 0 to 3; a snapshot carrying
  a kind-2 record; an op 4 of a kind other than 2, or an op 5 carrying a record of another kind.
  Kinds 4 and up are reserved for later specs and are refused, not ignored.
- `E_ASSET_META`: a sound meta outside its limits: a name over 96 raw bytes, holding a control
  character, or of 0 or more than 24 scalar values after NFC and trimming; an icon over 32 bytes; a
  `duration_ms` of 0 or over 10 000; a `format` other than 0. A picture meta outside its limits
  (above). An emoji meta outside its limits (§ Custom emoji).

An envelope refused at decoding is dropped whole, never logged with ids.

**Receiver rules** (the core, before anything reaches the app):

1. The MLS sender's leaf passes the `01` § Joining checks, and the sender is not a Bot.
2. A record is accepted only if all of these hold:
   - `asset_id` is the derivation above from the assets group's community and `blob_id`; any other
     is refused as malformed (`E_ASSET_STRUCTURE`);
   - `sig` verifies under the `dsk_pub` that `uploader_device` had **when the asset was added**:
     the add-time key validity of `03` § Device list (the reference's `created_ts` against the
     uploader's validated device-list history);
   - the community's reference list (`09` § Server assets) holds `blob_id` with that
     `uploader_device`, confirmed, of the same kind;
   - the meta passes the kind's limits;
   - for an **add**, the MLS sender is `uploader_device` itself;
   - no entry the receiver holds already names the same `blob_id` or the same `asset_id` (rule 4).

   A record that fails is dropped silently (counted in a debug counter, never logged with ids).

   A record **waits** (is parked, not dropped) while the receiver lacks a fact that may still
   arrive: until the reference list it reads holds `blob_id` confirmed (a record whose reference
   is missing or unconfirmed waits for the next read, and is dropped if that read still lacks a
   confirmed reference), or until the uploader's validated device-list history arrives when the
   cached list does not name `uploader_device`. Waiting records are bounded per MLS sender (the
   device whose message carried them), never per the `uploader_device` a record names: a record
   whose signature does not verify under the uploader device's current leaf key waits only as its
   sender's one such record for that `blob_id`, and no sender's record displaces another's.
3. A **remove** is a hint: the receiver re-reads the reference list and drops every catalog entry
   whose `blob_id` has no live reference. A forged remove therefore removes nothing.
4. **One entry per `blob_id`.** The receiver refuses a second record naming a `blob_id` or an
   `asset_id` it already holds, so one uploader cannot spread many names over one reference. The
   first record accepted wins. A snapshot merges by these keys, and records already held are kept as
   they are. Records are re-checked against the reference list read after the snapshot arrives.
5. Name uniqueness is the clients' job. The add dialog refuses a name already in the catalog,
   compared after NFC, trimming and case folding. If two adds race and both land, both sounds stay;
   the one whose reference is later in the list's order is shown with " (2)" after its name,
   locally, until one is removed.
6. A record the receiver accepts is stored in the core's per-community catalog with its key; the
   blob is prefetched in the background, at most 4 at a time, retried with the prefetcher's own
   backoff. Prefetching is driven by the catalog alone, never by a play.

**Which picture counts (wire 9).** The server's clock decides, never the uploader's: a record's
`created_ms` orders nothing.

- A profile picture (kind 2) counts only if its owner's reference list (`GET
  /v1/users/{user_id}/avatar`: `blob_id`, the instance's `created_ts` and `confirmed_ts`) holds its
  `blob_id` confirmed, and that reference is the current one: of the confirmed references, the
  greatest by (`confirmed_ts`, `created_ts`, `blob_id`), so every receiver of the same list picks
  the same one. Its `uploader_device` must be in the device list of `meta.user_id` as of the
  reference's `created_ts` (the add-time rule of `03` § Device list); arriving through an assets
  group, `meta.user_id` must also be a member of that community. A remove makes the receiver
  re-read the list, so a forged remove removes nothing.
- A server icon (kind 1) is an ordinary community asset: rule 2 applies, with Manage server
  checked against the signer at its reference's `created_ts`. The current icon is the confirmed
  kind-1 reference greatest by (`created_ts`, `blob_id`).

**Reconciliation.** On every op 54 `community_changed` for the community, on start and after a reconnect,
the client re-reads the reference list and drops entries without a live reference. A live confirmed reference
with no catalog entry for more than 60 s makes the client send a snapshot request. The sounds' edits are
read after it (§ Asset edit, "Reading the list").

**Snapshots.** A device's catalog is **complete** when it holds an accepted entry for every live,
confirmed reference in the reference list, and stays complete while it applies every group message
without a gap; a device that joins while the list is empty is complete with an empty catalog. A
device that meets `E_PRUNED` or a gap reads the list again and sends a request if entries are
missing.

- Only the committer answers an Add: the device that made an Add commit sends one snapshot after
  it, if it has read the reference list since joining and its catalog is not empty; a sound whose
  reference has no add is only missing from the snapshot. A committer that has not read the list,
  or whose send is blocked (`01` § The assets group), sends nothing. At the group's creation the
  creator's catalog is empty, so it sends none. Completeness decides only a joiner's wait.
- An external joiner has no answering committer, so after an external join it sends op 3 at once if
  the reference list holds a live sound.
- A joiner whose catalog is still incomplete 30 s after joining sends op 3 (a snapshot that leaves
  it incomplete does not end the wait). Any device that has read the list since joining, with a
  non-empty catalog, that reads an op 3 waits a random 0 to 5 s, then sends one snapshot unless a
  whole snapshot (every part, from one sender) read since the request carried exactly the records
  it holds for every live, confirmed reference. A device that comes online later and catches up a request with no snapshot after it
  answers by the same rule. Duplicates are harmless (rule 4).
- A device whose catalog stays incomplete sends op 3 at most once a minute.
- After a restore re-creates the group (`01` § The assets group), each member device holding
  cached records re-announces them, after a random 0 to 10 s, as op 2 snapshots of the records the
  new group has not yet carried; they keep their uploaders' signatures.

**Removing** an asset (its uploader, or for kind 0 a `manage_sounds` holder): `DELETE` the reference
(`09` § Server assets), then send op 1. Every app drops its catalog entry and deletes its cached
ciphertext and decoded samples. The reference's edit goes with it (§ Asset edit).

## Asset edit

An **asset edit** changes the name and icon a sound (kind 0) is **shown** with. It is not an envelope
and travels in no group: the instance keeps at most one edit per reference, sealed, beside the
reference (`09` § Server assets), and orders the edits by `rev`. The record, its signature, its
`asset_id`, its clip and every snapshot stay as they were: a snapshot carries the original record,
never the edited name. No other kind has edits.

**The sealed bytes.** `||` joins bytes; every part has a fixed length.

```
sealed    = nonce || AES-256-GCM(k, nonce, aad, plaintext)      ; 12 + 256 + 16 = 284 bytes
nonce     = 12 random bytes, new for every edit
k         = HKDF-SHA256(salt = "", IKM = key, info = "dilla asset edit v1" || asset_id, L = 32)
aad       = "dilla asset edit v1" || community_id || asset_id || rev(8, big-endian)
plaintext = CBOR([name, icon, sig]) || zero bytes up to 256
```

- `"dilla asset edit v1"` is its 19 UTF-8 bytes. `community_id` is that of the assets group's binding,
  and `asset_id` and `key` are the record's (§ Asset envelope). `k` is a key of its own, because the
  record's `key` has already sealed the clip.
- `rev` is the edit's number in the instance's list, **1 to 2^63 − 1**.
- `name` (tstr) and `icon` (tstr) are the new ones, both always there, under the limits of the sound
  meta. `sig` is a bstr of 64 bytes. The three-element array is one item of deterministic CBOR, at most
  199 bytes long; every byte after it, up to the 256th, is zero. So the length says nothing about the
  name.
- `sig` is Ed25519 under the editor device's signature key (`dsk`) over the deterministic CBOR of one
  **seven-element** array:

```
["dilla asset edit v1", community_id(bstr 16), asset_id(bstr 16), rev(uint), name(tstr), icon(tstr),
 editor_device(bstr 16)]
```

`name` and `icon` are signed exactly as they stand in the plaintext, before any normalisation.

**Making an edit.** The editor reads the edit list first. `base_rev` is the `rev` the list names for
the sound, also when that edit does not open or verify, and 0 when the list names none. It seals and
signs for `rev = base_rev + 1` and sends `[base_rev, sealed]`. A `409 E_CONFLICT` says that another edit
came first: the editor reads the list again, and never sends the same bytes under another `base_rev`,
because `rev` is bound into them. An editor whose answer was lost finds its own edit in the list. The
editor also judges its own edit. The instance's `200` says only that the bytes are stored, so after it the
editor reads the list and takes its edit by the rules below, as any receiver. If they refuse it, for
example because the device's `added_at` is later than `edited_ts`, nobody takes it, and the save has
failed. If the list names a later edit by then, the save has not failed: somebody edited after it. An
editor checks the new name against the names shown in its catalog, as for an add (§ Asset envelope,
receiver rule 5), but a sound's own name does not stand in its way.

**Reading the list.** A receiver reads the edit list (`GET …/asset-edits?kind=0`, `09` § Server assets) at
start, after a reconnect, on every op 54 `community_changed` for the community, and after an edit of its
own. The first three also read the reference list, and that one comes first; the edit list is read also
when the references are unchanged, because an edit changes none of them. An edit list that cannot be read
does not hold up the sounds.

The answer is **one** `200`, never in pages: one item of deterministic CBOR with nothing after it, an array
of at most **48** rows, one per confirmed sound at most (48 is the cap on a community's sounds, `09`). Each
row is the six-element array

```
[blob_id(bstr 32), rev(uint), editor_user(bstr 16), editor_device(bstr 16), edited_ts(uint), sealed(bstr)]
```

and the rows are in strictly ascending bytewise order of `blob_id`, so no sound is named twice. An answer
that breaks any of this (another shape, one row that does not fit, a duplicate, another order, trailing
bytes, a 49th row) is refused **whole**, as is every other status: it changes nothing, and the device keeps
what it held. No row of a refused answer is used.

In an answer that is not refused, each row is judged by itself: what is wrong with one edit touches its own
sound only.

**Taking an edit.** A receiver takes the edit of a row only if all of these hold, checked in this order:

1. `rev` is 1 to 2^63 − 1, `edited_ts` is 1 to 2^63 − 1 and `sealed` is exactly 284 bytes. This needs no
   record, so it is checked for every row when the list is read. A row that fails it is a refused edit and
   its bytes are not kept, so a device keeps at most 48 rows of 284 sealed bytes for a community;
2. the device holds the record of `blob_id`, of kind 0. It holds a record when its catalog has an
   **accepted** entry for it; a record that is still waiting to be judged does not count, because it can be a
   forgery. Without one the row is **skipped**: it is not counted as a refused edit, and the device keeps it
   with the list. It judges the row each time an entry for that sound is accepted, which can be after the
   list was read (a joiner's snapshot) and with no new op 54;
3. `sealed` opens under `k` with the `aad` above, `rev` being the list's;
4. the plaintext is one item of deterministic CBOR, the three-element array above, followed by zero
   bytes only;
5. `name` and `icon` pass the limits of the sound meta;
6. `sig` verifies under the `dsk_pub` that `editor_device` had at `edited_ts`: the key validity of an
   asset record (`03` § Device list), with `edited_ts` in the place of `created_ts`. `editor_device` is
   looked up in the validated signed device list of **`editor_user`**, whom the signature does not name:
   an editor whose list does not name the device is refused. While that history has not arrived the
   edit waits, as a record does, for as long as the list names it. An edit refused because no version of
   that history names the device is judged again when the receiver trusts a newer list of `editor_user` or
   validates a newer history: the first one can have been read just before the device was added, and all
   receivers settle on the same name this way.

A refused edit is passed over silently and counted, never logged with ids.

**An editor who has left.** The instance still serves their device list and its history (`09`), and a device
that knew them checks the edit with it. The route does not make a stranger's keys trusted: a history is
validated only against a list and a key the device already trusts for that user, and it gets those from a
leaf in a group they share. So a device that shares no group with the editor, and never did, cannot check
the edit. Above all this is one that joined after the editor had left. The edit waits there and the sound
is shown with its record's name and icon, while devices that knew the editor show the edited ones. It ends
when somebody who may edit saves the name again, unchanged or not. A record whose uploader has left has
the same limit.

**The list is the current state.** An answer that is not refused replaces the list the device held, whatever
the `rev`s in it were before:

- a sound the list names no edit for is shown with its record's name and icon, and the device forgets the
  edit it had taken for it;
- a sound whose edit is taken is shown with that edit's;
- a sound whose edit is refused, or still waits, keeps the last edit the device took for that
  reference and has not forgotten, else its record's name and icon.

A taken edit is kept over a restart, so a refused one shows the same name before and after it.

`rev` orders edits at the instance and is bound into the bytes. It is **not a high-water mark**: a
receiver takes a lower `rev` than the one it held, so that an instance restored from a backup and its
members agree again. Reads do not overtake one another: the answer to a read never replaces the
answer to a read that was asked for later. An edit goes with its reference: a receiver that drops the
sound drops the edit it had taken together with the row it keeps, and a new reference to the same bytes
starts without either.

The name shown is the one that receiver rule 5 of § Asset envelope compares, in the add dialog and for
the " (2)".

**Who may edit** is the instance's rule, as for an add (`09` § Server assets): a receiver checks who
made the edit, not whether they were allowed to. The instance can make no edit by itself. What it still
can do is in `08` § Residual trust.

## Custom emoji

Wire 10. A community's custom emoji are asset records of **kind 3** in its assets group,
community-authored, signed and derived exactly as kinds 0 and 1 (§ Asset envelope, § Scopes), and
published by a community asset reference of kind 3 (`09` § Server assets). Receiver rule 2 applies
as for the server icon: the signer must hold Manage server at the reference's `created_ts`.

**Stored bytes.** The picture's parts back to back, sealed with `AES-256-GCM(key, nonce, aad =
"dilla emoji v1")`, so an emoji never opens as an icon or an avatar and none of those as an
emoji. The stored bytes (ciphertext and tag) are at most **262 144**. A still is one PNG part; an
animation is a GIF main part and a PNG still of its first frame.

**Emoji meta** `[name, mime, animated, w, h, main, still]`:

- `name`: 2 to 32 bytes, each one of `[A-Za-z0-9_]`.
- `mime`: `"image/png"` or `"image/gif"`; a JPEG emoji is outside the limits.
- `animated`, `w`, `h`, `main`, `still`: the picture meta's rules (§ Asset envelope), with both
  sides 1 to **128** for a still and an animation alike; `still` is present exactly when animated.

Anything else is `E_ASSET_META`. Duplicate names are allowed on the wire; a client's add dialog
refuses a name already in the catalog (compared case-folded), and a race shows the later one as
`name~2` locally. A community holds at most **250** custom emoji references, pending ones counted.

**The token.** A type-0 or type-1 body names a custom emoji as `<:name:id>`: `<:`, a `name` as
above, `:`, the 32 lower-case hex digits of the record's `asset_id`, and `>`. It is matched
literally, like a mention: any other spelling (upper-case hex, a short `id`, a one-byte name, a
space) is text. A receiver draws the emoji the `id` names in that community's catalog, under the
catalog's name, never the token's; an `id` it does not hold (another server, a DM, a removed emoji)
shows as `:name:`.

**Reactions.** A type-3 or type-4 body may be exactly one token, at most 68 bytes (§ Envelope,
reaction bodies); it folds per user and `id` (§ Semantics). The managed Bot's role panels match a
reaction against their options' Unicode emoji byte for byte, so a custom reaction matches none.

**Synced keys.** A device's skin tone and recent emoji travel in the encrypted account record as
`emoji.tone` and `emoji.recent` (`06` § Section bodies).

## Play payload

Wire 8. A press of a soundboard tile sends a **play payload**, an MLS application message in the
call's own `call` group (`01`). A core decrypts a `call` group's application message only to read a
play payload or (wire 10) a call state (§ Call state payload), and still skips any other. Every
play and stop carries the MLS `authenticated_data` `"dilla play v1"` (the 13 UTF-8 bytes); a
receiver refuses a class-3 or class-4 message with any other `authenticated_data`, and the instance
holds the upload to the same string (`02` § Upload class).

```
[
  v,         ; uint, = 1
  op,        ; uint: 0 play, 1 stop
  play_id,   ; bstr 16: random per press; a stop names the play it stops
  asset_id,  ; bstr 16 for a play; null for a stop
  sent_ms    ; uint: the sender's clock, for ordering and the progress line only
]
```

Padded to 256 bytes. A play is **upload class 3**; a stop is **upload class 4**. Receivers drop a
payload whose class disagrees with its `op` (3 with play, 4 with stop). A payload that is not
deterministic CBOR, is not a five-element array, has a `v` other than 1 or an `op` other than 0 or
1, a play whose `asset_id` is not 16 bytes, or a stop whose `asset_id` is not null, is refused with
`E_PLAY_STRUCTURE`.

A receiver surfaces a play only if all of these hold, and drops it silently otherwise:

1. It arrived **live** (`message.ct` while this device is in the call). A play read from a backfill
   page is folded as seen and never played.
2. Its `recv_ts` is no more than 5 s behind the instance clock as the client estimates it from its
   own uploads' `recv_ts`.
3. The sender's user is not on the community's server mute or deafen list the client holds (op 54
   and `GET …/voice-moderation`).
4. The sender's last accepted play on this client is at least 2.5 s older, by local receive time.
5. The `asset_id` is in the catalog with a validated cached clip. A play of a sound not cached yet
   is skipped. Nothing a play or a stop does starts, reorders or retries a blob fetch: the
   background prefetcher (§ Asset envelope, receiver rule 6: at most 4 at a time, with its own
   backoff) is the only thing that downloads asset blobs, so the instance cannot match a class-3
   upload to the fetch of one blob after it.
6. Its sender's leaf validates against the cached signed list the client holds for the call (the same
   check the call gate makes at join, RV-1): a play from a leaf that list does not vouch for is
   dropped.

`sent_ms` drives no rule. A stop names the `play_id` it stops and clears that sender's sound only
while that play is the one playing.

## Call state payload

Wire 10. A device that shares its screen tells the call the quality its share is published at,
any device tells the call which screen shares it is watching, and a person in a community voice
channel's call writes a line to the others in it, with a **call-state payload**, an MLS
application message in the call's own `call` group (`01`), sealed
at the group's current epoch: in every call, a community voice channel's, a DM's and a group DM's.
Every call state carries the MLS `authenticated_data` `"dilla call state v1"` (the 19 UTF-8
bytes) and is **upload class 6** (`02` § Upload class); the strings keep it apart from a play, and
a receiver drops a call-group message whose class and `authenticated_data` do not both say call
state. Nothing of it goes into the SFU's metadata, attributes or track names.

The decoder dispatches on `kind`, the second element. Kind 1, a screen share's quality, is six
elements:

```
[
  v,       ; uint: 1
  kind,    ; uint: 1, a screen share's quality
  stream,  ; bstr 16: the screen track's key, the device id of the device that publishes it
  height,  ; uint, 1 to 8640: the height the share is published at
  fps,     ; uint, 1 to 240: its frame rate
  seq      ; uint: the sender's counter, which only grows (its clock's milliseconds, and never
           ; less than one more than its last)
]
```

Kind 2, the screen shares a device is watching, is four elements:

```
[
  v,        ; uint: 1
  kind,     ; uint: 2, a watched set
  streams,  ; array of at most 16 bstr 16: the keys of the screen streams this device is
            ; watching, strictly ascending (bytewise), so none twice; empty when it watches none
  seq       ; uint: the sender's counter, as kind 1's (one counter serves all kinds)
]
```

Kind 3, a line of the call's chat, is five elements:

```
[
  v,     ; uint: 1
  kind,  ; uint: 3, a line
  line,  ; bstr 16: the line's id, random, chosen once per line
  text,  ; tstr: 1 to 640 bytes of UTF-8
  seq    ; uint: the sender's counter, as kind 1's
]
```

A `text` holds no control character (Unicode category Cc) but the line feed, and it holds something
to see: it is not made only of white space (the Unicode property White_Space),
Default_Ignorable_Code_Points (Unicode 17.0.0, as in `09` § Accounts and devices, "The text rule"),
U+2800 and U+FFF9 to U+FFFB. Beside something to see, those characters are allowed. A sender refuses
such a text, and a receiver drops it.

Padded to steps of 256 bytes. A payload that is not deterministic CBOR, has a `v` other than 1, is
kind 1 and not a six-element array, kind 2 and not a four-element array, kind 3 and not a
five-element array, or any other kind, a `stream` that is not 16 bytes, a height or fps outside its
range, more than 16 `streams`, a stream that is not 16 bytes, `streams` that are not strictly
ascending, a `line` that is not 16 bytes or a `text` outside its limits is refused with
`E_CALL_STATE_STRUCTURE`. The instance holds a call state to at most 1024 bytes of ciphertext
(`02` § Upload class); a full watched set and a line of 640 bytes fit.

**Kinds are told apart under `v` 1.** A later version adds a kind and leaves `v` as it is: a
receiver that does not know a kind drops that payload and reads the next, and it would refuse a
`v` of 2 in the same way. So a client from before kind 3 drops every line, and its user is not told
that there was one. Nor is the sender told that somebody in the call does not see it.

The height is the height actually published: the chosen resolution's, capped at the source's, so a
share of a small window never reads as lower than its setting. The sharer's device sends it when
the share starts (and once more about 3 s later), when its quality changes, and whenever the call
group's epoch moves while it shares, since a device that joined reads only the epochs from its join
on, and once more about 3 s after each such move, for a joiner whose first read raced its own join.
It keeps within the instance's limit (4 per 10 s per device).

A receiver takes a call state only if all of these hold, and drops it silently otherwise:

1. Its sender's leaf validates against the cached signed list the client holds for the call (as a
   play, rule 6), and its sender is not a Bot; the device that uploaded it is its MLS sender.
2. Kind 1: `stream` is the sending device's own id: only a stream's owner speaks for it. Kind 2
   speaks for its sender only, and names any streams. Kind 3 is taken in the call of a community
   voice channel only.
3. It is the call this device is in. A call state read from the call group while this device's
   join is still under way is kept (16 at most, and 16 lines) and judged once the call is in; it is
   dropped with the call.
4. Its `seq` is greater than that of the newest call state of its kind taken for its stream
   (kind 1) or its sending device (kind 2). For kind 3 `seq` decides nothing; it is there because
   every call state ends in it.
5. Kind 2: its sending device is in the call group's roster.

The newest call state of a device is its share's quality until that device's screen stream stops
arriving, it leaves the call, or this device leaves the call. A sharer from which none arrived (an
older version) shows only what arrives.

**Watching.** A device watches a screen share while it draws that share's video (on the stage, in
the grid, full screen, in a DM call's box) and its window is neither minimised nor hidden. The set
it sends is what it drew, unchanged for 2 s, so scrolling or a quick switch sends nothing; it sends
it when that set changes, and again about 3 s after each move of the call group's epoch, for a
device that joined. One watched set replaces the sender's last; the sender's own stream is never
in it. Nothing is sent when the call ends or the device leaves: receivers drop the set of a device
that leaves the roster. A share's watchers are the distinct users with a device in the roster whose
newest set names that share's stream, the sharer's own user never among them; every device in the
call shows the count on the share's tile, while the share runs. Nothing logs who watches.

**Lines.** Lines exist only in the calls of community voice channels: a DM call has its own
conversation, so no line is sent into one. A line that is sent again keeps its `line` id, and a
receiver shows a `line` of one sending device once. Lines stand in the order of the group's log, and
the time shown is the row's `recv_ts`. Both are the instance's word: it can hold a line back while the
epoch lasts, put the lines of two people in another order, or date them wrongly, and no receiver can
tell. A line is content: a client keeps it in memory for as long as
it is in that call and writes neither its text nor its id to its store, a log or an error. A device
that joins holds no key of an earlier epoch, so it reads no line sent before its join, whatever the
instance serves it. The instance sees that a device sent a call state, when, and its padded size,
which tells a long line from a short one. It cannot tell a short line from a share's quality by the
size.

A music Bot in the call is a member of its group: it holds the call's keys, and it runs on the
instance's host. So while one is there, its operator can read the lines (`08` § Residual trust).
Dilla's Bot opens no call state, but that is its restraint, not a protection.

## Deterministic CBOR

RFC 8949 §4.2.1 core deterministic encoding: shortest integer form, definite lengths, no maps,
no floats, no tags, no indefinite items. Element order is normative. A receiver rejects
non-minimal encodings and trailing bytes.

**Padding.** The `PrivateMessage` carrying an envelope is padded (RFC 9420 §6.3.1) so that its
total ciphertext length is a multiple of 256 bytes.

## Franking

Franking lets a member report a message so that a moderator can verify what was sent, without the
instance ever reading content and without the reporter being able to forge it.

- **Commitment**, computed by the sender and carried in the `PrivateMessage`'s
  `authenticated_data` (exactly 32 bytes):
  `C = HMAC-SHA256(key = k_f, data = "dilla frank v1" || CBOR(envelope with k_f replaced by an empty bstr))`.
- **Receiver check.** Every receiver recomputes `C` from the decrypted envelope and hard-rejects a
  message whose `authenticated_data` differs (`E_FRANK_MISMATCH`).
- **Tag**, computed by the instance on upload with its per-instance franking key `K_frank`
  (32 random bytes, rotated yearly, old keys kept for verification). The DS reads `C` directly from
  the `PrivateMessage`'s `authenticated_data` — there is no separate `commitment` field on the
  upload — and MUST reject an upload whose `authenticated_data` is not exactly 32 bytes
  (`422 E_COMMITMENT_INVALID`, `02-delivery-service.md`):
  `T = HMAC-SHA256(K_frank, "dilla frank tag v1" || group_id || epoch(8, big-endian) || seq(8) || uploader_device(16) || C || recv_ts(8))`.
  The instance stores `(seq, epoch, uploader_device, C, T, recv_ts)` with the ciphertext, and the
  fingerprint row `(seq, epoch, uploader_user, uploader_device, C, T, recv_ts)` beside it
  (`02-delivery-service.md` § Retention), and returns `T` and `recv_ts` to the uploader.
- **Report.** The reporter submits `(group_id, seq, envelope, k_f)`. The moderator's client
  recomputes `C` from the envelope and `k_f`, the instance recomputes `T` from its stored fields and
  the submitted `C`, and the report is verified only if both match the stored values. The instance
  also recomputes `C` itself and compares it with the `C` it stored, and it recomputes `T` under the
  franking key the message was tagged with, which it records beside the tag (`09` § Reports). Authorship is
  bound through the instance's session-to-device record (an operator attestation, deniable to
  third parties); the report shows exactly the envelope submitted and nothing else.
- **Joiner check** (Part C wave 4, new-member history, `06-backup-archive.md` § History bundle).
  A new member's device imports a shared message only when the instance's fingerprint row for it
  agrees. The device fetches the rows `(seq, epoch, uploader_user, uploader_device, C, T,
  recv_ts)` for its history request (`09` § History); `uploader_user` is the user of the session
  the instance saw upload the message. It opens the bundle of the type 7 it holds from the sharer
  for that request, skipping a copy any other member re-sent, and refuses the whole bundle when a
  part does not open or the sealed header does not name the request, the type 7's channel and its
  entry count. Then it judges each entry on its own and drops it, counted and never stored, when
  any of these fails:
  - the entry and its envelope decode strictly, and the envelope is of type 0 to 6;
  - the entry's `seq` lies inside the type 7's `[lo_seq, hi_seq]`;
  - the entry's group is a text group of that channel the device holds;
  - a fingerprint row exists at the entry's `(group_id, seq)`;
  - `C` recomputed from the envelope and its `k_f` equals the row's `C`;
  - the entry's sender user, sender device, `epoch` and `recv_ts` equal the row's
    `uploader_user`, `uploader_device`, `epoch` and `recv_ts`, so a sharer alone can neither alter,
    re-attribute nor re-date a message. The user is bound by the row, not by device lists: a user
    signs only their own list and may name any device id in it;
  - the sender device is listed, and not revoked, in the newest signed device list the device holds
    for the sender user under that user's pinned key.

  With no such list yet (none could be read, or a key change is not confirmed), an entry that passed
  every other check is not dropped but waits unseen, and nothing of it is shown. It is kept on the
  device, so the bundle is not needed again. When the device accepts a list of that user, or the
  person confirms the changed key, the entry is judged by that list: stored in its place, or
  dropped, which makes its seq a gap. While it waits, the timeline says that some messages could not
  be checked yet, and the device goes on asking for the list, unless what it waits for is the person's word on a changed key. A list is only accepted for a leaf, so
  if the user has none in any active group the device holds (they left or were removed), the timeline
  shows a gap instead, for as long as that is so.

  A kept entry is stored as shared history, whatever provenance the sharer gave it. It is labelled
  with the sharer that sent the type 7, whom MLS authenticates; a first sharer the bundle names
  cannot be verified and is ignored. It keeps the
  row's `T` as its tag, so it can be reported like a live message. It is never unread and never a
  mention, and it never replaces a row the device holds at that seq: a live or restored copy, or a
  deletion or removal, always wins.

  After the last entry, the device removes each edit it stored whose message, by the same author and
  with a lower `seq`, it neither shows nor keeps waiting for its sender's list or attestation. The
  edit counts as dropped. An edit kept for a waiting message goes when that message is then not
  stored. If a later bundle brings the message without the edit, the message shows
  its first text, and the gap at the edit's `seq` is the only sign of the edit.

  A fingerprint row with no kept entry and nothing held at its seq is missing, but only inside the
  seq range of the entries of its own group. A bundle may span several groups of the channel, and
  each group is judged against its own range, never against another group's. Each run of missing
  rows is one gap. The timeline shows each gap as a marker.

## Vectors

`vectors/envelope.json` (eight envelopes: CBOR bytes, length, commitment; the sixth a type-7
history envelope with two parts, the seventh a type-8 opt-in (Part C wave 4) and the eighth a
type 0 with a body of 16 000 bytes, which every decoder accepts), `vectors/franking.json`
(three tags under a fixed instance key) and `vectors/attachment.json` (four attachments: the stored
bytes, `blob_id`, and for one the sealed thumbnail). An implementation conforms when it reproduces
`cbor`, `commitment` and `tag` for every case and `stored`, `blob_id`, `thumb` and both openings for
every attachment, and rejects: the wrong element count; an unknown `type`; `msg_id` or `k_f` of the
wrong length; non-minimal CBOR or trailing bytes; an attachment that is not a nine-element array; an
envelope of type 1 to 6 without `reply_to` or with attachments or previews; a type 7 or 8 that breaks
its rule (§ History envelopes); and any limit exceeded (`body` over 16 000 bytes for type 0 or over
4 000 for type 1, over 32
bytes for type 3/4 unless it is one custom emoji token of at most 68, non-empty for type 2/5/6, over 160 bytes for type 7 or over 3 for type 8; more
than 10 attachments; more than 2 previews; `mime` or `name` over 255 bytes; `url` over 2 048 bytes;
`title` over 256 bytes; `description` over 1 024 bytes; a preview `image` over 16 384 bytes; a
`thumb` over 8 192 bytes).

`vectors/envelope.json` also carries a `rejects` array: each entry is well-formed deterministic
CBOR that a conforming decoder must nevertheless refuse, with the `error` code it must refuse it
with. It holds sixteen cases: a delete tombstone with a non-empty body, `mime` at 256, `thumb` at
8 193, eleven attachments, three previews, a preview `url` at 2 049, `title` at 257, `description` at
1 025, a preview `image` at 16 385, an attachment `name` at 256 and a message `body` at 16 001 — each
refused with `E_ENVELOPE_LIMIT` — and an edit with no `reply_to`, a reaction carrying an attachment,
an attachment of eight elements, a history envelope with a `reply_to` and a history opt-in that is
neither `on` nor `off`, each refused with `E_ENVELOPE_SHAPE`. Wire 9 adds three avatar records (a
body over 1 024 bytes, a padded body, a `reply_to`). Wire 10 adds a reaction add of one custom
emoji token to the cases, and four reaction rejects: a body of 69 bytes (`E_ENVELOPE_LIMIT`), a
token with upper-case hex, a token with a one-byte name and an empty body (`E_ENVELOPE_SHAPE`).

`vectors/envelope.json` also carries `sender_limits`, the sender rule as
`[sender_kind, type, body_len, accepted]` rows (`sender_kind` 0 a member, 1 a Bot; `accepted` 1 or
0): a member's type 0 at 4 000 (accepted) and 4 001 (refused), a Bot's type 0 at 16 000 (accepted)
and 16 001 (refused), and a Bot's type 1 at 4 001 (refused). An implementation conforms when its
sender rule answers each row; `sender_kind` there is the kind the receiver trusts (on a live row the
credential and the attestation together).

`vectors/attachment.json` carries a `rejects` array too: six stored blobs or thumbnails a receiver
must refuse, each with its code — a `blob_id` that does not match (`E_BLOB_HASH`); a flipped tag
bit, a file sealed under the thumbnail AAD, a `size` that disagrees, a thumbnail sealed under the
file's own nonce and stored bytes shorter than the tag (`E_BLOB_OPEN`).

`vectors/assets.json` (wire 8) carries `binding_kind4`, a kind-4 `dilla_binding`; `records`, three
signed asset records, each with its `community_id`, the `dsk_seed` that signs it, `record_cbor`,
`signing_bytes` and `sig`, and each `asset_id` derived from its `community_id` and `blob_id`; `envelopes`, one per op 0 to 3 (the snapshot a full part of 48 records),
as unpadded `cbor`; `plays`, a play (class 3) and a stop (class 4); `sound_blob`, a canonical clip
sealed under `"dilla sound v1"` with its `key`, `nonce`, `stored` bytes and `blob_id`; and the two
MLS `authenticated_data` strings. An implementation conforms when it verifies every `sig` over its
`signing_bytes`, decodes every envelope and play, opens the sound blob, and refuses each entry of
its `rejects` array with the entry's `error`: `E_ASSET_STRUCTURE` (a `v` of 2, op 4, an
`asset_id`, `blob_id` or `sig` of the wrong length, an extra element in the envelope, a record or a
request, a non-minimal `v`), `E_ASSET_META` (an empty name, 25 scalar values, 24 scalar values after
NFC but 97 raw bytes, a control character, a 33-byte icon, `duration_ms` 0 or 10 001, `format` 1),
`E_ASSET_KIND` (asset kind 4), `E_ASSET_SNAPSHOT` (49 records, 65 parts, part 1 of 1) and
`E_PLAY_STRUCTURE` (a play with a null `asset_id`, a stop with one, a `v` of 2); `target` names the
decoder, `envelope` or `play`, or `record` for the receiver's `asset_id` check under the entry's
`community_id` (`E_ASSET_STRUCTURE`: an `asset_id` derived from another blob).

Wire 10 adds to `vectors/assets.json` two kind-3 records (a still emoji named `party_blob` and an
animated one with a still part), an emoji picture blob sealed under `"dilla emoji v1"` (which must
not open under the icon's `aad`), and three `E_ASSET_META` rejects: an emoji named `a`, an emoji
of 129 × 128 and a JPEG emoji. The `E_ASSET_KIND` reject is a record of asset kind 4. It adds the
call-state payload: `aad_call_state_mls`, one `call_states` entry (a 1080p60 screen share, class 6),
which decodes and re-encodes to its `cbor`, and seven `E_CALL_STATE_STRUCTURE` rejects of `target`
`call_state`: a `v` of 2, kind 2 in six elements, a 15-byte `stream`, a height of 8641 and of 0,
241 fps and seven elements. The watched set (kind 2) adds one `call_states` entry (a device
watching two screen shares) and six more rejects: kind 3 in six elements, 17 streams, a stream
named twice, streams out of order, a 15-byte stream and a watched set of five elements. The line (kind 3) adds two `call_states` entries
(a line of two rows and one of 640 bytes) and seven rejects: kind 4, an empty text, a text of white
space only, one of invisible characters only, a text of 641 bytes, a text with a NUL and a 15-byte `line`.

## Error codes

`E_ENVELOPE_SHAPE`, `E_ENVELOPE_TYPE`, `E_ENVELOPE_LIMIT`, `E_FRANK_MISMATCH`, `E_BLOB_HASH`, `E_BLOB_OPEN`,
and wire 8's receiver codes `E_ASSET_STRUCTURE`, `E_ASSET_META`, `E_ASSET_KIND`, `E_ASSET_SNAPSHOT`
and `E_PLAY_STRUCTURE`, and wire 10's `E_CALL_STATE_STRUCTURE`, which name a dropped message in
diagnostics and are never sent to the instance.
