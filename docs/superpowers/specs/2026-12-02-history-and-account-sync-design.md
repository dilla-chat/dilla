# Part C: history for new members and devices, and account sync (design)

Date: 2026-12-02. Loop: "make the application better than Discord". Jonas chose "B now, C spec alongside". This spec
is written while batch 4 (B) is built, and is built after it.

## Intent

The deepest reason a group stays on Discord: a new member opens an empty #general, and a new laptop starts with no
past. Under MLS, people who gain a channel see only messages sent after they join, and a new device gets nothing from
before. Separately, each device keeps its own read markers, block list, verifications and settings, so a second
machine feels like a stranger.

Part C makes:
- a newcomer see a channel's recent history;
- a new device of yours restore your past;
- your personal settings follow you;

without the server ever reading content and without anyone being able to forge another person's words.

**Goals:**
- A member who gains a channel receives its history within the channel's setting, verified and labelled.
- A new device restores your history and synced settings from your encrypted archive, even when your other devices
  are off.

**Non-goals:**
- Proving each historic message with its original sender's signature: a fingerprint check is accepted.
- Live peer-to-peer transfer.
- A rotating account key, as a follow-up.
- Phone apps.

**Anti-goals:**
- A sharer, or the server, inventing or altering text.
- History reaching anyone the access rules don't admit.
- Breaking the 300 s epoch forward secrecy.
- The server learning content, or reading activity timing in real time.

## Today (from the code)

**MLS:**
- Text groups delete past-epoch secrets after 300 s.
- A joiner holds keys from its join epoch on: external commit when online, DS Add otherwise.
- Gaining a channel triggers an external join. Losing it triggers instance Removes.

**Server:**
- Keeps ciphertext for 30 days by default (`retention.ciphertext_days`).
- Stores `(seq, epoch, uploader_device, C, T, recv_ts)` per message for franking. A delete keeps that metadata and drops
  the ciphertext.

**Backups:**
- Root object (kind 0) and state object (kind 1: device list and trust pins), sealed under K_backup = HKDF(recovery
  key).
- The archive is specified (`protocol/06-backup-archive.md`) but not served.
- Enrolled devices do not keep K_backup, so only signup and recovery-key entry can write the state object.

**Local:**
- `app_messages` keeps full envelopes, including `k_f`. `app_read_state` holds one marker per group.
- After batch 4 there are also per-thread markers and a block list.
- `app_settings` is device-local.

## Decisions (Jonas, 2026-12-02)

1. **Depth:** history shared with a newcomer defaults to the **last 30 days** in server channels, per channel
   setting (off / 7 days / 30 days / all), with a hard cap of 10,000 messages or 64 MiB per share. **DMs and group DMs
   share nothing unless every member opts in.**
2. **Trust:** shared history is accepted on a fingerprint check:
   - the newcomer recomputes each message's franking commitment and checks it against the server's stored row;
   - each such message is shown with a subtle **"shared by <name>"** label;
   - missing ranges show a gap marker;
   - live messages stay fully end-to-end verified.
3. **New devices:** restore from an **encrypted archive** on the server, keyed from the recovery key, so restoring
   works when your other devices are off. This builds the archive that `06-backup-archive.md` already specifies.
