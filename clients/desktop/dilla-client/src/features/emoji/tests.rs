//! The custom emoji's pipeline, settings and runtime: the image rules (caps, padding, frames dropped to fit), the
//! recent list's format, the synced settings' checks, and the runtime over a fake of [`Ports`] (the fetch plan, the bad
//! rule, the add's refusals and steps, the remove's order, the logging rule).

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ::image::codecs::gif::{GifEncoder, Repeat};
use ::image::{Delay, Frame, ImageFormat, Rgba, RgbaImage};
use dilla_core::assets::{AAD_EMOJI, EmojiMeta, Part, PictureMeta, PictureMime, seal_picture};
use dilla_emoji::Tone;

use super::EmojiError;
use super::image::*;
use super::recent::*;
use super::runtime::*;
use crate::features::avatars::cache::{Cached, ImageCache};
use crate::features::avatars::image::{PictureRefused, decode_stored};
use crate::features::avatars::runtime::Sealed;
use crate::features::sync::{Change, change_of};
use crate::state::emoji::{AddStep, CustomEmoji, EmojiState, RecentEntry};
use crate::state::{CommunityId, UserId, hex};
use crate::sync::api::ApiError;

const C1: CommunityId = CommunityId([0x51; 16]);
const ME: UserId = UserId([0x3e; 16]);
const A: [u8; 16] = [0xa1; 16];
const B: [u8; 16] = [0xb2; 16];
const BLOB_A: [u8; 32] = [0xa5; 32];
const BLOB_B: [u8; 32] = [0xb5; 32];

fn api(status: u16, code: &str) -> ApiError {
    ApiError::local(status, code, "")
}

// ---- images ----------------------------------------------------------------------------------------------------------

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = RgbaImage::from_pixel(w, h, Rgba([10, 200, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A GIF of `frames` frames of `w` x `h`, each `ms` long; noisy frames do not compress.
fn gif(frames: usize, w: u32, h: u32, ms: u32, noisy: bool) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 30);
        enc.set_repeat(Repeat::Infinite).unwrap();
        for i in 0..frames {
            let mut s = (i as u32 + 1).wrapping_mul(2_654_435_761);
            let img = RgbaImage::from_fn(w, h, |x, y| {
                if noisy {
                    s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    Rgba([(s >> 24) as u8, (s >> 16) as u8, (s >> 8) as u8, 255])
                } else {
                    Rgba([(i * 7) as u8, (x * 10) as u8, (y * 10) as u8, 255])
                }
            });
            enc.encode_frame(Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(ms, 1),
            ))
            .unwrap();
        }
    }
    out
}

#[test]
fn a_still_becomes_a_padded_128_png() {
    let done = process_emoji(&png(300, 100)).expect("a still is processed");
    assert_eq!(done.picture.mime, PictureMime::Png);
    assert!(!done.picture.animated);
    assert_eq!((done.picture.width, done.picture.height), (128, 128));
    assert!(done.picture.still.is_none());
    assert_eq!(
        done.picture.main,
        Part {
            offset: 0,
            len: done.plain.len() as u32
        }
    );
    assert_eq!(
        ::image::guess_format(&done.plain).unwrap(),
        ImageFormat::Png
    );
    let img = ::image::load_from_memory(&done.plain).unwrap().into_rgba8();
    assert_eq!(img.dimensions(), (128, 128));
    // 300 x 100 fits as 128 x 43: the padding above and below is transparent, the middle is the picture.
    for corner in [(0, 0), (127, 0), (0, 127), (127, 127)] {
        assert_eq!(img.get_pixel(corner.0, corner.1).0[3], 0, "{corner:?}");
    }
    assert_eq!(img.get_pixel(64, 64).0[3], 255);
    // The picture is whole, not cropped: its left and right edges are at the canvas's.
    assert_eq!(img.get_pixel(0, 64).0[3], 255);
    assert_eq!(img.get_pixel(127, 64).0[3], 255);
    done.picture
        .check(done.plain.len() as u64)
        .expect("a meta of the pipeline's own");
}

#[test]
fn a_small_picture_is_scaled_up_to_fit() {
    let done = process_emoji(&png(16, 16)).unwrap();
    let img = ::image::load_from_memory(&done.plain).unwrap().into_rgba8();
    assert_eq!(img.get_pixel(0, 0).0[3], 255);
    assert_eq!(img.get_pixel(127, 127).0[3], 255);
}

