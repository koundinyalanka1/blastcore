//! Sega CD / Mega-CD: sub-68000, gate array, PRG-RAM, word RAM (2M/1M),
//! RF5C164 PCM, backup RAM, timer/IFL2 interrupts and the CDD status port.
//! The Genesis main bus forwards `$000000-$3FFFFF` and `$A12000-$A120FF` here.
use crate::chips::rf5c164::Pcm;
use crate::cpu::m68000::{M68kBus, M68000};
use crate::state::{StateReader, StateWriter};

const SUB_HZ: u64 = 12_500_000;
/// Sub-CPU clocks per timer, stopwatch and PCM tick.
const TICK: u32 = 384;
/// The CDD reports at 75 Hz.
const CDD_PERIOD: u32 = (SUB_HZ / 75) as u32;

pub mod cd;
pub mod gfx;
#[cfg(test)]
mod tests;

use cd::{Cd, Disc};
use gfx::Gfx;

#[derive(Clone)]
pub struct SubHw {
    pub bios: Vec<u8>,
    /// 512 KiB PRG-RAM (sub `$000000`, main window `$020000` by bank).
    pub prg: Vec<u8>,
    /// 256 KiB word RAM in 2M layout.
    pub word: Vec<u8>,
    /// 8 KiB internal backup RAM (sub odd bytes `$FE0001-$FE3FFF`).
    pub bram: Vec<u8>,
    pub pcm: Pcm,
    ifl2: bool,
    /// Main `$A12001`: bit 0 /RESET released, bit 1 bus request.
    ctrl: u8,
    wp: u8,
    bank: u8,
    pub(crate) mode1m: bool,
    pub(crate) ret: bool,
    dmna: bool,
    /// Pending 2M DMNA state across 1M↔2M switches (GPGX `scd.dmna`).
    dmna_2m: bool,
    pm: u8,
    pub main_flag: u8,
    pub sub_flag: u8,
    pub cmd: [u16; 8],
    pub stat: [u16; 8],
    hint: u16,
    led: u8,
    timer_reg: u8,
    timer: u32,
    pub mask: u8,
    pending: u8,
    stopwatch: u16,
    font_color: u8,
    font_bits: u16,
    cdd_ctrl: u8,
    cdd_status: [u8; 10],
    cdd_cmd: [u8; 10],
    reset_pulse: bool,
    pub cd: Cd,
    pub gfx: Gfx,
}

/// Word index of 1M bank `b` at offset `x`: the banks interleave by word.
fn wm1(b: bool, x: u32) -> usize {
    (((x & 0x1fffe) << 1) | (b as u32) << 1 | (x & 1)) as usize
}

/// 1M-mode Main-CPU cell image offset (`$220000-$23FFFF` -> linear offset within 128 KiB bank).
fn cell_offset(a: u32) -> u32 {
    let i = (a >> 2) & 0x7fff;
    let vline = (i & 7) << 8;
    let body = match i {
        0x0000..0x4000 => (((i >> 8) & 0x3f) << 2) | (((i >> 3) & 0x1f) << 11),
        0x4000..0x6000 => (((i >> 7) & 0x3f) << 2) | (((i >> 3) & 0x0f) << 11),
        0x6000..0x7000 => (((i >> 6) & 0x3f) << 2) | (((i >> 3) & 0x07) << 11) | 0x8000,
        0x7000..0x7800 => (((i >> 5) & 0x3f) << 2) | (((i >> 3) & 0x03) << 11) | 0xc000,
        _ => (((i >> 5) & 0x3f) << 2) | (((i >> 3) & 0x03) << 11) | 0xe000,
    };
    vline | body | (a & 0x1_0003)
}

impl SubHw {
    /// Translate a Main-CPU Word RAM address (`$200000-$23FFFF`) into `self.word`.
    pub(crate) fn word_main(&self, a: u32) -> Option<usize> {
        if self.mode1m {
            let off = if a & 0x2_0000 != 0 {
                cell_offset(a)
            } else {
                a & 0x1_ffff
            };
            Some(wm1(self.ret, off))
        } else if self.ret {
            Some((a & 0x3_ffff) as usize)
        } else {
            None
        }
    }

