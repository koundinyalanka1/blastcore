//! Sega Genesis / Mega Drive system: 68000 + Z80 buses, scheduler and audio mix.

pub mod cart;
pub mod io;
pub mod svp;
pub mod vdp;

use crate::chips::{
    blip::{Blip, Delay},
    dc_block::DcBlock,
    psg,
    psg::Psg,
    ym2612::Ym2612,
};
use crate::cpu::{
    m68000::{M68kBus, M68000},
    z80::{Z80, Z80Bus},
};
use crate::scd::Scd;
use crate::state::{StateReader, StateWriter};
use cart::Cart;
use io::{Gun, Io, button};
use std::collections::VecDeque;
use vdp::{LINE_MCLK, Vdp};

pub const NTSC_MCLK: u32 = 53_693_175;
pub const PAL_MCLK: u32 = 53_203_424;
const YM_DIV: u32 = 7 * 144;
/// Master clocks per YM2612 internal clock.
const YM_CLK: u32 = 7 * 6;
const PSG_DIV: u32 = 15 * 16;
const STATE_MAGIC: &[u8; 8] = b"SMGEN\x00\x00\x11";
/// Earlier versions: 16 without I2C EEPROM / J-Cart state,
/// 15 without band-limited PSG and full YM2612 state,
/// 14 also without the Z80 MEMPTR, 13 also without the sound clock,
/// 12 also without the output filter.
const STATE_MAGIC_10: &[u8; 8] = b"SMGEN\x00\x00\x10";
const STATE_MAGIC_0F: &[u8; 8] = b"SMGEN\x00\x00\x0f";
const STATE_MAGIC_0E: &[u8; 8] = b"SMGEN\x00\x00\x0e";
const STATE_MAGIC_0D: &[u8; 8] = b"SMGEN\x00\x00\x0d";
const STATE_MAGIC_0C: &[u8; 8] = b"SMGEN\x00\x00\x0c";

/// The YM2612 and the PSG run to each CPU access of either chip, as GPGX's
/// `fm_update` and `psg_update` do, and to the end of every line. A YM2612
/// sample starts every `YM_DIV` and a PSG tick comes every `PSG_DIV` master
/// clocks, counted from power-on; an access affects the samples and ticks
/// from its time on. An output sample is mixed once both chips have passed
/// it.
#[derive(Clone, Debug)]
struct SoundClock {
    /// Frame-relative master clock at which the next YM2612 sample starts.
    ym_next: u32,
    /// Frame-relative master clock of the next PSG tick.
    psg_next: u32,
    /// End of the output sample whose PSG transitions are being band-limited.
    psg_end: u32,
    psg_blip: Blip,
    /// Delays FM/CD output by `blip::DELAY` samples so it stays phase-aligned with `psg_blip`.
    fm_delay: Delay,
    /// Samples of each chip waiting for the other's.
    ym_out: VecDeque<(i32, i32)>,
    psg_out: VecDeque<(i32, i32)>,
}

/// Samples a chip can be ahead of the other: a line holds fewer than four.
const SOUND_QUEUE: usize = 8;

impl SoundClock {
    fn new() -> Self {
        Self {
            ym_next: 0,
            psg_next: 0,
            psg_end: YM_DIV,
            psg_blip: Blip::new(),
            fm_delay: Delay::new(),
            ym_out: VecDeque::with_capacity(SOUND_QUEUE),
            psg_out: VecDeque::with_capacity(SOUND_QUEUE),
        }
    }

    fn rebase(&mut self, mclk: u32) {
        self.ym_next -= mclk;
        self.psg_next -= mclk;
        self.psg_end -= mclk;
    }

    fn save(&self, w: &mut StateWriter) {
        w.u32(self.psg_end);
        self.psg_blip.save(w);
        self.fm_delay.save(w);
        for q in [&self.ym_out, &self.psg_out] {
            w.u8(q.len() as u8);
            for i in 0..SOUND_QUEUE {
                let (l, r) = q.get(i).copied().unwrap_or_default();
                w.i32(l);
                w.i32(r);
            }
        }
    }

    fn load(&mut self, r: &mut StateReader) -> bool {
        self.psg_end = r.u32();
        self.psg_blip.load(r);
        self.fm_delay.load(r);
        let mut ok = true;
        for q in [&mut self.ym_out, &mut self.psg_out] {
            let n = r.u8() as usize;
            ok &= n <= SOUND_QUEUE;
            q.clear();
            for i in 0..SOUND_QUEUE {
                let v = (r.i32(), r.i32());
                if i < n {
                    q.push_back(v);
                }
            }
        }
        ok && self.psg_next < self.psg_end.saturating_add(PSG_DIV)
    }

    fn load_legacy(&mut self, r: &mut StateReader) -> bool {
        self.psg_end = r.u32();
        let _ = (r.i32(), r.i32(), r.i32()); // legacy psg_sum
        self.psg_blip.clear();
        self.fm_delay.clear();
        let mut ok = true;
        for q in [&mut self.ym_out, &mut self.psg_out] {
            let n = r.u8() as usize;
            ok &= n <= SOUND_QUEUE;
            q.clear();
            for i in 0..SOUND_QUEUE {
                let v = (r.i32(), r.i32());
                if i < n {
                    q.push_back(v);
                }
            }
        }
        ok && self.psg_next < self.psg_end.saturating_add(PSG_DIV)
    }
}

pub struct Hw {
    /// 64 KiB work RAM; byte at address `a` is stored at `a ^ 1` (GPGX layout).
    pub ram: Vec<u8>,
    pub zram: Vec<u8>,
    pub cart: Cart,
    pub vdp: Vdp,
    pub psg: Psg,
    pub ym: Ym2612,
    pub io: Io,
    z80_busreq: bool,
    z80_reset: bool,
    z80_bank: u32,
    z80_irq: bool,
    line_cycle: u32,
    stall: u32,
    /// 68000 PC at the current data read.
    pc: u32,
    /// Frame-relative master clock of the line start and the Z80's position.
    frame_mclk: u32,
    z80_cycle: u32,
    /// 68000-bus accesses made by the current Z80 instruction.
    z80_bus_wait: u32,
    /// Frame master clock the current 68000-memory DMA chunk ends at.
    dma_end: u32,
    /// The Z80 waits for a 68000-memory DMA that runs past this line (GPGX `zstate & 4`).
    z80_dma_wait: bool,
    /// Frame-relative master clock at which the YM2612 BUSY flag clears.
    ym_busy: u32,
    /// Frame master clock that sets the interrupt acknowledge wait states
    /// (its E-clock phase is only worked out when an interrupt is taken).
    irq_mclk: i64,
    /// The 68000 opcode executing, for instruction-timed status reads.
    op: u16,
    /// Interrupt level the 68000 keeps seeing for one more instruction after
    /// a VDP register write enables a pending interrupt (GPGX `m68k_set_irq_delay`).
    irq_hold: Option<(u8, u8)>,
    irq_delaying: bool,
    /// After a delayed interrupt, GPGX keeps the level raised by the first
    /// write and ignores a change made by the delayed instruction until the
    /// next VDP interrupt event: (level seen, VDP level when it was stale).
    irq_stale: Option<(u8, u8)>,
    /// Sega Pico registers at `$800000` (replaces the `$A1xxxx` I/O area).
    pub pico: Option<Pico>,
    /// Sega CD hardware; the BIOS replaces the cartridge at `$000000`.
    pub scd: Option<Box<Scd>>,
    /// Virtua Racing's SVP chip.
    pub svp: Option<Box<svp::Svp>>,
    snd: SoundClock,
}

