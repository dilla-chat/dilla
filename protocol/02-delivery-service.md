# 02 — Delivery service

## Roles

The instance acts as the MLS Delivery Service (RFC 9750 §5) for every group it hosts:

1. **KeyPackage directory**: stores KeyPackages per device, serves one on request, consumes
   ordinary packages on use, never consumes the last-resort package. It stores a package only if
   its credential names the publishing session's `device_id` and `user_id` and its leaf's
   `signature_key` is the device's **registered key** (the `dsk_pub` it registered with
   `POST /v1/accounts` or `POST /v1/devices`, the key its sessions are established under); a
   package for another device is `403 E_FORBIDDEN`, any other mismatch `422 E_COMMIT_INVALID`
   (`rule = "key_package"`), and nothing of the request is stored. The credential's `kind` must
   fit the publishing account (the **credential-kind rule**, below), and the leaf must pass the
   **leaf rule** (below). A provisional session's one `pairing` package is left out of both. A
   package has at least **seven days** left when it is published, else `422 E_COMMIT_INVALID`
   (`rule = "key_package"`). `keypackages_remaining` in `ready` and `GET /v1/keypackages` count only
   those with seven days left, so that a device tops up in time; one is served until 25 hours before
   its end.

   **Leaf rule.** The instance takes only a leaf that every client would take (`03-identity.md`
   § Leaf validation). The credential's signatures verify under the leaf's key; it names the device,
   its user and the tier the device registered with; its `UMK_pub`, `SSK_pub` and `sig_umk_ssk` are
   the account's. In the user's newest signed device list the first entry for the `device_id` is
   unrevoked and carries the device's key and tier, and the user's list history is no longer than a
   client reads (1,024 versions, 4 MiB). It is asked at the same places as the credential-kind rule,
   with the same refusals, and of an outstanding `Add`, which goes void when its KeyPackage does not
   pass. A question the instance cannot answer (a failed read) refuses for now and voids nothing.
   A published KeyPackage reaches the DS before the list that names its device: it is refused only by a
   list that names the device otherwise. A resync is refused by any list that does not name the device
   as it is, and passes while its user has none (and for a device in use that an old list left out,
   invariant 9). In a commit replayed by a heal, a resync
   passes also when its device was revoked or left out of the list, its history grew or its account
   was deleted since: the list describes now, and the instance removes such a device's leaf itself.

   **Credential-kind rule.** A leaf credential's `kind` (`03-identity.md` § Credential) is signed by
   its own user's SSK, so it is the account's claim, not a fact. The DS binds it to the account
   (`users.kind`) wherever a new leaf reaches it: a published KeyPackage, a directory package
   before the DS spends it on its own `Add` (one that fails is deleted, as an unbound one is), every
   `Add` a commit applies (invariant 4), the leaf an external commit creates (invariant 5's joiner
   and a resync), the one leaf a group is registered with, every leaf of a reseeded tree and the
   joiner of a replayed resync (heal). A **human** account (`kind 0`) presents only a human-kind
   credential; a **Bot** account (`kind 1`) presents exactly the credential its installation
   verified (`10-community-bot.md`), which enrolment verified as Bot-kind. A credential whose kind
   does not decode, or that names no account of the instance, fails closed. The refusal is the
   entry point's own (`422 E_COMMIT_INVALID` with its rule: `key_package`, `add_key_package`,
   `external_joiner`; `400 E_INVALID_REQUEST` at registration). Clients still never trust a
   sender's credential `kind` alone: a sender is shown as a Bot only when the server's member row
   is of account kind 1 as well, and from wire 4 a client's core also judges every leaf's kind
   against the instance-signed account-kind attestation (`03` § Account kind attestation).
2. **Sequencer**: accepts exactly one Commit per epoch per group and totally orders handshake and
   application messages per group (`seq`, a per-group unsigned counter starting at 1).
3. **GroupInfo and tree store**: keeps the latest committer-signed GroupInfo (without the ratchet
   tree) and the ratchet tree it maintains itself from the handshake stream.
4. **External sender**: issues Add and Remove proposals bound to the permission system, and
   `GroupContextExtensions` proposals only for its own key rotation.
5. **Structural validator**: maintains an MLS `PublicGroup` per group (the public state: tree,
   epoch, extensions, leaf credentials) and validates every Proposal, Commit and GroupInfo
   structurally before accepting it. It never holds a group secret and cannot decrypt.

## Device sessions

Every endpoint in this document requires a **device session**. A device session is issued to a
`(user_id, device_id)` pair only against a live proof of possession of that device's `DSK_priv`.

1. `POST /v1/devices/{device_id}/sessions/challenge` — no authentication. The instance answers
   `201 [nonce(bstr 32), expires(uint)]`. The nonce is 32 CSPRNG bytes, single use, 60-second TTL,
   held in memory, deleted on read. The answer is identical for an unknown `device_id`.
2. `POST /v1/devices/{device_id}/sessions` — body
   `[nonce(bstr 32), purpose(uint), sig(bstr 64), registration(array)|credential(bstr)|null, login(bstr|null)]`, where

   ```
   sig = Ed25519(DSK_priv,
           "dilla session v1"    ; 16 bytes UTF-8
        || instance_id           ; 16 bytes
        || device_id             ; 16 bytes
        || nonce                 ; 32 bytes
        || purpose)              ; 1 byte: 0 session, 1 renew, 2 provisional
   ```

   The instance answers
   `201 [token(tstr), scope(uint), user_id(bstr 16), device_id(bstr 16), expires(uint), idle_expires(uint), generation(uint)]`.
   The establish body is at most 8192 bytes. `login`, when present, is an enrolment assertion
   (`09` § Auth ceremonies) sent as the token's UTF-8 bytes in a bstr. Element 3 must then be
   `[device_id(bstr 16), dsk_pub(bstr 32), tier(uint 0|1), signer_tier(uint 0|1), credential(bstr, 1 to 2048 bytes)]`;
   without `login`, element 3 is ignored whatever its type. For a device with no row, the array's
   `device_id` must match the path, both tiers must be `browser` (the `03` pairing ceremony is the
   native path), and `sig` must verify under its `dsk_pub`. The assertion is spent after these
   checks and before the list, cap and rate checks: a refusal after the spend needs a fresh login.
   Its user must be active and have published a device list. The new unverified row stores the
   opaque credential and receives a `pending` session. An unlisted row expires 24 hours after
   creation, revoking its pending sessions. A registration is never refused while the user has an
   unlisted live row: at 8 live devices, or past 3 live rows created in the last hour (a live first
   device included; revoked and expired rows do not count), it revokes the oldest unlisted live
   row, whatever its age, with its sessions and gateway connections, and is admitted. Only 8 live
   devices that the newest list all names refuse, with `403 E_FORBIDDEN`. At registration the
   instance cannot tell the owner from a holder of the password alone (the recovery key that tells
   them apart is used after registration), so a per-user refusal a password holder could keep
   saturated would lock the owner's recovery out; instead the owner's new row is exposed only
   between its registration and the list `PUT` that names it, and each replacement costs a host
   login, metered per source address by the auth ceremonies' `login` bucket, and an establish,
   metered per source address and per `device_id`. `POST /v1/devices` applies the same cap, rate
   and expiry but never evicts: past the cap it refuses `403 E_FORBIDDEN` and past the rate
   `429 E_RATE_LIMITED`, because its enrolled caller pays no host login and can free a slot itself,
   and an evicting route would let a stolen enrolled session replace the owner's new row at will.
   For the same reason the key-less `DELETE /v1/devices/{device_id}` refuses (`409`) an unlisted
   row younger than 10 minutes unless the caller's session is that device's own, and
   `DELETE /v1/devices/{device_id}/sessions` refuses (`409`) another device's sessions of such a
   row; both spend the device session's write bucket.
3. The **token** is 32 bytes from the platform CSPRNG, base64url without padding, stored only as
   `SHA-256(token)`. It is sent as `Authorization: Bearer <token>` on HTTP and in the gateway's
   `IDENTIFY` frame. There is no cookie and therefore no CSRF surface on `/v1`.