    fn prg_main(&self, a: u32) -> Option<usize> {
        (self.ctrl & 2 != 0).then_some((self.bank as usize) << 17 | (a & 0x1ffff) as usize)
    }

    pub fn main_peek8(&self, a: u32) -> u8 {
        match a {
            0x20_0000..=0x23_ffff => self.word_main(a).map_or(0xff, |i| self.word[i]),
            0..=0x1f_ffff => match a & 0x3ffff {
                0x72 => (self.hint >> 8) as u8,
                0x73 => self.hint as u8,
                o @ 0..=0x1ffff => self.bios.get(o as usize).copied().unwrap_or(0xff),
                o => self.prg_main(o).map_or(0xff, |i| self.prg[i]),
            },
            _ => 0xff,
        }
    }

    pub fn main_read8(&mut self, a: u32) -> u8 {
        match a {
            0x20_0000..=0x23_ffff => self.word_main(a).map_or(0xff, |i| self.word[i]),
            0..=0x1f_ffff => match a & 0x3ffff {
                0x72 => (self.hint >> 8) as u8,
                0x73 => self.hint as u8,
                o @ 0..=0x1ffff => self.bios.get(o as usize).copied().unwrap_or(0xff),
                o => self.prg_main(o).map_or(0xff, |i| self.prg[i]),
            },
            0xa1_2000..=0xa1_20ff => match a & 0x3f {
                0x08 => {
                    let v = (self.cd.host_read(cd::MAIN_ACCESS) >> 8) as u8;
                    self.cd_irq();
                    v
                }
                0x09 => self.cd.out as u8,
                r => self.main_reg(r),
            },
            _ => 0xff,
        }
    }

    pub fn main_write8(&mut self, a: u32, v: u8) {
        match a {
            0x20_0000..=0x23_ffff => {
                if let Some(i) = self.word_main(a) {
                    self.word[i] = v;
                }
            }
            0..=0x1f_ffff => {
                if let Some(i) = (a & 0x3ffff >= 0x20000).then(|| self.prg_main(a)).flatten() {
                    self.prg[i] = v;
                }
            }
            0xa1_2000..=0xa1_20ff => self.main_reg_write(a & 0x3f, v),
            _ => {}
        }
    }

    fn comm(&self, r: u32) -> u8 {
        let w = if r < 0x20 {
            self.cmd[(r as usize - 0x10) >> 1]
        } else {
            self.stat[(r as usize - 0x20) >> 1]
        };
        if r & 1 == 0 { (w >> 8) as u8 } else { w as u8 }
    }

    fn mem_mode(&self) -> u8 {
        (self.mode1m as u8) << 2 | (self.dmna as u8) << 1 | self.ret as u8
    }

    fn main_reg(&self, r: u32) -> u8 {
        match r {
            0x00 => (self.mask & 4) << 5 | self.ifl2 as u8,
            0x01 => self.ctrl,
            0x02 => self.wp,
            0x03 => self.bank << 6 | self.mem_mode(),
            0x04 => self.cd.dd & 0xc7,
            0x05 => 0,
            0x06 => (self.hint >> 8) as u8,
            0x07 => self.hint as u8,
            0x0c => (self.stopwatch >> 8) as u8,
            0x0d => self.stopwatch as u8,
            0x0e => self.main_flag,
            0x0f => self.sub_flag,
            0x10..=0x2f => self.comm(r),
            _ => 0,
        }
    }

