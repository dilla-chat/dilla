# Connection statistics (voice panel): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to carry out this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pressing the voice panel's signal bars opens a "Connection" popover with ping, jitter, loss, a 60-second
ping graph, the audio, share and route rows, and a Copy button that puts a name-free report on the clipboard.

**Architecture:**
- **dilla-media.** A new `conn_stats.rs` holds pure readers over recorded `get_stats` reports (jitter, the
  microphone's send, inbound audio bytes, per-source video sends) and a `ConnRead` built from them;
  `Call::conn_read()` is one `get_stats` that logs nothing. The room loop reports the SDK's Reconnecting /
  Reconnected as two new `MediaEvent`s.
- **Session.** A new `screens/voice/conn.rs` holds the session-side state: `LinkHealth` (reconnects),
  `PingRing` (60 samples), `ConnSampler` (rates between 1 s reads) and the `ConnSnapshot` the UI reads. The call
  loop gains a separate 1 s arm, armed only by `Command::ConnStats(true)`; the 2 s dock read, the RTT report and
  `CALL_STATS` are untouched.
- **UI.** The bars become `voice-dock-bars` (the tooltip moves to them). A new `screens/voice/stats/` module holds
  the pure presentation (`model.rs`: limits, pill, hint, units, graph, Copy text) and the popover (`mod.rs`), drawn
  by `voice::dock` beside the soundboard picker and "Your share", with one-of-three exclusivity.

**Tech stack:** Rust 2024 (GPUI, crates `dilla-media`, `dilla-desktop`, `dilla-desktop-ui`, `dilla-client`, the
`automation` and `test-hooks` features); vendored livekit 0.11.0 / libwebrtc 0.4.1 stats types
(`core/vendor/libwebrtc/src/stats.rs`); TypeScript string and token sources with their Node generators; parity
goldens (`clients/desktop/parity`).

**Spec:** `docs/superpowers/specs/2026-12-18-connection-stats-design.md` (amended 2026-12-18; its "Decisions"
section is binding). References: `docs/design/signal/voice-panel/connection-stats.html` and
`png/connection-stats.png`. Code map: `.superpowers/conn-stats-recon.md` (file:line evidence, C1–C18).

**Branch and version:** `feat/connection-stats`, cut from `main` after the settings redesign merges. It ships in
the desktop alpha after alpha.44. Client only: no wire change, no server release.

`D/` = `clients/desktop/`, `dd` = `D/dilla-desktop/src/screens`, `ui` = `D/dilla-desktop-ui/src`,
`dm` = `D/dilla-media/src`, `M` = `dd/voice/mod.rs`, `P` = `dd/voice/panel.rs`, `S` = `dd/voice/session.rs`.

**Execution:** subagent-driven. Model per task is in each heading: opus for `dilla-media` and the session (protocol
adjacent), sonnet for UI, haiku for docs. Tasks run in order, except Tasks 1 and 2 may run side by side
(disjoint files: strings, tokens and the UI crate against `dilla-media`; cargo commands one at a time).

---

## Global Constraints

Every task follows these. A task's own text never relaxes them.

- **Logging:** log nothing new. `Call::conn_read` does not call `log_paths`; the reconnect events, the sampler, the
  popover and Copy write no log line.
- **Server:** never change what `CALL_STATS` sends, nor the RTT report (`report_rtt`), nor `LINK_EVERY` (2 s),
  `LINK_STALL` (1.5 s) or `STATS_EVERY`. The side bug in "Not in this plan" stays as it is.
- **Strings:** new copy in `D/strings/*.ts` (a new `connectionStats.ts` spread into `en.ts`), then
  `node scripts/gen-gpui-strings.mjs`. Never hand-edit `D/dilla-desktop/src/strings.rs`; `--check` passes.
- **Tokens and icons:** `D/design/tokens.ts` and `D/design/icons.ts`, then `node scripts/gen-gpui-tokens.mjs`.
  Never hand-edit `ui/tokens.rs`, `ui/icon_names.rs` or `ui/assets/icons/*.svg`; `--check` passes. Every icon
  needed exists (`Copy`, `X`, `Check`, `TriangleAlert`, `Lock`).
- **Layout:** no `px(<digit>)` under `D/dilla-desktop/src/screens/` (tests included). The guard is
  `no_window_coordinates_in_screens` (`D/parity/tests/screen.rs`); never raise `D/parity/screens-px-baseline.txt`.
  Every metric is a named constant in `dd/voice/stats/mod.rs`'s `m` module (or `P`'s metrics for the bars).
- **Copy discipline:** every UI string goes through `t()` / `tf()`. The one exception is the Copy text, which is
  English regardless of locale by spec: its keys and words are `const &str` in `stats/model.rs`, nowhere else.
- **Copy privacy:** the Copy text contains no user name, display name, user id, device id, IP address, channel
  name or server name. The media server's host is the one allowed name.
- **Keyboard-first:** every new control is reachable by Tab, pressed by Enter and Space, closed by Esc where it
  opens something; focus is never lost (it goes back to the bars after Esc or Close).
- **Accessibility:** `dilla_parity::a11y::Tree::lint` is clean on every screen this touches (24 px targets, role
  and name on every focusable node).
- **Spec values verbatim:** limits (ping >= 150 / > 300 ms, loss >= 2 / > 5 %, jitter >= 30 / > 60 ms, audio
  < 24 kb/s while speaking), the popover's 380 / 8 / 8 / 10 / 12 geometry, the 334 × 40 graph, the 1 s read with a
  900 ms stall, the 60-sample window, the 2 s "Copied" footer, the 10 s graph-name throttle.
- **Cargo and disk:** one cargo command at a time, `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg`; never
  `cargo clean`; `npm run target:cap` after each task; `df -h /home` before `ci:local`.
