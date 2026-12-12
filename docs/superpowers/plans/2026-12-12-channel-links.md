# #channel links (desktop alpha.32) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In a message, `#name` becomes a clickable channel chip, the way Discord's `#channel` links work.

**Architecture:**
- This mirrors @-mentions exactly. The composer stays plain text: typing `#` opens a channel list, and picking inserts
  `#name `. At send, `#name` is encoded to a `<#<32-hex id>>` token inside the encrypted body.
- Display decodes the token to a `#name` pill, resolved against the reader's own channel list and VIEW right. A click
  opens the channel. A channel the reader cannot see, or one that no longer exists, reads `#unknown` and is not
  clickable.
- Nothing changes on the server: the body is end-to-end encrypted.

**Tech Stack:** Rust (dilla-client, dilla-desktop on GPUI).

**Spec:** none written. Jonas decided this on 2026-12-11, through the AskUserQuestion prompt:
- `<#id>` tokens, Discord's way;
- the next batch after alpha.31;
- a channel the reader can't see shows `#unknown`;
- apps on alpha.30 and older show the raw token until they update.

The rulings below are provisional against that decision.

`D/` = `clients/desktop/`, `dd` = `D/dilla-desktop/src/screens`, `dc` = `D/dilla-client/src`.

## Global Constraints

- **Token format:** exactly `<#` + 32 lowercase hex + `>`, the channel id's `.hex()`. `<@…>` mentions are unchanged.
- **Privacy:**
  - a pill or preview never shows a channel's name unless the reader's resolved bits include `VIEW_CHANNEL` (`1<<0`)
    and the channel is in the same community as the message;
  - bits not yet known (`None`) count as not visible;
  - a label never contains the channel's id, in any form;
  - no body text or channel names in logs.
- **Rendering:** a token inside an inline code span or a fenced block stays literal, as `<@…>` does
  (markdown.rs:565).
- **Strings:** every visible string comes from `dd/../strings.rs`. No `px(<digit>)` in `dd`.
- **No new dependency.** The `<@…>` behaviour and its tests stay green.

## Rulings (provisional)

- **R1. Which channels are listed and linked:** text and voice channels (kind 0 and 1), never categories (kind 2).
  They must be in the composing channel's community and visible to the sender. DMs have no community, so in a DM `#`
  opens nothing and nothing is encoded.
- **R2. A name shared by two visible channels:** encode the first in `channel_list::ordered` order. Picking from the
  list encodes the picked one: the picker inserts the name, and the encoder takes the first match, so two channels
  with the same name both resolve to the first. This is a known limitation; it costs a wrong link only when names
  collide.
- **R3. The encoder skips inline code spans and fenced blocks for `#`,** so `` `#include` `` stays text. `@` keeps
  today's behaviour.
- **R4. The pill label** is `#name` for both text and voice channels, with no icon. The style is the plain mention
  pill (`color::SURFACE_HI`).
- **R5. Pins go through `preview_text`.** This also fixes today's raw `<@id>` in pin previews.

## Review Focus

1. **A private channel's name in any surface for a reader without VIEW:** the timeline pill, notification text,
   reply quotes, search hits, the inbox, reminders, the moderation excerpt, pins, the edit field, copy text and
   screen-reader text. Each must show `#unknown`. Task 1's and Task 4's tests pin the pill and preview paths, and
   Task 2 pins the edit field.
2. **A rename repaints the pill.** The row memo's fingerprint must include the resolved channel labels (Task 4
   test).
3. **A token cut mid-way** in a search snippet or a preview is dropped, never shown raw (Task 1 test).
4. **Code:** `` `#general` `` and a fenced `#general` stay literal in both encode and render (Tasks 2 and 4).
5. **Editing an own message** with a link to a channel the editor can no longer see keeps the raw token on save, so
   the link is not lost (Task 2 test).

---

### Task 1: Previews and notifications read `<#id>` (sonnet)

**Files:** `dc/features/notify.rs` (`plain_body_with` :642, `named_body_with` :658, inner loop :669-750, `cut_token`
:753), `dd/messages/mentions.rs` (`named` :425, `preview_text` :403, `body_text` :414),
`dd/messages/dialogs.rs:148` (pins).

**Interfaces:**
- The body-naming functions gain a channel resolver: `channel: &dyn Fn(&str /*hex*/) -> Option<String>`. It returns
  the visible channel's name, or `None`.
- `named` in `dd/messages/mentions.rs` builds that resolver:
  - `state.channel(id)` must be `Some`;
  - same community as the message's channel;
  - `viewer_channel_bits(state, id)` is `Some(b)` with `b & VIEW_CHANNEL != 0`;
  - every other case is `None`.