    fn main_reg_write(&mut self, r: u32, v: u8) {
        match r {
            0x00 => {
                if v & 1 != 0 && self.mask & 4 != 0 {
                    self.ifl2 = true;
                    self.pending |= 4;
                }
            }
            0x01 => {
                if v & 1 != 0 {
                    // The sub-CPU resets on a /RESET 0->1 transition.
                    self.reset_pulse |= self.ctrl & 1 == 0;
                    self.ctrl = v & 3;
                } else {
                    self.ctrl = 2;
                }
            }
            0x02 => self.wp = v,
            0x03 => {
                self.bank = v >> 6;
                if v & 2 != 0 {
                    // 2M: DMNA hands word RAM to the sub-CPU. 1M: requests a swap.
                    self.dmna = true;
                    self.dmna_2m = true;
                    if !self.mode1m {
                        self.ret = false;
                    }
                }
            }
            0x06 => self.hint = (self.hint & 0xff) | (v as u16) << 8,
            0x07 => self.hint = (self.hint & 0xff00) | v as u16,
            0x08 => {
                self.cd.host_read(cd::MAIN_ACCESS);
                self.cd_irq();
            }
            0x0e | 0x0f => self.main_flag = v,
            0x10..=0x1f => {
                let w = &mut self.cmd[(r as usize - 0x10) >> 1];
                *w = if r & 1 == 0 {
                    (*w & 0xff) | (v as u16) << 8
                } else {
                    (*w & 0xff00) | v as u16
                };
            }
            _ => {}
        }
    }

    fn sub_reg(&self, r: u32) -> u8 {
        match r {
            0x00 => self.led,
            0x01 => 1,
            0x02 => self.wp,
            0x03 => self.pm << 3 | self.mem_mode(),
            0x0e => self.main_flag,
            0x0f => self.sub_flag,
            0x10..=0x2f => self.comm(r),
            0x04 => self.cd.dd & 0xc7,
            0x05 => 0,
            0x09 => self.cd.out as u8,
            0x0a => (self.cd.dma_addr >> 8) as u8,
            0x0b => self.cd.dma_addr as u8,
            0x0c => (self.stopwatch >> 8) as u8,
            0x0d => self.stopwatch as u8,
            0x31 => self.timer_reg,
            0x36 => self.cd.dm,
            0x33 => self.mask,
            0x37 => self.cdd_ctrl,
            0x38..=0x41 => self.cdd_status[r as usize - 0x38],
            0x42..=0x4b => self.cdd_cmd[r as usize - 0x42],
            0x4d => self.font_color,
            0x58..=0x67 => self.gfx.reg_read(r),
            0x4e => (self.font_bits >> 8) as u8,
            0x4f => self.font_bits as u8,
            0x50..=0x57 => {
                // Four 1-bit pixels per word, expanded to the two 4-bit colours in $4D.
                let shift = ((r & 6) ^ 6) << 1;
                let bits = (self.font_bits >> shift) & 15;
                let mut data = 0u16;
                for i in 0..4 {
                    let c = if bits & (1 << i) != 0 {
                        self.font_color >> 4
                    } else {
                        self.font_color & 15
                    };
                    data |= (c as u16) << (i * 4);
                }
                if r & 1 == 0 {
                    (data >> 8) as u8
                } else {
                    data as u8
                }
            }
            _ => 0,
        }
    }