- **Scope:** change nothing outside `~/Repositories/dilla`.
- **Git:** stage with `git add <paths>`, commit with `git commit -s --only <paths> -F <msgfile>`; never `git add -A`,
  never stash, no `&&` or `;` chains. Every commit message ends with:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`
- **Before the push:** the fast local check (fmt, lint, `--changed`, scripts, docs); the full suite runs on GitHub.

## Review Focus

The five ways this is most likely to hurt a person, which the spec implies and no single test owns. Each has its
pinning test in the task named.

1. **Copy leaks a name or an id.** A person pastes it into a public bug report; any user, device, channel or
   server name, id or IP in it is a privacy breach. Pinned by `copy_text_has_no_name_or_id_from_the_state`
   (Task 5), which seeds every name and id the state holds, and by `copy_uses_the_host_only` (Task 5).
2. **The 1 s read keeps running after the panel closes or the call ends.** It would cost CPU for nothing and keep
   samples of an old call. Pinned by `conn_ticks_stop_on_close_and_on_call_end` (Task 4) and
   `closing_sends_conn_stats_off_and_leaving_drops_the_snapshot` (Task 7).
3. **Focus fights with the soundboard picker or "Your share".** `picker::close` defers focus to its button, which
   would steal focus from the newly opened statistics (and the reverse). Pinned by
   `opening_the_stats_closes_the_picker_and_keeps_focus_in_the_stats` and its reverse (Task 7).
4. **An inert (leaving) panel still reacts.** R7: a panel drawn during its exit has no handlers. Pinned by
   `an_inert_panel_has_no_bars_button_and_no_tooltip_line` (Task 6).
5. **A reconnect or a same-channel rejoin closes the panel or resets the count.** The person opened it exactly
   because the call is shaky. Pinned by `a_reconnect_keeps_the_stats_open_and_the_pill_says_connecting` and
   `a_same_channel_rejoin_keeps_the_stats_open` (Task 7), and `link_health_counts_a_same_channel_rejoin` (Task 3).

---

### Task 1: strings, tokens and the 26 px icon button (sonnet)

**Files:**
- Create: `D/strings/connectionStats.ts`; `docs/design/flows/20-connection-stats.md` (a "## Copy" section listing
  every key as `` `key='value'` ``); `D/strings/strings.flow20.test.ts` (modelled on `strings.flow19.test.ts`,
  prefix `voice.stats.`).
- Modify: `D/strings/en.ts` (spread `connectionStats`); `D/design/tokens.ts` (a `stats` group);
  `ui/components/icon_button.rs` (`IconButtonSize::S26`).
- Regenerate: `D/dilla-desktop/src/strings.rs`, `ui/tokens.rs`.

**Interfaces:**
- Produces: the keys below (exact copy), and `IconButtonSize::S26` (side `stats::ICON_BUTTON` = 26, glyph
  `stats::ICON_BUTTON_GLYPH` = 14).
- Reused, not added: `voice.dock.details.ping` "Ping", `voice.dock.details.loss` "Packet loss",
  `settings.voice.lightweight` / `.automatic` / `.off`.

Keys (`voice.stats.` prefix omitted):
- `title` "Connection"; `bars` "Connection details"; `more` "Press for more"; `copy` "Copy statistics";
  `close` "Close"; `copied` "Copied. Paste it into a bug report."; `copiedSpoken` "Copied.";
  `footer` "Measured on this device, once a second while this is open."
- `pill.good` "Good", `pill.weak` "Weak", `pill.bad` "Bad", `pill.connecting` "Connecting", `pill.paused` "Paused".
- `tile.jitter` "Jitter"; `unit.ms` "ms"; `unit.pct` "%".
- `graph.title` "Ping · last 60 s"; `graph.range` "min {min} · avg {avg} · max {max} ms";
  `graph.name` "Ping over the last 60 seconds: lowest {min}, average {avg}, highest {max} milliseconds.";
  `graph.nameEmpty` "Ping over the last 60 seconds: not read yet."
- `hint.loss` "Packets are getting lost, so voices may cut out. A cable or a spot closer to the router usually
  helps."; `hint.ping` "Your ping is high, so others hear you late. Something else on your network may be using
  the line."; `hint.jitter` "Your connection is uneven, so voices may sound choppy."; `hint.relay` "Your network
  blocks a direct path, so the call is relayed. That adds delay."
- `section.audio` "Audio", `section.share` "Your share", `section.camera` "Your camera", `section.route` "Route".
- `row.sending` "Sending", `row.receiving` "Receiving", `row.lostOut` "Lost on the way out", `row.noise` "Noise
  suppression", `row.codec` "Codec and bitrate", `row.heldBack` "Held back by", `row.server` "Media server",
  `row.path` "Path", `row.encryption` "Encryption", `row.decryptFailed` "Frames that could not be decrypted",
  `row.since` "In this call for".
- `audio.send` "{codec} · {khz} kHz · {rate}"; `people.one` "1 person · {rate}"; `people.other`
  "{n} people · {rate}"; `lost` "{lost} of {sent} packets"; `video.size` "{w} × {h} · {fps} fps";
  `video.codec` "{codec} · {rate}".
- `held.none` "Nothing", `held.bandwidth` "Your upload speed", `held.cpu` "Your processor", `held.other`
  "Something else".
- `path.direct` "Direct · {proto}", `path.relayed` "Relayed · {proto}"; `proto.udp` "UDP", `proto.tcp` "TCP",
  `proto.tls` "TLS".
- `e2ee` "End to end"; `paused` "Paused".
- `kbps` "{n} kb/s"; `mbps` "{n} Mb/s"; `minutes` "{m} min"; `hours` "{h} h {m} min"; `reconnects.one`
  "1 reconnect"; `reconnects.other` "{n} reconnects"; `since` "{time} · {reconnects}".

- [ ] **Step 1: write the failing tests.**
  - `strings.flow20.test.ts`: `strings: every flow-20 copy key equals en.ts byte for byte, and no key is missing
    from the flow` (as flow 19's first test, prefix `voice.stats.`, `own.length` equals the list's length) and
    `strings: no flow-20 value uses a forbidden UI word` (`FORBIDDEN` from `scripts/check-ui-copy.mjs`).
  - `icon_button.rs` unit test `s26_is_26_square_with_a_14_glyph`: `IconButtonSize::S26.side() == px(26.0)` and its
    glyph is `px(14.0)`.
- [ ] **Step 2: run them.** `node --test D/strings/strings.flow20.test.ts`; `npm run cargo -- test -p
  dilla-desktop-ui --lib icon_button --locked`. Expected: FAIL (missing module, missing variant).
- [ ] **Step 3: implement.** Write the module, the flow doc and the token group; add `S26` to `side()` and the
  glyph match; regenerate both generated files.
- [ ] **Step 4: run the tests** above, `node --test D/strings/strings.test.ts`, and both generators with `--check`.
  Expected: PASS.
- [ ] **Step 5: commit** "strings: connection statistics copy, flow 20, and the 26 px icon button".

---

### Task 2: stats readers in dilla-media (opus)  [may run beside Task 1]

**Files:**
- Create: `dm/conn_stats.rs` (types, pure readers, `#[cfg(test)] mod tests` building fake `RtcStats` as room.rs's
  tests do at `dm/room.rs:3149` onward).
