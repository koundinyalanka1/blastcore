//! Yamaha YM2612 (OPN2) FM synthesizer: 6 channels x 4 operators, envelope
//! generator, SSG-EG, LFO (AM/PM), timers A/B, channel 3 special and CSM
//! modes, and DAC.
#![allow(clippy::needless_range_loop)]

use crate::state::{StateReader, StateWriter};
use std::sync::OnceLock;

/// The operator output tables: the chip's log-sine and exponential ROMs,
/// folded into one lookup each.
pub(super) struct Tables {
    /// The log-sine attenuation (4.8 fixed point) of each of the wave's
    /// 1,024 phases, shifted left one, with the sine's sign in bit 0.
    sin: [u16; 1024],
    /// The output level of each total attenuation below 0xd00 (4.8 fixed
    /// point), shifted left one with a sign in bit 0 as `sin` has it: the
    /// exponential ROM's value shifted right by the whole part, and negated
    /// for odd entries. The last entry is the silent saturation value.
    pow: [i16; 0x1a01],
}

/// Hardware first-quarter LFO PM table (7 fnum bits x 8 depths x 8 steps).
const LFO_PM_BASE: [[u8; 8]; 56] = [
    // fnum bit 4
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1],
    // fnum bit 5
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 1, 1, 2, 2, 2, 3],
    // fnum bit 6
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 1],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 1, 1, 2, 2, 2, 3],
    [0, 0, 2, 3, 4, 4, 5, 6],
    // fnum bit 7
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, 1],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1, 1, 2],
    [0, 0, 1, 1, 2, 2, 2, 3],
    [0, 0, 2, 3, 4, 4, 5, 6],
    [0, 0, 4, 6, 8, 8, 10, 12],
    // fnum bit 8
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2, 3, 3],
    [0, 0, 1, 2, 2, 2, 3, 4],
    [0, 0, 2, 3, 4, 4, 5, 6],
    [0, 0, 4, 6, 8, 8, 10, 12],
    [0, 0, 8, 12, 16, 16, 20, 24],
    // fnum bit 9
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 2, 2, 2, 2],
    [0, 0, 0, 2, 2, 2, 4, 4],
    [0, 0, 2, 2, 4, 4, 6, 6],
    [0, 0, 2, 4, 4, 4, 6, 8],
    [0, 0, 4, 6, 8, 8, 10, 12],
    [0, 0, 8, 12, 16, 16, 20, 24],
    [0, 0, 16, 24, 32, 32, 40, 48],
    // fnum bit 10
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 4, 4, 4, 4],
    [0, 0, 0, 4, 4, 4, 8, 8],
    [0, 0, 4, 4, 8, 8, 12, 12],
    [0, 0, 4, 8, 8, 8, 12, 16],
    [0, 0, 8, 12, 16, 16, 20, 24],
    [0, 0, 16, 24, 32, 32, 40, 48],
    [0, 0, 32, 48, 64, 64, 80, 96],
];