4. **Scope** is `0 enrolled`, `1 pending`, `2 provisional`. An establish with `login` is `pending`;
   purpose 2 is `provisional`, after the same list is read: an unlisted row past its 24 hours is
   revoked and answers `401 E_UNAUTHENTICATED` whatever the purpose, and a browser row that was
   never verified, under a user with a list (what assertion registration creates), is refused
   purpose 2 with `401`, since `03` pairing is the native path. Otherwise the newest list
   verified against `users.ssk_pub` decides:
   no list or an unrevoked entry naming the device's `device_id` and `dsk_pub` together gives
   `enrolled`; any other device, one whose key a list entry names under another `device_id`
   included, is unlisted and gets `pending`. Wherever the instance asks whether a device is listed
   (the scope, the 24-hour expiry, the cap's replacement, the key-less `DELETE /v1/devices/{id}`
   and invariant 4) it compares this pair. A stored list that no longer verifies or decodes
   gives `503 E_UNAVAILABLE`, as a verifier or instance fault does (only an absent list is "no
   list"): the instance verified it when it stored it, so the fault is the instance's. No session is
   issued meanwhile, and the answer comes only after the device's key was proved. Scope is fixed
   at mint: a pending device becomes enrolled by establishing again after a list names it.
   `enrolled` reaches every endpoint subject to ordinary ACL; `pending` reaches only its own two
   backup reads (`06-backup-archive.md`), its own device-list GET and PUT, and the session routes
   needing no session. Other routes answer `403 E_FORBIDDEN`, and the gateway's `IDENTIFY` with a
   pending or provisional session's token, sent in the frame, as a bearer or through a ticket, is
   refused like a token that does not resolve (`E_UNAUTHENTICATED`, close `4003`), as is a
   `RESUME` whose session token is one (`invalid_session`). `provisional` reaches only
   KeyPackage publication for one `pairing` group and that group's Welcome and handshakes;
   outside them the answer is `E_PROVISIONAL_OUTSIDE_PAIRING`.
5. **Lifetime** is a sliding 30 days for `native` devices and 7 days with a 12-hour idle window for
   `browser` devices, renewed by `purpose = 1`. At most **8** live sessions exist per device; the
   oldest is evicted.
6. **Revocation.** The instance verifies every list published with
   `PUT /v1/users/{user_id}/device-list` before storing it: `blob` is the six-element signed list of
   `03-identity.md` § Device list, whose `version`, `prev_hash` and `sig_ssk` must equal the body's
   `version`, `prev_hash` and `ssk_signature` (`400 E_INVALID_REQUEST`); its signature must verify
   under `users.ssk_pub` and it must name the publishing user (`400 E_INVALID_REQUEST`); its
   `version` must be the stored newest's plus one with `prev_hash = SHA-256` of the newest's blob,
   or `1` with 32 zero bytes when none is stored (`409 E_INVALID_REQUEST`). It must name each
   `device_id` once. Unless all it changes is to set `revoked_at` of entries the newest list has, it
   must also give the user's own devices the tier they registered with, and leave room in the history
   for one list per live device: the history then ends at 1,000 versions and 3 MiB. Each of these is
   `400 E_INVALID_REQUEST`. Accepting a list that
   revokes a device of the publishing user MUST mark the device revoked and delete its session rows
   in the transaction that stores the list, then close its gateway connections and propose its
   `Remove` in every group it holds a leaf in; the publishing device may revoke itself. Entries for
   another user's devices are ignored. Setting `users.disabled_at` does the same for every device of
   that user. Every instance process that
   serves the gateway also re-reads each ready connection's session row once per
   `gateway.heartbeat_interval`, and closes a connection whose session no longer resolves (deleted,
   pruned or past its expiry) with close `4004 session_revoked`, which is not resumable. A session
   deleted by a process that holds no handle on the gateway (the `dillad admin` command line) thus
   ends its live connections within one heartbeat interval, not instantly. A store that cannot
   answer is not a revocation: the connection stays and the next tick asks again.
7. The sole exception to the proof rule above is `POST /v1/accounts`, which creates the device and
   its first session in the same transaction: the device's key is the one being registered, so there
   is no prior key to prove possession of. Every later session for that device goes through the
   challenge. `POST /v1/devices` proves the key it registers the way item 2's registration does:
   its body carries a nonce from item 1's challenge for the new `device_id` and `sig` over item 2's
   preimage with purpose `0`, by the `dsk_pub` being registered (`403 E_FORBIDDEN` otherwise; the
   nonce is spent either way). Both device creation routes refuse a `dsk_pub` that a live device of
   the same user already holds (`409 E_INVALID_REQUEST`), so a stolen session can register no row
   under a key it does not hold, and no row shares another's listing.
   A `device_id` is unique across the instance: `POST /v1/accounts`, `POST /v1/devices`, and
   assertion registration refuse a device id already held by another user with
   `409 E_INVALID_REQUEST`, even if that row is no longer listed.
8. A session whose account owes a second factor (`09` § Second factors), whatever its scope,
   reaches only `09`'s `F` and `P` routes (each still within its own scope); every other route,
   the `E or V` ones included, answers `403 E_FACTOR_REQUIRED`, and the gateway refuses it as it
   refuses a `pending` session (close 4003).

Refusals: `401 E_UNAUTHENTICATED` for an absent, replayed or expired nonce, a bad signature, an
unknown device without a registration assertion, a revoked device, an unknown or spent assertion, or a user
with no list on registration; `400 E_INVALID_REQUEST` for a malformed registration array or a tier
other than `browser`, unless the device's own registered key signed the request; `401 E_ACCOUNT_DELETED`, after the
signature has verified under that key and only then, when the account was deleted, except for a device that was revoked
before the deletion (`E_UNAUTHENTICATED`, as for any revoked device) and for a Bot's device; `403 E_FORBIDDEN` for a disabled account or a
cap of entirely listed devices; `429 E_RATE_LIMITED` per source address and per `device_id` (the
per-user enrolment rate replaces a row and never refuses); `503 E_UNAVAILABLE` for a list the
instance cannot verify, whatever the cause; `500 E_INTERNAL` for a failing database. A client signs
the device out on the `401` only, so an instance never answers it for a fault of its own.

## API

Every `/v1` request and response body is deterministic CBOR, a fixed-position array, served and
accepted as `Content-Type: application/cbor`; MLS objects are `bstr`. Path identifiers are 32
lowercase hex characters (`^[0-9a-f]{32}$`). All endpoints require a device session
(`§ Device sessions`).

| Method and path | Auth | Request | Response | Errors |
|---|---|---|---|---|
| `POST /v1/groups` | E | `[group_id(bstr16), binding(bstr), group_info(bstr), ratchet_tree(bstr)]` | `201 [group_id, next_seq]` | `E_BINDING_INVALID`, `E_MODE_READABLE`, `E_GROUP_EXISTS`, `E_FORBIDDEN`, `E_INVALID_REQUEST` |
| `GET /v1/groups/{id}/info` | E | — | `[epoch, group_info, tree_hash, next_seq]` | `E_NOT_FOUND` |
| `GET /v1/groups/{id}/tree` | E | — | `[epoch, ratchet_tree, tree_hash]` | `E_NOT_FOUND` |
| `GET /v1/groups/{id}/handshakes?from=&limit=` | E | — | `[[seq, epoch, kind, sender, blob]]` | `E_NOT_FOUND`, `E_PRUNED` |
| `POST /v1/groups/{id}/commit` | E | `[epoch, commit(bstr), group_info(bstr), welcomes([[device_id(bstr16), blob(bstr)]]), ratchet_tree(bstr\|null)]` | `[seq, epoch]` | `E_COMMIT_CONFLICT`, `E_COMMIT_REQUIRED`, `E_COMMIT_INVALID`, `E_GROUP_CLOSED`, `E_FORBIDDEN`, `E_LEAF_NOT_CURRENT`, `E_INVALID_REQUEST`, `E_RATE_LIMITED` |
| `POST /v1/groups/{id}/proposal` | E | `[epoch, proposal(bstr)]` | `[seq]` | `E_COMMIT_INVALID`, `E_FORBIDDEN`, `E_INVALID_REQUEST`, `E_REMOVE_PENDING` |
| `POST /v1/groups/{id}/message` | E | `[epoch, private_message(bstr), class(uint)]` (§ Upload class) | `[seq, franking_tag(bstr32), recv_ts]` | `E_COMMIT_REQUIRED`, `E_LEAF_NOT_CURRENT`, `E_TOO_LARGE`, `E_COMMITMENT_INVALID`, `E_FORBIDDEN`, `E_RATE_LIMITED`, `E_INVALID_REQUEST`, `E_NOT_FOUND` |
| `POST /v1/groups/{id}/resync` | E | `[external_commit(bstr), group_info(bstr)]` | `[seq, epoch]` | `E_COMMIT_INVALID`, `E_GROUP_CLOSED`, `E_FORBIDDEN`, `E_REMOVE_PENDING` (freeze-exempt, invariant 5) |
| `POST /v1/groups/{id}/fork-report` | E | `[epoch, seq, reason(tstr)]` | `202 []` | `E_NOT_FOUND` |
| `POST /v1/keypackages` | E or V | `[packages([bstr]), last_resort(bstr\|null)]` | `201 [count]` | `E_COMMIT_INVALID`, `E_TOO_LARGE` |
| `GET /v1/keypackages` | E | — | `200 [ordinary_active_count(uint), has_current_fallback(uint 0\|1)]` | `E_FORBIDDEN` (a Bot session: it reads its installation-scoped inventory instead) |
| `GET /v1/devices/{device_id}/keypackage` | E | — | `[blob, last_resort(uint), kp_ref(bstr)]` | `E_NOT_FOUND`, `E_KEYPACKAGES_EXHAUSTED`, `E_RATE_LIMITED` |
| `GET /v1/groups/{id}/messages?from=&limit=` | E | — | `[[seq, epoch, uploader_device, blob\|null, commitment\|null, franking_tag, recv_ts, deleted(uint), class(uint\|null)]]` | `E_PRUNED` |
| `GET /v1/groups/{id}/heal` | E | — | `[epoch, next_seq, generation, need_from_seq]` | `E_NOT_FOUND` |
| `GET /v1/groups/{id}/heal-state` | E | — | `[epoch, next_seq, generation, need_from_seq, needs_heal(uint)]` | `E_NOT_FOUND`; `needs_heal` is 0 or 1 and reports the restored epoch-unknown marker to an enrolled current member |
| `POST /v1/groups/{id}/heal` | E | `[group_info(bstr), tail([[seq,epoch,kind,sender,blob]]), ratchet_tree(bstr\|null)]` | `[epoch, next_seq]` | `E_COMMIT_INVALID`, `E_FORBIDDEN`, `E_REMOVE_PENDING` |
| `GET /v1/welcomes?after=&limit=` | E or V | — | `[[welcome_id, group_id, epoch, commit_seq, blob, ratchet_tree, tree_hash]]` | — |
| `DELETE /v1/welcomes/{welcome_id}` | E or V | — | `204` | `E_NOT_FOUND` |
| `DELETE /v1/groups/{id}/messages/{seq}` | E | — | `204` | `E_NOT_FOUND`, `E_NOT_UPLOADER` |
| `POST /v1/groups/{id}/cursor` | E | `[last_seq, last_epoch]` | `204` | `E_NOT_FOUND` |
| `GET /v1/groups/{id}/proposals` | E | — | `[[ref, kind, target_leaf\|null, blob, void(uint)]]` | `E_NOT_FOUND` |

Two rules the table encodes: a Welcome is **fetched without being consumed** — the `DELETE` is what
marks it delivered, because `StagedWelcome::new_from_welcome` consumes the key material even when
the client then fails — and the Welcome response carries the ratchet tree **as of the welcoming
epoch**, because dilla Welcomes carry no tree and the live tree has moved on.

`DELETE /v1/groups/{id}/messages/{seq}` is member-only: a caller whose device is not a current member of the group is `404 E_NOT_FOUND`, the answer every member-only group route gives, so the route tells no device outside the group whether it exists. A member that is not the uploading user is then `403 E_NOT_UPLOADER`; any member device of the uploading user may delete. A `seq` the group holds no message at is `404 E_NOT_FOUND`. A message that retention has pruned is decided the same way from its fingerprint row (§ Retention), and is `404 E_NOT_FOUND` when it has none or when its uploading user is no longer known; its delete has no row to change, answers `204` and fans the same frame. An accepted delete of a message that is not pruned keeps the row's `seq`, `epoch`, `uploader_device`, `commitment`, `franking_tag` and `recv_ts`, drops its ciphertext and answers `204`. An accepted delete fans `message.deleted [seq, deleted_at]` (op 21) to every member device of the group, the deleting device included, with replay. A repeated delete is `204` and fans the frame again, pruned or not.

The `group_id`, `epoch` and `tree_hash` served with a Welcome (on `GET /v1/welcomes` and in the
`mls.welcome` frame) are the instance's own: the group the commit was uploaded to, the epoch the
instance's public group reached by merging that commit, and the hash of that public group's tree
after the merge. The committer supplies only `[device_id, blob]` per Welcome and cannot choose them.
A joining client verifies the Welcome's group context against all three before it joins
(`01-groups.md`, client join rule 5).

A commit's `welcomes` are addressed: each `device_id` must be a device the commit's own applied Add
proposals add, and a commit that addresses a Welcome to any other device is refused with
`E_COMMIT_INVALID` and `rule = "welcome_addressee"` — otherwise any committer could queue opaque
blobs to arbitrary devices, telling each the id and epoch of a group it was never added to. A commit
carries at most 256 Welcomes (`01`'s `MAX_ADDS`); more is `E_INVALID_REQUEST`. The instance answers
membership and the epoch from the path, the session and the head of the body before it reads the
rest, and a device has one commit upload in flight at a time (`E_RATE_LIMITED` for a second).

A `POST /v1/groups` that registers the `text` group of a channel with more eligible users than the
creator is followed by the instance's Add proposals for their devices (`01-groups.md`, "Joining":
creating a private channel), at most 256 per commit. The instance issues them only **after** the
`201` has been written: the registrant never waits for them, and no `mls.handshake` carrying one
of them, and no `mls.commit_needed` asking the creator to commit them, is sent before the answer
that tells the creator the group exists. The answer and the frames travel on different connections,
so a client can still read a frame for a group whose `201` it has not yet read; it holds such a
frame until the registration's answer arrives rather than discarding it.

`commitment` in the `GET /v1/groups/{id}/messages` items is the stored value of `C`, read by the DS
from `private_message.authenticated_data` at upload time; it is not a separate client-supplied
field.

`GET /v1/instance` and `GET /v1/instance/limits` are dillad's own surface, not the delivery
service's — `02` freezes with "DS API v1" at the end of W5 while the instance document must stay
editable — and are defined in `protocol/09-http-api.md`'s `## Instance` section instead.

## Gateway frames

Every frame is the deterministic-CBOR fixed-position array

```
frame = [ op, n, group_id, payload ]
  op       ; uint, the opcode below. The dotted names are documentation labels only.
  n        ; uint. S→C: the per-session replay sequence, starting at 1; 0 means the frame is
           ;   not replayable. C→S: the client's correlation id, echoed in ERROR; 0 = no reply.
  group_id ; bstr 16, or null when the frame is not group-scoped.
  payload  ; array, fixed positions, shape determined by op.
```

Two counters exist and are never conflated: the per-group delivery-service **`seq`**, which is
durable and appears inside payloads, and the per-session replay **`n`**, which lives only in memory
and only in element 1.

### Connecting

A client opens the gateway with an HTTP/1.1 WebSocket upgrade, `GET /gateway`, on the instance's
own origin, and offers the subprotocol `dilla.v1`; the instance echoes `dilla.v1` and never any
other value. Messages are binary and carry one frame each; compression is not negotiated.

The connection's session is, in this order: the `session_token` of `identify` when it is not
empty; else the upgrade's `Authorization: Bearer <token>`; else a **gateway ticket**. A client that
cannot set request headers (a browser's `WebSocket`) mints a ticket with `POST /v1/gateway/ticket`
(`09-http-api.md` § Sessions endpoints: single use, valid 30 seconds), offers it as a second
subprotocol beside the first — `new WebSocket(url, ["dilla.v1", "dilla.ticket.<ticket>"])` — and
sends `identify` with an empty `session_token`. The upgrade spends the ticket whether or not the
connection then identifies, and the ticket is never echoed, so the credential does not appear in
the response.

**The supervised Bot's socket.** When dillad runs the bundled Bot (`[bot]` in `dilla.toml`), it also
listens on a Unix socket, `<bot.socket_dir>/gateway.sock` (default `/run/dillad/bot/gateway.sock`;
the directory is mode 0750 and the socket 0660, both dillad's with the Bot user's group). There is no
network form of it. A connection is accepted only from the process dillad's keeper started, by its
`SO_PEERCRED` pid and uid (the Bot's user; dillad's own with `dev_same_user`); any other peer is
closed before a byte is read. The socket serves the same `GET /gateway` upgrade and, beside it, only
the HTTP routes the Bot calls before its gateway connection exists: `GET /v1/instance` and
`/v1/instance/limits`, the session ceremony (`POST /v1/devices/{device_id}/sessions/challenge` and
`…/sessions`) and `POST /v1/sessions/negotiate`, its own device list (`GET` and `PUT
/v1/users/{user_id}/device-list`), and its enrollment (`GET /v1/bot-runtime/installations`, also with `removed=1`, `…/claim`,
`…/enroll`, `…/credential`, `…/status`). Every other path is `404` there; every other route the Bot
calls is a request frame on its gateway connection. There are two differences on the upgrade: the session is the upgrade's
`Authorization: Bearer` and must be a managed Bot session, and the first `identify` of each Bot start
carries in `session_token` the launch token dillad gave that start on its descriptor 3 (32 bytes,
base64url without padding). The token is spent by the first `identify` that binds, compared in
constant time; later `identify` and `resume` frames of the same start carry an empty
`session_token`, and are refused until the token was spent. A spent token, a token of an earlier
start, or a person's session is `E_UNAUTHENTICATED` and close 4003.

An upgrade whose `Origin` header names a host other than the request's `Host` (compared with the
port, case-insensitively) and matches none of the instance's `http.trusted_origins` (default
`dilla://app`; an entry with a scheme matches the origin's scheme too) is refused with `403`; a request without `Origin` is not refused on this rule. A
client served by the instance from its own origin therefore needs no configuration.

### Control (0–15) — `group_id = null`, `n = 0`

Two exceptions to the heading, and only two. `ready` (3) and `resumed` (4) are replayable and
carry `n ≠ 0`: a resumed connection whose `resumed` frame was dropped has no record of the replay
window it was given, and `ready`'s per-group digest is what a client with a refused resume heals
from. `commit_ack` (12) is group-scoped and carries a `group_id`; it is the one client opcode that
does.

| op | label | dir | payload |
|---|---|---|---|
| 0 | `hello` | S→C | `[wire_versions([uint]), e2ee_versions([uint]), media_versions([uint]), heartbeat_ms(uint), max_frame_bytes(uint), instance_id(bstr 16), generation(uint), backoff_ms(uint), backoff_jitter_ms(uint)]` — `backoff_ms` and `backoff_jitter_ms` are invariant 7's back-off window: a device that is not sent `mls.commit_needed` waits `backoff_ms + random(0..backoff_jitter_ms)` before volunteering a commit. `wire_versions` is `[8]`: wire 8 (the server assets group) is the only wire, with no compatibility with older ones (`07` § Versions). An `identify` that offers nothing at or above 8 gets `E_UPGRADE_REQUIRED` and close 4006. `hello` keeps exactly these nine elements on wire 8: a wire-7 desktop decodes it strictly, and must reach its version check to offer "Update dilla". The class table of § Upload class is advertised only in `GET /v1/instance` (`09` § Instance). A client still tolerates a tenth array element and ignores it |
| 1 | `identify` | C→S | `[session_token(tstr), wire_version(uint), e2ee_version(uint), media_version(uint), caps(uint)]` — each version is one the `hello` offered; any other, wire version 1 included, is an `error` naming `E_VERSION` and close 4006 (`version_unsupported`), except a wire version older than every one offered, which is an `error` naming `E_UPGRADE_REQUIRED` and close 4006 whose reason is that code (wire 8, no older clients) |
| 2 | `resume` | C→S | `[session_token(tstr), resume_token(bstr 32), generation(uint), last_n(uint)]` |
| 3 | `ready` | S→C | `[device_id(bstr 16), user_id(bstr 16), generation(uint), resume_token(bstr 32), wire_version(uint), e2ee_version(uint), media_version(uint), keypackages_remaining(uint), groups([[group_id(bstr 16), epoch(uint), last_seq(uint), proposals_outstanding(uint)]]), boot_id(bstr 16)]` — `boot_id` is random per dillad process and never persisted: a client that wrote a request and lost the socket does not write a mutation again on a ready with another `boot_id`, `generation` or instance id (the process that took it, and its replay record, is gone), and treats the outcome as unknown. `epoch` and `last_seq` are the device's own acknowledged cursor for the group (`POST …/cursor`; `0, 0` before the first), not the group head |
| 4 | `resumed` | S→C | `[replayed_from(uint), replayed_to(uint), resume_token(bstr 32)]` — the token rotates on every `resumed`, so the frame that announces a resume also issues the credential for the next one; a client that keeps the token from `ready` after resuming is refused |
| 5 | `invalid_session` | S→C | `[resumable(uint), reason(tstr)]` |
| 6 | `heartbeat` | C→S | `[last_n(uint), active(uint)]` |
| 7 | `heartbeat_ack` | S→C | `[server_ts(uint)]` |
| 8 | `reconnect` | S→C | `[reason(tstr), after_ms(uint)]` |
| 9 | `error` | S→C | `[cid(uint), code(tstr), detail(tstr)]` |
| 10 | `subscribe` | C→S | `[group_ids([bstr 16])]` |
| 11 | `unsubscribe` | C→S | `[group_ids([bstr 16])]` |
| 12 | `commit_ack` | C→S | `[round(uint)]`, `group_id` set — the acknowledgement invariant 7 counts lost rounds against |
| 13 | `account_changed` | S→C | `[kind(uint), version(uint)]` — after a committed `PUT` of a backup kind `3`–`7` (`09` § Backups), to every connection of the user's other devices, never the writing device's. Kind `255` is no backup: how the account signs in changed, `version` is the id of the change (0 when the operator reset the password, which the instance finds at its next tick, `09` § Admin), and the device reads `GET /v1/auth/factors` (`09` § Second factors). Kind `1` is no backup write either (a `PUT` of the state object, backup kind 1, never sends op 13): the user's own device list changed; after an accepted `PUT /v1/users/{user_id}/device-list` of the user's own list it goes to the user's other devices as `[1, list_version]`, and a device reads its own list (`03` § Device list) and then the backup index (`06` § Archive, "A new own device") only when `list_version` is newer than the list it holds and than one it already read for that version; a read that failed is made again at the version's next nudge. An older client takes kind `1` as any backup kind and reads the backup index, which is harmless. Not replayed and not persisted: a device that was not connected reads `GET /v1/backups/index` after its next `ready` and fetches each kind whose version is newer than its own. An older client ignores it (an unknown opcode with any payload) |

On a successful resume, the server sends the new `resumed` frame before the
replayed frames. If the requested durable acknowledgement is `last_n`, its range
is `replayed_from = last_n + 1` through `replayed_to`, inclusive, and the new
`resumed` has `n = replayed_to + 1`. An empty replay range has
`replayed_from = replayed_to + 1`. The client treats this initial `resumed` as a
barrier: it records the rotated token but does not acknowledge that frame's `n`
until every preceding replay entry has been durably handled. Replay entries
arrive in increasing, contiguous order within the announced range; live entries
start after the barrier. A missing entry or inconsistent range requires fresh
identification and authoritative catch-up, not an acknowledgement across the gap.
The instance refuses a resume (`invalid_session`, `resumable = 0`) whose `last_n` is below the ring's
floor, and also one whose `last_n` is below the highest `n` the ring dropped unacknowledged (by its
frame, byte or age bound): when the whole gap aged out the ring is empty, and an accepted resume would
replay nothing. The client then identifies and heals from `ready`'s per-group digest and the
`?from=` catch-up routes; a Bot runtime connection is sent a fresh snapshot (§ Bot runtime). Frames
the client acknowledged with a heartbeat's `last_n` and the ring then dropped never cause a refusal.
An older `ready` or `resumed` encountered inside the replay range is a historical
control entry: it does not replace the newly rotated token or begin another replay
window. This ordering also permits a connection interrupted during replay to use
the new token with its last durable acknowledgement.

### Delivery service (16–31) — `group_id` set

| op | label | `n` | payload |
|---|---|---|---|
| 16 | `mls.handshake` | ≠ 0 | `[seq(uint), epoch(uint), kind(uint), sender(uint\|null), blob(bstr)]` |
| 17 | `mls.commit_needed` | 0 | `[epoch(uint), proposal_refs([bstr]), deadline_ms(uint), round(uint)]` |
| 18 | `mls.epoch_changed` | ≠ 0 | `[epoch(uint), seq(uint)]` |
| 19 | `message.ct` | ≠ 0 | `[seq(uint), epoch(uint), uploader_device(bstr 16), blob(bstr), franking_tag(bstr 32), recv_ts(uint), class(uint\|null)]` |
| 20 | `mls.welcome` | ≠ 0 | `[welcome_id(uint), epoch(uint), commit_seq(uint), blob(bstr), ratchet_tree(bstr), tree_hash(bstr 32)]` |
| 21 | `message.deleted` | ≠ 0 | `[seq(uint), deleted_at(uint)]` |
| 22 | `history_wanted` | 0 | `[request_id(bstr 16), channel_id(bstr 16), joiner_user(bstr 16), joiner_device(bstr 16), join_epoch(uint)]` — S→C, the one frame of this range with `group_id = null`. Not replayed and not persisted |
| 23 | `files_removed` | ≠ 0 | `[revision(uint)]` — S→C, never to a Bot's connection |

`mls.commit_needed` carries `deadline_ms` **relative to the moment the frame is handed to the
connection's writer**; the instance re-bases it at that moment and the client starts its timer on
receipt. It is `n = 0` and therefore never replayed: an election that was decided while the client
was away is stale by definition, and the instance re-elects.

`message.ct` is fanned out to **every** member device including the uploader's, so the per-group
`seq` stream is dense on every device.

`history_wanted` (Part C wave 4) follows the commit that added a device to the text group of a
community text channel, a DM or a group DM when that commit raised a history request for it (`09`
§ History): the request is written **in the commit's transaction**, so a commit that fails raises
nothing and a request never outlives a refused commit. A request is raised only for a device the
commit adds that was not a current member before it (a resync, a heal or a re-sent `Add` of a
device that already held a leaf adds nobody), of a person who did not already have the channel (no
other device of theirs held a leaf before, and their membership is newer than the group, unless it
is a sibling device of a membership that already raised one), who is not a Bot and holds
`view_channel` and `read_history` there, whose device was created no later than they gained the
channel, and only when the channel's history policy is not `0`. A **returning device** (alpha.30)
is the exception to the last three of those: in a community text channel (never a DM or group DM),
a device created after the group, of a person who holds `view_channel` and `read_history`, when no
other unrevoked device of theirs held a leaf of the group before the commit, raises a request though
the person's membership is older than the group or the device. A device older than the group (a
founding member of a new channel) raises none. It is raised only while no request of that device in the
channel is dated at or after the person's membership start, so its resyncs and re-sent `Add`s raise
nothing more. At most one request exists per channel, device and membership. After the commit the frame goes to the connections of the members
who may answer — in a community channel those who hold `share_history` there, in a DM or group DM
every other participant — never to the joiner's own; it is never replayed, and a member that was
away reads `GET /v1/history/requests`. An older client ignores it (an unknown opcode).