/// Pico tablet state. Pen coordinates use GPGX's ranges: X `$03C-$17C`, Y `$1FC-$2F7`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pico {
    pub pen_x: u16,
    pub pen_y: u16,
    /// Storyware page, 0 (closed) to 7.
    pub page: u8,
    prev: u16,
}

impl Hw {
    fn pico_read(&self, p: &Pico, a: u32) -> u8 {
        match a & 0xff {
            0x01 => (self.io.version() & 0xc0) >> 1,
            0x03 => !(self.io.buttons[0] as u8),
            0x05 => (p.pen_x >> 8) as u8,
            0x07 => p.pen_x as u8,
            0x09 => (p.pen_y >> 8) as u8,
            0x0b => p.pen_y as u8,
            0x0d => ((1u16 << p.page) - 1) as u8,
            0x12 => 0x80, // ADPCM idle
            _ => 0xff,
        }
    }
}

impl Hw {
    /// Run the YM2612 to frame master clock `t`: every sample that starts
    /// before it (GPGX `fm_update`).
    fn ym_to(&mut self, t: u32) {
        while self.snd.ym_next < t {
            let s = self.ym.clock();
            self.snd.ym_out.push_back(s);
            self.snd.ym_next += YM_DIV;
        }
    }

    /// Run the PSG to frame master clock `t`: every tick before it (GPGX
    /// `psg_update`), band-limited into each output sample.
    fn psg_to(&mut self, t: u32) {
        let s = &mut self.snd;
        loop {
            if s.psg_end <= s.psg_next && s.psg_end <= t {
                s.psg_out.push_back(s.psg_blip.step());
                s.psg_end += YM_DIV;
            } else if s.psg_next < t && s.psg_next < s.psg_end {
                let frac = YM_DIV.saturating_sub(s.psg_end - s.psg_next);
                self.psg.tick();
                let (l, r) = self.psg.output();
                s.psg_blip.set(psg::to_mix(l), psg::to_mix(r), frac, YM_DIV);
                s.psg_next += PSG_DIV;
            } else {
                break;
            }
        }
    }

    /// GPGX: a DMA from Sega CD word RAM, or from the SVP cartridge bus
    /// (`$000000-$3FFFFF`), gets each word one access late, so the first
    /// destination word keeps its contents and the last source word is lost.
    fn dma_latency(&self) -> bool {
        let src = self.vdp.regs[23];
        (self.scd.is_some() && src & 0x70 == 0x10) || (self.svp.is_some() && src & 0x60 == 0)
    }

    /// BUSACK line: low only while the bus is granted and the Z80 is out of reset.
    fn busack(&self) -> bool {
        !(self.z80_busreq && !self.z80_reset)
    }

    fn z80_running(&self) -> bool {
        !self.z80_busreq && !self.z80_reset
    }

    /// `cpu` reads see status as of the end of the instruction, as in GPGX.
    fn vdp_read(&mut self, a: u32, cpu: bool) -> u16 {
        if !cpu && a & 0xe0 != 0 {
            return 0xffff;
        }
        let cycle = if cpu { self.line_cycle } else { self.z80_cycle };
        match a & 0x1c {
            0 => self.vdp.read_data(),
            4 if cpu => {
                let end = self.line_cycle + crate::cpu::m68000::base_cycles(self.op) * 7;
                // Unused bits return the prefetched word at the 68000 PC.
                let pc = self.pc & 0xff_fffe;
                let pre = (self.peek(pc) as u16) << 8 | self.peek(pc + 1) as u16;
                self.vdp.read_status(end, false) & 0x3ff | pre & 0xfc00
            }
            4 => self.vdp.read_status(cycle, false) & 0x3ff | 0xfc00,
            8 | 0xc => self.vdp.hv_counter(cycle),
            _ => 0xffff,
        }
    }

    fn vdp_write(&mut self, a: u32, v: u16, cpu: bool, even_byte: bool) {
        if !cpu && a & 0xe0 != 0 {
            return;
        }
        let cycle = if cpu { self.line_cycle } else { self.z80_cycle };
        match a & 0x1c {
            0 => {
                // A later access in the same instruction sees the wait.
                let wait = self.vdp.write_data(v, cycle, cpu);
                if cpu {
                    self.stall += wait;
                    self.line_cycle += wait;
                }
            }
            4 => {
                let before = self.vdp.ipl();
                if cpu && !self.irq_delaying && !self.vdp.pending() && v & 0xfe00 == 0x8000 {
                    self.irq_stale = None;
                }
                let dma = self.vdp.write_ctrl(v, cycle);
                // MOVE.L may be mid-instruction, so GPGX raises its IRQ at once.
                if cpu
                    && !self.irq_delaying
                    && self.op & 0xf000 != 0x2000
                    && self.vdp.ipl() > before
                {
                    self.irq_hold = Some((before, self.vdp.ipl()));
                }
                if dma {
                    if self.dma_latency() {
                        self.vdp.skip_first_dma_word();
                    }
                    if let Some(end) = self.mem_dma(cycle) {
                        if cpu {
                            self.stall += end.saturating_sub(self.line_cycle);
                        }
                    }
                }
            }
            0x10 | 0x14 => {
                if even_byte {
                    return;
                }
                let t = self.frame_mclk + cycle;
                self.psg_to(t);
                self.psg.write(v as u8);
                let (l, r) = self.psg.output();
                let frac = YM_DIV
                    .saturating_sub(self.snd.psg_end.saturating_sub(t))
                    .min(YM_DIV - 1);
                self.snd
                    .psg_blip
                    .set(psg::to_mix(l), psg::to_mix(r), frac, YM_DIV);
            }
            _ => {}
        }
    }

    /// Runs the next chunk of a 68000-memory DMA; returns the line-relative
    /// master clock the 68000 is held until.
    fn mem_dma(&mut self, cycle: u32) -> Option<u32> {
        let mut cur = cycle;
        let mut last_end = None;
        while let Some((dma, end)) = self.vdp.mem_dma(cur) {
            let mut src = dma.src;
            for _ in 0..dma.len {
                let w = self.dma_read(src);
                self.vdp.dma_word(w, end);
                src = (src & 0xfe_0000) | (src.wrapping_add(2) & 0x1_ffff);
            }
            let started_next = self.vdp.dma_chunk_done(end);
            self.dma_end = self.frame_mclk + end;
            last_end = Some(end);
            if started_next {
                if self.dma_latency() {
                    self.vdp.skip_first_dma_word();
                }
                cur = end;
            } else {
                break;
            }
        }
        last_end
    }

