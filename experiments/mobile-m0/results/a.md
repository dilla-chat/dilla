# Spike (a): the Rust core behind a binding, on a phone

Nothing has run on a phone or an emulator yet. The store is ready: `m0-seed offline` makes it and `m0-seed measure` is the
method every device follows (`crates/m0-seed/src/measure.rs`).

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| a1 | – | – | – ms | 0 | NOT MEASURED |
| a2 | – | – | – ms | 0 | NOT MEASURED |
| a3 | – | – | – count | 0 | NOT MEASURED |
| a4 | – | – | – count | 0 | NOT MEASURED |

Limits this plan set itself: a3, a4.

## Not the verdict

### The store

50 groups: one channel of 200 members with 10,000 messages, 29 channels of 20 members with 2,800 each, and 20 direct
messages with 440 each. In all 100,000 messages, 5,000 reactions and 2,000 edits. All of them were encrypted by a sender,
taken in through `group_apply`, and show as readable. The file is 247,857,152 bytes (248 MB) and took 168 s to seed.

How it differs from a real store:

- each group has all its messages in one epoch: nobody joins, leaves or changes a key after the first message;
- the owner of the store sent nothing, so there are no own messages;
- there are no replies, threads, attachments, link previews or pins, and a message has at most one reaction;
- a direct message has one sender, the other member.

The core does extra work for each reply, thread, attachment and further reaction on a page, so the page time here is on the
cheap side. By how much is not measured.

### The baseline on linux

Device `linux`: AMD Ryzen 7 7800X3D, Linux 7.3.10-1-cachyos, release build `ba6940d88`. Load average before and after:
4.63 and 4.66. This is a fast desktop computer; its numbers are no phone's.

| | n | maximum | median | 95th percentile |
|---|---|---|---|---|
| store open to `groups()`, ms | 20 | 11.57 | 9.72 | 11.46 |
| a page of 50, ms | 249 | 33.57 | 23.63 | 29.33 |

What the times include:

- **Cold file.** The file was dropped from the system's page cache before each open, and once before the pages (checked once
  by hand, not in each run; the drive's own cache is not emptied). Force-stopping an app on a phone does not do that, so a1
  on a phone is not the same condition: its opens may find the file in memory.
- **Open** starts just before `M0Core::open`. Starting the process and reading the key are not in it.
- **No group is loaded.** `open` and `groups()` read the list of groups, not their MLS state, so the group of 200 members
  hardly affects the open time. Loading it is paid at its first message, and is in neither number.
- **Rust only.** Timed were the Rust methods the binding exports (`open`, `groups`, `timeline`), with decoding into records.
  The crossing through UniFFI into Swift or Kotlin is not in these numbers.
- **The slowest page** is the first one after the open.

The process that read the pages held at most 12.0 MB. Two earlier runs of the same measured code, at loads 4.87 and 3.72,
gave 22.98 and 18.65 ms for the slowest open, and 30.31 and 31.62 ms for the slowest page. Linux is under both limits.

### What a page costs

The median page above is 23.63 ms for 50 rows, or 0.47 ms a row. A phone core three times slower than this one would need
about 71 ms for the median page and 101 ms for the slowest, and a2 counts the slowest.

A single probe (load 3.72; its code is gone, so it cannot be repeated) read the newest page of two groups several times. The
first read took 20.6 ms in the channel of 10,000 messages and 26.1 ms in a direct message of 440; reading the same page
again took 17.5 and 16.6 ms, or 0.35 and 0.33 ms a row. Repeated pages of 1, 10 and 200 rows took 0.65, 3.6 and 65 ms. So in
the probe the first read cost 3 to 9 ms more, the rest grew with the number of rows, and the length of the channel did not
matter.

A reading of the code, not a measurement: `view_of` (`core/dilla-core/src/client/messages.rs`) prepares three SQL statements
again for nearly every message, none of them cached: its reactions, who reacted, and whether it is pinned. That is a likely
place for the cost of a row.

### The salt

finding: the salt does not take part in the encryption with a raw key (sqlite3mc skips the key derivation); a wrong or
missing salt opens a readable-header store, a wrong key is refused; the spec's 'losing the salt loses the store' does not
hold.
