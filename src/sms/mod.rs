//! SG-1000, Master System and Game Gear: Z80, TMS9918/Mode 4 VDP, SN76489 PSG,
//! Sega and Codemasters mappers, 32 KiB cartridge RAM, pads and Pause NMI.

mod carts;
mod eeprom;
mod idle;
#[cfg(test)]
mod tests;
pub mod vdp;

use crate::chips::{
    blip::{self, Blip, Delay},
    dc_block::DcBlock,
    psg,
    psg::Psg,
    treble::{self, Treble},
    ym2413::Ym2413,
};
use crate::cpu::z80::{Z80, Z80Bus};
use crate::genesis::{NTSC_MCLK, PAL_MCLK, io::button};
use crate::state::{StateReader, StateWriter};
pub use carts::Console;
use carts::{Board, Mapper, Region};
use eeprom::Eeprom;
use vdp::{Kind, Vdp};

const LINE_CYCLES: u32 = 228;
/// One output sample every 5 PSG ticks (Z80 clock / 80, about 44.7 kHz).
const SAMPLE_CYCLES: u32 = 80;

/// Master clocks from the start of the emulated frame (the VBlank line) until
/// the CPUs leave reset at power-on. GPGX measured the first HV counter read
/// on hardware: the CPU starts on line 159 of the next frame, plus 1004 clocks.
pub(crate) fn power_on_mclk(total_lines: u16, pal: bool) -> u32 {
    let lines = total_lines as u32 - 192 + 159 - if pal { 27 } else { 0 };
    (lines * 3420 + 1004) / 7 * 7
}
/// Version 6 had no FM, version 7 no output filter, version 8 no EEPROM or
/// Z80 MEMPTR, version 9 no band-limited PSG, version 10 single-slot VDP
/// sprites and no Game Gear I/O registers, version 11 no boot-ROM flag,
/// version 12 no treble filter, version 13 a less exact YM2413.
const STATE_MAGIC: &[u8; 8] = b"SMSMS\x00\x00\x0e";

const GG_IO_RESET: [u8; 6] = [0x00, 0x7f, 0xff, 0x00, 0xff, 0x00];

/// A `read_map` entry reading system RAM; without it, the cartridge ROM.
const RAM_PAGE: u32 = 1 << 31;
/// A `read_map` entry whose reads `Hw::peek_slow` decodes.
const SLOW_PAGE: u32 = u32::MAX;
/// A `rom_map` entry for a page no ROM answers: it reads $FF.
const NO_ROM: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Sg1000,
    MasterSystem,
    GameGear,
}

/// A write to the sound chips, held until the audio has run to its time.
#[derive(Clone, Copy, Debug)]
enum AudioWrite {
    Psg(u8),
    Stereo(u8),
    FmAddress(u8),
    Fm(u8),
    Control(u8),
}

#[derive(Clone)]
pub struct Hw {
    pub model: Model,
    /// `gpgx-parity`: GPGX's Z80 IRQ line held high after the instruction
    /// that follows a line interrupt raised on the line boundary
    /// (`system_frame_sms`), until a status read or an interrupt-enable
    /// change recomputes it.
    #[cfg(feature = "gpgx-parity")]
    sticky: bool,
    /// The pads of the frame before, which GPGX still reads in an instruction
    /// it runs ahead of the frame's input.
    #[cfg(feature = "gpgx-parity")]
    last_pads: [u16; 2],
    /// Sega Mark III (Japanese 315-5124 console with FM-70 port decoding).
    pub mark3: bool,
    /// Game Gear running a cartridge in Master System mode.
    pub gg_sms: bool,
    /// 3-D glasses game: like GPGX, frames for the left lens are not drawn,
    /// so the picture shows one eye without flicker.
    pub glasses: bool,
    /// Original Master System (SMS1): unused ports read the open bus.
    open_bus: bool,
    /// The line whose start events a status read at the end of the
    /// previous line already ran (GPGX `vdp_z80_ctrl_r`).
    early: Option<u16>,
    /// The last byte the Z80 read from memory: an instruction's own last
    /// byte when it reads a port, which GPGX returns as the open bus.
    bus: u8,
    /// Work RAM in GPGX's layout: the console's RAM (1 KiB on the SG-1000,
    /// 2 KiB on the SG-1000 II, 8 KiB otherwise) and any SG-1000 cartridge
    /// RAM from $2000.
    pub ram: Vec<u8>,
    /// Console RAM mirror mask at $C000-$FFFF.
    pub(crate) ram_mask: usize,
    pub sram: Vec<u8>,
    rom: Vec<u8>,
    /// ROM size in 1 KiB pages, for the mirrors of boards without a mapper.
    rom_kb: usize,
    mapper: Mapper,
    board: Board,
    /// 93C46 EEPROM board; its words are the first 128 bytes of `sram`.
    eeprom: Option<Eeprom>,
    /// The mapper's registers (GPGX `fcr[1..4]`): for the Sega mapper
    /// $FFFD-$FFFF, for Codemasters $0000, $4000 and $8000.
    banks: [u8; 3],
    /// Where each 1 KiB page of the address space reads from (`page_source`),
    /// rebuilt by `remap` whenever what a read sees can change.
    read_map: [u32; 64],
    /// ROM offset of each 1 KiB page at $0000-$BFFF, or `NO_ROM` (derived
    /// from the mapper registers; recomputed by `rebank`).
    rom_map: [u32; 48],
    /// The mapper's first register (GPGX `fcr[0]`): the Sega mapper's
    /// $FFFC RAM control, or another mapper's mode.
    ram_ctrl: u8,
    io_ctrl: u8,
    /// Master System memory control (port $3E): bit 6 disables the
    /// cartridge slot, bit 3 the BIOS, bit 2 the I/O chip. $A8 is the value
    /// the BIOS leaves.
    mem_ctrl: u8,
    /// The cartridge has disabled its own slot, so it is a boot ROM run as
    /// content: like GPGX (`sms_cart_switch`), it answers as the BIOS from
    /// then on, and the cartridge slot is empty.
    bios: bool,
    /// The last opcode byte the Z80 fetched, which a data read of an empty
    /// slot returns (GPGX `z80_last_fetch`).
    last_fetch: u8,
    /// Game Gear I/O ports $00-$05 (`io_reg[0..6]`).
    gg_io: [u8; 6],
    japan: bool,
    pub vdp: Vdp,
    pub psg: Psg,
    fm: Ym2413,
    fm_auto: bool,
    fm_enabled: bool,
    audio_control: u8,
    fm_cycles: u8,
    fm_sample: i32,
    /// Pad state using the `genesis::io::button` bits (B = button 1, C = button 2).
    pub buttons: [u16; 2],
    pub devices: [Device; 2],
    /// Port 1 peripheral auto-selected from the cartridge database, if any.
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) title_device: Option<Device>,
    /// Paddle / Sports Pad position (0-255) and Light Phaser aim in screen pixels.
    pub analog: [(u8, u8); 2],
    pub gun_xy: [(i16, i16); 2],
    pub tap_pads: [u16; 8],
    /// Peripheral TH/TR state and read counter; Phaser latch toggle; latched H counter.
    dev: [(u8, u8); 2],
    phaser: u8,
    /// Added to half the Phaser's X when its hit latches the H counter.
    gun_offset: u8,
    h_latch: Option<u8>,
    /// Terebi Oekaki tablet (axis select, busy); pen X/Y in `analog[0]`, pen up = B released.
    pub tablet: Option<(u8, bool)>,
    line: u16,
    line_cycle: u32,
    /// PC of the current instruction and whether its I/O sees the start
    /// cycle (an asserted, enabled IRQ, including the delay after EI).
    instr: (u16, bool),
    /// IRQ level for the current scanline. Only a status read or a control
    /// register write can change it before the next line. Not serialized.
    vdp_irq: bool,
    /// The current instruction's write to the PSG, the Game Gear stereo
    /// register or the YM2413 (an instruction makes at most one).
    audio_write: Option<AudioWrite>,
    /// Frontend cheats on cartridge ROM reads: Z80 address, replacement and
    /// the byte the ROM must hold for the patch to apply. Not saved in states.
    pub(crate) rom_patches: Vec<(u16, u8, Option<u8>)>,
}

/// Master System port peripherals (GPGX `paddle.c`, `sportspad.c`, `lightgun.c`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Pad,
    Paddle,
    SportsPad,
    Phaser,
    /// Graphic Board: `buttons` bits 0-2 = Menu, Do, Pen; pen X/Y in `analog`.
    GraphicBoard,
    /// Master Tap: four pads from `tap_pads[port * 4..]`, TH falling selects the next.
    MasterTap,
}

impl Device {
    fn reset_state(self) -> (u8, u8) {
        (
            if self == Self::GraphicBoard {
                0x7f
            } else {
                0x40
            },
            0,
        )
    }
}

impl Hw {
    /// Recompute `rom_map` after a change to the mapper registers.
    fn rebank(&mut self) {
        self.rom_map = self.rom_pages();
        self.remap();
    }

    /// $FFFC bits 0-1 shift the Sega mapper's 16 KiB page numbers.
    fn bank16(&self, value: u8) -> usize {
        let pages = self.rom_kb.div_ceil(16);
        let shift = match self.mapper {
            Mapper::Sega if self.ram_ctrl & 3 != 0 => (4 - (self.ram_ctrl as usize & 3)) << 3,
            _ => 0,
        };
        ((value as usize + shift) % pages) << 14
    }

    /// A Sega bank select changes at most one window. Control writes,
    /// including EEPROM enable, still rebuild both maps in full.
    fn select_bank(&mut self, bank: usize) {
        let start = bank * 16;
        let offset = self.bank16(self.banks[bank]);
        // Page 0 stays fixed, so use the second page to detect aliases.
        if self.rom_map[start + 1] == (offset + 1024) as u32 {
            return;
        }
        let window = &mut self.rom_map[start..start + 16];
        for (i, page) in window.iter_mut().enumerate() {
            *page = (offset + (i << 10)) as u32;
        }
        if bank == 0 {
            window[0] = 0;
        }
        // In an ordinary ROM window every byte is mapped. Keep the
        // full per-page decode for patches, RAM overlays and short banks.
        if self.board == Board::Sega
            && self.rom_patches.is_empty()
            && offset + 0x4000 <= self.rom.len()
            && (bank != 2 || self.ram_ctrl & 8 == 0)
        {
            self.read_map[start..start + 16].copy_from_slice(window);
        } else {
            for page in start..start + 16 {
                self.read_map[page] = self.page_source(page);
            }
        }
    }

