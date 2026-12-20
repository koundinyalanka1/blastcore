//! The treble response of Genesis Plus GX's sound output.
//!
//! GPGX renders each PSG and YM2612 change as a band-limited step in a
//! 44,100 Hz buffer, and its step kernel rolls off the treble. Blastcore's
//! synthesis does not, so before this filter a tone above a few kHz was
//! louder than in GPGX. Tone sweeps played in both cores (ROADMAP, 2026-12-11)
//! measure GPGX's output against Blastcore's unfiltered one:
//!
//! | Tone | 4 kHz | 8 kHz | 11.2 kHz | 16 kHz |
//! | --- | --- | --- | --- | --- |
//! | Mega Drive PSG or FM | -0.73 dB | -2.03 dB | -3.18 dB | -5.23 dB |
//! | Master System PSG | -0.76 dB | -2.16 dB | -3.45 dB | -5.80 dB |
//! | Master System YM2413 | -0.53 dB | -1.25 dB | -1.64 dB | -2.02 dB |
//!
//! On the Mega Drive the PSG and the FM differ from GPGX by the same amount, so
//! one filter serves both. A symmetric 9-tap filter at each system's own rate
//! reproduces the response, within 0.25 dB of those measurements up to 16 kHz
//! (`scripts/check-tones.sh`), in integer arithmetic so every platform
//! produces the same samples.

use crate::state::{StateReader, StateWriter};

/// Filter length in samples.
pub const TAPS: usize = 9;
/// Group delay in samples.
pub const DELAY: usize = TAPS / 2;
const SHIFT: u32 = 16;

/// The centre tap, then the taps 1 to 4 samples either side of it, in
/// 1/65,536. They sum to 65,536, so a constant level passes unchanged. Each
/// set is a least-squares fit, from 0 to 20 kHz, to a smooth curve through
/// GPGX's response at the NTSC rate; a PAL console's rate is 0.9% lower,
/// which shifts the response by as little.
pub type Taps = [i32; DELAY + 1];

/// At 53,267 Hz, for the Mega Drive's PSG and FM mix.
pub const MEGA_DRIVE: Taps = [37024, 14457, -2338, 2114, 23];
/// At 44,744 Hz, for the PSG of the Master System, Game Gear and SG-1000.
pub const MASTER_SYSTEM: Taps = [42730, 11054, -968, 1658, -341];
/// At 44,744 Hz, the YM2413 already loses treble as its 49,716 Hz
/// samples are averaged across each output interval. Fit the remaining
/// difference measured with sms_fm_tones.asm, keeping unity gain at DC.
pub const YM2413: Taps = [54918, 4248, 103, 1073, -115];
/// The delay alone, for tests that check the mix itself (`DcBlock::bypass`),
/// so every source keeps its timing.
pub const FLAT: Taps = [1 << SHIFT, 0, 0, 0, 0];

#[derive(Clone, Copy, Debug, Default)]
pub struct Treble {
    /// The previous `TAPS - 1` stereo inputs, oldest first, at
    /// `ring[pos..pos + TAPS - 1]`. The ring holds them twice over, so they
    /// are always one run and a new input moves nothing.
    ring: [(i32, i32); 2 * (TAPS - 1)],
    pos: usize,
}

impl Treble {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the signal history (power-on and reset).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Advance by more copies of the constant level filling the ring.
    /// All filters have unity DC gain. Keep the same cursor as output().
    pub(crate) fn advance_flat(&mut self, n: usize) {
        debug_assert!(n > 0 && self.ring.iter().all(|v| *v == self.ring[0]));
        self.pos = (self.pos + n - 1) % (TAPS - 1) + 1;
    }

