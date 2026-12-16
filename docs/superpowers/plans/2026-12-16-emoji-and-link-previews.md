# Emoji, custom server emoji, spoilers and link previews Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (- [ ]) syntax for tracking.

**Goal:** A full emoji picker with skin tones and synced recents, `:shortcode:` typing, `||spoilers||`, end-to-end encrypted custom server emoji (asset kind 3, wire 10) in text and reactions, and sender-made link previews that receivers draw from the message alone.

**Architecture:** Unicode emoji data is a generated table in a new pure-Rust crate, `dilla-emoji`, built offline from pinned Unicode, CLDR and gemoji files. Custom emoji are a community asset kind 3 on the soundboard and server-icon machinery: a signed record in the assets group, a sealed blob, the reference list, snapshots. A message names one as `<:name:id>`; a reaction body may be exactly one such token, and reactions fold per user and id. Spoilers are a new markdown node. Link previews are fetched by the sender's app (Settings › Privacy, off by default) through an SSRF-checked fetcher in `dilla-client` and ride in the envelope's existing `previews` field. Receivers show a card only while its url is a bare link of the shown body.

**Tech Stack:** Go (dillad, sqlc, SQLite and Postgres), Rust (dilla-core, dilla-client with rustls `reqwest` 0.13 and `image` 0.25, GPUI desktop via gpui-pre 0.3.12), Node generators (`scripts/gen-emoji-data.mjs`, `packages/protocol-vectors`).

**Spec:** `docs/superpowers/specs/2026-12-16-emoji-and-link-previews-design.md`, including its Answers. Storage and keys build on `docs/superpowers/specs/2026-12-15-avatars-and-server-icons-design.md`.

**Versions:** the latest releases are server-v0.4.0 and desktop-v0.2.0-alpha.41 (wire 9). This batch ships as **server 0.5.0** and **desktop 0.2.0-alpha.42**, both on **wire 10**. The PR waits until alpha.41 is published.

## Global Constraints

- **Wire 10,** forced, one wire (`protocol/07`): `auth.WireVersion = 10`, Bot `WireVersion = 10`, `WIRE_VERSION: u64 = 10`, `WIRE_PREFERENCE = &[10]`, `NEGOTIATE_OFFER = (10, 1, 1)`. Older cores refuse kind 3 (`E_ASSET_KIND`) and reaction bodies over 32 bytes. `e2ee_version` and `media_version` stay 1. Server, desktop and the managed Bot ship together.
- **Asset kind 3:** community-authored, signed and derived exactly as kinds 0 and 1. `E_ASSET_KIND` refuses kinds 4 and up.
- **Emoji meta:** `[name, mime, animated, w, h, main, still]`. `name` is 2 to 32 of `[A-Za-z0-9_]`; then the picture meta's six elements with emoji limits: sides 1 to 128, `still` present exactly when animated. `E_ASSET_META` otherwise.
- **Emoji blob:** one blob, AES-256-GCM with aad **`"dilla emoji v1"`**, ciphertext ≤ 262 144 B.
- **Emoji input:** PNG, JPEG, WebP, GIF or animated WebP, ≤ 2 MB, decoded ≤ 1024 × 1024; animations ≤ 120 frames, ≤ 10 s. Output fitted into 128 × 128 with transparent padding; a still is PNG; an animation is GIF ≤ 256 KiB (frames dropped evenly to fit) plus a PNG still of its first frame.
- **Server row:** `3: {MaxBytes: 262_144, MaxCount: 250, Manage: PermManageCommunity, Audit: "community.emoji"}`. The count includes pending uploads. Only Manage server removes.
- **Message token:** `<:name:id>` in type 0 and 1 bodies, `id` the 32 lower-case hex digits of `asset_id`. Matched literally, like mentions; any other spelling is text.
- **Reaction body:** a Unicode emoji (1–32 bytes) or exactly one custom token (at most 68 bytes). The limit is 32 bytes, or 68 when the whole body is a well-formed token. A body that starts `<:` but is not a token is `E_ENVELOPE_SHAPE`. Reactions fold per user and **id**.
- **Migration 00070_wire10** in both stores (schema `063_wire10.sql`): sessions admit wire 10, Down maps 10 to 9. No new tables.
- **Synced settings:** `emoji.tone` (skin tone) and `emoji.recent`: a CBOR list, newest first, of a Unicode emoji (≤ 32 B) or a custom emoji's 16-byte `asset_id`, trimmed from the oldest end to stay within 1 024 bytes.
- **Previews:** at most 2 per message, image ≤ 16 384 B; title cut to 256 and description to 1 024 bytes at a character boundary. Receivers never fetch.
- **Preview fetcher:** connect 3 s, whole fetch 8 s; HTML only (`text/html`, `application/xhtml+xml`), read until `</head>` or 512 KiB; image ≤ 2 MiB, decoded ≤ 4096 × 4096 checked before allocation; 2 fetches in flight; at most 3 redirects, each re-checked; results in memory for 10 minutes; no proxy, no cookies, no `Referer`, no disk cache. `User-Agent: Mozilla/5.0 (compatible; LinkPreview/1.0)`, `Accept-Language: en`.
- **Refused addresses:** 0/8, 10/8, 100.64/10, 127/8, 169.254/16, 172.16/12, 192.0.0/24, 192.0.2/24, 192.168/16, 198.18/15, 198.51.100/24, 203.0.113/24, 224/4, 240/4; `::`, `::1`, `fc00::/7`, `fe80::/10`, `ff00::/8`, `2001:db8::/32`, `100::/64`; v4-mapped, NAT64 and 6to4 judged by their embedded v4. Refused if *any* resolved address is one; connect only to the checked address.
- **Preview image:** first frame, fitted into 256 × 256, JPEG from quality 80 down to 40, then at 192 and 128 px, until ≤ 16 384 B; otherwise no image.
- **Setting copy:** "Show a preview of links you write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it."
- **Logging:** nothing logs URLs, hosts, titles, descriptions, emoji names, token ids, images, keys, blob ids or user ids, in Go or Rust, at any level. The fetcher keeps outcome counters only (made, refused address, timeout, too large, no metadata).
- **Reduce motion** (`cx.reduce_motion()`) stops every animated emoji; the still shows.
- Builds: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg` before every cargo command, and `GOTMPDIR=/home/thim/.cache/dg` before every Go command. Run one cargo command at a time, with `--locked`. Never run `cargo clean`. Run `npm run target:cap` and `bash /home/thim/.cache/dg/prune-dg.sh` after each task.
- WASI rebuild after a core change and before Go or dillad-backed tests:
  1. `cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked`.
  2. `cp target/wasm32-wasip1/release/dilla_core_wasi.wasm internal/mlswasi/testdata/dilla_core_wasi.wasm`.
  3. `go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`.
- The wasm core check after any vector change: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core-wasm --target wasm32-unknown-unknown --locked --features vectors` (`tests/node.rs` counts the envelope vectors).
- Generated files are never hand-edited: sqlc output, `protocol/vectors/*.json`, `dilla-desktop/src/strings.rs`, `dilla-desktop-ui/src/tokens.rs`, and the new `dilla-emoji/src/table.rs`. Run `sqlc generate`, `npm run vectors`, `node scripts/gen-gpui-strings.mjs`, `node scripts/gen-gpui-tokens.mjs` and `node scripts/gen-emoji-data.mjs` instead.
- Layout: no `px(<digit>)` under `dilla-desktop/src/screens/` (`no_window_coordinates_in_screens`; `screens-px-baseline.txt` is never raised). New sizes are tokens.
- New native goldens that show scaled pictures get a `[macos_screens."native/<fixture>"]` entry in `clients/desktop/parity/tolerance.toml`, in the form of PR #268's.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F /home/thim/.cache/dg/emoji-task<N>.msg`. Every message ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`. Plain single git commands: no `&&` or `;` chains, no `git add -A`, no stash.
- Red until Task 11: `npm run check:release-notes`, and so `npm run ci:local`, stay red from Task 1 until Task 11 writes the `Wire: 10` notes. No push before Task 11.

## Review Focus

1. **Reaction bodies that lie about who they are.** Two people react with the same id under different names (`<:a:ID>`, `<:b:ID>`); one sends `<:a:` + 32 upper-case hex; one sends a 69-byte token; a 33-byte body that doesn't start `<:`. One chip per id, the catalog's name, the bad ones refused. Test: Task 2 `a_renamed_token_never_splits_or_forges_a_chip` (the refusals are Task 1 vectors).
2. **DNS answers and redirects that reach inside.** A host resolving to one public and one private address; a redirect to `https://127.0.0.1/`, to `::ffff:10.0.0.1`, to NAT64 `64:ff9b::a00:1`, to 6to4 `2002:a00:1::`; a resolver that answers differently on the second lookup. No card, and no connection to anything but the first checked address. Test: Task 8 `any_private_answer_refuses_and_the_connect_uses_the_checked_address`.
3. **A card that points elsewhere.** A received preview whose url isn't in the body, is only the target of a `[text](url)`, sits inside a spoiler, or whose link an edit removed. None shows. Test: Task 9 `a_card_shows_only_for_a_bare_link_in_the_shown_body`.
4. **Spoiler edges and leaks.** `||` unclosed, `||||`, across a line break, inside a code span, `\|\|`, nested in `**`, a link inside a hidden spoiler. None crashes, the hidden text never reaches a notification, a reply line, a search snippet or read-aloud, and a hidden link isn't clickable. Test: Task 5 `spoiler_edges_parse_and_never_leak_into_summaries`.
5. **The synced recent list at its limits.** 40 picks mixing custom ids and 4-byte emoji; an entry from a server this device can't see; a malformed value from another device. The value stays ≤ 1 024 bytes, unseen customs are kept, and nothing panics. Test: Task 4 `recent_trims_from_the_oldest_and_keeps_unseen_customs`.

---

### Task 1: Wire 10 — protocol, vectors, core types, dillad's kind 3 and the reaction rule