#[test]
fn an_animation_drops_frames_until_it_fits() {
    let src = gif(120, 100, 100, 50, true);
    assert!(src.len() <= MAX_EMOJI_INPUT, "the fixture is a legal input");
    let done = process_emoji(&src).expect("an animation is processed");
    assert!(done.picture.animated);
    assert_eq!(done.picture.mime, PictureMime::Gif);
    assert_eq!((done.picture.width, done.picture.height), (128, 128));
    let still = done.picture.still.expect("an animation carries its still");
    // The GIF and the still together, sealed, stay within 262 144.
    assert!(done.plain.len() <= MAX_EMOJI_PLAIN, "{}", done.plain.len());
    assert!(done.plain.len() + 16 <= MAX_EMOJI_STORED);
    assert_eq!(
        done.picture.main.len as usize + still.len as usize,
        done.plain.len()
    );
    assert_eq!(
        done.picture.main.len as usize,
        done.plain.len() - still.len as usize
    );
    assert!(done.picture.main.len as usize <= gif_budget(still.len as usize));
    // Frames were dropped, and the delays of the dropped ones went to the kept: the animation lasts as long as before.
    let decoded =
        decode_stored(&done.plain, &done.picture).expect("it decodes as a received emoji");
    let frames = decoded.frames.expect("an animation has frames");
    assert!(frames.len() < 120 && !frames.is_empty(), "{}", frames.len());
    let total: u128 = frames.iter().map(|(_, d)| d.as_millis()).sum();
    assert_eq!(total, 120 * 50);
}

#[test]
fn a_small_animation_keeps_every_frame() {
    let done = process_emoji(&gif(5, 20, 20, 100, false)).unwrap();
    let decoded = decode_stored(&done.plain, &done.picture).unwrap();
    assert_eq!(decoded.frames.unwrap().len(), 5);
    assert!(decoded.still.w == 128 && decoded.still.h == 128);
}

#[test]
fn emoji_input_caps() {
    assert_eq!(
        process_emoji(&vec![0u8; MAX_EMOJI_INPUT + 1]).unwrap_err(),
        PictureRefused::TooLarge
    );
    assert_eq!(
        process_emoji(&png(1025, 1)).unwrap_err(),
        PictureRefused::TooManyPixels
    );
    assert_eq!(
        process_emoji(&gif(121, 4, 4, 10, false)).unwrap_err(),
        PictureRefused::TooManyFrames
    );
    // 11 frames of a second each: 11 s.
    assert_eq!(
        process_emoji(&gif(11, 4, 4, 1000, false)).unwrap_err(),
        PictureRefused::TooLong
    );
    assert_eq!(
        process_emoji(b"not an image").unwrap_err(),
        PictureRefused::Format
    );
    // A 1024 side is the cap itself.
    assert!(process_emoji(&png(1024, 1)).is_ok());
}

#[test]
fn default_names() {
    assert_eq!(default_name("Party Parrot!.gif"), "Party_Parrot_");
    assert_eq!(default_name("x.png"), "x_");
    assert_eq!(default_name(".png"), "__");
    assert_eq!(default_name("a   b--c.webp"), "a_b_c");
    assert_eq!(default_name("/home/me/Pics/blob cat.png"), "blob_cat");
    assert_eq!(default_name("caf\u{e9}.png"), "caf_");
    assert_eq!(
        default_name(&format!("{}.png", "n".repeat(40))),
        "n".repeat(32)
    );
    assert!(dilla_core::assets::emoji_name_ok(&default_name("???.png")));
}

// ---- the recent list ---------------------------------------------------------------------------------------------------

fn custom(n: u8) -> RecentEntry {
    RecentEntry::Custom([n; 16])
}

fn unicode(s: &str) -> RecentEntry {
    RecentEntry::Unicode(s.to_owned())
}

