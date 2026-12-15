# Profile pictures and server icons Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (- [ ]) syntax for tracking.

**Goal:** Every person and every server gets a real, end-to-end encrypted picture (still or animated). It's shown everywhere an initials disc or rail tile is drawn today, and falls back to initials whenever a picture isn't usable.

**Architecture:** Each person uploads one sealed blob to a new user-scoped reference (`/v1/accounts/me/avatar`). Its key travels as a signed asset record of kind 2, sent with op 0 into the assets group of every community the person is in and as a new hidden DM envelope (type 9) into every DM group. Late joiners in a community fetch records on demand with ops 4 and 5. Server icons are a kind 1 community asset on the soundboard's existing machinery. Receivers accept a record only if the owner's server-clock reference list holds its blob and the signing device was valid at the reference's `created_ts`. The desktop decodes off the UI thread into an encrypted cache plus a byte-bounded LRU, and the shared `Avatar` component draws the picture clipped to its shape.

**Tech Stack:** Go (dillad, sqlc, SQLite and Postgres), Rust (dilla-core MLS core, dilla-client, GPUI desktop via gpui-pre 0.3.12, `image` 0.25 with png/jpeg/gif/webp), TypeScript vector generator (`packages/protocol-vectors`).

**Spec:** `docs/superpowers/specs/2026-12-15-avatars-and-server-icons-design.md` (builds on `docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md`).

**Assumption (versions):** the latest releases are server-v0.3.1 and desktop-v0.2.0-alpha.39. alpha.40 is reserved for the voice overlay release. This batch ships as **server 0.4.0** and **desktop 0.2.0-alpha.41**, both on wire 9. If alpha.40 hasn't been published when this merges, alpha.41 also carries the overlay. Its notes then say so.

## Global Constraints