**Files:**
- Modify (wire constants): `internal/auth/session.go:1009` (`WireVersion = 10`), `internal/bot/client/models.go:9`, `internal/bot/client/wire_version_test.go` (want 10), `internal/dillad/options.go`, `internal/gateway/session.go`, `internal/server/errors.go`, `internal/api/compatibility.go` (comments), `core/dilla-core/src/lib.rs` (`WIRE_VERSION: u64 = 10`), `core/dilla-core/tests/workspace_policy.rs:37`, `clients/desktop/dilla-client/src/gateway/mod.rs:54` (`WIRE_PREFERENCE: &[u64] = &[10]`), `clients/desktop/dilla-client/src/http/routes.rs:406` (`NEGOTIATE_OFFER = (10, 1, 1)`), `clients/desktop/reference/web-client/client-core/{gateway/gateway.ts,http/negotiate-session.ts}`, `testkit/src/ds/remote.rs:34`, `testkit/src/scenario/run.rs`, `cmd/dilla-testhost/main.go:110,131`.
- Modify (wire fallout): every Go test that hard-codes wire 9. List them with `grep -rln 'WireVersion\|\[9\]\|wire 9' --include='*_test.go' internal cmd`; PR #268's list (`cmd/dillabot/*_test.go`, `internal/api/{bot_*,session_negotiation,groups,instance,messages}_test.go`, `internal/gateway/*_test.go`, `internal/dillad/{server,version}_test.go`, `internal/ds/managed_keypackage_test.go`, `internal/testkit/webdriver_test.go`) is the starting set. The same for `clients/desktop/dilla-client/{tests/gateway.rs,tests/http.rs,tests/diagnostics.rs,src/sync/tests.rs,src/client/tests.rs}`. `decode_outbox` (`state/messages.rs:414`) is unchanged: no new envelope type.
- Create: `internal/store/{sqlite,postgres}/schema/063_wire10.sql`, `internal/store/{sqlite,postgres}/migrations/00070_wire10.sql` (the 00068 column swap with `IN (0, 2, 3, 4, 5, 6, 7, 8, 9, 10)`; Down maps 10 to 9), `internal/store/wire10_migration_test.go` (modelled on `wire9_migration_test.go`).
- Modify: `internal/api/assets.go:36-39` (the kind 3 row), `internal/api/assets_test.go`, `internal/api/envelope.go:39,204-207` (the reaction rule), `internal/api/envelope_test.go`, `internal/bot/service/role_panel_interactions_test.go`.
- Create: `core/dilla-core/src/assets/emoji.rs`, `core/dilla-core/src/envelope/token.rs`.
- Modify: `core/dilla-core/src/assets/{mod.rs,meta.rs}`, `core/dilla-core/src/envelope/mod.rs:23,103-116,549-633`.
- Modify: `protocol/04-envelope-and-franking.md` (§ Envelope: reaction bodies and the token; § Asset envelope: kind 3, the emoji meta, new § Custom emoji; § Semantics: the receiver's preview rule of spec § 5), `protocol/06-backup-archive.md` (§ Section bodies: `emoji.tone`, `emoji.recent`), `protocol/07-versioning.md` (paragraph and row), `protocol/09-http-api.md` (§ Server assets: kind 3), `protocol/vectors/README.md`.
- Modify: `packages/protocol-vectors/src/{assets.ts,assets.test.ts,envelope.ts,envelope.test.ts,frames.ts,generate.ts}`; `npm run vectors` regenerates `protocol/vectors/{assets,envelope,frames}.json`.
- Modify: `core/dilla-core/src/vectors/mod.rs`, `core/dilla-core/tests/vectors_native.rs`, `core/dilla-core-wasm/tests/node.rs:705` (the envelope case count), `internal/mlswasi/vectors_test.go`, `internal/mlswasi/testdata/vectors_suites.golden`.

**Interfaces:**
- Produces, in `crate::assets` (`assets/emoji.rs`, re-exported):
  - `pub const ASSET_KIND_EMOJI: u8 = 3;`, `pub const AAD_EMOJI: &[u8] = b"dilla emoji v1";`, `pub const MAX_EMOJI_STORED: usize = 262_144;`, `pub const EMOJI_SIDE: u16 = 128;`, `pub const MAX_EMOJI_PER_COMMUNITY: usize = 250;`
  - `pub struct EmojiMeta { pub name: String, pub picture: PictureMeta }` with a hand-written `Debug` that never prints the name.
  - `pub fn emoji_name_ok(name: &str) -> bool`: 2 to 32 bytes, all `[A-Za-z0-9_]`.
  - `EmojiMeta::check(&self, size: u64) -> Result<(), AssetError>`: the name rule; mime PNG or GIF only (ruling R5); `animated == (mime == Gif)`; `still.is_some() == animated`; both sides in 1..=128; parts non-empty, inside `size`, not overlapping; `size + 16 ≤ 262_144`.
  - `AssetMeta` gains `Emoji(EmojiMeta)`; `RawMeta::decode` reads kind 3; any kind ≥ 4 stays `E_ASSET_KIND`.
- Produces, in `crate::envelope` (`envelope/token.rs`, re-exported):
  - `pub const MAX_BODY_REACTION_TOKEN: usize = 68;`
  - `pub struct EmojiToken<'a> { pub name: &'a str, pub id: [u8; 16] }`
  - `pub fn parse_token(s: &str) -> Option<EmojiToken<'_>>`: exactly `<:` name `:` 32 lower-case hex `>`, name by `emoji_name_ok`.
  - `pub fn reaction_body_ok(body: &str) -> Result<(), ProtocolError>`: over 68 → `EnvelopeLimit`; starts `<:` and isn't a token → `EnvelopeShape`; over 32 and not a token → `EnvelopeLimit`; empty → `EnvelopeShape` (as today).
  - `pub fn reaction_key(body: &str) -> String`: a token's 32 hex id, else the body. `pub const REACTION_KEY_SQL: &str = "CASE WHEN substr(%c,1,2)='<:' THEN substr(%c,-33,32) ELSE %c END"` (a format with the column name; ruling R2).
  - `Envelope::validate` calls `reaction_body_ok` for types 3 and 4 in place of the 32-byte limit; `EnvelopeType::body_limit` answers 68 for them, and `sender_allows` follows.
- Produces, in Go `internal/api`: `assetKinds[3]` as Global Constraints; `maxBodyReactionToken = 68`; `func reactionBodyOK(body string) error` with the same order of checks and codes, used by `ParseEnvelope` for types 3 and 4 and by `SenderAllows`.

- [ ] **Step 1: Write failing tests:**
  ```rust
  // assets/emoji.rs
  #[test] fn emoji_meta_limits() {
      // png 128x128 still -> Ok; 129 wide -> Meta; animated gif without still -> Meta; jpeg -> Meta;
      // name "a" -> Meta; name of 33 -> Meta; name "smile-1" -> Meta; size + 16 = 262_145 -> Meta
  }
  #[test] fn emoji_opens_only_under_its_aad() { /* seal_picture(AAD_EMOJI) does not open with AAD_ICON -> BlobOpen */ }
  #[test] fn kind_4_is_refused() { /* AssetMeta::decode(4, ..) -> Kind */ }
  // envelope/token.rs
  #[test] fn tokens_match_literally() {
      assert!(parse_token("<:party_blob:0123456789abcdef0123456789abcdef>").is_some());
      for bad in ["<:party:0123456789ABCDEF0123456789abcdef>", "<:p:0123456789abcdef0123456789abcdef>",
                  "<:pärty:0123456789abcdef0123456789abcdef>", "<:party:0123>", "<: party:0123456789abcdef0123456789abcdef>"] {
          assert!(parse_token(bad).is_none(), "{bad}");
      }
  }
  #[test] fn reaction_bodies() {
      // 32-byte unicode Ok; 33-byte unicode -> Limit; a 68-byte token (32-byte name) Ok; any 69-byte body -> Limit;
      // "<:x" -> Shape; upper-case hex token -> Shape; reaction_key(token) == id hex; reaction_key("👍") == "👍"
  }
  ```
  Also add:
  - `TestWire10SessionMigration` (SQLite and Postgres): wire 10 is stored; Down maps 10 to 9.
  - `TestAssetKindEmoji`: `?kind=3` PUT without `PermManageCommunity` 403; 262 145 bytes 413; the 251st reference (pending counted) `409 E_ASSET_LIMIT`; a manager's delete writes audit `community.emoji`; a non-manager's delete of their own 403.
  - `TestEnvelopeReactionToken`: Go mirrors `reaction_bodies` case for case.
  - `TestRolePanelIgnoresCustomReactions`: a panel's option grammar still refuses a 38-byte token as an option emoji, so a custom reaction matches none.
  - TS vector cases: a kind-3 record (still) and one animated with a still part, an emoji blob under `AAD_EMOJI`; rejects: kind 4, emoji name `a`, a 129-side meta, a JPEG emoji meta. In `envelope.ts`: a reaction add with a token; rejects: a 69-byte body (`E_ENVELOPE_LIMIT`), upper-case hex (`E_ENVELOPE_SHAPE`), a bad name (`E_ENVELOPE_SHAPE`).
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --lib --locked -- assets:: envelope::`. Expected: FAIL (unresolved `EmojiMeta`, `parse_token`).
- [ ] **Step 3:** Implement the interfaces, the four constant bumps, the migrations and the kind-3 row.
  - `protocol/07` row: "Wire 10: emoji, custom server emoji, spoilers and link previews. Asset kind 3 (custom emoji, community-authored), the emoji meta and its aad, the `<:name:id>` token in type 0 and 1 bodies, reaction bodies of one custom token (at most 68 bytes) folded per user and id, the `emoji.tone` and `emoji.recent` synced keys. Forced: older cores refuse kind 3 and reaction bodies over 32 bytes. `vectors/assets.json` gains kind-3 records, an emoji blob and their rejects; `vectors/envelope.json` gains a custom reaction and its rejects. Migration 00070 (wire-10 sessions)."
  - `protocol/06` names the two synced keys (§ Section bodies).
  - `frames.ts`: hello offers `[10]`, identify and ready carry 10.
  - Run `npm run vectors`, the WASI rebuild, then `GOTMPDIR=/home/thim/.cache/dg go test ./internal/mlswasi/ -run TestVectorSuiteGolden -update-golden`. Read the golden diff: only asset and envelope lines are new. Raise `node.rs`'s envelope count by the new valid cases only.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --test vectors_native --test workspace_policy --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core-wasm --target wasm32-unknown-unknown --locked --features vectors`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked`;
  - `GOTMPDIR=/home/thim/.cache/dg go test ./internal/... ./cmd/...`;
  - `npm run check:docs` and `node scripts/check-socket-routes.mjs`.

  Expected: PASS, and `npm run vectors` leaves no diff.
- [ ] **Step 5:** Commit:
  - `git add internal cmd core/dilla-core core/dilla-core-wasm/tests/node.rs clients/desktop/dilla-client clients/desktop/reference testkit protocol packages/protocol-vectors`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task1.msg`, subject "protocol: wire 10 — custom server emoji and token reactions".

---

### Task 2: Core — the emoji catalog, reactions by id and the synced emoji keys

**Files:**
- Create: `core/dilla-core/src/client/emoji.rs`.
- Modify: `core/dilla-core/src/client/assets.rs:146-148` (`catalog_kind` adds 3), `:998-1016` (`decode_meta` keeps kind 3), `:1527` (`assets_catalog` stays sounds only), `core/dilla-core/src/client/assets/snapshot.rs` (`app_asset_list_read` CHECK `IN (0, 1, 3)`; completeness and the snapshot's kind lists at `:266-274` and `:484-491` cover kind 3; the module comment), `core/dilla-core/src/client/schema.rs:829` (`migrate_conn` rebuilds `app_asset_list_read`, ruling R1), `core/dilla-core/src/client/fold.rs:152-153,333-344` (fold by key), `core/dilla-core/src/client/messages.rs:1171,1186` (chips by key), `core/dilla-core/src/client/account_record.rs:865` (`SYNCED_SETTINGS`), `core/dilla-core/src/client/mod.rs`.
- Modify: `clients/desktop/dilla-client/src/features/soundboard/mod.rs:1326` (`refresh_list` also reads and ingests the kind-3 list, so a joiner becomes complete), `clients/desktop/dilla-client/src/http/routes.rs:589` (`ListEmoji` GET `/v1/communities/{community_id}/assets?kind=3`, Socket, beside `ListIcons`), `clients/desktop/dilla-client/src/sync/api.rs:813` (`list_emoji`), `clients/desktop/reference/web-client/client-core/http/routes.ts`.
- Test: `core/dilla-core/tests/client_emoji.rs` (Create), `core/dilla-core/tests/client_assets_snapshot.rs`, `core/dilla-core/tests/client_fold.rs`, `core/dilla-core/tests/client_identity.rs` (schema list), `core/dilla-core/tests/client_account_record.rs`.

**Interfaces:**
- Consumes (Task 1): `ASSET_KIND_EMOJI`, `EmojiMeta`, `AAD_EMOJI`, `reaction_key`, `REACTION_KEY_SQL`.
- Produces, on `ClientCore` (`client/emoji.rs`):
  - `pub fn asset_prepare_emoji(&mut self, community: &[u8; 16], plain: &[u8], meta: &EmojiMeta, now_ms: u64) -> Result<Vec<u8>, ClientError>` → `[asset_id, blob_id, stored]`, as `asset_prepare_icon` (asset outbox, then `asset_send_add` and `asset_send_confirm` unchanged). `E_CORE_INPUT` when `meta.check` fails.
  - `pub fn custom_emoji(&self, community: &[u8; 16]) -> Result<Vec<u8>, ClientError>` → `[[asset_id, name, animated, uploader_user, created_ts, suffix]]` in reference-list order. `suffix` is 0, or for the later of equal case-folded names its place from 2 (shown `name~2`).
  - `pub fn custom_emoji_of(&self, community: &[u8; 16], asset_id: &[u8; 16]) -> Result<Option<Vec<u8>>, ClientError>` → `[blob_id, key, nonce, size, meta_cbor]` (the six-element picture meta), `None` when not in the catalog.
  - Removal is the existing `asset_send_remove(community, asset_id, ASSET_KIND_EMOJI)`.
- Reactions: the fold and chip queries group by `reaction_key(emoji)` through `REACTION_KEY_SQL`; `app_reactions.emoji` keeps the reacting user's own body. The chip row's `emoji` (element 0 of `[emoji, n, mine, reactors]`) is the earliest body of the group, so a removed emoji still has a `:name:` to fall back to (ruling R2).
- `SYNCED_SETTINGS` gains `"emoji.tone"` and `"emoji.recent"`.

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn an_emoji_add_joins_the_catalog_once_its_reference_is_confirmed() {
      // owner prepares, sends add + confirm; bob applies; ingest kind-3 list [[blob, .., confirmed 1]];
      // custom_emoji(c) == [[asset_id, "party", 0, owner, ts, 0]]; custom_emoji_of -> Some(..)
  }
  #[test] fn duplicate_names_get_a_suffix_by_reference_order() { /* "Party" then "party" -> suffix 0 then 2 */ }
  #[test] fn completeness_needs_all_three_lists() { /* kinds 0 and 1 read -> not complete; kind 3 too -> complete */ }
  #[test] fn a_snapshot_carries_the_emoji() { /* client_assets_snapshot.rs: kind-3 records travel; a 250-emoji catalog spans parts */ }
  #[test] fn an_old_list_read_table_is_rebuilt() { /* create the wire-9 table with CHECK (kind IN (0, 1)); migrate_conn; insert kind 3 OK */ }
  #[test] fn a_renamed_token_never_splits_or_forges_a_chip() {
      // alice reacts "<:a:ID>", bob "<:b:ID>", carol "👍": chips == 2; the ID chip n == 2, its emoji == alice's body;
      // bob removes "<:zzz:ID>" -> his reaction to ID is gone (fold by key); dave reacts "<:a:ID2>" -> a third chip
  }
  #[test] fn emoji_settings_sync() { /* sync_setting_record("emoji.tone", Some("3")) Ok; "emoji.recent" 1 025 bytes -> E_CORE_INPUT */ }
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --test client_emoji --test client_assets_snapshot --test client_fold --test client_account_record --locked`. Expected: FAIL (no `custom_emoji`).
- [ ] **Step 3:** Implement. The list-read rebuild: when `sqlite_master.sql` for `app_asset_list_read` lacks `3)`, drop and recreate it. Its rows only record lists read since the join, so the next list read refills it.
- [ ] **Step 4:** Run the Step 2 command, `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --locked` and `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked`, then do the WASI rebuild. Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add core/dilla-core clients/desktop/dilla-client/src/features/soundboard/mod.rs clients/desktop/dilla-client/src/http/routes.rs clients/desktop/dilla-client/src/sync/api.rs clients/desktop/reference/web-client/client-core/http/routes.ts`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task2.msg`, subject "core: custom emoji in the catalog, reactions folded by id, synced emoji keys".

---

### Task 3: `dilla-emoji` — the Unicode emoji table

**Files:**
- Create: `clients/desktop/dilla-emoji/{Cargo.toml,src/lib.rs,src/table.rs}`, `clients/desktop/dilla-emoji/data/{emoji-test-15.1.txt,cldr-annotations-en.xml,cldr-annotations-derived-en.xml,gemoji.json,LICENSE-Unicode.txt,LICENSE-gemoji.txt,SOURCES.md}` (`SOURCES.md` names each file's release and SHA-256), `scripts/gen-emoji-data.mjs` (with `--check`).
- Modify: `Cargo.toml` (`members` adds `clients/desktop/dilla-emoji`), `Cargo.lock`, `scripts/desktop-third-party.mjs:20-24` (`STATIC_FILES` gains `Unicode-LICENSE.txt` and `gemoji-LICENSE.txt` from `data/`), `scripts/desktop-third-party.test.mjs`, `.github/workflows/desktop-gpui.yml` (test `dilla-emoji` on Linux, beside `dilla-client`), `scripts/check-ci-workflow.mjs` if it lists the crates.

**Interfaces:**
- Produces, in `dilla_emoji` (no GPUI, no I/O, `#![forbid(unsafe_code)]`):
  - `pub const EMOJI_VERSION: &str = "15.1";`
  - `pub enum Category { Smileys, People, Animals, Food, Travel, Activities, Objects, Symbols, Flags }` with `ALL: [Category; 9]` in emoji-test order (Component is dropped) and `fn icon(self) -> &'static str` (a Lucide name).
  - `pub struct Emoji { pub base: &'static str, pub name: &'static str, pub keywords: &'static [&'static str], pub shortcodes: &'static [&'static str], pub category: Category, pub tones: Option<&'static [&'static str; 5]> }`: `base` fully qualified, `name` the CLDR name.
  - `pub enum Tone { Light, MediumLight, Medium, MediumDark, Dark }` with `fn key(self) -> &'static str` (`"1"` to `"5"`) and `fn from_key(&str) -> Option<Self>`.
  - `pub fn categories() -> impl Iterator<Item = (Category, &'static [Emoji])>`, `pub fn all() -> &'static [Emoji]`.
  - `pub fn search(query: &str, limit: usize) -> Vec<&'static Emoji>`: case-folded. Ranking: exact shortcode, then shortcode prefix, then name word prefix, then keyword prefix, then name substring; ties keep table order.
  - `pub fn by_shortcode(code: &str) -> Option<&'static Emoji>` (without colons).
  - `pub fn with_tone(e: &Emoji, tone: Option<Tone>) -> &'static str`: the toned sequence when `tones` is set, else `base`.
  - `pub fn lookup(s: &str) -> Option<(&'static Emoji, Option<Tone>)>`: a base or a toned form back to its entry (for the footer and the recent row).