#[test]
fn recent_trims_from_the_oldest_and_keeps_unseen_customs() {
    let mut list = Vec::new();
    for n in 0..20u8 {
        push_recent(&mut list, custom(n));
    }
    for n in 0..20u8 {
        // Long sequences (a family with skin tones is 25 bytes or more).
        push_recent(
            &mut list,
            unicode(&format!("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}{n}")),
        );
    }
    assert_eq!(list.len(), MAX_RECENT);
    // Newest first.
    assert_eq!(
        list[0],
        unicode("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}19")
    );
    let value = encode_recent(&list);
    assert!(value.len() <= 1024, "{}", value.len());
    let back = decode_recent(&value).expect("its own value decodes");
    assert_eq!(back, list[..back.len()], "only the oldest are dropped");
    // Short entries fit whole.
    let mut short = Vec::new();
    for n in 0..32u8 {
        push_recent(&mut short, custom(n));
    }
    let value = encode_recent(&short);
    assert!(value.len() <= 1024);
    assert_eq!(decode_recent(&value).unwrap(), short);
    // A custom emoji of no catalog survives push and encode.
    let mut l = vec![unicode("\u{1f600}")];
    push_recent(&mut l, custom(0xee));
    assert_eq!(decode_recent(&encode_recent(&l)).unwrap(), l);
    assert_eq!(l[0], custom(0xee));
    // Picking an emoji again moves it to the front without repeating it.
    push_recent(&mut l, unicode("\u{1f600}"));
    assert_eq!(l, vec![unicode("\u{1f600}"), custom(0xee)]);
    // An empty list is a value too.
    assert_eq!(decode_recent(&encode_recent(&[])).unwrap(), Vec::new());
}

#[test]
fn recent_refuses_malformed_values() {
    assert_eq!(decode_recent("%%"), None);
    assert_eq!(decode_recent(""), None);
    assert_eq!(decode_recent("gA=="), None, "padding is not canonical");
    // Not CBOR, trailing bytes, a map, an indefinite array.
    assert_eq!(decode_recent("AAAA"), None);
    let ok = encode_recent(&[unicode("\u{1f600}")]);
    assert_eq!(decode_recent(&format!("{ok}AA")), None);
    // A text of 33 bytes.
    let mut cbor = vec![0x81, 0x78, 33];
    cbor.extend(std::iter::repeat_n(b'a', 33));
    assert_eq!(decode_recent(&b64(&cbor)), None);
    // A text of 32 bytes is the cap.
    let mut cbor = vec![0x81, 0x78, 32];
    cbor.extend(std::iter::repeat_n(b'a', 32));
    assert!(decode_recent(&b64(&cbor)).is_some());
    // A bstr of 15 or 17 bytes is not an asset id.
    for len in [15usize, 17] {
        let mut cbor = vec![0x81, 0x40 | len as u8];
        cbor.extend(std::iter::repeat_n(7u8, len));
        assert_eq!(decode_recent(&b64(&cbor)), None, "{len}");
    }
    // The same entry twice; 33 entries; an integer.
    let mut twice = vec![0x82];
    for _ in 0..2 {
        twice.extend([0x50]);
        twice.extend([7u8; 16]);
    }
    assert_eq!(decode_recent(&b64(&twice)), None);
    let mut many = vec![0x98, 33];
    for n in 0..33u8 {
        many.push(0x50);
        many.extend([n; 16]);
    }
    assert_eq!(decode_recent(&b64(&many)), None);
    assert_eq!(decode_recent(&b64(&[0x81, 0x01])), None);
    // A value over the cap is refused unread.
    assert_eq!(decode_recent(&"A".repeat(1025)), None);
}

/// Unpadded base64url, written here so the tests do not lean on the code under test.
fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, b)| a | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[test]
fn emoji_tone_and_recent_apply_from_sync() {
    assert_eq!(
        change_of("emoji.tone", Some("3")),
        Some(Change::EmojiTone(Some(Tone::Medium)))
    );
    assert_eq!(
        change_of("emoji.tone", Some("1")),
        Some(Change::EmojiTone(Some(Tone::Light)))
    );
    assert_eq!(change_of("emoji.tone", Some("9")), None);
    assert_eq!(change_of("emoji.tone", Some("")), None);
    assert_eq!(change_of("emoji.tone", None), Some(Change::EmojiTone(None)));
    let list = vec![unicode("\u{1f44d}"), custom(5)];
    let value = encode_recent(&list);
    assert_eq!(
        change_of("emoji.recent", Some(&value)),
        Some(Change::EmojiRecent(list))
    );
    assert_eq!(change_of("emoji.recent", Some("%%")), None);
    assert_eq!(
        change_of("emoji.recent", None),
        Some(Change::EmojiRecent(Vec::new()))
    );
    // Both are synced settings of the core.
    assert!(crate::features::sync::is_synced("emoji.tone"));
    assert!(crate::features::sync::is_synced("emoji.recent"));
}

// ---- the runtime over a fake ---------------------------------------------------------------------------------------------

/// A record the core would hold.
#[derive(Clone)]
struct Rec {
    blob: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
    meta: PictureMeta,
}