- A token shows as `#name`, or as `t("channel.unknown")` = `"#unknown"` (a new key) when the resolver gives `None`.
  The name passes through `preview_hostile` stripping, like user names.
- A cut `<#` token at the end is dropped, as `cut_token` does for `<@`.
- `dialogs.rs:148`: the pin excerpt goes through `preview_text` before `pin_preview` (R5).

- [ ] **Tests (RED first)**, in notify.rs next to :1803-1830, and in mentions.rs next to :734/:751:
  - `a_channel_token_shows_as_its_name`
  - `a_channel_the_reader_cannot_see_is_unknown`, which also asserts that the output contains no part of the id hex
  - `a_cut_channel_token_is_dropped` ("hi <#" + 12 hex gives "hi ")
  - `a_pin_preview_names_its_tokens`
- [ ] Implement, then run `cargo test -p dilla-client --lib --locked notify` and
  `cargo test -p dilla-desktop --lib --locked mentions dialogs`. Run clippy and fmt.
- [ ] Commit `desktop: previews name #channel tokens and never leak a hidden one`.

### Task 2: Tokenize, encode and edit `#name` (sonnet)

**Files:** `dd/messages/mentions.rs` (`split_mentions` :27, `Part`, `encode_mentions` :141, `editable_text` :365,
`mention_query` :211), `dd/composer.rs` (`encode_for` :199, `encode_draft` :168), `dd/messages/ui.rs`
(`Editing::encoded` :98).

**Interfaces:**
- `Part::Channel(String /*hex*/)`. `split_mentions` accepts `<#` + 32 lowercase hex + `>`. Update the manual
  `Debug` impl so it still redacts.
- `pub fn channel_query(text: &str, caret: usize) -> Option<(usize, String)>`. It works like `mention_query`, but
  with `#`: the same boundary rule, `word_char`, and the 32-char cap. Allow `-` in channel names: check the channel
  naming rule in `dc` and match what the instance allows.
- `pub struct ChannelOption { id: ChannelId, label: String /*"#name"*/, insert: String /*"#name "*/ }`.
- `pub fn channel_options(state, community, query) -> Vec<ChannelOption>`:
  - R1 channels whose name starts with the query, case-folded with `features::collate::base`;
  - in `channel_list::ordered` order;
  - capped at 8.
- `pub fn encode_channels(text: &str, channels: &[(String /*name*/, ChannelId)]) -> String`:
  - longest match first, then the same end rule as `ends_mention`;
  - R2: first in order on a duplicate;
  - R3: skips inline code and fenced blocks;
  - emits `<#{hex}>`.
- `encode_for` and `Editing::encoded` run `encode_channels` after `encode_mentions`, with the sender's R1 list.
- `editable_text` maps `<#id>` to `#name` when it is visible to the editor. Otherwise it keeps the raw `<#id>`, so a
  save does not drop it.

- [ ] **Tests (RED first)**, next to the mentions.rs tests :493-:678:
  - `channel_tokens_split_a_body`
  - `the_channel_query_is_what_the_caret_follows`
  - `channel_options_list_visible_text_and_voice_prefixes_only` (no category, no hidden channel)
  - `a_typed_channel_name_is_encoded_longest_first`
  - `a_channel_name_in_code_is_not_encoded`
  - `editing_names_visible_channels_and_keeps_hidden_tokens`
- [ ] Implement, then run `cargo test -p dilla-desktop --lib --locked mentions composer`. Run clippy and fmt.
- [ ] Commit `desktop: #name is encoded as a channel token and edits back to text`.

### Task 3: The composer's `#` list (sonnet)

**Files:** `dd/composer.rs` (`MentionPicker` :216, `options` :243, `nav` :268, `insert` :300, `on_input_event`
:506, `open_options` :558, `mention_list` :852, drawn ~:1353), `dd/threads/view.rs` (same picker), `strings.rs`.

**Interfaces:**
- The picker serves both triggers.
- It tries `mention_query` first, then `channel_query`. With a `#` query in a community channel, it lists
  `channel_options` in the same list layout (`probe("channel-list")`) under the title `t("shell.composer.channelsTitle")` = "Channels".
- The accessible name is `t("shell.composer.channels")` = "channels to link".
- Keys, Enter/Tab picking, Escape dismissal and insertion behave exactly as for `@`.
- In a DM, or with no match, no list opens.

- [ ] **Tests (RED first):**
  - unit, in composer.rs tests near :2131: `a_hash_lists_channels_and_a_pick_inserts_the_name`;
  - unit: `a_hash_in_a_dm_opens_nothing`;
  - integration, in `D/dilla-desktop/tests/messages.rs` next to `keyboard_mention_popup_choose_and_escape` :548:
    `keyboard_channel_popup_choose_and_escape`. It types `#ge`, presses Enter, and the field reads `#general `.
    Escape closes the list.
