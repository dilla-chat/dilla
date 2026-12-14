//! The streaming linear resampler (mono): the devices' rate conversion ([`crate::devices`]) and the soundboard's clip
//! decoding (dilla-desktop's `soundboard::clip`) share this one copy.

/// Samples reserved per real-time scratch buffer (about 170 ms at 48 kHz).
pub(crate) const SCRATCH: usize = 8192;

/// A streaming linear resampler (mono). Voice-grade; the common case (48 kHz devices) bypasses it.
pub struct Linear {
    step: f64,
    pos: f64,
    last: f32,
    /// Scratch, reserved once: a callback never allocates unless the device delivers more than
    /// [`SCRATCH`] samples at once.
    buf: Vec<f32>,
}

impl Linear {
    /// A resampler from `from` Hz to `to` Hz (both above 0).
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            step: f64::from(from) / f64::from(to),
            pos: 0.0,
            last: 0.0,
            buf: Vec::with_capacity(SCRATCH),
        }
    }

    /// Appends to `out` the samples `input` (the next block of the stream) gives at the output rate. The state carries
    /// over between calls, so a stream fed in blocks of any size comes out as if fed at once.
    pub fn run(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.clear();
        self.buf.push(self.last);
        self.buf.extend_from_slice(input);
        let buf = &self.buf;
        loop {
            let i = self.pos as usize;
            if i + 1 >= buf.len() {
                break;
            }
            let frac = (self.pos - i as f64) as f32;
            out.push(buf[i] + (buf[i + 1] - buf[i]) * frac);
            self.pos += self.step;
        }
        self.pos -= (buf.len() - 1) as f64;
        self.last = buf[buf.len() - 1];
    }
}

/// The scratch held the last block's samples: a soundboard clip's plaintext, or a call's audio. Zeroized when it goes.
impl Drop for Linear {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.buf);
        self.last = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_rate_passes_samples_through_one_sample_late() {
        let mut r = Linear::new(48_000, 48_000);
        let mut out = Vec::new();
        r.run(&[0.5, -0.25, 1.0], &mut out);
        assert_eq!(out, vec![0.0, 0.5, -0.25]);
        out.clear();
        r.run(&[0.0], &mut out);
        assert_eq!(out, vec![1.0]);
    }

    #[test]
    fn rates_convert_by_their_ratio_whatever_the_block_size() {
        let input: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut whole = Vec::new();
        Linear::new(44_100, 48_000).run(&input, &mut whole);
        assert!(whole.len().abs_diff(48_000) <= 1, "{}", whole.len());
        let mut blocks = Vec::new();
        let mut r = Linear::new(44_100, 48_000);
        for chunk in input.chunks(441) {
            r.run(chunk, &mut blocks);
        }
        assert_eq!(whole.len(), blocks.len());
        for (a, b) in whole.iter().zip(&blocks) {
            assert!((a - b).abs() < 1e-4);
        }
        let mut down = Vec::new();
        Linear::new(48_000, 16_000).run(&[0.0; 48_000], &mut down);
        assert!(down.len().abs_diff(16_000) <= 1, "{}", down.len());
    }

    #[test]
    fn interpolates_between_neighbours() {
        let mut r = Linear::new(1, 2);
        let mut out = Vec::new();
        r.run(&[1.0, 3.0], &mut out);
        assert_eq!(out, vec![0.0, 0.5, 1.0, 2.0]);
    }
}