    /// Filter one stereo sample; the output lags the input by `DELAY` samples.
    pub fn output(&mut self, taps: &Taps, l: i32, r: i32) -> (i32, i32) {
        let p = self.pos % (TAPS - 1);
        let past = &self.ring[p..p + TAPS - 1];
        #[cfg(all(target_arch = "arm", any(target_os = "linux", target_os = "android")))]
        let sum = {
            // A symmetric pair can require 33 bits on input. Accumulate
            // its two products separately with ARMv7 signed 32 x 32
            // multiplies. All nine products fit in the 64-bit result.
            let (mut ll, mut lh, mut rl, mut rh) = (0u32, 0u32, 0u32, 0u32);
            let mut tap = |(left, right): (i32, i32), gain: i32| {
                // SAFETY: SMLAL uses integer registers only, adding the
                // signed product to the specified high/low word pair.
                unsafe {
                    core::arch::asm!(
                        "smlal {ll}, {lh}, {left}, {gain}",
                        "smlal {rl}, {rh}, {right}, {gain}",
                        ll = inout(reg) ll, lh = inout(reg) lh,
                        rl = inout(reg) rl, rh = inout(reg) rh,
                        left = in(reg) left, right = in(reg) right,
                        gain = in(reg) gain,
                        options(pure, nomem, nostack, preserves_flags),
                    );
                }
            };
            tap(past[0], taps[4]);
            tap(past[1], taps[3]);
            tap(past[2], taps[2]);
            tap(past[3], taps[1]);
            tap(past[4], taps[0]);
            tap(past[5], taps[1]);
            tap(past[6], taps[2]);
            tap(past[7], taps[3]);
            tap((l, r), taps[4]);
            let join = |lo: u32, hi: u32| i64::from(hi) << 32 | i64::from(lo);
            [join(ll, lh), join(rl, rh)]
        };
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        // SAFETY: NEON is enabled and each load reads exactly the two
        // i32s in a local array. No tuple layout or alignment is assumed.
        let sum = unsafe {
            use std::arch::aarch64::*;
            // Keep the two stereo lanes independent. Widen each product
            // before adding so even two i32::MIN inputs cannot overflow.
            let pair = |(a, b): (i32, i32)| vld1_s32([a, b].as_ptr());
            // Accumulate the two halves separately to shorten the chain
            // of dependent multiply-adds on small in-order CPUs.
            let mut a = vmull_n_s32(pair(past[0]), taps[4]);
            let mut b = vmull_n_s32(pair((l, r)), taps[4]);
            for i in 1..DELAY {
                a = vmlal_n_s32(a, pair(past[i]), taps[DELAY - i]);
                b = vmlal_n_s32(b, pair(past[2 * DELAY - i]), taps[DELAY - i]);
            }
            a = vmlal_n_s32(a, pair(past[DELAY]), taps[0]);
            let total = vaddq_s64(a, b);
            [vgetq_lane_s64::<0>(total), vgetq_lane_s64::<1>(total)]
        };
        #[cfg(not(any(
            all(target_arch = "arm", any(target_os = "linux", target_os = "android")),
            all(target_arch = "aarch64", target_feature = "neon")
        )))]
        let sum = {
            let x = |k: usize| {
                if k == TAPS - 1 { (l, r) } else { past[k] }
            };
            let (c0, c1) = x(DELAY);
            let mut sum = [taps[0] as i64 * c0 as i64, taps[0] as i64 * c1 as i64];
            for (k, &t) in taps.iter().enumerate().skip(1) {
                let (a, b) = (x(DELAY - k), x(DELAY + k));
                // Inputs from a damaged save state cannot overflow these sums:
                // nine products of 31-bit samples and 17-bit taps fit in 51 bits.
                sum[0] += t as i64 * (a.0 as i64 + b.0 as i64);
                sum[1] += t as i64 * (a.1 as i64 + b.1 as i64);
            }
            sum
        };
        // The input replaces the oldest one, in both copies.
        self.ring[p] = (l, r);
        self.ring[p + TAPS - 1] = (l, r);
        self.pos = p + 1;
        let round = |s: i64| ((s + (1 << (SHIFT - 1))) >> SHIFT) as i32;
        (round(sum[0]), round(sum[1]))
    }

    /// Store a mono filter in the Master System v13 stereo delay. The left
    /// values are the four pending samples older builds play. Their unused
    /// right values were zero, exactly the padding for the missing history.
    pub fn save_mono_delay(&self, w: &mut StateWriter) {
        let mut delay = super::blip::Delay::<DELAY>::new();
        let p = self.pos % (TAPS - 1);
        for i in p..p + DELAY {
            delay.push((self.ring[i + DELAY].0, self.ring[i].0));
        }
        delay.save(w);
    }

    pub fn load_mono_delay(&mut self, r: &mut StateReader) {
        let mut delay = super::blip::Delay::<DELAY>::new();
        delay.load(r);
        let mut history = [0; TAPS - 1];
        for i in 0..DELAY {
            (history[i + DELAY], history[i]) = delay.push((0, 0));
        }
        self.clear();
        for x in history {
            self.output(&FLAT, x, 0);
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        let p = self.pos % (TAPS - 1);
        for &(l, r) in &self.ring[p..p + TAPS - 1] {
            w.i32(l);
            w.i32(r);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        *self = Self::default();
        for i in 0..TAPS - 1 {
            let v = (r.i32(), r.i32());
            self.ring[i] = v;
            self.ring[i + TAPS - 1] = v;
        }
    }
}

/// Amplitude of the `freq` Hz component of `x` (a Hann-windowed single-bin
/// DFT, after removing the mean), for tests of the mixers' tone levels.
#[cfg(test)]
pub(crate) fn tone_amplitude(x: &[f64], freq: f64, rate: f64) -> f64 {
    use std::f64::consts::PI;
    let n = x.len() as f64;
    let mean = x.iter().sum::<f64>() / n;
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for (i, &v) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n).cos();
        let phase = 2.0 * PI * freq * i as f64 / rate;
        re += (v - mean) * w * phase.cos();
        im += (v - mean) * w * phase.sin();
        wsum += w;
    }
    2.0 * (re * re + im * im).sqrt() / wsum
}

