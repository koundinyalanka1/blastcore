//! Yamaha OPLL. Each sample advances nine pairs of operators at clock / 72.
use super::ym2612::Ym2612;
use crate::state::{StateReader, StateWriter};

// YM2413 instrument ROM in the eight-byte user-instrument register format.
// The last three pairs are bass drum, hi-hat/snare and tom/cymbal.
const PATCHES: [[u8; 8]; 18] = [
    [0x71, 0x61, 0x1e, 0x17, 0xd0, 0x78, 0x00, 0x17],
    [0x13, 0x41, 0x1a, 0x0d, 0xd8, 0xf7, 0x23, 0x13],
    [0x13, 0x01, 0x99, 0x00, 0xf2, 0xc4, 0x11, 0x23],
    [0x31, 0x61, 0x0e, 0x07, 0xa8, 0x64, 0x70, 0x27],
    [0x32, 0x21, 0x1e, 0x06, 0xe0, 0x76, 0x00, 0x28],
    [0x31, 0x22, 0x16, 0x05, 0xe0, 0x71, 0x00, 0x18],
    [0x21, 0x61, 0x1d, 0x07, 0x82, 0x81, 0x10, 0x07],
    [0x23, 0x21, 0x2d, 0x14, 0xa2, 0x72, 0x00, 0x07],
    [0x61, 0x61, 0x1b, 0x06, 0x64, 0x65, 0x10, 0x17],
    [0x41, 0x61, 0x0b, 0x18, 0x85, 0xf7, 0x71, 0x07],
    [0x13, 0x01, 0x83, 0x11, 0xfa, 0xe4, 0x10, 0x04],
    [0x17, 0xc1, 0x24, 0x07, 0xf8, 0xf8, 0x22, 0x12],
    [0x61, 0x50, 0x0c, 0x05, 0xc2, 0xf5, 0x20, 0x42],
    [0x01, 0x01, 0x55, 0x03, 0xc9, 0x95, 0x03, 0x02],
    [0x61, 0x41, 0x89, 0x03, 0xf1, 0xe4, 0x40, 0x13],
    [0x01, 0x01, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d],
    [0x01, 0x01, 0x00, 0x00, 0xc8, 0xd8, 0xa7, 0x48],
    [0x05, 0x01, 0x00, 0x00, 0xf8, 0xaa, 0x59, 0x55],
];

const MULT: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
const KSL: [i32; 16] = [
    0, 32, 40, 45, 48, 51, 53, 55, 56, 58, 59, 60, 61, 62, 63, 64,
];

#[derive(Clone, Copy, PartialEq)]
enum Envelope {
    Off,
    Damp,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy)]
struct Operator {
    phase: u32,
    attenuation: u8,
    envelope: Envelope,
    keyed: bool,
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            phase: 0,
            attenuation: 127,
            envelope: Envelope::Off,
            keyed: false,
        }
    }
}

impl Operator {
    fn key(&mut self, on: bool, carrier: bool) {
        if on && !self.keyed {
            self.envelope = Envelope::Damp;
        }
        if !on && self.keyed && carrier {
            self.envelope = Envelope::Release;
        }
        self.keyed = on;
    }

    fn envelope(
        &mut self,
        patch: &[u8; 8],
        slot: usize,
        pitch: u8,
        sustain: bool,
        time: u32,
        free_phase: bool,
    ) {
        use Envelope::*;
        let flags = patch[slot];
        let ar_dr = patch[4 + slot];
        let sl_rr = patch[6 + slot];
        let held = flags & 32 != 0;
        let rate = match self.envelope {
            Off => return,
            Damp => 12,
            Attack => ar_dr >> 4,
            Decay => ar_dr & 15,
            Sustain if held => 0,
            Sustain => sl_rr & 15,
            Release if sustain => 5,
            Release if held => sl_rr & 15,
            Release => 7,
        };
        let scaled = ((rate << 2) + if flags & 16 != 0 { pitch } else { pitch >> 2 }).min(63);
        let shift = 13u32.saturating_sub(u32::from(scaled / 4));
        let step = if rate == 0 || time & ((1 << shift) - 1) != 0 {
            0
        } else {
            // Fractional rates insert extra steps in an eight-tick period.
            let beat = (time >> shift) & 7;
            let mask = [0x55u8, 0x57, 0x77, 0x7f][(scaled & 3) as usize];
            ((mask >> beat) & 1) << (scaled / 4).saturating_sub(13)
        };
        if self.envelope == Attack {
            if scaled >= 60 {
                self.attenuation = 0;
            } else if step > 0 {
                self.attenuation = self.attenuation.saturating_sub(
                    ((u16::from(self.attenuation) + 1) * u16::from(step)).div_ceil(8) as u8,
                );
            }
            if self.attenuation == 0 {
                self.envelope = Decay;
            }
        } else {
            self.attenuation = self.attenuation.saturating_add(step).min(127);
            if self.envelope == Damp && self.attenuation >= 124 {
                self.envelope = Attack;
                if !free_phase {
                    self.phase = 0;
                }
            } else if self.envelope == Decay && self.attenuation >= (sl_rr >> 4) * 8 {
                self.envelope = Sustain;
            } else if self.envelope == Release && self.attenuation == 127 {
                self.envelope = Off;
            }
        }
    }