- Aliases: the old 32's `shell.emoji.NN` names (thumbs up … compass) are added as shortcodes where gemoji lacks them.

- [ ] **Step 1: Write failing tests** in `lib.rs`:
  ```rust
  #[test] fn shortcodes_are_unique() { /* every shortcode maps to exactly one Emoji */ }
  #[test] fn the_old_32_are_all_present() { /* each of the 32 strings resolves via lookup */ }
  #[test] fn search_ranks_shortcode_before_keyword() { assert_eq!(search("smile", 1)[0].base, "😄"); /* "thumbs" -> 👍 first */ }
  #[test] fn tones_apply_only_where_they_exist() { /* with_tone(👍, Medium) == "👍🏽"; with_tone(😀, Dark) == "😀"; lookup("👍🏽") == (👍, Some(Medium)) */ }
  #[test] fn nine_categories_and_no_components() { /* no 🏻 standalone; count within 1 850..=1 950 */ }
  #[test] fn every_emoji_is_15_1_or_older() {}
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-emoji --locked`. Expected: FAIL (no crate yet; create a stub `lib.rs` first so it compiles to a failure).
- [ ] **Step 3:** Write the generator, run `node scripts/gen-emoji-data.mjs`, implement the API over the table. Licence `MIT OR Apache-2.0` for the crate's code; the data's licences ship through `desktop-third-party.mjs`.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `node scripts/gen-emoji-data.mjs --check`;
  - `node --test scripts/desktop-third-party.test.mjs`;
  - `cargo deny check licenses`;
  - `node scripts/check-ci-workflow.mjs`.

  Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-emoji scripts/gen-emoji-data.mjs scripts/desktop-third-party.mjs scripts/desktop-third-party.test.mjs Cargo.toml Cargo.lock .github/workflows/desktop-gpui.yml scripts/check-ci-workflow.mjs`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task3.msg`, subject "desktop: dilla-emoji, the Unicode 15.1 emoji table".

