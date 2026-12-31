# 08 — Threat model

## Adversaries

In scope, in the order the design defends against them:

1. **The instance operator** and anyone with the operator's access: disk, database dumps, backups,
   process memory of `dillad`, TLS keys.
2. **The hosting provider and the network**: hypervisor snapshots, traffic capture, relays (TURN,
   the SFU), the push relay.
3. **A malicious or compromised member** of a group: reads what the group shares, may try to
   forge attribution, may report messages.
4. **A compromised member device**: a device whose keys were extracted; the goal is forward
   secrecy for earlier messages and post-compromise security after the device updates or is
   revoked.
5. **An operator serving malicious client code** to `browser`-tier sessions. This is a documented
   exclusion for that tier: the web client is a lower-trust tier and the UI marks members on it.
   Native clients bundle their code; Android and Linux desktop builds are reproducible.

## Guarantees

For `text`, `call` and `pairing` groups, against adversaries 1–3:

- Confidentiality of envelopes, attachments and media frames: only current members' devices hold
  the epoch secrets (RFC 9420 §16).
- Forward secrecy: a device deletes past epoch secrets after the windows in `01-groups.md`; an
  attacker who later obtains the device cannot decrypt earlier epochs beyond those windows.
- Post-compromise security: after an `Update` from the compromised device, or its removal, later
  epochs are secret again (`01-groups.md`, cadence).
- Membership integrity: adds and removes are proposals bound to the permission system through the
  instance's external-sender key, committed by members, and visible to every member as tree
  changes; the instance cannot silently add a leaf that members do not see.
- Sender authenticity for envelopes: MLS `PrivateMessage` signatures under the sender's DSK, with
  the credential chain to a pinned UMK. The own account's UMK is never trusted on first use: each
  device pins it, verified, from its own credential, so a leaf the instance joins under the own
  user id with another UMK fails validation and blocks sending in its group
  (`03-identity.md`, rule 2). A real change of the own UMK on another device is therefore not
  accepted by a device still holding the old credential; that device must enrol again.
- Verifiable reports: franking (`04-envelope-and-franking.md`).
- Cryptographic device revocation: signed device lists (`03-identity.md`).
- Call media keys follow the group's validation: a device derives no `base_key` for a `call`
  group while any other leaf of it holds a failed, changed or pending verdict, or, for a DM's or
  group DM's call, while that DM's `text` group is send-blocked (`01-groups.md`, "Calls"). Nor
  does it go on sending under the previous epoch's key once a newer epoch is refused: from the
  moment it applies the new epoch's commit it holds the call with no media under the previous
  key until the current epoch's key is derived.
- The browser key path: in a browser call, each epoch's `base_key` leaves the core worker only as
  a transferred `ArrayBuffer` posted to the page that owns the call, which hands it, transferred
  again, to that call's media worker and zero-fills its own copy after the hand-off. It is never in
  a state slice, a command result, a log, storage, a URL or a `BroadcastChannel`.
- Attachment players: an audio or video attachment of a listed type plays only on an explicit
  play, from a `blob:` URL the page mints from the decrypted bytes and revokes when the player
  goes away. Its bytes are sender-supplied and are decoded by the browser's media pipeline in the
  page: the same exposure as a decrypted image, which the page's image decoder parses. No player
  autoplays, and no decrypted attachment is kept in any store.
- Local stores are never downgraded: a client refuses to open a local store written by a newer
  client (an app schema above the one it knows, or a newer OpenMLS storage version) before any
  migration or write, so an older client never rewrites or drops what a newer one stored, the
  group state and keys included. It says so with both numbers and offers no reset, which would
  delete those keys.

Against adversary 4: forward secrecy and post-compromise security as above; recovery keys are never
on devices except during signup or recovery.

## Residual trust

Stated plainly in the product's documentation and onboarding:

- **Server assets (wire 8).** A community's sounds are end-to-end encrypted (`04` § Asset
  envelope): the instance never learns a sound's audio, name or icon, nor which sound was played.
  The last holds because blob downloads are decoupled from plays: the background prefetcher fetches
  every catalog entry's blob whatever is played, and a play of an uncached sound is skipped
  without starting, reordering or retrying a fetch (`04` § Play payload, rule 5).
  What it does learn: who uploaded an asset blob of what size and when, who fetched it, the
  community's count of sound references, who deleted one, and that a device in a call sent a padded
  256-byte message of class 3 (a play) or 4 (a stop) at a given time. Class 5 messages tell it that a
  member device wrote into the community's assets group, and their size bucket. It enforces the
  permission, server mute, deafen, timeout, cooldown and caps from those facts alone.