    fn wave(&self, phase: i32, level: u32, half: bool) -> i32 {
        if self.attenuation >= 124 || (half && phase & 512 != 0) {
            return 0;
        }
        // OPLL attenuation steps are four times the size of the OPN steps.
        Ym2612::op_out(phase as u32, (u32::from(self.attenuation) + level) * 4) / 2
    }
}

#[derive(Clone)]
pub(crate) struct Ym2413 {
    regs: [u8; 64],
    pub address: u8,
    ops: [[Operator; 2]; 9],
    feedback: [[i32; 2]; 9],
    time: u32,
    noise: u32,
}

impl Default for Ym2413 {
    fn default() -> Self {
        Self {
            regs: [0; 64],
            address: 0,
            ops: [[Operator::default(); 2]; 9],
            feedback: [[0; 2]; 9],
            time: 0,
            noise: 1,
        }
    }
}

impl Ym2413 {
    pub fn write(&mut self, value: u8) {
        let mut addr = usize::from(self.address & 63);
        if addr >= 16 && addr & 15 >= 9 {
            addr -= 9;
        }
        self.regs[addr] = value;
        if addr == 14 || (0x20..=0x28).contains(&addr) {
            let rhythm = self.regs[14];
            for (ch, pair) in self.ops.iter_mut().enumerate() {
                let key = self.regs[32 + ch] & 16 != 0;
                for (slot, op) in pair.iter_mut().enumerate() {
                    let drums = rhythm & 32 != 0 && ch >= 6;
                    let drum_key = drums
                        && rhythm & [[16, 16], [1, 8], [4, 2]][ch.saturating_sub(6)][slot] != 0;
                    op.key(key || drum_key, slot == 1 || (drums && ch >= 7));
                }
            }
        }
    }