---

### Task 4: Client — custom emoji runtime, image pipeline and synced emoji settings

**Files:**
- Create: `clients/desktop/dilla-client/src/features/emoji/{mod.rs,image.rs,runtime.rs,recent.rs,tests.rs}`, `clients/desktop/dilla-client/src/state/emoji.rs`.
- Modify: `clients/desktop/dilla-client/src/features/mod.rs`, `state/mod.rs` (`pub emoji: emoji::EmojiState`), `http/routes.rs` (`PutEmoji` PUT `…/assets/{blob_id}?kind=3`, Http, `[200, 201]`; `ListEmoji` is Task 2's; `GetAsset` and `DeleteAsset` are reused), `sync/api.rs` (`put_emoji`), `clients/desktop/reference/web-client/client-core/http/routes.ts`, `features/soundboard/mod.rs` (after the kind-3 ingest, `refresh_list` wakes the emoji runtime), `features/sync.rs:302-370` (`Change::EmojiTone`, `Change::EmojiRecent`), `features/avatars/image.rs` (generalise `probe` and the resize/encode steps behind a `Limits` struct, so emoji reuse them), `client.rs` (`Client::emoji()`).
- Test: `features/emoji/tests.rs`.

**Interfaces:**
- Consumes (Task 2): `asset_prepare_emoji`, `custom_emoji`, `custom_emoji_of`, `asset_send_remove`. From avatars: `ImageCache` (the same `avatar_images` table, keyed by `blob_id`), `DecodedLru`, `fetch_plan`'s rules, `open_picture`, `decode_stored`.
- Produces, in `features::emoji::image`:
  - `pub const MAX_EMOJI_INPUT: usize = 2_097_152;`, `pub const MAX_EMOJI_SIDE_IN: u32 = 1024;`, `pub const MAX_EMOJI_FRAMES: usize = 120;`, `pub const MAX_EMOJI_DURATION: Duration = Duration::from_millis(10_000);`, `pub const EMOJI_OUT: u32 = 128;`, `pub const MAX_EMOJI_GIF: usize = 262_144 - 16 - STILL_BUDGET` where the still's PNG size is measured, not assumed (the GIF and the still together, sealed, stay ≤ 262 144).
  - `pub fn process_emoji(bytes: &[u8]) -> Result<ProcessedEmoji, PictureRefused>` with `pub struct ProcessedEmoji { pub plain: Vec<u8>, pub picture: PictureMeta }`: fit into 128 × 128 centred on transparent padding (no crop); a still is PNG; an animation is GIF with frames dropped evenly (dropped delays added to the kept frame before) until it fits, plus the PNG still of frame one; `AnimatedTooLarge` when even one frame doesn't fit.
  - `pub fn default_name(file_name: &str) -> String`: the stem, characters outside `[A-Za-z0-9_]` to `_`, runs collapsed, cut to 32, padded to 2 with `_`.
- Produces, in `state::emoji`:
  - `pub struct CustomEmoji { pub id: [u8; 16], pub name: String, pub shown: String, pub animated: bool, pub uploader: UserId, pub ready: Option<[u8; 32]>, pub bad: bool }`: `shown` is `name` or `name~N`.
  - `pub struct EmojiState { pub catalogs: HashMap<CommunityId, Vec<CustomEmoji>>, pub tone: Option<dilla_emoji::Tone>, pub recent: Vec<RecentEntry>, pub adding: Option<AddStep> }`, `pub enum RecentEntry { Unicode(String), Custom([u8; 16]) }`, `pub enum AddStep { Processing, Uploading, Sending, Failed(&'static str) }`.
  - `EmojiState::resolve(&self, community: Option<CommunityId>, id: &[u8; 16]) -> Option<&CustomEmoji>`: only that community's catalog; `None` in a DM.
- Produces, in `features::emoji`:
  - `pub struct Emoji` (`Client::emoji()`), with:
    - `pub fn want(&self, community: CommunityId, id: [u8; 16])`: idempotent, coalesced, at most 4 downloads at a time with the avatars backoff (5 s doubling to 600 s); a blob that fails to open or decode is marked bad until a new record.
    - `pub fn picture(&self, blob: &[u8; 32]) -> Option<Arc<Picture>>`.
    - `pub fn add(&self, community: CommunityId, src: Vec<u8>, name: String) -> oneshot::Receiver<Result<(), EmojiError>>`: refused before processing when offline, when `name` fails `emoji_name_ok`, or when the catalog holds the case-folded name.
    - `pub fn remove(&self, community: CommunityId, id: [u8; 16]) -> oneshot::Receiver<Result<(), EmojiError>>`: `asset_send_remove`, then `DELETE` of the blob.
    - `pub fn set_tone(&self, tone: Option<Tone>)` and `pub fn picked(&self, entry: RecentEntry)`: update state and `sync_setting_record`.
  - `pub enum EmojiError { Offline, Refused(PictureRefused), BadName, Taken, Limit, Forbidden, Failed }` with `fn key(&self) -> &'static str` (Task 7's strings).
  - `recent.rs` (ruling R3): `pub const MAX_RECENT: usize = 32;`, `pub fn encode_recent(list: &[RecentEntry]) -> String` (unpadded base64url of the CBOR list; drops from the oldest end until ≤ 1 024 bytes), `pub fn decode_recent(v: &str) -> Option<Vec<RecentEntry>>` (`None` on any malformed value; entries over 32 bytes or ids not 16 bytes are refused), `pub fn push_recent(list: &mut Vec<RecentEntry>, e: RecentEntry)` (move to front, distinct, at most 32).
  - Tone value (ruling R4): `emoji.tone` holds `Tone::key()`; a tombstone is "no tone".

- [ ] **Step 1: Write failing tests** in `tests.rs`:
  ```rust
  #[test] fn a_still_becomes_a_padded_128_png() { /* 300x100 png -> meta 128x128 png, still None; corners transparent */ }
  #[test] fn an_animation_drops_frames_until_it_fits() { /* noisy 120-frame 1024 gif -> plain <= 262_128 incl. still; animated; still Some */ }
  #[test] fn emoji_input_caps() { /* 2_097_153 B -> TooLarge; 1025 side -> TooManyPixels; 121 frames -> TooManyFrames; 11 s -> TooLong */ }
  #[test] fn default_names() { assert_eq!(default_name("Party Parrot!.gif"), "Party_Parrot_"); assert_eq!(default_name("x.png"), "x_"); }
  #[test] fn recent_trims_from_the_oldest_and_keeps_unseen_customs() {
      // push 20 customs and 20 unicode -> len 32; encode_recent(..).len() <= 1024; decode(encode(l)) == l (trimmed);
      // a custom id from no catalog survives push/encode; decode_recent("%%") == None; decode of a 33-byte text == None
  }
  #[tokio::test] async fn a_bad_blob_is_never_refetched_until_a_new_record() {}
  #[tokio::test] async fn add_refuses_a_taken_name_case_folded_before_processing() {}
  #[tokio::test] async fn add_maps_409_to_limit_and_403_to_forbidden() {}
  #[test] fn emoji_tone_and_recent_apply_from_sync() { /* change_of("emoji.tone", Some("3")) -> EmojiTone(Some(Medium)); Some("9") -> None */ }
  #[test] fn no_log_line_names_emoji() { /* capture logs over add + fetch: no name, no hex id */ }
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib features::emoji --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement, with the avatars runtime's patterns (weak `Inner`, generations, `spawn_blocking` for decode). Images are fetched only on `want` (visible rows, the open picker).
- [ ] **Step 4:** Run the Step 2 command, `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked`, `node scripts/check-socket-routes.mjs`, and `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo clippy -p dilla-client --tests --locked -- -D warnings`. Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client/src clients/desktop/reference/web-client/client-core/http/routes.ts`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task4.msg`, subject "desktop: add, fetch and sync custom emoji, tone and recents".

---

### Task 5: Markdown — spoilers and custom emoji tokens

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/mentions.rs:11-60` (`Part::Emoji`), `messages/markdown.rs:20-60,135,959,1171,1302` (`Tree::Spoiler`, `Tree::Emoji`, `Item::E`, `Body::Spoiler`, `Body::Emoji`), `messages/body.rs:271` (`add_inline` draws both), `messages/links.rs:220` (`hrefs` skips hidden spoilers), `messages/keys.rs` (spoiler tab stops), `clients/desktop/dilla-client/src/features/notify.rs:631-690` (`plain_body_with`), `screens/threads/mod.rs:63` (`excerpt` through `plain_body`).
- Create: `clients/desktop/dilla-desktop/src/screens/messages/spoilers.rs` (the reveal Global), `clients/desktop/dilla-desktop/src/screens/emoji_images.rs` (Global resolver, the avatars `AvatarImages` pattern).
- Modify: `clients/desktop/design/tokens.ts` (`emoji: { inline: 20, chip: 16, picker: 28 }`), `clients/desktop/strings/emoji.ts` (Create; spread in `en.ts`), then both generators.
- Test: `markdown.rs` `#[cfg(test)]`, `notify.rs` `#[cfg(test)]`, `dilla-desktop/tests/messages.rs`.

**Interfaces:**
- Consumes (Task 4): `EmojiState::resolve`, `Client::emoji().want(..)`, `picture(..)`.
- Produces, in `markdown`:
  - `Tree::Spoiler(Vec<Tree>)`: `||…||` on one line, non-empty; inner inline formatting, mentions, channel links and emoji allowed; `\|` escapes; never inside code.
  - `Tree::Emoji { name: String, id: String }` from `Part::Emoji`; any other spelling stays text.
  - `Body::Spoiler { index: u16, children: Vec<Body> }` (its index among the body's spoilers) and `Body::Emoji(EmojiRef)` with `pub struct EmojiRef { pub id: [u8; 16], pub shown: String, pub picture: Option<AvatarPicture>, pub fallback: Option<Fallback> }`, `pub enum Fallback { Elsewhere, Removed }`.
  - `parse_markdown(body, resolve, emoji: &dyn Fn(&str, &str) -> EmojiRef)`: the resolver sees `(name, id_hex)`. A resolved emoji's `shown` is the catalog's `shown`; a fallback's is the token's `:name:`.
- Produces, in `spoilers`: `pub struct Revealed` (Global) with `fn is_revealed(&self, row: &str, index: u16) -> bool` and `fn reveal(&mut self, row: &str, index: u16)`. Session-only: nothing is stored.
- `plain_body_with` gains `emoji: &dyn Fn(&str, &str) -> String`. A hidden spoiler becomes `t("emoji.spoiler")` ("spoiler"); a token becomes `:shown:`. Copy keeps the `||` markers, since it copies the raw body.
- Drawing: a hidden spoiler is a `color::SURFACE_HI` block with `radius::SM`, and no glyph is drawn. A click, or Enter or Space on it, reveals it. It is a tab stop while focus is in its row. Its accessible name is "spoiler, hidden, press Enter to reveal". An inline emoji is 20 px (`emoji::INLINE`), with a same-size placeholder while loading. It plays only while the row is hovered and not under reduce motion. A fallback is `:name:` in `color::FG_3`, with the tooltip "Custom emoji from another server" or "This emoji was removed". It reads as `:name:`.

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn spoiler_edges_parse_and_never_leak_into_summaries() {
      // "a ||b|| c" -> [Text, Spoiler[Text b], Text]; "||b" -> text; "||||" -> text; "||a\nb||" -> text;
      // "`||a||`" -> Code; "\\|\\|a||" -> text; "**||a||**" -> Strong[Spoiler]; "||https://x.example||" -> Spoiler[Link]
      // plain_body("x ||secret|| y") == "x spoiler y"; excerpt and the notify body hold no "secret"
  }
  #[test] fn tokens_resolve_or_fall_back() {
      // "<:party:<32 hex>>" in a community with it -> Body::Emoji shown "party" (catalog name even when the token says "zzz");
      // in a DM -> fallback Elsewhere, shown ":zzz:"; upper-case hex -> Text
  }
  #[test] fn hidden_links_are_not_hrefs() { /* hrefs() of a hidden spoiler link is empty; revealed -> the link */ }
  ```
  Desktop automation: `spoiler_reveals_on_click_and_enter`, `custom_emoji_fallback_has_its_tooltip`.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --lib screens::messages::markdown --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement the parser, `Body`, drawing, reveal, keys and summaries; run both generators.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib features::notify --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test messages --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-parity --test screen --locked`;
  - `node scripts/gen-gpui-strings.mjs --check` and `node scripts/gen-gpui-tokens.mjs --check`.

  Expected: PASS; existing goldens unchanged.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop/src clients/desktop/dilla-desktop/tests/messages.rs clients/desktop/dilla-desktop-ui/src/tokens.rs clients/desktop/dilla-client/src/features/notify.rs clients/desktop/design clients/desktop/strings`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task5.msg`, subject "desktop: spoilers and custom emoji in messages".

---

### Task 6: The emoji picker, shortcodes and custom reaction chips

**Files:**
- Create: `clients/desktop/dilla-desktop-ui/src/components/reactions/picker.rs` (`EmojiPicker`), `clients/desktop/dilla-desktop/src/screens/messages/shortcodes.rs`.
- Delete: `clients/desktop/dilla-desktop-ui/src/components/reactions/grid.rs` and its users' `EmojiGrid` code; `REACTION_EMOJI` and `name_key` in `screens/reactions/emoji.rs` (keep `reaction_display`, `chip_display`, `reaction_name` through `dilla_emoji::lookup`).
- Modify: `dilla-desktop-ui/src/components/reactions/{mod.rs,bar.rs}` (a chip draws a 16 px picture or `:name:`), `dilla-desktop/src/screens/reactions/{mod.rs,keys.rs,picker.rs}`, `dilla-desktop/src/screens/composer.rs:200,245-376,656,904` (shortcode list, encoding), `dilla-desktop/src/screens/threads/mod.rs` (the thread composer uses the same), `dilla-desktop/Cargo.toml` (`dilla-emoji`), `clients/desktop/strings/{en.ts,emoji.ts,strings.test.ts}` (drop `shell.emoji.01`–`32`), `docs/design/flows/04-conversation.md` (copy table; "not offered" line), `clients/desktop/design/tokens.ts`.
- Test: `picker.rs` and `shortcodes.rs` `#[cfg(test)]`, `dilla-desktop/tests/reactions.rs`, `dilla-desktop/tests/messages.rs`.

**Interfaces:**
- Consumes: `dilla_emoji::{categories, search, by_shortcode, with_tone, lookup, Tone}`; `EmojiState`; `Client::emoji().{set_tone, picked, want}`.
- Produces, in `dilla_desktop_ui::components::reactions::picker`:
  - `pub const PICKER_WIDTH: f32 = 352.0; pub const PICKER_HEIGHT: f32 = 420.0; pub const COLUMNS: usize = 9; pub const CELL: f32 = 34.0;` (tokens through `tokens.ts`).
  - `pub enum PickerItem { Unicode { emoji: SharedString, name: SharedString, shortcode: Option<SharedString> }, Custom { id: [u8; 16], shown: SharedString, picture: Option<AvatarPicture> } }`
  - `pub struct PickerModel` (pure): `fn new(sections: Vec<(SectionId, Vec<PickerItem>)>) -> Self`; `fn set_query(&mut self, q: &str, search: &dyn Fn(&str) -> Vec<PickerItem>)`; `fn key(&mut self, key: &str) -> Option<PickerEvent>` (arrows in two dimensions, Home and End); `fn focus_zone(&mut self, forward: bool)` (Tab cycles search → categories → grid → tone); `fn footer(&self) -> Option<&PickerItem>`; `fn announce(&self) -> String` ("{n} emoji").
  - `pub enum SectionId { Recent, Custom, Unicode(dilla_emoji::Category) }`
  - `pub enum PickerEvent { Pick(PickerItem), Tone(Option<Tone>), Close }`
  - `pub struct EmojiPicker`: the same popover role and keyboard model as `EmojiGrid`. The grid is a `uniform_list` of rows of 9. Typing goes to search; Escape emits `Close`. Tokens: `color::SURFACE`, `HAIRLINE`, `HOVER`, `ACCENT_SOFT` (selected), `radius::MD`, `font::MONO` (footer shortcode). Cell names: the CLDR name, e.g. "thumbs up: medium skin tone"; custom "custom emoji {name}". Animated custom emoji play while the picker is open, except under reduce motion.
- Produces, in `screens::messages::shortcodes`:
  - `pub fn shortcode_query(value: &str, caret: usize) -> Option<(usize, String)>`: `:` at a word start then 2 or more of `[a-z0-9_+-]` up to the caret, never inside a code span or fence.
  - `pub fn options(query: &str, custom: &[CustomEmoji], tone: Option<Tone>) -> Vec<ShortcodeOption>` (8 at most, this server's custom first). `pub enum ShortcodeOption { Unicode(&'static str /* toned */), Custom { id: [u8; 16], name: String } }`.
  - `pub fn complete_on_colon(value: &str, caret: usize, custom: &[CustomEmoji], tone: Option<Tone>) -> Option<(Range<usize>, ShortcodeOption)>`: a whole `:code:` matching exactly one emoji, the closing colon just typed, not in code.
  - `pub struct EmojiPicks(Vec<(String, [u8; 16])>)`, one per composer. `encode_emoji(raw: &str, picks: &EmojiPicks) -> String` rewrites each `:name:` the composer inserted to `<:name:id>`, in insertion order, so equal names keep their own ids. It runs before `encode_mentions` in `encode_for` (`composer.rs:200`).
- Picker strings (`emoji.ts`): `emoji.picker.label` "Pick an emoji", `emoji.picker.search` "Search emoji", `emoji.picker.tone` "Skin tone", `emoji.tone.none` "No skin tone", `emoji.tone.1`–`5` "Light", "Medium-light", "Medium", "Medium-dark", "Dark", `emoji.category.recent` "Recent", `emoji.category.custom` "Server emoji", and the nine categories ("Smileys and emotion", "People and body", "Animals and nature", "Food and drink", "Travel and places", "Activities", "Objects", "Symbols", "Flags"), `emoji.suggestions` "Emoji" (the shortcode list's name).
- Reactions: the picker replaces `EmojiGrid` for the message toolbar, the thread pane and the composer button. A pick sends `with_tone(..)` for Unicode, or `<:name:id>` for custom (name = the catalog's `name`), then calls `picked`. The recent row shows custom entries only when the current community's catalog holds them. In DMs the custom section and custom recents are absent.

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn picker_keys_and_zones() { /* Right at column 8 stays; Down moves 9; Tab cycles 4 zones; Escape -> Close */ }
  #[test] fn search_announces_its_count() { /* set_query("heart") -> announce() == "N emoji", N > 5 */ }
  #[test] fn shortcode_query_needs_two_chars_and_a_word_start() {
      assert_eq!(shortcode_query(":s", 2), None); assert_eq!(shortcode_query("a:sm", 4), None);
      assert_eq!(shortcode_query("hi :sm", 6), Some((3, "sm".into()))); assert_eq!(shortcode_query("`:sm", 4), None);
  }
  #[test] fn complete_on_colon_replaces_one_match_only() { /* ":smile:" -> 😄; ":thumbsup:" with tone Dark -> 👍🏿; ":nope:" -> None */ }
  #[test] fn custom_first_and_eight_at_most() {}
  #[test] fn equal_names_keep_their_ids() { /* picks [("party",A),("party",B)] -> "<:party:A> <:party:B>" */ }
  ```
  Desktop automation: `picker_opens_with_recent_and_picks_with_the_tone`, `typing_a_shortcode_offers_a_list_and_tab_inserts`, `a_custom_reaction_chip_draws_its_picture_or_name`.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop-ui --lib components::reactions --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement, run both generators, and update the copy table and flow 04's "not offered" line ("A free emoji picker, custom emoji …" goes).
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --lib --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test reactions --test messages --locked`;
  - `npm run check:copy`, `node scripts/gen-gpui-strings.mjs --check` and `node scripts/gen-gpui-tokens.mjs --check`.

  Expected: PASS. Re-bless only the reaction goldens whose picker changed with `DILLA_PARITY_BLESS=1`, and look at each PNG.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop-ui/src clients/desktop/dilla-desktop/src clients/desktop/dilla-desktop/Cargo.toml clients/desktop/dilla-desktop/tests clients/desktop/strings clients/desktop/design clients/desktop/parity/references docs/design/flows/04-conversation.md Cargo.lock`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task6.msg`, subject "desktop: the full emoji picker, shortcodes and custom reactions".

