# Would `dilla-client` fit under the phones?

2026-12-28, base `2bf895f45`, the change to `dilla-client` is commit `9d9799e1c` (first `55ec3d30c`, brought back from the log). A throwaway measurement. "M0" is the binding of
the first spikes over `dilla-core`; the real app's binding does not exist yet. MB are millions of bytes.

## The verdict, by the rule as it was set

**No.** The rule asks for all three, and the size misses its limit in every build made.

| | Limit | Measured | Side | How sure |
|---|---|---|---|---|
| Lines changed in `dilla-client` | under 1,000 | **233** (219 added, 14 removed); none are needed to compile | under | Sure for Android as far as tried. The iPhone, sleep and the wake will add lines nobody has counted |
| Growth of the app: library, arm64, stripped | under 10 MB | **+12.3 MB**; +10.9 MB with both sides built for size | **over** | Sure: same compiler and settings on both sides |
| `stop` until no file of the store is open | within 3 s | **872 ms at worst** in 20 runs | under | Fairly sure for 50 small groups on an emulator. Not tried: a large store, a big file on its way, a real phone |

The rule does not say whether "grows" means installed or downloaded. Installed is what was compared, as the plan's step 2 says.
**Downloaded, the growth is 3.9 to 5.8 MB, which is under 10.** Whether that changes anything is the owner's to say.

## Size on arm64

| Build | Installed | over M0 | Compressed | over M0 |
|---|---|---|---|---|
| M0 | 6,639,896 | | 3,255,028 | |
| `dilla-client`, the plan's six functions | 18,922,088 | +12.3 MB | 8,609,814 | +5.4 MB |
| the same with what a first real app calls | 20,069,864 | +13.4 MB | 9,051,765 | +5.8 MB |
| M0, built for size (`opt-level=s`) | 5,530,296 | | 2,399,803 | |
| six functions, built for size | 16,420,104 | +10.9 MB | 6,305,561 | +3.9 MB |
| first real app, built for size | 17,442,440 | +11.9 MB | 6,621,354 | +4.2 MB |

- "Compressed" is `gzip -9` of the library alone, the method of a zip. A store may compress better. No APK was put through a store.
- What building for size costs in speed was not measured.
- "First real app" links threads, search, files, reactions, profiles, trust, devices and sign-in, so the linker keeps them. That
  code was never run.

## What the growth is made of

By symbol names, in the normal build, against an M0 build with its self-test (so the sum is 11.9 MB). Names of C code are matched
roughly; take each row as right to about 0.2 MB.

| Part | MB |
|---|---|
| `dilla-client` itself | 4.6 |
| Tables for unwinding, for all the added code | 2.0 |
| C code: mostly aws-lc, the cryptography under TLS | 1.6 |
| Network: rustls, HTTP, WebSocket, tokio | 1.2 |
| Picture decoders | 0.7 |
| Rust's own library | 0.6 |
| More of `dilla-core` and OpenMLS in use | 0.4 |
| Constants, relocations, small crates | 0.9 |

**What a phone would not need:** soundboard, Bot and its administration, role panels, music, server administration and the voice
panel are 0.75 MB of the size build, about 1.0 MB with their tables. The picture decoders are another 0.5 MB, about 0.7 with tables, if the phone's
own are used. **An estimate, not a build:** without all of that, +10.9 becomes about +9.2 MB and +11.9 about +10.2 MB. So with
work a first app lands on the limit, not clearly under it.

No cargo features were made: they were not needed to compile, and could not bring the normal build under 10 MB. A clean cut means
taking those areas out of `Client`, `AppState` and the update loop, which name them: Bot and Bot administration each in 13 other
files, the soundboard in 10, server administration in 7, role panels and music in 2. A rough guess is 500 to 1,500 changed lines, more
than the patch itself.

## Speed and memory

Emulator (Android 15, x86-64, 2 cores, 2 GB) on a computer with a load of about 40, so times are pessimistic and scatter. 50 groups with 60 messages
or fewer, server on the same computer. Five fresh starts, median and worst:

| | `dilla-client` | M0, from its own report, another day |
|---|---|---|
| Store open and client made | 153 ms, 364 ms | 98 ms, 235 ms, with the list of groups |
| Home has its names | 720 ms, 4.8 s | not the same thing: M0 has no list of names in its number |
| Home has every last message | 4.2 s, 5.3 s | |
| One state for Home across the binding | 0.5 ms, 7.3 ms | |
| Resident memory, highest | 179 MB, 181 MB | 177 MB |
| Threads | 82, 133 | not recorded |
| `stop`, idle | 45 ms, 85 ms | |
| `stop` at once after the start | 8 ms, 14 ms | |
| `stop` 0.3 s after the start | 72 ms, 346 ms | |
| `stop` 1.5 s after the start | 84 ms, 872 ms | |

- **The memory row compares nothing.** The two apps differ and ran on different days, and most of it is Android's own. A run side by side was
  planned and dropped to spare the computer.
- `stop` is timed until the system lists no open file of the store. The client's own `stop` does not wait for that; the probe does. Whether work cut
  off by `stop` is always taken up again was not tested.

## Lines