    fn dma_read(&mut self, a: u32) -> u16 {
        let a = a & 0xff_fffe;
        if a < 0x40_0000 {
            if let Some(s) = &mut self.scd {
                (s.hw.main_read8(a) as u16) << 8 | s.hw.main_read8(a + 1) as u16
            } else if let Some(w) = self.svp.as_ref().and_then(|s| s.read16(a)) {
                w
            } else {
                (self.cart.read8(a) as u16) << 8 | self.cart.read8(a + 1) as u16
            }
        } else if a < 0x80_0000 {
            if let (None, Some(hi), Some(lo)) = (
                &self.scd,
                self.cart.linear_ext_read(a),
                self.cart.linear_ext_read(a + 1),
            ) {
                (hi as u16) << 8 | lo as u16
            } else {
                0
            }
        } else if (0xa0_0000..0xa1_0000).contains(&a) {
            if !self.busack() {
                0xffff
            } else {
                let i = (a & 0xffff) as usize;
                (self.ram[i + 1] as u16) << 8 | self.ram[i] as u16
            }
        } else if (0xa1_0000..=0xa1_001f).contains(&a) {
            self.io.now = self.frame_mclk + self.line_cycle;
            let b = self.io.read((a >> 1) & 0xf) as u16;
            b << 8 | b
        } else {
            let i = (a & 0xffff) as usize;
            (self.ram[i + 1] as u16) << 8 | self.ram[i] as u16
        }
    }

    /// A 68000 access to the Z80 bus waits one CPU cycle.
    /// GPGX `z80_request_68k_bus_access`: a Z80 access to the 68000 bus
    /// (bank window or VDP) waits 3 Z80 cycles on average.
    /// It first waits for a 68000-memory DMA to release the bus; `run_z80`
    /// applies the waits after the instruction's own cycles, as GPGX does.
    fn z80_bus_access(&mut self) {
        let dma_end = self.dma_end.saturating_sub(self.frame_mclk);
        self.z80_cycle = self.z80_cycle.max(dma_end) + 3 * 15;
        self.z80_bus_wait += 1;
    }

    fn z80_wait(&mut self) {
        self.stall += 7;
        self.line_cycle += 7;
    }

    fn peek(&self, a: u32) -> u8 {
        match a & 0xff_ffff {
            a @ 0..=0x3f_ffff => {
                if let Some(s) = &self.scd {
                    s.hw.main_peek8(a)
                } else {
                    self.cart.read8(a)
                }
            }
            a @ 0x40_0000..=0x7f_ffff if self.scd.is_none() => {
                self.cart.linear_ext_read(a).unwrap_or(0)
            }
            a @ 0xe0_0000.. => self.ram[((a & 0xffff) ^ 1) as usize],
            _ => 0,
        }
    }

    fn z80_area_read(&mut self, a: u32, z80: bool) -> u8 {
        match a & 0x7fff {
            0..=0x3fff => self.zram[(a & 0x1fff) as usize],
            // A discrete YM2612 drives status only at port 0, with BUSY held for
            // 32 FM clocks after a data write (GPGX `YM2612_Read`).
            0x4000..=0x5fff if a & 3 == 0 => {
                self.ym_to(self.ym_time(z80));
                self.ym.status()
                    | if self.ym_time(z80) < self.ym_busy {
                        0x80
                    } else {
                        0
                    }
            }
            0x4000..=0x5fff => 0,
            _ => 0xff,
        }
    }

    fn ym_time(&self, z80: bool) -> u32 {
        self.frame_mclk + if z80 { self.z80_cycle } else { self.line_cycle }
    }

    fn z80_area_write(&mut self, a: u32, v: u8, z80: bool) {
        match a & 0x7fff {
            0..=0x3fff => self.zram[(a & 0x1fff) as usize] = v,
            0x4000..=0x5fff => {
                self.ym_to(self.ym_time(z80));
                if a & 1 != 0 {
                    self.ym_busy = (self.ym_time(z80).div_ceil(YM_CLK) + 32) * YM_CLK;
                }
                self.ym.write((a & 3) as u8, v)
            }
            0x6000..=0x60ff => {
                self.z80_bank = ((self.z80_bank >> 1) | ((v as u32 & 1) << 23)) & 0xff_8000;
            }
            0x7f00..=0x7fff if z80 => self.vdp_write(a, v as u16 * 0x101, false, a & 1 == 0),
            _ => {}
        }
    }

    fn set_z80_reset(&mut self, asserted: bool, z80: Option<&mut Z80>) {
        if asserted {
            self.ym_to(self.frame_mclk + self.line_cycle);
            self.ym.reset();
            self.ym_busy = 0;
            if !self.z80_reset {
                if let Some(z) = z80 {
                    z.reset();
                }
            }
        }
        self.z80_reset = asserted;
    }

    /// A Z80 BUSREQ (`false`) or RESET (`true`) write and whether it asserts the line.
    fn sys_write8(a: u32, v: u8) -> Option<(bool, bool)> {
        if a & 1 != 0 {
            return None;
        }
        match a & 0xff_ff00 {
            0xa1_1100 => Some((false, v & 1 != 0)),
            0xa1_1200 => Some((true, v & 1 == 0)),
            _ => None,
        }
    }
}

/// Defers Z80 BUSREQ/RESET writes from the 68000 bus to the scheduler.
struct MainBus<'a> {
    hw: &'a mut Hw,
    z80_ctl: Option<(bool, bool)>,
}