`files_removed` says that the group's feed of file removals has reached `revision`, and nothing else: the client reads
the feed (`10` § Removing files of a message). It goes to the group after the removal is committed.

`mls.welcome` is a convenience, not the delivery: every Welcome is durably queued and served by
`GET /v1/welcomes`. The instance sends the frame only when the Welcome blob and the welcoming
epoch's ratchet tree fit the `max_frame_bytes` it advertised in `hello` — a frame above it would
close the joiner's connection rather than reach it, and a real group's tree (620 KiB at 1,500
leaves) routinely does not fit. When no `mls.welcome` arrives, a device that expects to be added —
it published KeyPackages, or it is completing a pairing — polls `GET /v1/welcomes`, whose items carry
the same tree.

### Non-E2EE and interactions (32–47) — `n ≠ 0`

| op | label | payload |
|---|---|---|
| 32 | `message.plain` | `[channel_id(bstr 16), seq(uint), sender(bstr 16), envelope(bstr), franking_tag(bstr 32), edited(uint), deleted(uint)]` |
| 33 | `interaction` | `[interaction_id(bstr 16), bot_user_id(bstr 16), kind(uint), blob(bstr)]` |

`message.plain` carries a server-readable channel's post, edit or delete (`09` § Readable
channels). It is fanned out to every live connection of every user who may view the channel and
is still a member of its community, the author's own included, so the channel's `seq` stream is
dense on every device of its audience; `group_id` is null.

### Ephemeral (48–63) — `n = 0`, never replayed, never persisted

| op | label | dir | payload |
|---|---|---|---|
| 48 | `presence` | S→C | `[user_id(bstr 16), status(uint), since_ts(uint), status_msg(tstr)]` |
| 49 | `typing` | S→C | `[channel_id(bstr 16), user_id(bstr 16), device_id(bstr 16), typing(uint 0\|1), expires_ts(uint)]` |
| 50 | `voice_state` | S→C | `[user_id(bstr 16), device_id(bstr 16), call_id(bstr 16), flags(uint)]` |
| 51 | `typing_set` | C→S | `[channel_id(bstr 16), typing(uint 0\|1)]` |
| 52 | `voice_self` | C→S | `[call_id(bstr 16), flags(uint 0..3)]` |
| 53 | `call_ring` | S→C | `[call_id(bstr 16), channel_id(bstr 16), user_id(bstr 16), state(uint 0..2), expires_ts(uint)]` |
| 54 | `community_changed` | S→C | `[community_id(bstr 16)]` |
| 55 | `afk_away` | S→C | `[community_id(bstr 16), user_id(bstr 16), since_ts(uint)]` |
| 56 | `app_build` | S→C, wire ≥5, **retired** (`dillad` no longer sends it) | `[entry(tstr)]` |
| 57 | `presence_activity` | C→S, wire ≥5 | `[]` |
| 58 | `call_stats` | C→S, wire ≥5 | `[call_id(bstr 16), report(array)]` |
| 59 | `request` | C→S, wire 6 | `[id(uint), method(tstr), route(tstr), body(bstr), idem(bstr 1..64 \| null)]` |
| 60 | `response` | S→C, wire 6 | `[id(uint), status(uint 100..599), body(bstr)]` |
| 61 | `bot_catalog` | S→C, wire 6 | `[community_id(bstr 16), revision(uint), filtered_catalog(array), publication(bstr \| null)]` |
| 62 | `bot_reply` | S→C, wire 6, `n ≠ 0` when ringed, `n = 0` over the reply budget | `[request_id(bstr 16), seq(uint), sealed(bstr), final(uint 0\|1)]` |
| 63 | `bot_state_changed` | S→C, wire 6 | `[scope_kind(uint 0..2), scope_id(bstr 16), revision(uint)]` |

`bot_reply` (Bot v2) is the one exception to this range's heading: it is replayable and carries
`n ≠ 0`, except a reply over the reply budget below, which carries `n = 0`; a client accepts
both for op 62. It is one sealed answer of the community Bot to a command, delivered to the one device
that sent the command (`10` § Sealed request, § Reply and § State hints); `final` is 1 on the
last answer. A connection of that device that is suspended in the resume window when the answer
arrives holds it in its replay ring, and it is replayed on resume like any replayable frame. Its
ring entry expires two minutes after it was added (the spec's offline reply drop) or at the ring's
own TTL when that is sooner; eviction stays oldest-first, so with the instance's ring TTL (also two
minutes) the two bounds coincide and the replay range stays contiguous. No other frame reaches a
suspended connection, and nothing is held for a connection closed with a non-resumable code.
Replies have their own ring budget, 16 frames and 272 KiB of encoded frames per connection (one
request's 256 KiB sealed allowance plus framing), apart from the ring's
own bounds, so replies never push another frame out of the ring. A reply that does not fit that
budget is sent to a live connection unringed, with `n = 0` (so the replay sequence keeps no hole),
and is not held for a suspended one. The answer is opaque to the instance.

`bot_state_changed` is a content-free hint that the community Bot's state for one scope changed:
kind 0 the receiving user's own state in one community, whose `scope_id` is that **community** (the
user is the connection's own; sent to that user's live connections), 1 a Bot channel (to the
connections subscribed to its group), 2 the call in a voice channel, whose `scope_id` is the voice
channel (to the call group's online devices). Every scope's revision is counted within one
community, so a user's revision in one community says nothing about another's. It carries exactly
those three elements. It is never replayed: a client that missed one compares revisions at connect
sync (`GET /v1/bot/revisions`, whose entries are the same three elements).

`bot_catalog` carries a community's Bot command catalog to one member after the Bot publishes a
changed one or a new command key (`10` § Command catalog). Each connected member receives exactly
one, holding only the commands that member may use and the Bot's command-key publication (null
before the Bot publishes one); its elements 2 and 3 are `GET /v1/communities/{community}/bot/catalog`'s
elements 1 and 2 at `revision`. The fan-out runs after the commit, off the Bot's request. A member with no live connection receives nothing and compares revisions
at connect sync (`GET /v1/bot/revisions`, then the catalog GET when behind). The frame is not
replayed.