---

### Task 7: Server settings › Emoji

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/router.rs:57-74` (`ServerSection::Emoji = "emoji"`, after `Gifs`), `screens/server_settings/{model.rs,body.rs,keys.rs}`, `screens/server_settings/body/draw.rs` (`emoji_section`), `screens/search/settings_index.rs:348`, `slots.rs:352-360`.
- Create: `clients/desktop/dilla-desktop/src/screens/server_settings/emoji.rs` (rows, the file picker, the add dialog).
- Modify: `clients/desktop/strings/emoji.ts`, then `node scripts/gen-gpui-strings.mjs`.
- Test: `server_settings/model.rs` `#[cfg(test)]`, `dilla-desktop/tests/server_settings.rs`.

**Interfaces:**
- Consumes (Task 4): `Client::emoji().{add, remove}`, `EmojiState`, `default_name`, `emoji_name_ok`, `MAX_EMOJI_PER_COMMUNITY`.
- Produces: `visible(ServerSection::Emoji, a) == a.manage_community` (ruling R6).
- Rows: image (28 px), `:shown:`, the uploader's name, and **Remove** (`emoji-remove-{i}`). The header shows "{n} of 250" and **Add emoji** (`emoji-add`), disabled at 250. Add opens `cx.prompt_for_paths` (as `soundboard/add.rs:287`) and reads at most `MAX_EMOJI_INPUT + 1` bytes. The dialog previews the processed picture at 20, 28 and 48 px, with a name field prefilled by `default_name` and Save (`emoji-save`) and Cancel. Its error line shows `EmojiError::key()`. Remove asks for confirmation through the existing confirm dialog.
- Strings (`clients/desktop/strings/emoji.ts`, beside Task 5's):

  | key | text |
  |---|---|
  | `emoji.section` | Emoji |
  | `emoji.count` | {n} of 250 |
  | `emoji.add` | Add emoji |
  | `emoji.remove` | Remove |
  | `emoji.removeConfirm` | Remove :{name}:? Messages that use it will show its name instead. |
  | `emoji.dialog.title` | Add emoji |
  | `emoji.dialog.name` | Name |
  | `emoji.dialog.save` | Save |
  | `emoji.dialog.cancel` | Cancel |
  | `emoji.error.badName` | Use 2 to 32 letters, digits or underscores. |
  | `emoji.error.taken` | This server already has an emoji with that name. |
  | `emoji.error.limit` | This server has 250 emoji. Remove one to add another. |
  | `emoji.error.format` | Use a PNG, JPEG, WebP or GIF image. |
  | `emoji.error.tooLarge` | That image is over 2 MB. |
  | `emoji.error.pixels` | That image is too big. Use one up to 1024 × 1024. |
  | `emoji.error.frames` | That animation has more than 120 frames. |
  | `emoji.error.long` | That animation is longer than 10 seconds. |
  | `emoji.error.animatedTooLarge` | That animation can't be made small enough. Try a shorter one. |
  | `emoji.error.offline` | You're offline. Try again when you're connected. |
  | `emoji.error.forbidden` | You can no longer change this server's emoji. |
  | `emoji.error.failed` | That didn't work. Try again. |
  | `emoji.spoiler` | spoiler |
  | `emoji.spoilerHidden` | spoiler, hidden, press Enter to reveal |
  | `emoji.elsewhere` | Custom emoji from another server |
  | `emoji.removed` | This emoji was removed |
  | `emoji.customName` | custom emoji {name} |
  | `emoji.results` | {n} emoji |

  (Task 5 adds the last six and Task 6 the picker's; together with Task 6's list this is the whole module.)

- [ ] **Step 1: Write failing tests:** `emoji_section_is_for_manage_server_only` (model); automation `emoji_section_lists_rows_and_counts`, `add_emoji_previews_three_sizes_and_saves_through_add`, `a_taken_name_shows_its_error_line`, `remove_asks_then_calls_remove`, `add_is_disabled_at_250`. Set `cx.set_reduce_motion(true)` in click tests.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --lib screens::server_settings --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement and run the strings generator.
- [ ] **Step 4:** Run the Step 2 command, `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test server_settings --locked`, and `node scripts/gen-gpui-strings.mjs --check`. Expected: PASS. Re-bless only the server-settings goldens whose sidebar gained the row, and look at each.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop/src clients/desktop/dilla-desktop/tests/server_settings.rs clients/desktop/strings clients/desktop/parity/references`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task7.msg`, subject "desktop: Server settings › Emoji".

---

### Task 8: The link-preview fetcher and the previews' path through the core

**Files:**
- Create: `clients/desktop/dilla-client/src/features/preview/{mod.rs,address.rs,host.rs,fetch.rs,html.rs,image.rs,tests.rs}`.
- Modify: `clients/desktop/dilla-client/Cargo.toml` (`psl = "2"`, ruling R7), `Cargo.lock`, `features/mod.rs`, `client.rs` (`Client::previews()`), `clients/desktop/dilla-client/src/prefs.rs` users (the per-device key `preview.links`).
- Modify (core plumbing, ruling R10): `core/dilla-core/src/client/wire.rs:157-190` (`decode_send_request` takes a 6th element, `previews [[url, title, description, image|null]]`, type 0 only), `core/dilla-core/src/client/messages.rs:1217-1272,2013` (`send_prepare` puts them in the envelope after `Envelope::validate`; the timeline view gains element 22, `previews`, from the stored envelope of a type 0), `core/dilla-core/src/client/wire.rs:345` (`TimelineView.previews`), `clients/desktop/dilla-client/src/state/messages.rs:364-409` (`decode_timeline` accepts 22; `TimelineItem.previews: Vec<LinkPreview>`), `clients/desktop/dilla-client/src/sync/mod.rs:2327` (`send_text` takes previews).
- Test: `features/preview/tests.rs` (against a local double: a `tokio` TLS listener with a test CA, and a fake resolver), `core/dilla-core/tests/client_body_limits.rs`, `clients/desktop/dilla-client/tests/messages.rs` (keep `receiver_never_fetches_link_preview`).

**Interfaces:**
- Produces, in `features::preview`:
  - Constants: `CONNECT_TIMEOUT = 3 s`, `FETCH_TIMEOUT = 8 s`, `MAX_HEAD_BYTES = 524_288`, `MAX_IMAGE_BYTES = 2_097_152`, `MAX_IMAGE_SIDE = 4096`, `MAX_REDIRECTS = 3`, `IN_FLIGHT = 2`, `CACHE_TTL = 600 s`, `USER_AGENT = "Mozilla/5.0 (compatible; LinkPreview/1.0)"`, `MAX_TITLE = 256`, `MAX_DESCRIPTION = 1024`, `MAX_PREVIEW_IMAGE = 16_384`.
  - `address.rs`: `pub fn public(ip: IpAddr) -> bool` over the Global Constraints' ranges, mapped, NAT64 (`64:ff9b::/96`) and 6to4 (`2002::/16`) forms judged by their embedded v4.
  - `host.rs`: `pub fn link_qualifies(url: &Url, own_host: &str) -> bool`: `https`; default port; a DNS name with at least two labels and a public suffix known to `psl`; not an IP literal; not `localhost`, `.local`, `.internal`, `.lan`, `.home.arpa`, `.onion`, `.test`, `.invalid`, `.example`; not `own_host`.
  - `#[async_trait] pub(crate) trait Resolve: Send + Sync { async fn lookup(&self, host: &str) -> io::Result<Vec<IpAddr>>; }`, the system one through `tokio::net::lookup_host`.
  - `pub(crate) async fn fetch(url: &Url, own_host: &str, r: &dyn Resolve, tls: &TlsRoots) -> Result<LinkPreview, Refused>`:
    - per hop: `link_qualifies`, then resolve; refuse if any address fails `public`;
    - build a `reqwest` client with `.no_proxy()`, `.redirect(Policy::none())`, `.resolve(host, first_checked_addr)`, no cookie store, and the two headers;
    - follow 3xx by hand;
    - read the body in chunks until `</head>` or 512 KiB;
    - parse; resolve `og:image` against the final page URL, then fetch it under the same rules;
    - `pub enum Refused { Address, Timeout, TooLarge, NotHtml, NoMetadata, Other }` feeds the counters.
  - `html.rs`: `pub fn head_meta(head: &[u8]) -> Meta` with `pub struct Meta { pub title: Option<String>, pub description: Option<String>, pub image: Option<String> }`. A hand-written scanner over `<meta property|name=… content=…>` and `<title>`, entity-decoded (ruling R8). `pub fn clean(s: &str, max: usize) -> String`: control, bidi and zero-width characters stripped, white space collapsed, cut at a character boundary.
  - `image.rs`: `pub fn preview_image(bytes: &[u8]) -> Option<Vec<u8>>`. Header dimensions checked ≤ 4096 before any decode, with `image::Limits`; first frame; fit 256; JPEG q 80, 70, 60, 50, 40, then 192 px and 128 px, until ≤ 16 384 B (ruling R9).
  - `pub struct LinkPreview { pub url: String, pub title: String, pub description: String, pub image: Option<Vec<u8>> }`, with a `Debug` that prints nothing of them.
  - `pub struct Previews` (`Client::previews()`): `pub fn enabled(&self) -> bool`, `pub fn set_enabled(&self, on: bool)` (device prefs, default off); `pub fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>>` (`None` pending, `Some(None)` no card); a memory cache of 10 minutes; at most 2 in flight; `pub fn counters(&self) -> PreviewCounters { made, refused_address, timeout, too_large, no_metadata }`.
- Produces, in core: `send_prepare`'s request `[type, reply_to, body, attachments, thread_id, previews]`; a 5- or 4-element request has none; previews on any type but 0 are `E_CORE_INPUT`; `Envelope::validate` keeps the limits.

- [ ] **Step 1: Write failing tests** in `tests.rs`:
  ```rust
  #[test] fn every_refused_range_is_refused() { /* one address per range in Global Constraints, plus ::ffff:10.0.0.1,
      64:ff9b::a00:1, 2002:a00:1:: -> !public; 1.1.1.1, 2606:4700::1111 -> public */ }
  #[test] fn hosts_that_never_qualify() { /* http, :8443, 192.0.2.1, [::1], localhost, a.local, a.internal, a.lan,
      x.home.arpa, x.onion, x.test, x.invalid, x.example, single label, the instance host, a.notasuffix */ }
  #[tokio::test] async fn any_private_answer_refuses_and_the_connect_uses_the_checked_address() {
      // resolver answers [public, 10.0.0.1] -> Refused::Address, the double saw no connection;
      // a resolver whose second lookup answers 127.0.0.1 -> the connection went to the first checked address only
  }
  #[tokio::test] async fn redirects_are_rechecked_and_capped() { /* -> https://127.0.0.1/ refused; 4 hops refused; url stays the written one */ }
  #[tokio::test] async fn limits_trip_quietly() { /* slow head > 8 s -> Timeout; 600 KiB without </head> reads 512 KiB then parses;
      text/plain -> NotHtml; no title and no description -> NoMetadata */ }
  #[test] fn a_lying_image_header_is_refused_before_decode() { /* PNG IHDR 60000x60000 -> None without allocating */ }
  #[test] fn the_image_shrinks_to_16_kib() { /* noisy 2000x1500 jpeg -> Some(b) with b.len() <= 16_384 and JPEG magic; metadata gone */ }
  #[test] fn parse_order_and_cleaning() { /* og:title > twitter:title > <title>; bidi stripped; 300-byte title cut at a char boundary <= 256 */ }
  #[tokio::test] async fn requests_carry_no_identity() { /* the double sees the UA above, Accept-Language en, no Cookie, no Referer */ }
  #[test] fn no_log_line_names_the_link() {}
  ```
  Core: `send_prepare_carries_previews_on_type_0_only` (type 1 with previews → `E_CORE_INPUT`; the timeline row's element 22 holds them).
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib features::preview --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement. Rustls only; the test double's CA is passed in through `TlsRoots`, never by turning verification off.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --locked`, then the WASI rebuild;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked`;
  - `cargo deny check licenses`.

  Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client core/dilla-core Cargo.lock`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task8.msg`, subject "desktop: the link-preview fetcher, checked against private addresses".

---

### Task 9: Link previews in the app — setting, draft card and message card

**Files:**
- Create: `clients/desktop/dilla-desktop-ui/src/components/attachments/link_card.rs`, `clients/desktop/dilla-desktop/src/screens/messages/previews.rs`, `clients/desktop/strings/previews.ts`.
- Modify: `dilla-desktop-ui/src/components/attachments/mod.rs`, `dilla-desktop/src/screens/dms/privacy.rs:241` (the **Link previews** switch, `privacy-link-previews`), `screens/composer.rs` (the draft card above the field, the settle timer, send with previews), `screens/timeline.rs` (the card under the body, beside the file cards), `screens/messages/row_menu.rs` (Open link, Copy link on the card), `clients/desktop/strings/en.ts`, `clients/desktop/design/tokens.ts` (`preview: { width: 432, image: 80, rule: 3 }`), then both generators.
- Test: `previews.rs` `#[cfg(test)]`, `dilla-desktop/tests/messages.rs`, `dilla-desktop/tests/user_settings.rs` (or `dms.rs`, where Privacy is tested).

**Interfaces:**
- Consumes (Task 8): `Client::previews()`, `link_qualifies`, `LinkPreview`, `TimelineItem.previews`; (Task 5): `Parsed`, `Tree`.
- Produces, in `screens::messages::previews`:
  - `pub fn preview_links(parsed: &Parsed, own_host: &str) -> Vec<String>`: the first two distinct bare `Tree::Link` hrefs equal to their text (what `safe_link` gives back unchanged), outside code and spoilers, that pass `link_qualifies`. `[text](url)` links never count.
  - `pub fn shown_previews<'a>(parsed: &Parsed, previews: &'a [LinkPreview]) -> Vec<&'a LinkPreview>`: a preview shows only while its `url` equals a bare link of the shown body outside spoilers (ruling R12). Its image is drawn only if `is_thumbnail_bytes`.
  - `pub const SETTLE: Duration = Duration::from_millis(600);`
- Composer:
  - With the setting on and not a Bot, `preview_links` runs on the draft 600 ms after typing stops, or at once on paste, and `want`s each link.
  - A ready card shows above the field with ×, which drops that link until the draft changes it.
  - Send takes only the ready, undismissed previews, never waits, and makes none for edits.
- Card: at most 432 px wide, `color::SURFACE_2`, a 3 px left rule in `HAIRLINE_2`, `radius::MD`. The host is in `text::SM` `FG_3`, the title in `text::MD` `FG_LINK` (2 lines) and the description in `FG_2` (3 lines). The image is 80 × 80 on the right (`rounded_picture`). It is one focusable link named "Link preview: {title}, {host}". A click opens the url through `safe_link` at once; right-click offers **Open link** and **Copy link**.
- Strings (`previews.ts`): `previews.setting` "Link previews"; `previews.settingHelp` the spec's copy verbatim; `previews.cardName` "Link preview: {title}, {host}"; `previews.dismiss` "Remove preview".

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn a_card_shows_only_for_a_bare_link_in_the_shown_body() {
      // body "see https://a.example.com/x" + preview url same -> shown; url not in body -> hidden;
      // body "[x](https://a.example.com/x)" -> hidden; body "||https://a.example.com/x||" -> hidden;
      // edited body without the link -> hidden; image bytes "GIF89a" -> drawn without an image
  }
  #[test] fn preview_links_takes_two_distinct_https_outside_code_and_spoilers() { /* http, code span, fence, spoiler, a third link skipped */ }
  ```
  Automation:
  - `link_previews_are_off_by_default_and_the_switch_says_why`;
  - `a_draft_card_appears_and_x_drops_it` (fake `Previews` seam);
  - `send_never_waits_for_a_pending_preview`;
  - `the_card_is_one_focusable_link_with_its_menu`.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --lib screens::messages::previews --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement and run both generators.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test messages --test dms --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-parity --test screen --locked`;
  - `node scripts/gen-gpui-strings.mjs --check` and `node scripts/gen-gpui-tokens.mjs --check`.

  Expected: PASS. Re-bless only the Privacy goldens that gained the row.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop-ui/src clients/desktop/dilla-desktop/src clients/desktop/dilla-desktop/tests clients/desktop/strings clients/desktop/design clients/desktop/parity/references`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task9.msg`, subject "desktop: link previews — the setting, the draft card and the message card".

---

### Task 10: Goldens and end-to-end client tests

**Files:**
- Modify: `clients/desktop/dilla-client/src/testing/spec.rs` (the server spec gains `emoji: Vec<EmojiSpec { name, pattern }>` with generated patterns; a message spec gains `previews`), `clients/desktop/dilla-desktop/src/fixture.rs`.
- Create: `clients/desktop/dilla-desktop/src/fixture/emoji.rs`.
- Create fixtures under `clients/desktop/parity/fixtures/`:
  - `reactions/picker.json`, `reactions/picker-search.json`, `reactions/picker-tone.json`, `reactions/custom-chip.json`;
  - `messages/shortcodes.json`, `messages/spoiler.json`, `messages/spoiler-revealed.json`, `messages/custom-emoji.json` (inline and both fallbacks), `messages/link-preview.json` (with and without image), `messages/link-preview-draft.json`;
  - `server-settings/emoji.json`, `server-settings/emoji-add.json`.
- Modify: `clients/desktop/dilla-desktop/tests/{reactions.rs,messages.rs,server_settings.rs}` (native shots through `dilla_parity::screen::assert_native_screen`), `clients/desktop/parity/tolerance.toml` (`[macos_screens."native/…"]` for `reactions-custom-chip`, `reactions-picker` (custom section), `messages-custom-emoji`, `messages-link-preview`, `server-settings-emoji` and `server-settings-emoji-add`, each with its measured score and the limit at twice that, in PR #268's comment form).
- Create: `clients/desktop/dilla-client/tests/emoji.rs`.
- Modify: `.github/workflows/desktop-gpui.yml` (`cargo test -p dilla-client --test emoji --locked -- --ignored` in the Linux client step).

**Interfaces:**
- Consumes: `dilla_client::testing::host::{Host, Person, community_with, second_device}`, `Client::emoji()`, `Client::previews()`.
- Produces the goldens `references/linux/native/<fixture>-2x.png` named after the fixtures above.

- [ ] **Step 1: Write failing tests.** Add the twelve native-shot tests (`native_reactions_picker`, …). In `tests/emoji.rs` (`#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]`):
  ```rust
  fn an_emoji_added_by_a_manager_shows_inline_and_as_a_reaction() // owner adds "party"; bob's catalog has it ready within 10 s;
      // bob sends "<:party:ID>" and reacts with it; alice sees one chip with n 1
  fn a_member_without_manage_server_is_refused() // EmojiError::Forbidden; nothing listed
  fn removal_falls_back_to_the_name() // owner removes; bob's message resolves to fallback Removed; cache row gone
  fn a_late_joiner_gets_the_catalog_from_a_snapshot() // carol joins after 3 adds; custom_emoji(c).len() == 3
  fn a_dm_shows_a_custom_token_as_its_name() // fallback Elsewhere
  fn recents_and_tone_follow_to_a_second_device() // sync on; picks and tone on device 1 appear on device 2
  fn a_sender_preview_reaches_the_receiver_without_a_fetch() // a local https double; alice (setting on) sends;
      // bob's item has one preview; the double saw exactly alice's two requests (page, image) and none after
  fn a_card_whose_url_is_not_in_the_body_is_not_shown() // a crafted envelope through the core seam
  ```
  Keep `receiver_never_fetches_link_preview` unchanged. Log check: as in `tests/avatars.rs`, `DILLA_EMOJI_E2E_IDS=<file>` collects every id, name and URL, and a grep of the run's output for each finds nothing.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test reactions --test messages --test server_settings --locked`. Expected: FAIL (missing goldens). After the WASI rebuild, run `DILLA_E2E_HOST_DATA_ROOT=/home/thim/.cache/dg/dw CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --test emoji --test messages --locked -- --ignored`. Expected: FAIL until the fixtures exist.
- [ ] **Step 3:** Implement the spec fields, `fixture/emoji.rs` and the fixtures. Bless with `DILLA_PARITY_BLESS=1` and look at every PNG: emoji on the baseline without reflow, the spoiler block with no glyph, the card's rule and image, no broken box.
- [ ] **Step 4:** Run both Step 2 commands, then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --tests --locked` and `node scripts/check-ci-workflow.mjs`. Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client/src/testing clients/desktop/dilla-client/tests/emoji.rs clients/desktop/dilla-desktop/src/fixture.rs clients/desktop/dilla-desktop/src/fixture/emoji.rs clients/desktop/dilla-desktop/tests clients/desktop/parity .github/workflows/desktop-gpui.yml`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task10.msg`, subject "desktop: goldens and end-to-end tests for emoji, spoilers and previews".

---

### Task 11: Docs, screenshots, versions and release notes

**Files:**
- Modify: `README.md`. Add "what works" rows for "Emoji and spoilers" (the picker, tones, recents, shortcodes, `||spoilers||`), "Custom server emoji" and "Link previews" (off by default; who fetches). In `:141`, "Link previews and custom emoji; files over 25 MB." becomes "Files over 25 MB.". In the Messages row (`:80`), say `[text](address)` links make no preview.
- Modify: `docs/user/getting-started.md` (§ Server settings `:144`: the Emoji section; § 4 The app: picking emoji, tones, shortcodes, spoilers and link previews with the setting's privacy sentence), `docs/user/screenshots/manifest.json` (new shots from Task 10's goldens), `docs/user/screenshots/*.png` (re-shot with `npm run docs:shots:desktop`), `scripts/docs-shots-desktop.mjs` (the new shots).
- Modify: `protocol/04-envelope-and-franking.md`, `protocol/07-versioning.md` and `protocol/09-http-api.md` (proofread against the code; the final row text).
- Modify: `clients/desktop/dilla-desktop/Cargo.toml:3` (`version = "0.2.0-alpha.42"`), `Cargo.lock`.
- Create: `docs/releases/server/0.5.0.md` and `docs/releases/desktop/0.2.0-alpha.42.md`, in the shape of `0.4.0.md` and `0.2.0-alpha.41.md`. Each ends with "Wire: 10" on its own line. The server notes say every desktop and the Bot must update; migration 00070; no rollback without a database restore; kind 3's caps (250 per server, 256 KiB each). The desktop notes give the summary and "Please check" items: pick with a tone, type `:smile:`, a spoiler, add a custom emoji, turn previews on and paste a link.
- Test: `npm run check:release-notes`, `npm run check:docs`, `npm run check:docs-shots`.

**Interfaces:** none new.

- [ ] **Step 1:** Run `npm run check:release-notes`. Expected: FAIL (the newest notes say Wire 9; the code says 10).
- [ ] **Step 2:** Write the docs, notes and version bump. The copy says what people can do. It says nothing about keys or groups, except one sentence: the server stores custom emoji encrypted and never sees a link. The preview section repeats the setting's sentence on IP addresses.
- [ ] **Step 3:** Run:
  - `npm run check:release-notes`, `npm run check:docs` and `npm run check:docs-shots`;
  - `df -h /home`;
  - `npm run ci:local`.

  Expected: all green. Then run `npm run target:cap`.
- [ ] **Step 4:** Commit:
  - `git add README.md docs/user scripts/docs-shots-desktop.mjs protocol/04-envelope-and-franking.md protocol/07-versioning.md protocol/09-http-api.md clients/desktop/dilla-desktop/Cargo.toml Cargo.lock docs/releases/server/0.5.0.md docs/releases/desktop/0.2.0-alpha.42.md`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/emoji-task11.msg`, subject "docs and release: emoji, custom server emoji, spoilers and link previews (server 0.5.0, desktop alpha.42, wire 10)".

---

## Spec coverage

| Spec section | Task |
|---|---|
| Decisions 1–5, wire 10, Bot on wire 10 | 1 |
| § 1 Emoji data (Unicode 15.1, CLDR, gemoji, licences) | 3 |
| § 1 Picker, tone (`emoji.tone`), recent (`emoji.recent`), custom section | 2 (keys), 4 (state, sync), 6 (UI) |
| § 2 Shortcodes, encoding to `<:name:id>` | 6 |
| § 3 Spoilers, summaries, copy | 5 |
| § 4 Stored form, pipeline | 1 (meta, aad), 4 (pipeline) |
| § 4 Protocol: kind 3, meta, snapshots, token, reaction body, fold by id, docs, vectors | 1, 2 |
| § 4 Server row, migration 00070, Bot and role panels | 1 |
| § 4 Core catalog, `custom_emoji`, fetch, cache, bad blobs | 2, 4 |
| § 4 UI: sizes, animation, fallback, Server settings › Emoji | 5, 6, 7 |
| § 5 Setting, qualifying links, timing, edits | 9 |
| § 5 Fetcher (addresses, redirects, limits, request, parsing, image) | 8 |
| § 5 Receivers' rule, card | 9 |
| Accessibility | 5, 6, 7, 9 (each names its accessible text) |
| Privacy and logging | 1, 4, 8, 10 (no-log tests) |
| Failure modes (hostile pages, removal, cap races) | 4, 8, 10 |
| Tests, goldens, docs, release | 1–10 tests, 10 goldens, 11 docs |

## Rulings

- **R1:** `app_asset_list_read` was created with `CHECK (kind IN (0, 1))`, and `CREATE TABLE IF NOT EXISTS` won't change it. `migrate_conn` drops and recreates it when its SQL lacks kind 3. Its rows only say which lists were read since the join, so the next read refills them. Completeness needs all three catalog lists.
- **R2:** Reactions fold by `reaction_key` (the token's id, else the body), through one SQL expression in the fold and the chip queries. The chip carries the group's earliest body, so a removed emoji still has a name to fall back to. Resolved chips show the catalog's name.
- **R3:** `emoji.recent` is stored as unpadded base64url of the CBOR list, because synced values are strings. Entries are distinct and move to the front, at most 32. Frequency isn't stored: answer 4's format holds no counts.
- **R4:** `emoji.tone` holds `"1"` to `"5"` (light to dark). A tombstone means no tone.
- **R5:** An emoji meta's mime is PNG or GIF only, as the spec's stored form says. A JPEG meta is `E_ASSET_META`.
- **R6:** Server settings › Emoji is listed only with Manage server, like Overview and GIFs. Other members see the catalog in the picker.
- **R7:** The public-suffix check uses the `psl` crate (MIT or Apache-2.0; its list is MPL-2.0, both allowed in `deny.toml`).
- **R8:** The page head is read by a small hand-written scanner, not an HTML crate. Only `<title>` and `<meta>` matter, and the input is hostile.
- **R9:** Preview images are JPEG. `image` 0.25 has no lossy WebP encoder.
- **R10:** The previews reach the core through a sixth `send_prepare` request element and a 22nd timeline element. Both are core–client shapes, not wire.
- **R11:** The data licences ship through `scripts/desktop-third-party.mjs`'s `STATIC_FILES`, the desktop's existing third-party bundle.
- **R12:** Receivers treat a link inside a spoiler as not shown, so a sender can't attach a visible card to hidden text.
