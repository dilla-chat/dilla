# Sounds when someone starts sharing or turns on their camera — Plan

> For agentic workers: REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.

**Goal:** Everyone in a call hears a short sound when someone starts or stops a screen share, or turns their camera
on or off, as in Discord.

**Why:** Jonas (2026-12-16): "when someone starts streaming a sound should pop for others, same for webcam".

**Today:** `screens/voice/cues.rs` derives `SoundKind::{Join, Leave}` from roster changes. `voice_settings/sounds.rs`
decodes `assets/sounds/{join,leave}.wav` and plays them through the cue `Player`.

## Global Constraints

- **New cues:** `SoundKind::{ShareOn, ShareOff, CameraOn, CameraOff}`.
- **Who hears them:** everyone in the same call, including the person who did it. The cue is their confirmation, as
  in Discord.
- **When they don't play:**
  - Never for state that was already there when you joined. A share that is live when you join plays nothing.
  - Never while you are deafened.
  - Not while the "call sounds" setting is off, which already silences joins and leaves. If no such setting exists,
    add "Call sounds" to Settings › Voice, on by default, covering joins, leaves, shares and cameras.
- **One per tick:** at most one cue per kind per roster update. Two changes in the same update play one sound.
- **The sounds** are made in code, so there are no new binary assets. Each is a two-tone triangle blip, about 180 ms,
  at the volume of the join/leave cues:
  - share on: rising C6 → G6;
  - share off: falling G6 → C6;
  - camera on: rising A5 → E6;
  - camera off: falling E6 → A5.

  Use the existing `tone`/`triangle` helpers, and put the exact table in a unit test.
- **Logs:** a cue is logged by kind only, never with a name or id.

## Task 1: Share and camera cues

**Files:**
- `screens/voice/cues.rs`;
- `screens/voice_settings/sounds.rs`;
- the voice settings section, only if the "Call sounds" setting is missing;
- `strings.rs`;
- tests.

- [ ] **Failing tests in `cues.rs`:**
  - someone else's share starting plays `ShareOn`, and stopping plays `ShareOff`;
  - your own share does the same;
  - camera on and off play `CameraOn` and `CameraOff`;
  - state already present at your first roster update plays nothing;
  - deafened plays nothing;
  - two shares starting in the same update play one `ShareOn`.
- [ ] **Failing test in `sounds.rs`:** each new cue's tones match the table, and its peak is within ±1 dB of join's.
- [ ] **Implement:** read the share and camera publication state from the same roster or participant data that
  `cues` already compares.
- [ ] **Commit:** "desktop: a sound when a share or a camera starts or stops".

**Verification:** the `cues` and `sounds` unit tests, desktop `--lib`, the `tests/voice.rs` cue tests, and clippy on
the touched files.
