//! The soundboard (soundboard plan, Tasks 9 and 10).
//!
//! - [`clip`]: a picked file decoded, trimmed and levelled into the canonical clip, and its waveform for the dialog.
//! - [`player`]: plays the call's sounds and the previews into the call's own speaker mix.

pub mod clip;
pub mod player;
