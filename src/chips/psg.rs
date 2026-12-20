//! Texas Instruments SN76489: as integrated in Sega VDPs (16-bit noise
//! LFSR, period 0 acts as 1), or the discrete SN76489AN of the SG-1000
//! (15-bit LFSR tapped at bits 1 and 2, period 0 acts as $400), as GPGX
//! models them.

use crate::state::{StateReader, StateWriter};

/// Peak-to-peak level of one channel at full volume in the Mega Drive and
/// Master System mixes: GPGX's level with its default PSG preamp, measured
/// from a tone on both systems (ROADMAP, 2026-12-04 audio entry).
pub const MIX_LEVEL: i32 = 4200;

/// Scale `Psg::output` (8191 per channel at full volume) to the mix level.
pub fn to_mix(v: i32) -> i32 {
    v * MIX_LEVEL / VOLUME[0] as i32
}

/// 2 dB attenuation steps, full scale per channel ~8191.
const VOLUME: [i16; 16] = [
    8191, 6507, 5168, 4105, 3261, 2590, 2057, 1634, 1298, 1031, 819, 650, 517, 410, 326, 0,
];

/// The most ticks `Psg::next_edge` reports when no heard channel expires
/// sooner, so callers can scale it to clock cycles without overflow.
pub const MAX_SKIP: u32 = 1 << 16;