struct Fake {
    online: AtomicBool,
    cache: ImageCache,
    state: Mutex<EmojiState>,
    calls: Mutex<Vec<String>>,
    processed: AtomicUsize,
    fetches: AtomicUsize,
    puts: Mutex<VecDeque<Result<(), ApiError>>>,
    confirms: Mutex<VecDeque<Result<(), ApiError>>>,
    deletes: Mutex<VecDeque<Result<(), ApiError>>>,
    adds: Mutex<VecDeque<Result<(), SendFail>>>,
    records: Mutex<HashMap<[u8; 16], Rec>>,
    rows: Mutex<Option<Vec<Row>>>,
    serve: Mutex<Option<Vec<u8>>>,
    fetch_error: Mutex<Option<ApiError>>,
    src: Vec<u8>,
}

impl Fake {
    fn new() -> Self {
        Self {
            online: AtomicBool::new(true),
            cache: ImageCache::memory(),
            state: Mutex::default(),
            calls: Mutex::default(),
            processed: AtomicUsize::new(0),
            fetches: AtomicUsize::new(0),
            puts: Mutex::default(),
            confirms: Mutex::default(),
            deletes: Mutex::default(),
            adds: Mutex::default(),
            records: Mutex::default(),
            rows: Mutex::default(),
            serve: Mutex::default(),
            fetch_error: Mutex::default(),
            src: png(20, 20),
        }
    }

    fn call(&self, what: &str) {
        self.calls.lock().unwrap().push(what.to_owned());
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// A record for `id` whose blob is garbage when fetched.
    fn record(&self, id: [u8; 16], blob: [u8; 32]) {
        self.records.lock().unwrap().insert(
            id,
            Rec {
                blob,
                key: [3; 32],
                nonce: [4; 12],
                size: 10,
                meta: PictureMeta {
                    mime: PictureMime::Png,
                    animated: false,
                    width: 128,
                    height: 128,
                    main: Part { offset: 0, len: 10 },
                    still: None,
                },
            },
        );
    }

    /// A record for `id` of a real sealed emoji; what the instance serves is its stored bytes.
    fn real_record(&self, id: [u8; 16]) -> [u8; 32] {
        let done = process_emoji(&self.src).unwrap();
        let (key, nonce) = ([9u8; 32], [8u8; 12]);
        let stored = seal_picture(AAD_EMOJI, &key, &nonce, &done.plain);
        let blob = dilla_core::attachment::blob_id(&stored);
        self.records.lock().unwrap().insert(
            id,
            Rec {
                blob,
                key,
                nonce,
                size: done.plain.len() as u64,
                meta: done.picture,
            },
        );
        *self.serve.lock().unwrap() = Some(stored);
        blob
    }

    fn catalog(&self, names: &[(&str, [u8; 16])]) {
        self.state.lock().unwrap().catalogs.insert(
            C1,
            names
                .iter()
                .map(|(n, id)| CustomEmoji {
                    id: *id,
                    name: (*n).to_owned(),
                    shown: (*n).to_owned(),
                    animated: false,
                    uploader: ME,
                    ready: None,
                    bad: false,
                })
                .collect(),
        );
    }

    fn entry(&self, id: [u8; 16]) -> CustomEmoji {
        self.state.lock().unwrap().catalogs[&C1]
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .expect("the entry")
    }
}

#[async_trait::async_trait]
impl Ports for Fake {
    fn online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }
    fn cache(&self) -> &ImageCache {
        &self.cache
    }
    fn publish(&self, f: Box<dyn FnOnce(&mut EmojiState) + Send>) {
        f(&mut self.state.lock().unwrap());
    }
    fn still_only(&self) -> bool {
        false
    }
    fn names(&self, community: CommunityId) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .catalogs
            .get(&community)
            .map(|c| c.iter().map(|e| e.name.clone()).collect())
            .unwrap_or_default()
    }
    async fn process(&self, src: Vec<u8>) -> Result<ProcessedEmoji, PictureRefused> {
        self.processed.fetch_add(1, Ordering::SeqCst);
        process_emoji(&src)
    }
    async fn prepare(
        &self,
        _community: CommunityId,
        _plain: Vec<u8>,
        _meta: EmojiMeta,
    ) -> Result<([u8; 16], [u8; 32], Vec<u8>), String> {
        self.call("prepare");
        Ok((A, BLOB_A, vec![1, 2, 3]))
    }
    async fn put(&self, _c: CommunityId, _b: [u8; 32], _s: Vec<u8>) -> Result<(), ApiError> {
        self.call("put");
        self.puts.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }
    async fn confirm(&self, _c: CommunityId, _b: [u8; 32]) -> Result<(), ApiError> {
        self.call("confirm");
        self.confirms.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }
    async fn delete(&self, _c: CommunityId, _b: [u8; 32]) -> Result<(), ApiError> {
        self.call("delete");
        self.deletes.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }
    async fn discard(&self, _asset: [u8; 16]) {
        self.call("discard");
    }
    async fn send_add(&self, _c: CommunityId, _a: [u8; 16]) -> Result<(), SendFail> {
        self.call("send_add");
        self.adds.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }
    async fn send_remove(&self, _c: CommunityId, _a: [u8; 16]) -> Result<(), SendFail> {
        self.call("send_remove");
        Ok(())
    }
    async fn refresh(&self, _c: CommunityId) {
        self.call("refresh");
    }
    async fn rows(&self, _c: CommunityId) -> Option<Vec<Row>> {
        self.rows.lock().unwrap().clone()
    }
    async fn sealed(&self, _c: CommunityId, id: [u8; 16]) -> Option<Sealed> {
        let r = self.records.lock().unwrap().get(&id).cloned()?;
        Some(Sealed {
            blob: r.blob,
            key: r.key,
            nonce: r.nonce,
            size: r.size,
            meta: r.meta,
        })
    }
    async fn fetch(
        &self,
        _c: CommunityId,
        _b: [u8; 32],
        _cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        if let Some(e) = self.fetch_error.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(Some(
            self.serve.lock().unwrap().clone().unwrap_or(vec![1; 26]),
        ))
    }
}

