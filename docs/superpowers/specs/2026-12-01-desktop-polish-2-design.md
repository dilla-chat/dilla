# Desktop polish batch 2: design

Date: 2026-12-01. Loop: "make the application better than Discord", direction "Polish what exists". Jonas chose
"Polish batch 2 from follow-ups" after batch 1 shipped as server v0.1.0-gpui6 and desktop 0.2.0-alpha.6 (#212, #213).

## Intent

Batch 1 left a list of things that still misbehave or that only a test can't see. Batch 2 fixes them, so
that Dilla never strands someone in a dialog, never grows without bound because of GIFs, honours the
keyboard layout people actually type on, and has screenshot tests that notice wrong text. No new features.

**Goals.** Each item below behaves as described, with a test that fails without the fix.
**Non-goals.** New features; the web client (deprecated); Discord gaps such as forums or a soundboard.
**Anti-goals.**
- A "fix" that hides a failure: no retries, no raised timeouts, and no sleeps in tests. Jonas: flakes are bugs.
- A request that may still land after the person was told it failed.
- A key binding that silently stops working after a layout switch.

## Items and decisions

### 1. Busy dialogs during a reconnect (Jonas: "Deadline + local delete")

**Today.** A confirm that sends a request (delete message, moderation, bot page, user settings sections,
`ConfirmDialog`) sets a busy flag and refuses Escape, Cancel and the scrim until the answer arrives. While
the gateway is down, socket requests wait in the requests queue with no timer. Only a reconnect, after the
4-minute resend window, or a stop fails them. Every delete also asks the server whether the member is timed
out (`GetMemberTimeout`) before it queues.

**Decision.**
- Scope (Jonas, builder-check round: "Only requests a dialog waits on"): the delete, moderation, bot page,
  user settings and `ConfirmDialog` submits opt in on their call. The outbox (messages typed offline),
  resyncs, cursors, Bot traffic and startup reads do not opt in and keep waiting quietly, as today.
- An opted-in request still *waiting to be written* fails 15 s after it was queued, with a network error,
  whatever held it (socket down, the in-flight cap, the busy pause, a full writer queue).
  - It was never sent, so failing it cannot leave an outcome unknown.
  - A request already written keeps today's in-flight rules (`ATTEMPT_TIMEOUT`, the resend window).
- The dialog unlocks and shows the error in the existing failure toast.
  - Copy: **"Couldn't reach the server. Try again."**, through the strings catalogue.
- The delete's timeout check uses what the client already holds about that member, so a normal delete
  never waits on the network.
  - The client holds only its own timeout (`people.timeouts`, one advisory read on entering a community;
    no gateway event updates it), so it can be stale.
  - The builder keeps a timed-out member's delete correct when the local copy is wrong (a server refusal
    shown as the failure toast is acceptable); that choice is a ruling.

### 2. GIF memory (Jonas: "Play only while visible")

**Today.** A GIF that plays inline is decoded whole, all frames, into GPUI's asset cache. It stays there for
the session: whole pictures are excluded from the thumbnail LRU. The LRU's eviction also never releases the
decoded asset, so even thumbnails are not truly freed.

**Decision.**
- A GIF decodes and plays only while its card is visible. The existing "at least half visible" rule stays.
- When the card scrolls off, its whole-picture slot is dropped and its decoded asset released
  (`Image::remove_asset` and `cx.drop_image`, the pattern `release_pictures` uses). The card falls back to
  its still thumbnail.
- A total byte budget of **256 MB** across decoded playing GIFs evicts the least recently visible one first.
- Thumbnail LRU eviction also releases the decoded asset. Its bound counts bytes as well as entries.
- Scrolling back shows the still thumbnail until the re-decode lands, then plays.
- The 5-minute play limit (`GIF_PLAY`, motion accessibility) survives scroll-off: a card's `gif_plays`
  record outlives its decoded frames and is dropped only when its timeline is released, so scrolling back
  never restarts the limit (my call).
- The inline GIF and the lightbox share one whole-picture key; its decode is reference-counted, so
  releasing one never frees the picture from under the other (my call).

### 3. Film strip selection (my call)

- An arrow-key selection in the call's film strip scrolls the strip just enough to show the selected tile.
  It does not centre the tile, so the strip doesn't jump.
- A selection made with the pointer scrolls the same way.
- Selecting the focused (main) tile, which is not in the strip, scrolls nothing.
- This needs a `ScrollHandle` on the strip and the key-index to strip-index mapping (the focused tile is
  removed from the strip).

### 4. Shortcut keys on any layout (Jonas: "By character, live layout")

**Today.** The stored chord is the character the active layout produced (GPUI keystroke form). Matching
differs per OS:
- **macOS** maps characters to US ANSI key positions, so every non-US layout is wrong.
- **Windows** maps letters and digits through layout-following VKs, but punctuation through a fixed US OEM
  table, so Swedish `-`, `+` and `§` never match. Non-ASCII characters never match at all.
- **X11** reads only the first layout group's unshifted keysym.

**Decision.** Keep the stored format; each backend translates through the active layout and re-maps when the
layout changes.
- **macOS:** the code-to-character map comes from the current keyboard input source (`TISCopyCurrentKeyboardLayoutInputSource` plus
  `UCKeyTranslate`). It is rebuilt on `kTISNotifySelectedKeyboardInputSourceChanged`.