/// The fundamental of a full-volume PSG tone in GPGX's output, measured with
/// the tone sweeps of 2026-12-11: (period, amplitude) on the Mega Drive and
/// the Master System.
#[cfg(test)]
pub(crate) const GPGX_PSG_TONES: [[(u16, f64); 2]; 2] =
    [[(224, 2671.3), (10, 1994.4)], [(224, 2671.3), (10, 1994.8)]];

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// The filter's gain in dB for a sine at `freq` Hz, from the output's
    /// amplitude once the history has filled.
    fn gain_db(taps: &Taps, rate: f64, freq: f64) -> f64 {
        let mut t = Treble::new();
        let w = 2.0 * PI * freq / rate;
        let n = 20_000;
        let (mut sin_sum, mut cos_sum) = (0.0, 0.0);
        for i in 0..n {
            let x = (10_000.0 * (w * i as f64).sin()).round() as i32;
            let (y, _) = t.output(taps, x, x);
            if i >= TAPS {
                // Correlate with the input sine, delayed by DELAY samples.
                let phase = w * (i - DELAY) as f64;
                sin_sum += y as f64 * phase.sin();
                cos_sum += y as f64 * phase.cos();
            }
        }
        let amp = 2.0 * (sin_sum * sin_sum + cos_sum * cos_sum).sqrt() / (n - TAPS) as f64;
        20.0 * (amp / 10_000.0).log10()
    }

    #[test]
    fn responses_follow_gpgx_measured_against_blastcore() {
        // GPGX's output over Blastcore's before this filter, from the tone
        // sweeps of 2026-12-11 (see the module documentation).
        let md = [
            (3995.0, -0.73),
            (7990.1, -2.03),
            (11186.1, -3.18),
            (15980.1, -5.23),
        ];
        let sms = [
            (3995.0, -0.76),
            (7990.1, -2.16),
            (11186.1, -3.45),
            (15980.1, -5.80),
        ];
        let opll = [
            (4005.4, -0.53),
            (8010.9, -1.25),
            (11215.2, -1.64),
            (15985.3, -2.02),
        ];
        for (taps, rate, points) in [
            (&MEGA_DRIVE, 53_693_175.0 / 1008.0, md),
            (&MASTER_SYSTEM, 3_579_545.0 / 80.0, sms),
            (&YM2413, 3_579_545.0 / 80.0, opll),
        ] {
            for (freq, want) in points {
                let got = gain_db(taps, rate, freq);
                assert!(
                    (got - want).abs() < 0.25,
                    "{freq} Hz at {rate}: {got:.2} dB, want {want}"
                );
            }
            assert!(gain_db(taps, rate, 500.0).abs() < 0.02);
        }
    }

    #[test]
    fn a_level_passes_exactly_after_the_delay() {
        for taps in [&MEGA_DRIVE, &MASTER_SYSTEM, &YM2413, &FLAT] {
            assert_eq!(taps[0] + 2 * taps[1..].iter().sum::<i32>(), 1 << SHIFT);
            let mut t = Treble::new();
            let out: Vec<_> = (0..20).map(|_| t.output(taps, 4200, -4200)).collect();
            assert_eq!(out[TAPS - 1..], [(4200, -4200); 20 - (TAPS - 1)]);
            // The step's midpoint comes out DELAY samples late.
            assert!(out[DELAY - 1].0 < 2100 && out[DELAY].0 > 2100);
        }
        // FLAT only delays, so a bypassed mix keeps every source's timing.
        let mut t = Treble::new();
        let input = [7, -32768, 32767, i32::MAX, i32::MIN, 1, -1, 0, 5, 9, 4200];
        let out: Vec<_> = input.iter().map(|&v| t.output(&FLAT, v, !v).0).collect();
        assert_eq!(out[..DELAY], [0; DELAY]);
        assert_eq!(out[DELAY..], input[..input.len() - DELAY]);
    }

    #[test]
    fn output_is_the_direct_convolution_across_save_and_load() {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as i32
        };
        let input: Vec<(i32, i32)> = (0..300)
            .map(|i| match i % 97 {
                7 => (i32::MAX, i32::MIN),
                8 => (i32::MIN, i32::MAX),
                9..=18 => (i32::MIN, i32::MIN),
                19..=28 => (i32::MAX, i32::MAX),
                _ => (next(), next()),
            })
            .collect();
        for taps in [&MEGA_DRIVE, &MASTER_SYSTEM, &YM2413, &FLAT] {
            let mut t = Treble::new();
            for (i, &(l, r)) in input.iter().enumerate() {
                if i % 50 == 13 {
                    let mut w = StateWriter::new();
                    t.save(&mut w);
                    t = Treble::new();
                    t.load(&mut StateReader::new(&w.buf));
                }
                let mut want = [0i64; 2];
                for k in 0..TAPS {
                    // Offset k from the oldest input (TAPS - 1 samples ago).
                    let Some(j) = (i + k).checked_sub(TAPS - 1) else {
                        continue;
                    };
                    let tap = taps[k.abs_diff(DELAY)] as i64;
                    want[0] += tap * input[j].0 as i64;
                    want[1] += tap * input[j].1 as i64;
                }
                let round = |s: i64| ((s + (1 << (SHIFT - 1))) >> SHIFT) as i32;
                assert_eq!(
                    t.output(taps, l, r),
                    (round(want[0]), round(want[1])),
                    "{i}"
                );
            }
        }
    }

    #[test]
    fn mono_filter_and_v13_delay_exchange_the_pending_samples() {
        use crate::chips::blip::Delay;
        let mut old = Delay::<DELAY>::new();
        for x in 1..=7 {
            old.push((x, 0));
        }
        let mut w = StateWriter::new();
        old.save(&mut w);
        let mut t = Treble::new();
        t.load_mono_delay(&mut StateReader::new(&w.buf));
        let mut expected = Treble::new();
        for x in 4..=7 {
            expected.output(&FLAT, x, 0);
        }
        for x in 8..=20 {
            assert_eq!(t.output(&YM2413, x, 0), expected.output(&YM2413, x, 0));
        }
        let mut w = StateWriter::new();
        t.save_mono_delay(&mut w);
        old.load(&mut StateReader::new(&w.buf));
        for x in 17..=20 {
            assert_eq!(old.push((0, 0)).0, x);
        }
        t.clear();
        t.load_mono_delay(&mut StateReader::new(&w.buf));
        for x in 21..=30 {
            assert_eq!(t.output(&YM2413, x, 0), expected.output(&YM2413, x, 0));
        }
    }

    #[test]
    fn a_damaged_state_cannot_overflow() {
        let mut w = StateWriter::new();
        for i in 0..TAPS - 1 {
            let v = if i % 2 == 0 { i32::MAX } else { i32::MIN };
            w.i32(v);
            w.i32(!v);
        }
        let mut t = Treble::new();
        t.load(&mut StateReader::new(&w.buf));
        for _ in 0..TAPS {
            t.output(&MASTER_SYSTEM, i32::MAX, i32::MIN);
        }
    }
}