async fn download_all(rt: &Runtime, fake: &Fake) -> usize {
    let plan = pump(rt, fake).await;
    let n = plan.len();
    for d in plan {
        run_download(rt, fake, d).await;
    }
    n
}

#[tokio::test]
async fn a_bad_blob_is_never_refetched_until_a_new_record() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.catalog(&[("old", A), ("new", B)]);
    fake.record(A, BLOB_A);
    rt.want(C1, A);
    assert_eq!(download_all(&rt, &fake).await, 1);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    // The garbage did not open: bad in the cache and the state, never ready.
    assert_eq!(fake.cache.get(&BLOB_A), Cached::Bad);
    assert!(fake.entry(A).bad && fake.entry(A).ready.is_none());
    // Asked again, however long after: no fetch.
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(3600)).await;
    for _ in 0..3 {
        rt.want(C1, A);
        assert_eq!(download_all(&rt, &fake).await, 0);
    }
    // A restart keeps the bad mark in the cache.
    let again = Runtime::default();
    again.want(C1, A);
    assert_eq!(download_all(&again, &fake).await, 0);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    // A new record is another emoji (its id is derived from its blob): it is fetched.
    fake.record(B, BLOB_B);
    rt.want(C1, B);
    assert_eq!(download_all(&rt, &fake).await, 1);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
    assert_eq!(fake.cache.get(&BLOB_B), Cached::Bad);
}

#[tokio::test]
async fn a_good_emoji_is_cached_and_told_ready_once() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.catalog(&[("party", A)]);
    let blob = fake.real_record(A);
    rt.want(C1, A);
    assert_eq!(download_all(&rt, &fake).await, 1);
    assert!(matches!(fake.cache.get(&blob), Cached::Plain(_)));
    assert_eq!(fake.entry(A).ready, Some(blob));
    assert!(!fake.entry(A).bad);
    let decoded = fake.state.lock().unwrap().decoded;
    assert!(decoded > 0);
    // Held: asked again, nothing is fetched and nothing is told again.
    rt.want(C1, A);
    assert_eq!(download_all(&rt, &fake).await, 0);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    assert_eq!(fake.state.lock().unwrap().decoded, decoded);
}