- [ ] Implement, then run the unit tests and the integration test by name, with `--features automation`. Run clippy
  and fmt.
- [ ] Commit `desktop: # in the composer lists channels`.

### Task 4: The timeline pill, and its click (opus implementer; privacy and click wiring)

**Files:** `dd/messages/markdown.rs` (`parse` :950, `raw` :230, code-literal :565, `Pill` :1253, `Body::Mention`
:1162, `resolve_tree` :1279), `dd/timeline.rs` (`mention_pill` :531, its callers :805/:841/:861/:895/:901,
`item_copy_text` :2960), `dd/messages/ui.rs` (`RowMemo::names_print` ~:377), `dd/messages/body.rs` (`Body::Mention`
arm :308, `pill_look` :419, hit areas ~:681, `content_key` :1640, `speak` :1288, `copy_text` :1743), and `dd/shell.rs`
(`select` :773).

**Interfaces:**
- `Pill` gains `channel: Option<ChannelId>`. It is `Some` only when the reader can open the channel.
- `Part::Channel` resolves through the same visibility rule as Task 1:
  - visible: label `#name`, `channel: Some(id)`;
  - otherwise: `t("channel.unknown")` and `channel: None`.
- `raw()` and the code-literal path give back `<#hex>` verbatim.
- `names_print` hashes the resolved channel labels, so a rename or a VIEW change repaints. `content_key` hashes
  `channel`.
