# Accepted deviations from the Signal prototype

A history document. The pair shooter (`shoot.mjs`), its judge (`judge.mjs`) and their specs compared the Signal prototype with
Storybook stories and the web client; all of those are gone, and the tools were removed on 2026-12-25 (git history has them).
What stays is the decisions below. Pair names (`task-5/gap102-…`) are those of the removed specs. The desktop app is checked by
its native parity tests (`clients/desktop/parity`, `docs/dev/testing.md`).

## The rule

A pair matches when **colour, size, spacing, radius, type and copy** agree. The contrast fixes in the plan's Global
Constraints (for example `--edge` instead of the prototype's `#2A303A` on controls whose border is their only boundary,
and `fg-3` text never on `surfaceHi`), together with Jonas's explicitly recorded decisions below, are the only accepted deviations. Anything else that differs is a bug in the
story or component, not in the prototype.

## Other accepted deviations recorded by Jonas

The wave B ledger records these alongside Q1–Q10 and the task-specific rulings
below: recovery-key entry keeps the character count, 52-character requirement
and disabled button; authenticator setup keeps the QR code, setup key and hint;
removing another browser keeps recovery-key confirmation; the sign-in done step
has no invite link. The phone You tab has no Status menu. Shortcut keycaps follow the platform. Signup steps 4–6 drop the Sign-in row; steps 4 and 6 drop Back; step 5 (`task3b-code`) keeps Back to the choice. The code step has no passkey or backup links. The done step folds backup codes behind Show at every width, keeping the codes out of the DOM until disclosure (Jonas, 2026-10-31).
The following decisions also apply:

