# Flow 20: connection statistics from the voice panel's signal bars

Interface spec: `docs/superpowers/specs/2026-12-18-connection-stats-design.md` (binding; it wins over this summary).
References: `docs/design/signal/voice-panel/connection-stats.html` and `png/connection-stats.png`.

## States

| State | UI |
|---|---|
| in a call, the bars hovered or focused | the bars are their own button (`voice.stats.bars`); its tooltip shows ping, upload, download and packet loss, then a rule and `voice.stats.more` |
| the bars pressed | the `voice.stats.title` popover opens above the voice panel: the quality pill, the Ping, Jitter and Packet loss tiles, the 60 s ping graph, a hint when one applies, the Audio, Your share or Your camera, and Route sections, and the footer `voice.stats.footer` |
| a value over its limit | the value turns amber or red and a hint sentence (`voice.stats.hint.*`) says what is wrong; colour is never the only signal |
| reconnecting | the pill says `voice.stats.pill.connecting`; the popover stays open and the reconnect count grows |
| Copy pressed | a plain-text, name-free report goes to the clipboard; for 2 s the footer says `voice.stats.copied` and the Copy button shows a check |
| an unread value | "—" |
| leaving the call, or the call ending | the popover closes |

## Keyboard map

| Keys | Action |
|---|---|
| Tab | Copy, Close |
| Enter or Space on the bars | open or close the popover |
| Esc | close the popover; focus returns to the bars |

## Focus rules

Opening moves focus into the popover (a dialog named `voice.stats.title`). Esc and Close return focus to the bars; a press outside leaves focus where it landed. Opening the statistics, the soundboard picker or "Your share" closes the other two without moving focus back to their buttons.

## Announcements

Values that change every second are not announced. The graph's name (`voice.stats.graph.name`, or `voice.stats.graph.nameEmpty` before the first read) is updated for a screen reader at most once every 10 s. Copy announces `voice.stats.copiedSpoken`.

## Copy

The Route section's protection copy (`voice.stats.row.encryption`, `voice.stats.e2ee`, `voice.stats.paused` and
`voice.stats.row.decryptFailed`) lives in `clients/desktop/strings/privacy.ts` (F10); the rest in
`clients/desktop/strings/connectionStats.ts`.

`voice.stats.title='Connection'`
`voice.stats.bars='Connection details'`
`voice.stats.more='Press for more'`
`voice.stats.copy='Copy statistics'`
`voice.stats.close='Close'`
`voice.stats.copied='Copied. Paste it into a bug report.'`
`voice.stats.copiedSpoken='Copied.'`
`voice.stats.footer='Measured on this device, once a second while this is open.'`
`voice.stats.pill.good='Good'`
`voice.stats.pill.weak='Weak'`
`voice.stats.pill.bad='Bad'`
`voice.stats.pill.connecting='Connecting'`
`voice.stats.pill.paused='Paused'`
`voice.stats.tile.jitter='Jitter'`
`voice.stats.unit.ms='ms'`
`voice.stats.unit.pct='%'`
`voice.stats.graph.title='Ping · last 60 s'`
`voice.stats.graph.range='min {min} · avg {avg} · max {max} ms'`
`voice.stats.graph.name='Ping over the last 60 seconds: lowest {min}, average {avg}, highest {max} milliseconds.'`
`voice.stats.graph.nameEmpty='Ping over the last 60 seconds: not read yet.'`
`voice.stats.hint.loss='Packets are getting lost, so voices may cut out. A cable or a spot closer to the router usually helps.'`
`voice.stats.hint.ping='Your ping is high, so others hear you late. Something else on your network may be using the line.'`
`voice.stats.hint.jitter='Your connection is uneven, so voices may sound choppy.'`
`voice.stats.hint.relay='Your network blocks a direct path, so the call is relayed. That adds delay.'`
`voice.stats.section.audio='Audio'`
`voice.stats.section.share='Your share'`
`voice.stats.section.camera='Your camera'`
`voice.stats.section.route='Route'`
`voice.stats.row.sending='Sending'`
`voice.stats.row.receiving='Receiving'`
`voice.stats.row.lostOut='Lost on the way out'`
`voice.stats.row.noise='Noise suppression'`
`voice.stats.row.codec='Codec and bitrate'`
`voice.stats.row.heldBack='Held back by'`
`voice.stats.row.server='Media server'`
`voice.stats.row.path='Path'`
`voice.stats.row.encryption='Encryption'`
`voice.stats.row.decryptFailed='Frames that could not be decrypted'`
`voice.stats.row.since='In this call for'`
`voice.stats.audio.send='{codec} · {khz} kHz · {rate}'`
`voice.stats.people.one='1 person · {rate}'`
`voice.stats.people.other='{n} people · {rate}'`
`voice.stats.lost='{lost} of {sent} packets'`
`voice.stats.video.size='{w} × {h} · {fps} fps'`
`voice.stats.video.codec='{codec} · {rate}'`
`voice.stats.held.none='Nothing'`
`voice.stats.held.bandwidth='Your upload speed'`
`voice.stats.held.cpu='Your processor'`
`voice.stats.held.other='Something else'`
`voice.stats.path.direct='Direct · {proto}'`
`voice.stats.path.relayed='Relayed · {proto}'`
`voice.stats.proto.udp='UDP'`
`voice.stats.proto.tcp='TCP'`
`voice.stats.proto.tls='TLS'`
`voice.stats.e2ee='End to end'`
`voice.stats.paused='Paused'`
`voice.stats.kbps='{n} kb/s'`
`voice.stats.mbps='{n} Mb/s'`
`voice.stats.minutes='{m} min'`
`voice.stats.hours='{h} h {m} min'`
`voice.stats.reconnects.one='1 reconnect'`
`voice.stats.reconnects.other='{n} reconnects'`
`voice.stats.since='{time} · {reconnects}'`
