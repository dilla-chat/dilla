# Share quality badge Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every screen-share tile shows the resolution and frame rate shared: the sharer's chosen quality, plus what this viewer actually gets when that is lower.

**Architecture:** The sharer's chosen quality (height and fps) travels to the call's other devices over the existing end-to-end encrypted call channel, the same one the soundboard and the share/camera cues use. Each viewer measures what actually arrives on its own frame feed (`screens/voice/frames.rs`): the decoded height, and the frame rate over a 1 s window. A small badge on the share tile renders both. The video stage redraws only the video view per frame (smooth-video fix round 2), so the badge must not ride on per-frame renders. It updates at most once a second, through its own small view or the tile's cached overlay.

**Tech Stack:** Rust, GPUI (dilla-desktop-ui, dilla-desktop), dilla-client call wire.

**Spec:** Jonas, 2026-12-16, in chat: "Also, the share should show the resolution and fps shared". Answers to the two prompts:
- the badge shows **Both**, the setting plus the live value when it is lower;
- it sits **Always on the tile**.

There is no design handoff for the badge. It follows the Signal tile overlays (mono, the existing tile pill tokens). Any deviation from the Signal look goes to Jonas.

## Global Constraints

- **Format:**
  - The setting reads `{height}p{fps}`, e.g. `1080p60`, `720p30`. The "Source" option shows the source's real height, e.g. `1440p60`.
  - When the viewer's live height or fps is lower, the badge reads `{setting} · now {height}p{fps}`, e.g. `1080p60 · now 720p15`.
  - "Lower" means the height is below the setting's, or the fps is below 90 % of the setting's for 3 s in a row, so a single slow second does not flicker it.
  - The badge text comes from `strings.rs` keys, with the numbers as arguments.
- **Placement:**
  - Always shown on screen-share tiles, on the stage, in the grid and in the DM call box. It goes in the tile's top-right corner, beside the existing LIVE/name overlays, in the same pill style.
  - Camera tiles get no badge.
  - The sharer's own preview tile shows only the setting.
- **Timing:**
  - Live values update at most once a second.
  - The badge never forces a per-frame render of anything but the video view.
- **Privacy:**
  - The setting travels only over the end-to-end encrypted call channel. Never put it in LiveKit metadata, attributes or track names.
  - Never log heights, fps, names or ids per frame. The one existing per-call connection log line stays as is.
- **Accessibility:**
  - The badge text is part of the tile's accessible name: "{name}'s screen, 1080p 60 frames per second, now 720p 15". Use a strings key.
  - The badge is not a separate tab stop.
- **Older devices:** a sharer whose device sends no setting (an older version in the call) shows the live value only.
- **Wire:** if a new call-channel message kind is needed, it rides wire 10, which this batch already bumps. No new wire number.

## Review Focus

1. **The sharer changes quality mid-share.** Every viewer's badge updates within 2 s.
2. **A viewer on the low simulcast layer.** The badge reads `· now 720p15` and recovers when the layer goes back up.
3. **The share restarts or changes source.** There is no stale setting or live value from the previous share.
4. **Several shares at once, from two people.** Each tile shows its own values.
5. **A late joiner.** The setting reaches someone who joins mid-share. The sender re-sends it on join, or it is part of the state a joiner receives.

---

### Task 1: The setting on the wire, and the live measurement

**Files:**
- Modify: the call-channel message types in `clients/desktop/dilla-client/src/calls/` (wherever soundboard play and share cues are sent)
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/session.rs` (send on share start, on a quality change and when someone joins; receive into the voice state)
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/frames.rs` (live height and fps per stream, sampled at 1 Hz)
- Test: the `dilla-client` calls tests, and `dilla-desktop` voice session unit tests

**Interfaces:**
- Produces: `ShareQuality { height: u16, fps: u8 }`, and per share stream `ShareBadge { setting: Option<ShareQuality>, live: Option<ShareQuality> }` readable from the voice state for a `StreamKey`.

