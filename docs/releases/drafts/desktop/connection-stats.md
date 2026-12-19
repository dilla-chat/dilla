# dilla desktop: next release (draft)

Draft notes for the next desktop release. They get a version and move to `docs/releases/desktop/<version>.md` when
Jonas says go.

Needs server v0.5.0 (wire 10). No server change.

- **Connection statistics.** Press the signal bars in the call panel to see ping, jitter, packet loss, a one-minute
  ping graph and what your audio and share send. Copy puts it on the clipboard for a bug report, without names.
  The graph scrolls smoothly and remembers the last minute, so it is full the moment you open it.

## Please check

- In a call, press the signal bars: Connection opens above the panel. Press Copy, paste, and look for the media
  server's host and no names. Press Esc to close it.
- Point at the bars: the ping, upload, download and packet loss show with "Press for more". Pressing the label still
  opens the call.

Wire: 10