impl M68kBus for MainBus<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        let a = addr & 0xff_ffff;
        let hw = &mut *self.hw;
        if let Some(s) = hw
            .scd
            .as_mut()
            .filter(|_| a < 0x40_0000 || (0xa1_2000..=0xa1_20ff).contains(&a))
        {
            return s.hw.main_read8(a);
        }
        if let Some(p) = hw.pico {
            match a {
                0x80_0000..=0x80_ffff => return hw.pico_read(&p, a),
                0xa1_0000..=0xa1_ffff => return 0xff,
                _ => {}
            }
        }
        if let Some(v) = hw.svp.as_mut().and_then(|s| {
            if a & 0xff_ff00 == 0xa1_5000 {
                s.reg_read8(a)
            } else {
                s.read8(a)
            }
        }) {
            return v;
        }
        match a {
            0..=0x3f_ffff => hw
                .cart
                .read8_bus(a, hw.io.jcart_pads)
                .unwrap_or_else(|| hw.peek(hw.pc | (a & 1))),
            0x40_0000..=0x7f_ffff => hw.cart.linear_ext_read(a).unwrap_or(0xff),
            // Without the bus (or while Z80 is in reset), the Z80 area is open bus.
            0xa0_0000..=0xa0_ffff if hw.busack() => hw.peek(hw.pc | (a & 1)),
            0xa0_0000..=0xa0_ffff => {
                hw.z80_wait();
                hw.z80_area_read(a, false)
            }
            0xa1_0000..=0xa1_001f => {
                hw.io.now = hw.frame_mclk + hw.line_cycle;
                hw.io.read((a >> 1) & 0xf)
            }
            // Unused bits return the prefetched opcode (GPGX, Time Killers).
            0xa1_1100..=0xa1_11ff if a & 1 == 0 => hw.peek(hw.pc) & 0xfe | hw.busack() as u8,
            0xa1_1100..=0xa1_11ff => hw.peek(hw.pc | 1),
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => {
                let w = hw.vdp_read(a, true);
                if a & 1 == 0 { (w >> 8) as u8 } else { w as u8 }
            }
            0xe0_0000..=0xff_ffff => hw.ram[((a & 0xffff) ^ 1) as usize],
            _ => 0xff,
        }
    }

    fn read16(&mut self, addr: u32) -> u16 {
        let a = addr & 0xff_fffe;
        let hw = &mut *self.hw;
        if let Some(p) = hw.pico {
            match a {
                0x80_0000..=0x80_ffff => {
                    let hi = hw.pico_read(&p, a) as u16;
                    let lo = hw.pico_read(&p, a + 1) as u16;
                    return hi << 8 | lo;
                }
                0xa1_0000..=0xa1_ffff => return 0xffff,
                _ => {}
            }
        }
        if let Some(v) = hw.svp.as_mut().and_then(|s| {
            if a & 0xff_ff00 == 0xa1_5000 {
                s.reg_read16(a)
            } else {
                s.read16(a)
            }
        }) {
            return v;
        }
        match a {
            0..=0x3f_ffff if hw.scd.is_none() => {
                if let Some(w) = hw.cart.read16(a, hw.io.jcart_pads) {
                    w
                } else {
                    (self.read8(a) as u16) << 8 | self.read8(a + 1) as u16
                }
            }
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => hw.vdp_read(a, true),
            0xe0_0000..=0xff_ffff => {
                let i = (a & 0xffff) as usize;
                (hw.ram[i + 1] as u16) << 8 | hw.ram[i] as u16
            }
            0xa0_0000..=0xa0_ffff if hw.busack() => {
                let pc = hw.pc & 0xff_fffe;
                (hw.peek(pc) as u16) << 8 | hw.peek(pc + 1) as u16
            }
            0xa0_0000..=0xa0_ffff => {
                hw.z80_wait();
                hw.z80_area_read(a, false) as u16 * 0x101
            }
            0xa1_0000..=0xa1_001f => {
                hw.io.now = hw.frame_mclk + hw.line_cycle;
                let d = hw.io.read((a >> 1) & 0xf) as u16;
                d << 8 | d
            }
            0xa1_1100..=0xa1_11ff => {
                let pc = hw.pc & 0xff_fffe;
                let pre = (hw.peek(pc) as u16) << 8 | hw.peek(pc + 1) as u16;
                pre & 0xfeff | (hw.busack() as u16) << 8
            }
            _ => (self.read8(a) as u16) << 8 | self.read8(a + 1) as u16,
        }
    }

    fn write8(&mut self, addr: u32, v: u8) {
        let a = addr & 0xff_ffff;
        let hw = &mut *self.hw;
        if let Some(s) = hw
            .scd
            .as_mut()
            .filter(|_| a < 0x40_0000 || (0xa1_2000..=0xa1_20ff).contains(&a))
        {
            return s.hw.main_write8(a, v);
        }
        if hw.pico.is_some() && (0x80_0000..=0xa1_ffff).contains(&a) {
            return;
        }
        if hw.svp.as_mut().is_some_and(|s| s.write8(a, v)) {
            return;
        }
        match a {
            0..=0x3f_ffff => hw.cart.write8(a, v),
            0xa0_0000..=0xa0_ffff if hw.busack() => {}
            0xa0_0000..=0xa0_ffff => {
                hw.z80_wait();
                hw.z80_area_write(a, v, false)
            }
            0xa1_0000..=0xa1_001f if a & 1 != 0 => {
                hw.io.now = hw.frame_mclk + hw.line_cycle;
                hw.io.write((a >> 1) & 0xf, v)
            }
            0xa1_1100..=0xa1_12ff => {
                if let Some(ctl) = Hw::sys_write8(a, v) {
                    self.z80_ctl = Some(ctl);
                }
            }
            0xa1_30f0..=0xa1_30ff if a & 1 != 0 => hw.cart.write_reg(a, v),
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => {
                hw.vdp_write(a, v as u16 * 0x101, true, a & 1 == 0)
            }
            0xe0_0000..=0xff_ffff => hw.ram[((a & 0xffff) ^ 1) as usize] = v,
            _ => {}
        }
    }

    fn write16(&mut self, addr: u32, v: u16) {
        let a = addr & 0xff_fffe;
        let hw = &mut *self.hw;
        if let Some(s) = hw
            .scd
            .as_mut()
            .filter(|_| a < 0x40_0000 || (0xa1_2000..=0xa1_20ff).contains(&a))
        {
            s.hw.main_write8(a, (v >> 8) as u8);
            return s.hw.main_write8(a | 1, v as u8);
        }
        if hw.pico.is_some() && (0x80_0000..=0xa1_ffff).contains(&a) {
            return;
        }
        if let Some(s) = &mut hw.svp {
            if a & 0xff_ff00 == 0xa1_5000 {
                return s.reg_write16(a, v);
            }
            if s.write16(a, v) {
                return;
            }
        }
        match a {
            0..=0x3f_ffff if hw.cart.write16(a, v) => {}
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => hw.vdp_write(a, v, true, false),
            0xe0_0000..=0xff_ffff => {
                let i = (a & 0xffff) as usize;
                hw.ram[i] = v as u8;
                hw.ram[i + 1] = (v >> 8) as u8;
            }
            0xa1_0000..=0xa1_001f => {
                hw.io.now = hw.frame_mclk + hw.line_cycle;
                hw.io.write((a >> 1) & 0xf, v as u8)
            }
            0xa1_1100..=0xa1_12ff => {
                if let Some(ctl) = Hw::sys_write8(a, (v >> 8) as u8) {
                    self.z80_ctl = Some(ctl);
                }
            }
            0xa1_30f0..=0xa1_30ff => hw.cart.write_reg(a | 1, v as u8),
            0xa0_0000..=0xa0_ffff if hw.busack() => {}
            0xa0_0000..=0xa0_ffff => {
                hw.z80_wait();
                hw.z80_area_write(a, (v >> 8) as u8, false)
            }
            _ => {
                self.write8(a, (v >> 8) as u8);
                self.write8(a + 1, v as u8);
            }
        }
    }

    fn opcode(&mut self, op: u16) {
        self.hw.op = op;
    }

    fn data_pc(&mut self, pc: u32) {
        self.hw.pc = pc;
    }

    fn irq_ack(&mut self, level: u8) -> Option<u8> {
        // GPGX: 44 cycles plus 6-15 wait cycles set by E-clock alignment.
        const WAIT: [u32; 10] = [6, 15, 14, 13, 12, 11, 10, 9, 8, 7];
        let e_phase = self.hw.irq_mclk.div_euclid(7).rem_euclid(10);
        self.hw.stall += WAIT[e_phase as usize] * 7;
        self.hw.vdp.ack(level);
        self.hw.irq_stale = None;
        None
    }

    fn tas_writeback(&self) -> bool {
        false
    }
}

struct ZBus<'a>(&'a mut Hw);

