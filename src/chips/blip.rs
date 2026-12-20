//! Band-limited step synthesizer (BLEP) for the SN76489 PSG.
//!
//! Converts piecewise-constant PSG transitions at sub-sample offsets into a
//! band-limited output stream at the console's native sample rate (53,267 Hz
//! on the Mega Drive, 44,744 Hz on the Master System family). Uses a 32-tap,
//! 64-phase linearly interpolated Kaiser-windowed sinc impulse in fixed-point
//! integer arithmetic so ultrasonic periods (0-3) and high-rate noise do not
//! alias into the audible or Nyquist bands, while preserving exact DC gain
//! and cross-platform determinism.

use crate::state::{StateReader, StateWriter};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// Impulse width in output samples (power of two).
pub const WIDTH: usize = 32;
/// Integer group delay in output samples at `frac = 0`, used to delay
/// non-BLEP channels (FM/DAC) so they stay phase-aligned with the PSG.
pub const DELAY: usize = WIDTH / 2 - 1;
/// Table phase subdivisions; `set` takes a 14-bit sub-sample offset `0..FINE`
/// and linearly interpolates between adjacent phases with exact DC sum.
const PHASES: usize = 64;
const SUB_SHIFT: u32 = 8;
const SUB_SCALE: i32 = 1 << SUB_SHIFT;
pub const FINE: usize = PHASES << SUB_SHIFT;
const SHIFT: u32 = 14;
const SCALE: i32 = 1 << SHIFT;
/// Low-pass cutoff as a fraction of the output sample rate (19.2 kHz at
/// 44.7 kHz SMS, 22.9 kHz at 53.3 kHz Mega Drive).
const CUTOFF: f64 = 0.43;
/// Kaiser window beta (~76 dB stopband attenuation).
const BETA: f64 = 7.5;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half_x2 = 0.25 * x * x;
    for k in 1..=25 {
        term *= half_x2 / ((k * k) as f64);
        sum += term;
        if term < 1e-15 * sum {
            break;
        }
    }
    sum
}

fn kernel() -> &'static [[i32; 2 * WIDTH]; PHASES + 1] {
    static K: OnceLock<[[i32; 2 * WIDTH]; PHASES + 1]> = OnceLock::new();
    K.get_or_init(|| {
        let mut table = [[0i32; 2 * WIDTH]; PHASES + 1];
        let inv_i0 = 1.0 / bessel_i0(BETA);
        let half = (WIDTH as f64) * 0.5;
        for (p, row) in table.iter_mut().enumerate() {
            let frac = p as f64 / PHASES as f64;
            let mut raw = [0.0f64; WIDTH];
            let mut sum = 0.0;
            for (k, slot) in raw.iter_mut().enumerate() {
                let x = k as f64 - DELAY as f64 - frac;
                let u = x / (half + 0.5);
                let win = if u.abs() < 1.0 {
                    bessel_i0(BETA * (1.0 - u * u).sqrt()) * inv_i0
                } else {
                    0.0
                };
                let sinc = if x.abs() < 1e-12 {
                    2.0 * CUTOFF
                } else {
                    (2.0 * PI * CUTOFF * x).sin() / (PI * x)
                };
                *slot = sinc * win;
                sum += *slot;
            }
            let mut total = 0i32;
            for (k, &v) in raw.iter().enumerate() {
                let q = (v / sum * SCALE as f64).round() as i32;
                row[k] = q;
                total += q;
            }
            // Absorb rounding residual into the centre tap so every phase has
            // exact unit DC gain (zero long-term integrator drift).
            row[WIDTH / 2] += SCALE - total;
            // Two copies make every rotation one contiguous row.
            row.copy_within(..WIDTH, WIDTH);
        }
        table
    })
}

#[derive(Clone, Debug)]
pub struct Blip {
    // Keep the right channel as a difference from the left until
    // consumption. A mono transition then updates just one impulse row.
    left: [i32; WIDTH],
    difference: [i32; WIDTH],
    pos: usize,
    acc: [i32; 2],
    last: [i32; 2],
}

impl Default for Blip {
    fn default() -> Self {
        Self::new()
    }
}

