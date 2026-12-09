# Linux Audio Devices Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On Linux, Settings → Voice lists the sound server's microphones and speakers under their desktop names (as KDE's audio applet does), and the device you pick is the one dilla captures from and plays to.

**Architecture:** cpal 0.18.2 already ships a PulseAudio host: a pure-Rust client of the native protocol, which PipeWire serves through pipewire-pulse. We turn on cpal's `pulseaudio` feature for Linux. dilla-media's `CpalHost` keeps one host and filters its sources and sinks the way plasma-pa does. When no PulseAudio socket exists, cpal falls back to ALSA, and its PCM hints are cut down to `default` plus one entry per card. The capture, playout, APM and `AudioHost` seams stay as they are; macOS and Windows are untouched.

**Tech Stack:** Rust, cpal 0.18.2 (`pulseaudio` feature → crate `pulseaudio` 0.3.x: MIT, deps bitflags/byteorder/futures/log/mio/num-traits/thiserror, no `-sys` crate), GPUI, dilla-media / dilla-client / dilla-desktop.

**Spec:** this file's Spec section (from Jonas's report, 2026-12-08).

---

## Spec

**Report.** Settings → Voice → Input device on Linux lists about 30 entries: "System default", ALSA plugin PCMs (null, lavrate, samplerate, speexrate, jack, oss, pipewire, pulse, speex, upmix, vdownmix, default) and several entries for each card (`hw`, `plughw`, `sysdefault`, `front`, `iec958`, `dsnoop` …). KDE shows two inputs, both by their PipeWire node description (for example "PRO X 2 LIGHTSPEED Pro", "StreamCam Digital Stereo (IEC958)"). The output list has the same problem.

**Root cause.**
- `clients/desktop/dilla-media/Cargo.toml:42` declares `cpal = "0.18.2"` with no features. On Linux, cpal's `default_host()` is therefore the ALSA host (cpal `src/platform/mod.rs:833-848`: PipeWire and PulseAudio are tried only behind their features).
- `CpalHost::list` (`clients/desktop/dilla-media/src/devices.rs:315-329`) maps every `host.input_devices()` / `output_devices()` entry through `describe` (`:181-188`), which takes the first line of the ALSA hint description, with no filter.
- The picker (`clients/desktop/dilla-desktop/src/screens/voice_settings/section.rs:460-464`) shows that list verbatim, after "System default".

**What is right today and stays.**
- Capture and playout use cpal, not LiveKit's or WebRTC's ADM. Frames go to the call through `NativeAudioSource`; echo cancellation, AGC and noise suppression are dilla's own APM (`capture.rs`, `playout.rs`, `apm.rs`), so they are independent of the host.
- The choice persists as cpal's `DeviceId` string (`host:device`, e.g. `alsa:hw:CARD=…`) under `voice.input` / `voice.output` (`dilla-client/src/features/voice_prefs/values.rs:13-14, :328-331`). It is opened with `host.device_by_id` (`devices.rs:190-193`). A device that cannot be opened falls back to the system default with one `DevicesChanged` (`capture.rs:106-120`, `playout.rs`).
- Hot-plug works by polling `list()` every second (`devices.rs:119-171`, `voice_settings/devices.rs:12`).
- macOS (CoreAudio) and Windows (WASAPI) list endpoints by their system names. Their cpal hosts are unaffected by a Linux-only feature.

**Choice: approach (c), the PulseAudio variant, plus a slim (b) for ALSA-only machines.**