- **Asset records judged at add time.** A receiver accepts an asset record if the uploader's device
  key was valid at the reference's `created_ts` (`03` § Device list), and `created_ts` is the
  instance's own time. An instance can therefore backdate a reference to before a device's
  revocation. It still needs a record signed by that device's key, so only a stolen and later
  revoked device key, working with the instance, gains anything from it: such a pair can make a
  sound appear that the device's owner never added. A "Manage sounds" holder can remove it.
- **Asset edits** (`04` § Asset edit). A sound's new name and icon are sealed and signed: the instance
  never reads them and can make none by itself. It learns which sound's reference was edited, by whom, when
  and how often. The edit list is the instance's, and a receiver shows what the list says now, so the
  instance can:
  - withhold an edit, or show an older one again, to everyone or to one member;
  - show two members different edits;
  - backdate an edit to before the editor device's revocation, as it can a record.

  A receiver checks who made an edit, not whether they were allowed to. So with the instance's help, someone
  who holds the sound's key but may not edit it can also set its name: a member without "Manage sounds", or a
  former member who kept the key. A device of theirs that has since been revoked can do it too, because the
  instance can backdate the edit. A former member who kept the key can also read later names, if the instance
  hands them over. A "Manage sounds" holder can edit the name again, or remove the sound.

  The signature names the editor's device, not the user, and nothing in a device list proves that its owner
  holds the key of each device in it. So with the instance's help a user can **claim another's edit**: they
  put that device's id and public key in their own device list, and the instance names them as the editor.
  The members then read the wrong name in "… just changed this sound"; the sound's name and icon are still
  the ones the device signed. The reverse does not work: nobody can be named as the editor of an edit by a
  device that their own signed list does not name.

  A device that joined after the editor had left cannot check that editor's edit, and shows the record's name
  until the sound is edited again (`04` § Asset edit).

- **Removed files** (`10` § Removing files of a message).
  - The instance does not learn which message holds a file until the message is reported or a moderator removes the file.
    A removal tells it that the named files belong to the message at one `seq`, beside who removed them and when. It knew
    before who uploaded each file and who sent the message.
  - Every member of the group, also one who joined later, can read in the feed which moderator removed how many files from
    the message at which `seq`, and when, with the files' ids.
  - A client checks who signed an entry, not whether they were allowed to. So the instance, together with anyone whose
    device a client can verify, can have any file of a community channel shown as removed by a moderator, and the copies
    that clients fetched deleted. It can also list a removal that it refused. An entry it forges alone is shown as one
    that could not be checked.
  - It can keep the files of a channel withheld for as long as it breaks the feed, but no message.
  - It can withhold the newest entries, from everyone or from one member. A client then goes on showing the file's card,
    and a copy it already fetched. An instance restored from a backup does the same without intent: revisions it gives out
    again, up to the one a client has already read, never reach that client.

  For the removal of a whole message it is the same. A client checks who signed the entry, not whether they were allowed to.
  So the instance and a verifiable signer together can have any message of a community channel removed, and shown as
  removed by a moderator. Only where the signer is the message's own sender does a client name no moderator, and it
  cannot tell that where the instance served no more than the deleted row. The newest entries can be withheld or lost in
  a restore. The instance alone can have no moderator named, but it can hide that there was one: it holds the entry back
  and says that the message was deleted.
- **A deleted account.** An instance that does not propose the `Remove`s of a deleted account keeps
  its devices in the groups, and their keys go on opening what is sent there. Members cannot tell a
  deletion that was not carried out from one that was never asked for: the devices are still in the
  tree. An honest instance also needs time: until a member has committed the `Remove`s, messages are
  sent under keys that those devices hold, and the instance's refusal is all that keeps them from
  the devices (`09` § Accounts). That an account is deleted (`GET /v1/dms`, `E_ACCOUNT_DELETED`) is
  the instance's word, and no client deletes anything on it.
- **Who can delete an account.** Someone at an unlocked computer cannot delete the account without
  its password and its second factor, or the factor alone when it has no password (`09` § Second
  factors). Someone who also holds both can. The operator can always.
