# Small client wins Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the client improvements that need no design and no decision: code blocks highlighted in the common languages, a smaller release binary if a measured profile change allows it, a Bot test shard that fits its time limit, and the dead strings and doubled helpers gone.

**Architecture:** Five independent tasks on `fix/winter-followups`, each in files no other running task owns. Task 1 adds a table-driven lexer beside the four rule sets ported from the design prototype, which stay byte for byte. Task 2 changes only the release profile and adopts a setting only on measured numbers. Tasks 3 to 5 start when the task named in their header has committed, because they share files with it.

**Tech Stack:** Rust (GPUI desktop client, `clients/desktop/dilla-desktop`, `clients/desktop/dilla-client`), cargo profiles, GitHub Actions with the repo's own checker (`scripts/check-ci-workflow.mjs`).

**Spec:** none. The items come from the backlog audit of 2026-12-24 (§3 "Better than Discord" gaps: code highlighting; §4 Client size, lever 1; §1d P2 and P3; the Bot shard time from the CI-gaps task). Rulings made without a spec are provisional and are recorded in the ledger.

## Global Constraints

- The four existing rule sets (yaml, json, js/ts, bash) are a rule-for-rule port of the design prototype: their output does not change by one token, and their tests are not edited.
- No new colour value. A token takes a colour the theme already names in `clients/desktop/dilla-desktop-ui/src/tokens.rs` (code tokens today use `ACCENT_2`, `OK_TEXT`, `WARN`, `CODE_COMMENT`, `CODE_BOOL`, `CODE_KEYWORD`, `FG_2`, `FG_BODY`).
- A code block's text and its language are message content: never logged, never in a `Debug` output (`Token`'s `Debug` gives a length only).
- Every token list, joined, equals its source line exactly. An empty line is one space of text, as today.
- No new dependency for highlighting (no regex crate, no grammar crate).
- A release-profile change is adopted only with numbers: the binary's size before and after, the build's wall time before and after, and the frame-rate and parity tests passing on the changed build.
- Builds: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- … --locked` (Task 2 may use 4 jobs for its release builds while the 1-minute load is under 8). `target/` stays under 200 GB: prune after builds (`npm run target:cap`).
- A user-visible change updates `docs/user/` and the README's "What works today" in the same task.
- Commits: `git add <paths>`, then `git commit -s --only <paths> -F <message file>`; no `add -A`, stash, amend, rebase or push.

## Review Focus

- A fence language in any letter case (`Rust`, `PYTHON`) is highlighted as the lower-case name is. Test in Task 1.
- An unterminated string or block comment at the end of a block colours the rest and loses nothing; the lexer never hangs. Test in Task 1.
- One line of 100,000 characters (a minified file) is shown whole, tokenized in under 50 ms in a debug build. Test in Task 1.
- An unknown language, and a block with no language, are plain text exactly as today. Test in Task 1.
- A release build with the new profile starts, joins a call and shares a screen: the profile must not break the real-time paths. Task 2 runs the call and share suites on the changed build.

---

### Task 1: Code blocks are highlighted in twenty more languages

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/highlight.rs` (the language switch `rules_for`, `highlight`; the four ported rule sets and their tests stay as they are)
- Create: `clients/desktop/dilla-desktop/src/screens/messages/highlight/generic.rs` (the table-driven lexer and the language table)
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/body.rs:1883-1890` (only if the diff kinds are added)
- Modify: `docs/user/desktop.md` (the code block sentence near line 61), `README.md:81` (the Messages row)

**Interfaces:**
- Consumes: `fence()` in `screens/messages/markdown.rs:793` gives the language: at most 32 of `[A-Za-z0-9+#._-]`, or none.
- Produces: `pub fn highlight(lang: Option<&str>, code: &str) -> Vec<Vec<Token>>` and `pub fn highlight_cached(..) -> Arc<Vec<Vec<Token>>>` keep their signatures. `TokenKind` keeps its eight kinds and may gain exactly two, `Add` and `Del`, for diff lines.

**Languages and the names that select them** (lower-cased before the match):

| Language | Names | Line comment | Block comment | Strings that span lines |
|---|---|---|---|---|
| Rust | `rust`, `rs` | `//` | `/* */`, nested | `"…"`, raw `r#"…"#` |
| Go | `go`, `golang` | `//` | `/* */` | `` `…` `` |
| Python | `python`, `py` | `#` | none | `"""…"""`, `'''…'''` |
| C | `c`, `h` | `//` | `/* */` | none |
| C++ | `cpp`, `c++`, `cc`, `cxx`, `hpp` | `//` | `/* */` | none |
| Java | `java` | `//` | `/* */` | `"""…"""` |
| Kotlin | `kotlin`, `kt` | `//` | `/* */`, nested | `"""…"""` |
| C# | `csharp`, `cs`, `c#` | `//` | `/* */` | `@"…"`, `"""…"""` |
| Swift | `swift` | `//` | `/* */`, nested | `"""…"""` |
| Ruby | `ruby`, `rb` | `#` | none | none |
| PHP | `php` | `//`, `#` | `/* */` | none |
| Lua | `lua` | `--` | `--[[ ]]` | `[[…]]` |
| SQL | `sql`, `postgres`, `postgresql`, `sqlite`, `mysql` | `--` | `/* */` | `'…'` |
| TOML | `toml` | `#` | none | `"""…"""`, `'''…'''` |
| INI | `ini`, `conf` | `#`, `;` | none | none |
| HTML and XML | `html`, `xml`, `svg` | none | `<!-- -->` | none |
| CSS | `css`, `scss` | `//` in scss only | `/* */` | none |
| diff | `diff`, `patch` | none | none | none |
| Dockerfile | `dockerfile`, `docker` | `#` | none | none |
| PowerShell | `powershell`, `ps1` | `#` | `<# #>` | `@"…"@`, `@'…'@` |

New names for the ported sets, with no rule changed: `jsx`, `tsx`, `mjs`, `cjs` select the js/ts set; `zsh` selects the bash set.

**Token kinds:** comment `Com`; string and character literal `Str`; number `Num`; keyword `Kw` (SQL keywords in any letter case); `true`, `false` and the language's null word `Bool`; punctuation `Punct`; `Key` for a TOML or INI key, an HTML or XML tag and attribute name, a CSS property, a Dockerfile instruction and a PowerShell or PHP variable. diff: a `+` line is `Add`, a `-` line is `Del`, a `@@` hunk header is `Kw`, the `+++`, `---`, `diff` and `index` header lines are `Key`. `Add` takes `color::OK_TEXT` and `Del` takes `color::DANGER`, both existing tokens.

- [ ] **Step 1: Write the failing tests** in `highlight/generic.rs` (`#[cfg(test)]`). One test per language named `<language>_keywords_strings_and_comments`, each with a three-to-six-line sample and the exact token kinds asserted for it, plus:

```rust
#[test] fn a_block_comment_spans_lines() // "/* a\n b\n c */ x" in rust: lines 1-2 all Com, line 3 Com then Text
#[test] fn a_nested_block_comment_closes_at_its_own_depth() // rust "/* a /* b */ c */ d": only " d" is not Com
#[test] fn a_python_triple_quoted_string_spans_lines()
#[test] fn a_go_raw_string_spans_lines()
#[test] fn an_unterminated_string_colours_the_rest_of_its_line_only() // "let s = \"abc\nlet t = 1;" in rust: line 2 has a Kw
#[test] fn an_unterminated_block_comment_colours_to_the_end() // no panic, every line Com
#[test] fn the_language_name_is_matched_in_any_letter_case() // highlight(Some("Rust"), ..) == highlight(Some("rust"), ..)
#[test] fn an_unknown_language_is_plain_text() // one Text token per line, as rules_for's `_ => &[]` gives today
#[test] fn every_line_joins_back_to_its_source() // for each language and each of: "", "\t", "a\r", "\"", "'", "/*", "*/", "🙂 שלום", a 100,000-char line of "a(b);" — tokens joined == line ("" gives " ")
#[test] fn a_100_000_character_line_is_tokenized_in_under_50_ms()
#[test] fn sql_keywords_match_in_any_letter_case() // "select", "SELECT", "Select" are Kw
#[test] fn a_diff_marks_added_removed_and_header_lines()
#[test] fn the_ported_sets_gain_only_names() // highlight(Some("tsx"), s) == highlight(Some("ts"), s); Some("zsh") == Some("bash")
```

- [ ] **Step 2: Run them and see them fail.** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop --lib --locked highlight` — expected: the new tests fail (unknown languages give plain text), the existing `highlight::tests` pass.

- [ ] **Step 3: Implement the lexer.** In `generic.rs`: a `struct Lang` (names, line comments, block comment with a `nested` flag, string forms, keywords, literal words, key rule, case-insensitive flag), a `static LANGS: &[Lang]`, `pub(super) fn find(name: &str) -> Option<&'static Lang>`, and `pub(super) fn highlight(lang: &Lang, code: &str) -> Vec<Vec<Token>>`, which walks the lines carrying one state value (`Code`, `Comment { depth }`, `Str { close }`) from each line to the next. One pass per line, no backtracking. `highlight.rs`'s `highlight` tries `generic::find` first only for names the ported switch does not know; `rules_for` gains the five new names.

- [ ] **Step 4: Run the tests and see them pass.** Same command; then `npm run cargo -- clippy -p dilla-desktop --all-targets --locked -- -D warnings` and `cargo fmt` on the two files.

- [ ] **Step 5: See it in the app.** Run the desktop automation shot the docs use for a code block (find it with `grep -rn "code" clients/desktop/dilla-desktop/tests/*.rs | grep -i shot`), with a Rust and a diff block, and look at the picture: colours present, text unchanged, the Copy button in place.

- [ ] **Step 6: Documents.** `docs/user/desktop.md`: after the Copy sentence, one sentence naming the languages. `README.md:81`: "code blocks" becomes "code blocks (highlighted in 24 languages)". Run `npm run check:docs`, `npm run check:private-refs`, `npm run check:docs-shots`.

- [ ] **Step 7: Commit** (code and tests; then documents).

### Task 2: The release profile is as small as the real-time tests allow

**Files:**
- Modify: `Cargo.toml:30-32` (`[profile.release]` and `[profile.release.package.*]`)
- Modify: `docs/dev/testing.md` or `clients/desktop/README.md` only where a sentence names the profile

**Interfaces:**
- Consumes: the release build as the packaging scripts make it (`scripts/desktop-gpui-package-linux.sh`: the cargo line and the strip at `:60`).
- Produces: a table of measurements in the report; a profile change only if the rule below holds.

- [ ] **Step 1: Baseline.** Build `dilla-desktop` in release as the packaging script does, strip it as the script does, and record: the stripped size in bytes, `size -A` per section, the wall time of a clean build of the `dilla-desktop` crate graph's last link step (`cargo build --release --timings`), and the peak memory (`/usr/bin/time -v`).
- [ ] **Step 2: Variant A,** per-package `opt-level = "s"` for crates off the frame and audio paths: `zbus`, `zvariant`, `ashpd`, `ksni`, `secret-service`, `oo7`, `naga`, `tract-core`, `tract-onnx`, `tract-hir`, `tract-nnef`, `image`, `rustls`, `reqwest`, `hyper`, `h2` (drop from the list any crate that is not in the graph; add none that runs per frame or per audio callback: `gpui*`, `wgpu*`, `dilla-media`, `webrtc*`, `livekit*`, `libwebrtc`, `opus`, `rustfft`, `deep-filter-rt`). Record the same numbers.
- [ ] **Step 3: Variant B,** variant A plus `lto = "fat"`. Stop this variant if available memory falls under 3 GB (`free -m`) and record that it does not fit this machine. Record the same numbers.
- [ ] **Step 4: Prove the real-time paths on each variant that is smaller by at least 3 MB stripped.** On that release build run the share frame-rate tests and the call suites the nightly tier runs (`desktop-gpui.yml`, the steps named for frame rate and for the media shard), each once, one at a time. Record pass or fail and the measured frame rates beside the baseline's.
- [ ] **Step 5: Adopt by this rule.** Take the smallest variant whose tests pass, whose frame rates are within 3 % of the baseline's, and whose release build takes at most 10 minutes longer than the baseline on this machine. If none qualifies, change nothing and say why. Write the adopted settings with a comment line giving the measured saving and the date.
- [ ] **Step 6: Clean up.** `npm run target:cap`; `bash /home/thim/.cache/dg/prune-dg.sh`; report `du -sh target`.
- [ ] **Step 7: Commit** the profile (if adopted) with the numbers in the message.

### Task 3: The Bot shard fits its time limit (starts after the release-hold round 2 has committed)

**Files:**
- Modify: `.github/workflows/desktop-gpui.yml` (the Linux shard matrix), `.github/workflows/server.yml` (the go-postgres job), `scripts/go-shard.mjs`, `scripts/ci-areas.mjs` (`gpuiLinuxShards`), `scripts/check-ci-workflow.mjs` and their tests, `scripts/desktop-gpui-gate.mjs` only where it names the Bot job, `docs/dev/testing.md`, `CONTRIBUTING.md`

**Interfaces:**
- Consumes: the Bot shard takes 57 to 80 minutes against a 90-minute job limit (four runs, 23 and 24 December). The release gate counts a green Bot job on the tree (`WITH_BOT`).
- Produces: two Bot shards, each estimated under 45 minutes from those four runs' step times; the gate counts a tree as proven only when both are green.

- [ ] **Step 1: Measure.** From the four runs' logs (`gh run view <id> --log`, read-only), list the Bot shard's steps and suites with their times. Propose the cut that balances the halves.
- [ ] **Step 2: Write the failing checker tests:** the checker refuses a workflow with one Bot shard; the gate's rule refuses a tree where only one of the two Bot jobs is green; `gpuiLinuxShards` names both for a Bot change and for a push to main.
- [ ] **Step 3: Implement** through the existing shard mechanism; no new workflow, no new trigger, no Mac or Windows job.
- [ ] **Step 4: The CI-gaps review's Minors 1 to 8** (`.superpowers/sdd/2026-12-24-honest-labels-smooth-releases/task-10-review.md`), each with a checker or script test that fails first: the Bot's helper is built before the go-postgres tests (`server.yml`, as go-harness builds its peer); the `DILLA_TEST_PG` pin reads the step's `env`, not the job's text; a Bot path turns the Bot shard on even beside a path no rule names; `check:ci` passes in a tree without git; `internal/permbits/**` and `cmd/dilla-testhost/releases_feed.go` are in the Bot area; "on every text `toJSON` can write"; the checker refuses a `DILLA_TEST_PG` reader named outside a function.
- [ ] **Step 5: Run** `npm run check:ci` and `npm run test:ci-check`.
- [ ] **Step 6: Documents and commit** (the shard split; then the Minors).

### Task 4: Dead strings and doubled helpers leave the client (starts after the moderation task's fix round has committed)

**Files:**
- Modify: the desktop string source and the generated `clients/desktop/dilla-desktop/src/strings.rs` (through its generator, never by hand), `clients/desktop/dilla-client/src/features/roles.rs:448`, `clients/desktop/dilla-client/src/features/server_admin.rs:121`

- [ ] **Step 1: List the dead keys.** A key is dead when nothing outside the string table and its generated file names it (code, tests, docs, flow documents). Write the list to the report. A key a flow document names but no code uses is dead only if the flow it describes is gone (the browser client); otherwise leave it and list it.
- [ ] **Step 2: Remove them** and regenerate. The browser-client copy goes first ("browser" in a string no screen shows).
- [ ] **Step 3: One `is_private`.** Keep the implementation that has the tests, make the other call it, and move any case only the removed one covered into the kept one's tests.
- [ ] **Step 4: Run** the string table's own check, `clippy -D warnings` for both crates, and the two crates' unit tests. Record the generated file's size before and after.
- [ ] **Step 5: Commit.**

### Task 5: The user guide matches the app (starts after Task 4)

**Files:**
- Modify: `docs/user/voice.md`, `docs/user/desktop.md` (§ Enrolling), `docs/user/getting-started.md` (§ 11), their screenshots under `docs/user/shots/` only where a shot shows something that is gone

- [ ] **Step 1: Read each named section against the code at HEAD** and list every sentence that is false, with the file:line that contradicts it. The mismatches the ledgers already name are in `backlog.md` ("Corrections after the audit") and in the winter follow-ups ledger ("`docs/user/voice.md` and `desktop.md` mismatches").
- [ ] **Step 2: Correct them,** in the guide's own voice, with no protocol terms.
- [ ] **Step 3: Run** `npm run check:docs`, `npm run check:docs-shots`, `npm run check:private-refs`.
- [ ] **Step 4: Commit.**
