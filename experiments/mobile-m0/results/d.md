# Spike (d): a notification with its text, on an iPhone

No iPhone has run this yet. On Linux the wake finds the mention in a channel of 200 people, and two programs share one store
without a loss as long as each holds the lock for as long as it has the store open.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| d1 | – | – | – count | 0 | NOT MEASURED |
| d2 | – | – | – s | 0 | NOT MEASURED |
| d3 | – | – | – MB | 0 | NOT MEASURED |
| d4 | – | – | – count | 0 | NOT MEASURED |
| d5 | – | – | – count | 0 | NOT MEASURED |

Limits this plan set itself: d1, d2.

A wake that finds the store in use waits 200 ms, then shows a general text and leaves the message to the app. So "the text always
shows" is judged with the app in the background. Refused wakes are counted, with the share that had the real text and how much
longer each would have had to wait.

## The rules for the phone

1. **Lock before open, free after close.** A lock round each read or write is not enough: whoever keeps an old copy of a group in
   memory breaks it.
2. **The app closes the store before it is suspended.** By the rules of `flock` a suspended holder keeps the lock, and iOS ends an app that
   is suspended with a lock in a shared folder (`0xdead10cc`, from Apple's papers, not tried).
3. **A wake reads the lists it needs, and announces nothing without the sender's.** It needs those that are unknown or changed, the sender's, and those of whoever wrote
   what it stores on the way. A sender's list that was refused, did not come or is of no use means the general text. It then checks that the message is
   the sender's. Until `4bb8c13cb` it did not notice when the list was not read. See "What the wake costs".

## Not the verdict

### The wake, on Linux

`m0-wake` ran as a program of its own for each push, 100 rounds on 2026-12-28 at `78ef34414`, against `m0-peer rounds --membership 20`. In three of four
rounds 10 or 20 people of the channel of 200 were let in or put out, in 2 to 9 commits, then came 0 to 5 plain messages and the mention. Every fourth round was
a direct message. Before each wake the session's token was replaced by random characters, so the server refused it and the wake signed in again:
`sessionMs` was over 0 in all 75.

**75 of 75 mentions were found, the slowest in 7.2 s. 25 of 25 direct messages had their text without the store being opened.**

| | least | middle | 95 % | most |
|---|---|---|---|---|
| In all, ms | 1,078 | 2,025 | 4,839 | 7,220 |
| – the session, refused and renewed | 21 | 66 | 208 | 1,430 |
| – opening the store | 9 | 22 | 50 | 131 |
| – the feed of removals | 1 | 2 | 20 | 56 |
| – connecting, messages, changes, lists | 987 | 1,884 | 4,722 | 7,009 |
| Requests | 10 | 10 | 10 | 10 |
| Own memory at the end, MB | 14.2 | 18.8 | 25.6 | 26.4 |
| The same, with an allocator that gives back at once (9 wakes), MB | 12.0 | 12.0 | – | 12.4 |
| Resident at most, with the pages of the program file, MB | 57.6 | 62.4 | 68.6 | 69.2 |

A direct message took under 1 ms and 3.3 MB of own memory. The computer was busy with other builds, load 20 to 40 on 16 processors. The time from the start of
the program to the first line of the wake is not in these numbers.

**Is it under 16 MB?** As it comes, no: 71 of 75 wakes ended above that. What they use is about 12 MB; the rest is freed memory that Linux's
allocator (glibc) keeps. iOS has another allocator, so only the iPhone can tell. **12 of 16 MB is a narrow margin.** It was also read at the end, so a
higher peak on the way is not seen.

#### With the app open

24 rounds in which the app connected first and closed after 0 to 1.5 s: 18 mentions and 6 direct messages.

- The app held the store in 15 of 18: a general text after 195 to 204 ms. The 3 others found the mention. **All 6 direct messages had their text.**
- A refused wake would have had to wait 0.5 to 12.1 s longer, middle 3.0 s. **A longer wait for the lock hardly helps**, as long as closing takes this long.
- **The app took 9 ms to 11.7 s to close its store**, often close to 3.0 s, as `disconnect` waits for the work it is at and has no limit. iOS gives a suspended app
  only a few seconds, so rule 2 is not met yet. Why it is so often 3 s I did not look into. **For the real client: a limit on closing.**
- The harness makes the two meet, so 15 of 18 is no rate for a phone.

### What the wake costs

- **Reading everybody's device list again does not fit into a notification.** The core asks for it on every connection (`ready-refresh`), and in the
  channel of 200 that was 388 requests, 18.0 s and 40.9 MB of own memory in the one round that finished. With the sender's list only it is 10 requests. The price: a message that
  *somebody else* wrote, and that the wake stores on its way, is judged by the list the phone has. So a device they revoked since then is believed until
  the app connects and reads all lists. The core then takes its messages back, if the device is still in the group (`apply_verdict`; read, not tried).
- **The core opens every group to name the people of one.** `pending_leaves` has no form for a single group. On this store, with 51 groups, that alone takes
  the program's own memory from 4.5 to 10.2 MB, and 0.1 to 0.5 s, each time the group's members changed. **A core change for M1.**
- Own memory (`RssAnon`) without a network: 3.2 MB when the program starts, 3.8 with the store open, 4.5 after a page of 50 messages, 10.2 after
  every group's people.
- The three levers of the plan: **the trees** are the largest part seen, 5.7 MB for all 51 groups at once; how much of it is the one
  of 200 was not measured. **The page size** does nothing here: a wake reads at most 256
  messages at once, and there were at most 6. **SQLite's cache** was not changed: opening the store and reading a page add 1.3 MB together.

### The world it ran in

`m0-peer seed-host` made it on a real test host, through the desktop's own client: 50 groups and 100,000 messages. One channel has 200 members and 10,000
messages, 29 have 20 members and 2,800 each, and 20 direct messages have 440 each. It took 59 minutes: 8 for the accounts and
channels, 40 for the messages, 11 for the phone to catch up. The phone's store has 230,236,160 bytes.

- **The kept host starts again on its folder.** After a stop, a phone with a dead session signed in again and read its channel. The restart adds a second row
  to `instances`, and the host reads one without saying which (`LIMIT 1` without an order). SQLite gives the first, so it works, by luck.
- Seeding was fast enough only without `fsync` and with copy-on-write off for the folder. On a Mac that will differ: keep
  `$M0_OUT/state/host-d`, `d` and `d-phone`.
- **No more than five members change at once in these rounds**, and the desktops draw no screens (see "Seen on the way").

### Two programs on one store

`m0-rounds` starts an app and an extension as programs of their own on one store. In every tenth round one is killed (SIGKILL) at a random moment.

| Lock | Kills | Rounds | Missing | Doubled | Unreadable | App opened | Wakes with the store | Refused | Codes |
|---|---|---|---|---|---|---|---|---|---|
| held | every tenth | 1,000, the test | 0 | 0 | 0 | 339 | 271 | 906 | none |
| held | every tenth | 1,000, again on 2026-12-28 | 0 of 4,563 | 0 | 0 | 352 | 252 | 952 | none |
| none | never | 200, the test | 407 of 948 | 0 | 0 | 89 | 200 | 0 | `E_CORE_STATE` 140, `E_STORE_BUSY` 7 |

By hand, with no output kept: held with kills five times and held without kills twice, always 0, 0, 0; without a lock 43 times, with losses in every run.

What these numbers do not say:

- **"Doubled 0" is no evidence.** The store cannot hold a message twice: its key is the group and the place. What a phone can double is a notification
  it has shown.
- **A kill while the store closes is almost untried.** In the run of 2026-12-28 it was 1 of 100 kills, in the extension. The app is never killed while it closes.
- **"The lock is free 0.3 ms after a kill" was measured on a holder that did nothing.** One killed in the middle of a write may take longer.
- "Refused" counts app and extension together. The harness makes the two meet, so it is no rate for a phone, either.
- "Missing 0" means that the message is in the store in the end, not that a notification showed it.
- **An app that sends while an extension is woken or killed is tested by no spike.**

### Seen on the way

- **A client that is slow to commit is taken out of its channel.** The server gives two seconds for a commit and removes a device that lost three
  (`internal/ds/watchdog.go`). In the channel of 200 with two desktops online, 22 changes came **one after another within 46 s**. The first desktop was to be removed
  after 14 s, with five people waiting to be let in, the second after 35 s. Then nobody online was left who could commit, until the phone came and made all of it in
  one commit. It is a fault of the released server, not of this rig. The rounds got by after **two** changes made together: the desktops drew no screens, and
  five members changed at a time. Which of them helped is not known.
- **What a phone should do when it is asked to commit: say yes when the commit begins, not when the question comes.** The Swift client answers at once (`took`, `commitNeeded`)
  and then waits for its turn in the group, which may be behind the lists of 200 people. Three such rounds and the server puts the phone out. Without an
  answer the server asks the next device and holds nothing against this one. So: take the group's turn first, answer then, commit at once. If the turn does
  not come within the two seconds, say nothing. A phone that is about to close its store does not answer either. The Kotlin client does it in that order.
- Not tried: a wake while changes still wait for somebody to commit them. In these rounds all were done before the push.
