//! Yamaha YM2612 (OPN2) FM synthesizer: 6 channels x 4 operators, envelope
//! generator, SSG-EG, LFO (AM/PM), timers A/B, channel 3 special and CSM
//! modes, and DAC, with the timing of the chip's own pipeline.
//!
//! The chip works in cycles of six clocks, 24 to a sample. One operator has
//! its turn in each: OP1 of channels 1 to 6, then their OP3s, OP2s and OP4s.
//! A register write waits for the turn of its channel or operator, so its
//! cycle decides which operators of the sample still see the old value.
//!
//! The timers, the flags and the writes on their way are kept up to date with
//! every access (`run`). The sound follows later, for as many samples as
//! nothing changes from outside (`play`): channel by channel, each turn by
//! turn (`round`) only in the samples in which something happens in it.
#![allow(clippy::needless_range_loop)]

use crate::state::{StateReader, StateWriter};
use std::sync::OnceLock;

/// Cycles of the chip in a sample.
pub const CYCLES: u32 = 24;
const LAST: u8 = CYCLES as u8 - 1;
/// No cycle: nothing is on its way.
const NONE: u8 = 0xff;
/// FM register writes one sample can take up: a data write takes two cycles
/// at least, and one may be left from the sample before.
const WRITES: usize = CYCLES as usize / 2 + 1;
/// Cycles for which the ports without a status still give the last one read.
const STATUS_FADE: u32 = 300_000;
/// Samples that are played in one go at most.
const LINE: usize = 256;
/// `Ch::eg_mask` where no tick of the envelope clock moves anything.
const STILL: u32 = u32::MAX;
/// The attenuation from which on an operator cannot be heard.
const SILENT: u16 = 0x340;

/// The operator output tables: the chip's log-sine and exponential ROMs,
/// folded into one lookup each.
pub(super) struct Tables {
    /// The log-sine attenuation (4.8 fixed point) of each of the wave's
    /// 1,024 phases, shifted left one, with the sine's sign in bit 0.
    sin: [u16; 1024],
    /// The output level of each total attenuation (4.8 fixed point), shifted
    /// left one with a sign in bit 0 as `sin` has it: the exponential ROM's
    /// value shifted right by the whole part, and negated for odd entries.
    /// Silent from 0xd00, or `SILENT` in the envelope's steps. The 64 Ki
    /// entries from there on let a lookup do without a check (`Level`).
    pow: Box<[i16; POWERS]>,
}

const POWERS: usize = ((SILENT as usize) << 3) + 0x1_0000;

/// The output for each entry of `Tables::sin` at one attenuation.
type Level = [i16; 0x1_0000];

impl Tables {
    fn level(&self, attenuation: u16) -> &Level {
        let from = usize::from(attenuation.min(SILENT)) << 3;
        self.pow[from..from + 0x1_0000].try_into().unwrap()
    }
}

/// The vibrato of each depth over the first eight steps of the LFO's wave,
/// in quarters of the F-number's seven upper bits. The two deepest settings
/// double and quadruple the row before them.
const VIBRATO: [[u8; 8]; 6] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2, 3, 3],
    [0, 0, 1, 2, 2, 2, 3, 4],
    [0, 0, 2, 3, 4, 4, 5, 6],
];

/// What vibrato adds to twice the F-number, for its seven upper bits, eight
/// depths and 32 steps. The chip adds up the whole, half and quarter that a
/// depth is made of, each without its fraction.
static LFO_PM: [i16; 128 * 8 * 32] = {
    let mut pm = [0; 128 * 8 * 32];
    let mut i = 0;
    while i < pm.len() {
        let (fnum, depth, step) = (i >> 8, i >> 5 & 7, i & 31);
        // The wave rises for eight steps, falls for eight, then is negated.
        let quarter = if step & 8 == 0 {
            step & 7
        } else {
            7 - (step & 7)
        };
        let (row, scale) = if depth > 5 {
            (5, depth - 5)
        } else {
            (depth, 0)
        };
        let parts = VIBRATO[row][quarter] as usize;
        let mut sum = 0;
        let mut bit = 0;
        while bit < 3 {
            if parts & 1 << bit != 0 {
                sum += fnum >> (2 - bit);
            }
            bit += 1;
        }
        let v = ((sum << scale) >> 2) as i16;
        pm[i] = if step & 16 == 0 { v } else { -v };
        i += 1;
    }
    pm
};

pub(super) fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut logsin = [0; 256];
        let mut exp = [0; 256];
        for i in 0..256 {
            let s = (((i as f64) + 0.5) / 256.0 * std::f64::consts::FRAC_PI_2).sin();
            logsin[i] = (-s.log2() * 256.0).round() as u16;
            // 11-bit rounded exponential table shifted to 13-bit hardware output.
            let m = ((1u32 << 16) as f64 / 2f64.powf((i + 1) as f64 / 256.0)).floor() as u32;
            let n = ((m >> 4) + 1) >> 1;
            exp[i] = (n << 2) as u16;
        }
        // Allocated as zeros, most of which are never touched.
        let pow = vec![0; POWERS].into_boxed_slice();
        let mut t = Tables {
            sin: [0; 1024],
            pow: pow.try_into().unwrap(),
        };
        for (p, sin) in t.sin.iter_mut().enumerate() {
            // The second quarter mirrors the first; the second half is
            // the first negated.
            let q = if p & 0x100 != 0 {
                255 - (p & 0xff)
            } else {
                p & 0xff
            };
            *sin = logsin[q] << 1 | (p >> 9 & 1) as u16;
        }
        for (x, pow) in t.pow[..usize::from(SILENT) << 3].iter_mut().enumerate() {
            let total = x >> 1;
            let level = (exp[total & 0xff] >> (total >> 8)) as i16;
            *pow = if x & 1 != 0 { -level } else { level };
        }
        t
    })
}

const DT: [[u8; 32]; 4] = [
    [0; 32],
    [
        0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8,
        8, 8,
    ],
    [
        1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14,
        16, 16, 16, 16,
    ],
    [
        2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19,
        20, 22, 22, 22, 22,
    ],
];

/// The size of an envelope step at each rate and each eighth of the rate's
/// period (`eg_step`): 0 for none, or one more than its power of two.
static EG_STEPS: [[u8; 8]; 64] = {
    let mut table = [[0; 8]; 64];
    let mut rate = 2;
    while rate < 64 {
        let mut i = 0;
        while i < 8 {
            table[rate][i] = if rate < 48 {
                // Every second eighth; the rate's low bits add others.
                match i {
                    1 | 3 | 5 | 7 => 1,
                    2 | 6 => (rate >> 1 & 1) as u8,
                    4 => (rate & 1) as u8,
                    _ => 0,
                }
            } else {
                // Every clock, some with twice the size.
                let larger = match rate & 3 {
                    0 => false,
                    1 => i & 3 == 0,
                    2 => i & 1 == 0,
                    _ => i & 3 != 3,
                };
                let size = (rate >> 2) as u8 - 11 + larger as u8;
                if size > 4 { 4 } else { size }
            };
            i += 1;
        }
        rate += 1;
    }
    table
};
const LFO_PERIOD: [u8; 8] = [108, 77, 71, 67, 62, 44, 8, 5];
const AM_SHIFT: [u8; 4] = [8, 3, 1, 0];

/// The envelope's state. An envelope that has ended stays in `Release` at
/// 0x3ff.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Eg {
    Attack = 0,
    Decay = 1,
    Sustain = 2,
    #[default]
    Release = 3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Op {
    dt: u8,
    mul: u8,
    tl: u8,
    ks: u8,
    ar: u8,
    am: bool,
    dr: u8,
    sr: u8,
    /// The sustain level, with 15 as 31.
    sl: u8,
    rr: u8,
    ssg: u8,
    /// The attenuation, 0 to 0x3ff.
    level: u16,
    eg: Eg,
    /// The key as the last turn saw it.
    key: bool,
    /// Whether SSG-EG has turned the envelope over.
    over: bool,
}

/// What an operator's turn found out about its envelope.
struct Turn {
    /// SSG-EG has the level heard upside down.
    inverted: bool,
    /// The phase starts again from 0.
    restart: bool,
}

impl Op {
    /// Neither sounds nor moves, and only a key-on, which restarts the phase,
    /// ends that.
    fn at_rest(&self) -> bool {
        self.level == 0x3ff && self.eg == Eg::Release && !self.key
    }

    fn inverted(&self) -> bool {
        self.key && self.ssg & 8 != 0 && self.over != (self.ssg & 4 != 0)
    }

    /// The level that the output gets, which SSG-EG can turn over.
    #[inline(always)]
    fn passed(&self) -> u16 {
        if self.inverted() {
            0x200u16.wrapping_sub(self.level) & 0x3ff
        } else {
            self.level
        }
    }

    /// Whether the envelope has reached its end: for SSG-EG half way.
    fn ended(&self, level: u16) -> bool {
        if self.ssg & 8 != 0 {
            level & 0x200 != 0
        } else {
            level & 0x3f0 == 0x3f0
        }
    }

    /// The operator's turn with its key `on`, held by CSM or not: moves its
    /// envelope on. `rates` are its rates in each state; `clock` is the
    /// envelope clock's count in the samples in which it ticks.
    fn turn(&mut self, on: bool, csm: bool, rates: &[u8; 4], clock: Option<u32>) -> Turn {
        // SSG-EG acts on the envelope that has come half way.
        let ssg = self.ssg & 8 != 0;
        let (mut restart, mut again, mut hold) = (false, false, false);
        if ssg {
            if self.level & 0x200 != 0 {
                restart = self.ssg & 3 == 0;
                again = self.ssg & 1 == 0 && self.key;
                match self.ssg & 3 {
                    2 => self.over = !self.over,
                    3 => self.over = true,
                    _ => {}
                }
            }
            hold = on && matches!(self.ssg & 7, 3 | 5);
            self.over &= self.key;
        } else {
            self.over = false;
        }
        let inverted = self.inverted();

        let start = on && !self.key;
        let attack = start || again;
        let was = self.eg;
        let rate = rates[if attack { Eg::Attack } else { was } as usize];
        let size = clock.map_or(0, |count| eg_step(count, rate));
        let mut level = self.level;
        if self.key && !on && inverted {
            // The release starts from the level heard.
            level = 0x200u16.wrapping_sub(level) & 0x3ff;
        }
        let ended = self.ended(level);
        let mut next = level;
        let mut step = 0;
        if attack {
            self.eg = Eg::Attack;
            if rate >= 62 {
                next = 0;
            } else if was == Eg::Attack && level != 0 && on {
                step = attack_step(level, size);
            }
        } else {
            match was {
                Eg::Attack => {
                    if level == 0 {
                        self.eg = Eg::Decay;
                    } else if rate < 62 && on {
                        step = attack_step(level, size);
                    }
                }
                Eg::Decay if level >> 4 == u16::from(self.sl) << 1 => self.eg = Eg::Sustain,
                _ => {
                    if !ended {
                        step = decay_step(size, ssg);
                    }
                }
            }
            if !on {
                self.eg = Eg::Release;
            }
        }
        if csm {
            next |= u16::from(self.tl) << 3;
        }
        if !attack && !hold && was != Eg::Attack && ended {
            self.eg = Eg::Release;
            next = 0x3ff;
        }
        self.level = (i32::from(next) + step) as u16 & 0x3ff;
        self.key = on;
        Turn {
            inverted,
            restart: start || restart,
        }
    }
}

/// The size (0 to 4) of the envelope step at `rate` when the envelope clock
/// stands at `count`. All rates of a group of four step on the same counts.
#[inline(always)]
fn eg_step(count: u32, rate: u8) -> u32 {
    let shift = 11u32.saturating_sub(u32::from(rate >> 2));
    if count & ((1 << shift) - 1) == 0 {
        u32::from(EG_STEPS[(rate & 63) as usize][((count >> shift) & 7) as usize])
    } else {
        0
    }
}

/// An attack's step of `size` at `level`: towards 0, by a part of it.
#[inline(always)]
fn attack_step(level: u16, size: u32) -> i32 {
    if size == 0 {
        0
    } else {
        (!i32::from(level) << size) >> 5
    }
}

/// A step of `size` after the attack: four times as large with SSG-EG.
#[inline(always)]
fn decay_step(size: u32, ssg: bool) -> i32 {
    (1 << size >> 1) << if ssg { 2 } else { 0 }
}

/// How many ticks of the envelope clock come before one, from the count `clock`
/// on, with the low bits `mask` at 0.
fn ticks_to(clock: u32, mask: u32) -> u32 {
    let ticks = clock.wrapping_neg() & mask;
    if clock + ticks > 0xfff {
        // The count goes on with 1 instead.
        0x1000 - clock + mask
    } else {
        ticks
    }
}