#[tokio::test]
async fn at_most_four_downloads_run_at_once() {
    let rt = Runtime::default();
    let fake = Fake::new();
    for n in 0..7u8 {
        fake.record([n; 16], [n + 100; 32]);
        rt.want(C1, [n; 16]);
    }
    let first = pump(&rt, &fake).await;
    assert_eq!(first.len(), 4);
    // The four are in flight: nothing more is claimed until one is done.
    assert!(pump(&rt, &fake).await.is_empty());
    run_download(&rt, &fake, first[0]).await;
    assert_eq!(pump(&rt, &fake).await.len(), 1);
    // Offline claims none.
    fake.online.store(false, Ordering::SeqCst);
    for d in &first[1..] {
        run_download(&rt, &fake, *d).await;
    }
    assert!(pump(&rt, &fake).await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_failed_download_backs_off_from_5_seconds_and_doubles() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.record(A, BLOB_A);
    rt.want(C1, A);
    *fake.fetch_error.lock().unwrap() = Some(api(500, "E_INTERNAL"));
    assert_eq!(download_all(&rt, &fake).await, 1);
    // Waiting out 5 s: not before.
    tokio::time::advance(std::time::Duration::from_secs(4)).await;
    assert_eq!(download_all(&rt, &fake).await, 0);
    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    assert_eq!(download_all(&rt, &fake).await, 1);
    // The second failure waits 10 s.
    tokio::time::advance(std::time::Duration::from_secs(9)).await;
    assert_eq!(download_all(&rt, &fake).await, 0);
    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    assert_eq!(download_all(&rt, &fake).await, 1);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 3);
    // A failure is not a bad mark: the cache holds nothing for it.
    assert_eq!(fake.cache.get(&BLOB_A), Cached::Absent);
}

#[tokio::test]
async fn a_want_whose_record_is_gone_is_dropped() {
    let rt = Runtime::default();
    let fake = Fake::new();
    rt.want(C1, A);
    assert_eq!(download_all(&rt, &fake).await, 0);
    assert!(rt.wants_of(C1).is_empty());
}

fn rows(list: &[(&str, [u8; 16], u64)]) -> Vec<Row> {
    list.iter()
        .map(|(n, id, suffix)| Row {
            id: *id,
            name: (*n).to_owned(),
            animated: false,
            uploader: ME,
            suffix: *suffix,
        })
        .collect()
}

#[tokio::test]
async fn the_catalog_publishes_shown_names_and_keeps_marks() {
    let rt = Runtime::default();
    let fake = Fake::new();
    *fake.rows.lock().unwrap() = Some(rows(&[("Party", A, 0), ("party", B, 2)]));
    refresh_catalog(&rt, &fake, C1).await;
    let shown: Vec<String> = fake.state.lock().unwrap().catalogs[&C1]
        .iter()
        .map(|e| e.shown.clone())
        .collect();
    assert_eq!(shown, ["Party", "party~2"]);
    // A held emoji stays ready across a re-read; one the catalog dropped is no longer wanted.
    let blob = fake.real_record(A);
    rt.want(C1, A);
    rt.want(C1, B);
    download_all(&rt, &fake).await;
    *fake.rows.lock().unwrap() = Some(rows(&[("Party", A, 0)]));
    refresh_catalog(&rt, &fake, C1).await;
    assert_eq!(fake.entry(A).ready, Some(blob));
    assert_eq!(fake.state.lock().unwrap().catalogs[&C1].len(), 1);
    assert!(rt.wants_of(C1).iter().all(|id| *id == A));
    // The state resolves only the community's own catalog.
    let state = fake.state.lock().unwrap();
    assert!(state.resolve(Some(C1), &A).is_some());
    assert!(state.resolve(Some(CommunityId([0x52; 16])), &A).is_none());
    assert!(state.resolve(None, &A).is_none());
}

#[tokio::test]
async fn add_refuses_a_taken_name_case_folded_before_processing() {
    let fake = Fake::new();
    fake.catalog(&[("Party", A)]);
    let r = add_with(&fake, C1, fake.src.clone(), "party".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Taken));
    let r = add_with(&fake, C1, fake.src.clone(), "PARTY".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Taken));
    let r = add_with(&fake, C1, fake.src.clone(), "a".to_owned()).await;
    assert_eq!(r, Err(EmojiError::BadName));
    let r = add_with(&fake, C1, fake.src.clone(), "no-dash".to_owned()).await;
    assert_eq!(r, Err(EmojiError::BadName));
    fake.online.store(false, Ordering::SeqCst);
    let r = add_with(&fake, C1, fake.src.clone(), "fresh".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Offline));
    // None of them processed or sent anything.
    assert_eq!(fake.processed.load(Ordering::SeqCst), 0);
    assert!(fake.calls().is_empty());
    assert_eq!(
        fake.state.lock().unwrap().adding,
        Some(AddStep::Failed("emoji.error.offline"))
    );
    // A name another community holds is free here.
    fake.online.store(true, Ordering::SeqCst);
    let r = add_with(
        &fake,
        CommunityId([0x52; 16]),
        fake.src.clone(),
        "party".to_owned(),
    )
    .await;
    assert_eq!(r, Ok(()));
}