    fn sub_reg_write(&mut self, r: u32, v: u8) {
        match r {
            0x00 => self.led = v,
            0x01 => {
                if v & 1 == 0 {
                    self.cd.cdc_reset();
                    self.pcm = Pcm::new();
                    self.cdd_ctrl = 0;
                    self.pending &= !0x30;
                }
            }
            // Sub $FF8002 is read-only (`wp` is Main-CPU only); ignore writes so
            // 16-bit writes to $FF8002 do not wipe Main's write-protect register.
            0x02 => {}
            0x03 => {
                let was_1m = self.mode1m;
                let want_1m = v & 4 != 0;
                self.pm = (v >> 3) & 3;
                if want_1m {
                    self.mode1m = true;
                    self.ret = v & 1 != 0;
                    self.dmna = false;
                    if self.ret {
                        self.dmna_2m = false;
                    }
                } else {
                    self.mode1m = false;
                    let ret = if was_1m {
                        (v & 1 != 0) || !self.dmna_2m
                    } else {
                        self.ret || (v & 1 != 0)
                    };
                    if ret {
                        self.ret = true;
                        self.dmna = false;
                        self.dmna_2m = false;
                    } else {
                        self.ret = false;
                        self.dmna = true;
                    }
                }
            }
            0x0e | 0x0f => self.sub_flag = v,
            0x04 => {
                self.cd.dd = v & 7;
                self.cd.dma_addr = 0;
                self.cd.dma_init();
                self.cd_irq();
            }
            0x05 => self.cd.ar = v & cd::AR_MASK,
            0x07 => {
                self.cd.reg_write(v);
                self.cd_irq();
            }
            0x08 => {
                self.cd.host_read(cd::SUB_ACCESS);
                self.cd_irq();
            }
            0x0a => self.cd.dma_addr = (self.cd.dma_addr & 0xff) | (v as u16) << 8,
            0x0b => self.cd.dma_addr = (self.cd.dma_addr & 0xff00) | v as u16,
            0x0c | 0x0d => self.stopwatch = 0,
            0x20..=0x2f => {
                let w = &mut self.stat[(r as usize - 0x20) >> 1];
                *w = if r & 1 == 0 {
                    (*w & 0xff) | (v as u16) << 8
                } else {
                    (*w & 0xff00) | v as u16
                };
            }
            0x31 => {
                self.timer_reg = v;
                self.timer = if v != 0 { (v as u32 + 1) * TICK } else { 0 };
            }
            0x33 => {
                self.mask = v;
                // Only Level 1 (GFX) is cleared when disabled (GPGX `scd.c`).
                self.pending &= 0xfd | (v & 2);
            }
            0x37 => self.cdd_ctrl = v & 7,
            0x34 | 0x35 => self.cd.fader_write(r == 0x34, v),
            0x42..=0x4b => {
                self.cdd_cmd[r as usize - 0x42] = v & 15;
                if r == 0x4b {
                    self.cdd_process();
                }
            }
            0x4d => self.font_color = v,
            0x4e => self.font_bits = (self.font_bits & 0xff) | (v as u16) << 8,
            0x4f => self.font_bits = (self.font_bits & 0xff00) | v as u16,
            0x58..=0x67 => self.gfx.reg_write(r, v),
            _ => {}
        }
    }

    fn cdd_process(&mut self) {
        self.cd.process(&mut self.cdd_status, &self.cdd_cmd);
    }

    fn cd_irq(&mut self) {
        if std::mem::take(&mut self.cd.irq5) && self.mask & 0x20 != 0 {
            self.pending |= 0x20;
        }
    }

    /// Side-effecting sub registers: CDC data, host data.
    fn sub_reg_mut(&mut self, r: u32) -> Option<u8> {
        let v = match r {
            0x07 => self.cd.reg_read(),
            0x08 => (self.cd.host_read(cd::SUB_ACCESS) >> 8) as u8,
            _ => return None,
        };
        self.cd_irq();
        Some(v)
    }

    /// Copy due CDC DMA bytes to PCM, PRG-RAM or word RAM.
    fn cdc_dma(&mut self, c: u32) {
        let Some(dest) = self.cd.dma_dest() else {
            return;
        };
        // Halt DMA while Main-CPU owns the target memory (GPGX `cdc.c`).
        if (dest == 5 && self.ctrl & 2 != 0) || (dest == 7 && !self.mode1m && self.ret) {
            return;
        }
        let (src, n) = self.cd.dma_due(c);
        let base = self.cd.dma_addr as u32;
        for i in 0..n as u32 {
            let b = self.cd.ram[((src as u32 + i) & 0x3fff) as usize];
            match dest {
                4 => self.pcm.write(0x1000 | (((base << 2) + i) & 0xfff), b),
                5 => self.prg[(((base << 3) + i) & 0x7ffff) as usize] = b,
                _ if self.mode1m => self.word[wm1(!self.ret, ((base << 3) + i) & 0x1ffff)] = b,
                _ => self.word[(((base << 3) + i) & 0x3ffff) as usize] = b,
            }
        }
        let step = if dest == 4 { n >> 2 } else { n >> 3 };
        self.cd.dma_addr = self.cd.dma_addr.wrapping_add(step as u16);
        if n > 0 {
            self.cd.dma_done(n);
        }
        self.cd_irq();
    }

    fn ipl(&self) -> u8 {
        let p = self.pending & self.mask & 0x7e;
        if p == 0 {
            0
        } else {
            7 - p.leading_zeros() as u8
        }
    }
}