- [ ] **Step 1: Failing tests.**
  - `the_share_setting_reaches_every_device_in_the_call`
  - `a_quality_change_is_sent_again`
  - `a_late_joiner_gets_the_setting`
  - `live_quality_is_measured_once_a_second`: 60 frames in 1 s at 1080 high gives `1080p60`.
  - `a_restarted_share_forgets_the_old_values`
- [ ] **Step 2:** Run them and confirm they fail.
- [ ] **Step 3: Implement.** Reuse the encrypted call channel's existing send and receive. The live sampler counts frames per stream in `frames.rs` and publishes at most once per second.
- [ ] **Step 4:** Run the tests and confirm they pass. Run clippy `-D warnings` on the touched crates.
- [ ] **Step 5:** Commit: "client: a share tells the call its quality, and viewers measure theirs".

### Task 1b: The call-state class (wire 10)

Jonas, 2026-12-16: "New call-state class". The sharer's setting travels as an MLS application message in the call group, upload class 6, in the same way as a sound play (class 3).

**Files:**
- `internal/ds/classes.go`: `UploadClassCallState uint8 = 6`; `maxUploadClass`; the call-group row takes 6.
- `internal/api/soundgate.go`, or wherever DM / group-DM calls refuse 3 and 4: class 6 is allowed in community, DM and group-DM calls alike.
- Rate limit: at most 4 class-6 posts per device per 10 s.
- `protocol/02` § Upload class: document class 6 and its AAD.
- `core/dilla-core` and `core/dilla-core-wasi` exports:
  - seal and open with AAD `"dilla call state v1"`;
  - the body is CBOR `{1: kind(uint, 1 = share quality), 2: stream (the screen track's key), 3: height(uint), 4: fps(uint)}`, with unknown keys ignored;
  - an `exports.rs` AAD table entry, mirroring `call_play_send` and `apply_play_row`.
- `dilla-client` sends and receives, and `dilla-desktop` feeds `ShareBadge.setting` for remote tiles.
- **When the sender sends:**
  - when a share starts;
  - when its quality changes;
  - when anyone joins the call while it is sharing.

**Rules:**
- **Height:** send the height actually published. That's the setting's height, capped at the source's height, so a small window never reads as lower.
- **Older senders:** if no message has arrived, `setting` stays `None` and the badge shows live only.
- **Hostile input:** a message from a device that is not in the call, or is not the stream's owner, is ignored. A malformed body is ignored, and so are height > 8640 and fps > 240.
- **Privacy:** never log heights, fps, ids or names.

**Tests:**
- Go: class 6 accepted in community, DM and group-DM calls; refused in other group kinds; the rate limit; the advertisement includes it.
- Core: a round trip; the wrong AAD is refused; garbage is refused.
- Desktop/client:
  - a mid-share change reaches the viewer within 2 s;
  - a late joiner gets the setting;
  - a share restart clears it;
  - two sharers stay separate;
  - a non-owner's message is ignored.
- One dillad-backed ignored end-to-end test: sharer at 1080p60, and the viewer's badge setting reads 1080p60.

**Commit:** `wire 10: the call-state class carries a share's quality`

### Task 2: The badge

**Files:**
- Create: `clients/desktop/dilla-desktop-ui/src/components/share_badge.rs`
- Modify: the share tile overlay in `dilla-desktop-ui`, the stage, grid and DM call box tiles, and `strings.rs`
- Test: ui crate unit tests and `dilla-desktop/tests/voice.rs` automation tests. Add one golden per state for Task 5 of share-flow to bless.

**Interfaces:**
- Consumes: `ShareBadge` from Task 1.

