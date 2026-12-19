//! The consoles' AC-coupled audio output.
//!
//! The Mega Drive's and the Master System's audio outputs pass through
//! coupling capacitors, so the DC offset of the unipolar PSG and of the
//! YM2612's DAC never reaches the speaker, and a volume change does not move
//! the waveform's centre. GPGX's output buffer applies the same high-pass,
//! with a time constant of 11.6 ms (512 samples at 44,100 Hz, measured from a
//! DAC step). This filter has that time constant at the system's own rate, in
//! integer arithmetic so every platform produces the same samples.

use crate::state::{StateReader, StateWriter};

/// Time constant in microseconds.
const TAU_US: u64 = 11_610;

#[derive(Clone, Copy, Debug)]
pub struct DcBlock {
    /// Leak per sample, in 1/65536: 65536 / (time constant in samples).
    leak: i64,
    last: [i32; 2],
    /// Output level with 16 fraction bits.
    level: [i64; 2],
    /// Pass the mix through unfiltered (tests of exact mixer levels).
    pub bypass: bool,
}

impl DcBlock {
    pub fn new(sample_rate: u32) -> Self {
        let samples_per_tau = (sample_rate.max(1) as u64 * TAU_US + 500_000) / 1_000_000;
        Self {
            leak: (65_536 / samples_per_tau.max(1)) as i64,
            last: [0; 2],
            level: [0; 2],
            bypass: false,
        }
    }

    /// Filter one stereo sample of the mix and clip it to 16 bits.
    pub fn output(&mut self, l: i32, r: i32) -> (i16, i16) {
        if self.bypass {
            return (l.clamp(-32768, 32767) as i16, r.clamp(-32768, 32767) as i16);
        }
        let mut out = [0i16; 2];
        for (i, x) in [l, r].into_iter().enumerate() {
            // Wrap even for damaged states. Clip directly from the
            // accumulator to the output range before narrowing.
            let level = &mut self.level[i];
            *level = level.wrapping_add((x.wrapping_sub(self.last[i]) as i64) << 16);
            *level = level.wrapping_sub(level.wrapping_mul(self.leak) >> 16);
            self.last[i] = x;
            out[i] = (*level >> 16).clamp(-32768, 32767) as i16;
        }
        (out[0], out[1])
    }

    /// Apply a run of identical samples. Only the first has an input
    /// delta. Mono with matching histories needs one decay per sample.
    pub(crate) fn repeat(&mut self, l: i32, r: i32, count: u32, audio: &mut Vec<i16>) {
        debug_assert!(count > 0);
        let (a, b) = self.output(l, r);
        audio.extend_from_slice(&[a, b]);
        if self.bypass {
            for _ in 1..count {
                audio.extend_from_slice(&[a, b]);
            }
        } else if self.level == [0; 2] {
            // With no new input delta the exact zero state stays put.
            audio.resize(audio.len() + 2 * (count as usize - 1), 0);
        } else if self.level[0] == self.level[1] {
            let mut level = self.level[0];
            for _ in 1..count {
                level = level.wrapping_sub(level.wrapping_mul(self.leak) >> 16);
                let sample = (level >> 16).clamp(-32768, 32767) as i16;
                audio.extend_from_slice(&[sample, sample]);
            }
            self.level = [level; 2];
        } else {
            for _ in 1..count {
                let (a, b) = self.output(l, r);
                audio.extend_from_slice(&[a, b]);
            }
        }
    }

    /// Forget the signal history (power-on and reset).
    pub fn clear(&mut self) {
        self.last = [0; 2];
        self.level = [0; 2];
    }

    pub fn save(&self, w: &mut StateWriter) {
        for i in 0..2 {
            w.i32(self.last[i]);
            w.u64(self.level[i] as u64);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        for i in 0..2 {
            self.last[i] = r.i32();
            self.level[i] = r.u64() as i64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_block_removes_an_offset_with_gpgx_time_constant() {
        let rate = 44_100;
        let mut f = DcBlock::new(rate);
        // A step of 8000 decays to 1/e after the time constant (512 samples).
        let first = f.output(8000, 8000).0;
        assert_eq!(first, 7984); // a leak of 1/512 applies to the first sample too
        let mut v = first;
        for _ in 1..512 {
            v = f.output(8000, 8000).0;
        }
        assert!((2900..=3000).contains(&v), "{v} after one time constant");
        for _ in 0..20 * 512 {
            v = f.output(8000, 8000).0;
        }
        assert_eq!(v, 0);
        // Once settled, a tone keeps its amplitude around zero.
        let mut f = DcBlock::new(53_267);
        let (mut lo, mut hi) = (0, 0);
        for i in 0..53_267 {
            let x = if (i / 60) % 2 == 0 { 3000 } else { 1000 }; // 444 Hz square, offset 2000
            let y = f.output(x, x).0;
            if i > 20_000 {
                (lo, hi) = (lo.min(y), hi.max(y));
            }
        }
        assert!(
            (-1100..=-1000).contains(&lo) && (1000..=1100).contains(&hi),
            "{lo}..{hi}"
        );
        // Bypass returns the clipped mix.
        let mut f = DcBlock::new(rate);
        f.bypass = true;
        assert_eq!(f.output(40_000, -5), (32767, -5));
    }

    #[test]
    fn repeated_samples_preserve_stereo_and_filter_history() {
        for bypass in [false, true] {
            let mut batched = DcBlock::new(44_744);
            batched.bypass = bypass;
            let mut scalar = batched;
            let mut got = Vec::new();
            let mut expected = Vec::new();
            for (l, r, n) in [
                (5000, 5000, 1),
                (5000, 5000, 1000),
                (i32::MIN, i32::MIN, 50),
                (40000, -40000, 37),
                (0, 0, 512),
            ] {
                batched.repeat(l, r, n, &mut got);
                for _ in 0..n {
                    let (a, b) = scalar.output(l, r);
                    expected.extend_from_slice(&[a, b]);
                }
                assert_eq!(got, expected);
                assert_eq!(batched.last, scalar.last);
                assert_eq!(batched.level, scalar.level);
            }
        }
    }

    #[test]
    fn a_damaged_state_cannot_overflow() {
        let mut w = StateWriter::new();
        for (last, level) in [(i32::MIN, i64::MAX), (i32::MAX, i64::MIN)] {
            w.i32(last);
            w.u64(level as u64);
        }
        let mut f = DcBlock::new(44_100);
        let mut r = StateReader::new(&w.buf);
        f.load(&mut r);
        assert!(!r.bad && r.at_end());
        for _ in 0..64 {
            f.output(8000, -8000);
        }
    }
}