impl Z80Bus for ZBus<'_> {
    fn read(&mut self, a: u16) -> u8 {
        let hw = &mut *self.0;
        match a {
            0..=0x7eff => hw.z80_area_read(a as u32, true),
            0x7f00..=0x7fff => {
                hw.z80_bus_access();
                if a & 0xe0 != 0 {
                    return 0xff;
                }
                let w = hw.vdp_read(a as u32, false);
                if a & 1 == 0 { (w >> 8) as u8 } else { w as u8 }
            }
            _ => {
                hw.z80_bus_access();
                let addr = hw.z80_bank | (a as u32 & 0x7fff);
                // Z80 cannot read its own area, BUSACK or 68000 work RAM through the bank window.
                if (0xa0_0000..0xa1_0000).contains(&addr)
                    || (0xa1_1100..=0xa1_11ff).contains(&addr)
                    || addr >= 0xe0_0000
                {
                    return 0xff;
                }
                if (0xc0_0000..=0xdf_ffff).contains(&addr) && addr & 0xe7_00e0 == 0xc0_0000 {
                    let w = hw.vdp_read(addr, false);
                    return if addr & 1 == 0 {
                        (w >> 8) as u8
                    } else {
                        w as u8
                    };
                }
                MainBus { hw, z80_ctl: None }.read8(addr)
            }
        }
    }

    fn write(&mut self, a: u16, v: u8) {
        let hw = &mut *self.0;
        if a < 0x7f00 {
            hw.z80_area_write(a as u32, v, true);
        } else if a < 0x8000 {
            hw.z80_bus_access();
            hw.z80_area_write(a as u32, v, true);
        } else {
            hw.z80_bus_access();
            let addr = hw.z80_bank | (a as u32 & 0x7fff);
            if (0xa0_0000..0xa1_0000).contains(&addr) {
                return;
            }
            if (0xc0_0000..=0xdf_ffff).contains(&addr) && addr & 0xe7_00e0 == 0xc0_0000 {
                hw.vdp_write(addr, v as u16 * 0x101, false, addr & 1 == 0);
                return;
            }
            MainBus { hw, z80_ctl: None }.write8(addr, v);
        }
    }

    fn input(&mut self, _port: u16) -> u8 {
        0xff
    }

    fn output(&mut self, _port: u16, _v: u8) {}
}

pub struct Genesis {
    pub cpu: M68000,
    pub z80: Z80,
    pub hw: Hw,
    cpu_mclk: u32,
    z80_mclk: u32,
    /// The AC-coupled output stage.
    pub hp: DcBlock,
    pub audio: Vec<i16>,
    pub frames: u64,
    /// The VDP starts after VBlank, so no VINT on the first frame after reset.
    fresh: bool,
    /// Line of the frame being run, counted from the frame's first line.
    frame_line: u32,
    /// Line-relative start and interrupt level of the last instruction.
    /// An interrupt it unmasked is taken at its start, as in GPGX.
    prev_start: u32,
    prev_ipl: u8,
    /// Master clock (within the current line) of the next 68000 bus refresh.
    refresh: u32,
}

impl Genesis {
    /// `region`: `(export, pal)`, or None to auto-detect from the header
    /// (USA > Japan > Europe > Japan PAL, else USA).
    pub fn new(rom: &[u8], region: Option<(bool, bool)>) -> Result<Self, String> {
        let cart = Cart::new(rom)?;
        let r = cart.regions;
        let pico = cart
            .rom
            .get(0x100..0x110)
            .is_some_and(|h| h.windows(9).any(|w| w == b"SEGA PICO"));
        let (export, pal) = region.unwrap_or(if r.usa {
            (true, false)
        } else if r.japan {
            (false, false)
        } else if r.europe {
            (true, true)
        } else if r.japan_pal {
            (false, true)
        } else {
            (true, false)
        });
        let mut io = Io::new(export, pal);
        io.six_default = cart
            .rom
            .get(0x190..0x19e)
            .is_some_and(|h| h.contains(&b'6'));
        io.six_button = [io.six_default; 2];
        let svp = svp::present(&cart.rom).then(|| Box::new(svp::Svp::new(&cart.rom)));
        let hw = Hw {
            ram: vec![0; 0x10000],
            zram: vec![0; 0x2000],
            cart,
            vdp: Vdp::new(pal),
            psg: Psg::new(),
            ym: Ym2612::new(),
            io,
            z80_busreq: false,
            z80_reset: true,
            z80_bank: 0,
            z80_irq: false,
            line_cycle: 0,
            stall: 0,
            pc: 0,
            frame_mclk: 0,
            z80_cycle: 0,
            z80_bus_wait: 0,
            dma_end: 0,
            z80_dma_wait: false,
            ym_busy: 0,
            irq_mclk: 0,
            op: 0,
            irq_hold: None,
            irq_delaying: false,
            irq_stale: None,
            pico: pico.then_some(Pico {
                pen_x: 0x3c,
                pen_y: 0x1fc,
                page: 0,
                prev: 0,
            }),
            scd: None,
            svp,
            snd: SoundClock::new(),
        };
        let mut g = Self {
            cpu: M68000::new(),
            z80: Z80::new(),
            hw,
            cpu_mclk: 0,
            z80_mclk: 0,
            hp: DcBlock::new(0),
            audio: Vec::with_capacity(2048),
            frames: 0,
            fresh: true,
            frame_line: 0,
            prev_start: 0,
            prev_ipl: 0xff,
            refresh: 0,
        };
        g.reset();
        Ok(g)
    }

    pub fn pal(&self) -> bool {
        self.hw.vdp.pal
    }

    pub fn master_hz(&self) -> u32 {
        if self.pal() { PAL_MCLK } else { NTSC_MCLK }
    }

    pub fn fps(&self) -> f64 {
        self.master_hz() as f64 / (LINE_MCLK as f64 * self.hw.vdp.total_lines() as f64)
    }

    pub fn sample_rate(&self) -> f64 {
        self.master_hz() as f64 / YM_DIV as f64
    }

    /// Sega CD with a boot ROM (BIOS) of at most 128 KiB; no disc support yet.
    pub fn new_cd(bios: &[u8], region: Option<(bool, bool)>) -> Result<Self, String> {
        if !(0x200..=0x20000).contains(&bios.len()) {
            return Err("Sega CD BIOS must be 512 bytes to 128 KiB".into());
        }
        let mut g = Self::new(bios, region)?;
        let hz = if g.hw.vdp.pal { 53_203_424 } else { 53_693_175 };
        g.hw.pico = None;
        g.hw.svp = None;
        g.hw.io.scd = true;
        g.hw.scd = Some(Box::new(Scd::new(bios, hz)));
        g.reset();
        Ok(g)
    }

    pub fn reset(&mut self) {
        if let Some(s) = &mut self.hw.scd {
            s.reset();
        }
        self.hw.cart.reset();
        if let Some(s) = &mut self.hw.svp {
            s.reset(&self.hw.cart.rom);
        }
        self.hw.io.reset();
        let pal = self.hw.vdp.pal;
        let sprite_limit = self.hw.vdp.sprite_limit;
        self.hw.vdp = Vdp::new(pal);
        self.hw.vdp.sprite_limit = sprite_limit;
        self.hw.ym.reset();
        self.hw.ym_busy = 0;
        self.hw.psg = Psg::new();
        self.hw.snd = SoundClock::new();
        let bypass = self.hp.bypass;
        self.hp = DcBlock::new(self.sample_rate() as u32);
        self.hp.bypass = bypass;
        self.hw.z80_busreq = false;
        self.hw.z80_reset = true;
        self.hw.z80_bank = 0;
        self.hw.z80_irq = false;
        self.hw.z80_dma_wait = false;
        self.hw.z80_bus_wait = 0;
        self.hw.dma_end = 0;
        self.hw.stall = 0;
        self.hw.irq_hold = None;
        self.hw.irq_delaying = false;
        self.hw.irq_stale = None;
        if let Some(p) = &mut self.hw.pico {
            *p = Pico {
                pen_x: 0x3c,
                pen_y: 0x1fc,
                page: 0,
                prev: 0,
            };
        }
        self.z80.reset();
        let mut bus = MainBus {
            hw: &mut self.hw,
            z80_ctl: None,
        };
        self.cpu.reset(&mut bus);
        // The reset exception itself takes 40 CPU cycles.
        self.cpu_mclk = crate::sms::power_on_mclk(self.hw.vdp.total_lines(), pal) + 40 * 7;
        self.z80_mclk = self.cpu_mclk / 15 * 15;
        self.refresh = (self.cpu_mclk / REFRESH_MCLK + 1) * REFRESH_MCLK;
        self.prev_start = 0;
        self.prev_ipl = 0xff;
        self.fresh = true;
    }

