# Emoji, custom server emoji, spoilers and link previews — design

Status: 2026-12-16. Decisions 1–5 and the answers at the end are Jonas's and binding; two are Claude's calls,
marked as such.

## Intent

Jonas named "emoji + markdown" and "link previews" as part of dilla 1.0 (2026-12-05). Today the picker is the
prototype's fixed 32, there are no shortcodes, spoilers or server emoji, and the envelope's `previews` field is
always empty (README:141 lists both as missing). These are the gaps people notice first when they come from
Discord. Everything stays end to end encrypted: the server never sees an emoji image, an emoji name or a URL.

## Jonas's decisions

1. **Link previews are made by the sender's app,** only when the user turned them on in Settings (off by default).
   Title, description and a small image go in the envelope's existing `previews` field (at most 2, image
   ≤ 16 384 B). Receivers never fetch (`receiver_never_fetches_link_preview` stays). A dillad proxy was rejected.
2. **A full emoji picker** (categories, search, skin tones, recent) replaces the fixed 32 for reactions and the
   composer.
3. **`:shortcode:` typing** in the composer.
4. **`||spoilers||`** in the markdown renderer.
5. **Custom server emoji,** uploaded by Manage server holders, used in text and reactions: a new encrypted asset
   kind, so **wire 10**. Storage and keys reuse the avatars and server icons design.

## Goals

- **Picker:** every Unicode emoji the platform draws, by category, searchable by name and keyword, with a skin tone,
  a recent row and the server's custom emoji. One component for reactions and the composer.
- **Shortcodes:** `:sm` opens suggestions; a full `:smile:` becomes 😄.
- **Spoilers:** `||text||` stays hidden until a click or Enter.
- **Custom emoji:** added and removed by Manage server holders, used inline and as reactions in that server.
- **Link previews:** with the setting on, an `https` link gets a card receivers draw from the message alone.
- **Fallback:** a custom emoji that can't be shown is `:name:` text, never a broken box.

## Non-goals (this batch)

- Stickers, jumbo emoji, emoji in usernames or channel names, emoji reactions by the Bot's role panels (they keep
  Unicode emoji).
- Using a server's custom emoji in DMs or other servers (answer 3).
- Renaming a custom emoji in place (remove and re-add).
- Previews for `[text](url)` links, `http://` links, attachments or invites; spoiler attachments.
- Bundling a colour emoji font (answer 5).

## Anti-goals

- **No server-readable content:** no URL, emoji image or emoji name reaches dillad in the clear.
- **No receiver fetches:** reading a channel never contacts a third party.
- **No phishing cards:** a card never opens an address the body does not show.
- **No SSRF:** the fetcher never reaches a private, loopback or link-local address.
- **No jank:** decoding and fetching stay off the UI thread; the picker scrolls ~1 900 emoji smoothly.

## Constraints

- **Wire 10,** forced, one wire (`protocol/07`): older cores refuse kind 3 (`E_ASSET_KIND`) and reaction bodies
  over 32 bytes. Server, desktop and the managed Bot ship together. `e2ee_version` and `media_version` stay 1.
- **Storage:** the soundboard and avatars machinery: community references, confirm and GC, the assets group,
  signed records, snapshots.
- **Logging:** nothing logs URLs, hosts, titles, emoji names, images, keys, blob ids or user ids.

## Approaches considered

**Link previews:** (1) the sender fetches and the card rides in the envelope — Jonas's pick; (2) a dillad proxy —
rejected by Jonas, the server would see every URL; (3) receivers fetch — rejected, every reader's IP would leak.

**Naming a custom emoji in a message:** (1) a `<:name:id>` token with id = the record's `asset_id`, like `<@id>`
and `<#id>`, its key from the server's catalog — chosen; (2) the whole record inline in each message — portable
across servers, but every message carries a key and non-members can't fetch the blob today. That is the path if
Jonas ever reverses answer 3.

**Emoji data:** (1) a generated table in a new crate `clients/desktop/dilla-emoji`, built by a script from pinned
Unicode files — chosen, reviewable and offline; (2) the `emojis` crate — no CLDR keywords, no version control.

## The design

### 1. Emoji data and the picker

**Data** (`dilla-emoji`, pure Rust, no GPUI):
- Order, categories and tone variants from Unicode `emoji-test.txt`; names and keywords from CLDR `annotations` and
  `annotationsDerived` (en): Unicode License v3 (`Unicode-3.0`, already allowed in `deny.toml`). Shortcodes from
  gemoji (MIT), plus the old 32 names as aliases. Licence texts go in the third-party notices.