/// All 128 frequency patterns, eight depths and 32 steps. Each pattern
/// adds one bit's contribution to the pattern without that bit. Generate
/// all four quadrants at compile time, with no per-load heap table.
static LFO_PM: [i16; 128 * 8 * 32] = {
    let mut pm = [0; 128 * 8 * 32];
    let mut fnum = 1usize;
    while fnum < 128 {
        let bit = fnum.trailing_zeros() as usize;
        let prev = (fnum & (fnum - 1)) * 256;
        let mut depth = 0;
        while depth < 8 {
            let base = fnum * 256 + depth * 32;
            let mut step = 0;
            while step < 8 {
                let v = pm[prev + depth * 32 + step] + LFO_PM_BASE[bit * 8 + depth][step] as i16;
                pm[base + step] = v;
                pm[base + 15 - step] = v;
                pm[base + 16 + step] = -v;
                pm[base + 31 - step] = -v;
                step += 1;
            }
            depth += 1;
        }
        fnum += 1;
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
        let mut t = Tables {
            sin: [0; 1024],
            pow: [0; 0x1a01],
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
        for (x, pow) in t.pow.iter_mut().enumerate() {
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

const EG_PATTERN: [[u8; 8]; 4] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
];
const EG_FAST: [[u8; 8]; 4] = [
    [1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 2, 1, 1, 1, 2],
    [1, 2, 1, 2, 1, 2, 1, 2],
    [1, 2, 2, 2, 1, 2, 2, 2],
];
const LFO_PERIOD: [u8; 8] = [108, 77, 71, 67, 62, 44, 8, 5];
const AM_SHIFT: [u8; 4] = [8, 3, 1, 0];
const CARRIER_MASK: i32 = !0x1f;

// Accumulate L + 65536 * R. Six 9-bit DAC values with ladder offsets
// fit comfortably in a signed halfword on each side.
const BOTH: i32 = 1 + (1 << 16);

#[inline(always)]
fn ladder(out: i32, pan: i32) -> i32 {
    let o = out.clamp(-8192, 8191) >> 5;
    // The discrete chip always drives +4 or -4 on both sides. On
    // enabled sides the total is o + 4 for o >= 0 and o - 3 otherwise.
    let negative = i32::from(o < 0);
    (4 - 8 * negative) * BOTH + (o + negative) * pan
}

#[inline(always)]
fn stereo(sum: i32) -> (i32, i32) {
    // Subtract the signed low half before shifting. A negative left
    // sample borrowed one from the high half of the packed sum.
    let left = i32::from(sum as i16);
    (left, (sum - left) >> 16)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Eg {
    Attack = 0,
    Decay = 1,
    Sustain = 2,
    Release = 3,
    #[default]
    Off = 4,
}

impl Eg {
    fn active(self) -> bool {
        matches!(self, Self::Attack | Self::Decay | Self::Sustain)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Op {
    dt: u8,
    mul: u8,
    tl: u8,
    ks: u8,
    ar: u8,
    am: bool,
    dr: u8,
    sr: u8,
    sl: u8,
    rr: u8,
    ssg: u8,
    ssgn: u8,
    att: u16,
    eg: Eg,
    key: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Ch {
    fnum: u16,
    block: u8,
    alg: u8,
    fb: u8,
    /// Left gain in bit 0 and right gain in bit 16, from register B4.
    pan: i32,
    ams: u8,
    pms: u8,
    ops: [Op; 4],
    // Kept together like the four increments, so the sample loop can
    // advance a whole channel with one vector add. Only the low 20
    // bits are hardware state. The sine lookup selects bits 10..19
    // after modulation and save() discards the extra carry bits.
    phases: [u32; 4],
    fb_out: [i32; 2],
    mem_value: i32,
    // Derived from the envelopes and registers, never serialized. Tremolo
    // only increases attenuation, so even a keyed channel can be silent.
    levels: [u16; 4],
    // Held tremolo contribution for this channel and the attenuations
    // sampled by the four operators. Derived, like levels.
    am: u16,
    active_levels: [u16; 4],
    silent: bool,
    running: bool,
    // All four envelope periods are powers of two. Once a tick has
    // checked transitions, the fastest operator bounds the next tick
    // that can change anything. Zero forces a fresh check.
    eg_mask: u32,
}

impl Ch {
    fn refresh_am(&mut self, wave: u8) {
        self.am = u16::from(wave) >> AM_SHIFT[self.ams as usize & 3];
        self.refresh_active();
    }

    fn refresh_active(&mut self) {
        self.active_levels = self.levels;
        if self.am != 0 {
            for (level, op) in self.active_levels.iter_mut().zip(&self.ops) {
                if op.am {
                    *level += self.am;
                }
            }
        }
    }

    fn refresh_levels(&mut self) {
        self.levels = self.ops.map(|o| o.att + (u16::from(o.tl) << 3));
        if self.ops.iter().any(|o| o.ssg & 8 != 0) {
            for (o, level) in self.ops.iter().zip(&mut self.levels) {
                if o.ssg & 8 != 0 && o.eg.active() && (o.ssgn ^ (o.ssg & 4)) != 0 {
                    *level = (0x200u16.wrapping_sub(o.att) & 0x3ff) + (u16::from(o.tl) << 3);
                }
            }
        }
        self.refresh_active();
        self.silent = self.levels.iter().all(|&att| att >= 0x340);
        self.running = self.ops.iter().any(|o| o.eg != Eg::Off);
        self.eg_mask = if self.running { 0 } else { u32::MAX };
    }
}

#[derive(Clone, Debug)]
pub struct Ym2612 {
    ch: [Ch; 6],
    regs: [[u8; 256]; 2],
    /// Single shared 9-bit address latch (bit 8 selects bank 1).
    addr: u16,
    /// Shared chip-wide FNUM/BLK high-byte latch (`$A4-$A6`).
    fn_h: u8,
    ch3_fnum: [u16; 3],
    ch3_block: [u8; 3],
    ch3_latch: u8,
    key_csm: u8,
    mode: u8,
    lfo_on: bool,
    lfo_freq: u8,
    lfo_cnt: u8,
    lfo_step: u8,
    ta: u16,
    tb: u8,
    ta_cnt: u16,
    tb_cnt: u16,
    tb_div: u8,
    status: u8,
    eg_cnt: u32,
    eg_div: u8,
    dac: u8,
    dac_on: bool,
    /// Each operator's phase increment without LFO vibrato, as the
    /// registers give it. Refreshed on writes, reset and state load.
    incs: [[u32; 4]; 6],
    /// Each operator's key code, worked out with `incs`. Not saved.
    kcs: [[u8; 4]; 6],
    /// Each operator's envelope rate in attack, decay, sustain and release
    /// (`Eg` order), from its rate registers and key code; worked out
    /// with `incs`. Not saved.
    rates: [[[u8; 4]; 4]; 6],
    /// The channels (bits 0 to 5) whose `incs`, `kcs` and `rates` are to be
    /// worked out again.
    freq_stale: u8,
    /// Whether any operator has SSG-EG on, worked out with `incs`. Not
    /// saved.
    ssg_on: bool,
    /// Increments for the current vibrato step, including the base
    /// increments for unmodulated channels. All are derived, never saved.
    active_incs: [[u32; 4]; 6],
    pm_step: u8,
    am_wave: u8,
    sampled_step: u8,
}

impl Default for Ym2612 {
    fn default() -> Self {
        Self::new()
    }
}

impl Ym2612 {
    pub fn new() -> Self {
        let mut y = Self {
            ch: [Ch::default(); 6],
            regs: [[0; 256]; 2],
            addr: 0,
            fn_h: 0,
            ch3_fnum: [0; 3],
            ch3_block: [0; 3],
            ch3_latch: 0,
            key_csm: 0,
            mode: 0,
            lfo_on: false,
            lfo_freq: 0,
            lfo_cnt: 0,
            lfo_step: 0,
            ta: 0,
            tb: 0,
            ta_cnt: 1024,
            tb_cnt: 256,
            tb_div: 0,
            status: 0,
            eg_cnt: 0,
            eg_div: 0,
            dac: 0x80,
            dac_on: false,
            incs: [[0; 4]; 6],
            kcs: [[0; 4]; 6],
            rates: [[[0; 4]; 4]; 6],
            freq_stale: 0x3f,
            ssg_on: false,
            active_incs: [[0; 4]; 6],
            pm_step: 0,
            am_wave: 126,
            sampled_step: 0,
        };
        y.reset();
        y
    }

    pub fn reset(&mut self) {
        self.freq_stale = 0x3f;
        self.regs = [[0; 256]; 2];
        self.addr = 0;
        self.fn_h = 0;
        self.ch3_fnum = [0; 3];
        self.ch3_block = [0; 3];
        self.ch3_latch = 0;
        self.key_csm = 0;
        self.mode = 0;
        self.lfo_on = false;
        self.lfo_freq = 0;
        self.lfo_cnt = 0;
        self.lfo_step = 0;
        self.am_wave = 126;
        self.sampled_step = 0;
        self.pm_step = 0;
        self.ta = 0;
        self.tb = 0;
        self.ta_cnt = 1024;
        self.tb_cnt = 256;
        self.tb_div = 0;
        self.status = 0;
        self.eg_cnt = 0;
        self.eg_div = 0;
        self.dac = 0x80;
        self.dac_on = false;
        self.regs[0][0x2a] = 0x80;
        for c in self.ch.iter_mut() {
            *c = Ch {
                pan: BOTH,
                ..Ch::default()
            };
            for o in c.ops.iter_mut() {
                o.att = 0x3ff;
                o.eg = Eg::Off;
            }
            c.refresh_levels();
        }
        for part in 0..2 {
            for r in 0xb4..0xb7 {
                self.regs[part][r] = 0xc0;
            }
        }
    }

    pub fn status(&self) -> u8 {
        self.status
    }

    /// Port 0..3 as on the 68000/Z80 bus (A0/A1).
    pub fn write(&mut self, port: u8, v: u8) {
        match port & 3 {
            0 => self.addr = v as u16,
            2 => self.addr = 0x100 | v as u16,
            _ => {
                // Both data ports (1 and 3) write to the single shared 9-bit address latch.
                let part = (self.addr >> 8) as usize;
                let r = self.addr as u8;
                if part == 1 && r < 0x30 {
                    return;
                }
                self.regs[part][r as usize] = v;
                self.apply(part, r, v);
            }
        }
    }

    /// The sample, counting the next one as 0, in which a timer next sets
    /// its status flag (it shows from the sample after); `None` while
    /// neither can.
    pub fn samples_to_flag(&self) -> Option<u32> {
        let a = (self.mode & 5 == 5 && self.status & 1 == 0).then(|| u32::from(self.ta_cnt) - 1);
        let b = (self.mode & 0xa == 0xa && self.status & 2 == 0)
            .then(|| 15 - u32::from(self.tb_div) + (u32::from(self.tb_cnt) - 1) * 16);
        match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn apply(&mut self, part: usize, r: u8, v: u8) {
        // A channel's phase increments and key codes follow its DT/MUL,
        // F-numbers and blocks, and for channel 3 the CH3 mode and its
        // special F-numbers; its envelope rates follow the key codes, KS and
        // the four rates; `ssg_on` follows SSG-EG. Drivers write $27 for the
        // timers every few samples: only the CH3 mode bits count.
        let c = (r & 3) as usize;
        match r {
            0x27 if (self.mode ^ v) & 0xc0 != 0 => self.freq_stale |= 1 << 2,
            0xa8..=0xaf if part == 0 => self.freq_stale |= 1 << 2,
            0x30..=0x3f | 0x50..=0xaf if c != 3 => self.freq_stale |= 1 << (c + part * 3),
            _ => {}
        }
        match r {
            0x22 => {
                self.lfo_on = v & 8 != 0;
                self.lfo_freq = v & 7;
                if !self.lfo_on {
                    self.lfo_step = 0;
                    self.lfo_cnt = 0;
                }
            }
            0x24 => self.ta = (self.ta & 3) | (v as u16) << 2,
            0x25 => self.ta = (self.ta & 0x3fc) | (v & 3) as u16,
            0x26 => self.tb = v,
            0x27 => {
                let old = self.mode;
                if (old ^ v) & 0xc0 != 0 && (v & 0xc0) != 0x80 && self.key_csm != 0 {
                    for s in 0..4 {
                        self.key_off_csm(s);
                    }
                    self.ch[2].refresh_levels();
                    self.key_csm = 0;
                }
                if v & 1 != 0 && old & 1 == 0 {
                    self.ta_cnt = 1024 - self.ta;
                }
                if v & 2 != 0 && old & 2 == 0 {
                    self.tb_cnt = 256 - self.tb as u16;
                    self.tb_div = 0;
                }
                if v & 0x10 != 0 {
                    self.status &= !1;
                }
                if v & 0x20 != 0 {
                    self.status &= !2;
                }
                self.mode = v & 0xcf;
            }
            0x28 => {
                let c = match v & 7 {
                    n @ 0..=2 => n as usize,
                    n @ 4..=6 => n as usize - 1,
                    _ => return,
                };
                // Key bits 4..7 = OP1..OP4; ops are stored in register order 1,3,2,4.
                for (bit, slot) in [(4, 0), (5, 2), (6, 1), (7, 3)] {
                    self.key(c, slot, v & (1 << bit) != 0);
                }
                self.ch[c].refresh_levels();
            }
            0x2a => self.dac = v,
            0x2b => self.dac_on = v & 0x80 != 0,
            0x30..=0x9f => {
                let c = (r & 3) as usize;
                if c == 3 {
                    return;
                }
                let o = &mut self.ch[c + part * 3].ops[((r >> 2) & 3) as usize];
                match r & 0xf0 {
                    0x30 => {
                        o.dt = (v >> 4) & 7;
                        o.mul = v & 15;
                    }
                    0x40 => o.tl = v & 0x7f,
                    0x50 => {
                        o.ks = v >> 6;
                        o.ar = v & 0x1f;
                    }
                    0x60 => {
                        o.am = v & 0x80 != 0;
                        o.dr = v & 0x1f;
                    }
                    0x70 => o.sr = v & 0x1f,
                    0x80 => {
                        o.sl = v >> 4;
                        o.rr = v & 15;
                        let sl = Self::sl_level(o.sl);
                        if o.eg == Eg::Decay && o.att >= sl {
                            o.eg = Eg::Sustain;
                        }
                    }
                    _ => o.ssg = v & 15,
                }
                if r & 0xf0 == 0x60 {
                    self.ch[c + part * 3].refresh_active();
                }
                if matches!(r & 0xf0, 0x40 | 0x90) {
                    self.ch[c + part * 3].refresh_levels();
                }
            }
            0xa0..=0xb6 => {
                let c = (r & 3) as usize;
                if c == 3 {
                    return;
                }
                let ch = &mut self.ch[c + part * 3];
                match r & 0xfc {
                    0xa0 => {
                        ch.fnum = ((self.fn_h & 7) as u16) << 8 | v as u16;
                        ch.block = (self.fn_h >> 3) & 7;
                    }
                    0xa4 => self.fn_h = v & 0x3f,
                    0xa8 if part == 0 => {
                        self.ch3_fnum[c] = ((self.ch3_latch & 7) as u16) << 8 | v as u16;
                        self.ch3_block[c] = (self.ch3_latch >> 3) & 7;
                    }
                    0xac if part == 0 => self.ch3_latch = v & 0x3f,
                    0xb0 => {
                        ch.fb = (v >> 3) & 7;
                        ch.alg = v & 7;
                    }
                    0xb4 => {
                        ch.pan = i32::from(v >> 7) | (i32::from(v >> 6 & 1) << 16);
                        ch.ams = (v >> 4) & 3;
                        ch.refresh_am(self.am_wave);
                        if ch.pms != v & 7 {
                            ch.pms = v & 7;
                            self.freq_stale |= 1 << (c + part * 3);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn sl_level(sl: u8) -> u16 {
        if sl == 15 { 0x3e0 } else { (sl as u16) << 5 }
    }

    fn start_attack(o: &mut Op, kc: u8) {
        let rate = Self::rate(o.ar, kc, o.ks);
        if rate >= 62 {
            o.att = 0;
            o.eg = if o.sl == 0 { Eg::Sustain } else { Eg::Decay };
        } else if o.att == 0 {
            o.eg = if o.sl == 0 { Eg::Sustain } else { Eg::Decay };
        } else {
            o.eg = Eg::Attack;
        }
    }

    fn enter_release(o: &mut Op) {
        if o.eg.active() {
            o.eg = Eg::Release;
            if o.ssg & 8 != 0 {
                if o.ssgn ^ (o.ssg & 4) != 0 {
                    o.att = 0x200u16.wrapping_sub(o.att) & 0x3ff;
                }
                if o.att >= 0x200 {
                    o.att = 0x3ff;
                    o.eg = Eg::Off;
                }
            }
        }
    }

    fn key(&mut self, c: usize, slot: usize, on: bool) {
        let (fnum, block) = self.op_freq(c, slot);
        let kc = Self::keycode(fnum, block);
        let csm = c == 2 && self.key_csm != 0;
        let o = &mut self.ch[c].ops[slot];
        if on {
            if !o.key && !csm {
                self.ch[c].phases[slot] = 0;
                o.ssgn = 0;
                Self::start_attack(o, kc);
            }
        } else if o.key && !csm {
            Self::enter_release(o);
        }
        o.key = on;
    }

    fn key_on_csm(&mut self, slot: usize) {
        let (fnum, block) = self.op_freq(2, slot);
        let kc = Self::keycode(fnum, block);
        let o = &mut self.ch[2].ops[slot];
        if !o.key && self.key_csm == 0 {
            self.ch[2].phases[slot] = 0;
            o.ssgn = 0;
            Self::start_attack(o, kc);
        }
    }

    fn key_off_csm(&mut self, slot: usize) {
        let o = &mut self.ch[2].ops[slot];
        if !o.key {
            Self::enter_release(o);
        }
    }

    fn op_freq(&self, c: usize, slot: usize) -> (u16, u8) {
        if c == 2 && self.mode & 0xc0 != 0 && slot != 3 {
            // Special mode: OP1 <- A9/AD, OP2 <- AA/AE, OP3 <- A8/AC.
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

    /// The increment repeats every eight eligible ticks. All rates
    /// use the same tick divider within a group of four.
    fn eg_inc(eg_cnt: u32, rate: u8) -> u16 {
        static STEPS: [[u8; 8]; 64] = {
            let mut table = [[0; 8]; 64];
            let mut r = 2;
            while r < 64 {
                let mut i = 0;
                while i < 8 {
                    table[r][i] = match r {
                        2..=47 => EG_PATTERN[r & 3][i],
                        48..=59 => EG_FAST[r & 3][i] << ((r - 48) / 4),
                        _ => 8,
                    };
                    i += 1;
                }
                r += 1;
            }
            table
        };
        let shift = 11u32.saturating_sub(u32::from(rate >> 2));
        if eg_cnt & ((1 << shift) - 1) == 0 {
            STEPS[(rate & 63) as usize][((eg_cnt >> shift) & 7) as usize] as u16
        } else {
            0
        }
    }

    fn update_ssg_eg(&mut self) {
        for c in 0..6 {
            for s in 0..4 {
                let o = &self.ch[c].ops[s];
                if o.ssg & 8 == 0 || o.att < 0x200 || !o.eg.active() {
                    continue;
                }
                let kc = self.kcs[c][s];
                let o = &mut self.ch[c].ops[s];
                if o.ssg & 1 != 0 {
                    // Hold mode
                    if o.ssg & 2 != 0 {
                        o.ssgn = 4;
                    }
                    if o.eg != Eg::Attack && (o.ssgn ^ (o.ssg & 4)) == 0 {
                        o.att = 0x3ff;
                    }
                } else {
                    // Loop mode
                    if o.ssg & 2 != 0 {
                        o.ssgn ^= 4;
                    } else {
                        self.ch[c].phases[s] = 0;
                    }
                    if o.eg != Eg::Attack {
                        Self::start_attack(o, kc);
                    }
                }
                self.ch[c].refresh_levels();
            }
        }
    }

    fn update_eg(&mut self) {
        for c in 0..6 {
            if self.eg_cnt & self.ch[c].eg_mask != 0 {
                continue;
            }
            let mut changed = false;
            let mut fastest = 0u8;
            for s in 0..4 {
                let o = &mut self.ch[c].ops[s];
                if o.eg == Eg::Off {
                    continue;
                }
                let r = self.rates[c][s][o.eg as usize & 3];
                let phase = o.eg;
                let inc = Self::eg_inc(self.eg_cnt, r);
                changed |= inc != 0;
                // Levels never pass 0x3ff, so a step of 0 leaves the level
                // as it is: only a change of phase can follow.
                match o.eg {
                    Eg::Attack => {
                        // Hardware blocks attack once inside Attack if AR+KSR >= 62.
                        if r < 62 && inc > 0 {
                            let a = o.att as i32;
                            o.att = (a + ((!a * inc as i32) >> 4)).max(0) as u16;
                        }
                        if o.att == 0 {
                            o.eg = if o.sl == 0 { Eg::Sustain } else { Eg::Decay };
                        }
                    }
                    Eg::Decay => {
                        if inc > 0 {
                            Self::eg_step(o, inc);
                        }
                        if o.att >= Self::sl_level(o.sl) {
                            o.eg = Eg::Sustain;
                        }
                    }
                    Eg::Sustain => {
                        if inc > 0 {
                            Self::eg_step(o, inc);
                        }
                    }
                    Eg::Release => {
                        if inc > 0 {
                            Self::eg_step(o, inc);
                        }
                        if o.att >= if o.ssg & 8 != 0 { 0x200 } else { 0x3ff } {
                            o.att = 0x3ff;
                            o.eg = Eg::Off;
                            changed = true;
                        }
                    }
                    Eg::Off => {}
                }
                // A new phase may use a faster rate or transition even
                // with a zero increment, so check it on the very next tick.
                fastest = if phase == o.eg { fastest.max(r) } else { 63 };
            }
            let ch = &mut self.ch[c];
            if changed {
                ch.refresh_levels();
            }
            if ch.running {
                ch.eg_mask = (1 << 11u32.saturating_sub(u32::from(fastest >> 2))) - 1;
            }
        }
    }

    /// One envelope step of `inc` after the attack: four times as large
    /// with SSG-EG, which stops it at 0x200.
    #[inline(always)]
    fn eg_step(o: &mut Op, inc: u16) {
        if o.ssg & 8 != 0 {
            if o.att < 0x200 {
                o.att = (o.att + 4 * inc).min(0x3ff);
            }
        } else {
            o.att = (o.att + inc).min(0x3ff);
        }
    }

    /// An operator's output at phase `phase` (its low 10 bits) and
    /// attenuation `att` (4.6 fixed point): silent from 0x340.
    #[inline(always)]
    pub(super) fn op_out_with(t: &Tables, phase: u32, att: u32) -> i32 {
        // The total attenuation, 4.8 fixed point, shifted left one over
        // the sign.
        let x = u32::from(t.sin[(phase & 0x3ff) as usize]) + (att << 3);
        // The first entry beyond the audible range is already zero.
        i32::from(t.pow[x.min(0x1a00) as usize])
    }

    /// The LFO holds each step for several samples. Register writes
    /// already refresh the affected channels at the held AM and PM.
    #[inline(never)]
    fn refresh_modulation(&mut self) {
        self.sampled_step = self.lfo_step;
        // Hardware AM waveform: 126 -> 0 -> 126 (held at 126 when LFO is off).
        let s = self.lfo_step;
        let am_wave = if s < 64 { (s ^ 63) << 1 } else { (s & 63) << 1 };
        if self.am_wave != am_wave {
            self.am_wave = am_wave;
            for ch in &mut self.ch {
                if ch.ams != 0 {
                    ch.refresh_am(am_wave);
                }
            }
        }
        let pm_step = self.lfo_step >> 2;
        if pm_step != self.pm_step {
            self.pm_step = pm_step;
            for c in 0..6 {
                if self.ch[c].pms != 0 {
                    self.refresh_pm(c);
                }
            }
        }
    }

    /// Advance through a run of identical samples between register accesses.
    /// All envelopes must be off. An inaudible but running operator can
    /// still change phase or level. Timers and modulation use normal clocks.
    pub(crate) fn constant_span(&mut self, samples: u32) -> Option<(i32, i32)> {
        if samples < 2 || self.mode & 3 != 0 || self.key_csm != 0 || self.lfo_on {
            return None;
        }
        if self.ch.iter().any(|ch| ch.running || !ch.silent) {
            return None;
        }
        // A write to an SSG-EG register can precede the first clock.
        if self.freq_stale != 0 {
            self.refresh_freq();
        }
        if self.ssg_on {
            return None;
        }

        // One real sample applies pending modulation and DAC panning.
        // A second silent sample drains the last feedback tap. The DAC
        // holds its channel's feedback, MEM and phases for the whole run.
        let level = self.clock();
        let remaining = samples - 1;
        let channels = if self.dac_on { 5 } else { 6 };
        for c in 0..channels {
            let ch = &mut self.ch[c];
            ch.fb_out = [0; 2];
            ch.mem_value = 0;
            for (phase, inc) in ch.phases.iter_mut().zip(self.active_incs[c]) {
                *phase = phase.wrapping_add(inc.wrapping_mul(remaining));
            }
        }
        let elapsed = u32::from(self.eg_div) + remaining;
        self.eg_div = (elapsed % 3) as u8;
        self.eg_cnt += elapsed / 3;
        if self.eg_cnt >= 4096 {
            // The envelope counter visits zero only at reset.
            self.eg_cnt = (self.eg_cnt - 1) % 4095 + 1;
        }
        Some(level)
    }

    /// Generate one output sample (rate = clock / 144). Returns the sum of the
    /// channels' 9-bit DAC levels, including the discrete YM2612's crossover
    /// ("ladder") offsets.
    pub fn clock(&mut self) -> (i32, i32) {
        if self.freq_stale != 0 {
            self.refresh_freq();
        }

        // 1. Update SSG-EG transitions before generating the sample.
        if self.ssg_on {
            self.update_ssg_eg();
        }

        if self.sampled_step != self.lfo_step {
            self.refresh_modulation();
        }

        // 2. Compute channel outputs (and advance operator phases).
        let t = tables();
        let mut sum = 0;
        for c in 0..6 {
            let out = if c == 5 && self.dac_on {
                ((self.dac as i32) - 128) << 6
            } else if self.ch[c].silent {
                // Two samples flush the feedback, one clears MEM. The DAC
                // above holds both, even when all four envelopes are off.
                let ch = &mut self.ch[c];
                ch.fb_out = [ch.fb_out[1], 0];
                ch.mem_value = 0;
                sum += 4 * BOTH;
                continue;
            } else {
                self.channel(t, c)
            };
            sum += ladder(out, self.ch[c].pan);
        }

        // Then the operators' phases advance, after every output (LFO PM at
        // 12-bit precision; block and key code are unmodified by LFO PM);
        // the DAC's channel holds. In a loop of their own, which leaves the
        // output loop fewer values to keep in registers.
        for c in 0..6 {
            if c == 5 && self.dac_on {
                continue;
            }
            let incs = self.active_incs[c];
            for (phase, inc) in self.ch[c].phases.iter_mut().zip(incs) {
                *phase = phase.wrapping_add(inc);
            }
        }

        // 3. Advance LFO.
        if self.lfo_on {
            self.lfo_cnt += 1;
            if self.lfo_cnt >= LFO_PERIOD[self.lfo_freq as usize] {
                self.lfo_cnt = 0;
                self.lfo_step = (self.lfo_step + 1) & 127;
            }
        }

        // 4. Advance EG every 3 samples; 12-bit counter wraps 4096 -> 1 (skips 0).
        self.eg_div += 1;
        if self.eg_div >= 3 {
            self.eg_div = 0;
            self.eg_cnt += 1;
            if self.eg_cnt >= 4096 {
                self.eg_cnt = 1;
            }
            self.update_eg();
        }

        // 5. Timers and CSM auto key-on / key-off.
        self.key_csm <<= 1;
        self.timers();
        if self.key_csm & 2 != 0 {
            for s in 0..4 {
                self.key_off_csm(s);
            }
            self.ch[2].refresh_levels();
            self.key_csm = 0;
        }

        stereo(sum)
    }

    /// Works out again the phase increments, key codes and envelope rates
    /// of the channels `freq_stale` marks, and `ssg_on`. Out of line, like
    /// `refresh_pm`: both run rarely, and inlined they lengthened every
    /// sample's code on x86-64.
    #[inline(never)]
    fn refresh_freq(&mut self) {
        for c in 0..6 {
            if self.freq_stale & 1 << c == 0 {
                continue;
            }
            if self.ch[c].running {
                self.ch[c].eg_mask = 0;
            }
            // Each slot's F-number and key code once, and its rates one by
            // one: left to LLVM, how it built this loop moved with code
            // elsewhere in the crate.
            for slot in 0..4 {
                let (fnum, block) = self.op_freq(c, slot);
                let kc = Self::keycode(fnum, block);
                let o = &self.ch[c].ops[slot];
                self.incs[c][slot] = Self::inc(o, fnum, block, kc, 0);
                self.kcs[c][slot] = kc;
                self.rates[c][slot] = [
                    Self::rate(o.ar, kc, o.ks),
                    Self::rate(o.dr, kc, o.ks),
                    Self::rate(o.sr, kc, o.ks),
                    Self::rate(o.rr * 2 + 1, kc, o.ks),
                ];
            }
            if self.ch[c].pms == 0 {
                self.active_incs[c] = self.incs[c];
            } else {
                self.refresh_pm(c);
            }
        }
        self.freq_stale = 0;
        self.ssg_on = self.ch.iter().flat_map(|c| &c.ops).any(|o| o.ssg & 8 != 0);
    }

    /// A vibrato step lasts at least 20 samples. Only the step
    /// transition or a register write changes these four increments.
    #[inline(never)]
    fn refresh_pm(&mut self, c: usize) {
        let key = usize::from(self.ch[c].pms << 5 | self.pm_step);
        self.active_incs[c] = std::array::from_fn(|slot| {
            let fnum = self.op_freq(c, slot).0;
            let idx = (((fnum as usize) >> 4) & 0x7f) * 256 + key;
            self.phase_inc(c, slot, LFO_PM[idx] as i32)
        });
    }

    fn channel(&mut self, t: &Tables, c: usize) -> i32 {
        let ch = &self.ch[c];

        // OP1 (slot 0) feedback: NOT shifted by >> 1 in op_calc1.
        let fb = if ch.fb != 0 {
            (ch.fb_out[0] + ch.fb_out[1]) >> (10 - ch.fb)
        } else {
            0
        };

        let (out1, mem, out) = match ch.alg {
            0 => Self::outputs::<0>(t, ch, fb),
            1 => Self::outputs::<1>(t, ch, fb),
            2 => Self::outputs::<2>(t, ch, fb),
            3 => Self::outputs::<3>(t, ch, fb),
            4 => Self::outputs::<4>(t, ch, fb),
            5 => Self::outputs::<5>(t, ch, fb),
            6 => Self::outputs::<6>(t, ch, fb),
            _ => Self::outputs::<7>(t, ch, fb),
        };

        let ch = &mut self.ch[c];
        ch.fb_out = [ch.fb_out[1], out1];
        ch.mem_value = mem;
        out
    }

    /// The operators' outputs of a channel with algorithm `ALG`
    /// and OP1 feedback `fb`: OP1's output, the next MEM value and the
    /// channel's output.
    #[inline(always)]
    fn outputs<const ALG: u8>(t: &Tables, ch: &Ch, fb: i32) -> (i32, i32, i32) {
        let eval = |slot: usize, phase_mod: i32, carrier: bool| -> i32 {
            let phase_out = (ch.phases[slot] >> 10).wrapping_add(phase_mod as u32);
            let v = Self::op_out_with(t, phase_out, u32::from(ch.active_levels[slot]));
            if carrier { v & CARRIER_MASK } else { v }
        };

        // Hardware/GPGX slot evaluation order: OP1 (0), OP3 (1), OP2 (2), OP4 (3),
        // with 1-sample MEM pipeline delay on algorithms 0, 1, 2, 3 and 5.
        let (alg, prev_mem) = (ALG, ch.mem_value);
        let out1 = eval(0, fb, alg == 7);

        let (m2, c1, next_mem_base) = match alg {
            0 => (prev_mem, out1, 0),
            1 => (prev_mem, 0, out1),
            2 => (prev_mem, 0, 0),
            3 => (0, out1, 0),
            4 | 6 => (0, out1, 0),
            5 => (prev_mem, out1, out1),
            _ => (0, 0, 0),
        };

        let out3 = eval(1, m2 >> 1, matches!(alg, 5..=7));
        let out2 = eval(2, c1 >> 1, matches!(alg, 4..=7));

        let c2 = match alg {
            0 | 1 | 4 => out3,
            2 => out1 + out3,
            3 => prev_mem + out3,
            5 => out1,
            _ => 0,
        };
        let out4 = eval(3, c2 >> 1, true);

        let mem = match alg {
            0 | 2 | 3 => out2,
            1 => next_mem_base + out2,
            5 => next_mem_base,
            _ => 0,
        };

        let out = match alg {
            0..=3 => out4,
            4 => out2 + out4,
            5 | 6 => out3 + out2 + out4,
            _ => out1 + out3 + out2 + out4,
        };
        (out1, mem, out)
    }

    /// An operator's phase increment per sample, with the LFO vibrato
    /// offset `pm_off` (12-bit F-number units).
    fn phase_inc(&self, c: usize, slot: usize, pm_off: i32) -> u32 {
        let (fnum, block) = self.op_freq(c, slot);
        let kc = Self::keycode(fnum, block);
        Self::inc(&self.ch[c].ops[slot], fnum, block, kc, pm_off)
    }

    /// `phase_inc` for operator `o` at F-number `fnum` and `block`, whose
    /// key code is `kc`.
    fn inc(o: &Op, fnum: u16, block: u8, kc: u8, pm_off: i32) -> u32 {
        let dt = DT[(o.dt & 3) as usize][kc as usize] as u32;
        let mut base = if pm_off != 0 {
            let fn12 = (((fnum as i32) << 1) + pm_off) as u32 & 0xfff;
            (fn12 << block) >> 2
        } else {
            ((fnum as u32) << block) >> 1
        };
        base = if o.dt & 4 != 0 {
            base.wrapping_sub(dt)
        } else {
            base + dt
        } & 0x1ffff;
        if o.mul == 0 {
            base >> 1
        } else {
            base * o.mul as u32
        }
    }

    fn timers(&mut self) {
        if self.mode & 1 != 0 {
            self.ta_cnt = self.ta_cnt.saturating_sub(1);
            if self.ta_cnt == 0 {
                self.ta_cnt = 1024 - self.ta;
                if self.mode & 4 != 0 {
                    self.status |= 1;
                }
                if self.mode & 0xc0 == 0x80 {
                    for s in 0..4 {
                        self.key_on_csm(s);
                    }
                    self.ch[2].refresh_levels();
                    self.key_csm = 1;
                }
            }
        }
        if self.mode & 2 != 0 {
            self.tb_div += 1;
            if self.tb_div >= 16 {
                self.tb_div = 0;
                self.tb_cnt = self.tb_cnt.saturating_sub(1);
                if self.tb_cnt == 0 {
                    self.tb_cnt = 256 - self.tb as u16;
                    if self.mode & 8 != 0 {
                        self.status |= 2;
                    }
                }
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.regs[0]);
        w.bytes(&self.regs[1]);
        w.u16(self.addr);
        w.u8(self.fn_h);
        w.u8(self.ch3_latch);
        w.u8(self.key_csm);
        w.u8(self.dac);
        w.bool(self.dac_on);
        for c in &self.ch {
            w.u16(c.fnum);
            w.u8(c.block);
            w.i32(c.fb_out[0]);
            w.i32(c.fb_out[1]);
            w.i32(c.mem_value);
            for (o, phase) in c.ops.iter().zip(c.phases) {
                w.u32(phase & 0xfffff);
                w.u16(o.att);
                w.u8(o.eg as u8);
                w.u8(o.ssgn);
                w.bool(o.key);
            }
        }
        w.u16s(&self.ch3_fnum);
        w.bytes(&self.ch3_block);
        w.u8(self.mode);
        w.u8(self.lfo_cnt);
        w.u8(self.lfo_step);
        w.u16(self.ta_cnt);
        w.u16(self.tb_cnt);
        w.u8(self.tb_div);
        w.u8(self.status);
        w.u32(self.eg_cnt);
        w.u8(self.eg_div);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.reset();
        let mut regs = [[0u8; 256]; 2];
        r.bytes_into(&mut regs[0]);
        r.bytes_into(&mut regs[1]);
        for part in 0..2 {
            for reg in 0x22..=0xb6u8 {
                if matches!(reg, 0x27 | 0x28 | 0x2a | 0x2b | 0xa0..=0xae)
                    || (part == 1 && reg < 0x30)
                {
                    continue;
                }
                self.apply(part, reg, regs[part][reg as usize]);
            }
        }
        self.regs = regs;
        self.addr = r.u16() & 0x1ff;
        self.fn_h = r.u8() & 0x3f;
        self.ch3_latch = r.u8() & 0x3f;
        self.key_csm = r.u8() & 3;
        self.dac = r.u8();
        self.dac_on = r.bool();
        for c in self.ch.iter_mut() {
            c.fnum = r.u16() & 0x7ff;
            c.block = r.u8() & 7;
            c.fb_out = [r.i32(), r.i32()];
            c.mem_value = r.i32();
            for (o, phase) in c.ops.iter_mut().zip(&mut c.phases) {
                *phase = r.u32() & 0xfffff;
                o.att = r.u16().min(0x3ff);
                o.eg = match r.u8() {
                    0 => Eg::Attack,
                    1 => Eg::Decay,
                    2 => Eg::Sustain,
                    3 => Eg::Release,
                    _ => Eg::Off,
                };
                // An envelope turns off only at 0x3ff.
                if o.eg == Eg::Off {
                    o.att = 0x3ff;
                }
                o.ssgn = r.u8() & 4;
                o.key = r.bool();
            }
            c.refresh_levels();
        }
        r.u16s_into(&mut self.ch3_fnum);
        for f in &mut self.ch3_fnum {
            *f &= 0x7ff;
        }
        r.bytes_into(&mut self.ch3_block);
        for b in &mut self.ch3_block {
            *b &= 7;
        }
        self.mode = r.u8() & 0xcf;
        self.lfo_cnt = r.u8();
        self.lfo_step = r.u8() & 127;
        self.ta_cnt = r.u16().clamp(1, 1024);
        self.tb_cnt = r.u16().clamp(1, 256);
        self.tb_div = r.u8().min(15);
        self.status = r.u8() & 3;
        self.eg_cnt = r.u32() & 0xfff;
        self.eg_div = r.u8().min(2);
    }

    /// Load states produced before Mega Drive state version 16.
    pub fn load_legacy(&mut self, r: &mut StateReader) {
        self.reset();
        let mut regs = [[0u8; 256]; 2];
        r.bytes_into(&mut regs[0]);
        r.bytes_into(&mut regs[1]);
        for part in 0..2 {
            for reg in 0x22..=0xb6u8 {
                if reg == 0x27 || reg == 0x28 || (part == 1 && reg < 0x30) {
                    continue;
                }
                if (0xa0..=0xa2).contains(&reg) || (0xa8..=0xaa).contains(&reg) {
                    let hi = reg + 4;
                    self.apply(part, hi, regs[part][hi as usize]);
                }
                self.apply(part, reg, regs[part][reg as usize]);
            }
        }
        self.regs = regs;
        let mut addr = [0u8; 2];
        r.bytes_into(&mut addr);
        self.addr = addr[0] as u16;
        for c in self.ch.iter_mut() {
            c.fb_out = [r.i32(), r.i32()];
            self.fn_h = r.u8() & 0x3f;
            for (o, phase) in c.ops.iter_mut().zip(&mut c.phases) {
                *phase = r.u32() & 0xfffff;
                o.att = r.u16().min(0x3ff);
                o.eg = match r.u8() {
                    0 => Eg::Attack,
                    1 => Eg::Decay,
                    2 => Eg::Sustain,
                    _ if o.att >= 0x3ff => Eg::Off,
                    _ => Eg::Release,
                };
                o.key = r.bool();
            }
            c.refresh_levels();
        }
        self.ch3_latch = r.u8() & 0x3f;
        self.mode = r.u8() & 0xcf;
        self.lfo_cnt = r.u8();
        self.lfo_step = r.u8() & 127;
        self.ta_cnt = r.u16().clamp(1, 1024);
        self.tb_cnt = r.u16().clamp(1, 256);
        self.tb_div = r.u8().min(15);
        self.status = r.u8() & 3;
        self.eg_cnt = r.u32() & 0xfff;
        self.eg_div = r.u8().min(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_table_matches_every_rate_and_counter() {
        for rate in 0..64u8 {
            for time in 0..4096u32 {
                let shift = 11u32.saturating_sub(u32::from(rate >> 2));
                let pattern = (rate & 3) as usize;
                let expected = match rate {
                    0..=1 => 0,
                    2..=47 if time % (1 << shift) != 0 => 0,
                    2..=47 => EG_PATTERN[pattern][((time >> shift) & 7) as usize],
                    48..=51 => EG_FAST[pattern][(time & 7) as usize],
                    52..=55 => EG_FAST[pattern][(time & 7) as usize] * 2,
                    56..=59 => EG_FAST[pattern][(time & 7) as usize] * 4,
                    _ => 8,
                };
                assert_eq!(Ym2612::eg_inc(time, rate), u16::from(expected));
            }
        }
        assert_eq!(tables().pow[0x1a00], 0);
    }

    #[test]
    fn phase_modulation_matches_all_bit_contributions() {
        for (index, &actual) in LFO_PM.iter().enumerate() {
            let (fnum, depth, phase) = (index >> 8, index >> 5 & 7, index & 31);
            let step = if phase & 8 == 0 {
                phase & 7
            } else {
                7 - (phase & 7)
            };
            let amplitude: i16 = (0..7)
                .filter(|bit| fnum & (1 << bit) != 0)
                .map(|bit| i16::from(LFO_PM_BASE[bit * 8 + depth][step]))
                .sum();
            assert_eq!(actual, if phase < 16 { amplitude } else { -amplitude });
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
                assert_eq!(
                    Ym2612::op_out_with(tables(), phase, att),
                    want,
                    "phase {phase:#x} att {att:#x}"
                );
            }
        }
    }

    #[test]
    fn cached_phase_increments_and_rates_follow_every_register_write() {
        let mut seed = 0x9e37_79b9u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut y = Ym2612::new();
        let mut vibrato = 0;
        for _ in 0..20_000 {
            let r = random();
            // Mostly F-numbers (with CH3's special ones), DT/MUL, the rates
            // and the CH3 mode and timers, on either part.
            let reg = match r & 7 {
                0 | 1 => 0xa0 + (r >> 3) as u8 % 16,
                2 => 0x30 + (r >> 3) as u8 % 16,
                3 => 0x50 + (r >> 3) as u8 % 64,
                4 => 0x27,
                _ => (r >> 3) as u8,
            };
            let part = (r >> 10 & 2) as u8;
            y.write(part, reg);
            y.write(part + 1, (r >> 16) as u8);
            // The vibrato step of the sample, which the LFO advances after.
            let pm_step = (y.lfo_step >> 2) as usize & 31;
            let wave = 2
                * (if y.lfo_step < 64 {
                    63 - y.lfo_step
                } else {
                    y.lfo_step - 64
                });
            let phases: [[u32; 4]; 6] = std::array::from_fn(|c| y.ch[c].phases);
            y.clock();
            for c in 0..6 {
                let ch = &y.ch[c];
                let mut silent = true;
                for ((o, level), active) in ch.ops.iter().zip(ch.levels).zip(ch.active_levels) {
                    let am = if o.am {
                        u16::from(wave) >> AM_SHIFT[ch.ams as usize]
                    } else {
                        0
                    };
                    assert_eq!(active, level + am);
                    let inverted = o.ssg & 8 != 0 && o.eg.active() && o.ssgn != o.ssg & 4;
                    let att = if inverted {
                        (0x600 - o.att) & 1023
                    } else {
                        o.att
                    };
                    assert_eq!(level, att + 8 * u16::from(o.tl));
                    silent &= level >= 0x340;
                }
                assert_eq!(ch.silent, silent);
                assert_eq!(ch.running, ch.ops.iter().any(|o| o.eg != Eg::Off));
                // The increments with vibrato that sample used; the DAC's
                // channel holds.
                let dac = c == 5 && y.dac_on;
                let pms = y.ch[c].pms;
                if pms != 0 {
                    assert_eq!(usize::from(y.pm_step), pm_step);
                    vibrato += 1;
                }
                for slot in 0..4 {
                    let (fnum, block) = y.op_freq(c, slot);
                    let kc = Ym2612::keycode(fnum, block);
                    let mut inc = y.phase_inc(c, slot, 0);
                    assert_eq!(
                        (y.incs[c][slot], y.kcs[c][slot]),
                        (inc, kc),
                        "channel {c} slot {slot}"
                    );
                    if pms != 0 {
                        let idx = ((fnum as usize >> 4) & 0x7f) * 256 + pms as usize * 32 + pm_step;
                        inc = y.phase_inc(c, slot, LFO_PM[idx] as i32);
                    }
                    assert_eq!(y.active_incs[c][slot], inc, "channel {c} slot {slot}");
                    // The phase moved on by that increment, from 0 after an
                    // SSG-EG loop, and is 0 after a CSM key-on.
                    let inc = if dac { 0 } else { inc };
                    let phase = y.ch[c].phases[slot] & 0xfffff;
                    assert!(
                        phase == phases[c][slot].wrapping_add(inc) & 0xfffff
                            || phase == inc
                            || (c == 2 && phase == 0),
                        "channel {c} slot {slot}: phase {phase:#x} from {:#x} by {inc:#x}",
                        phases[c][slot]
                    );
                    let o = &y.ch[c].ops[slot];
                    let rates = [o.ar, o.dr, o.sr, o.rr * 2 + 1].map(|r| Ym2612::rate(r, kc, o.ks));
                    assert_eq!(y.rates[c][slot], rates, "channel {c} slot {slot}");
                }
            }
            let ssg_on = y.ch.iter().flat_map(|c| &c.ops).any(|o| o.ssg & 8 != 0);
            assert_eq!(y.ssg_on, ssg_on);
        }
        assert!(vibrato > 10_000, "{vibrato} channel samples with vibrato");
    }

    fn setup_sine(y: &mut Ym2612) {
        // Channel 1, algorithm 7, only OP4 audible at full level, A4 ~ 440 Hz.
        y.write(0, 0xb0);
        y.write(1, 0x07);
        for slot in [0x30, 0x34, 0x38, 0x3c] {
            y.write(0, slot);
            y.write(1, 0x01);
        }
        for (reg, tl) in [(0x40, 0x7f), (0x44, 0x7f), (0x48, 0x7f), (0x4c, 0x00)] {
            y.write(0, reg);
            y.write(1, tl);
        }
        for reg in [0x50, 0x54, 0x58, 0x5c] {
            y.write(0, reg);
            y.write(1, 0x1f);
        }
        // Block 4, fnum 0x43A: f = fnum * rate * 2^(block-1) / 2^20.
        y.write(0, 0xa4);
        y.write(1, 0x24);
        y.write(0, 0xa0);
        y.write(1, 0x3a);
    }

    #[test]
    fn phase_carries_change_neither_audio_nor_saved_state() {
        for alg in 0..8 {
            let mut y = Ym2612::new();
            setup_sine(&mut y);
            y.write(0, 0xb0);
            y.write(1, 0x38 | alg);
            y.write(0, 0x28);
            y.write(1, 0xf0);
            y.ch[0].phases = [u32::MAX, 0xfff0_0134, 0x800f_ffff, 0x0123_4567];
            let mut masked = y.clone();
            for _ in 0..512 {
                for phase in &mut masked.ch[0].phases {
                    *phase &= 0xfffff;
                }
                assert_eq!(y.clock(), masked.clock());
            }
            for phase in &mut masked.ch[0].phases {
                *phase &= 0xfffff;
            }
            let mut a = StateWriter::new();
            let mut b = StateWriter::new();
            y.save(&mut a);
            masked.save(&mut b);
            assert_eq!(a.buf, b.buf);
        }
    }

    #[test]
    fn silent_channels_keep_phase_and_drain_feedback_unless_the_dac_holds() {
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x28);
        y.write(1, 0xf0);
        y.write(0, 0x4c);
        y.write(1, 0x68); // Exactly 0x340 attenuation even at peak.
        assert!(y.ch[0].running && y.ch[0].silent);
        for c in [0, 5] {
            y.ch[c].fb_out = [123, -456];
            y.ch[c].mem_value = 78;
        }
        y.write(0, 0x2b);
        y.write(1, 0x80);
        assert_eq!(y.clock(), (24, 24));
        assert_ne!(y.ch[0].phases[3], 0);
        assert_eq!((y.ch[0].fb_out, y.ch[0].mem_value), ([-456, 0], 0));
        assert_eq!((y.ch[5].fb_out, y.ch[5].mem_value), ([123, -456], 78));
        y.write(0, 0x2b);
        y.write(1, 0);
        assert_eq!(y.clock(), (24, 24));
        assert_eq!(y.ch[0].fb_out, [0, 0]);
        assert_eq!((y.ch[5].fb_out, y.ch[5].mem_value), ([-456, 0], 0));
        y.write(0, 0x4c);
        y.write(1, 0);
        assert!(!y.ch[0].silent);
        assert!((0..128).any(|_| y.clock() != (24, 24)));
    }

    #[test]
    fn constant_spans_match_each_clock_and_the_next_key_on() {
        for (div, count) in [(0, 0), (1, 4094), (2, 4095)] {
            for samples in [2, 3, 4, 19, 889, 1068, 12555] {
                for dac in [None, Some(0), Some(128), Some(255)] {
                    let mut y = Ym2612::new();
                    setup_sine(&mut y);
                    y.eg_cnt = count;
                    y.eg_div = div;
                    for ch in &mut y.ch {
                        ch.phases = [0xfffff; 4];
                        ch.fb_out = [123, -456];
                        ch.mem_value = 78;
                    }
                    for (reg, value) in [(0xa6, 0x24), (0xa2, 0x3a), (0xb6, 0x80)] {
                        y.write(2, reg);
                        y.write(3, value);
                    }
                    if let Some(value) = dac {
                        y.write(0, 0x2a);
                        y.write(1, value);
                        y.write(0, 0x2b);
                        y.write(1, 0x80);
                    }
                    let mut slow = y.clone();
                    let level = y.constant_span(samples).unwrap();
                    for _ in 0..samples {
                        assert_eq!(slow.clock(), level);
                    }
                    let mut a = StateWriter::new();
                    let mut b = StateWriter::new();
                    y.save(&mut a);
                    slow.save(&mut b);
                    assert_eq!(a.buf, b.buf);
                    for chip in [&mut y, &mut slow] {
                        chip.write(0, 0x2b);
                        chip.write(1, 0);
                        chip.write(0, 0x28);
                        chip.write(1, 0xf0);
                    }
                    for _ in 0..64 {
                        assert_eq!(y.clock(), slow.clock());
                    }
                }
            }
        }
    }

    #[test]
    fn constant_spans_stop_for_timers_modulation_and_active_envelopes() {
        for (reg, value) in [(0x27, 1), (0x27, 2), (0x22, 8), (0x90, 8), (0x28, 0xf0)] {
            let mut y = Ym2612::new();
            y.clock();
            y.write(0, reg);
            y.write(1, value);
            let mut slow = y.clone();
            assert_eq!(y.constant_span(32), None);
            for _ in 0..32 {
                assert_eq!(y.clock(), slow.clock());
            }
        }
    }

    #[test]
    fn ym_keyed_sine_has_expected_pitch() {
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x28);
        y.write(1, 0xf0);
        let rate = 53_693_175.0 / 7.0 / 144.0;
        let n = rate as usize;
        let mut crossings = 0;
        let mut prev = 0;
        let mut peak = 0;
        for _ in 0..n {
            let (l, _) = y.clock();
            if prev <= 0 && l > 0 {
                crossings += 1;
            }
            peak = peak.max(l);
            prev = l;
        }
        assert!((430..=450).contains(&crossings), "{crossings} Hz");
        assert!(peak > 200, "peak {peak}");
        y.write(0, 0x28);
        y.write(1, 0x00);
        for _ in 0..n / 2 {
            y.clock();
        }
        assert!(matches!(y.ch[0].ops[3].eg, Eg::Release | Eg::Off));
    }

    #[test]
    fn ym_timer_a_sets_status() {
        let mut y = Ym2612::new();
        y.write(0, 0x24);
        y.write(1, 0xff);
        y.write(0, 0x25);
        y.write(1, 0x03);
        y.write(0, 0x27);
        y.write(1, 0x05);
        y.clock();
        assert_eq!(y.status() & 1, 1);
        y.write(0, 0x27);
        y.write(1, 0x15);
        assert_eq!(y.status() & 1, 0);
    }

    #[test]
    fn packed_ladder_matches_independent_sides_and_signed_sums() {
        let mut y = Ym2612::new();
        for bits in 0..4 {
            y.write(2, 0xb6);
            y.write(3, bits << 6);
            let pan = y.ch[5].pan;
            for out in -8193i32..=8192 {
                let o = out.clamp(-8192, 8191) >> 5;
                let (on, off) = if o >= 0 { (o + 4, 4) } else { (o - 3, -4) };
                let l = if bits & 2 != 0 { on } else { off };
                let r = if bits & 1 != 0 { on } else { off };
                let value = ladder(out, pan);
                assert_eq!(stereo(value), (l, r));
                assert_eq!(stereo(6 * value), (6 * l, 6 * r));
                assert_eq!(stereo(5 * value + 4 * BOTH), (5 * l + 4, 5 * r + 4));
            }
        }
    }

    #[test]
    fn ym_dac_ladder_offsets_like_the_discrete_chip() {
        let mut y = Ym2612::new();
        assert_eq!(y.clock(), (24, 24), "six silent channels sound as +4 each");
        y.write(0, 0x2b);
        y.write(1, 0x80);
        // DAC $80 is 9-bit 0, $81 is 2, $7F is -2, $7E is -4.
        for (dac, level) in [(0x80, 4), (0x81, 6), (0x7f, -5), (0x7e, -7)] {
            y.write(0, 0x2a);
            y.write(1, dac);
            assert_eq!(y.clock(), (20 + level, 20 + level), "DAC {dac:02X}");
        }
        y.write(2, 0xb6);
        y.write(3, 0x80); // channel 6 to the left only
        assert_eq!(
            y.clock(),
            (20 - 7, 20 - 4),
            "the other side carries the sign"
        );
    }

    #[test]
    fn ym_shared_addr_latch_ssg_eg_lfo_am_and_reset() {
        // Shared 9-bit address latch: writing bank-1 address on port 2 and data
        // on port 1 reaches bank 1.
        let mut y = Ym2612::new();
        y.write(2, 0x40);
        y.write(1, 0x33);
        assert_eq!(y.ch[3].ops[0].tl, 0x33);

        // LFO AM is held at 126 when LFO is disabled and still attenuates ops
        // with AM enabled.
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x6c);
        y.write(1, 0x80); // OP4 AM enable
        y.write(0, 0xb4);
        y.write(1, 0xf0); // L+R, AMS=3 (11.8 dB)
        y.write(0, 0x28);
        y.write(1, 0xf0);
        let peak_am = (0..200).map(|_| y.clock().0 - 24).max().unwrap();
        let mut y2 = Ym2612::new();
        setup_sine(&mut y2);
        y2.write(0, 0x28);
        y2.write(1, 0xf0);
        let peak_no_am = (0..200).map(|_| y2.clock().0 - 24).max().unwrap();
        assert!(
            peak_am * 3 < peak_no_am,
            "LFO off still holds AM at 126: {peak_am} vs {peak_no_am}"
        );

        // SSG-EG looping sawtooth restarts attenuation instead of staying silent.
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x6c);
        y.write(1, 0x18); // fast DR
        y.write(0, 0x8c);
        y.write(1, 0xff); // SL=15
        y.write(0, 0x9c);
        y.write(1, 0x08); // SSG-EG loop down
        y.write(0, 0x28);
        y.write(1, 0xf0);
        let mut min_after = 0x3ff;
        let mut saw_high = false;
        for _ in 0..4000 {
            y.clock();
            let a = y.ch[0].ops[3].att;
            if a >= 0x180 {
                saw_high = true;
            } else if saw_high {
                min_after = min_after.min(a);
            }
        }
        assert!(saw_high && min_after == 0, "SSG-EG looped back to 0");

        // Reset clears internal counters and DAC to 0x80.
        y.write(0, 0x2a);
        y.write(1, 0x00);
        y.reset();
        assert_eq!((y.eg_cnt, y.eg_div, y.dac, y.lfo_step), (0, 0, 0x80, 0));
    }

    #[test]
    fn masked_envelope_ticks_match_checking_every_operator() {
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x28);
        y.write(1, 0xf0);
        let mut full = y.clone();
        let mut seed = 0x3b63_a4e7u32;
        for tick in 0..65_536 {
            if tick % 43 == 0 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let reg = [0x22, 0x28, 0x5c, 0x6c, 0x7c, 0x8c, 0x9c, 0xb4, 0xa0][seed as usize % 9];
                let value = (seed >> 16) as u8 & if reg == 0x28 { 0xf0 } else { 0xff };
                for chip in [&mut y, &mut full] {
                    chip.write(0, reg);
                    chip.write(1, value);
                }
            }
            if tick % 2047 == 0 {
                let mut w = StateWriter::new();
                y.save(&mut w);
                y.load(&mut StateReader::new(&w.buf));
            }
            for ch in &mut full.ch {
                ch.eg_mask = 0;
            }
            assert_eq!(y.clock(), full.clock(), "sample {tick}");
            for (a, b) in y.ch[0].ops.iter().zip(&full.ch[0].ops) {
                assert_eq!(
                    (a.eg, a.att, a.ssgn),
                    (b.eg, b.att, b.ssgn),
                    "sample {tick}"
                );
            }
        }
    }

    #[test]
    fn an_envelope_loaded_off_is_silent() {
        // Only a damaged state turns an envelope off below 0x3ff, where
        // it could sound with no envelope to end it.
        let mut y = Ym2612::new();
        y.ch[0].ops[0].att = 0x100;
        let mut w = StateWriter::new();
        y.save(&mut w);
        let mut z = Ym2612::new();
        let mut r = StateReader::new(&w.buf);
        z.load(&mut r);
        assert!(!r.bad && r.at_end());
        assert_eq!((z.ch[0].ops[0].eg, z.ch[0].ops[0].att), (Eg::Off, 0x3ff));
    }

    #[test]
    fn ym_state_round_trip() {
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x28);
        y.write(1, 0xf0);
        for _ in 0..1000 {
            y.clock();
        }
        // Leave an uncommitted FNUM high-byte latch to verify load does not
        // corrupt the active channel pitch or default DAC.
        y.write(0, 0xa4);
        y.write(1, 0x3f);
        let mut w = StateWriter::new();
        y.save(&mut w);
        let mut z = Ym2612::new();
        let mut r = StateReader::new(&w.buf);
        z.load(&mut r);
        assert!(!r.bad && r.at_end());
        assert_eq!(z.dac, 0x80);
        for _ in 0..500 {
            assert_eq!(y.clock(), z.clock());
        }
    }
}
