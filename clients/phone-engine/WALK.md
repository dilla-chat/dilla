# The phones' walk host

`examples/walk-host.rs`: a real test host for the walks of both phones (Android's `live.sh` on emulator-5590, the iPhone's on the
simulator), with two throwaway accounts and the desktop's own client on the other side. Agreed with the Android app's builder on
30 December 2026. Dev-only: it links `dilla-client`'s testing host.

## Running it

```sh
cd clients/phone-engine
export DILLA_TESTHOST=<path to dilla-testhost> DILLA_CORE_WASI=<path to dilla_core_wasi.wasm>
cargo run --example walk-host            # or the built binary: <target>/debug/examples/walk-host
```

- `dilla-testhost`: `go build -tags dilla_testhost -o <path> ./cmd/dilla-testhost` from the repository's root.
- The WASI core: `cargo build --locked -p dilla-core-wasi --target wasm32-wasip1 --release` from the root.

When everything is there (the host, **ada** and **bob**, the server **Walk** with **#general**, the DM between them, and bob's
client connected), stdout gets **one JSON line** and nothing else, ever:

```json
{"public":"http://127.0.0.1:P","control":"http://127.0.0.1:C"}
```

Progress goes to stderr, without a secret. It takes about 3 s on this machine.

**It stops** when stdin ends, or on SIGTERM. Either way bob's client stops and every folder it made goes: the host's data and both
accounts' stores, under the repository's `target/`. A caller that holds stdin open with a pipe stops it with SIGTERM alone.

**The phone reaches `public`**, and only that: `adb -s emulator-5590 reverse tcp:P tcp:P` gives the emulator the same
`http://127.0.0.1:P`, so the app starts its engine with `allowLoopback = true`. The simulator reaches it directly. The device never
talks to `control`.

## The control listener

Plain HTTP/1.1 on 127.0.0.1, one request per connection, JSON in and out. A refusal is a 4xx or 5xx with `{"code": "E_…"}`.

| Request | Answer |
|---|---|
| `GET /ada` | `{"address", "username", "password", "recoveryKey"}`: what the person types to add the phone. A throwaway account's; never printed or logged by the host. Keep it in a file of mode 600, and remove it at the end. |
| `GET /code` | `{"code": "123456"}`: ada's next authenticator code. Every call gives one that was not given before; the host's own clock decides, and it may move it on. Fetch it last, just before it is typed. |
| `GET /ids` | `{"server", "channel", "dm", "serverName", "channelName", "peerName"}`: the ids as the engine has them (hex), and what the screens show: `Walk`, `general`, and bob as ada's list of DMs names him (`Bob`). |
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
