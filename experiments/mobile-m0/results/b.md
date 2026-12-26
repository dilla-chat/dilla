# Spike (b): what a native client costs

No phone client exists yet. It will use the Rust core through the binding, as every client does; the network, the sync and
the sign-in around the core are what is written natively, and what this spike counts. The check is `scripts/check-b.mjs`,
and the projection is `scripts/count-lines.mjs` over `v1-areas.json`, frozen on 2026-12-25 before the first line of Swift.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| b1 | – | – | – count | 0 | NOT MEASURED |
| b2 | – | – | – count | 0 | NOT MEASURED |
| b3 | linux | release | 0 count | 1 | GO |
| b4 | – | – | – lines | 0 | NOT MEASURED |
| b5 | – | – | – lines | 0 | NOT MEASURED |

Limits this plan set itself: b1, b2, b3.

b3 measured on: Linux x64, Linux 7.3.10-1-cachyos, build `40582ab29`. Two runs before it gave no number: the check asked the server to remove
a message its sweep had already deleted, and was put right (4773ad3c1).

The projection leaves out screens, calls, notification code and tests, and what is not in v1.

b4 and b5 are reported as a range, with each share of `v1-areas.json` alone a tenth higher or lower, beside the value with the
shares as set. The verdict uses the high end, which is the worst single share: the shares are independent estimates. All of
them moved at once is reported under "Not the verdict".

A client that fails a step after the full 600 s offline, steps 4 to 6, is NO-GO. One that fails before they are over, or in a
shorter run, stays NOT MEASURED. A run whose harness fails gives no number.

Changed since the freeze, 2026-12-25: "watching a screen share or a camera" is not counted. It is call media, which spikes c,
d, e and f measure.

The frozen list has the SHA-256 `0d92a7e42ba2d68ed2eba49900006dc2e04ea0d347cd8c2b63e4231724b596e2`, and `count-lines.mjs` prints
the one it used. Who rewrites the frozen copy and its hash together passes the script: then the two differ.

## The pages do not say

What the Swift client needed and no page of `protocol/` told it, in the order it came up, with where the answer was found. This is
the first draft of a page for whoever writes the next client.

1. **Which wire version to offer.** `02` (op 0, `hello`) and `09` § Instance say the server offers `[8]`, `09` § Sessions
   that it speaks wire 6 only; `07` says wire 10 is the only one, and the server offers `[10]`. The pages contradict each other. Found in
   `07`, `vectors/frames.json` and by asking the test host.
2. **How deep CBOR may nest.** `00` gives the subset and no bound, which a decoder needs against a hostile answer. It is 8.
   Found in `core/dilla-core/src/cbor/mod.rs`.
3. **Signing in, as one sequence.** Its steps stand in `02`, `03`, `06` and `09`, and no page puts them in order: password, code,
   challenge, registration with the assertion, the two sealed objects and the device list, the recovery key, the list's
   publication, a second session, the server's key, the sealed state. Found in `dilla-client/src/signin.rs`.
4. **How long an assertion lives.** `09` says "short-lived". It is five minutes, and a client has to know it to tell a person why
   the last step failed. Found in `signin.rs`.
5. **What a pending session is answered for its own device list.** `09` gives the forms by the session's wire version, and a
   pending session has negotiated none. It may have four elements or more, and the core's enrolment takes exactly the first four.
   Found in `signin.rs` (`chain_row`).
6. **A lost answer to the publication of one's own device list.** Sent again it is `409`, as a race with another device is. `02`
   does not say how to tell them apart. The desktop goes by the version: a served list as new as its own or newer is taken over, after
   the core has verified it, and says whether this device is still listed; an older one, or none, is a race. Found in
   `dilla-client/src/client.rs` (`list_conflict`, `publish_own_list`). The Swift client does the same.
7. **When a new device pins the server's signing key.** `03` says every client pins it, not at which step: after the first
   enrolled session, and checked again at every later one. Found in `signin.rs`.
8. **How a username is folded.** The server folds full-width characters and capitals, and takes ASCII only. A client that compares
   a typed name with the stored one has to do the same, and no page says so. Found in `internal/auth/handle.go`.
9. **What a client does with a redirect.** The pages name redirects for the browser's sign-in (`09`, `/v1/auth/oidc/…`), for the
   retired web pages and for downloads. No other route is said to answer with one, and nothing says that a client must not follow
   one, which would carry a password or a token elsewhere. The Swift client takes every 3xx for an error.
10. **An instance under a path.** No page says where the routes and the gateway belong for an instance at `https://host/team`. They
    belong under its path, all of them: `https://host/team/v1/…` and `wss://host/team/gateway`. Whoever is at the root is somebody
    else, and the gateway is told the session token. The desktop asks its routes there and opens the gateway at the root
    (`gateway/mod.rs`, `gateway_url`), which is a fault of the desktop's and is to be corrected.
11. **How far two pages may be applied.** Messages and handshakes share one count and come over two routes. No page says up to which
    seq a client may apply what it has when one page is full and the other is not. Found in `sync/mod.rs` (`through_of`).
12. **A live message as a row.** `mls.message` has six or seven elements and the route's row eight or nine: the live one names no
    commitment, and has no mark for a deleted message. The core takes the route's form, and no page says how to make it. Found in `sync/mod.rs`.