- The instance may add any **legitimate** user's devices to groups it controls (adversary 1). This
  is visible: members see "X joined" and the leaf in the tree, and a pinned-UMK mismatch is a loud
  alert. It is not silent, but it is possible.
- A call's previous epoch key still reaches media until each client applies the commit that
  ended it: a removed leaf can read what members send in that window (the commit's delivery and
  each client's hand-over to its media path), and an instance that delays or withholds the commit
  from a member stretches it for that member. The removed leaf is told nothing new by the commit
  itself.
- A call start's `rung` (`09` § Voice) is empty also when the instance's table of ringing calls is
  full (4 096 calls, which takes at least 512 callers): any caller can then tell the instance is
  under that load, though not who causes it or whom they call.
- The instance serves the role view that clients use to count pins and `@everyone`/`@here` (`04`
  § Semantics). It is not authenticated by the group. The instance can hide every pin and
  broadcast mention, give pin or broadcast rights to any member, or serve different views to
  different members or devices so their pins differ. It cannot read or forge a message, and the
  view never decides which messages are shown.
- Anyone who knows a username can lock that account's failed-login ledger with wrong passwords
  (at the per-handle rate). On an instance whose `auth.webauthn.user_verification` is not
  `required`, that lockout also refuses the owner's presence-only passkey login, because it would
  still owe a code the lockout forbids guessing. A passkey login with user verification (the
  default) is the whole login and still works; the lockout ages out over the observation window.
- The instance may withhold newer device-list history on first sight. Trust on first use cannot
  prove that the served signed head is the newest, so first sight is not called verified.
- A remote member can repeatedly rotate a changed-UMK leaf and keep an honest sender blocked in
  groups still containing it. Exact-key verification or a validated Remove ends that group's
  block; removing it from one group does not approve the key or release another group.
- A member who commits an Add, or the instance, can put a leaf that fails validation into a group
  and so block sending there (fail closed: no member encrypts to a leaf it could not validate).
  A validated Remove of that leaf releases that group only; the committer stays usable elsewhere
  and the audit names it.
- In a call, each participant's round-trip time to the SFU (`dilla.rtt`, `09` § Voice, reported
  through the instance) is visible to every other participant of that call and to the instance,
  which measures it anyway. A participant can report a false value; it is display only and nothing
  else reads it.
- Media authenticity is group-level: any member can derive any sender's frame keys
  (`05-media-frames.md`); a colluding operator and member can inject media attributed to another
  participant. A member a Commit removed still holds the superseded epoch's key while receivers
  retain that epoch (10 s after each processed the Commit): receivers refuse its own frames under
  that epoch, but with the SFU's help it can still forge frames attributed to a participant who
  remains in the call, under the superseded epoch, until they drop it.
- In a browser call, the call group's per-epoch 16-byte `base_key` lives in the call tab's media
  worker for the epoch plus 10 s of retention, so script injected into that page can read it. It
  never reaches long-lived MLS or store secrets, and every member derives every sender's frame keys
  from it anyway. The worker zeroes the transferred key and each copy it hands the wasm cipher, and
  the cipher zeroes the buffer each copy arrives in; the receiver's key install borrows the key and
  copies it once into a zeroized-on-drop heap buffer it keeps for the retention period. The worker
  also keeps one JavaScript copy of each held epoch's `base_key`, only to recognise an identical
  duplicate install; it is zeroed when that epoch retires or is evicted, when its install fails, and
  on `clearKeys`. The JavaScript engine may move that small buffer during garbage collection, so
  earlier unzeroed images of it can remain in freed heap until overwritten. Not zeroed:
  the transient copies that key derivation leaves, because every derivation hashes `base_key` as the
  HKDF input keying material and the hasher's working buffers hold it until they are overwritten;
  they stay in the wasm stack region until later calls overwrite them; and any copy the browser
  makes internally while transferring the key to the worker. A media worker that fails during a
  call is told to clear its keys and then terminated, so no key in it is used after the failure; its
  memory is released by the browser, not zeroed.
- A follower tab receives no group material, timeline/search slices, plaintext, or `base_key`.
  Its “use this tab” notice is only `{t:'takeover',instance:<hex>,nonce:<16-byte random hex>}`.
  The leader closes command admission, drains accepted work, stops gateway and sync, pauses its
  core, releases the Web Lock and awaits the lock callback's exit before sending the matching
  `{t:'released',instance,nonce}` notice. The next leader acquires that lock and reloads its own
  store. Neither notice carries a key, token, method arguments or content; a missing release
  leaves the follower in its other-tab state.
  On a separate channel the leader also says whether it is in a call, `{t:'voice',instance,on}` with
  `on` a boolean, on every change and when a follower asks `{t:'voice?',instance}`, so the follower
  warns before a takeover ends that call (2026-10-14). It names no channel, person or key.