    fn run_until(&mut self, target: u32) {
        while self.cpu_mclk < target {
            let held = self.hw.irq_hold.take();
            self.hw.irq_delaying = held.is_some();
            let vdp = self.hw.vdp.ipl();
            self.cpu.ipl = match (held, self.hw.irq_stale) {
                (Some((before, _)), _) => before,
                (None, Some((level, at))) if at == vdp => level,
                _ => {
                    self.hw.irq_stale = None;
                    vdp
                }
            };
            // The bus refresh stalls the next instruction fetch by 2 cycles
            // every 128 CPU cycles (GPGX's model of Mega Drive DRAM refresh).
            let fetch = self.cpu.next_is_instruction();
            if fetch && held.is_none() && self.cpu_mclk >= self.refresh {
                self.refresh = self.cpu_mclk + REFRESH_MCLK;
                self.cpu_mclk += 2 * 7;
            }
            let start = self.cpu_mclk;
            let ipl = self.cpu.ipl;
            let at = if ipl == self.prev_ipl {
                self.prev_start
            } else {
                start
            };
            // Avoid u32 wrap across frame_line == 0 when `prev_start` came from the previous line.
            self.hw.irq_mclk = self.frame_line as i64 * LINE_MCLK as i64 + at as i32 as i64;
            (self.prev_start, self.prev_ipl) = if fetch { (start, ipl) } else { (0, 0xff) };
            if held.is_some() && fetch {
                // GPGX takes the delayed interrupt with the E-clock phase of
                // the instruction it let through.
                self.prev_ipl = self.hw.vdp.ipl();
            }
            if held.is_none() && self.cpu.is_idle() {
                let rem = target - self.cpu_mclk;
                self.cpu.total_cycles += u64::from(rem.div_ceil(7));
                self.cpu_mclk = target;
                break;
            }
            self.hw.line_cycle = self.cpu_mclk;
            let mut bus = MainBus {
                hw: &mut self.hw,
                z80_ctl: None,
            };
            let c = self.cpu.step(&mut bus).max(4);
            let var_cycles = if fetch {
                refresh_skip(self.cpu.opcode(), c)
            } else {
                None
            };
            if var_cycles.is_some_and(|v| start + v * 7 >= self.refresh) {
                self.refresh += REFRESH_MCLK;
            }
            if held.is_some() && fetch {
                if let Some(v) = var_cycles {
                    self.prev_start = start + v * 7;
                }
            }
            if let Some((reset, on)) = bus.z80_ctl {
                self.z80_control(reset, on, start);
            }
            if let Some((_, raised)) = held {
                let now = self.hw.vdp.ipl();
                self.hw.irq_stale = (now != raised).then_some((raised, now));
            }
            self.cpu_mclk += c * 7 + std::mem::take(&mut self.hw.stall);
        }
        self.run_z80(target);
        if let Some(s) = &mut self.hw.scd {
            s.run(target);
        }
    }

    /// Master clocks into the next Z80 instruction at which its accesses
    /// happen: GPGX counts the instruction's cycles before running it.
    fn z80_access_offset(&self) -> u32 {
        let z = &self.z80;
        if z.halted || (z.irq && z.iff1) || z.pc >= 0x4000 {
            return 0;
        }
        let pc = z.pc as usize;
        let code = std::array::from_fn(|i| self.hw.zram[(pc + i) & 0x1fff]);
        crate::cpu::z80::base_cycles(code) * 15
    }

    fn run_z80(&mut self, target: u32) {
        while self.z80_mclk < target {
            if self.hw.z80_running() {
                self.z80.irq = self.hw.z80_irq;
                self.hw.z80_cycle = self.z80_mclk + self.z80_access_offset();
                let c = self.z80.step(&mut ZBus(&mut self.hw));
                self.z80_mclk += c * 15;
                let dma_end = self.hw.dma_end.saturating_sub(self.hw.frame_mclk);
                for _ in 0..std::mem::take(&mut self.hw.z80_bus_wait) {
                    if dma_end > self.z80_mclk && self.hw.vdp.mem_dma_active() {
                        self.hw.z80_dma_wait = true;
                    }
                    self.z80_mclk = self.z80_mclk.max(dma_end) + 3 * 15;
                }
            } else {
                self.z80_mclk = target;
            }
        }
    }

    /// GPGX `gen_zbusreq_w`/`gen_zreset_w`: a stopping Z80 first catches up
    /// with the 68000, and a restarting one resumes at the 68000's time.
    fn z80_control(&mut self, reset: bool, on: bool, t: u32) {
        let resume = t.div_ceil(15) * 15;
        let hw = &mut self.hw;
        if on && hw.z80_running() {
            self.run_z80(t);
        }
        let hw = &mut self.hw;
        match (reset, on) {
            (false, true) => hw.z80_busreq = true,
            (false, false) => {
                if hw.z80_busreq && !hw.z80_reset {
                    self.z80_mclk = resume;
                }
                hw.z80_busreq = false;
            }
            (true, true) => hw.set_z80_reset(true, Some(&mut self.z80)),
            (true, false) => {
                if hw.z80_reset && !hw.z80_busreq {
                    self.z80_mclk = resume;
                }
                if hw.z80_reset {
                    hw.ym_to(hw.frame_mclk + t);
                    hw.ym.reset();
                    hw.ym_busy = 0;
                }
                hw.z80_reset = false;
            }
        }
    }

    /// Run the sound chips to frame master clock `t` and mix every output
    /// sample both have passed.
    fn mix_audio(&mut self, t: u32) {
        self.hw.ym_to(t);
        self.hw.psg_to(t);
        let rate = self.sample_rate() as u32;
        let snd = &mut self.hw.snd;
        while !snd.ym_out.is_empty() && !snd.psg_out.is_empty() {
            let (fl, fr) = snd.ym_out.pop_front().unwrap_or_default();
            let (pl, pr) = snd.psg_out.pop_front().unwrap_or_default();
            let (cl, cr) = self.hw.scd.as_mut().map_or((0, 0), |s| {
                let (dl, dr) = s.hw.cd.cdda_sample(rate);
                (s.hw.pcm.out.0 + dl, s.hw.pcm.out.1 + dr)
            });
            // GPGX's levels, measured: 32 per YM2612 DAC step, 4,200 per PSG
            // channel at full volume (ROADMAP, 2026-12-04 audio entry). The
            // Sega CD's PCM and CD-DA levels are not yet measured.
            let (dl, dr) = snd.fm_delay.push((fl * 32 + cl / 2, fr * 32 + cr / 2));
            let (l, r) = self.hp.output(dl + pl, dr + pr);
            self.audio.push(l);
            self.audio.push(r);
        }
    }

