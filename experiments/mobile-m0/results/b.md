# Spike (b): what a native client costs

No phone client exists yet. It will use the Rust core through the binding, as every client does; the network, the sync and
the sign-in around the core are what is written natively, and what this spike counts. The check is `scripts/check-b.mjs`,
and the projection is `scripts/count-lines.mjs` over `v1-areas.json`, frozen on 2026-12-25 before the first line of Swift.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| b1 | – | – | – count | 0 | NOT MEASURED |
| b2 | android-emulator | release | 0 count | 1 | GO |
| b3 | linux | release | 0 count | 1 | GO |
| b4 | – | – | – lines | 0 | NOT MEASURED |
| b5 | – | – | – lines | 0 | NOT MEASURED |

Limits this plan set itself: b1, b2, b3.

b2 measured on: Google sdk_gphone64_x86_64, Android 15 (API 35), x86_64, build `0f1df971b`, type measure. Its Kotlin is that of `3f9f256aa`.

b3 measured on: Linux x64, Linux 7.3.10-1-cachyos, build `3f9f256aa`.

**The criterion was loosened on 2026-12-26** (`97a8eaa02`, narrowed on 2026-12-28 in `6f7901222`), so a GO from before says something else than one from
after. The client may lack one message: the one that was sent and deleted by its author while the client was away. From server
0.6.0 on the desktop has the server drop its copy of such a message too, and whoever comes later learns the place and no id, while the check compares
ids. The peer knows which message that is by what it did itself, and a result counts it as `gone`. Any other message that is missing fails the
run, also one a moderator removed after the client had shown it, and one the server calls deleted that nobody deleted.

The runs, all with 600 s offline unless said otherwise. The record is `$M0_OUT/state/check-b-<name>.measurement.json`.

| | client | when | record | build | result |
|---|---|---|---|---|---|
| **b3, valid** | Swift on Linux | 2026-12-28 12:21 | `JCX43G` | `3f9f256aa` | 6 of 6, 0. 46 sent, 1 gone, agreed within 1.0 s |
| b3, again | Swift on Linux | 2026-12-28 12:24 | `IwpvBP` | `3f9f256aa` | 6 of 6, 0. 46 sent, 1 gone, agreed within 0.7 s |
| b3, killed at random | Swift on Linux | 2026-12-28 12:35 | `8ySaTi` | `eb95873cf` | 6 of 6, 0. Killed 29 ms after it was online, with 6 of 46 in the store; agreed within 3.4 s |
| b3, before the merge | Swift on Linux | 2026-12-26 04:19 | `Prplg8` | `40582ab29`, sources of `acd8265bf` | 6 of 6, 0 |
| b3, merged code, old criterion | Swift on Linux | 2026-12-26 07:16 | `d81tdT`; `dEMHWD`, killed at random | sources of `697e1254d` | 4 of 6, twice: the deleted message missing |
| **b2, valid** | Android emulator | 2026-12-28 13:28 | `vE2Fsy` | `0f1df971b` | 6 of 6, 0. 46 sent, 1 gone, agreed within 0.6 s |
| b2, again | Android emulator | 2026-12-28 13:40 | `dmiTKM` | `0f1df971b` | 6 of 6, 0. 46 sent, 1 gone, agreed within 1.9 s |
| b2, before the merge | Android emulator | 2026-12-26 04:47 | `g2yIYg` | `7279aa7a1` | 6 of 6, 0 |
| no criterion | Kotlin on plain Java | 2026-12-28 12:21 | `6liFls` | `3f9f256aa` | 6 of 6, 0. 46 sent, 1 gone, agreed within 1.0 s |

- The two runs of b2 went one after the other, with builds of others on the computer: load 31 at the start of the first and 13 to 32 during it, 13 at the
  start of the second and 13 to 31 during it. The emulator did not freeze: asked every 15 s it answered within 0.7 s, its clock stayed within 1 s of the computer's,
  and none of the 544 and 545 looks at the server failed.
- **b2 is an emulator on this computer**: x86-64, the screen on and the app in front, no Doze, its network whole. No phone, no arm64. The run before `vE2Fsy`
  gave no result: another builder stopped the emulator two minutes in, and the check ended with `E_ENDED` (`kg0i1O`, no record).
- The record of the run on plain Java names no build; that it was `3f9f256aa` is from the report. The check writes it into every record now.
- The two runs of 2026-12-28 12:21 ran side by side on a busy computer: load 36 at the start, 28 to 39 meanwhile, 20 at the end, on 16
  processors. No look at the server failed (0 of 539 each), so the load spoiled nothing.
- **b3 is three runs**, one of them with a kill in the middle of the catch-up, on a computer, with the client awake and its network whole: no sleep, no lost network, no iPhone, no Mac.
- **A kill at a random moment after 600 s was tried once** (`8ySaTi`). Before the merge, after 20 s offline on 2026-12-26, five runs
  of Swift: `u4y41h` ended with `E_NOT_KILLED`, because podman took longer to delete the container than the check waits (mended in 9f442717e);
  `dbRgNm`, `o7CmOv`, `nz9bju` and `wGb14H` passed. Two of the four hit the middle of the catch-up.
- **No step tests an author's deletion of a message the phone had shown before it went away.** Both phones go on showing that text, by design of
  what the server tells (item 2 of "What the real client must do otherwise"). A GO does not cover it.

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
20. **Which group belongs to a channel.** The channel list names one (`09`), and no page says that a client must not go by it. The group is bound to
    its channel when it is made, and the store keeps that. A server that names channel B with the group of A would otherwise have a text for B
    sealed for everybody in A: the Swift client did that until the review. The rule: a text goes to the group the store has for the
    channel, and a list that says otherwise is not followed. The desktop and Kotlin do so.