- Pinned to **Emoji 15.1**, which Windows 11, macOS 14 and current Noto Color Emoji all draw.
- API: `categories()`, `search()`, `by_shortcode()`, `with_tone()`.

**Fonts:** Linux draws with the system Noto Color Emoji through the existing `gpui-pre-wgpu` patch
(`core/vendor/README.md`), Windows with Segoe UI Emoji, macOS with Apple Color Emoji.

**The picker** (replaces `EmojiGrid`, same popover role and keyboard model):
- 352 × ~420 px: search with the tone button beside it; a category bar (Lucide icons: recent, the server icon for
  custom, then the nine Unicode groups); a virtualised grid of 9 × 34 px cells; a footer with the focused emoji,
  its name and `:shortcode:`.
- Typing goes to search; arrows move in the grid; Tab cycles search → tone → categories → grid; Escape clears a
  search that holds text, else closes and returns focus.
- **Skin tone:** one default (none or one of five) for every emoji with variants, **synced** across devices as the
  new synced setting `emoji.tone` (answer 4).
- **Recent:** the last 32 picked, by frequency and recency, **synced** across devices (answer 4). Custom ones show
  only in their own server.
- **Custom:** the current server's emoji by name; absent in DMs.
- Tokens: `color::SURFACE`, `HAIRLINE`, `HOVER`, `ACCENT_SOFT` (selected), `radius::MD`, `font::MONO`.
- `REACTION_EMOJI` and `shell.emoji.NN` go; `reaction_display` stays.

### 2. Shortcodes

- `:` at a word start plus two or more of `[A-Za-z0-9_+-]` opens a list in the mention list's style: 8 results, this
  server's custom emoji first (a later emoji whose name an earlier one has is listed and typed as `name~2`). Up/Down,
  Enter or Tab inserts, Escape closes.
- A complete `:code:` matching one emoji is replaced on the closing colon, never inside code. A custom emoji's name
  matches in any case (`:partycat:` is `:PartyCat:`).
- Unicode emoji go in as characters, with the chosen tone. A custom one shows as `:name:` in the draft and is
  encoded to `<:name:id>` on send, as mentions are (`composer.rs:656`); the composer keeps the inserted id, so equal
  names stay distinct.

### 3. Spoilers

- `||text||` on one line, non-empty: a new `Tree::Spoiler` in `markdown.rs`. Inner formatting, mentions and emoji
  are allowed; links inside work only once revealed. `\|` escapes.
- Hidden: a `color::SURFACE_HI` block, `radius::SM`, no text drawn. A click, or Enter / Space when focused, reveals
  it for the session; it is a tab stop while focus is in its row.
- Hidden text shows as "spoiler" in the reply line, notifications, search snippets and read-aloud; once revealed,
  read-aloud reads its text. Copying (a selection, or a whole message or row, in the log and the thread pane) is
  hidden until revealed (Jonas, 2026-12-17): an unrevealed spoiler copies as `||spoiler||`, a revealed one as its
  text with its `||` markers.
- No preview is made for a link inside a spoiler.

### 4. Custom server emoji

**What gets stored:**
- Input: PNG, JPEG, WebP, GIF or animated WebP, ≤ 2 MB, decoded ≤ 1024 × 1024; animations ≤ 120 frames, ≤ 10 s.
- On the client: fitted into 128 × 128 with transparent padding. A still is PNG; an animation (answer 1) is GIF
  ≤ 256 KiB, frames dropped evenly to fit, plus a PNG still of its first frame.
- One blob, AES-256-GCM with aad **`"dilla emoji v1"`**, ciphertext ≤ 262 144 B.

**Protocol (wire 10):**
- Asset kind **3**, community-authored, signed and derived exactly as kinds 0 and 1.
- **Emoji meta:** `[name, mime, animated, w, h, main, still]`: `name` is 2 to 32 of `[A-Za-z0-9_]`, then the picture
  meta's six elements with emoji limits (sides 1 to 128, `still` present exactly when animated).
  `E_ASSET_META` otherwise.
- Snapshots carry kind 3 with sounds and the icon (a full 250-emoji catalog takes several parts). `E_ASSET_KIND` refuses
  kinds 4 and up.
- Receiver rule 2 applies, with Manage server checked against the signer at the reference's `created_ts`, as for
  the icon. Duplicate names are allowed on the wire; the add dialog refuses one already in the catalog (compared
  case-folded), and a race shows the later one as `name~2` locally.
- **Message token:** `<:name:id>` in type 0 and 1 bodies, `id` the 32 lower-case hex digits of `asset_id`, `name`
  as above. Matched literally, like mentions; any other spelling is text.
