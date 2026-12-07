# Releases channel: the client learns that its channel is a Bot channel. Implementation Plan

**Goal:** Turning the releases channel on, from this device or another, shows that channel as a Bot channel right away, with no client restart and no manual Bot channel toggle. A sent release post can be told apart from a stuck one in the Bot's log.

**Why:** On CT 144 (2026-12-07), Jonas turned the releases channel on with desktop alpha.18. The server marked the channel as a Bot channel (`applyReleasesChannel`, internal/api/releases.go:290). The client's Bot channel list (`bot.catalogs[c].bot_channels`, which `is_bot_channel` in dilla-desktop/src/screens/server_settings/model.rs:42 reads) was never re-read, so Edit channel showed Bot channel off. Only the client's own mark or unmark (bot_admin.rs:668, 1210) re-reads it. Root-cause report: the scratchpad `releases-not-joined-report.md`. The CI test never checked the list after `set_releases`.

**Spec:** the releases channel plan (docs/superpowers/plans/2026-12-06-releases-access-reactions.md, T16 to T20): "turned on, the server makes the channel, the Bot joins it". The channel is a Bot channel.

## Global Constraints
- Reads only: the fix re-reads the Bot catalog. It changes nothing about who can post, and adds no server write.
- No sleeps, retries or longer timeouts in tests; wait on state conditions.
- Never log E2EE content, keys, ids or names. The new Bot log line carries an outcome only (and a count, if one exists).
- Commits: `git commit -s --only <paths>`, with the session trailers.

## Task 1: The client re-reads the Bot catalog after a releases change

**Files:** clients/desktop/dilla-client/src/features/server_admin.rs (`set_releases`), clients/desktop/dilla-client/src/client.rs (the op 54 / structure-change hook that already re-reads structure), tests in clients/desktop/dilla-client/tests/server_settings.rs `mod releases`.

- **Step 1: failing test.** `turning_releases_on_shows_the_channel_as_a_bot_channel`: an owner turns releases on with `set_releases(c, true, "releases")`, then waits (state condition, bounded like the suite's other waits) until `state.bot.catalogs[c].bot_channels` contains the releases channel. It fails today.
- **Step 2: second-device test.** `a_second_device_sees_the_releases_channel_as_a_bot_channel`: the owner's second device (or a second admin) only learns of it through the server's notice (op 54). The same condition holds there. It fails today.
- **Step 3: fix.** After the PUT succeeds in `set_releases`, await `Bot::of(&inner).sync_catalog(community)`, the call `re_read_bot_channels` makes, before answering. Use the existing helper if there is one. In the op 54 path that re-reads a community's structure, also re-read its Bot catalog. Find the narrowest hook: only for the community the notice names, and only when a Bot is installed. A catalog read failure is logged, without ids, and does not fail `set_releases`, which already succeeded on the server.
- **Step 4:** both tests pass 20/20; the `releases`, `server_settings` and `bot` real-server suites pass; lib tests pass; clippy `-D warnings` (with `testing`) and fmt are clean.

## Task 2: The Bot logs a sent release post

**Files:** cmd/dillabot/feed_handlers.go (`runReleases`, ~644-647), plus its test.

- **Step 1:** a test asserts that a successful release post logs `"bot release post sent"` with no ids, tag or body: at most a `feature=releases` attribute. Follow the file's existing log test pattern, if one exists.
- **Step 2:** add the line at Info level.
- **Step 3:** `go test -race ./cmd/dillabot/...`, `go vet` and golangci-lint are clean.

## Task 3: Notes
In docs/deploy/releases/ add a short "Fixed in the next desktop" line under the gpui16 notes, or in the next notes file if one exists: turning the releases channel on now shows it as a Bot channel at once; before, Edit channel showed Bot channel off until the app restarted. README and the user docs only if they state the old behaviour.

## Review Focus
1. A releases turn-off then turn-on keeps the toggle on, and turning off leaves the channel a Bot channel as before. The off path must not unmark.
2. A community with no Bot installed: the catalog re-read is skipped or harmless, and `set_releases` still answers its refusal as today.
3. op 54 storms: re-reading the catalog on every structure notice must not multiply requests. Scope it to the named community, coalesced with the structure re-read.