- The click is wired like links (`Acts::hit` and `links.rs:198`'s path to its handler):
  - a pill with `Some(id)` is a hit area;
  - a click calls the shell's `select(id, cx)`;
  - a thread pane's body does the same.
- The pointer cursor shows on hover. Keyboard: if links are reachable by keyboard in the body, channel pills are too,
  the same way. Otherwise note it in the report; don't invent a new focus model.
- Screen reader: `speak` reads `tf("channel.pill.a11y", name)` = "channel {name}", or the unknown label.

- [ ] **Tests (RED first):**
  - markdown, next to `mentions_are_pills_and_never_glue` :1752: `channel_tokens_are_pills_and_code_keeps_them_literal`;
  - timeline, near :3640:
    - `a_visible_channel_pill_names_it_and_opens_it`;
    - `a_hidden_channel_pill_is_unknown_and_inert`, which asserts the label and copy text contain no part of the
      id and no private name;
    - `a_renamed_channel_repaints_its_pill` (the `names_print` fingerprint changes);
  - integration, in `tests/messages.rs` or `tests/integration.rs` next to `a_clicked_mention_leaves_its_channel_read`
    :420: `a_clicked_channel_pill_opens_the_channel`.
- [ ] Implement, then run the unit tests, the named integration tests with `--features automation`, clippy and fmt.
- [ ] Commit `desktop: a #channel token is a pill that opens its channel`.

### Task 6: The target cap counts each file once (sonnet; Node only)

These are follow-ups from alpha.31's final review (PR #257). Cargo hard-links `target/debug/<bin>` to
`deps/<bin>-<hash>`, so `filesUnder` counts a multi-link inode once per link. It measured 42.7 GiB over-counted, which
makes the cap delete about 43 GiB of extra deps that then rebuild.

**Files:** `scripts/ci-local-fs.mjs` (`filesUnder`, `capTarget`), `scripts/ci-local.mjs` (the end-of-run cap),
`scripts/ci-local.test.mjs`, `docs/dev/ci-local.md`.

**Interfaces:**
- Sizes count each `(dev, ino)` once.
- When a file is deleted, the running size drops by its blocks only if its `nlink` was 1. A link whose inode still has
  other links frees nothing.
- On the normal path, the end-of-run cap first awaits `runner.waitChildren()`, as the signal path does, so a fail-fast
  run caps instead of skipping.
- The dead `now` parameter goes.
- An invalid `DILLA_TARGET_CAP_GB` logs one warning and uses 200.
- The ci-local.md paragraph says "superseded builds", not "superseded test binaries".

- [ ] **Tests (RED first):**
  - `a hard-linked file counts once`: two links to one 1 MiB file are counted as 1 MiB.
  - `deleting one link of a shared file frees nothing until the last link goes`.
  - `an invalid cap warns and uses 200`.
- [ ] Run `node --test scripts/ci-local.test.mjs` and `npm run check:ci`.
- [ ] Commit `ci: the target cap counts a hard-linked file once`.

### Task 7: The alpha.31 release-tier failures, fixed at the root (opus; E2EE join path)

The alpha.31 gate run 48794135767 failed three jobs. The diagnosis is in the SDD workspace, in
`alpha31-release-failures.md`.

**Files:** `scripts/ci-apt-install.sh`, `scripts/ci-llvm.sh`, `.github/workflows/desktop-gpui.yml` (~:686),
`.github/workflows/desktop-sign.yml` (~:175), `scripts/check-ci-workflow.mjs` (~:1478 and its tests),
`clients/desktop/dilla-client/src/sync/mod.rs` (~:2128-2152), `src/sync/tests.rs`, `clients/desktop/dilla-client/tests/history.rs`
(~:779-790).

- [ ] **apt:**
  - Before `apt-get update`, remove the runner image's preinstalled `packages.microsoft.com` source, which returned 403
    "no longer signed".
  - Correct the message at `ci-llvm.sh:50` that blames apt.llvm.org.
  - The `!cancelled()` steps must not run with `RUSTC_WRAPPER=sccache` when the sccache install steps were skipped.
- [ ] **hdiutil:** retry `hdiutil attach` on "Resource temporarily unavailable", in desktop-gpui.yml and in
  desktop-sign.yml. The checker keeps pinning it, and its tests cover the retry.
- [ ] **Race:**
  - A state-3 (needs resync) open goes through `join_named`, with its `join_retry` handling, not a single external
    join. Unit test it in `src/sync/tests.rs`, RED first.
  - The test `a_re_added_member_named_as_joiner_gets_nothing` waits for Dag's removal to apply before the PUT, and for
    `epoch_past(..., eir_epoch)` before `open`.
- [ ] Commit per part: `ci: …` and `client: …`.

### Task 8: Your own speaking ring lights at once (sonnet)

Jonas, 2026-12-11: "my own speaker ring is a bit laggy? Shouldn't that be instant?"

Today the own ring is the RMS of each 100 ms block the mic sends (`room.rs` `LevelWindow`), sampled every 25 ms, run
through `SpeakingDetector` (50 ms on, 300 ms hold), and published to the state at most every 100 ms. That is about
200-300 ms to light and about 400 ms to go dark.

**Files:** `clients/desktop/dilla-media/src/room.rs` (`feed_pcm`, `LevelWindow`, `Call::local_audio_level`),
`clients/desktop/dilla-client/src/features/voice_prefs/speaking.rs`, `clients/desktop/dilla-desktop/src/screens/voice/session.rs`
(`OwnSpeaking`), and wherever the desktop samples it (`SPEAK_TICK_MS` and `LEVEL_PUBLISH_MS` users).

- [ ] **Interfaces:**
  - `Call::local_speaking_level() -> watch::Receiver<f32>`: the RMS of each 20 ms the mic sends, after the voice gate
    as today, so a closed gate reads 0.
  - `local_audio_level`'s 100 ms window stays for the meters.
  - `OwnSpeaking` uses `OWN_SPEAK_ON_LEVELS = 2` (the ring lights on the 2nd consecutive voiced level) and `OWN_SPEAK_HOLD_MS = 200.0`.
  - The desktop wakes on that watch's change, not on the 25 ms tick, and an own-speaking flip reaches the state at
    once, without the 100 ms publish throttle.
  - Remote rings are unchanged.
- [ ] **Tests (RED first):**
  - `the_own_level_is_the_rms_of_each_20_ms_sent`;
  - `own_speaking_lights_within_40_ms_of_voice`;
  - `own_speaking_goes_dark_200_ms_after_the_voice_stops`;
  - `a_click_shorter_than_20_ms_lights_nothing`;
  - the existing remote-detector tests stay green.
- [ ] Add an alpha.32 notes bullet: "**Your own speaking ring lights as you talk.**"
- [ ] Commit `desktop: your own speaking ring lights at once`.

### Task 5: Release alpha.32 (haiku; last)

- [ ] Bump `D/dilla-desktop/Cargo.toml` and the Cargo.lock `dilla-desktop` line to `0.2.0-alpha.32`.
- [ ] Update the README tag line and the "As of desktop alpha.32 (…)" line.
- [ ] Create `docs/releases/desktop/0.2.0-alpha.32.md`, in the same shape as alpha.31:
  - opening line "Desktop only; the server needs no upgrade for it.";
  - the bullet "**#channel links.** Type `#` in a message to link a channel; the link opens it. A channel someone
    cannot see shows as #unknown to them. Apps older than alpha.32 show the link as a code until they update.";
  - a "Please check" line: "link a private channel and read it as a member who cannot see it";
  - `Wire: 7`.
- [ ] Run `npm run check:release-notes` and `cargo metadata --locked --format-version 1 >/dev/null`.
- [ ] Add a notes line under the bullets: "Local CI counts each built file once when it keeps `target/` under its cap." This is for contributors, so put it in the doc rather than the user notes if `check:release-notes` objects.
- [ ] Commit `desktop: alpha.32`.