- **Reaction body:** type 3/4 `body` is either a Unicode emoji (1–32 bytes, as today) or exactly one custom token
  (at most 68 bytes). The limit becomes 32 bytes, or 68 when the whole body is a well-formed token; a body that
  starts `<:` but is not a token is `E_ENVELOPE_SHAPE`. Reactions fold per user and **id**, so the name a sender
  wrote never splits or forges a chip.
- Docs: `protocol/04` (asset envelope, reactions, § Custom emoji), `07` (wire 10 row), `09` (kind 3). Vectors: a
  kind-3 record and meta rejects in `assets.json`; custom reactions and rejects (69 bytes, upper-case hex, bad
  name) in `envelope.json`.

**Server:**
- One new row in `assetKinds` (`internal/api/assets.go`): `3: {MaxBytes: 262_144, MaxCount: 250, Manage:
  PermManageCommunity, Audit: "community.emoji"}` (answer 2: 250, at most 64 MB per server). Routes, quota, upload meter, GC and the
  membership read rule are unchanged (`?kind=3`). The count includes pending uploads. Only Manage server removes.
- Migration **00070_wire10** in both stores: sessions admit wire 10, down maps 10 to 9 (the 00068 pattern). No new
  tables: `community_blob_refs.kind` already allows 0–255.
- Wire 9 gets `E_UPGRADE_REQUIRED`, as 8 did. The managed Bot accepts 68-byte reaction bodies; role panels ignore
  custom ones.

**Core and client:**
- The core's per-community catalog holds kind 3 beside sounds; a `custom_emoji(community)` read gives
  `{id, name, animated}`.
- Images are fetched on demand (visible rows, the open picker), at most 4 at a time with the existing backoff,
  cached decrypted in the encrypted local store's picture table (the avatars one, keyed by `blob_id`), decoded off
  the UI thread into the avatars' LRU. A blob that fails is marked bad until a new record.

**UI:**
- 20 px inline, 16 px in a chip, 28 px in the picker; a same-size placeholder while loading, so rows don't reflow.
- Animated ones play while their row is hovered and in the picker; reduce motion shows the still (answer 1).
- **Fallback** (another server, a DM, removed, bad blob): `:name:` in `color::FG_3`, tooltip "Custom emoji from
  another server" or "This emoji was removed". A resolved emoji always shows the catalog's name, not the token's.
- **Server settings › Emoji** (new, editable with Manage server): rows of image, `:name:`, uploader, Remove;
  **Add emoji** opens a file picker, then a dialog previewing 20, 28 and 48 px with a name prefilled from the file
  name; "37 of 250".

### 5. Link previews

**Setting:** Settings › Privacy › **Link previews**, off by default, per device. Copy: "Show a preview of links you
write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it."

**Which links qualify:** the first two distinct bare `https` links that `safe_link` gives back unchanged, not in a
code span, fence or spoiler; host is a DNS name with a public suffix (no IP literal, single label, `localhost`,
`.local`, `.internal`, `.lan`, `.home.arpa`, `.onion`, `.test`, `.invalid`, `.example`), default port only, and not
the instance's own host. Bots and webhooks make none.

**When:** the fetch starts when a qualifying link settles in the draft (600 ms after typing stops, at once on
paste). The card appears above the composer with a × to drop it. Send never waits: a preview not ready at send is
left out. Edits keep the original previews (the envelope allows none on type 1).

**Fetcher** (`dilla-client`, new `preview` module, rustls `reqwest`):
- **Address check:** resolve, refuse if *any* address is in a non-public range
  (0/8, 10/8, 100.64/10, 127/8, 169.254/16, 172.16/12, 192.0.0/24, 192.0.2/24, 192.168/16, 198.18/15,
  198.51.100/24, 203.0.113/24, 224/4, 240/4; `::`, `::1`, `fc00::/7`, `fe80::/10`, `ff00::/8`, `2001:db8::/32`,
  `100::/64`; v4-mapped, NAT64 and 6to4 forms judged by their embedded v4), then connect only to the checked
  address (no rebinding) and through no proxy.
- **Redirects:** followed by hand, at most 3, each hop re-checked (https, host rules, addresses). The card's `url`
  stays the link the user wrote.
- **Limits:** connect 3 s, whole fetch 8 s; HTML only (`text/html`, `application/xhtml+xml`), read until `</head>`
  or 512 KiB; image ≤ 2 MiB, decoded ≤ 4096 × 4096 checked before allocation; 2 fetches in flight.
- **Request:** `User-Agent: Mozilla/5.0 (compatible; LinkPreview/1.0)` (no app, version or OS), `Accept-Language:
  en`, no cookies, no `Referer`, no cache on disk; results kept in memory for 10 minutes.
