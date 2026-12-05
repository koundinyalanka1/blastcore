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

#[derive(Clone, Debug)]
pub struct Psg {
    tone: [u16; 3],
    noise: u8,
    vol: [u8; 4],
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
            let ch = (self.latch >> 1) as usize;
            if self.latch & 1 != 0 {
                self.vol[ch] = v & 15;
            } else if ch == 3 {
                self.set_noise(v);
            } else {
                self.tone[ch] = (self.tone[ch] & 0x3f0) | (v & 15) as u16;
            }
        } else {
            let ch = (self.latch >> 1) as usize;
            if self.latch & 1 != 0 {
                self.vol[ch] = v & 15;
            } else if ch == 3 {
                self.set_noise(v);
            } else {
                self.tone[ch] = (self.tone[ch] & 15) | ((v & 0x3f) as u16) << 4;
            }
        }
    }

    /// Advance one internal tick (input clock / 16).
    pub fn tick(&mut self) {
        for ch in 0..3 {
            if self.counter[ch] > 0 {
                self.counter[ch] -= 1;
            }
            if self.counter[ch] == 0 {
                // On the integrated chip, periods 0 and 1 toggle on every
                // tick, ultrasonic, so the channel averages half its level:
                // sample playback through the volume register sounds at that
                // level on hardware and in GPGX, and a channel leaving period
                // 0 starts with the phase the tick count gives it (measured,
                // ROADMAP 2026-12-04).
                self.counter[ch] = self.period(ch);
                self.out[ch] = !self.out[ch];
            }
        }
        if self.counter[3] > 0 {
            self.counter[3] -= 1;
        }
        if self.counter[3] == 0 {
            self.counter[3] = match self.noise & 3 {
                0 => 0x10,
                1 => 0x20,
                2 => 0x40,
                _ => self.period(2),
            };
            self.out[3] = !self.out[3];
            if self.out[3] {
                let l = self.lfsr;
                let (fb, top) = match (self.noise & 4 != 0, self.discrete) {
                    (true, false) => ((l ^ l >> 3) & 1, 15),
                    (true, true) => ((l >> 1 ^ l >> 2) & 1, 14),
                    (false, false) => (l & 1, 15),
                    (false, true) => (l & 1, 14),
                };
                self.lfsr = (l >> 1) | (fb << top);
            }
        }
    }

    /// Current (left, right) output.
    pub fn output(&self) -> (i32, i32) {
        let mut l = 0i32;
        let mut r = 0i32;
        for ch in 0..4 {
            let on = if ch == 3 {
                self.lfsr & 1 != 0
            } else {
                self.out[ch]
            };
            if on {
                let v = VOLUME[self.vol[ch] as usize] as i32;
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
