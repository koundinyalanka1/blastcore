//! Yamaha OPLL (YM2413). Each sample advances nine pairs of operators at clock / 72.
use super::ym2612::{Tables, Ym2612, tables};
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

/// Hardware cosine LFO PM table indexed by `[fnum >> 6][pm_step]`.
const LFO_PM: [[i32; 8]; 8] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [1, 0, 0, 0, -1, 0, 0, 0],
    [2, 1, 0, -1, -2, -1, 0, 1],
    [3, 1, 0, -1, -3, -1, 0, 1],
    [4, 2, 0, -2, -4, -2, 0, 2],
    [5, 2, 0, -2, -5, -2, 0, 2],
    [6, 3, 0, -3, -6, -3, 0, 3],
    [7, 3, 0, -3, -7, -3, 0, 3],
];

/// Envelope increment rows (16 beats) for decay/sustain/release/damp.
const EG_INC: [[u8; 16]; 13] = [
    // rates 1..12 (sub 0..3)
    [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1],
    // rate 13 (sub 0..3)
    [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1],
    [0, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    // rate 14 (sub 0..3)
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 2, 2, 2, 2],
    [1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
    // rate 15
    [2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
];

/// Envelope multiplier rows (16 beats) for attack.
const EG_MUL: [[u8; 16]; 16] = [
    // rates 1..11 (sub 0..3)
    [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1],
    // rate 12 (sub 0..3)
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 2, 2, 2, 2],
    [1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
    // rate 13 (sub 0..3)
    [2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
    [2, 2, 2, 2, 4, 4, 4, 4, 2, 2, 2, 2, 2, 2, 2, 2],
    [2, 2, 2, 2, 4, 4, 4, 4, 2, 2, 2, 2, 4, 4, 4, 4],
    [2, 2, 2, 2, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4],
    // rate 14 (sub 0..3)
    [4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4],
    [4, 4, 4, 4, 8, 8, 8, 8, 4, 4, 4, 4, 4, 4, 4, 4],
    [4, 4, 4, 4, 8, 8, 8, 8, 4, 4, 4, 4, 8, 8, 8, 8],
    [4, 4, 4, 4, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8],
];

fn decay_step(rate: u8, ksr: u8, time: u32) -> u8 {
    if rate == 0 {
        return 0;
    }
    let scaled = ((rate << 2) + ksr).min(63);
    let shift = 13u32.saturating_sub(u32::from(scaled >> 2));
    if time & ((1 << shift) - 1) != 0 {
        return 0;
    }
    let row = match scaled {
        0..=3 => return 0,
        4..=51 => (scaled & 3) as usize,
        52..=55 => 4 + (scaled & 3) as usize,
        56..=59 => 8 + (scaled & 3) as usize,
        _ => 12,
    };
    EG_INC[row][((time >> shift) & 15) as usize]
}

fn attack_mul(rate: u8, ksr: u8, time: u32) -> u8 {
    if rate == 0 {
        return 0;
    }
    let scaled = ((rate << 2) + ksr).min(63);
    if scaled >= 60 {
        // Rates 15.0..15.3 snap on Damp->Attack and are blocked mid-Attack.
        return 0;
    }
    let shift = if scaled >= 48 {
        0
    } else {
        13u32.saturating_sub(u32::from(scaled >> 2))
    };
    // Attack updates on four consecutive ticks per period (`& ~3`).
    let mask = ((1u32 << shift) - 1) & !3;
    if time & mask != 0 {
        return 0;
    }
    let row = match scaled {
        0..=3 => return 0,
        4..=47 => (scaled & 3) as usize,
        48..=51 => 4 + (scaled & 3) as usize,
        52..=55 => 8 + (scaled & 3) as usize,
        _ => 12 + (scaled & 3) as usize,
    };
    EG_MUL[row][((time >> shift) & 15) as usize]
}

#[derive(Clone, Copy, Debug, PartialEq)]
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
    fn key(&mut self, on: bool) {
        if on && !self.keyed {
            self.envelope = Envelope::Damp;
        }
        if !on && self.keyed {
            self.envelope = if self.attenuation >= 124 {
                Envelope::Off
            } else {
                Envelope::Release
            };
        }
        self.keyed = on;
    }

    /// Advance the envelope by one sample. Returns `true` if Damp completed
    /// (carrier resets both slots' phases).
    #[inline(always)]
    fn envelope(
        &mut self,
        patch: &[u8; 8],
        slot: usize,
        pitch: u8,
        sustain: bool,
        releases: bool,
        time: u32,
    ) -> bool {
        use Envelope::*;
        let flags = patch[slot];
        let ar_dr = patch[4 + slot];
        let sl_rr = patch[6 + slot];
        let held = flags & 32 != 0;
        let ksr = if flags & 16 != 0 { pitch } else { pitch >> 2 };

        match self.envelope {
            Off => {
                self.attenuation = 127;
            }
            Damp => {
                if self.attenuation >= 124 {
                    self.envelope = Attack;
                    let ar = ar_dr >> 4;
                    if ar != 0 && ((ar << 2) + ksr) >= 60 {
                        self.attenuation = 0;
                    }
                    return true;
                }
                let step = decay_step(12, ksr, time);
                self.attenuation = self.attenuation.saturating_add(step).min(127);
            }
            Attack => {
                if self.attenuation == 0 {
                    self.envelope = Decay;
                } else {
                    let mul = attack_mul(ar_dr >> 4, ksr, time);
                    if mul > 0 {
                        let a = self.attenuation as i32;
                        self.attenuation = (a + ((!a * mul as i32) >> 4)).max(0) as u8;
                    }
                }
            }
            Decay => {
                let sl = (sl_rr >> 4) * 8;
                if (self.attenuation & !7) == sl {
                    self.envelope = Sustain;
                } else {
                    let step = decay_step(ar_dr & 15, ksr, time);
                    self.attenuation = self.attenuation.saturating_add(step).min(127);
                    if self.attenuation >= 124 {
                        self.envelope = Off;
                    }
                }
            }
            Sustain => {
                if !held {
                    let step = decay_step(sl_rr & 15, ksr, time);
                    self.attenuation = self.attenuation.saturating_add(step).min(127);
                    if self.attenuation >= 124 {
                        self.envelope = Off;
                    }
                }
            }
            Release => {
                // Melody modulators hold their attenuation frozen in Release.
                if releases {
                    let rate = if sustain {
                        5
                    } else if held {
                        sl_rr & 15
                    } else {
                        7
                    };
                    let step = decay_step(rate, ksr, time);
                    self.attenuation = self.attenuation.saturating_add(step).min(127);
                    if self.attenuation >= 124 {
                        self.envelope = Off;
                    }
                }
            }
        }
        false
    }

    fn wave(&self, table: &Tables, phase: i32, level: u32, half: bool) -> i32 {
        if self.envelope == Envelope::Off || self.attenuation >= 124 || (half && phase & 512 != 0) {
            return 0;
        }
        // OPLL attenuation steps are four times the size of the OPN steps.
        Ym2612::op_out_with(
            table,
            phase as u32,
            (u32::from(self.attenuation) + level) * 4,
        ) / 2
    }
}

/// Parameters derived entirely from the register file. Pitch modulation
/// visits eight steps, each lasting 1024 samples. Keep each step's phase
/// increments together so the audio loop only needs the current pair.
#[derive(Clone, Copy, Default)]
struct Voice {
    patch: [u8; 8],
    level: [u32; 2],
    delta: [[u32; 2]; 8],
    pitch: u8,
    sustain: bool,
}

impl Voice {
    fn decode(regs: &[u8; 64], ch: usize) -> Self {
        let hi = regs[32 + ch];
        let fnum = u32::from(regs[16 + ch]) + (u32::from(hi & 1) << 8);
        let block = u32::from((hi >> 1) & 7);
        let inst = regs[48 + ch];
        let drums = regs[14] & 32 != 0 && ch >= 6;
        let patch = if drums {
            PATCHES[15 + ch - 6]
        } else if inst >> 4 != 0 {
            PATCHES[usize::from(inst >> 4) - 1]
        } else {
            regs[..8].try_into().unwrap()
        };
        let mut voice = Self {
            patch,
            pitch: (block * 2 + (fnum >> 8)) as u8,
            sustain: hi & 32 != 0,
            ..Self::default()
        };
        for slot in 0..2 {
            let ksl = patch[2 + slot] >> 6;
            let key_level = if ksl == 0 {
                0
            } else {
                ((KSL[(fnum >> 5) as usize] * 2 - (8 - block as i32) * 16).max(0) >> (3 - ksl))
                    as u32
            };
            let volume = if slot == 1 {
                (inst & 15) * 8
            } else if drums && ch >= 7 {
                (inst >> 4) * 8
            } else {
                (patch[2] & 63) * 2
            };
            voice.level[slot] = key_level + u32::from(volume);
            let flags = patch[slot];
            let mul = MULT[(flags & 15) as usize];
            for (step, delta) in voice.delta.iter_mut().enumerate() {
                let pm = if flags & 64 != 0 {
                    LFO_PM[(fnum >> 6) as usize][step]
                } else {
                    0
                };
                // Work in half F-number units even with no vibrato.
                let bf = ((block << 9) | fnum) as i32 * 2 + pm;
                let b = ((bf >> 10) & 7) as u32;
                let f = (bf & 0x3ff) as u32;
                delta[slot] = (f * mul) << (b + 5);
            }
        }
        voice
    }
}

/// The noise register shifts 18 times per sample. In nine shifts only
/// the low nine input bits participate in feedback. The remaining bits
/// just shift down and XOR with that feedback.
fn advance_noise(mut noise: u32) -> u32 {
    static FEEDBACK: [u32; 512] = {
        let mut table = [0; 512];
        let mut i = 0;
        while i < table.len() {
            let mut x = i as u32;
            let mut n = 0;
            while n < 9 {
                if x & 1 != 0 {
                    x ^= 0x800200;
                }
                x >>= 1;
                n += 1;
            }
            table[i] = x;
            i += 1;
        }
        table
    };
    for _ in 0..2 {
        noise = (noise >> 9) ^ FEEDBACK[(noise & 511) as usize];
    }
    noise
}

/// A conservative shortcut rebuilt from the serialized chip state.
/// Active also covers a voice whose last feedback samples are draining.
#[derive(Clone, Copy, PartialEq)]
enum VoiceState {
    Reset,
    PhaseOnly,
    Active,
}

#[derive(Clone)]
pub(crate) struct Ym2413 {
    voices: [Voice; 9],
    regs: [u8; 64],
    pub address: u8,
    ops: [[Operator; 2]; 9],
    feedback: [[i32; 2]; 9],
    time: u32,
    noise: u32,
    voice_state: VoiceState,
}

impl Default for Ym2413 {
    fn default() -> Self {
        Self {
            voices: [Voice::default(); 9],
            regs: [0; 64],
            address: 0,
            ops: [[Operator::default(); 2]; 9],
            feedback: [[0; 2]; 9],
            time: 0,
            noise: 1,
            voice_state: VoiceState::Reset,
        }
    }
}

impl Ym2413 {
    pub fn write(&mut self, value: u8) {
        if self.address >= 64 {
            return;
        }
        let mut addr = usize::from(self.address);
        if addr >= 16 && addr & 15 >= 9 {
            addr -= 9;
        }
        let old = self.regs[addr];
        self.regs[addr] = value;
        if old != value {
            if self.voice_state == VoiceState::Reset {
                self.voice_state = VoiceState::PhaseOnly;
            }
            match addr {
                // A user patch can be shared by any number of voices.
                0..=7 => self.refresh(0..9),
                14 if (old ^ value) & 32 != 0 => self.refresh(6..9),
                16.. => {
                    let ch = addr & 15;
                    self.voices[ch] = Voice::decode(&self.regs, ch);
                }
                _ => {}
            }
        }
        if addr == 14 || (0x20..=0x28).contains(&addr) {
            let rhythm = self.regs[14];
            for (ch, pair) in self.ops.iter_mut().enumerate() {
                let key = self.regs[32 + ch] & 16 != 0;
                for (slot, op) in pair.iter_mut().enumerate() {
                    let drums = rhythm & 32 != 0 && ch >= 6;
                    let drum_key = drums
                        && rhythm & [[16, 16], [1, 8], [4, 2]][ch.saturating_sub(6)][slot] != 0;
                    op.key(key || drum_key);
                }
            }
            self.refresh_silence();
        }
    }

    fn refresh_silence(&mut self) {
        self.voice_state = if !self
            .ops
            .iter()
            .flatten()
            .all(|op| op.envelope == Envelope::Off && op.attenuation == 127)
            || self.feedback != [[0; 2]; 9]
        {
            VoiceState::Active
        } else if self.regs == [0; 64] {
            VoiceState::Reset
        } else {
            VoiceState::PhaseOnly
        };
    }

    fn refresh(&mut self, channels: std::ops::Range<usize>) {
        for ch in channels {
            self.voices[ch] = Voice::decode(&self.regs, ch);
        }
    }

    pub fn clock(&mut self) -> i32 {
        if self.voice_state != VoiceState::Active {
            // Noise, LFO and any programmed phase increments determine
            // the next audible sample even with every envelope off.
            self.time = self.time.wrapping_add(1);
            if self.voice_state == VoiceState::PhaseOnly {
                let step = (self.time as usize / 1024) & 7;
                for (pair, voice) in self.ops.iter_mut().zip(&self.voices) {
                    for (op, delta) in pair.iter_mut().zip(voice.delta[step]) {
                        op.phase = op.phase.wrapping_add(delta) & 0x03ff_ffff;
                    }
                }
            }
            self.noise = advance_noise(self.noise);
            return 0;
        }
        // Advance LFO, evaluate channel outputs, then advance envelopes, phases
        // and noise (hardware / OPLL sample order).
        // Take one shared reference for all 18 operator outputs.
        let table = tables();
        let lfo_t = self.time.wrapping_add(1);
        let am_idx = (lfo_t / 64) % 210;
        let am_raw = if am_idx < 7 {
            0
        } else if am_idx < 107 {
            (am_idx - 7) / 4 + 1
        } else if am_idx < 110 {
            26
        } else {
            25 - (am_idx - 110) / 4
        };
        let am = am_raw >> 1;
        let pm_step = (lfo_t as usize / 1024) & 7;
        let rhythm = self.regs[14] & 32 != 0;
        let mut mix = 0;

        let hat = self.ops[7][0].phase >> 16;
        let cym = self.ops[8][1].phase >> 16;
        let metal = ((hat >> 2 ^ hat >> 7) | (hat >> 3 ^ cym >> 5) | (cym >> 3 ^ cym >> 5)) & 1;

        for ch in 0..9 {
            let voice = &self.voices[ch];
            // A pair of off envelopes outputs zero and cannot reset
            // phase. Still flush one feedback sample, normalize attenuation
            // and advance both phases, including the percussion sources.
            if self.ops[ch].iter().all(|op| op.envelope == Envelope::Off) {
                self.feedback[ch] = [self.feedback[ch][1], 0];
                for op in &mut self.ops[ch] {
                    op.attenuation = 127;
                }
            } else {
                let patch = &voice.patch;
                let drums = rhythm && ch >= 6;
                let split = drums && ch >= 7;
                // 1-sample modulator delay: carrier sees previous sample's modulator output.
                let prev_mod = self.feedback[ch][1];
                for slot in 0..2 {
                    let op = &self.ops[ch][slot];
                    let flags = patch[slot];
                    let pg = (op.phase >> 16) as i32;
                    let level = voice.level[slot] + if flags & 128 != 0 { am } else { 0 };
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
                        // Snare drum phase derives from hi-hat (ch 7 slot 0), not slot 1.
                        (7, 1) if split => {
                            let bit8 = ((hat >> 8) & 1) as i32;
                            let base = if bit8 != 0 { 0x200 } else { 0x100 };
                            base ^ ((self.noise as i32 & 1) << 8)
                        }
                        (8, 1) if split => 256 + metal as i32 * 512,
                        (_, 0) if fb != 0 && !split => {
                            pg + (self.feedback[ch].iter().sum::<i32>() >> (9 - fb))
                        }
                        (_, 1) if !split => pg + 2 * (prev_mod >> 1),
                        _ => pg,
                    };
                    let out = op.wave(table, phase, level, patch[3] & (8 << slot) != 0);
                    if slot == 0 {
                        self.feedback[ch] = [self.feedback[ch][1], out];
                    }
                    if slot == 1 || split {
                        mix += if drums { 2 * out } else { out };
                    }
                }

                // Hat and cymbal were sampled before this loop. Remaining
                // envelope and phase changes affect only the next sample.
                // Only the carrier finishing Damp resets both phases.
                // Melody modulators keep their level on release.
                self.ops[ch][0].envelope(patch, 0, voice.pitch, voice.sustain, drums, lfo_t);
                if self.ops[ch][1].envelope(patch, 1, voice.pitch, voice.sustain, true, lfo_t) {
                    self.ops[ch][0].phase = 0;
                    self.ops[ch][1].phase = 0;
                }
            }
            for (op, delta) in self.ops[ch].iter_mut().zip(voice.delta[pm_step]) {
                op.phase = op.phase.wrapping_add(delta) & 0x03ff_ffff;
            }
        }
        self.time = lfo_t;
        self.noise = advance_noise(self.noise);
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
        self.refresh(0..9);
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
                r.bad |= op.phase > 0x03ff_ffff || op.attenuation > 127;
            }
            for sample in feedback {
                *sample = r.i32();
                r.bad |= sample.unsigned_abs() > 4096;
            }
        }
        self.refresh_silence();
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

    #[test]
    fn out_of_range_addresses_are_ignored_and_modulator_freezes_on_release() {
        let mut chip = Ym2413::default();
        write(&mut chip, 0x10, 0x55);
        write(&mut chip, 0x50, 0xaa); // >= 0x40 must not alias onto 0x10
        assert_eq!(chip.regs[0x10], 0x55);

        // Key on Violin (inst 1), run briefly, then key off: modulator enters
        // Release and freezes its attenuation.
        write(&mut chip, 0x30, 0x10);
        write(&mut chip, 0x10, 0xa3);
        write(&mut chip, 0x20, 0x19);
        for _ in 0..200 {
            chip.clock();
        }
        write(&mut chip, 0x20, 0x09);
        let att_at_off = chip.ops[0][0].attenuation;
        assert_eq!(chip.ops[0][0].envelope, Envelope::Release);
        for _ in 0..500 {
            chip.clock();
        }
        assert_eq!(chip.ops[0][0].attenuation, att_at_off);
    }

    #[test]
    fn low_octave_odd_fnum_and_vibrato_preserve_fractional_phase() {
        // Block 0 with ML=0 (0.5x) and odd fnum=1 must still advance phase
        // without truncating to zero (16-bit fractional accumulator).
        let mut chip = Ym2413::default();
        for (r, v) in [0x00, 0x00, 0x3f, 0, 0xf0, 0xf0, 0x0f, 0x0f]
            .into_iter()
            .enumerate()
        {
            write(&mut chip, r as u8, v);
        }
        write(&mut chip, 0x10, 0x01); // fnum = 1, block = 0
        write(&mut chip, 0x20, 0x10); // key on
        chip.clock(); // Damp -> Attack, resets phase
        let p0 = chip.ops[0][1].phase;
        chip.clock();
        assert_eq!(chip.ops[0][1].phase.wrapping_sub(p0), 1 << 6);

        // Key-off while already at max attenuation transitions directly to Off.
        let mut c2 = Ym2413::default();
        write(&mut c2, 0x20, 0x10);
        write(&mut c2, 0x20, 0x00);
        assert_eq!(c2.ops[0][1].envelope, Envelope::Off);
    }
    #[test]
    fn reset_voices_keep_noise_time_and_wake_up_for_rhythm() {
        fn state(chip: &Ym2413) -> Vec<u8> {
            let mut w = StateWriter::new();
            chip.save(&mut w);
            w.buf
        }
        let mut fast = Ym2413 {
            time: u32::MAX - 15,
            ..Ym2413::default()
        };
        let mut slow = fast.clone();
        slow.voice_state = VoiceState::Active;
        for _ in 0..8193 {
            assert_eq!(fast.clock(), slow.clock());
        }
        let bytes = state(&fast);
        assert_eq!(bytes, state(&slow));
        write(&mut fast, 0x10, 7);
        let mut r = StateReader::new(&bytes);
        fast.load(&mut r);
        assert!(!r.bad && fast.voice_state == VoiceState::Reset);
        for chip in [&mut fast, &mut slow] {
            write(chip, 0x17, 0xc0);
            write(chip, 0x27, 0x0b);
            write(chip, 0x18, 0x40);
            write(chip, 0x28, 0x07);
            write(chip, 0x0e, 0x20);
            assert!(chip.voice_state == VoiceState::PhaseOnly);
        }
        slow.voice_state = VoiceState::Active;
        for _ in 0..8193 {
            assert_eq!(fast.clock(), slow.clock());
        }
        assert_eq!(state(&fast), state(&slow));
        let bytes = state(&fast);
        let mut r = StateReader::new(&bytes);
        fast.load(&mut r);
        assert!(!r.bad && fast.voice_state == VoiceState::PhaseOnly);
        for chip in [&mut fast, &mut slow] {
            write(chip, 0x0e, 0x3f);
            assert!(chip.voice_state == VoiceState::Active);
        }
        let mut heard = false;
        for _ in 0..4096 {
            let sample = fast.clock();
            heard |= sample != 0;
            assert_eq!(sample, slow.clock());
        }
        assert!(heard);
        assert_eq!(state(&fast), state(&slow));

        // A state with clear registers can still have pending feedback.
        let mut chip = Ym2413::default();
        chip.feedback[1] = [7, 9];
        let bytes = state(&chip);
        let mut r = StateReader::new(&bytes);
        fast.load(&mut r);
        assert!(!r.bad && fast.voice_state == VoiceState::Active);
        fast.clock();
        assert_eq!(fast.feedback[1], [9, 0]);
    }

    #[test]
    fn register_sweep_preserves_opll_samples_and_states() {
        let mut chip = Ym2413::default();
        let mut seed = 0x7e23_5e3fu32;
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut byte = |v: u8| {
            hash = (hash ^ u64::from(v)).wrapping_mul(0x100_0000_01b3);
        };
        // Cross all PM steps and switch patches, rhythm and key states.
        // Include mirrored registers and reload into an unrelated chip.
        for tick in 0..65536 {
            if tick % 23 == 0 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                write(&mut chip, (seed & 63) as u8, (seed >> 16) as u8);
            }
            chip.clock().to_le_bytes().into_iter().for_each(&mut byte);
            if tick % 997 == 0 {
                let mut w = StateWriter::new();
                chip.save(&mut w);
                w.buf.iter().copied().for_each(&mut byte);
                let mut r = StateReader::new(&w.buf);
                chip = Ym2413::default();
                chip.load(&mut r);
                assert!(!r.bad);
            }
        }
        // Signature of the per-sample decoder from 671ecda.
        assert_eq!(hash, 0x377e_1c02_f52c_981f);
    }
}