#[tokio::test]
async fn add_runs_its_steps_in_order() {
    let fake = Fake::new();
    let r = add_with(&fake, C1, fake.src.clone(), "party".to_owned()).await;
    assert_eq!(r, Ok(()));
    assert_eq!(
        fake.calls(),
        [
            "prepare", "put", "confirm", "refresh", "send_add", "refresh"
        ]
    );
    assert_eq!(fake.state.lock().unwrap().adding, None);
    // A file the pipeline refuses is refused before anything is sealed.
    let fake = Fake::new();
    let r = add_with(&fake, C1, b"not an image".to_vec(), "party".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Refused(PictureRefused::Format)));
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn add_maps_409_to_limit_and_403_to_forbidden() {
    let fake = Fake::new();
    *fake.puts.lock().unwrap() = VecDeque::from([
        Err(api(409, "E_ASSET_LIMIT")),
        Err(api(403, "E_FORBIDDEN")),
        Err(api(500, "E_INTERNAL")),
    ]);
    let add = |name: &str| add_with(&fake, C1, fake.src.clone(), name.to_owned());
    assert_eq!(add("one_").await, Err(EmojiError::Limit));
    assert_eq!(
        fake.state.lock().unwrap().adding,
        Some(AddStep::Failed("emoji.error.limit"))
    );
    // A refusal of the PUT left no reference: nothing is deleted, the unsent add is dropped so the name is free.
    assert_eq!(fake.calls(), ["prepare", "put", "discard"]);
    assert_eq!(add("two_").await, Err(EmojiError::Forbidden));
    assert_eq!(
        fake.state.lock().unwrap().adding,
        Some(AddStep::Failed("emoji.error.forbidden"))
    );
    // A 5xx may have left a reference: it is deleted, and once that answered, the unsent add goes.
    let before = fake.calls().len();
    assert_eq!(add("three").await, Err(EmojiError::Failed));
    assert_eq!(
        fake.calls()[before..],
        ["prepare", "put", "delete", "discard"]
    );
    // A 5xx whose delete fails keeps the unsent add for the outbox's own deadline.
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(500, "E_INTERNAL"))]);
    *fake.deletes.lock().unwrap() = VecDeque::from([Err(api(500, "E_INTERNAL"))]);
    let before = fake.calls().len();
    assert_eq!(add("four").await, Err(EmojiError::Failed));
    assert_eq!(fake.calls()[before..], ["prepare", "put", "delete"]);
    // A refused confirm deletes the reference.
    *fake.confirms.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT"))]);
    let before = fake.calls().len();
    assert_eq!(add("five_").await, Err(EmojiError::Limit));
    assert_eq!(
        fake.calls()[before..],
        ["prepare", "put", "confirm", "delete", "discard"]
    );
}

#[tokio::test]
async fn add_withdraws_a_reference_the_core_would_not_send() {
    let fake = Fake::new();
    *fake.adds.lock().unwrap() = VecDeque::from([Err(SendFail::Core("E_ASSET_CLOCK".to_owned()))]);
    let r = add_with(&fake, C1, fake.src.clone(), "party".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Failed));
    assert_eq!(
        fake.calls(),
        [
            "prepare", "put", "confirm", "refresh", "send_add", "delete", "discard", "refresh"
        ]
    );
    // The instance's refusal of the upload maps like the others.
    let fake = Fake::new();
    *fake.adds.lock().unwrap() = VecDeque::from([Err(SendFail::Api(api(403, "E_FORBIDDEN")))]);
    let r = add_with(&fake, C1, fake.src.clone(), "party".to_owned()).await;
    assert_eq!(r, Err(EmojiError::Forbidden));
}

#[tokio::test]
async fn remove_deletes_the_reference_then_sends_the_hint() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.record(A, BLOB_A);
    rt.want(C1, A);
    assert_eq!(remove_with(&rt, &fake, C1, A).await, Ok(()));
    assert_eq!(fake.calls(), ["delete", "send_remove", "refresh"]);
    assert!(rt.wants_of(C1).is_empty());
    // A refused delete sends no hint.
    let fake = Fake::new();
    fake.record(A, BLOB_A);
    *fake.deletes.lock().unwrap() = VecDeque::from([Err(api(403, "E_FORBIDDEN"))]);
    assert_eq!(
        remove_with(&rt, &fake, C1, A).await,
        Err(EmojiError::Forbidden)
    );
    assert_eq!(fake.calls(), ["delete"]);
    // An emoji the core does not hold is nothing to delete.
    let fake = Fake::new();
    assert_eq!(remove_with(&rt, &fake, C1, B).await, Ok(()));
    assert_eq!(fake.calls(), ["refresh"]);
}