impl Blip {
    pub fn new() -> Self {
        Self {
            left: [0; WIDTH],
            difference: [0; WIDTH],
            pos: 0,
            acc: [0; 2],
            last: [0; 2],
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Record a new target level `(l, r)` at sub-sample position `frac / period`
    /// (`0 <= frac < period`).
    pub fn set(&mut self, l: i32, r: i32, frac: u32, period: u32) {
        // The arithmetic wraps, as a release build's does, so that levels and
        // sums from a damaged save state cannot panic a debug build.
        let dl = l.wrapping_sub(self.last[0]);
        let dr = r.wrapping_sub(self.last[1]);
        if dl == 0 && dr == 0 {
            return;
        }
        self.last = [l, r];
        let fine = ((frac.min(period.saturating_sub(1)) as usize) * FINE) / period.max(1) as usize;
        let p = fine >> SUB_SHIFT;
        let mu = (fine & (SUB_SCALE as usize - 1)) as i32;
        let table = kernel();
        // Move the taps instead of splitting the destination into two
        // variable runs. Tap zero still lands at pos. Both loops below
        // now cover the same fixed number of samples at every position.
        let start = WIDTH - self.pos;
        let h0 = &table[p][start..start + WIDTH];
        let h1 = &table[p + 1][start..start + WIDTH];
        // Split each delta so d0 + d1 == d exactly, keeping exact unit DC gain.
        let split = |d: i32| {
            let d1 = d.wrapping_mul(mu) >> SUB_SHIFT;
            (d.wrapping_sub(d1), d1)
        };
        let (dl0, dl1) = split(dl);
        let (dr0, dr1) = split(dr);
        let add = |row: &mut [i32; WIDTH], d0: i32, d1: i32| {
            for i in 0..WIDTH {
                let v = d0.wrapping_mul(h0[i]).wrapping_add(d1.wrapping_mul(h1[i]));
                row[i] = row[i].wrapping_add(v);
            }
        };
        if dl != 0 {
            add(&mut self.left, dl0, dl1);
        }
        if dl != dr {
            // Subtract the split values separately. The fixed-point
            // interpolation rounds, so splitting dr - dl would differ.
            add(
                &mut self.difference,
                dr0.wrapping_sub(dl0),
                dr1.wrapping_sub(dl1),
            );
        }
    }

    /// Consume and return the next band-limited stereo sample.
    pub fn step(&mut self) -> (i32, i32) {
        let l = std::mem::take(&mut self.left[self.pos]);
        let r = l.wrapping_add(std::mem::take(&mut self.difference[self.pos]));
        self.pos = (self.pos + 1) & (WIDTH - 1);
        self.acc[0] = self.acc[0].wrapping_add(l);
        self.acc[1] = self.acc[1].wrapping_add(r);
        self.level()
    }

    /// Consume a constant run once all pending impulses have drained.
    pub(crate) fn advance_flat(&mut self, n: usize) -> (i32, i32) {
        debug_assert_eq!(self.left, [0; WIDTH]);
        debug_assert_eq!(self.difference, [0; WIDTH]);
        self.pos = (self.pos + n) & (WIDTH - 1);
        self.level()
    }

    fn level(&self) -> (i32, i32) {
        let round = |acc: i32| acc.wrapping_add(1 << (SHIFT - 1)) >> SHIFT;
        (round(self.acc[0]), round(self.acc[1]))
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.pos as u8);
        for v in [self.acc[0], self.acc[1], self.last[0], self.last[1]] {
            w.i32(v);
        }
        // Save the original interleaved left and right channels.
        for (&l, &d) in self.left.iter().zip(&self.difference) {
            w.i32(l);
            w.i32(l.wrapping_add(d));
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.pos = (r.u8() as usize) & (WIDTH - 1);
        self.acc = [r.i32(), r.i32()];
        self.last = [r.i32(), r.i32()];
        for (l, d) in self.left.iter_mut().zip(&mut self.difference) {
            *l = r.i32();
            *d = r.i32().wrapping_sub(*l);
        }
    }
}

/// Fixed `N`-sample stereo delay line. The default, `DELAY`, aligns a source
/// without band-limited steps (the FM) with the group delay of [`Blip`].
#[derive(Clone, Debug)]
pub struct Delay<const N: usize = DELAY> {
    buf: [(i32, i32); N],
    pos: usize,
}

impl<const N: usize> Default for Delay<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Delay<N> {
    pub fn new() -> Self {
        Self {
            buf: [(0, 0); N],
            pos: 0,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Advance an already silent delay through more silent samples.
    pub(crate) fn advance_silence(&mut self, n: usize) {
        debug_assert_eq!(self.buf, [(0, 0); N]);
        self.pos = (self.pos + n) % N;
    }

    pub fn push(&mut self, sample: (i32, i32)) -> (i32, i32) {
        let out = self.buf[self.pos];
        self.buf[self.pos] = sample;
        self.pos = (self.pos + 1) % N;
        out
    }

    pub fn save(&self, w: &mut StateWriter) {
        for &(l, r) in &self.buf {
            w.i32(l);
            w.i32(r);
        }
        w.u8(self.pos as u8);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        for slot in &mut self.buf {
            *slot = (r.i32(), r.i32());
        }
        self.pos = (r.u8() as usize) % N;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_kernels_match_each_wrapped_tap_for_mono_and_stereo() {
        let mut b = Blip::new();
        let mut expected = [[0i32; 2]; WIDTH];
        let mut last = [0i32; 2];
        for phase in 0..PHASES {
            for pos in 0..WIDTH {
                let mu = [0, 1, 127, 255][(phase + pos) & 3];
                let delta = match (phase + pos) % 7 {
                    0 => [4200, 4200],
                    1 => [-4200, 0],
                    2 => [0, 8191],
                    3 => [-379, 443],
                    4 => [i32::MIN, i32::MIN],
                    5 => [i32::MAX, -1],
                    _ => [i32::MAX, i32::MIN],
                };
                let fine = (phase << SUB_SHIFT) + mu;
                for (ch, d) in delta.into_iter().enumerate() {
                    last[ch] = last[ch].wrapping_add(d);
                    let hi = d.wrapping_mul(mu as i32) >> SUB_SHIFT;
                    let lo = d.wrapping_sub(hi);
                    for k in 0..WIDTH {
                        let slot = &mut expected[(pos + k) % WIDTH][ch];
                        *slot = slot
                            .wrapping_add(lo.wrapping_mul(kernel()[phase][k]))
                            .wrapping_add(hi.wrapping_mul(kernel()[phase + 1][k]));
                    }
                }
                b.set(last[0], last[1], fine as u32, FINE as u32);
                let mut w = StateWriter::new();
                b.save(&mut w);
                let mut r = StateReader::new(&w.buf);
                assert_eq!(r.u8() as usize, pos);
                assert_eq!([r.i32(), r.i32()], b.acc);
                assert_eq!([r.i32(), r.i32()], last);
                let actual: [[i32; 2]; WIDTH] = std::array::from_fn(|_| [r.i32(), r.i32()]);
                assert_eq!(actual, expected, "phase {phase}, position {pos}");
                b.step();
                expected[pos] = [0, 0];
            }
        }
    }

    #[test]
    fn dc_step_has_exact_gain_and_zero_drift() {
        for frac in [0, 240, 503, 1007] {
            let mut b = Blip::new();
            b.set(4200, -4200, frac, 1008);
            let mut last = (0, 0);
            for _ in 0..48 {
                last = b.step();
            }
            assert_eq!(last, (4200, -4200), "frac {frac}");
            b.set(0, 0, frac, 1008);
            for _ in 0..48 {
                last = b.step();
            }
            assert_eq!(last, (0, 0), "returns to exact zero, frac {frac}");
            assert_eq!(b.acc, [0, 0]);
        }
    }

    #[test]
    fn ultrasonic_psg_period_0_does_not_alias() {
        // Mega Drive: PSG toggles every 240 MCLK, output every 1008 MCLK.
        let mut b = Blip::new();
        let (mut next, mut end) = (0u32, 1008u32);
        let mut high = false;
        let mut samples = Vec::new();
        for _ in 0..400 {
            while next < end {
                let frac = next - (end - 1008);
                high = !high;
                let v = if high { 4200 } else { 0 };
                b.set(v, v, frac, 1008);
                next += 240;
            }
            samples.push(b.step().0);
            end += 1008;
        }
        for &s in &samples[40..] {
            assert!((s - 2100).abs() <= 4, "MD period-0 alias: {s}");
        }

        // Master System: PSG toggles every 16 cycles, output every 80 cycles.
        let mut b = Blip::new();
        let mut high = false;
        let mut samples = Vec::new();
        for _ in 0..400 {
            for k in 0..5u32 {
                high = !high;
                let v = if high { 4200 } else { 0 };
                b.set(v, v, k * 16, 80);
            }
            samples.push(b.step().0);
        }
        for &s in &samples[40..] {
            assert!((s - 2100).abs() <= 4, "SMS period-0 alias: {s}");
        }
    }

    #[test]
    fn a_damaged_state_cannot_overflow() {
        let mut w = StateWriter::new();
        w.u8(0);
        for v in [i32::MAX, i32::MIN, i32::MIN, i32::MAX] {
            w.i32(v);
        }
        for _ in 0..WIDTH {
            w.i32(i32::MAX);
            w.i32(i32::MIN);
        }
        let mut b = Blip::new();
        let mut r = StateReader::new(&w.buf);
        b.load(&mut r);
        assert!(!r.bad && r.at_end());
        for i in 0..64 {
            b.set(4200 * (i & 1), -4200, 503, 1008);
            b.step();
        }
    }

    #[test]
    fn save_load_replays_identically() {
        let mut a = Blip::new();
        for i in 0..20 {
            a.set(
                (i % 2) * 4200,
                ((i + 1) % 2) * 2100,
                (i as u32 * 137) % 1008,
                1008,
            );
            if i % 3 == 0 {
                a.step();
            }
        }
        let mut w = StateWriter::new();
        a.save(&mut w);
        let mut b = Blip::new();
        let mut r = StateReader::new(&w.buf);
        b.load(&mut r);
        assert!(!r.bad && r.at_end());
        for _ in 0..40 {
            assert_eq!(a.step(), b.step());
        }
    }
}