`request` and `response` are the socket request shim (Bot v2): a `request` is dispatched to the
HTTP handler its route names on the instance's socket-only route table, with the connection's own
session (resolved again on every request: a revoked session's next request is `401`), its client
address and the route's own rate limits and body cap; `response` answers its `id` with the HTTP
status and body, in any order. Requests of one connection run concurrently, as HTTP requests do:
the only order is the order a client writes them, and a client that needs one applied before
another waits for the first answer. A connection has at most 64 requests and 32 MiB of request plus
response body in flight; over either the answer is `429 E_BUSY` at once. The byte budget may be
overshot by at most one in-flight frame read (a request frame is read whole before it is admitted)
and one body answered from the replay record. An admitted request frame does not spend the
connection's inbound frame allowance (the bucket that closes a connection with 4008 when a client floods it);
the 64 in flight, the byte budget and the route's own rate limit bound it instead. That covers the cheap
answers the dispatcher gives without running a handler: `426` for a connection not on wire 8, `400` for a
malformed route or body, `404` for a route that is not on the socket table, and the guard's `401`. None of
them is charged to that allowance, and at most 64 of them can be in flight at once. A frame the instance
refuses before admitting it (`E_BUSY`, no dispatcher, shutting down) is charged to the allowance. A request frame may be
larger than `max_frame_bytes`, up to 16 MiB of body (a larger one is `E_FRAME_LIMIT` and closes the
connection); a response over its route's cap is `E_FRAME_LIMIT`. A dispatch runs at most 60 s.
Neither frame is replayed: a client re-sends an unanswered request after a reconnect. A non-GET
request with an `idem` is answered from the instance's record of (device, idem) for five minutes,
so a retry of a recorded request is not run again. The record is a best effort, not exactly-once:
a handler that ran and answered `5xx`, or whose answer the byte budget refused, can run again on a
retry, and the routes' own ids (`msg_id`, `request_id`) remain the dedupe. The record is consulted only after the route's session, scope,
factor, Bot and rate checks pass for the retry itself, an `idem` reused for a different request is
`409`, a duplicate of a request still running waits for its answer (`503 E_UNAVAILABLE` past the
60 s), and an answer that asks the client to come back is not recorded, so the retry runs: `401`, `426`,
`429` (a route's rate refusal, or `E_BUSY`) and every `5xx`.

**Retired (2026-11-26).** `app_build` was the web build entry of a served browser client. `dillad` serves no browser client any more, so it sends no `app_build` in `ready`/`resumed`; a client that receives one, well-formed or not, ignores it (`09` § Web client and content manifest). Frames
56–58 never consume replay numbers or appear in the replay ring.

`presence_activity` contains no client identity, input details or timestamp. It is accepted only
on a ready wire-5 human enrolled session, revalidated from the connection's stored token hash,
with no factor debt or revocation. It shares one allowance per device per five seconds with the
HTTP activity route, across sockets and reconnects. Duplicate input is silently coalesced. The
allowance cache admits at most 8192 devices in a five-second window and refuses excess work
without refreshing presence. No activity is queued for reconnect. Heartbeat's legacy `active`
field is ignored for presence; current clients send zero. Wire 5 starts Idle until real input;
legacy connections retain their initial Online behavior. Ten minutes without accepted input
means Idle; DND and invisible choices retain precedence. A Bot sends no activity: an account
with a live Bot connection is Online, unless its choice is Idle, DND or invisible. The desktop
client reports activity for input anywhere on the computer, and while the account is in a call,
at most once per 30 seconds from that probe. AFK voice admission/speech/activity
and away-roster rules are unchanged.

`call_stats` carries the existing six-element report from `09` § Call stats, with payload at most
1 KiB. The current connection supplies identity and session authority. Processing uses eight
workers and at most 128 device slots globally (running slots included), one running and one
replaceable latest sample per device. Malformed/oversized frames are rejected before admission;
coalesced, congested, expired (older than ten seconds) or cancelled samples are discarded. A
worker has a two-second processing budget. Disconnect cancels queued/running work; each queued
sample revalidates the current bearer session and the shared acceptance service rechecks the
live call, current leaf, view/connect permissions, barred-device state and protocol authority.
Only accepted reports spend the same atomic five-second device allowance used by HTTP. A
reserved device cannot run another acceptance concurrently. No sample is persisted or replayed.
Clients send at most one current sample every ten seconds, drop when WebSocket bufferedAmount
exceeds 64 KiB, and drop the sample if the ready wire-5 path is unavailable. The current web
app has no HTTP fallback for activity or coarse stats; an ambiguous send is never repeated. The page keeps only one pending stats read or
worker request, and its local UI measurements retain their independent cadence.

Presence status values are `0` Offline, `1` Online, `2` Idle and `3` Do Not Disturb.
Invisible is an account choice, exposed to other members as Offline. The frame is sent only to
current members of a shared community and to the account's own devices. A fresh connection reads
the authenticated community presence snapshot; ephemeral frames are never replayed.

All ephemeral frames have `n=0` and `group_id=null`; a client may put a `cid` only in the
frame header, never in the payload. The server accepts `typing_set` only from a member currently
allowed to view that channel, with at most one update per `(device,channel)` every 3 seconds and
at most 64 active typing channels per device. It holds typing for 10 seconds, advertises the
server expiry as `expires_ts`, and checks the channel's current audience both at dispatch and
fan-out. It never persists or replays typing. Unknown, hidden or no-longer-viewable channels
return `E_NOT_FOUND`; malformed ids, element counts and flags return `E_FRAME_SHAPE`; throttling
returns `E_RATE_LIMITED`. A malicious member's invalid typing is dropped for that sender and
does not disconnect an honest recipient. `voice_self` requires membership in the live call and
its channel's current audience; otherwise it returns `E_NOT_FOUND` without revealing existence.
Its flag bit 0 is self-mute and bit 1 is self-deaf; the server maps them to bits 1 and 2 of
server-sourced `voice_state`, combined with the room state. Membership in the live call means
the instance's SFU lists the device in the call's room, which can be later than the client's own
join; a `voice_self` sent before then is refused and not kept. A client therefore keeps its last
`voice_self` per call and sends it again while its own `voice_state` for that call lacks those
self bits, at most 3 times per join, and sends one made while offline once after it reconnects.

`voice_state` is produced by the instance alone, from what its SFU reports about a call's room
(`09` § Voice), and goes to every device of every user who may view the call's channel — for a DM
or group DM, its participants. `call_id` is the call's id. `flags` is a bit set:

| bit | name | set while |
|---|---|---|
| 0 | `in_call` | the device is in the call's room |
| 1 | `self_mute` | the device's own mute state from `voice_self` |
| 2 | `self_deaf` | the device's own deafen state from `voice_self` |
| 3 | `video` | the device publishes a camera track |
| 4 | `screen` | the device publishes a screen-share track |

`flags` 0 means the device has left the call; when a call ends, every device still in it is sent
one. Every other bit is reserved and 0. The SFU's reports can arrive late or not at all, so
`voice_state` is advisory: it never decides who may join or publish.

A client that shows who is in voice reads the snapshot first (`GET /v1/channels/{id}/call` or
`GET /v1/communities/{id}/calls`, `09` § Voice) and then applies, in arrival order, the
`voice_state` frames it received while the read was in flight. A frame for a device the snapshot
does not list adds it; a frame with `flags` 0 removes it. Ops 50 and 52 are otherwise unchanged.

`call_ring` is how a DM or group-DM call rings the other participants (`09` § Voice, "Ringing").
The instance alone sends it; it is never persisted or replayed, and `group_id` is null and `n` 0.
`state` is:

| state | meaning | `user_id` |
|---|---|---|
| 1 | ringing | the caller |
| 0 | ring over: answered by one of the recipient's devices, declined by the recipient, the call ended, or 30 seconds passed | the caller |
| 2 | declined: sent to every device of the caller | the participant who declined |

`expires_ts` is the unix second at which the ring ends: `now + 30` when the ring starts, repeated
unchanged in that ring's state 0 and state 2 frames. It is a second on the instance's clock and
the ring's identity (the decline echoes it); a client never compares it with its own clock, and
times a ring's 30 seconds from the arrival of its state 1, which the instance sends once, as the
ring starts. A start that **opens** a call (`201`) on a DM
or group DM rings every other participant who has no device in the call, sending state 1 to each
of that user's online devices; a `200` start of a live call rings no one, and there is at most one
ring per (call, user). A user's ring stops (state 0 to every device of that user) at the first of:
a device of that user is admitted to the call's room, the call ends, 30 seconds pass on the
instance clock, or the user declines (`POST /v1/calls/{call_id}/decline`). A caller whose device
leaves an otherwise empty room ends the call, which stops every ring.

The instance rings a given (caller user, recipient user) pair at most once per 15 seconds and at
most 20 times per rolling hour, across all channels. A start beyond the bound still opens the call
but sends that recipient no `call_ring`. The bound is keyed by the pair only, never by the
recipient alone, so no third party can spend a recipient's budget and silence honest callers.

A client's decoder refuses a malformed `call_ring`, or one whose `state` is above 2, as
`E_FRAME_SHAPE` and drops it without disconnecting. Sent by a client, any op 53 is `E_FRAME_TYPE`
at the instance, as every S→C opcode is.

`community_changed` tells the members of a community that its structure changed. The instance
sends it, after the change commits, to every live connection of every member of the community
when a channel of it is created, updated or deleted (`09` § Channels) and when the community is
patched (`09` § Communities). It is also sent after a member joins, leaves, is kicked or is
banned; after a role is created, changed, deleted, granted or revoked; after a channel overwrite is
put or deleted; after a member's display name, status message or bio changed; after a community
asset reference is confirmed, edited or deleted (`09` § Server assets); and after a community
is deleted (to its members at that moment). The user a leave, kick or ban removed is sent it once,
after the commit, to every live connection; a ban of a non-member sends nothing to that user. No one else is sent it. It names the
community and nothing else: a client that lists the community reads its channels and members
again through the routes that check its permissions, and may wait a moment so that a burst of
changes costs one read. It is never persisted or replayed, so a client also reads the lists on
`ready`. A client's decoder refuses a `community_changed` of any other shape as `E_FRAME_SHAPE`
and drops it without disconnecting; it ignores one for a community it does not list. Sent by a
client, any op 54 is `E_FRAME_TYPE` at the instance.

Profile-caused hints coalesce over a fixed 10-second window per community, shared by all editors
and all their devices: any number of admitted edits in that window sends one `community_changed`
to each live connection of each current member. Each editor may trigger hints for at most six
changed profile edits per rolling minute, across devices; further edits still save but send no
hint until budget becomes available. Only communities the editor still belongs to at delivery
are notified. A member whose presence choice is Invisible sends no profile hint, including when
they become Invisible during the window; their changes appear at co-members' next normal
member-list read. A no-op profile PATCH sends nothing.

`afk_away` keeps a community's away roster current (`09` § Voice, the AFK channel). A member who
is away is listed under the community's AFK channel and has no voice connection: no device of that
user is in any call. `since_ts` is the unix second the member became away in that community, or `0`
when the member is no longer away there. The instance sends it, after the stored roster changed, to
every live connection of every user who may view the community's AFK channel, and only when a row
was actually set or cleared: marking a member who is already away, or clearing one who is not,
sends nothing. It is never persisted or replayed, so a client reads the roster from
`GET /v1/communities/{id}/afk` (its fifth element) on `ready` and whenever it reads the community
again. The instance may serve that read before a change it announces while the read is in flight,
so a client keeps each `afk_away` it receives during the read and applies them, in the order
received, to the roster of the NEWEST read once that read lands (a set no newer than the `since`
held for that member is stale and ignored). When no read is in flight and the client already holds
a roster, a frame applies straight to that roster. With no read in flight and no roster yet, it
drops the frame, since its next read is served later. A client's decoder refuses an `afk_away` of
any other shape as `E_FRAME_SHAPE` and drops it without disconnecting; it ignores one for a
community it does not list. A client that predates op 55 ignores it as an unknown
server-to-client opcode in this range. Sent by a client, any op 55 is `E_FRAME_TYPE` at the
instance.

### Bot runtime (64–79) — wire 6, sequenced in the Bot connection's ring

| op | label | dir | payload |
|---|---|---|---|
| 64 | `bot_command` | S→C, Bot runtime connection only, `n ≠ 0` | `[request_id(bstr 16), community_id(bstr 16), user_id(bstr 16), device_id(bstr 16), sealed(bstr)]` |
| 65 | `bot_event` | S→C, Bot runtime connection only, `n ≠ 0` live, `n = 0` inside a cold-start snapshot | `[kind(uint), payload(array)]` |
| 66 | `bot_webhook` | S→C, the Bot runtime's live connection only, always `n = 0` | `[delivery_id(bstr 16), webhook_id(bstr 16), community_id(bstr 16), channel_id(bstr 16), display_name(tstr), avatar_id(bstr 32)\|null, text(tstr), allow_everyone(uint 0\|1)]` |
| 67 | `bot_webhook_ack` | C→S, from the Bot runtime connection the `bot_webhook` went to, `n = 0` | `[delivery_id(bstr 16), status(uint)]` |

Both reach only the Bot runtime's own connection (a session bound to the community's installation, on
the installation's device), never a human connection, and both are sequenced in that connection's
replay ring. A Bot whose socket dropped resumes from its last acknowledged `n` and is replayed the
gap in order, commands and events interleaved as they were sent. A frame for a Bot connection that
is parked in the resume window is held in its ring for the resume; one that arrives while a resume
or a cold-start snapshot is in progress is sent right after it. The Bot connection has its own ring
and writer queue (4096 frames and 16 MiB, 1024 frames and 8 MiB by default); every user connection
keeps its own budget unchanged.

`bot_command` carries a member's sealed command; `user_id` and `device_id` are the sending
connection's authenticated session. The `bot_command` frames a Bot connection still held when it was
replaced or dropped (not acknowledged, or waiting behind a snapshot or resume), and those relayed while
the device has no connection but its last one dropped within the resume window, are carried to the
device's next identify and follow its snapshot. At most 64 are carried per Bot device, and at most 8 per
sending device, the oldest going first, and each expires with the ring TTL. A connection closed as revoked
(4004, or 4003) carries nothing and opens no such window. With no Bot runtime connection, live, parked
or inside that window, the sender is answered `503 E_BOT_OFFLINE`; an unanswered command is retried by
the client with the same `request_id`. A carried command can reach the Bot twice; the Bot answers a
redelivered seal from what it answered before and never runs it again.

`bot_event` is the Bot's event feed. Everything in it is about the installation's own community, and
it is emitted only after the change committed. The kinds:

| kind | label | payload |
|---|---|---|
| 1 | `device_list` | `[user_id, push(bstr)]`: `push` is a `device_list_push` body (`10` § Helper payloads, op 24), the user's account key, its certificate over the self-signing key, and the whole signed list history from version 1, at most 1024 rows. Sent for a current member of the community only: when the list changes, when the user joins, and in the snapshot. |
| 2 | `member` | `[community_id, user_id, joined(uint 0\|1), role_ids(array of bstr 16)]`: a join or a change of the member's roles is `joined = 1` with the current role ids; a leave, kick or ban is `joined = 0` with no roles. |
| 3 | `role` | `[community_id, role_id, [allow(uint), deny(uint), position(uint)], deleted(uint 0\|1)]` |
| 4 | `channel_group` | `[community_id, channel_id, group_id, epoch(uint)]`: a committed epoch of a Bot channel's text group, or of a call group the Bot's device is a member of |
| 5 | `bot_channel` | `[community_id, channel_id, marked(uint 0\|1)]` |
| 6 | `snapshot_begin` | `[community_id]` |
| 7 | `snapshot_end` | `[community_id]` |
| 8 | `community` | `[community_id, owner_user_id]`: the owner, who holds every permission |
| 9 | `channel_overwrites` | `[community_id, channel_id, [[target_kind(uint 0 @everyone, 1 role, 2 member), target_id, allow(uint), deny(uint)]…], deleted(uint 0\|1)]`: the permission overwrites of a Bot channel or a voice channel, and of no other channel, so the Bot authorises a sealed command in its channel as the instance resolves it. Sent when the overwrites change and when a channel becomes a Bot or voice channel; `deleted = 1` (no entries) when it is deleted or stops being one. A member entry may name somebody who left, whose denies stand when they join again (`09` § Roles); nobody but a member holds any permission. |
| 10 | `member_timeout` | `[community_id, user_id, until_unix(uint) \| 0]`: a member's timeout end, `0` once cleared. The Bot refuses a timed-out member's commands (not its sealed reads) until then. It stands through a leave: nothing is sent about somebody who left, and a change made meanwhile is sent when they join again. |
| 11 | `voice_moderation` | `[community_id, event_id(bstr 16), actor, target, action(uint 1..6), channel_id, to_channel_id(bstr 16)\|null, at(uint unix s)]`: one voice moderation action (`09` § Voice moderation), from the instance's event table: action 1 mute, 2 unmute, 3 deafen, 4 undeafen, 5 move, 6 disconnect; `channel_id` is all zero for the community-wide mute and deafen; `to_channel_id` is set for a move only. Ids and the action only, never a name or content. Sent live after each action, the events after the last one the Bot was told of, and replayed in the snapshot, so an action taken while the Bot was offline still reaches it. The Bot seals each into a voice moderation case (`10` § App surfaces on sealed commands) and de-duplicates by `event_id`. |
| 12 | `release` | `[community_id, channel_id, event(uint 0 published, 1 running), kind(uint 0 server, 1 desktop), tag(tstr), title(tstr), body(tstr)]`: one post the Bot owes the community's releases channel (`10` § Release posts). Sent for a pending post only: live whenever the community's pending posts change (one queued, a verified feed arriving, a post confirmed) and again in every snapshot, until the Bot confirms it, as posted or as given up, with `POST /v1/bot-runtime/communities/{community}/release-posts`, so the same post can arrive many times and the Bot posts it once, under an operation id over `(community_id, channel_id, tag, event)`. A published post is sent only while the instance's verified feed lists its tag, with the feed's title and body; a running post waits while the published post of the same channel and tag is pending, and carries an empty title and body when the feed does not list its tag. Only the community's live releases channel is named. The payload stays within 192 KiB (a body is at most 64 KiB); a larger one is left out and logged. |

A Bot that does not know a kind (one that predates it) refuses the event, acknowledges it and skips it, and goes on
with the frames behind it: a new kind never stalls an older Bot.

On a Bot identify (not a resume) the instance streams a cold-start snapshot: `snapshot_begin`, then
the device list of every member, every member, every role, the owner, every Bot channel and the
`channel_group` of each Bot channel's open text group and of each open call group the Bot's device is
in, the `channel_overwrites` of every Bot and voice channel, the `member_timeout` of every timed-out
member and the community's `voice_moderation` events of the last 30 days (at most the newest 200, oldest first), every
pending `release` post the Bot should post now (oldest first), then `snapshot_end`. It is one pass per Bot start, never per command or on a timer. The body frames are
sent with `n = 0` and are not ringed; `snapshot_end` is ringed. A Bot connection may resume only from
an `n` at or above its `snapshot_end`: a drop before it is answered `invalid_session` on resume, and
the Bot's next identify streams a fresh snapshot. Live commands and events that arrive while the
snapshot streams follow `snapshot_end`. A device list whose push would exceed 1 MiB, or whose history
exceeds 1024 versions, is left out and counted (`dilla_bot_feed_skipped_total`).

The Bot reads a `bot_event` of up to 1 MiB plus its framing, whatever `max_frame_bytes` its `hello`
named; every other frame stays within `max_frame_bytes`. It acknowledges a ringed `bot_event` only once
it has applied it, and every ringed frame after it only after that, so its last acknowledged `n` (the
heartbeat's and a resume's `last_n`) never runs ahead of what it applied. It buffers a snapshot's body
and applies the whole snapshot once `snapshot_end` arrives, acknowledging only `snapshot_end`. A
Bot connection's `bot_webhook_ack` is not charged to the inbound frame bucket (as an admitted `request`
is not); a person's connection's is.

`bot_webhook` and `bot_webhook_ack` carry an incoming webhook POST (`10` § Webhooks); they are the
exception to this section's heading and are never sequenced. `bot_webhook` goes only to a Bot runtime
connection that is live: not parked in the resume window, not mid-resume and not streaming its
cold-start snapshot. With none, nothing is sent and the POST is answered `503`, so the text sits in no
ring and a resume can never replay it into a second post. The POST waits (2 s at most) for the
`bot_webhook_ack` whose `delivery_id` matches, from the connection the frame went to: `status` 0 means
the Bot posted it, any other value that it did not. An ack from any other connection, for a
`delivery_id` that is not waiting, or a second ack for one, is ignored; a human connection's op 67 is
ignored too. The waiting deliveries are an in-memory table of at most 1024 entries, and at most 32 for
one Bot device, each dropped when its POST answers; past either cap, or when the Bot connection's writer
queue would pass half its frames or bytes, nothing is sent and the POST is answered `503`. `avatar_id`
names the sender's avatar as the instance fetched and re-encoded it (`10` § Webhooks), never the
sender's URL. An op 67 whose payload is not a 16-byte `delivery_id` and a uint `status`, or whose
`n` is not 0, is `E_FRAME_SHAPE`. Delivery is at least once from the sender's side: an ack lost after
the Bot posted makes the POST a `503`, and a sender that retries posts the text again.

Opcodes 68–127 are reserved for future `wire_version`s; 128 and above are never used. An opcode
outside the negotiated `wire_version` is a hard error (`E_FRAME_TYPE`) for the instance, never ignored. A
client ignores a server-to-client opcode it does not know; the Bot does not, so none is sent to it. A frame of
the wrong element count for its opcode is `E_FRAME_SHAPE`; a frame that fails the deterministic
decoder is `E_FRAME_CBOR`; a frame over `max_frame_bytes` is `E_FRAME_LIMIT`. A client frame whose
opcode is not group-scoped but that carries a non-null `group_id` is `E_FRAME_SHAPE`, and so is a
group-scoped client frame whose `group_id` is null — the second rule is what stops `commit_ack`
being silently dropped rather than refused.

### Close codes (RFC 6455 private range)

| code | name | resumable |
|---|---|---|
| 4000 | `unknown_error` | yes |
| 4001 | `not_identified` | no |
| 4002 | `decode_error` | no |
| 4003 | `unauthenticated` | no |
| 4004 | `session_revoked` | no |
| 4006 | `version_unsupported` | no |
| 4007 | `invalid_n` | no |
| 4008 | `rate_limited` | yes |
| 4009 | `session_timeout` | no |
| 4010 | `going_away` | yes |
| 4100 | `client_hello_timeout` | — |
| 4101 | `client_heartbeat_timeout` | — |
| 4102 | `client_undecodable` | — |
| 4109 | `client_too_large` | — |

Codes 4100–4199 are reserved for closes initiated by a client. An instance never sends one and
attaches no meaning to one it receives: a browser cannot close a socket with 1002 or 1009
(`WebSocket.close` accepts only 1000 and 3000–4999), so a client that gives up on a connection
names its reason here. The instance's own codes stay in 4000–4099.

A structured failure is sent as an `error` frame **before** the close, because the close reason is
capped at 123 bytes.

### Handshake records

`kind` is a uint with exactly three values: **0 proposal, 1 commit, 2 external_commit**. A Welcome
is not a handshake — it has its own wire format, its own frame and its own endpoints.

`sender` is the **leaf index** (uint) of the sending member, or **null** when the sender is the
instance's external sender. An instance additionally records the sending `device_id` beside the
handshake, resolved through its own member table; that record is not on the wire.

### Upload class

An application message upload names its **upload class**, the third element of
`POST /v1/groups/{id}/message`: **0** for a post (envelope type 0) and **1** for anything else
(types 1–6: an edit, a delete, a reaction or a pin, which receivers fold). The instance cannot
read the envelope, so the class is what lets it enforce a channel's posting rules on end-to-end
encrypted messages without throttling the folds. It stores the class with the message and relays
it as the 9th element of a `GET /v1/groups/{id}/messages` row and the 7th of `message.ct`, `null`
for a row a two-element legacy upload stored before wire version 2. A class other than the uint 0
to 6 (a null third element included), or a body of any length but 3, is `400 E_INVALID_REQUEST`:
the two-element body is refused, and so is every other length. A client reads a row of eight
elements and a `message.ct` of six, from an instance before the class, as carrying a null class; a
class other than 0, 1 or null is a shape error (`E_FRAME_SHAPE` for the frame).
Class **2** is a history envelope (Part C wave 4, envelope type 7, `06` § History bundle): since
migration 00061 (wire 7) the store admits it and a wire-7 client reads it, and the route takes it
from the device holding a **live claim** on a history request in the group's channel (`09` §
History). Only a text group of a live text channel, DM or group DM takes one, never from a bot nor
from a member under a timeout. The uploader must be able to answer the channel's requests:
`share_history` (and `view_channel`) in a community channel, participation in a DM or group DM;
and this device must be the claimant of a request in the channel whose claim has not lapsed.
Anything else is `403 E_FORBIDDEN`. A class-2 upload is never checked for `send_messages` nor
slowed and never raises the slow-mode mark. Its size, the bytes of the `private_message` the
instance stores, spends the claim's daily volume (`history.share_bytes_per_day`, `09` § History):
past it, `429 E_RATE_LIMITED` with `retry_after_ms` until the sharer's oldest counted claim in
the channel is a day old, and nothing is stored or spent. Its fingerprint row carries the class,
and the history fingerprint route leaves it out (`09` § History).