- **Windows:** the chord's VK comes from `VkKeyScanExW` with the active layout. The active layout is the
  foreground thread's `GetKeyboardLayout`, re-read when the foreground layout changes. Non-ASCII characters
  are supported.
- **X11:** matches against the keysym of the *current* group, from XKB state, not only group 1. The map is
  re-read on `MappingNotify` and on group changes.
- **Wayland:** unchanged; the portal's compositor resolves the layout.
- Captured keys that need Shift or AltGr stay refused, as now.
- A chord whose character exists in no active layout shows its row's existing "can't be used" state; it is
  not silently dropped.
- The seam is `Matcher::with`'s `key_of`, rebuilt on a layout change. Tests fake the
layout at that seam (a layout table in, matches out) per backend; real layout switching on X11, Windows and macOS is a
manual check for Jonas (my call: CI has no layout control and the Mac is headless).

### 5. Screenshot tests compare text (Jonas: "Compare the strings")

**Today.** Every text line box is masked out of both pixel gates, so wrong, missing or extra text passes.

**Decision.**
- The automation `text-bounds` reply carries each line's drawn string, as drawn (ellipsised or wrapped
  where the screen does that), next to its box.
- Each native golden stores its expected strings in a sidecar `<golden>-2x.txt`, one line per text box in
  reading order (top to bottom, then left to right).
- `DILLA_PARITY_BLESS=1` writes the sidecar with the PNG.
- The test fails on any difference and prints a line diff.
- Pixels inside text boxes stay masked.
- Scope: native goldens. Web-referenced screens keep the mask only, since the web client is being retired.
  This is my call.
- Strings from user content in fixtures (names, messages) are compared too: fixtures are deterministic.
- macOS (Jonas: "Compare whole lines only on macOS"): the Linux sidecars are the only expected strings.
  - Linux compares every line exactly.
  - macOS compares every uncut, unwrapped line exactly. For a line drawn cut (ending in "…") it checks that
    the drawn text before the ellipsis is a prefix of the expected line. A box's wrapped lines are joined
    before comparing.
  - The one-system-font control run (`assert_native_screen_with`) applies the macOS rule.
  - No Mac-blessed files.

### 6. Test flakes seen only under load

Each one is fixed at its root cause, under the anti-goals above.
- **`ci:local` go-1:** `go list ./...` raced a Rust temp directory under `target/`. The Go package walk must
  never enter `target/`.
- **Storybook phone screenshot timed out** (`shoot-stories.mjs`, 60 s `waitForSelector`).
- **`bot_next_queued_track_gap_is_under_150_ms`** (dilla-media): "the next track never started".
- **`a_role_panel_published_from_the_command_registers`:** the Bot answered "helper status: conflict"
  within 20–30 ms. The explorer found no Conflict return in `publish`. The builder traces where status 4
  comes from first.

### 7. Late-review minors and release notes

- **`install.sh` / `install-bot.sh` `prune_staging`:** the self-skip compares a trimmed `TMPDIR` path with
  an untrimmed `WORK`. Compare by identity (`-ef`) instead.
- **`internal/testports` `free()` on macOS:** `SO_REUSEADDR` lets a wildcard bind succeed beside a loopback
  holder. The check must see a loopback TCP holder on macOS.
- **testkit `Restarting`:** a retry after EINTR restarts the full timeout. Keep the original deadline
  across retries.
- **`global_keys/windows.rs`:** the overlong doc line at `key_edge`.
- **`docs/deploy/releases/v0.1.0-gpui6.md`:** name both staging prefixes, matching the published notes.
- **Release notes:** when a release ships a wasm core or Bot core byte-identical to the previous one, say
  so. Its `.prev` rollback is then a no-op. Add this to the release checklist in `docs/deploy/README.md`.
- **Docs:** `install-bot.sh` deleting superseded v1 database-key copies under `/var/backups/dillabot` is
  the one documented exception to "installers never delete a backup" (Jonas, 2026-12-01). Fix the stale
  signal1 note that says to remove them by hand.

## Constraints

- **Code:** Rust/GPUI desktop, edition 2024, `rustfmt --edition 2024`. Strings go through the catalogue.
  Never log E2EE content, keys, chords, pixels or window titles.
- **Process:**
  - Opus reviews anything touching global keys and the request layer.
  - `ci:local` runs before the push.
  - One PR.
  - User docs are updated for the visible changes: the reconnect error, GIFs, layouts.
- **Copy approved here:** "Couldn't reach the server. Try again." Any other new string is a ruling, listed
  for Jonas.

## Approaches considered

| Item | Chosen | Rejected and why |
|---|---|---|
| Busy dialogs | Deadline for unsent requests, plus a local delete check | Cancel always closes (a "cancelled" delete can still land); close only while reconnecting (same) |
| GIF memory | Play only while visible, plus a byte budget | Byte-budget cache only (higher memory; Jonas chose the leaner one) |
| Layouts | Character through the live layout | Physical key like Discord (format migration; Jonas kept characters) |
| Text checks | Compare strings | Ink check only (misses wrong text); later (leaves the gap) |

## Left to the builder

- Exact module seams.
- The X11 XKB state API: xkbcommon, or core XKB events.
- The byte-accounting details.
- The film strip's index mapping.
- Each flake's root cause.

Rulings are recorded in the ledger.