struct SubBus<'a>(&'a mut SubHw);

impl M68kBus for SubBus<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        let a = addr & 0xff_ffff;
        if a & 0xff_fe00 == 0xff_8000
            && let Some(v) = self.0.sub_reg_mut(a & 0x1ff)
        {
            return v;
        }
        let h = &*self.0;
        match a {
            0..=0x7_ffff => h.prg[a as usize],
            0x8_0000..=0xb_ffff if h.mode1m => {
                let b = h.word[wm1(!h.ret, (a >> 1) & 0x1_ffff)];
                if a & 1 != 0 { b & 0x0f } else { b >> 4 }
            }
            0x8_0000..=0xb_ffff if !h.ret => h.word[(a & 0x3_ffff) as usize],
            0xc_0000..=0xd_ffff if h.mode1m => h.word[wm1(!h.ret, a)],
            0xfe_0000..=0xfe_ffff if a & 1 != 0 => h.bram[((a >> 1) & 0x1fff) as usize],
            0xfe_0000..=0xfe_ffff => 0xff,
            0xff_0000..=0xff_7fff if a & 1 != 0 => h.pcm.read((a >> 1) & 0x1fff),
            0xff_8000..=0xff_ffff => h.sub_reg(a & 0x1ff),
            _ => 0,
        }
    }

    fn read16(&mut self, addr: u32) -> u16 {
        (self.read8(addr) as u16) << 8 | self.read8(addr | 1) as u16
    }

    fn write8(&mut self, addr: u32, v: u8) {
        let h = &mut *self.0;
        let a = addr & 0xff_ffff;
        match a {
            0..=0x7_ffff => {
                if a >= (h.wp as u32) << 9 {
                    h.prg[a as usize] = v;
                }
            }
            0x8_0000..=0xb_ffff if h.mode1m => {
                let idx = wm1(!h.ret, (a >> 1) & 0x1_ffff);
                let prev = h.word[idx];
                let new = if a & 1 != 0 {
                    (prev & 0xf0) | (v & 0x0f)
                } else {
                    (prev & 0x0f) | (v << 4)
                };
                h.word[idx] = gfx::prio(h.pm, prev, new);
            }
            0x8_0000..=0xb_ffff if !h.ret => h.word[(a & 0x3_ffff) as usize] = v,
            0xc_0000..=0xd_ffff if h.mode1m => h.word[wm1(!h.ret, a)] = v,
            0xfe_0000..=0xfe_ffff if a & 1 != 0 => h.bram[((a >> 1) & 0x1fff) as usize] = v,
            0xff_0000..=0xff_7fff if a & 1 != 0 => h.pcm.write((a >> 1) & 0x1fff, v),
            0xff_8000..=0xff_ffff => h.sub_reg_write(a & 0x1ff, v),
            _ => {}
        }
    }

    fn write16(&mut self, addr: u32, v: u16) {
        let a = addr & 0xff_fffe;
        // PCM and backup RAM only decode the low byte.
        if !(0xfe_0000..=0xff_7fff).contains(&a) {
            self.write8(a, (v >> 8) as u8);
        }
        self.write8(a | 1, v as u8);
    }

    fn irq_ack(&mut self, level: u8) -> Option<u8> {
        self.0.pending &= !(1 << level);
        if level == 2 {
            self.0.ifl2 = false;
        }
        None
    }
}

#[derive(Clone)]
pub struct Scd {
    pub cpu: M68000,
    pub hw: SubHw,
    /// Sub-CPU position within the main line, in units of 1/(12.5 MHz x main MCLK).
    clock: u64,
    main_hz: u64,
    tick: u32,
    cdd: u32,
}