- Wire version **9**, one wire only: `auth.WireVersion = 9`, `WIRE_VERSION: u64 = 9`, Bot `WireVersion = 9`. Server and desktop ship together.
- Unknown asset kinds are refused, never ignored. Kind 2 is refused on the community routes with `400 E_INVALID_REQUEST`.
- Accepted input: PNG, JPEG or WebP (still); GIF or animated WebP (animated). An APNG counts as a still (its first frame).
- Input cap: 10 MB before processing (`10_485_760` bytes).
- Decoded caps: at most 4096 × 4096 for a still and 1024 × 1024 for an animation. An animation has at most 300 frames and lasts at most 15 s (15 000 ms).
- Still output: 256 × 256, PNG, or JPEG when the JPEG is under half the PNG's size.
- Animated output: 128 × 128 GIF of at most 2 MB (`2_097_152` bytes), with frames dropped evenly until it fits, or refused. It also stores a 256 × 256 still of the first frame.
- Seal: AES-256-GCM over one blob holding both parts. The aad is `"dilla avatar v1"` for a person and `"dilla icon v1"` for a server. `meta` gives each part's offset and length.
- Kind 1 (server icon): `MaxBytes 3_145_728` (3 MB), `MaxCount 2`, `Manage: PermManageCommunity` (`1<<16`), `Audit: "community.icon"`.
- Kind 2 (avatar): user-authored. `community_id` is empty in the signature context and in the `asset_id` derivation.
- User references: at most two live per user, each at most 3 MB (`3_145_728`). They count against `blobs.quota_bytes_per_user` and the upload meter. A third upload is `409 E_ASSET_LIMIT`. A reference left unconfirmed is collected after `blobs.pending_ttl`.
- Read rule: `GET /v1/users/{user_id}/avatar[/{blob_id}]` is allowed to the owner, or to a requester who shares a live community or a DM with the owner. Everyone else, Bots included, gets `404`.
- Winner: the live reference with the newest instance `confirmed_ts` wins, then the newest `created_ts`, then the bytewise-greater `blob_id`. A record counts only while the owner's list holds its `blob_id`. `created_ms` never orders anything.
- Authority: the record's `uploader_device` is checked against `meta.user_id`'s device list as of the reference's `created_ts`. In a community assets group, `meta.user_id` must also hold a leaf in that group. A failing record is dropped and counted, and nothing is logged.
- Op 4 `records request`: `[kind = 2, [user_id ≤ 48]]`. Op 5 `records`: `[[record ≤ 48]]`. Both are class 5 and go through the existing 60-a-minute class-5 limiter.
- Answering op 4: the owner's own device answers at once. Others wait 0 to 5 s at random and send only if nobody has answered.
- Downloads: at most 4 at a time, with the existing backoff (5 s doubling to 600 s). A blob that fails to decrypt or decode is marked bad. It's never fetched again until a record names another blob.
- Logging: nothing logs image bytes, keys, nonces, blob ids, user ids, file names or paths, in Go or Rust, at any level.
- Reduce motion (Appearance › Motion or the OS, read as `cx.reduce_motion()`) always shows the first frame.
- Fallback: initials, never a broken-image box or an empty circle. A picture that's missing, still loading, undecryptable or bad draws exactly today's disc.
- Bots keep the rounded-square initials tile, and webhooks keep their server-fetched avatar. Neither changes.
- Builds: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg` before every cargo command, and `GOTMPDIR=/home/thim/.cache/dg` before every Go command. Run one cargo command at a time, with `--locked`. Never run `cargo clean`. Run `npm run target:cap` and `bash /home/thim/.cache/dg/prune-dg.sh` after each task.
- WASI rebuild after a core change and before Go or dillad-backed tests:
  1. `cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked`.
  2. `cp target/wasm32-wasip1/release/dilla_core_wasi.wasm internal/mlswasi/testdata/dilla_core_wasi.wasm`.
  3. `go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`.
- Generated files are never hand-edited: sqlc output (`pgdb/`, `sqlitedb/`), `protocol/vectors/*.json`, `dilla-desktop/src/strings.rs` and `dilla-desktop-ui/src/tokens.rs`. Run `sqlc generate`, `npm run vectors`, `node scripts/gen-gpui-strings.mjs` and `node scripts/gen-gpui-tokens.mjs` instead.
- Layout: no `px(<digit>)` under `dilla-desktop/src/screens/`. The guard is `no_window_coordinates_in_screens`, and `screens-px-baseline.txt` is never raised. New sizes are tokens.
- Git: run `git add <paths>`, then `git commit -s --only <paths> -F /home/thim/.cache/dg/avatars-task<N>.msg`. Every message ends with the trailers `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`.
- Plain single git commands only: no `&&` or `;` chains, no `git add -A`, no stash.
- Red until Task 9: `npm run check:release-notes`, and so `npm run ci:local`, stay red from Task 1 until Task 9 writes the `Wire: 9` notes. No push before Task 9.

## Review Focus

1. **Lying image headers on the receiving side.** Example: a GIF whose logical screen is 1 × 1 but one frame descriptor says 65 535 × 65 535, a frame count past 300, or a WebP `ANMF` flood. Caps and the meta's own size must refuse it from a header scan, before any decode allocation. Test: Task 4 `a_lying_gif_frame_is_refused_before_decode`.
2. **Ties and clock games in the winner.** Two devices confirm in the same server second, or a record carries a backdated or far-future `created_ms`. Every client must pick the same picture. Test: Task 1 `same_second_confirms_pick_one_winner_everywhere`.
3. **Foreign authorship through relays.** Cases: an op 5 relayed by Mallory carrying Alice's record into a community Alice isn't in; a record naming `user_id` Alice but signed by Bob's device; a forged op 1 remove; a type 9 in a community text group. Test: Task 3 `relayed_and_forged_records_change_nothing`.
4. **The read rule's edges.** Cases: the last shared community is deleted; a group-DM member is removed; the owner is deleted or disabled; the requester is a Bot; the owner has no picture. Each must be the same `404` body. Test: Task 2 `TestUserAvatarReadRuleEdges`.
5. **Stuck at the reference cap after a crash.** A stale pending reference from a crashed upload plus the live picture make every new upload `409` until garbage collection. The owner's devices must be able to clear it. Test: Task 5 `a_stale_pending_reference_is_cleared_before_upload`.

---

### Task 1: Wire 9, protocol documents, vectors and the core record types

**Files:**
- Modify: `internal/auth/session.go:1009` (`WireVersion = 9`), `internal/bot/client/models.go:9` (`WireVersion = 9`), `internal/api/compatibility.go` (the comment on `requireBotWire`), `core/dilla-core/src/lib.rs:37` (`WIRE_VERSION: u64 = 9`).
- Create: `internal/store/sqlite/schema/061_wire9.sql`, `internal/store/postgres/schema/061_wire9.sql`, `internal/store/sqlite/migrations/00068_wire9.sql`, `internal/store/postgres/migrations/00068_wire9.sql`. These copy `00063_wire8.sql`'s column swap with `CHECK (... IN (0, 2, 3, 4, 5, 6, 7, 8, 9))`, and their Down maps 9 to 8.
- Modify: `internal/api/envelope.go` (`EnvAvatarRecord uint8 = 9`; body limit `maxBodyAvatar = 1024`; shape: `reply_to` and `thread_id` null, no attachments or previews, body non-empty unpadded base64url), `internal/api/readable.go:267` (refuse type 9 like 7 and 8).
- Modify: `core/dilla-core/src/envelope/mod.rs` (`EnvelopeType::AvatarRecord = 9`, `MAX_BODY_AVATAR: usize = 1_024`, `upload_class` 1), `core/dilla-core/src/client/sync.rs:41` (`hidden_while_held` covers type 9), `core/dilla-core/src/client/fold.rs:585`, `core/dilla-core/src/client/bot_events.rs:97`.
- Create: `core/dilla-core/src/assets/picture.rs`.
- Modify: `core/dilla-core/src/assets/{mod.rs,meta.rs,record.rs}`.
- Modify: `protocol/07-versioning.md` (paragraph and row), `protocol/04-envelope-and-franking.md` (§ Asset envelope: kinds 1 and 2, the picture meta, ops 4 and 5, the kind-2 remove body; § History envelopes gains type 9), `protocol/01-groups.md` (assets group carries ops 4 and 5), `protocol/02-delivery-service.md` (class 5 covers ops 4 and 5), `protocol/06-backup-archive.md` (§ Section bodies: the `avatar.record` synced key), `protocol/vectors/README.md`.
- Modify: `packages/protocol-vectors/src/assets.ts`, `assets.test.ts`, `envelope.ts`, `envelope.test.ts`; then `npm run vectors` regenerates `protocol/vectors/{assets,envelope}.json`.
- Modify: `core/dilla-core/src/vectors/mod.rs` (`run_assets` checks the new cases).
- Test: `core/dilla-core/src/assets/picture.rs` `#[cfg(test)]`, `core/dilla-core/tests/vectors_native.rs`, `internal/store/wire9_migration_test.go` (Create, modelled on `assets_group_kind_migration_test.go`), `internal/api/envelope_test.go`, `internal/mlswasi/vectors_test.go` (golden update).

**Interfaces:**
- Produces, in `crate::assets` (`core/dilla-core/src/assets/picture.rs`, re-exported from `mod.rs`):
  - `pub const ASSET_KIND_ICON: u8 = 1; pub const ASSET_KIND_AVATAR: u8 = 2;`
  - `pub const AAD_AVATAR: &[u8] = b"dilla avatar v1"; pub const AAD_ICON: &[u8] = b"dilla icon v1";`
  - `pub const MAX_PICTURE_STORED: usize = 3_145_728;`, `pub const STILL_SIDE: u16 = 256;`, `pub const ANIMATED_SIDE: u16 = 128;`, `pub const MAX_RECORDS_REQUEST: usize = 48;`
  - `pub enum PictureMime { Png, Jpeg, Gif }` with `as_str()` returning `"image/png" | "image/jpeg" | "image/gif"` and `parse(&str) -> Option<Self>`.
  - `pub struct Part { pub offset: u32, pub len: u32 }`
  - `pub struct PictureMeta { pub mime: PictureMime, pub animated: bool, pub width: u16, pub height: u16, pub main: Part, pub still: Option<Part> }`
  - `pub struct AvatarMeta { pub user_id: [u8; 16], pub picture: PictureMeta }`
  - `AssetMeta` gains `Icon(PictureMeta)` and `Avatar(AvatarMeta)`. `AssetMeta::sound()` becomes `-> Option<&SoundMeta>`, and every caller is updated.
  - Meta wire formats:
    - Icon: `[mime, animated(bool), w, h, [off, len], [off, len] | null]`.
    - Avatar: `[user_id(bstr16), mime, animated, w, h, [off, len], [off, len] | null]`.
  - `PictureMeta::check(&self, size: u64) -> Result<(), AssetError>` (`E_ASSET_META`):
    - `animated == (mime == Gif)`;
    - `still.is_some() == animated`;
    - a still is at most 256 × 256, an animation at most 128 × 128, and neither side is 0;
    - the parts lie inside `size`, don't overlap, and none is empty.
  - `pub enum AssetScope { Community([u8; 16]), User }` with:
    - `pub fn signing_bytes_in(scope: &AssetScope, r: &AssetRecord) -> Vec<u8>`. `User` encodes an empty bstr in the community slot.
    - `pub fn derive_asset_id_in(scope: &AssetScope, blob_id: &[u8; 32]) -> [u8; 16]`. `User` hashes `"dilla asset id v1" || blob_id`.
    - `pub fn record_verifies_in(scope: &AssetScope, r: &AssetRecord, dsk_pub: &[u8; 32]) -> bool`.
    - The existing `signing_bytes`, `derive_asset_id` and `record_verifies` stay as the `Community` case.
  - `pub fn seal_picture(aad: &[u8], key: &[u8; 32], nonce: &[u8; 12], plain: &[u8]) -> Vec<u8>` and `pub fn open_picture(aad: &[u8], key: &[u8; 32], nonce: &[u8; 12], blob_id: &[u8; 32], size: u64, stored: &[u8]) -> Result<Vec<u8>, AssetError>`. The open follows `open_sound`'s checks.
  - `AssetOp` gains:
    - `RecordsRequest { kind: u8, users: Vec<[u8; 16]> }` (op 4): 1 to 48 distinct users, kind must be 2, otherwise `E_ASSET_STRUCTURE` or `E_ASSET_KIND`.
    - `Records { records: Vec<AssetRecord> }` (op 5): 1 to 48 records, all of kind 2.
  - `AssetOp::Remove` gains `user: Option<[u8; 16]>`. The body is `[asset_id, kind, user_id]` exactly when `kind == 2`, and `[asset_id, kind]` otherwise.
  - Pure rules:
    - `pub struct OwnerRef { pub blob_id: [u8; 32], pub created_ts: u64, pub confirmed_ts: u64 }`
    - `pub fn current_avatar(refs: &[OwnerRef]) -> Option<&OwnerRef>`. Only refs with `confirmed_ts > 0` count. It takes the max by `(confirmed_ts, created_ts, blob_id)`.
    - `pub fn record_counts(record: &AssetRecord, refs: &[OwnerRef]) -> bool`. True when `kind == 2` and the record's blob is the confirmed ref `current_avatar` picks.
    - `pub fn current_icon(refs: &[IconRef]) -> Option<[u8; 32]>`. `IconRef { blob_id, created_ts, confirmed: bool }`. The newest confirmed ref by `(created_ts, blob_id)` wins: the community list carries a confirmed flag, not a time.
- Produces, in `crate::envelope`: `EnvelopeType::AvatarRecord` (9). Its body is the unpadded base64url of `encode_op(&AssetOp::Add(..) | &AssetOp::Remove{..})`, kind 2 only.

- [ ] **Step 1: Write failing tests** in `picture.rs`:
  ```rust
  #[test] fn same_second_confirms_pick_one_winner_everywhere() {
      let a = OwnerRef { blob_id: [1; 32], created_ts: 100, confirmed_ts: 200 };
      let b = OwnerRef { blob_id: [2; 32], created_ts: 100, confirmed_ts: 200 };
      assert_eq!(current_avatar(&[a, b]).unwrap().blob_id, [2; 32]);
      assert_eq!(current_avatar(&[b, a]).unwrap().blob_id, [2; 32]);
      let pending = OwnerRef { blob_id: [9; 32], created_ts: 999, confirmed_ts: 0 };
      assert_eq!(current_avatar(&[a, pending]).unwrap().blob_id, [1; 32]);
  }
  #[test] fn created_ms_never_orders() { /* two records, created_ms 0 and u64::MAX/2; the winner follows the refs only */ }
  #[test] fn picture_meta_limits() {
      // still 256x256 png ok; 257 wide -> Meta; animated without still part -> Meta; gif with animated=false -> Meta;
      // overlapping parts -> Meta; part past size -> Meta; animated 129x128 -> Meta
  }
  #[test] fn avatar_scope_signs_an_empty_community() {
      // signing_bytes_in(&AssetScope::User, r)[..] contains 0x40 (empty bstr) right after the "dilla asset v1" text;
      // derive_asset_id_in(&User, b) == sha256(b"dilla asset id v1" || b)[..16]
  }
  #[test] fn op4_op5_bounds() {
      // RecordsRequest with 49 users -> Structure; with 0 -> Structure; kind 0 -> Kind; duplicate users -> Structure;
      // Records with a kind-0 record -> Kind; round trip of 48 users and 48 records
  }
  #[test] fn remove_body_carries_user_for_kind_2_only() { /* [id,2,user] decodes; [id,2] -> Structure; [id,0,user] -> Structure */ }
  #[test] fn pictures_open_only_under_their_aad() { /* seal_picture(AAD_AVATAR) does not open with AAD_ICON -> BlobOpen */ }
  ```
  Also add:
  - `TestWire9SessionMigration` (SQLite and Postgres): wire 9 is stored, and Down maps 9 to 8.
  - `TestEnvelopeAvatarRecordShape`: a type 9 with `reply_to` set, an attachment, or a body over 1 024 bytes is refused.
  - In TS, vector cases for each new form.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --lib assets --locked`. Expected: FAIL (unresolved `current_avatar`, `AssetScope`).
- [ ] **Step 3:** Implement the interfaces above.
  - `meta.rs` decodes kinds 1 and 2 instead of refusing them.
  - `record.rs`'s `decode_raw` grows ops 4 and 5 and the three-element kind-2 remove.
  - Bump the four wire constants and write the migrations.
  - Update `protocol/07` with one row: "Wire 9: profile pictures and server icons. Asset kinds 1 (icon) and 2 (avatar, user-authored, empty community in the signature), the picture meta, envelope ops 4 and 5 (class 5), the kind-2 remove body, envelope type 9 (a DM's avatar record), user avatar references and routes, the `avatar.record` synced key. Forced: older cores refuse kinds 1 and 2." Write the matching paragraphs in 01, 02, 04 and 06.
  - Extend `packages/protocol-vectors` with:
    - a kind-1 record and a kind-2 record with signatures;
    - each op: 1 for kind 2, 4 and 5;
    - a type-9 envelope;
    - a picture blob sealed under each aad;
    - rejects: kind 3, 49 users, a kind-2 remove without a user.
  - Run `npm run vectors`, then `GOTMPDIR=/home/thim/.cache/dg go test ./internal/mlswasi/ -run TestVectorSuiteGolden -update-golden` after the WASI rebuild. Read the golden diff: only asset and envelope lines are new.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --test vectors_native --locked`;
  - `GOTMPDIR=/home/thim/.cache/dg go test ./internal/store/ ./internal/api/ ./internal/auth/ ./internal/bot/client/ ./internal/mlswasi/ -run 'Wire9|Envelope|WireVersion|VectorSuite'`;
  - `npm run check:docs`.

  Expected: PASS, and `npm run vectors` leaves no diff.
- [ ] **Step 5:** Commit:
  - `git add internal/auth/session.go internal/bot/client/models.go internal/api/compatibility.go internal/api/envelope.go internal/api/envelope_test.go internal/api/readable.go internal/store/sqlite/schema/061_wire9.sql internal/store/postgres/schema/061_wire9.sql internal/store/sqlite/migrations/00068_wire9.sql internal/store/postgres/migrations/00068_wire9.sql internal/store/wire9_migration_test.go core/dilla-core/src protocol packages/protocol-vectors internal/mlswasi`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task1.msg`, with the subject "protocol: wire 9 — profile pictures and server icons".