| | (a) own libpulse / PipeWire client | (b) filter ALSA hints | (c-pw) cpal `pipewire` | **(c-pa) cpal `pulseaudio`** |
|---|---|---|---|---|
| Matches KDE's list and names | yes | no: card names only ("PRO X 2 LIGHTSPEED"), no profile names, no virtual or Bluetooth nodes | yes (node names; filter needed) | yes: `SourceInfo.description` is what plasma-pa shows |
| Picking "PRO X 2 LIGHTSPEED Pro" captures from it | yes | partly: `sysdefault:CARD` bypasses the PipeWire graph, and the device may be busy or exclusive | yes (`target.object`) | yes: the stream connects by source index |
| Echo cancellation / APM | unchanged | unchanged | unchanged | unchanged |
| Hot-plug | needs our own event loop | poll | **snapshot at `Host::new`**: needs a new host each poll | poll; one connection, re-listed each second |
| Packaging | libpulse-binding adds `libpulse.so.0` to deb/rpm/AUR depends | none | **blocked**: cpal wants `pipewire` 0.10, whose `pipewire-sys` has `links = "pipewire-0.3"`, the same as the 0.9.2 that `app_audio/linux.rs` uses (`dilla-media/Cargo.toml:75`). Cargo refuses two crates with one `links` key, so app audio would have to be bumped first | **none**: pure Rust, no new `.so` |
| Flatpak, later | `--socket=pulseaudio` | needs `--device=all` | the PipeWire socket is not a standard permission | `--socket=pulseaudio`, the standard one |
| No PipeWire | works on PulseAudio | works | fails over to ALSA | works on PulseAudio; on neither, cpal falls back to ALSA → filtered (b) |
| Code | most | small | medium | small |