    /// The ROM offset of each 1 KiB page at $0000-$BFFF for the mapper and
    /// its registers, as GPGX's `mapper_reset` maps them.
    fn rom_pages(&self) -> [u32; 48] {
        /// `count` KiB of ROM from offset `base` at page `first`.
        fn put(m: &mut [u32; 48], first: usize, count: usize, base: usize) {
            for (i, e) in m[first..first + count].iter_mut().enumerate() {
                *e = (base + (i << 10)) as u32;
            }
        }
        let kb = self.rom_kb;
        let [f0, f1, f2, f3] = [self.ram_ctrl, self.banks[0], self.banks[1], self.banks[2]];
        // The offset of page `n` of `size` KiB: GPGX counts the ROM's pages
        // rounded up and wraps the number at that count.
        let page = |n: u8, size: usize| ((n as usize % kb.div_ceil(size)) * size) << 10;
        let mut m = [NO_ROM; 48];
        match self.mapper {
            // $0000-$7FFF repeats the ROM, $8000-$BFFF its part past 32 KiB.
            Mapper::None => {
                for (p, e) in m.iter_mut().enumerate() {
                    let src = match p {
                        ..0x20 => p % kb,
                        _ if kb <= 0x20 => continue,
                        _ => 0x20 + (p - 0x20) % (kb - 0x20),
                    };
                    *e = (src << 10) as u32;
                }
            }
            Mapper::Korea8k
            | Mapper::Msx8k
            | Mapper::Nemesis
            | Mapper::Multi8k
            | Mapper::Multi4x8k
            | Mapper::Zemina4x8k => {
                let bank = |r: u8| page(r, 8);
                put(&mut m, 0, 16, 0);
                put(&mut m, 32, 8, bank(f0));
                put(&mut m, 40, 8, bank(f1));
                put(&mut m, 16, 8, bank(f2));
                put(&mut m, 24, 8, bank(f3));
                match self.mapper {
                    Mapper::Nemesis => put(&mut m, 0, 8, bank(15)),
                    Mapper::Multi8k => put(&mut m, 8, 8, bank(f1)),
                    // Bit 7 clear maps page 60 at $0000-$3FFF.
                    Mapper::Zemina4x8k => {
                        put(&mut m, 0, 8, bank(if f0 & 0x80 != 0 { f0 } else { 0x3c }));
                        put(&mut m, 8, 8, bank(if f1 & 0x80 != 0 { f1 } else { 0x3c }));
                    }
                    _ => {}
                }
            }
            Mapper::Multi32k | Mapper::Hicom => {
                let base = page(f0, 32);
                put(&mut m, 0, 32, base);
                put(&mut m, 32, 16, base);
            }
            // A 2 MiB board whose mode (`f1`) also maps its fixed pages: the
            // MSX BIOS at 1 MiB and the last 16 or 8 KiB.
            Mapper::Multi32k16k => {
                // The two 16 KiB halves of the selected 32 KiB page; odd
                // modes take the upper one.
                let (lo, hi) = (page(f0, 32), page(f0, 32) + 0x4000);
                let half = if f1 & 1 != 0 { hi } else { lo };
                let (msx, last16, last8) = (0x10_0000, 0x1f_c000, 0x1f_e000);
                // The source of each 8 KiB area of $0000-$BFFF.
                let areas = match f1 & 0xf {
                    0 | 1 => [half, half + 0x2000, half, half + 0x2000, last8, last8],
                    2 | 3 => [lo, lo + 0x2000, hi, hi + 0x2000, last8, last8],
                    4 | 5 => [msx, msx + 0x2000, half, half + 0x2000, last8, last8],
                    6 | 7 => [
                        msx,
                        msx + 0x2000,
                        last16,
                        last16 + 0x2000,
                        half,
                        half + 0x2000,
                    ],
                    8 | 9 => [msx, msx + 0x2000, half, half + 0x2000, half + 0x2000, half],
                    0xa => [msx, msx + 0x2000, lo, lo + 0x2000, hi, hi + 0x2000],
                    0xb => [msx, msx + 0x2000, hi, hi + 0x2000, lo, lo + 0x2000],
                    _ => [last8; 6],
                };
                for (k, base) in areas.into_iter().enumerate() {
                    put(&mut m, k * 8, 8, base);
                }
            }
            // 16 KiB pages at $0000, $4000 and $8000 from `f1`-`f3`.
            _ => {
                let bank = |r| self.bank16(r);
                put(&mut m, 0, 16, bank(f1));
                put(&mut m, 16, 16, bank(f2));
                put(&mut m, 32, 16, bank(f3));
                match self.mapper {
                    // The first 1 KiB stays.
                    Mapper::Sega | Mapper::SegaX => m[0] = 0,
                    // $8000-$BFFF repeats $4000-$7FFF with its halves
                    // swapped, in one mode; in the others nothing is there.
                    Mapper::Multi2x16kV1 | Mapper::Multi2x16kV2 => {
                        let on = if self.mapper == Mapper::Multi2x16kV1 {
                            1
                        } else {
                            3
                        };
                        if f0 == on {
                            put(&mut m, 32, 8, bank(f2) + 0x2000);
                            put(&mut m, 40, 8, bank(f2));
                        } else {
                            m[32..].fill(NO_ROM);
                        }
                    }
                    _ => {}
                }
            }
        }
        m
    }

    /// Whether $FFFC maps cartridge RAM: the Sega mapper and the boards that
    /// copy it, but not an EEPROM board, whose $FFFC drives the EEPROM.
    fn ram_regs(&self) -> bool {
        matches!(
            self.mapper,
            Mapper::Sega | Mapper::SegaX | Mapper::Korea16kV2
        ) && self.eeprom.is_none()
            && !self.sram.is_empty()
    }

    /// Janggun-ui Adeul's protected pages, where data reads (not opcode or
    /// operand fetches) return the ROM's bits reversed (GPGX
    /// `read_mapper_korea_8k`): $4000-$7FFF with bit 7 of the $4000 page,
    /// $8000-$BFFF with bit 7 of the $8000 page.
    fn reversed(&self, addr: u16) -> bool {
        self.mapper == Mapper::Korea8k
            && match addr >> 14 {
                1 => self.banks[1] & 0x80 != 0,
                2 => self.ram_ctrl & 0x80 != 0,
                _ => false,
            }
    }

    /// The registers a mapper starts with (GPGX `sms_cart_reset`), as
    /// `[ram_ctrl, banks..]`.
    fn reset_regs(&self) -> [u8; 4] {
        match self.mapper {
            Mapper::Sega | Mapper::SegaX if self.eeprom.is_none() => [0, 0, 1, 2],
            Mapper::None => [0, 0, 1, 2],
            Mapper::Zemina16k32k => [0, 0, 1, 1],
            Mapper::Zemina4x8k => [3, 2, 1, 0],
            Mapper::Korea8k
            | Mapper::Msx8k
            | Mapper::Nemesis
            | Mapper::Msx16k
            | Mapper::Multi4x8k
            | Mapper::Multi8k => [0; 4],
            _ => [0, 0, 1, 0],
        }
    }

    /// Rebuild `read_map`: after a mapper or memory-control write, a reset,
    /// a state load or a change to the ROM patches.
    fn remap(&mut self) {
        for p in 0..64 {
            self.read_map[p] = self.page_source(p);
        }
    }

    /// Where every read in the 1 KiB page `p` comes from: an offset into
    /// `rom`, or with `RAM_PAGE` into `ram`, the same for all 1,024
    /// addresses; or `SLOW_PAGE` where `peek_slow` must decode each read.
    fn page_source(&self, p: usize) -> u32 {
        let addr = (p << 10) as u16;
        let decoded = self.board_ram(addr).is_some()
            || (p == 0x20 && self.eeprom.is_some_and(|e| e.enabled))
            || (matches!(p, 0x20 | 0x28) && self.tablet.is_some())
            || self.reversed(addr);
        if decoded {
            return SLOW_PAGE;
        }
        if addr >= 0xc000 {
            if self.ram_regs() && self.ram_ctrl & 0x10 != 0 {
                return SLOW_PAGE;
            }
            return RAM_PAGE | ((p << 10) & self.ram_mask) as u32;
        }
        let cart_ram = (addr >= 0x8000 && self.ram_regs() && self.ram_ctrl & 8 != 0)
            || (addr >= 0xa000 && self.mapper == Mapper::Codemasters && self.banks[1] & 0x80 != 0);
        if self.slot_empty() || !self.rom_patches.is_empty() || cart_ram {
            return SLOW_PAGE;
        }
        // Pages past the ROM's end (and `NO_ROM`) read $FF there.
        match self.rom_map[p] {
            o if (o as usize).saturating_add(0x400) <= self.rom.len() => o,
            _ => SLOW_PAGE,
        }
    }

    /// The ROM byte `rom_map` puts at `addr` (below $C000), or $FF.
    fn rom_at(&self, addr: u16) -> u8 {
        match self.rom_map[addr as usize >> 10] {
            NO_ROM => 0xff,
            o => self
                .rom
                .get(o as usize | (addr as usize & 0x3ff))
                .copied()
                .unwrap_or(0xff),
        }
    }

    /// Replace the ROM patches (cheats), which reads must then decode.
    #[cfg_attr(not(feature = "libretro"), allow(dead_code))]
    pub(crate) fn set_rom_patches(&mut self, patches: Vec<(u16, u8, Option<u8>)>) {
        self.rom_patches = patches;
        self.remap();
    }

    /// Index in `ram` of an SG-1000 cartridge RAM address (GPGX `sms_cart.c`).
    fn board_ram(&self, addr: u16) -> Option<usize> {
        let a = addr as usize;
        match (self.board, a) {
            (Board::Ram8K, 0x8000..0xc000) | (Board::Ram8KLow, 0x2000..0x4000) => {
                Some(0x2000 + (a & 0x1fff))
            }
            (Board::Ram2K, 0x8000..0xc000) => Some(0x2000 + (a & 0x7ff)),
            _ => None,
        }
    }

    pub fn set_device(&mut self, p: usize, d: Device) {
        self.devices[p] = d;
        self.dev[p] = d.reset_state();
    }

    /// H counter at cycle `cyc` from line start, as the TH latch, SCOL and the
    /// Light Phaser sample it: GPGX's `cycle2hc32` table, one step per 20 master
    /// clocks counting $85-$93, $E9-$FF, $00-$84 from the line start, read
    /// 530 clocks after the Z80's count (`SMS_CYCLE_OFFSET`).
    fn h_counter_at(&self, cyc: u32) -> u8 {
        let k = ((cyc * 15 + 530) % (LINE_CYCLES * 15) / 20) as u8;
        match k {
            0..=14 => 0x85 + k,
            15..=37 => 0xe9 + (k - 15),
            _ => k - 38,
        }
    }

    fn h_counter(&self) -> u8 {
        self.h_counter_at(self.access())
    }