The host's two rules apply to text groups of community channels only; direct messages, group DMs
and call groups are unchecked. They are decided under the group's lock, after the current-leaf
check and before the message is stored:

- A class-0 upload needs `send_messages` in the channel (`09` § Permissions), else
  `403 E_FORBIDDEN`.
- A class-0 upload within the channel's `slowmode_seconds` of the user's last class-0 upload into
  any text group of the channel, from any of their devices, is `429 E_RATE_LIMITED` with
  `retry_after_ms` the time left, unless the user holds `bypass_slowmode`, which exempts slow mode
  only, never the `send_messages` rule above. The instance keeps the
  time of that last post as a durable mark per channel and user, raised by every accepted class-0
  upload and by nothing else, so a deleted message still counts, and so does one retention has
  since removed.

A class-1 upload is never checked for `send_messages` nor slowed. Whatever the class, an upload
into the text group of a community channel that has been deleted is `403 E_FORBIDDEN`, and an
upload into a closed group of any kind (a deleted channel's, or one a mode change or a restore
replaced) is `404 E_NOT_FOUND`, as for a group that does not exist, before the freeze and the
current-leaf check. A commit to a closed group, member or external, is `409 E_GROUP_CLOSED`: after
the membership answer a non-member gets (`403 E_LEAF_NOT_CURRENT` on `POST /commit`; `404
E_NOT_FOUND` on `POST /resync` for a device the ACL does not admit) and before the epoch check, and
again under the group lock, so a commit that loses the race with the close gets it too.

Receivers drop a row whose class disagrees with its decrypted type (`04` § Semantics).

**Classes 3, 4 and 5 (wire 8).** Class **3** is a sound play and class **4** a sound stop, the play
payload of `04` § Play payload, each an MLS application message in the `call` group of a community
voice call. Class **5** is an asset message, the asset envelope of `04` § Asset envelope, in a
community's `assets` group (`01` § The assets group). Migration 00067 lets the store hold them. Each
group kind takes these classes:

| class | meaning | groups that take it |
|---|---|---|
| 0, 1, 2 | as above | `text`, and `pairing` unchecked as before |
| 3 | sound play | `call` of a community voice channel only |
| 4 | sound stop | `call` of a community voice channel only |
| 5 | asset message | `assets` only |
| 6 | call state (wire 10) | every `call` group: a community voice channel's, a DM's, a group DM's |

Any other class in a group of a given kind, and a class 3 or 4 in the call of a DM or group DM, is
`403 E_FORBIDDEN`; so a class 0, 1 or 2 into a `call` group is refused too (no client sends one).
`pairing` groups keep taking classes 0 to 2 unchecked, because device pairing sends application
messages in them. The same table is `GET /v1/instance`'s `upload_classes`
(`09` § Instance); `hello` does not carry it. Every upload of class 3 or 4 carries the MLS `authenticated_data` `"dilla play
v1"`, every upload of class 5 `"dilla asset v1"` and every upload of class 6 `"dilla call state
v1"` (`04`), in place of a franking commitment: invariant 8's 32-byte rule applies to classes 0 to
2, and the instance holds an upload of class 3 to 6 to its fixed string instead (`422
E_COMMITMENT_INVALID` otherwise), so no class passes for another. Such a message is never franked
for a report.

The instance reads no content of these classes. It decides them under the group's lock, after the
current-leaf check, and stores and relays nothing it refuses:

- **Class 3**, in this order: the uploader is not a Bot; the uploader's user holds `use_soundboard`
  in the call's voice channel, overwrites applied (`09` § Permissions); the user is not server
  muted, not server deafened (`09` § Voice moderation) and not under a timeout, a failed read of
  these failing closed. Any failure of these is `403 E_FORBIDDEN`. Then the user's last accepted
  class-3 upload in this call, from any of their devices, must be at least **3 s** old; otherwise
  `429 E_RATE_LIMITED` with `retry_after_ms` the time left. The mark is per call and user, held in
  memory beside the call, and raised only by an accepted, stored class-3 upload; replacing a playing
  sound is a new play and counts.
- **Class 4**: the uploader is not a Bot. A stop is free of the cooldown and of the mute, deafen and
  timeout rules (stopping is always allowed); a per-user limiter of 10 stops per 10 s answers
  `429 E_RATE_LIMITED` past it.
- **Class 5**: the group is an assets group; the uploader is not a Bot and not under a timeout
  (`403 E_FORBIDDEN`); a per-user limiter of 60 messages a minute answers `429 E_RATE_LIMITED`
  past it. Every op of the asset envelope is class 5, wire 9's ops 4 (records request) and 5
  (records) included, and they count against the same limiter. "Manage sounds" is enforced on the reference routes (`09` § Server assets), and receivers
  bind every record to a reference (`04`), so the class needs no permission of its own.
- **Class 6** (wire 10, a call state, `04` § Call state payload): the group is the `call` group of
  a live call, of a community voice channel, a DM or a group DM; the uploader is not a Bot (`403
  E_FORBIDDEN`); its ciphertext is at most 1024 bytes (`413 E_TOO_LARGE`, before any other check);
  a per-device limiter of 4 messages per 10 s answers `429 E_RATE_LIMITED` past it, with
  `retry_after_ms`. In the call of a community voice channel the uploader's user is not under a
  timeout, a failed read failing closed: `403 E_FORBIDDEN`, the same answer as class 3's, before the
  limiter and without spending from it. The instance cannot tell a line of the call's chat, which a
  timeout must stop, from a share's quality or a watched set, so it stops all three: while in a
  timeout, a person's share shows no quality and their watching is not counted. The share itself goes
  on. A call of a DM or group DM is in no community and knows no timeout. Mute and deafen do not
  apply, since no kind is sound. All kinds share the one limiter. Whether the sender owns the stream it describes is the receivers' rule; the
  instance reads no content, so it never learns who watches or what a line says. Migration 00071
  lets the store hold it.

Class-3 and class-4 rows are stored like any call-group message and go with the call group;
receivers never play a stale one (`04` § Play payload). Receivers drop a play payload whose class
disagrees with its `op` (3 with a play, 4 with a stop).

## Invariants

Each invariant has a chaos scenario in `dilla-testkit` named after it.

1. **Registration.** A group is registered with its `dilla_binding`. The DS refuses a `text` group
   for a channel whose visibility is `invite` or `discoverable`, or whose mode is `readable`
   (`403 E_MODE_READABLE`). `call` groups exist for every voice session regardless of the channel's
   text mode. Registration is also gated on the registering session's user: a `text` or `call`
   group bound to a community channel needs that channel to be of the binding's `community_id` and
   of a kind that carries the group (a `text` group on a text channel, a `call` group on a voice
   channel) and the user to hold, in that channel (`09` § Permissions, overwrites applied),
   `view_channel` for a `text` group and `view_channel` and `connect` for a `call` group; a
   community `text` or `call` group whose target is not a live channel of that community is
   refused (`target_id` is the channel id for both kinds, `01-groups.md` § dilla_binding), and so
   is every Add to, and join of, such a group once its channel is deleted: permissions held
   community-wide never stand in for the channel's overwrites. A managed Bot registers a `text`
   group only for a Bot channel it can view (`10` § Bot channels); for any other text channel it
   is a user who may not register the group. A `text` or `call` group with no
   `community_id` (a DM or group DM) must name a live DM or group DM as its `target_id` and needs
   the user to be one of its participants (`09` § DMs). A binding that names no such target is
   `400 E_BINDING_INVALID`; a user who may not register it is `403 E_FORBIDDEN`. A channel or DM
   carries one `text` group and one `call` group (`01-groups.md` § Group kinds): a registration
   whose target already has an open group of the same kind is `409 E_GROUP_EXISTS`, decided under
   a lock on the target so two first registrations cannot both pass, with one exception, invariant
   11's re-creation: while every open group of the target is epoch-unknown, the channel owner's
   device (the community owner; any participant of a DM) may register its replacement. An
   `assets` group (kind 4, wire 8) binds the community as both `community_id` and `target_id`
   (`01` § The assets group); any device of a member of that community whose account is not a Bot
   may register it while the community has no open assets group, decided under the community lock
   (`409 E_GROUP_EXISTS` to the loser of a race), and a closed or missing one is re-created the
   same way, by any such device, not the owner's alone. `E_MODE_READABLE` never applies to kind 4.
   `pairing` and `interaction` groups are not channel groups and are not gated here. A registration adopts
   exactly one leaf, the registering device's own: the uploaded tree holds one leaf (counted in
   the tree, a leaf whose credential is no dilla identity included), whose credential names the
   session's device and user, whose `signature_key` is that device's registered key, and whose
   device is not revoked and is in its user's newest signed device list — the checks an external
   joiner's leaf passes, the ACL half being the registration gate above. Anything else is
   `400 E_INVALID_REQUEST` and nothing is stored. Every other member enters through a commit
   (invariant 4) or an external join (invariant 5). The group context's `external_senders`
   extension must be the one `01-groups.md` § External senders gives the group's kind, because the
   instance governs a group only through it (every external `Add` and `Remove` is verified against
   it): a `text` or `call` group carries exactly one entry, whose `signature_key` is this instance's
   current external-sender key (`external_sender_pub` of `GET /v1/instance`) and whose credential is
   `basic` with the identity `[1, "instance", instance_id]` of this instance; a `pairing` or
   `interaction` group carries none. Anything else is `400 E_BINDING_INVALID` and nothing is
   stored. Heal's reseed (invariant 11) adopts an uploaded tree under the same rule.
2. **Tree service.** The DS keeps a `PublicGroup` per group. Committers upload a GroupInfo
   **without** the ratchet tree; the DS serves the tree from its own `PublicGroup`, and a joiner
   MUST verify `tree_hash` in the GroupInfo against the served tree before joining.
3. **One commit per epoch.** The first valid Commit for epoch `n` wins; a later one for the same
   epoch gets `409 E_COMMIT_CONFLICT` with the winning commit and the current outstanding proposals.