- Recovery-key actions keep **Print** and **Save as file**; **Copy** remains forbidden (Jonas, 2026-10-30).
- A manager keeps the new-channel **+** in the server header while the server has no categories, on desktop and phone (Ruling AB; Jonas, 2026-10-27, explicitly reaffirmed 2026-10-30). With categories it moves to their headers. The uncategorized capture world therefore shows this deliberate extra control.
- The sign-in code step offers Use a passkey only when the account has one and the browser can use it; unavailable routes are hidden (Jonas, 2026-10-30, Task 3 / passkey-after-password decision).
- The command picker lists all available real commands with their proposed icons, including commands absent from the prototype (Q2; Jonas, 2026-10-30, wave B plan §Decisions). Extra command rows are this explicit decision, not sample-data exclusions.
- Person menus omit Move to, Server mute and Disconnect until wave C.
- DM GIFs require a named shared-server privacy notice and account/device-local consent; only an explicit button press checks keys, and changing the proxy asks again. Privacy settings can revoke the choice (Jonas, 2026-10-31 security follow-up).
- The DM list keeps Message someone (✎) and the notification-default menu (⌄). DMs have no Threads button until wave C (Jonas, 2026-10-27/28).
- On the phone DM list (`gap97-phone-dm-list`), the pencil beside the large heading, which the prototype does not have, was accepted in wave A: “gap97: DM compose and chevron head ACCEPTED (wave A)”. The note was in `app/wave-a-gaps.json`, removed on 2026-12-25.
- Keyboard settings list the prototype’s shortcuts first, then other real shortcuts such as Open search and Call the open DM. Keycaps and device names reflect the actual platform (“Ctrl K”, “System default”; Jonas, 2026-10-30).
- The role editor folds real extra permissions into the prototype’s four groups: Attach files, Add reactions, Read message history, Create invites, Kick members and the other supported permissions (Ruling AS; Jonas, 2026-10-29).
- Settings navigation keeps live extra sections **after the prototype’s entries** in each workspace. You keeps Appearance, Privacy and Diagnostics; Server keeps Channels, GIFs, Members, Self-assignable roles, Welcome messages, Join roles, Automoderation, Moderation log, Bans and Ownership (D2; Jonas, 2026-10-31).
- Overview shows the Server name row only to people with Manage server (D3; Jonas, 2026-10-31). The owner fixture therefore sees this row.
- Noise suppression defaults to Lightweight until the Automatic engine qualifies. Its selected state therefore has no Automatic hint or BETA tag (D8; Jonas, 2026-10-31).
- Poll dialog focus matches the prototype: the Question field has an accent border plus its 3px soft outer ring; answer fields retain their native-prototype accent border without that shadow. This replaces the earlier D6 border-only decision, which rested on a wrong premise (Jonas, 2026-10-31, round 3).
- Poll creation has no private Working card while its dialog is open (D10; Jonas, 2026-10-31). After Post poll, keep the private **Poll posted** success result alongside the poll card, although the prototype draws only the card (Jonas, 2026-10-31, round-3 explicit decision).
- Reduced-motion reply jumps keep the prototype's initial tint and accent bar without animation (Jonas, 2026-10-30).
- Phone buttons follow each prototype context's actual height; the former global 44px minimum is removed, including inside the phone shell. Preserve the prototype's explicit auth and dialog sizes rather than impose a blanket minimum (Jonas, 2026-10-31, round 3).
- Phone inputs keep the [phone grammar's 16px text](../README.md) to prevent iOS focus zoom, including sign-in and poll fields.
- The Bot settings page keeps its own layout: the identity row is a card above the features card, and the features are finer-grained (Welcome, Roles, Announcements, Warnings, Message removal, Kick, Ban) than the prototype's single card with Moderation (Jonas, 2026-11-05, parity sweep).
- Body text weight is the prototype's 400 (`--weight-body`), not 420; keycaps read ⌘ and ⌥ on macOS and Ctrl and Alt on Windows and Linux in Settings → Keyboard, as in the top bar; this browser's row in Settings → Devices carries no "Browser · Chrome" tag; the Music page's instance defaults are volume 50 and leave when idle 15m, while saved settings are kept; ban shows the optional "reason?" chip (Jonas, 2026-11-05, parity sweep).
- The kick confirm has neither a "reason?" chip nor a Reason row: kick records no reason (kickMember carries none), so either would take or show a reason and drop it (Jonas, 2026-11-05, Task 11 review). Ban keeps both, its Reason row reading "none given". Contract: `packages/web/src/screens/commands/CommandHost.tsx` (the confirm dialog), `packages/client-core/src/commands/registry.ts` (kick's options are the user alone).

These are accepted only for the named state; unrelated differences still need
routing.

## Desktop beta.5 accepted deviations (Jonas, 2026-11-11)

- **Always show the dock:** the voice dock (call card and compact Now playing) stays visible while the voice channel's own stage is on screen, instead of the prototype's showDock hiding it (§5.6). The connected phase also draws no animated signal bars (§5.4), and neither does the top bar's voice chip, which keeps only its text (the `d-bar` keyframes stay for the CallTile and Now playing meters; the unused `--duration-bar` token is gone). Parity shots of the voice stage with the dock (standing-voice-*) differ from the prototype by design; the images are not re-shot yet.
- **Bot card ⋯ button:** a ⋯ button beside Restart on the Bot card (Settings → Bot) opens Rename, Refresh status and Disable, which the prototype's card draws no button for; the row's context menu still opens the same menu (Ruling X). Story `BotMoreMenuOpen`.

- **Thumbnail screen picker (approved addition):** the desktop app's screen share opens a picker with live thumbnails on macOS, Windows and Linux X11 (Wayland keeps the system picker). The prototype draws no picker, so there is no pair to match.
- **Private Bot replies auto-dismiss after 60 s:** a finished private reply goes away a minute after it finishes; a reply still working or offering Retry stays, and pointing at it or focusing it pauses the countdown. The prototype keeps them until dismissed.
- **Calm "Voice moved to your other device." notice:** when another of the user's devices takes over voice, the device that lost it shows this line and does not rejoin. The prototype has no such state.

## Task 6 accepted deviations (Jonas, 2026-10-30)

| Pairs | Accepted difference from the raw prototype | Decision |
|---|---|---|
| `private-result-cancelled-{kick,ban}-{desktop,phone}` | Cancel closes command mode and shows a private “Not confirmed” result, although the raw prototype returns to its command chips. | Q4 in the task-9 brief explicitly pulls the confirm modal and “Not confirmed” into wave B. |

## Task 7 intentional deviations (Jonas, 2026-10-31)

- **Q-A:** the question counter counts Unicode code points, matching the server's rune limit. The prototype counts UTF-16 code units, so supplementary characters such as emoji count differently. The displayed counter and the 300-character validation deliberately agree with the server.
- **Q-B:** an uncertain vote retries only from the answer that triggered it; the other answers are inert until it settles. Copy: “Your vote may not have counted. Tap it again to retry.”
- **Q-C:** a capped multi-choice voter walk displays the distinct count read so far as “{n}+ voters”. Reads are bounded to ten pages per poll and ten per answer, with at most two answer walks in flight.

## Task 9d audit corrections (2026-11-01)

The parity world now saves the server's inactive timeout as 15 minutes through Server Settings →
Overview, so `task-4/t4-afk-phone` uses the prototype's “After 15 minutes”. Apply these corrections
when regenerating the 9d report:

| Row | Classification | Reason |
|---|---|---|
| `task-4/t4-afk-phone` | match | The world's AFK timeout is 15 minutes, matching the prototype's copy. Header, empty-state treatment and Go AFK button size agree; the prototype phone bezel is excluded. |
| `task-5/gap102-phone-settings-signin` | accepted deviation | This account has an authenticator and no passkey, so its removal guard and Add passkey state differ from the prototype's factor inventory. Phone navigation, Sign-in heading, factor-row geometry/icons and 32px action buttons agree. |
| `wave-a-gaps/gap102-phone-settings-signin` | accepted deviation | This account has an authenticator and no passkey, so its removal guard and Add passkey state differ from the prototype's factor inventory. Phone navigation, Sign-in heading, factor-row geometry/icons and 32px action buttons agree. |

`parity/task-9d/results.md` and `counts.json` are absent from this checkout. No report or counts
were regenerated, and historical screenshots were not relabeled as new captures. The AFK change
moves one row to match; aligning the duplicate Sign-in rows moves one row to accepted deviation,
so these two corrections leave the audit's aggregate counts unchanged (42 match, 130 accepted
deviation, 0 differs, 172 total).