#[test]
fn error_keys_are_distinct() {
    let all = [
        EmojiError::Offline,
        EmojiError::Refused(PictureRefused::Format),
        EmojiError::BadName,
        EmojiError::Taken,
        EmojiError::Limit,
        EmojiError::Forbidden,
        EmojiError::Failed,
    ];
    let mut keys: Vec<&str> = all.iter().map(EmojiError::key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all.len());
}

#[tokio::test]
async fn no_log_line_names_emoji() {
    let logs = crate::features::avatars::tests::capture();
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.catalog(&[("Hushname", A)]);
    // A taken name, a refused PUT, a refused confirm, a withdrawn add, a bad fetch, an oversized record, a remove.
    let _ = add_with(&fake, C1, fake.src.clone(), "hushname".to_owned()).await;
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(500, "E_INTERNAL"))]);
    let _ = add_with(&fake, C1, fake.src.clone(), "Secretname".to_owned()).await;
    *fake.confirms.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT"))]);
    let _ = add_with(&fake, C1, fake.src.clone(), "Secretname".to_owned()).await;
    *fake.adds.lock().unwrap() = VecDeque::from([Err(SendFail::Core("E_ASSET_CLOCK".to_owned()))]);
    let _ = add_with(&fake, C1, fake.src.clone(), "Secretname".to_owned()).await;
    fake.record(A, BLOB_A);
    rt.want(C1, A);
    download_all(&rt, &fake).await;
    fake.record(B, BLOB_B);
    fake.records.lock().unwrap().get_mut(&B).unwrap().size = 10_000_000;
    rt.want(C1, B);
    download_all(&rt, &fake).await;
    let _ = remove_with(&rt, &fake, C1, A).await;
    let lines = logs.0.lock().unwrap().clone();
    let ours: Vec<&String> = lines.iter().filter(|l| l.starts_with("emoji:")).collect();
    assert!(
        ours.iter().any(|l| l.contains("marked bad")),
        "the bad fetch logged its line: {ours:?}"
    );
    assert!(ours.iter().any(|l| l.contains("PUT refused")), "{ours:?}");
    let forbidden = [
        "Secretname".to_owned(),
        "Hushname".to_owned(),
        "hushname".to_owned(),
        hex(&A),
        hex(&B),
        hex(&BLOB_A),
        hex(&BLOB_B),
        hex(&C1.0),
        format!("{A:?}"),
        format!("{BLOB_A:?}"),
    ];
    for line in &lines {
        for id in &forbidden {
            assert!(
                !line.contains(id.as_str()),
                "a log line names an emoji: {line}"
            );
        }
    }
    // The Debug forms never print a name, an emoji id or a blob (a community's id prints as it does everywhere).
    let state = fake.state.lock().unwrap();
    let shown = format!("{state:?} {:?} {:?}", custom(1), unicode("\u{1f600}"));
    for id in forbidden.iter().filter(|f| **f != hex(&C1.0)) {
        assert!(!shown.contains(id.as_str()), "{shown}");
    }
}

#[test]
fn error_keys_are_the_plans_strings() {
    use PictureRefused::*;
    let cases = [
        (EmojiError::Offline, "emoji.error.offline"),
        (EmojiError::BadName, "emoji.error.badName"),
        (EmojiError::Taken, "emoji.error.taken"),
        (EmojiError::Limit, "emoji.error.limit"),
        (EmojiError::Forbidden, "emoji.error.forbidden"),
        (EmojiError::Failed, "emoji.error.failed"),
        (EmojiError::Refused(Format), "emoji.error.format"),
        (EmojiError::Refused(Undecodable), "emoji.error.format"),
        (EmojiError::Refused(TooLarge), "emoji.error.tooLarge"),
        (EmojiError::Refused(TooManyPixels), "emoji.error.pixels"),
        (EmojiError::Refused(TooManyFrames), "emoji.error.frames"),
        (EmojiError::Refused(TooLong), "emoji.error.long"),
        (
            EmojiError::Refused(AnimatedTooLarge),
            "emoji.error.animatedTooLarge",
        ),
    ];
    for (e, key) in cases {
        assert_eq!(e.key(), key, "{e:?}");
    }
}