- Modify: `dm/lib.rs` (`mod conn_stats; pub use conn_stats::*;`); `dm/room.rs` (`Call::conn_read` beside `link`
  at :2000; nothing else).

**Interfaces:**
- Consumes: `rtt_ms_of`, `link_path_of`, `LinkPath` (room.rs); `ShareKind` (`dm/capture_source.rs`); stats types
  from `livekit::webrtc::stats`.
- Produces:

```rust
pub struct LocalSources { pub mic: Option<String>, pub camera: Option<String>, pub screen: Option<String> } // local track ids
pub enum Limitation { None, Bandwidth, Cpu, Other }
pub struct MicSend { pub mime: String, pub clock_hz: u32, pub bytes_sent: u64, pub packets_sent: u64, pub remote_lost: Option<i64> }
pub struct VideoSend { pub source: ShareKind, pub width: u32, pub height: u32, pub fps: f64, pub limit: Limitation, pub mime: String, pub bytes_sent: u64 }
pub struct ConnRead { pub rtt_ms: Option<u32>, pub jitter_ms: Option<u32>, pub mic: Option<MicSend>,
                      pub inbound_audio_bytes: HashMap<String, u64>, pub videos: Vec<VideoSend>, pub path: Option<LinkPath> }
impl ConnRead { pub fn of(publisher: &[RtcStats], subscriber: &[RtcStats], sources: &LocalSources) -> ConnRead; }
pub fn jitter_ms_of(publisher: &[RtcStats], subscriber: &[RtcStats]) -> Option<u32>;
pub fn mic_send_of(publisher: &[RtcStats], mic: Option<&str>) -> Option<MicSend>;
pub fn video_sends_of(publisher: &[RtcStats], sources: &LocalSources) -> Vec<VideoSend>;
impl Call { pub async fn conn_read(&self) -> Option<ConnRead>; }
```

Rules the tests pin:
- Presence decides "unread", never a 0 value (every stats struct is `#[serde(default)]`).
- Jitter: the largest of inbound-rtp `kind == "audio"` `received.jitter` and remote-inbound-rtp audio
  `received.jitter`, seconds → ms rounded; `None` when neither kind of entry exists.
- Mic: the outbound-rtp `kind == "audio"` whose `media_source_id` → `MediaSource.track_identifier` equals
  `sources.mic`; without a mic id, the only audio outbound, else `None`. Codec via `codec_id` → `Codec.mime_type`
  and `clock_rate`. `remote_lost`: the remote-inbound whose `local_id` is that outbound's id; `None` until one exists.
- Inbound audio bytes: by stream id, `kind == "audio"` only.
- Video: group outbound-rtp `kind == "video"` by `media_source_id` → track id → `ShareKind` (camera or screen);
  unknown tracks are skipped. Per source: the top layer is the largest `frame_width` with `active`; it gives
  width, height, fps, limitation and mime; `bytes_sent` is summed over all its layers. Order: screen, then camera.
- `conn_read` uses the publisher's `LocalSources` known to the call (the mic track, the camera and screen tracks of
  `shares`), one `get_stats`, and does not call `log_paths`.

- [ ] **Step 1: write the failing tests** in `conn_stats.rs`:
  - `jitter_is_the_largest_audio_jitter_in_ms`: inbound audio 0.012 s and remote-inbound audio 0.041 s, inbound
    video 0.300 s → `Some(41)`.
  - `jitter_is_none_without_audio_entries`.
  - `mic_send_picks_the_mic_not_screen_audio`: two audio outbounds (mic and screen audio, distinct media sources)
    → the mic's `packets_sent` 14_210, `mime` "audio/opus", `clock_hz` 48_000.
  - `mic_remote_lost_is_none_before_the_first_remote_report` and `mic_remote_lost_matches_by_local_id` (441).
  - `inbound_audio_bytes_skip_video`.
  - `screen_share_reports_its_top_active_layer_and_summed_bytes`: two layers 1280×720 (active) and 1920×1080
    (active), bytes 100 and 900 → width 1920, height 1080, `bytes_sent` 1000, `mime` "video/VP8".
  - `an_inactive_top_layer_is_skipped`: the 1920 layer inactive → width 1280.
  - `camera_and_screen_are_two_sends_screen_first`.
  - `limitation_maps_none_bandwidth_cpu_other`.
  - `no_video_means_no_sends`.
  - `a_relayed_pair_reads_its_path`: `ConnRead::of(..).path` has `candidate == Relay`, relay `Tcp`.
  - `an_empty_report_reads_all_unread`: `rtt_ms`, `jitter_ms`, `mic`, `path` are `None`, `videos` empty.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-media --lib conn_stats --locked`. Expected: FAIL.
- [ ] **Step 3: implement** the types, readers and `Call::conn_read`.
- [ ] **Step 4: run** the same, then `npm run cargo -- test -p dilla-media --lib --locked`. Expected: PASS.
- [ ] **Step 5: commit** "media: connection statistics readers over get_stats (no logging)".

---

### Task 3: reconnect events and the counter (opus)

**Files:**
- Modify: `dm/lib.rs` (`MediaEvent::Reconnecting`, `MediaEvent::Reconnected`); `dm/room.rs` (`remote_tracks`'
  loop at :2832–2975 handles `RoomEvent::Reconnecting` / `RoomEvent::Reconnected` by sending the two events on
  the call's `events_tx`, which it is passed); `S` (`notice_of` returns `None` for both; the call loop feeds
  `LinkHealth`).
- Create: `dd/voice/conn.rs` (declared in `M`) with `LinkHealth` and its tests.

**Interfaces:**
- Consumes: `MediaEvent`, `ChannelId`, `OwnCall` (`phase`, `next`).
- Produces:

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkHealth { pub reconnects: u32, pub reconnecting: bool, channel: Option<ChannelId> }
impl LinkHealth {
    pub fn joined(&mut self, channel: ChannelId);      // same channel as before: +1 (a rejoin); else start over at 0
    pub fn event(&mut self, e: &MediaEvent);           // Reconnecting: reconnecting = true; Reconnected: false, +1
    pub fn call_state(&mut self, call: &OwnCall);      // Idle with next None: reset to default
}
impl MediaSession { pub fn link_health(&self) -> LinkHealth; }   // a copy of Ctx's Arc<Mutex<LinkHealth>>
```