21. **What to do when a message is refused, and how often.** `09` has the codes, and no page says which of them are about the message. A 5xx is
    not: the message waits for as long as it takes, and the first try may have been stored. A `425` and a stale epoch pass by themselves after a
    commit; eight tries here, five in Kotlin. `E_LEAF_NOT_CURRENT` is answered with one rejoin, since each is a commit that every member has to
    take. What else is a 4xx is for good.
22. **Only a server's channels have a removal feed.** Direct messages have none, so a client that waits for the feed before it shows a group never
    shows them. No page says it. Kotlin exempts them; the Swift client has no direct messages yet.

## What the real client must do otherwise

What the two small clients leave out or do too simply, found by building them and by the reviews. None of it changes b2 or b3. The names are the Kotlin
client's. Each item needs a place in the plan of the first native client. Where only one client is named, the other does better.

**Privacy: a text that somebody took back must not come back.**

1. **Never lose a deletion.** The server tells it once. Today it is in memory until the store took it. If the app is killed before that, the text its
   author deleted is readable again after the next start, and stays so for good. Give it to the store as it arrives, without waiting for the
   group's turn: for a message the store has, that needs nothing new from the core. Swift does that much. For the rest there is item 2.
2. **Ask the server which messages were deleted** while the phone was away, from a place kept in the store. That needs a new route on the server (planned for
   0.7.0). Move the stored place on only after the store took the deletions.
3. **Keep the mark "the removal feed is unread" in the store**, or decide item 4 as the desktop has it. The core has no place for it yet.
4. **Decide what a start without a network shows.** The desktop shows no channel messages before the first read. This client shows what the store has, and
   a text a moderator removed meanwhile is among it.
5. **Tell an open screen when its group closes.** The client refuses the next read until the feed was read again, but nothing tells a screen that is
   already drawn, and it goes on showing the text.
6. **An entry that cannot be checked hides what it names, and never stops the feed or closes the channel.** That is the rule for both phones, and it
   promises nothing more: **a phone does not look at such an entry again by itself.** The message stays hidden, with its text set aside in the store instead
   of wiped, until a later entry for it can be checked, its author deletes it, or the instance says that it is deleted. `protocol/10` rules a second look out
   today, and no client can ask the core for one. What the Kotlin client does:
   - It waits only while the answer may still come: nobody answered, or a 401, 425, 429 or 5xx, for the list of a moderator the phone knows or of one
     who is in the group. After three more tries, 10 s or so, it goes on. A refusal, a list that is of no use, and a moderator who
     came and went while the phone was away are not waited for.
   - One entry with a fault of its own does not count for the moderator's others: the list is fetched for the first one the core takes.
   - Whose list is missing matters. Another member's is no reason to wait.
   - Tests: `noListClosesAChannelForGood`, `norDoOtherPeoplesLists`, `aMembersListIsNotWaitedForForever`, `anEntryWithAFaultCostsItselfOnly`,
     `aModeratorWhoHasLeftIsBelieved`. They check that the message is not shown, and not whether it was hidden or wiped: the binding does not tell.
   - Swift does the same since `3c50ac210`, 14 s in all. For a member of the group it waits out a refusal too.
7. **For M1: after the wait, judge by no old list.** The protocol waits ten minutes for a signer's list, and then applies the entries
   as unverified, also when an older list would vouch for the signer. Both phones wait 10 to 14 s, counted for the group and not for the signer, and then judge
   by the list they have. So a device that was revoked can be believed while the instance withholds the newer list. Needed:
   - `ingest_unchecked_removal` in the binding. The core has it and the desktop uses it; the binding does not pass it on.
   - `recheck_removals` in the core, new: once a moderator's list was answered, judge their unverified entries again. With it, two sentences in
     `protocol/10`, and a short wait does no harm.
   - Decided on 2026-12-28: a phone's channel never stays closed for ten minutes. After the short wait the entry goes through
     `ingest_unchecked_removal`, and is never judged by an old list. The protocol has to say that of phones.

**Nothing waits forever, and nothing fails unseen.**

8. **A list of what waits to be sent**, with state and reason, to send again or to discard. Today nobody is told of a message that is refused after
   a new start. The core has both calls (`send_retry`, `send_discard`), and the binding does not pass them on.
9. **Do not refuse a message for a list that could not be read.** When the answer to a device list is 429, 503 or none at all, the second try refuses the
   message as if the device were bad. Only a verdict of the core on a list it has may do that.
10. **A lane for each group, and device lists read outside of it.** Today one request that hangs, up to 75 s, or the 5 s after a lost answer hold up
    every channel. Calls make it worse (Kotlin): joining and leaving run under the same lock, with up to 70 s for each request of
    theirs, and leaving may take two, so a server that does not answer a call silences the channels too. Swift has the lanes, and still takes one frame after another.
11. **Try again after a `bringUpToDate` that failed or was cancelled** (Kotlin), and after a feed that was refused with a 4xx.
12. **Do not ask without end about one message the server answers with 500**, and let the next ones past it. Kotlin asks every 5 s, Swift less and less
    often, up to every 30 s to 60 s.
13. **Allow a second repair of a group** on the same connection after a while (Kotlin).
14. **A state of the connection that a screen can follow**, also when it ends for good (`E_REVOKED`).
15. **Tell a store key that could not be unsealed from one that is not there** (Kotlin). The first may pass, the second never does.
16. **Bound the queue of frames in bytes too** (Swift). It holds 256 frames, of any size.
17. **Ask at a connection whether it is still the same instance** (Swift). Kotlin compares the id in `hello` (`E_OTHER_INSTANCE`). No page of the protocol
    asks for it.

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