/// Adds the output slots of a channel with the sums `sums` to both sides, less
/// 4 each. The Model 1 YM2612 drives a slot's 9-bit value plus 1 in one of four
/// cycles and its sign in three, so a value v sounds as v + 4 when v >= 0 and
/// v - 3 when negative, and a side the channel is not panned to still carries
/// +4 or -4 ("ladder effect").
fn mix(left: &mut [i16], right: &mut [i16], sums: &[i16], sides: [bool; 2]) {
    let [l_on, r_on] = sides.map(|on| if on { -1 } else { 0 });
    for ((l, r), &v) in left.iter_mut().zip(right).zip(sums) {
        let below = v >> 15;
        let value = v - below;
        *l += (value & l_on) + below * 8;
        *r += (value & r_on) + below * 8;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Ch {
    // Kept together like the four increments, so the sample loop can
    // advance a whole channel with one vector add and mask.
    phases: [u32; 4],
    /// The attenuation each operator's next turn passes on: `ops`' levels
    /// with TL and tremolo. Worked out by `refresh_levels`, never saved.
    heard: [u16; 4],
    /// OP1's outputs two samples ago and one ago, and OP2's one ago.
    op1: [i32; 2],
    op2: i32,
    sum: Sum,
    alg: u8,
    fb: u8,
    /// The feedback as the last sample took it for the next one.
    fb_held: u8,
    left: bool,
    right: bool,
    /// Whether the output reaches each side in the sample at hand, and what
    /// the slot has of the sum there (only for `by_cycle`).
    sides: [bool; 2],
    shown: i16,
    /// Whether no operator's output can be other than 0, as `heard` has it.
    silent: bool,
    /// Whether any operator is not at rest.
    running: bool,
    /// The key of each operator (OP1, OP3, OP2, OP4 from bit 0) as last
    /// taken up.
    keys: u8,
    ams: u8,
    pms: u8,
    /// The highest rate in use decides which counts of the envelope clock can
    /// move any of the four envelopes: those with these low bits at 0. `STILL`
    /// for none.
    eg_mask: u32,
    ops: [Op; 4],
    fnum: u16,
    block: u8,
}

/// A channel's sum of its carriers, 9 bits wide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    /// The sum so far: all but OP4's output, which the channel's first turn in
    /// the next sample adds.
    part: i16,
    op4: i16,
    /// The last one that was complete, for the channel's slot to put out.
    whole: i16,
}

impl Sum {
    /// The one that OP4's output is about to complete.
    fn next(&self) -> i16 {
        Ym2612::add(i32::from(self.part), i32::from(self.op4) << 5) as i16
    }

    /// The channel's turn `turn` adds the output of the one before, `out` if
    /// that is a carrier's. With OP1's, a new sum begins. While the DAC has
    /// `taken` all slots, the sum counts turns instead.
    #[inline(always)]
    fn turn(&mut self, turn: u32, out: i32, taken: bool) {
        if turn == 1 || taken {
            self.whole = self.part;
        }
        self.part = if taken {
            (self.part + 1).min(0xff)
        } else {
            let part = if turn == 1 { 0 } else { self.part };
            Ym2612::add(i32::from(part), out) as i16
        };
    }
}

/// The DAC and the slots that put it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Dac {
    /// 9 bits with a sign.
    level: i16,
    /// In channel 6's slot.
    on: bool,
    /// In every channel's slot and all four cycles of each: a test of the chip
    /// with which nothing is heard of FM. Combat Cars pauses its music so.
    all: bool,
}

impl Dac {
    fn save(self, w: &mut StateWriter) {
        w.u16(self.level as u16);
        w.u8(u8::from(self.on) | u8::from(self.all) << 1);
    }

    fn load(r: &mut StateReader) -> Self {
        let level = (r.u16() as i16).clamp(-0x100, 0xff);
        let slots = r.u8();
        Self {
            level,
            on: slots & 1 != 0,
            all: slots & 2 != 0,
        }
    }
}

/// What the DAC was up to the cycle `cycle` of sample `sample` of those owed,
/// or of the one at hand after them.
#[derive(Clone, Copy, Debug)]
struct Past {
    sample: u32,
    cycle: u8,
    dac: Dac,
}

impl Past {
    /// The DAC in cycle `cycle` of a sample in which `changes` made it `dac`.
    fn at(cycle: u8, changes: &[Past], dac: Dac) -> Dac {
        let past = changes.iter().find(|p| p.cycle >= cycle);
        past.map_or(dac, |p| p.dac)
    }
}

/// A register write that a channel takes up in the sample at hand, after the
/// turn `step` of its four.
#[derive(Clone, Copy, Debug, Default)]
struct Write {
    channel: u8,
    step: u8,
    reg: u8,
    /// The value; for a frequency, with the upper half's latch.
    value: u16,
}

#[derive(Clone, Debug)]
pub struct Ym2612 {
    /// The samples played, for the machine to take: the sum of what the chip
    /// puts out in the 24 cycles of each, left and right, in steps of the
    /// 9-bit DAC.
    pub out: Vec<(i32, i32)>,
    /// How many samples have ended that are not played yet. None are while
    /// `touched`.
    owed: u32,
    ch: [Ch; 6],
    /// The cycle of the sample at hand that the last access came before.
    now: u8,
    /// Each operator's phase increment in the sample at hand.
    incs: [[u32; 4]; 6],
    /// Each operator's envelope rate in attack, decay, sustain and release
    /// (`Eg` order), from its rate registers and key code. Like `incs`
    /// worked out by `refresh_freq`, never saved.
    rates: [[[u8; 4]; 4]; 6],
    // One bit a channel each:
    /// at rest, with nothing left of the last note. Only a key ends that.
    /// Until then the channel is passed over.
    resting: u8,
    /// something changes by itself at one of the next sample's turns.
    due: u8,
    /// a register or key write is taken up in the sample at hand.
    touched: u8,
    /// `incs` and `rates` are to be worked out again.
    stale: u8,

    /// The register that data writes go to: any of a part's 256, bit 8 for
    /// the second part.
    addr: u16,
    /// The last of them that was an FM register's, which waits for data
    /// while `fm_open`.
    fm_addr: u16,
    fm_open: bool,
    /// An FM register's data on its way, with the cycle that takes it up,
    /// counted from the start of the sample at hand.
    fm_data: u8,
    fm_due: u8,
    /// The last $28 write while its channel has not taken it up, and the
    /// first cycle that can.
    key_ch: u8,
    key_bits: u8,
    key_from: u8,
    /// The upper halves of the frequency registers, one latch for all
    /// channels (`$A4-$A6`) and one for channel 3's own (`$AC-$AE`).
    fn_h: u8,
    ch3_latch: u8,
    /// What the channels take up in the sample at hand.
    writes: [Write; WRITES],
    written: u8,
    new_keys: [u8; 6],
    keyed: u8,

    ch3_fnum: [u16; 3],
    ch3_block: [u8; 3],
    /// The operators of channel 3 (bits as in `Ch::keys`) that have a
    /// frequency of their own and those that CSM leaves without TL.
    ch3_own: u8,
    ch3_no_tl: u8,
    /// $27: the timers' start and flag bits, and channel 3's mode in the
    /// upper two.
    mode: u8,

    lfo_on: bool,
    lfo_freq: u8,
    lfo_div: u8,
    lfo_cnt: u8,
    /// A $22 write in the sample's last cycle.
    lfo_late: u8,
    /// The LFO's count as the sample at hand uses it, with the vibrato step
    /// and tremolo wave that come of it.
    lfo_step: u8,
    pm_step: u8,
    am_wave: u8,

    eg_cnt: u32,
    /// The envelope clock ticks in the samples in which this is 2.
    eg_div: u8,

    ta: u16,
    tb: u8,
    ta_cnt: u16,
    tb_cnt: u16,
    tb_div: u8,
    /// Bits 0 and 1 for timers A and B: those that count, those that
    /// overflowed in the cycle before, those to be loaded in the next, and
    /// those whose flags a $27 write clears.
    counting: u8,
    overflow: u8,
    reload: u8,
    clear: u8,
    /// The first of the sample's cycles that the timers have not run.
    timer_at: u8,
    /// Whether timer A keys channel 3 in the sample at hand.
    csm_key: bool,

    status: u8,
    /// The first cycle of the sample at hand whose status reads show BUSY
    /// and the first after those.
    busy: [u8; 2],
    /// The last status read, which the other ports still give for a while.
    faded: u8,
    fade: u32,

    dac: Dac,
    /// What it was before each change in the samples owed and the one at hand.
    dac_past: Vec<Past>,
    /// Whether it takes or leaves a slot in the sample at hand, which is then
    /// played by itself (`by_cycle`).
    dac_moves: bool,
    /// The cycles of the sample being played in which it has all slots.
    dac_taken: u32,
    /// The sum that the slot at the end of the last sample put out.
    held: i16,
}

impl Default for Ym2612 {
    fn default() -> Self {
        Self::new()
    }
}

impl Ym2612 {
    pub fn new() -> Self {
        let mut op = Op {
            level: 0x3ff,
            ..Op::default()
        };
        op.eg = Eg::Release;
        let ch = Ch {
            left: true,
            right: true,
            sides: [true; 2],
            silent: true,
            heard: [0x3ff; 4],
            eg_mask: STILL,
            ops: [op; 4],
            ..Ch::default()
        };
        Self {
            out: Vec::new(),
            owed: 0,
            ch: [ch; 6],
            now: 0,
            incs: [[0; 4]; 6],
            rates: [[[0; 4]; 4]; 6],
            resting: 0x3f,
            due: 0,
            touched: 0,
            stale: 0x3f,
            addr: 0,
            fm_addr: 0,
            fm_open: false,
            fm_data: 0,
            fm_due: NONE,
            key_ch: NONE,
            key_bits: 0,
            key_from: 0,
            fn_h: 0,
            ch3_latch: 0,
            writes: [Write::default(); WRITES],
            written: 0,
            new_keys: [0; 6],
            keyed: 0,
            ch3_fnum: [0; 3],
            ch3_block: [0; 3],
            ch3_own: 0,
            ch3_no_tl: 0,
            mode: 0,
            lfo_on: false,
            lfo_freq: 0,
            lfo_div: 0,
            lfo_cnt: 0,
            lfo_late: NONE,
            lfo_step: 0,
            pm_step: 0,
            am_wave: 126,
            eg_cnt: 0,
            eg_div: 1,
            ta: 0,
            tb: 0,
            ta_cnt: 0,
            tb_cnt: 0,
            tb_div: 0,
            counting: 0,
            overflow: 0,
            reload: 0,
            clear: 0,
            timer_at: 0,
            csm_key: false,
            status: 0,
            busy: [0; 2],
            faded: 0,
            fade: 0,
            dac: Dac::default(),
            dac_past: Vec::new(),
            dac_moves: false,
            dac_taken: 0,
            held: 0,
        }
    }

    /// The reset pin: all registers and counters as at power-on, and a new
    /// sample begins. The samples that have ended are played first.
    pub fn reset(&mut self) {
        self.flush();
        self.dac_past.clear();
        *self = Self {
            out: std::mem::take(&mut self.out),
            dac_past: std::mem::take(&mut self.dac_past),
            ..Self::new()
        };
    }

    /// The cycle of the sample at hand that the last access came before.
    #[cfg(feature = "gpgx-parity")]
    pub fn position(&self) -> u32 {
        u32::from(self.now)
    }

    /// An access before cycle `at` (0..24) of the sample at hand. One from
    /// a time that the chip has passed comes with the last.
    #[inline(always)]
    fn reach(&mut self, at: u32) -> u8 {
        self.now = self.now.max((at as u8).min(LAST));
        self.now
    }

    /// A write to port 0..3, as on the 68000/Z80 bus (A0/A1), before cycle
    /// `at` (0..24) of the sample at hand.
    pub fn write(&mut self, at: u32, port: u8, v: u8) {
        let at = self.reach(at);
        self.settle(at);
        if port & 1 == 0 {
            self.addr = u16::from(port & 2) << 7 | u16::from(v);
            // Data that no channel has taken up yet is lost, and none is
            // taken while the address is below $10.
            self.fm_due = NONE;
            self.fm_open = v & 0xf0 != 0;
            if self.fm_open {
                self.fm_addr = self.addr;
            }
            return;
        }
        // BUSY shows after two cycles and for 32. Another write does not
        // prolong it, but one in its last cycle begins it again.
        if at + 2 >= self.busy[1] {
            if at + 2 > self.busy[1] {
                self.busy[0] = at + 2;
            }
            self.busy[1] = at + 34;
        }
        if self.fm_open {
            self.fm_data = v;
            self.fm_due = Self::taken_at(self.fm_addr, at + 1);
        }
        // The registers below $30 are not a channel's: they change at once,
        // through the first part's port only.
        if port & 2 == 0 && self.addr < 0x100 {
            self.write_mode(at, self.addr as u8, v);
        }
    }

    /// The first cycle from `from` on in which a channel or operator takes
    /// up what is written to FM register `addr`.
    fn taken_at(addr: u16, from: u8) -> u8 {
        let r = addr as u8;
        let channel = (r & 3) + (addr >> 8) as u8 * 3;
        let (turn, period) = match r {
            _ if r & 3 == 3 => return NONE,
            // OP1 and OP2 share a turn, OP3 and OP4 the one six cycles on.
            0x30..=0x9f => (channel + (r >> 2 & 1) * 6, 12),
            0xa0..=0xb6 => (channel, 6),
            _ => return NONE,
        };
        from + (turn + period - from % period) % period
    }

    /// Takes up the FM data and the key on their way whose turn comes by the
    /// end of cycle `at`.
    #[inline(always)]
    fn settle(&mut self, at: u8) {
        if self.fm_due <= at {
            self.take_data();
        }
        if self.key_ch <= at && self.key_ch >= self.key_from {
            self.touch(self.key_ch);
            self.new_keys[self.key_ch as usize] = self.key_bits;
            self.keyed |= 1 << self.key_ch;
            self.key_ch = NONE;
        }
    }

    /// Something from outside reaches channel `c` in the sample at hand. The
    /// samples before it are played without that.
    fn touch(&mut self, c: u8) {
        if self.touched == 0 {
            self.flush();
        }
        self.touched |= 1 << c;
    }

    fn take_data(&mut self) {
        let (r, v) = (self.fm_addr as u8, self.fm_data);
        let at = std::mem::replace(&mut self.fm_due, NONE);
        let first = self.fm_addr < 0x100;
        let (mut channel, mut step) = (at % 6, at / 6);
        let mut value = u16::from(v);
        match r & 0xfc {
            0xa4 => return self.fn_h = v & 0x3f,
            0xac => return self.ch3_latch = v & 0x3f,
            0xa0 => value |= u16::from(self.fn_h) << 8,
            0xa8 if first => {
                // Channel 3's own frequencies come by in the turns of
                // channels 1 to 3; OP3's is a turn early there.
                if channel == 0 {
                    step = step.saturating_sub(1);
                }
                channel = 2;
                value |= u16::from(self.ch3_latch) << 8;
            }
            0xa8 => return,
            _ => {}
        }
        self.touch(channel);
        // One more than fits can only come from a damaged state.
        if let Some(write) = self.writes.get_mut(self.written as usize) {
            *write = Write {
                channel,
                step,
                reg: r,
                value,
            };
            self.written += 1;
        }
    }