- [ ] **Step 1: write the failing tests.**
  - `conn.rs`: `link_health_counts_reconnected_and_marks_reconnecting` (Reconnecting → `reconnecting`, 0; then
    Reconnected → not reconnecting, 1); `link_health_counts_a_same_channel_rejoin` (joined A, joined A → 1);
    `link_health_starts_over_on_another_channel` (joined A, Reconnected, joined B → 0);
    `link_health_resets_when_the_call_ends` (Idle, next None → default) and
    `link_health_keeps_through_idle_with_a_next_call` (Idle, next Some → unchanged).
  - `S` tests: `reconnect_events_show_no_notice` (`notice_of` of both is `None`).
  - `dm/room.rs` tests: if the event loop has no seam for a fake `RoomEvent`, factor the match arm into
    `fn reconnect_event(e: &RoomEvent) -> Option<MediaEvent>` and test `reconnecting_and_reconnected_map_to_media_events`
    (and that `ParticipantConnected` maps to `None`).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-media --lib reconnect --locked` and
  `npm run cargo -- test -p dilla-desktop --lib voice::conn --locked`. Expected: FAIL.
- [ ] **Step 3: implement.** In the call loop: `joined(link.channel)` when a call's media starts, `event` on every
  media event before `notice_of`, `call_state` on each state the loop already watches. No log line.
- [ ] **Step 4: run** the same plus `npm run cargo -- test -p dilla-desktop --lib voice::session --locked`.
  Expected: PASS.
- [ ] **Step 5: commit** "voice: count media reconnects (Reconnecting/Reconnected), no notice, no log".

---

### Task 4: the 1 s sampler and the ping ring (opus)

**Files:**
- Modify: `dd/voice/conn.rs` (ring, sampler, snapshot, ticks); `S` (`Command::ConnStats(bool)`, the arm,
  `Ctx.conn: ConnSlot`, `MediaSession::conn_stats` / `conn_snapshot`, a test hook to set the snapshot;
  `PingRead` gains a stall parameter).

**Interfaces:**
- Consumes: `ConnRead`, `MicSend`, `VideoSend`, `LinkPath`, `Limitation` (Task 2); `LinkHealth` (Task 3);
  `PeerSets::audio` (`S`:2383), `call.stats().failed` (`S`:2171).
- Produces:

```rust
pub const CONN_EVERY: Duration = Duration::from_secs(1);
pub const CONN_STALL: Duration = Duration::from_millis(900);
pub const PING_WINDOW: usize = 60;
pub struct PingRing { /* VecDeque<u32> */ }  // push(ms), samples() -> Vec<u32> oldest first, clear()
pub struct MicLine { pub mime: String, pub clock_hz: u32, pub kbps: Option<u32>, pub packets_sent: u64, pub remote_lost: Option<i64> }
pub struct VideoLine { pub source: ShareKind, pub width: u32, pub height: u32, pub fps: f64, pub limit: Limitation, pub mime: String, pub kbps: Option<u32> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnSnapshot { pub jitter_ms: Option<u32>, pub pings: Vec<u32>, pub mic: Option<MicLine>,
    pub receiving_kbps: Option<u32>, pub people: usize, pub videos: Vec<VideoLine>, pub path: Option<LinkPath>,
    pub reconnects: u32, pub reconnecting: bool, pub decrypt_failed: u64 }  // the two from LinkHealth
pub type ConnSlot = Arc<Mutex<Option<ConnSnapshot>>>;
pub struct ConnSampler { /* ring, last: Option<(Instant, ConnRead)> */ }
impl ConnSampler {
    pub fn sample(&mut self, read: Option<ConnRead>, at: Instant, people: usize, health: LinkHealth, decrypt_failed: u64) -> ConnSnapshot;
    pub fn reset(&mut self);
}
pub struct ConnTicks { /* Option<Interval> */ }  // set_open(bool); async tick() pending while closed
// session.rs
Command::ConnStats(bool)
impl MediaSession { pub fn conn_stats(&self, open: bool); pub fn conn_snapshot(&self) -> Option<ConnSnapshot>; }
#[cfg(feature = "test-hooks")] impl MediaSession { pub fn set_conn_snapshot(&self, s: Option<ConnSnapshot>); }
```

Rules: a `None` read pushes no ping and keeps the last good read for the next rate; rates are whole kb/s over the
bytes since the last good read (a counter that went down counts from 0, as `LinkRead::rate_since`); a video
source new in this read has `kbps: None`. Open: `ConnTicks` fires at once and then every `CONN_EVERY` with
`MissedTickBehavior::Skip`, the read is a second `PingRead` built with `CONN_STALL`; close: ticks stop, the
sampler resets, the slot becomes `None`. The call ending (the loop leaving the call) also clears the slot and
resets. The 2 s `link_read` arm and its `set_ping` / `set_rate` / `set_loss` / `report_rtt` lines are not edited.

- [ ] **Step 1: write the failing tests.**
  - `conn.rs`: `ping_ring_keeps_the_newest_60_oldest_first` (push 1..=61 → 60 samples, first 2, last 61);
    `ping_ring_clear_empties_it`; `sampler_rates_are_kbps_between_good_reads` (mic bytes 0 → 4_000 over 1 s →
    `kbps == Some(32)`); `sampler_skips_a_failed_read` (read, `None`, read: 2 pings, rate spans 2 s);
    `sampler_counter_reset_counts_from_zero`; `sampler_reset_drops_samples`;
    `a_new_video_source_has_no_rate_yet`.
  - `S` (`#[tokio::test(start_paused = true)]`): `conn_ticks_fire_once_a_second_only_while_open` (closed: no tick
    within 5 s; open: ticks at 0, 1, 2 s); `conn_ticks_stop_on_close_and_on_call_end`;
    `a_stalled_conn_read_says_none_after_900ms` (as `a_stalled_ping_read_never_holds_up_the_loop`, with
    `CONN_STALL`); `the_dock_read_stays_on_two_seconds` (`LINK_EVERY == 2 s`, `LINK_STALL == 1.5 s`);
    `conn_stats_is_recorded` (`MediaSession::recording()`, `conn_stats(true)`, `conn_stats(false)` →
    `sent()` ends with `ConnStats(true), ConnStats(false)`).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib voice::conn voice::session --locked`.
  Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run** the same, then `npm run cargo -- test -p dilla-desktop --features automation --test voice
  --locked`. Expected: PASS, and no voice test changes.
- [ ] **Step 5: commit** "voice: a separate 1 s connection read while the statistics are open".

---

### Task 5: pure presentation (sonnet)  [after Task 4]

**Files:**
- Create: `dd/voice/stats/mod.rs` (declares `model`; empty otherwise until Task 6), `dd/voice/stats/model.rs`
  with `#[cfg(test)] mod tests`.