    pub fn run_frame(&mut self) {
        self.hw.io.frame();
        if let Some(p) = &mut self.hw.pico {
            // X/Z (RetroPad L/R) turn the Storyware page.
            let b = self.hw.io.buttons[0];
            let pressed = b & !p.prev;
            p.prev = b;
            if pressed & button::X != 0 {
                p.page = p.page.saturating_sub(1);
            }
            if pressed & button::Z != 0 {
                p.page = (p.page + 1).min(7);
            }
        }
        // Like GPGX, a frame runs from the VBlank line through the next active
        // display, so input polled here reaches the picture shown afterwards.
        let total = self.hw.vdp.total_lines();
        let active = self.hw.vdp.active_lines();
        for (k, line) in (active..total).chain(0..active).enumerate() {
            self.frame_line = k as u32;
            self.hw.frame_mclk = k as u32 * LINE_MCLK;
            if k == 0 {
                self.hw.dma_end = 0;
            }
            let vint = self.hw.vdp.begin_line(line, k == 0) && !self.fresh;
            self.hw.irq_stale = None;
            self.gun_line(line);
            self.hw.io.line();
            // Memory DMA resumes where fill/copy does and holds the 68000.
            if self.hw.vdp.vblank_start() || !self.hw.vdp.vblank() {
                if let Some(end) = self.hw.mem_dma(0) {
                    self.cpu_mclk = end;
                    if self.hw.z80_dma_wait {
                        self.z80_mclk = self.z80_mclk.max(end);
                        self.hw.z80_dma_wait = self.hw.vdp.mem_dma_active();
                    }
                }
            }
            // Like GPGX, the line is drawn after its DMA chunk.
            self.hw.vdp.draw_active_line();
            self.hw.vdp.end_line(line);
            self.hw.z80_irq = false;
            if vint {
                // GPGX's VBlank-flag-to-VINT delay.
                self.run_until(if self.hw.vdp.h40() { 788 } else { 770 });
                self.hw.vdp.raise_vint();
                self.hw.z80_irq = true;
            }
            self.run_until(LINE_MCLK);
            // Like GPGX, the SVP runs after the CPUs finish each line.
            if let Some(s) = &mut self.hw.svp {
                s.run(&self.hw.cart.rom);
            }
            self.cpu_mclk -= LINE_MCLK;
            self.refresh = self.refresh.saturating_sub(LINE_MCLK);
            self.prev_start = self.prev_start.wrapping_sub(LINE_MCLK);
            self.z80_mclk -= LINE_MCLK;
            if let Some(s) = &mut self.hw.scd {
                s.end_line(LINE_MCLK);
            }
            self.mix_audio(self.hw.frame_mclk + LINE_MCLK);
        }
        self.hw.snd.rebase(total as u32 * LINE_MCLK);
        self.hw.ym_busy = self.hw.ym_busy.saturating_sub(total as u32 * LINE_MCLK);
        self.hw.io.end_frame(total as u32 * LINE_MCLK);
        self.fresh = false;
        self.frames += 1;
    }

    /// GPGX `lightgun_refresh`: on the aimed line, raise level 2 and latch the HV counter.
    fn gun_line(&mut self, line: u16) {
        let io = &self.hw.io;
        if io.gun == Gun::None {
            return;
        }
        let (x, y) = io.gun_xy[io.gun_index()];
        let vdp = &mut self.hw.vdp;
        if y >= 0 && y as u16 == line && line < vdp.frame_active() {
            if !io.gun_hl() {
                return;
            }
            let (x, offset) = match io.gun {
                Gun::Menacer => (
                    x as i32 * if self.hw.scd.is_some() { 304 } else { 289 } / 320,
                    64,
                ),
                _ => (x as i32, 0),
            };
            if vdp.regs[11] & 8 != 0 {
                vdp.ext_pending = true;
            }
            let base = if vdp.regs[0] & 2 != 0 {
                0x10000
            } else {
                0x20000
            };
            let h = if vdp.h40() {
                let i = (x / 2 + offset).rem_euclid(210) as u32;
                if i < 183 { i } else { 0xe5 + i - 183 }
            } else {
                let i = (x / 2 + offset).rem_euclid(171) as u32;
                if i < 148 { i } else { 0xe9 + i - 148 }
            };
            vdp.hv_latch = base | (line as u32) << 8 | h;
        } else if vdp.hv_latch & 0x20000 != 0 {
            vdp.hv_latch = 0;
        }
    }