4. **Account record key:** K_backup now. A removed device that kept the key could still read the record (a known gap,
   as today's state object). A rotating account key, re-keyed on every device removal, is a follow-up.
5. **What syncs:** personal settings.
   - Synced: read markers (channels and threads), block list, safety-number verifications, notification and mute
     settings, appearance and theme, keybindings.
   - Per device: audio and video devices, window layout, system-wide shortcuts, OS integration options.
6. **Fingerprint retention:** the server keeps each message's fingerprint row `(seq, uploader_device, C)` until the
   message is deleted or its channel removed, longer than the 30-day ciphertext, so older history can still be
   verified. About 100 bytes per message, no content.
7. **Who shares:** a new **"share history"** permission. Only members with it, in that channel, may answer a
   newcomer's history request.

## Security decisions (builder-check round)

Jonas, 2026-12-02:

8. **Joiner check:**
   - A sharing device sends history only to a joiner whose device appears in that person's signed device list, so the
     server cannot invent a device.
   - The person must not be in an unverified or changed-key state.
   - Each channel has a rate and volume limit per sharer.
   - Residual, recorded in `protocol/08`: a dishonest server can still admit a real person who should not have access,
     and that person then gets history.
9. **Account record is signed, with security-monotone trust:**
   - Each section is signed by the writing device's own key and checked against the signed device list, so a removed
     device's writes are rejected.
   - Each device keeps a local "newest seen" floor (version and clock) and refuses older copies.
   - "Verified" only ever syncs in the safe direction. A key change un-verifies everywhere. A new "verified" needs a
     valid current device's signature.
10. **Device keys:**
    - A device keeps K_backup from its recovery-key sign-in. Already-enrolled devices ask for the recovery key once to
      turn on sync and archive.
    - Archive chunks and manifests are signed by the writing device's own key, checked against the signed device
      list. No device keeps the account's master signing key (SSK_priv).
    - The `protocol/03` custody table is corrected to match.
    - Several devices writing one manifest use compare-and-swap.
11. **Authorship cross-check:**
    - The sharer includes, for each message, the sender device it saw in MLS and the time.
    - The joiner drops any message where these disagree with the server's fingerprint row. The server alone cannot
      re-attribute or re-date a shared message.
    - The kept fingerprint row is `(seq, epoch, uploader_device, C, T, recv_ts)`.

Controller's calls on the remaining builder-check questions (Jonas can overrule at approval):

- **Fingerprint route:**
  - Readable only by a device with an open, claimed history request for that channel, and only inside the channel's
    depth.
  - A delete keeps the row, as `protocol/02` requires for franking reports. The row goes only when the channel is
    removed.
- **History envelope:**
  - A new envelope type in the 9-element CBOR. Its body names the request id, the joiner's device and the range. It
    has its own upload class.
  - Existing members' clients ignore the type. The rollout bumps the wire minor, so clients that would reject it are
    upgraded first.
  - The joiner accepts only an envelope naming its own device and request, from the server-assigned claimant.
  - The joiner checks the declared size against the cap before downloading or decrypting.
  - A replacement claimant's envelope supersedes an unfinished one. Duplicates are merged by seq.
- **Trigger:**
  - A request is per device, raised when a device gains a channel its *person* did not already have.
  - A new device of an existing member restores from its own archive instead.
  - Resync, heal and re-join do not raise requests.
  - Bulk role grants are batched, one request per person per channel. The server throttles bundle production, and
    joiners queue.
- **DM and group-DM opt-in:**
  - Each member's opt-in is a signed in-group message.
  - The sharing client checks that every current member opted in. In a DM, any member may share.
  - Withdrawing an opt-in stops any share not yet sent.
- **Purged messages and attachments:**
  - "Purged" means deleted or expired under moderation purge, not ciphertext retention: bundles come from the
    sharer's local store.
  - Attachments are referenced, not copied. A blob past its retention shows as unavailable. The archive backs up
    envelopes, not attachment bytes.
  - A bundle over `blobs.max_blob_bytes` is split into parts.
- **Provenance:**
  - Shared history can be re-shared, and keeps its original "shared by" provenance.
  - The archive stores provenance, so restoring never upgrades trust.
  - When one seq arrives from several sources, the copy from the most trusted source wins: live, then archive, then
    shared.
- **Timing:**
  - Read-marker and archive uploads go out at a fixed cadence, padded to size buckets, so the server sees neither
    reading activity in real time nor how much was read.

## Design

### History for new members

1. **Request.** When a device gains a channel (its external join commits), the server records a history request for
   that channel and joiner. Online devices of members holding **share history** in that channel get a gateway signal.
   No content, just "history wanted: channel, joiner, since epoch".
2. **Produce.**
   - The first eligible device to claim the request builds a bundle: the original envelopes (with `k_f`, seq, epoch)
     for messages inside the channel's depth setting, newest first up to the cap.
   - Messages purged or deleted are left out. Edits and deletes are included as their own envelopes.
   - It encrypts the bundle with a fresh random key using the attachment format and uploads it to the blob store,
     expiring after 30 days.
3. **Deliver.**
   - It sends a new **history envelope** (blob id, key, range, sharer) into the channel's MLS group, after the joiner's
     join commit.
   - Every current member already holds that history, so delivering the key group-wide leaks nothing new.
   - Claiming is server-arbitrated: one sharer per request. A sharer that goes quiet loses its claim after a timeout,
     and the next eligible device may claim.
4. **Verify and import.**
   - The joiner fetches the fingerprint rows for the range from a new server route. Rows are served after the
     ciphertext expires (decision 6).
   - It recomputes each message's commitment from the envelope and `k_f`, and drops any that don't match.
   - It revalidates each sender against the signed device-list history.
   - It imports the rest into `app_messages` with provenance "shared by <sharer>". Missing seq ranges become gap
     markers.
5. **Policy.** The channel's depth setting lives in the server-readable channel policy and is enforced by the sharing
   client. DMs and group DMs use a per-member opt-in, and history flows only when all have opted in. This later
   unblocks adding people to a group DM with history.

### History for new devices: the archive

- Each native device keeps K_backup sealed in its identity record. This is a new prerequisite; today only
  signup or recovery holds it.
- Devices append decrypted envelopes to the archive in SSK-signed chunks, the format of `06-backup-archive.md`, sealed
  under K_backup and served under new backup kinds.
- Chunks are written in the background, debounced. Upload timing must not reveal reading activity in real time.
- A new device, after recovery-key sign-in, restores the archive into `app_messages` with provenance "your archive",
  then continues live.
- Archive size and retention follow the server's backup quota. Quota numbers are the builder's call, in config.

### Account record (sync)

- New backup kinds, one per section: settings, read markers, blocks, pins. Each is about 256 KiB and sealed under
  K_backup, so a moving read marker doesn't rewrite everything.
- **Merging** (per field):
  - read markers take the maximum;
  - blocks, pins and settings use last-writer-wins per key with a hybrid logical clock;
  - a changed identity key (UMK) for a pinned person resets its "verified" flag.
- Writes use compare-and-swap on the server: version / If-Match, 409, then merge and retry.
- Read-marker uploads are debounced (about 30 s, builder's call), so the server cannot see activity timing in real
  time.
- Per-device settings (decision 5) never leave the device.

## Threat model

- **Malicious sharer:** can withhold messages (shown as gaps), but not forge or alter them; commitments fail.
- **Malicious server:** can withhold, or serve a wrong channel policy. Faking a message needs a matching fake
  fingerprint row, i.e. server collusion. The "shared by" label and lower-trust styling keep that visible.
- **Removed member:** gets no new history keys; they are out of the group. Old history they held is unchanged.
- **Compromised member device:** could already read everything it held; bundles add nothing.
- **Revoked own device that kept K_backup:** can still read the archive and account record (decision 4's known gap,
  closed by the rotating-key follow-up).
- **Forward secrecy:** epoch secrets are never exported. Only envelopes the sharer legitimately held are re-shared.

## Scope and order

1. Prerequisites: K_backup kept on native devices; backup kinds 2+ with compare-and-swap; the server keeps
   fingerprint rows past ciphertext expiry.
2. Account record sync (smallest user-visible win).
3. Archive and new-device restore.
4. New-member history: request, claim, bundle, history envelope, verify and import, channel policy, the share-history
   permission, DM opt-in.
5. Follow-ups: rotating account key; adding people to a group DM with history.

Each step ships on its own. All of it is E2EE and protocol work: opus builds and opus reviews every task, and the
protocol docs (`protocol/01`, `02`, `04`, `06`) are updated with each step.

## Left to the builder

- Wire formats and field names.
- Claim timeouts.
- Debounce intervals.
- Quota numbers.
- Label and gap-marker styling, in the house style, with strings through the catalogue.