    /// Line cycle at which the running instruction's port accesses happen.
    /// GPGX counts an instruction's cycles before running it, so they see
    /// the time at its end (its untaken path). Worked out only when a port
    /// is accessed, from the instruction's bytes, which no instruction
    /// changes before its port access, and only those its timing depends
    /// on: for `OUT (n),A`, the opcode.
    fn access(&self) -> u32 {
        self.access_from(self.line_cycle)
    }

    fn access_from(&self, start: u32) -> u32 {
        let (pc, at_start) = self.instr;
        if at_start {
            return start;
        }
        let byte = |i: usize| self.peek_mem(pc.wrapping_add(i as u16), false).0;
        start + crate::cpu::z80::base_cycles_of(byte)
    }

    fn effective_line(&self) -> u16 {
        self.early.unwrap_or(self.line)
    }

    /// Port pins, active low: UP, DOWN, LEFT, RIGHT, TL, TR, TH.
    fn lines(&mut self, p: usize) -> u8 {
        let b = self.buttons[p];
        let (x, y) = self.analog[p];
        match self.devices[p] {
            Device::Pad => (!b as u8 & 0x3f) | 0x40,
            Device::MasterTap => {
                let (s, n) = self.dev[p];
                (!self.tap_pads[p * 4 + (n & 3) as usize] as u8 & 0x3f) | (s & 0x40)
            }
            Device::Paddle => {
                let t = !(b as u8 & 0x10) & 0x70;
                let d = &mut self.dev[p];
                // Japanese paddles free-run their nibble select.
                if self.japan {
                    d.1 += 1;
                    if d.1 > 2 {
                        d.1 = 0;
                        d.0 ^= 0x40;
                    }
                }
                if d.0 & 0x40 != 0 {
                    t | x >> 4
                } else {
                    (t | (x & 15)) & !0x20
                }
            }
            Device::SportsPad => {
                let t = !(b as u8 & 0x30) & 0x70;
                t | match self.dev[p].1 & 3 {
                    1 => x >> 4,
                    2 => x & 15,
                    3 => y >> 4,
                    _ => y & 15,
                }
            }
            Device::GraphicBoard => {
                // GPGX `graphic_board.c`: TR high = busy; TH edges step the nibble sequence.
                let (s, n) = self.dev[p];
                if s & 0x20 != 0 {
                    return 0x60;
                }
                let d = match n & 7 {
                    0 => !b as u8,
                    3 => x >> 4,
                    4 => x,
                    5 => y >> 4,
                    6 => y,
                    _ => 0x0f,
                };
                (s & 0x60) | (d & 0x0f)
            }
            Device::Phaser => {
                let mut t = !((b >> 2) as u8 & 0x10) & 0x7f;
                if self.io_ctrl & (2 << (p * 2)) != 0 {
                    let (gx, gy) = self.gun_xy[p];
                    let dx = gx as i32 - self.h_counter() as i32 * 2;
                    let dy = gy as i32 - self.line as i32;
                    if dy.abs() <= 5 && dx.abs() <= 60 {
                        t &= !0x40;
                        if self.phaser != 0 {
                            self.h_latch = Some(((gx >> 1) as u8).wrapping_add(self.gun_offset));
                            self.phaser = 0;
                        } else {
                            self.phaser = 1;
                        }
                    }
                }
                t
            }
        }
    }

    fn pad_dc(&mut self) -> u8 {
        let (a, b) = (self.lines(0), self.lines(1));
        let v = (a & 0x3f) | (b & 3) << 6;
        if self.io_ctrl & 1 == 0 {
            (v & !0x20) | (self.io_ctrl & 0x10) << 1
        } else {
            v
        }
    }

    fn pad_dd(&mut self) -> u8 {
        let (a, b) = (self.lines(0), self.lines(1));
        let mut v = ((b >> 2) & 0x0f) | 0x30;
        // Pins set as outputs read back their level (always 0 on Japanese
        // consoles, which clear the stored levels as GPGX does).
        let c = self.io_ctrl;
        let tha = if c & 2 == 0 {
            c & 0x20 != 0
        } else {
            a & 0x40 != 0
        };
        let thb = if c & 8 == 0 {
            c & 0x80 != 0
        } else {
            b & 0x40 != 0
        };
        if c & 4 == 0 {
            v = (v & !0x08) | (c & 0x40) >> 3;
        }
        if tha {
            v |= 0x40;
        }
        if thb {
            v |= 0x80;
        }
        v
    }
}

const TABLET_RESET: (u8, bool) = (1, true);

/// CRC-32 (IEEE), used to recognise cartridges with special hardware.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| {
        (0..8).fold(c ^ b as u32, |c, _| {
            (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
        })
    })
}

impl Hw {
    /// GPGX `terebi_oekaki.c`: $8000 = busy/pen-up/0, $A000 = selected axis.
    fn tablet_data(&self, addr: u16) -> u8 {
        let Some((axis, busy)) = self.tablet else {
            return 0xff;
        };
        let (x, y) = self.analog[0];
        let mut data = (busy as u16) << 15 | if axis == 0 { x } else { y } as u16;
        if self.buttons[0] & button::B == 0 {
            data |= 0x100;
        }
        if addr == 0x8000 {
            (data >> 8) as u8
        } else {
            data as u8
        }
    }

    /// Apply a held sound write.
    fn write_sound(&mut self, w: AudioWrite) {
        // The FM chip runs one of its 18 operators every four clocks. The
        // write comes a clock after the audio has run to.
        let turn = self.fm_cycles / 4 + 1;
        match w {
            AudioWrite::Psg(v) => self.psg.write(v),
            AudioWrite::Stereo(v) => self.psg.stereo = v,
            AudioWrite::FmAddress(v) => self.fm.select(v, turn),
            AudioWrite::Fm(v) => self.fm.write(v, turn),
            AudioWrite::Control(v) => self.audio_control = v,
        }
    }

    #[cfg(test)]
    pub(crate) fn apply_audio_write(&mut self) {
        if let Some(w) = self.audio_write.take() {
            self.write_sound(w);
        }
    }
}

impl Z80Bus for Hw {
    #[inline(always)]
    fn read(&mut self, addr: u16) -> u8 {
        self.bus = self.read_mem(addr);
        self.bus
    }

    fn read_op(&mut self, addr: u16) -> u8 {
        self.last_fetch = self.read_arg(addr);
        self.last_fetch
    }

    fn read_arg(&mut self, addr: u16) -> u8 {
        // A fetch never acknowledges a tablet read. Pass the type of
        // access to the slow decoder without toggling a flag on every M1.
        self.bus = self.peek_mem(addr, true).0;
        self.bus
    }

    fn read_arg16(&mut self, addr: u16) -> u16 {
        self.mapped_word::<true>(addr)
    }

    fn read_data16(&mut self, addr: u16) -> u16 {
        self.mapped_word::<false>(addr)
    }

    fn push_word(&mut self, addr: u16, value: u16) {
        // Both bytes must hit the same directly mapped work RAM page.
        if (0xc000..0xffdf).contains(&addr)
            && addr & 0x3ff != 0x3ff
            && self.read_map[addr as usize >> 10] != SLOW_PAGE
        {
            let i = addr as usize & self.ram_mask;
            self.ram[i..i + 2].copy_from_slice(&value.to_le_bytes());
        } else {
            let [lo, hi] = value.to_le_bytes();
            self.write(addr.wrapping_add(1), hi);
            self.write(addr, lo);
        }
    }

    fn port_instruction(&mut self, pc: u16, irq_pending: bool) {
        self.instr = (pc, irq_pending);
    }

    fn input(&mut self, port: u16) -> u8 {
        self.read_port(port as u8)
    }

    #[inline]
    fn write(&mut self, addr: u16, v: u8) {
        // No board has mapper registers inside this part of work RAM.
        // A slow page can still redirect the write to cartridge SRAM.
        if (0xc000..0xffe0).contains(&addr) && self.read_map[addr as usize >> 10] != SLOW_PAGE {
            self.ram[addr as usize & self.ram_mask] = v;
        } else {
            self.write_mem(addr, v);
        }
    }

    fn output(&mut self, port: u16, v: u8) {
        self.write_port(port as u8, v);
    }
}

impl Hw {
    /// Whether no ROM answers below $C000: the cartridge slot is disabled,
    /// or, once the cartridge has become the BIOS, the BIOS is disabled or
    /// the (now empty) cartridge slot is enabled.
    fn slot_empty(&self) -> bool {
        if self.bios {
            self.mem_ctrl & 0x48 != 0x40
        } else {
            self.mem_ctrl & 0x40 != 0
        }
    }

    #[inline(always)]
    fn read_mem(&mut self, addr: u16) -> u8 {
        let (v, tablet) = self.peek_mem(addr, false);
        if tablet {
            // Reading the tablet's data clears its busy flag.
            self.tablet = self.tablet.map(|(axis, _)| (axis, false));
        }
        v
    }

    /// A direct page has no device handlers. The last byte read stays
    /// on the bus. A page crossing can change banks or wrap the address.
    #[inline(always)]
    fn mapped_word<const FETCH: bool>(&mut self, addr: u16) -> u16 {
        let page = self.read_map[usize::from(addr) >> 10];
        let offset = usize::from(addr & 0x3ff);
        if offset == 0x3ff || page == SLOW_PAGE {
            return if FETCH {
                u16::from_le_bytes([self.read_arg(addr), self.read_arg(addr.wrapping_add(1))])
            } else {
                u16::from_le_bytes([self.read(addr), self.read(addr.wrapping_add(1))])
            };
        }
        let bytes = if page < RAM_PAGE {
            let i = page as usize | offset;
            &self.rom[i..i + 2]
        } else {
            let i = (page & !RAM_PAGE) as usize | offset;
            &self.ram[i..i + 2]
        };
        let word = u16::from_le_bytes(bytes.try_into().unwrap());
        self.bus = (word >> 8) as u8;
        word
    }

    /// What a read of `addr` returns, without the read's side effects, and
    /// whether it reads the Terebi Oekaki tablet.
    #[inline(always)]
    fn peek_mem(&self, addr: u16, fetching: bool) -> (u8, bool) {
        let page = self.read_map[addr as usize >> 10];
        let offset = addr as usize & 0x3ff;
        if page < RAM_PAGE {
            (self.rom[page as usize | offset], false)
        } else if page != SLOW_PAGE {
            (self.ram[(page & !RAM_PAGE) as usize | offset], false)
        } else {
            self.peek_slow(addr, fetching)
        }
    }