impl Scd {
    pub fn new(bios: &[u8], main_hz: u64) -> Self {
        let mut s = Self {
            cpu: M68000::new(),
            hw: SubHw {
                bios: bios.to_vec(),
                prg: vec![0; 0x80000],
                word: vec![0; 0x40000],
                bram: vec![0; 0x2000],
                pcm: Pcm::new(),
                ifl2: false,
                ctrl: 2,
                wp: 0,
                bank: 0,
                mode1m: false,
                ret: true,
                dmna: false,
                dmna_2m: false,
                pm: 0,
                main_flag: 0,
                sub_flag: 0,
                cmd: [0; 8],
                stat: [0; 8],
                hint: u16::from_be_bytes([
                    *bios.get(0x72).unwrap_or(&0xff),
                    *bios.get(0x73).unwrap_or(&0xff),
                ]),
                led: 0,
                timer_reg: 0,
                timer: 0,
                mask: 0,
                pending: 0,
                stopwatch: 0,
                font_color: 0,
                font_bits: 0,
                cdd_ctrl: 0,
                cdd_status: [0; 10],
                cdd_cmd: [0; 10],
                reset_pulse: false,
                cd: Cd::new(None),
                gfx: Gfx::default(),
            },
            clock: 0,
            main_hz,
            tick: 0,
            cdd: 0,
        };
        s.hw.cdd_process();
        s
    }

    /// Power-on: the sub-CPU is held in reset until the main CPU releases it.
    pub fn reset(&mut self) {
        let bios = std::mem::take(&mut self.hw.bios);
        let bram = std::mem::take(&mut self.hw.bram);
        let (mut prg, mut word) = (
            std::mem::take(&mut self.hw.prg),
            std::mem::take(&mut self.hw.word),
        );
        prg.fill(0);
        word.fill(0);
        let disc = self.hw.cd.disc.take();
        *self = Self::new(&bios, self.main_hz);
        self.insert(disc);
        // Keep frontend-visible allocations stable.
        (self.hw.prg, self.hw.word, self.hw.bram) = (prg, word, bram);
    }

    /// Insert (or with `None`, eject) a disc image.
    pub fn insert(&mut self, disc: Option<Disc>) {
        self.hw.cd = Cd::new(disc);
        self.hw.cdd_process();
    }

    /// Run the sub-CPU to main MCLK `target` within the current line.
    pub fn run(&mut self, target: u32) {
        let end = target as u64 * SUB_HZ;
        while self.clock < end {
            if std::mem::take(&mut self.hw.reset_pulse) {
                self.cpu.reset(&mut SubBus(&mut self.hw));
            }
            let c = if self.hw.ctrl & 3 == 1 {
                self.cpu.ipl = self.hw.ipl();
                self.cpu.step(&mut SubBus(&mut self.hw)).max(4)
            } else {
                // Held or bus-requested: let the timers run.
                64
            };
            self.clock += c as u64 * self.main_hz;
            self.clock_devices(c);
        }
    }

    /// Rebase the clock at the end of a main line of `mclk` cycles.
    pub fn end_line(&mut self, mclk: u32) {
        self.clock = self.clock.saturating_sub(mclk as u64 * SUB_HZ);
    }

