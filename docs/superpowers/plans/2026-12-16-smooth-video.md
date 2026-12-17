# Smooth call video — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.

**Goal:** Screen shares and cameras play smoothly for every viewer.

**Why:** Jonas (2026-12-16): "its really laggy for the viewers … we all have this issue". It happens at 1080p30 too,
and with a Windows sharer. The investigation is in `.superpowers/sdd/2026-12-16-emoji-and-link-previews/share-lag-report.md`.

**Spec:** this plan. It has no separate spec; the causes are in the report.

## Global Constraints

- The network fix (forwarding 7882/udp to CT 144) is a Homelab change and needs Jonas's approval. It is not in this
  plan.
- **No addresses in logs.** Connection logs carry only the candidate type (host/srflx/prflx/relay), the protocol
  (udp/tcp) and the relay protocol (udp/tcp/tls).
- **Decode stays off the UI thread.** The UI thread does no per-frame copy of the whole frame and no per-frame clone
  of the app state.
- **Repaints come from frame arrival.** A new remote frame repaints only the video element's view, at most once per
  display frame. There is no 33 ms poll loop for video.
- **Publish defaults:**
  - Screen share: simulcast on, with one lower layer (≤ 720p, ≤ 15 fps, ≤ 1.2 Mb/s) under the chosen one.
  - Degradation preference: `maintain-framerate` for camera, `balanced` for screen.
  - The bitrate cap is `min(estimate, instance cap)`.
  - Adaptive stream and dynacast are on for subscribers.
  - Keep VP8 unless H264 hardware encoding is available on the platform's libwebrtc build. If it isn't, report it;
    don't add it in this batch.
- **Sender pacing:** one timer. Capture is driven by frame arrival, and frames are scaled before conversion where the
  source is larger than the target.

## Review Focus

1. A 4K Source/60 share watched on a slow link drops to the lower layer and doesn't freeze.
2. A window with many tiles (5 cameras and 1 share) keeps the UI responsive: typing in the composer doesn't lag.
3. A share stopped mid-frame leaves no stale frame and no leaked texture.
4. A viewer joining mid-share gets a keyframe within 1 s.
5. The connection log line never prints an IP or a port.

### Task 1: Log the chosen connection

**Files:** `clients/desktop/dilla-client/.../room.rs` (2 s link read, ~458-489); test.

- [ ] Failing test: the link summary formats `relay/tls` or `host/udp`, and the formatted line has no address
  (`the_connection_line_names_type_and_protocol_only`).
- [ ] Implement: info-level `call link: candidate=<type> proto=<p> relay=<p|->`, logged only on change.
- [ ] Commit: "client: log the call's connection type".

### Task 2: Frames repaint the video, not the app

**Files:**
- `dilla-desktop/src/screens/voice/session.rs` (~1977-1994);
- `dilla-client/src/client.rs` (~2590/2669/2677);
- `dilla-desktop/src/app.rs` (~1543), `shell.rs` (~535);
- `screens/voice/mod.rs` (poll loop ~1679-1718; image upload ~4598-4604);
- tests.

- [ ] Failing test: N remote frames cause no `App` state publish, and they repaint only the video view
  (`remote_frames_do_not_rebuild_the_app`).
- [ ] Failing test: a frame is shared, not copied, from decode to `RenderImage`
  (`a_frame_reaches_the_image_without_a_copy`). Alternatively, count allocations per frame.
- [ ] Implement:
  - a per-stream frame slot (`Arc<Mutex<Option<Frame>>>` or similar) with a waker that calls `notify` on the
    video's entity, coalesced per display frame;
  - remove video from the global state publish and from the 33 ms loop;
  - convert I420→BGRA once, off the UI thread, into the image the renderer uses.
- [ ] Commit: "desktop: video frames repaint their tile, nothing else".

### Task 3: Publish and subscribe settings

**Files:** `room.rs` (~1246-1247, ~1978-1983); `ShareOptions` estimate; tests.

- [ ] Failing tests:
  - `a_screen_share_publishes_a_lower_layer`;
  - `the_bitrate_respects_the_instance_cap`;
  - `degradation_preference_per_source`;
  - `subscribers_use_adaptive_stream_and_dynacast`.
- [ ] Implement per Global Constraints.
- [ ] Commit: "client: simulcast screen shares and cap their bitrate".

### Task 4: One pacing timer on the sender

**Files:** `dilla-media/src/sources/desktop*` and its publisher loop; tests.

- [ ] Failing test: with a fake capturer at 60 fps and a 30 fps target, frames go out at an even 33 ms ±2 ms and
  are scaled before conversion (`frames_leave_evenly_at_the_target_rate`).
- [ ] Implement: capture drives sending; drop frames to the target rate; scale, then convert.
- [ ] Commit: "media: pace a share by its frames".

Verification: the new tests; the desktop `--lib`; `tests/voice.rs` and `tests/share.rs`; the `dilla-client` tests;
clippy `--all-targets -D warnings`. Then a live check with Jonas and a friend: a 1080p30 share, and Source/60, with
the connection line read from both logs.