    /// `peek_mem` decoding the address in full. Opcode and operand fetches
    /// (`fetching`) read the memory map and skip a board's read handlers,
    /// as GPGX's `cpu_readop`.
    #[inline(never)]
    fn peek_slow(&self, addr: u16, fetching: bool) -> (u8, bool) {
        if let Some(i) = self.board_ram(addr) {
            return (self.ram[i], false);
        }
        if !fetching {
            if addr == 0x8000 && self.eeprom.is_some_and(|e| e.enabled) {
                return (self.eeprom.map_or(0xff, |e| e.read()), false);
            }
            if matches!(addr, 0x8000 | 0xa000) && self.tablet.is_some() {
                return (self.tablet_data(addr), true);
            }
        }
        if addr >= 0xc000 {
            if self.ram_regs() && self.ram_ctrl & 0x10 != 0 {
                return (self.sram[addr as usize & 0x3fff], false);
            }
            return (self.ram[addr as usize & self.ram_mask], false);
        }
        // Opcodes and operands fetched there are $FF; data reads find the
        // last opcode.
        if self.slot_empty() {
            return (if fetching { 0xff } else { self.last_fetch }, false);
        }
        if addr >= 0x8000 && self.ram_regs() && self.ram_ctrl & 8 != 0 {
            let bank = ((self.ram_ctrl as usize >> 2) & 1) * 0x4000;
            return (self.sram[bank + (addr as usize & 0x3fff)], false);
        }
        if addr >= 0xa000 && self.mapper == Mapper::Codemasters && self.banks[1] & 0x80 != 0 {
            return (self.sram[addr as usize & 0x3fff], false);
        }
        let rom = self.rom_at(addr);
        let v = self
            .rom_patches
            .iter()
            .rev()
            .find(|&&(a, _, compare)| a == addr && compare.is_none_or(|c| c == rom))
            .map_or(rom, |&(_, data, _)| data);
        if self.reversed(addr) && !fetching {
            return (v.reverse_bits(), false);
        }
        (v, false)
    }

    #[inline(never)]
    fn write_mem(&mut self, addr: u16, v: u8) {
        if let Some(i) = self.board_ram(addr) {
            self.ram[i] = v;
            return;
        }
        if let Some(e) = self.eeprom.as_mut().filter(|e| addr == 0x8000 && e.enabled) {
            e.write(v, &mut self.sram);
            return;
        }
        if addr == 0x6000 && self.tablet.is_some() {
            self.tablet = Some(((v & 1) ^ 1, true));
            return;
        }
        // A mapper register below $C000 takes the write; one in RAM also
        // lets RAM keep it, with the new mapping (GPGX `write_mapper_*`).
        let mut v = v;
        if !self.slot_empty()
            && let Some(ram) = self.mapper_write(addr, v)
        {
            if addr >= 0xfffd && matches!(self.mapper, Mapper::Sega | Mapper::SegaX) {
                self.select_bank(usize::from(addr - 0xfffd));
            } else {
                self.rebank();
            }
            if addr < 0xc000 {
                return;
            }
            v = ram;
        }
        let a = addr as usize;
        match addr {
            0xc000.. if self.ram_regs() && self.ram_ctrl & 0x10 != 0 => self.sram[a & 0x3fff] = v,
            0xc000.. => self.ram[a & self.ram_mask] = v,
            0x8000.. if self.ram_regs() && self.ram_ctrl & 8 != 0 => {
                self.sram[((self.ram_ctrl as usize >> 2) & 1) * 0x4000 + (a & 0x3fff)] = v;
            }
            0xa000.. if self.mapper == Mapper::Codemasters && self.banks[1] & 0x80 != 0 => {
                self.sram[a & 0x3fff] = v;
            }
            _ => {}
        }
    }

    /// Decode a write to the mapper's registers (`ram_ctrl` and `banks`,
    /// GPGX's `fcr`). For a register, the value RAM at `addr` then holds:
    /// the one written, or under `gpgx-parity` the one GPGX stores for the
    /// two boards that change it.
    fn mapper_write(&mut self, addr: u16, v: u8) -> Option<u8> {
        let mut f = [self.ram_ctrl, self.banks[0], self.banks[1], self.banks[2]];
        let mut ram = v;
        match (self.mapper, addr) {
            (Mapper::Sega, 0xfffc) if self.eeprom.is_some() => {
                // An EEPROM board's $FFFC drives the EEPROM.
                self.eeprom.as_mut()?.control(v);
                return Some(v);
            }
            (Mapper::Sega | Mapper::SegaX | Mapper::Korea16kV2, 0xfffc..) => {
                f[addr as usize & 3] = v;
            }
            (Mapper::Codemasters, 0x0000 | 0x4000 | 0x8000) => f[1 + (addr as usize >> 14)] = v,
            (Mapper::Korea16kV1, 0xa000) => f[3] = v,
            (Mapper::Korea16kV2, 0x4000) => f[2] = v,
            (Mapper::Korea16kV2, 0x8000) | (Mapper::Msx16k, 0x8000..0xc000) => f[3] = v,
            (Mapper::Multi16k, 0x3ffe) => f[1] = v,
            (Mapper::Multi16k, 0x7fff) => f[2] = v,
            (Mapper::Multi16k, 0xbfff) => f[3] = (f[1] & 0x30).wrapping_add(v),
            // Two 16 KiB pages, or one at $4000 with page 0 at $0000.
            (Mapper::Multi2x16kV1, 0xfffe) => {
                f[0] = v >> 5 & 3;
                let d = v & if f[0] & 2 != 0 { 0x1e } else { 0x1f };
                (f[1], f[2]) = if f[0] & 2 != 0 { (d, d + 1) } else { (0, d) };
                if cfg!(feature = "gpgx-parity") {
                    ram = d;
                }
            }
            (Mapper::Multi2x16kV2, 0xbffc) => {
                f[0] = v >> 6;
                (f[1], f[2]) = match f[0] {
                    0 => (v & 0x3e, (v & 0x3e) + 1),
                    1 => (v & 0x3f, v & 0x3f),
                    _ => (0x20, v & 0x3f),
                };
            }
            // A 32 KiB base (`f[0]`), then 16 KiB pages within it.
            (Mapper::Multi16k32kV1, _) if addr & 0xbfef == 0xbfe5 => {
                f[0] = v << 1;
                (f[1], f[2], f[3]) = (f[0], f[0].wrapping_add(1), f[0].wrapping_add(1));
            }
            (Mapper::Multi16k32kV1, _) if addr & 0xbfee == 0xbfee => {
                let d = v & if f[0] >= 0x20 { 0x1f } else { 0x0f };
                f[2 + (addr as usize & 1)] = f[0].wrapping_add(d);
            }
            (Mapper::Multi16k32kV2, 0xfff0) => {
                f[0] = v << 1;
                (f[1], f[2], f[3]) = (f[0], f[0].wrapping_add(1), f[0]);
            }
            (Mapper::Multi16k32kV2, 0xfffe | 0xffff) => {
                f[2 + (addr as usize & 1)] = f[0].wrapping_add(v & 0xf);
            }
            (Mapper::Zemina16k32k, 0x0000) => {
                let d = ((v ^ 0xf0) & 0xf0) >> 3;
                (f[2], f[3]) = if d == 0 { (1, 1) } else { (d, d + 1) };
            }
            (Mapper::Hwasung, 0x2000) => (f[2], f[3]) = if v & 1 != 0 { (3, 4) } else { (1, 2) },
            (Mapper::Korea8k, 0x4000) => f[2] = v,
            (Mapper::Korea8k, 0x6000) => f[3] = v,
            (Mapper::Korea8k, 0x8000) => f[0] = v,
            (Mapper::Korea8k, 0xa000) => f[1] = v,
            (Mapper::Korea8k, 0xfffe) => (f[2], f[3]) = (v << 1, v << 1 | 1),
            (Mapper::Korea8k, 0xffff) => (f[0], f[1]) = (v << 1, v << 1 | 1),
            (Mapper::Msx8k | Mapper::Nemesis, 0..4) => f[addr as usize] = v,
            // $0000-$03FF: bits 8-9 pick $8000, $4000, $A000 or $6000.
            (Mapper::Multi8k, ..0x400) => f[[0, 2, 1, 3][addr as usize >> 8]] = v,
            (Mapper::Multi4x8k, 0x2000) => f = [v ^ 0x1d, v ^ 0x1c, v ^ 0x1f, v ^ 0x1e],
            (Mapper::Zemina4x8k, 0x8000) => {
                let d = if f[3] == 0xff { v ^ 0x22 } else { v };
                f = [d ^ 3, d ^ 2, d ^ 1, d];
            }
            (Mapper::Multi32k, 0x2000) | (Mapper::Hicom, 0xffff) => f[0] = v,
            // `f[1]` holds the mode, `f[0]` the 32 KiB page.
            (Mapper::Multi32k16k, 0xfff3) => {
                f[1] = f[1] & 0x0e | v & 1;
                f[0] = f[0] & 0x20 | (v & 0x3e) >> 1;
                if cfg!(feature = "gpgx-parity") {
                    ram = f[0];
                }
            }
            (Mapper::Multi32k16k, 0xfffc) => {
                f[1] = (v & 0xe0) >> 4 | f[1] & 1;
                f[0] = (v & 0x10) << 1 | f[0] & 0x1f;
                if cfg!(feature = "gpgx-parity") {
                    ram = f[0];
                }
            }
            _ => return None,
        }
        [self.ram_ctrl, self.banks[0], self.banks[1], self.banks[2]] = f;
        Some(ram)
    }

    /// A 3-D glasses game showing the left lens frame ($FFFB bit 0), which
    /// GPGX does not draw.
    fn left_lens(&self) -> bool {
        self.glasses && self.ram.get(0x1ffb).is_some_and(|v| v & 1 != 0)
    }

    /// Render the next line early when an access occurs at/past the line
    /// boundary (GPGX `vdp_z80_data_w_ms`, `vdp_z80_data_w_gg`, `vdp_reg_w(8)`).
    fn late_render(&mut self) {
        let next = (self.line + 1) % self.vdp.total_lines();
        if self.early == Some(next) {
            return;
        }
        if next < self.vdp.height() && !self.left_lens() {
            self.vdp.render_line(next as usize);
            self.early = Some(next);
        }
    }

    /// GPGX `vdp_z80_ctrl_r`: a status read at the end of a line sees the
    /// next line's start: on the VBlank line the frame flag, which the read
    /// clears, so no frame interrupt follows; in the display, the sprite
    /// flags of the next line, drawn now.
    fn late_status(&mut self) {
        let next = (self.line + 1) % self.vdp.total_lines();
        if self.early == Some(next) {
            return;
        }
        if self.line == self.vdp.height() {
            self.vdp.set_frame_flag();
        } else if next < self.vdp.height() && !self.left_lens() {
            self.vdp.render_line(next as usize);
        } else {
            return;
        }
        self.early = Some(next);
    }

