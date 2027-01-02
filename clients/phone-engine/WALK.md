# The phones' walk host

`examples/walk-host.rs`: a real test host for the walks of both phones (Android's `live.sh` on emulator-5590, the iPhone's on the
simulator), with two throwaway accounts and the desktop's own client on the other side. Agreed with the Android app's builder on
30 December 2026. Dev-only: it links `dilla-client`'s testing host.

## Running it

```sh
cd clients/phone-engine
export DILLA_TESTHOST=<path to dilla-testhost> DILLA_CORE_WASI=<path to dilla_core_wasi.wasm>
cargo build --features voice --example walk-host --example call-peer
cargo run --example walk-host            # or the built binary: <target>/debug/examples/walk-host
```

- `call-peer`: the host takes `DILLA_CALL_PEER`, else the one beside its own binary, and does not start without one. Build
  both from the same tree and profile, as above.

- `dilla-testhost`: `go build -tags dilla_testhost -o <path> ./cmd/dilla-testhost` from the repository's root.
- The WASI core: `cargo build --locked -p dilla-core-wasi --target wasm32-wasip1 --release` from the root.

When everything is there (the host with its in-process LiveKit, **ada** and **bob**, the server **Walk** with **#general** and
the voice channel **lounge**, the DM between them, bob's client connected, and bob in **lounge** playing), stdout gets **one JSON line** and nothing else, ever:

```json
{"public":"http://127.0.0.1:P","control":"http://127.0.0.1:C"}
```

Progress goes to stderr, without a secret. It takes a few seconds on this machine. The instance logs errors only.

**It stops** when stdin ends, or on SIGTERM. Either way bob leaves the call, `call-peer` ends, bob's client stops and every folder it made goes: the host's data and both
accounts' stores, under the repository's `target/`. A caller that holds stdin open with a pipe stops it with SIGTERM alone.

**The phone reaches `public`**, and only that: `adb -s emulator-5590 reverse tcp:P tcp:P` gives the emulator the same
`http://127.0.0.1:P`, so the app starts its engine with `allowLoopback = true`. The simulator reaches it directly. The device never
talks to `control`. `call-peer` also ends if the host is killed outright (its stdin ends).

## The voice channel

**lounge**, in the server **Walk**. bob is already in it: Home shows it with one person, and after joining, bob is drawn speaking
and the phone plays a steady 440 Hz tone. bob's media is `call-peer` (a process of the host's own); it plays nothing, so it
does not check what the phone sends. Only one device of bob's joins; the host does not rejoin if bob's call ends.

- **Android emulator:** the same `adb reverse` of the public port as above, and the app keeps using `http://127.0.0.1:P`.
  **Not `http://10.0.2.2:P`:** the engine takes plain http on a loopback address only, and the instance names its LiveKit
  `ws://127.0.0.1:P`, which on the emulator is the emulator itself without the reverse. The call's media is UDP, which
  `adb reverse` does not carry: it goes to the build machine's LAN address, which the SFU offers beside 127.0.0.1 and the
  emulator reaches through its NAT. So the build machine needs a network interface besides loopback.
- **iOS simulator:** `http://127.0.0.1:P` (or `localhost`) directly, signalling and media. The iPhone's lounge walk
  (`clients/ios/scripts/walk-engine.mjs … voice`: join, bob speaking, his level, mute and unmute, leave) runs on an engine test build
  with the silent audio host (`src/silent_audio.rs`, feature `testing`, picked by `DILLA_SILENT_AUDIO=1`), so the Mac's microphone
  and speakers stay out of it (`build-ios.sh` builds it only with `PHONE_ENGINE_WALK=1`), and it hears no tone; it checks bob drawn speaking instead.
- The phone needs its microphone allowed, or it joins listen-only.

## The control listener

Plain HTTP/1.1 on 127.0.0.1, one request per connection, JSON in and out. A refusal is a 4xx or 5xx with `{"code": "E_…"}`.

| Request | Answer |
|---|---|
| `GET /ada` | `{"address", "username", "password", "recoveryKey"}`: what the person types to add the phone. A throwaway account's; never printed or logged by the host. Keep it in a file of mode 600, and remove it at the end. |
| `GET /code` | `{"code": "123456"}`: ada's next authenticator code. Every call gives one that was not given before; the host's own clock decides, and it may move it on. Fetch it last, just before it is typed. |
| `GET /ids` | `{"server", "channel", "dm", "voiceChannel", "serverName", "channelName", "peerName", "voiceName"}`: the ids as the engine has them (hex), and what the screens show: `Walk`, `general`, bob as ada's list of DMs names them (`Bob`), and `lounge`. |
| `POST /send` `{"where": "channel" \| "dm", "text": "…"}` | `{"id": "<hex>"}`: bob sends it, and the host answers once the instance has it. 400 `E_REQUEST` for another `where` or no text. |
| `GET /received` | `{"messages": [{"where", "text", "seq"}]}`: what ada has written, from any device, as bob's client holds it: stored messages only, oldest first, the channel's before the DM's. |

Anything else is 404 `E_NOT_FOUND`.

## How `live.sh` uses it (Android)

1. Starts it with a pipe on stdin and reads the JSON line.
2. `adb -s emulator-5590 reverse` of the public port.
3. Seeds history: `POST /send` in the channel and in the DM.
4. `GET /ada` and `GET /ids`, then `GET /code` last, right before the instrumentation (typed within about 15 s). They go to a file of
   mode 600 on the emulator, removed at the end. A retry fetches a new `/code`.
5. Polls `/received` for the phone's message, then `POST /send`s bob's answer; the test waits up to 60 s for it on the phone.
6. SIGTERM, up to 15 s, then SIGKILL.

The Mac runs the same host for the iPhone's walk.

## Its check

`cargo build --features voice --example walk-host --example call-peer`, then with the two variables above
`cargo test --features voice --test voice_live walk_host -- --ignored`: it starts the host, signs a phone in as ada, sees
**lounge** with one person, joins, sees bob speaking and hears the tone, stops the host and checks no process is left (Linux).
