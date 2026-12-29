# phone-client-probe

Throwaway: the desktop's `dilla-client` behind a small UniFFI binding, in an Android app that measures itself. The result is in
`shared-client.md`. Nothing here is for the product.

- `src/lib.rs` the binding; `src/wide.rs` (feature `wide`) what a first real app would call, only so that the linker keeps it.
- `seed/` makes a store of 50 groups against a local test server. The keys it writes belong to test accounts.
- `src/ledger.rs` what a store shows, one line for each message of every group; `probe-ledger` (in `seed/`) prints it for a data folder.
- `android/` the app. It needs `PROBE_OUT` with `jniLibs/` and the generated Kotlin in `gen/`, also M0's.
- `measure.py` puts the store into the app on the emulator, runs it and prints medians.

## The iPhone's app (part 1 of `iphone-test.md`)

- `ios/App` the probe, `ios/Stand` the empty app that stands in front of it, `ios/project.yml` their project (XcodeGen). No team is named.
- `ios/scripts/build.sh <device|simulator>` the library, its Swift and the project. Then `xcodebuild -scheme Probe -configuration Release`.
- `ios/scripts/drive.mjs` rehearses rows 1, 3, 5 and 7 on a simulator, with M0's `run-host.mjs`, `relay.mjs` (counts, cuts and stalls the
  phone's connections) and `probe-writer` (the author again, who writes on command and keeps a ledger).
- The store lies in the app group's folder, the client's keys in the Keychain under the app group's name, and `store.lock` is held for as long as
  the store is open. The app writes numbers and codes to `result.jsonl` there, never a text, a name or an id.

A simulator's number is no verdict: a process alone takes about 1.5 s to start there, iOS ends no app for an open store, and the processor is the
Mac's. `before_code_ms` is what passes before the app's own code runs.
