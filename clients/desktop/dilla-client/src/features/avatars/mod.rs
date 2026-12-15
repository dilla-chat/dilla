//! Profile pictures and server icons (wire 9): the image pipeline that turns a chosen file into the stored picture
//! ([`image::process`]), the checks and decode of a received one ([`image::decode_stored`]), the encrypted on-disk
//! cache of decrypted pictures and the decoded in-memory LRU ([`cache`]). Everything here is pure apart from the
//! cache's database work, so a caller runs it on a blocking thread. Nothing here logs picture bytes, ids or paths.

pub mod cache;
pub mod image;

pub use cache::{Cached, DECODED_BUDGET, DecodedLru, ImageCache, ImageCacheError};
pub use image::{
    ANIMATED_OUT, Crop, MAX_ANIMATED_BYTES, MAX_ANIMATED_SIDE, MAX_DURATION, MAX_FRAMES,
    MAX_INPUT_BYTES, MAX_STILL_SIDE, MAX_STORED, Picture, PictureRefused, Probe, Processed,
    RgbaFrame, STILL_OUT, decode_stored, decode_stored_still, probe, process,
};