| | Two clients over the core | `dilla-client` under both |
|---|---|---|
| Binding in Rust | 1,539 (M0) | 348 today, for eight calls. A guess for a real app: 3,000 to 5,000, once |
| Written in each language, without screens | 2,866 Swift and 3,102 Kotlin today; projected **15,792 for Swift, up to 18,487**, and about the same for Kotlin | a guess: 1,500 to 3,000 |
| Both phones together, without screens | about 32,000 to 37,000 | about 6,000 to 11,000, and the 500 to 1,500 for a cut |
| Generated Kotlin | 4,530 | 2,628 today; it will grow |

The left projection is M0's and was made by a counting rule. The right column is judgment and was not measured.

## What it would replace in `2026-12-28-phone-first-app.md`

| Task | With `dilla-client` | Each phone still writes |
|---|---|---|
| 1 folders, CI | stays | |
| 2 binding | another, larger one; the small one stays for the iPhone's helper | |
| 3 shared rules | mostly not needed: they are in `dilla-client` | what is only the page's: forms, pieces of text |
| 5 client library | replaced, the wire and the network too | a thin wrapper, `PhoneClient` over the snapshot |
| 6 store and keys | the store is there; key handling needs the phone's side | Keystore and Keychain, whole |
| 7 the slice | sign-in's order and rules | pages, navigation |
| 8 connection | replaced | telling it about network changes |
| 9 nothing comes back | replaced, but the ten-minute wait for a moderator's list differs from what was decided for phones | drawing it |
| 10 sending | replaced | drawing it |
| 11 account, join | the order and the routes | pages, clipboard, key file |
| 12, 13 servers, conversation, direct messages | the data and the rules | pages, order, scrolling |
| 14 sign out | the rules | the page, removing the phone's key |
| 15 sleep and wake | **not solved**, see below | all of it |
| 16 logs and leaks | the check stays, and must look at `dilla-client`'s own log lines too | log for the phone's half |
| 17 to 19 | stay | |

This was read from the plan and the code, and no task was tried.

## What in `dilla-client` assumes a computer

| Assumption | On a phone |
|---|---|
| **A process that never sleeps** | The hard one. Timers run every second (soundboard) and every minute (sync), and there is no pause. `disconnect` keeps the store open. The simple way is `stop` before sleep and a new start after: 8 to 872 ms and 0.2 to 0.4 s here, then seconds until every text is there |
| **A connection at the start** | `Client::start` fails without one, and names of servers and channels are not in the store. The patch keeps the last answers. It compiles and **was never run** |
| **Certificates** | Unpatched, HTTPS panics on Android and the system's list is empty. Patched, 145 certificates are read, an unknown one is refused and a trusted one answered. Easy. The iPhone's way is written and not compiled |
| **The keychain** | Easy: it is behind a trait, and the probe handed in its own |
| **File locks** | The lock is held only while opening. Two programs on one iPhone store need one held as long as the store is open: new work |
| **Places of files** | A path with a link in it is refused, and Android's usual app folder is one: hand in the real path. The key's record names the folder's path, so an iPhone update that moves the folder leaves an old key entry each time (read in the code, not tried) |
| **Threads** | Two of its own, plus those for blocking work: 82 to 133 in the process. It works; a wake with little memory would not like it |
| **Big snapshots** | Not a problem at this size: the probe hands over only what Home and one channel show. A server with thousands of members was not tried |
| **Caches** | Up to 64 MB of decoded pictures, 32 MB of emoji and 64 MB of files, and a large picture may take 256 MB and more while decoded. Must be made smaller: easy |
| **A window's state** | None found in the way |

## The iPhone's lock and the notification helper

- **The app put to sleep with an open store:** a little harder. `dilla-client` has three or four connections to the store, not one,
  and all must be closed in time. On the emulator they were. The store's header must also be readable for iOS, which `dilla-client` does not do today.
- **The helper that reads one message in about 24 MB:** this stays with the small core on either road. `dilla-client` brings a runtime, a network
  and caches it cannot afford; that was not measured, it is judgment. So the small binding must exist anyway, and both must
  agree on the store's lock, header and version.

## For a Mac session

At commit `9d9799e1c`: `cargo check -p dilla-client --target aarch64-apple-ios --locked`

## Not measured

A real phone of either kind; anything on the iPhone, its compile included; the wake and the helper's memory; memory beside M0 in the same app; the
start without a connection; battery and work at rest; a large account; a build without the parts a phone does not need. The desktop's own tests were
not run on the patch, which also changes how the desktop starts without a connection.

## My own opinion, apart from the rule

The rule says no, and the choice is the owner's. For myself I would not let these megabytes decide. The limit was set on installed size; the
download grows by 4 to 6 MB, while the other road writes some 30,000 lines of the same rules twice, in the part where M0's reviews found faults
in one phone that the other did not have. I would ask the owner to look at the question again with these numbers, before the plan after
this one, and would first spend a few days on what is really unknown: sleep and wake, the start without a connection, and the iPhone.

**What would make me wrong:** iOS ending the app because the store does not close in time on a real phone; a return from sleep that feels slow each time; the desktop
and the phones pulling `dilla-client` in different directions, so that each change must be tested three ways; or a cut that turns out much larger than guessed.