---

### Task 2: dillad — user avatar references, the read rule, the icon kind, cleanup and notices

**Files:**
- Create: `internal/store/sqlite/schema/062_user_avatar_refs.sql`, `internal/store/postgres/schema/062_user_avatar_refs.sql`, `internal/store/sqlite/migrations/00069_user_avatar_refs.sql`, `internal/store/postgres/migrations/00069_user_avatar_refs.sql`.
  - The table is `user_avatar_refs(blob_id BLOB/bytea 32 REFERENCES blobs ON DELETE RESTRICT, user_id 16, uploader_device 16, size, created_at, confirmed_at NULL, PRIMARY KEY (user_id, blob_id))`.
  - It has indexes on `(confirmed_at) WHERE confirmed_at IS NULL` and on `blob_id`.
  - Down marks blobs it alone referenced as `unref_since`, as `00065`'s Down does.
- Modify: `internal/store/{sqlite,postgres}/queries/assets.sql`, adding:
  - `PutUserAvatarRef`, `CountUserAvatarRefs`, `GetUserAvatarRef`, `ConfirmUserAvatarRef` and `DeleteUserAvatarRef`;
  - `ListUserAvatarRefs` (confirmed only, by `confirmed_at, blob_id`) and `ListOwnUserAvatarRefs` (pending too);
  - `ListPendingUserAvatarRefs` and `ListUserAvatarRefsOfGoneUsers` (the user has `deleted_at` or `disabled_at` set);
  - `UsersShareCommunityOrDM` (`:one` COUNT, `LIMIT 1` union of two arms: a shared `members` row in a community with `deleted_at IS NULL`, and a shared `channel_members` row in a channel with `community_id IS NULL AND deleted_at IS NULL`).
- Modify: `internal/store/{sqlite,postgres}/queries/blobs.sql`. These queries gain a `user_avatar_refs` arm wherever they name `community_blob_refs`: `MarkBlobUnreferenced`, `ListCollectableBlobs`, `UserBlobBytes` (deleted accounts excluded), `UserReferencesBlob`, `CountBlobRefs` and `DeleteAllBlobRefs`.
- Then run `sqlc generate`.
- Modify: `internal/store/store.go` (a `UserAvatars` interface beside `CommunityAssets`, `:103`), `internal/store/{sqlite,postgres}/assets.go`, `internal/store/dump.go:134` (add `"user_avatar_refs"`).
- Create: `internal/api/avatars.go`.
- Modify: `internal/api/assets.go:35` (kind 1 row), `internal/blob/gc.go` (`expireReferences` sweeps pending and gone-user avatar refs after the community block at `:254-280`), `internal/dillad/routes.go:168`, `protocol/socket-routes.ts` (the list goes on the socket; the bodies, confirm and delete go in `HTTP_ONLY_ROUTES`), `protocol/09-http-api.md` (§ Server assets: the kind 1 row; § Accounts and devices: the new routes).
- Test: `internal/api/avatars_test.go` (Create), `internal/api/assets_test.go`, `internal/store/user_avatar_refs_test.go` (Create, a contract test on both backends), `internal/blob/gc_test.go`.

**Interfaces:**
- Consumes: `UploadMeter`, `StructureNotifier.Changed(ctx, cid)`, `refuseTombstoned`, `bytesPresent`, `enrolledSession` and `notFound`, all from `internal/api/assets.go` and `structurenotify.go`.
- Produces, in `internal/store`:
  - `type UserAvatarRef struct { BlobID [32]byte; UserID, UploaderDevice id.ID; Size, CreatedAt int64; ConfirmedAt *int64 }`.
  - `type UserAvatars interface`:
    - `PutUserAvatarRef(ctx, UserAvatarRef) (bool, error)`
    - `CountUserAvatarRefs(ctx, user id.ID) (int, error)`
    - `GetUserAvatarRef(ctx, user id.ID, blob [32]byte) (UserAvatarRef, error)`
    - `ConfirmUserAvatarRef(ctx, user id.ID, blob [32]byte, now int64) error`
    - `DeleteUserAvatarRef(ctx, user id.ID, blob [32]byte) error`
    - `ListUserAvatarRefs(ctx, user id.ID, withPending bool) ([]UserAvatarRef, error)`
    - `ListPendingUserAvatarRefs(ctx, before int64, limit int32) ([]UserAvatarRef, error)`
    - `ListUserAvatarRefsOfGoneUsers(ctx, limit int32) ([]UserAvatarRef, error)`
    - `UsersShareCommunityOrDM(ctx, a, b id.ID) (bool, error)`
- Produces, in `internal/api`:
  - `var userAvatarKind = assetKind{MaxBytes: 3_145_728, MaxCount: 2}`, separate from `assetKinds`, which gains `1: {MaxBytes: 3_145_728, MaxCount: 2, Manage: PermManageCommunity, Audit: "community.icon"}`.
  - `type UserAvatars struct` with `NewUserAvatars(repo store.Repository, bs *blob.Store, cfg config.Blobs, clk clock.Clock, log *slog.Logger) *UserAvatars`, `WithUploadMeter(*UploadMeter) *UserAvatars`, `WithNotifier(*StructureNotifier) *UserAvatars` and `Register(mux *server.Mux)`.
  - Routes:
    - `PUT /v1/accounts/me/avatar/{blob_id}` answers `201|200 [blob_id, size]`. Errors: 413 over 3 MB, `409 E_ASSET_LIMIT` at two live, 422 on a hash mismatch.
    - `POST /v1/accounts/me/avatar/{blob_id}/confirm` answers 204, then sends op 54.
    - `DELETE /v1/accounts/me/avatar/{blob_id}` answers 204, also when the reference is already gone, then sends op 54.
    - `GET /v1/users/{user_id}/avatar` (socket) answers `200 [[blob_id(bstr32), confirmed_ts(uint), created_ts(uint)]]`, sorted by `confirmed_ts` then `blob_id`. **For the owner only**, pending references are listed too, with `confirmed_ts` 0 (see Review Focus 5; controller ruling R1).
    - `GET|HEAD /v1/users/{user_id}/avatar/{blob_id}` answers `200` or `206` with `Range`.
  - `func mayReadAvatar(ctx context.Context, repo store.Repository, requester, owner id.ID) error`. The owner always passes. A Bot account (`user.Kind == 1`), or a requester who doesn't pass `UsersShareCommunityOrDM`, gets `server.Errorf(server.CodeNotFound, "no such object")`. An owner whose `deleted_at` or `disabled_at` is set gets the same `404`.
  - Notices: after a commit of confirm or delete, `notify.Changed(afterCommit(r), cid)` runs for every community `ListCommunitiesForUser(owner)` returns. DMs get no notice.