4. **Commit validity.** A Commit is accepted only if: it is signed by a current leaf — the leaf of
   the device uploading it (`403 E_FORBIDDEN` otherwise) — or is a valid external commit; it
   references every outstanding non-void DS proposal (invariant 6), except that an outstanding
   non-void DS `Remove` of leaf `L` is also satisfied when the commit applies any other `Remove`
   of `L` — a member's own `Remove`, which the clause on member-originated `Remove`s below measures
   against its proposer — while `L` still holds the device the DS `Remove` recorded (OpenMLS
   commits only the later of two `Remove`s of one leaf in the committer's queue, so a committer
   holding the DS's first commits the member's; the device removed is the same). The DS deletes a
   `Remove` satisfied this way with the commit, as it does a referenced one, and never re-issues it;
   it contains no `Update` from the committer; its UpdatePath leaf node, if a member commit carries
   one, and every `Update` it applies (another member's: the DS queues none, but a client cannot leave
   out one that it holds) carry the credential that leaf holds before the commit, byte
   for byte, and that leaf's `signature_key`; an external commit by a device that already holds a
   leaf (a resync) removes that leaf — a device holds at most one leaf, read from the credentials
   of the tree before the commit — and carries the removed leaf's credential, byte for byte
   (`01-groups.md`, "Client policy for proposals from members"; a member `Update` proposal
   that changes either is refused on `POST /v1/groups/{id}/proposal` the same way, and neither is
   stored or fanned out; these refusals are `422 E_COMMIT_INVALID` with `rule = "structural"`,
   because the `PublicGroup`'s own processing refuses the message, except on an external commit,
   where the rule is the joiner's, `rule = "external_joiner"`); it applies no
   `GroupContextExtensions` proposal, by value or by reference, from any sender: a group's context
   extensions never change after creation (`01-groups.md`, "Client policy for proposals from
   members"), so its `external_senders` stays the one invariant 1 checked at registration (a
   `422 E_COMMIT_INVALID` with `rule = "structural"`, refused by the `PublicGroup`'s own processing;
   a member's standalone `GroupContextExtensions` proposal is refused on
   `POST /v1/groups/{id}/proposal` the same way, and a heal's replayed tail that carries one is
   refused with `rule = "tail"`, invariant 11); every member-originated
   `Remove` targets its proposer's
   own user (the committer's for a `Remove` the commit carries, the proposing member's for a member
   `Remove` proposal it references — how a member leaves, `01-groups.md`), the proposer being the
   sender the `PublicGroup` authenticated; every `Add` carries a leaf whose `signature_key` is the
   registered key of the device its credential names, and a
   credential whose user is eligible under the channel's
   ACL (for a community group, the same permission invariant 1 asks of a registrant, resolved
   through `09` § Permissions; for a DM or group DM, being one of its participants; for an
   `assets` group, being a member of its community whose account kind is not Bot, so a Bot's leaf
   never enters kind 4, by an `Add` or by an external commit; for any other
   group, being in it already) and whose device the
   newest signed device list the DS holds names, by its `device_id` and DSK in one unrevoked
   entry (§ Device sessions item 4); the `PublicGroup` validates
   it structurally; and the uploaded GroupInfo's epoch is `n + 1`, and its `group_id` and
   `tree_hash` are those of the group the commit merges to (`rule = "group_info"`), since that
   GroupInfo is what every device that resyncs or joins builds its external commit from until the
   next commit. Otherwise `422 E_COMMIT_INVALID`. **An `Add` that the DS has issued stays committable
   for its whole epoch**, whatever has become of its device, account, device list or access since:
   the clients hold it in their queues and cannot leave it out. For a device that may no longer be
   added the DS takes the commit, stores no Welcome, and proposes the `Remove` of the new leaf before
   it gives up the group, so invariant 5's freeze holds from the new epoch's start.
5. **Freeze.** While any DS proposal is outstanding for a group, application messages get
   `425 E_COMMIT_REQUIRED`, and external commits get `425 E_COMMIT_REQUIRED` too — **unless no member
   device is online**, in which case the external commit is accepted, the outstanding proposals are
   re-issued for the new epoch, and `mls.commit_needed` goes to the joiner. After an external
   commit that omitted DS proposals (this exception, or the resync below), the non-void ones are
   re-issued for the new epoch and the freeze stays; a DS `Remove` that a member commit satisfied
   under invariant 4 without referencing it is deleted with that commit and never re-issued. `POST /v1/groups/{id}/resync` is exempt from this freeze: an own-leaf external
   commit is how a device that has fallen out of the epoch returns, and making it wait on a
   membership commit deadlocks exactly the device that cannot act. Two guards apply: the resync is
   refused with `409 E_REMOVE_PENDING` when the resyncing device is the target of an outstanding non-void
   instance Remove, and the instance re-issues its outstanding proposals for the new epoch
   immediately afterwards. A resync's new leaf, like a joiner's, must name the uploading device and
   user and carry that device's registered key as its `signature_key`, and the resync must remove
   the leaf the device holds (invariant 4: one device, one leaf) (`422 E_COMMIT_INVALID`,
   `rule = "external_joiner"`). `POST /v1/groups/{id}/resync` from a device that holds **no** leaf in the
   group is not a resync but a join (`01-groups.md`, "Joining"): it is gated by the channel ACL
   (`E_NOT_FOUND` to a device the ACL does not admit, as every read answers it; in a `text`, `call` or
   `assets` group a device that holds a leaf is asked the same, on a resync and on `/info` and `/tree`,
   and the last two answer the target of an outstanding non-void DS `Remove` `409 E_REMOVE_PENDING`,
   except in a call), it is held by the
   freeze above, and the joiner's leaf must be its own device with its DSK in its user's newest
   signed device list (invariant 4's Add clause). A device the ACL admits may read
   `GET /v1/groups/{id}/info` and `/tree` to build that external commit. A managed Bot's session
   is held to more in a `text` group (`10` § Bot channels): its join is refused whatever the ACL
   answers, and its own-leaf resync is refused once the ACL no longer admits the Bot, both with
   the same `E_NOT_FOUND`. `call` groups are not narrowed.
6. **Void.** Before proposing, the DS validates a KeyPackage (lifetime not expired, capabilities
   include `0xF001`, not consumed, and bound to its device as the KeyPackage directory binds an
   upload: its credential names the device and the device's user and its leaf `signature_key` is
   the device's registered key — a directory package that is not, one stored before that binding,
   is deleted from the directory unspent and the device's next package is taken, and a device left
   with none gets the same refusal as a device whose directory is empty. A package that is good but
   that the group cannot add as it is now goes back to the directory, and its device waits to be
   added until it has another or the group's epoch ends) and a Remove target (leaf
   still present). A DS proposal older
   than its TTL — 30 seconds in `call` groups, 24 hours in `text` groups — is marked **void**; a
   Commit MAY omit void proposals. In `call` groups the DS sweeps the call groups that have DS
   proposals outstanding every 5 seconds, at most 256 of them per sweep in turn, so a call proposal
   is void within one sweep rotation after its 30 s TTL (30–35 s while at most 256 call groups have
   work; a group whose sweep fails is retried on the next sweep and holds up no other), and a voided DS `Remove` whose
   target leaf is still present is re-issued with the same `action_id` instead of being dropped: in
   a call group a void lifts the freeze but leaves the member decrypting media, and only a commit
   removes it. A `Remove` made only because the device was out of the call's room is not re-issued
   while the device is certain to be back in it, on the same membership and still allowed there: it
   stays void, and the device keeps its leaf. A DS `Remove` records the device holding its leaf when it is issued, and is re-issued
   only while that same device still holds the leaf: MLS reuses blank leaves, and a `Remove` re-aimed
   by index alone would remove whoever joined there since. A DS `Remove` that recorded no device
   (one written before devices were recorded) is re-issued only within the epoch it was issued in,
   and never across epochs. A DS proposal re-issued in the epoch it was voided in is the same
   proposal — the external sender's signature is deterministic, so its bytes and its reference are
   the voided one's — and is re-armed (no longer void, issued now with a fresh TTL, its original
   `action_id` kept), not duplicated; a re-issue that fails leaves the voided proposal as it was. A
   DS `Remove` that names a device rather than a leaf (a device that left a call, a kick, or a
   committer that fork reports quarantined) resolves the leaf under the group lock and is dropped
   when the device holds no leaf or when a non-void DS `Remove` of that leaf is already outstanding.
   A DS `Remove` that names a leaf is likewise dropped while a non-void DS `Remove` of that leaf is
   outstanding; one whose leaf was read before the group lock (the inactivity sweep's,
   a text-group kick's) names the device it expects too, and is refused like a `Remove` of a leaf
   that is gone when another device holds the leaf by then. The DS also offers a `Remove` bound to
   one membership — the device and the epoch at which it took the leaf — which is refused as well
   when that device holds the leaf from a later epoch, having left and come back. A leaf keeps the
   epoch its device took it at for as long as that device holds it; a leaf another device takes,
   and the leaf an external commit (a resync or an external join) puts its joiner on, start at that
   commit's epoch, whether the joiner lands at its old index or another. A member proposal never
   cancels, voids, blocks or replaces a DS proposal: a
   member's own `Remove` is not mandatory for a commit, does not freeze the group and starts no
   election, so it never counts as the DS's while it is only proposed. The DS issues its `Remove`
   of a leaf regardless of the member's own `Remove` of it — a commit then applies one of the two
   and leaves the other unreferenced, and invariant 4 counts the DS's as satisfied when the one
   applied is the member's — and refuses a member's own `Remove` of a leaf whose DS `Remove` is
   outstanding with `409 E_REMOVE_PENDING`, which the member reads as "I am being removed": it
   withdraws the proposal and does not retry. A member that uploads (`POST /proposal`) a proposal
   the DS already holds — the same bytes, so the same reference, sender and epoch; typically a retry
   of an upload whose answer was lost — is answered as the first upload was (the same `[seq]`;
   nothing is queued, logged or fanned out again) when the DS's copy is that member's own
   proposal. If that copy had gone void it is re-armed as a DS proposal is (live again, issued now
   with a fresh TTL, the same `action_id`): the member is asking for the same thing again. Only a
   reference that names an instance proposal or another sender's proposal — which no conforming
   client can produce, since the reference covers the sender — is refused, with
   `409 E_REMOVE_PENDING`, and the DS's copy is left as it is.
   The underlying action is
   retried with a fresh KeyPackage, or dropped if the target leaf is already gone. Before proposing an Add the DS also checks invariant
   4's device-list clause (the device's DSK is in its user's newest signed device list) and leaves
   an unlisted device unproposed, its KeyPackage unspent. An outstanding DS Add whose device is
   revoked or quarantined, or whose user is no longer eligible under the channel ACL, is marked void
   at once, so that a Commit may omit it, and it is dropped rather than re-issued; a Commit that
   carries it all the same is accepted (invariant 4). When every instance proposal of a group has gone
   void, the freeze lifts even if no member device is online. A device is **online** while it holds
   a gateway connection in state `ready` whose last liveness mark — `ready`, `resumed` or a
   `heartbeat` frame — is newer than the instance's `session_idle_close` window (default 90 s, with
   clients beating every 30 s). A device whose only session is inside the resume grace window has no
   connection and is therefore not online.
7. **Committer election.** `mls.commit_needed` goes to the lowest-index online device, bot devices
   first; other devices back off `300 ms + random(0..300 ms)`; a 2-second watchdog nudges the next
   candidate, the one asked longest ago. A lost round counts against a device only if that device
   acknowledged the task — the frame reaching the connection's writer is not an acknowledgement. The
   acknowledgement is the `commit_ack` frame (opcode 12), group-scoped, whose payload echoes the
   `round` of the `mls.commit_needed` it answers. Unacknowledged rounds only advance the election.
   After three acknowledged-and-lost rounds a device's count starts again and it is not asked before
   a delay of its own is over: 2 s, then 4 s, 8 s, up to 60 s, doubled each time. The other online
   devices are asked meanwhile, and while nobody can be asked the watchdog looks again on every tick.
   While an election runs, a device that comes online and has not been asked in this epoch goes
   before those that have; otherwise it volunteers as above. Counts, delays and the order belong to
   the election and end with it: when the group's epoch advances, when a look finds no candidate
   online, and when the instance restarts. A device's delay ends too when its commit is refused only
   because it leaves out an outstanding DS proposal (`422 E_COMMIT_INVALID`, `rule =
   "outstanding_proposals"`): it did commit, for a state that was out of date by then. It is asked at
   the next tick, and its next delay is 2 s again. Each proposal does this once for a device, so one
   that leaves out the same proposal every time keeps its delays. A device may commit at any time,
   asked or not.

   A device is never removed for losing rounds. A `Remove` has to be committed by another device just
   as the waiting work has, so it would gain the group nothing and cost a slow device its place. A
   device that knows its group state is broken does not acknowledge, and returns by a resync of its
   own; one that does not know it finds out at the next commit of another. A device that an
   outstanding non-void DS `Remove` is removing is never elected — it cannot commit its own removal —
   and when it is the only candidate online nobody is elected.

   The member list an election walks is also the list every group-scoped frame (`message.ct`,
   `message.deleted`, `mls.handshake`) fans out to. The instance holds it, with each device's leaf
   index, in memory, writes it after every registration, accepted commit and heal, and rebuilds it
   from its member table for every open group when it starts, before it accepts a connection. A
   restarted instance therefore delivers group frames and elects committers without waiting for a
   group's next commit. Frames fanned out while a device had no connection are not replayed to a
   fresh `identify`; a client catches each group up over HTTP after every `ready`.

   **Leaves that end.** A leaf that came in by a KeyPackage or with the group's creation has a
   lifetime, and desktop clients up to 0.2.0-alpha.51 join no group in which one has ended. The
   device's own commit writes its leaf without one, unless that commit carries nothing but Adds. In
   an open `text` or `assets` group the DS therefore:
   - elects a device first whose leaf ends within 45 days or has ended, the earliest one first;
   - while no proposal of its own is outstanding, asks such a device that is online to commit: it
     sends it `mls.commit_needed` with no refs and `round` 0, and answers that device's
     `GET /v1/groups/{id}/proposals` with one item `[32 zero bytes, 0, null, empty, 0]`, which is no
     proposal. A client skips a blob that is no message and commits an empty queue. One device of a
     group is asked at a time, at most one an hour, or as soon as the question before is over when
     its leaf has ended and somebody wants to join; the same device once a day, and after three times once a
     week;
   - removes an ended leaf whose device has had no connection for 10 minutes, and none since the DS
     started if that is less long ago than 10 minutes, when somebody wants to join (a GroupInfo was
     read, or an Add goes out), or after 30 days without that device; a person's last leaf in a DM
     only after those 30 days, and of several the one whose device was used last stays. The device
     comes back by external commit;
   - removes an ended leaf 24 hours after somebody first wanted to join beside it, whether its device
     is connected or not, unless it was renewed; not a person's last leaf in a DM, and that of a
     connected device only while another member is online whose leaf has not ended. The DS keeps
     these 24 hours in memory: they begin anew when it is started;
   - counts a device that a Remove by the DS is outstanding for, or that is revoked or quarantined, in
     none of this: neither as a person's other device in a DM nor as the member online that commits. A
     device that only a member's Remove is outstanding for is not counted as the member that commits;
   - sends a device that is connected when the commit removes its ended leaf `mls.commit_needed`
     without refs once more, for that commit does not go to it: its GET of the proposals answers
     `404`, and it comes back by external commit. A person's device that a heal's tree no longer
     holds, and that may still be a member, is sent the same;
   - removes a Bot device, which does not answer elections, 7 days before its leaf ends and adds it
     again, while it has a KeyPackage good for two days more.
   Of a device's KeyPackages the DS hands out the one that ends last.

   **An epoch with a void Add ends soon.** Clients keep an Add they were sent until the epoch ends.
   While a DS Add or a member's proposal of the current epoch of an open `text` or `assets` group has
   been void for a minute, the DS
   asks one device online after the other for the end of the epoch, a person's many devices in turn
   with those of others: `mls.commit_needed` with no refs and `round` 0. It asks each device for a
   commit first, with the item above in the answer to `GET /v1/groups/{id}/proposals`, and only when
   all have been asked, for an external commit, which carries no Add: that `GET` answers `403
   E_LEAF_NOT_CURRENT` once, and a client resyncs on it. From an hour before the KeyPackage ends it
   asks for the external commit only. A void Add counts towards the 256 of a commit until the epoch
   ends; when the 256 are reached the DS asks without waiting for the minute. A question stands for
   5 minutes; a device that was asked for both (then: for the external commit) is asked again after
   an hour. When nobody was online until the KeyPackage had ended, commits are refused and the
   external commit is what ends the epoch.

8. **Current-leaf sends.** Application messages are accepted only from a device session whose
   leaf is in the current `PublicGroup` (`403 E_LEAF_NOT_CURRENT`). The DS reads the franking
   commitment `C` from `private_message.authenticated_data` and MUST reject an upload of class 0
   to 2 whose `authenticated_data` is not exactly 32 bytes (`422 E_COMMITMENT_INVALID`); it then
   computes and stores the franking tag `T` over that value (`04-envelope-and-franking.md`,
   "Franking"). An upload of class 3 or 4 (a play or a stop) MUST carry exactly the 13 bytes
   `"dilla play v1"`, and one of class 5 (an asset message) exactly the 14 bytes `"dilla asset v1"`
   (`422 E_COMMITMENT_INVALID` otherwise); the DS stores no commitment for them and computes no
   franking tag (§ Upload class).
9. **Fork handling.** A member that cannot process an accepted Commit reports it
   (`POST /fork-report`) and resyncs to the DS head by external commit. Three distinct reports
   against one Commit quarantine the committer: a flag on the device and a DS Remove of the leaf
   the committer's device holds now (not the leaf it committed from, which a newcomer may hold by
   then; nothing is proposed when the device holds no leaf). The instance's periodic reconcile
   proposes that `Remove` again for as long as the quarantined device holds a leaf with no DS
   `Remove` of it outstanding, and does the same for a revoked device, for one of a deleted
   account, and for one that its person's newest device list does not name with its key and tier in an
   unrevoked entry (one that such a list has left out since before the instance judged leaves by the
   lists keeps its leaf while it has an `enrolled` session), in every `text` and `call`
   group (DMs included): the kinds that carry the instance as an external sender (`01` § External
   senders). In `pairing` and `interaction` groups, which carry none, the instance proposes nothing;
   their members remove a revoked device themselves (`01` § External senders: a member's `Remove`
   of its own user's leaf, a device revocation).
10. **Retention.** Handshakes are kept 30 days. Retention has two independent halves. **Delivery
    retention** is how long the instance keeps an object so that a device that was away can still
    fetch it: handshakes 30 days; application ciphertext until every member device's cursor has
    passed it or 30 days, whichever comes first; Welcomes 30 days; KeyPackages until consumed or
    until their MLS lifetime expires. **Archival retention** is the community's own policy for
    application ciphertext that every cursor has already passed (default: indefinite), recorded per
    message in `expires`, where an absent value means "retained". An `assets` group (kind 4) is
    exempt from archival retention: its messages are never given an `expires` (§ Retention). An
    instance MAY shorten either half per community policy; it MUST NOT lengthen the handshake window beyond 30 days without also
    lengthening client-side past-epoch retention, which this version does not allow. Cursors are per
    device. Only a **delivery** deletion moves the `E_PRUNED` high-water of a stream; an archival
    deletion never does. `expires` need not grow with `seq` (a community that shortens its policy
    makes newer messages expire before older ones), so a high-water raised to an expired `seq`
    would stand above messages that still exist and refuse a catch-up the instance can serve. A
    catch-up across an archivally deleted message simply does not return it. The messages of a
    **call** group (kind 1) end with the call: none is served once its group is closed, and the
    instance deletes them (§ Retention). Neither half, nor a
    delete, removes a message's **fingerprint row** `(seq, epoch, uploader_user, uploader_device, C,
    T, recv_ts)`:
    the instance writes it with the upload of every message in a text group whose channel (a text
    channel, DM or group DM) is live, and keeps it until that channel is removed (§ Retention).
11. **Restore.** `dillad restore` bumps the instance `generation`; every group becomes
    epoch-unknown and every response carries the new generation. A member heals a group by
    `POST /v1/groups/{id}/heal`, uploading its member-signed GroupInfo together with its handshake
    tail (at most **64** items). The instance rebuilds its `PublicGroup` from its own restored
    state blob and replays the tail through it; it adopts the result only when its own stored epoch
    is **≤** the uploaded GroupInfo's epoch, the tail replays cleanly, the GroupInfo's epoch
    **equals the replayed group state epoch**, and its `tree_hash` equals the rebuilt tree's.
    Epoch equality matters even when an empty commit leaves the tree hash unchanged. When the
    instance holds no usable state blob for the
    group, the healing member additionally uploads the ratchet tree in the same request — the one
    upload where the tree is allowed, because the instance has none — and the instance reseeds from
    it; RFC 9420 §12.4.3.3's signed `tree_hash` ties that tree to the member-signed GroupInfo, and
    every leaf of it must pass invariant 4's `Add` clause (the device known, owned by the
    credential's user, not revoked, keyed by its registered key, in its user's newest signed device
    list, its user eligible under the ACL; `422 E_COMMIT_INVALID` with `rule = "add_key_package"` or
    `"add_acl"`), and the tree may hold no leaf whose credential is no dilla identity
    (`rule = "reseed"`). Three more conditions bind a reseed: the healing device must hold a leaf
    of the group as the instance restored it (its own member record; otherwise `403 E_FORBIDDEN`,
    as for any heal by a non-member); the uploaded tree's `dilla_binding` must name the group the
    instance holds — the same `kind`, `community_id` and `target_id` as the binding stored with
    the group (`rule = "reseed"`); and its `external_senders`, as the tree stands after the
    replayed tail, must pass invariant 1's rule for the group's kind (`rule = "reseed"`). The
    reseed requires the uploaded tree's epoch to equal the restored epoch. An ahead tree is refused
    even with a nonempty tail: its missing handshake history cannot be verified and published to
    other members from that tree alone. A device that is the target
    of an outstanding non-void DS `Remove` at the restored epoch (`409 E_REMOVE_PENDING`, as for a
    resync), or that is quarantined (`403 E_FORBIDDEN`), cannot heal. In the replayed tail a
    managed Bot's external join into a `text` group is refused (`422 E_COMMIT_INVALID`,
    `rule = "add_acl"`; `10` § Bot channels), while a Bot's own-leaf resync is replayed as it was
    accepted. An `Add` that the DS issued is replayed whatever has become of its device since
    (invariant 4), and the `Remove` it is owed follows the heal. A member's proposal that the DS does
    not queue, an `Update` among them, is left out of the replay, so a tail with a commit that refers to one is
    refused. The replay does not apply invariant 4's first clause
    or invariant 5 (the restored queue describes the backup's epoch); instead, after a heal that
    moves the epoch, the instance re-issues the restored epoch's outstanding DS proposals for the
    healed epoch when they still apply — a `Remove` whose recorded device still holds its leaf, onto
    that device with the same `action_id`; an `Add` still eligible and not yet a member — and drops
    the rest. A proposal whose re-issue fails is dropped too, and so is everything at the restored
    epoch if the instance stops between adopting the heal and re-issuing. What re-creates a dropped
    proposal is its own source, not the heal: the instance's periodic reconcile re-proposes the
    `Remove` of every leaf whose device is quarantined or revoked and of every leaf whose user the
    channel ACL no longer admits (both in `text` and `call` groups, DMs included); the inactivity sweep
    re-proposes an inactivity `Remove` while the device stays away; a group DM's next membership
    sync re-proposes its participants' `Remove`s and `Add`s, and a channel's next membership change
    or admission its `Add`s; a committer-election `Remove` is not re-created (the device is elected
    and charged again only if it keeps losing rounds). A heal that leaves the epoch where it was
    leaves them as they are. If no heal succeeds within
    24 hours the group is closed and re-created by the channel owner's device. All non-last-resort
    KeyPackages are purged on restore. Live calls end.

### Testkit scenario DSL

The chaos scenarios are `.scn` files in `testkit/scenarios/`: one statement per line, `#` comments.
They run against `dilla-testkit`'s in-memory delivery service, or against a running instance when
the file says `ds <url>` or the runner is given `--ds <url>` (which wins). This list is informative;
the parser in `testkit/src/scenario/parse.rs` is the reference.