#[derive(Clone, Debug)]
pub struct Psg {
    tone: [u16; 3],
    noise: u8,
    vol: [u8; 4],
    /// Linear levels derived from the four attenuation registers.
    level: [i16; 4],
    latch: u8,
    counter: [u16; 4],
    out: [bool; 4],
    lfsr: u16,
    /// Game Gear stereo register: bit n = right channel n, bit n+4 = left.
    pub stereo: u8,
    /// The discrete SN76489AN (SG-1000); fixed by the model, not saved.
    pub discrete: bool,
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl Psg {
    pub fn new() -> Self {
        Self {
            tone: [0; 3],
            noise: 0,
            vol: [15; 4],
            level: [0; 4],
            // Channel 1's attenuation is latched at power-on (GPGX, verified
            // there on the integrated chips).
            latch: 3,
            // Outputs start low and every counter expires on the first
            // tick, which the systems run at time 0: GPGX's first
            // transition, so the noise register shifts on the same edges.
            counter: [0; 4],
            out: [false; 4],
            lfsr: 0x8000,
            stereo: 0xff,
            discrete: false,
        }
    }

    /// The SG-1000's discrete SN76489AN.
    pub fn new_discrete() -> Self {
        Self {
            discrete: true,
            lfsr: 0x4000,
            ..Self::new()
        }
    }

    fn period(&self, ch: usize) -> u16 {
        match self.tone[ch] {
            0 if self.discrete => 0x400,
            0 => 1,
            t => t,
        }
    }

    fn set_noise(&mut self, v: u8) {
        self.noise = v & 7;
        self.lfsr = if self.discrete { 0x4000 } else { 0x8000 };
        if self.noise & 3 == 3 {
            // The noise generator follows tone channel 2's counter.
            self.counter[3] = self.counter[2];
        }
    }

    pub fn write(&mut self, v: u8) {
        if v & 0x80 != 0 {
            self.latch = (v >> 4) & 7;
        }
        let ch = (self.latch >> 1) as usize;
        if self.latch & 1 != 0 {
            self.vol[ch] = v & 15;
            self.level[ch] = VOLUME[(v & 15) as usize];
        } else if ch == 3 {
            self.set_noise(v);
        } else if v & 0x80 != 0 {
            self.tone[ch] = (self.tone[ch] & 0x3f0) | (v & 15) as u16;
        } else {
            self.tone[ch] = (self.tone[ch] & 15) | ((v & 0x3f) as u16) << 4;
        }
    }

    /// Advance one internal tick (input clock / 16).
    pub fn tick(&mut self) {
        for ch in 0..4 {
            if self.counter[ch] > 1 {
                self.counter[ch] -= 1;
            } else {
                // On the integrated chip, periods 0 and 1 toggle on every
                // tick, ultrasonic, so the channel averages half its level:
                // sample playback through the volume register sounds at that
                // level on hardware and in GPGX, and a channel leaving period
                // 0 starts with the phase the tick count gives it (measured,
                // ROADMAP 2026-12-04).
                self.counter[ch] = self.reload(ch);
                self.out[ch] = !self.out[ch];
                if ch == 3 && self.out[3] {
                    self.shift_noise();
                }
            }
        }
    }

    /// The value a channel's counter reloads with when it expires.
    fn reload(&self, ch: usize) -> u16 {
        match (ch, self.noise & 3) {
            (0..3, _) => self.period(ch),
            (_, 0) => 0x10,
            (_, 1) => 0x20,
            (_, 2) => 0x40,
            _ => self.period(2),
        }
    }

    /// Shift the noise register, on each rising edge of the noise toggle.
    fn shift_noise(&mut self) {
        let l = self.lfsr;
        let (fb, top) = match (self.noise & 4 != 0, self.discrete) {
            (true, false) => ((l ^ l >> 3) & 1, 15),
            (true, true) => ((l >> 1 ^ l >> 2) & 1, 14),
            (false, false) => (l & 1, 15),
            (false, true) => (l & 1, 14),
        };
        self.lfsr = (l >> 1) | (fb << top);
    }

    /// Whether a channel is heard: at volume 15, or switched off on both
    /// Game Gear sides, its toggles leave the output unchanged.
    fn audible(&self, ch: usize) -> bool {
        self.vol[ch] < 15 && self.stereo & (0x11 << ch) != 0
    }

    /// Ticks until the next one on which a heard channel's counter expires
    /// (at least 1, at most `MAX_SKIP`). The ticks before it leave the
    /// output unchanged. Silent channels do not count: one left at period
    /// 0 toggles on every tick.
    pub fn next_edge(&self) -> u32 {
        (0..4)
            .filter(|&ch| self.audible(ch))
            .map(|ch| self.counter[ch].max(1) as u32)
            .fold(MAX_SKIP, u32::min)
    }

    /// Between sound writes only the counters and output bits change.
    /// Set the bits of each muted counter so it cannot win the minimum.
    pub(crate) fn muted_counters(&self) -> [u16; 4] {
        std::array::from_fn(|ch| if self.audible(ch) { 0 } else { u16::MAX })
    }

    #[inline(always)]
    pub(crate) fn next_unmuted(&self, muted: [u16; 4]) -> u32 {
        let next = (0..4)
            .map(|ch| self.counter[ch] | muted[ch])
            .fold(u16::MAX, u16::min);
        if next == u16::MAX && muted == [u16::MAX; 4] {
            MAX_SKIP
        } else {
            u32::from(next.max(1))
        }
    }

    /// A heard counter that expires and reloads to one keeps the
    /// next edge one tick away until a register write. Every tick is
    /// still mixed at its original clock, including noise shifts.
    pub(crate) fn every_tick(&self) -> bool {
        (0..4).any(|ch| self.counter[ch] <= 1 && self.audible(ch) && self.reload(ch) == 1)
    }

    /// Run `n` ticks on which no heard channel's counter expires
    /// (`n < next_edge()`). Silent channels still count, toggle and shift
    /// the noise register, worked out in one step.
    pub fn skip(&mut self, n: u32) {
        debug_assert!(n < self.next_edge());
        self.advance(n);
    }

    /// Advance through the next edge. For a long interval this updates
    /// each counter once, including the transition on the last tick.
    pub(crate) fn through_edge(&mut self, n: u32) {
        debug_assert_eq!(n, self.next_edge());
        if n == 1 {
            self.tick();
        } else {
            self.advance(n);
        }
    }

    fn advance(&mut self, n: u32) {
        for ch in 0..4 {
            let count = self.counter[ch] as u32;
            if n < count.max(1) {
                self.counter[ch] -= n as u16;
                continue;
            }
            // It expires after `count` ticks (the next one if 0), then
            // every `reload` ticks.
            let first = count.max(1);
            let reload = self.reload(ch) as u32;
            let expiries = 1 + (n - first) / reload;
            self.counter[ch] = (reload - (n - first) % reload) as u16;
            // The noise register shifts each time its toggle goes high.
            let rises = (expiries + !self.out[ch] as u32) / 2;
            self.out[ch] ^= expiries & 1 != 0;
            if ch == 3 {
                for _ in 0..rises {
                    self.shift_noise();
                }
            }
        }
    }

    /// Current (left, right) output.
    pub fn output(&self) -> (i32, i32) {
        // A stereo mask is needed only for Game Gear panning. In the
        // usual mono mix a channel contributes its level or zero.
        if self.stereo == 0xff {
            let mut mix = i32::from(self.level[3]) * i32::from(self.lfsr & 1);
            for ch in 0..3 {
                mix += if self.out[ch] {
                    i32::from(self.level[ch])
                } else {
                    0
                };
            }
            return (mix, mix);
        }
        let mut l = 0i32;
        let mut r = 0i32;
        for ch in 0..4 {
            let on = if ch == 3 {
                self.lfsr & 1 != 0
            } else {
                self.out[ch]
            };
            if on {
                let v = i32::from(self.level[ch]);
                if self.stereo & (0x10 << ch) != 0 {
                    l += v;
                }
                if self.stereo & (1 << ch) != 0 {
                    r += v;
                }
            }
        }
        (l, r)
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16s(&self.tone);
        w.u8(self.noise);
        w.bytes(&self.vol);
        w.u8(self.latch);
        w.u16s(&self.counter);
        for o in self.out {
            w.bool(o);
        }
        w.u16(self.lfsr);
        w.u8(self.stereo);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        r.u16s_into(&mut self.tone);
        self.noise = r.u8() & 7;
        r.bytes_into(&mut self.vol);
        for v in &mut self.vol {
            *v &= 15;
        }
        self.level = self.vol.map(|v| VOLUME[v as usize]);
        self.latch = r.u8() & 7;
        r.u16s_into(&mut self.counter);
        for o in self.out.iter_mut() {
            *o = r.bool();
        }
        self.lfsr = r.u16();
        self.stereo = r.u8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psg_tone_period_and_volume() {
        let mut p = Psg::new();
        p.write(0x80 | 0x05); // ch0 tone low = 5
        p.write(0x00); // high = 0
        p.write(0x90); // ch0 volume 0 dB
        let mut edges = 0;
        let mut last = p.output().0;
        for _ in 0..100 {
            p.tick();
            let now = p.output().0;
            if now != last {
                edges += 1;
            }
            last = now;
        }
        assert_eq!(edges, 20, "a period of 5 toggles every 5 ticks");
        assert!(p.output().0 == 0 || p.output().0 == 8191);
    }

    #[test]
    fn psg_periods_0_and_1_toggle_every_tick() {
        for period in [0x00, 0x01] {
            let mut p = Psg::new();
            p.write(0x80 | period);
            p.write(0x00);
            p.write(0x90);
            let mut sum = 0;
            for _ in 0..1000 {
                p.tick();
                sum += p.output().0;
            }
            assert_eq!(sum, 500 * 8191, "period {period} averages half the level");
        }
    }

    #[test]
    fn psg_channel_leaving_period_0_keeps_the_tick_parity() {
        // Two channels set to the same period d ticks apart, both leaving
        // period 0: an odd d puts them in antiphase (GPGX, measured).
        for d in 2..10 {
            let mut p = Psg::new();
            p.write(0x90);
            p.write(0xb0);
            for _ in 0..7 {
                p.tick();
            }
            p.write(0xa0);
            p.write(0x0c); // ch1 = $0C0
            for _ in 0..d {
                p.tick();
            }
            p.write(0x80);
            p.write(0x0c); // ch0 = $0C0
            let mut both = 0;
            for _ in 0..2000 {
                p.tick();
                let (l, _) = p.output();
                if l == 2 * 8191 || l == 0 {
                    both += 1;
                }
            }
            if d % 2 == 0 {
                assert!(both > 1900, "d={d}: in phase ({both})");
            } else {
                assert!(both < 100, "d={d}: antiphase ({both})");
            }
        }
    }

    #[test]
    fn discrete_psg_has_period_0x400_and_a_15_bit_noise_register() {
        let mut p = Psg::new_discrete();
        p.write(0x80);
        p.write(0x00); // period 0
        let first = p.out[0];
        p.tick(); // the counter starts at 0, so the first tick reloads it
        for _ in 0..0x400 {
            assert_eq!(p.out[0], !first);
            p.tick();
        }
        assert_eq!(p.out[0], first);
        // White noise: GPGX's 15-bit register tapped at bits 1 and 2 cycles
        // through 11,811 states after its first shift.
        let mut p = Psg::new_discrete();
        p.write(0xe4);
        let shift = |p: &mut Psg| {
            for _ in 0..0x20 {
                p.tick();
            }
            assert!(p.lfsr < 0x8000);
        };
        shift(&mut p);
        let start = p.lfsr;
        let period = (1..40_000).find(|_| {
            shift(&mut p);
            p.lfsr == start
        });
        assert_eq!(period, Some(11_811));
    }

    #[test]
    fn noise_on_tone_2_follows_its_counter() {
        let mut p = Psg::new();
        p.write(0xc5);
        p.write(0x01); // tone 2 = $015
        for _ in 0..7 {
            p.tick();
        }
        p.write(0xe7); // white noise at tone 2's rate
        assert_eq!(p.counter[3], p.counter[2]);
    }

    #[test]
    fn every_tick_requires_a_reloading_audible_counter() {
        for discrete in [false, true] {
            for period in [0, 1, 2, 17] {
                for start in [0, 1, 2, 38] {
                    for ch in 0..4 {
                        let mut p = if discrete {
                            Psg::new_discrete()
                        } else {
                            Psg::new()
                        };
                        p.tone = [period; 3];
                        p.noise = 3;
                        p.counter = [start; 4];
                        p.write(0x90 | ((ch as u8) << 5));
                        for stereo in [0, 0x0f, 0xf0, 0xff] {
                            p.stereo = stereo;
                            let expected = stereo != 0
                                && start <= 1
                                && (period == 1 || period == 0 && !discrete);
                            assert_eq!(p.every_tick(), expected);
                            if expected {
                                let mut run = p.clone();
                                for _ in 0..97 {
                                    assert_eq!(run.next_edge(), 1);
                                    run.tick();
                                }
                            }
                        }
                        p.write(0x9f | ((ch as u8) << 5));
                        assert!(!p.every_tick());
                    }
                }
            }
        }
    }

    #[test]
    fn masked_expiries_include_loaded_maximum_counters() {
        let mut p = Psg::new();
        for stereo in 0..=255 {
            p.stereo = stereo;
            for enabled in 0..16 {
                for ch in 0..4 {
                    let volume = if enabled & (1 << ch) != 0 { 0 } else { 15 };
                    p.write(0x90 | (ch << 5) | volume);
                }
                let muted = p.muted_counters();
                for counters in [[u16::MAX; 4], [0, 4, 9, 12], [1, u16::MAX, 7, 0]] {
                    p.counter = counters;
                    for _ in 0..8 {
                        assert_eq!(p.next_unmuted(muted), p.next_edge());
                        p.tick();
                    }
                }
            }
        }
    }

    #[test]
    fn skipping_to_the_next_edge_matches_ticking() {
        let mut seed = 0x1234_5678u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for new in [Psg::new, Psg::new_discrete] {
            let (mut a, mut b) = (new(), new());
            for i in 0..500 {
                let v = random() as u8;
                a.write(v);
                b.write(v);
                // Silence a channel half the time (often one left at period
                // 0), and now and then switch Game Gear sides off.
                let r = random();
                if r & 1 != 0 {
                    let silence = 0x9f | ((r >> 1 & 3) as u8) << 5;
                    a.write(silence);
                    b.write(silence);
                }
                if r & 0x18 == 0 {
                    (a.stereo, b.stereo) = ((r >> 8) as u8, (r >> 8) as u8);
                }
                // The same number of ticks: `a` one at a time, `b` from edge
                // to edge, with no output change on the ticks it skips. Some
                // runs pass `MAX_SKIP` with every channel silent.
                let mut n = random() % if i % 32 == 0 { 3 * MAX_SKIP } else { 3000 };
                while n > 0 {
                    let mut combined = b.clone();
                    let edge = b.next_edge();
                    let quiet = (edge - 1).min(n);
                    b.skip(quiet);
                    for _ in 0..quiet {
                        a.tick();
                        assert_eq!(a.output(), b.output());
                    }
                    n -= quiet;
                    if n > 0 {
                        a.tick();
                        b.tick();
                        combined.through_edge(edge);
                        assert_eq!(
                            (combined.counter, combined.out, combined.lfsr),
                            (b.counter, b.out, b.lfsr)
                        );
                        assert_eq!(a.output(), b.output());
                        n -= 1;
                    }
                }
                assert_eq!((a.counter, a.out, a.lfsr), (b.counter, b.out, b.lfsr));
            }
        }
    }

    #[test]
    fn data_byte_after_power_on_sets_channel_1_volume() {
        let mut p = Psg::new();
        p.write(0x05);
        assert_eq!(p.vol, [15, 5, 15, 15]);
    }

    #[test]
    fn psg_white_noise_uses_two_taps() {
        let mut p = Psg::new();
        p.write(0xe4); // white noise, rate N/512
        let start = p.lfsr;
        for _ in 0..0x20 {
            p.tick();
        }
        assert_ne!(p.lfsr, start);
    }
}