- [ ] **Step 1: Write failing tests** (`avatars_test.go`, following `assets_test.go`'s harness):
  ```go
  func TestUserAvatarPutConfirmListGet(t *testing.T)   // PUT 201, list empty for a co-member until confirm, then [[blob, ts, ts]]; GET bytes equal
  func TestUserAvatarReadRuleSharesCommunity(t *testing.T) // co-member reads list and bytes: 200
  func TestUserAvatarReadRuleSharesDM(t *testing.T)        // only a 1:1 DM shared: 200
  func TestUserAvatarReadRuleEdges(t *testing.T) {
      // table: shares nothing; last shared community deleted; removed from the only group DM; owner deleted;
      // owner disabled; requester is a Bot; owner has no picture. Each GET list and GET blob: status 404 and
      // the identical body bytes as the "shares nothing" case.
  }
  func TestUserAvatarOwnerListShowsPending(t *testing.T) // owner sees confirmed_ts 0 row; co-member does not
  func TestUserAvatarCaps(t *testing.T) // Content-Length 3_145_729 -> 413 unread; third live -> 409 E_ASSET_LIMIT;
                                         // quota counted (UserBlobBytes includes it); racing two PUTs at count 1 -> one 409
  func TestUserAvatarChangeNotifiesSharedCommunities(t *testing.T) // confirm and delete: op 54 for each shared community
                                         // to its members; a DM-only contact and a stranger get no frame
  func TestUserAvatarLogsNoIds(t *testing.T) // capture slog; no hex of user, device or blob id in any record
  func TestAssetKindIcon(t *testing.T) // kind 1: PUT without PermManageCommunity 403; 3 MB cap; MaxCount 2;
                                       // delete by a manager writes audit "community.icon"
  func TestCommunityAssetRoutesRefuseKind2(t *testing.T) // ?kind=2 on PUT and list: 400 E_INVALID_REQUEST
  ```
  Also add:
  - `TestUserAvatarRefs` (the store contract on both backends);
  - in `gc_test.go`: `TestSweeperExpiresPendingAvatarRefs`, `TestSweeperDropsGoneUsersAvatarRefs` and `TestSweeperDropsDeletedCommunityIcon`. In each, the blob is unlinked only after `gc_grace`.
- [ ] **Step 2:** Run `GOTMPDIR=/home/thim/.cache/dg go test ./internal/api/ ./internal/store/... ./internal/blob/ -run 'UserAvatar|AssetKindIcon|RefuseKind2|Sweeper.*(Avatar|Icon)'`. Expected: FAIL (undefined `NewUserAvatars`).
- [ ] **Step 3:** Implement.
  - `avatars.go` mirrors `Assets.put`: the same deadline, Content-Type, tombstone, quota, meter and two-phase count check. It takes a new per-user lock, `LockUserAvatars(ctx, user)` (add it to the store beside `LockCommunity`; the repo has no user lock today), and then the blob lock.
  - `fail` logs the route and code only.
  - Register the routes in `routes.go` beside `NewAssets`.
  - Add the kind 1 row and the protocol/09 text.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `GOTMPDIR=/home/thim/.cache/dg go test ./internal/...`;
  - `node scripts/check-socket-routes.mjs`;
  - `sqlc diff`.

  Expected: PASS and no diff.
- [ ] **Step 5:** Commit:
  - `git add internal/store internal/api/avatars.go internal/api/avatars_test.go internal/api/assets.go internal/api/assets_test.go internal/blob internal/dillad/routes.go protocol/socket-routes.ts protocol/09-http-api.md`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task2.msg`, with the subject "dillad: user avatar references, the shared-place read rule and the server icon kind".

---

### Task 3: Core — receiving, judging and sending avatar and icon records

**Files:**
- Create: `core/dilla-core/src/client/avatars.rs`.
- Modify: `core/dilla-core/src/client/mod.rs` (the module, and its schema in the store's create list beside `ASSETS_SCHEMA`), `core/dilla-core/src/client/assets.rs`, `core/dilla-core/src/client/assets/snapshot.rs`, `core/dilla-core/src/client/sync.rs` (type 9 in a text group), `core/dilla-core/src/client/messages.rs` (`send_prepare` admits type 9 only in a DM group, as type 8), `core/dilla-core/src/client/account_record.rs:881` (`"avatar.record"` in `SYNCED_SETTINGS`).
- Test: `core/dilla-core/tests/client_avatars.rs` (Create), `core/dilla-core/tests/client_assets.rs`, `core/dilla-core/tests/client_assets_snapshot.rs`.

**Interfaces:**
- Consumes (Task 1): `AssetScope`, `PictureMeta`, `AvatarMeta`, `OwnerRef`, `current_avatar`, `record_counts`, `current_icon`, `AssetOp::{RecordsRequest, Records}`, `seal_picture` and `EnvelopeType::AvatarRecord`.
- Changes, in `client/assets.rs`:
  - `key_verdict` takes `scope: &AssetScope` in place of `community`.
  - `pub fn asset_refs_ingest(&mut self, community: &[u8; 16], kind: u8, refs_body: &[u8], now_ms: u64)`. Its delete and drop are scoped to `kind`. Completeness covers kinds 0 and 1.
  - `pub fn asset_send_remove(&mut self, community: &[u8; 16], asset_id: &[u8; 16], kind: u8)`.
  - `assets_catalog` lists kind 0 only.
  - Kind-2 records arriving in op 0, 1, 4 or 5 go to `avatars.rs` and never to the catalog.
- Produces, on `ClientCore` (`avatars.rs`):
  - `pub fn asset_prepare_icon(&mut self, community: &[u8; 16], plain: &[u8], meta: &PictureMeta) -> Result<Vec<u8>, ClientError>` returns `[asset_id, blob_id, stored]`. It uses the asset outbox, `asset_send_add` and `asset_send_confirm` unchanged.
  - `pub fn icon_of(&self, community: &[u8; 16]) -> Result<Option<Vec<u8>>, ClientError>` returns `[blob_id, key, nonce, size, meta_cbor]` for `current_icon` over the stored kind-1 refs.
  - `pub fn avatar_prepare(&mut self, plain: &[u8], meta: &PictureMeta) -> Result<Vec<u8>, ClientError>` returns `[asset_id, blob_id, stored]`. It keeps an unsent signed kind-2 record in `app_avatar_outbox`.
  - `pub fn avatar_confirmed(&mut self, blob_id: &[u8; 32], confirmed_ts: u64) -> Result<(), ClientError>` makes that outbox record this device's current own record.
  - `pub fn avatar_cleared(&mut self) -> Result<(), ClientError>` drops the own record and queues a remove for every place.
  - `pub fn avatar_send(&mut self, community: &[u8; 16], send: AvatarSend) -> Result<Option<Vec<u8>>, ClientError>` returns `[group_id, upload_body]`, or `None` when there's nothing to send. `pub enum AvatarSend { Current, Remove, Records(Vec<[u8; 16]>), Request(Vec<[u8; 16]>) }`.
  - `pub fn avatar_dm_request(&self) -> Result<Option<Vec<u8>>, ClientError>` returns the `send_prepare` request of a type 9 carrying op 0 for the current record, or op 1 after a clear.
  - `pub fn avatar_pending_places(&self, places: &[[u8; 16]]) -> Result<Vec<[u8; 16]>, ClientError>` and `pub fn avatar_delivered(&mut self, place: &[u8; 16], blob_id: Option<&[u8; 32]>) -> Result<(), ClientError>`. A place is a community id or a DM group id. `None` records a delivered remove.
  - `pub fn avatar_refs_ingest(&mut self, user: &[u8; 16], list_body: &[u8]) -> Result<Vec<u8>, ClientError>` re-judges held and parked records against the list and answers `[changed(bool), needs_history(bool)]`.
  - `pub fn avatar_history_ingest(&mut self, user: &[u8; 16], history_body: &[u8]) -> Result<Vec<u8>, ClientError>`, through `trust::asset_history`.
  - `pub fn avatar_of(&self, user: &[u8; 16]) -> Result<Option<Vec<u8>>, ClientError>` returns `[blob_id, key, nonce, size, meta_cbor]`. Only a record that counts (`record_counts`) is returned.
  - `pub fn avatar_take_changes(&mut self) -> Result<Vec<u8>, ClientError>` returns `[changed_users, needs_list_users, needs_history_users, [[community, seq, [user…]]] requests, answered_users]` and clears them.
  - `pub fn avatar_own_export(&self) -> Result<Option<String>, ClientError>` returns the base64url of the signed own record, as the `avatar.record` value (at most 1 024 bytes). `pub fn avatar_own_restore(&mut self, value: &str) -> Result<(), ClientError>` checks that the record is kind 2, names this account and verifies under one of this account's devices.
- Tables, additive with no schema bump:
  - `app_avatar_refs(user_id, blob_id, created_ts, confirmed_ts)`;
  - `app_avatar_records(user_id PK, record_cbor, blob_id)`;
  - `app_avatar_parked(user_id, sender_device, record_cbor, waiting)`, at most 1 per (user, sender) and 4 096 in all;
  - `app_avatar_outbox(blob_id PK, record_cbor, confirmed_ts)`;
  - `app_avatar_delivered(place_id PK, blob_id NULL)`.
- Receive rules (in order, dropping and counting `asset_dropped` on any failure):
  1. Kind 2 only. `asset_id == derive_asset_id_in(&User, blob_id)`.
  2. In an assets group, `meta.user_id` holds a leaf in that group (`trust::member_devices`). An op 0 must come from `uploader_device`. An op 5 may come from any member.
  3. A type 9 is valid only in a DM group (no community). The MLS sender's user must be `meta.user_id` (or the remove's `user`), and its device the `uploader_device`. A type 9 in a community group is refused, as a class lie is.
  4. The signature verifies by `key_verdict(&AssetScope::User, ..)` at the owner list's `created_ts` for that blob.
  5. Without the owner's list, the record is parked and the user goes into `needs_list_users`. Without the history, it's parked and the user goes into `needs_history_users`.
  6. It's kept only when `record_counts`. An op 1 or a type-9 remove only puts the user into `needs_list_users`.

- [ ] **Step 1: Write failing tests** in `client_avatars.rs`, using the two-device harness of `client_assets.rs`:
  ```rust
  #[test] fn an_add_in_the_assets_group_is_shown_once_the_list_holds_it() {
      // alice sends AvatarSend::Current; bob applies; avatar_take_changes -> needs_list [alice];
      // ingest list [[blob, 200, 100]] -> changed true; avatar_of(alice) == Some([blob, key, nonce, size, meta])
  }
  #[test] fn relayed_and_forged_records_change_nothing() {
      // (a) mallory relays alice's record by op 5 into a community alice is not in -> avatar_of(alice) None, dropped +1
      // (b) record user_id = alice signed by bob's device -> dropped
      // (c) forged op 1 from mallory for alice -> needs_list [alice]; re-ingest of the unchanged list keeps the picture
      // (d) a type-9 record in a community text group -> not stored, timeline shows nothing for it
  }
  #[test] fn the_newest_confirmed_wins_and_the_old_blob_stops_counting() { /* two refs; avatar_of follows current_avatar */ }
  #[test] fn a_revoked_device_record_stands_by_its_reference_time() { /* revoked_at > created_ts -> valid; <= -> dropped */ }
  #[test] fn a_dm_record_arrives_as_type_9_and_is_never_shown() { /* send_prepare via avatar_dm_request in a DM; bob's
      timeline has no row; avatar_of(alice) set after list ingest; in a community group send_prepare refuses it */ }
  #[test] fn requests_and_answers() { /* bob sends Request([alice]); alice's take_changes lists the request;
      AvatarSend::Records([alice]) from carol answers; bob sees answered_users [alice]; 49 users -> E_CORE_INPUT */ }
  #[test] fn pending_places_cover_crash_resend() { /* avatar_confirmed then no delivery: pending_places([c1, dm1]) ==
      [c1, dm1]; after avatar_delivered(c1, Some(blob)) only [dm1]; a new blob makes both pending again */ }
  #[test] fn own_record_restores_on_a_new_device() { /* export on device 1, restore on device 2 -> avatar_of(me) after
      list ingest; a record of another account -> E_CORE_INPUT */ }
  ```
  In `client_assets_snapshot.rs`, add `a_snapshot_carries_the_icon_and_never_an_avatar`: kind 1 is carried, and a held kind-2 record is absent from op 2.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --test client_avatars --test client_assets --test client_assets_snapshot --locked`. Expected: FAIL (no `avatar_send`).