13. **How long a lost send may still be under way.** `09` § Socket requests says that catching up proves whether the message exists, and
    that the server's record of a repeated key lasts five minutes and one process. It does not say how long the server may still be at work on the
    first one when the phone is back, so one look proves nothing yet. The desktop looks, waits 5 s and looks again. Found in `sync/mod.rs`.
14. **A join that was cut short.** After a lost answer to `resync` the core refuses a second join until the first one is discarded. Found
    by trying, and in the desktop's code.
15. **When to read the device lists of the others.** `03` says how to check one, not when a client has to: at each new epoch, before a commit
    that adds a device, and before a removal by somebody who may have left. The core's wait for them (`pending_leaves`,
    `revalidate_pending`) is on no page. Found in the desktop's code.
16. **That new messages stay hidden until the removal feed was read.** `09` has the feed's route, and not that a screen must wait for it. Found in the
    desktop's code.
17. **An error frame between `identify` and `ready`.** `02` gives the close code 4003 for a token that is not taken. The server also sends
    op 9 with `E_UNAUTHENTICATED` before it, and either may arrive alone. Found by a test that failed once in five runs.
18. **That a deletion through the server is told once.** `02` has `message.deleted` (op 21) "with replay", which is for a resumed connection
    only. A device that connects anew and has the message already asks for what comes after it, and the feed of removals has moderators'
    removals only, so nothing ever says it. No page warns of that. A client has to keep each notice until its store took it. What
    was deleted while the phone was away it cannot learn. Found in the review of the Kotlin client.
19. **A notice that comes before its message.** The core does not remember a deletion of a message it lacks (`message_deleted`), so a client
    keeps the notice and catches up first. On no page. Found in `client/sync.rs`.

## What Foundation on Linux cannot do

Measured in the image (Swift 6.4.4). This is about the bench: a phone has Apple's Foundation, which is another implementation. The tests of
part one passed on a Mac (macOS 27.2.1, 44 of 44), with no known issue in `aRedirectThatNeverEndsHoldsNobody`. The socket's and the sync's have not
run there yet.

- **The body of a 301, 307 or 308 has no ceiling** (302 and 303 were not tried). Foundation shows nothing until it ends: no delegate
  call, no status, no count of bytes. The client lets its caller go at the deadline (30 s, a backup 120 s, as on the desktop), and Foundation may
  go on reading and keeping it after that. 300 and 304 are shown at once.
- **A server that never pauses can outrun a cancellation**, for every status. The client keeps no more than its ceiling, and its caller
  has the error, but the server may send all it has.
- **One such server can hold up other requests** of the same program, which then end at their deadlines.
- **`timeoutIntervalForResource` and the answer `.cancel` to a response do nothing.** The client has a deadline of its own.
- **Two ways to end the program** are avoided: a task made on an invalidated session, and a redirect answered after the request was
  given up.
- **A WebSocket message arrives in pieces**, the first of 4,086 bytes, the others of up to 4,096, and each fragment by itself, with no sign
  where a message ends. A frame is one CBOR item, so the client finds the end in the bytes (`CborEnd`). This is for Linux only.
- **The code of a closing does not arrive** (4004 was seen as 1003), and a closing while nobody waits does not end a later `receive`.
- **`receive` can hold the thread that calls it** for as long as a server never stops sending. It is called on a thread of its own.
- **Unasked pongs cost memory:** 8 million in 3 s took about 850 MiB. Pings cost none (50 to 150 million in 3 s, under 4 MiB). Foundation shows
  neither, so the client cannot count them: such a server is let go at the deadline for `ready` (15 s), and later when its answer to a
  heartbeat is missing.
- **Very small fragments** are taken at a few hundred to a few thousand a second. Each counts as 64 bytes towards the 16 MiB, but the
  heartbeat ends such a connection first.

And one limit of Apple's: an answer without a Content-Type, or with `text/plain`, shows nothing before its 512th byte. A server that sends
less and stalls is let go at the 30 s deadline and not at once (measured on macOS 27.2.1; at most 511 bytes held back). Floods of pings and pongs were
not measured there.

## Not the verdict

The check cannot see messages fetched over HTTP without a gateway connection, an account set invisible, or a connection
shorter than the time between two looks at the server, about 1.1 s. Such a client must also hide what it fetched to pass.

How much the shares decide, tried on invented line counts for the six covered areas (600, 1,400, 700, 1,700, 350 and 300, in
the order of the list, 5,050 together): 27,961 lines with the shares as set, 26,734 to 33,114 as the range. The compounded worst
case, every share moved at once, is 21,955 to 40,675. One share moved alone:

| share | as set | a tenth lower | a tenth higher |
|---|---|---|---|
| the running client | 0.2 | +18.4 % | −4.2 % |
| trust | 0.3 | +8.0 % | −1.9 % |
| catching up, joining, repair and sending | 0.5 | +7.4 % | −4.4 % |
| the gateway and HTTP | 0.5 | +3.9 % | −1.7 % |
| servers, channels and the timeline | 0.3 | +1.8 % | −0.9 % |
| sign in | 0.7 | +0.5 % | −0.4 % |

The running client's share moves the projection most. The spike covers 18 % of the desktop's counted lines by these shares,
so most of the number is the median ratio of the covered areas, applied to areas nobody has built.
