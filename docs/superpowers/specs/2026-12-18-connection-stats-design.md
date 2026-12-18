# Connection statistics (voice panel)

Status: interface design, asked for by Jonas on 2026-12-18 ("can we do 'nerd' statistics if you press this?",
on the panel's status line). Written against `main` at `9e3afec`. Decisions settled 2026-12-18 (see "Decisions");
the plan is `docs/superpowers/plans/2026-12-18-connection-stats.md`.

References, in `docs/design/signal/voice-panel/`: `png/connection-stats.png` and `connection-stats.html`
(four frames: hover, a good connection, a weak connection, while sharing after Copy). The HTML is a design
reference, not code to port. Every number in the frames is invented. Where this spec and the frames differ
(the hover target, units, the codec, the loss hint), this spec wins.

## Intent

The panel's status line says "Voice connected · Casa Bonita · 3 ms". Pressing its signal bars opens a panel with
what the client already measures about the call, and a little more, so a person can see why a call sounds bad and
can paste the numbers into a bug report.

## What exists today (keep)

- `screens/voice/panel.rs`: the link bars (`link_bars`, drawn, 16 × 14), the status block (label and place line,
  the button `voice-dock-name`, named "open the call in {where}", which opens the call's stage on click, Enter or
  Space) and its hover tooltip of four rows (`link_details`: ping, upload, download, packet loss; id
  `voice-dock-details`).
- `screens/voice/mod.rs` `link_quality`: Bad when ping > 300 ms or loss > 5 %, Poor when ping >= 150 ms, else Good.
  The panel label follows it (`PanelLabel::Weak` for Poor).
- `dilla-client` `state/voice.rs` `OwnCall`: `ping_ms`, `rate_kbps`, `loss_pct`, read every 2 s
  (`session.rs` `LINK_EVERY`).
- `dilla-media` `room.rs`: `LinkRead` (ping, byte counters, inbound packets, `remote_fraction_lost`),
  `rtt_ms_of`, `link_path_of` (candidate type, transport and relay protocol of the pair in use), `sent_video`.
- `Call::stats()`: the frame transform's per-device `encrypted` and `failed` counters.
- `CALL_STATS` (`features/voice.rs` `CallStatsReport`, every 10 s): sends only `frames_encrypted` and
  `decrypt_failures`. This feature does not read from it and does not change it.

The status block keeps its press: it still opens the call's stage. The statistics open from the bars.

## Design

### The bars as a button

- The link bars become their own button, `voice-dock-bars`, named "Connection details" (role button,
  `expanded` true or false). The status block (label and place line) stays the separate button it is today
  (`voice-dock-name`, "open the call in {where}", opens the stage). The noise suppression and leave buttons to
  their right are unchanged.
- The button's box is 24 × 24 (the smallest target the a11y lint allows), the 16 × 14 bars centred in it, with a
  -4 px horizontal margin so the bars and the status row do not move.
- Hover and keyboard focus: fill `color::SURFACE_HI`, radius 6. Focus also draws the usual ring.
- While the statistics are open: the same fill plus a 1 px inset `color::HAIRLINE_2` line.
- Press (click, Enter or Space) toggles the statistics.
- The hover tooltip moves from the status block to the bars button, with its four rows, and gains a last line
  under a 1 px `color::CARD_EDGE` rule, 6 px above and below the rule: "Press for more" in `color::FG_2`. It shows
  on hover and on keyboard focus, and not while the statistics are open. The status block has no tooltip any more.
- Only a live panel has it (R7: an inert panel has no handlers, no button and no tooltip).

### The panel

A popover above the voice panel in exactly the soundboard picker's place and style
(`2026-12-12-soundboard-design.md`, "The picker"): anchored to the sidebar's left edge, 8 px in from the left and
8 px above the panel, **380 px wide**, fill `color::SURFACE_2`, 1 px `color::CARD_EDGE`, radius 10, shadow `s2`,
`sModal` entrance over `motion::POPOVER`. **Padding 10, 12 between its parts.** Its height is its content; if the
window is too short it scrolls inside, and its top never goes above 8 px from the window's top. It is its own
popover drawn by the voice dock (the picker exists only in community calls; the statistics work in every call,
DMs included).

At most one of these three is open at a time: the statistics, the soundboard picker and "Your share" (from the
panel or from the stage's bar). Opening one closes the others without moving focus back to their buttons; focus
goes to the one that opened.

It closes on: a second press of the bars, `Esc` (focus returns to the bars), the Close button (focus returns to
the bars), a press outside it (focus stays where the press put it), opening the picker or "Your share", leaving
the call, and the call ending. A call that goes `Idle` with a next call set (the given-up-room rejoin) is not a
leave. It stays open through a reconnect and shows what it can.

Parts, top to bottom:

1. **Header**, 28 high: "Connection" 13 / 700; 8 px; the quality pill; then, right aligned, two 26 px icon
   buttons 2 px apart, radius 5: Copy (`copy`) and Close (`x`), icons 14 px, `color::FG_STRONG`.
   - Pill: 20 high, fully rounded, padding 0 / 8, 10.5 px, a 6 px dot and 6 px gap, 1 px border of its colour at
     about 33 % alpha. It follows the panel label (`label_for`): "Good" (`OK`), "Weak" (`WARN`), "Bad"
     (`DANGER`), "Connecting" (`WARN`), "Paused" (`WARN`). It also says "Connecting" while the media connection
     reconnects (the SDK's Reconnecting until Reconnected), even though the call stays `In`; the panel label does
     not change for it.
2. **Three tiles** in a row, 6 px apart, equal widths: Ping (ms), Jitter (ms), Packet loss (%).
   Each: padding 8 / 10, 1 px `color::HAIRLINE`, radius 8, fill `color::BG_2`; label `text-micro` (10 / 600,
   uppercase, tracking 0.12em, `FG_2`); 2 px; value 16 / 700, line height 22, tabular; unit 10.5 `FG_2`, 3 px after
   the value. Ping and Packet loss show `OwnCall`'s `ping_ms` and `loss_pct` (the same numbers as the label and the
   tooltip; loss to one decimal); Jitter shows the newest 1 s read. An unread value is "—" (`UNREAD`).
3. **Ping graph**: a heading line (micro label "Ping · last 60 s" left; "min 2 · avg 3 · max 5 ms" right, 10.5,
   `FG_3`, tabular), 4 px, then a box (padding 6 / 12, 1 px `HAIRLINE`, radius 8, fill `BG_2`) holding a
   334 × 40 line graph: one sample a second, newest at the right, 1.5 px line, round joins; a 1 px `HAIRLINE`
   baseline and a dashed mid line. The line takes the pill's colour. The vertical scale runs from 0 to
   max(40 ms, the window's highest ping × 1.1). Fewer than 60 samples draw from the right; one sample is a dot;
   none draws only the baseline and mid line, and the heading's right side is "—". A read that failed adds no
   sample. With reduced motion it still updates (it is data, not decoration). One sample a second; the graph glides
   and values ease between samples (direct under reduced motion). The graph scrolls steadily while samples arrive
   and rests when they stop. (Jonas: continuous scroll.) The graph is seeded from the dock's remembered minute on
   open (see Sampling); interpolated points are for drawing only.
   Smoothing (binding): number values ease over 800 ms (`NUMBER_RUN`) on CSS ease-in-out, from what is on screen when
   a reading arrives mid-ease. The graph's scale grows at once on a spike, so it is never cut at the top, and eases only
   when it shrinks. The graph glides linearly over each 1 s sample interval (`GLIDE_RUN`). Frames are requested only
   while something is moving, the popover is open, motion is allowed and readings arrive; at rest nothing is drawn
   again or formatted. Reduced motion means no animation: readings show as they are and no frame is asked for.
4. **Hint**, when one of the sentences below applies and the pill is not Connecting or Paused: padding 8 / 10,
   radius 8, 1 px `WARN` at 30 % alpha, fill `WARN` at 7 % (both `DANGER` when the pill says Bad), a 13 px alert
   icon (`triangle-alert`), 8 px, one sentence 11 / 16. The first that applies:
   - loss >= 2 %: "Packets are getting lost, so voices may cut out. A cable or a spot closer to the router usually
     helps." (Neutral: `loss_pct` is the worse of both directions.)
   - ping >= 150 ms: "Your ping is high, so others hear you late. Something else on your network may be using
     the line."
   - jitter >= 30 ms: "Your connection is uneven, so voices may sound choppy."
   - the path is relayed: "Your network blocks a direct path, so the call is relayed. That adds delay."

   So a value coloured amber or red by loss, ping or jitter always comes with a sentence (colour is never the only
   signal).
5. **Sections**: a micro heading, 4 px, then rows. A row is 20 high, 11 px: label left in `FG_2`, value right in
   `FG`, tabular, never wrapping; 2 px between rows; 12 px between sections (the popover's gap).

   | section | row | value | from |
   |---|---|---|---|
   | Audio | Sending | "Opus · 48 kHz · 32 kb/s" | the microphone's outbound audio RTP: codec mime and clock rate, byte rate between 1 s reads |
   | Audio | Receiving | "2 people · 64 kb/s" | people: the devices with a verified audio track (the session's `PeerSets::audio`); rate: inbound audio byte rate |
   | Audio | Lost on the way out | "0 of 14 210 packets" | the microphone's remote-inbound `packets_lost` over its outbound `packets_sent` (cumulative for this call); "—" until the first remote report |
   | Audio | Noise suppression | "Lightweight", "Automatic", "Off" | `voice_prefs.values.noise` (the preference, also after a fallback) |
   | Your share | Sending | "1920 × 1080 · 30 fps" | the source's top active simulcast layer: frame width, height, frames per second |
   | Your share | Codec and bitrate | "VP8 · 2.4 Mb/s" | the codec of that layer's `codec_id` (always VP8 today); the byte rate summed over the source's layers |
   | Your share | Held back by | "Nothing", "Your upload speed", "Your processor", "Something else" | the top layer's `quality_limitation_reason`: None / Bandwidth / Cpu / Other |
   | Route | Media server | host only, no scheme, port, path or query | `MediaLink.url` (`Voice::media()`); "—" when it does not parse |
   | Route | Path | "Direct · UDP", "Relayed · UDP", "Relayed · TCP", "Relayed · TLS" | `link_path_of` (publisher, else subscriber): Relayed when the candidate is `relay` (with its relay protocol), else Direct with the transport protocol |
   | Route | Encryption | lock icon 11 px + "End to end", in `OK` | constant while media keys are held; "Paused" in `WARN` while `OwnCall::paused()` |
   | Route | In this call for | "41 min · 0 reconnects" | time since the call first reached `In` on this channel (`ConnectedOnce`, read unfiltered, so it shows under reduced motion too; "—" when unknown); reconnects counted since then |

   - "Your share" exists only while this device sends video. With the screen its heading is "Your share"; with the
     camera and no screen it is "Your camera"; with both, two sections ("Your share", then "Your camera").
   - A row "Frames that could not be decrypted" with the count is added under Encryption **only when the count is
     above 0**, in `WARN` (the sum of `Call::stats().failed`).
   - A value over its limit is `WARN` or `DANGER` (below); everything else is `FG`.
   - Rates are "{n} kb/s" under 1000 kb/s and "{x.x} Mb/s" from 1000 kb/s (one decimal, 1000 kb/s = 1 Mb/s).
     Counts group thousands with a no-break space ("14 210").
   - Durations: "{m} min" under an hour (0 under a minute), "{h} h {m} min" from an hour.
6. **Footer**: a 1 px `HAIRLINE` rule, 8 px, then 10.5 / 15 in `FG_3`: "Measured on this device, once a second
   while this is open." For 2 s after Copy: "Copied. Paste it into a bug report." and the Copy button shows a
   check in `OK`.

### Limits and colours

The pill and the panel label keep using `link_quality` unchanged. Single values are coloured on their own:

| value | amber (`WARN`) | red (`DANGER`) |
|---|---|---|
| Ping | >= 150 ms | > 300 ms |
| Packet loss (tile and "Lost on the way out") | >= 2 % | > 5 % |
| Jitter | >= 30 ms | > 60 ms |
| Path | relayed | never |
| Sending (audio) bitrate | under 24 kb/s while this device is speaking (its voice gate is open) | never |
| Held back by | anything but "Nothing" | never |
| Reconnects | 1 or more | never |

The loss and jitter amber limits and the jitter red limit are new and only colour text here. They do not change
`link_quality` (so a 3 % loss colours the tile amber while the label can still say "Voice connected").

The microphone runs with DTX, so silence, mute and a released push-to-talk send almost nothing: the audio bitrate
is coloured only while this device is speaking (it is in the speaking set and its gate sends), never in silence.

### Copy

Plain text, English regardless of locale, no user names, no user or device ids, no IP addresses, no channel or
server names. The media server's host is included (Jonas, 2026-12-18). One `key: value` per line, in the panel's
order, starting with the client version and the time in UTC, and ending with the last 60 ping samples on one line,
oldest first. Rates and units are as in the panel; counts have no thousands separator.

### Sampling

The dock's own read stays as it is: every 2 s, feeding `set_ping`, `set_rate`, `set_loss` and the RTT report to
the instance. While the panel is open, a **separate** read runs once a second (one `get_stats` on the session's
`SessionStats`), stalling out after 900 ms, one in flight at a time. It feeds only the panel: the jitter, the 60 ping
samples, the audio, video and route rows. When the panel closes it stops and its own samples are dropped. The
session keeps the dock's 2 s pings for the last minute (memory only, never persisted or logged), and the graph is
seeded from them on open. Interpolated points are for drawing only: min/avg/max, the graph's name and Copy use real
readings only, and Copy marks the 2 s readings "(earlier: every 2 s)". A gap over 5 s is never bridged; a single
unread reading is joined across (visible breaks are a parked follow-up). Nothing is sent to the server because of it (`CALL_STATS` and the RTT report are untouched), and
nothing here is logged (the new read does not log paths).

New values read from the same report (pure functions over recorded reports, like `rtt_ms_of`, in `dilla-media`):
jitter (the largest audio jitter of the inbound streams and of the remote reports of what this device sends, in
ms), the microphone's outbound packets sent and remote packets lost, its codec and clock rate, inbound audio bytes,
and per video source (camera, screen): top active layer's width, height, frames per second,
`quality_limitation_reason`, codec, and bytes summed over its layers.

Reconnects: `dilla-media` reports the SDK's `Reconnecting` and `Reconnected` room events as media events. The
session counts each `Reconnected` (and a rejoin of the same channel after a given-up room) since the call first
reached `In` on that channel, and marks "reconnecting" between the two events.

### Strings (new, under `voice.stats.*`)

Title "Connection"; pill "Good", "Weak", "Bad", "Connecting", "Paused"; tiles "Ping", "Jitter", "Packet loss";
"Ping · last 60 s"; "min {min} · avg {avg} · max {max} ms"; the four hints; section and row labels and values
as in the table; "Press for more"; the two footer lines; button names "Connection details", "Copy statistics",
"Close"; the dialog and graph names. Units "kb/s" and "Mb/s". Reuse `voice.dock.details.ping`, `.loss` and
`settings.voice.lightweight/automatic/off` where the text is the same.

### Accessibility

- The popover is a dialog named "Connection"; focus moves to it on open and returns to the bars on Esc or Close;
  Tab order is Copy, Close. Rows are read as "label, value".
- The graph has one name: "Ping over the last 60 seconds: lowest {min}, average {avg}, highest {max}
  milliseconds." It is not updated for a screen reader more than once every 10 s.
- Values changing every second are not announced. Copy announces "Copied."
- Colour is never the only signal: the hint sentence says what is wrong; the other coloured values are words or
  counts.

## Tests

- Pure: each limit colours as in the table at, just under and just over its edge; the audio bitrate only while
  speaking; the hint picks the first that applies and shows none while Connecting or Paused; the pill follows
  `label_for` and says Connecting while reconnecting; unread values draw "—"; units at 999 / 1000 kb/s.
- Pure: the new stats readers over recorded reports (with and without video, with a two-layer screen share and a
  camera, with a relayed pair, with no remote report yet, with screen audio beside the microphone).
- Pure: the graph's scale and its points for 0, 1, 59, 60 and 61 samples.
- Pure: the Copy text for a fixed state, and that it contains no name or id from the state.
- Media: `Reconnecting` and `Reconnected` reach the session as media events and show no notice.
- Client: pressing the bars opens it and sets `expanded`; a second press, Esc, Close and a press outside close it;
  the status block still opens the stage; opening it closes the soundboard picker and "Your share", and the
  reverse; leaving the call closes it, a reconnect and a same-channel rejoin do not.
- Client: the 1 s read runs only while it is open; the dock's 2 s read and the RTT report do not change.
- Client: an inert panel (R7) has no bars button and no tooltip line.
- Parity: new goldens for the four frames.

## Decisions (2026-12-18)

Jonas's answers and the plan's rulings; they replace the open decisions this spec had.

1. **The press.** The statistics open from the signal bars only. The bars become their own small button (hover,
   focus ring, the four-row tooltip with "Press for more" moves to it, `expanded`). The label and place line keep
   opening the call's stage. (Jonas)
2. **Sampling.** Once a second while the panel is open, for a smooth 60-point graph; back to today's cadence on
   close; `CALL_STATS` untouched. (Jonas) Ruling: a separate 1 s read only while open; the dock's read and the RTT
   report stay on 2 s. Amended (Jonas, 2026-12-18): the 1 s read still runs only while open and its own samples
   drop on close, but the session keeps the dock's 2 s pings for the last minute (memory only, never persisted or
   logged) and the graph is seeded from them on open. Interpolated points are for drawing only; min/avg/max, the
   graph's name and Copy use real readings only; Copy marks the 2 s readings "(earlier: every 2 s)". A gap over 5 s
   is never bridged; a single unread reading is joined across (visible breaks are a parked follow-up).
3. **Limits.** Jitter amber >= 30 ms, red > 60 ms; loss amber >= 2 %, red > 5 %. (Jonas)
4. **Media server host** is shown in the panel and included in Copy. (Jonas)
5. **Reconnects** are counted: `dilla-media` handles LiveKit's Reconnecting / Reconnected; the pill says
   "Connecting" during one. (Jonas)
6. **Audio sending bitrate** is amber only while the voice gate is open (speaking) and under 24 kb/s (DTX makes
   silence low). (Jonas)
7. **One neutral loss hint**: "Packets are getting lost, so voices may cut out. A cable or a spot closer to the
   router usually helps." (Jonas)
8. **The statistics and "Your share" close each other**, as the statistics and the soundboard picker do. (Jonas)
9. Rulings:
   - the path comes from `link_path_of` (publisher, else subscriber), not `CallStatsReport`;
   - "Receiving" counts people as devices with a verified audio track;
   - a share shows its top simulcast layer per source; the codec row says VP8 (the frames' "VP9" is invented);
   - units are kb/s and Mb/s (as the existing `voice.dock.details.kbps`);
   - "Held back by" Other is "Something else";
   - the bars button is named "Connection details";
   - the frames' `#252A33` is `color::CARD_EDGE`;
   - the statistics are their own popover (the picker exists only in community calls);
   - "In this call for" is shown under reduced motion too;
   - jitter is the larger of the inbound and the remote-reported audio jitter;
   - the hint shows whenever one of its sentences applies (not only when the pill is not Good), so an amber loss
     or jitter tile is never colour alone.