- [ ] **Step 3:** Implement `avatars.rs` with the rules above, and route kind 2 out of `apply_row` (`assets.rs:717`). The record's `Debug` stays redacted.
- [ ] **Step 4:** Run, then do the WASI rebuild:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-core --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked` (the new `asset_refs_ingest` and `asset_send_remove` arguments compile through `features/soundboard`).

  Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add core/dilla-core clients/desktop/dilla-client/src/features/soundboard`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task3.msg`, with the subject "core: avatar and server icon records, in assets groups and DMs".

---

### Task 4: Client image pipeline, picture cache and decoded LRU

**Files:**
- Create: `clients/desktop/dilla-client/src/features/avatars/mod.rs` (module skeleton and public types only), `features/avatars/image.rs`, `features/avatars/cache.rs`.
- Modify: `clients/desktop/dilla-client/src/features/mod.rs`, `clients/desktop/dilla-client/src/features/attachments.rs` (make `gif_frames`, `png_frames` and `webp_frames` `pub(crate)`), `clients/desktop/dilla-client/src/client.rs:681` (open `ImageCache` on the same side connection as `ClipStore`).
- Test: `#[cfg(test)]` in `image.rs` and `cache.rs`. The test pictures are generated in code (`image::RgbaImage::from_fn`, `GifEncoder`): no binary fixtures.

**Interfaces:**
- Produces, in `dilla_client::features::avatars`:
  - Constants:
    - `pub const MAX_INPUT_BYTES: usize = 10_485_760;`
    - `pub const MAX_STILL_SIDE: u32 = 4096;` and `pub const MAX_ANIMATED_SIDE: u32 = 1024;`
    - `pub const MAX_FRAMES: usize = 300;` and `pub const MAX_DURATION: Duration = Duration::from_millis(15_000);`
    - `pub const STILL_OUT: u32 = 256;` and `pub const ANIMATED_OUT: u32 = 128;`
    - `pub const MAX_ANIMATED_BYTES: usize = 2_097_152;` and `pub const MAX_STORED: u64 = 3_145_728;`
  - `pub struct Crop { pub x: u32, pub y: u32, pub side: u32 }`, a square in source pixels.
  - `pub enum PictureRefused { Format, TooLarge, TooManyPixels, TooManyFrames, TooLong, AnimatedTooLarge, Undecodable }` with `pub fn key(self) -> &'static str`, which maps each variant to the strings of Task 7.
  - `pub struct Probe { pub w: u32, pub h: u32, pub animated: bool, pub frames: usize, pub duration: Duration }`
  - `pub fn probe(bytes: &[u8]) -> Result<Probe, PictureRefused>`, from headers only (`gif_frames`, plus a GIF graphic-control delay sum, `webp_frames` with the `ANMF` durations, and `ImageReader::into_dimensions`).
  - `pub struct Processed { pub plain: Vec<u8>, pub meta: dilla_core::assets::PictureMeta }`
  - `pub fn process(bytes: &[u8], crop: Crop) -> Result<Processed, PictureRefused>`
  - `pub struct RgbaFrame { pub w: u32, pub h: u32, pub rgba: Arc<[u8]> }`
  - `pub struct Picture { pub still: RgbaFrame, pub frames: Option<Arc<[(RgbaFrame, Duration)]>> }` with `fn bytes(&self) -> usize`.
  - `pub fn decode_stored(plain: &[u8], meta: &PictureMeta) -> Result<Picture, PictureRefused>`. It re-runs `probe` on each part and requires the header size to equal `meta.width × meta.height` (the still part: at most 256 × 256) before any `decode()`. It sets `image::Limits` with `max_alloc` equal to the cap-implied size.
  - `cache.rs`:
    - `pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS avatar_images (blob_id BLOB PRIMARY KEY, plain BLOB, bad INTEGER NOT NULL DEFAULT 0)";`
    - `pub struct ImageCache` with `open(Connection) -> Result<Self, ImageCacheError>`, `memory() -> Self`, `get(&self, blob: &[u8; 32]) -> Cached`, `put(&self, blob, plain: &[u8])`, `mark_bad(&self, blob)` and `retain(&self, named: &HashSet<[u8; 32]>)`. `pub enum Cached { Absent, Bad, Plain(Vec<u8>) }`.
    - `pub struct DecodedLru` with `pub const DECODED_BUDGET: usize = 64 * 1024 * 1024`, `get(&mut self, blob) -> Option<Arc<Picture>>` and `insert(&mut self, blob, Arc<Picture>)`. It evicts least-recently-used entries by `Picture::bytes`.