- Modify: `M` (`mod stats;`); `P` (`label_for` becomes `pub(super)`).

**Interfaces:**
- Consumes: `ConnSnapshot`, `VideoLine`, `MicLine` (Task 4), `LinkPath`, `Limitation`, `ShareKind`, `PanelLabel`,
  `NoisePreference`, strings (Task 1).
- Produces:

```rust
pub enum Tint { Normal, Warn, Danger }
pub fn ping_tint(ms: Option<u32>) -> Tint; pub fn loss_tint(pct: Option<f32>) -> Tint;
pub fn jitter_tint(ms: Option<u32>) -> Tint; pub fn path_tint(p: Option<&LinkPath>) -> Tint;
pub fn audio_rate_tint(kbps: Option<u32>, speaking: bool) -> Tint;
pub fn held_tint(l: Limitation) -> Tint; pub fn reconnects_tint(n: u32) -> Tint;
pub enum Pill { Good, Weak, Bad, Connecting, Paused }
pub fn pill_of(label: PanelLabel, reconnecting: bool) -> Pill;
pub enum Hint { Loss, Ping, Jitter, Relay }
pub fn hint_of(pill: Pill, ping: Option<u32>, loss: Option<f32>, jitter: Option<u32>, path: Option<&LinkPath>) -> Option<Hint>;
pub fn rate_text(kbps: u32) -> String;       // "999 kb/s", "1.0 Mb/s", "2.4 Mb/s"
pub fn count_text(n: u64) -> String;          // "14\u{a0}210"
pub fn duration_text(d: Duration) -> String;  // "0 min", "41 min", "1 h 0 min"
pub fn host_of(url: &str) -> Option<String>;  // `url` crate; host only
pub fn codec_name(mime: &str) -> String;      // "audio/opus" → "Opus", "video/VP8" → "VP8"
pub const GRAPH_W: f32 = 334.0; pub const GRAPH_H: f32 = 40.0;
pub fn graph_top(samples: &[u32]) -> f32;     // max(40, max × 1.1)
pub fn graph_points(samples: &[u32]) -> Vec<(f32, f32)>; // newest 60; x = W − (n−1−i)·W/59; y = H − v/top·H
pub fn graph_range(samples: &[u32]) -> Option<(u32, u32, u32)>; // min, avg (rounded), max
pub struct Row { pub label: SharedString, pub value: SharedString, pub tint: Tint }
pub struct Section { pub heading: SharedString, pub rows: Vec<Row> }
pub struct StatsView { pub pill: Pill, pub ping: Option<u32>, pub jitter: Option<u32>, pub loss: Option<f32>,
    pub pings: Vec<u32>, pub hint: Option<Hint>, pub sections: Vec<Section>, pub copy: CopyFacts }
pub struct StatsInput<'a> { pub call: &'a OwnCall, pub label: PanelLabel, pub snap: Option<&'a ConnSnapshot>,
    pub host: Option<String>, pub noise: NoisePreference, pub speaking: bool, pub since: Option<Duration> }
pub fn view_of(input: &StatsInput) -> StatsView;
pub fn copy_text(view: &StatsView, version: &str, utc: &str) -> String;
```

`CopyFacts` holds the English values `copy_text` prints (the same facts as the rows, formatted with plain digits).
The Copy text for the "weak" fixture below, exactly (screen share absent, so no share lines; a share adds
`Screen sending`, `Screen codec and bitrate`, `Screen held back by`, and `Camera …` likewise, after
`Noise suppression`):

```
Dilla desktop: 0.2.0-alpha.45
Time (UTC): 2026-12-18 14:03:22
Quality: Weak
Ping: 248 ms
Jitter: 41 ms
Packet loss: 3.1 %
Audio sending: Opus · 48 kHz · 18 kb/s
Audio receiving: 2 people · 51 kb/s
Lost on the way out: 441 of 14210 packets
Noise suppression: Lightweight
Media server: voice.midgard.example
Path: Relayed · TCP
Encryption: End to end
In this call for: 41 min · 3 reconnects
Ping samples (ms, oldest first): 44 120 248 302
```

An unread value is `-` in the Copy text; `Frames that could not be decrypted: N` follows `Encryption` only when
N > 0.

