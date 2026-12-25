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

### The baseline on linux

Device `linux`: AMD Ryzen 7 7800X3D, Linux 7.3.10-1-cachyos, release build `7ae9dc4a0`. Load average before and after:
3.72 and 3.51. This is a fast desktop computer; its numbers are no phone's.

| | n | maximum | median | 95th percentile |
|---|---|---|---|---|
| store open to `groups()`, ms | 20 | 18.65 | 11.87 | 13.87 |
| a page of 50, ms | 249 | 31.62 | 22.47 | 27.06 |

The process that read the pages held at most 11.9 MB. An earlier run of the same code, at load 4.87, gave 22.98 ms for the
slowest open and 30.31 ms for the slowest page. Linux is under both limits.

### A page costs about 0.33 ms a row

Probed once with the same store: a page takes 0.65 ms for 1 row, 3.6 ms for 10, 17.5 ms for 50 and 65 ms for 200. It is the
same in the channel of 10,000 messages and in a direct message of 440, and the same when the page was read just before. So
neither the disk nor the length of the channel sets the time, but work done for each row. A phone core three times slower
than this one would be near the limit of a2. A likely place, read in the code and not measured: `view_of`
(`core/dilla-core/src/client/messages.rs`) prepares two SQL statements again for each message, for its reactions.

### The salt

finding: the salt does not take part in the encryption with a raw key (sqlite3mc skips the key derivation); a wrong or
missing salt opens a readable-header store, a wrong key is refused; the spec's 'losing the salt loses the store' does not
hold.
