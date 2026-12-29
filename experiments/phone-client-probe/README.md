# phone-client-probe

Throwaway: the desktop's `dilla-client` behind a small UniFFI binding, in an Android app that measures itself. The result is in
`shared-client.md`. Nothing here is for the product.

- `src/lib.rs` the binding; `src/wide.rs` (feature `wide`) what a first real app would call, only so that the linker keeps it.
- `seed/` makes a store of 50 groups against a local test server. The keys it writes belong to test accounts.
- `src/ledger.rs` what a store shows, one line for each message of every group; `probe-ledger` (in `seed/`) prints it for a data folder.
- `android/` the app. It needs `PROBE_OUT` with `jniLibs/` and the generated Kotlin in `gen/`, also M0's.
- `measure.py` puts the store into the app on the emulator, runs it and prints medians.
