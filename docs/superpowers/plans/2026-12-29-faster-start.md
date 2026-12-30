# Faster start

**Goal:** names at once and the open page within half a second of the client's start, on the phones and the desktop. No removed text is ever shown to get there.

**Measured** 2026-12-29 on Linux (shared machine, load 3 to 15), `dilla-client` of `measure/phone-fit`, world of `m0-peer seed-host --phone` (one server, 50 groups, 200 people, 3,440 messages), a new process each time.
Medians in ms after the start of `Client::start`; 9 starts each, 3 with limits. "Limits" is a server with its default 10 reads a second, burst 60. The test host has none, so earlier figures do not show that column.

| Until | No delay | 30 ms round trip | 30 ms and limits, right after a start of 25 s |
|---|---|---|---|
| store open | 11 | 10 | 13 |
| session and instance document | 22 | 145 | 155 |
| ready | 65 | 259 | 288 |
| removals of all groups read | 188 | 394 | **4,751** |
| structure read | 273 | 770 | 5,912 |
| its result is taken up | 475 | 1,478 | 5,912 |
| all timelines read | 2,407 | 2,706 | 6,630 |
| **names and first page** (worst) | **5,607** (7,835) | **3,352** (3,618) | **6,631** (7,924) |

With limits it depends on what the start before left of the allowance. `probe-start` on the unchanged client, names and page together: allowance full **2.1 s** (3.1; 7 starts), right after a short start **9.0 s** (14.0; 8 starts). On a phone that is an app opened again soon. Without limits it gives 5.4 and 3.4 s, so the timing code did not bend the table.

## What it waits for

1. **The store, more than the network.** Without limits it is busy for over 90 % of the time until the page. Everything takes turns on one lock.
2. **The trust pass** (`sync/trust.rs`, `refresh_once`) holds it for 3.3 of the first 5.6 s and then goes on: **113 s, the store busy for nearly all of it, at every ready**, so after a lost connection too.
   It judges 959 places in groups one by one, about 115 ms each. Each ingest goes through all groups to find that person's places and judges all of them. There are only 200 people: the same work is done nearly five times.
3. **The timelines.** `on_loaded` reads all 50 (25 ms each) before anything is published, and many again as groups report changes: 79 reads before the page.
4. **The removals,** as suspected, but only with limits and a spent allowance. About 200 reads are needed; in the third column the client sent 548 and 349 were refused. Groups went on catching up until 20 s.

## Rulings (2026-12-29)

- The work goes in the order 3a, 3b, 3c, 2, 1, 4, then step 5 without its wire change. The ready that says what is new goes into the follow-up of server 0.7.0.
- Two rules, each in one place in the code and with a test that a planted fault turns red: *a kept list may name things; it never permits anything*, and *no stored text before that group's feed was read to its end after this ready*.
- Roles and private marks are kept too. The limit of 1 s for names at a cold start stays until the 1.5 s before our code are measured on the Mac.

## Steps

Tried together as a sketch (1, 2, 3a and side-by-side reads): names **18 / 137 / about 160 ms**, page **350 / 392 / 483 ms**, worst page **455 / 446 / 610** (columns as above; 9, 9 and 4 starts; not tried with a full allowance).

**1. Names from the kept structure at every start.** (a) Alone: names 28 / 156 ms, page 3.8 / 2.7 s.
- Brings `kept.rs` and `kept_structure` from this branch; the desktop does not have them. The kept lists are published before the connection, and replaced whole when the fresh ones land.
- The state says `communities_loaded: false` until then, and the app says "Connecting", not online (`AppState::link`). Rule: **a kept list may name things; it never permits anything.** Until confirmed: no call, no server settings, no invite, no moderation. Text can be written; it waits in the outbox until the structure is confirmed and the channel still listed, otherwise it stays unsent, with the reason.
- Roles and private marks are not kept today. Keep them too, or a private channel looks public until confirmed.
- The first fresh list is compared with the kept one only to drop what is gone. Today's comparison also decides "you were removed" and "joined again": it must give the same answers as without a kept list (test both).

**2. Each group waits for its own removals, the open one first.** (b) With step 1: page about 0.35 s, but one start in seven took 5.6 s until step 3a.
- Rule, unchanged: **no stored text of a server's channel is shown before that group's feed was read to its end, successfully, after this ready.** Only the waiting for *other* groups goes. In `RemovalGate`, `pending` and `opened` become "read since ready *n*" for each group. An answer from before the ready, a failure or a 404 releases nothing.
- That read does **not** prove membership (corrected while building step 1): the server answers the feed by the group's leaf, so a device whose account was removed still gets it until a member has committed the removal. So a page also waits until this start has read its channel in the server's own list, after this ready. A kept list that is wrong cannot open a page.
- Direct messages have no feed and stop waiting.
- The open channel's feed goes out first and alone, then its timeline is read and published; then the others, at most four at a time. Every other reader (search, mentions, pins, threads) asks the same gate, group by group.
- Tests: a message removed while away is never in any published state, with its feed slow, refused, failing halfway, and answered before a second ready.

