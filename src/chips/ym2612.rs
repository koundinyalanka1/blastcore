//! Yamaha YM2612 (OPN2) FM synthesizer: 6 channels x 4 operators, envelope
#![allow(clippy::needless_range_loop)]
//! generator, LFO (AM/PM), timers A/B, channel 3 special and CSM modes, DAC.
//! SSG-EG is not modelled.

use crate::state::{StateReader, StateWriter};
use std::sync::OnceLock;

struct Tables {
    logsin: [u16; 256],
    exp: [u16; 256],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut logsin = [0; 256];
        let mut exp = [0; 256];
        for i in 0..256 {
            let s = (((i as f64) + 0.5) / 256.0 * std::f64::consts::FRAC_PI_2).sin();
            logsin[i] = (-s.log2() * 256.0).round() as u16;
            exp[i] = (4096.0 * 2f64.powf(-(i as f64) / 256.0)).round() as u16;
        }
        Tables { logsin, exp }
    })
}

const DT: [[u8; 32]; 4] = [
    [0; 32],
    [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6,
        6, 7,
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
/// PM depth in tenths of a cent.
const PM_DEPTH: [u32; 8] = [0, 34, 67, 100, 140, 200, 400, 800];
const AM_SHIFT: [u8; 4] = [8, 3, 1, 0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Eg {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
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
    phase: u32,
    att: u16,
    eg: Eg,
    key: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Ch {
    fnum: u16,
    block: u8,
    latch: u8,
    alg: u8,
    fb: u8,
    left: bool,
    right: bool,
    ams: u8,
    pms: u8,
    ops: [Op; 4],
    fb_out: [i32; 2],
}

#[derive(Clone, Debug)]
pub struct Ym2612 {
    ch: [Ch; 6],
    regs: [[u8; 256]; 2],
    addr: [u8; 2],
    ch3_fnum: [u16; 3],
    ch3_block: [u8; 3],
    ch3_latch: u8,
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
            addr: [0; 2],
            ch3_fnum: [0; 3],
            ch3_block: [0; 3],
            ch3_latch: 0,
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
        };
        y.reset();
        y
    }

    pub fn reset(&mut self) {
        let fresh = Self {
            regs: [[0; 256]; 2],
            ..self.clone()
        };
        *self = fresh;
        for c in self.ch.iter_mut() {
            *c = Ch {
                left: true,
                right: true,
                ..Ch::default()
            };
            for o in c.ops.iter_mut() {
                o.att = 0x3ff;
            }
        }
        self.status = 0;
        self.mode = 0;
        self.dac_on = false;
        self.lfo_on = false;
        self.ta_cnt = 1024;
        self.tb_cnt = 256;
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
        let part = ((port >> 1) & 1) as usize;
        if port & 1 == 0 {
            self.addr[part] = v;
        } else {
            let r = self.addr[part];
            if part == 1 && r < 0x30 {
                return;
            }
            self.regs[part][r as usize] = v;
            self.apply(part, r, v);
        }
    }

    fn apply(&mut self, part: usize, r: u8, v: u8) {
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
                    }
                    _ => o.ssg = v & 15,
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
                        ch.fnum = ((ch.latch & 7) as u16) << 8 | v as u16;
                        ch.block = (ch.latch >> 3) & 7;
                    }
                    0xa4 => ch.latch = v & 0x3f,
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
                        ch.left = v & 0x80 != 0;
                        ch.right = v & 0x40 != 0;
                        ch.ams = (v >> 4) & 3;
                        ch.pms = v & 7;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, c: usize, slot: usize, on: bool) {
        let (fnum, block) = self.op_freq(c, slot);
        let o = &mut self.ch[c].ops[slot];
        if on && !o.key {
            o.phase = 0;
            o.eg = Eg::Attack;
            let rate = Self::rate(o.ar, Self::keycode(fnum, block), o.ks);
            if rate >= 62 {
                o.att = 0;
                o.eg = Eg::Decay;
            }
        } else if !on && o.key {
            o.eg = Eg::Release;
        }
        o.key = on;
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

    fn eg_inc(&self, rate: u8) -> u16 {
        if rate < 2 {
            return 0;
        }
        if rate < 48 {
            let shift = 11 - (rate >> 2) as u32;
            if self.eg_cnt & ((1 << shift) - 1) != 0 {
                return 0;
            }
            EG_PATTERN[(rate & 3) as usize][((self.eg_cnt >> shift) & 7) as usize] as u16
        } else {
            let base = EG_FAST[(rate & 3) as usize][(self.eg_cnt & 7) as usize] as u16;
            match rate {
                48..=51 => base,
                52..=55 => base * 2,
                56..=59 => base * 4,
                _ => 8,
            }
        }
    }

    fn update_eg(&mut self) {
        for c in 0..6 {
            for s in 0..4 {
                let (fnum, block) = self.op_freq(c, s);
                let kc = Self::keycode(fnum, block);
                let o = self.ch[c].ops[s];
                let sl = if o.sl == 15 {
                    0x3e0
                } else {
                    (o.sl as u16) << 5
                };
                let r = match o.eg {
                    Eg::Attack => Self::rate(o.ar, kc, o.ks),
                    Eg::Decay => Self::rate(o.dr, kc, o.ks),
                    Eg::Sustain => Self::rate(o.sr, kc, o.ks),
                    Eg::Release => Self::rate(o.rr * 2 + 1, kc, o.ks),
                };
                let inc = self.eg_inc(r);
                let o = &mut self.ch[c].ops[s];
                match o.eg {
                    Eg::Attack => {
                        if r >= 62 {
                            o.att = 0;
                        } else if inc > 0 {
                            let a = o.att as i32;
                            o.att = (a + ((!a * inc as i32) >> 4)).max(0) as u16;
                        }
                        if o.att == 0 {
                            o.eg = Eg::Decay;
                        }
                    }
                    Eg::Decay => {
                        o.att = (o.att + inc).min(0x3ff);
                        if o.att >= sl {
                            o.eg = Eg::Sustain;
                        }
                    }
                    Eg::Sustain | Eg::Release => o.att = (o.att + inc).min(0x3ff),
                }
            }
        }
    }

    pub(super) fn op_out(phase: u32, att: u32) -> i32 {
        let t = tables();
        let p = phase & 0x3ff;
        let mut q = (p & 0xff) as usize;
        if p & 0x100 != 0 {
            q = 255 - q;
        }
        let total = t.logsin[q] as u32 + (att << 2);
        if total >= 0x1a00 {
            return 0;
        }
        let v = ((t.exp[(total & 0xff) as usize] as u32 * 2) >> (total >> 8)).min(8191) as i32;
        if p & 0x200 != 0 { -v } else { v }
    }

    /// Generate one output sample (rate = clock / 144). Returns the sum of the
    /// channels' 9-bit DAC levels, including the discrete YM2612's crossover
    /// ("ladder") offsets.
    pub fn clock(&mut self) -> (i32, i32) {
        self.timers();
        self.eg_div += 1;
        if self.eg_div == 3 {
            self.eg_div = 0;
            self.eg_cnt = self.eg_cnt.wrapping_add(1);
            self.update_eg();
        }
        if self.lfo_on {
            self.lfo_cnt += 1;
            if self.lfo_cnt >= LFO_PERIOD[self.lfo_freq as usize] {
                self.lfo_cnt = 0;
                self.lfo_step = (self.lfo_step + 1) & 127;
            }
        }
        let am_wave = {
            let s = self.lfo_step as u32;
            if s < 64 { s * 2 } else { (127 - s) * 2 }
        };
        let pm_wave: i32 = {
            let s = (self.lfo_step >> 2) as i32 & 31;
            match s {
                0..=8 => s,
                9..=24 => 16 - s,
                _ => s - 32,
            }
        };
        let (mut l, mut r) = (0, 0);
        for c in 0..6 {
            let out = if c == 5 && self.dac_on {
                ((self.dac as i32) - 128) << 6
            } else {
                self.channel(c, am_wave, pm_wave)
            };
            let o = out.clamp(-8192, 8191) >> 5;
            // In each sample's four output cycles, the Model 1 YM2612 drives a
            // channel's 9-bit value plus 1 once and the value's sign three
            // times. So a value v sounds as v + 4 when v >= 0 and v - 3 when
            // negative, and a side the channel is not panned to still carries
            // +4 or -4. GPGX's default YM2612 (MAME, discrete) measures the
            // same (ROADMAP, 2026-12-04 audio entry).
            let (on, off) = if o >= 0 { (o + 4, 4) } else { (o - 3, -4) };
            l += if self.ch[c].left { on } else { off };
            r += if self.ch[c].right { on } else { off };
        }
        (l, r)
    }

    fn channel(&mut self, c: usize, am_wave: u32, pm_wave: i32) -> i32 {
        let ch = self.ch[c];
        let mut outs = [0i32; 4];
        let fb = if ch.fb != 0 {
            (ch.fb_out[0] + ch.fb_out[1]) >> (10 - ch.fb)
        } else {
            0
        };
        // Operator evaluation order OP1, OP2, OP3, OP4 = slots 0, 2, 1, 3.
        let order = [0usize, 2, 1, 3];
        let mut out_by_op = [0i32; 4];
        for (n, &slot) in order.iter().enumerate() {
            let m = |k: usize| out_by_op[k];
            let modin = match (ch.alg, n) {
                (_, 0) => fb,
                (0 | 3..=6, 1) => m(0),
                (0, 2) => m(1),
                (1, 2) => m(0) + m(1),
                (2, 2) => m(1),
                (3, 2) | (4, 2) | (6, 2) => 0,
                (5, 2) => m(0),
                (0, 3) => m(2),
                (1, 3) => m(2),
                (2, 3) => m(0) + m(2),
                (3, 3) => m(1) + m(2),
                (4, 3) => m(2),
                (5, 3) => m(0),
                _ => 0,
            };
            let o = self.ch[c].ops[slot];
            let (mut fnum, block) = self.op_freq(c, slot);
            if self.lfo_on && ch.pms != 0 {
                let d =
                    (fnum as i64 * PM_DEPTH[ch.pms as usize] as i64 * pm_wave as i64) / (8 * 17312);
                fnum = (fnum as i64 + d).clamp(0, 0x7ff) as u16;
            }
            let kc = Self::keycode(fnum, block);
            let mut base = ((fnum as u32) << block) >> 1;
            let dt = DT[(o.dt & 3) as usize][kc as usize] as u32;
            base = if o.dt & 4 != 0 {
                base.wrapping_sub(dt)
            } else {
                base + dt
            } & 0x1ffff;
            let inc = if o.mul == 0 {
                base >> 1
            } else {
                base * o.mul as u32
            };
            let phase_out = (o.phase >> 10).wrapping_add((modin >> 1) as u32);
            let mut att = o.att as u32 + ((o.tl as u32) << 3);
            if o.am && self.lfo_on {
                att += am_wave >> AM_SHIFT[ch.ams as usize];
            }
            let v = Self::op_out(phase_out, att.min(0x3ff));
            out_by_op[n] = v;
            outs[n] = v;
            self.ch[c].ops[slot].phase = (o.phase + inc) & 0xfffff;
        }
        self.ch[c].fb_out = [ch.fb_out[1], outs[0]];
        match ch.alg {
            0..=3 => outs[3],
            4 => outs[1] + outs[3],
            5 | 6 => outs[1] + outs[2] + outs[3],
            _ => outs.iter().sum(),
        }
    }

    fn timers(&mut self) {
        if self.mode & 1 != 0 {
            self.ta_cnt -= 1;
            if self.ta_cnt == 0 {
                self.ta_cnt = 1024 - self.ta;
                if self.mode & 4 != 0 {
                    self.status |= 1;
                }
                if self.mode & 0xc0 == 0x80 {
                    for s in 0..4 {
                        self.key(2, s, true);
                        self.key(2, s, false);
                        self.ch[2].ops[s].eg = Eg::Attack;
                    }
                }
            }
        }
        if self.mode & 2 != 0 {
            self.tb_div += 1;
            if self.tb_div == 16 {
                self.tb_div = 0;
                self.tb_cnt -= 1;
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
        w.bytes(&self.addr);
        for c in &self.ch {
            w.i32(c.fb_out[0]);
            w.i32(c.fb_out[1]);
            w.u8(c.latch);
            for o in &c.ops {
                w.u32(o.phase);
                w.u16(o.att);
                w.u8(o.eg as u8);
                w.bool(o.key);
            }
        }
        w.u8(self.ch3_latch);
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
                if reg == 0x27 || reg == 0x28 || (part == 1 && reg < 0x30) {
                    continue;
                }
                // Replay the fnum latch before the low byte that consumes it.
                if (0xa0..=0xa2).contains(&reg) || (0xa8..=0xaa).contains(&reg) {
                    let hi = reg + 4;
                    self.apply(part, hi, regs[part][hi as usize]);
                }
                self.apply(part, reg, regs[part][reg as usize]);
            }
        }
        self.regs = regs;
        r.bytes_into(&mut self.addr);
        for c in self.ch.iter_mut() {
            c.fb_out = [r.i32(), r.i32()];
            c.latch = r.u8();
            for o in c.ops.iter_mut() {
                o.phase = r.u32();
                o.att = r.u16();
                o.eg = match r.u8() {
                    0 => Eg::Attack,
                    1 => Eg::Decay,
                    2 => Eg::Sustain,
                    _ => Eg::Release,
                };
                o.key = r.bool();
            }
        }
        self.ch3_latch = r.u8();
        self.mode = r.u8();
        self.lfo_cnt = r.u8();
        self.lfo_step = r.u8();
        self.ta_cnt = r.u16();
        self.tb_cnt = r.u16();
        self.tb_div = r.u8();
        self.status = r.u8();
        self.eg_cnt = r.u32();
        self.eg_div = r.u8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(y.ch[0].ops[3].eg, Eg::Release);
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
    fn ym_state_round_trip() {
        let mut y = Ym2612::new();
        setup_sine(&mut y);
        y.write(0, 0x28);
        y.write(1, 0xf0);
        for _ in 0..1000 {
            y.clock();
        }
        let mut w = StateWriter::new();
        y.save(&mut w);
        let mut z = Ym2612::new();
        z.load(&mut StateReader::new(&w.buf));
        for _ in 0..500 {
            assert_eq!(y.clock(), z.clock());
        }
    }
}
