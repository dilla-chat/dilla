# Profile pictures and server icons — design

Status: approved by Jonas 2026-12-15. Plan rulings R1–R6 (docs/superpowers/plans/2026-12-15-avatars-and-server-icons.md) refine the own-record path (synced setting under K_backup) and the icon winner.

## Intent

On 2026-12-05 Jonas named "avatars and server icons" as part of dilla 1.0. On 2026-12-15 he picked it as the first
item in the loop "make this product better than Discord, make sure the UI is perfected". Today every person is a
coloured disc with initials (`dilla-desktop-ui/src/components/avatar.rs`), and every server on the rail is two
letters (`screens/rail.rs:369`). It's the most visible gap against Discord: it shows on every screenshot.

People and servers get real pictures, end to end encrypted. The server stores ciphertext and never sees a face or an
icon.

## Jonas's decisions (2026-12-15)

1. **Encrypted.** The server never sees profile pictures or server icons. This keeps the soundboard's anti-goal: no
   server-readable assets.
2. **Animated from the start.** GIF and animated WebP are accepted for both profile pictures and server icons.
3. **One file, key sent per place.** A person uploads one encrypted picture to their own account storage. Its key
   reaches every server they share, through that server's existing assets group, and every DM they're in, through
   that DM's own MLS group. Server icons use the same pattern within one server.

## Goals

- **Profile picture:** one picture per account, shown everywhere a person's disc is drawn today (the list below).
  It's set, changed and removed from Settings › Profile, with a square crop and a zoom.
- **Server icon:** one icon per server, shown on the rail, in the server header and in the server settings. It's set,
  changed and removed in Server settings › Overview by anyone with Manage server (`PermManageCommunity`, `1<<16`).
- **Animation:** an animated picture plays when the pointer is over it, and always in the profile card and the
  settings preview. Everywhere else it shows its first frame. Reduce motion (Appearance › Motion, or the OS setting)
  always shows the first frame.
- **Fallback:** a missing, still-loading, undecryptable or bad picture falls back to today's initials disc. Nobody
  ever sees a broken-image box or an empty circle.
- **Reach:** a change reaches everyone who can see the picture within seconds, for those online.

## Non-goals (this batch)

- A different picture per server ("server profiles"), banners, profile colours, or avatar decorations.
- Pictures for Bots (Bots keep the 6 px rounded-square initials tile) and webhooks (they keep their existing
  server-fetched avatar).
- Link previews, custom emoji and the emoji picker. These are the next 1.0 items, and they will reuse this storage.
- Showing pictures in OS notifications or the tray. Plain notifications stay as they are; whether a notification
  should carry a face is a separate decision.

## Anti-goals

- **No plaintext:** the server, or anyone reading its disk or database, must never see a picture or a thumbnail.
- **No reach beyond membership:** a picture must not reach people who share no server and no DM with its owner.
- **No foreign authorship:** nobody can make another person's picture show up. Each user's records are signed by one
  of that user's devices and checked. Server icons are checked against Manage server.
- **No UI jank:** a picture must not stall a list, a call or the overlay. Decoding happens off the UI thread, and
  animation must not burn CPU in long lists.

## Constraints

- **Wire version:** the change is shared and needs a bump to **9**. Asset kinds are refused when unknown, not ignored
  (assets spec, "Reuse constraints"). One wire version, no support for older versions: server and desktop ship
  together (server minor bump, next desktop alpha). The managed Bot moves to wire 9 in the same release.
- **Storage:** builds on the soundboard's machinery: the shared blob store, upload confirm and garbage collection, the
  per-community assets group (MLS group kind 4), signed asset records, and snapshots for late joiners.
- **Platforms:** Linux, Windows and macOS, all through the shared `Avatar` component. No platform code.
- **Logging:** nothing logs image bytes, keys, blob ids, user ids, file names or paths.

## Approaches considered