    fn vdp_status_read(&mut self) -> u8 {
        #[cfg(feature = "gpgx-parity")]
        {
            self.sticky = false;
        }
        let access = self.access();
        if access >= LINE_CYCLES {
            self.late_status();
        }
        let line = self.effective_line();
        let hc = self.h_counter_at(access + 1);
        let status = self.vdp.read_status_at(line, hc);
        self.vdp_irq = self.vdp.irq();
        status
    }

    fn vdp_data_write(&mut self, v: u8) {
        if self.vdp.kind != Kind::Tms && self.vdp.code() < 3 && self.access() >= LINE_CYCLES {
            self.late_render();
        }
        self.vdp.write_data(v);
    }

    fn vdp_ctrl_write(&mut self, v: u8) {
        let access = self.access();
        if self.vdp.kind != Kind::Tms
            && self.vdp.peek_ctrl_reg(v) == Some(8)
            && access + 1 >= LINE_CYCLES
        {
            self.late_render();
        }
        let written = self.vdp.write_ctrl(v);
        if matches!(written, Some((0 | 1, _, _))) {
            self.vdp_irq = self.vdp.irq();
        }
        // GPGX `vdp_reg_w` recomputes the IRQ line when a pending
        // interrupt's enable bit changes.
        #[cfg(feature = "gpgx-parity")]
        if let Some((r, old, d)) = written {
            let (line, frame) = self.vdp.pending();
            if (r == 0 && (old ^ d) & 0x10 != 0 && line)
                || (r == 1 && (old ^ d) & 0x20 != 0 && frame)
            {
                self.sticky = false;
            }
        }
        // GPGX redraws these lines even on a left-lens frame it otherwise
        // skips (only its late renders check the glasses), which puts a line
        // of the left picture into the right one; Blastcore leaves the
        // skipped frame whole.
        if let Some((r, old, d)) = written
            && self.line < self.vdp.height()
            && access * 15 <= 860
            && (cfg!(feature = "gpgx-parity") || !self.left_lens())
        {
            match r {
                1 if (old ^ d) & 0x40 != 0 => self.vdp.render_line(self.line as usize),
                2..=4 if self.vdp.regs[1] & 0x40 != 0 => self.vdp.render_line(self.line as usize),
                5 if self.vdp.regs[1] & 0x40 != 0 => self.vdp.parse_sprites(self.line as i32),
                7 if (old ^ d) & 0x3f != 0 => self.vdp.remap_line(self.line as usize),
                _ => {}
            }
        }
    }

    fn v_counter_read(&self) -> u8 {
        if self.access() >= LINE_CYCLES {
            let next = (self.line + 1) % self.vdp.total_lines();
            self.vdp.v_counter(next)
        } else {
            self.vdp.v_counter(self.line)
        }
    }

    /// What an unused port reads: the open bus on the original Master
    /// System, $FF elsewhere (GPGX `z80_unused_port_r`).
    fn unused_port(&self) -> u8 {
        if self.open_bus { self.bus } else { 0xff }
    }

    fn read_port(&mut self, port: u8) -> u8 {
        if self.model == Model::Sg1000 {
            return match port & 0xc1 {
                0x80 => self.vdp.read_data(),
                0x81 => self.vdp_status_read(),
                0xc0 => self.pad_dc(),
                0xc1 => self.pad_dd(),
                _ => 0xff,
            };
        }
        if self.model == Model::GameGear && !self.gg_sms && port < 7 {
            return match port {
                0 => {
                    let start = self.buttons[0] & button::START != 0;
                    (!start as u8) << 7 | (!self.japan as u8) << 6
                }
                1 => (self.gg_io[1] & !(self.gg_io[2] & 0x7f)) | (self.gg_io[2] & 0x7f),
                2..=5 => self.gg_io[port as usize],
                _ => 0xff,
            };
        }
        if self.mark3 && port >= 0xc0 {
            if self.fm_enabled && port & 4 == 0 {
                // FM-70 automatically disables the I/O ports on read (GPGX `z80_m3_port_r`).
                return 0xf8 | (self.audio_control & 1);
            }
            return if port & 1 == 0 {
                self.pad_dc()
            } else {
                self.pad_dd()
            };
        }
        if self.model == Model::MasterSystem && !self.mark3 && port >= 0xc0 {
            if self.japan {
                if port == 0xf2 {
                    return self.audio_control & 3;
                }
                // The Japanese I/O chip decodes the full addresses.
                if !matches!(port, 0xc0 | 0xc1 | 0xdc | 0xdd) || self.mem_ctrl & 4 != 0 {
                    return self.unused_port();
                }
            }
            let board = if !self.japan && self.fm_enabled && port & 4 == 0 {
                0xf8 | (self.audio_control & 1)
            } else {
                0xff
            };
            let pad = if self.mem_ctrl & 4 != 0 {
                0xff
            } else if port & 1 == 0 {
                self.pad_dc()
            } else {
                self.pad_dd()
            };
            return board & pad;
        }
        // The Game Gear I/O chip decodes the full pad port addresses.
        let gg = self.model == Model::GameGear;
        match port & 0xc1 {
            0xc0 | 0xc1 if gg && !matches!(port, 0xc0 | 0xc1 | 0xdc | 0xdd) => 0xff,
            0x40 => self.v_counter_read(),
            0x41 => self.h_latch.unwrap_or_else(|| self.h_counter()),
            0x80 => self.vdp.read_data(),
            0x81 => self.vdp_status_read(),
            0xc0 | 0xc1 if self.mem_ctrl & 4 != 0 => 0xff,
            0xc0 => self.pad_dc(),
            0xc1 => self.pad_dd(),
            _ => self.unused_port(),
        }
    }

    fn write_port(&mut self, port: u8, v: u8) {
        if self.model == Model::Sg1000 {
            match port & 0xc1 {
                0x40 | 0x41 => {
                    self.audio_write = Some(AudioWrite::Psg(v));
                    // SG-1000: the SN76489AN READY pin holds Z80 WAIT for 32 clocks.
                    self.line_cycle += 32;
                }
                0x80 => self.vdp_data_write(v),
                0x81 => self.vdp_ctrl_write(v),
                _ => {}
            }
            return;
        }
        if self.model == Model::GameGear && !self.gg_sms && port < 7 {
            match port {
                1..=3 => self.gg_io[port as usize] = v,
                5 => self.gg_io[5] = v & 0xf8,
                6 => self.audio_write = Some(AudioWrite::Stereo(v)),
                _ => {}
            }
            return;
        }
        if self.fm_enabled
            && port >= 0xc0
            && (if self.mark3 || !self.japan {
                port & 4 == 0
            } else {
                (0xf0..=0xf2).contains(&port)
            })
        {
            match port & 3 {
                0 => self.audio_write = Some(AudioWrite::FmAddress(v)),
                1 => self.audio_write = Some(AudioWrite::Fm(v)),
                _ => self.audio_write = Some(AudioWrite::Control(v)),
            }
            return;
        }
        match port & 0xc1 {
            // Mark III has no memory/I/O control ports at $00-$3F.
            0x00 | 0x01 if self.mark3 => {}
            // Japanese SMS (315-5297) decodes only $3E/$3F in $00-$3F (GPGX `z80_ms_port_w`).
            0x00 | 0x01
                if self.model == Model::MasterSystem && self.japan && (port & 0xfe) != 0x3e => {}
            0x00 if self.model == Model::MasterSystem => {
                // Only a boot ROM disables the cartridge slot it runs from.
                self.bios |= v & 0x40 != 0 && self.rom.len() <= 0x10_0000;
                self.mem_ctrl = v;
                self.remap();
            }
            // The Game Gear I/O chip decodes only $3F (G-LOC writes others).
            0x01 if self.model == Model::GameGear && port != 0x3f => {}
            0x01 => {
                // TH low-to-high on either port latches the H counter.
                let rise = !self.io_ctrl & v & 0xa0 != 0;
                if rise {
                    self.h_latch = Some(self.h_counter());
                }
                self.io_ctrl = if self.japan { v & 0x0f } else { v };
                let out = [
                    ((v << 1) & 0x60, (!v << 5) & 0x60),
                    ((v >> 1) & 0x60, (!v << 3) & 0x60),
                ];
                for (p, (d, mask)) in out.into_iter().enumerate() {
                    let s = &mut self.dev[p];
                    let next = (s.0 & !mask) | (d & mask);
                    let edge = next ^ s.0;
                    match self.devices[p] {
                        Device::SportsPad if edge & 0x40 != 0 => s.1 = s.1.wrapping_add(1),
                        Device::GraphicBoard if edge & 0x20 != 0 => s.1 = 0,
                        Device::MasterTap if edge & 0x40 != 0 && next & 0x40 == 0 => {
                            s.1 = (s.1 + 1) & 3
                        }
                        Device::GraphicBoard if edge & 0x40 != 0 => s.1 = s.1.wrapping_add(1),
                        _ => {}
                    }
                    s.0 = next;
                }
            }
            0x40 | 0x41 => self.audio_write = Some(AudioWrite::Psg(v)),
            0x80 => self.vdp_data_write(v),
            0x81 => self.vdp_ctrl_write(v),
            _ => {}
        }
    }
}

#[derive(Clone)]
pub struct Sms {
    pub z80: Z80,
    pub hw: Hw,
    pal: bool,
    debt: u32,
    psg_acc: u32,
    sample_cyc: u32,
    fm_sum: i32,
    psg_blip: Blip,
    fm_delay: Delay,
    /// GPGX's treble response for the PSG; only its delay when `hp` is
    /// bypassed.
    treble: Treble,
    /// FM needs less treble correction and the same delay as the PSG.
    fm_treble: Treble,
    pause: bool,
    /// The AC-coupled output stage.
    pub hp: DcBlock,
    pub audio: Vec<i16>,
    pub frames: u64,
}

/// Console choices a frontend forces. `None` keeps the automatic choice: the
/// cartridge database's, then the file type's and the ROM header's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub model: Option<Model>,
    /// Specific console hardware; takes precedence over `model` when set.
    pub console: Option<Console>,
    /// Japanese (`true`) or export (`false`) console.
    pub japan: Option<bool>,
    /// 50 Hz (`true`) or 60 Hz video timing.
    pub pal: Option<bool>,
}

impl Sms {
    /// The cartridge ROM as loaded.
    #[cfg_attr(not(feature = "player"), allow(dead_code))]
    pub(crate) fn rom(&self) -> &[u8] {
        &self.hw.rom
    }

