//! Sega Genesis / Mega Drive system: 68000 + Z80 buses, scheduler and audio mix.

pub mod cart;
mod checksum;
mod idle;
pub mod io;
pub mod svp;
pub mod vdp;
mod z80_idle;

use crate::chips::{
    blip::{self, Blip, Delay},
    dc_block::DcBlock,
    psg,
    psg::Psg,
    treble::{self, Treble},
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
use vdp::{LINE_MCLK, Vdp};

pub const NTSC_MCLK: u32 = 53_693_175;
pub const PAL_MCLK: u32 = 53_203_424;
const YM_DIV: u32 = 7 * 144;
/// Master clocks per YM2612 internal clock.
const YM_CLK: u32 = 7 * 6;
const PSG_DIV: u32 = 15 * 16;
/// `Hw::z80_events`: the Z80 instruction accessed the 68000 bus and waited.
const Z80_BUS_WAIT: u32 = 1;
/// `Hw::z80_events`: the Z80 jumped back to a possible wait loop's head
/// (`Z80Bus::jumped_back`).
const Z80_JUMPED_BACK: u32 = 2;
/// Samples by which the mix lags the sound chips: the PSG's band-limited steps
/// (and the FM's matching delay), then the treble filter.
const MIX_DELAY: usize = blip::DELAY + treble::DELAY;
const STATE_MAGIC: &[u8; 8] = b"SMGEN\x00\x00\x14";
/// Earlier versions: 19 with the YM2612 between two whole samples and its
/// BUSY time apart, 18 also without the treble filter's history and the
/// Sega CD's audio delay, 17 also without the multi-game mapper's page,
/// 16 also without I2C EEPROM / J-Cart state,
/// 15 without band-limited PSG and full YM2612 state,
/// 14 also without the Z80 MEMPTR, 13 also without the sound clock,
/// 12 also without the output filter.
const STATE_MAGIC_13: &[u8; 8] = b"SMGEN\x00\x00\x13";
const STATE_MAGIC_12: &[u8; 8] = b"SMGEN\x00\x00\x12";
const STATE_MAGIC_11: &[u8; 8] = b"SMGEN\x00\x00\x11";
const STATE_MAGIC_10: &[u8; 8] = b"SMGEN\x00\x00\x10";
const STATE_MAGIC_0F: &[u8; 8] = b"SMGEN\x00\x00\x0f";
const STATE_MAGIC_0E: &[u8; 8] = b"SMGEN\x00\x00\x0e";
const STATE_MAGIC_0D: &[u8; 8] = b"SMGEN\x00\x00\x0d";
const STATE_MAGIC_0C: &[u8; 8] = b"SMGEN\x00\x00\x0c";

/// The YM2612 and the PSG run to each CPU access of either chip, as GPGX's
/// `fm_update` and `psg_update` do, and to each mixing boundary. A YM2612
/// cycle takes `YM_CLK` and a sample `YM_DIV` master clocks, counted from the
/// chip's last reset; a PSG tick comes every `PSG_DIV`, counted from
/// power-on. An access affects the cycles and ticks from its time on. An
/// output sample is mixed once both chips have passed it.
#[derive(Clone, Debug)]
struct SoundClock {
    /// Frame-relative master clock at which the YM2612's sample at hand ends.
    ym_next: u32,
    /// Frame-relative master clock of the next PSG tick.
    psg_next: u32,
    /// End of the output sample whose PSG transitions are being band-limited.
    psg_end: u32,
    psg_blip: Blip,
    /// Delays FM output by `blip::DELAY` samples so it stays phase-aligned with `psg_blip`.
    fm_delay: Delay,
    /// The PSG's output samples, as `Ym2612::out` has the YM2612's. Each mix
    /// consumes the shared prefix and keeps only the samples by which one
    /// chip leads the other.
    psg_out: Vec<(i32, i32)>,
}

/// Samples a chip can be ahead of the other at a frame boundary.
/// Also fixes the size of the sound queues in a save state.
const SOUND_QUEUE: usize = 8;
/// Without CD audio, amortize mixer setup over 64 lines (217–218 samples).
const MIX_LINES: usize = 64;
const MIX_CAPACITY: usize = MIX_LINES * 4;

impl SoundClock {
    fn new() -> Self {
        Self {
            ym_next: YM_DIV,
            psg_next: 0,
            psg_end: YM_DIV,
            psg_blip: Blip::new(),
            fm_delay: Delay::new(),
            psg_out: Vec::with_capacity(MIX_CAPACITY),
        }
    }

    fn rebase(&mut self, mclk: u32) {
        self.ym_next -= mclk;
        self.psg_next -= mclk;
        self.psg_end -= mclk;
    }

    fn save(&self, ym_out: &[(i32, i32)], w: &mut StateWriter) {
        w.u32(self.psg_end);
        self.psg_blip.save(w);
        self.fm_delay.save(w);
        for q in [ym_out, &self.psg_out] {
            w.u8(q.len() as u8);
            for i in 0..SOUND_QUEUE {
                let (l, r) = q.get(i).copied().unwrap_or_default();
                w.i32(l);
                w.i32(r);
            }
        }
    }

    fn load(&mut self, ym_out: &mut Vec<(i32, i32)>, r: &mut StateReader) -> bool {
        self.psg_end = r.u32();
        self.psg_blip.load(r);
        self.fm_delay.load(r);
        let mut ok = true;
        for q in [ym_out, &mut self.psg_out] {
            let n = r.u8() as usize;
            ok &= n <= SOUND_QUEUE;
            q.clear();
            for i in 0..SOUND_QUEUE {
                let v = (r.i32(), r.i32());
                if i < n {
                    q.push(v);
                }
            }
        }
        ok && self.psg_next < self.psg_end.saturating_add(PSG_DIV)
    }

    fn load_legacy(&mut self, ym_out: &mut Vec<(i32, i32)>, r: &mut StateReader) -> bool {
        self.psg_end = r.u32();
        let _ = (r.i32(), r.i32(), r.i32()); // legacy psg_sum
        self.psg_blip.clear();
        self.fm_delay.clear();
        let mut ok = true;
        for q in [ym_out, &mut self.psg_out] {
            let n = r.u8() as usize;
            ok &= n <= SOUND_QUEUE;
            q.clear();
            for i in 0..SOUND_QUEUE {
                let v = (r.i32(), r.i32());
                if i < n {
                    q.push(v);
                }
            }
        }
        ok && self.psg_next < self.psg_end.saturating_add(PSG_DIV)
    }
}

/// The Z80's 8 KiB of RAM, and the heads of its wait loops found lately
/// not to repeat (`z80_idle`), which its jumps back consult. In the one
/// allocation, the table adds nothing to `Hw` and moves none of its fields:
/// moved, the fields hot code reads can need more instructions to reach.
#[repr(C)]
pub struct ZRam {
    bytes: [u8; 0x2000],
    rejected: z80_idle::Rejected,
}

impl std::ops::Deref for ZRam {
    type Target = [u8; 0x2000];

    #[inline(always)]
    fn deref(&self) -> &[u8; 0x2000] {
        &self.bytes
    }
}

impl std::ops::DerefMut for ZRam {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [u8; 0x2000] {
        &mut self.bytes
    }
}

pub struct Hw {
    /// 64 KiB work RAM; byte at address `a` is stored at `a ^ 1` (GPGX layout).
    pub ram: Vec<u8>,
    pub zram: Box<ZRam>,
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
    /// A wait, Z80 control write or interrupt transition in run_plain
    /// needs scheduler handling. Rebuilt at entry, never saved.
    step_event: bool,
    /// Master clock (within the current line) of the next 68000 bus refresh.
    refresh: u32,
    /// A wait loop of the 68000's being checked for a fast-forward (boxed:
    /// its size must not move the fields the scheduler uses on every
    /// instruction).
    idle: Box<idle::IdleLoop>,
    /// The master clock the last `run_until` ran the 68000 to: only it runs
    /// 68000 instructions. With `frame_mclk`, it names the call for the
    /// wait-loop skip.
    idle_target: u32,
    /// 68000 PC at the current data read.
    pc: u32,
    /// Frame-relative master clock of the line start and the Z80's position.
    frame_mclk: u32,
    z80_cycle: u32,
    /// In Z80 RAM, defer the access time until a device needs it.
    /// A PC outside RAM means z80_cycle is already the access time.
    z80_instr: u16,
    /// What the current Z80 instruction did that `run_z80` must see to:
    /// `Z80_BUS_WAIT` and `Z80_JUMPED_BACK` bits.
    z80_events: u32,
    /// Frame master clock the current 68000-memory DMA chunk ends at.
    dma_end: u32,
    /// The Z80 waits for a 68000-memory DMA that runs past this line (GPGX `zstate & 4`).
    z80_dma_wait: bool,
    /// Frame master clock that sets the interrupt acknowledge wait states
    /// (its E-clock phase is only worked out when an interrupt is taken).
    irq_mclk: i64,
    /// The 68000 opcode executing, for instruction-timed status reads.
    op: u16,
    /// Interrupt level the 68000 keeps seeing for one more instruction after
    /// a VDP register write enables a pending interrupt (GPGX `m68k_set_irq_delay`).
    irq_hold: Option<(u8, u8)>,
    irq_delaying: bool,
    /// A MOVE.L's VDP write enabled a pending interrupt: GPGX takes it inside
    /// the instruction, with the E-clock phase of the instruction's start.
    irq_mid: bool,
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
    /// After a short branch back: fast-forwards the wait loop it closes over
    /// the passes that end before `idle_target`, as further time of the
    /// branch (`stall`), once the loop qualifies and a full pass has left the
    /// CPU as it was (see [`idle`]). A branch that waited on the bus, a
    /// delayed or pending interrupt and the end of the call stop it.
    #[inline(never)]
    fn idle_loop(&mut self, cpu: &mut M68000) {
        let cycles = cpu.inst_cycles();
        // `line_cycle` is the branch's start.
        let t = self.line_cycle + cycles * 7;
        if t >= self.idle_target
            || self.stall != 0
            || self.irq_delaying
            || self.irq_mid
            || !cpu.next_is_instruction()
        {
            return;
        }
        let mem = idle::Mem {
            ram: &self.ram,
            cart: &self.cart,
        };
        // The call's target and line name it: `run_frame` runs a line to at
        // most two different targets, and the loop is disarmed between
        // frames.
        let call = self.frame_mclk + self.idle_target;
        let Some(pass) = self.idle.arrive(cpu, mem, cycles, call) else {
            return;
        };
        let each = &pass.cycles[..pass.len];
        let (end, refresh, n) = idle::passes(each, t, self.refresh, self.idle_target, pass.spare);
        self.stall = end - t;
        self.step_event = true;
        self.refresh = refresh;
        cpu.total_cycles += u64::from(n) * each.iter().map(|&c| u64::from(c)).sum::<u64>();
        #[cfg(test)]
        {
            self.idle.skipped += u64::from(n);
        }
    }

    /// Run the YM2612 to an access at frame master clock `t`: end the
    /// samples that are over by then (GPGX `fm_update`). Returns the cycle of
    /// the sample at hand that the access comes before.
    fn ym_to(&mut self, t: u32) -> u32 {
        // In a sample's last cycle, that is the next one's first.
        let over = (t + YM_CLK).saturating_sub(self.snd.ym_next);
        if over > 0 {
            self.end_ym_samples(over.div_ceil(YM_DIV));
        }
        (t + YM_DIV)
            .saturating_sub(self.snd.ym_next)
            .div_ceil(YM_CLK)
    }

    fn end_ym_samples(&mut self, count: u32) {
        self.snd.ym_next += count * YM_DIV;
        self.ym.run(count);
    }

    /// The YM2612's reset pin at frame master clock `t`: a sample begins with
    /// the next cycle. The one cut short counts as an output sample if most
    /// of it is over.
    fn reset_ym(&mut self, t: u32) {
        let at = self.ym_to(t);
        self.snd.ym_next += at * YM_CLK;
        if self.ym_lead() < -(YM_DIV as i32) / 2 {
            self.ym.run(1);
        }
        self.ym.reset();
    }

    /// How far ahead of the output's samples the YM2612's end, in master
    /// clocks. They go together one by one.
    fn ym_lead(&mut self) -> i32 {
        self.ym.flush();
        let samples = self.ym.out.len() as i32 - self.snd.psg_out.len() as i32;
        self.snd.psg_end as i32 + samples * YM_DIV as i32 - self.snd.ym_next as i32
    }

    /// GPGX `sound_update`: the YM2612 cycles rendered from the frame end
    /// `end` on (by an access made past it) are dropped and rendered again in
    /// the next frame, so the chip, timers included, runs as many ahead each
    /// time.
    #[cfg(feature = "gpgx-parity")]
    fn gpgx_slip(&mut self, end: u32) {
        let left = (self.snd.ym_next - end) / YM_CLK;
        let ahead = (self.ym.position() + left).saturating_sub(YM_DIV / YM_CLK);
        self.snd.ym_next -= ahead * YM_CLK;
        if self.ym_lead() > YM_DIV as i32 / 2 {
            self.ym.out.pop();
        }
    }

    /// Run the PSG to frame master clock `t`: every tick before it (GPGX
    /// `psg_update`), band-limited into each output sample.
    fn psg_to(&mut self, t: u32) {
        let s = &mut self.snd;
        // Producing a sample does not advance the PSG counters. Only
        // recompute the next edge after a counter has actually expired.
        let mut quiet = self.psg.next_edge() - 1;
        let mut edge = s.psg_next + quiet * PSG_DIV;
        let dense = quiet == 0 && self.psg.every_tick();
        // No audible transition before the requested clock. Consume
        // a full impulse buffer first, including its last tap. The
        // remaining samples are constant until a write or an edge.
        // Check once per call to keep short tone periods inexpensive.
        if edge >= t && t.saturating_sub(s.psg_end) >= (blip::WIDTH as u32 + 8) * YM_DIV {
            let n = 1 + (t - s.psg_end) / YM_DIV;
            for _ in 0..blip::WIDTH {
                s.psg_out.push(s.psg_blip.step());
            }
            let flat = n as usize - blip::WIDTH;
            let level = s.psg_blip.advance_flat(flat);
            s.psg_out.resize(s.psg_out.len() + flat, level);
            s.psg_end += n * YM_DIV;
        }
        loop {
            if s.psg_end <= edge && s.psg_end <= t {
                s.psg_out.push(s.psg_blip.step());
                s.psg_end += YM_DIV;
            } else if edge < t && edge < s.psg_end {
                let frac = YM_DIV.saturating_sub(s.psg_end - edge);
                self.psg.through_edge(quiet + 1);
                let (l, r) = self.psg.output();
                s.psg_blip.set(psg::to_mix(l), psg::to_mix(r), frac, YM_DIV);
                s.psg_next = edge + PSG_DIV;
                quiet = if dense { 0 } else { self.psg.next_edge() - 1 };
                edge = s.psg_next + quiet * PSG_DIV;
            } else {
                break;
            }
        }
        // The quiet ticks before `t`.
        if s.psg_next < t {
            let n = (t - s.psg_next).div_ceil(PSG_DIV);
            self.psg.skip(n);
            s.psg_next += n * PSG_DIV;
        }
    }

    /// GPGX: a DMA from Sega CD word RAM, or from the SVP cartridge bus
    /// (`$000000-$3FFFFF`), gets each word one access late, so the first
    /// destination word keeps its contents and the last source word is lost.
    fn dma_latency(&self) -> bool {
        let src = self.vdp.regs[23];
        // Word RAM is at `$200000`, or `$600000` in Mode 1.
        let word_ram = self.scd.as_ref().map(|s| if s.mode1 { 0x30 } else { 0x10 });
        word_ram == Some(src & 0x70) || (self.svp.is_some() && src & 0x60 == 0)
    }

    /// Whether the Mega-CD's boot ROM, not a cartridge, owns `$000000-$3FFFFF`.
    fn cd_boot(&self) -> bool {
        self.scd.as_ref().is_some_and(|s| !s.mode1)
    }

    /// Keeps the cartridge pages that a device decodes first (the SVP's
    /// DRAM, a Mega-CD's boot ROM) off the 68000's fast path.
    fn sync_fast(&mut self) {
        let pages = if self.cd_boot() {
            !0
        } else if self.svp.is_some() {
            svp::Svp::PAGES
        } else {
            0
        };
        self.cart.set_no_fast(pages);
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
        let cycle = if cpu {
            self.line_cycle
        } else {
            self.z80_time()
        };
        match a & 0x1c {
            0 => self.vdp.read_data(),
            4 if cpu => {
                let end = self.line_cycle + crate::cpu::m68000::base_cycles(self.op) * 7;
                // Unused bits return the prefetched word at the 68000 PC.
                let pc = self.pc & 0xff_fffe;
                // Only D15..D10 come from the prefetch. Peeking has no bus effects.
                let pre = (self.peek(pc) as u16) << 8;
                self.vdp.read_status(end, false) & 0x3ff | pre & 0xfc00
            }
            4 => self.vdp.read_status(cycle, false) & 0x3ff | 0xfc00,
            8 | 0xc => self.vdp.hv_counter(cycle),
            // Open bus, as at other unused 68000 addresses.
            _ if cpu => {
                let pc = self.pc & 0xff_fffe;
                (self.peek(pc) as u16) << 8 | self.peek(pc + 1) as u16
            }
            _ => 0xffff,
        }
    }

    fn vdp_write(&mut self, a: u32, v: u16, cpu: bool, even_byte: bool) {
        if !cpu && a & 0xe0 != 0 {
            return;
        }
        let cycle = if cpu {
            self.line_cycle
        } else {
            self.z80_time()
        };
        match a & 0x1c {
            0 => {
                // A later access in the same instruction sees the wait.
                let wait = self.vdp.write_data(v, cycle, cpu);
                if cpu {
                    self.add_stall(wait);
                    self.line_cycle += wait;
                }
            }
            4 => {
                let before = self.vdp.ipl();
                // GPGX sets the level the 68000 sees when a write switches
                // the enable bit of a pending interrupt (`set_irq_line`).
                if cpu && !self.irq_delaying && !self.vdp.pending() && v & 0xfe00 == 0x8000 {
                    let (bit, pending) = if v & 0x100 == 0 {
                        (0x10, self.vdp.hint_pending)
                    } else {
                        (0x20, self.vdp.vint_pending)
                    };
                    if pending && (self.vdp.regs[(v >> 8) as usize & 1] ^ v as u8) & bit != 0 {
                        self.irq_stale = None;
                    }
                }
                let dma = self.vdp.write_ctrl(v, cycle);
                let after = self.vdp.ipl();
                if cpu && !self.irq_delaying && after != before {
                    self.step_event = true;
                }
                if cpu && !self.irq_delaying && after > before {
                    if self.op & 0xf000 != 0x2000 {
                        self.irq_hold = Some((before, after));
                    } else {
                        // MOVE.L may be mid-instruction, so GPGX raises its IRQ at once.
                        self.irq_mid = true;
                    }
                }
                if dma {
                    if self.dma_latency() {
                        self.vdp.skip_first_dma_word();
                    }
                    if let Some(end) = self.mem_dma(cycle)
                        && cpu
                    {
                        self.add_stall(end.saturating_sub(self.line_cycle));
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
        if let Some(s) = &mut self.scd
            && let Some(m) = s.main_addr(a).filter(|&m| m < 0x40_0000)
        {
            return (s.hw.main_read8(m) as u16) << 8 | s.hw.main_read8(m + 1) as u16;
        }
        if a < 0x40_0000 {
            if let Some(w) = self.svp.as_ref().and_then(|s| s.read16(a)) {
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
    /// It first waits for a 68000-memory DMA to release the bus. Like
    /// GPGX, the wait starts at the access time (after the instruction's
    /// table cycles); `run_z80` adds the instruction's extra cycles (a
    /// repeat, a taken branch) after it.
    fn z80_bus_access(&mut self) {
        let dma_end = self.dma_end.saturating_sub(self.frame_mclk);
        let t = self.z80_time();
        if t < dma_end && self.vdp.mem_dma_active() {
            self.z80_dma_wait = true;
        }
        self.z80_cycle = t.max(dma_end) + 3 * 15;
        self.z80_instr = u16::MAX;
        self.z80_events |= Z80_BUS_WAIT;
    }

    /// GPGX `m68k_update_irq`: an interrupt the VDP raises (enabled) adds
    /// its level to the one the 68000 sees, which can still be stale after
    /// a delayed interrupt. `before` is the VDP's level before the event.
    fn irq_event(&mut self, before: u8, level: u8) {
        let seen = match self.irq_stale {
            Some((l, at)) if at == before => l,
            _ => before,
        };
        // GPGX ORs the levels, so 2 and 4 make 6; the VDP gives the higher.
        #[cfg(feature = "gpgx-parity")]
        let seen = seen | level;
        #[cfg(not(feature = "gpgx-parity"))]
        let seen = seen.max(level);
        let now = self.vdp.ipl();
        self.irq_stale = (seen != now).then_some((seen, now));
    }

    #[inline]
    fn add_stall(&mut self, wait: u32) {
        self.stall += wait;
        self.step_event |= wait != 0;
    }

    fn z80_wait(&mut self) {
        self.add_stall(7);
        self.line_cycle += 7;
    }

    fn peek(&self, a: u32) -> u8 {
        let a = a & 0xff_ffff;
        if let Some(s) = &self.scd
            && let Some(m) = s.main_addr(a).filter(|&m| m < 0x40_0000)
        {
            return s.hw.main_peek8(m);
        }
        match a {
            a @ 0..=0x3f_ffff => self
                .cart
                .fast_read8(a)
                .unwrap_or_else(|| self.cart.read8(a)),
            a @ 0x40_0000..=0x7f_ffff if self.scd.is_none() => {
                self.cart.linear_ext_read(a).unwrap_or(0)
            }
            a @ 0xe0_0000.. => self.ram[((a & 0xffff) ^ 1) as usize],
            _ => 0,
        }
    }

    /// A database board's read with the open bus its handler falls back to:
    /// the 68000's prefetch, even when the Z80 reads (GPGX's handlers call
    /// `m68k_read_bus_8/16`).
    fn board_value(&self, r: cart::BoardRead, a: u32) -> u32 {
        match r {
            cart::BoardRead::Data(d) => d,
            cart::BoardRead::Bus8 => self.peek(self.pc | (a & 1)) as u32,
            cart::BoardRead::Bus16 => {
                let pc = self.pc & 0xff_fffe;
                (self.peek(pc) as u32) << 8 | self.peek(pc + 1) as u32
            }
        }
    }

    fn z80_area_read(&mut self, a: u32, z80: bool) -> u8 {
        match a & 0x7fff {
            0..=0x3fff => self.zram[(a & 0x1fff) as usize],
            0x4000..=0x5fff => {
                let t = self.ym_time(z80);
                let v = self.read_ym((a & 3) as u8, t);
                #[cfg(feature = "trace")]
                crate::trace::ym(true, a & 3, t, v);
                v
            }
            _ => 0xff,
        }
    }

    /// A read of YM2612 port `port` at frame master clock `t`.
    fn read_ym(&mut self, port: u8, t: u32) -> u8 {
        let at = self.ym_to(t);
        self.ym.read(at, port)
    }

    /// The frame master clock from which a YM2612 status read returns other
    /// than `v`, the status a read returned at the chip's current time: when
    /// BUSY clears or a timer sets its flag.
    fn ym_status_change(&self, v: u8) -> u32 {
        // Reads after the cycle's start come before the next one.
        self.ym.status_change(v).map_or(u32::MAX, |cycle| {
            (self.snd.ym_next + cycle * YM_CLK + 1).saturating_sub(YM_DIV + YM_CLK)
        })
    }

    /// The master clock at which a Z80 instruction (`instr`, as
    /// `z80_instr` had it) of `c` T-states that waited on the 68000 bus
    /// ends: after its last 68000-bus access, with the cycles GPGX counts
    /// after the accesses.
    fn z80_resume(&self, instr: u16, c: u32) -> u32 {
        let table = if instr < 0x4000 {
            crate::cpu::z80::base_cycles_of(|i| self.zram[(instr as usize + i) & 0x1fff])
        } else {
            0
        };
        self.z80_cycle + c.saturating_sub(table) * 15
    }

    fn ym_time(&self, z80: bool) -> u32 {
        self.frame_mclk
            + if z80 {
                self.z80_time()
            } else {
                self.line_cycle
            }
    }

    /// Master clock at which the running Z80 instruction's accesses happen.
    /// GPGX counts an instruction's cycles before running it, so they see
    /// the time at its end. Worked out only when the Z80 makes such an
    /// access, from the instruction's bytes, which no instruction changes
    /// before it.
    fn z80_time(&self) -> u32 {
        let pc = self.z80_instr;
        if pc >= 0x4000 {
            return self.z80_cycle;
        }
        self.z80_cycle
            + crate::cpu::z80::base_cycles_of(|i| self.zram[(pc as usize + i) & 0x1fff]) * 15
    }

    fn z80_area_write(&mut self, a: u32, v: u8, z80: bool) {
        match a & 0x7fff {
            0..=0x3fff => {
                #[cfg(feature = "trace")]
                {
                    let (who, t) = match (z80, self.z80_instr) {
                        (true, pc) if pc < 0x4000 => (pc as u32 | 0x0100_0000, self.z80_cycle),
                        (true, _) => (0x01ff_ffff, self.z80_cycle),
                        (false, _) => (self.pc, self.frame_mclk + self.line_cycle),
                    };
                    crate::trace::zwatch(who, t, a & 0x1fff, v);
                }
                self.zram[(a & 0x1fff) as usize] = v
            }
            0x4000..=0x5fff => {
                #[cfg(feature = "trace")]
                crate::trace::ym(false, a & 3, self.ym_time(z80), v);
                let at = self.ym_to(self.ym_time(z80));
                self.ym.write(at, (a & 3) as u8, v)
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
            self.reset_ym(self.frame_mclk + self.line_cycle);
            if !self.z80_reset
                && let Some(z) = z80
            {
                z.reset();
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
    /// The step's last BUSREQ or RESET write ([`Hw::sys_write8`]'s pair):
    /// bit 0 set for one, bit 1 its `reset` and bit 2 its `on`; 0 for none.
    /// A byte that starts at 0 like `z80`, so the scheduler builds the bus
    /// with one store and tests the write with one load.
    z80_ctl: u8,
    /// The Z80 through its bank window: unused addresses read $FF (GPGX
    /// `zbank_unused_r`), not the 68000's prefetch.
    z80: bool,
}

impl MainBus<'_> {
    // Advance within a DBF loop over zero or more plain NOPs.
    // Re-read the loop from side-effect-free memory. The branch
    // that would underflow and the instruction that crosses the
    // scheduler boundary always execute normally.
    #[inline(never)]
    fn delay(&mut self, cpu: &mut M68000) {
        let head = cpu.pc;
        let branch = cpu.inst_pc();
        if head != branch && self.read16_fast(head & 0xff_ffff) != Some(0x4e71) {
            self.hw.idle.reject_delay(head);
            return;
        }
        let first = self.hw.line_cycle + 10 * 7;
        let target = self.hw.idle_target;
        if first + 4 * 7 >= target
            || self.hw.stall != 0
            || self.hw.irq_hold.is_some()
            || self.hw.irq_stale.is_some()
            || self.hw.irq_delaying
            || self.hw.irq_mid
            || !cpu.next_is_instruction()
        {
            return;
        }
        let op = cpu.opcode();
        if self.read16_fast(branch & 0xff_ffff) != Some(op)
            || self.read16_fast(branch.wrapping_add(2) & 0xff_ffff)
                != Some(head.wrapping_sub(branch).wrapping_sub(2) as u16)
        {
            return;
        }
        let reg = (op & 7) as usize;
        let mut remaining = cpu.d[reg] & 0xffff;
        let mut cycles = 0;
        let mut refresh = self.hw.refresh;
        let mut t = first;
        let mut pc = head;
        loop {
            let c = if pc == branch {
                if remaining == 0 {
                    break;
                }
                10
            } else {
                if self.read16_fast(pc & 0xff_ffff) != Some(0x4e71) {
                    self.hw.idle.reject_delay(head);
                    break;
                }
                4
            };
            let due = t >= refresh;
            let end = t + (c + 2 * u32::from(due)) * 7;
            if end >= target {
                break;
            }
            if due {
                refresh = t + REFRESH_MCLK;
            }
            if pc == branch {
                remaining -= 1;
                pc = head;
            } else {
                pc = pc.wrapping_add(2);
            }
            t = end;
            cycles += c;
            #[cfg(test)]
            {
                self.hw.idle.skipped += 1;
            }
        }
        cpu.d[reg] = (cpu.d[reg] & 0xffff_0000) | remaining;
        cpu.pc = pc;
        cpu.total_cycles += u64::from(cycles);
        self.hw.stall = t - first;
        self.hw.step_event = true;
        self.hw.refresh = refresh;
    }
}

impl M68kBus for MainBus<'_> {
    // Work RAM and plain cartridge ROM take the fast path: no device
    // decodes those addresses before them, so the full decode would read
    // them alike, which debug builds check on every such access.
    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        let a = addr & 0xff_ffff;
        let hw = &*self.hw;
        let fast = if a >= 0xe0_0000 {
            Some(hw.ram[((a & 0xffff) ^ 1) as usize])
        } else {
            hw.cart.fast_read8(a)
        };
        if let Some(v) = fast {
            debug_assert_eq!(v, self.read8_full(a), "fast read8 at {a:06X}");
            return v;
        }
        self.read8_full(a)
    }

    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        let a = addr & 0xff_fffe;
        if let Some(w) = self.read16_fast(a) {
            return w;
        }
        self.read16_full(a)
    }

    #[inline]
    fn read32(&mut self, a: u32) -> u32 {
        if let Some(value) = self.hw.cart.linear_read32(a) {
            return value;
        }
        if a >= 0xe0_0000 {
            let i = (a & 0xffff) as usize;
            if let Some(bytes) = self.hw.ram.get(i..i + 4) {
                // Work RAM stores each word in little-endian byte order.
                return u32::from_le_bytes(bytes.try_into().unwrap()).rotate_left(16);
            }
        }
        let hi = u32::from(self.read16(a));
        let lo = u32::from(self.read16((a + 2) & 0xff_ffff));
        hi << 16 | lo
    }

    #[inline]
    fn read16_fast(&mut self, a: u32) -> Option<u16> {
        let hw = &*self.hw;
        // Most word reads fetch code from ROM. The cartridge table
        // ends at $3FFFFF, below the first work RAM mirror.
        let w = hw.cart.fast_read16(a).or_else(|| {
            if a < 0xe0_0000 {
                return None;
            }
            let i = (a & 0xffff) as usize;
            Some(u16::from_le_bytes(hw.ram[i..i + 2].try_into().unwrap()))
        });
        if let Some(w) = w {
            debug_assert_eq!(w, self.read16_full(a), "fast read16 at {a:06X}");
        }
        w
    }

    #[inline]
    fn write8(&mut self, addr: u32, v: u8) {
        let a = addr & 0xff_ffff;
        if a >= 0xe0_0000 {
            #[cfg(feature = "trace")]
            crate::trace::watch(self.hw.pc, self.hw.frame_mclk + self.hw.line_cycle, a, v);
            self.hw.ram[((a & 0xffff) ^ 1) as usize] = v;
            return;
        }
        self.write8_full(a, v)
    }

    #[inline]
    fn write16(&mut self, addr: u32, v: u16) {
        let a = addr & 0xff_fffe;
        if a >= 0xe0_0000 {
            let hw = &mut *self.hw;
            #[cfg(feature = "trace")]
            {
                let t = hw.frame_mclk + hw.line_cycle;
                crate::trace::watch(hw.pc, t, a, (v >> 8) as u8);
                crate::trace::watch(hw.pc, t, a | 1, v as u8);
            }
            let i = (a & 0xffff) as usize;
            hw.ram[i..i + 2].copy_from_slice(&v.to_le_bytes());
            return;
        }
        self.write16_full(a, v)
    }

    #[inline]
    fn write32(&mut self, a: u32, value: u32) {
        if !cfg!(feature = "trace") && a >= 0xe0_0000 {
            let i = (a & 0xffff) as usize;
            if let Some(bytes) = self.hw.ram.get_mut(i..i + 4) {
                bytes.copy_from_slice(&value.rotate_left(16).to_le_bytes());
                return;
            }
        }
        self.write16(a, (value >> 16) as u16);
        self.write16((a + 2) & 0xff_ffff, value as u16);
    }

    fn opcode(&mut self, op: u16) {
        self.hw.op = op;
    }

    fn data_pc(&mut self, pc: u32) {
        self.hw.pc = pc;
    }

    #[inline]
    fn loop_branch(&mut self, cpu: &mut M68000) {
        // Trace builds log every instruction instead.
        if !cfg!(feature = "trace") && self.hw.idle.candidate(cpu.pc) {
            self.hw.idle_loop(cpu);
        }
    }

    #[inline]
    fn delay_branch(&mut self, cpu: &mut M68000) {
        if !cfg!(feature = "trace") && self.hw.idle.delay_candidate(cpu.pc) {
            self.delay(cpu);
        }
    }

    fn irq_ack(&mut self, level: u8) -> Option<u8> {
        // GPGX: 44 cycles plus 6-15 wait cycles set by E-clock alignment.
        const WAIT: [u32; 10] = [6, 15, 14, 13, 12, 11, 10, 9, 8, 7];
        let e_phase = self.hw.irq_mclk.div_euclid(7).rem_euclid(10);
        self.hw.add_stall(WAIT[e_phase as usize] * 7);
        self.hw.vdp.ack(level);
        self.hw.irq_stale = None;
        None
    }

    fn tas_writeback(&self) -> bool {
        false
    }
}

impl MainBus<'_> {
    /// The full decode of a byte read (24-bit `a`).
    #[inline(never)]
    fn read8_full(&mut self, a: u32) -> u8 {
        let hw = &mut *self.hw;
        if let Some(s) = &mut hw.scd
            && let Some(m) = s.main_addr(a)
        {
            // GPGX's access time: the instruction's table cycles have passed.
            let t = hw.line_cycle + crate::cpu::m68000::base_cycles(hw.op) * 7;
            return s.main_read8_at(m, t);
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
        if let Some(v) = hw.cart.byte_mirror(a) {
            return v;
        }
        if hw.cart.board_reads(a) {
            let r = hw.cart.board_read(a, hw.io.buttons[0]);
            let d = hw.board_value(r, a);
            // GPGX's $A130xx handlers return a word; a byte read takes the
            // half the address selects.
            return if a >> 8 == 0xa130 && a & 1 == 0 {
                (d >> 8) as u8
            } else {
                d as u8
            };
        }
        match a {
            0..=0x3f_ffff => hw
                .cart
                .read8_bus(a, hw.io.jcart_pads)
                .unwrap_or_else(|| hw.peek(hw.pc | (a & 1))),
            0x40_0000..=0x7f_ffff if hw.scd.is_some() => hw.cart.linear_ext_read(a).unwrap_or(0xff),
            0x40_0000..=0x7f_ffff => hw.cart.linear_ext_read(a).unwrap_or_else(|| {
                if self.z80 {
                    0xff
                } else {
                    hw.peek(hw.pc | (a & 1))
                }
            }),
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
            // Unused and illegal addresses return the prefetched word at the
            // 68000 PC: GPGX's open bus, and its lock-up areas with the
            // default "System Lock-Ups" option, which forces DTACK.
            _ => {
                if self.z80 {
                    0xff
                } else {
                    hw.peek(hw.pc | (a & 1))
                }
            }
        }
    }

    /// The full decode of a word read (even 24-bit `a`).
    #[inline(never)]
    fn read16_full(&mut self, a: u32) -> u16 {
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
        if hw.cart.board_reads(a) {
            let r = hw.cart.board_read(a, hw.io.buttons[0]);
            return hw.board_value(r, a) as u16;
        }
        match a {
            0..=0x3f_ffff if !hw.cd_boot() => {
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

    /// The full decode of a byte write (24-bit `a`).
    #[inline(never)]
    fn write8_full(&mut self, a: u32, v: u8) {
        let hw = &mut *self.hw;
        if let Some(s) = &mut hw.scd
            && let Some(m) = s.main_addr(a)
        {
            let t = hw.line_cycle + crate::cpu::m68000::base_cycles(hw.op) * 7;
            return s.main_write8_at(m, v, t);
        }
        if hw.pico.is_some() && (0x80_0000..=0xa1_ffff).contains(&a) {
            return;
        }
        if hw.svp.as_mut().is_some_and(|s| s.write8(a, v)) {
            return;
        }
        if hw.cart.board_writes(a) {
            return hw.cart.board_write(a, v as u32, false);
        }
        match a {
            0..=0x3f_ffff => hw.cart.write8(a, v),
            0x40_0000..=0x7f_ffff if hw.cart.sram_hit(a) => hw.cart.write8(a, v),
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
                if let Some((reset, on)) = Hw::sys_write8(a, v) {
                    hw.step_event = true;
                    self.z80_ctl = 1 | u8::from(reset) << 1 | u8::from(on) << 2;
                }
            }
            // The mapper is on D0-D7, so a byte written to an even address does
            // not reach it. Premier Manager depends on that: it writes 0 to
            // $A130F0 before it uses its backup RAM and $FF after. GPGX takes
            // the 0 as $A130F1's, which hides the RAM.
            0xa1_30f0..=0xa1_30ff if a & 1 != 0 || cfg!(feature = "gpgx-parity") => {
                hw.cart.write_reg(a | 1, v)
            }
            0xa1_3000..=0xa1_305f if !hw.cd_boot() => hw.cart.write_time(a),
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => {
                hw.vdp_write(a, v as u16 * 0x101, true, a & 1 == 0)
            }
            0xe0_0000..=0xff_ffff => {
                #[cfg(feature = "trace")]
                crate::trace::watch(hw.pc, hw.frame_mclk + hw.line_cycle, a, v);
                hw.ram[((a & 0xffff) ^ 1) as usize] = v
            }
            _ => {}
        }
    }

    /// The full decode of a word write (even 24-bit `a`).
    #[inline(never)]
    fn write16_full(&mut self, a: u32, v: u16) {
        let hw = &mut *self.hw;
        if let Some(s) = &mut hw.scd
            && let Some(m) = s.main_addr(a)
        {
            let t = hw.line_cycle + crate::cpu::m68000::base_cycles(hw.op) * 7;
            s.main_write8_at(m, (v >> 8) as u8, t);
            return s.main_write8_at(m | 1, v as u8, t);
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
        if hw.cart.board_writes(a) {
            return hw.cart.board_write(a, v as u32, true);
        }
        match a {
            0..=0x3f_ffff if hw.cart.write16(a, v) => {}
            0xc0_0000..=0xdf_ffff if a & 0xe7_00e0 == 0xc0_0000 => hw.vdp_write(a, v, true, false),
            0xe0_0000..=0xff_ffff => {
                #[cfg(feature = "trace")]
                {
                    let t = hw.frame_mclk + hw.line_cycle;
                    crate::trace::watch(hw.pc, t, a, (v >> 8) as u8);
                    crate::trace::watch(hw.pc, t, a | 1, v as u8);
                }
                let i = (a & 0xffff) as usize;
                hw.ram[i] = v as u8;
                hw.ram[i + 1] = (v >> 8) as u8;
            }
            0xa1_0000..=0xa1_001f => {
                hw.io.now = hw.frame_mclk + hw.line_cycle;
                hw.io.write((a >> 1) & 0xf, v as u8)
            }
            0xa1_1100..=0xa1_12ff => {
                if let Some((reset, on)) = Hw::sys_write8(a, (v >> 8) as u8) {
                    hw.step_event = true;
                    self.z80_ctl = 1 | u8::from(reset) << 1 | u8::from(on) << 2;
                }
            }
            0xa1_30f0..=0xa1_30ff => hw.cart.write_reg(a | 1, v as u8),
            0xa1_3000..=0xa1_305f if !hw.cd_boot() => hw.cart.write_time(a),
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
}

struct ZBus<'a>(&'a mut Hw);

impl Z80Bus for ZBus<'_> {
    // The Z80's own RAM takes the fast path: nothing else decodes it.
    #[inline]
    fn read(&mut self, a: u16) -> u8 {
        if a < 0x4000 {
            return self.0.zram[(a & 0x1fff) as usize];
        }
        self.read_full(a)
    }

    #[inline]
    fn write(&mut self, a: u16, v: u8) {
        // Trace builds take the full path, which watches Z80 RAM.
        #[cfg(not(feature = "trace"))]
        if a < 0x4000 {
            self.0.zram[(a & 0x1fff) as usize] = v;
            return;
        }
        self.write_full(a, v)
    }

    fn input(&mut self, _port: u16) -> u8 {
        0xff
    }

    fn output(&mut self, _port: u16, _v: u8) {}

    #[inline]
    fn jumped_back(&mut self, from: u16, to: u16) {
        if from.wrapping_sub(to) < z80_idle::SPAN && !self.0.zram.rejected.has(to) {
            self.0.z80_events |= Z80_JUMPED_BACK;
        }
    }
}

impl ZBus<'_> {
    /// The full decode of a read.
    #[inline(never)]
    fn read_full(&mut self, a: u16) -> u8 {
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
                MainBus {
                    hw,
                    z80_ctl: 0,
                    z80: true,
                }
                .read8(addr)
            }
        }
    }

    /// The full decode of a write.
    #[inline(never)]
    fn write_full(&mut self, a: u16, v: u8) {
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
            MainBus {
                hw,
                z80_ctl: 0,
                z80: true,
            }
            .write8(addr, v);
        }
    }
}

pub struct Genesis {
    pub cpu: M68000,
    pub z80: Z80,
    pub hw: Hw,
    cpu_mclk: u32,
    z80_mclk: u32,
    /// GPGX's treble response for the PSG and FM; only its delay when `hp`
    /// is bypassed.
    treble: Treble,
    /// Holds the Sega CD's PCM and CD-DA back by the PSG and FM's delay,
    /// since they skip the filter.
    cd_delay: Delay<MIX_DELAY>,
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
    /// A wait loop of the Z80's being checked for a fast-forward.
    zloop: Box<z80_idle::ZLoop>,
}

impl Genesis {
    /// `region`: `(export, pal)`, or None to auto-detect from the header
    /// (USA > Japan > Europe > Japan PAL, else USA). A program that stops
    /// because of its header's checksum gets the right one.
    pub fn new(rom: &[u8], region: Option<(bool, bool)>) -> Result<Self, String> {
        let mut g = Self::build(rom, region)?;
        let (old, right) = cart::sums(&g.hw.cart.rom);
        if old != right && !cfg!(feature = "gpgx-parity") {
            let power_on = || Self::build(rom, region).unwrap();
            if checksum::stops_for(old, right, power_on) {
                g.hw.cart.rom[0x18e..0x190].copy_from_slice(&right.to_be_bytes());
            }
        }
        Ok(g)
    }

    /// The machine as `new` gives it, but with the header as it is.
    pub(crate) fn build(rom: &[u8], region: Option<(bool, bool)>) -> Result<Self, String> {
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
        io.read_gun_profile(&cart.rom);
        // The I/O field of a header, which names SEGA. Zany Golf (REV 00) has
        // code there instead, and reads the pad as if it had three buttons.
        let header = cart.rom[0x100..0x110].windows(4).any(|w| w == b"SEGA");
        io.six_default =
            cart.rom[0x190..0x19e].contains(&b'6') && (header || cfg!(feature = "gpgx-parity"));
        io.six_button = [io.six_default; 2];
        io.revision = cart.console_version;
        let svp = svp::present(&cart.rom).then(|| Box::new(svp::Svp::new(&cart.rom)));
        let hw = Hw {
            ram: vec![0; 0x10000],
            zram: Box::new(ZRam {
                bytes: [0; 0x2000],
                rejected: z80_idle::Rejected::new(),
            }),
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
            step_event: false,
            refresh: 0,
            idle: Box::new(idle::IdleLoop::new()),
            idle_target: 0,
            pc: 0,
            frame_mclk: 0,
            z80_cycle: 0,
            z80_instr: u16::MAX,
            z80_events: 0,
            dma_end: 0,
            z80_dma_wait: false,
            irq_mclk: 0,
            op: 0,
            irq_hold: None,
            irq_delaying: false,
            irq_mid: false,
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
            treble: Treble::new(),
            cd_delay: Delay::new(),
            hp: DcBlock::new(0),
            audio: Vec::with_capacity(2048),
            frames: 0,
            fresh: true,
            frame_line: 0,
            prev_start: 0,
            prev_ipl: 0xff,
            zloop: Box::new(z80_idle::ZLoop::new()),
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

    /// Sega CD with a boot ROM (BIOS) of at most 128 KiB and an empty tray;
    /// a disc goes in with `Scd::insert`.
    pub fn new_cd(bios: &[u8], region: Option<(bool, bool)>) -> Result<Self, String> {
        if !(0x200..=0x20000).contains(&bios.len()) {
            return Err("Sega CD BIOS must be 512 bytes to 128 KiB".into());
        }
        let mut g = Self::build(bios, region)?;
        let hz = if g.hw.vdp.pal { 53_203_424 } else { 53_693_175 };
        g.hw.pico = None;
        g.hw.svp = None;
        g.hw.io.scd = true;
        g.hw.scd = Some(Box::new(Scd::new(bios, hz)));
        g.reset();
        Ok(g)
    }

    /// Mode 1: attach the Mega-CD (boot ROM `bios`, at most 128 KiB, and
    /// `disc`) to this cartridge, at `$400000-$7FFFFF`, and power on again.
    /// MSU-MD hacks and the few cartridges made for the add-on use it.
    pub fn attach_cd(
        &mut self,
        bios: &[u8],
        disc: Option<crate::scd::cd::Disc>,
    ) -> Result<(), String> {
        if !(0x200..=0x20000).contains(&bios.len()) {
            return Err("Sega CD BIOS must be 512 bytes to 128 KiB".into());
        }
        if self.hw.pico.is_some() || self.hw.svp.is_some() {
            return Err("this cartridge cannot take the Mega-CD".into());
        }
        let hz = if self.hw.vdp.pal {
            53_203_424
        } else {
            53_693_175
        };
        let mut s = Scd::new(bios, hz);
        s.mode1 = true;
        s.insert(disc);
        self.hw.io.scd = true;
        self.hw.scd = Some(Box::new(s));
        self.reset();
        Ok(())
    }

    pub fn reset(&mut self) {
        if let Some(s) = &mut self.hw.scd {
            s.reset();
        }
        self.hw.cart.reset();
        self.hw.sync_fast();
        if let Some(s) = &mut self.hw.svp {
            s.reset(&self.hw.cart.rom);
        }
        self.hw.io.reset();
        let pal = self.hw.vdp.pal;
        let sprite_limit = self.hw.vdp.sprite_limit;
        self.hw.vdp = Vdp::new(pal);
        self.hw.vdp.sprite_limit = sprite_limit;
        self.hw.ym.reset();
        self.hw.psg = Psg::new();
        self.hw.snd = SoundClock::new();
        let bypass = self.hp.bypass;
        self.hp = DcBlock::new(self.sample_rate() as u32);
        self.hp.bypass = bypass;
        self.treble.clear();
        self.cd_delay.clear();
        self.hw.z80_busreq = false;
        self.hw.z80_reset = true;
        self.hw.z80_bank = 0;
        self.hw.z80_irq = false;
        self.hw.z80_dma_wait = false;
        self.hw.z80_events = 0;
        self.hw.dma_end = 0;
        self.hw.stall = 0;
        self.hw.irq_hold = None;
        self.hw.irq_delaying = false;
        self.hw.irq_mid = false;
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
            z80_ctl: 0,
            z80: false,
        };
        self.cpu.reset(&mut bus);
        // The reset exception itself takes 40 CPU cycles.
        self.cpu_mclk = crate::sms::power_on_mclk(self.hw.vdp.total_lines(), pal) + 40 * 7;
        self.z80_mclk = self.cpu_mclk / 15 * 15;
        self.hw.refresh = (self.cpu_mclk / REFRESH_MCLK + 1) * REFRESH_MCLK;
        self.prev_start = 0;
        self.prev_ipl = 0xff;
        self.fresh = true;
    }

    fn run_until(&mut self, target: u32) {
        // An interrupt that an SR write lets through is taken at once, even
        // past `target`, so before the next line raises its own interrupts
        // (GPGX `m68ki_set_sr`).
        let mut sr_irq = false;
        // Only `run_frame` moves to another line.
        let line_mclk = self.frame_line as i64 * LINE_MCLK as i64;
        // Wait loops fast-forward within this call only (`idle`).
        self.hw.idle_target = target;
        while self.cpu_mclk < target || std::mem::take(&mut sr_irq) {
            if let Some(irq) = self.run_plain(target) {
                sr_irq = irq;
                continue;
            }
            // These are rarely set: cleared only when set, they cost no store
            // on the usual path.
            let held = self.hw.irq_hold;
            if held.is_some() {
                self.hw.irq_hold = None;
            }
            self.hw.irq_delaying = held.is_some();
            let vdp = self.hw.vdp.ipl();
            self.cpu.ipl = match (held, self.hw.irq_stale) {
                (Some((before, _)), _) => before,
                (None, Some((level, at))) if at == vdp => level,
                (_, stale) => {
                    if stale.is_some() {
                        self.hw.irq_stale = None;
                    }
                    vdp
                }
            };
            // The bus refresh stalls the next instruction fetch by 2 cycles
            // every 128 CPU cycles (GPGX's model of Mega Drive DRAM refresh).
            let fetch = self.cpu.next_is_instruction();
            #[cfg(feature = "trace")]
            if fetch {
                crate::trace::m68k(self.frames, self.hw.vdp.line, self.cpu_mclk, &self.cpu);
            }
            if fetch && held.is_none() && self.cpu_mclk >= self.hw.refresh {
                self.hw.refresh = self.cpu_mclk + REFRESH_MCLK;
                self.cpu_mclk += 2 * 7;
            }
            let start = self.cpu_mclk;
            let ipl = self.cpu.ipl;
            if !fetch {
                // The E-clock reference of an interrupt acknowledge, which
                // only a step that runs no instruction can make.
                let at = if ipl == self.prev_ipl {
                    self.prev_start
                } else {
                    start
                };
                // Avoid u32 wrap across frame_line == 0 when `prev_start` came from the previous line.
                self.hw.irq_mclk = line_mclk + at as i32 as i64;
            }
            (self.prev_start, self.prev_ipl) = if fetch { (start, ipl) } else { (0, 0xff) };
            if held.is_some() && fetch {
                // GPGX takes the delayed interrupt with the E-clock phase of
                // the instruction it let through.
                self.prev_ipl = self.hw.vdp.ipl();
            }
            // A CPU about to run an instruction is never idle.
            if held.is_none() && !fetch && self.cpu.is_idle() {
                let rem = target - self.cpu_mclk;
                self.cpu.total_cycles += u64::from(rem.div_ceil(7));
                self.cpu_mclk = target;
                break;
            }
            self.hw.line_cycle = self.cpu_mclk;
            let mut bus = MainBus {
                hw: &mut self.hw,
                z80_ctl: 0,
                z80: false,
            };
            let c = self.cpu.step(&mut bus);
            let z80_ctl = bus.z80_ctl;
            sr_irq = self.finish_step(start, c, fetch, held, z80_ctl, target);
        }
        self.run_z80(target);
        // `gpgx-parity`: GPGX runs the Mega-CD only to the end of each line
        // (`scd_update`), not to the VINT point.
        let cd = !cfg!(feature = "gpgx-parity") || target == LINE_MCLK;
        if let Some(s) = &mut self.hw.scd
            && cd
        {
            s.run(target);
        }
    }

    /// Runs instructions back to back while each is all that happens, with
    /// the bus refresh: no interrupt held back, stale or due, and no Z80
    /// control write, mid-instruction interrupt, stall or (at `target`) SR
    /// write inside it. Returns `None` when the next step needs
    /// `run_until`'s general path, or else, once a step ends at `target` or
    /// needs [`Genesis::finish_step`], whether an interrupt is taken at once.
    #[inline(always)]
    fn run_plain(&mut self, target: u32) -> Option<bool> {
        if self.hw.irq_hold.is_some() || self.hw.irq_stale.is_some() {
            return None;
        }
        self.hw.irq_delaying = false;
        self.hw.step_event = self.hw.stall != 0 || self.hw.irq_mid;
        let ipl = self.hw.vdp.ipl();
        self.cpu.ipl = ipl;
        if !self.cpu.can_execute(ipl) {
            return None;
        }
        // The VDP can change its level during an instruction only on
        // a control write. That write ends this run, even for a drop.
        self.cpu.sample_ipl();
        // The bus sees the current time in line_cycle. Only leaving
        // this loop needs the scheduler time and previous E-clock phase.
        let mut mclk = self.cpu_mclk;
        // The first Z80 control write leaves this loop. Until then
        // the same main bus is valid for every instruction in the run.
        let mut bus = MainBus {
            hw: &mut self.hw,
            z80_ctl: 0,
            z80: false,
        };
        loop {
            debug_assert_eq!(ipl, bus.hw.vdp.ipl());
            #[cfg(feature = "trace")]
            crate::trace::m68k(self.frames, bus.hw.vdp.line, mclk, &self.cpu);
            if mclk >= bus.hw.refresh {
                bus.hw.refresh = mclk + REFRESH_MCLK;
                mclk += 2 * 7;
            }
            let start = mclk;
            bus.hw.line_cycle = start;
            let c = self.cpu.step_at_sampled_ipl(&mut bus);
            let end = start + c.max(4) * 7;
            debug_assert!(
                bus.hw.step_event
                    || (bus.z80_ctl == 0
                        && !bus.hw.irq_mid
                        && bus.hw.stall == 0
                        && bus.hw.irq_hold.is_none())
            );
            if bus.hw.step_event || end >= target && writes_sr(self.cpu.opcode()) {
                let z80_ctl = bus.z80_ctl;
                (self.prev_start, self.prev_ipl, self.cpu_mclk) = (start, ipl, start);
                return Some(self.finish_step(start, c, true, None, z80_ctl, target));
            }
            // As `finish_step` does.
            if end >= bus.hw.refresh
                && refresh_skip(self.cpu.opcode(), c.max(4))
                    .is_some_and(|v| start + v * 7 >= bus.hw.refresh)
            {
                bus.hw.refresh += REFRESH_MCLK;
            }
            if end >= target {
                (self.prev_start, self.prev_ipl, self.cpu_mclk) = (start, ipl, end);
                return Some(false);
            }
            if !self.cpu.can_execute(ipl) {
                (self.prev_start, self.prev_ipl, self.cpu_mclk) = (start, ipl, end);
                return None;
            }
            mclk = end;
        }
    }

    /// The rest of a step of `run_until` whose CPU step started at `start`
    /// and took `c` cycles: the refresh, the delayed-interrupt bookkeeping,
    /// a Z80 control write and the time. Returns whether an interrupt an SR
    /// write lets through is taken at once, past `target`.
    #[inline(never)]
    fn finish_step(
        &mut self,
        start: u32,
        c: u32,
        fetch: bool,
        held: Option<(u8, u8)>,
        z80_ctl: u8,
        target: u32,
    ) -> bool {
        let c = c.max(4);
        // Only an instruction spanning the next refresh can defer it.
        // The variable part never exceeds the instruction's own cycles.
        let elapsed = c * 7;
        if fetch
            && start + elapsed >= self.hw.refresh
            && refresh_skip(self.cpu.opcode(), c).is_some_and(|v| start + v * 7 >= self.hw.refresh)
        {
            self.hw.refresh += REFRESH_MCLK;
        }
        if held.is_some() && fetch {
            let at = handler_cycles(self.cpu.opcode(), c) * 7;
            self.prev_start = start.wrapping_add_signed(at);
        }
        if z80_ctl != 0 {
            self.z80_control(z80_ctl & 2 != 0, z80_ctl & 4 != 0, start);
        }
        let mid = self.hw.irq_mid;
        if mid {
            self.hw.irq_mid = false;
            // The E-clock phase is this instruction's start.
            self.prev_ipl = self.hw.vdp.ipl();
        }
        self.cpu_mclk += elapsed + std::mem::take(&mut self.hw.stall);
        #[cfg(feature = "gpgx-parity")]
        if let Some((before, _)) = held
            && fetch
            && writes_sr(self.cpu.opcode())
            && before > (self.cpu.sr() >> 8) as u8 & 7
        {
            // Musashi checks the level from before the VDP write inside
            // an SR write it lets through: that interrupt is entered (its
            // acknowledge clears whichever one the VDP gives first) and
            // the delayed level preempts it at once.
            self.cpu.ipl = before;
            self.hw.irq_mclk =
                self.frame_line as i64 * LINE_MCLK as i64 + self.prev_start as i32 as i64;
            self.hw.line_cycle = self.cpu_mclk;
            let mut bus = MainBus {
                hw: &mut self.hw,
                z80_ctl: 0,
                z80: false,
            };
            let e = self.cpu.step(&mut bus) * 7;
            let e = e + std::mem::take(&mut self.hw.stall);
            self.cpu_mclk += e;
            self.prev_start = self.prev_start.wrapping_add(e);
        }
        if let Some((_, raised)) = held {
            let now = self.hw.vdp.ipl();
            self.hw.irq_stale = (now != raised).then_some((raised, now));
        }
        if self.cpu_mclk < target || !fetch {
            return false;
        }
        // GPGX lets one instruction through and then takes the interrupt
        // that a VDP write raises inside that write, even past `target`.
        if self.hw.irq_hold.is_some() {
            return true;
        }
        if held.is_some() || mid || writes_sr(self.cpu.opcode()) {
            let vdp = self.hw.vdp.ipl();
            let ipl = match self.hw.irq_stale {
                Some((level, at)) if at == vdp => level,
                _ => vdp,
            };
            return ipl > (self.cpu.sr() >> 8) as u8 & 7;
        }
        false
    }

    /// Runs the Z80 up to `target`, or, while the 68000 holds it (BUSREQ or
    /// RESET), moves its clock there. Inline: the test is all a held Z80
    /// costs, without the run's register saves.
    #[inline]
    fn run_z80(&mut self, target: u32) {
        // Only the 68000 moves BUSREQ and RESET (`z80_control`, which runs
        // the Z80 up to its write first).
        if self.hw.z80_running() {
            self.run_z80_to(target);
        } else {
            self.z80_mclk = self.z80_mclk.max(target);
        }
    }

    #[inline(never)]
    fn run_z80_to(&mut self, target: u32) {
        // The interrupt line holds for the whole call: `run_frame` moves it
        // between calls.
        if self.z80_mclk < target {
            self.z80.irq = self.hw.z80_irq;
        }
        // In a local, the clock stays in a register: nothing the loop calls
        // reads `z80_mclk`.
        let mut mclk = self.z80_mclk;
        let mut ticks = 0;
        while mclk < target {
            #[cfg(feature = "trace")]
            {
                let z = &self.z80;
                let at = self.frame_line * LINE_MCLK + mclk;
                crate::trace::z80(self.frames, z.pc, at, z.a, z.irq, z.iff1);
            }
            // A HALT, an interrupt being taken and code outside Z80 RAM
            // access at the instruction's start. The instruction after `EI`
            // runs before the interrupt is taken.
            let z = &self.z80;
            let instr = if z.halted | (z.irq & z.iff1) && !z.irq_held() {
                u16::MAX
            } else {
                z.pc
            };
            self.hw.z80_cycle = mclk;
            self.hw.z80_instr = instr;
            let c = self.z80.step_deferred(&mut ZBus(&mut self.hw));
            ticks += c;
            // Both events are rare: one test, and a store only when set.
            let events = self.hw.z80_events;
            if events == 0 {
                mclk += c * 15;
                continue;
            }
            // Keeps the test the loop's branch back.
            std::hint::cold_path();
            // A loop check compares cycle counts. Commit the pending
            // instruction times before crossing its boundary.
            self.z80.cycles += u64::from(ticks);
            ticks = 0;
            self.hw.z80_events = 0;
            if events & Z80_BUS_WAIT != 0 {
                mclk = self.hw.z80_resume(instr, c);
            } else {
                mclk += c * 15;
            }
            // A short jump back or a step spent halted may close a pass of
            // a wait loop. Trace builds log every instruction instead.
            if !cfg!(feature = "trace") && events & Z80_JUMPED_BACK != 0 {
                mclk += self.zloop.arrive(&mut self.z80, &mut self.hw, mclk, target);
            }
        }
        self.z80.cycles += u64::from(ticks);
        self.z80_mclk = mclk;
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
                    hw.reset_ym(hw.frame_mclk + t);
                }
                hw.z80_reset = false;
            }
        }
    }

    /// Run the sound chips to frame master clock `t` and mix every output
    /// sample both have passed.
    fn mix_audio(&mut self, t: u32) {
        if t >= self.hw.snd.ym_next {
            let count = 1 + (t - self.hw.snd.ym_next) / YM_DIV;
            self.hw.end_ym_samples(count);
        }
        self.hw.ym.flush();
        self.hw.psg_to(t);
        let rate = self.sample_rate() as u32;
        let taps = if self.hp.bypass {
            &treble::FLAT
        } else {
            &treble::MEGA_DRIVE
        };
        // The sums wrap, as a release build's do, so that levels from a
        // damaged save state cannot panic a debug build.
        let add = |(a, b): (i32, i32), (c, d): (i32, i32)| (a.wrapping_add(c), b.wrapping_add(d));
        let snd = &mut self.hw.snd;
        let ym_out = &mut self.hw.ym.out;
        let n = ym_out.len().min(snd.psg_out.len());
        let samples = ym_out.drain(..n).zip(snd.psg_out.drain(..n));
        for ((fl, fr), psg) in samples {
            // GPGX's levels, measured: 32 per YM2612 DAC step, 4,200 per PSG
            // channel at full volume (ROADMAP, 2026-12-04 audio entry).
            let fm = snd
                .fm_delay
                .push((fl.wrapping_mul(32), fr.wrapping_mul(32)));
            let (l, r) = add(fm, psg);
            let mix = self.treble.output(taps, l, r);
            // The Sega CD's PCM and CD-DA mix 1:1 with them as 16-bit samples
            // (GPGX `pcm_run`, `cdd_read_audio`, `blip_mix_samples`). GPGX
            // renders them without the band-limited kernel whose response the
            // filter reproduces, so they skip it but keep its delay.
            let cd = match self.hw.scd.as_mut() {
                Some(s) => {
                    let da = s.hw.cd.cdda_sample(rate);
                    self.cd_delay.push(add(s.hw.pcm.out, da))
                }
                None => (0, 0),
            };
            let (l, r) = add(mix, cd);
            let (l, r) = self.hp.output(l, r);
            self.audio.extend_from_slice(&[l, r]);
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
        if self.fresh
            && let Some(s) = &mut self.hw.scd
        {
            // The frontend has loaded any saved backup RAM by now.
            s.power_up_bram();
        }
        // Like GPGX, a frame runs from the VBlank line through the next active
        // display, so input polled here reaches the picture shown afterwards.
        let total = self.hw.vdp.total_lines();
        let mut line = self.hw.vdp.active_lines();
        self.hw.dma_end = 0;
        for k in 0..usize::from(total) {
            self.frame_line = k as u32;
            self.hw.frame_mclk = k as u32 * LINE_MCLK;
            let vint = self.hw.vdp.begin_line(line, k == 0) && !self.fresh;
            self.gun_line(line);
            self.hw.io.line();
            // Memory DMA resumes where fill/copy does and holds the 68000.
            if (self.hw.vdp.vblank_start() || !self.hw.vdp.vblank())
                && let Some(end) = self.hw.mem_dma(0)
            {
                self.cpu_mclk = end;
                if self.hw.z80_dma_wait {
                    self.z80_mclk = self.z80_mclk.max(end);
                    self.hw.z80_dma_wait = self.hw.vdp.mem_dma_active();
                }
            }
            if line == 0 && !self.hw.vdp.skip_render {
                let vdp = &mut self.hw.vdp;
                vdp.background.begin(&vdp.vram[..], 512);
            }
            // Like GPGX, the line is drawn after its DMA chunk.
            self.hw.vdp.draw_active_line();
            let before = self.hw.vdp.ipl();
            if self.hw.vdp.end_line(line) && self.hw.vdp.regs[0] & 0x10 != 0 {
                self.hw.irq_event(before, 4);
            }
            self.hw.z80_irq = false;
            if vint {
                // GPGX's VBlank-flag-to-VINT delay.
                self.run_until(if self.hw.vdp.h40() { 788 } else { 770 });
                self.hw.vdp.raise_vint();
                // GPGX `m68k_set_irq(6)`.
                if self.hw.vdp.regs[1] & 0x20 != 0 {
                    self.hw.irq_stale = None;
                }
                self.hw.z80_irq = true;
            }
            self.run_until(LINE_MCLK);
            // Like GPGX, the SVP runs after the CPUs finish each line.
            if let Some(s) = &mut self.hw.svp {
                s.run(&self.hw.cart.rom);
            }
            self.cpu_mclk -= LINE_MCLK;
            self.hw.refresh = self.hw.refresh.saturating_sub(LINE_MCLK);
            self.prev_start = self.prev_start.wrapping_sub(LINE_MCLK);
            self.z80_mclk -= LINE_MCLK;
            if let Some(s) = &mut self.hw.scd {
                s.end_line(LINE_MCLK);
            }
            // Sound reads, writes and resets always catch up to the bus
            // time. Only the CD PCM and CD-DA sources need the line's
            // current output before the next line runs.
            if self.hw.scd.is_some()
                || (k + 1).is_multiple_of(MIX_LINES)
                || k + 1 == usize::from(total)
            {
                self.mix_audio(self.hw.frame_mclk + LINE_MCLK);
            }
            line = if line + 1 == total { 0 } else { line + 1 };
        }
        self.hw.vdp.background.end();
        #[cfg(feature = "gpgx-parity")]
        self.hw.gpgx_slip(total as u32 * LINE_MCLK);
        self.hw.snd.rebase(total as u32 * LINE_MCLK);
        self.hw.io.end_frame(total as u32 * LINE_MCLK);
        self.fresh = false;
        self.frames += 1;
        self.hw.idle.new_frame();
        // One test a frame; the tables are cleared out of line.
        if self.frames.is_multiple_of(z80_idle::RECHECK) {
            self.zloop.recheck(&mut self.hw.zram.rejected);
        }
    }

    /// GPGX `lightgun_refresh`: on the aimed line, raise level 2 and latch the HV counter.
    fn gun_line(&mut self, line: u16) {
        let io = &self.hw.io;
        if io.gun == Gun::None {
            return;
        }
        let (x, y) = io.gun_xy[io.gun_index()];
        let vdp = &mut self.hw.vdp;
        let (dx, dy) = match io.gun_profile {
            Some((_, offset)) => offset,
            None if io.gun == Gun::Menacer => (64, 0),
            None => (0, 0),
        };
        if i32::from(y) + i32::from(dy) == i32::from(line) && line < vdp.frame_active() {
            if !io.gun_hl() {
                return;
            }
            let x = if io.gun == Gun::Menacer {
                i32::from(x) * if self.hw.scd.is_some() { 304 } else { 289 } / 320
            } else {
                i32::from(x)
            };
            let index = x / 2 + i32::from(dx);
            let ext = (vdp.regs[11] & 8 != 0).then(|| vdp.ipl());
            if ext.is_some() {
                vdp.ext_pending = true;
            }
            let base = if vdp.regs[0] & 2 != 0 {
                0x10000
            } else {
                0x20000
            };
            let h = if vdp.h40() {
                let i = index.rem_euclid(210) as u32;
                if i < 183 { i } else { 0xe5 + i - 183 }
            } else {
                let i = index.rem_euclid(171) as u32;
                if i < 148 { i } else { 0xe9 + i - 148 }
            };
            vdp.hv_latch = base | (line as u32) << 8 | h;
            if let Some(before) = ext {
                self.hw.irq_event(before, 2);
            }
        } else if vdp.hv_latch & 0x20000 != 0 {
            vdp.hv_latch = 0;
        }
    }

    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.save_state_into(&mut out);
        out
    }

    pub(crate) fn save_state_into(&self, out: &mut Vec<u8>) {
        let mut w = StateWriter {
            buf: std::mem::take(out),
        };
        w.buf.clear();
        w.buf.extend_from_slice(STATE_MAGIC);
        self.cpu.save(&mut w);
        self.z80.save(&mut w);
        w.bytes(&self.hw.ram);
        w.bytes(&self.hw.zram[..]);
        self.hw.cart.save(&mut w);
        self.hw.vdp.save(&mut w);
        self.hw.psg.save(&mut w);
        self.hw.ym.save(&mut w);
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
            self.hw.refresh,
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
        self.treble.save(&mut w);
        self.cd_delay.save(&mut w);
        self.hw.snd.save(&self.hw.ym.out, &mut w);
        if let Some(s) = &self.hw.svp {
            s.save(&mut w);
        }
        *out = w.buf;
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
            m if m == STATE_MAGIC => 20,
            m if m == STATE_MAGIC_13 => 19,
            m if m == STATE_MAGIC_12 => 18,
            m if m == STATE_MAGIC_11 => 17,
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
        // Copy into the frontend's RAM only once, after the entire state validates.
        let ram = r.bytes_exact(self.hw.ram.len());
        let zram = r.bytes_exact(self.hw.zram.len());
        let sram = r.bytes_exact(self.hw.cart.sram.len());
        let mut cart_banks = [0u8; 8];
        let cart_sram_enabled = r.bool();
        r.bytes_into(&mut cart_banks);
        let cart_sram_wp = if version >= 16 { r.bool() } else { false };
        let cart_extra = if version >= 17 {
            Some(self.hw.cart.load_extra(&mut r, version >= 18))
        } else {
            None
        };
        // The output buffer is independent of the saved VDP registers and VRAM.
        let frame = std::mem::take(&mut self.hw.vdp.frame);
        let mut vdp = self.hw.vdp.clone();
        self.hw.vdp.frame = frame;
        if version >= 16 {
            vdp.load(&mut r);
        } else {
            vdp.load_legacy(&mut r);
        }
        let mut psg = self.hw.psg.clone();
        psg.load(&mut r);
        let mut ym = self.hw.ym.clone();
        match version {
            20.. => ym.load(&mut r),
            16.. => ym.load_whole_samples(&mut r),
            _ => ym.load_legacy(&mut r),
        }
        let ym_busy = if version >= 20 { 0 } else { r.u32() };
        let frame_mclk = r.u32();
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
        let mut treble = Treble::new();
        let mut cd_delay = Delay::new();
        if version >= 19 {
            treble.load(&mut r);
            cd_delay.load(&mut r);
        }
        let mut snd = SoundClock::new();
        if version >= 16 {
            (snd.ym_next, snd.psg_next) = (clocks[2], clocks[3]);
            if !snd.load(&mut ym.out, &mut r) {
                return false;
            }
        } else if version >= 14 {
            (snd.ym_next, snd.psg_next) = (clocks[2], clocks[3]);
            if !snd.load_legacy(&mut ym.out, &mut r) {
                return false;
            }
        }
        if (14..20).contains(&version) {
            // Those versions had the start of the next sample.
            ym.set_busy(ym_busy.saturating_sub(snd.ym_next).div_ceil(YM_CLK));
            snd.ym_next = snd.ym_next.saturating_add(YM_DIV);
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
        self.hw.ram.copy_from_slice(ram);
        self.hw.zram.copy_from_slice(zram);
        self.hw.cart.restore_state(
            sram,
            cart_sram_enabled,
            cart_banks,
            cart_sram_wp,
            cart_extra,
        );
        vdp.frame = std::mem::take(&mut self.hw.vdp.frame);
        self.hw.vdp = vdp;
        self.hw.psg = psg;
        self.hw.ym = ym;
        self.hp = hp;
        self.treble = treble;
        self.cd_delay = cd_delay;
        self.hw.snd = snd;
        self.hw.frame_mclk = frame_mclk;
        let (buttons, jcart_pads) = (self.hw.io.buttons, self.hw.io.jcart_pads);
        self.hw.io = io;
        self.hw.io.buttons = buttons;
        self.hw.io.jcart_pads = jcart_pads;
        [self.hw.z80_busreq, self.hw.z80_reset, self.hw.z80_irq] = flags;
        self.hw.z80_bank = bank;
        [self.cpu_mclk, self.z80_mclk, _, _, self.hw.refresh] = clocks;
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
        self.hw.sync_fast();
        true
    }
}

#[cfg(test)]
mod tests;

const REFRESH_MCLK: u32 = 128 * 7;

/// MOVE to SR, ANDI, ORI and EORI to SR, RTE and STOP: the instructions
/// after which Musashi checks for an interrupt at once (`m68ki_set_sr`).
fn writes_sr(op: u16) -> bool {
    op & 0xffc0 == 0x46c0 || matches!(op, 0x007c | 0x027c | 0x0a7c | 0x4e72 | 0x4e73)
}

/// Time of a word operand's effective address, the only part of MULU, MULS,
/// DIVU and DIVS in Musashi's per-opcode table.
fn ea_word(op: u16) -> u32 {
    match ((op >> 3) & 7, op & 7) {
        (0 | 1, _) => 0,
        (2 | 3, _) => 4,
        (4, _) => 6,
        (5, _) | (7, 0 | 2) => 8,
        (6, _) | (7, 3) => 10,
        (7, 1) => 12,
        _ => 4,
    }
}

/// MOVEM's time before its registers are transferred.
fn movem_base(op: u16) -> u32 {
    let extra = match ((op >> 3) & 7, op & 7) {
        (5, _) | (7, 0 | 2) => 4,
        (6, _) | (7, 3) => 6,
        (7, 1) => 8,
        _ => 0,
    };
    (if op & 0x400 != 0 { 12 } else { 8 }) + extra
}

/// For instructions whose variable-length part can cover a refresh slot, the
/// CPU cycles that part ends at; a refresh due by then is skipped (GPGX).
fn refresh_skip(op: u16, cycles: u32) -> Option<u32> {
    let var = |base: u32| cycles.checked_sub(base);
    match op {
        // ASd/LSd/ROXd/ROd with a register count.
        _ if op & 0xf020 == 0xe020 && (op >> 6) & 3 != 3 => {
            var(if (op >> 6) & 3 == 2 { 8 } else { 6 })
        }
        // DIVU: skipped unless the quotient overflows or the divisor is zero.
        _ if op & 0xf1c0 == 0x80c0 => var(ea_word(op)).filter(|&v| v >= 76),
        // DIVS: skipped unless the divisor is zero (a 38-cycle trap).
        _ if op & 0xf1c0 == 0x81c0 => var(ea_word(op)).filter(|&v| v != 38),
        // MOVEM.L
        _ if op & 0xfbc0 == 0x48c0 => var(movem_base(op)),
        0x4e70 if cycles >= 132 => Some(132),
        _ => None,
    }
}

/// The CPU cycles Musashi (GPGX) charges inside an opcode's handler, before
/// the opcode's fixed table time: the part of `cycles` that depends on the
/// operands or the condition. A delayed interrupt (`m68k_set_irq_delay`)
/// works out its E-clock phase at that point of the instruction it lets
/// through. Negative for a looping DBcc and a Bcc.B not taken, which are two
/// cycles shorter than their table time.
fn handler_cycles(op: u16, cycles: u32) -> i32 {
    let c = cycles as i32;
    match op {
        // DBcc and Scc Dn.
        _ if op & 0xf0f8 == 0x50c8 => c - 12,
        _ if op & 0xf0f8 == 0x50c0 => c - 4,
        // Bcc other than BRA and BSR.
        _ if op & 0xf000 == 0x6000 && op & 0x0e00 != 0 => c - 10,
        // Shifts with a register count.
        _ if op & 0xf020 == 0xe020 && (op >> 6) & 3 != 3 => {
            c - if (op >> 6) & 3 == 2 { 8 } else { 6 }
        }
        // MULU, MULS, DIVU and DIVS (with the zero-divide trap).
        _ if matches!(op & 0xf1c0, 0x80c0 | 0x81c0 | 0xc0c0 | 0xc1c0) => c - ea_word(op) as i32,
        _ if op & 0xfb80 == 0x4880 && (op >> 3) & 7 >= 2 => c - movem_base(op) as i32,
        // BCHG, BCLR and BSET on a data register take 2 more cycles for bits
        // 16-31: with zeroed registers `base_cycles` runs bit 0.
        _ if (op & 0xf138 == 0x0100 || op & 0xff38 == 0x0800) && op & 0xc0 != 0 => {
            c - crate::cpu::m68000::base_cycles(op) as i32
        }
        0x4e70 => c - 4,
        _ => 0,
    }
}