    fn clock_devices(&mut self, c: u32) {
        let h = &mut self.hw;
        h.cd.cycles += c as u64;
        h.cdc_dma(c);
        self.tick += c;
        while self.tick >= TICK {
            self.tick -= TICK;
            h.pcm.tick();
            h.stopwatch = (h.stopwatch + 1) & 0xfff;
        }
        if h.timer != 0 {
            if h.timer <= c {
                h.timer += (h.timer_reg as u32 + 1) * TICK - c;
                if h.mask & 8 != 0 {
                    h.pending |= 8;
                }
            } else {
                h.timer -= c;
            }
        }
        // The ASIC owns word RAM in 1M mode or when 2M RAM is assigned to the sub CPU.
        if h.gfx.busy && (h.mode1m || !h.ret) && h.gfx.tick(c, &mut h.word, h.pm) && h.mask & 2 != 0
        {
            h.pending |= 2;
        }
        self.cdd += c;
        if self.cdd >= CDD_PERIOD {
            self.cdd -= CDD_PERIOD;
            h.cd.update(&h.cdd_cmd);
            h.cd_irq();
            if h.cdd_ctrl & 4 != 0 {
                h.pending |= 0x10;
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.cpu.save(w);
        let h = &self.hw;
        w.bytes(&h.prg);
        w.bytes(&h.word);
        w.bytes(&h.bram);
        h.pcm.save(w);
        for b in [h.ifl2, h.mode1m, h.ret, h.dmna, h.dmna_2m, h.reset_pulse] {
            w.bool(b);
        }
        let bytes = [
            h.ctrl,
            h.wp,
            h.bank,
            h.pm,
            h.main_flag,
            h.sub_flag,
            h.led,
            h.timer_reg,
            h.mask,
            h.pending,
            h.font_color,
            h.cdd_ctrl,
        ];
        w.bytes(&bytes);
        w.u16s(&h.cmd);
        w.u16s(&h.stat);
        for v in [h.hint, h.stopwatch, h.font_bits] {
            w.u16(v);
        }
        w.bytes(&h.cdd_status);
        w.bytes(&h.cdd_cmd);
        for v in [h.timer, self.tick, self.cdd] {
            w.u32(v);
        }
        w.u64(self.clock);
        h.cd.save(w);
        h.gfx.save(w);
    }

    /// Take `other`'s state, copying RAM into this machine's allocations.
    pub fn adopt(&mut self, mut other: Scd) {
        for (dst, src) in [
            (&mut self.hw.prg, &mut other.hw.prg),
            (&mut self.hw.word, &mut other.hw.word),
            (&mut self.hw.bram, &mut other.hw.bram),
        ] {
            dst.copy_from_slice(src);
            std::mem::swap(dst, src);
        }
        *self = other;
    }

    /// Restore into `self`; RAM is copied in place so frontend pointers stay valid.
    pub fn load(&mut self, r: &mut StateReader) -> bool {
        self.load_with(r, false)
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) -> bool {
        self.load_with(r, true)
    }

    fn load_with(&mut self, r: &mut StateReader, legacy_cpu: bool) -> bool {
        let mut cpu = self.cpu.clone();
        if legacy_cpu {
            cpu.load_legacy(r);
        } else {
            cpu.load(r);
        }
        let mut n = SubHw {
            bios: Vec::new(),
            ..self.hw.clone()
        };
        r.bytes_into(&mut n.prg);
        r.bytes_into(&mut n.word);
        r.bytes_into(&mut n.bram);
        n.pcm.load(r);
        [n.ifl2, n.mode1m, n.ret, n.dmna] = [r.bool(), r.bool(), r.bool(), r.bool()];
        n.dmna_2m = if legacy_cpu { !n.ret } else { r.bool() };
        n.reset_pulse = r.bool();
        let mut b = [0u8; 12];
        r.bytes_into(&mut b);
        [
            n.ctrl,
            n.wp,
            n.bank,
            n.pm,
            n.main_flag,
            n.sub_flag,
            n.led,
            n.timer_reg,
            n.mask,
            n.pending,
            n.font_color,
            n.cdd_ctrl,
        ] = b;
        r.u16s_into(&mut n.cmd);
        r.u16s_into(&mut n.stat);
        [n.hint, n.stopwatch, n.font_bits] = [r.u16(), r.u16(), r.u16()];
        r.bytes_into(&mut n.cdd_status);
        r.bytes_into(&mut n.cdd_cmd);
        let [timer, tick, cdd] = [r.u32(), r.u32(), r.u32()];
        let clock = r.u64();
        if !n.cd.load(r)
            || !n.gfx.load(r)
            || r.bad
            || n.bank > 3
            || n.pm > 3
            || tick >= TICK
            || cdd >= CDD_PERIOD
        {
            return false;
        }
        self.cpu = cpu;
        self.hw.prg.copy_from_slice(&n.prg);
        self.hw.word.copy_from_slice(&n.word);
        self.hw.bram.copy_from_slice(&n.bram);
        n.bios = std::mem::take(&mut self.hw.bios);
        n.prg = std::mem::take(&mut self.hw.prg);
        n.word = std::mem::take(&mut self.hw.word);
        n.bram = std::mem::take(&mut self.hw.bram);
        n.timer = timer;
        self.hw = n;
        (self.tick, self.cdd, self.clock) = (tick, cdd, clock);
        true
    }
}
