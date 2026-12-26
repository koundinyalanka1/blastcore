//! Yamaha YM2413 (OPLL), one sample (72 clocks) at a time.
//!
//! The chip runs its 18 operators in turn, 4 clocks each: the modulators of
//! channels 0-2, their carriers, then channels 3-5 and 6-8 the same way. A
//! channel takes up its registers early in the sample, but after the first
//! three modulators. `clock` therefore runs those three ahead, for the next
//! sample, so that all of a channel changes in the same call. The output
//! matches the die-read Nuked OPLL sample for sample (docs/DIAGNOSTICS.md).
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

/// Phase steps of the MUL codes, in halves.
const MULT: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
/// Key scaling of the F-number's top four bits, in block 8.
const KSL: [i32; 16] = [
    0, 32, 40, 45, 48, 51, 53, 55, 56, 58, 59, 60, 61, 62, 63, 64,
];
/// A turn that no sample reaches.
const NEVER: i8 = i8::MAX;
/// The attenuation from which an operator counts as off.
const OFF: u8 = 124;
/// Full attenuation, where an operator puts out exactly zero.
const SILENT: u8 = 127;

/// The operators of a channel in the order of their turns, counted from the
/// first one `clock` runs for the sample: the first three modulators are
/// those of the next sample.
fn turn(ch: usize, slot: usize) -> i8 {
    let modulator = [18, 19, 20, 6, 7, 8, 12, 13, 14][ch];
    match (ch, slot) {
        (_, 0) => modulator,
        (0..=2, _) => modulator - 15,
        _ => modulator + 3,
    }
}

/// The slow counters, which all follow from the number of the sample.
#[derive(Clone, Copy)]
struct Tick {
    /// The sample within a step of the envelope timer, which takes four.
    count: u8,
    /// The envelope rates that move in this step, one bit each. Those from 48
    /// always do, and have a bit when they move at the higher of two speeds.
    /// Bit 0 is always set: rate 0 holds, so it can stand for any sample.
    moves: u64,
    /// Attenuation of the operators with tremolo.
    tremolo: u8,
    vibrato: usize,
}

impl Tick {
    fn at(sample: u32) -> Self {
        let timer = sample >> 2 & 0x3_ffff;
        // A rate four up moves twice as often, in the steps where the timer's
        // lowest set bit is one lower. The odd rates add steps between them.
        let slow = match timer.trailing_zeros() {
            z @ 0..=12 => 0xacf << (48 - 4 * z) >> 4,
            _ => 0,
        };
        let fast = [0xeeee, 0x8888, 0xcccc, 0][timer as usize & 3];
        // Up from 0 to 105 and back down, a step every 64 samples.
        let swing = sample.saturating_sub(1) / 64 % 210;
        Self {
            count: (sample & 3) as u8,
            moves: fast << 48 | slow & 0xffff_ffff_fff0 | 1,
            tremolo: (swing.min(210 - swing) >> 3) as u8,
            vibrato: (sample >> 10 & 7) as usize,
        }
    }

    /// The counters of the next sample, number `sample`: only the first one
    /// moves in most.
    #[inline(always)]
    fn after(&self, sample: u32) -> Self {
        match sample & 63 {
            1 => Self::at(sample),
            n if n & 3 == 0 => Self::at(sample),
            n => Self {
                count: (n & 3) as u8,
                ..*self
            },
        }
    }

    /// How far a decay or release moves in sample `count` of the step.
    fn fall(&self, rate: u8, count: u8) -> u8 {
        let moves = (self.moves >> rate & 1) as u8;
        match rate >> 2 {
            0 => 0,
            1..=11 if count == 3 => moves,
            1..=11 => 0,
            12 if moves != 0 => count & 1,
            12 => u8::from(count == 3),
            13 => moves | count & 1,
            14 => 1 + moves,
            _ => 2,
        }
    }