- Metadata is visible to the instance: membership, presence, typing, who is in voice, message
  timestamps and sizes, attachment sizes, franking tags, and in a call each participant's audio
  level and speaking activity (the RTP audio-level header extension is outside SFrame, and a silent
  microphone's zero-byte DTX frames mark its silent intervals) and every frame's size and timing.
  From web3.7 (2026-10-16) the instance also learns, for every end-to-end encrypted upload, whether it is a post
  or a fold (an edit, a delete, a reaction or a pin): its upload class (`02` § Upload class). That
  is the accepted cost of host-enforced send rights and slow mode; otherwise ciphertexts are padded
  to a multiple of 256 bytes, so a short post and a reaction look alike.
- **New-member history** (Part C wave 4; `06-backup-archive.md` § History bundle, `04` § Franking,
  the joiner's check). A member's device may send a channel's recent history to a newcomer's
  device. What that leaves open:
  - **A dishonest instance can admit a real person who should not have access, and that person
    then gets history** (spec decision 8). A sharing device sends only to a device listed in the
    newcomer's signed device list, and only while the newcomer's key is neither unverified nor
    changed. So the instance cannot invent a device or a person. It does decide who joins a
    channel and who holds the permissions that raise a request, and a sharer believes it.
  - **A sharer can withhold messages, but cannot forge, alter or re-attribute one alone.** The
    joiner keeps an entry only when its commitment `C`, sender user, sender device, epoch and
    receive time match the instance's fingerprint row, and the sender device is in its user's
    signed device list. The row binds the user: a signed list alone would not, since a user may
    name any device id in their own list. A withheld or
    dropped message shows as a gap. A message deleted before the share also shows as a gap,
    unless the newcomer's device heard of the deletion itself. So does an edit whose message is not
    shared (its text stays with the sharer), and a DM opt-in (type 8): the instance keeps their
    fingerprints but no sharer sends them. An
    earlier newcomer's history envelope does not: the fingerprint route leaves out class-2 rows, so
    it never reads as a gap.
  - **The instance and a sharer together can forge a shared message.** A fake entry needs a
    matching fake fingerprint row, which only the instance can serve. The forged message can then
    carry any text and any listed device of any user. Likewise, a dishonest instance colluding with
    a sharer can re-attribute a real message to the sharer (or an ally) by serving a row with
    another `uploader_user`, when that user's signed list names the real sender's device id. The
    "shared by" label marks every such row as lower trust; it always names the sharer MLS
    authenticated as the type 7's sender, never a first sharer the bundle claims. A shared row never replaces or outranks a live or restored one, and never takes
    a live message's place as the target of its edits and reactions.
  - **Shared history is not end-to-end authenticated by its sender.** No MLS signature covers it
    on the newcomer's device: the fingerprint row binds the instance's word, and the signed device
    list only the device. A later device list that revokes or drops a sender device retracts that
    device's shared rows, as it does restored ones.
  - **A dishonest instance can keep a DM member's "off" from the others.** An opt-in (`04`,
    type 8) reaches the other members only through the instance. It can accept a member's `off`
    and never relay or serve it, so the other members' devices still read that member's last `on`
    and share with a newcomer the member no longer agrees to. It cannot forge an `on`, which MLS
    authenticates, and anything it does to a row it does serve fails closed (`04`, type 8). This
    sits inside the first residual above: the instance already decides who joins.
  - **A newcomer sees the metadata of messages it never receives.** The fingerprint route serves
    every row inside the channel's depth, so the newcomer learns the sender user and device, the
    epoch and the receive time of messages that were deleted, purged by moderation, or withheld by
    the sharer, and of DM opt-ins, though never their content. Gap detection needs these rows.
- A user who loses every device and the recovery key loses their history.
- A `browser`-tier session trusts the code the instance serves.
- **The community Bot (Bot v2).** A command is sealed to a key only the Bot holds (`10` § Sealed request), so the
  instance relays it and cannot read it, and the Bot's keys and a command's plain text never enter `dillad`'s
  memory. The Bot runs on the instance's host, though: an operator with root there can read the Bot's state
  directory and memory, so against adversary 1 the Bot is trust in the operator, as the host is. The state directory
  holds no text of channel messages; the running Bot's memory holds each while it is opened, and its keys open those
  that come. It does hold what members give the Bot to keep (for example polls, reminders, announcements, welcome texts,
  the music queue, and the moderation log with its reasons), and a post of the Bot's own until the Bot knows whether the
  server took it. What `dillad`
  sees of the Bot:
  - the catalog: command names, descriptions, argument shapes, who may use each command, and the Bot's command key;
  - for each command, that a device of a member sent a sealed request of some size to the Bot at some time, and
    that the Bot answered (and the size of each reply), never the command, its arguments or its answers;
  - hints: which user, Bot channel or call had a state change, and when (never what changed);
  - webhooks: the sender's text in transit. A webhook arrives over TLS at the instance, which forwards it to
    the Bot and keeps nothing of the body; the instance can read it while it passes;
  - the members, roles, permissions and device lists the Bot's feed carries, which the instance holds anyway.

  A music Bot in a call is a member of the call's group and holds its keys, on the instance's host. An operator
  with root there can hear that call and read the lines written in it (`04` § Call state payload) from the time
  the Bot joined until it left. Without a Bot in the call, the host holds no key of it.
- **Bot answers in a state slice (a stated exception).** The core worker opens each Bot answer and publishes it, its
  plain body as hex, in the `botAnswers` slice (the last 32 answers) for the page that shows it. A Bot answer is the
  Bot's reply to this device's own command, not group content, so it is not under the rule that keeps plaintext out of
  state slices; it lives in the worker's memory and the page, and the worker never stores, logs or sends it on.
- **The command key's window.** The Bot rotates each community's command key weekly and keeps the previous one for
  24 hours, so a private key is held for at most 8 days. A leak of the current key lets the leaker open the
  requests sealed to it that they also captured, back to the last rotation and no further, since older keys are
  deleted; it opens no reply (every reply is sealed to a one-time key of the request), and a leaker cannot sign as
  a member. There is no per-request forward secrecy inside the window; this is the trade accepted against MLS's
  per-epoch updates.
- **The keeper.** `dilla.service` keeps two capabilities, `CAP_SETUID` and `CAP_SETGID`, only in a small keeper
  process that `dillad` starts before it serves. The keeper starts and stops the Bot on commands from `dillad`
  over a pipe and does nothing else; the serving `dillad` drops both capabilities from every set before it
  opens a listener. The Bot itself holds none and cannot gain one. A compromise of the serving `dillad` can ask
  the keeper to start or stop the Bot and nothing more; a compromise of the keeper is a compromise of the host.
- **First sight of a user by the Bot** is trust on first push: the Bot pins the account key the instance pushes
  with a user's first device list, as a client trusts a first key until a person compares numbers. The instance
  can therefore hold back or choose that first list; a later push under a different key is held as a pending key
  change and refuses that user's commands (`03` § The community Bot).
- Whether an account is a Bot is the instance's statement. From wire 4 clients judge every leaf's
  credential kind against the instance-signed account-kind attestation (`03` § Account kind
  attestation), so a member cannot make its messages appear as a Bot's; the instance, which holds
  the signing key and defines account kinds, can still attest any kind, and before a client first
  stores an attestation from its instance (only ever wire 2 or 3) its core does not check kind.
  The attestation states the account's kind, not a key's (it binds the instance and the account
  only), so it holds for every key the account presents; trust in each key stays with the pins and
  the person's verification. A shared or restored history row carries no credential, so the kind it
  shows is the instance's attestation of its sender alone, checked under the pinned attestation key;
  with no attestation held for that account it shows as a person.
- **Account sync** (`06-backup-archive.md` § Account record). The settings, read markers, blocks and verifications of
  an account are stored by the instance as sealed objects (backup kinds 4 to 7) under `K_backup`:
  - The instance reads none of their content. It sees that a device wrote a section of one of four padded sizes (4,
    16, 64 or 256 KiB), the version, and when. A device uploads a changed section on a one-minute tick, or at once when the person presses Sync now, so the write times do not follow
    activity closely.
  - A revoked device that kept `K_backup` can still open those objects. This is the known gap of the key's custody
    (`03` § Custody by tier): `K_backup` does not rotate yet, so revoking a device ends its place in groups and its
    writes, not its ability to read what the instance stored before and after. Rotating the account key is a
    follow-up.
  - A revoked device cannot change the record: a section is accepted only when it verifies under the device key of an
    unrevoked device of the newest device list the reader accepted, so writes from a removed device are refused and a
    device whose list revokes the writer writes its own copy over it.
  - A synced verification only confirms a contact's key change this device learned itself from the contact's own
    signed device list (the key the list names is the one verified): it never introduces, pins or accepts a key the
    device has not seen, and a verification of any other key leaves the change pending here.
  - The instance cannot roll a section back: each device keeps, per kind, the newest version and clock stamp it opened
    and ignores anything at or below it. It can withhold a section, so a device then keeps its local state.
  - A listed device whose clock runs up to 24 hours ahead can stall sync writes. Readers refuse a stamp more than 24
    hours past their own clock, but accept one just inside it, and a device that merges it cannot write a later stamp
    until its own time passes it. A local change always wins on the device that made it, and the stall ends on its
    own after at most 24 hours; a device that is still listed can repeat it until it is revoked.
  - The typed recovery key (on every recovery-key entry on the desktop app, including the one that turns sync on) passes through
    the desktop's text-input widget, which keeps a plain copy of the text until the dialog clears it. That copy is
    not zeroised and can remain in freed memory afterwards. The key is parsed in the core, which zeroises its own
    copies; the widget's copy is a known limit, and it lives in this process's memory only.
- **The history archive** (`06-backup-archive.md` § Archive and § Restore). Each device uploads its own chunks of decrypted
  history (backup kind 2) and the devices keep one manifest listing them (kind 3), all under `K_backup`:
  - The instance reads no entry and forges none. A chunk is sealed with AES-256-GCM under `K_backup`, and each chunk and
    each manifest is signed by the writing device's Ed25519 key (DSK), so it cannot invent or alter an entry, a chunk list
    or a sender. Deleting a message, or a moderator's removal, travels as a deletion entry and wins over any restored copy.
    A removal whose signer the device could not verify does not: it hides the message on that device only, so an instance
    that forges removals puts no deletion into the archive (`10-community-bot.md` § Role delegation and human moderation API).
    Chunks that clients before the rule for edits (`06-backup-archive.md` § Archive, "Chunks") wrote may hold an edit of a
    removed message; only the account's own devices can open them.
  - A hostile instance learns the size bucket of each chunk (64 KiB to 4 MiB), how many chunks a device has, and when they
    were uploaded. A device uploads when 1 MiB of new entries waits, or at its daily slot: a fixed second of the UTC day
    it derives from its device id, at the first slot at least 24 hours after the first new entry since its previous
    upload, and only on the fixed sync tick. A slot upload tells the instance only that a new entry came at some point
    in the one to two days before it, never its time of day. A 1 MiB upload is driven by volume, and its time shows
    when that volume was reached.
  - A revoked device that kept `K_backup` can read the archive up to its revocation, and chunks written after it. It cannot
    write a listed chunk: the manifest it signs is refused. It can, however, make the manifest unreadable (a manifest
    written by a revoked device is refused, `E_CORE_WRITER_REVOKED`) until the next write by a current device, which
    reseals the chunk list it holds. The same custody gap as account sync applies: `K_backup` does not rotate yet.
  - The instance can withhold a chunk, or serve one that fails its checks. A restore then reports the chunk once as a gap
    (its device and sequence number) and carries on with the rest. A withheld chunk is lost history on that device, not a
    wrong message.
  - The instance can roll the manifest back to an older version. This is bounded. A device refuses a manifest below the
    newest it accepted (`E_CORE_ROLLBACK`) and keeps writing above the served version until one write lands above its
    floor (the climb back); a reseal goes at most 1,024 versions past the version the device holds. A rollback can hide
    chunks of recent devices until then; it cannot add one.
  - The archive quota (`backups.archive_quota_bytes_per_user`) is the instance's to enforce, and a client that meets it
    drops only its own oldest chunks. An instance that reports a false quota can make devices drop their own old chunks
    from the archive; the messages stay on the devices that hold them.

## Out of scope

Traffic analysis beyond the metadata above; denial of service by the operator; compromise of the
platform CSPRNG or OS keystore; side channels on the device; legal compulsion of the user; the
security of channels in `readable` mode, which is TLS to the instance and nothing more.