    pub fn save_state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        w.buf.extend_from_slice(STATE_MAGIC);
        self.cpu.save(&mut w);
        self.z80.save(&mut w);
        w.bytes(&self.hw.ram);
        w.bytes(&self.hw.zram);
        self.hw.cart.save(&mut w);
        self.hw.vdp.save(&mut w);
        self.hw.psg.save(&mut w);
        self.hw.ym.save(&mut w);
        w.u32(self.hw.ym_busy);
        w.u32(self.hw.frame_mclk);
        self.hw.io.save(&mut w);
        for b in [self.hw.z80_busreq, self.hw.z80_reset, self.hw.z80_irq] {
            w.bool(b);
        }
        w.u32(self.hw.z80_bank);
        let snd = &self.hw.snd;
        for v in [
            self.cpu_mclk,
            self.z80_mclk,
            snd.ym_next,
            snd.psg_next,
            self.refresh,
        ] {
            w.u32(v);
        }
        w.u32(self.prev_start);
        w.u8(self.prev_ipl);
        for v in [self.hw.irq_hold, self.hw.irq_stale] {
            let (a, b) = v.unwrap_or((0xff, 0xff));
            w.u8(a);
            w.u8(b);
        }
        w.bool(self.hw.z80_dma_wait);
        w.u64(self.frames);
        w.bool(self.fresh);
        w.u32(self.hw.pico.map_or(0, |p| p.page as u32));
        w.u16(self.hw.pico.map_or(0, |p| p.prev));
        if let Some(s) = &self.hw.scd {
            s.save(&mut w);
        }
        self.hp.save(&mut w);
        self.hw.snd.save(&mut w);
        if let Some(s) = &self.hw.svp {
            s.save(&mut w);
        }
        w.buf
    }

    pub fn load_state(&mut self, data: &[u8]) -> bool {
        self.load_state_inner(data, false)
    }

    /// Restore a state that may carry trailing zero padding (e.g. a legacy
    /// state stored in a fixed-size frontend buffer).
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn load_state_padded(&mut self, data: &[u8]) -> bool {
        self.load_state_inner(data, true)
    }

    fn load_state_inner(&mut self, data: &[u8], allow_zero_pad: bool) -> bool {
        let version = match &data[..data.len().min(8)] {
            m if m == STATE_MAGIC => 17,
            m if m == STATE_MAGIC_10 => 16,
            m if m == STATE_MAGIC_0F => 15,
            m if m == STATE_MAGIC_0E => 14,
            m if m == STATE_MAGIC_0D => 13,
            m if m == STATE_MAGIC_0C => 12,
            _ => return false,
        };
        let mut r = StateReader::new(&data[8..]);
        let mut cpu = self.cpu.clone();
        let mut z80 = self.z80.clone();
        if version >= 16 {
            cpu.load(&mut r);
            z80.load(&mut r);
        } else {
            cpu.load_legacy(&mut r);
            z80.load_legacy(&mut r);
        }
        let mut ram = vec![0; 0x10000];
        let mut zram = vec![0; 0x2000];
        r.bytes_into(&mut ram);
        r.bytes_into(&mut zram);
        // Avoid cloning the multi-megabyte cartridge ROM on every state load.
        let mut sram_buf = vec![0u8; self.hw.cart.sram.len()];
        let mut cart_banks = [0u8; 8];
        r.bytes_into(&mut sram_buf);
        let cart_sram_enabled = r.bool();
        r.bytes_into(&mut cart_banks);
        let cart_sram_wp = if version >= 16 { r.bool() } else { false };
        let cart_extra = if version >= 17 {
            Some(self.hw.cart.load_extra(&mut r))
        } else {
            None
        };
        let mut vdp = self.hw.vdp.clone();
        if version >= 16 {
            vdp.load(&mut r);
        } else {
            vdp.load_legacy(&mut r);
        }
        let mut psg = self.hw.psg.clone();
        psg.load(&mut r);
        let mut ym = self.hw.ym.clone();
        if version >= 16 {
            ym.load(&mut r);
        } else {
            ym.load_legacy(&mut r);
        }
        let (ym_busy, frame_mclk) = (r.u32(), r.u32());
        let mut io = self.hw.io.clone();
        if version >= 16 {
            io.load(&mut r);
        } else {
            io.load_legacy(&mut r);
        }
        let flags = [r.bool(), r.bool(), r.bool()];
        let bank = r.u32();
        // Versions 12 and 13 kept the sound chips' remainders in place of
        // the sound clock, which then restarts.
        let clocks = [r.u32(), r.u32(), r.u32(), r.u32(), r.u32()];
        let prev = (r.u32(), r.u8());
        let mut irq = || {
            let v = (r.u8(), r.u8());
            (v.0 != 0xff).then_some(v)
        };
        let (hold, stale) = (irq(), irq());
        let z80_dma_wait = r.bool();
        let frames = r.u64();
        let fresh = r.bool();
        let page = r.u32();
        let pico_prev = if version >= 16 { r.u16() } else { 0 };
        let mut scd = self.hw.scd.clone();
        if scd.as_mut().is_some_and(|s| {
            if version >= 16 {
                !s.load(&mut r)
            } else {
                !s.load_legacy(&mut r)
            }
        }) {
            return false;
        }
        let mut hp = self.hp;
        hp.clear();
        if version >= 13 {
            hp.load(&mut r);
        }
        let mut snd = SoundClock::new();
        if version >= 16 {
            (snd.ym_next, snd.psg_next) = (clocks[2], clocks[3]);
            if !snd.load(&mut r) {
                return false;
            }
        } else if version >= 14 {
            (snd.ym_next, snd.psg_next) = (clocks[2], clocks[3]);
            if !snd.load_legacy(&mut r) {
                return false;
            }
        }
        if version == 15 {
            z80.wz = r.u16();
        }
        // Virtua Racing's states end with the SVP (none before version 17 ran it).
        let mut svp = self.hw.svp.clone();
        if svp.as_mut().is_some_and(|s| !s.load(&mut r)) {
            return false;
        }
        if r.bad || (!r.at_end() && !(allow_zero_pad && r.trailing_zero())) || page > 7 {
            return false;
        }
        self.cpu = cpu;
        self.z80 = z80;
        // Keep frontend-visible RAM allocations stable (RetroAchievements caches them).
        self.hw.ram.copy_from_slice(&ram);
        self.hw.zram.copy_from_slice(&zram);
        self.hw.cart.restore_state(
            &sram_buf,
            cart_sram_enabled,
            cart_banks,
            cart_sram_wp,
            cart_extra,
        );
        self.hw.vdp = vdp;
        self.hw.psg = psg;
        self.hw.ym = ym;
        self.hp = hp;
        self.hw.snd = snd;
        (self.hw.ym_busy, self.hw.frame_mclk) = (ym_busy, frame_mclk);
        let (buttons, jcart_pads) = (self.hw.io.buttons, self.hw.io.jcart_pads);
        self.hw.io = io;
        self.hw.io.buttons = buttons;
        self.hw.io.jcart_pads = jcart_pads;
        [self.hw.z80_busreq, self.hw.z80_reset, self.hw.z80_irq] = flags;
        self.hw.z80_bank = bank;
        [self.cpu_mclk, self.z80_mclk, _, _, self.refresh] = clocks;
        (self.prev_start, self.prev_ipl) = prev;
        (self.hw.irq_hold, self.hw.irq_stale) = (hold, stale);
        self.hw.z80_dma_wait = z80_dma_wait;
        self.frames = frames;
        self.fresh = fresh;
        if let Some(p) = &mut self.hw.pico {
            p.page = page as u8;
            p.prev = pico_prev;
        }
        if let (Some(dst), Some(src)) = (&mut self.hw.scd, scd) {
            dst.adopt(*src);
        }
        if svp.is_some() {
            self.hw.svp = svp;
        }
        true
    }
}

#[cfg(test)]
mod tests;

const REFRESH_MCLK: u32 = 128 * 7;

/// For instructions whose variable-length part can cover a refresh slot, the
/// CPU cycles that part ends at; a refresh due by then is skipped (GPGX).
fn refresh_skip(op: u16, cycles: u32) -> Option<u32> {
    let (mode, reg) = ((op >> 3) & 7, op & 7);
    let ea = || match (mode, reg) {
        (0 | 1, _) => 0,
        (2 | 3, _) => 4,
        (4, _) => 6,
        (5, _) | (7, 0 | 2) => 8,
        (6, _) | (7, 3) => 10,
        (7, 1) => 12,
        _ => 4,
    };
    let var = |base: u32| cycles.checked_sub(base);
    match op {
        // ASd/LSd/ROXd/ROd with a register count.
        _ if op & 0xf020 == 0xe020 && (op >> 6) & 3 != 3 => {
            var(if (op >> 6) & 3 == 2 { 8 } else { 6 })
        }
        // DIVU: skipped unless the quotient overflows or the divisor is zero.
        _ if op & 0xf1c0 == 0x80c0 => var(ea()).filter(|&v| v >= 76),
        // DIVS: skipped unless the divisor is zero (a 38-cycle trap).
        _ if op & 0xf1c0 == 0x81c0 => var(ea()).filter(|&v| v != 38),
        // MOVEM.L
        _ if op & 0xfbc0 == 0x48c0 => {
            let extra = match (mode, reg) {
                (5, _) | (7, 0 | 2) => 4,
                (6, _) | (7, 3) => 6,
                (7, 1) => 8,
                _ => 0,
            };
            var(if op & 0x400 != 0 { 12 } else { 8 } + extra)
        }
        0x4e70 if cycles >= 132 => Some(132),
        _ => None,
    }
}