    /// The attenuation an attack leaves of `level`. Rates from 60 have no
    /// slope: they only take effect as the key goes on.
    fn rise(&self, rate: u8, level: u8) -> u8 {
        let moves = (self.moves >> rate & 1) as u8;
        let speed = match rate >> 2 {
            0 | 15 => 0,
            r @ 12..=14 => r - 11 + moves,
            _ => moves,
        };
        if speed == 0 {
            return level;
        }
        let level = i32::from(level);
        (level + (!level >> (5 - speed))) as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    /// Falling, or silent. A key turned on during it first damps the last
    /// note, and the attack starts once that is off.
    Release,
}

/// What the registers make of one operator.
#[derive(Clone, Copy, Default)]
struct Settings {
    /// Phase step at each position of the vibrato.
    step: [u32; 8],
    /// Total level and key scaling.
    level: u8,
    /// The attenuation, in eighths, at which the decay ends.
    sustain: u8,
    /// Envelope rate (0 holds, otherwise 4 to 63) of each stage with the key
    /// off and on.
    rates: [[u8; 4]; 2],
    key: bool,
    tremolo: bool,
    /// Cut the negative half of the sine.
    half: bool,
}

/// Parameters derived entirely from the register file.
#[derive(Clone, Copy, Default)]
struct Voice {
    ops: [Settings; 2],
    /// The part of a modulator's last two outputs that bends its phase, in
    /// 256ths.
    feedback: i32,
}

impl Voice {
    fn decode(regs: &[u8; 64], ch: usize) -> Self {
        let hi = regs[0x20 + ch];
        let fnum = u32::from(hi & 1) << 8 | u32::from(regs[0x10 + ch]);
        let block = u32::from(hi >> 1 & 7);
        let inst = regs[0x30 + ch];
        let hold = hi & 32 != 0;
        let drums = regs[14] & 32 != 0 && ch >= 6;
        let patch: [u8; 8] = if drums {
            PATCHES[9 + ch]
        } else if inst >> 4 != 0 {
            PATCHES[usize::from(inst >> 4) - 1]
        } else {
            regs[..8].try_into().unwrap()
        };
        let pitch = (block * 2 + (fnum >> 8)) as u8;
        let ops = std::array::from_fn(|slot| {
            let flags = patch[slot];
            // The hi-hat and tom use modulators, but as sounds of their own.
            let solo = drums && ch >= 7 && slot == 0;
            let drum_key = drums && regs[14] & [[16, 16], [1, 8], [4, 2]][ch - 6][slot] != 0;
            let ksl = patch[2 + slot] >> 6;
            let scale = match ksl {
                0 => 0,
                _ => {
                    let near = KSL[(fnum >> 5) as usize] - (8 - block as i32) * 8;
                    ((near.max(0) * 2) >> (3 - ksl)) as u8
                }
            };
            let volume = if slot == 1 {
                (inst & 15) * 8
            } else if solo {
                (inst >> 4) * 8
            } else {
                (patch[2] & 63) * 2
            };
            let ksr = if flags & 16 != 0 { pitch } else { pitch >> 2 };
            let rate = |r: u8| match r * 4 + ksr {
                _ if r == 0 => 0,
                fast @ 64.. => 60 | fast & 3,
                scaled => scaled,
            };
            let (attack, decay) = (rate(patch[4 + slot] >> 4), rate(patch[4 + slot] & 15));
            let release = rate(patch[6 + slot] & 15);
            let held = flags & 32 != 0;
            let sustain = if held { 0 } else { release };
            Settings {
                step: std::array::from_fn(|v| {
                    // The bend is 0, half, whole and half its depth, up in
                    // the first four positions and down in the others.
                    let bend = match v & 3 {
                        _ if flags & 64 == 0 => 0,
                        0 => 0,
                        2 => fnum >> 6,
                        _ => fnum >> 7,
                    };
                    let f = if v < 4 {
                        fnum * 2 + bend
                    } else {
                        fnum * 2 - bend
                    };
                    ((f << block >> 1) * MULT[usize::from(flags & 15)]) >> 1
                }),
                level: scale + volume,
                sustain: patch[6 + slot] >> 4,
                rates: [
                    if slot == 0 && !solo {
                        // A modulator keeps its level when the key goes off.
                        [0; 4]
                    } else if slot == 1 && !hold && !held {
                        [rate(7); 4]
                    } else {
                        let off = if hold { rate(5) } else { release };
                        [attack, decay, sustain, off]
                    },
                    [attack, decay, sustain, rate(12)],
                ],
                key: hi & 16 != 0 || drum_key,
                tremolo: flags & 128 != 0,
                half: patch[3] & (8 << slot) != 0,
            }
        });
        Self {
            ops,
            feedback: match patch[3] & 7 {
                0 => 0,
                n => 1 << n,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Operator {
    /// 10.9 fixed point.
    phase: u32,
    attenuation: u8,
    stage: Stage,
    /// The rates of `Tick::moves` that move the envelope. Bit 0 has it looked
    /// at in every sample, and others only in the last of a step.
    wake: u64,
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            phase: 0,
            attenuation: SILENT,
            stage: Stage::Release,
            wake: 1,
        }
    }
}

impl Operator {
    /// Silent until the key changes: only the phase still moves.
    #[inline(always)]
    fn idle(&self, key: bool) -> bool {
        self.attenuation == SILENT
            && self.stage != Stage::Attack
            && (self.stage == Stage::Release) != key
    }

    /// The operator's 12-bit output at `phase`, of which the low ten bits
    /// count. A negative half is the complement of a positive one, so it
    /// starts from -1, and stays there if `half` cuts it.
    #[inline(always)]
    fn output(&self, table: &Tables, set: &Settings, phase: i32, tremolo: u8, half: bool) -> i32 {
        if self.attenuation == SILENT {
            return 0;
        }
        let tremolo = if set.tremolo { tremolo } else { 0 };
        let level = u32::from(self.attenuation) + u32::from(set.level) + u32::from(tremolo);
        // OPLL attenuation steps are four times the size of the OPN steps,
        // and its samples two bits shorter.
        let out = Ym2612::op_out_with(table, phase as u32 & 511, level.min(127) * 4) >> 2;
        let sign = phase << 22 >> 31;
        (if half { out & !sign } else { out }) ^ sign
    }

    /// Moves the envelope by a sample. True when a note starts.
    #[inline(always)]
    fn envelope(&mut self, set: &Settings, tick: &Tick, count: u8) -> bool {
        let due = if count == 3 { tick.moves } else { 1 };
        self.wake & due != 0 && self.move_envelope(set, tick, count)
    }

    #[inline(never)]
    fn move_envelope(&mut self, set: &Settings, tick: &Tick, count: u8) -> bool {
        use Stage::*;
        let (stage, level) = (self.stage, self.attenuation);
        if stage == Release && set.key && level >= OFF {
            self.stage = Attack;
            if set.rates[1][Attack as usize] >= 60 {
                self.attenuation = 0;
            }
            return true;
        }
        let rate = set.rates[usize::from(set.key)][stage as usize];
        let ended = level >> 3 == set.sustain;
        if stage == Attack {
            if level == 0 {
                self.stage = Decay;
            } else if set.key {
                self.attenuation = tick.rise(rate, level);
            }
        } else if level >= OFF {
            self.attenuation = SILENT;
        } else if stage != Decay || !ended {
            self.attenuation = level + tick.fall(rate, count);
        }
        if stage == Decay && ended {
            self.stage = Sustain;
        }
        if !set.key {
            self.stage = Release;
        }
        // A slow rate has nothing to do until it moves again, once the
        // stage is settled.
        let level = self.attenuation;
        let settled = stage == self.stage
            && stage != Attack
            && (stage == Release) != set.key
            && (stage != Decay || level >> 3 != set.sustain);
        self.wake = match rate {
            _ if level == SILENT => u64::from(!self.idle(set.key)),
            1..48 if settled && level < OFF => 1 << rate,
            0 if settled && level < OFF => 0,
            _ => 1,
        };
        false
    }

    #[inline(always)]
    fn advance(&mut self, set: &Settings, vibrato: usize, restart: bool) {
        let phase = if restart { 0 } else { self.phase };
        self.phase = (phase + set.step[vibrato]) & 0x7_ffff;
    }
}

/// A channel: its two operators, and what the registers make of them.
#[derive(Clone, Copy, Default)]
struct Channel {
    voice: Voice,
    ops: [Operator; 2],
    /// The last two outputs of the modulator, newest first.
    feedback: [i32; 2],
    /// The carrier has started a note: the modulator starts its phase over in
    /// its next turn.
    restart: bool,
}

impl Channel {
    /// Silent until the registers change.
    fn idle(&self) -> bool {
        let [a, b] = &self.voice.ops;
        self.ops[0].idle(a.key) && self.ops[1].idle(b.key)
    }

    /// Has the envelopes look at the registers again.
    fn wake(&mut self) {
        for op in &mut self.ops {
            op.wake = 1;
        }
    }

    /// Moves the phases of an idle channel by a sample.
    #[inline(always)]
    fn advance_idle(&mut self, modulator: &Tick, carrier: &Tick) {
        let [a, b] = &self.voice.ops;
        self.ops[0].advance(a, modulator.vibrato, false);
        self.ops[1].advance(b, carrier.vibrato, false);
    }

    /// Runs the modulator, or a drum in its place.
    #[inline(always)]
    fn modulator(&mut self, table: &Tables, tick: &Tick, drum: Drum) -> i32 {
        // Once a drum goes to the DAC, the carrier's waveform bit counts.
        let half = self.voice.ops[usize::from(drum.dac)].half;
        let (op, set) = (&mut self.ops[0], &self.voice.ops[0]);
        let [new, old] = self.feedback;
        let bend = if drum.alone {
            0
        } else {
            ((new + old) * self.voice.feedback) >> 8
        };
        let phase = drum.phase.unwrap_or(op.phase >> 9) as i32 + bend;
        let out = op.output(table, set, phase, tick.tremolo, half);
        if !drum.dac {
            self.feedback = [out, new];
        }
        let starts = op.envelope(set, tick, tick.count);
        // A note starts with its carrier, and a drum by itself.
        op.advance(
            set,
            tick.vibrato,
            if drum.alone { starts } else { self.restart },
        );
        out
    }

    /// Runs the carrier, or a drum in its place. `count` is the sample of the
    /// envelope's step.
    #[inline(always)]
    fn carrier(&mut self, table: &Tables, tick: &Tick, count: u8, drum: Drum) -> i32 {
        let (op, set) = (&mut self.ops[1], &self.voice.ops[1]);
        let bend = if drum.alone { 0 } else { 2 * self.feedback[0] };
        let phase = drum.phase.unwrap_or(op.phase >> 9) as i32 + bend;
        let out = op.output(table, set, phase, tick.tremolo, set.half);
        self.restart = op.envelope(set, tick, count);
        op.advance(set, tick.vibrato, self.restart);
        out
    }
}

/// How far an operator of channel 7 or 8 acts as a drum in its turn.
#[derive(Clone, Copy, Default)]
struct Drum {
    /// It takes no modulation, and starts its phase over by itself.
    alone: bool,
    /// It leaves the feedback history alone and goes to the DAC.
    dac: bool,
    /// It sounds at this phase, not at its own.
    phase: Option<u32>,
}

/// What the 9-bit DAC adds to the mix for an operator's output. Zero and up
/// sit two steps above the middle and negative values one below it, so the
/// wave jumps as it crosses zero. Idle time slots stand at zero.
#[inline(always)]
fn dac(out: i32) -> i32 {
    let level = out >> 3;
    if level < 0 { level - 3 } else { level }
}

/// The tone shared by the hi-hat and the cymbal, from bits of their phases.
fn metal(hat: u32, cymbal: u32) -> u32 {
    ((hat >> 2 ^ hat >> 7) | (hat >> 3 ^ cymbal >> 5) | (cymbal >> 3 ^ cymbal >> 5)) & 1
}

/// The noise register shifts once per operator, and its bits 0 and 14 feed
/// the top. Nine shifts at a time do not reach their own feedback.
fn advance_noise(mut noise: u32) -> u32 {
    for _ in 0..2 {
        noise = noise >> 9 | ((noise ^ noise >> 14) & 511) << 14;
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
    channels: [Channel; 9],
    regs: [u8; 64],
    address: u8,
    /// Whether the address has been written since the last value.
    selected: bool,
    /// The last write, while some operator has yet to see it: the register,
    /// the value, and the first turn of the next `clock` that does.
    pending: Option<(u8, u8, i8)>,
    /// `gpgx-parity`: the channel register last written, the value it had, and
    /// the turn of the next `clock` in which the channel takes up the new one.
    #[cfg(feature = "gpgx-parity")]
    undo: Option<(u8, u8, i8)>,
    /// The rhythm mode at the start of the next sample, and the turn in it
    /// from which the mode is the other one.
    rhythm: bool,
    switch: i8,
    /// The cymbal's last phase, which the next hi-hat sample reads.
    cymbal: u16,
    /// What channels 6-8 put into the next sample's mix, as their turn at the
    /// DAC comes after it closes.
    held: i32,
    /// What the hi-hat, tom, bass drum, snare and cymbal put into it a second
    /// time, if the chip is in rhythm mode by then.
    again: [i32; 5],
    /// The number of the next sample, and the counters it gives.
    time: u32,
    tick: Tick,
    noise: u32,
    voice_state: VoiceState,
    /// The channels with both operators idle, as last looked at.
    quiet: u16,
}

impl Default for Ym2413 {
    fn default() -> Self {
        Self {
            channels: [Channel::default(); 9],
            regs: [0; 64],
            address: 0xff, // none, so that a value goes nowhere
            selected: true,
            pending: None,
            #[cfg(feature = "gpgx-parity")]
            undo: None,
            rhythm: false,
            switch: NEVER,
            cymbal: 0,
            held: 0,
            again: [0; 5],
            time: 0,
            tick: Tick::at(0),
            noise: 1,
            voice_state: VoiceState::Reset,
            quiet: 0,
        }
    }
}

impl Ym2413 {
    /// Addresses a register, `cycle` operator turns (0-18) into the sample
    /// that the next `clock` completes.
    pub fn select(&mut self, address: u8, _cycle: u8) {
        // On the chip this cancels the last value if the channel has yet to
        // take it up. Sega's driver leaves 72 of the 84 clocks to wait, so a
        // key-off can miss by a clock or two and its note hangs for a second.
        // GPGX's Nuked OPLL loses it; we keep it (docs/DIAGNOSTICS.md).
        #[cfg(feature = "gpgx-parity")]
        if let Some((reg, old, turn)) = self.undo.take()
            && turn > _cycle as i8
        {
            self.pending = None;
            self.take_up(reg, old, 0);
        }
        self.address = address;
        self.selected = true;
    }

    /// Writes the addressed register, `cycle` operator turns into the sample.
    pub fn write(&mut self, value: u8, cycle: u8) {
        if self.address >= 64 {
            return;
        }
        let selected = std::mem::replace(&mut self.selected, false);
        // An operator sees a value two turns later at the soonest. A channel's
        // registers take that long twice: the channel takes up the value in
        // the next turn of its number, and then its operators see it. The
        // first value after an address opens the way to the channel, and any
        // more for the same register find it open and get there a turn sooner.
        let mut first = cycle as i8 + 2;
        let channel = self.address >= 16;
        if channel {
            let turn = (self.address & 15) as i8;
            let soonest = first - i8::from(!selected);
            first = turn + (soonest - turn + 17) / 18 * 18 + 2;
        }
        match self.pending {
            // Some drivers write each value three times in a row, to be sure.
            Some((reg, last, _)) if (reg, last) == (self.address, value) => return,
            None if self.regs[Self::register(self.address)] == value => return,
            Some((reg, last, _)) => {
                self.pending = None;
                self.take_up(reg, last, 0);
            }
            None => {}
        }
        #[cfg(feature = "gpgx-parity")]
        if channel {
            let old = self.regs[Self::register(self.address)];
            self.undo = Some((self.address, old, first - 2));
        }
        self.take_up(self.address, value, first);
    }

    /// The register at an address: channels 0-6 have two each.
    fn register(address: u8) -> usize {
        match usize::from(address) {
            a if a >= 16 && a & 15 >= 9 => a - 9,
            a => a,
        }
    }

    /// Passes a write on to the operators that run from turn `first` of the
    /// next `clock`, and keeps it for the others.
    fn take_up(&mut self, reg: u8, value: u8, first: i8) {
        let addr = Self::register(reg);
        let channels = match addr {
            // A user instrument can be shared by any number of voices.
            0..=7 => 0..9,
            14 => 6..9,
            16.. => addr & 15..(addr & 15) + 1,
            _ => 0..0,
        };
        let sees = |ch, slot| turn(ch, slot) >= first;
        let mut regs = self.regs;
        regs[addr] = value;
        // The rhythm mode counts from turn 3 on, where the DAC repeats the
        // drums of the last sample.
        let all = match addr {
            14 => first <= 3,
            _ => channels.clone().all(|ch| sees(ch, 0) && sees(ch, 1)),
        };
        if all {
            self.regs = regs;
            self.rhythm = regs[14] & 32 != 0;
            self.switch = NEVER;
            for ch in channels {
                self.channels[ch].voice = Voice::decode(&regs, ch);
                self.channels[ch].wake();
            }
        } else {
            let mode = self.regs[14] & 32;
            if regs[14] & 32 != mode {
                self.switch = first;
                // The six drums get their instruments as a set, and only the
                // keys one by one.
                if !sees(6, 0) {
                    regs[14] = value & !32 | mode;
                }
            }
            for ch in channels {
                let new = Voice::decode(&regs, ch);
                let voice = &mut self.channels[ch].voice;
                if sees(ch, 0) {
                    voice.ops[0] = new.ops[0];
                    voice.feedback = new.feedback;
                }
                if sees(ch, 1) {
                    voice.ops[1] = new.ops[1];
                }
                self.channels[ch].wake();
            }
            self.pending = Some((reg, value, first));
        }
        self.refresh_silence();
    }

    /// Looks for silent channels, and for a silent chip.
    fn refresh_silence(&mut self) {
        self.quiet = 0;
        for (ch, channel) in self.channels.iter().enumerate() {
            self.quiet |= u16::from(channel.idle()) << ch;
        }
        let drained =
            (0..9).all(|ch| self.channels[ch].feedback == [0; 2] || self.keeps_feedback(ch));
        let mixed = self.held == 0 && self.again == [0; 5];
        self.voice_state = if self.quiet != 0x1ff || !drained || !mixed {
            VoiceState::Active
        } else if self.regs == [0; 64] {
            VoiceState::Reset
        } else {
            VoiceState::PhaseOnly
        };
    }

    /// Whether the chip is in rhythm mode in the given turn.
    #[inline(always)]
    fn rhythm_in(&self, turn: i8) -> bool {
        self.rhythm != (turn >= self.switch)
    }

    /// The hi-hat and tom go to the DAC, and leave the feedback history of
    /// the modulators they replace alone.
    #[inline(always)]
    fn keeps_feedback(&self, ch: usize) -> bool {
        ch >= 7 && self.rhythm_in(turn(ch, 1))
    }

    pub fn clock(&mut self) -> i32 {
        // A full-scale channel comes to about 7,960.
        self.step() * 156 / 5
    }

    fn step(&mut self) -> i32 {
        let next = self.tick.after(self.time.wrapping_add(1));
        let mix = if self.voice_state == VoiceState::Active {
            self.sample(&next)
        } else {
            // Noise, LFO and any programmed phase increments determine
            // the next audible sample even with every envelope off.
            if self.voice_state == VoiceState::PhaseOnly {
                self.keep_cymbal();
                for (ch, channel) in self.channels.iter_mut().enumerate() {
                    let ahead = if ch < 3 { &next } else { &self.tick };
                    channel.advance_idle(ahead, &self.tick);
                }
            }
            0
        };
        self.time = self.time.wrapping_add(1);
        self.tick = next;
        self.noise = advance_noise(self.noise);
        if let Some((reg, value, first)) = self.pending.take() {
            self.take_up(reg, value, first - 18);
        }
        #[cfg(feature = "gpgx-parity")]
        if let Some((_, _, turn)) = &mut self.undo {
            *turn = turn.saturating_sub(18);
        }
        mix
    }

    fn sample(&mut self, next: &Tick) -> i32 {
        // Take one shared reference for all 18 operator outputs.
        let table = tables();
        let now = &self.tick.clone();
        if now.count == 0 {
            self.refresh_silence();
        }
        // Both operators of channel 7 use the hi-hat's phase as the sample
        // starts, and the hi-hat the cymbal's of the sample before.
        let hat = self.channels[7].ops[0].phase >> 9;
        let last_cymbal = u32::from(self.cymbal);
        self.keep_cymbal();
        let (rhythm, switch, noise) = (self.rhythm, self.switch, self.noise);
        let rhythm_in = |turn: i8| rhythm != (turn >= switch);
        let melody = !rhythm && switch == NEVER;
        let mut mix = self.held;
        if !melody {
            for (out, turn) in self.again.into_iter().zip([3, 4, 5, 9, 10]) {
                if rhythm_in(turn) {
                    mix += out;
                }
            }
        }
        let (mut held, mut again) = (0, [0; 5]);
        const TUNE: Drum = Drum {
            alone: false,
            dac: false,
            phase: None,
        };
        for (ch, channel) in self.channels.iter_mut().enumerate() {
            if self.quiet >> ch & 1 != 0 {
                channel.advance_idle(if ch < 3 { next } else { now }, now);
                if ch < 7 || !rhythm_in(turn(ch, 1)) {
                    channel.feedback = [0, channel.feedback[0]];
                }
                continue;
            }
            // The last operator's envelope already falls in the next sample.
            let count = if ch == 8 { next.count } else { now.count };
            match ch {
                0..=2 => {
                    mix += dac(channel.carrier(table, now, count, TUNE));
                    channel.modulator(table, next, TUNE);
                }
                3..=5 => {
                    channel.modulator(table, now, TUNE);
                    mix += dac(channel.carrier(table, now, count, TUNE));
                }
                6 => {
                    channel.modulator(table, now, TUNE);
                    let out = dac(channel.carrier(table, now, count, TUNE));
                    held += out;
                    again[2] = out;
                }
                _ if melody => {
                    again[ch - 7] = dac(channel.modulator(table, now, TUNE));
                    let out = dac(channel.carrier(table, now, count, TUNE));
                    held += out;
                    again[ch - 4] = out;
                }
                _ => {
                    // Two drums replace the voice. Each reads the noise in its
                    // own turn, and takes its phase a turn after it cuts the
                    // modulation.
                    let [first, second] = [turn(ch, 0), turn(ch, 1)];
                    let tone = metal(hat, last_cymbal);
                    let low = if tone ^ (noise >> 13 & 1) != 0 {
                        0xd0
                    } else {
                        0x34
                    };
                    let hit = ch == 7 && rhythm_in(first + 1);
                    let drum = Drum {
                        alone: rhythm_in(first),
                        dac: rhythm_in(second),
                        phase: hit.then_some(tone << 9 | low),
                    };
                    let out = dac(channel.modulator(table, now, drum));
                    // A drum sounds in two turns of the DAC. Only the hi-hat's
                    // first one still falls in this sample.
                    if drum.dac {
                        *if ch == 7 { &mut mix } else { &mut held } += out;
                    }
                    again[ch - 7] = out;

                    let phase = if ch == 7 {
                        let top = hat >> 8 & 1;
                        top << 9 | (top ^ (noise >> 16 & 1)) << 8
                    } else {
                        metal(hat, channel.ops[1].phase >> 9) << 9 | 0x100
                    };
                    let drum = Drum {
                        alone: drum.dac,
                        dac: true,
                        phase: rhythm_in(second + 1).then_some(phase),
                    };
                    let out = dac(channel.carrier(table, now, count, drum));
                    held += out;
                    again[ch - 4] = out;
                }
            }
        }
        (self.held, self.again) = (held, again);
        mix
    }

    /// The cymbal leaves its phase to the hi-hat in rhythm mode only.
    fn keep_cymbal(&mut self) {
        if self.rhythm_in(turn(8, 1) + 1) {
            self.cymbal = (self.channels[8].ops[1].phase >> 9) as u16;
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.u8(self.address);
        w.u32(self.time);
        w.u32(self.noise);
        for channel in &self.channels {
            for op in &channel.ops {
                w.u32(op.phase);
                w.u8(op.attenuation);
                w.u8(op.stage as u8);
            }
            for sample in channel.feedback {
                w.i32(sample);
            }
            w.bool(channel.restart);
        }
        w.u16(self.cymbal);
        w.i32(self.held);
        for out in self.again {
            w.i32(out);
        }
        w.bool(self.pending.is_some());
        let (reg, value, first) = self.pending.unwrap_or_default();
        w.bytes(&[reg, value, first as u8]);
        w.bool(self.selected);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_registers(r);
        for channel in &mut self.channels {
            for op in &mut channel.ops {
                op.phase = r.u32();
                op.attenuation = r.u8();
                op.stage = match r.u8() {
                    0 => Stage::Attack,
                    1 => Stage::Decay,
                    2 => Stage::Sustain,
                    3 => Stage::Release,
                    _ => {
                        r.bad = true;
                        Stage::Release
                    }
                };
                r.bad |= op.phase > 0x7_ffff || op.attenuation > SILENT;
            }
            for sample in &mut channel.feedback {
                *sample = r.i32();
                r.bad |= !(-2048..2048).contains(sample);
            }
            channel.restart = r.bool();
        }
        self.cymbal = r.u16();
        self.held = r.i32();
        for out in &mut self.again {
            *out = r.i32();
            r.bad |= out.unsigned_abs() > 260;
        }
        let pending = r.bool();
        let mut write = [0; 3];
        r.bytes_into(&mut write);
        let [reg, value, first] = write;
        self.selected = r.bool();
        r.bad |=
            self.cymbal >= 1 << 10 || self.held.unsigned_abs() > 4 * 260 || reg >= 64 || first > 40;
        self.pending = None;
        self.refresh_silence();
        if pending && !r.bad {
            self.take_up(reg, value, first as i8);
        }
    }

    fn load_registers(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.regs);
        for (ch, channel) in self.channels.iter_mut().enumerate() {
            channel.voice = Voice::decode(&self.regs, ch);
            channel.wake();
        }
        self.rhythm = self.regs[14] & 32 != 0;
        self.switch = NEVER;
        self.address = r.u8();
        self.time = r.u32();
        self.tick = Tick::at(self.time);
        self.noise = r.u32();
        r.bad |= !(1..=0x7fffff).contains(&self.noise);
    }

    /// The chip as Master System states before version 14 stored it: 10.16
    /// phases, 13-bit outputs, and stages for an operator that is off or
    /// being damped.
    pub fn load_v13(&mut self, r: &mut StateReader) {
        self.load_registers(r);
        for channel in &mut self.channels {
            for op in &mut channel.ops {
                let phase = r.u32();
                op.phase = phase >> 7 & 0x7_ffff;
                op.attenuation = r.u8();
                let stage = r.u8();
                let keyed = r.bool();
                op.stage = match stage {
                    // A note that died away while its key was held.
                    0 if keyed => Stage::Sustain,
                    0 | 1 | 5 => Stage::Release,
                    2 => Stage::Attack,
                    3 => Stage::Decay,
                    _ => Stage::Sustain,
                };
                r.bad |= phase > 0x03ff_ffff || op.attenuation > SILENT || stage > 5;
                if stage == 0 {
                    op.attenuation = SILENT;
                }
            }
            for sample in &mut channel.feedback {
                let old = r.i32();
                *sample = old >> 1;
                r.bad |= old.unsigned_abs() > 4096;
            }
            channel.restart = false;
        }
        (self.cymbal, self.pending, self.selected) = (0, None, true);
        (self.held, self.again) = (0, [0; 5]);
        self.refresh_silence();
    }

    /// Writes a register straight away, whatever came before.
    #[cfg(test)]
    pub(crate) fn set(&mut self, reg: u8, value: u8) {
        (self.address, self.selected) = (reg, true);
        self.write(value, 0);
    }

    #[cfg(test)]
    pub(crate) fn save_v13(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.u8(self.address);
        w.u32(self.time);
        w.u32(self.noise);
        for channel in &self.channels {
            for (op, set) in channel.ops.iter().zip(&channel.voice.ops) {
                w.u32(op.phase << 7);
                w.u8(op.attenuation);
                w.u8(match op.stage {
                    _ if op.attenuation == SILENT => 0,
                    Stage::Attack => 2,
                    Stage::Decay => 3,
                    Stage::Sustain => 4,
                    Stage::Release => 5,
                });
                w.bool(set.key);
            }
            for sample in channel.feedback {
                w.i32(sample * 2);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(chip: &mut Ym2413, reg: u8, value: u8) {
        chip.set(reg, value);
    }

    fn state(chip: &Ym2413) -> Vec<u8> {
        let mut w = StateWriter::new();
        chip.save(&mut w);
        w.buf
    }

    fn reload(chip: &mut Ym2413) {
        let bytes = state(chip);
        *chip = Ym2413::default();
        let mut r = StateReader::new(&bytes);
        chip.load(&mut r);
        assert!(!r.bad);
        assert_eq!(state(chip), bytes);
    }

    #[test]
    fn random_writes_sound_like_the_die_read_chip() {
        let mut chip = Ym2413::default();
        let mut seed = 0x7e23_5e3fu32;
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for sample in 0..131_072 {
            if sample % 61 == 0 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let [reg, value, cycle, again] = seed.to_le_bytes();
                // One value in four goes to the same register as the last.
                if again % 4 != 0 {
                    let reg = match reg % 57 {
                        8..=13 | 15 => 14, // the rhythm register, not the test one
                        reg => reg,
                    };
                    chip.select(reg, 0);
                }
                chip.write(value, 1 + cycle % 17);
                // A state keeps a write that some operators have yet to see.
                if sample % 5 == 0 {
                    reload(&mut chip);
                }
            }
            for byte in chip.step().to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
            }
        }
        // What Nuked OPLL puts out for the same writes, less its idle level
        // (which its first sample falls short of).
        assert_eq!(hash, 0x8549_4b8e_58f6_b73a);
    }

    #[test]
    fn a_write_reaches_each_operator_in_its_turn() {
        // Channel 4 plays the user instrument. Its carrier runs in turn 10,
        // and sees what was written up to two turns earlier.
        for (cycle, seen) in [(7, true), (8, true), (9, false), (17, false)] {
            let mut chip = Ym2413::default();
            write(&mut chip, 0x14, 0xa4);
            let step = chip.channels[4].voice.ops[1].step[0];
            chip.address = 1;
            chip.write(1, cycle); // from half the frequency to all of it
            chip.step();
            let first = if seen { 2 * step } else { step };
            assert_eq!(chip.channels[4].ops[1].phase, first, "cycle {cycle}");
            chip.step();
            assert_eq!(
                chip.channels[4].ops[1].phase,
                first + 2 * step,
                "cycle {cycle}"
            );
        }
        // A channel takes up its registers in the turn of its number. Channel
        // 0 even misses that of the next sample after a write in the last one.
        for (reg, cycle, wait) in [
            (0x12, 0, 0),
            (0x12, 1, 1),
            (0x18, 6, 0),
            (0x18, 7, 1),
            (0x10, 0, 1),
            (0x10, 16, 1),
            (0x10, 17, 2),
            (0x1c, 0, 1), // a mirror of channel 3, nine turns later
        ] {
            let mut chip = Ym2413::default();
            chip.select(reg, 0);
            chip.write(0xff, cycle);
            for _ in 0..wait {
                assert!(chip.pending.is_some(), "register {reg:#x}, cycle {cycle}");
                chip.step();
            }
            assert!(chip.pending.is_none(), "register {reg:#x}, cycle {cycle}");
            assert_eq!(chip.regs[0x10 + usize::from(reg & 15) % 9], 0xff);
        }
    }

    #[test]
    fn a_second_value_for_a_register_gets_there_a_turn_sooner() {
        // R-Type keys a note off and on without selecting the register again.
        // Channel 2 takes up a value in turn 2.
        let keyed_in_this_sample = |again: bool, cycle| {
            let mut chip = Ym2413::default();
            write(&mut chip, 0x22, 0x03);
            chip.step();
            chip.step();
            if !again {
                chip.select(0x22, 0);
            }
            reload(&mut chip);
            chip.write(0x13, cycle);
            chip.pending.is_none()
        };
        for (again, cycle, now) in [
            (false, 0, true),
            (false, 1, false),
            (true, 1, true),
            (true, 2, false),
        ] {
            assert_eq!(keyed_in_this_sample(again, cycle), now, "{again} {cycle}");
        }
        // Selecting another register between them closes the way again, and
        // before the first address there is none.
        let mut chip = Ym2413::default();
        chip.write(0xff, 1);
        assert_eq!(chip.regs, [0; 64]);
        write(&mut chip, 0x22, 0x03);
        chip.step();
        chip.step();
        chip.select(0x40, 0);
        chip.write(0x13, 1);
        chip.select(0x22, 2);
        chip.write(0x13, 1);
        assert!(chip.pending.is_some());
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
        let pcm: Vec<_> = (0..49716).map(|_| chip.step()).collect();
        let hz = pcm.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
        assert!((437..=443).contains(&hz), "{hz}");
        write(&mut chip, 0x20, 9);
        assert!((0..4096).map(|_| chip.step()).skip(2048).all(|s| s == 0));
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
            assert!((0..2048).any(|_| chip.step() != 0), "rhythm {key}");
        }
    }

    #[test]
    fn out_of_range_addresses_are_ignored_and_a_modulator_holds_its_level_on_release() {
        let mut chip = Ym2413::default();
        write(&mut chip, 0x12, 0x55);
        write(&mut chip, 0x52, 0xaa); // from 0x40 on, not a mirror of 0x12
        assert_eq!(chip.regs[0x12], 0x55);

        write(&mut chip, 0x32, 0x10); // violin
        write(&mut chip, 0x12, 0xa3);
        write(&mut chip, 0x22, 0x19);
        for _ in 0..200 {
            chip.step();
        }
        write(&mut chip, 0x22, 0x09);
        // The modulators of the first three channels run a sample ahead.
        chip.step();
        let level = chip.channels[2].ops[0].attenuation;
        assert_eq!(chip.channels[2].ops[0].stage, Stage::Release);
        assert!(level < SILENT);
        for _ in 0..500 {
            chip.step();
        }
        assert_eq!(chip.channels[2].ops[0].attenuation, level);
        assert!(
            chip.channels[2].ops[1].attenuation > level,
            "the carrier fades"
        );
    }

    #[test]
    fn phase_steps_drop_the_bits_below_the_accumulator() {
        let step = |fnum: u8, block: u8, flags: u8| {
            let mut regs = [0; 64];
            (regs[1], regs[0x10], regs[0x20]) = (flags, fnum, block << 1);
            Voice::decode(&regs, 0).ops[1].step
        };
        assert_eq!(step(1, 0, 0), [0; 8], "half of 1, which never advances");
        assert_eq!(step(3, 0, 0), [1; 8]);
        assert_eq!(step(1, 0, 1), [1; 8]);
        assert_eq!(step(1, 1, 0), [1; 8]);
        // Vibrato bends by 1/256 and 1/128 of the F-number, before the block.
        assert_eq!(
            step(0xc0, 4, 0x41),
            [3072, 3080, 3096, 3080, 3072, 3064, 3048, 3064]
        );
    }

    #[test]
    fn reset_voices_keep_noise_time_and_wake_up_for_rhythm() {
        let mut fast = Ym2413 {
            time: u32::MAX - 15,
            tick: Tick::at(u32::MAX - 15),
            ..Ym2413::default()
        };
        let mut slow = fast.clone();
        slow.voice_state = VoiceState::Active;
        for _ in 0..8193 {
            assert_eq!(fast.step(), slow.step());
            slow.voice_state = VoiceState::Active;
        }
        assert_eq!(state(&fast), state(&slow));
        reload(&mut fast);
        assert!(fast.voice_state == VoiceState::Reset);
        for chip in [&mut fast, &mut slow] {
            write(chip, 0x17, 0xc0);
            write(chip, 0x27, 0x0b);
            write(chip, 0x18, 0x40);
            write(chip, 0x28, 0x07);
            write(chip, 0x0e, 0x20);
            assert!(chip.voice_state == VoiceState::PhaseOnly);
        }
        for _ in 0..8193 {
            slow.voice_state = VoiceState::Active;
            assert_eq!(fast.step(), slow.step());
        }
        assert_eq!(state(&fast), state(&slow));
        reload(&mut fast);
        assert!(fast.voice_state == VoiceState::PhaseOnly);
        for chip in [&mut fast, &mut slow] {
            write(chip, 0x0e, 0x3f);
            assert!(chip.voice_state == VoiceState::Active);
        }
        let mut heard = false;
        for _ in 0..4096 {
            let sample = fast.step();
            heard |= sample != 0;
            assert_eq!(sample, slow.step());
        }
        assert!(heard);
        assert_eq!(state(&fast), state(&slow));

        // A state with clear registers can still have feedback to drain.
        let mut chip = Ym2413::default();
        chip.channels[1].feedback = [7, 9];
        reload(&mut chip);
        assert!(chip.voice_state == VoiceState::Active);
        chip.step();
        assert_eq!(chip.channels[1].feedback, [0, 7]);
    }

    #[test]
    fn a_version_13_state_plays_on() {
        let mut chip = Ym2413::default();
        for (reg, value) in [
            (0x33, 0x10), // a violin
            (0x13, 0xa3),
            (0x23, 0x19),
            (0x16, 0x20), // and a snare
            (0x26, 0x05),
            (0x17, 0x50),
            (0x27, 0x05),
            (0x0e, 0x28),
        ] {
            write(&mut chip, reg, value);
        }
        for _ in 0..700 {
            chip.step();
        }
        let mut w = StateWriter::new();
        chip.save_v13(&mut w);
        let mut old = Ym2413::default();
        let mut r = StateReader::new(&w.buf);
        old.load_v13(&mut r);
        assert!(!r.bad);
        // The old layout has no outputs under way: the next sample lacks them.
        assert_ne!(old.step(), chip.step());
        let mut heard = false;
        for _ in 0..2000 {
            let sample = chip.step();
            heard |= sample != 0;
            assert_eq!(old.step(), sample);
        }
        assert!(heard);

        // Damaged fields are refused.
        let phase = 4 + 64 + 1 + 4 + 4;
        for (at, value) in [(phase + 3, 0xff), (phase + 4, 0x80), (phase + 5, 6)] {
            let mut bad = w.buf.clone();
            bad[at] = value;
            let mut r = StateReader::new(&bad);
            Ym2413::default().load_v13(&mut r);
            assert!(r.bad, "byte {at}");
        }
    }
}