- **Parsing:** `og:title`, else `twitter:title`, else `<title>`; `og:description`, else `meta description`;
  `og:image` resolved against the page, fetched under the same rules. Control, bidi and zero-width characters
  stripped, white space collapsed, cut at a character boundary to 256 and 1 024 bytes. No title and no description
  means no card.
- **Image:** decoded, first frame only, fitted into 256 × 256, re-encoded as JPEG from quality 80 down to 40, then
  at 192 and 128 px, until ≤ 16 384 B; otherwise the card goes without an image. Re-encoding drops metadata.

**Receivers** (a rule in `04`): a preview is shown only while its `url` is a link in the currently shown body, so an
edit that removes the link hides the card and a card can't point elsewhere. The image is drawn only if it sniffs as
JPEG or WebP (the thumbnail rule). A click opens the url through `safe_link` at once (the 2026-12-04 ruling).

**Card** (`components/attachments`, beside the file card): ≤ 432 px wide, `color::SURFACE_2`, a 3 px left rule in
`HAIRLINE_2`, `radius::MD`; host in `text::SM` `FG_3`, title in `text::MD` `FG_LINK` (2 lines), description in
`FG_2` (3 lines), image 80 × 80 on the right (`rounded_picture`). Right-click: **Open link**, **Copy link**. The
composer's draft card adds the ×.

### Accessibility

- Picker cells are named by CLDR name ("thumbs up: medium skin tone"), custom ones "custom emoji name"; the
  result count is announced.
- Inline custom emoji read as `:name:`; a spoiler reads "spoiler, hidden, press Enter to reveal".
- The card is one focusable link, "Link preview: title, host".
- Reduce motion stops every animated emoji.

### Privacy and logging

Never logged at any level: URLs, hosts, titles, descriptions, emoji names, token ids, images, keys, blob ids, user
ids. The fetcher keeps outcome counters only (made, refused address, timeout, too large, no metadata).

### Failure modes

- **Fetch fails or the page is hostile** (huge HTML, redirect loops, image bombs): a limit trips and there is no
  card, no toast.
- **Emoji removed or server left:** messages and chips fall back to `:name:`; cached images go with the catalog.
- **Adds racing past the cap:** the server's `409 E_ASSET_LIMIT` decides; the dialog says so.

### Docs and tests

- **Tests:** the wire vectors; Go tests for the kind-3 row and migration 00070; core tests for emoji meta, the
  reaction grammar and the fold by id; `dilla-emoji` tests (ranking, tones, unique shortcodes); markdown tests for
  spoilers and tokens; fetcher tests against a local double for every refused range, rebinding, redirects, limits
  and the 16 KiB re-encode; client integration tests for add, use, react, remove, fallback and late joiners;
  `receiver_never_fetches_link_preview` kept, plus "a card whose url is not in the body is not shown".
- **Goldens** at 1280 × 800: the picker (categories, search, tone), suggestions, spoiler hidden and revealed, inline
  and fallback custom emoji, a custom chip, the card with and without image, Server settings › Emoji.
- **Docs:** README "what works" rows (and README:141), `docs/user` sections, flow 04's "not offered" line, re-shot
  screenshots.

### Release

Server **v0.5.0** and the next desktop alpha after alpha.41 (avatars, wire 9), together, since wire 10 is forced.
The PR waits until the previous desktop release is published.

## Left to the builder

- Exact picker sizes, ranking formula and debounce; JPEG or WebP for preview images.
- Task split. Server, core and wire pieces land together under wire 10.

## Answers (2026-12-16)

1. **Animated custom emoji: yes** (Jonas), as with avatars: GIF ≤ 256 KiB, playing on hover and in the picker,
   the still under reduce motion.
2. **Per-server cap: 250** (Jonas), 256 KiB each, at most 64 MB per server.
3. **Custom emoji outside their own server: no** (Jonas). Elsewhere they show as `:name:`.
4. **Recents and skin tone: both sync** (Jonas), in the encrypted account record.
   - Skin tone is the synced key `emoji.tone`.
   - Recents are the synced key `emoji.recent`: a CBOR list, newest first, of either a Unicode emoji (≤ 32 B) or a
     custom emoji's 16-byte `asset_id`.
   - The list is trimmed from the oldest end so the value stays within the 1 024-byte synced-value limit (about 32
     entries).
   - A custom entry from a server the device can't see is kept but not shown.
5. **Colour emoji font: not bundled** (Claude's call): about 10 MB, and OFL-1.1 is not in `deny.toml`. Each
   platform's own emoji font draws.
6. **Preview user-agent: generic** `Mozilla/5.0 (compatible; LinkPreview/1.0)` (Claude's call): naming the app
   would tell every site who uses Dilla.