    pub fn new(model: Model, rom: &[u8], pal: bool) -> Result<Self, &'static str> {
        let force = Overrides {
            pal: Some(pal),
            ..Overrides::default()
        };
        Self::new_with(model, rom, force)
    }

    /// Load `rom`, a file of the `file` console's type, on the console
    /// that `force` or the cartridge database chooses.
    pub fn new_with(file: Model, rom: &[u8], force: Overrides) -> Result<Self, &'static str> {
        Self::with_cart(file, rom, force, carts::find)
    }

    /// `new_with` with the database entry `find` returns for the ROM's CRC.
    fn with_cart(
        file: Model,
        rom: &[u8],
        force: Overrides,
        find: impl FnOnce(u32) -> Option<carts::Cart>,
    ) -> Result<Self, &'static str> {
        if rom.len() < 0x400 || rom.len() > 0x40_0000 {
            return Err("ROM must be 1 KiB to 4 MiB");
        }
        // Drop a 512-byte copier header: like GPGX, from any file of an odd
        // number of 512-byte blocks without "SEGA" at $100 (an 8, 24 or
        // 40 KiB SG-1000 dump has one too).
        let blocks = rom.len() / 512;
        let rom =
            if rom.len().is_multiple_of(512) && blocks % 2 == 1 && &rom[0x100..0x104] != b"SEGA" {
                &rom[512..]
            } else {
                rom
            };
        let mut data = rom.to_vec();
        data.resize(data.len().div_ceil(0x4000) * 0x4000, 0xff);
        let word = |a: usize| {
            data.get(a).copied().unwrap_or(0) as u32
                | (data.get(a + 1).copied().unwrap_or(0) as u32) << 8
        };
        let crc = crc32(rom);
        let cart = find(crc);
        // Like GPGX, the console the database names unless the frontend
        // forces one; a forced Game Gear runs anything but Game Gear
        // cartridges in Master System mode.
        let auto = cart.map_or(
            match file {
                Model::Sg1000 => Console::Sg1000,
                Model::MasterSystem => Console::MasterSystem2,
                Model::GameGear => Console::GameGear,
            },
            |c| c.console,
        );
        let console = match (force.console, force.model) {
            (Some(Console::GameGear), _) if auto == Console::GameGear => auto,
            (Some(Console::GameGear), _) => Console::GameGearSms,
            (Some(c), _) => c,
            (None, None) => auto,
            (None, Some(Model::GameGear)) if auto == Console::GameGear => auto,
            (None, Some(Model::GameGear)) => Console::GameGearSms,
            (None, Some(Model::MasterSystem)) => Console::MasterSystem2,
            (None, Some(Model::Sg1000)) => Console::Sg1000,
        };
        let mark3 = console == Console::MarkIII;
        let (model, ram_size) = match console {
            Console::Sg1000 => (Model::Sg1000, 0x400),
            Console::Sg1000II => (Model::Sg1000, 0x800),
            Console::Sg1000IIRam => (Model::Sg1000, 0x2000),
            Console::GameGear | Console::GameGearSms => (Model::GameGear, 0x2000),
            _ => (Model::MasterSystem, 0x2000),
        };
        let gg_sms = console == Console::GameGearSms;
        let board = cart.map_or(Board::Sega, |c| c.board);
        let tablet = (board == Board::Terebi).then_some(TABLET_RESET);
        // Cartridge RAM follows the console's 8 KiB, as GPGX exposes it.
        let ram_len = match board {
            Board::Ram2K => 0x2800,
            Board::Ram8K | Board::Ram8KLow => 0x4000,
            _ => ram_size,
        };
        // GPGX maps ROMs of 48 KiB or less without a mapper, unless its
        // database says otherwise.
        let mapper = match board {
            _ if cart.is_none() => None,
            Board::Sega | Board::Eeprom => Some(Mapper::Sega),
            Board::Codemasters => Some(Mapper::Codemasters),
            Board::Mapper(m) => Some(m),
            _ => Some(Mapper::None),
        };
        let mapper = mapper.unwrap_or(if rom.len() <= 0xc000 {
            Mapper::None
        } else if data.len() >= 0x10000 && word(0x7fe6) + word(0x7fe8) == 0x10000 {
            Mapper::Codemasters
        } else {
            Mapper::Sega
        });
        // GPGX takes the region from its database, and gives two cartridges
        // a Japanese console so that their FM music plays. Otherwise a
        // missing header or a Japanese region code means a Japanese console.
        let region = match crc {
            0x22cc_a9bb | 0x679e_1676 => Some(Region::Japan),
            _ => cart.map(|c| c.region),
        };
        let header = [0x1ff0, 0x3ff0, 0x7ff0]
            .into_iter()
            .find(|&o| o < rom.len() && data.get(o..o + 8) == Some(b"TMR SEGA"));
        let japan = force.japan.unwrap_or(match region {
            Some(r) => r == Region::Japan,
            None => {
                mark3
                    || model == Model::Sg1000
                    || header.is_none_or(|o| matches!(data[o + 15] >> 4, 3 | 5))
            }
        });
        let pal = force.pal.unwrap_or(region == Some(Region::Europe));
        let fm_auto =
            model == Model::MasterSystem && ((japan && !pal) || cart.is_some_and(|c| c.fm));
        let kind = match model {
            Model::Sg1000 => Kind::Tms,
            Model::MasterSystem => Kind::Sms,
            Model::GameGear if gg_sms => Kind::GgSms,
            Model::GameGear => Kind::Gg,
        };
        let mut vdp = if mark3 {
            Vdp::new_mark3(pal)
        } else {
            Vdp::new(kind, pal)
        };
        // The original Master System and the Mark III have the 315-5124 VDP.
        vdp.sms1 = matches!(console, Console::MasterSystem | Console::MarkIII);
        let mut sms = Self {
            z80: Z80::new(),
            hw: Hw {
                model,
                mark3,
                gg_sms,
                glasses: cart.is_some_and(|c| c.glasses),
                open_bus: console == Console::MasterSystem,
                early: None,
                bus: 0xff,
                ram: vec![0; ram_len],
                ram_mask: ram_size - 1,
                // Unwritten cartridge RAM reads $FF, as in GPGX.
                sram: vec![0xff; if model == Model::Sg1000 { 0 } else { 0x8000 }],
                rom_kb: rom.len().div_ceil(0x400),
                rom: data,
                mapper,
                board,
                eeprom: (board == Board::Eeprom).then(Eeprom::default),
                banks: [0; 3],
                read_map: [SLOW_PAGE; 64],
                rom_map: [NO_ROM; 48],
                ram_ctrl: 0,
                io_ctrl: 0xff,
                mem_ctrl: 0xa8,
                bios: false,
                last_fetch: 0xff,
                gg_io: GG_IO_RESET,
                japan,
                vdp,
                psg: Psg::new(),
                fm: Ym2413::default(),
                fm_auto,
                fm_enabled: fm_auto,
                audio_control: 0,
                fm_cycles: 0,
                fm_sample: 0,
                buttons: [0; 2],
                // The port 1 peripheral the database names (a later frontend
                // choice replaces it, as in GPGX).
                devices: [
                    cart.and_then(|c| c.device).unwrap_or(Device::Pad),
                    Device::Pad,
                ],
                title_device: cart.and_then(|c| c.device),
                analog: [(128, 128); 2],
                gun_xy: [(-1000, -1000); 2],
                tap_pads: [0; 8],
                dev: [(0x40, 0); 2],
                phaser: 1,
                // GPGX's Light Phaser offsets: 16 for Wanted and Gangster
                // Town, 20 for everything else.
                gun_offset: if matches!(crc, 0x5359_762d | 0x5fc7_4d2a) {
                    16
                } else {
                    20
                },
                h_latch: Some(0),
                tablet,
                line: 0,
                line_cycle: 0,
                instr: (0, true),
                vdp_irq: false,
                audio_write: None,
                rom_patches: Vec::new(),
                #[cfg(feature = "gpgx-parity")]
                sticky: false,
                #[cfg(feature = "gpgx-parity")]
                last_pads: [0; 2],
            },
            pal,
            debt: 0,
            psg_acc: 0,
            sample_cyc: 0,
            fm_sum: 0,
            psg_blip: Blip::new(),
            fm_delay: Delay::new(),
            treble: Treble::new(),
            fm_treble: Treble::new(),
            pause: false,
            hp: DcBlock::new(0),
            audio: Vec::new(),
            frames: 0,
        };
        // Mark III and Japanese 60 Hz Master System RAM powers up with $F0,
        // which some Korean games rely on (GPGX `gen_reset`: not the Mega
        // Drive's Power Base Converter).
        let master_system = matches!(console, Console::MasterSystem | Console::MasterSystem2);
        if mark3 || (master_system && japan && !pal) {
            sms.hw.ram.fill(0xf0);
        }
        sms.reset();
        // GPGX powers the Z80 on with every register pair cleared except F,
        // which holds the zero flag, and SP at $DFF0 as the BIOS leaves it.
        (sms.z80.a, sms.z80.sp) = (0, 0xdff0);
        sms.z80.set_f(0x40);
        if cart.is_some_and(|c| c.high_ix) {
            sms.z80.ix = 0xffff;
        }
        Ok(sms)
    }

    pub fn reset(&mut self) {
        // A Z80 reset leaves AF and SP as they were.
        self.z80.reset();
        let h = &mut self.hw;
        [h.ram_ctrl, h.banks[0], h.banks[1], h.banks[2]] = h.reset_regs();
        h.io_ctrl = 0xff;
        // A boot ROM run as content starts again as the BIOS (GPGX `io_reset`).
        h.mem_ctrl = if h.bios { 0xe0 } else { 0xa8 };
        h.rebank();
        h.gg_io = GG_IO_RESET;
        if h.model == Model::MasterSystem && !h.mark3 && !h.bios {
            // Without a BIOS, mirror the port $3E value the BIOS leaves at $C000.
            h.ram[0] = 0xa8;
        }
        if let Some(e) = &mut h.eeprom {
            *e = Eeprom::default();
        }
        // Port $7F reads the latched H counter, 0 until TH or the gun latch
        // it (GPGX `vdp_reset`).
        // The Phaser's first hit latches (GPGX `lightgun_reset`).
        (h.dev, h.phaser, h.h_latch) = (h.devices.map(Device::reset_state), 1, Some(0));
        h.early = None;
        h.bus = 0xff;
        h.line = 0;
        h.line_cycle = 0;
        h.instr = (0, true);
        h.audio_write = None;
        #[cfg(feature = "gpgx-parity")]
        {
            h.sticky = false;
        }
        if h.tablet.is_some() {
            (h.tablet, h.analog[0]) = (Some(TABLET_RESET), (128, 128));
        }
        let (sprite_limit, sms1) = (h.vdp.sprite_limit, h.vdp.sms1);
        h.vdp = if h.mark3 {
            Vdp::new_mark3(self.pal)
        } else {
            Vdp::new(h.vdp.kind, self.pal)
        };
        (h.vdp.sprite_limit, h.vdp.sms1) = (sprite_limit, sms1);
        // The PSG's first tick falls at time 0 (`Psg::new`).
        self.psg_acc = 16;
        self.sample_cyc = 0;
        self.fm_sum = 0;
        self.psg_blip.clear();
        self.fm_delay.clear();
        self.treble.clear();
        self.fm_treble.clear();
        self.pause = false;
        self.audio.clear();
        // GPGX gives the SG-1000 II (more than 1 KiB of work RAM) the
        // integrated chip; its cartridges run on clones built, like the
        // SG-1000, around the discrete TMS9918A (docs/DIAGNOSTICS.md).
        let gpgx_sg2 = cfg!(feature = "gpgx-parity") && h.ram_mask > 0x3ff;
        h.psg = if h.model == Model::Sg1000 && !gpgx_sg2 {
            Psg::new_discrete()
        } else {
            Psg::new()
        };
        h.fm = Ym2413::default();
        h.audio_control = 0;
        h.fm_cycles = 0;
        h.fm_sample = 0;
        self.debt = power_on_mclk(h.vdp.total_lines(), self.pal) / 15;
        let bypass = self.hp.bypass;
        self.hp = DcBlock::new(self.sample_rate() as u32);
        self.hp.bypass = bypass;
    }

    pub fn set_fm(&mut self, enabled: Option<bool>) {
        let h = &mut self.hw;
        let enabled = h.model == Model::MasterSystem && enabled.unwrap_or(h.fm_auto);
        if h.fm_enabled != enabled {
            self.fm_treble.clear();
            self.fm_delay.clear();
            self.fm_sum = 0;
            h.fm_enabled = enabled;
            h.fm = Ym2413::default();
            h.audio_control = 0;
            h.fm_sample = 0;
            h.fm_cycles = 0;
        }
    }

    pub fn pal(&self) -> bool {
        self.pal
    }

    pub fn cpu_hz(&self) -> f64 {
        (if self.pal { PAL_MCLK } else { NTSC_MCLK }) as f64 / 15.0
    }

    pub fn fps(&self) -> f64 {
        self.cpu_hz() / (LINE_CYCLES as f64 * self.hw.vdp.total_lines() as f64)
    }

    pub fn sample_rate(&self) -> f64 {
        self.cpu_hz() / SAMPLE_CYCLES as f64
    }

    /// Emulate one frame: VBlank first, then the active display (like GPGX).
    pub fn run_frame(&mut self) {
        // A trace needs every step. Parity builds also latch a sticky IRQ
        // after the first step of some lines.
        self.run_lines::<{ !cfg!(any(feature = "trace", feature = "gpgx-parity")) }>();
    }

    fn run_lines<const BATCH: bool>(&mut self) {
        let total = self.hw.vdp.total_lines();
        let active = self.hw.vdp.begin_frame();
        let mut skip = false;
        let mut idle = idle::Idle::default();
        // Neither chip has a readable clock. Accumulate through scanline
        // boundaries and catch up before each sound write and at frame end.
        let mut audio = 0;
        for line in (active..total).chain(0..active) {
            self.hw.line = line;
            let was = self.hw.vdp.irq();
            let early = self.hw.early.take() == Some(line);
            let hint = self.hw.vdp.start_line(line, early);
            if line == total - 1 {
                self.hw.vdp.parse_sprites(-1);
                // Start/Pause is the console Pause button (NMI) except in
                // Game Gear mode; GPGX samples it at the start of the last line.
                let pause = self.hw.buttons[0] & button::START != 0;
                let gg = self.hw.model == Model::GameGear && !self.hw.gg_sms;
                if pause && !self.pause && !gg {
                    idle.clear();
                    self.z80.nmi();
                }
                self.pause = pause;
                // The glasses shutter byte the game last wrote to $FFFB.
                skip = self.hw.left_lens();
            }
            if line == 0 && !skip && !self.hw.vdp.skip_render {
                let vdp = &mut self.hw.vdp;
                vdp.background.begin(&vdp.vram, 256);
            }
            // GPGX draws each line at its start.
            if line < active && !skip && !early {
                self.hw.vdp.render_scheduled_line(line as usize);
            }
            self.hw.line_cycle = self.debt;
            if self.debt >= LINE_CYCLES {
                // Still held in reset after power-on; the sound chips run,
                // through the hold's last partial line too, so the PSG ticks
                // on GPGX's grid.
                let rest = self.debt - LINE_CYCLES;
                self.clock_audio(LINE_CYCLES + if rest < LINE_CYCLES { rest } else { 0 });
            }
            // GPGX: a line interrupt raised exactly on the line boundary is
            // latched only after the next instruction.
            let hold = hint && !was && self.debt == 0;
            // GPGX asserts the IRQ line after that instruction whatever
            // it did.
            #[cfg(feature = "gpgx-parity")]
            let mut sticky_next = hint && self.debt == 0;
            // On the frame's first line GPGX runs that instruction before it
            // reads the pads for the frame (Super Smash T.V.).
            #[cfg(feature = "gpgx-parity")]
            let mut pads = (sticky_next && line == active)
                .then(|| std::mem::replace(&mut self.hw.buttons, self.hw.last_pads));
            self.hw.vdp_irq = self.hw.vdp.irq();
            // With no CPU accesses the IRQ line stays put until the next
            // scanline. A delayed H-INT is the exception: step it normally.
            if BATCH && !hold && self.hw.line_cycle < LINE_CYCLES {
                let ticks = LINE_CYCLES - self.hw.line_cycle;
                let advanced = if self.z80.halted {
                    self.z80.halt_until(self.hw.vdp_irq, ticks)
                } else {
                    idle.run(&mut self.z80, &mut self.hw, ticks)
                };
                self.hw.line_cycle += advanced;
                audio += advanced;
                if advanced >= ticks {
                    self.debt = advanced - ticks;
                    continue;
                }
            } else {
                idle.clear();
            }
            // Between sound writes the CPU and audio advance by the
            // same number of cycles. Account for a whole span at once.
            let mut span = self.hw.line_cycle;
            // Only the first instruction can see a delayed H-INT.
            // Re-sample after each instruction in case a VDP access
            // acknowledged an interrupt or changed its enable bit.
            let mut irq = if hold {
                self.hw.vdp.frame_irq()
            } else {
                self.hw.vdp_irq
            };
            while self.hw.line_cycle < LINE_CYCLES {
                debug_assert_eq!(self.hw.vdp_irq, self.hw.vdp.irq());
                self.z80.irq = irq;
                #[cfg(feature = "gpgx-parity")]
                {
                    self.z80.irq |= self.hw.sticky;
                }
                #[cfg(feature = "trace")]
                {
                    let index = (line + total - active) % total;
                    let mclk = (index as u32 * LINE_CYCLES + self.hw.line_cycle) * 15;
                    let z = &self.z80;
                    crate::trace::z80(self.frames, z.pc, mclk, z.a, z.irq, z.iff1);
                }
                let start = self.hw.line_cycle;
                let c = self.z80.step_deferred(&mut self.hw);
                #[cfg(feature = "gpgx-parity")]
                {
                    self.hw.sticky |= std::mem::take(&mut sticky_next);
                    if let Some(now) = pads.take() {
                        self.hw.buttons = now;
                    }
                }
                if self.hw.audio_write.is_some() {
                    std::hint::cold_path();
                    // Only an SG-1000 PSG write can insert waits. They
                    // advance the audio clock but not the CPU step count.
                    let wait = self.hw.line_cycle - start;
                    self.hw.line_cycle += c;
                    let elapsed = start - span;
                    self.z80.cycles += u64::from(elapsed + c);
                    audio = self.sound_write(audio + elapsed, start, c, wait);
                    span = self.hw.line_cycle;
                } else {
                    debug_assert_eq!(self.hw.line_cycle, start);
                    self.hw.line_cycle = start + c;
                }
                irq = self.hw.vdp_irq;
            }
            let elapsed = self.hw.line_cycle - span;
            self.z80.cycles += u64::from(elapsed);
            audio += elapsed;
            self.debt = self.hw.line_cycle - LINE_CYCLES;
        }
        if audio > 0 {
            self.clock_audio(audio);
        }
        self.hw.vdp.background.end();
        #[cfg(feature = "gpgx-parity")]
        {
            self.hw.last_pads = self.hw.buttons;
            self.hw
                .vdp
                .gpgx_end_frame(self.hw.model == Model::MasterSystem);
        }
        self.frames += 1;
    }

    /// The pending sound write of the instruction that started at `start`,
    /// took `c` cycles and waited `wait` before them, with the sound chips
    /// `audio` cycles behind that start: runs them up to the write, makes
    /// it, and returns how far behind the instruction's end they are.
    fn sound_write(&mut self, audio: u32, start: u32, c: u32, wait: u32) -> u32 {
        // GPGX writes at the access time, after the sound ticks strictly
        // before it (measured, ROADMAP 2026-12-04).
        let at = (self.hw.access_from(start) - start).clamp(1, c) - 1;
        self.clock_audio(audio + at);
        // Taken only now, after the catch-up: a write taken before it and
        // held across it cost the instruction loop two stack spills per
        // instruction (ROADMAP 2026-12-15).
        if let Some(w) = self.hw.audio_write.take() {
            self.hw.write_sound(w);
            if matches!(w, AudioWrite::Psg(_) | AudioWrite::Stereo(_)) {
                #[cfg(feature = "gpgx-parity")]
                self.hw.psg.gpgx_hold();
                #[cfg(not(feature = "gpgx-parity"))]
                self.push_psg();
            }
            #[cfg(feature = "gpgx-parity")]
            if matches!(w, AudioWrite::FmAddress(_) | AudioWrite::Fm(_))
                && self.hw.line + 1 == self.hw.vdp.height()
            {
                self.gpgx_slip((start + at + 1).saturating_sub(LINE_CYCLES));
            }
        }
        c - at + wait
    }

    /// GPGX `sound_update`: the turns its YM2413 ran past the end of the
    /// frame, for a write `late` cycles after it, are dropped and run again
    /// in the next frame, so the chip is that far ahead from then on.
    #[cfg(feature = "gpgx-parity")]
    fn gpgx_slip(&mut self, late: u32) {
        let h = &mut self.hw;
        let turns = |cycles: i32| (cycles + 3).div_euclid(4);
        let now = i32::from(h.fm_cycles) + 1;
        h.fm_cycles += 4 * (turns(now) - turns(now - late as i32)) as u8;
        if h.fm_cycles >= 72 {
            h.fm_cycles -= 72;
            h.fm_sample = h.fm.clock();
        }
    }

    fn push_psg(&mut self) {
        let (l, r) = self.hw.psg.output();
        self.psg_blip.set(
            psg::to_mix(l),
            psg::to_mix(r),
            self.sample_cyc,
            SAMPLE_CYCLES,
        );
    }

    fn clock_audio(&mut self, cycles: u32) {
        if self.hw.fm_enabled {
            self.mix::<true>(cycles);
        } else {
            self.mix::<false>(cycles);
        }
    }

    fn mix<const FM: bool>(&mut self, mut cycles: u32) {
        if self.psg_acc >= 16 {
            self.psg_acc -= 16;
            self.hw.psg.tick();
            self.push_psg();
        }
        // Samples and FM ticks cannot change the PSG counters. Keep the
        // next audible edge until the tick that actually reaches it.
        let mut edge = 16 * self.hw.psg.next_edge();
        while cycles > 0 {
            let to_psg = edge - self.psg_acc;
            let to_sample = SAMPLE_CYCLES - self.sample_cyc;
            let to_fm = if FM {
                72 - self.hw.fm_cycles as u32
            } else {
                u32::MAX
            };
            // FM integrates over each sample. A PSG-only run can emit
            // all samples up to the next edge before touching the counters.
            let step = if FM {
                cycles.min(to_psg).min(to_sample).min(to_fm)
            } else {
                cycles.min(to_psg)
            };
            cycles -= step;
            self.psg_acc += step;
            self.sample_cyc += step;
            if FM {
                self.fm_sum += self.hw.fm_sample * step as i32;
                self.hw.fm_cycles += step as u8;
                if self.hw.fm_cycles >= 72 {
                    self.hw.fm_cycles -= 72;
                    self.hw.fm_sample = self.hw.fm.clock();
                }
            }
            if self.sample_cyc >= SAMPLE_CYCLES {
                let mut count = self.sample_cyc / SAMPLE_CYCLES;
                self.sample_cyc %= SAMPLE_CYCLES;
                // After WIDTH steps the impulse buffer has drained, even if
                // loaded from a state. Another TAPS steps fill the filter with
                // that constant level. All three histories can then rotate
                // without changing values. The DC blocker still runs per sample.
                const SETTLED: u32 = (blip::WIDTH + treble::TAPS) as u32;
                let repeated = count.saturating_sub(SETTLED);
                count -= repeated;
                for _ in 0..count {
                    let (bl, br) = self.psg_blip.step();
                    let taps = if self.hp.bypass {
                        &treble::FLAT
                    } else {
                        &treble::MASTER_SYSTEM
                    };
                    let (mut l, mut r) = self.treble.output(taps, bl, br);
                    let h = &self.hw;
                    let fm_in = if FM && h.audio_control & 1 != 0 {
                        psg::to_mix(self.fm_sum / SAMPLE_CYCLES as i32)
                    } else {
                        0
                    };
                    let (fm, _) = self.fm_delay.push((fm_in, 0));
                    if FM {
                        let taps = if self.hp.bypass {
                            &treble::FLAT
                        } else {
                            &treble::YM2413
                        };
                        let (fm, _) = self.fm_treble.output(taps, fm, 0);
                        let mute_psg = if h.mark3 {
                            h.audio_control & 1 != 0
                        } else {
                            h.japan && h.audio_control.wrapping_add(1) & 2 != 0
                        };
                        if mute_psg {
                            (l, r) = (0, 0);
                        }
                        // The sums wrap, as a release build's do, so that levels
                        // from a damaged save state cannot panic a debug build.
                        l = l.wrapping_add(fm);
                        r = r.wrapping_add(fm);
                    }
                    self.fm_sum = 0;
                    let (ol, or) = self.hp.output(l, r);
                    self.audio.extend_from_slice(&[ol, or]);
                }
                if !FM && repeated != 0 {
                    let (l, r) = self.psg_blip.advance_flat(repeated as usize);
                    self.treble.advance_flat(repeated as usize);
                    self.fm_delay.advance_silence(repeated as usize);
                    self.hp.repeat(l, r, repeated, &mut self.audio);
                }
            }
            if self.psg_acc >= edge {
                self.psg_acc -= edge;
                self.hw.psg.through_edge(edge / 16);
                self.push_psg();
                if cycles > 0 {
                    edge = 16 * self.hw.psg.next_edge();
                }
            }
        }
        // The ticks passed since the last one that could change the output.
        let quiet = self.psg_acc / 16;
        if quiet != 0 {
            self.hw.psg.skip(quiet);
            self.psg_acc -= 16 * quiet;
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
        self.z80.save(&mut w);
        let h = &self.hw;
        w.bytes(&h.ram);
        w.bytes(&h.sram);
        w.bytes(&h.banks);
        w.u8(h.ram_ctrl);
        w.u8(h.io_ctrl);
        w.u8(h.mem_ctrl);
        let [(s0, n0), (s1, n1)] = h.dev;
        let latch = h.h_latch.unwrap_or(0);
        w.bytes(&[s0, n0, s1, n1, h.phaser, latch, h.h_latch.is_some() as u8]);
        let (axis, busy) = h.tablet.unwrap_or_default();
        w.bytes(&[axis, busy as u8]);
        h.vdp.save(&mut w);
        h.psg.save(&mut w);
        for v in [self.debt, self.psg_acc, self.sample_cyc] {
            w.u32(v);
        }
        w.i32(self.fm_sum);
        w.i32(0);
        w.bool(self.pause);
        w.u64(self.frames);
        w.u8(h.audio_control);
        w.u8(h.fm_cycles);
        w.i32(h.fm_sample);
        h.fm.save(&mut w);
        self.hp.save(&mut w);
        if let Some(e) = &h.eeprom {
            e.save(&mut w);
        }
        self.psg_blip.save(&mut w);
        self.fm_delay.save(&mut w);
        w.bytes(&h.gg_io);
        w.bool(h.bios);
        self.treble.save(&mut w);
        self.fm_treble.save_mono_delay(&mut w);
        *out = w.buf;
    }

    /// Restore a state; RAM allocations keep their addresses for frontends.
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
        let version = match data.get(..8) {
            Some(m) if m[..7] == STATE_MAGIC[..7] => m[7],
            _ => return false,
        };
        if !(6..=14).contains(&version) {
            return false;
        }
        let legacy = version == 6;
        let mut r = StateReader::new(&data[8..]);
        // Stage chip state without copying the ROM, output buffers or RAM.
        // Keep the live machine intact until all fields have validated.
        let mut next = self.clone_for_restore();
        if version >= 10 {
            next.z80.load(&mut r);
        } else {
            next.z80.load_legacy(&mut r);
        }
        let h = &mut next.hw;
        let ram = r.bytes_exact(self.hw.ram.len());
        let sram = r.bytes_exact(self.hw.sram.len());
        r.bytes_into(&mut h.banks);
        h.ram_ctrl = r.u8();
        h.io_ctrl = r.u8();
        h.mem_ctrl = r.u8();
        let mut b = [0; 7];
        r.bytes_into(&mut b);
        h.dev = [(b[0], b[1]), (b[2], b[3])];
        h.phaser = b[4] & 1;
        h.h_latch = (b[6] != 0).then_some(b[5]);
        let mut t = [0; 2];
        r.bytes_into(&mut t);
        if h.tablet.is_some() {
            h.tablet = Some((t[0] & 1, t[1] != 0));
        }
        if version >= 11 {
            h.vdp.load(&mut r);
        } else {
            h.vdp.load_legacy(&mut r);
        }
        h.psg.load(&mut r);
        next.debt = r.u32();
        next.psg_acc = r.u32();
        let third = r.u32();
        let a = r.i32();
        let _ = r.i32();
        if version >= 10 {
            next.sample_cyc = third;
            next.fm_sum = a;
            // Even the largest valid YM2413 sample can contribute for at
            // most one output interval. Leave room for the next mix step.
            r.bad |= a.unsigned_abs() > 160_000 * SAMPLE_CYCLES;
        } else {
            next.sample_cyc = (third.min(4)) * 16;
            next.fm_sum = 0;
        }
        next.pause = r.bool();
        if version < 9 {
            r.bool(); // the first-frame flag
        }
        next.frames = r.u64();
        if legacy {
            h.audio_control = 0;
            h.fm_cycles = 0;
            h.fm_sample = 0;
            h.fm = Ym2413::default();
        } else {
            h.audio_control = r.u8();
            h.fm_cycles = r.u8();
            h.fm_sample = r.i32();
            if version >= 14 {
                h.fm.load(&mut r);
            } else {
                h.fm.load_v13(&mut r);
            }
            r.bad |= h.fm_cycles >= 72 || h.fm_sample.unsigned_abs() > 160000;
        }
        next.hp.clear();
        if version >= 8 {
            next.hp.load(&mut r);
        }
        if version == 9 {
            next.z80.wz = r.u16();
        }
        let h = &mut next.hw;
        if let Some(e) = &mut h.eeprom {
            *e = Eeprom::default();
            if version >= 9 {
                e.load(&mut r);
            }
        }
        next.psg_blip.clear();
        next.fm_delay.clear();
        if version >= 10 {
            next.psg_blip.load(&mut r);
            next.fm_delay.load(&mut r);
        }
        next.hw.gg_io = GG_IO_RESET;
        if version >= 11 {
            r.bytes_into(&mut next.hw.gg_io);
        }
        next.hw.bios = version >= 12 && r.bool();
        next.treble.clear();
        next.fm_treble.clear();
        if version >= 13 {
            next.treble.load(&mut r);
            next.fm_treble.load_mono_delay(&mut r);
        }
        if r.bad
            || (!r.at_end() && !(allow_zero_pad && r.trailing_zero()))
            || next.debt > 313 * LINE_CYCLES
            || next.psg_acc > 16
            || next.sample_cyc >= SAMPLE_CYCLES
        {
            return false;
        }
        self.hw.ram.copy_from_slice(ram);
        self.hw.sram.copy_from_slice(sram);
        next.hw.rom = std::mem::take(&mut self.hw.rom);
        next.hw.ram = std::mem::take(&mut self.hw.ram);
        next.hw.sram = std::mem::take(&mut self.hw.sram);
        next.hw.rebank();
        next.hw.vdp.frame = std::mem::take(&mut self.hw.vdp.frame);
        next.audio = std::mem::take(&mut self.audio);
        *self = next;
        true
    }

    fn clone_for_restore(&mut self) -> Self {
        use std::mem::take;
        let rom = take(&mut self.hw.rom);
        let ram = take(&mut self.hw.ram);
        let sram = take(&mut self.hw.sram);
        let frame = take(&mut self.hw.vdp.frame);
        let audio = take(&mut self.audio);
        let next = self.clone();
        self.hw.rom = rom;
        self.hw.ram = ram;
        self.hw.sram = sram;
        self.hw.vdp.frame = frame;
        self.audio = audio;
        next
    }
}