1. **One encrypted file per person, key sent per place.** Jonas picked this. There is one ciphertext in a
   user-scoped reference, and its key travels in a signed record through each shared server's assets group and each
   DM group.
   - Pros: one copy, a change is one upload, and DM-only contacts are covered.
   - Cost: a new user-scoped reference and a new rule for who may read it.
2. **A copy per server and DM,** like a soundboard sound. Each place is separate, which would allow a per-server
   picture later. But it means N uploads per change and N copies stored, and DMs would still need their own path.
3. **A separate MLS group per person,** containing everyone who may see their picture. Dropped: its membership
   changes whenever anyone joins or leaves any shared server.

## The design

### What gets stored

**Accepted inputs:**
- PNG, JPEG or WebP for a still picture; GIF or animated WebP for an animated one.
- Up to 10 MB before processing.
- Decoded size at most 4096 × 4096 for still pictures, and at most 1024 × 1024 for animated ones.
- Animation: at most 300 frames and 15 seconds.
- Anything else is refused in the dialog with a reason.

**Processing on the client, before encryption:**
- Crop to the user's square selection.
- A still picture is resized to 256 × 256 and encoded as PNG, or as JPEG when that's under half the size.
- An animated picture is resized to 128 × 128 and re-encoded as GIF, at most 2 MB. Over the limit, frames are dropped
  evenly until it fits. If it still doesn't fit, the dialog refuses it.
- An animated picture also stores a 256 × 256 still of its first frame, so the still path never decodes the GIF.

**Encryption:** both files go into one blob, encrypted with AES-256-GCM, with aad `"dilla avatar v1"` for a person
and `"dilla icon v1"` for a server. The record's `meta` gives each part's offset and length, so one fetch gets both.

### Server side

**User-scoped reference (new):**
- `PUT /v1/accounts/me/avatar/{blob_id}` uploads the ciphertext. Then `POST .../confirm` makes the reference live,
  and `DELETE /v1/accounts/me/avatar/{blob_id}` removes it.
- At most two live references per user (the current picture and the one replacing it), at most 3 MB each, counted
  against the user's blob quota and the upload-rate meter.
- A third upload returns `409 E_ASSET_LIMIT`.
- A reference with no confirm inside the pending window is garbage-collected like a community one.

**Reading a picture and the list (my call, builder check Q1):**
- `GET /v1/users/{user_id}/avatar` lists the owner's confirmed live references: `blob_id`, the instance's
  `confirmed_ts` and the instance's `created_ts`.
- `GET /v1/users/{user_id}/avatar/{blob_id}` fetches one ciphertext.

Both are allowed when the requester and the owner share at least one community, or one DM in which the owner has
sent at least one message (Jonas, 2026-12-15: anyone can open a DM with any known user id, so opening one alone
must not reveal a picture). Owners can always read
their own. Everything else gets 404, so the response doesn't reveal whether the picture
exists. This is the new read rule, and it's checked on every fetch.

**Server icon:** asset kind **1** in the existing community asset table:
- `MaxBytes 3 MB`, `MaxCount 2` (current plus replacement);
- the manage permission is `PermManageCommunity`;
- the audit action is `community.icon`.

The existing community reference routes serve it unchanged.

**Change notice:** after a user confirms or deletes a picture reference, the server sends a change notice to
everyone who may read it:
- the existing op 54 `community_changed` for each shared community.

That prompts clients to reconcile. The notice carries no picture data. DMs get no server notice: in a DM, the record
itself is the prompt, and a receiver re-reads the owner's list when a record or a remove arrives (my call, builder
check Q4).

**Cleanup:**
- When a user is deleted or disabled, their references are deleted and the bytes unlinked after `blobs.gc_grace`.
- A deleted community's icon goes the same way, as soundboard sounds already do.

### Records and key delivery