- [ ] **Step 1: Failing tests.**
  - `the_badge_reads_the_setting`: `1080p60`.
  - `a_lower_live_value_is_added_after_three_seconds`: `1080p60 · now 720p15`.
  - `one_slow_second_does_not_flicker`
  - `an_older_sharer_shows_the_live_value_only`
  - `the_badge_is_in_the_tiles_accessible_name`
  - `the_own_preview_shows_only_the_setting`
  - `a_badge_change_renders_no_panel`: with the render counters from smooth-video fix round 2, a badge update renders only the tile's overlay.
- [ ] **Step 2:** Run them and confirm they fail.
- [ ] **Step 3: Implement.** Use the same pill as the tile's name and LIVE overlays: the existing tokens, mono, no new colours.
- [ ] **Step 4:** Run the tests and confirm they pass. Run the parity `screen` tests and clippy.
- [ ] **Step 5:** Commit: "desktop: a share tile shows the quality shared, and what you get".

### Task 3: Who is watching

Jonas asked on 2026-12-16 to "show how many is watching the stream like discord". His answers to the three prompts:
- everyone in the call sees it;
- the tile shows a count, and hover or focus lists the watchers' names;
- "watching" means the share is on their screen.

**Wire 10, call-state class 6, kind 2 "watching"**
- Payload: `[v=1, kind=2, streams, seq]`.
  - `streams` is an array of the 16-byte stream keys this device is watching, at most 16, no duplicates, strictly ascending.
  - `seq` follows the same rule as kind 1.
- The decoder dispatches on `kind`:
  - kind 1 keeps its exact 6-element shape;
  - kind 2 is exactly 4 elements;
  - any other kind is `E_CALL_STATE_STRUCTURE`.
- Update protocol/04 and protocol/07, and add vectors from the TS reference: one good kind 2 case, plus rejects for 17 streams, a duplicate, unsorted keys, a 15-byte key and a wrong length.
- One message carries the device's whole watched set and replaces that device's previous set.

**What counts as watching**
- The stream's video is drawn on this device: on the stage, in the grid, full screen, in the DM call box, or in Your share for the sharer's own preview.
- The window is not minimised and not hidden.
- Drawing must stay the same for 2 s before a change is sent, so scrolling or a quick tab switch doesn't send anything.
- Read it from the video layer's slots after prepaint. The layer already knows which stream keys it painted; it must not cause any extra render.

**Sending**
- Send when the debounced set changes, and again 3 s after an epoch move, so late joiners get it. Use the existing Pacer and bucket.
- When the call ends or the device leaves, nothing is sent: viewers prune by roster.
- The sharer never counts toward their own stream.

**Count and list**
- Count distinct users, not devices.
- A user counts while any of their devices watches.
- Prune on roster change and when the share stops.

**UI**
- An eye glyph plus the count, in the same pill row as the quality badge, on every screen-share tile, for everyone in the call.
- Hide it at 0.
- Hover or keyboard focus shows a small list of the watchers' avatars and names, in the same style as the existing tile tooltips/popovers, with a maximum of 8 rows and then "+N more".
- The count is part of the tile's accessible name ("3 watching") through a strings key. The list is reachable by focus: one tab stop on the count, Escape closes it.
- The pill updates through the layer like the quality badge does: a change redraws only the layer.

**Privacy**
- The set travels only over class 6, never LiveKit metadata.
- Nothing logs who watches.

**Tests**
- Go: class 6 is unchanged, and still capped at 1 KiB.
- Core: kind 2 round trip, plus the rejects.
- Client:
  - the set replaces the previous one;
  - distinct-user counting;
  - a late joiner gets the sets;
  - the roster prune;
  - the sharer is excluded.
- Desktop:
  - the 2 s debounce;
  - minimised means not watching;
  - the layer-derived set causes no extra renders;
  - hiding at 0;
  - the list caps at 8 then "+N more";
  - the accessible name;
  - Escape closes the list.
- One ignored dillad e2e test: a viewer watching is seen by the sharer as "1 watching", and drops to 0 after the viewer minimises.

**Commit:** "wire 10: everyone in a call sees who watches a share"