**3. The trust pass gets out of the way.** Worth most, on the desktop too.
- **3a.** It starts after the first page, or 5 s after the ready. The wait belongs in the pass itself, as about ten places ask for it. A send, a call or a join that needs a judgement still gets it at once, for its group. Nothing is shown earlier by this: rows from a device not judged yet stay held.
- **3b.** One ingest for each person, not for each place. Tried: **113 s → 29 s**. The sketch only skips the repeats; the real one has the core answer for each place, so that a refusal still marks the right one, and each place's held rows are still released.
- **3c.** One walk through the groups for the whole pass instead of one for each person. By the figures above most of the 29 s goes; not tried. Trust code: 3b and 3c need a security review.

**4. Timelines when they are looked at.** `on_loaded` publishes first, then reads the open channel, then the rest one by one, giving way to anything a person asks for. With 3a it brings names to 371 ms without delay, but not the page (5.2 s): that needs step 2. On the phone only the last line of each group is needed at first.

**5. Fewer requests.** (c)
- *Servers side by side, at most six:* four requests and more for each server, one after another today. By count, ten servers at 30 ms take 1.2 s and more, side by side about 0.3 s. The world has one server, so this is not measured. After step 1 it only shortens the time until confirmed. With limits it must not take the open page's turn.
- *One request for the structure* would need a new route: servers with channels, roles, overrides and the first page of members, under the same checks as the four routes. Not needed for the limits; later, if at all.
- *Better: the ready says what is new.* Its line for each group has only the device's own position. With the group's `next_seq`, "needs healing" and the number of its last removal, a group with nothing new needs **no** request, instead of four: about 200 become a handful. An equal removal number then counts as a read feed. Needs a wire version; without it the client asks as today. **With limits only this makes "up to date" fast**: steps 1 to 4 leave it at 20 s.
- Until then: a refused read makes *all* reads wait, not each for itself (349 wasted requests), and the open group goes first.

## When the kept structure is wrong (d)

| Meanwhile | Until confirmed | Then |
|---|---|---|
| Removed from the server | Its name and channels, no message: the server's own list does not name them. An open channel shows none either. | It goes, with today's notice. The kept copy goes in the same step. |
| A channel is private now, without this person | Its name; its messages only if the device is still in the group, as today | It goes from the list, and what is stored of it from every view. |
| A channel is private now, with this person | Its name, without the lock | The lock appears. |
| Renamed, moved, new | The old name or place; a new one is missing | Replaced at once; the open channel stays open. |
| No connection | All names, marked as not confirmed, no server messages | As today. |

One thing is accepted knowingly: a *name* this device already knew stays visible for the moment until confirmed. A message text never is.

## Against the limits (simulator on a quiet Mac, `d354f2076`; a phone is slower)

About 1.5 s of a cold start pass before our code. The Mac's figures come from the test host without limits. "Expected" adds the sketch's Linux times to that; it is no measurement.

| Limit | Now, median (worst) | Expected | |
|---|---|---|---|
| Cold: names 1 s | 3.8 s | 1.6 s: step 1 saves 2.2 | **Out of reach** by any step here: 1.5 s are gone before us. |
| Cold: page 2 s, worst 4 s | 3.8 (5.2) | 1.9 to 2.1: steps 1 and 2 save 1.7; 3a takes the bad worst case away | Median **on the edge**, may miss. Worst holds. |
| Back soon: page 2 s | 2.1 (3.4) | about 0.5, steps 2 and 3a | Holds. |
| Opened again: page 2 s | 3.8 (3.9) | about 0.5, steps 1 to 3a | Holds. |
| Up to date 5 s | back 3.5 (3.9), opened again 5.3 (5.5) | less, steps 3 and 4; by how much was not measured | Likely without limits. With limits **no**, until step 5's ready. |

What the 1.5 s consist of is the next thing to measure on the Mac, before anyone changes a limit or gives one up.

## Open: the stop of 5.5 s

Seen once on the Mac with builds beside it, never in 104 quiet leavings. Here 18 stops at the start and while sending took 29 to 117 ms. A core call cannot be ended, and calls already waiting for the store still run after the stop, up to 23 of them; the longest single call was 0.35 s.
So a long call is possible and not shown; 512 handshakes in one `group_apply` were not tried. Cheap and right anyway: a call that gets the store after the stop returns at once. Six stops with that: 10 to 84 ms.

## Done when

`probe-start` (`clients/desktop/dilla-client/examples`), 20 starts at 30 ms, without limits, with a full allowance and with a spent one: names under 0.3 s, page under 0.6 s, worst under 1 s. A switch in the test host turns the limits on. Then the iPhone table again. Steps 1, 2 and 3 each get a security review.