    /// A write of `v` to a register below $30, which takes effect at the end
    /// of cycle `at`.
    fn write_mode(&mut self, at: u8, r: u8, v: u8) {
        match r {
            0x22 => {
                self.flush();
                if at == LAST {
                    // The LFO has yet to count the sample.
                    self.lfo_late = v;
                } else {
                    self.set_lfo(v);
                    // Where the wave moves on in the last cycle, that one
                    // does not count.
                    if self.lfo_turn() && at + 1 == LAST {
                        self.lfo_div = u8::MAX;
                    }
                }
            }
            0x24..=0x27 => {
                self.timers_to(at);
                match r {
                    0x24 => self.ta = self.ta & 3 | u16::from(v) << 2,
                    0x25 => self.ta = self.ta & 0x3fc | u16::from(v & 3),
                    0x26 => self.tb = v,
                    _ => {
                        self.clear = v >> 4 & 3;
                        if (self.mode ^ v) & 0xc0 != 0 {
                            self.set_ch3_mode(at, v & 0xc0);
                        }
                        self.mode = v & 0xcf;
                    }
                }
            }
            0x28 => {
                // OP1 to OP4 in bits 4 to 7.
                self.key_bits = v >> 4 & 9 | (v >> 5 & 1) << 2 | (v >> 6 & 1) << 1;
                self.key_ch = match v & 7 {
                    3 | 7 => NONE,
                    n => n - (n >> 2),
                };
                self.key_from = at + 1;
            }
            0x2a..=0x2c => {
                let mut dac = self.dac;
                match r {
                    0x2a => dac.level = (i16::from(v) - 0x80) << 1 | dac.level & 1,
                    0x2b => dac.on = v & 0x80 != 0,
                    // A test register, with the lowest of the DAC's bits.
                    _ => {
                        dac.level = dac.level & !1 | i16::from(v >> 3 & 1);
                        dac.all = v & 0x20 != 0;
                    }
                }
                self.set_dac(at, dac);
            }
            _ => {}
        }
    }

    /// A new mode for channel 3, written in cycle `at`: the operators whose
    /// turns come later in the sample have it. Their frequencies are looked
    /// up two cycles earlier.
    fn set_ch3_mode(&mut self, at: u8, mode: u8) {
        self.touch(2);
        let own = if mode != 0 { 0xf } else { 0 };
        let no_tl = if mode == 0x80 { 0xf } else { 0 };
        let own_from = (0xf << at.div_ceil(6)) & 0xf;
        let no_tl_from = (0xf << ((at + 3) / 6)) & 0xf;
        self.ch3_own = self.ch3_own & !own_from | own & own_from;
        self.ch3_no_tl = self.ch3_no_tl & !no_tl_from | no_tl & no_tl_from;
        self.stale |= 1 << 2;
    }

    /// Changes the DAC from after cycle `at` of the sample at hand on.
    fn set_dac(&mut self, at: u8, dac: Dac) {
        let was = std::mem::replace(&mut self.dac, dac);
        let moves = (was.on, was.all) != (dac.on, dac.all);
        if !moves && (was == dac || !(was.on || was.all)) {
            // Nothing puts out the level.
            return;
        }
        let (sample, cycle, dac) = (self.owed, at, was);
        self.dac_past.push(Past { sample, cycle, dac });
        if moves {
            self.flush();
            self.dac_moves = true;
        }
    }

    fn set_lfo(&mut self, v: u8) {
        self.lfo_on = v & 8 != 0;
        self.lfo_freq = v & 7;
    }

    /// A cycle's look at the LFO's divider: at the end of its period, the
    /// wave moves on. Off, it stays at its start.
    #[inline(always)]
    fn lfo_turn(&mut self) -> bool {
        let period = LFO_PERIOD[self.lfo_freq as usize & 7];
        let end = self.lfo_div & period == period;
        if end {
            self.lfo_div = 0;
            self.lfo_cnt = (self.lfo_cnt + 1) & 127;
        }
        if !self.lfo_on {
            self.lfo_cnt = 0;
        }
        end
    }

    /// The LFO at the change of samples: its divider counts in the last
    /// cycle, and the next sample uses the count that the first one finds.
    fn lfo_next(&mut self) {
        self.lfo_div = self.lfo_div.wrapping_add(1);
        if self.lfo_step != self.lfo_cnt {
            self.refresh_modulation();
        }
        if self.lfo_late != NONE {
            let late = std::mem::replace(&mut self.lfo_late, NONE);
            self.set_lfo(late);
        }
        self.lfo_turn();
    }

    /// How many samples from here on end with nothing but a count of the
    /// LFO's divider.
    fn lfo_still(&self) -> u32 {
        if self.lfo_step != self.lfo_cnt
            || self.lfo_late != NONE
            || !self.lfo_on && self.lfo_cnt != 0
        {
            return 0;
        }
        let period = LFO_PERIOD[self.lfo_freq as usize & 7];
        let next = self.lfo_div.wrapping_add(1);
        if next <= period {
            u32::from(period - next)
        } else {
            // After a change to a shorter period.
            (0..=255u8)
                .take_while(|&i| next.wrapping_add(i) & period != period)
                .count() as u32
        }
    }

    /// For how many samples from here on the LFO keeps its step.
    fn lfo_span(&self) -> u32 {
        if self.lfo_step != self.lfo_cnt {
            1
        } else if !self.lfo_on && self.lfo_cnt == 0 && self.lfo_late == NONE {
            u32::MAX
        } else {
            // A new count is heeded from the sample after the next on.
            self.lfo_still() + 2
        }
    }

    /// The LFO at the ends of `n` samples.
    fn run_lfo(&mut self, mut n: u32) {
        while n > 0 {
            let still = self.lfo_still().min(n);
            self.lfo_div = self.lfo_div.wrapping_add(still as u8);
            n -= still;
            if n > 0 {
                self.lfo_next();
                n -= 1;
            }
        }
    }

    /// Runs the timers to the end of cycle `at`. They count in cycle 1, flag
    /// an overflow and look at their start bits in cycle 2 and load in cycle
    /// 3.
    fn timers_to(&mut self, at: u8) {
        let from = self.timer_at;
        if from > at {
            return;
        }
        self.timer_at = at + 1;
        // A clear bit acts in the cycle after its write, and beats the flag
        // that would be set in it.
        let clear = std::mem::take(&mut self.clear);
        self.status &= !clear;
        if from <= 1 && at >= 1 {
            self.step_timers();
        }
        if from <= 2 && at >= 2 {
            let start = self.overflow | self.mode & 3 & !self.counting;
            let flags = self.overflow & self.mode >> 2;
            self.status |= if from == 2 { flags & !clear } else { flags };
            self.counting = self.mode & 3;
            if start & 1 != 0 && self.mode & 0xc0 == 0x80 {
                self.touch(2);
                self.csm_key = true;
            }
            self.overflow = 0;
            self.reload = start;
        }
        if from <= 3 && at >= 3 {
            self.load_timers();
        }
    }

    /// How many samples from here on the timers only count.
    fn quiet_samples(&self) -> u32 {
        if self.timer_at | self.clear | (self.mode & 3 ^ self.counting) != 0 {
            return 0;
        }
        let mut n = u32::MAX;
        if self.counting & 1 != 0 {
            n = 0x3ff - u32::from(self.ta_cnt);
        }
        if self.counting & 2 != 0 {
            n = n.min((0xff - u32::from(self.tb_cnt)) * 16 + 15 - u32::from(self.tb_div));
        }
        n
    }

    /// Counts `n` such samples.
    fn count_timers(&mut self, n: u32) {
        // The divider of timer B runs on whether it counts or not.
        let b = u32::from(self.tb_div) + n;
        self.tb_div = b as u8 & 15;
        if self.counting & 1 != 0 {
            self.ta_cnt += n as u16;
        }
        if self.counting & 2 != 0 {
            self.tb_cnt += (b >> 4) as u16;
        }
    }

    /// The timers' count in one sample, which may overflow.
    fn step_timers(&mut self) {
        self.tb_div = (self.tb_div + 1) & 15;
        if self.counting & 1 != 0 {
            self.ta_cnt += 1;
            if self.ta_cnt > 0x3ff {
                self.ta_cnt = 0;
                self.overflow |= 1;
            }
        }
        if self.counting & 2 != 0 && self.tb_div == 0 {
            self.tb_cnt += 1;
            if self.tb_cnt > 0xff {
                self.tb_cnt = 0;
                self.overflow |= 2;
            }
        }
    }

    #[inline(always)]
    fn load_timers(&mut self) {
        if self.reload & 1 != 0 {
            self.ta_cnt = self.ta;
        }
        if self.reload & 2 != 0 {
            self.tb_cnt = u16::from(self.tb);
        }
        self.reload = 0;
    }

    /// A read of port 0..3 before cycle `at` of the sample at hand. Only
    /// port 0 has the status; the others give what was read there last until
    /// it fades.
    pub fn read(&mut self, at: u32, port: u8) -> u8 {
        let at = self.reach(at);
        if port & 3 == 0 {
            if at > 0 {
                self.timers_to(at - 1);
            }
            let busy = (self.busy[0]..self.busy[1]).contains(&at);
            self.faded = self.status | u8::from(busy) << 7;
            self.fade = STATUS_FADE + u32::from(at);
        }
        if self.fade > u32::from(at) {
            self.faded
        } else {
            0
        }
    }

