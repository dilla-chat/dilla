# Spike (b): what a native client costs

No phone client exists yet. It will use the Rust core through the binding, as every client does; the network, the sync and
the sign-in around the core are what is written natively, and what this spike counts. The check is `scripts/check-b.mjs`,
and the projection is `scripts/count-lines.mjs` over `v1-areas.json`, frozen on 2026-12-25 before the first line of Swift.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| b1 | – | – | – count | 0 | NOT MEASURED |
| b2 | – | – | – count | 0 | NOT MEASURED |
| b3 | – | – | – count | 0 | NOT MEASURED |
| b4 | – | – | – lines | 0 | NOT MEASURED |
| b5 | – | – | – lines | 0 | NOT MEASURED |

Limits this plan set itself: b1, b2, b3.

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
   `dilla-client/src/client.rs` (`list_conflict`, `publish_own_list`). The Swift client does less so far: only a list equal to its own
   is its publication, and anything else is a race.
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

## What Foundation on Linux cannot do

Measured in the image (Swift 6.4.4). This is about the bench: a phone has Apple's Foundation, which is another implementation. The same
tests must pass on a Mac (`HttpTests`; Task 9 is to run them there, and has not yet), and `aRedirectThatNeverEndsHoldsNobody` has no known issue there.

- **The body of a 301, 307 or 308 has no ceiling** (302 and 303 were not tried). Foundation shows nothing until it ends: no delegate
  call, no status, no count of bytes. The client lets its caller go at the deadline (60 s, a backup 300 s), and Foundation may
  go on reading and keeping it after that. 300 and 304 are shown at once.
- **A server that never pauses can outrun a cancellation**, for every status. The client keeps no more than its ceiling, and its caller
  has the error, but the server may send all it has.
- **One such server can hold up other requests** of the same program, which then end at their deadlines.
- **`timeoutIntervalForResource` and the answer `.cancel` to a response do nothing.** The client has a deadline of its own.
- **Two ways to end the program** are avoided: a task made on an invalidated session, and a redirect answered after the request was
  given up.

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
