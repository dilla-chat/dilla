# Deploying dillad

dillad is one static binary (`dillad`) plus one file beside it, `dilla_core_wasi.wasm`, the MLS
core it runs inside wazero. Set `livekit.mode = 'sidecar'` and run `dillad media` as a second
process: the API can restart while the SFU keeps existing rooms. The API owns the `/rtc` join
gate, webhook receiver, TLS and TURN relay. Replacing the media process ends its rooms;
the updated client reopens community voice during the upgrade window. This page covers the install
script (`deploy/install.sh`, the one supported install: a native systemd install), the systemd units it
writes, and the Proxmox LXC helper. There is no container image.

### Upgrading to Bot v2 (wire 6)

Bot v2 is wire 6 with no compatibility: every desktop app has to update. The
[release notes](releases/v0.1.0-bot2.md) have the order. In short, upgrade `dillad` first, then the Bot, in one
maintenance window:

```sh
sudo sh install.sh --upgrade --yes
sudo sh install-bot.sh --upgrade --yes
```

`--yes` lets each script restart `dilla` while calls are live (restarting `dilla` restarts `dilla-media` and ends
them). Without it, a script refuses while a room has people in it. Between the two scripts the Bot is down, because
a v1 Bot is refused by the new `dillad`; the scripts say what to run next. The Bot is no longer a service of its
own (see [Dilla Bot installation](#dilla-bot-installation)). Read the backup of your old `bot.toml` before you
rely on the new defaults: a custom `reconcile_interval` or `[rate_limits]` in it is not carried over.

### The `dilla.service` memory change (the release after v0.1.0-bot2.4)

This release changes the `dilla.service` unit the installers embed: `LimitMEMLOCK=256M` is gone and
`MemorySwapMax=0` takes its place, because the Bot's store (SQLite3 Multiple Ciphers) cannot lock its pages in memory.
The unit, and the Bot it runs, can no longer be written to swap. It is a trade, not an addition: without the
`LimitMEMLOCK` line the locked-memory limit falls back to systemd's default of 8 MiB. `MemorySwapMax` needs cgroup v2,
which the supported Debian setup uses.

Only `install-bot.sh --upgrade` rewrites `dilla.service`; `install.sh --upgrade` leaves it as it is and logs
`dilla.service was not rewritten`. Upgrade `dillad` and the Bot together, with both installers of the same release:

```sh
sudo sh install.sh --upgrade
sudo sh install-bot.sh --upgrade
```

`install.sh` alone leaves the old unit in place. It backs up the database before it replaces anything (see
[The backup an upgrade takes](#the-backup-an-upgrade-takes)); `install-bot.sh` takes no copy of the Bot's state.

### Retired music provider settings and queues

Spotify integration has been removed. Older generated server configurations can
still contain a `[bot_spotify]` table with `client_id` and `redirect_url`. Older Bot
files can contain `spotify_client_id`, `spotify_redirect_url`, and
`spotify_helper_executable`. The loaders accept and discard those retired settings
without rewriting the files; unrelated unknown fields remain errors. Newly written
configuration omits the retired settings.

When a stored music queue contains an unsupported provider, the Bot archives the
exact original snapshot in its encrypted private state and replaces the active
queue in the same atomic transaction. Valid YouTube items remain available and
paused. An unsupported current item is removed from the active state and its
playhead resets. Ordinary queue edits and Clear work after recovery; the original
archive remains private and encrypted, including after an active queue is cleared.

If the archive transaction cannot commit, the original queue remains untouched.
The affected channel stays unavailable while healthy channels continue operating.
After resolving storage or transaction errors, restart the Bot to retry recovery.
Recovery logs identify the channel and error class without track contents or
credentials.

### Open tabs during an upgrade

`dillad` no longer serves a browser client (see [the release notes](releases/v0.1.0-gpui4.md)), so there are no tabs to
reload: upgrade `dillad` and `dillabot` together, as the notes of each release say. Older notes below that tell you
to reload a tab describe releases that served one.

Wire 5 adds ephemeral build, presence and coarse-call telemetry frames on the existing gateway. See
[transport inventory and rollback](../realtime-transport.md) for transport behavior, authorization and native-state
requirements. API and Bot artifacts must come from the same complete combined release.

Account kind (task S1, wire 4): `dillabot` stays on wire 3 next to wire-4 people, so the order above still holds. Once
clients run wire 4, do not roll `dillad` back below it (see
[Client data version per release](#client-data-version-per-release)).

For upgrades already running the media sidecar, the normal path is:

The desktop app updates itself and reconnects; `dillad` serves no web assets and no `/app-version.json`, and the
gateway sends no build hint. The media sidecar keeps the SFU room alive during an API restart, but the API's signalling
and TURN connections reset. The app attempts to rejoin voice after a lost connection. Restarting the media process
closes its rooms. A DM call that ends stays ended. A network or permission refusal can require a manual join.

`dillad doctor --config=/etc/dilla/dilla.toml` checks the configuration, the database, the data
directory's mode and ownership, the wasi core, the clock, the certificate, the TURN relay, the
blob tree and the passkey settings (`webauthn`), and prints one line per check. By default its `udp` leg reads WARN "not probed": dillad
runs no reflector, so the leg never proves the UDP forward, which can only be checked from outside.
With `doctor.udp_probe = false` the leg reads OK "skipped", and with `livekit.enabled = false` OK
with no media port to reach. Run it after every change.

## 1. The TLS modes

`tls.mode` in `dilla.toml` is the one switch. `dillad init` writes `acme_tls_alpn`.

| Mode | Use it when | What it needs |
|---|---|---|
| `acme_tls_alpn` (default) | dillad is reachable from the internet on 443/tcp at `instance.domain`, and nothing else on the host owns 443. | `instance.domain` resolving to the host, `instance.public_ip`, `tls.agreed = true`. Issuance uses the TLS-ALPN-01 challenge on 443 itself, so no port 80 is needed. |
| `acme_dns` | 443 is not reachable from the internet while the certificate is issued (a home connection, a split-horizon network), or you want a wildcard. | The same, plus `tls.dns.provider` and `tls.dns.credentials_file`. Issuance uses the DNS-01 challenge, which needs no inbound connection. |
| `acme_ip` | The instance has no domain of its own and clients connect to an address. | A public IP the certificate authority can reach on 443/tcp (validation is TLS-ALPN-01). dillad forces the `shortlived` profile, the only one that permits IP names, so certificates are renewed far more often; `tls.renewal_window_ratio` sets when. |
| `behind_proxy` | A reverse proxy you already run terminates TLS. | dillad listens on `server.plain_listen` (`127.0.0.1:8080` by default) and trusts `X-Forwarded-For` only from `server.trusted_proxy_cidrs`, which must be non-empty. `instance.public_ip` and `tls.agreed` are not required. |

**Probing health.** `/healthz` (liveness) and `/readyz` (readiness) are served on `server.plain_listen` only. dillad does not also listen on the loopback address, so probe the address configured there, for example `curl -fsS http://10.0.0.5:8080/readyz` for `plain_listen = '10.0.0.5:8080'`. A `curl` to `127.0.0.1` prints `000` unless `plain_listen` is a loopback address. The installer's `--listen` sets it.

In every mode except `behind_proxy`, TURN shares 443 with the web server: a demultiplexer in front
of the TLS listener hands STUN to the relay and everything else to HTTPS. Only 443/tcp and
7882/udp (LiveKit's media port) need to be open.

### What the TURN relay can reach

The relay is restricted to the host's own SFU, by address and by port. It refuses a
`CreatePermission` or `ChannelBind` for any peer address that is not `livekit.node_ip` (plus, with
`livekit.advertise_internal_ip`, the host's interface addresses LiveKit also listens on, minus
`livekit.ips_excludes`), and it refuses all of them when LiveKit is off. On an admitted address the
relay socket then exchanges datagrams only with LiveKit's media port, `livekit.udp_port` (7882; with
`udp_port = 0`, LiveKit's 50000-60000 range), and never with another relay allocation: anything a
client sends elsewhere, and anything that arrives from elsewhere, is dropped and counted in
`dilla_turn_peer_drops_total`. Other UDP services on the admitted addresses, loopback included when
`livekit.node_ip` is unset, are not reachable through the relay, and one member cannot push traffic
into another member's relayed call. With `udp_port = 0` every port of that range on the admitted
addresses is reachable, so keep other services out of 50000-60000 there, or set a fixed `udp_port`.

The relay also bounds what one credential, and the whole instance, can hold: a TURN connection that
has not created an allocation within 30 seconds of connecting is closed, and so is one that has gone
61 minutes without an authenticated request on its allocation (longer than any allocation lives
without a refresh). Unauthenticated bytes, an `Allocate` refused at a quota, and the requests of a
revoked device or an expired credential do not keep a connection open. An `Allocate`
with `EVEN-PORT` or `RESERVATION-TOKEN` is refused with 508 (browsers never send either). At most
8192 relay allocations are live on the instance at once, whatever the devices; past that, an
`Allocate` is refused with 486, counted in `dilla_turn_capacity_refusals_total` and logged at WARN.
This is a fixed backstop until device enrolment per user is capped.

The relay offers UDP relays only. It refuses an RFC 6062 TCP allocation (`REQUESTED-TRANSPORT` TCP)
with STUN error 508, so no `Connect` can open a TCP connection to an admitted address. Browsers never
ask for one. Regression note: before this was fixed, pion's default relay generator served TCP
allocations, and any holder of a call credential could reach every TCP service on the admitted
addresses, loopback included. If you ran an instance built before that fix, check your TCP services
on those addresses.

### The `behind_proxy` TURN consequence

A TLS-terminating proxy cannot forward the TURN traffic that shares 443, so in `behind_proxy` mode
the relay has its own listener, `turn.listen`, and it is required while `turn.enabled` is true.
Either the operator publishes a second TCP port straight to dillad for TURN, or the UI shows the
explicit relay-unavailable dialog and the call is UDP-or-nothing. Decide this when you pick the
mode: a proxy in front of dillad is a convenient way to share 443 with other sites, and the price
is one more port to open, or calls that fail for people behind a UDP-blocking network.

dillad does not terminate TLS on `turn.listen`: the relay there is plain TURN over TCP (a recorded
deviation from the design, which puts TURN/TLS on the relay itself before the first public
release). Media stays DTLS-SRTP with SFrame end to end, but a relay credential's username
(`<expiry>:<device_id>:<issued>`), the allocation requests and the call timing cross the network in the
clear unless you put TLS in front of it: a TCP stream proxy that terminates TLS and forwards to
`turn.listen` (with `turn.proxy_protocol` if it sends a PROXY header). Tell clients where it is with
`turn.public_url`, which they are handed verbatim instead of `turn:<domain>:<turn.listen port>`:

```toml
[turn]
enabled = true
listen = "127.0.0.1:13478"
public_url = "turns:turn.example.org:5349?transport=tcp"
```

Set `turn.public_url` whenever the port the world reaches differs from `turn.listen`'s, TLS or not.

### TURN knobs for long calls

| key | default | what it bounds |
|---|---|---|
| `turn.credential_ttl` | `"1h"` (at least `"1m"`) | how long a relay credential handed out with a call can open a new allocation |
| `turn.max_allocation_age` | `"2h"` | how long one allocation keeps working after its credential was issued; never shorter than `credential_ttl` |
| `turn.allocations_per_device` | `4` (1–16) | live allocations per device; a browser needs about two per network it gathers on |

The credential's expiry is checked when an allocation is made, not on every refresh, so a relayed
call outlives its credential; `turn.max_allocation_age` is measured from the issue time each
credential carries, so changing `turn.credential_ttl` never lengthens an old credential's life, and
after it the browser re-allocates with the servers it re-fetched. A revoked, quarantined or
logged-out device loses its relay allocations at once. A user disabled by the running instance loses
them as soon as the call cut queue handles the user (at once while the SFU runs and the queue has
room), otherwise like a revocation written by `dillad admin`, which reaches a device holding an
allocation within about a minute (62 seconds at worst) while the database answers; the relay's own
lookup of a device on its next authenticated request can be up to 30 seconds late, as a "not barred"
answer is trusted for 30 seconds. The relay holds
its revocations in memory, so it refuses every credential issued before it started: after a restart
every client fetches a new one with its next call start. If the host's wall clock steps backwards, a
cut device's call start answers 429 until the clock passes the cut, and a step back past the moment
`dillad serve` started refuses every start until the clock passes it; keep the clock disciplined
(NTP slewing, not stepping). `dillad doctor` run from another host mints its relay probe on that
host's clock, which must be within 2 seconds of the server's. Watch `dilla_turn_allocations`, `dilla_turn_quota_refusals_total`,
`dilla_turn_relay_bytes_total` and the `turn_relay` leg of the admin diagnostics; raise
`turn.allocations_per_device` when refusals appear. `dilla_turn_cut_overflows_total` counts the
revocations that found the relay's revocation table full (65 536 live entries) and refused every
device's earlier credentials instead, each logged at WARN; any value above 0 means a mass relay
reconnect happened and is worth investigating. If `livekit.node_ip` is a public address the
host does not hold (behind NAT) and `livekit.advertise_internal_ip` is on, the relay does not admit
`node_ip` and `dillad serve` logs a warning saying so: relayed media pairs with the host's own
addresses instead.

### Behind a WireGuard tunnel (Pangolin): MTU and UDP 7882

Pangolin's `gerbil` and `newt` both default the tunnel MTU to **1280** (not the 1420 the design
assumed). WebRTC keeps RTP packets at most 1200 bytes, which fits with 36 bytes to spare over IPv4
and 16 over IPv6; raise `MTU` on both ends only together. The raw UDP forward for LiveKit's media
port is Traefik's UDP router in gerbil's network namespace, and Pangolin's installer defines no UDP
entry point, so add one with a session timeout well above LiveKit's 2-second keepalive (Traefik's
default is 3 seconds, and every expiry re-dials with a new source port):

```yaml
# Traefik static configuration
entryPoints:
  udp-7882:
    address: ":7882/udp"
    udp:
      timeout: 30s
```

and publish `7882:7882/udp` on the `gerbil` service. The 30-second value is pending the founder-path
measurement (follow-up card 6); the instance itself still publishes only 443/tcp and 7882/udp.
A UDP entry point that already exists without a `timeout` also falls back to Traefik's 3-second
default, so give it `timeout: 30s` as well.

- **The `udp` leg of `dillad doctor` never proves the forward.** By default it reads WARN
  "not probed", with or without the forward: dillad runs no reflector, so it cannot see the forward
  from inside. `ss -ulpn` on the Pangolin host should show a socket on `:7882` (the docker-proxy
  socket for gerbil's published port), but what settles it is the SFU's log line during a call:
  `participant active … connectionType: udp`.
- **Give the raw UDP resource exactly one target:** the node the container runs on. With one target
  per site, as HTTP resources have, the stream reaches the SFU from several source addresses and
  ICE re-validates without end.
- **Recreating `traefik` and `gerbil` drops every tunnel.** The public hostnames then answer 404
  (not 502) for about 20 seconds until the tunnels recover. Do it when nobody is in a call.

### LiveKit

dillad renders LiveKit's configuration itself from `[livekit]`; there is no LiveKit YAML to edit.
What it fixes, and the keys that change it:

- **Codecs.** Opus (no RED, no PCMU/PCMA), VP8 and H.264; dilla's clients publish H.264 only as
  Constrained Baseline with `packetization-mode=1`. (LiveKit cannot be limited to that profile in
  its own configuration without refusing H.264 altogether, so the restriction lives in the
  clients.) Every call is end-to-end encrypted frame by frame, so nothing else could be decrypted
  on the other side anyway. `livekit.vp9 = true` is refused at start: VP9 has no frame test vector
  yet and has not been measured through LiveKit. AV1 and H.265 are never offered.
- **Loopback only.** `livekit.bind_address` (default `127.0.0.1`) must be a loopback IP literal
  (`127.0.0.1`, `::1`); a hostname such as `localhost`, `0.0.0.0` or a LAN address is refused at
  start. Clients reach LiveKit only through dillad's `/rtc` proxy, which checks every join. A
  direct LiveKit client on another host reaches signalling through an ssh tunnel to loopback
  (`ssh -L 7880:127.0.0.1:7880 <host>`), with media direct on UDP — never by binding LiveKit to a
  LAN address. The capacity load rig cannot use a production dillad at all: its call routes delete
  every LiveKit room no call opened within 30 s, and `/metrics` needs the scrape token. The rig
  runs against a `dilla-testhost -sfu` on the host instead (`docs/spikes/2026-10-capacity.md`).
- **No TCP fallback.** LiveKit's own TCP fallback is off and `livekit.tcp_port` stays 0: a client
  that cannot reach UDP 7882 relays through TURN/TLS on 443 instead.
- **STUN.** `livekit.stun_servers` defaults to `<instance.domain>:3478` and is never served: it only
  keeps LiveKit from advertising Google's and Twilio's STUN servers to clients, which use the ICE
  servers dillad's calls route hands them.
- **Webhooks.** LiveKit reports joins, leaves and publications to dillad on
  `livekit.webhook_listen` (default `127.0.0.1:7883`), which must be a loopback address; it is
  signed with LiveKit's own API key. A non-default value while `livekit.enabled = false` is
  refused: nothing would listen there.
- **Host limits.** `livekit.limit_num_tracks` and `livekit.limit_bytes_per_sec` (bytes, not bits)
  are LiveKit's node-wide join gates, unset by default. They refuse new joins once reached, so size
  them generously: one 25-person voice call is about 600 forwarded tracks.
- **Publish caps.** `livekit.max_audio_bitrate_kbps` (64) and `livekit.max_share_bitrate_kbps`
  (8000) are handed to clients with every call token. A screen share encodes at the bitrate its
  picker's choice asks for (720p 2.5, 1080p 4.5, 1440p 8, source 12 Mb/s at 30 fps; ×0.6 at 15,
  ×1.6 at 60), never above the share cap, and the picker's "≈ … Mb/s up" shows that capped value.
  The estimate is the top layer's bitrate; a simulcast share also sends a small lower layer on top
  of it. Lower the cap on a host with little upload to spare (each sharer's stream is forwarded to
  every viewer); the range is 100..20000. The cap is advisory: the server cannot enforce a bitrate,
  so a hostile client can send more. `livekit.limit_bytes_per_sec` is the SFU's own hard limit.
- **Participant attributes.** No call token may update its own LiveKit name, metadata or attributes.
  A person's (or the bot's) round-trip time to the SFU reaches the others' tiles as their ping
  through dillad (`POST /v1/calls/{call_id}/rtt`), which writes it as the participant's `dilla.rtt`
  attribute at most every 1.5 s per device. The generated LiveKit config also caps a name at 32
  bytes, metadata at 1 byte and one attribute update at 64 bytes (`limit.*`), as defence in depth.
- **Which addresses LiveKit offers, and `ips_excludes`.** LiveKit opens its media socket
  (`udp_port`) on each address of the host's up interfaces (loopback only when `node_ip` is
  loopback, and never `::1`), skipping those inside `livekit.ips_excludes`, and builds its host
  candidates only from those sockets. `node_ip` is then offered for each of them, beside the local address with
  `advertise_internal_ip = true` (the default) or instead of it with `false`. So `ips_excludes` can
  drop an address but never adds one: if it covers every address the SFU has, LiveKit offers no
  candidate at all and every call fails, and `dillad serve` refuses to start (exit 78) with a message
  saying so. Use it with host networking or systemd to keep addresses such as `docker0`, WireGuard or
  Tailscale out of the candidates, and never on the address `node_ip` is, or the only address left.
- **Logs and metrics.** LiveKit's and pion's logs appear in the media process log (pion's only at
  ERROR) with a fixed set of fields — no SDP, no addresses, ids cut to eight characters — at most
  20 lines in a burst and 5 a second per message, with one "LiveKit log lines suppressed" line
  every 10 seconds counting the rest. In the older `in_process` mode, LiveKit's `livekit_*`
  metrics appear on dillad's `/metrics` beside `dilla_*`, without protocol version, country or
  other client-written values. The sidecar keeps its metrics in its own process; its registry is
  not exposed on the API's `/metrics` endpoint. `dilla_http_requests_total` also counts the calls to
  the report routes, so an instance admin who can read `/metrics` can compare it with their own list
  and tell that reports about their own messages exist, though not what is in them.
- **If LiveKit stops.** In sidecar mode, the API's `livekit` readiness gate turns red until the
  `media` process returns. The API stays up. In the older `in_process` mode, dillad exits with
  status 69 (`EX_UNAVAILABLE`) and its supervisor restarts the whole process.

## 2. Building from source

### Build dillad from source

`dillad` embeds no browser client, so there is nothing to build first. Build the two release binaries from the
repository root:

```sh
CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -ldflags='-s -w' -o dist/dillad-linux-amd64 ./cmd/dillad
CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -trimpath -ldflags='-s -w' -o dist/dillad-linux-arm64 ./cmd/dillad
```

The MLS core `dilla_core_wasi.wasm` stays a separate file beside the binary (see the top of this page).

## 3. systemd

`deploy/dilla.service` is a `Type=notify` unit: dillad sends `READY=1` once it is listening, so
`systemctl start` returns when the instance is up, and `TimeoutStartSec=300s` leaves room for
certificate issuance and a migration. It runs as the `dillad` user with only
`CAP_NET_BIND_SERVICE`, keeps its state in `/var/lib/dillad` (mode 0700) and reads
`/etc/dilla/dilla.toml`.
`deploy/dilla-media.service` runs the SFU as a separate `Type=simple` service. It has `PartOf=dilla.service`, so
stopping or restarting `dilla` stops or restarts the media sidecar with it; run `systemctl daemon-reload` after copying
the unit by hand (`install.sh --upgrade` does). The Bot has no unit of its own: with `[bot] enabled = true`, dillad
runs it as its supervised child, as the `dillabot` user inside `dilla.service`'s sandbox, so restarting `dilla`
restarts the Bot and stopping `dilla` stops it. `dillad media --rooms --config=/etc/dilla/dilla.toml` lists the live
rooms and their participants (`no live rooms` when the SFU is empty), and `dillad media --probe` prints the room count.
`install.sh --upgrade` runs `media --rooms` itself and refuses while a room has participants. To confirm a room is
really in use rather than leaked, look for `POST /v1/calls/{call_id}/rtt` in the API journal (field `route`): a device
in a call posts its round-trip time there whenever it moves, usually several times a minute, though a very steady link
posts less, so few posts are a hint and `media --rooms` stays the authority. Call stats travel over the gateway since v0.1.0-signal1.4,
so `calls/{id}/stats` no longer appears in the journal. Test any grep against a window in which you were in a call
yourself; a pattern that matches nothing looks the same as an empty server.

```sh
sudo install -m 0755 dillad-linux-amd64 /usr/local/bin/dillad
# Beside the binary: dillad looks for the wasi core in the directory its own executable is in.
sudo install -m 0644 dilla_core_wasi.wasm /usr/local/bin/dilla_core_wasi.wasm
sudo install -m 0644 deploy/dilla.service /etc/systemd/system/dilla.service
sudo install -m 0644 deploy/dilla-media.service /etc/systemd/system/dilla-media.service
sudo useradd --system --user-group --no-create-home --home-dir /var/lib/dillad --shell /usr/sbin/nologin dillad

sudo install -d -m 0755 /etc/dilla
sudo /usr/local/bin/dillad init --config=/etc/dilla/dilla.toml --data-dir=/var/lib/dillad \
  --domain=chat.example.org --public-ip=203.0.113.10 --agree-tos
# init wrote /etc/dilla/dilla.toml, which the unit reads (0600, owned by root until the next lines).
sudo chown root:dillad /etc/dilla/dilla.toml
sudo chmod 0640 /etc/dilla/dilla.toml
sudo sed -i "s/mode = 'in_process'/mode = 'sidecar'/" /etc/dilla/dilla.toml
sudo chown -R dillad:dillad /var/lib/dillad

sudo systemctl daemon-reload
sudo systemctl enable --now dilla-media
sudo systemctl enable --now dilla
sudo -u dillad /usr/local/bin/dillad doctor --config=/etc/dilla/dilla.toml
journalctl -o cat -u dilla | jq .
```

`init` writes the config to the path in `--config` (default `/etc/dilla/dilla.toml`) and nowhere else. It refuses an
existing config file unless you pass `--overwrite-config`, which replaces the file and never an instance: it always
refuses a data directory that holds `dilla.db` (or a `dilla.toml` left by an older init). Every file `dillad` creates in
the data directory is readable by its owner only (0600) and the directory is 0700, whatever the caller's umask; `serve`
also tightens the modes of an existing install at its next start.

`init` sets up SQLite, which needs nothing else. To use PostgreSQL, set `driver = 'postgres'`, `dsn` to the database's
connection string and `path = ''` in the `[db]` table. From server-v0.6.2, PostgreSQL 15 or newer is supported; the
tests run on 18.6.

Two directives are absent on purpose, and each has a comment in the unit:

- `MemoryDenyWriteExecute` is not set. wazero's compiler back end writes and then executes
  generated machine code, so the option would make the MLS path fail at runtime, not at start.
  Do not add it from a generic hardening template.
- `WatchdogSec` is not set. dillad reports readiness and nothing more over the notify socket, so a
  watchdog would make systemd abort a healthy service.

Exit status 78 means `dilla.toml` is wrong; the unit does not restart on it
(`RestartPreventExitStatus=78`), so read `journalctl -u dilla`, fix the file and start it again.

### Desktop downloads: `--desktop-downloads-channel` (and the deprecated `--desktop-downloads`)

**`--desktop-downloads` is deprecated and has no effect.** `dillad` always serves the Download Dilla page at
`/download` (every old browser-client URL redirects there) and `/download/<platform>`. The flag is still accepted, so an
`ExecStart` that carries it keeps starting; it logs one warning that names the flag. Remove it from `ExecStart` when
convenient, or leave it: both work.

`/download/<platform>` redirects to the current desktop release. dillad reads the channel's signed feed from GitHub
Pages and its `.sig`, and verifies the Ed25519 signature under the metadata key it pins. It checks the feed's
`channel` field, version form and expiry. The redirect is built from the verified version and goes only to
`github.com/dilla-chat/dilla/releases/download/<tag>/`. A feed that does not verify gets a 503 page that links to
the releases page.

`--desktop-downloads-channel` picks the release line. Its value is always checked:

| Value | Feed | Feed `channel` | Release tag | Platforms |
|---|---|---|---|---|
| `beta` (default) | `https://dilla-chat.github.io/dilla/beta/desktop-beta.json` | `beta` | `desktop-v<X.Y.Z-beta.N>` | `linux-appimage`, `linux-deb`, `linux-rpm`, `linux-aur`, `mac-arm64`, `win-x64` (`…-win-x64.exe`) |
| `gpui-alpha` | `https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json` | `alpha` | `desktop-v<X.Y.Z-alpha.N>` (`desktop-gpui-v<X.Y.Z-alpha.N>` up to alpha.28) | the same, plus `linux-tar` (`…-linux-x64.tar.gz`); `win-x64` is `…-win-x64-setup.exe` |

The `gpui-alpha` feed moved to `desktop/` when releases were split into a server line and a desktop line: each of its
entries names the exact tag its download comes from, so the redirect works for both tag forms. The older URLs stay
as they were and are never rewritten, because installed apps and servers read them: `gpui-alpha/desktop-gpui-alpha.json`
is frozen on `desktop-gpui-v0.2.0-alpha.28`, and `beta/desktop-beta.json` on Electron beta.5. Release notes for each
release are in the release itself on GitHub; [RELEASING.md](../../RELEASING.md) describes how releases are made.

Both feeds are signed with the same key. The `channel` field and the version form keep them apart, so a `gpui-alpha`
server never serves a beta document, and a `beta` server never serves a GPUI one. An unknown value stops `serve`
at startup with a usage error (exit 2, and no fallback to `beta`). Exit 2 is not in `RestartPreventExitStatus`, so
check `journalctl -u dilla` after changing the flag. To switch an instance to the native GPUI client, add the flag
to `ExecStart` with `systemctl edit dilla` and restart. The empty `ExecStart=` clears the unit's own line first.
A second `ExecStart=` in a drop-in replaces the whole command line, so keep the empty `ExecStart=` before it:

```ini
[Service]
ExecStart=
ExecStart=/usr/local/bin/dillad serve --config=%E/dilla/dilla.toml --desktop-downloads-channel=gpui-alpha
```

Switch only after the GPUI feed is live (the first signed GPUI release). Until then every `/download/<platform>`
answers 503.

### Install script

`deploy/install.sh` does everything in this section on a Debian 13 machine, LXC container or VM, as
root, with no Docker: it runs the static `dillad` binary as the two systemd services above. Every
release attaches it beside `dillad-linux-amd64`, `dillad-linux-arm64`,
`dilla_core_wasi.wasm` and `SHA256SUMS`, with the release's own tag stamped into it.
So the `install.sh` of a release installs that release, and there is no "latest". Download it from the release you want, read it
([and check where it was built](#check-where-a-download-was-built)), then run it in one of two modes. The examples use the tag `v0.1.0-web3`; take yours from the
[releases page](https://github.com/dilla-chat/dilla/releases).

Behind a reverse proxy that terminates TLS (Pangolin, Traefik, Caddy, nginx):

```sh
curl -fsSLO https://github.com/dilla-chat/dilla/releases/download/v0.1.0-web3/install.sh
link=$(sh install.sh --behind-proxy --domain chat.example.org \
  --listen 10.0.0.20:8080 --trusted-proxy 10.0.0.5/32 --public-ip 203.0.113.10)
```

With dillad terminating TLS itself on 443/tcp:

```sh
curl -fsSLO https://github.com/dilla-chat/dilla/releases/download/v0.1.0-web3/install.sh
link=$(sh install.sh --public --domain chat.example.org --public-ip 203.0.113.10 --agree-tos)
```

What it does, in order:

1. It checks every argument against what dillad accepts. It refuses to run as anyone but root, and
   refuses if `/etc/dilla/dilla.toml` or a non-empty `/var/lib/dillad` already holds an instance.
2. It downloads `dillad-linux-<amd64|arm64>`, `dilla_core_wasi.wasm`, the Bot's `dillabot-linux-<arch>` and
   `dilla-bot-core-linux-<arch>`, and `SHA256SUMS` from `releases/download/<tag>/`. It uses curl, else wget, and apt installs only
   what is missing of `curl` and `ca-certificates`. Every downloaded file is checked with
   `sha256sum -c` before anything is installed. Any of these stops it: a mismatch, an empty
   `SHA256SUMS`, or one without a line for an asset.
3. It installs `dillad`, the core beside it, the unit, and creates the `dillad` user. It also sets up the Bot, which
   dillad supervises: the `dillabot` user (with `dillad` in its group), `/usr/local/bin/dillabot` and
   `/usr/local/lib/dilla/dilla-bot-core` (root-owned, 0755), and `/var/lib/dillabot` (0700 `dillabot`). After init it
   registers the Bot's runtime credential with `dillad admin bot-runtime create`, stores it as
   `/var/lib/dillabot/runtime.token` (0600 `dillabot`), and sets `[bot] enabled = true`. There is no `dillabot.service`.
4. It runs `dillad init --config=/etc/dilla/dilla.toml` and edits that file for the mode. In both modes it sets
   `livekit.udp_port` (`--udp-port`, 7882) and `livekit.node_ip` (`--node-ip`, when given).
   - `--behind-proxy` sets:
     - `tls.mode = "behind_proxy"` and `tls.agreed = false`;
     - `server.plain_listen` from `--listen`;
     - `server.trusted_proxy_cidrs` from every `--trusted-proxy` (the flag is repeatable);
     - `turn.enabled = false`.

     It also needs `--public-ip` or `--node-ip`: the address clients send UDP 7882 to (with
     Pangolin, the Pangolin server's). `--public-ip` sets `instance.public_ip` and, without
     `--node-ip`, `livekit.node_ip`. `--no-media-ip` installs without either, but then calls cannot
     reach the SFU from outside the host until you set `livekit.node_ip`.
   - `--public`: init's `acme_tls_alpn`, as in the manual steps above.
5. It sets `/etc/dilla/dilla.toml` to 0640 root:dillad and `/var/lib/dillad` to
   0700. Then it checks the file with dillad's own config check (`dillad doctor`'s `config` leg)
   and refuses to start a file dillad would refuse.
6. It runs `systemctl enable --now dilla` and then `dillad doctor`, whose report goes to stderr.
   The `clock`, `certificate` and `turn` legs need DNS or the proxy, so they are shown as pending,
   not as a failed install. The `udp` leg reads WARN "not probed" by default and never proves the
   UDP forward, because dillad cannot see it from inside; check the forward from outside instead.
   Any other red leg fails the install. Then it checks the Bot from outside: one process in `dilla.service`'s
   control group runs `/usr/local/bin/dillabot` as `dillabot`, keeps its pid for 15 seconds, and its
   `/proc/<pid>/status` shows every capability set (`CapInh`, `CapPrm`, `CapEff`, `CapBnd`, `CapAmb`) empty. A Bot
   that fails this (`RED bot: ...`) fails the install.
7. It prints the next steps on stderr (the DNS record and forwards for `--public`; the Pangolin
   resource and the UDP forward for `--behind-proxy`). Then it prints the bootstrap invite link
   alone on stdout.

The link is printed on every exit after init, even a failed one, because it cannot be shown again.
It is valid for 24 hours and one sign-up: open it in Dilla desktop (the link's page has an "Open Dilla desktop" button, or paste the code into the app's first
step) to make the first account, then start a server and invite people from the app
([Start a server](../user/getting-started.md#start-a-server)).
If a step after init fails, the script says how to start over:
`systemctl disable --now dilla; rm -rf /var/lib/dillad /var/lib/dillabot /etc/dilla/dilla.toml`, then run it again.

The instance keys and the TURN and LiveKit secrets stay in the files init writes; the script never
prints them. More flags:

- `--version <tag>` installs another release.
- `--release-url` points at another download location.
- `--binary`, `--core`, `--bot-binary`, `--bot-helper` and `--sums` install from local files, checked against that
  `SHA256SUMS`.
  Without `--sums`, local files are refused unless you pass `--insecure-skip-verify`.
- `--check-args` validates the arguments and changes nothing.

A copy of `install.sh` taken straight from git has no tag stamped in, so it needs `--version` or
`--release-url`.

To upgrade, download the new release's `install.sh` and run it with `--upgrade`. With an older
copy, pass the new tag with `--version`:

```sh
curl -fsSLO https://github.com/dilla-chat/dilla/releases/download/v0.1.1/install.sh
sh install.sh --upgrade
```

Add `--check-args` to the same command first: it checks the arguments and changes nothing, and exits 0 when they are valid, printing `arguments are valid; the release was not checked` on stderr: it does not look up the release, so a mistyped `--version` still passes here and is refused later, at the download, before anything on disk changes.

It checks the new binary and core against `SHA256SUMS`, backs up the database (see
[The backup an upgrade takes](#the-backup-an-upgrade-takes)), replaces the pair, restarts the API while the sidecar SFU
stays up, runs doctor, then restarts the media service. Restarting `dilla` also restarts the Bot it supervises, and
the rollback's stop stops it too. `install.sh --upgrade` does not replace the Bot's binaries: run
`install-bot.sh --upgrade` from the same release afterwards (see [Dilla Bot installation](#dilla-bot-installation)). The previous pair stays as `dillad.prev`
and `dilla_core_wasi.wasm.prev`: one rollback set, which the next upgrade replaces. After a successful upgrade it
removes the staging directories an interrupted earlier run left in `$TMPDIR` (or `/tmp`): only its own
(`dilla-install.<10 letters or digits>`, a directory of the same user, untouched for over an hour), each logged with
its path and size. It never deletes a backup (nothing under `/var/backups`, no `*.tar.gz`), except its own
`pre-upgrade-*` archives beyond the newest three, or any path it did not
create, and has no option to. `install-bot.sh` has an exception of its own: after a healthy run it removes the superseded v1
database-key copies under `/var/backups/dillabot`, and its own rollback material (see **Old key copies** under
[Dilla Bot installation](#dilla-bot-installation)). For a first upgrade from `in_process`, it saves `dilla.toml.prev`,
stops the old combined process, changes `livekit.mode` to `sidecar`, and starts the two services.
That one-time migration briefly interrupts calls. Later API restarts leave the SFU running;
media restarts end their rooms; updated community voice clients try to rejoin during the upgrade
window. The installer writes
`dilla-media.service`; it leaves an existing `dilla.service` untouched and logs `dilla.service was not rewritten`.
`install-bot.sh --upgrade` installs the release's `dilla.service`, so run both installers of a release together:
`install.sh` alone leaves the old unit (see [the `dilla.service` memory change](#the-dillaservice-memory-change-the-release-after-v010-bot24)).

Before it replaces anything, it reads the database's schema version with the installed binary
(`dillad migrate status`) and refuses the upgrade if it cannot. It then checks for live calls, takes the backup below,
and checks for live calls once more, because a backup can take minutes. If the restart fails, it rolls
back:

1. It stops `dilla`, which systemd would otherwise keep restarting.
2. It reads the schema version again with the **previous** binary. That binary loaded this
   `dilla.toml` before the upgrade, and it reports a newer schema without refusing it. The new
   binary may have failed on the config itself, before it migrated anything.
3. If the new binary migrated the database before it failed, it takes the database back to the
   version it read first, with the **new** binary:
   `dillad migrate down --to=<that version> --i-know-what-i-am-doing`. This is the only time it
   writes to the database.
4. It puts the previous pair back and restarts.

A `dillad` refuses to start on a database newer than its own migrations. So if the second read
fails, if `dilla` cannot be stopped before a down migration, or if the down migration fails, it
does not start the previous binary. It leaves the new binary in place, says whether `dilla` is
stopped, and prints the ways out, which are the manual rollback below.

#### Check where a download was built

From `server-v0.6.1` on, every file of a server release carries a signed statement of the GitHub workflow and the commit
that built it. To check a download before you run it, you need the [GitHub CLI](https://cli.github.com), signed in to any
GitHub account:

```sh
gh attestation verify install.sh --repo dilla-chat/dilla
```

It ends with an error when the file was changed after the build or was built anywhere else. To check that the file is
from the release you meant, too, add `--source-ref refs/tags/server-v0.6.1`, with your tag.

`install.sh` and `install-bot.sh` check what they download against the release's `SHA256SUMS`; they do not check the
statements. The binaries are installed unchanged, so you can check them where they are, on the server or in a copy
elsewhere:

```sh
gh attestation verify /usr/local/bin/dillad --repo dilla-chat/dilla
```

The same works for `/usr/local/bin/dillabot`, `/usr/local/lib/dilla/dilla-bot-core` and the `dilla_core_wasi.wasm` beside
`dillad`. A release before `server-v0.6.1`, and a binary you built yourself, has no statement, and the command says so.

#### The backup an upgrade takes

`install.sh --upgrade` runs `dillad backup --include-blobs=false` with the **installed** binary, while dilla keeps
serving, and checks the result with `dillad backup verify`. Only then does it replace a file. It works the same for
SQLite and Postgres. The archive is `/var/backups/dilla/pre-upgrade-<UTC time>.tar.gz`; the installer prints its path.

- **What it holds.** The database, `dilla.toml` and the instance keys, so the directory is readable by root only (0700)
  and so is the file (0600). The installer sets that mode on an existing `/var/backups/dilla` too, so a backup of your own
  that runs as `dillad` needs another directory. Keep a copy as you would a private key. It leaves out the attachments, which an upgrade does
  not touch, and the Bot's state (see [Dilla Bot installation](#dilla-bot-installation)). It is for undoing this
  upgrade and is no replacement for your own backups (§4), which should include attachments and leave the host.
- **How many are kept.** The newest three. Older `pre-upgrade-<UTC time>.tar.gz` files are removed right before the new
  release goes in, and a half-written one (`.partial`) that a killed run left goes at the next upgrade. No other file in
  the directory is removed. An upgrade that is refused or interrupted before it replaces anything removes its own
  archive, so the newest one always belongs to the last upgrade that replaced the binary, also when that one failed.
- **Disk space.** `dillad` first writes a snapshot under the data directory, then the archive. The installer asks for
  the size of the database plus a tenth plus 64 MiB for each of the two: twice that when the data directory and
  `/var/backups` share a file system. It cannot measure a Postgres database, so there it asks for at least 192 MiB free
  and lets each of the two files take at most a third of the free space, or two thirds when the two directories are on
  file systems of their own. While the backup runs, SQLite's write-ahead
  log grows by what is written meanwhile. A 400 MiB database took about a second on a fast SSD;
  larger ones and slower disks have not been measured.
- **When it cannot be made.** With too little space, or if the backup or its check fails, the upgrade stops: nothing is
  replaced, the installed release keeps running, and the message says why. Fix that and run the upgrade again.
- **When it is interrupted.** Ctrl-C, a closed terminal or a `systemctl stop` of whatever runs the installer ends the
  backup and removes its files. A backup that is killed outright (`kill -9`, a power cut), yours or the installer's,
  leaves a copy of the database in `<data_dir>/.backup-<number>`. The installer names such a directory with its size and
  does not remove it. If no `dillad backup` is running, remove it with
  `runuser -u dillad -- rm -rf <data_dir>/.backup-<number>`. After either, dilla does not clean up attachments that
  nothing uses any more until a later backup finishes: the next upgrade makes one, or run `dillad backup` yourself.
- **Without it.** `install.sh --upgrade --no-backup` skips the backup and says so in one line.

The installed `dillad` must know `backup --include-blobs` and `backup verify`. Every release from `v0.1.0-web3`, the
first, does. An older build of your own stops the upgrade; take a copy your own way and pass `--no-backup`.

#### Rolling back by hand

`dillad.prev` alone does not start on a database that the newer binary has migrated: it exits
with "database schema N is newer than this binary's highest migration M: refusing to start". To
go back one release:

1. Stop the service: `systemctl stop dilla`.
2. Find the schema the previous binary reads. `runuser -u dillad -- /usr/local/bin/dillad.prev migrate status --config=/etc/dilla/dilla.toml`
   prints `current N, target M`. `M` is that version.
3. Take the database down to `M` with the **new** binary, which is the only one that knows the
   way down:
   `runuser -u dillad -- /usr/local/bin/dillad migrate down --to=M --i-know-what-i-am-doing --config=/etc/dilla/dilla.toml`.
   Skip this step when `N` is already `M`.
4. Put the previous pair back:
   `cp -p /usr/local/bin/dillad.prev /usr/local/bin/dillad` and
   `cp -p /usr/local/bin/dilla_core_wasi.wasm.prev /usr/local/bin/dilla_core_wasi.wasm`.
5. Start it again: `systemctl start dilla`.

This keeps everything written since the upgrade, except what the down migration removes. Always do step 3 before step 4. An older `dillad doctor` does not catch a database left too new: the web-3.5 doctor
reports `OK database schema version 17` on a web-3.6 database. Only `serve` refuses it.

If step 3 fails, or the new release damaged data that a down migration does not bring back, go back to the database as
it was before the upgrade. **Everything written since the upgrade is lost**, every call ends, every client syncs again,
and the groups heal as after any restore (see [The 24-hour heal window](#the-24-hour-heal-window)). In a root shell,
since only root can read the archive:

```sh
systemctl stop dilla
cp -p /usr/local/bin/dillad.prev /usr/local/bin/dillad
cp -p /usr/local/bin/dilla_core_wasi.wasm.prev /usr/local/bin/dilla_core_wasi.wasm
ls /var/backups/dilla/pre-upgrade-*.tar.gz   # the newest is the last upgrade's, unless that ran with --no-backup
runuser -u dillad -- /usr/local/bin/dillad restore --config=/etc/dilla/dilla.toml --from=- \
  </var/backups/dilla/pre-upgrade-20261225T120000Z.tar.gz
systemctl start dilla
```

- `dillad.prev` is the release the last upgrade replaced, so use the archive that same upgrade made.
- Attachments stay in place: the archive holds none, and the restore keeps the files the server has. One that was
  deleted since the upgrade does not come back.
- The restore needs room for one more copy of the database in the data directory. It moves what it replaces to
  `<data_dir>/.old-<hex>`; delete that directory once the instance runs well. The attachments are safe when you do.
- If the blob directory is a mount of its own inside the data directory, the restore cannot move it: it stops with
  `device or resource busy` and leaves everything as it was. Run `umount /var/lib/dillad/blobs` before the `restore`
  line and `mount /var/lib/dillad/blobs` after it, before the start. That `mount` needs the directory's line in
  `/etc/fstab`; without one, mount it as you did at first. A mount that the host gives an LXC container is not the
  container's to remove: stop the container, take it out of the container's configuration on the host, and put it back
  after the restore.
- On Postgres, a restore refuses a database at a newer schema than the archive's. Unless step 3 worked, create an empty
  database and set `db.dsn` in `/etc/dilla/dilla.toml` to it before the `restore` line.
- If the upgrade also moved `livekit.mode` from `in_process` to `sidecar`, run
  `systemctl disable --now dilla-media` and `cp -p /etc/dilla/dilla.toml.prev /etc/dilla/dilla.toml` after the first line.

If that upgrade ran with `--no-backup`, there may be another copy on SQLite: the one `dillad serve` takes before it migrates,
`<db.path>.pre-migration-<unix time>` beside the database (`db.pre_migration_backup`, on by
default). It exists only when that upgrade ran a migration: a release with no migration takes no copy. After each successful migration `dillad` keeps the newest 3 such copies and deletes the older ones. With `dilla` stopped, remove the database's `-wal`, `-shm` and `-journal` files and
move that copy over the database file. Then do steps 4 and 5. Everything written since the upgrade is lost.

What a down migration removes is listed per release under "Client data version per release" in §5.

#### Behind Pangolin

Behind Pangolin, `--listen` is the address newt reaches in the container, and `--trusted-proxy` is
newt's own address as a `/32`. With newt in the same container, use
`--listen 127.0.0.1:8080 --trusted-proxy 127.0.0.1/32`. Any host in the trusted range can set
`X-Forwarded-For` and choose the address dillad rate-limits it by, so keep the range to the proxy
itself.

`--trusted-proxy` is repeatable: give it once per newt host, each as its own `/32`, rather than one
range that also covers other hosts. A wide range such as `10.0.0.0/8` is unsafe: anyone in it can forge
`X-Forwarded-For` and choose the client address dillad sees and rate-limits it by. With two newt
hosts, at 10.0.0.5 and 10.0.0.6:

```sh
link=$(sh install.sh --behind-proxy --domain chat.example.org --listen 10.0.0.20:8080 \
  --trusted-proxy 10.0.0.5/32 --trusted-proxy 10.0.0.6/32 --public-ip 203.0.113.10)
```

Each one becomes an entry of `server.trusted_proxy_cidrs`. Then, in Pangolin:

- Create an HTTPS resource for the domain that targets `http://<container address>:<listen port>`.
  Turn Pangolin SSO (resource authentication) off for it, because dilla signs its users in itself.
  WebSocket upgrades must pass through: Traefik passes them by default, so add no middleware that
  strips `Upgrade` or `Connection`.
- Add the raw UDP forward for 7882 described in
  [Behind a WireGuard tunnel (Pangolin)](#behind-a-wireguard-tunnel-pangolin-mtu-and-udp-7882):
  a Traefik UDP entry point with a 30-second timeout (an existing one without a `timeout` falls
  back to 3 seconds), `7882:7882/udp` published on `gerbil`, and a raw UDP resource with exactly
  one target: the container's 7882/udp on the node it runs on. The same section says how to check
  the forward (doctor's `udp` leg never proves it) and when not to recreate `traefik` and `gerbil`.

TURN is off in this mode (see [the `behind_proxy` TURN consequence](#the-behind_proxy-turn-consequence)),
so a member on a network that blocks UDP cannot join calls.

### Proxmox

`deploy/proxmox-lxc.sh` creates a new unprivileged Debian 13 container on the Proxmox host (nesting
on, 2 GiB of memory, an 8 GiB disk), pushes `install.sh` into it and runs it there. Run it as root on
the Proxmox host, from a directory that also holds a release's `install.sh`:

```sh
curl -fsSLO https://github.com/dilla-chat/dilla/releases/download/v0.1.0-web3/install.sh
link=$(./proxmox-lxc.sh --domain chat.example.org --public-ip 203.0.113.10 --agree-tos)
link=$(./proxmox-lxc.sh --behind-proxy --domain chat.example.org --listen 10.0.0.20:8080 \
  --trusted-proxy 10.0.0.5/32 --public-ip 203.0.113.10)
```

stdout is the bootstrap invite link and nothing else; every progress line goes to stderr.

- **Checks first.** The arguments are checked with `install.sh --check-args`, and the release's
  `SHA256SUMS` is probed, before any container exists.
- **Release.** It installs the tag stamped into the `install.sh` beside it, or `--version`.
- **Flags.** The container flags (`--ctid`, `--hostname`, `--bridge`, `--storage`,
  `--template-storage`) stay on the host. The mode flags, `--version`, `--release-url`,
  `--udp-port`, `--node-ip` and `--insecure-skip-verify` are passed to `install.sh`.
- **Files.** `--binary`, `--core` and `--sums` are pushed into the container
  first. Anything not given locally is downloaded and checked inside the container.
- **Failures.** If the install fails after the container was created, the helper prints the
  `pct stop`/`pct destroy` commands that remove it.

Without `--behind-proxy`, forward 443/tcp and 7882/udp from the host to the container. A NATed
container does not hold the public IP either, so leave `turn.relay_ip = "auto"` as init wrote it:
the relay binds the container's own address.

On a container that already exists, such as one from the Proxmox community scripts, skip the helper
and run `install.sh` inside it directly.

### Dilla Bot installation

The Bot has no config file of its own, and there is no `/etc/dillabot/bot.toml` or `/var/lib/dillabot/bot.toml`.
Its operator settings are the `[bot]` table of `/etc/dilla/dilla.toml`, which `dillad init` writes and the
installers fill in:

| key | default | what |
|---|---|---|
| `enabled` | `false` until an installer sets it | whether `dillad` runs the Bot at all |
| `executable` | `/usr/local/bin/dillabot` | the Bot binary |
| `helper_executable` | `/usr/local/lib/dilla/dilla-bot-core` | its native helper |
| `wasi_module` | `''` | the core the Bot loads; empty is the `dilla_core_wasi.wasm` beside `dillad` |
| `state_dir` | `/var/lib/dillabot` | its keys and state; `dilla.service` makes only this directory writable to it |
| `user` | `dillabot` | the Bot's own OS user |
| `socket_dir` | `/run/dillad/bot` | where `gateway.sock` lives |
| `dev_same_user` | `false` | development only: run the Bot as `dillad`'s own user, which can then read its keys |

The Bot's rate limits are built in. It paces itself below `dillad`'s meters: sealed replies 180 a second (burst 360)
against the server's 200 and 400, and reads and hints 8 a second (burst 40) against the server's 10 and 60 (the
`limits.rate.read_*` keys of `dilla.toml`). Raise the server's limits there, not in a Bot file. A v1 `bot.toml` held
`reconcile_interval` and `[rate_limits]` (including the limiter cache sizes); the Bot polls nothing now, and these
are not read.

The Bot ships with dillad. `install.sh` sets it up on a fresh install (step 3 above), and dillad runs it as its
supervised child: a `bot-keeper` starts `/usr/local/bin/dillabot` as the `dillabot` user inside `dilla.service`'s
sandbox, with every capability dropped, and the Bot reaches dillad only over `/run/dillad/bot/gateway.sock`. There is
no `dillabot.service`. The files:

| path | owner, mode | what |
|---|---|---|
| `/usr/local/bin/dillabot` | root:root 0755 | the Bot |
| `/usr/local/lib/dilla/dilla-bot-core` | root:root 0755 | its native helper |
| `/usr/local/bin/dilla_core_wasi.wasm` | root:root 0644 | the core, shared with dillad (`bot.wasi_module = ''`) |
| `/var/lib/dillabot` | dillabot 0700 | its state: one directory per installation, with its `database.key` |
| `/var/lib/dillabot/runtime.token` | dillabot 0600 | its runtime credential |

The keeper refuses a Bot binary, helper or core that is not root's, that group or others can write, or that sits in a
directory that is not root's or that group or others can write. `dillad` must be in the `dillabot` group: it hands the
socket's directory to that group, and serve refuses to start the Bot otherwise.

`install-bot.sh` is the Bot's upgrade path. Upgrade dillad first with `install.sh --upgrade`, then run the
`install-bot.sh` of the same release as root:

```sh
sudo sh install-bot.sh --upgrade
```

It checks `dillabot-linux-<arch>` and `dilla-bot-core-linux-<arch>` against `SHA256SUMS`, then logs one line for each
step it takes:

1. On a v1 Bot (`dillabot.service` and `/etc/dillabot`), it backs up the unit, `bot.toml` and the `dilla.service` it
   replaces to `/var/backups/dilla/bot-v1-<UTC timestamp>/` (root-only). The backup holds no database key and no
   runtime credential. It then stops and disables `dillabot.service`.
2. It creates the `dillabot` user and `/var/lib/dillabot` if they are missing, and adds `dillad` to the `dillabot` group.
3. It moves the runtime credential, unchanged, from `/etc/dillabot/runtime.token` to `/var/lib/dillabot/runtime.token`
   (0600 `dillabot`). Without a credential, it registers one with `dillad admin bot-runtime create`.
4. It installs the Bot binaries and this release's `dilla.service`, which carries the keeper's capabilities and the
   Bot's sandbox rules. It removes `dillabot.service` and `/etc/dillabot/bot.toml`, and sets `[bot] enabled = true`
   with `state_dir = '/var/lib/dillabot'` in `dilla.toml`.
5. It requires `dillad doctor`'s `config` and `bot` legs to be OK, restarts `dilla`, and checks the Bot the way the
   fresh install does (the right user, a steady pid for 15 seconds, no capabilities).
6. Then it removes the v1 leftovers: the old credential copy, `/usr/local/libexec/dilla-bot-core`,
   `/usr/local/lib/dilla/dilla_core_wasi.wasm`, and every pre-upgrade copy an older `install-bot.sh` left under
   `/var/backups/dillabot` (those hold the database key).

`/var/lib/dillabot/<installation>` is never touched: the Bot keeps its keys and state where they are. A v1 `bot.toml`
whose `state_dir` is not `/var/lib/dillabot` is refused, because `dilla.service` makes only that directory writable;
so are two different runtime credentials. If doctor, the restart or the Bot check fails, it puts every changed file
back, restarts `dilla` on the previous `dilla.toml`, and starts the v1 Bot again. A second run changes nothing and
logs `nothing to change: the Bot already runs under dillad from this release`, then checks the Bot again.

When it replaced the Bot binaries and the Bot came up healthy, it keeps the replaced ones beside the new ones, as
`install.sh` keeps `dillad.prev`: `/usr/local/bin/dillabot.prev` and `/usr/local/lib/dilla/dilla-bot-core.prev`
(root:root 0755, each logged as `kept the previous … as …`). A v1 host had no helper at `/usr/local/lib/dilla`, so its
first upgrade keeps only `dillabot.prev`. To go back by hand, stop `dilla`, copy both back with `cp -p` (for example
`cp -p /usr/local/bin/dillabot.prev /usr/local/bin/dillabot`), and start `dilla`; go back to the `dillad` of the same
release as well (see [Rolling back by hand](#rolling-back-by-hand)). There is one such set: the next upgrade
replaces it. Like `install.sh`, a successful upgrade then removes only its own staging directories an interrupted
earlier run left (`dilla-install-bot.<10 letters or digits>` in `$TMPDIR` or `/tmp`, over an hour old), logging each
with its path and size. That clean-up never touches `/var/backups` or a `*.tar.gz` (the v1 key copies under
`/var/backups/dillabot` go by their own rule, **Old key copies** below).

`install-bot.sh` also does the following:

- **Live calls.** It refuses while a room has people in it, or when it cannot list the rooms, and changes nothing.
  When the check passes it logs `no live rooms, so restarting dilla ends no call` (or that `dilla-media` is not
  running), as `install.sh --upgrade` does.
  The refusal names the rooms and the counts, not who is in them. `--yes` goes ahead and warns, as
  `install.sh --upgrade --yes` does.
- **Interrupted runs.** The backup carries a `pending` mark until the Bot is healthy. A killed run leaves the
  backup (`bot-v1-*` for a v1 host, `bot-upgrade-*` otherwise) and `dilla.toml.bot-prev` beside `dilla.toml`
  (copied with its owner and mode). The next run says `resuming the interrupted upgrade recorded in …` and
  keeps the original material, so the rollback still puts the first state back. An incomplete rollback lists what
  is missing and keeps what it has.
- **State owned by someone else.** If entries under `/var/lib/dillabot` are not owned by `dillabot` (a restore
  done as root, for example), it stops `dilla` and gives the directories and plain files to `dillabot`, entry
  by entry, without following links. It refuses, and changes nothing, when it finds a symlink, a special file
  or a file with more than one link that `dillabot` does not own, and names it.
- **A root-owned `runtime.token`.** It is refused, not repaired. Give it back with
  `sudo chown dillabot:dillabot /var/lib/dillabot/runtime.token` (or `chown -R` the state directory after a
  root restore), then run the script again. The Bot itself accepts only a 0600 regular file that `dillabot` owns.
- **Old key copies.** The copies an older `install-bot.sh` left under `/var/backups/dillabot` (they hold the
  database key) are removed only after the Bot is healthy, on a no-op run as well, and are named if kept. Besides
  `install.sh`'s own `pre-upgrade-*` archives beyond the newest three, this is the
  one thing the installers delete from `/var/backups` that you might think of as a backup. After a healthy run,
  `install-bot.sh` removes every superseded v1 database-key copy there, not just the oldest ones, and keeps none.
  `install-bot.sh` no longer prunes to a number of copies, and `--keep-backups` is refused. Its own `bot-v1-*` and
  `bot-upgrade-*` folder under `/var/backups/dilla` holds only the old unit and `bot.toml` once the run is healthy. A
  rollback removes that folder after putting everything back, and an incomplete rollback keeps it.
- **Fresh installs.** If the Bot check fails after `install.sh`, the script sets `[bot] enabled = false`,
  restarts `dilla`, and logs it. It still exits 1 and still prints the invite link.

For a checkout copy rather than the tagged release script, also pass `--version TAG` (or `--release-url URL`). To
install locally built assets, pass `--binary FILE --helper FILE --sums SHA256SUMS`. `--base-url`, `--instance-id`
and `--module` are gone: the Bot learns the instance from dillad and loads the core beside dillad. After the
upgrade, use **Server Settings > Bot** to enable the Bot for a community. A Bot that runs apart from its instance
(`--remote`) must be updated together with it: from migration 00073 on, the instance's document has a thirteenth
element, which an older Bot refuses. Tagged release builds report their
embedded tag with `dillabot version`; development builds report `0.0.0-dev`.

**Redact `/hooks/*` in your reverse proxy's access log.** Incoming webhooks (`POST https://<instance>/hooks/<id>/<secret>`)
carry their secret in the URL path. `dillad` itself logs only the route pattern, never the URL, but a reverse proxy
logs full URLs by default, and anyone who reads those logs can post to the channel. Turn access logging off for
`/hooks/`, or strip the path. In nginx:

```nginx
location /hooks/ {
    access_log off;
    proxy_pass http://127.0.0.1:8080;   # your dillad listener
}
```

In Caddy:

```caddyfile
@hooks path /hooks/*
log_skip @hooks
```

(`log_skip` needs a Caddy version that has it; check yours.)

In Traefik and Pangolin, turn the access log off for that router or drop the request path from the log fields, then
check a log line after a test post. A secret that reached a log is compromised: rotate the webhook on **Server
settings → Bot**.

The Bot's files are `/var/lib/dillabot`: its `database.key`, its state, and `runtime.token`. Its settings are `[bot]`
in `dilla.toml`, which `dillad backup` archives with the instance. For a cold operator backup of the Bot's files,
stop `dilla`, which stops the Bot and also `dilla-media` (live calls end):

```sh
sudo install -d -m 0700 /srv/backups/dillabot
archive="/srv/backups/dillabot/dillabot-$(date -u +%Y%m%dT%H%M%SZ).tar.gz"
sudo sh -c 'set -eu
systemctl stop dilla
trap "systemctl start dilla" EXIT
umask 077
tar -C / -czf "$1" var/lib/dillabot
tar -tzf "$1" >/dev/null
systemctl start dilla
trap - EXIT' sh "$archive"
```

Restore only with the matching Dilla server database and runtime record available, while `dilla` is stopped.
Restore as root to `/`, check the files, run `dillad doctor`, then start the service:

```sh
sudo systemctl stop dilla
sudo tar --same-owner -C / -xzf /srv/backups/dillabot/BACKUP.tar.gz
sudo ls -ln /var/lib/dillabot                  # every entry should belong to dillabot
sudo -u dillad /usr/local/bin/dillad doctor --config=/etc/dilla/dilla.toml
sudo systemctl start dilla
```

If a restore left the files root-owned (an archive extracted without `--same-owner`, or as another user), the Bot
refuses a root-owned `runtime.token`: it accepts only a 0600 regular file that `dillabot` owns. Give the files back
with `sudo chown -R dillabot:dillabot /var/lib/dillabot` and `sudo chmod 0700 /var/lib/dillabot` before you start
`dilla`.

This is an operator procedure. For a coordinated server and Bot snapshot with an acceptance run, see
[Dilla Bot backup and restore acceptance](bot-backup-restore-acceptance.md). `dillad backup` does not include the Bot's
state, so a server restore alone is not a complete Bot restore. Keep the archive protected: it holds the runtime
credential and the database key. A restore of a backup taken before Bot v2 on Postgres is refused by the new
`dillad` (the dump names tables migration 00058 dropped); restore it with the binary that took it, then upgrade.

### What the Bot's files hold

The Bot stores no text of what people write in its channels. It stores what they give it to keep, for example polls,
reminders, announcements, welcome texts, the music queue and the moderation log. The moderation log keeps who did what,
when, and the reason, not the words of the message.

Before server-v0.6.1 it did store the text of messages from Bot channels, also after a message was removed. The first
start of the new version clears it and writes the database file anew. For that it needs free space in
`/var/lib/dillabot`, as much as `state.db` is large and 20 to 40 MB more, and memory, about as much as the file is large
afterwards. With less space it leaves the file as it is, starts all the same and tries again at its next start. The
clearing can take a few minutes on a large file, and the Bot answers commands when it is done. After three clearings in
a row that were cut short, by too little memory for example, one start goes without.

Until server-v0.6.1 the moderation log also kept the first words of a removed message. The same clearing takes them out.

Only a start clears. A Bot that is turned off, or whose instance does not answer, keeps the old text in its folder under
`/var/lib/dillabot` until it runs again. If it will never run again, delete its folder. That also deletes its identity,
so do not do it to a Bot that you will use again.

Backups of the Bot's state made before this version hold the text of messages from Bot channels. Delete them when you no
longer need them: the archives you made as above, and copies of `/var/lib/dillabot` in snapshots or backups of the whole
machine. A Bot restored from one clears its own files when it starts, but not the archive.

### `dillad doctor` and the Bot

`dillad doctor` has two Bot legs. `bot` checks that `[bot] user` exists and is neither root nor the user `dillad` runs as, that the Bot
binary, helper and core are root's and not writable by group or others (and sit in directories that are not), and that
`state_dir` exists. A problem is red. `dev_same_user = true` is a warning. With `[bot] enabled = false` the leg says
`disabled`. `bot_health` reads the file `dillad` keeps in its data directory and prints
`commands failing since <time> (community <id>)` (a warning, not a failure) for each community whose Bot is judged
degraded, and `message text that an older Bot stored is not cleared (community <id>)` for a Bot that needs more disk
space (see [What the Bot's files hold](#what-the-bots-files-hold)); otherwise `no Bot's commands are failing`. It
answers whether the files are right and whether the command path is working. It does not look at the running Bot's
capabilities: `install.sh` and `install-bot.sh` check that once, after they restart `dilla`.

`release_posts` counts the release posts the Bot gave up: posts it could never send to a releases channel, after
8 refused attempts or when it could not tell, after a restore, whether a post went out. That release is then missing
from the channel, and the next one still posts. The count is a warning, not a failure; with none it says
`no release post was given up`.

Run it as `sudo -u dillad /usr/local/bin/dillad doctor --config=/etc/dilla/dilla.toml`. For the running Bot, use
`systemctl status dilla` and `journalctl -u dilla`. The Bot logs there, one JSON line per event, and
`bot installation identity and membership reconciled` with `ready=true` marks a ready installation.
`dillabot doctor --config=PATH` is the v1 doctor. It reads a v1 `bot.toml`, which the upgrade has moved to the
backup, so it has nothing to read on a v2 host; use `dillad doctor`.

YouTube extraction and playback need separate host tools; the Bot installer does not install them.
On Debian 13, install the system tools and a Node runtime, then install the hash-pinned Python pair
from a repository checkout:

```sh
sudo apt-get update
sudo apt-get install -y bubblewrap curl ffmpeg python3 python3-venv xz-utils
# Install Node 24.15.0, the version used by the recorded adapter smoke.
case "$(uname -m)" in x86_64) node_arch=x64 ;; aarch64) node_arch=arm64 ;; *) exit 1 ;; esac
node_version=24.15.0
node_archive="node-v${node_version}-linux-${node_arch}.tar.xz"
curl -fsSLO "https://nodejs.org/dist/v${node_version}/${node_archive}"
curl -fsSLO "https://nodejs.org/dist/v${node_version}/SHASUMS256.txt"
grep " ${node_archive}$" SHASUMS256.txt | sha256sum -c -
sudo install -d -o root -g root -m 0755 /usr/local/lib/nodejs
sudo tar -xJf "$node_archive" -C /usr/local/lib/nodejs
sudo ln -sfn "/usr/local/lib/nodejs/node-v${node_version}-linux-${node_arch}/bin/node" /usr/local/bin/node
sudo install -d -o root -g root -m 0755 /usr/local/lib/dillabot
sudo python3 -m venv /usr/local/lib/dillabot/.youtube-venv
sudo /usr/local/lib/dillabot/.youtube-venv/bin/python -m pip install \
  --require-hashes --only-binary=:all: --no-deps \
  -r experiments/bot-providers/youtube-requirements.txt
sudo ln -sfn /usr/local/lib/dillabot/.youtube-venv/bin/yt-dlp /usr/local/bin/yt-dlp
for tool in yt-dlp ffmpeg bwrap node; do sudo -u dillabot "$tool" --version | head -n 1; done
```

That lock pins `yt-dlp` 2026.10.21 and its matching `yt-dlp-ejs` 0.8.0 with wheel hashes.
The last command prints each tool's version as the Bot's user, which shows that it can run them. The `dillabot doctor
--youtube` check needs a v1 `bot.toml`, so it is not available on a v2 host. It checked that exact yt-dlp version,
Node 22 or newer, Python 3.10 or newer, `bwrap`, `ffmpeg`, and FFmpeg's `libopus` encoder. The recorded host smoke used Node
24.15.0, Python 3.14.8, bubblewrap 0.13.1 and FFmpeg 9.0.2. `--youtube` also ran
`yt-dlp --version` through the real isolated metadata runner to test sandbox startup without
contacting YouTube. `youtube_sandbox` reports OK or FAIL with a failure class and stderr
collapsed to one printable line and truncated to 512 bytes. It does not inspect the
installed EJS package or qualify playback;
the pinned pair must be installed together from the requirements file. YouTube remains optional,
so a missing dependency appears as a `WARN` in the normal doctor and does not block service
installation. `--youtube` makes these checks required and returns a failure if a dependency is
missing, outside the checked minimum/version, or unable to start inside the sandbox.

The earlier 2026.8.19 pin resolved a video and captured a bounded PCM sample on 2026-10-22, but a
later integrated Bot run found yt-dlp 2025.09.26 failed and a direct test with 2026.10.21 succeeded.
The lock now uses 2026.10.21 with EJS 0.8.0, which its upstream project metadata also specifies.
The direct test does not establish cross-server or full provider qualification; keep YouTube music
reported as unavailable until its intended-host acceptance is complete.

Per-installation state includes `database.key` and an encrypted SQLite database with possible
WAL/journal sidecars under `/var/lib/dillabot`. Keep the key and database files together; losing the
key makes that local state unreadable, while replacing it beside existing state is refused.

The Bot keeps no text of removed messages. An earlier Bot kept the first 512 bytes in this state. The Bot deletes that
text when it starts, from the database and its sidecars; the first start after the update can take longer for it. When
it cannot (a full disk, for example), it starts anyway and logs `error_class=excerpts_not_blanked`: free the disk and
restart `dilla`. The old text stays in three places: in the state of a Bot that you have stopped or turned off, or
whose instance does not answer, until that Bot runs again; in your backups of `/var/lib/dillabot`, which you delete
yourself; and in the state of a Bot that will never run again. To delete the text of such a Bot, delete its folder
under `/var/lib/dillabot`. That also deletes its identity, so do not do it to a Bot that you will use again.

When a server removes the Bot, or a server with the Bot is deleted, the Bot deletes that server's folder under
`/var/lib/dillabot`, key first, seven days after it first saw dillad say so, if dillad still says so then. A server that
only turned the Bot off keeps its folder. If the Bot was off when it was removed, the seven days start when the Bot is
back. Your backups of `/var/lib/dillabot` still hold the folder, its key and its data together:
delete them too if the data has to be gone.

If you restore dillad from a backup within the week, or replace the credential with `dillad admin bot-runtime rotate`,
the seven days start again. If the restored dillad has the Bot on that server, the folder stays and the Bot goes on. A
backup of dillad from before the removal brings the Bot back only while its folder is there. Later you also need a
backup of `/var/lib/dillabot` that holds the folder.

The Bot deletes only what dillad says was removed. A dillad older than the Bot cannot say it: the folders wait until you
upgrade it. These folders stay until you delete them yourself:

- After `dillad admin bot-runtime create`, which `install-bot.sh` also runs when `runtime.token` is missing: the folders
  of the old runtime. With the old `runtime.token` back, unless you revoked it, the Bot uses them again.
- A server that removed the Bot before the Bot had finished joining it.
- All of them, when the Bot no longer runs: after `[bot] enabled = false`, or after `dillad admin bot-runtime revoke`
  without a new credential.

A line in the journal that starts with `bot state of installations not listed is kept` says how many folders the Bot
keeps because dillad does not say that they were removed. To find them, look at `health.txt` in each folder: the Bot rewrites it every 15
seconds for a server it works for, so an old one is of a folder not in use. A server that turned the Bot off has an old
one too, and needs its folder if it turns the Bot on again. Stop `dilla` before you delete a folder. If the journal says
`the host's answer about removed installations is unavailable`, the Bot deletes nothing until dillad answers; it asks
again every hour.

Bot v2 has no interaction groups, so there is no registration to recover and no `dillabot interaction-recovery`
command. A Bot channel whose group the Bot cannot join on its own shows **The Bot needs adding to this channel
again** on **Server settings → Bot**, and **Add the Bot again** fixes it.

### Reading the Bot's journal

- `bot channel group needs the Bot re-added: no Welcome on this pass` (up to v0.1.0-bot2.4: `… no Welcome to join it
  from`) means the Bot found no Welcome for that channel on one pass. It can precede a successful `bot joined Bot channel group` by a couple of seconds. A channel that keeps
  logging it and never logs `bot joined Bot channel group` needs **Add the Bot again**.
- The first music item in a freshly prepared call logs 9 start stages, not 11: `call_token` and
  `call_fields` are skipped.
- `bot music playback ended` carries a fixed `detail`: `eof` (the track played to its end), `invalid`, `cancelled`,
  `connection` or `helper`. A stream that stops within 3 seconds of the track's known duration counts as `eof`.
  The Bot decides this itself and never logs the duration.
- `bot stored text not cleared` with `code` `E_STORED_TEXT_KEPT` means the Bot could not clear the message text that an
  older version stored, most often because the disk is full. The Bot works and stores no new text. `dillad doctor` says it
  too, on its `bot_health` line. Free disk space, or add memory if the disk has room (see [What the Bot's files
  hold](#what-the-bots-files-hold)), and restart `dilla`: the Bot tries again each time it starts.
- Every id in the Bot's journal is its first eight characters, as in dillad's (see [What the journals
  hold](#what-the-journals-hold)). `bot music operation refused` and `bot automatic music playback failed` name a
  failure by its kind (`error`) and the failed process's `exit_status`; they do not carry yt-dlp's own output.
  `dillabot doctor` prints it for its own probe.
- Diagnostics rule: the journal carries verdicts and opaque ids, never a track's title, link, video id, query or
  duration. Those come from end-to-end encrypted command arguments. Music lines name a queue item by a random `item_id`
  and say `restored=true|false`. When debugging music, read the `detail` and `item_id`, and do not ask for the track.

### What the journals hold

`dillad` and the Bot write their logs to stderr, so `journalctl -u dilla` holds both. They pass through the same
redactor. A line holds what happened, the route pattern (never the URL), codes, counts, durations and error texts. An
id (a user, device, channel, group, call, installation or queue item) is cut to its first eight hex characters, the
same eight that begin the id wherever `dillad admin` prints it whole: enough to follow one through the journal, and to
search with `journalctl -u dilla | grep 0123abcd`. An IP address of a client or a peer is written `[addr]`, and an email
address, the ACME contact in your `dilla.toml` included, `[email]`. The values of tokens, passwords, keys and codes are
written `[redacted]`. A text over 16 KiB is cut and ends `…[N more bytes]`. No line is written to hold message content,
file contents or what a member asked the Bot to play. When `dillad` answers on port 443 itself, a failed certificate
challenge says whether the client asked for a `known host` or an `unknown host`, not which.

The journal does hold some of the instance's own details: its domain, its relay and media addresses, and file paths on
the host. A version of four numbers (`1.2.3.4`) looks like an address and is masked too.

What the redactor does not catch:

- An error text can quote a name, a title or a word that nothing recognises as private.
- A few lines do not pass through it: the last line of a `dillad` that ends with an error, a failed migration's, a
  warning about a stale lock file in the certificate storage, and the stack of a crash inside the call server's HTTP
  handler. The first three name only the instance's own paths, addresses and domain.

A test in the source holds the rules for `dillad`'s and the Bot's own log lines. It reads the code, so it cannot see a
private text that reaches a line through a variable with an ordinary name, or a library that starts to log on its own.
Read an excerpt before you post it in public.

### Sign-in attempts in the database

The database keeps each sign-in attempt with its time, the IP address and the account, or no account when the name is
unknown. `dillad` deletes an attempt after 30 days, within the hour. If you set `auth.lockout.observation_window` to more
than 30 days, it keeps attempts for that long. Deleting an account deletes its attempts at once. A backup you took earlier
still holds what the database held then.

## 4. Backup and restore

Backups hold no end-to-end-encrypted plaintext: they contain ciphertext, server-readable channel content, revealed report envelopes, TLS material and the instance keys.

That sentence is the whole threat model of the archive. It cannot be read as messages from
end-to-end-encrypted conversations, but it does hold everything that lets someone impersonate the
instance (the TLS material and the instance keys) and the content of every channel the server can
read. Store it like a private key.

```sh
# Take a backup, as the user that owns the data directory. It may run beside `dillad serve`.
sudo -u dillad dillad backup --config=/etc/dilla/dilla.toml --include-blobs --out=/srv/backups/dilla-$(date -u +%F).tar.gz

# Verify it without writing anything: the manifest and every member's size and SHA-256.
dillad backup verify --from=/srv/backups/dilla-2026-10-01.tar.gz

# Restore. Stop the service first: a restore refuses while a serve or a backup holds the directory.
sudo systemctl stop dilla
sudo -u dillad dillad restore --config=/etc/dilla/dilla.toml --from=/srv/backups/dilla-2026-10-01.tar.gz --dry-run
sudo -u dillad dillad restore --config=/etc/dilla/dilla.toml --from=/srv/backups/dilla-2026-10-01.tar.gz
sudo systemctl start dilla
```

`dillad backup verify --from=<archive>` is the integrity check to run on every archive before you rely on it,
and again after copying it off the host. It reads the archive without writing anything, checks each member
against the SHA-256 in the manifest, and on a damaged or truncated archive prints the failure and exits 65
(`dillad restore --dry-run` runs the same check). Put it after the backup in whatever schedules your backups, and
alert on a non-zero exit.

`--include-blobs` is the default; `--include-blobs=false` leaves the attachment files out. A backup
with a missing blob file is refused unless `--allow-gaps` names the gaps in its manifest, and
`restore` refuses such an archive, or one from another instance, without `--force`.

Run `restore --dry-run` first, then without it. The dry run verifies the archive end to end and
prints what the restore would do, writing nothing. The real restore keeps the entries it replaces
in `<data_dir>/.old-<hex>` unless you pass `--remove-old`.

Going back to a snapshot of the whole machine (a VM or a container) also puts an older database in place, but nothing
tells the clients. Devices added since the snapshot are not known any more and have to sign in again, and the app cannot
tell them from devices that were removed. After `dillad restore` it can, and it says that the server was restored.

**Remove removed devices again.** After going back to a backup or a machine snapshot, a device that was removed since then
is known again and can sign in: a lost or stolen one too. Everybody who removed a device in that time has to remove it once
more.

### The 24-hour heal window

A restored database is older than what the clients remember, so every group on it is
epoch-unknown. The restore ends every live call, purges unused KeyPackages, and bumps the
instance generation so each client notices and resyncs. A member then heals a group by uploading
its member-signed GroupInfo and handshake tail. The window for that is 24 hours from the next
`dillad serve` start: a group that has heard from no member by then is closed, and the channel
owner's device re-creates it. Start the instance promptly after a restore and expect clients to
show a resync notice while they catch up.

### A group state the server cannot load

From server 0.7.0, `dillad` refuses a stored group state in which one key is written in two forms, rather than keep one
of them. The OpenMLS that `dillad` is built with does not write such a state. If it happens, the log has this error
line, which names no group, key or device:

`a stored group state holds one key in two forms and cannot be loaded; no command frees the group: report it`

That group then answers no request; the others are not touched. No command or step frees it: a heal from a client
imports the same state and is refused, and a restore brings back the whole instance as the backup had it. Report it
with the version `dillad version` prints.

## 5. Operating a required second factor

From web-3.6 every human account needs a second factor: a confirmed authenticator app (TOTP) or a passkey. The
instance enforces it: an account without one is refused by every route and by the gateway except the ones that set a
factor up, until it adds one. This section is what the operator does about that. What people see is in the
[user guide](../user/getting-started.md#second-factor).

### What happens when you upgrade

- The migration (`00017_second_factor`) adds `users.factor_owed` and marks every live human account that holds no
  confirmed TOTP secret and no passkey. Those people are not signed out; every browser of theirs stops at "Add a
  second factor" until they add one. Tell your members before you upgrade, and ask them to open Settings → Sign-in
  afterwards.
- **Reload every open dilla tab after upgrading to web-3.6.** A tab loaded from web-3.5 does not know the new
  refusal. For an account that owes a factor, it shows "Connection lost. Reconnecting…" indefinitely, and a send shows
  a raw `E_FACTOR_REQUIRED`. A reload loads the web-3.6 client, which shows "Add a second factor". Tell your members.
- At every start, before it serves, `dillad serve` reconciles the flag both ways. It marks any live human account
  that holds no usable factor and logs "accounts without a usable second factor now owe one", and it clears the flag
  from any marked account that holds a usable factor and logs "accounts that hold a usable second factor no longer
  owe one". A usable passkey is one registered under the current `auth.webauthn.rp_id`, so changing `rp_id` (below)
  makes every account whose only factor is a passkey owe a new one, and so does restoring an archive made before
  web-3.6. **If you changed `rp_id` by mistake, put the old value back and restart:** the passkeys count again and
  the flag is cleared. Adding a factor clears the flag at once, and so does a browser reading its factors while the
  account holds one.
- There is no switch that turns the requirement off.
- `dillad admin user list` has a `factors` column between `flags` and `status`. It reads `totp`, `passkey×N` (the
  passkeys registered under the current `rp_id`), `codes:N` (unused backup codes) and `owed`, in that order and
  comma-separated, or `-` for an account with none. An authenticator app that was never confirmed does not count.
  `owed` marks the accounts that meet the forced set-up screen at their next use: `totp,codes:10` is an account in
  good order, `owed` or `codes:10,owed` one that must still add a factor. `dillad admin user show` adds the `totp`,
  `passkeys`, `backup_codes` and `factor_owed` lines.

### The configuration it needs

- **`auth.methods`** must include `totp` or `passkey` (the default is `password`, `totp`, `passkey`). With
  neither, the configuration is refused, because no account could ever hold a factor. `dillad doctor` warns if
  `totp` is missing, since passkeys are then the only factor and a passkey that stops working locks a new browser out.
- **`auth.totp.recovery_codes`** is how many backup codes a person gets, from 1 to 16 (default 10). It is
  checked at start.
- **`auth.webauthn.rp_id`** defaults to `instance.domain`. It must be a domain name, never an IP address, and
  **a passkey is bound to it for good**: change it and the passkeys already registered stop counting.
- **`auth.webauthn.rp_origins`** lists the origins a browser may use, and defaults to `https://<instance.domain>` plus
  `http.trusted_origins`. The browser's origin includes its port, and the host of each `http` or `https` entry
  must be `rp_id` or a subdomain of it.
- **`http.mobile_origins` is removed.** `dillad` no longer reads it. A `dilla.toml` that still has the line under
  `[http]` refuses to start (exit 78, unknown key) until you delete it, so delete it before you upgrade; the release
  notes of the first release after the removal say so too.

Behind a proxy (`tls.mode = "behind_proxy"`) the address the browser uses is the proxy's, so set both explicitly when
the public address is not `https://<instance.domain>` on 443. An instance reached at `https://chat.example.org:8443`:

```toml
[auth.webauthn]
rp_id = "chat.example.org"
rp_origins = ["https://chat.example.org:8443"]
```

`rp_id` has no port; the origin has one. If the browser's origin is not in `rp_origins`, passkeys fail and the
client can say "Passkeys do not work at this address of {instance}. Use an authenticator app, and tell the operator."
Authenticator apps keep working.

### The `webauthn` leg of `dillad doctor`

`dillad doctor` reads the passkey settings and contacts nothing. It reads red when `rp_id` is an IP address or an
`rp_origins` entry's host is neither `rp_id` nor a subdomain of it. It reads WARN when `auth.methods` lacks `totp`,
and **with `tls.mode = "behind_proxy"` it reads WARN only when no `rp_origins` entry is the public origin**: an
`https` origin on the instance domain (compared without case) with no port or port 443. Add the origin the browser
shows, and the warning goes. Otherwise it reads OK with the `rp_id` and the number of origins.

The report ends with one summary line, printed after the legs unless you pass `--quiet`:

```text
WARN  summary      9 checks: 7 OK, 1 WARN, 1 FAIL
```

The first word is the worst status of the run (OK, WARN or FAIL) and the counts follow. The exit code does not change,
and a script that compares the legs' text is unaffected, because the line is not part of it.

### A person has lost their factor: `dillad admin user reset-factors`

```sh
sudo -u dillad dillad admin user reset-factors --config=/etc/dilla/dilla.toml --username=mira --yes
```

It takes `--id=ID` or `--username=NAME`, and `--yes` (it refuses without it, because it cannot be undone). It
removes the person's authenticator app, every passkey and every backup code, marks the account as owing a factor and
writes a `user.factors_reset` audit row, all in one transaction. A bot account and a deleted account are refused.

- **More people will ask for this than before server-v0.7.0.** Until then the password was enough to add a new factor on
  a device that was still signed in. Now that takes a factor, so whoever has lost their phone and has no backup code
  needs you.
- **The person sees it.** Each of their devices says that the host removed every second factor, and lists it for 90 days
  under *Settings → Sign-in*, also the factor that is set up afterwards (desktop 0.2.0-alpha.53 and newer).
- **Verify the person first, out of band.** The reset removes the check that stands between a stolen password and a
  new device: whoever signs in next with the password and the recovery key sets up a new factor. Confirm it is
  them in some other way than dilla (a voice call, in person). If the account may be compromised, **disable it
  instead** (`dillad admin user disable`), which deletes its sessions, and sort out the account before you enable it.
- **Revoke a lost or stolen device before the reset.** Any device that is still signed in can set up the new factor,
  and it is not asked for the password. Ask the person which devices they still have, and compare:

  ```sh
  sudo -u dillad dillad admin user show --config=/etc/dilla/dilla.toml --username=mira
  sudo -u dillad dillad admin device revoke --config=/etc/dilla/dilla.toml --id=DEVICE
  ```

  The first lists each device with its id and when it was last seen, but no names. The person sees the first six
  characters of the same ids under *Settings → Devices & sync*. Compare them before the reset: afterwards their own
  devices ask for a factor and do not open that page.

  If it stays unclear which device is the lost one, disable the account first (`dillad admin user disable`): then no
  device gets in, and no device shows the page either. Settle with the person which one it is, by when each was last
  seen. Revoke it, enable the account (`dillad admin user enable`), then reset the factors.

  **If you revoke a device after the reset, run the reset again.** The device may have set up a factor already, and
  that factor stays when the device goes.

  Encrypted history that only the revoked device holds is lost, so do not use `--all` here: it leaves the person
  without any device. A new factor cannot confirm the deletion of the account for 72 hours.
- **Sessions are kept.** The person is not signed out, and each of their devices meets "Add a second factor" before
  it does anything else. Deleting the sessions would not keep a stolen device out: it makes itself a new one. Their
  recovery key still works, so they can also sign in on a new browser with the password and the recovery key and set
  up a factor there.
- **Live connections close within one heartbeat.** `dillad admin` is another process from `dillad serve`, so it
  closes no socket itself; the serving process notices the owed account on its next liveness tick and closes the
  connection. The heartbeat interval is `gateway.heartbeat_interval` (30 s by default).

### A person has forgotten their password: `dillad admin user reset-password`

```sh
sudo -u dillad dillad admin user reset-password --config=/etc/dilla/dilla.toml --username=mira --yes
```

It takes `--id=ID` or `--username=NAME`, and `--yes`. It prints a one-time password such as `k3fd-9xvw-…` and writes a
`user.password_reset` audit row. The person's own password stops working at once, and of several resets only the newest
works. An account that signs in through an outside provider or with a passkey only has no password, and is refused, as are a
bot account and a deleted account.

- **Be sure who is asking before you reset,** as for the factors: in some other way than dilla (a voice call, in person).
  Whoever writes to you from the person's account may be somebody who sits at their computer.
- **Hand the password over the same way,** never in a dilla message. It is shown once and is in no log, but it stays in
  the terminal's scrollback, and in a recording of the session if you make one. It is of no use once the person has
  chosen a new one.
- **It works for 24 hours and signs in once.** dilla asks for the second factor and for the recovery key as always, and
  for a new password before anything else. The person needs desktop 0.2.0-alpha.53 or newer. An older app stops
  with "Signing in did not work (E_NEW_PASSWORD). Try again."; trying again there gets nobody further. A backup code
  is not used up by that, even if the app then says that it did not work. Update the app first. Somebody who is still signed in can enter the one-time
  password as the current one under *Settings → Sign-in → Change password* instead, with their second factor and the same
  version of the app.
- **Do not reset the factors in the same go without a good reason.** With both resets only the recovery key stands
  between whoever asked you and the account. The messages stay closed without it.
- **Sessions are kept.** The person's devices stay signed in, and are told within one heartbeat that you reset the
  password, with the time. If one is lost or stolen, revoke it (`dillad admin device revoke`); if you doubt who asked,
  disable the account (`dillad admin user disable`).
- **Before you go back to a release older than server-v0.7.0,** let the person choose their password: the way back ends a
  one-time password, and the older server has no command to make another.
- **After too many wrong passwords** the account waits a while before it takes another. A reset does not shorten that.

### A person has lost every device: `dillad admin device revoke --all`

```sh
sudo -u dillad dillad admin device revoke --all --username=mira --config=/etc/dilla/dilla.toml
```

It takes exactly one of `--username=NAME` or `--id=ID` (the user's id, 32 hex), the same selectors as the other user
verbs. It first prints the resolved user, its id and its number of active devices. It then asks you to type the
username back, and revokes only if the answer matches. Pass `--yes` to skip the question; without `--yes` and without a
terminal to answer on, it refuses. It revokes every device that is not yet revoked, deletes every session of the
person and writes a `device.revoke_all` audit row, all in one transaction under the user lock. A device revoked before
keeps its first revoke time. A deleted account is refused, and an account with no active device is reported and left
alone. It prints each device it revoked.

- **Encrypted history is lost** unless another device still holds it, and after this none of the person's devices is
  active. The person signs in again to use dilla.
- **The signed device list is not changed.** The server cannot sign it, so the list clients read still names the
  revoked devices as live; only `GET /v1/devices` marks them revoked. The desktop then offers no Remove for those
  rows, so they stay in the person's signed list. When the person still has a device or their recovery key, prefer
  that they revoke lost devices themselves in Settings → Devices, which signs a new list.
- **Live connections close within one heartbeat**, as with `device revoke --id`: the serving process notices that the
  sessions are gone on its next liveness tick.
- **Use `--id` for one device.** `device revoke --id=ID` revokes a single device and leaves the others signed in.

### Deleting an account: `dillad admin user delete`

```sh
sudo -u dillad dillad admin user delete --config=/etc/dilla/dilla.toml --username=mira --yes
```

It takes `--id=ID` or `--username=NAME`, and `--yes` (it refuses without it, because it cannot be undone). It asks for
none of the person's proofs, so be sure that the wish is theirs. If you only want to keep somebody out, disable the
account (`dillad admin user disable`), which you can undo.

- **What goes, at once:** the password, the authenticator, the passkeys, the backup codes and the link to an outside
  sign-in, the profile, the record of sign-ins with their addresses, the read positions, every membership, and the
  person's timeouts and their own settings in channels, also in servers they had left. Every
  device is revoked: from then on the server answers none of its requests. A connection that is open closes within one
  heartbeat, as with `device revoke` (30 seconds by default), and gets new messages until then.
- **The encrypted channels take a little longer.** Within about a minute the running server asks for the person's
  devices to be taken out of their encrypted channels, direct messages and calls. It does 32 of them a minute, so
  somebody who was in more takes a few minutes. The app of another member does the work, so one of them has to be
  online. From the moment the server asks, a channel takes no new messages until that is done, or for a day at most;
  then the server asks again. Messages that are sent before the devices are out could still be read with the keys on
  them, but the server gives them none after their connection is closed.
- **The other people** are not told by this command. A member list that is open shows the person until the app reads it
  again.
- **The picture:** nobody is given the profile picture any more, and its file is deleted about a day later
  (`blobs.gc_grace`).
- **What stays:** the messages and files the person sent, the encrypted backups, which the server cannot read and nobody
  can sign in to fetch (who has both the file and the person's recovery key can open one), bans and warnings with what a
  moderator wrote about the person, reports (also those about a message the person wrote, until they are deleted 90
  days after they are closed), the edits of sounds the person made, the audit log (without the mark of whom an entry about
  a report was about), and who asked for older messages, who answered and when. The
  username stays taken, so that nobody can pass for the person. [The protocol](../../protocol/09-http-api.md) has the
  list, under "What stays after a deletion".
- **An owner's servers are left without an owner.** The command deletes an owner too and names those servers. No command
  hands a server over, so ask the person to do it in the app first, if you can.
- **On an account that is already deleted** it deletes what is left. You do not need to do this: `dillad` goes over the
  deleted accounts itself, at its start and every hour, also over those that an older version deleted.
- **Backups.** A backup from before the deletion still holds the account, and restoring it brings the account back.
  Delete the account again after such a restore.

The person's devices say "This account was deleted"; a desktop app older than 0.2.0-alpha.53 says "This device was signed
out".

### Changing the instance domain

Moving an instance to a new address is a configuration change with consequences for people. Read them before you start.

- **Passkeys.** A passkey is bound to `auth.webauthn.rp_id`, so after the change no existing passkey works. Every
  account then signs in with its password plus an authenticator code or a backup code, and can register a new passkey in
  Settings → Sign-in. An account whose only factor was a passkey needs a backup code, or an operator
  `dillad admin user reset-factors` ([above](#a-person-has-lost-their-factor-dillad-admin-user-reset-factors)). At the
  next start `dillad serve` marks such accounts as owing a factor.
- **Browsers.** The browser store is per origin, so every browser starts fresh at the new address. Signing in there
  needs the password, the second factor and the recovery key. Messages from before the move are not shown in a browser
  that joins after it.
- **Invites.** Links on the old domain stop working; make new ones.
- **A disposable instance** can be wiped and initialised again instead.

**The keys to change in `/etc/dilla/dilla.toml`.** `dillad init` writes the values it derives from the domain out
explicitly (`internal/config/defaults.go`), so changing `[instance] domain` alone changes none of them. Edit each:

- `[instance] domain`.
- `[auth.webauthn]`: `rp_id`, `rp_origins` (`https://<new domain>`, plus any `[http] trusted_origins` entry that names the
  old origin) and `rp_display_name`.
- `[auth.totp] issuer`. This is cosmetic: existing authenticator entries keep the old label, and their codes still work.
- `[auth.oidc] redirect_url`, if OIDC is used.
- `[turn] realm` and `[livekit] stun_servers` (`<new domain>:3478`), which init derives from the domain too.
- DNS for the new name. In the `acme_*` modes the certificate follows the new name.

**The check.** Restart, then run `dillad doctor --config=/etc/dilla/dilla.toml`. The `webauthn` leg reads
`rp_id <new domain>, N origins` with status OK. A WARN or FAIL there names the key to fix.

This cannot be undone for passkeys. Moving back to the old domain does not bring back the passkeys registered on the
new one, and putting the old `rp_id` back brings back only the ones registered under it.

### Client data version per release

(Historical: this section describes the browser client, which `dillad` no longer serves since 2026-11-26. Dilla
desktop keeps its data in its own per-instance stores.)

The web client kept its data in the browser, in a store with a schema number. A client refused a store whose number
was newer than the one it knew (web-3.6 onwards) and showed "This version of dilla is too old for the data saved in
this browser" with both numbers: "That data needs data version {found}; this version of dilla reads up to
{supported}. Update to the newer version of dilla, or ask the host of this server."

| Release | Store schema (browser) | Database schema (dillad) | Note |
|---|---|---|---|
| web-3.4 | 4 | 16 | |
| web-3.5 | 4 | 16 | Three additive tables in the browser store |
| web-3.6 | 4 | 17 | A client now refuses a store newer than it knows; migration `00017_second_factor` |
| web-3.7 | 5 | 18 | One-way: a browser that opened web-3.7 shows the "too old" screen if the server is rolled back to web-3.6; redeploy web-3.7, or clear site data and sign in again with the recovery key. Migration `00018_message_class` |
| web-3.8 (`v0.1.0-web3.8`) | 5 | 20 | No change to the browser store. Migrations `00019_presence` and `00020_afk` came in from the noise betas; web-3.8 adds none. Hello offers wire version 2 only |
| web-3.9 (`v0.1.0-web3.9`) | 5 | 20 | No change to the browser store or the server schema. dillad adds an "AFK" voice channel to every server at its first start. |
| web3.10 and web3.10.1 | 5 | 20 | No change to the browser store or the server schema. |
| web3.11 (`v0.1.0-web3.11`) | 5 | **21** | Migration `00021_afk_away` (the away roster). Rolling back to web3.10.1 needs `migrate down --to=20` with the web3.11 binary first; see the [web3.11 release notes](releases/v0.1.0-web3.11.md). |
| web3.12 (`v0.1.0-web3.12`) | 5 | **23** | Migrations `00022_profile` (`users.status_msg`, `users.bio`) and `00023_device_labels` (`devices.label`). Rolling back to web3.11 needs `migrate down --to=21` with the web3.12 binary first, and loses every status message, bio and device name; see the [web3.12 release notes](releases/v0.1.0-web3.12.md). |
| bot1 (`v0.1.0-bot1`) | **12** | **47** | Dilla Bot and its server/browser support. A rollback to web3.12.4 needs a server down migration to 23 with the new binary first; the older browser cannot read a schema-12 store. See the [bot1 release notes](releases/v0.1.0-bot1.md). |
| Signal wave A (wire 4) | **13** | **52** | Server settings (task 10c): `00048_control_music` turns every DJ role into a role with the **Control music** permission and drops the DJ roles table (its down migration recreates the table empty, so a rollback loses the DJ list; the permission bits stay on the roles), `00049_unlimited_invites` and `00050_bot_installation_settings` (Polls and Reminders on for every existing Bot, default music volume and idle time, restart and version). The instance-signed account kind (task S1, protocol/03 § Account kind attestation): `00051_session_wire4` lets a session record wire 4. `00052_password_changed` (Task 11) adds `password_credentials.changed_at`, set by a password change, so Settings → Sign-in can say "Changed {when}"; existing passwords read as unknown (its down migration drops the column). **Do not roll `dillad` back below a wire-4 build**: a browser that has stored an attestation leaves every person without one pending, so after a rollback it stops showing other people's messages. One-way for the browser too: an older bundle refuses the schema-13 store ("too old" screen); redeploy the wire-4 build, or clear site data and sign in again with the recovery key. |

**The browser side, web-3.4 to web-3.6.** The store schema is the same in all three (4: no change
from web-3.5 to web-3.6), so a browser keeps working across a server rollback between these releases, and a person is
not asked for anything new.

**The browser side, web-3.7 is one-way.** A browser that has opened web-3.7 has moved its store to schema 5. If you
then roll the server back to web-3.6, that browser shows the "too old" screen above, with data version 5 found and 4
supported, and does not open the app. Redeploy web-3.7 and it opens again. If you must stay on web-3.6, each person
clears this site's data in the browser and signs in again with their recovery key: the messages that browser held are
gone from it, and a browser that never opened web-3.7 is not affected. Tell your members before you roll back.

**The server side is not automatic.** `dillad serve` refuses to start on a database schema newer than its own, so
the web-3.5 binary (`dillad.prev`) does not start on a database that web-3.6 has migrated to 17. Migrate down first:
use the procedure in §3, "Rolling back by hand". Stop dilla, run `dillad migrate down --to=16
--i-know-what-i-am-doing` with the web-3.6 binary, put `dillad.prev` back and start it. `install.sh --upgrade` does
the same by itself when the new binary fails to start. Do not rely on the web-3.5 `dillad doctor` to catch a
missed step: it reports `OK database schema version 17` and does not say that the schema is newer than it knows.

Going down from 17 to 16 drops only the `users.factor_owed` column. The second-factor tables (TOTP secrets, passkeys,
backup codes) are older than web-3.6 and are kept with their rows. web-3.5 then runs on the data as it did before,
with these differences:

- It no longer requires a second factor. An account without one signs in and works without one.
- A person who set up an authenticator app is still asked for its code at sign-in.
- It has no backup-code sign-in, so someone who has lost the app cannot sign in with a backup code until you upgrade
  again.

If you upgrade to web-3.6 again, migration 00017 again marks every account that holds no factor.

### Upgrading to web-3.7: migration 00018

Migration `00018_message_class` adds a nullable `class` column to the stored messages and a small table, `slowmode_marks`,
that holds the time of each person's last post in a channel with slow mode. It changes no existing row. From web-3.7 the
host refuses a post from a person without **send messages** and enforces slow mode (a refused post says how long to
wait), in server channels; DMs are not checked. A page that a person loaded before the upgrade keeps working but does
not know slow mode until it reloads (it skips the wait, and the host still checks who may post), so ask people to
reload their tabs.

To go back to web-3.6 run the rollback by hand above with `--to=17`. Going down from 18 to 17 drops the `class` column and
the `slowmode_marks` table and keeps every message. The browser side is one-way, as in the table above.

### Upgrading to web-3.8: wire version 2

web-3.8 adds no migration and no browser-store change. The instance now offers **wire version 2 only**, and the browser
client identifies with it: a client from web-3.7.x or earlier is refused with `E_VERSION` (close 4006), and an upload in the
old two-element form is refused with `400 E_INVALID_REQUEST`. `/v1/instance` lists `wire_versions [2]`.

What people see: a tab left open from before the upgrade shows "needs a newer client" with a **Reload**, which keeps the
draft. Nothing is lost silently, but ask people to reload their tabs, and tell them that any tab loaded from web-3.7 or
earlier cannot work until it does.

When you check that the served client files all load, skip one name: `dilla_core_wasm_bg.js`, which appears inside the
client chunk, is the name of the wasm module's import (`WebAssembly.Module.imports` lists only
`./dilla_core_wasm_bg.js`), not a file. Nothing fetches it, and it is not on the server, so a 404 check for it is a false
alarm.

### Upgrading to web-3.9: the AFK channel

web-3.9 adds no migration and no browser-store change. The first time the new `dillad` starts, it gives every server that
has no built-in AFK channel one: a voice channel called "AFK", listen-only (everyone in it is muted), which a server
manager can rename and move but not delete. The start logs one line, `afk backfill` with the number of servers it made a
channel for, and a second start changes nothing. New servers get the channel when they are made.

A server that chose its own AFK channel in web-3.8 keeps its inactive timeout. That channel stays where it is, with its
name and permissions, and becomes an ordinary voice channel: it no longer moves people and is no longer silent. The
server's AFK channel is the new built-in one, and there is no longer a picker for it (server settings → overview holds
the inactive timeout only). A manager who wants the old channel gone deletes it like any other.

Rolling back to web-3.8 leaves the new "AFK" channel in place, and web-3.8 treats it as the server's chosen AFK channel.

Ask people to reload their tabs after the upgrade, as after any release: a tab from before it does not know the AFK
channel's rules until it reloads.

### The optional GIF picker: a Giphy key per server

GIFs need no configuration in `dilla.toml`. A person who manages a server enters that server's own Giphy API key in
server settings → overview ("GIFs (Giphy)"; get a key at developers.giphy.com), and that server gets a **gif** button in
its channels. A server without a key has none; there are no GIFs in direct messages (a known limit). The key is
**write-only**: the page shows dots afterwards, with **replace** and **remove**, and no route, log line, audit row or
`dillad doctor` line ever contains it. There is no migration: the key is kept in the instance's settings table
(`instance_settings`, key `community_gifs:{server id}`) as plain text, like the TOTP secrets, so a database backup holds
it and should be protected as it is. Deleting a server forgets its key. Setting, replacing or removing a key, and
changing the rating, are audited (`community.gifs.key_set`, `community.gifs.key_remove`, `community.gifs.rating`) without
the key.

What this means for privacy:

- Search and the picked GIF go through `dillad`, so **Giphy sees your server, never the people on it**. `dillad` sees what
  people search for, which GIF they picked and when, and can probably link a pick to the attachment that follows by its
  timing and size; it cannot read the message.
- A picked GIF is downloaded by `dillad` and sent as an ordinary encrypted attachment, so **no reader's browser
  contacts giphy.com**. The server's content-security policy needs no Giphy host.
- `dillad` fetches only from Giphy's own hosts (`api.giphy.com` and `media*.giphy.com`) over HTTPS, builds each URL
  itself from a checked Giphy id, refuses redirects off that list and refuses to connect to a non-public address
  (including private, loopback, link-local, carrier-grade NAT, documentation, 6to4, Teredo and NAT64 ranges). It uses no
  proxy: the host needs outbound HTTPS to `*.giphy.com`. An outage at Giphy shows people "could not reach the gif
  service" and nothing else.
- A GIF is capped at 25 MB (a preview at 5 MB) counted on the bytes received; a fetch times out after 15 seconds. Each
  fetch holds one of **eight** instance-wide slots (at most **three** per person and **four** per server) from before the request to Giphy until
  the reply has been written to the person's browser, and a reply that cannot be written within 30 seconds is dropped, so
  the memory a slow or silent client can pin is bounded by eight GIFs. A request waits up to two seconds for a slot, then
  gets `503` with `Retry-After`.
- Search is limited per person, across all the servers they are in (10 at once, then 1 a second), and so is the media route
  (60 at once, then 20 a second).
- The rating (g, pg, pg-13 by default, r) filters **search**; the media route fetches any Giphy id a member asks for, so
  the rating is not a hard limit on what a member can attach (they can attach any file anyway).

Rolling back to a release without GIFs leaves the `community_gifs:*` settings rows in the table, which nothing reads.

### Upgrading with profile text: migration 00022

**Release note.** New display names, status messages and bios refuse control, bidi, zero-width and other invisible characters
(a joiner is kept where Persian, Sinhala, Devanagari and similar scripts, and emoji, need it); existing display names are kept
as they are, and sign-up, rename and `PATCH /v1/accounts/me` apply the rule only to a new or changed name.

Migration `00022_profile` adds two columns to `users`, `status_msg` (at most 190 characters) and `bio` (at most 500), both
empty for every existing account. The server stores them readable, like the display name: they are not end-to-end
encrypted, and the operator can read them. `PATCH /v1/accounts/me` now writes them (it answered 501 before), and
`GET /v1/accounts/me` and the member list answer them as their last two elements. A client from before this change reads
the extra elements as absent and keeps working; ask people to reload their tabs to see the new Settings → profile.

To go back run the rollback by hand above with `--to=21`. Going down from 22 drops `status_msg` and `bio` and discards every status message and bio; the accounts are kept.

### Device names (schema 23)

Migration `00023_device_labels` adds a nullable `label` column to `devices`, empty for every existing device. A person
names a device in Settings → Devices (`PATCH /v1/devices/{device_id}`). The name is not part of the signed device list: the
server stores it readable and could read or change it, so a client always shows the first characters of the device id
beside it. It follows the same text rule as a display name (at most 64 characters, one line, no control or invisible
character).

To go back run the rollback by hand above with `--to=22`. Going down from 23 drops `devices.label` and discards every device name; the devices are kept.

### Release notes checklist

Check these before a release’s notes are published:

- Which files changed since the previous release, and so which `.prev` rollbacks are real, is generated by the release
  workflow from the two releases’ `SHA256SUMS`; never write it by hand. `npm run check:release-notes` refuses notes that
  state it.

## Storage quotas

Three `dilla.toml` keys bound what the instance stores. All are bytes, and all count the encrypted
bytes, each distinct blob once.

| key | default | bounds |
|---|---|---|
| `blobs.store_max_bytes` | `0` (off) | everything the instance stores: attachments and every backup object |
| `blobs.quota_bytes_per_user` | `10737418240` (10 GiB) | one person's attachments, recovery root, device state and synced settings |
| `backups.archive_quota_bytes_per_user` | `2147483648` (2 GiB), or `blobs.store_max_bytes` when that is set and smaller | one person's history archive (backup kinds 2 and 3), across all their devices |

The history archive does not count toward `blobs.quota_bytes_per_user`, so a large archive never
blocks a person's attachments. `backups.archive_quota_bytes_per_user = 0` turns the archive bound
off. An upgrade needs no change: without a `[backups]` table the archive quota is 2 GiB, or your
`blobs.store_max_bytes` if that is smaller. A value
you write yourself must not be larger than a set `blobs.store_max_bytes`: then `dillad` refuses to
start (exit 78) and names both keys.

A person at the archive quota gets `507 E_STORAGE_FULL`; their devices then delete their own oldest
history chunks to make room, so the archive keeps the newest history. Lowering the quota deletes
nothing on the server: new archive writes are refused until the devices have deleted enough.

## History sharing

When someone gains an end-to-end encrypted channel, the members who hold the **Share history**
permission (owners and administrators by default) are asked to send them its recent history; one of
their devices does it. Someone added to a group DM is asked about by the other participants, and
history flows only when every participant has opted in. The instance only coordinates: it never sees the history. Four
`dilla.toml` keys in a `[history]` table bound the work, and each must be at least 1:

| key | default | bounds |
|---|---|---|
| `history.claim_seconds` | `600` | how long a sharer's device holds a request before another may take it |
| `history.max_claims_per_channel` | `2` | how many requests one channel works on at once |
| `history.shares_per_day` | `20` | how many requests one person takes in one channel in 24 hours |
| `history.share_bytes_per_day` | `268435456` (256 MiB) | how much history one person sends in one channel in 24 hours |

A request nobody answers expires after 30 days. An upgrade needs no change: without a `[history]`
table the defaults apply.

## The releases channel

A community can turn on a **releases channel** (Server settings, Channels). While it is on, the Bot posts the newest
dilla server and desktop release notes there, and nobody else can post in it. It needs the Bot installed and ready on
the instance ([Dilla Bot installation](#dilla-bot-installation)), and a Bot of the same release as `dillad`: an older
Bot cannot post a release note.

`dillad` finds the notes in a signed feed that CI publishes. One `dilla.toml` key in a `[releases]` table sets where:

| key | default | bounds |
|---|---|---|
| `releases.feed_url` | `https://dilla-chat.github.io/dilla/releases/releases.json` | `""` turns the releases channel off for the whole instance; any other value must be a plain `https://` address with a host and a path, with no credentials, query or fragment |

`dillad` checks the feed's signature before it believes a note, and refuses to start on a value that is not `""` or
such an address. **What the poll reveals:** `dillad` fetches the feed once at start, then every 30 minutes, but only
while at least one community has the releases channel on and the Bot is enabled. Each fetch shows this instance's
network address to GitHub Pages, which serves the feed. With no `[releases]` table the default applies and nothing is
fetched until a community turns the channel on. Set `feed_url = ""` to never contact it; the setting then shows as
unavailable ("E_RELEASES_UNAVAILABLE" on the API) and communities cannot turn it on.

## Capacity

Every figure in this section is a measured cell from `docs/spikes/2026-10-capacity.md` (SP-29), on the
hardware and commit that document names; nothing here is an estimate.

The founder-LXC measurement is pending (NV-7): no LAN figure is published yet. Loopback numbers from a
development machine are not capacity figures and are not quoted here.