- Algorithm for `process` (not fixed by the signature):
  1. Run `probe` and refuse on caps. Decode with limits. Crop.
  2. For a still: resize to 256 with `Lanczos3`, then encode PNG and JPEG (q 85). Keep the JPEG only if `jpeg.len() * 2 < png.len()`.
  3. For an animation: resize every frame to 128, then GIF-encode with infinite repeat. While the result is over 2 MB, keep every `k`-th frame for `k = 2, 3, …`, adding each dropped delay to the kept frame before it. If `k` exceeds the frame count, the answer is `AnimatedTooLarge`.
  4. Add the 256 still of the first frame as PNG or JPEG under the same rule.
  5. Lay the parts out as `[main][still]` and fill `PictureMeta`.

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn a_lying_gif_frame_is_refused_before_decode() {
      // GIF89a, screen 1x1, one image descriptor 65535x65535 -> probe Err(TooManyPixels); decode_stored with
      // meta 128x128 -> Err(Undecodable or TooManyPixels) and no allocation over 128*128*4*300 (assert via Limits path)
  }
  #[test] fn caps_on_input() {
      // 10_485_761 bytes -> TooLarge; 4097x1 png -> TooManyPixels; 1025x1025 gif 2 frames -> TooManyPixels;
      // 301 frames -> TooManyFrames; 16 s of delays -> TooLong; a text file -> Format
  }
  #[test] fn a_still_becomes_256_square() { /* 1000x600 png, crop {200,0,600} -> meta 256x256, still None, mime Png or Jpeg */ }
  #[test] fn jpeg_only_when_under_half() { /* flat colour -> Png; noise photo -> Jpeg */ }
  #[test] fn an_animation_becomes_128_gif_with_a_256_first_frame_still() {
      // 40-frame 300x300 gif -> mime Gif, 128x128, still Some(part), decode_stored -> frames.len() == 40, still 256x256
  }
  #[test] fn frames_drop_evenly_until_2mb() { /* noisy 300-frame 1024 gif -> plain main part <= 2_097_152; frame
      count < 300; total duration preserved within 1 frame delay */ }
  #[test] fn animated_webp_is_accepted() { /* encode a 2-frame animated webp header by hand, probe animated true */ }
  #[test] fn cache_marks_bad_and_retains() { /* put, mark_bad -> Cached::Bad; retain(empty) -> Absent */ }
  #[test] fn lru_evicts_by_bytes() { /* budget exceeded by three 256x256 stills worth 64 MiB/... -> oldest gone */ }
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib features::avatars --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement as specified. Every function is pure apart from the cache's database work, so the caller runs them on a blocking thread.
- [ ] **Step 4:** Run the Step 2 command, then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo clippy -p dilla-client --tests --locked -- -D warnings`. Expected: PASS and clean.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client/src/features/avatars clients/desktop/dilla-client/src/features/mod.rs clients/desktop/dilla-client/src/features/attachments.rs clients/desktop/dilla-client/src/client.rs`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task4.msg`, with the subject "desktop: picture processing, the encrypted picture cache and the decoded LRU".

---

### Task 5: Client runtime — delivery, fetching, requests, backup and recovery

**Files:**
- Create: `clients/desktop/dilla-client/src/features/avatars/runtime.rs`, `features/avatars/fetch.rs`, `features/avatars/tests.rs`, `clients/desktop/dilla-client/src/state/avatars.rs`.
- Modify:
  - `clients/desktop/dilla-client/src/state/mod.rs` (`pub avatars: avatars::AvatarState`);
  - `clients/desktop/dilla-client/src/http/routes.rs` (new entries; see below);
  - `clients/desktop/dilla-client/src/sync/api.rs` (methods beside `put_asset`, `:759`);
  - `clients/desktop/dilla-client/src/features/soundboard/mod.rs` (`reconcile` also ingests `?kind=1`, and `on_community_changed` also wakes the avatar runtime);
  - `clients/desktop/dilla-client/src/features/dms.rs` (after `open_group`, send pending type 9);
  - `clients/desktop/dilla-client/src/features/sync.rs` (`avatar.record` is recorded on change and restored on apply);
  - `clients/desktop/dilla-client/src/client.rs` (`Runtime` in `Inner`, an `on_ready` hook).
- Test: `features/avatars/tests.rs` (pure and seam tests).

**Interfaces:**
- Consumes (Task 3): `avatar_send`, `avatar_dm_request`, `avatar_pending_places`, `avatar_delivered`, `avatar_refs_ingest`, `avatar_history_ingest`, `avatar_of`, `avatar_take_changes`, `avatar_own_export`, `avatar_own_restore`, `asset_prepare_icon`, `icon_of`. Consumes (Task 4): `process`, `decode_stored`, `ImageCache`, `DecodedLru`.
- Produces, in `http/routes.rs`:
  - `PutAvatar` (PUT `/v1/accounts/me/avatar/{blob_id}`, `Http`, `[200, 201]`);
  - `ConfirmAvatar` (POST `…/confirm`, `[204]`) and `DeleteAvatar` (DELETE, `[204, 404]`);
  - `ListAvatar` (GET `/v1/users/{user_id}/avatar`, `Socket`) and `GetAvatar` (GET `/v1/users/{user_id}/avatar/{blob_id}`, `Http`, `[200, 404]`);
  - `PutIcon` (PUT `/v1/communities/{community_id}/assets/{blob_id}?kind=1`) and `ListIcons` (GET `…/assets?kind=1`, `Socket`).

  `sync/api.rs` gains the matching `put_avatar`, `confirm_avatar`, `delete_avatar`, `list_avatar`, `get_avatar(user, blob, cap)`, `put_icon` and `list_icons`.
- Produces, in `state::avatars`:
  - `pub struct AvatarState { pub users: HashMap<UserId, PictureRef>, pub icons: HashMap<CommunityId, PictureRef>, pub own: OwnPicture }`
  - `pub struct PictureRef { pub blob: [u8; 32], pub animated: bool, pub ready: bool }`
  - `pub enum OwnPicture { None, Saving(SaveStep), Failed(&'static str), Set(PictureRef) }` with `pub enum SaveStep { Processing, Uploading, Sending }`.
- Produces, in `features::avatars`:
  - `pub struct Avatars` (`Client::avatars()`), with:
    - `pub fn want(&self, target: AvatarTarget, priority: FetchPriority)`, which is idempotent and coalesced;
    - `pub fn picture(&self, blob: &[u8; 32]) -> Option<Arc<Picture>>`, an LRU hit or nothing (a miss queues a decode);
    - `pub fn set_own(&self, src: Vec<u8>, crop: Crop) -> oneshot::Receiver<Result<(), AvatarError>>` and `pub fn remove_own(&self) -> oneshot::Receiver<Result<(), AvatarError>>`;
    - `pub fn set_icon(&self, community: CommunityId, src: Vec<u8>, crop: Crop) -> oneshot::Receiver<Result<(), AvatarError>>` and `pub fn remove_icon(&self, community: CommunityId) -> oneshot::Receiver<Result<(), AvatarError>>`.
  - `pub enum AvatarTarget { User(UserId), Community(CommunityId) }` and `pub enum FetchPriority { Own, Call, Visible }` (in that order).
  - `pub enum AvatarError { Offline, Refused(PictureRefused), Limit, TooLarge, Forbidden, Failed }` with `fn key(&self) -> &'static str`.
  - `fetch.rs`:
    - `pub const MAX_PICTURE_DOWNLOADS: usize = 4;`
    - `pub(crate) fn fetch_plan(wants: &[(AvatarTarget, FetchPriority, [u8; 32])], held: &HashSet<[u8; 32]>, bad: &HashSet<[u8; 32]>, in_flight: &HashSet<[u8; 32]>, backoff: &HashMap<[u8; 32], Instant>, now: Instant) -> Vec<(AvatarTarget, [u8; 32])>`. The result is sorted by priority, then by the newest `want`. In flight and result together never exceed 4.
    - `#[async_trait] pub(crate) trait PictureFetch: Send + Sync { async fn get(&self, target: AvatarTarget, blob: [u8; 32], cap: u64) -> Result<Option<Vec<u8>>, ApiError>; }`, using the soundboard's `AssetFetch` pattern.
    - `pub(crate) fn answer_delay(own: bool, rng: &mut impl Rng) -> Duration`. It's zero when `own`, and uniform over 0 to 5 s otherwise.
- Flows (one line each):
  - **Set:** check `state.connection` and refuse with `Offline` before processing. Then:
    1. `process` on a blocking thread;
    2. `avatar_prepare`;
    3. `put_avatar`; on `409` once, `list_avatar(me)` and delete own-listed pending blobs that aren't the outbox's, then retry;
    4. `confirm_avatar`;
    5. `avatar_confirmed`;
    6. for each community, `avatar_send(c, Current)`, then post it;
    7. for each DM group, `avatar_dm_request` through `send_with_trust_retry`;
    8. `avatar_delivered` per place;
    9. `delete_avatar` of the old blob;
    10. `sync_setting_record("avatar.record", export)`.
  - **Remove:**
    1. `delete_avatar`;
    2. `avatar_cleared`;
    3. send `Remove` to every place;
    4. tombstone `avatar.record`.
  - **Start, and every `on_ready`:** call `avatar_pending_places` over the communities and DM groups, and resend to each one listed (crash recovery). Restore `avatar.record` when no own record is held, then `list_avatar(me)`.
  - **Want:**
    - With no record held, send op 4 into a shared community's assets group (the selected community first). Requests are batched to at most 48 users, at most once per user every 60 s.
    - With a record and no list read in this session, `list_avatar`.
    - With the list and the record, plan a fetch: `get_avatar`, `open_picture` (`AAD_AVATAR` or `AAD_ICON`), `decode_stored`, then cache and LRU.
    - A failure at open or decode calls `mark_bad`.
  - **After each `group_apply`:** call `avatar_take_changes`.
    - `needs_list` triggers `list_avatar`, and `needs_history` triggers the device-list history.
    - Each request is answered after `answer_delay`, unless `answered_users` covers it first.
    - `changed` republishes `AvatarState`.
  - **Op 54 for community `c`:** at most once per 2 s per community, re-read the lists of wanted users who are members of `c`, and the icon list.
  - **Housekeeping:** `ImageCache::retain` keeps only the blobs `AvatarState` names.

- [ ] **Step 1: Write failing tests** in `tests.rs`:
  ```rust
  #[test] fn fetch_plan_puts_own_first_and_caps_at_four() { /* 6 wants Visible + 1 Own -> first is Own, len 4 */ }
  #[test] fn bad_and_backing_off_blobs_are_not_planned() {}
  #[tokio::test] async fn a_bad_blob_is_never_refetched_until_a_new_record() { /* fake PictureFetch returns garbage;
      second want of the same blob makes no get(); a record naming another blob gets fetched */ }
  #[tokio::test] async fn a_stale_pending_reference_is_cleared_before_upload() { /* fake api: first PUT 409
      E_ASSET_LIMIT, list(me) shows [live(confirmed), stale(confirmed_ts 0)] -> DELETE stale only, PUT retried once,
      Ok; a second 409 -> AvatarError::Limit */ }
  #[tokio::test] async fn offline_is_refused_before_processing() { /* connection Offline -> Err(Offline), process
      never called (counter seam) */ }
  #[tokio::test] async fn set_reaches_every_community_and_dm_then_deletes_the_old_blob() { /* fake engine records
      posts: one class-5 upload per community, one type-9 per DM, then DELETE old */ }
  #[test] fn answer_delay_is_zero_for_the_owner_and_at_most_five_seconds_otherwise() {}
  #[tokio::test] async fn op54_rereads_wanted_members_at_most_every_two_seconds() {}
  #[test] fn no_log_line_names_ids() { /* drive set + fetch with a capturing logger; no hex of blob/user ids */ }
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib features::avatars --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement the runtime, with the seams above and the soundboard runtime's patterns (weak `Inner`, generations, `spawn_send`). Decoding runs on `spawn_blocking`.
- [ ] **Step 4:** Run the Step 2 command, then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --lib --locked` and `node scripts/check-socket-routes.mjs`. Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client/src`
  - `git commit -s --only clients/desktop/dilla-client/src -F /home/thim/.cache/dg/avatars-task5.msg`, with the subject "desktop: send, fetch and recover profile pictures and server icons".

---

### Task 6: The Avatar picture slot and every call site, the rail and the server header

**Files:**
- Modify: `clients/desktop/dilla-desktop-ui/src/components/avatar.rs`, `clients/desktop/dilla-desktop-ui/src/picture.rs` (only if `RoundedPicture` needs a public radius setter).
- Create: `clients/desktop/dilla-desktop/src/screens/avatars.rs` (Global `AvatarImages` and the resolvers).
- Modify the call sites, each passing `.picture(..)`:
  - `dilla-desktop/src/screens/{timeline.rs,composer.rs,user_panel.rs,members/mod.rs,voice/mod.rs,voice/menu.rs,commands/confirm.rs,rail.rs:369,channel_list.rs:746,overlay/view.rs:133}`;
  - `dilla-desktop-ui/src/components/{row.rs,members/mod.rs,threads/reply_line.rs,dms/privacy.rs,commands/suggestions.rs,commands/bot_result.rs,search/mod.rs,ring/ring_banner.rs,confirm_dialog.rs}`. The prop structs gain `picture: Option<AvatarPicture>`.
- Test: `dilla-desktop-ui/src/components/avatar.rs` `#[cfg(test)]` (with `picture::test_support`), `dilla-desktop/src/screens/avatars.rs` `#[cfg(test)]`.

**Interfaces:**
- Produces, in `dilla_desktop_ui::components::avatar`:
  - `#[derive(Clone)] pub struct AvatarPicture { pub still: Arc<RenderImage>, pub animated: Option<Arc<RenderImage>> }`
  - `pub enum Animate { OnHover, Always }`, default `OnHover`.
  - `Avatar::picture(self, p: Option<AvatarPicture>) -> Self` and `Avatar::animate(self, a: Animate) -> Self`.
  - `AvatarShape::Server`, a rounded square with radius `radius::XL` (the selected rail tile's). A Bot ignores any picture.
  - `pub fn shows_animation(has_animated: bool, animate: Animate, hovered: bool, reduce_motion: bool) -> bool`. It's false whenever `reduce_motion`. With `Always`, it equals `has_animated`. With `OnHover`, it's `has_animated && hovered`.
- Render rule: with a picture, `rounded_picture(source, side, px(0.), ObjectFit::Cover)` replaces the disc's fill and initials. The speaking-ring canvas and the presence dot are drawn after it, unchanged. Hover state comes from `window.use_keyed_state((id, "avatar-hover"), ..)` and `.on_hover`. The accessible name stays `name`.
- Produces, in `dilla_desktop::screens::avatars`:
  - `pub struct AvatarImages` (a GPUI Global): an LRU of `AvatarPicture` by blob, built from `Picture` as BGRA `RenderImage` frames the way `screens/voice/mod.rs:1197` builds them, with each frame's delay. It holds at most `DECODED_BUDGET` worth.
  - `pub fn user_picture(user: UserId, priority: FetchPriority, cx: &mut App) -> Option<AvatarPicture>`. It reads `state.avatars.users`, calls `client.avatars().want(..)` on a miss, and answers `None` until `ready`.
  - `pub fn server_icon(community: CommunityId, cx: &mut App) -> Option<AvatarPicture>`.
- Rail: when `server_icon` is `Some`, the tile's initials child is replaced by `rounded_picture` at `layout::RAIL_TILE`, with radius `PILL` normally and `XL` when picked. The accent fill shows only under initials.
- Server header (`channel_list.rs`): with an icon, an `Avatar` with `AvatarShape::Server` and `AvatarSize::Sm` goes before the title. With none, the header is unchanged.

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn shows_animation_rules() {
      assert!(!shows_animation(true, Animate::Always, true, true));
      assert!(shows_animation(true, Animate::Always, false, false));
      assert!(!shows_animation(true, Animate::OnHover, false, false));
      assert!(shows_animation(true, Animate::OnHover, true, false));
      assert!(!shows_animation(false, Animate::Always, true, false));
  }
  #[gpui::test] fn no_picture_draws_exactly_todays_disc(cx: &mut TestAppContext) { /* layout and paint of
      Avatar::new("a","Ada") equals Avatar::new("a","Ada").picture(None): same quads, same text */ }
  #[gpui::test] fn a_picture_stays_inside_the_circle_under_ring_and_dot(cx: &mut TestAppContext) {
      // picture::test_support::pictures_stay_in_their_masks with Avatar picture + presence + speaking(true)
  }
  #[gpui::test] fn a_bot_never_shows_a_picture(cx: &mut TestAppContext) {}
  #[test] fn a_not_ready_picture_resolves_to_none_and_wants_it() { /* screens::avatars with a fake state */ }
  ```
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop-ui --lib components::avatar --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement the slot, then the resolvers. Wire every call site with the priorities below; the profile card and the settings preview use `Animate::Always`.

  | priority | call sites |
  |---|---|
  | `Own` | the user panel and the settings preview |
  | `Call` | voice rows, the voice panel, the overlay and ring banners |
  | `Visible` | everything else |
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --lib --locked`;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --tests --locked`. Every existing golden must pass unchanged: no fixture has pictures yet.
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-parity --test screen --locked` (the px guard).

  Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop-ui/src clients/desktop/dilla-desktop/src/screens`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task6.msg`, with the subject "desktop: pictures in every avatar, on the rail and in the server header".

---

### Task 7: Settings › Profile picture row, crop dialog and Server settings › Overview icon row

**Files:**
- Create: `clients/desktop/dilla-desktop-ui/src/components/crop_dialog.rs` (model and view), `clients/desktop/dilla-desktop/src/screens/picture_flow.rs` (picker, drag-drop, save; shared by both rows), `clients/desktop/dilla-desktop/src/screens/user_settings/picture.rs`, `clients/desktop/strings/avatars.ts`.
- Modify: `clients/desktop/dilla-desktop/src/screens/user_settings/profile.rs:198`, `clients/desktop/dilla-desktop/src/screens/server_settings/body/draw.rs:152` (`overview_section`), `clients/desktop/strings/en.ts` (spread `avatars`), `clients/desktop/design/tokens.ts` (crop sizes), then run `node scripts/gen-gpui-strings.mjs` and `node scripts/gen-gpui-tokens.mjs`.
- Test: `crop_dialog.rs` `#[cfg(test)]`, `dilla-desktop/tests/user_settings.rs`, `dilla-desktop/tests/server_settings.rs`.

**Interfaces:**
- Produces, in `dilla_desktop_ui::components::crop_dialog`:
  - `pub struct CropState { src_w: u32, src_h: u32, zoom: f32, pan: (f32, f32) }`, with:
    - `pub fn new(src_w: u32, src_h: u32) -> Self`, which starts at the largest centred square;
    - `pub fn key(&mut self, k: CropKey)`, where `pub enum CropKey { Left, Right, Up, Down, ZoomIn, ZoomOut }`. Arrows pan by 2 % of the visible side, and +/- zoom by 0.1 within 1.0 to 4.0. Pan is clamped so the square never leaves the image.
    - `pub fn drag(&mut self, dx: f32, dy: f32, view_side: f32)`;
    - `pub fn set_zoom(&mut self, z: f32)`;
    - `pub fn crop(&self) -> dilla_client::features::avatars::Crop`.
  - `pub struct CropDialog`: the existing dialog shell with a square view, a circle mask for people (rounded square for servers), a zoom slider (`crop-zoom`), and Save (`crop-save`) and Cancel. Its keyboard map is arrows and `+`/`-`/`=`. The preview plays an animation, but shows only the first frame under reduce motion.
- Produces, in `dilla_desktop::screens::picture_flow`:
  - `pub enum PictureOwner { Me, Server(CommunityId) }`
  - `pub fn pick(owner: PictureOwner, window: &mut Window, cx: &mut App)`, through `cx.prompt_for_paths` as `soundboard/add.rs:287` uses it.
  - `pub fn dropped(owner: PictureOwner, paths: &ExternalPaths, window: &mut Window, cx: &mut App)`.

  Both read at most `MAX_INPUT_BYTES + 1` bytes, run `probe`, and open the crop dialog or show the refusal on the row's error line. Save calls `set_own` or `set_icon`.
- Rows:
  - **Profile row** (id `profile-picture`):
    - an `Avatar` with `Size::Preview` and `Animate::Always`;
    - `Change` (`profile-picture-change`) and `Remove` (`profile-picture-remove`; shown only when set);
    - progress from `OwnPicture::Saving`;
    - errors on the section's existing error line;
    - a drop target on the avatar.
  - **Overview row** (id `server-icon`): the same flow. Overview is only offered with `manage_community` (`model.rs:104`), so the buttons always show there. Anyone else sees the icon on the rail and in the header only.
- Strings (`clients/desktop/strings/avatars.ts`):

  | key | text |
  |---|---|
  | `avatar.row.label` | Profile picture |
  | `avatar.icon.label` | Server icon |
  | `avatar.change` | Change |
  | `avatar.remove` | Remove |
  | `avatar.crop.title` | Crop your picture |
  | `avatar.crop.titleIcon` | Crop the server icon |
  | `avatar.crop.zoom` | Zoom |
  | `avatar.crop.save` | Save |
  | `avatar.crop.cancel` | Cancel |
  | `avatar.crop.hint` | Drag or use the arrow keys to move. + and − zoom. |
  | `avatar.saving.processing` | Preparing… |
  | `avatar.saving.uploading` | Uploading… |
  | `avatar.saving.sending` | Sharing… |
  | `avatar.error.format` | Use a PNG, JPEG, WebP or GIF image. |
  | `avatar.error.tooLarge` | That image is over 10 MB. |
  | `avatar.error.pixels` | That image is too big. Use one up to 4096 × 4096, or 1024 × 1024 if it's animated. |
  | `avatar.error.frames` | That animation has more than 300 frames. |
  | `avatar.error.long` | That animation is longer than 15 seconds. |
  | `avatar.error.animatedTooLarge` | That animation can't be made small enough. Try a shorter one. |
  | `avatar.error.undecodable` | That image couldn't be read. |
  | `avatar.error.offline` | You're offline. Try again when you're connected. |
  | `avatar.error.limit` | Another change is still finishing. Try again in a few minutes. |
  | `avatar.error.forbidden` | You can no longer change this server's icon. |
  | `avatar.error.failed` | That didn't work. Try again. |

- [ ] **Step 1: Write failing tests:**
  ```rust
  #[test] fn crop_starts_centred_and_largest() { let s = CropState::new(1000, 600); assert_eq!(s.crop(), Crop { x: 200, y: 0, side: 600 }); }
  #[test] fn keys_pan_and_zoom_within_bounds() { /* 100 x Right -> crop.x + side <= 1000; ZoomIn x 40 -> zoom 4.0; ZoomOut past 1.0 stays 1.0 */ }
  #[test] fn drag_maps_view_pixels_to_source_pixels() {}
  ```
  Desktop automation tests:
  - `settings_picture_row_change_opens_the_crop_dialog_and_save_calls_set_own`, using a test hook path in place of the OS picker;
  - `settings_picture_row_shows_the_refusal_line_for_a_text_file`;
  - `crop_dialog_is_keyboard_only`: Tab reaches the slider, Save and Cancel; Enter on Save saves; Escape cancels;
  - `overview_icon_row_saves_through_set_icon`.

  Set `cx.set_reduce_motion(true)` in the click tests.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop-ui --lib components::crop_dialog --locked`. Expected: FAIL.
- [ ] **Step 3:** Implement the model, the dialog, the flow, both rows and the strings, then run both generators.
- [ ] **Step 4:** Run:
  - the Step 2 command;
  - `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test user_settings --test server_settings --locked`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `node scripts/gen-gpui-tokens.mjs --check`.

  Expected: PASS. Re-bless only the goldens whose rows changed with `DILLA_PARITY_BLESS=1`, and look at each PNG.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-desktop-ui/src clients/desktop/dilla-desktop/src clients/desktop/dilla-desktop/tests clients/desktop/strings clients/desktop/design clients/desktop/parity/references`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task7.msg`, with the subject "desktop: set your profile picture and a server icon".

---

### Task 8: Goldens with pictures and end-to-end client tests

**Files:**
- Modify: `clients/desktop/dilla-client/src/testing/spec.rs:129`. `PersonSpec` gains `avatar: Option<String>` and the server spec gains `icon: Option<String>`; each names a generated pattern (`"stripes"`, `"sunset"`, `"rings-animated"`) made in code.
- Create: `clients/desktop/dilla-desktop/src/fixture/avatars.rs` (fills `state.avatars` and `AvatarImages` from the spec), and add it to `fixture.rs`'s sorted module list.
- Create fixtures under `clients/desktop/parity/fixtures/`: `members/pictures.json`, `shell/rail-icons.json`, `members/profile-card-picture.json`, `user-settings/profile-picture.json`, `user-settings/crop-dialog.json`, `server-settings/overview-icon.json`, `voice/speaking-picture.json`.
- Modify: `clients/desktop/dilla-desktop/tests/{members.rs,shell.rs,user_settings.rs,server_settings.rs,voice.rs}` (native shots through `dilla_parity::screen::assert_native_screen`).
- Create: `clients/desktop/dilla-client/tests/avatars.rs`.
- Modify: `.github/workflows/desktop-gpui.yml:560` (add `cargo test -p dilla-client --test avatars --locked -- --ignored` to the Linux client step).
- Test: the files above.

**Interfaces:**
- Consumes: `dilla_client::testing::host::{Host, Person, community_with, second_device}` and `Client::avatars()`.
- Produces the goldens `references/linux/native/`:
  - `members-pictures-2x.png` (circle, presence, a speaking ring on a picture, and one initials fallback);
  - `shell-rail-icons-2x.png` (one icon tile picked, one not, one initials);
  - `members-profile-card-picture-2x.png`;
  - `user-settings-profile-picture-2x.png`;
  - `user-settings-crop-dialog-2x.png`;
  - `server-settings-overview-icon-2x.png`;
  - `voice-speaking-picture-2x.png`.

- [ ] **Step 1: Write failing tests.** Add the seven native-shot tests, named like `native_members_pictures`. Then, in `tests/avatars.rs` (`#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]`):
  ```rust
  fn a_picture_reaches_a_server_member_and_a_dm_contact() // alice sets; bob (community) and carol (DM only) see
      // state.avatars.users[alice].ready within 10 s; the decoded still is 256x256
  fn a_late_joiner_gets_it_by_request() // dave joins after; wanting alice sends op 4; alice's device answers; ready
  fn removal_falls_back_to_initials_everywhere() // alice removes; bob and carol drop the entry; cache row gone
  fn a_stranger_gets_404_and_a_corrupt_blob_falls_back() // erin shares nothing: get_avatar -> None (404);
      // a record pointing at a blob of random bytes -> marked bad, state ready false, no refetch
  fn a_new_device_shows_its_own_picture_from_the_backup() // sync on; second_device restores avatar.record; own ready
  fn a_server_icon_reaches_members_and_is_refused_without_manage_server() // owner sets; member sees; member's set -> Forbidden
  fn a_crash_after_confirm_is_resent_on_start() // drop the client after confirm before sends; restart; bob gets it
  ```
  Log check: as in `soundboard_e2e.rs`, `DILLA_AVATARS_E2E_IDS=<file>` collects every id. A grep of the run's output for each one must find nothing.
- [ ] **Step 2:** Run `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --test members --test shell --locked`. Expected: FAIL (missing goldens). After the WASI rebuild, run `DILLA_E2E_HOST_DATA_ROOT=/home/thim/.cache/dg/dw CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-client --test avatars --locked -- --ignored`. Expected: FAIL until the fixtures exist.
- [ ] **Step 3:** Implement the spec fields, `fixture/avatars.rs` and the fixtures. Bless with `DILLA_PARITY_BLESS=1` and look at every PNG: the picture inside the mask, the ring and dot over it, no box.
- [ ] **Step 4:** Run both Step 2 commands, then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --features automation --tests --locked`. Expected: PASS.
- [ ] **Step 5:** Commit:
  - `git add clients/desktop/dilla-client/src/testing clients/desktop/dilla-client/tests/avatars.rs clients/desktop/dilla-desktop/src/fixture.rs clients/desktop/dilla-desktop/src/fixture/avatars.rs clients/desktop/dilla-desktop/tests clients/desktop/parity .github/workflows/desktop-gpui.yml`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task8.msg`, with the subject "desktop: goldens and end-to-end tests for pictures and icons".

---

### Task 9: Docs, screenshots, versions and release notes

**Files:**
- Modify: `README.md`:
  - a "Profile pictures and server icons" row in "what works";
  - delete the `- Avatars (…no picture)` line (`:135`) and keep its second sentence about the bio as a line of its own;
  - fix the stale history lines (the spec cites `:125` and `:148`; they're at `:128` and `:148` today): `:128` "People who gain a channel see only messages sent after they join it." goes; in `:148` the "history from a channel you joined late (…)" clause goes, since history for new members has shipped (README:94).
- Modify: `docs/user/getting-started.md` (§ Profile `:1427`: the picture row, the crop keys and the animation rules; § Server settings `:144`: the icon row), `docs/user/screenshots/manifest.json` (new shots from Task 8's goldens), `docs/user/screenshots/*.png` (re-shot with `npm run docs:shots:desktop`).
- Modify: `protocol/09-http-api.md` and `protocol/07-versioning.md` (proofread against the code; the final row text).
- Modify: `clients/desktop/dilla-desktop/Cargo.toml:3` (`version = "0.2.0-alpha.41"`), `Cargo.lock`.
- Create: `docs/releases/server/0.4.0.md` and `docs/releases/desktop/0.2.0-alpha.41.md`, in the shape of `0.3.0.md` and `0.2.0-alpha.39.md`. Each states "Wire: 9" on its own line, says every desktop and the Bot must update, and gives the user-facing summary. The desktop notes add the overlay if alpha.40 didn't ship.
- Test: `npm run check:release-notes`, `npm run check:docs`, `npm run check:docs-shots`.

**Interfaces:** none new.

- [ ] **Step 1:** Run `npm run check:release-notes`. Expected: FAIL (the newest notes say Wire 8, the code says 9).
- [ ] **Step 2:** Write the docs, notes and version bump. The copy says what people can do. It says nothing about keys or groups, except one sentence: the server stores the pictures encrypted and can't see them.
- [ ] **Step 3:** Run:
  - `npm run check:release-notes`, `npm run check:docs` and `npm run check:docs-shots`;
  - `df -h /home`;
  - `npm run ci:local`.

  Expected: all green. Then run `npm run target:cap`.
- [ ] **Step 4:** Commit:
  - `git add README.md docs/user protocol/07-versioning.md protocol/09-http-api.md clients/desktop/dilla-desktop/Cargo.toml Cargo.lock docs/releases/server/0.4.0.md docs/releases/desktop/0.2.0-alpha.41.md`
  - `git commit -s --only <the same paths> -F /home/thim/.cache/dg/avatars-task9.msg`, with the subject "docs and release: profile pictures and server icons (server 0.4.0, desktop alpha.41, wire 9)".

---

## Spec coverage

| Spec section | Task |
|---|---|
| Decisions 1–3, wire 9, Bot on wire 9 | 1 |
| What gets stored (inputs, processing, encryption, meta) | 1 (meta and aads), 4 (pipeline) |
| User-scoped reference, caps, 409, GC | 2 |
| Read rule (community or DM, owner, 404) | 2 |
| Server icon kind 1, audit, deleted community | 2 (server), 3 (records), 5 (client) |
| Change notice (op 54, none for DMs) | 2 (server), 5 (client reaction) |
| Cleanup (user deleted or disabled, community deleted) | 2 |
| Avatar record, remove hint, winner, authority | 1 (pure rules), 3 (receiver) |
| Delivery: servers, DMs, late joiners (ops 4 and 5), owner's devices, crash resend | 3, 5 |
| Client storage, cache, LRU, fetch scope, bad blobs | 4, 5 |
| Avatar component, call sites, rail, header | 6 |
| Settings › Profile row, crop dialog, drag and drop, Overview row, accessibility, copy | 7 |
| Failure modes (offline, interrupted, leaving, removed from a DM, concurrent, malicious) | 2, 4, 5, 8 (each has a named test) |
| Tests and docs | 1–8 tests, 9 docs |

## Controller rulings (accepted 2026-12-15: R1–R6 as written; R2 is safe because `avatar.record` is sealed under K_backup, so the key never reaches the server in the clear)

- **R1 (Review Focus 5):** the spec says the list shows confirmed references only. The plan also shows the owner, and nobody else, their own pending references (`confirmed_ts` 0), so a device can clear a crashed upload. Without that, every new upload is `409` until `blobs.pending_ttl` passes.
- **R2:** the spec says the record is "in the history backup". The plan carries it in the account record's synced settings instead (key `avatar.record`, sealed under `K_backup`, protocol/06). That's the encrypted backup section that already syncs to new devices. It only works with Sync on, as history backup does.
- **R3:** the community reference list carries a confirmed flag, not a time. So the current icon is the newest confirmed reference by `created_ts`, not by `confirmed_ts`.
- **R4:** op 54 doesn't name the user. Clients re-read the lists of the people they're drawing who are in that community, at most once per 2 s. Every member's soundboard also re-reads its list on each such notice.
- **R5:** "The existing offline error" doesn't exist, so the plan adds `avatar.error.offline`. Server settings › Overview is only offered with Manage server, so the case "everyone else sees the icon without the buttons" applies to the rail and the header.
- **R6:** receivers refuse a picture larger than the stored sizes (256 for a still, 128 for an animation) from its meta, before decoding. The spec's input caps still apply to input.