    pub fn clock(&mut self) -> i32 {
        self.time = self.time.wrapping_add(1);
        let am_step = (self.time / 64) % 210;
        let am = am_step.min(210 - am_step) >> 3;
        let vibrato = [0, 1, 2, 1, 0, -1, -2, -1][(self.time as usize / 1024) & 7];
        let rhythm = self.regs[14] & 32 != 0;
        let mut mix = 0;
        let hat = self.ops[7][0].phase >> 9;
        let cym = self.ops[8][1].phase >> 9;
        let metal = ((hat >> 2 ^ hat >> 7) | (hat >> 3 ^ cym >> 5) | (cym >> 3 ^ cym >> 5)) & 1;
        for ch in 0..9 {
            let hi = self.regs[32 + ch];
            let fnum = u32::from(self.regs[16 + ch]) + (u32::from(hi & 1) << 8);
            let block = u32::from((hi >> 1) & 7);
            let inst = self.regs[48 + ch];
            let drums = rhythm && ch >= 6;
            let split = drums && ch >= 7;
            let patch = if drums {
                PATCHES[15 + ch - 6]
            } else if inst >> 4 != 0 {
                PATCHES[usize::from(inst >> 4) - 1]
            } else {
                self.regs[..8].try_into().unwrap()
            };
            let mut modulation = 0;
            for slot in 0..2 {
                let op = &mut self.ops[ch][slot];
                let flags = patch[slot];
                let pitch = block * 2 + (fnum >> 8);
                let free_phase = split && ((ch == 7 && slot == 0) || (ch == 8 && slot == 1));
                op.envelope(
                    &patch,
                    slot,
                    pitch as u8,
                    hi & 32 != 0,
                    self.time,
                    free_phase,
                );
                let pm = if flags & 64 != 0 {
                    vibrato * (fnum as i32 >> 6) / 2
                } else {
                    0
                };
                let delta =
                    (((fnum as i32 * 2 + pm) as u32 * MULT[(flags & 15) as usize]) << block) >> 2;
                op.phase = (op.phase + delta) & 0x7ffff;
                let pg = (op.phase >> 9) as i32;
                let ksl = patch[2 + slot] >> 6;
                let key_level = if ksl == 0 {
                    0
                } else {
                    ((KSL[(fnum >> 5) as usize] * 2 - (8 - block as i32) * 16).max(0) >> (3 - ksl))
                        as u32
                };
                let volume = if slot == 1 {
                    (inst & 15) * 8
                } else if split {
                    (inst >> 4) * 8
                } else {
                    (patch[2] & 63) * 2
                };
                let level = key_level + u32::from(volume) + if flags & 128 != 0 { am } else { 0 };
                let fb = patch[3] & 7;
                let phase = match (ch, slot) {
                    (7, 0) if split => {
                        (metal as i32 * 512)
                            + if metal ^ (self.noise & 1) != 0 {
                                0xd0
                            } else {
                                0x34
                            }
                    }
                    (7, 1) if split => {
                        (pg & 256) * 2 + (((pg >> 8) & 1) ^ (self.noise as i32 & 1)) * 256
                    }
                    (8, 1) if split => 256 + metal as i32 * 512,
                    (_, 0) if fb != 0 && !split => {
                        pg + (self.feedback[ch].iter().sum::<i32>() >> (9 - fb))
                    }
                    (_, 1) if !split => pg + 2 * (modulation >> 1),
                    _ => pg,
                };
                let out = op.wave(phase, level, patch[3] & (8 << slot) != 0);
                if slot == 0 {
                    self.feedback[ch] = [self.feedback[ch][1], out];
                    modulation = out;
                }
                if slot == 1 || split {
                    mix += if drums { 2 * out } else { out };
                }
            }
        }
        for _ in 0..18 {
            if self.noise & 1 != 0 {
                self.noise ^= 0x800200;
            }
            self.noise >>= 1;
        }
        mix * 195 / 100
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.u8(self.address);
        w.u32(self.time);
        w.u32(self.noise);
        for (pair, feedback) in self.ops.iter().zip(self.feedback) {
            for op in pair {
                w.u32(op.phase);
                w.u8(op.attenuation);
                w.u8(op.envelope as u8);
                w.bool(op.keyed);
            }
            for sample in feedback {
                w.i32(sample);
            }
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.regs);
        self.address = r.u8();
        self.time = r.u32();
        self.noise = r.u32();
        r.bad |= !(1..=0x7fffff).contains(&self.noise);
        for (pair, feedback) in self.ops.iter_mut().zip(&mut self.feedback) {
            for op in pair {
                op.phase = r.u32();
                op.attenuation = r.u8();
                op.envelope = match r.u8() {
                    0 => Envelope::Off,
                    1 => Envelope::Damp,
                    2 => Envelope::Attack,
                    3 => Envelope::Decay,
                    4 => Envelope::Sustain,
                    5 => Envelope::Release,
                    _ => {
                        r.bad = true;
                        Envelope::Off
                    }
                };
                op.keyed = r.bool();
                r.bad |= op.phase > 0x7ffff || op.attenuation > 127;
            }
            for sample in feedback {
                *sample = r.i32();
                r.bad |= sample.unsigned_abs() > 4096;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(chip: &mut Ym2413, reg: u8, value: u8) {
        chip.address = reg;
        chip.write(value);
    }
    #[test]
    fn user_patch_mirrors_pitch_and_key_release() {
        let mut chip = Ym2413::default();
        for (r, v) in [0x21, 0x21, 0x3f, 0, 0xf0, 0xf0, 0x0f, 0x0f]
            .into_iter()
            .enumerate()
        {
            write(&mut chip, r as u8, v);
        }
        write(&mut chip, 0x19, 0x22);
        write(&mut chip, 0x29, 0x19);
        let pcm: Vec<_> = (0..49716).map(|_| chip.clock()).collect();
        let hz = pcm.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
        assert!((437..=443).contains(&hz), "{hz}");
        write(&mut chip, 0x20, 9);
        assert!((0..4096).map(|_| chip.clock()).skip(2048).all(|s| s == 0));
    }

    #[test]
    fn all_five_rhythm_keys_sound_independently() {
        for key in [1, 2, 4, 8, 16] {
            let mut chip = Ym2413::default();
            for ch in 6..9 {
                write(&mut chip, 16 + ch, 0xa3);
                write(&mut chip, 32 + ch, 0x09);
            }
            write(&mut chip, 14, 32 | key);
            assert!((0..2048).any(|_| chip.clock() != 0), "rhythm {key}");
        }
    }
}
