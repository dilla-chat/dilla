# Build sweep: old build output never piles up — plan

> For agentic workers: REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.

**Goal:** `target/` stays small without ever rebuilding the expensive dependencies. Every cargo command, whether run by a
person, an agent or ci:local, leaves only the newest build of each test binary behind.

**Why:** Jonas, 2026-12-17, after /home filled again: "why dont we always build with clean or something so we dont save
old shit?" and then "do it" for the proposal: sweep after every build, pin the expensive parts, lower the cap to 120 GB.

**Spec:** this plan. Jonas's words above are the requirement.

**What exists:**
- `scripts/ci-local-fs.mjs` `capTarget`/`runTargetCap`: drops incremental, then superseded `<stem>-<16hex>` files in
  deps, then the oldest deps/examples. It runs only once `target/` is over the cap.
- `npm run target:cap` (`scripts/target-cap.mjs`).
- ci:local runs the cap at its start and end only (ci-local.mjs:962).

**Note:** /home is btrfs with zstd compression. File sizes (st_blocks) overstate the real disk use by about 3×, so the
cap compares logical bytes. Keep that, and say so in the log line.

## Global Constraints
- **Pinned and never swept:**
  - every `target/*/build/<crate>-<hash>/` dir, plus the deps artifacts (rlib/rmeta/so/a) of the expensive native
    crates: webrtc-sys, livekit*, libwebrtc, opus*, ring, aws-lc*, openssl*, libyuv*, deepfilter*, and any crate whose
    `build/` output is over 100 MB;
  - target/ci-local and target/release.
  - The goal is that a sweep never causes a native rebuild. A test proves it: a fake tree with a superseded
    webrtc-sys rlib keeps it.
- **Sweep vs cap:**
  - The sweep removes only *superseded* outputs: an older hash of the same stem when a newer one exists, for test and
    bin executables and their `.d` files, and for rlib/rmeta of workspace crates (dilla-*, the names in Cargo.toml
    `[workspace] members`). It also removes `incremental/`.
  - It never removes the newest of any stem.
  - The cap still applies after the sweep: default **120 GB** (`DILLA_TARGET_CAP_GB`), with the same oldest-first
    fallback, and the pinned set excluded from that too.
- **Busy rule:** the sweep never runs while another cargo is building in the same target (the existing `cargoBusy`).
  Inside ci:local, where jobs run cargo in parallel, the per-job sweep runs when a job finishes and no other job is
  inside cargo; otherwise it is deferred to the next finish or the end.
- **No new dependencies.** Node only, as the existing scripts are.
- Never `cargo clean`, and never touch anything outside this repo.

## Task 1: sweep + pins + 120 GB default (scripts/ci-local-fs.mjs)
- [ ] Tests first, in `scripts/ci-local-fs.test.mjs` (or the existing test file for capTarget), against an in-memory or
  tmp fake tree:
  - `the_sweep_keeps_the_newest_of_each_stem`
  - `the_sweep_drops_superseded_test_binaries_and_their_d_files`
  - `the_sweep_drops_superseded_workspace_rlibs_but_not_dependency_rlibs`
  - `pinned_native_crates_survive_the_sweep_and_the_cap`
  - `build_dirs_are_never_swept`
  - `the_cap_defaults_to_120_gib`
  - `a_busy_cargo_skips_the_sweep`
- [ ] Implement `sweepTarget({ root, busy, fs })` → `{ before, after, removed, skipped? }`. `capTarget` calls the sweep
  first, then caps.
- [ ] Change `targetCapBytes`' default to 120. Its warning text and docs follow.

## Task 2: every cargo goes through the sweep
- [ ] `scripts/cargo.mjs` plus `npm run cargo -- <args>`: runs `cargo <args>` (same env, inherited stdio, exit code
  passed through), then the sweep and the cap, printing the one log line.
- [ ] `scripts/ci-local.mjs`: after each job that ran cargo, sweep under the busy rule above; cap at start and end as
  today. Test in `ci-local.test.mjs`: a finishing job sweeps, and a job finishing while another is in cargo defers.
- [ ] `npm run target:cap` also sweeps (rename its log to `target sweep+cap …`).

## Task 3: docs and agent guidance
- [ ] `docs/dev/testing.md` and `CONTRIBUTING.md`: use `npm run cargo -- …` (or run `npm run target:cap` after
  plain cargo). Say what is pinned and why. Mention the compression note.
- [ ] The repo's agent instructions (AGENTS.md / CLAUDE.md in the repo root, if present): the same rule in one line.
- [ ] `node --test scripts/*.test.mjs` green; `npm run check:ci` green.
- [ ] One commit per task, prefixed "scripts:" / "docs:".