- [ ] **Step 1: write the failing tests** in `model.rs`:
  - Limits, each at, just under and just over the edge:
    `ping_tint_149_150_300_301` (Normal, Warn, Warn, Danger); `loss_tint_1_9_2_0_5_0_5_1` (Normal, Warn, Warn,
    Danger); `jitter_tint_29_30_60_61` (Normal, Warn, Warn, Danger); `path_tint_direct_normal_relayed_warn`;
    `audio_rate_tint_only_while_speaking` (23 speaking → Warn; 24 speaking → Normal; 0 silent → Normal;
    `None` → Normal); `held_tint_warns_for_anything_but_none`; `reconnects_tint_0_1` (Normal, Warn).
  - `pill_follows_label_for_and_reconnecting_says_connecting` (all five labels; Connected + reconnecting →
    Connecting; Paused + reconnecting → Paused).
  - `hint_picks_the_first_that_applies` (loss 3 % + ping 200 + relay → Loss; ping 200 + jitter 40 → Ping;
    jitter 40 + relay → Jitter; relay only → Relay; all fine → None);
    `hint_is_none_while_connecting_or_paused`; `hint_shows_while_the_pill_is_good` (loss 3 %, ping 3 → Loss).
  - `unread_values_draw_a_dash` (`view_of` with no snapshot and no ping: tiles `None`, rows show "—").
  - `rate_text_999_1000_2400` ("999 kb/s", "1.0 Mb/s", "2.4 Mb/s"); `count_text_groups_thousands`;
    `duration_text_0_59s_41min_60min_61min` ("0 min", "0 min", "41 min", "1 h 0 min", "1 h 1 min");
    `host_of_strips_scheme_port_path_query` (`wss://voice.midgard.example:7880/rtc?x=1` →
    "voice.midgard.example"; "not a url" → `None`); `codec_name_opus_vp8`.
  - Graph: `graph_top_is_40_until_the_max_passes_36_4` ([10] → 40; [40] → 44); `graph_points_0_1_59_60_61`
    (0 → empty; 1 → `[(334, y)]`; 59 → first x = 334 − 58·334/59, last x = 334; 60 → first x = 0; 61 → 60 points,
    first x = 0, the oldest sample dropped); `graph_points_y_maps_0_to_the_baseline_and_top_to_0`;
    `graph_range_rounds_the_average` ([2, 3, 5] → (2, 3, 5); [] → `None`).
  - Sections: `share_section_only_while_sending_video` (none → no share section; screen → "Your share"; camera
    only → "Your camera"; both → both, screen first); `decrypt_row_only_above_zero`;
    `encryption_says_paused_in_warn_while_paused`; `receiving_counts_people_one_and_many`;
    `in_this_call_for_is_a_dash_when_unknown`.
  - Copy: `copy_text_for_the_weak_fixture` (equals the block above byte for byte);
    `copy_text_has_no_name_or_id_from_the_state` (an `OwnCall` and snapshot carrying user "Ada Lovelace", device
    id hex, channel "Casa Bonita", server "Midgard", a user id → none of these strings, no `.` -separated IPv4 and
    no `:`-separated IPv6 in the text); `copy_uses_the_host_only`; `copy_text_is_english_under_another_locale`
    (set the test locale to another table if one exists, else assert the keys are the `const`s).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib voice::stats::model --locked`. Expected: FAIL.
- [ ] **Step 3: implement.** Tints map to colours only in `mod.rs` (Task 7): `Normal` → `FG`, `Warn` → `WARN`,
  `Danger` → `DANGER`.
- [ ] **Step 4: run** the same. Expected: PASS.
- [ ] **Step 5: commit** "voice: connection statistics presentation (limits, hint, units, graph, Copy text)".

---

### Task 6: the bars button and the tooltip line (sonnet)

**Files:**
- Modify: `ui/components/tooltip.rs` (`WithTooltip::footer`, `WithTooltip::hidden`); `P` (`link_bars` wrapped in
  the button; `status_block` loses its tooltip, keeps its press); `M` (`VoiceUi` gains `dock_bars_focus:
  Option<FocusHandle>` and `stats: StatsUi`); `dd/voice/stats/mod.rs` (`StatsUi`, `toggle`, `is_open`).
- Create: `D/dilla-desktop/tests/voice_stats.rs` (a `TestAppContext` rig like `tests/soundboard.rs`);
  `D/dilla-desktop-ui/tests/tooltip_footer.rs`.

**Interfaces:**
- Consumes: `voice.stats.bars`, `voice.stats.more` (Task 1); `link_details` (P:132).
- Produces:

```rust
impl WithTooltip { pub fn footer(self, text: SharedString) -> Self; pub fn hidden(self, hidden: bool) -> Self; }
// stats/mod.rs
#[derive(Default)] pub struct StatsUi { pub open: bool /* Task 7 adds its fields */ }
pub fn toggle(w: WindowId, window: &mut Window, cx: &mut App);   // Task 7 gives it the open/close rules
pub fn is_open(w: WindowId, cx: &App) -> bool;
```

- The button: id and debug selector `voice-dock-bars`, `Role::Button`, name `voice.stats.bars`,
  `.aria_expanded(open)`, 24 × 24 (`m::BARS_BUTTON`), bars centred, horizontal margin `-m::BARS_BUTTON_BLEED`
  (4), hover and `focus_visible` fill `SURFACE_HI` + `focus_ring()`, radius `radius::MD`; open: the same fill plus
  a 1 px inset `HAIRLINE_2`. Click, Enter and Space call `stats::toggle` (stop propagation, as the status block
  does). Its tooltip is `voice-dock-details` with `link_details`'s rows, `.footer(t("voice.stats.more"))`,
  `.focus(bars focused)`, `.hidden(open)`. The footer: a 1 px `CARD_EDGE` rule with 6 above and below, the line in
  `FG_2`.
- Not live (R7): the bars are drawn as today, with no button, focus, handlers or tooltip.

- [ ] **Step 1: write the failing tests.**
  - `tooltip_footer.rs`: `footer_draws_under_a_6_1_6_rule` (rule 1 high, 6 from the last row and 6 above the
    footer text); `hidden_tooltip_does_not_show_on_hover_or_focus`.
  - `voice_stats.rs`: `bars_button_is_named_connection_details_and_collapsed`;
    `pressing_the_bars_sets_expanded` (click → true; Enter → false; Space → true);
    `the_status_block_still_opens_the_stage` (click and Enter on `voice-dock-name` open the call, stats stay
    closed); `the_tooltip_moves_to_the_bars_with_press_for_more` (hover `voice-dock-bars` → `voice-dock-details`
    with the four rows and "Press for more"; hover `voice-dock-name` → no tooltip);
    `focusing_the_bars_shows_the_tooltip`; `the_tooltip_hides_while_open`;
    `the_bars_button_is_24_square_and_the_bars_do_not_move` (the button is 24 × 24; the bars' box is 16 × 14 at
    the same left as on `main`, `PANEL_ROW_INSET` from the panel); `an_inert_panel_has_no_bars_button_and_no_tooltip_line`
    (leaving panel: no `voice-dock-bars` node, no `voice-dock-details`); `voice_panel_lint_is_clean`
    (`Tree::lint` empty; Tab order reaches `voice-dock-bars` before `voice-dock-name`).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop-ui --test tooltip_footer --locked` and
  `npm run cargo -- test -p dilla-desktop --features automation --test voice_stats --locked`. Expected: FAIL.