Base vocabulary: `instance`, `client`, `sync`, `group`, `join`, `external_join`, `send`,
`expect_decrypts`, `remove`, `go_offline`, `go_online`, `expect_reject <code> <statement>`.

Added for the remote delivery service:

- `ds <url>` — run against the instance at `url`; only before the first `client`.
- `kick <actor> <target>` — the instance proposes removing `target`'s device on `actor`'s authority.
- `advance_clock <duration>` — move the instance clock by `30s`, `5m`, `24h` or `90d`.
- `expect_frame <op> [field=value …]` — the last client to act received that frame, by its label above.
- `expect_425 <statement>` — the statement is refused `425 E_COMMIT_REQUIRED`.
- `snapshot <name>` — the test host snapshots the instance's state under `name`, through `dillad
  backup`'s own code.
- `restore_snapshot <name>` — the test host restores it through `dillad restore`'s own code and
  restarts the instance, which finishes the restore at start as `dillad serve` does.
- `commit <actor> [<group>]` — the actor commits for the current epoch of every group it is in, or
  of that one group. `commit <actor> <group> member_removes_last` queues a member's own `Remove`
  behind the instance's `Remove` of the same leaf first, so the commit applies the member's
  (invariant 4); the step fails when the actor holds no such pair.
- `leave <client> <group>` — the client posts its own `Remove` proposal (`01-groups.md`, how a
  member leaves); another member's commit applies it. A second `leave` in the same epoch re-uploads
  the same proposal and is answered as the first (re-armed if it had gone void). When the instance
  is already removing the leaf, the refusal (invariant 6, `409 E_REMOVE_PENDING`, matched on the
  code) is the client being
  removed, not a failure: the client withdraws its proposal and the step passes. The testkit's
  in-memory delivery service issues no instance proposals and so cannot answer that refusal; it
  refuses the statement (as it does `kick`) rather than let a leave scenario pass without it.
- `join_many <group> <count>` — `count` new clients join, at most 256 Adds per commit.
- `expect_decrypts_all <actor>` — everything the actor received since its last such assertion decrypts.
- `expect_quarantined <actor>` — the instance reports the actor's device quarantined (invariant 9).
- `expect_closed <group>` — the instance reports the group closed (invariant 11).
- `resync <client> <group>` — the client drops its copy of the group and returns by an own-leaf
  external commit (`POST /resync`, invariant 9).
- `fork_report <client> <group>` — the client reports the last commit it received for the group as
  one it cannot process (`POST /fork-report`, invariant 9).
- `heal <client> <group>` — the client uploads its GroupInfo and handshake tail to a restored
  instance (`POST /heal`, invariant 11).
- `ack_commit <client>` — the client acknowledges its latest `mls.commit_needed` with `commit_ack`
  and does nothing else (invariant 7).
- `admit <group> <client>` — the instance proposes adding the client's device (invariant 6).

Probes for invariants 1, 4 and 8, which break exactly one rule each:

- `expect_reject <code> rule=<rule> <statement>` — as `expect_reject`, and the `E_COMMIT_INVALID`
  must name that invariant-4 rule (`member_remove_scope`, `outstanding_proposals`,
  `external_joiner`, …).
- `client <name> device_list=none|revoked` — the client's user publishes no signed device list, or
  one whose entry for the device is revoked (default `signed`).
- `external_join <client> <group> [as=<uploader>] [leaf_key=fresh]` and
  `resync <client> <group> [as=<uploader>] [leaf_key=fresh]` — the client's external commit is uploaded under the
  uploader's session, or its leaf carries a signature key that is not the device's DSK.
- `mark_revoked <client>` — the test host marks the device revoked in the store and leaves its
  session, the window a revocation can race.
- `send_bad_commitment <client> <group> <len>` — a message whose `authenticated_data` is `len`
  bytes rather than 32 (invariant 8).
- `group <name> kind=assets target=<community> community=<community> creator=<client>` — wire 8:
  the community's assets group (kind 4), bound to the community as both `target_id` and
  `community_id` (`01` § The assets group).
- Wire 8, the soundboard (against an instance only; the in-memory delivery service refuses them):
  - `community <name> owner=<client> [members=<client>,…]` — the owner creates a community through
    `/v1` with one voice channel, and the members join it by the owner's invite. Repeated, it adds
    members. Later statements name the community by `<name>`, and so may `kick … community=<name>`.
  - `assets_group <group> <community> creator=<client>` — the creator registers the community's
    assets group (kind 4, the instance its external sender). `join <client> <group>` then adds a
    member as for any group (the instance's Add, the creator's commit, the Welcome), and
    `join … via=external` joins by external commit. Either join sends the joiner's snapshot
    request (op 3).
  - `call_start <group> <community> creator=<client>` — the creator registers the call group of
    the community's voice channel and starts its call (`POST /v1/channels/{id}/calls`).
  - `asset_add <client> <group> <sound>` — the client seals a clip, stores it as a reference of
    the community (`PUT …/assets/{blob_id}?kind=0`, then the confirm) and sends its signed add
    (op 0, class 5). `<sound>` is the sound's name.
  - `asset_remove <client> <group> <sound>` — the client deletes the reference and sends the
    remove hint (op 1, class 5).
  - `play <client> <call> <sound>` — a play of the sound (op 0, class 3) in the call group.
  - `expect_catalog <client> <group> <sound>,…|none` — the client's catalog holds exactly these
    sounds; the client syncs until it does.
  - `expect_played <client> <call> <sound> from=<client>` — the client accepted the last play of
    the sound; `expect_not_played <client> <call> <sound>` — it received that play and dropped it.

  The runner is each client's receiver. It applies the rules of `04` § Asset envelope that need no
  clock: the signature under the uploader device's key, the derived `asset_id`, and the live,
  confirmed reference by that device. A remove hint is read against the reference list. A
  snapshot's records are judged as adds. For a play it checks one rule: the sound is in the
  receiver's catalog. A client that holds a catalog answers another device's request with a
  one-part snapshot.
- `channel <target> [visibility=private|invite|discoverable] [mode=e2ee|readable]
  [members=<client>,…]` — the test host records the channel invariant 1 checks a `text` group
  against; with `members=` it also stores a community-less channel with those clients' users as its
  members, whose group the instance populates once it is registered.

Against an instance, `join … via=welcome` is the protocol's own join: the instance proposes the Add
and a member commits it, because a member's own Add is refused by every receiver in a `text` or
`call` group (`01-groups.md`, "Client policy for proposals from members").

## Errors

Every `/v1` refusal is an HTTP status plus a body that is the deterministic-CBOR fixed-position
array

```
error = [
  code,            ; tstr, one of the codes below
  detail,          ; tstr, human text; may be empty; a client MUST NOT parse it
  retry_after_ms   ; uint or null; present only for E_RATE_LIMITED and E_COMMIT_REQUIRED
]
```

served as `Content-Type: application/cbor`. Codes are stable strings and are the only thing a
client switches on. Seven refusals carry additional fixed-position elements appended after
`retry_after_ms`, and only those seven:

```
E_COMMIT_CONFLICT : [code, detail, null, winning_commit(bstr), proposals([bstr])]
E_COMMIT_REQUIRED : [code, detail, retry_after_ms, proposals([bstr])]
E_COMMIT_INVALID  : [code, detail, null, rule(tstr)]
E_VERSION         : [code, detail, null, wire([uint]), e2ee([uint]), media([uint])]
E_BACKUP_CONFLICT : [code, detail, null, current_version(uint)]
E_STORAGE_FULL    : [code, detail, null, used(uint), quota(uint)]
E_FACTOR_TOO_NEW  : [code, detail, null, counts_from(uint)]
```

`E_STORAGE_FULL` carries its two elements only when an archive `PUT` (backup kinds `2` and `3`)
meets `backups.archive_quota_bytes_per_user` (`09` § Backups); every other `E_STORAGE_FULL` is the plain
three-element array.

| HTTP | code | meaning | client action |
|---|---|---|---|
| 400 | `E_INVALID_REQUEST` | malformed body, malformed identifier, wrong array length | do not retry unchanged |
| 400 | `E_REMOVAL_PROOF_EXPIRED` | a moderation-removal proof is outside its acceptance window and no receipt exists for its request ID | sign a fresh proof with the same request ID and retry; an exact prior receipt is returned before this check |
| 400 | `E_BINDING_INVALID` | `dilla_binding` absent, wrong version, or not matching the object; or a registered group's `external_senders` not the one its kind carries (invariant 1) | do not retry |
| 400 | `E_VERSION` | no version in common; the extra elements list what the instance supports | reconnect with a supported version, or tell the user to update |
| 400 | `E_ENVELOPE_SHAPE` | the envelope is not a 9-element deterministic CBOR array, or a field has the wrong type or length | do not retry unchanged |
| 400 | `E_ENVELOPE_TYPE` | the type byte names no envelope type this version knows | do not retry unchanged |
| 400 | `E_ENVELOPE_LIMIT` | a field or list exceeds a `protocol/04` § Limits bound | shrink the field and resend |
| 401 | `E_UNAUTHENTICATED` | no device session, or an expired or revoked one | establish a session (`§ Device sessions`) |
| 401 | `E_ACCOUNT_DELETED` | the device proved its key, and its account was deleted; only `POST /v1/devices/{device_id}/sessions` answers it | stop asking for a session and say so; delete nothing on the device unasked |
| 401 | `E_PASSKEY_UNKNOWN` | the passkey is not registered on this instance | use another sign-in |
| 403 | `E_FORBIDDEN` | the session is authenticated but not permitted | none |
| 403 | `E_PASSKEY_OTHER_ACCOUNT` | a passkey login bound to a password or OIDC login's assertion used another account's passkey | use that account's passkey, its code, or a backup code |
| 403 | `E_CHANNEL_MODE` | the operation is not allowed for this channel's mode | use the surface the mode does allow |
| 403 | `E_FACTOR_REQUIRED` | the session's account owes a second factor | add one (`09` § Second factors) |
| 403 | `E_LEAF_NOT_CURRENT` | the sending device's leaf is not in the current tree | resync by external commit; show "you are no longer a member" if refused |
| 403 | `E_MODE_READABLE` | text groups are not allowed for this channel | none; the channel is server-readable |
| 403 | `E_NOT_UPLOADER` | only the uploading user may delete this object | none |
| 403 | `E_PROVISIONAL_OUTSIDE_PAIRING` | a `provisional` session reached anything but its one `pairing` group | finish enrolment, then establish an `enrolled` session |
| 403 | `E_STEP_UP` | the step-up token is missing, spent, expired, another session's, or its secret was wrong | confirm again |
| 403 | `E_STEP_UP_FACTOR` | a change to how the account signs in was to be confirmed with the password, or a changed password came without a step-up token; the same whether the password is right or wrong | confirm with a passkey, a code or a backup code |
| 409 | `E_NEW_PASSWORD` | the password was right, and it is a one-time password that the host made | choose a new password (`09` § Second factors) and go on |
| 403 | `E_FACTOR_TOO_NEW` | both proofs for deleting the account are right, but the second factor was added less than 72 hours ago; or, at the step-up for a deletion, a right backup code of a set that new, which is not used up; `counts_from` is the unix time from which it counts | use an older factor, or try again from that time |
| 403 | `E_TARGET_NO_FACTOR` | the user the request names holds no second factor and the community requires one | none; tell the actor |
| 404 | `E_NOT_FOUND` | no such group, device, message or blob | none |
| 404 | `E_KEYPACKAGES_EXHAUSTED` | the device exists, is neither revoked nor quarantined and is named by its owner's newest signed device list, but its directory holds no ordinary and no last-resort KeyPackage | wait for the device to publish more; an unknown, revoked or quarantined device, or one its owner's list does not name, is `E_NOT_FOUND` instead |
| 409 | `E_GROUP_EXISTS` | this `group_id` is already registered | mint a new `group_id` |
| 409 | `E_COMMIT_CONFLICT` | another commit won this epoch | discard the pending commit, process the winner, retry |
| 409 | `E_REMOVE_PENDING` | the instance is already removing this leaf (invariant 6); the member's own `Remove` of it is refused. Also, defensively, an uploaded proposal whose reference names an instance proposal or another sender's (no conforming client sends one; a member's re-upload of its own proposal is answered as the first). Also a resync or a heal by the target of an outstanding non-void instance `Remove` (invariant 5's first guard) | you are being removed: withdraw the proposal, do not retry; a refused resync may be tried again once a member has committed the `Remove` (the device then holds no leaf and joins afresh) or the group has closed |
| 409 | `E_CALL_FULL` | the call already has `livekit.max_voice_participants` devices | show "This call is full"; the user may retry later |
| 409 | `E_CALL_SHARERS_FULL` | the call already has `livekit.max_publishers` devices sharing camera or screen | show that sharing is full; retry after a sharer stops |
| 409 | `E_CALL_NOT_ALONE` | `DELETE /v1/calls/{call_id}?if_alone=1`: the caller's device is not the call group's only current leaf | the call goes on; just leave it |
| 409 | `E_GROUP_CLOSED` | a commit (`POST /commit`, or an external commit on `POST /resync`) to a closed group: a call group whose call ended, a deleted channel's group, or one a mode change or a restore replaced. No commit of it lands | do not retry against this group; a call joiner reads the channel's call again and registers a fresh call group (`09` § Voice) |
| 409 | `E_BOT_DUPLICATE` | a sealed Bot command's `request_id` was sent by another device in the last five minutes | mint a new `request_id` |
| 409 | `E_NOT_BOT_CHANNEL` | a webhook's channel is not a Bot channel of its community: when the webhook is created, or on a POST after the channel was unmarked | pick a Bot channel, or mark the channel again |
| 409 | `E_BOT_NOT_MOVABLE` | a moderator's move (`09` § Voice moderation) names the managed Bot, whose runtime does not follow a move; nothing is cut | disconnect or mute the Bot instead |
| 409 | `E_ASSET_LIMIT` | a community asset reference `PUT` (`09` § Server assets) at its kind's count cap: 48 live sound references (pending or confirmed) in the community | remove a sound first; the add dialog says "This server already has 48 sounds." |
| 409 | `E_RELEASES_UNAVAILABLE` | turning the releases channel on (`PUT /v1/communities/{community}/releases`) while the instance runs no Bot, its releases feed is off, or the community's Bot is not installed and ready | read the availability from `GET …/releases`; install the Bot first |
| 409 | `E_BACKUP_CONFLICT` | a compare-and-swap `PUT` of a backup kind `3`–`7` (`09` § Backups) whose `If-Match` or `If-None-Match` does not hold; the extra element is the stored version, `0` when none is stored | fetch that version, merge, reseal and send it again with `If-Match` naming it |
| 409 | `E_CONFLICT` | a history request (`09` § History) another device holds a live claim on, or one that is done or expired; or a `done` of a claim that lapsed. Also an asset edit (`09` § Server assets) whose `base_rev` is not the stored one | a history request: read the request again; another sharer has it, or nobody needs it. An asset edit: read the edit list again; someone else changed the sound first |
| 409 | `E_REPORT_CHANGED` | a `PATCH` of a report (`09` § Reports) whose `seen` is not the status the report has: another instance admin decided first. Nothing changed | read the list again and show what was decided |
| 410 | `E_PRUNED` | delivery retention has deleted a row of the requested stream at or above `from` (`from` is the first `seq` wanted; the instance records the highest `seq` delivery retention deleted from each stream, so the answer is exact; an archival deletion is not recorded, invariant 10) | resync; mark older messages "undecryptable (too old)" |
| 410 | `E_INVITE_INVALID` | the invite is expired, exhausted or revoked | none |
| 410 | `E_BOT_KEY_STALE` | a sealed Bot command names a `key_id` that is neither the community's published command key nor, for 24 hours after a rotation, the key it replaced | read the catalog once (the new publication) and resend the same `request_id` sealed to it |
| 413 | `E_TOO_LARGE` | the object exceeds the instance limit | split or attach |
| 422 | `E_COMMIT_INVALID` | structural or policy failure; `rule` names the clause. Two rules are timing, not the commit: `"epoch"` (the group changed while the commit was prepared; on `POST /resync`, an external commit framed for an epoch the group has left) and `"outstanding_proposals"` (for an external commit, invariant 5's freeze met inside the commit) | do not retry unchanged; resync if behind. On `"epoch"`, stage the commit again on the group as it is now; on `"outstanding_proposals"`, wait for a member's commit as for `425 E_COMMIT_REQUIRED`. Every other rule is final |
| 422 | `E_COMMITMENT_INVALID` | `private_message.authenticated_data` is not what the upload's class requires: exactly 32 bytes for classes 0 to 2, `"dilla play v1"` for 3 and 4, `"dilla asset v1"` for 5 | recompute `C` (classes 0 to 2) and resend |
| 425 | `E_COMMIT_REQUIRED` | outstanding DS proposals must be committed first | commit them (or wait for `mls.commit_needed`), then resend |
| 426 | `E_UPGRADE_REQUIRED` | the client offered only wire versions older than every one the instance supports (wire 8; older clients are not served) | stop retrying and tell the user to update the app |
| 429 | `E_RATE_LIMITED` | a token bucket is empty | wait `retry_after_ms`; a `Retry-After` header in whole seconds carries the same value |
| 429 | `E_BUSY` | the instance or the managed Bot is at capacity for this kind of work | retry later |
| 500 | `E_INTERNAL` | an unexpected server fault; the detail is always empty | retry with backoff |
| 503 | `E_UNAVAILABLE` | the instance could not take a resource the request needs within its bound (a call whose SFU work is stuck), or the request must wait for something that passes by itself (a panel action, `10` § Role delegation and human moderation API) | wait `retry_after_ms`, then retry |
| 503 | `E_BOT_OFFLINE` | a sealed Bot command found no Bot runtime connection to relay to (none live, parked, or dropped within the resume window), or no ready installation | show the Bot as offline; Retry reuses the `request_id` |
| 507 | `E_STORAGE_FULL` | the instance or the user's quota is exhausted | none |

A **syntactically invalid** identifier in a path is `400 E_INVALID_REQUEST`; a syntactically valid
but unknown one is `404 E_NOT_FOUND`.

That is **30 rows**: this file's original eighteen plus `E_VERSION`, `E_PROVISIONAL_OUTSIDE_PAIRING`
and `E_INTERNAL` (deviation ID12), plus the four Plan 2 consumes — `E_ENVELOPE_SHAPE`,
`E_ENVELOPE_TYPE`, `E_ENVELOPE_LIMIT` and `E_CHANNEL_MODE` (deviation ID12 as amended; controller
ruling 2026-09-24). The first three are Plan 1a's own Go code — `server.CodeVersion`,
`Sessions.Middleware` and `WriteError`'s fallback — and `scripts/check-protocol-docs.mjs`'s
`checkErrorVocabulary` diffs this table against `internal/server/errors.go` in both directions, so
the three could not have been left out without CI failing. Bot v2 (wire 6) adds two more, 32 in
all: `E_UPGRADE_REQUIRED` (`server.CodeUpgradeRequired`, also the gateway's refusal of an older
`identify`) and `E_BUSY` (`server.CodeBusy`).

Four more came later. `E_REMOVE_PENDING` is invariant 6's refusal of a member's own `Remove` of a
leaf the instance is already removing (plan dilla-media task 9); the only other proposals it
refuses are ones no conforming client sends (a reference naming an instance proposal or another
sender's), never a member's re-upload of its own proposal. `E_CALL_FULL` and
`E_CALL_SHARERS_FULL` are the call routes' capacity refusals (`09` § Voice, plan dilla-media
task 10): the first answers the advisory participant count at token time, the second the publisher
lease. `E_UNAVAILABLE` is a call route or the signalling proxy that could not take the call's
serialisation within its bound (`09` § Voice). None of the last three is a delivery-service code.
`E_CALL_NOT_ALONE` came with web-3: the conditional end of a call (`09` § Voice), refused unless
the caller's device is the call group's only current leaf, decided under the group lock.
`E_FACTOR_REQUIRED`, `E_TARGET_NO_FACTOR` and `E_STEP_UP` came with web3.6, the required second
factor: an account that owes one (§ Device sessions item 8), a `require_mod_2fa` grant to a user
who holds none (`09` § Communities), and a factor change without a valid step-up. Each is 403 and
distinct, so a client tells the three apart by code, never by detail. `E_PASSKEY_UNKNOWN` (401)
came with them: a passkey login whose credential this instance does not hold (`09` § Second
factors), distinct from `E_UNAUTHENTICATED` so the client can say which. `E_PASSKEY_OTHER_ACCOUNT`
(403) came with wave B task 3: a passkey login bound to a password or OIDC login (`09` § Second factors)
whose passkey belongs to another account. `E_FACTOR_TOO_NEW` (403) came with the proofs for deleting
an account (`09` § Second factors), and `E_STEP_UP_FACTOR` (403) when the password stopped confirming a
change to how the account signs in. `E_NEW_PASSWORD` (409) came with `dillad admin user reset-password`; it is no
403, because the desktop up to 0.2.0-alpha.51 takes every 403 of a new device's first session for the device limit. `E_ACCOUNT_DELETED` (401) tells a device of a deleted account why it gets no session. A
client that does not know it reads the status and takes the device for a removed one. Whoever cannot sign with the device's
key gets the `E_UNAUTHENTICATED` of an unknown device. None is a delivery-service code. Bot v2's sealed
command relay (`10` § Sealed request, § Reply and § State hints) adds two: `E_BOT_DUPLICATE`
(409), a command `request_id` another device sent within five minutes, and `E_BOT_OFFLINE` (503),
a command with no Bot runtime connection to relay to or carry for (§ Bot runtime). Task 21b adds `E_BOT_KEY_STALE` (410), a
command sealed to a key the Bot no longer opens, refused before it is relayed (such a seal could
never be answered: no reply key comes out of it). Incoming webhooks (`10` § Webhooks) add
`E_NOT_BOT_CHANNEL` (409), a webhook whose channel is not a Bot channel; the public webhook route
answers its refusals as JSON `{"code", "message"}` with these codes rather than as CBOR.
`E_GROUP_CLOSED` (409) came with the GPUI desktop client's call fixes: a commit to a closed group
was refused `422 E_COMMIT_INVALID` under rule `epoch`, which a call joiner whose external commit
landed after the last member ended the call (`09` § Voice) read as a stale epoch; its own code tells
the joiner to register a fresh call group instead. It is a delivery-service code.
`E_BOT_NOT_MOVABLE` (409) came with voice moderation (`09` § Voice moderation): a moderator's move
of the managed Bot, whose runtime does not follow a move, is refused before anything is cut; a
disconnect or a mute of the Bot is not. It is not a delivery-service code. `E_BACKUP_CONFLICT`
(409) came with Part C's account sync: a backup section or the archive manifest is written by
compare-and-swap (`09` § Backups), and the refusal carries the stored version as its one extra
element, so the losing device knows which version to fetch and merge. It is not a delivery-service
code. `E_RELEASES_UNAVAILABLE` (409) came with the releases channel: a turn-on while the feature is
unavailable on the instance or in the community. It is not a delivery-service code.
`E_ASSET_LIMIT` (409) came with wire 8's server assets: a community asset reference `PUT` at its
kind's count cap (48 sounds), decided with the count under the community lock, so two racing
uploads cannot both take the last place. It is not a delivery-service code.

The four Plan 2 consumes are declared **here**, in the one task that owns the vocabulary, even though their
only call sites are Plan 2's. The three `E_ENVELOPE_*` codes are 400 and mirror the Rust envelope
module's own codes and the `protocol/vectors/` reject corpus one-for-one: a server-readable
channel's instance **is** a receiver in `protocol/04`'s sense, so it refuses exactly what a client
refuses and a client switches on one vocabulary. `E_CHANNEL_MODE` is **403**, not 400 — the request
is well formed and the session is authenticated; the operation is simply not allowed for the
channel's mode (an earlier draft of Plan 2 gave it 400 in a table row and 403 at its call site; the
controller resolved it to 403). Declaring all four here is what keeps
`scripts/check-protocol-docs.mjs` green from Plan 1's first commit onward, because that script
diffs the table against `internal/server/errors.go` in both directions and a code in one and not
the other fails CI.

`E_TOO_LARGE` fires at **196608 bytes** (the default `max_ciphertext_bytes`; 192 KiB, so a message of ten files fits) of MLS ciphertext on `POST /v1/groups/{id}/message`. The
gateway's inbound read limit is **16384 bytes** (`gateway.read_limit_bytes`) because no inbound
frame carries ciphertext; the outbound `max_frame_bytes` advertised in `hello` is
`max_ciphertext_bytes + 512` = **197120** by default, and a client sets its own WebSocket read limit from it.

## Retention

Defaults: handshakes 30 days; application ciphertext per invariant 10; KeyPackages until consumed
or their MLS lifetime expires (clients set 90 days); GroupInfo latest only; `PublicGroup` state
current epoch only, with the last 64 handshakes retained for restore. Retention has two independent
halves. **Delivery retention** is how long the instance keeps an object so that a device that was
away can still fetch it: handshakes 30 days; application ciphertext until every member device's
cursor has passed it or 30 days, whichever comes first; Welcomes 30 days; KeyPackages until
consumed or until their MLS lifetime expires. **Archival retention** is the community's own policy
for application ciphertext that every cursor has already passed (default: indefinite), recorded per
message in `expires`, where an absent value means "retained". An instance MAY shorten either half
per community policy; it MUST NOT lengthen the handshake window beyond 30 days without also
lengthening client-side past-epoch retention, which this version does not allow. Attachment blobs
(`09` § Blobs) have no delivery half: they follow the community's archival retention only (default:
indefinite) and never the 30-day window, because a device restoring an archive needs attachments
far older than that.

From server 0.7.0 the application messages of a `call` group (kind 1) end with the call. Once its
group is closed none of them is served: a catch-up answers an empty list, never `E_PRUNED`, and no
high-water moves, so a client that missed them has nothing to resync for. The transaction that
closes the group deletes the oldest 500 of them. The retention sweep deletes the rest, and the
messages of the calls that a restore ended or that ended before 0.7.0: at most 50,000 in one sweep,
500 in one transaction, and only of the calls that still hold some. The handshakes of the group keep
their 30 days. For a closed call `GET /heal` and `GET /heal-state` answer as `next_seq` and as
`need_from_seq` the `seq` after its last stored handshake, and `needs_heal` 0, so a client that has
read the handshakes has read everything; `GET /info` keeps the group's own `next_seq`. An instance
before 0.7.0 keeps the messages of an ended call as those of any other group.

`assets` groups (kind 4, wire 8) are exempt from the community's archival retention: a community
policy never deletes their messages, so it never deletes the asset catalog. Delivery retention is
unchanged for them: a row stays until every cursor has passed it, or 30 days. The catalog's source
is a snapshot (`04` § Asset envelope), not the log, so a device that comes back to a pruned log
(`E_PRUNED`) asks for a snapshot. Community asset references (`09` § Server assets) are outside
the retention sweep as well: they live until deleted, until their community is deleted, or until an
instance administrator purges the blob.

Fingerprint rows: with each message in a text group whose channel is live, the instance stores
the message's fingerprint row, `(seq, epoch, uploader_user, uploader_device, C, T, recv_ts)`, the
upload class and the id of the franking key `T` was made under: about 170 bytes of data a message,
200 to 300 bytes on disk with its indexes, and no content. `uploader_user` is the user of the
session the instance saw upload the message, recorded at the upload, so it survives the device's
deletion (rows stored before Part C wave 4 Task 21 took their device's user at migration 00061, or
the all-zero id when the device was already gone). It outlives the ciphertext. Neither retention half nor a delete
(`DELETE /v1/groups/{id}/messages/{seq}`) touches it; it is kept until the channel is removed (deleted, or its community deleted), and goes with it.
A newcomer's shared history is checked against these rows after the ciphertext has expired. Once a
message's own row is pruned, four routes answer from its fingerprint row: a report (`09` § Reports), a
moderator's removal of the message (`10` § Role delegation and human moderation API) or of its files (`10`
§ Removing files of a message), and the author's delete.

Cursors: a device's cursor advances only on an **explicit client acknowledgement**, never on
fan-out — a frame put on a writer queue is not a delivery. The prune floor of a group is the lowest
value over the two sets below, or 0 when both are empty. A floor of 0 deletes nothing by cursor; the
30-day window still applies.

- Each **current member device** that is not revoked, whose user is not disabled, and that was
  **seen or acknowledging inside the window**, the 90-day inactivity window of `01` § Cadence.
  Either is enough.
  - *Seen:* the instance records a device as seen when a gateway connection of its reaches `ready`
    or `resumed`, and once a day for as long as that connection stays up and beats. It also
    records a device as seen when it creates the device's record, on every route that registers a
    device and before the device has connected: a device that was registered and never connected
    counts as seen for its first 90 days.
  - *Acknowledging:* its cursor in the group moved inside the window. A `POST /cursor` that
    repeats the seq the cursor is at counts as a move, here and below; one below it changes
    nothing.

  It counts at its cursor, or at **0** when it has no cursor in the group yet, so nothing is deleted
  by cursor before a device that has just joined acknowledges for the first time; such a device
  can only be seen. Neither test alone may drop a member. In a group that was silent for 90 days no
  cursor has moved, and each member that was seen still holds the next message until it
  acknowledges it. A device whose cursor moved today is reading, whenever it was last recorded as
  seen.
- Each cursor of a device that is **not** a current member of the group, while that device is not
  revoked, its user is not disabled, and the cursor itself last moved within the same 90 days. The
  instance keeps a cursor after its device leaves the group or is removed from it.

A device in neither set does not hold the floor: a member that was neither seen nor acknowledging
inside the window is away. A device whose record the instance does not hold has no time at which
it was seen: as a member it counts at 0 while it has no cursor, and by its cursor's own age once it
has one.

The inactivity removal (`01` § Cadence) applies one part of the first set's test, group by group:
whether the device was seen or acknowledging inside the window. It does not read whether the device
is revoked or its user disabled. It has two conditions of its own: the device is not online
(invariant 6), and the instance holds the device's record. So the instance proposes a member device
out of a group for inactivity only when the device is not online and was neither seen nor
acknowledging in that group inside the window. A device it proposes out for inactivity therefore
never holds that group's floor.