    /// The cycle, counted from the start of the sample at hand, before which
    /// a status read first gives other than `v`, which the last read gave;
    /// `None` for never. An earlier one, at which nothing need change yet,
    /// where a timer is about to start or has just overflowed.
    pub fn status_change(&self, v: u8) -> Option<u32> {
        let [from, to] = self.busy.map(u32::from);
        let busy = if v & 0x80 != 0 {
            Some(to)
        } else {
            (u32::from(self.now) < from).then_some(from)
        };
        // Reads show a flag from cycle 3 of the sample that overflows.
        let done = u32::from(self.timer_at > 1);
        let waiting = self.mode & self.mode >> 2 & 3 & !self.status;
        let timers = if self.overflow | self.clear != 0 {
            Some(u32::from(self.timer_at) + 1)
        } else if self.mode & 3 != self.counting || self.reload != 0 {
            Some(done * CYCLES + 3)
        } else if waiting == 0 {
            None
        } else {
            let a = 0x400 - u32::from(self.ta_cnt);
            let b = 16 - u32::from(self.tb_div) + (0xff - u32::from(self.tb_cnt)) * 16;
            let samples = match waiting {
                1 => a,
                2 => b,
                _ => a.min(b),
            };
            Some((samples - 1 + done) * CYCLES + 3)
        };
        match (busy, timers) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Ends `count` samples (rate = clock / 144) and leaves them to be played.
    pub fn run(&mut self, mut count: u32) {
        while count > 0 {
            let waiting = self.fm_due & self.key_ch != NONE;
            if waiting {
                self.settle(LAST);
            }
            let special = waiting || self.touched != 0 || self.dac_moves;
            let quiet = if special { 0 } else { self.quiet_samples() };
            let n = if quiet == 0 {
                self.timers_to(LAST);
                self.owed += 1;
                if self.touched != 0 || self.dac_moves {
                    self.play();
                }
                1
            } else {
                let n = quiet.min(count).min(LINE as u32 - self.owed);
                self.count_timers(n);
                self.owed += n;
                n
            };
            self.end_samples(n);
            count -= n;
            if self.owed == LINE as u32 {
                self.play();
            }
        }
    }

    /// Moves what is counted in cycles of the sample at hand on by `n`
    /// samples: by one if there is something on its way.
    fn end_samples(&mut self, n: u32) {
        self.now = 0;
        self.timer_at = 0;
        if self.fm_due != NONE {
            self.fm_due -= CYCLES as u8;
        }
        self.key_from = 0;
        let cycles = n * CYCLES;
        self.busy = self
            .busy
            .map(|at| u32::from(at).saturating_sub(cycles) as u8);
        self.fade = self.fade.saturating_sub(cycles);
    }

    /// Plays the samples that have ended.
    pub fn flush(&mut self) {
        if self.owed > 0 {
            self.play();
        }
    }

    /// Plays the samples owed: many in which nothing comes from outside, or
    /// one that something `touched` or in which the DAC takes or leaves a
    /// slot. A channel's sum comes out a sample after it is made, that of
    /// channels 2, 4 and 6 another one later.
    #[inline(never)]
    fn play(&mut self) {
        let t = tables();
        let owed = std::mem::take(&mut self.owed);
        let n = owed as usize;
        let (mut left, mut right) = ([0; LINE], [0; LINE]);
        let mut line = [0; LINE + 2];

        // The DAC's changes in these samples, and what it is after them. The
        // sample at hand can have some already.
        let mut past = std::mem::take(&mut self.dac_past);
        let count = past.partition_point(|p| p.sample < owed);
        let dac = past.get(count).map_or(self.dac, |p| p.dac);
        let changes = &past[..count];
        let by_cycle = self.dac_moves || dac.all;
        if by_cycle {
            self.dac_taken = (0..CYCLES as u8)
                .filter(|&cycle| Past::at(cycle, changes, dac).all)
                .fold(0, |taken, cycle| taken | 1 << cycle);
            if self.dac_moves {
                // A channel's sum depends on the cycle of each turn.
                (self.resting, self.due) = (0, 0x3f);
            }
        } else if dac.on {
            let (left, right) = (&mut left[..n], &mut right[..n]);
            Self::dac_line(changes, dac, left, right, &mut line[..n]);
            mix(left, right, &line, self.ch[5].sides);
        }
        let parts = self.ch.map(|ch| ch.sum.part);

        if self.touched & self.resting != 0 {
            self.wake();
        }
        let modulated = (0..6).any(|c| {
            let ch = &self.ch[c];
            self.resting & 1 << c == 0 && (ch.ams | ch.pms) != 0
        });
        let mut at = 0;
        while at < n {
            let mut end = n;
            if modulated {
                end = end.min(at.saturating_add(self.lfo_span() as usize));
            }
            let k = end - at;
            for c in 0..6 {
                if self.resting & 1 << c != 0 {
                    continue;
                }
                self.channel(t, c, &mut line[..k + 2]);
                if by_cycle || c == 5 && dac.on {
                    continue;
                }
                let sums = &line[1 - (c & 1)..];
                let (left, right) = (&mut left[at..end], &mut right[at..end]);
                mix(left, right, sums, self.ch[c].sides);
            }
            self.run_envelope_clock(k as u32);
            self.run_lfo(k as u32);
            at = end;
        }

        if by_cycle {
            if !self.dac_moves {
                // The DAC had all slots all the time: four turns a sample.
                for (ch, part) in self.ch.iter_mut().zip(parts) {
                    let turns = i32::from(part) + 4 * owed as i32;
                    ch.sum.part = turns.min(0xff) as i16;
                    ch.sum.whole = (turns - 1).min(0xff) as i16;
                }
            }
            self.put_out_by_cycle(owed, changes, dac);
            (self.dac_moves, self.dac_taken) = (false, 0);
        } else {
            // A slot at 0 puts out 4 on both sides.
            let sides = left[..n].iter().zip(&right[..n]);
            self.out
                .extend(sides.map(|(&l, &r)| (24 + i32::from(l), 24 + i32::from(r))));
        }
        past.drain(..count);
        for p in &mut past {
            p.sample -= owed;
        }
        self.dac_past = past;
        if self.touched != 0 {
            for ch in &mut self.ch {
                ch.sides = [ch.left, ch.right];
            }
            self.written = 0;
            self.keyed = 0;
            self.touched = 0;
            self.csm_key = false;
        }
    }

    /// What channel 6's slot puts out in the samples of `line` with the DAC
    /// on, changed by `changes` to `dac`. The slot is cycles 4 to 7: its last
    /// puts out the level, the others only the level's sign (`mix`), so a
    /// change between them adds something to the `left` and `right` of its
    /// sample.
    fn dac_line(changes: &[Past], dac: Dac, left: &mut [i16], right: &mut [i16], line: &mut [i16]) {
        let sign = |dac: Dac| if dac.level < 0 { -1 } else { 1 };
        let mut from = 0;
        for (i, p) in changes.iter().enumerate() {
            let sample = p.sample as usize;
            let to = sample + usize::from(p.cycle >= 7);
            line[from..to].fill(p.dac.level);
            from = to;
            if (4..7).contains(&p.cycle) {
                let next = changes.get(i + 1).map_or(dac, |p| p.dac);
                let edge = i16::from(p.cycle - 3) * (sign(p.dac) - sign(next));
                left[sample] += edge;
                right[sample] += edge;
            }
        }
        line[from..].fill(dac.level);
    }

    /// Puts out `n` samples in which the DAC has all slots, or one in which it
    /// takes or leaves some.
    #[inline(never)]
    fn put_out_by_cycle(&mut self, n: u32, mut changes: &[Past], dac: Dac) {
        let mut steady = None;
        for sample in 0..n {
            let count = changes.partition_point(|p| p.sample == sample);
            let (now, later) = changes.split_at(count);
            changes = later;
            let out = match steady {
                Some(out) if now.is_empty() => out,
                _ => self.by_cycle(now, later.first().map_or(dac, |p| p.dac)),
            };
            steady = now.is_empty().then_some(out);
            self.out.push(out);
        }
    }

    /// The sum of a sample's 24 cycles, with the DAC changed in it by
    /// `changes` to `dac`. As in `mix`, a slot puts out its level in the last
    /// of its cycles and else the sign.
    fn by_cycle(&mut self, changes: &[Past], dac: Dac) -> (i32, i32) {
        /// The channel of each slot.
        const SLOTS: [usize; 6] = [1, 5, 3, 0, 4, 2];
        let mut out = [0; 2];
        for cycle in 0..CYCLES as u8 {
            let slot = usize::from(cycle / 4);
            let ch = &self.ch[SLOTS[slot]];
            let dac = Past::at(cycle, changes, dac);
            if cycle % 4 == 0 && !dac.all {
                self.held = ch.shown;
            }
            let level = if dac.all || dac.on && slot == 1 {
                i32::from(dac.level)
            } else {
                i32::from(self.held)
            };
            for (out, side) in out.iter_mut().zip(ch.sides) {
                let level = if side && (dac.all || cycle % 4 == 3) {
                    level
                } else {
                    level.signum().min(0)
                };
                *out += level + i32::from(level >= 0);
            }
        }
        (out[0], out[1])
    }

    /// The count of the envelope clock at the tick after `ticks` more. Its 12
    /// bits pass over 0.
    fn envelope_clock(&self, ticks: u32) -> u32 {
        let count = self.eg_cnt + ticks;
        if count > 0xfff { count - 0xfff } else { count }
    }

    /// The envelope clock in `n` samples (`LINE` at most): it ticks in those
    /// that begin with 2 on its divider.
    fn run_envelope_clock(&mut self, n: u32) {
        let elapsed = u32::from(self.eg_div) + n;
        self.eg_cnt = self.envelope_clock(elapsed / 3);
        self.eg_div = (elapsed % 3) as u8;
    }

    /// Plays channel `c`, which is not at rest, while the LFO keeps its step:
    /// the sums of so many samples as `line` has room for after the first
    /// two, which get the last two sums of before.
    fn channel(&mut self, t: &Tables, c: usize, line: &mut [i16]) {
        let bit = 1 << c;
        let count = line.len() - 2;
        let sum = &self.ch[c].sum;
        (line[0], line[1]) = (sum.whole, sum.next());
        let div = usize::from(self.eg_div);
        let mut i = 0;
        while i < count {
            // The next tick of the envelope clock is in sample `tick`.
            let ticks = (i + div) / 3;
            let (tick, clock) = (ticks * 3 + 2 - div, self.envelope_clock(ticks as u32));
            if (self.due | self.touched) & bit != 0 {
                line[i + 2] = self.round(t, c, (tick == i).then_some(clock));
                self.end_round(c);
                i += 1;
                continue;
            }
            let ch = &mut self.ch[c];
            if ch.silent && !ch.running {
                // Only the last sound has to come out: OP1 and the sums are
                // held for two samples.
                let left = if ch.op1[1] != 0 || line[i + 1] != 0 {
                    2
                } else if ch.op1[0] != 0 || ch.op2 != 0 || line[i] != 0 {
                    1
                } else {
                    0
                };
                line[i + 2..].fill(0);
                Self::pass(ch, &self.incs[c], left.min(count - i));
                if left <= count - i && self.dac_taken == 0 {
                    // At rest from here on. The frequencies and rates are
                    // worked out when the channel wakes. With the DAC in its
                    // slot, it still matters when a new panning gets there.
                    self.resting |= bit;
                    self.stale |= bit;
                }
                break;
            }
            // Steady up to the end of the sample whose tick moves an envelope.
            let (mut end, mut moves) = (count, None);
            if ch.eg_mask != STILL {
                let still = ticks_to(clock, ch.eg_mask);
                let last = tick + 3 * still as usize;
                if last < count {
                    end = last + 1;
                    moves = Some(self.envelope_clock(ticks as u32 + still));
                }
            }
            let ch = &mut self.ch[c];
            let part = &mut line[i + 2..end + 2];
            if ch.silent {
                part.fill(0);
                Self::pass(ch, &self.incs[c], end - i);
            } else {
                Self::sound(t, ch, &self.incs[c], part);
            }
            if let Some(clock) = moves {
                self.tick(c, clock);
            }
            i = end;
        }
        if self.dac_taken == 0 {
            self.ch[c].sum.whole = line[count];
        }
    }

    /// `n` samples of a channel that nothing is heard of.
    fn pass(ch: &mut Ch, incs: &[u32; 4], n: usize) {
        (ch.sum.part, ch.sum.op4) = (0, 0);
        if n == 0 {
            return;
        }
        ch.op1 = [if n == 1 { ch.op1[1] } else { 0 }, 0];
        ch.op2 = 0;
        for (phase, inc) in ch.phases.iter_mut().zip(incs) {
            *phase = (*phase + inc * n as u32) & 0xfffff;
        }
    }

    /// Channels at rest that something `touched` take up their writes, and
    /// those that a key or CSM starts wake up.
    fn wake(&mut self) {
        for c in 0..6 {
            if self.touched & self.resting & 1 << c == 0 {
                continue;
            }
            if self.keyed & 1 << c != 0 && self.new_keys[c] != 0 || c == 2 && self.csm_key {
                self.resting &= !(1 << c);
            } else {
                for step in 0..4 {
                    self.take_writes(c, step);
                }
                self.ch[c].fb_held = self.ch[c].fb;
                if c == 2 {
                    self.end_ch3_mode();
                }
            }
        }
    }

    /// The register writes that channel `c` takes up after turn `step`.
    fn take_writes(&mut self, c: usize, step: u8) {
        for i in 0..self.written as usize {
            let w = self.writes[i];
            if usize::from(w.channel) == c && w.step == step {
                self.set_register(c, w.reg, w.value);
            }
        }
    }

    /// One sample of channel `c`, turn by turn: its operators' in the order
    /// OP1, OP3, OP2, OP4, six cycles apart, with what it takes up after
    /// each. An operator's modulation is looked up a turn ahead of it, and
    /// its output added to the channel's sum a turn after it. `clock` is the
    /// envelope clock's count if it ticks in the sample. Returns the sum.
    #[inline(never)]
    fn round(&mut self, t: &Tables, c: usize, clock: Option<u32>) -> i16 {
        /// The turn before which each channel's slot looks up its sum and
        /// panning.
        const SLOT: [u32; 6] = [2, 0, 3, 1, 2, 0];
        let slot = |y: &mut Self, turn: u32, sum: &Sum| {
            if SLOT[c] == turn {
                let ch = &mut y.ch[c];
                (ch.sides, ch.shown) = ([ch.left, ch.right], sum.whole);
            }
        };
        let taken = self.dac_taken >> c;
        let taken = |turn: u32| taken >> (6 * turn) & 1 != 0;
        let mut sum = self.ch[c].sum;

        slot(self, 0, &sum);
        sum.turn(0, i32::from(sum.op4) << 5, taken(0));
        let ch = &self.ch[c];
        let ([older1, last1], last2) = (ch.op1, ch.op2);
        let feedback = Self::feedback(older1 + last1, ch.fb_held);
        let to3 = match ch.alg {
            0 | 2 => last2,
            1 => last1 + last2,
            5 => last1,
            _ => 0,
        };
        let out1 = self.turn(t, c, 0, feedback, clock);
        // OP1 sees a new key only in its next turn.
        if self.keyed & 1 << c != 0 {
            self.ch[c].keys = self.new_keys[c];
        }
        self.take_writes(c, 0);

        slot(self, 1, &sum);
        let alg = self.ch[c].alg;
        sum.turn(1, if alg == 7 { out1 } else { 0 }, taken(1));
        let to2 = if matches!(alg, 1 | 2 | 7) { 0 } else { out1 };
        let out3 = self.turn(t, c, 1, to3 >> 1, clock);
        self.take_writes(c, 1);

        slot(self, 2, &sum);
        let alg = self.ch[c].alg;
        sum.turn(2, if alg >= 5 { out3 } else { 0 }, taken(2));
        let to4 = match alg {
            0 | 1 | 4 => out3,
            2 => out1 + out3,
            3 => last2 + out3,
            5 => out1,
            _ => 0,
        };
        let out2 = self.turn(t, c, 2, to2 >> 1, clock);
        self.take_writes(c, 2);

        slot(self, 3, &sum);
        let ch = &mut self.ch[c];
        sum.turn(3, if ch.alg >= 4 { out2 } else { 0 }, taken(3));
        ch.fb_held = ch.fb;
        ch.op1 = [last1, out1];
        ch.op2 = out2;
        let out4 = self.turn(t, c, 3, to4 >> 1, clock);
        self.take_writes(c, 3);
        sum.op4 = (out4 >> 5) as i16;
        self.ch[c].sum = sum;
        sum.next()
    }

    /// Operator `i` of channel `c` in its turn: its output, with
    /// `modulation` added to its phase, before the turn moves its envelope
    /// and phase on.
    fn turn(&mut self, t: &Tables, c: usize, i: usize, modulation: i32, clock: Option<u32>) -> i32 {
        if self.stale & 1 << c != 0 {
            self.refresh_freq(c);
        }
        let csm = c == 2 && self.csm_key;
        let ch = &mut self.ch[c];
        let o = &mut ch.ops[i];
        let mut level = o.level;
        let turn = o.turn(ch.keys & 1 << i != 0 || csm, csm, &self.rates[c][i], clock);
        if turn.inverted {
            level = 0x200u16.wrapping_sub(level) & 0x3ff;
        }
        if o.am {
            level += u16::from(self.am_wave) >> AM_SHIFT[ch.ams as usize & 3];
        }
        if c != 2 || self.ch3_no_tl & 1 << i == 0 {
            level += u16::from(o.tl) << 3;
        }
        let phase = ch.phases[i];
        ch.phases[i] = if turn.restart {
            0
        } else {
            (phase + self.incs[c][i]) & 0xfffff
        };
        Self::op_out_with(
            t,
            (phase >> 10).wrapping_add(modulation as u32),
            u32::from(level),
        )
    }

    /// An operator's output at phase `phase` (its low 10 bits) and
    /// attenuation `att` (4.6 fixed point): silent from 0x340.
    #[inline(always)]
    pub(super) fn op_out_with(t: &Tables, phase: u32, att: u32) -> i32 {
        // The total attenuation, 4.8 fixed point, shifted left one over
        // the sign.
        let x = u32::from(t.sin[(phase & 0x3ff) as usize]) + (att << 3);
        i32::from(t.pow[x.min(u32::from(SILENT) << 3) as usize])
    }

    /// What OP1 is modulated with: a part of its last two outputs' sum.
    #[inline(always)]
    fn feedback(sum: i32, fb: u8) -> i32 {
        if fb == 0 { 0 } else { sum >> (10 - fb) }
    }

    /// Adds a carrier's output to its channel's sum, 9 bits wide.
    #[inline(always)]
    fn add(sum: i32, out: i32) -> i32 {
        (sum + (out >> 5)).clamp(-256, 255)
    }

    /// Samples of a channel in which nothing happens but that it sounds on:
    /// the same as `round`, but for the envelopes.
    fn sound(t: &Tables, ch: &mut Ch, incs: &[u32; 4], sums: &mut [i16]) {
        // The carriers after the first may take the sum past its nine bits.
        let carriers = match ch.alg {
            0..=3 => 0..0,
            4 => 2..4,
            5 | 6 => 1..4,
            _ => 0..4,
        };
        let peak = |&level: &u16| (i32::from(t.level(level)[0]) + 31) >> 5;
        let clips = ch.heard[carriers].iter().map(peak).sum::<i32>() > 0xff;
        let play = match (ch.alg, clips) {
            (0, _) => Self::outputs::<0, false>,
            (1, _) => Self::outputs::<1, false>,
            (2, _) => Self::outputs::<2, false>,
            (3, _) => Self::outputs::<3, false>,
            (4, false) => Self::outputs::<4, false>,
            (4, true) => Self::outputs::<4, true>,
            (5, false) => Self::outputs::<5, false>,
            (5, true) => Self::outputs::<5, true>,
            (6, false) => Self::outputs::<6, false>,
            (6, true) => Self::outputs::<6, true>,
            (_, false) => Self::outputs::<7, false>,
            (_, true) => Self::outputs::<7, true>,
        };
        play(t, ch, incs, sums);
    }

    fn outputs<const ALG: u8, const CLIPS: bool>(
        t: &Tables,
        ch: &mut Ch,
        incs: &[u32; 4],
        sums: &mut [i16],
    ) {
        // By operator: OP1, OP3, OP2, OP4.
        let levels = ch.heard.map(|level| t.level(level));
        let mut phases = ch.phases;
        let ([mut older1, mut last1], mut last2) = (ch.op1, ch.op2);
        let (heeded, shift) = if ch.fb == 0 { (0, 0) } else { (-1, 10 - ch.fb) };
        let add = |sum: i32, out: i32| {
            if CLIPS {
                Self::add(sum, out)
            } else {
                sum + (out >> 5)
            }
        };
        let (mut part, mut last4) = (0, 0);
        for sum in sums {
            let eval = |i: usize, modulation: i32| -> i32 {
                let phase = (phases[i] >> 10).wrapping_add(modulation as u32);
                i32::from(levels[i][usize::from(t.sin[(phase & 0x3ff) as usize])])
            };
            let out1 = eval(0, ((older1 + last1) & heeded) >> shift);
            let to3 = match ALG {
                0 | 2 => last2,
                1 => last1 + last2,
                5 => last1,
                _ => 0,
            };
            let out3 = eval(1, to3 >> 1);
            let to2 = if matches!(ALG, 1 | 2 | 7) { 0 } else { out1 };
            let out2 = eval(2, to2 >> 1);
            let to4 = match ALG {
                0 | 1 | 4 => out3,
                2 => out1 + out3,
                3 => last2 + out3,
                5 => out1,
                _ => 0,
            };
            let out4 = eval(3, to4 >> 1);
            (older1, last1, last2) = (last1, out1, out2);
            for (phase, inc) in phases.iter_mut().zip(incs) {
                *phase = phase.wrapping_add(*inc);
            }
            part = match ALG {
                0..=3 => 0,
                4 => out2 >> 5,
                5 | 6 => add(out3 >> 5, out2),
                _ => add(add(out1 >> 5, out3), out2),
            };
            last4 = out4;
            *sum = add(part, out4) as i16;
        }
        (ch.sum.part, ch.sum.op4) = (part as i16, (last4 >> 5) as i16);
        ch.phases = phases.map(|phase| phase & 0xfffff);
        (ch.op1, ch.op2) = ([older1, last1], last2);
    }

    /// The tick `clock` of the envelope clock in a channel that has no round.
    /// Marks the channel where an envelope reaches something by it.
    fn tick(&mut self, c: usize, clock: u32) {
        let ch = &mut self.ch[c];
        let mut due = false;
        for (i, (o, heard)) in ch.ops.iter_mut().zip(&mut ch.heard).enumerate() {
            let rate = self.rates[c][i][o.eg as usize];
            let size = eg_step(clock, rate);
            if size == 0 {
                continue;
            }
            let ssg = o.ssg & 8 != 0;
            let step = if o.eg == Eg::Attack {
                if rate >= 62 {
                    continue;
                }
                attack_step(o.level, size)
            } else {
                if o.ended(o.level) {
                    continue;
                }
                decay_step(size, ssg)
            };
            let before = o.passed();
            o.level = (i32::from(o.level) + step) as u16 & 0x3ff;
            *heard = *heard - before + o.passed();
            due |= o.ended(o.level)
                || match o.eg {
                    Eg::Attack => o.level == 0,
                    Eg::Decay => o.level >> 4 == u16::from(o.sl) << 1,
                    _ => false,
                };
        }
        ch.silent = ch.heard.iter().all(|&level| level >= SILENT);
        self.due |= u8::from(due) << c;
    }

    /// Channel 3's mode is that of all its operators from the next sample on.
    fn end_ch3_mode(&mut self) {
        let own = if self.mode & 0xc0 != 0 { 0xf } else { 0 };
        let no_tl = if self.mode & 0xc0 == 0x80 { 0xf } else { 0 };
        if (own, no_tl) != (self.ch3_own, self.ch3_no_tl) {
            (self.ch3_own, self.ch3_no_tl) = (own, no_tl);
            self.stale |= 1 << 2;
        }
    }

    /// After a round of channel `c`: what it starts the next sample with.
    fn end_round(&mut self, c: usize) {
        if c == 2 && self.touched & 1 << 2 != 0 {
            self.end_ch3_mode();
        }
        if self.stale & 1 << c != 0 {
            self.refresh_freq(c);
        }
        self.refresh_levels(c);
    }

    /// Works out what follows from the levels of channel `c`: what its
    /// operators' turns pass on, whether they can be heard at all, and when
    /// they next change. Not while it takes up writes.
    fn refresh_levels(&mut self, c: usize) {
        let ch = &mut self.ch[c];
        let am = u16::from(self.am_wave) >> AM_SHIFT[ch.ams as usize & 3];
        let no_tl = c == 2 && self.ch3_no_tl != 0;
        let mut due = ch.fb_held != ch.fb;
        let mut fastest = 0;
        ch.silent = true;
        ch.running = false;
        for (i, (o, heard)) in ch.ops.iter().zip(&mut ch.heard).enumerate() {
            let mut level = o.passed();
            if !no_tl {
                level += u16::from(o.tl) << 3;
            }
            if o.am {
                level += am;
            }
            *heard = level;
            ch.silent &= level >= SILENT;
            let on = ch.keys & 1 << i != 0;
            if o.at_rest() && !on {
                continue;
            }
            ch.running = true;
            let rates = &self.rates[c][i];
            let ended = o.ended(o.level);
            due |= on != o.key
                || if o.ssg & 8 != 0 {
                    // Whatever a turn changes without the envelope clock.
                    let mut next = *o;
                    next.turn(on, false, rates, None).restart || next != *o
                } else {
                    // SSG-EG can leave its direction for the next turn to
                    // clear, and an attack begun as the key went off.
                    o.over
                        || match o.eg {
                            Eg::Attack => o.level == 0 || !on,
                            Eg::Decay => ended || o.level >> 4 == u16::from(o.sl) << 1,
                            Eg::Sustain => ended,
                            Eg::Release => ended && o.level != 0x3ff,
                        }
                };
            let rate = rates[o.eg as usize];
            if if o.eg == Eg::Attack {
                rate < 62
            } else {
                !ended
            } {
                fastest = fastest.max(rate);
            }
        }
        ch.eg_mask = if fastest == 0 {
            STILL
        } else {
            (1 << 11u32.saturating_sub(u32::from(fastest >> 2))) - 1
        };
        self.due = self.due & !(1 << c) | u8::from(due) << c;
    }

    /// The LFO holds each step for several samples.
    #[inline(never)]
    fn refresh_modulation(&mut self) {
        let s = self.lfo_cnt;
        self.lfo_step = s;
        // The AM waveform: 126 -> 0 -> 126 (held at 126 when the LFO is off).
        let am_wave = if s < 64 { (s ^ 63) << 1 } else { (s & 63) << 1 };
        let pm_moved = std::mem::replace(&mut self.pm_step, s >> 2) != s >> 2;
        let am_moved = std::mem::replace(&mut self.am_wave, am_wave) != am_wave;
        for c in 0..6 {
            if self.resting & 1 << c != 0 {
                continue;
            }
            if am_moved && self.ch[c].ams != 0 {
                self.refresh_levels(c);
            }
            if pm_moved && self.ch[c].pms != 0 {
                self.refresh_freq(c);
            }
        }
    }

    /// Works out the phase increments of channel `c`, with the vibrato of
    /// the sample at hand, and its envelope rates.
    #[inline(never)]
    fn refresh_freq(&mut self, c: usize) {
        self.stale &= !(1 << c);
        let depth = self.ch[c].pms;
        for slot in 0..4 {
            let (fnum, block) = self.op_freq(c, slot);
            let kc = Self::keycode(fnum, block);
            let vibrato = if depth == 0 {
                0
            } else {
                let step = usize::from(depth << 5 | self.pm_step);
                LFO_PM[usize::from(fnum >> 4) * 256 + step]
            };
            let o = &self.ch[c].ops[slot];
            self.incs[c][slot] = Self::inc(o, fnum, block, kc, i32::from(vibrato));
            self.rates[c][slot] = [
                Self::rate(o.ar, kc, o.ks),
                Self::rate(o.dr, kc, o.ks),
                Self::rate(o.sr, kc, o.ks),
                Self::rate(o.rr * 2 + 1, kc, o.ks),
            ];
        }
    }

    /// The F-number and block of an operator: OP4 has the channel's, and so
    /// have the others but for channel 3 in its special mode.
    fn op_freq(&self, c: usize, slot: usize) -> (u16, u8) {
        if c == 2 && slot != 3 && self.ch3_own & 1 << slot != 0 {
            // OP1 <- A9/AD, OP2 <- AA/AE, OP3 <- A8/AC.
            let i = match slot {
                0 => 1,
                2 => 2,
                _ => 0,
            };
            (self.ch3_fnum[i], self.ch3_block[i])
        } else {
            (self.ch[c].fnum, self.ch[c].block)
        }
    }

    fn keycode(fnum: u16, block: u8) -> u8 {
        let f11 = (fnum >> 10) & 1;
        let f10 = (fnum >> 9) & 1;
        let f9 = (fnum >> 8) & 1;
        let f8 = (fnum >> 7) & 1;
        let n3 = (f11 & (f10 | f9 | f8)) | ((f11 ^ 1) & f10 & f9 & f8);
        (block << 2) | (f11 << 1) as u8 | n3 as u8
    }

    fn rate(r: u8, kc: u8, ks: u8) -> u8 {
        if r == 0 {
            0
        } else {
            (2 * r as u32 + (kc >> (3 - ks)) as u32).min(63) as u8
        }
    }

    /// The phase increment per sample of operator `o` at F-number `fnum` and
    /// `block`, whose key code is `kc`, with `vibrato` added to twice the
    /// F-number.
    fn inc(o: &Op, fnum: u16, block: u8, kc: u8, vibrato: i32) -> u32 {
        let detune = u32::from(DT[(o.dt & 3) as usize][kc as usize]);
        let fnum = ((i32::from(fnum) << 1) + vibrato) as u32 & 0xfff;
        let base = (fnum << block) >> 2;
        let base = if o.dt & 4 != 0 {
            base.wrapping_sub(detune)
        } else {
            base + detune
        } & 0x1ffff;
        if o.mul == 0 {
            base >> 1
        } else {
            (base * u32::from(o.mul)) & 0xfffff
        }
    }

    /// Writes `v` to register `r` ($30 on) of channel `c`: for a frequency,
    /// with the upper half.
    fn set_register(&mut self, c: usize, r: u8, v: u16) {
        // The frequencies and rates follow all but these.
        if !matches!(r & 0xf0, 0x40 | 0x90 | 0xb0) {
            self.stale |= 1 << c;
        }
        let (fnum, block) = (v & 0x7ff, (v >> 11) as u8 & 7);
        let v = v as u8;
        let ch = &mut self.ch[c];
        let o = &mut ch.ops[(r >> 2 & 3) as usize];
        match r & 0xf0 {
            0x30 => (o.dt, o.mul) = (v >> 4 & 7, v & 15),
            0x40 => o.tl = v & 0x7f,
            0x50 => (o.ks, o.ar) = (v >> 6, v & 0x1f),
            0x60 => (o.am, o.dr) = (v & 0x80 != 0, v & 0x1f),
            0x70 => o.sr = v & 0x1f,
            0x80 => {
                let sl = v >> 4;
                (o.sl, o.rr) = (sl + if sl == 15 { 16 } else { 0 }, v & 15);
            }
            0x90 => o.ssg = v & 15,
            0xa0 if r < 0xa8 => (ch.fnum, ch.block) = (fnum, block),
            0xa0 => {
                let i = (r & 3) as usize;
                (self.ch3_fnum[i], self.ch3_block[i]) = (fnum, block);
            }
            _ if r < 0xb4 => (ch.fb, ch.alg) = (v >> 3 & 7, v & 7),
            _ => {
                ch.left = v & 0x80 != 0;
                ch.right = v & 0x40 != 0;
                ch.ams = v >> 4 & 3;
                if ch.pms != v & 7 {
                    ch.pms = v & 7;
                    self.stale |= 1 << c;
                }
            }
        }
    }

    /// Only when all samples that have ended are played (`flush`).
    pub fn save(&self, w: &mut StateWriter) {
        debug_assert!(self.owed == 0);
        for c in &self.ch {
            for v in [c.alg, c.fb, c.fb_held, c.keys, c.ams, c.pms, c.block] {
                w.u8(v);
            }
            w.bool(c.left);
            w.bool(c.right);
            w.u16(c.fnum);
            for v in [
                c.op1[0] as i16,
                c.op1[1] as i16,
                c.op2 as i16,
                c.sum.part,
                c.sum.op4,
                c.sum.whole,
            ] {
                w.u16(v as u16);
            }
            for (o, phase) in c.ops.iter().zip(c.phases) {
                for v in [
                    o.dt, o.mul, o.tl, o.ks, o.ar, o.dr, o.sr, o.sl, o.rr, o.ssg, o.eg as u8,
                ] {
                    w.u8(v);
                }
                for v in [o.am, o.key, o.over] {
                    w.bool(v);
                }
                w.u16(o.level);
                w.u32(phase);
            }
        }
        for v in [self.now, self.resting, self.due, self.touched] {
            w.u8(v);
        }
        w.u16(self.addr);
        w.u16(self.fm_addr);
        w.bool(self.fm_open);
        for v in [
            self.fm_data,
            self.fm_due,
            self.key_ch,
            self.key_bits,
            self.key_from,
            self.fn_h,
            self.ch3_latch,
            self.written,
            self.keyed,
        ] {
            w.u8(v);
        }
        for d in &self.writes {
            for v in [d.channel, d.step, d.reg] {
                w.u8(v);
            }
            w.u16(d.value);
        }
        for v in self.new_keys {
            w.u8(v);
        }
        for (&fnum, &block) in self.ch3_fnum.iter().zip(&self.ch3_block) {
            w.u16(fnum);
            w.u8(block);
        }
        for v in [
            self.ch3_own,
            self.ch3_no_tl,
            self.mode,
            u8::from(self.lfo_on) << 3 | self.lfo_freq,
            self.lfo_div,
            self.lfo_cnt,
            self.lfo_late,
            self.lfo_step,
            self.eg_div,
            self.tb,
            self.tb_div,
            self.counting,
            self.overflow,
            self.reload,
            self.clear,
            self.timer_at,
            u8::from(self.csm_key),
            self.status,
            self.busy[0],
            self.busy[1],
            self.faded,
            u8::from(self.dac_moves),
            self.dac_past.len() as u8,
        ] {
            w.u8(v);
        }
        for v in [self.ta, self.ta_cnt, self.tb_cnt] {
            w.u16(v);
        }
        w.u16(self.held as u16);
        // No CPU makes more than one change a cycle.
        let none = Past {
            sample: 0,
            cycle: 0,
            dac: Dac::default(),
        };
        let past = self.dac_past.iter().chain(std::iter::repeat(&none));
        for p in past.take(CYCLES as usize) {
            w.u8(p.cycle);
            p.dac.save(w);
        }
        self.dac.save(w);
        for v in [self.eg_cnt, self.fade] {
            w.u32(v);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) {
        // Every value is held to its range, whatever the state has.
        let output = |r: &mut StateReader| i32::from(r.u16() as i16).clamp(-0x1fff, 0x1fff);
        let level = |r: &mut StateReader| (r.u16() as i16).clamp(-0x100, 0xff);
        *self = Self::new();
        for c in &mut self.ch {
            c.alg = r.u8() & 7;
            c.fb = r.u8() & 7;
            c.fb_held = r.u8() & 7;
            c.keys = r.u8() & 15;
            c.ams = r.u8() & 3;
            c.pms = r.u8() & 7;
            c.block = r.u8() & 7;
            c.left = r.bool();
            c.right = r.bool();
            c.sides = [c.left, c.right];
            c.fnum = r.u16() & 0x7ff;
            c.op1 = [output(r), output(r)];
            c.op2 = output(r);
            c.sum = Sum {
                part: level(r),
                op4: level(r),
                whole: level(r),
            };
            for (o, phase) in c.ops.iter_mut().zip(&mut c.phases) {
                o.dt = r.u8() & 7;
                o.mul = r.u8() & 15;
                o.tl = r.u8() & 0x7f;
                o.ks = r.u8() & 3;
                o.ar = r.u8() & 31;
                o.dr = r.u8() & 31;
                o.sr = r.u8() & 31;
                o.sl = r.u8() & 31;
                o.rr = r.u8() & 15;
                o.ssg = r.u8() & 15;
                o.eg = Self::eg_state(r.u8());
                o.am = r.bool();
                o.key = r.bool();
                o.over = r.bool();
                o.level = r.u16() & 0x3ff;
                *phase = r.u32() & 0xfffff;
            }
        }
        self.now = r.u8().min(LAST);
        let resting = r.u8();
        let due = r.u8();
        self.touched = r.u8() & 0x3f;
        self.addr = r.u16() & 0x1ff;
        self.fm_addr = r.u16() & 0x1ff;
        self.fm_open = r.bool();
        self.fm_data = r.u8();
        self.fm_due = r.u8();
        if self.fm_due >= 2 * CYCLES as u8 {
            self.fm_due = NONE;
        }
        self.key_ch = r.u8();
        if self.key_ch > 5 {
            self.key_ch = NONE;
        }
        self.key_bits = r.u8() & 15;
        self.key_from = r.u8();
        self.fn_h = r.u8() & 0x3f;
        self.ch3_latch = r.u8() & 0x3f;
        self.written = r.u8().min(WRITES as u8);
        self.keyed = r.u8() & 0x3f;
        for d in &mut self.writes {
            let (channel, step, reg) = (r.u8() % 6, r.u8() & 3, r.u8());
            *d = Write {
                channel,
                step,
                // No channel has a register that ends in 3.
                reg: if reg & 3 == 3 { 0x30 } else { reg },
                value: r.u16(),
            };
        }
        for v in &mut self.new_keys {
            *v = r.u8() & 15;
        }
        for (fnum, block) in self.ch3_fnum.iter_mut().zip(&mut self.ch3_block) {
            *fnum = r.u16() & 0x7ff;
            *block = r.u8() & 7;
        }
        self.ch3_own = r.u8() & 15;
        self.ch3_no_tl = r.u8() & 15;
        self.mode = r.u8() & 0xcf;
        let lfo = r.u8();
        self.set_lfo(lfo);
        self.lfo_div = r.u8();
        let count = r.u8() & 127;
        self.lfo_late = r.u8();
        self.lfo_cnt = r.u8() & 127;
        self.eg_div = r.u8().min(2);
        self.tb = r.u8();
        self.tb_div = r.u8() & 15;
        self.counting = r.u8() & 3;
        self.overflow = r.u8() & 3;
        self.reload = r.u8() & 3;
        self.clear = r.u8() & 3;
        self.timer_at = r.u8().min(CYCLES as u8);
        self.csm_key = r.bool();
        self.status = r.u8() & 3;
        self.busy = [r.u8(), r.u8()].map(|at| at.min(LAST + 34));
        self.faded = r.u8();
        self.dac_moves = r.bool();
        let changes = r.u8().min(CYCLES as u8);
        self.ta = r.u16() & 0x3ff;
        self.ta_cnt = r.u16() & 0x3ff;
        self.tb_cnt = r.u16() & 0xff;
        self.held = level(r);
        let mut last = 0;
        for i in 0..CYCLES as u8 {
            let cycle = r.u8().clamp(last, LAST);
            let dac = Dac::load(r);
            if i < changes {
                let sample = 0;
                self.dac_past.push(Past { sample, cycle, dac });
                last = cycle;
            }
        }
        self.dac = Dac::load(r);
        self.eg_cnt = r.u32() & 0xfff;
        self.fade = r.u32().min(STATUS_FADE + CYCLES);
        if self.timer_at != 2 {
            self.overflow = 0;
        }
        if self.timer_at != 3 {
            self.reload = 0;
        }
        self.refresh_all(resting & 0x3f);
        self.due |= due & 0x3f;
        self.lfo_cnt = count;
    }

    fn eg_state(v: u8) -> Eg {
        match v {
            0 => Eg::Attack,
            1 => Eg::Decay,
            2 => Eg::Sustain,
            _ => Eg::Release,
        }
    }

    /// Works out all that a state leaves out. `lfo_cnt` is the count that
    /// the sample at hand uses.
    fn refresh_all(&mut self, resting: u8) {
        self.resting = 0;
        self.refresh_modulation();
        for c in 0..6 {
            self.refresh_freq(c);
            self.refresh_levels(c);
            let ch = &self.ch[c];
            if resting & 1 << c != 0
                && ch.silent
                && !ch.running
                && (ch.op1, ch.op2, ch.sum) == ([0; 2], 0, Sum::default())
            {
                self.resting |= 1 << c;
                self.stale |= 1 << c;
            }
        }
    }

    /// Loads the state of Mega Drive versions 16 to 19, whose chip took up
    /// each write at the next sample.
    pub fn load_whole_samples(&mut self, r: &mut StateReader) {
        *self = Self::new();
        self.load_registers(r);
        let addr = r.u16() & 0x1ff;
        self.fn_h = r.u8() & 0x3f;
        self.ch3_latch = r.u8() & 0x3f;
        let csm_key = r.u8() & 3 != 0;
        self.dac.level = (i16::from(r.u8()) - 0x80) << 1;
        self.dac.on = r.bool();
        for c in 0..6 {
            let ch = &mut self.ch[c];
            ch.fnum = r.u16() & 0x7ff;
            ch.block = r.u8() & 7;
            ch.op1 = [r.i32(), r.i32()].map(|v| v.clamp(-0x1fff, 0x1fff));
            // What the algorithm held for the next sample: OP2's output, or
            // with OP1's.
            let held = r.i32().clamp(-0x3ffe, 0x3ffe);
            ch.op2 = match ch.alg {
                0 | 2 | 3 => held,
                1 => held - ch.op1[1],
                _ => 0,
            }
            .clamp(-0x1fff, 0x1fff);
            for i in 0..4 {
                ch.phases[i] = r.u32() & 0xfffff;
                let level = r.u16();
                let state = r.u8();
                let over = r.u8() & 4 != 0;
                let key = r.bool();
                Self::set_envelope(ch, i, level, state, key, csm_key && c == 2);
                ch.ops[i].over = over;
            }
        }
        let mut fnums = [0; 3];
        r.u16s_into(&mut fnums);
        self.ch3_fnum = fnums.map(|f| f & 0x7ff);
        let mut blocks = [0; 3];
        r.bytes_into(&mut blocks);
        self.ch3_block = blocks.map(|b| b & 7);
        self.load_counters(r);
        self.set_address(addr);
        self.refresh_all(0x3f);
    }

    /// Loads states produced before Mega Drive state version 16.
    pub fn load_legacy(&mut self, r: &mut StateReader) {
        *self = Self::new();
        let regs = self.load_registers(r);
        for part in 0..2 {
            for i in 0..3 {
                let fnum = |r: usize| {
                    u16::from(regs[part][r + 4 + i] & 0x3f) << 8 | u16::from(regs[part][r + i])
                };
                self.set_register(part * 3 + i, 0xa0 + i as u8, fnum(0xa0));
                if part == 0 {
                    self.set_register(2, 0xa8 + i as u8, fnum(0xa8));
                }
            }
        }
        self.dac.level = (i16::from(regs[0][0x2a]) - 0x80) << 1;
        self.dac.on = regs[0][0x2b] & 0x80 != 0;
        let mut addr = [0u8; 2];
        r.bytes_into(&mut addr);
        for c in 0..6 {
            let ch = &mut self.ch[c];
            ch.op1 = [r.i32(), r.i32()].map(|v| v.clamp(-0x1fff, 0x1fff));
            self.fn_h = r.u8() & 0x3f;
            for i in 0..4 {
                ch.phases[i] = r.u32() & 0xfffff;
                let level = r.u16();
                let state = r.u8();
                let key = r.bool();
                Self::set_envelope(ch, i, level, state, key, false);
            }
        }
        self.ch3_latch = r.u8() & 0x3f;
        self.load_counters(r);
        self.set_address(u16::from(addr[0]));
        self.refresh_all(0x3f);
    }

    /// The registers as versions before 20 have them, as last written.
    /// Leaves out those whose values the state has again.
    fn load_registers(&mut self, r: &mut StateReader) -> [[u8; 256]; 2] {
        let mut regs = [[0u8; 256]; 2];
        r.bytes_into(&mut regs[0]);
        r.bytes_into(&mut regs[1]);
        for part in 0..2 {
            for reg in (0x30..=0xb6u8).filter(|r| !(0xa0..=0xaf).contains(r) && r & 3 != 3) {
                let c = usize::from(reg & 3) + part * 3;
                self.set_register(c, reg, u16::from(regs[part][usize::from(reg)]));
            }
        }
        for c in &mut self.ch {
            c.fb_held = c.fb;
            c.sides = [c.left, c.right];
        }
        self.set_lfo(regs[0][0x22]);
        self.ta = u16::from(regs[0][0x24]) << 2 | u16::from(regs[0][0x25] & 3);
        self.tb = regs[0][0x26];
        regs
    }

    /// An operator's envelope as versions before 20 have it, where an ended
    /// one has a state of its own. `held`: CSM has the key on.
    fn set_envelope(ch: &mut Ch, i: usize, level: u16, state: u8, key: bool, held: bool) {
        let o = &mut ch.ops[i];
        o.eg = Self::eg_state(state);
        o.level = if state > 3 { 0x3ff } else { level.min(0x3ff) };
        o.key = key || held && o.eg != Eg::Release;
        ch.keys = ch.keys & !(1 << i) | u8::from(key) << i;
    }

    /// The LFO, timers and envelope clock as versions before 20 have them:
    /// timers that count down to their next overflow.
    fn load_counters(&mut self, r: &mut StateReader) {
        self.mode = r.u8() & 0xcf;
        self.counting = self.mode & 3;
        self.ch3_own = if self.mode & 0xc0 != 0 { 0xf } else { 0 };
        self.ch3_no_tl = if self.mode & 0xc0 == 0x80 { 0xf } else { 0 };
        self.lfo_div = r.u8();
        self.lfo_cnt = r.u8() & 127;
        self.ta_cnt = 0x400 - r.u16().clamp(1, 0x400);
        self.tb_cnt = 0x100 - r.u16().clamp(1, 0x100);
        self.tb_div = r.u8() & 15;
        self.status = r.u8() & 3;
        // That clock counted before each step, not after.
        self.eg_cnt = (r.u32() & 0xfff) + 1;
        if self.eg_cnt > 0xfff {
            self.eg_cnt = 1;
        }
        self.eg_div = r.u8().min(2);
    }

    fn set_address(&mut self, addr: u16) {
        self.addr = addr;
        self.fm_addr = addr;
        self.fm_open = addr & 0xf0 != 0;
    }

    /// Saves the chip as versions before 20 did, whose registers stood apart.
    #[cfg(test)]
    pub fn save_old(&mut self, w: &mut StateWriter, version: u8) {
        self.flush();
        let mut regs = [[0u8; 256]; 2];
        for (c, ch) in self.ch.iter().enumerate() {
            let (regs, c) = (&mut regs[c / 3], c % 3);
            for (i, o) in ch.ops.iter().enumerate() {
                for (row, v) in [
                    o.dt << 4 | o.mul,
                    o.tl,
                    o.ks << 6 | o.ar,
                    u8::from(o.am) << 7 | o.dr,
                    o.sr,
                    (o.sl & 15) << 4 | o.rr,
                    o.ssg,
                ]
                .into_iter()
                .enumerate()
                {
                    regs[0x30 + 16 * row + 4 * i + c] = v;
                }
            }
            regs[0xa0 + c] = ch.fnum as u8;
            regs[0xa4 + c] = ch.block << 3 | (ch.fnum >> 8) as u8;
            regs[0xb0 + c] = ch.fb << 3 | ch.alg;
            regs[0xb4 + c] =
                u8::from(ch.left) << 7 | u8::from(ch.right) << 6 | ch.ams << 4 | ch.pms;
        }
        let dac = ((self.dac.level >> 1) + 0x80) as u8;
        regs[0][0x22] = u8::from(self.lfo_on) << 3 | self.lfo_freq;
        regs[0][0x24..0x28].copy_from_slice(&[
            (self.ta >> 2) as u8,
            self.ta as u8 & 3,
            self.tb,
            self.mode,
        ]);
        regs[0][0x2a..0x2c].copy_from_slice(&[dac, u8::from(self.dac.on) << 7]);
        w.bytes(&regs[0]);
        w.bytes(&regs[1]);
        if version >= 16 {
            w.u16(self.addr);
            for v in [self.fn_h, self.ch3_latch, 0, dac, u8::from(self.dac.on)] {
                w.u8(v);
            }
        } else {
            w.bytes(&[self.addr as u8, 0]);
        }
        for c in &self.ch {
            if version >= 16 {
                w.u16(c.fnum);
                w.u8(c.block);
            }
            w.i32(c.op1[0]);
            w.i32(c.op1[1]);
            if version >= 16 {
                w.i32(match c.alg {
                    0 | 2 | 3 => c.op2,
                    1 => c.op1[1] + c.op2,
                    _ => 0,
                });
            } else {
                w.u8(self.fn_h);
            }
            for (o, phase) in c.ops.iter().zip(c.phases) {
                w.u32(phase);
                w.u16(o.level);
                w.u8(o.eg as u8);
                if version >= 16 {
                    w.u8(u8::from(o.over) << 2);
                }
                w.bool(o.key);
            }
        }
        if version >= 16 {
            w.u16s(&self.ch3_fnum);
            w.bytes(&self.ch3_block);
        } else {
            w.u8(self.ch3_latch);
        }
        for v in [self.mode, self.lfo_div, self.lfo_cnt] {
            w.u8(v);
        }
        w.u16(0x400 - self.ta_cnt);
        w.u16(0x100 - self.tb_cnt);
        w.u8(self.tb_div);
        w.u8(self.status);
        w.u32(self.eg_cnt.max(1) - 1);
        w.u8(self.eg_div);
    }

    /// BUSY as states before version 20 have it, for `cycles` from the start
    /// of the sample at hand.
    pub fn set_busy(&mut self, cycles: u32) {
        self.busy = [0, cycles.min(33) as u8];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `v` to register `reg` (bit 8: of the second part) at the start
    /// of a sample, and ends it: every register is taken up within one.
    fn set(y: &mut Ym2612, reg: u16, v: u8) {
        let port = (reg >> 8) as u8 * 2;
        y.write(0, port, reg as u8);
        y.write(0, port + 1, v);
        y.run(1);
    }

    fn sample(y: &mut Ym2612) -> (i32, i32) {
        samples(y, 1)[0]
    }

    fn samples(y: &mut Ym2612, count: u32) -> Vec<(i32, i32)> {
        y.flush();
        y.out.clear();
        y.run(count);
        y.flush();
        std::mem::take(&mut y.out)
    }

    fn state(y: &mut Ym2612) -> Vec<u8> {
        y.flush();
        let mut w = StateWriter::new();
        y.save(&mut w);
        w.buf
    }

    fn load(bytes: &[u8]) -> Ym2612 {
        let mut y = Ym2612::new();
        let mut r = StateReader::new(bytes);
        y.load(&mut r);
        assert!(!r.bad && r.at_end());
        y
    }

    /// The operator in turn `i` (OP1, OP3, OP2, OP4) of channel `c`.
    fn level(y: &mut Ym2612, c: usize, i: usize) -> u16 {
        y.flush();
        y.ch[c].ops[i].level
    }

    /// Channel `c`, one of the first three: algorithm 7, only OP4 audible,
    /// at full level, A4 ~ 440 Hz.
    fn sine(y: &mut Ym2612, c: u16) {
        set(y, 0xb0 + c, 0x07);
        for op in [0, 4, 8, 12] {
            set(y, 0x30 + op + c, 0x01);
            set(y, 0x40 + op + c, if op == 12 { 0 } else { 0x7f });
            set(y, 0x50 + op + c, 0x1f);
        }
        // Block 4, fnum 0x43A: f = fnum * rate * 2^(block-1) / 2^20.
        set(y, 0xa4 + c, 0x24);
        set(y, 0xa0 + c, 0x3a);
    }

    /// Ends samples that are each played turn by turn: always due, a channel
    /// has no stretches and never rests.
    fn run_by_turns(y: &mut Ym2612, count: u32) {
        for _ in 0..count {
            y.due = 0x3f;
            y.run(1);
            y.flush();
        }
    }

    /// Random accesses: how many cycles after the last one each comes, its
    /// port and what it writes there, `None` for a read.
    struct Accesses {
        seed: u32,
        data: Option<(u32, u8, u8)>,
        /// The longest pause, as a power of two.
        pause: u32,
    }

    impl Accesses {
        fn new(seed: u32, pause: u32) -> Self {
            let data = None;
            Self { seed, data, pause }
        }

        fn random(&mut self) -> u32 {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 17;
            self.seed ^= self.seed << 5;
            self.seed
        }
    }

    impl Iterator for Accesses {
        type Item = (u32, u8, Option<u8>);

        fn next(&mut self) -> Option<Self::Item> {
            if let Some((after, port, v)) = self.data.take() {
                return Some((after, port, Some(v)));
            }
            let [kind, reg, value, after] = self.random().to_le_bytes();
            let [part, wait, to, near] = self.random().to_le_bytes();
            let pause = match wait % 8 {
                0 => 1 + (u32::from(after) << (self.pause - 8) >> (to % 8)),
                1..=3 => 1 + u32::from(after % 8),
                _ => 32 + u32::from(after % 64),
            };
            let (reg, value) = match kind % 32 {
                0..=7 => (
                    0x28,
                    value & if to % 4 == 0 { 0xf7 } else { 7 } | after & 0xf0,
                ),
                8 => (0x22, value & 15),
                9 => (0x24 + reg % 3, value | 0xf0),
                10 => (0x27, value),
                11..=13 => (0x2a, value),
                14 if reg % 2 == 0 => (0x2b, value),
                // Now and then the DAC gets all slots.
                14 => (0x2c, value & if to % 4 == 0 { 0x28 } else { 8 }),
                15..=20 => (0xa0 + reg % 0x17, value),
                21 | 22 => (0x40 + reg % 16, value & 0x1f),
                23 => (0x50 + reg % 16, value | 0x10),
                24 => (0x90 + reg % 16, value),
                25 => return Some((pause, reg & 3 & to, None)),
                _ => (0x30 + reg % 0x70, value),
            };
            // Now and then the data goes to the other part's port, or comes
            // before the chip has taken up the address before.
            let first = if reg < 0x30 { 0 } else { part & 2 };
            let port = if near % 16 == 0 { part & 2 } else { first } | 1;
            self.data = Some((1 + u32::from(near >> 4) % 4, port, value));
            Some((pause, first, Some(reg)))
        }
    }

    /// A chip, the cycle that its accesses have come to and what they read.
    struct Player {
        y: Ym2612,
        at: u32,
        reads: Vec<u8>,
    }

    impl Player {
        fn new(y: Ym2612) -> Self {
            let reads = Vec::new();
            Self { y, at: 0, reads }
        }

        fn wait(&mut self, cycles: u32) {
            self.at += cycles;
            self.y.run(self.at / CYCLES);
            self.at %= CYCLES;
        }

        fn play(&mut self, (after, port, value): (u32, u8, Option<u8>)) {
            self.wait(after);
            match value {
                Some(v) => self.y.write(self.at, port, v),
                None => self.reads.push(self.y.read(self.at, port)),
            }
        }

        fn sound(&mut self) -> &[(i32, i32)] {
            self.y.flush();
            &self.y.out
        }
    }

    #[test]
    fn folded_tables_give_the_rom_lookups() {
        // The chip's log-sine and exponential ROMs, read as it reads them:
        // a quarter wave, mirrored and negated, then the exponential of the
        // total attenuation's fraction shifted right by its whole part.
        let (mut logsin, mut exp) = ([0u32; 256], [0u32; 256]);
        for i in 0..256 {
            let s = (((i as f64) + 0.5) / 256.0 * std::f64::consts::FRAC_PI_2).sin();
            logsin[i] = (-s.log2() * 256.0).round() as u32;
            let m = ((1u32 << 16) as f64 / 2f64.powf((i + 1) as f64 / 256.0)).floor() as u32;
            exp[i] = (((m >> 4) + 1) >> 1) << 2;
        }
        // Every phase, and every attenuation either chip passes (the
        // YM2612's reach 0x873, the YM2413's less).
        for phase in 0..0x400u32 {
            let q = if phase & 0x100 != 0 {
                255 - (phase & 0xff)
            } else {
                phase & 0xff
            };
            for att in 0..0x1000u32 {
                let total = logsin[q as usize] + (att << 2);
                let level = if total >= 0xd00 {
                    0
                } else {
                    (exp[(total & 0xff) as usize] >> (total >> 8)) as i32
                };
                let want = if phase & 0x200 != 0 { -level } else { level };
                let t = tables();
                let out = Ym2612::op_out_with(t, phase, att);
                assert_eq!(out, want, "phase {phase:#x} att {att:#x}");
                let entry = usize::from(t.sin[phase as usize]);
                assert_eq!(i32::from(t.level(att as u16)[entry]), want);
            }
        }
    }

    #[test]
    fn random_accesses_sound_like_the_die_read_chip() {
        let hash = |bytes: &mut dyn Iterator<Item = u8>| {
            bytes.fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
            })
        };
        let mut p = Player::new(Ym2612::new());
        for access in Accesses::new(0x26a5_12c9, 12).take(100_000) {
            p.play(access);
        }
        let sound = p.sound().iter().flat_map(|&(l, r)| [l, r]);
        let sound = hash(&mut sound.flat_map(i32::to_le_bytes));
        // What Nuked OPN2 (as a YM2612) puts out and reads for the same.
        let reads = hash(&mut p.reads.into_iter());
        assert_eq!(
            (sound, reads),
            (0xb186_12d1_db44_8f7a, 0x9868_78cc_6cec_3053)
        );
    }

    #[test]
    fn a_stretch_sounds_like_its_samples_turn_by_turn() {
        let mut fast = Player::new(Ym2612::new());
        let mut slow = Player::new(Ym2612::new());
        for access in Accesses::new(0x51ed_270b, 15).take(30_000) {
            fast.play(access);
            let (after, port, value) = access;
            run_by_turns(&mut slow.y, (slow.at + after) / CYCLES);
            slow.at = (slow.at + after) % CYCLES;
            slow.play((0, port, value));
        }
        assert!(fast.sound() == slow.sound());
        assert_eq!(fast.reads, slow.reads);
        assert!(fast.y.out.len() > 100_000);
    }

    #[test]
    fn a_stretch_can_be_cut_and_saved_anywhere() {
        let mut whole = Player::new(Ym2612::new());
        let mut cut = Player::new(Ym2612::new());
        for (i, access) in Accesses::new(0x3b63_a4e7, 14).take(30_000).enumerate() {
            whole.play(access);
            let (after, port, value) = access;
            let first = after * (i as u32 % 5) / 4;
            cut.wait(first);
            if i % 3 == 0 {
                let bytes = state(&mut cut.y);
                let out = std::mem::take(&mut cut.y.out);
                cut.y = load(&bytes);
                cut.y.out = out;
            } else {
                cut.y.flush();
            }
            cut.play((after - first, port, value));
        }
        assert!(whole.sound() == cut.sound());
        assert_eq!(whole.reads, cut.reads);
        assert_eq!(state(&mut whole.y), state(&mut cut.y));
    }

    #[test]
    fn a_note_can_be_cut_at_its_last_samples() {
        // With SSG-EG, a release ends in the middle of what is still heard.
        // The channel rests once its last sum is out: a sample later, or two
        // for channels 2, 4 and 6. One of the two notes ends below 0.
        for (c, length) in [(0, 10), (0, 70), (1, 10), (1, 70)] {
            let play = |cut: u32| {
                let mut y = Ym2612::new();
                sine(&mut y, c);
                for (reg, v) in [(0x9c, 0x08), (0x8c, 0x0f)] {
                    set(&mut y, reg + c, v);
                }
                set(&mut y, 0x28, 0x80 | c as u8);
                y.run(length);
                set(&mut y, 0x28, c as u8);
                y.run(cut);
                y.flush();
                y.run(100 - cut);
                (state(&mut y), std::mem::take(&mut y.out))
            };
            let whole = play(0);
            for cut in 1..100 {
                assert!(whole == play(cut), "channel {c}, {length}: cut at {cut}");
            }
        }
    }

    #[test]
    fn ssg_eg_can_be_turned_off_and_on_at_any_time() {
        let play = |run: fn(&mut Ym2612, u32), mode: u8, wait: u32, key: u8| {
            let mut y = Ym2612::new();
            sine(&mut y, 0);
            // OP4's envelope, the only one keyed, takes about 60 samples to
            // its peak and 48 from there half way down.
            for (reg, v) in [
                (0x5c, 0x1c),
                (0x6c, 0x1f),
                (0x8c, 0xff),
                (0x9c, mode),
                (0x28, 0x80),
            ] {
                set(&mut y, reg, v);
            }
            run(&mut y, wait);
            y.write(0, 0, 0x28);
            y.write(1, 1, key);
            // The next sample takes up the key, and after OP4's turn the 0.
            run(&mut y, 1);
            y.write(8, 0, 0x9c);
            y.write(9, 1, 0);
            run(&mut y, 3);
            y.write(0, 1, 8);
            run(&mut y, 100);
            y.flush();
            y.out
        };
        for mode in 8..16 {
            for wait in 0..130 {
                for key in [0, 0x80] {
                    let (fast, slow) = (Ym2612::run, run_by_turns);
                    let same = play(fast, mode, wait, key) == play(slow, mode, wait, key);
                    assert!(same, "mode {mode:X} for {wait}, key {key:#x}");
                }
            }
        }
    }

    #[test]
    fn a_status_holds_until_the_change_foretold() {
        let mut random = Accesses::new(0x7e23_5e3f, 8);
        let mut p = Player::new(Ym2612::new());
        let (mut foretold, mut early) = (0, 0);
        for _ in 0..4000 {
            let [reg, value, before, after] = random.random().to_le_bytes();
            let (reg, value) = match reg % 6 {
                0 => (0x24, value | 0xfe),
                1 => (0x25, value),
                2 => (0x26, value | 0xfe),
                3 => (0x2a, value),
                _ => (0x27, value),
            };
            p.play((1 + u32::from(before % 64), 0, Some(reg)));
            p.play((1, 1, Some(value)));
            p.play((1 + u32::from(after % 64), 0, None));
            let v = *p.reads.last().unwrap();
            let change = p.y.status_change(v);
            foretold += u32::from(change.is_some());
            let mut later = p.y.clone();
            let mut at = p.at;
            for cycle in p.at.. {
                if at == CYCLES {
                    later.run(1);
                    at = 0;
                }
                if change == Some(cycle) {
                    // Early where a timer has just started or overflowed.
                    early += u32::from(later.read(at, 0) == v);
                    break;
                }
                if cycle > 80 * CYCLES {
                    break;
                }
                assert_eq!(later.read(at, 0), v, "cycle {cycle}, {change:?}");
                at += 1;
            }
        }
        assert!(
            foretold > 2000 && early < foretold / 10,
            "{early} of {foretold}"
        );
    }

    #[test]
    fn a_damaged_state_only_sounds_wrong() {
        let mut random = Accesses::new(0x1f2e_3d4c, 12);
        for i in 0..300 {
            let bytes: Vec<u8> = (0..4096).map(|_| random.random() as u8).collect();
            let mut y = Ym2612::new();
            let r = &mut StateReader::new(&bytes);
            match i % 3 {
                0 => y.load(r),
                1 => y.load_whole_samples(r),
                _ => y.load_legacy(r),
            }
            let mut p = Player::new(y);
            for access in random.by_ref().take(200) {
                p.play(access);
            }
            p.sound();
        }
    }

    #[test]
    fn data_waits_for_its_turn_and_a_new_address_drops_it() {
        // The registers of OP1 and OP2 (OP3 and OP4) are taken up every 12
        // cycles, a channel's every 6.
        for (reg, data, turn) in [
            (0x40, 1, 12), // channel 1's OP1
            (0x40, 11, 12),
            (0x46, 1, 8), // channel 3's OP3
            (0x46, 8, 20),
            (0xb1, 0, 1), // channel 2
            (0xb1, 1, 7),
        ] {
            for (address, kept) in [(turn - 1, false), (turn, true)] {
                let mut y = Ym2612::new();
                y.write(0, 0, reg);
                y.write(data, 1, 5);
                y.write(address.max(data), 0, 0xb0);
                y.run(2);
                y.flush();
                let taken = match reg {
                    0x40 => y.ch[0].ops[0].tl,
                    0x46 => y.ch[2].ops[1].tl,
                    _ => y.ch[1].alg,
                };
                let kept = kept && address >= data;
                assert_eq!(taken, if kept { 5 } else { 0 }, "{reg:#x} at {data}");
            }
        }
    }

    #[test]
    fn busy_follows_a_write_by_two_cycles_and_lasts_32() {
        let mut p = Player::new(Ym2612::new());
        p.play((5, 1, Some(0)));
        let mut busy = Vec::new();
        for cycle in 5..50 {
            p.play((0, 0, None));
            if p.reads.last() == Some(&0x80) {
                busy.push(cycle);
            }
            // Another write does not prolong it.
            if cycle == 20 {
                p.play((0, 1, Some(0)));
            }
            p.wait(1);
        }
        assert_eq!(busy, Vec::from_iter(7..39));
    }

    #[test]
    fn other_ports_give_the_last_status_until_it_fades() {
        let mut y = Ym2612::new();
        assert_eq!(y.read(0, 1), 0);
        y.write(0, 1, 0);
        assert_eq!(y.read(2, 0), 0x80);
        y.run(2);
        assert_eq!((y.read(0, 2), y.read(0, 3)), (0x80, 0x80));
        y.run(STATUS_FADE / CYCLES - 2);
        assert_eq!((y.read(1, 1), y.read(2, 1)), (0x80, 0));
        assert_eq!((y.read(2, 0), y.read(2, 1)), (0, 0));
    }

    #[test]
    fn timers_count_flag_and_load_in_three_cycles() {
        for (cycle, samples) in [(0, 1), (1, 1), (2, 2), (23, 2)] {
            let mut y = Ym2612::new();
            set(&mut y, 0x24, 0xff);
            set(&mut y, 0x25, 3);
            y.write(0, 0, 0x27);
            y.write(cycle, 1, 5);
            y.run(samples);
            assert_eq!((y.read(2, 0) & 3, y.read(3, 0) & 3), (0, 1));
            // A flag is cleared in the cycle after, and set again by the
            // next overflow.
            y.write(4, 1, 0x15);
            assert_eq!((y.read(5, 0) & 3, y.read(6, 0) & 3), (1, 0));
            y.run(1);
            assert_eq!((y.read(2, 0) & 3, y.read(3, 0) & 3), (0, 1));
        }
    }

    #[test]
    fn a_dac_level_can_come_in_the_middle_of_its_slot() {
        // From $80 (+4) to $7F (-5), in the slot's cycles 4 to 7.
        for (cycle, sum) in [(3, -5), (4, -3), (5, -1), (6, 1), (7, 4), (23, 4)] {
            let mut y = Ym2612::new();
            set(&mut y, 0x2b, 0x80);
            set(&mut y, 0x2a, 0x80);
            y.write(0, 0, 0x2a);
            y.write(cycle, 1, 0x7f);
            assert_eq!(sample(&mut y), (20 + sum, 20 + sum), "cycle {cycle}");
            assert_eq!(sample(&mut y), (15, 15));
        }
    }

    #[test]
    fn a_channel_plays_on_under_the_dac() {
        let mut y = Ym2612::new();
        for (reg, v) in [(0x13e, 1), (0x15e, 0x1f), (0x1a6, 0x24), (0x1a2, 0x3a)] {
            set(&mut y, reg, v);
        }
        set(&mut y, 0x28, 0xf6);
        let mut dac = y.clone();
        set(&mut dac, 0x2b, 0x80);
        y.run(1);
        assert_eq!(samples(&mut dac, 100), [(24, 24); 100]);
        assert_ne!(samples(&mut y, 100), [(24, 24); 100]);
        set(&mut dac, 0x2b, 0);
        y.run(1);
        assert_eq!(samples(&mut dac, 100), samples(&mut y, 100));
    }

    #[test]
    fn a_csm_key_on_blocks_only_channel_3s_keys() {
        // Timer A overflows on every sample with CSM on, so channel 3 is
        // always keyed by it. A note on channel 2 must still start (Bonkers).
        let mut y = Ym2612::new();
        for (r, v) in [(0x5e, 0x1f), (0x24, 0xff), (0x25, 3), (0x27, 0x81)] {
            set(&mut y, r, v);
        }
        set(&mut y, 0x51, 0x1f);
        set(&mut y, 0x28, 0x11);
        y.run(2);
        assert_eq!((level(&mut y, 2, 3), level(&mut y, 1, 0)), (0, 0));
    }

    #[test]
    fn vibrato_keeps_each_channel_3_operators_own_detune() {
        // Channel 3 in its special mode with vibrato (Aladdin): operator 1
        // at block 7, the channel (operator 4) at block 0. The detune of
        // operator 1 follows its own key code.
        let mut y = Ym2612::new();
        for (r, v) in [
            (0x27, 0x40),
            (0xb6, 0xc7),
            (0x32, 0x31),
            (0xad, 0x3c),
            (0xa9, 0x00),
            (0xa6, 0x04),
            (0xa2, 0x00),
            (0x5e, 0x1f),
            (0x28, 0x82),
            (0x22, 0x0f),
        ] {
            set(&mut y, r, v);
        }
        let detune = DT[3][Ym2612::keycode(0x400, 7) as usize];
        assert_ne!(detune, DT[3][Ym2612::keycode(0x400, 0) as usize]);
        let mut steps = 0u32;
        for _ in 0..700 {
            sample(&mut y);
            let pm = LFO_PM[0x40 * 256 + (7 << 5 | usize::from(y.pm_step))];
            steps |= 1 << y.pm_step;
            let base = ((0x800 + i32::from(pm)) as u32 & 0xfff) << 7 >> 2;
            let want = (base + u32::from(detune)) & 0x1ffff;
            assert_eq!(y.incs[2][0], want, "vibrato {pm}");
        }
        assert_eq!(steps, u32::MAX);
    }

    #[test]
    fn a_keyed_sine_has_the_expected_pitch() {
        let mut y = Ym2612::new();
        sine(&mut y, 0);
        set(&mut y, 0x28, 0xf0);
        let rate = 53_693_175 / 7 / 144;
        let sound = samples(&mut y, rate);
        let rises = sound.windows(2).filter(|w| w[0].0 <= 0 && w[1].0 > 0);
        assert_eq!(rises.count(), 439);
        assert!(sound.iter().any(|s| s.0 > 200));
        set(&mut y, 0x8c, 0x0f);
        set(&mut y, 0x28, 0x00);
        y.run(1000);
        assert_eq!(level(&mut y, 0, 3), 0x3ff);
    }

    #[test]
    fn the_dac_has_the_discrete_chips_ladder_effect() {
        let mut y = Ym2612::new();
        assert_eq!(
            sample(&mut y),
            (24, 24),
            "six silent channels sound as +4 each"
        );
        set(&mut y, 0x2b, 0x80);
        // DAC $80 is 9-bit 0, $81 is 2, $7F is -2, $7E is -4.
        for (dac, level) in [(0x80, 4), (0x81, 6), (0x7f, -5), (0x7e, -7)] {
            set(&mut y, 0x2a, dac);
            let sum = 20 + level;
            assert_eq!(sample(&mut y), (sum, sum), "DAC {dac:02X}");
        }
        set(&mut y, 0x1b6, 0x80); // channel 6 to the left only
        assert_eq!(
            sample(&mut y),
            (20 - 7, 20 - 4),
            "the other side carries the sign"
        );
    }

    #[test]
    fn a_test_bit_gives_the_dac_every_slot() {
        // All 24 cycles of a sample put out the level, not one, with the DAC
        // on or off. Combat Cars silences its music with this.
        let mut y = Ym2612::new();
        set(&mut y, 0x2a, 0x7a); // 9-bit -12
        assert_eq!(sample(&mut y), (24, 24));
        set(&mut y, 0x2c, 0x20);
        assert_eq!(sample(&mut y), (24 * -12, 24 * -12));
        set(&mut y, 0x2a, 0x86);
        assert_eq!(sample(&mut y), (24 * 13, 24 * 13));
        samples(&mut y, 9);
        // Channel 1 has its turn before its slot, channel 6 after it.
        for (port, reg, first, then) in [(0, 0xb4, 20, 20), (2, 0xb6, 20, 16)] {
            y.write(0, port, reg);
            y.write(1, port + 1, 0x80); // to the left only
            for on in [first, then] {
                let sum = (24 * 13, on * 13 + 24 - on);
                assert_eq!(sample(&mut y), sum, "{reg:#x}");
            }
        }
        set(&mut y, 0x2c, 0);
        y.run(3);
        assert_eq!(sample(&mut y), (24, 24));
    }

    #[test]
    fn both_data_ports_write_to_the_address_last_given() {
        let mut y = Ym2612::new();
        y.write(0, 2, 0x40);
        y.write(1, 1, 0x33);
        y.run(1);
        assert_eq!(y.ch[3].ops[0].tl, 0x33);
        // But the registers below $30 have the first part's only.
        for (address, data, on) in [(0, 3, false), (2, 1, false), (0, 1, true)] {
            y.write(0, address, 0x2b);
            y.write(0, data, 0x80);
            assert_eq!(y.dac.on, on);
        }
    }

    #[test]
    fn tremolo_holds_at_its_deepest_while_the_lfo_is_off() {
        let peak = |tremolo: bool| {
            let mut y = Ym2612::new();
            sine(&mut y, 0);
            if tremolo {
                set(&mut y, 0x6c, 0x80); // OP4 AM enable
                set(&mut y, 0xb4, 0xf0); // L+R, AMS=3 (11.8 dB)
            }
            set(&mut y, 0x28, 0xf0);
            samples(&mut y, 200).iter().map(|s| s.0 - 24).max().unwrap()
        };
        assert_eq!((peak(false), peak(true)), (255, 65));
    }

    #[test]
    fn an_ssg_eg_sawtooth_starts_again_half_way() {
        let mut y = Ym2612::new();
        sine(&mut y, 0);
        set(&mut y, 0x6c, 0x18); // fast DR
        set(&mut y, 0x8c, 0xff); // SL=15
        set(&mut y, 0x9c, 0x08); // SSG-EG loop down
        set(&mut y, 0x28, 0xf0);
        let levels: Vec<_> = (0..4000)
            .map(|_| {
                y.run(1);
                level(&mut y, 0, 3)
            })
            .collect();
        let loops = levels.windows(2).filter(|w| w[0] >= 0x200 && w[1] == 0);
        assert!(loops.count() > 3 && *levels.iter().max().unwrap() < 0x220);
    }

    #[test]
    fn reset_plays_what_has_ended_and_clears_the_rest() {
        let mut y = Ym2612::new();
        sine(&mut y, 0);
        set(&mut y, 0x28, 0xf0);
        set(&mut y, 0x2a, 0);
        y.flush();
        y.out.clear();
        y.run(20);
        y.reset();
        assert_eq!(y.out.len(), 20);
        assert_eq!(state(&mut y), state(&mut Ym2612::new()));
    }

    #[test]
    fn states_of_earlier_versions_play_on() {
        let mut y = Ym2612::new();
        sine(&mut y, 0);
        set(&mut y, 0x44, 0x20); // OP3 heard as well
        set(&mut y, 0xb0, 0x3c); // algorithm 4 with feedback
        set(&mut y, 0x2a, 0x34);
        set(&mut y, 0x28, 0xf0);
        y.run(1000);
        y.flush();
        for version in [15, 19] {
            let mut w = StateWriter::new();
            y.save_old(&mut w, version);
            let mut z = Ym2612::new();
            let r = &mut StateReader::new(&w.buf);
            if version < 16 {
                z.load_legacy(r);
            } else {
                z.load_whole_samples(r);
            }
            assert!(!r.bad && r.at_end());
            // All but the last two sums, which are not in there.
            assert_eq!(z.dac, y.dac);
            samples(&mut z, 2);
            let mut y = y.clone();
            samples(&mut y, 2);
            assert_eq!(samples(&mut z, 2000), samples(&mut y, 2000));
            for chip in [&mut z, &mut y] {
                set(chip, 0x28, 0);
            }
            assert_eq!(samples(&mut z, 2000), samples(&mut y, 2000));
        }
    }
}