- [ ] **Step 3: implement.** Fix the stale `status_block` doc comment (it no longer shows the details).
- [ ] **Step 4: run** the same, then `--test voice` and `--test a11y`. Expected: PASS; a voice test that asserted
  the tooltip on `voice-dock-name` moves to `voice-dock-bars` (list each one changed in the commit body).
- [ ] **Step 5: commit** "voice: the signal bars become the Connection details button".

---

### Task 7: the popover, its exclusivity and close rules (sonnet)

**Files:**
- Modify: `dd/voice/stats/mod.rs` (draw, open/close, focus, ticker, Copy); `M` (`dock` draws `stats::popover`
  beside the picker and "Your share"; `voice::sync`'s call-ended path closes it); `dd/soundboard/picker.rs`
  (`open` closes the stats and "Your share"; a new `close_quiet` with no refocus); `dd/voice/your_share.rs`
  (`open_your_share` closes the stats and the picker; a new `close_your_share_quiet`).
- Test: `D/dilla-desktop/tests/voice_stats.rs`.

**Interfaces:**
- Consumes: `StatsUi`, `toggle`, `is_open` (Task 6); `view_of`, `copy_text`, `graph_points`, tints (Task 5);
  `MediaSession::conn_stats`, `conn_snapshot`, `link_health`, `set_conn_snapshot` (Tasks 3–4); `ui.connected`
  (`ConnectedOnce::since`, unfiltered); `Voice::media()` for the host; `own_gate` + the speaking set for
  `speaking`; `IconButtonSize::S26`.
- Produces:

```rust
pub fn open(w: WindowId, window: &mut Window, cx: &mut App);       // closes picker + your share quietly, focus → dialog, conn_stats(true), starts the 1 s ticker
pub fn close(w: WindowId, refocus: bool, window: &mut Window, cx: &mut App); // conn_stats(false), drops ticker; refocus → bars
pub fn close_quiet(w: WindowId, cx: &mut App);                     // for the picker / your share opening
pub fn popover(w: WindowId, state: &AppState, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
// StatsUi gains: dialog_focus, copy_focus, close_focus: Option<FocusHandle>, ticker: Option<Task<()>>,
//                copied_at: Option<Instant>, graph_name: Option<(Instant, SharedString)>
// picker.rs: pub fn close_quiet(w: WindowId, cx: &mut App);  your_share.rs: pub fn close_your_share_quiet(w: WindowId, cx: &mut App);
```

Drawing (spec "The panel", measurements verbatim, as named constants in `m`): anchored like the picker
(`picker.rs:1259-1272`, `BottomLeft` from the dock, `POPOVER_INSET` 8, `POPOVER_W` 380, `POPOVER_PAD` 10,
`POPOVER_GAP` 12), `SURFACE_2`, 1 px `CARD_EDGE`, `radius::XL`, `metrics::shadow_2()`,
`motion::modal_in_unless(.., motion::POPOVER, reduced)`; height clamped so its top is ≥ 8 from the window's top,
scrolling inside (new: the picker has no clamp). Role dialog named `voice.stats.title`; header, pill, tiles, graph
(a `canvas` path of `graph_points`, 1.5 px, round joins, baseline and dashed mid line; one point draws a 1.5 px dot,
none draws only the two lines and the range reads "—"), hint, sections, footer.
The graph's accessible name is recomputed at most every 10 s (`graph_name`). The ticker refreshes the window every
`CONN_EVERY` while open (no animation frames). Copy: `cx.write_to_clipboard(ClipboardItem::new_string(copy_text(..,
env!("CARGO_PKG_VERSION"), utc)))` with `utc` from `jiff::Timestamp::now()` formatted `%Y-%m-%d %H:%M:%S`;
`copied_at` drives the footer and the check icon (`OK`) for 2 s; `a11y::announce(t("voice.stats.copiedSpoken"))`
once. Close rules (spec): second press, Esc (refocus), Close (refocus), a press outside (`on_mouse_down_out`, no
refocus), picker or "Your share" opening (quiet), the call ending (Idle with `next` `None`, or the dock no longer
live); not a reconnect, not Idle with `next` set.

- [ ] **Step 1: write the failing tests** in `voice_stats.rs` (inject snapshots with `set_conn_snapshot`):
  - Geometry: `popover_is_380_wide_8_in_and_8_above_the_panel`; `popover_parts_are_12_apart_with_10_padding`;
    `graph_box_is_334_by_40_inside_6_12_padding`; `popover_top_never_above_8_and_scrolls_when_short` (a 400 px
    high window).
  - Keyboard and focus: `opening_moves_focus_into_the_dialog_and_tab_goes_copy_then_close`;
    `esc_closes_and_focus_returns_to_the_bars`; `close_button_closes_and_focus_returns_to_the_bars`;
    `a_second_press_closes`; `a_press_outside_closes_without_moving_focus_back`.
  - Exclusivity (community call): `opening_the_stats_closes_the_picker_and_keeps_focus_in_the_stats`;
    `opening_the_picker_closes_the_stats_and_focus_goes_to_the_picker`;
    `opening_the_stats_closes_your_share_and_the_reverse` (panel and bar positions).
  - Lifetime: `leaving_the_call_closes_it`; `a_same_channel_rejoin_keeps_the_stats_open` (Idle with `next` Some,
    then In); `a_reconnect_keeps_the_stats_open_and_the_pill_says_connecting` (snapshot `reconnecting: true`);
    `closing_sends_conn_stats_off_and_leaving_drops_the_snapshot` (recording `sent()`: `ConnStats(true)` on open,
    `ConnStats(false)` on close and on leave).
  - Content: `works_in_a_dm_call`; `in_this_call_for_shows_under_reduced_motion`;
    `rows_are_read_as_label_value`; `the_hint_draws_with_its_alert_icon_and_danger_when_bad`;
    `copy_writes_the_text_and_shows_copied_for_2s` (clipboard equals `copy_text`; at 1.9 s "Copied. Paste it into a
    bug report." and the check; at 2.1 s the footer is back; `last_announcement` is "Copied." once);
    `graph_name_updates_at_most_every_10s`; `values_are_not_announced_each_second`.
  - `stats_lint_is_clean` (`Tree::lint` empty with the popover open, both buttons 26 ≥ 24).
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --features automation --test voice_stats --locked`.
  Expected: FAIL.
- [ ] **Step 3: implement.**
- [ ] **Step 4: run** the same, then `--test soundboard`, `--test share`, `--test voice`, `--test a11y`, and
  `cargo test -p dilla-parity --test screen no_window_coordinates_in_screens --locked`. Expected: PASS.
- [ ] **Step 5: commit** "voice: the Connection popover (one of three with the picker and Your share)".

---

### Task 8: parity goldens, user docs and screenshots (sonnet for code, haiku for docs)

**Files:**
- `M`: `simulate` (:1405) gains `voice-sim stats <good|weak|sharing>` (own device only; sets the link as `link`
  does and injects a fixed `ConnSnapshot` through `set_conn_snapshot`; `sharing` adds a 1920 × 1080 · 30 fps VP8
  screen send). Values: good = the frames' frame 2 numbers; weak = frame 3's (ping 248, jitter 41, loss 3.1 %,
  relayed TCP, 3 reconnects, 441 of 14 210); sharing = frame 4's, with VP8.
- `D/dilla-desktop/tests/voice.rs`: four native tests next to `native_voice_dock` (:5596), using `shoot_panel`
  (:5614) or its pattern.
- Goldens under `D/parity/references/linux/native/`.
- `docs/user/voice.md` ("The call panel"), `README.md` ("what works"), `docs/user/screenshots/manifest.json` and a
  new `docs/user/screenshots/voice-connection-stats.png`.
- The next alpha's notes, `docs/releases/desktop/0.2.0-alpha.<next>.md` (create or extend).

**Interfaces:**

| test | sims, then | golden | reference (`docs/design/signal/voice-panel/png/connection-stats.png`) |
|---|---|---|---|
| `native_voice_stats_hover` | `stats good`; `hover("voice-dock-bars")` | `voice-stats-hover` | frame 1 |
| `native_voice_stats_good` | `stats good`; `click("voice-dock-bars")` | `voice-stats-good` | frame 2 |
| `native_voice_stats_weak` | `stats weak`; click | `voice-stats-weak` | frame 3 |
| `native_voice_stats_sharing_copied` | `stats sharing`; click; `click("voice-stats-copy")` | `voice-stats-sharing` | frame 4 |

- [ ] **Step 1: add the sim and the four tests.** Run each once with `DILLA_PARITY_BLESS=1`; look at each PNG
  beside its reference frame before keeping it. Differences allowed: the invented numbers' fonts, VP8 for VP9,
  kb/s for kbps, the hover on the bars instead of the whole line, the neutral loss hint.
- [ ] **Step 2: find the goldens this moves.** Run `--test voice native_` and the native tests of `bot_admin`,
  `afk_row`, `notify`, `ring`, `dms`, `soundboard` without blessing. Only the bars' hover state may differ; any
  other difference is a bug to fix first. List every blessed golden in the commit body.
- [ ] **Step 3: the comparison shots for Jonas.** Name each pair (ours `-2x.png`, the reference frame) in the task
  report: hover, good, weak, sharing.
- [ ] **Step 4: the docs shot.** Add `voice-connection-stats.png` to the manifest (test
  `voice::native_voice_stats_good`, a crop of the popover and the panel), then `npm run docs:shots:desktop
  voice-connection-stats.png` and `npm run check:docs-shots`.
- [ ] **Step 5: the docs (haiku).**
  - `docs/user/voice.md`, "The call panel": the bars are a button ("Connection details"); hover or focus shows
    ping, upload, download, packet loss and "Press for more"; pressing opens Connection: the pill, ping, jitter,
    loss, the 60-second graph, the sentence when something is off, the audio, share and route rows; Copy puts a
    report without names on the clipboard (the media server's host is in it); Esc closes; the label still opens
    the call. Alt text for the new shot.
  - `README.md` "what works": one line, "Connection statistics in the voice panel, with a copyable report."
  - Release notes: **Connection statistics.** Press the signal bars in the call panel to see ping, jitter, packet
    loss, a one-minute ping graph and what your audio and share send. Copy puts it on the clipboard for a bug
    report, without names. Keep the existing `Wire:` line.
  - Run `npm run check:docs` and `node --test scripts/check-release-notes.test.mjs`.
- [ ] **Step 6: run** `node scripts/gen-gpui-tokens.mjs --check`, `node scripts/gen-gpui-strings.mjs --check`,
  `npm run target:cap`, `df -h /home`, then the fast local check. All green.
- [ ] **Step 7: commit** "desktop: connection statistics goldens, docs and notes", with the blessed goldens in the
  body.

---

## Not in this plan

- **Side bug: the desktop `CallStatsReport` sends zeros.** `S`:2169-2173 sends
  `..CallStatsReport::default()`, so `candidate_type`, `relay_protocol`, `rtt_ms` and `fraction_lost_permille`
  reach the server as 0 / `None` from every desktop client (recon C1). Fixing it changes what `CALL_STATS` sends,
  which this plan must not do. Park it as a follow-up with its own branch.
- The stale doc comment above `Call::link` (`dm/room.rs:1994-1999`, recon C18) unless Task 2 touches those lines.
- A live check by Jonas on a real shaky link (a reconnect, a relayed path); the goldens use injected snapshots.