What KDE hides, measured on Jonas's kind of machine (`pactl list sources`):
- **monitor sources:** `monitor_of_sink_*` is set (class `monitor`);
- **sources whose active port is "not available":** an unplugged Line/Mic jack on a USB card;
- **virtual nodes** (`node.virtual = "true"`, such as a vendor app's virtual microphone): plasma-pa hides these unless "Show virtual devices" is on.

Sinks: monitors don't apply. A sink whose active port is not available is hidden, and virtual sinks follow the same rule as virtual sources.

**Two behaviours the switch would otherwise change, which this plan keeps.**
1. **"System default" follows the default.** Under ALSA, `default` routes through pipewire-alsa and follows KDE's default. cpal's pulse host resolves `@DEFAULT_SOURCE@` to an index when the stream opens (`pulseaudio/mod.rs:186-198, :363`), so a later default change would not move it. `CpalHost` therefore watches the default for streams opened with `None` and reports them lost when the default moves; the worker's existing "lost → open(None)" path re-opens on the new default.
2. **Latency.** Pulse record streams with `BufferSize::Default` can buffer far more than 10 ms. Open with `BufferSize::Fixed(480)` (10 ms at 48 kHz), falling back to `Default` if the server refuses it. The measured `latency_ms` must stay within the APM's delay budget.

**Persistence and migration.**
- New ids read `pulseaudio:<source or sink name>`, e.g. `pulseaudio:alsa_input.usb-…pro-input-0`. They are stable across replugs and reboots, unlike ALSA's card indices.
- A saved `alsa:…` id cannot map to a node reliably: hint names carry the card's short name and none of the profile.
- So on the first device list from a host whose ids use a different host tag than the saved id's, the saved choice is cleared to System default and persisted. One notice says so, once.
- A saved id from the same host that is merely absent (a headset unplugged) is kept as today, so the choice comes back when it is plugged in.

**Out of scope.** Bluetooth profile switching, per-app routing, a raw-ALSA "advanced" list (a decision for Jonas, below), and macOS/Windows changes.

## Global Constraints

- **Flakes are bugs:** no sleeps, retries or raised timeouts. Tests wait on conditions. The real-server test is `#[ignore]` and opt-in, never in CI's default run.
- **Privacy:** never log device names, descriptions or ids (not E2EE content, but personal hardware fingerprints). Errors carry kinds and codes only. The existing `log::warn!` lines log `{e}`, so error strings built in this plan must not embed a name or id.
- **Build environment:**
  - Prefix every cargo command: `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4 AWS_LC_SYS_USE_SYSTEM=0`.
  - Run one cargo command at a time.
  - Check `df -h /home` first.
  - After building: `rm -rf target/debug/incremental; find target/debug/deps -mmin +360 -delete`.
- **Before push:** `npm run ci:local`.
- **Dependencies:**
  - Only cpal's `pulseaudio` feature is added, Linux-only (`[target.'cfg(target_os = "linux")'.dependencies]`).
  - `cargo deny check` (repo `deny.toml`) passes.
  - `scripts/desktop-gpui-linux-deps.mjs` reports no new soname.
  - macOS and Windows `Cargo.lock` resolution is unchanged apart from the shared lock entries.
- **User docs and WCAG every iteration:**
  - The picker stays the existing `Select`: keyboard-navigable, with its label as the accessible name and the chosen label as its value.
  - Long descriptions truncate with ellipsis and keep the full text as the option's accessible name.
- **Commits:** `git commit -s --only <paths>`, subject prefix `media:`, `client:` or `desktop:` (`docs:` for docs only), with the session trailers.
- **macOS/Windows:** no behaviour change. CI's mac and win jobs stay green with unchanged goldens.

## Review Focus

1. **Jonas picks the headset, then KDE's default moves to the webcam mid-call.** Capture stays on the headset (explicit choice). Pinned in Task 2: `an_explicit_device_ignores_default_changes`.
2. **"System default" is chosen and the default moves.** Capture moves within about 1 s, with one `DevicesChanged` and no MicLost. Pinned in Task 2: `system_default_follows_a_default_change`.
3. **pipewire-pulse restarts (`systemctl --user restart pipewire-pulse`).** The cached connection is dropped and re-made on the next `list()` or `open_*`, and the list never sticks empty. Pinned in Task 1: `a_dead_connection_is_replaced`.
4. **A USB card whose only mic port is unplugged.** Hidden. The same card's mic plugged in (port available) shows on the next poll. Pinned in Task 1: `unavailable_ports_hide_and_return`.
5. **An upgrade from alpha.22 with a saved ALSA microphone.** The first launch shows System default and one notice, the call captures from the default, and the second launch shows no notice. Pinned in Task 3: `a_foreign_saved_device_resets_once`.

---

### Task 1: List the sound server's devices (dilla-media)

Suggested model: **sonnet**.

**Files:**
- Modify: `clients/desktop/dilla-media/Cargo.toml:42`: keep `cpal = "0.18.2"` for all targets, and add `cpal = { version = "0.18.2", features = ["pulseaudio"] }` under the existing `[target.'cfg(target_os = "linux")'.dependencies]` (`:74`). Cargo unifies features; rodio's cpal in dilla-desktop gets the same host, which is intended.
- Create: `clients/desktop/dilla-media/src/devices/linux.rs`: the filters, pure. Turn `devices.rs` into `devices/mod.rs` only if the module system needs it; otherwise use `#[path]`-free `mod linux;` beside `devices.rs` in `src/devices/`.
- Modify: `clients/desktop/dilla-media/src/devices.rs:175-329`: cached host, `list` through the filters.
- Test: `clients/desktop/dilla-media/src/devices/linux.rs` (`#[cfg(test)]`), `clients/desktop/dilla-media/tests/audio.rs` (one `#[ignore]` real-server test).

**Interfaces:**
- Produces (in `devices::linux`, `#[cfg(any(test, target_os = "linux"))]`):
  - `pub(crate) struct ServerNode { pub id: String, pub description: Option<String>, pub name: String, pub monitor: bool, pub port_available: Option<bool>, pub virtual_node: bool }`. `port_available` is the active port's availability: `Some(false)` only for `PortAvailable::No`; `None` for no ports or unknown.
  - `pub(crate) fn visible(nodes: &[ServerNode]) -> Vec<Device>`: drops `monitor`, `port_available == Some(false)` and `virtual_node`. The label is `description`, else `name`. Server order is kept. Labels are made unique by appending " (2)", " (3)" in order.
  - `pub(crate) fn keep_alsa_pcm(pcm: &str) -> bool`: true only for `default` and `sysdefault:CARD=<x>`.
  - `pub(crate) fn alsa_label(desc_first_line: &str) -> String`: the card's name before the first ", " (`"PRO X 2 LIGHTSPEED, USB Audio"` → `"PRO X 2 LIGHTSPEED"`). On the ALSA fallback, `default` is dropped from the list because "System default" already stands for it.
- Produces (in `devices.rs`): `CpalHost` holds `Mutex<Option<cpal::Host>>`. `fn host(&self) -> Result<MutexGuard<..>, MediaError>` creates `cpal::default_host()` on first use and after a failure. A `devices()` / `source_info` error with `ErrorKind::HostUnavailable | StreamInvalidated` clears the slot, so the next call reconnects. If `cpal::Host` is not `Send + Sync` on some platform, the slot is per-thread instead (`thread_local!`); say which in the commit message.

- [ ] **Step 1: Write the failing filter tests** in `devices/linux.rs`, using generic fake nodes only ("USB Headset Pro", "Webcam Digital Stereo (IEC958)", "Monitor of USB Headset Pro", "USB Audio Microphone" with `port_available: Some(false)`, "Vendor Virtual Microphone" with `virtual_node: true`):
  - `server_list_matches_the_desktop_applet`: `visible` returns exactly `["USB Headset Pro", "Webcam Digital Stereo (IEC958)"]`, with ids preserved.
  - `unavailable_ports_hide_and_return`: the same node with `Some(false)` is hidden; with `Some(true)` and with `None` it is shown.
  - `a_node_without_a_description_shows_its_name`.
  - `equal_descriptions_stay_distinguishable`: two "USB Audio" → "USB Audio", "USB Audio (2)".
  - `alsa_fallback_keeps_one_entry_per_card`: from a fixture of 30 hint ids copied in shape from `arecord -L` (generic card names `CardA`, `CardB`: `null`, `lavrate`, `samplerate`, `speexrate`, `jack`, `oss`, `pipewire`, `pulse`, `speex`, `upmix`, `vdownmix`, `default`, `sysdefault:CARD=CardA`, `front:CARD=CardA,DEV=0`, `hw:CARD=CardA,DEV=0`, `plughw:…`, `dsnoop:…`, `iec958:…`, same for CardB), `keep_alsa_pcm` keeps exactly `default`, `sysdefault:CARD=CardA` and `sysdefault:CARD=CardB`.
  - `alsa_label("CardA Name, USB Audio") == "CardA Name"`.
- [ ] **Step 2: Run** `cargo test -p dilla-media --lib devices::linux`. Expected: FAIL (items missing).
- [ ] **Step 3: Implement the filters**, then wire `CpalHost::list`:
  - On Linux, match `host.as_inner()`; with the pulse host, the device inner is `cpal::host::pulseaudio::Device::{Source, Sink}`, whose `info` carries the fields.
  - If cpal keeps the host module crate-private (it is `pub(crate)` in 0.18.2, `src/host/mod.rs:74`), do not fork cpal. Build `ServerNode` from public data instead: list with cpal for ids and descriptions, and get the monitor, port and virtual flags from one `pulseaudio::Client` (add `pulseaudio = "0.3"`, the crate cpal already pulls, Linux-only) via `list_sources()` / `list_sinks()`, joined on `name`. Use `SourceInfo { monitor_of_sink_index, ports, active_port, props }`: `active_port` is an index into `ports`; `props` key `node.virtual`.
  - Prefer this one-client route over two connections: then list with the `pulseaudio` client alone and use cpal only to open (`device_by_id("pulseaudio:<name>")`).
  - Under the ALSA host, apply `keep_alsa_pcm` and `alsa_label`.
  - Under other hosts (CoreAudio, WASAPI), keep today's mapping untouched.
- [ ] **Step 4: Add `a_dead_connection_is_replaced`:** a unit test on the slot logic. Factor `fn refresh<H>(slot: &mut Option<H>, make: impl FnMut() -> Result<H, E>, use_: impl FnOnce(&H) -> Result<T, Kind>)` so a fake `H` returning `HostUnavailable` once is replaced on the next call.
- [ ] **Step 5: Add the opt-in real-server test** `real_server_lists_no_monitors` to `tests/audio.rs`, `#[ignore]`. Every input id starts with `pulseaudio:` and none ends with `.monitor`. It prints counts only, never names.
- [ ] **Step 6: Run** `cargo test -p dilla-media --lib devices` (PASS), then `cargo test -p dilla-media --test audio` (PASS), then the ignored test once on a desktop: `cargo test -p dilla-media --test audio real_server_lists_no_monitors -- --ignored` (PASS).
- [ ] **Step 7: Check the dependencies:** `cargo tree -p dilla-media -e normal -i pulseaudio` shows only cpal (and dilla-media, if added directly), and no `-sys` crate below it. Then `cargo deny check licenses bans`. Expected: clean.
- [ ] **Step 8: Commit** `media: list the sound server's devices on Linux`.

### Task 2: Open the chosen node, with System default following the default (dilla-media)

Suggested model: **opus** (real-time streams, loss semantics, APM latency).

**Files:**
- Modify: `clients/desktop/dilla-media/src/devices.rs:331-498` (`open_input`, `open_output`).
- Test: `clients/desktop/dilla-media/tests/audio.rs` (a `Fake` host already exists at `:211`), plus a unit test in `devices.rs`.

**Interfaces:**
- Consumes: Task 1's cached `CpalHost::host()`.
- Produces: `pub(crate) struct DefaultFollower` in `devices.rs`.
  - `fn track(&self, input: bool, opened_default: String, on_change: OnLost)` registers a stream opened with `device: None`, along with the default's id at open.
  - `fn observe(&self, list: &DeviceList)` fires each registered callback once when `default_input` / `default_output` no longer has that id.
  - `CpalHost::list` calls `observe` and registers in `open_*(None, …)` only when the host is PulseAudio.
  - The callback is the stream's own `on_lost`, wrapped so that a real loss and a default change fire it at most once in total.
  - A stream that is dropped deregisters (generation token in a `Weak`).

- [ ] **Step 1: Write the failing tests** (unit, on `DefaultFollower` with hand-built `DeviceList`s):
  - `system_default_follows_a_default_change`: track input with default `"pulseaudio:a"`; `observe` with default `a` does not fire; with `b` it fires exactly once; another `observe(b)` does not fire again.
  - `an_explicit_device_ignores_default_changes`: nothing is tracked for `Some(id)`; `open_input(Some)` never calls `track` (assert via a counter on the follower).
  - `a_dropped_stream_is_not_called`: drop the token, then `observe(b)`. Not fired.
- [ ] **Step 2: Run** `cargo test -p dilla-media --lib default_follower`. Expected: FAIL.
- [ ] **Step 3: Implement the follower.** Capture already turns `on_lost` into `Msg::Lost(g)` → `open(None)` → `DevicesChanged` (`capture.rs:252-260`), and playout does the same. So no worker change is needed. Check that the follower's call does not set `denied`.
- [ ] **Step 4: Set the buffer.** With the pulse host, build streams with `BufferSize::Fixed(FRAME_SAMPLES as u32)`. If the build fails with `UnsupportedConfig` / `InvalidInput`, retry once with `Default`. Never log the device in that path.
- [ ] **Step 5: Measure on a real server, opt-in:**
  - `real_server_capture_latency_is_voice_grade`, `#[ignore]`: opens the default input for 2 s and asserts `latency_ms() <= 60` and that at least 150 non-empty callbacks arrived.
  - `real_server_opens_the_listed_node`: opens the first listed input by id and asserts samples arrive.
  - Run both with `-- --ignored` on a desktop. Expected: PASS.
- [ ] **Step 6: Run** `cargo test -p dilla-media` (PASS) and `cargo test -p dilla-desktop --features automation --test voice_settings` (PASS, unchanged).
- [ ] **Step 7: Commit** `media: open the chosen sound-server node; System default follows the default`.

### Task 3: A saved device from the old host resets once, visibly (dilla-client + desktop)

Suggested model: **sonnet**.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/voice_prefs/values.rs:328-331`: add `pub fn host_tag(id: &str) -> Option<&str>` (the part before the first `:`).
- Modify: `clients/desktop/dilla-client/src/features/voice_prefs/mod.rs:70` (`set_devices`): after publishing, reset foreign saved ids.
- Modify: `clients/desktop/dilla-client/src/state/voice_prefs.rs:81-88`: add `AudioNotice::InputReset` and `AudioNotice::OutputReset`.
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/section.rs:427-433` (`notice_text`), plus the voice call notice mapping in `screens/voice/session.rs` only if notices surface there too (they do not today; leave it).
- Test: `clients/desktop/dilla-client/tests/` (the existing voice prefs test file; find it with `grep -rln "VoicePrefs::load" clients/desktop/dilla-client/tests`).

**Interfaces:**
- Consumes: device ids in the `host:device` form (cpal `DeviceId` Display).
- Produces:
  - `fn foreign(saved: &str, listed: &[AudioDevice]) -> bool`: true when `listed` is non-empty and no listed id shares `host_tag(saved)`. An empty list is never foreign (a headless machine, or a server that is restarting).
  - `set_devices` sets `voice.input` / `voice.output` to unset, through the same path as the picker's "System default", and pushes `InputReset` / `OutputReset`.
  - The capture worker already fell back on its own; no media change is needed.

- [ ] **Step 1: Write the failing test** `a_foreign_saved_device_resets_once`. Save `voice.input = "alsa:sysdefault:CARD=CardA"`, then `set_devices` with inputs `[{id: "pulseaudio:node-a", name: "USB Headset Pro"}]`, and assert:
  - `values.input == None`, and it is persisted (`VoiceValues::read` of the prefs file gives `None`);
  - `notices == [InputReset]`;
  - a second `set_devices` with the same list leaves `notices` unchanged.
- [ ] **Step 2: Add** `an_unplugged_device_of_the_same_host_is_kept`: a saved `"pulseaudio:gone"` with a list lacking it stays saved and gets no notice. Also `an_empty_list_resets_nothing`.
- [ ] **Step 3: Run** `cargo test -p dilla-client --test <file> foreign_saved`. Expected: FAIL.
- [ ] **Step 4: Implement**, with native-only copy constants next to `SPEAKER_LOST`:
  - `INPUT_RESET`: "Your saved microphone isn’t available any more, so Dilla uses System default. Choose another in the list above."
  - `OUTPUT_RESET`: "Your saved speaker isn’t available any more, so Dilla uses System default. Choose another in the list above."
- [ ] **Step 5: Run** the dilla-client test (PASS), then `cargo test -p dilla-desktop --features automation --test voice_settings` (PASS).
- [ ] **Step 6: Commit** `client: a microphone or speaker saved under the old sound host resets to System default, once and visibly`.

### Task 4: The picker, pinned: keyboard test and a golden

Suggested model: **sonnet**.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/testing.rs:65-70`: `FakeHost` gets `plug_input_named(id, name)` / `plug_output_named(id, name)`; `dev(id)` stays for existing callers.
- Modify: `clients/desktop/dilla-desktop/tests/voice_settings.rs` (new tests beside `keyboard_voice_settings_focus_order`, `:617`, and the parity module, `:828`).
- Create: golden `native/voice-settings-input-open` under `clients/desktop/parity/references/linux/`, and a row in that directory's `README.md:104` table.

**Interfaces:**
- Consumes: Task 1's list shape (labels from descriptions, no monitors); `Select` ids `voice-input-select` / `voice-output-select`.

- [ ] **Step 1: Write** `keyboard_picks_a_server_device`. Using a FakeHost with inputs `("pulseaudio:a", "USB Headset Pro")` and `("pulseaudio:b", "Webcam Digital Stereo (IEC958)")`:
  - Tab to `voice-input-select`, press Enter, Down, Down, Enter. The saved `voice.input` is `"pulseaudio:b"`, the select's `aria_value` is "Webcam Digital Stereo (IEC958)", and focus is back on the select.
  - Press Escape on the open list: it closes with no change.
- [ ] **Step 2: Write** `parity_voice_settings_input_open`: the same host at 1440x900 with the input list open. `assert_native_screen(&path, "voice-settings-input-open", …)`. It shows exactly three options: System default and the two names.
- [ ] **Step 3: Write** `a_long_device_name_truncates_and_keeps_its_name`: a 90-character description. Its option row's accessible name is the full text, and the row's width equals the list width.
- [ ] **Step 4: Run** `cargo test -p dilla-desktop --features automation --test voice_settings`. Expected: the new parity test FAILs for a missing golden. Bless it the way the README's other rows are blessed (`DILLA_PARITY_BLESS=1`, as in `clients/desktop/parity/references/linux/README.md`), inspect the PNG by eye, and run again. Expected: PASS.
- [ ] **Step 5: Run** `cargo test -p dilla-desktop --test a11y ring_call_player_voice_settings_pass_the_tree_lint`. Expected: PASS.
- [ ] **Step 6: Commit** `desktop: pin the device picker (keyboard, golden)`.

### Task 5: User docs, release notes and the alpha.23 bump

Suggested model: **haiku**.

**Files:**
- Modify: `docs/user/voice.md`: the Settings → Voice paragraph near the screenshot (`:195-196`).
- Modify: `docs/user/screenshots/voice-settings-section.png`: re-shoot via its manifest entry (`docs/user/screenshots/manifest.json:80`) only if the default view changed (it should not). Otherwise leave it.
- Modify: `docs/deploy/releases/v0.1.0-gpui16.md`: add `## Desktop alpha.23` after `## Desktop alpha.22` (`:153`), before `## Protocol`.
- Modify: `clients/desktop/dilla-desktop/Cargo.toml:3` and `Cargo.lock` (`dilla-desktop`): `0.2.0-alpha.22` → `0.2.0-alpha.23`. If alpha.22 has not shipped when this branch merges, fold into its notes instead and skip the bump.

- [ ] **Step 1: User docs.** Add: "On Linux, Input device and Output device list what your desktop's sound settings list (PipeWire or PulseAudio), by the same names. System default follows the default you set there, even during a call. Without PipeWire or PulseAudio, Dilla lists one entry per sound card."
- [ ] **Step 2: Notes.** Open with "Desktop only; the server needs no upgrade for it." Then:
  - **Linux lists your real microphones and speakers.** Settings → Voice used to show every ALSA plugin and several entries per card; it now shows the devices your desktop shows, by their names, and the one you pick is the one used.
  - **A device you chose before this version is reset to System default once**, with a note in Settings → Voice; choose it again from the new list.
- [ ] **Step 3: Bump and check.** Run `cargo metadata --format-version 1 --locked >/dev/null` (no lock change beyond the edited line), then `node scripts/desktop-gpui-linux-deps.mjs` against a release build if one exists (no new soname), then `npm run ci:local`.
- [ ] **Step 4: Commit** `client: desktop alpha.23 notes and version`.

**Release facts for the closing message:**
- Desktop only.
- No new runtime library (pure-Rust PulseAudio client); deb, rpm and AUR depends are unchanged.
- CT 144 needs no upgrade.
- macOS and Windows device lists are unchanged.

---

## Model tiers

| Task | Tier | Why |
|---|---|---|
| 1 | sonnet | specified filters and wiring |
| 2 | opus | real-time stream lifecycle, loss semantics, APM latency |
| 3 | sonnet | prefs and state, specified |
| 4 | sonnet | tests and golden |
| 5 | haiku | docs, notes, version |

Final whole-branch review: **opus**, with a live check on a KDE/PipeWire desktop: the list matches the applet, the headset is picked and captures, a default switch mid-call moves only System default, and `systemctl --user restart pipewire-pulse` recovers.

## Decisions (rulings, 2026-12-08)

Jonas reported the long list and compared it with KDE's audio applet. He passed on the three choices below, so the plan's defaults stand as rulings. He can overturn them later.

1. **Virtual devices** (a vendor app's virtual microphone, PipeWire echo-cancel or filter-chain nodes) are hidden, as KDE does by default. Cost if wrong: someone with a noise-filtered virtual mic must make it the system default until a "show virtual devices" option is added.
2. **Monitor sources** ("Monitor of …") are hidden. Screen share's app audio already covers desktop sound.
3. **There is no raw-ALSA "advanced" list.** Without a sound server the app falls back to ALSA, with one entry per card.