**Avatar record** (new asset kind **2**, *user-authored*):
- Fields: the existing nine-element asset record. `kind = 2` and `community_id` is empty.
- Signer: `uploader_device`, one of the owner's devices, signing with its device signature key.
- `meta` holds:
  - `user_id`;
  - `mime` (`image/png`, `image/jpeg` or `image/gif`);
  - `animated`;
  - the width and height of the main image;
  - the offset and length of each part.
- **Remove record:** op 1 with the same `user_id`. It's only a hint, as with sounds.
- **Which record wins (my call, builder check Q1 and Q3):** the server's clock decides, never the uploader's.
  - The current picture is the live reference with the newest instance `confirmed_ts` in the owner's list.
  - A record counts only if that list holds its `blob_id`, confirmed and of kind 2. This is the same rule as
    soundboard rule 2.
  - A remove makes the receiver re-read the list, so a forged remove removes nothing.
  - To clear a picture, the owner DELETEs the reference, then sends the remove.
  - To replace a picture, the owner confirms the new reference, sends the record, then DELETEs the old one.
  - A backdated or far-future `created_ms` changes nothing.

**Authority check, on every receiving client:**
- The record's `uploader_device` must be in the device list of `meta.user_id` as of the reference's instance
  `created_ts` (from the owner's list). This is the same rule as the soundboard's add-time check.
- For a record that arrives through a community assets group, `meta.user_id` must also be a member of that
  community.
- Failing records are dropped, with nothing logged beyond a counter.

**Delivery:**
- **Servers:** when a user sets or removes a picture, their device sends the record, wrapped in the asset envelope
  (op 0 add or op 1 remove), into the assets group of every community they're in.
- **DMs:** the device sends the same record as a new DM control message in every DM group they're in and have sent
  at least one message in (Jonas, 2026-12-15). A DM someone else opened stays on initials until the owner replies;
  the owner's first message in it triggers the send. The DM group is already an MLS group of exactly the right people.
- **Late joiners, servers (my call, builder check Q2):** snapshots don't carry avatar records. They carry sounds and
  the icon, as now. Avatars come on demand:
  - A device asks the assets group for the records of the people it is about to draw, with a new envelope op 4
    `records request`: `kind = 2` and up to 48 user ids.
  - Records come back in op 5 `records`, up to 48 per message.
  - The owner's own online device answers first. Any other member holding the record answers after the soundboard's
    randomised backoff, if no one else has.
  - Both ops count against the existing class-5 limiter.
  - A 10 000-member server costs only what's on screen.
- **Late joiners, DMs:** a new DM gets each participant's current record from that participant's device when the DM
  is created or a member is added, but only from participants who have sent a message in it (the DM's opener counts
  once their first message goes out).
- **Owner's other devices (my call, builder check Q5):**
  - The owner's devices keep their current avatar record in the encrypted history backup, which a new device already
    restores (README:93).
  - A new device then reads `GET /v1/users/{me}/avatar` and matches the newest live reference to the record. It shows
    the picture in Settings even with no shared server or DM.
  - Crash recovery uses the same pair: on start, if the list's newest reference was made by this device and no record
    for it was ever sent, the device resends it.
- A device that has never seen a record shows initials. Once the record arrives, the picture appears.

**Server-icon record** (kind **1**, community-authored): an ordinary community asset record. The receiving client
checks Manage server against the signer at its reference's instance `created_ts`, using the same rule as for sounds. `meta` is the same as
for avatars, minus `user_id`.

### Client storage and cache

- Pictures are fetched on demand (see below), at most 4 at a time, with the existing backoff. A blob that fails to
  decrypt or decode is marked bad and never refetched until a new record names a different blob.
- Decrypted images are cached in the encrypted local store, in a new table keyed by `blob_id`, next to `sound_clips`.
  Entries no current record names are deleted.
- Decoded frames live in memory in a small LRU sized for the visible rows. Images are decoded off the UI thread.
- Which pictures to fetch: everyone the user can currently see in a list, plus everyone in their current call, with
  the user's own picture fetched first. There's no bulk prefetch of every member of a 10 000-member server.

### UI

**The `Avatar` component** gets an optional picture:
- It draws the picture clipped to the existing shape. People are circles. Server icons use the rail tile's existing
  rounded square; how round is the builder's call, matching the rail.
- Presence dots and the speaking ring draw on top, unchanged.
- With no picture it draws exactly what it draws today, so every golden without pictures stays the same.
- The image goes through the existing `rounded_picture` path (`dilla-desktop-ui/src/picture.rs`).

**Call sites** take the picture from the client's avatar cache by user id. That's every place listed in the recon:
- messages, the reply line, member rows, the profile card, the person menu;
- DM rows, the DM trust list, the user panel, mention and command suggestions, search results;
- voice rows and the voice panel, the voice overlay, ring banners, Bot result rows, the settings preview.

**Server rail:** tiles show the icon; with none, they show the initials as today. The server header and the server
settings show it too.

**Settings › Profile, the picture row:**
- The current picture, or initials, with **Change** and **Remove**.
- **Change** opens the file picker, then the crop dialog:
  - the square crop with a circle preview, a zoom slider, and drag to pan;
  - for animated pictures, it plays in the preview;
  - keyboard: arrows pan and +/- zoom.
- **Save** processes, encrypts, uploads, confirms and sends the record. While that runs, the row shows progress.
  Errors use the section's existing error line.
- Drag and drop of an image file onto the picture also opens the crop dialog.

**Server settings › Overview, the icon row:** the same flow, for people with Manage server. Everyone else sees the
icon without the buttons.

**Accessibility:**
- The picture's accessible name is the person's or server's name, as the initials disc has today.
- The crop dialog is fully keyboard driven.
- Animation respects reduce motion (Goals).

**Copy:** every string goes in the strings files, following the existing settings tone.

### Failure modes the builder must handle

- **Offline:** an upload while offline is refused before processing, with the existing offline error.
- **Interrupted:** a crash between upload and record leaves an unconfirmed reference, which garbage collection
  removes. A crash between confirm and the records leaves a live reference no one knows about. On the next start,
  the owner's device resends its current record everywhere if the server lists a live reference newer than the
  record it last sent.
- **Leaving:** a person who leaves a server stops receiving new records. They keep the key to pictures they already
  saw; this is accepted (decision 3).
- **Removed from a DM, or the DM deleted:** the read rule stops their fetches once no shared community or DM remains.
- **Concurrent changes from two devices:** the newest instance `confirmed_ts` wins everywhere.
- **A malicious picture** (a decompression bomb or malformed frames): the dimension, frame and duration caps are
  checked on decode, before any allocation, on the receiving side too. A failure falls back to initials.

### Docs and tests

- **Tests:**
  - wire vectors for the kind 1 and kind 2 records and the DM control message;
  - Go tests for the new routes, the read rule (shares a community, shares a DM, shares nothing → 404), caps, garbage
    collection, and the change notices;
  - Rust core tests for the authority check and which record wins;
  - client integration tests for the settings flow, delivery to a server and a DM, late joiners, removal, and the
    fallback;
  - goldens for the avatar with a picture (circle, presence, speaking ring), the rail icon, the profile card, the
    settings row and the crop dialog.
- **Docs:**
  - user docs in `docs/user/getting-started.md` (profile) and the server settings section;
  - the README "what works" row, which also corrects the two stale history lines found in the audit
    (README:125, :148);
  - protocol `07` (the wire 9 row) and `09` (the new routes);
  - re-shot screenshots.

## Left to the builder

- The exact JPEG and PNG choice threshold, the LRU size and the fetch priority order.
- The crop dialog's layout, within the existing modal and settings styles.
- How the record reaches a DM: a new control-message type or the existing DM control channel, whichever the core
  already supports.
- Task split and ordering. The server, core and wire pieces must land together under wire 9.
