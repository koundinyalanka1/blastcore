//! SG-1000, Master System and Game Gear: Z80, TMS9918/Mode 4 VDP, SN76489 PSG,
//! Sega and Codemasters mappers, 32 KiB cartridge RAM, pads and Pause NMI.

mod carts;
mod eeprom;
#[cfg(test)]
mod tests;
pub mod vdp;

#[cfg(test)]
use crate::chips::blip;
use crate::chips::{
    blip::{Blip, Delay},
    dc_block::DcBlock,
    psg,
    psg::Psg,
    ym2413::Ym2413,
};
use crate::cpu::z80::{Z80, Z80Bus};
use crate::genesis::{NTSC_MCLK, PAL_MCLK, io::button};
use crate::state::{StateReader, StateWriter};
pub use carts::Console;
use carts::{Board, Region};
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
/// sprites and no Game Gear I/O registers.
const STATE_MAGIC: &[u8; 8] = b"SMSMS\x00\x00\x0b";

const GG_IO_RESET: [u8; 6] = [0x00, 0x7f, 0xff, 0x00, 0xff, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Sg1000,
    MasterSystem,
    GameGear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mapper {
    None,
    Sega,
    Codemasters,
}

/// A write to the sound chips, held until the audio has run to its time.
#[derive(Clone, Copy, Debug)]
enum AudioWrite {
    Psg(u8),
    Stereo(u8),
    Fm(u8),
    Control(u8),
}

#[derive(Clone)]
pub struct Hw {
    pub model: Model,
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
    banks: [u8; 3],
    /// ROM offset of the page each 16 KiB slot banks in, from `banks` and
    /// `ram_ctrl` (derived; recomputed by `rebank`).
    bank_base: [usize; 3],
    ram_ctrl: u8,
    io_ctrl: u8,
    /// Master System memory control (port $3E): bit 6 disables the
    /// cartridge slot, bit 2 the I/O chip. $A8 is the value the BIOS leaves.
    mem_ctrl: u8,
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
    /// Line cycle at which the current instruction's port accesses happen.
    access: u32,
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
    /// The byte at `off` in the page slot `slot` banks in.
    fn bank(&self, slot: usize, off: u16) -> u8 {
        self.rom[self.bank_base[slot] + (off as usize & 0x3fff)]
    }

    /// Recompute `bank_base` after a change to `banks` or `ram_ctrl`.
    fn rebank(&mut self) {
        let pages = (self.rom.len() / 0x4000).max(1);
        for (base, &bank) in self.bank_base.iter_mut().zip(&self.banks) {
            let mut page = bank as usize % pages;
            if self.mapper == Mapper::Sega && self.ram_ctrl & 3 != 0 {
                page = (page + ((4 - (self.ram_ctrl as usize & 3)) << 3)) % pages;
            }
            *base = page * 0x4000;
        }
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

    /// ROM without a mapper, mirrored in 1 KiB pages as GPGX maps it:
    /// $0000-$7FFF repeats the ROM, $8000-$BFFF its part past 32 KiB.
    fn plain_rom(&self, addr: u16) -> u8 {
        let (page, off) = (addr as usize >> 10, addr as usize & 0x3ff);
        let n = self.rom_kb;
        let page = match page {
            ..0x20 => page % n,
            _ if n <= 0x20 => return 0xff,
            _ => 0x20 + (page - 0x20) % (n - 0x20),
        };
        self.rom[page << 10 | off]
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
        self.h_counter_at(self.access)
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
    fn tablet_read(&mut self, addr: u16) -> u8 {
        let Some((axis, busy)) = self.tablet else {
            return 0xff;
        };
        let (x, y) = self.analog[0];
        let mut data = (busy as u16) << 15 | if axis == 0 { x } else { y } as u16;
        if self.buttons[0] & button::B == 0 {
            data |= 0x100;
        }
        self.tablet = Some((axis, false));
        if addr == 0x8000 {
            (data >> 8) as u8
        } else {
            data as u8
        }
    }

    /// Apply a held sound write.
    fn write_sound(&mut self, w: AudioWrite) {
        match w {
            AudioWrite::Psg(v) => self.psg.write(v),
            AudioWrite::Stereo(v) => self.psg.stereo = v,
            AudioWrite::Fm(v) => self.fm.write(v),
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
    fn read(&mut self, addr: u16) -> u8 {
        self.bus = self.read_mem(addr);
        self.bus
    }

    fn input(&mut self, port: u16) -> u8 {
        self.read_port(port as u8)
    }

    fn write(&mut self, addr: u16, v: u8) {
        self.write_mem(addr, v);
    }

    fn output(&mut self, port: u16, v: u8) {
        self.write_port(port as u8, v);
    }
}

impl Hw {
    fn read_mem(&mut self, addr: u16) -> u8 {
        if let Some(i) = self.board_ram(addr) {
            return self.ram[i];
        }
        if addr == 0x8000 && self.eeprom.is_some_and(|e| e.enabled) {
            return self.eeprom.map_or(0xff, |e| e.read());
        }
        let rom = match (self.mapper, addr) {
            (_, 0x8000 | 0xa000) if self.tablet.is_some() => return self.tablet_read(addr),
            (Mapper::Sega, 0xc000..) if self.ram_ctrl & 0x10 != 0 && self.eeprom.is_none() => {
                return self.sram[addr as usize & 0x3fff];
            }
            (_, 0xc000..) => return self.ram[addr as usize & self.ram_mask],
            _ if self.mem_ctrl & 0x40 != 0 => return 0xff,
            (Mapper::None, _) => self.plain_rom(addr),
            (Mapper::Sega, ..0x400) => self.rom[addr as usize],
            (Mapper::Sega, 0x8000..) if self.ram_ctrl & 8 != 0 => {
                return self.sram
                    [((self.ram_ctrl as usize >> 2) & 1) * 0x4000 + (addr as usize & 0x3fff)];
            }
            (Mapper::Codemasters, 0xa000..0xc000) if self.banks[1] & 0x80 != 0 => {
                return self.sram[addr as usize & 0x3fff];
            }
            _ => self.bank(addr as usize >> 14, addr),
        };
        if self.rom_patches.is_empty() {
            return rom;
        }
        self.rom_patches
            .iter()
            .rev()
            .find(|&&(a, _, compare)| a == addr && compare.is_none_or(|c| c == rom))
            .map_or(rom, |&(_, data, _)| data)
    }

    fn write_mem(&mut self, addr: u16, v: u8) {
        if let Some(i) = self.board_ram(addr) {
            self.ram[i] = v;
            return;
        }
        if let Some(e) = self.eeprom.as_mut().filter(|e| addr == 0x8000 && e.enabled) {
            e.write(v, &mut self.sram);
            return;
        }
        match (self.mapper, addr) {
            (_, 0x6000) if self.tablet.is_some() => self.tablet = Some(((v & 1) ^ 1, true)),
            (_, 0xc000..) => {
                if self.mapper == Mapper::Sega && self.ram_ctrl & 0x10 != 0 && self.eeprom.is_none()
                {
                    self.sram[addr as usize & 0x3fff] = v;
                } else {
                    self.ram[addr as usize & self.ram_mask] = v;
                }
                if self.mapper == Mapper::Sega && addr >= 0xfffc {
                    match (addr, &mut self.eeprom) {
                        // EEPROM boards have no cartridge RAM.
                        (0xfffc, Some(e)) => e.control(v),
                        (0xfffc, None) => self.ram_ctrl = v,
                        _ => self.banks[(addr - 0xfffd) as usize] = v,
                    }
                    self.rebank();
                }
            }
            (Mapper::Sega, 0x8000..) if self.ram_ctrl & 8 != 0 => {
                self.sram[((self.ram_ctrl as usize >> 2) & 1) * 0x4000 + (addr as usize & 0x3fff)] =
                    v
            }
            (Mapper::Codemasters, 0xa000..0xc000) if self.banks[1] & 0x80 != 0 => {
                self.sram[addr as usize & 0x3fff] = v;
            }
            (Mapper::Codemasters, 0x0000 | 0x4000 | 0x8000) => {
                self.banks[addr as usize >> 14] = v;
                self.rebank();
            }
            _ => {}
        }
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
        if self.access >= LINE_CYCLES {
            self.late_status();
        }
        let line = self.effective_line();
        let hc = self.h_counter_at(self.access + 1);
        self.vdp.read_status_at(line, hc)
    }

    fn vdp_data_write(&mut self, v: u8) {
        if self.vdp.kind != Kind::Tms && self.vdp.code() < 3 && self.access >= LINE_CYCLES {
            self.late_render();
        }
        self.vdp.write_data(v);
    }

    fn vdp_ctrl_write(&mut self, v: u8) {
        if self.vdp.kind != Kind::Tms
            && self.vdp.peek_ctrl_reg(v) == Some(8)
            && self.access + 1 >= LINE_CYCLES
        {
            self.late_render();
        }
        let written = self.vdp.write_ctrl(v);
        if let Some((r, old, d)) = written
            && self.line < self.vdp.height()
            && self.access * 15 <= 860
            && !self.left_lens()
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
        if self.access >= LINE_CYCLES {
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
                0 => self.fm.address = v,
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
            0x00 if self.model == Model::MasterSystem => self.mem_ctrl = v,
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
        // Drop a 512-byte copier header.
        let rom = if rom.len() % 0x4000 == 512 {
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
            Board::Other => None,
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
        let initial_banks = if mapper == Mapper::Codemasters {
            [0, 1, 0]
        } else {
            [0, 1, 2]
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
                banks: initial_banks,
                bank_base: [0; 3],
                ram_ctrl: 0,
                io_ctrl: 0xff,
                mem_ctrl: 0xa8,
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
                access: 0,
                audio_write: None,
                rom_patches: Vec::new(),
            },
            pal,
            debt: 0,
            psg_acc: 0,
            sample_cyc: 0,
            fm_sum: 0,
            psg_blip: Blip::new(),
            fm_delay: Delay::new(),
            pause: false,
            hp: DcBlock::new(0),
            audio: Vec::new(),
            frames: 0,
        };
        // Japanese SMS/Mark III RAM powers up with $F0, which some Korean games rely on.
        if model == Model::MasterSystem && japan {
            sms.hw.ram.fill(0xf0);
        }
        sms.reset();
        // GPGX powers the Z80 on with every register pair cleared except F,
        // which holds the zero flag, and SP at $DFF0 as the BIOS leaves it.
        (sms.z80.a, sms.z80.f, sms.z80.sp) = (0, 0x40, 0xdff0);
        Ok(sms)
    }

    pub fn reset(&mut self) {
        // A Z80 reset leaves AF and SP as they were.
        let (a, f, sp) = (self.z80.a, self.z80.f, self.z80.sp);
        self.z80.reset();
        (self.z80.a, self.z80.f, self.z80.sp) = (a, f, sp);
        let h = &mut self.hw;
        h.banks = if h.mapper == Mapper::Codemasters {
            [0, 1, 0]
        } else {
            [0, 1, 2]
        };
        h.ram_ctrl = 0;
        h.rebank();
        h.io_ctrl = 0xff;
        h.mem_ctrl = 0xa8;
        h.gg_io = GG_IO_RESET;
        if h.model == Model::MasterSystem && !h.mark3 {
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
        h.access = 0;
        h.audio_write = None;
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
        self.pause = false;
        self.audio.clear();
        h.psg = if h.model == Model::Sg1000 {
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
        let total = self.hw.vdp.total_lines();
        let active = self.hw.vdp.begin_frame();
        let mut skip = false;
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
                    self.z80.nmi();
                }
                self.pause = pause;
                // The glasses shutter byte the game last wrote to $FFFB.
                skip = self.hw.left_lens();
            }
            // GPGX draws each line at its start.
            if line < active && !skip && !early {
                self.hw.vdp.render_line(line as usize);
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
            let mut hold = hint && !was && self.debt == 0;
            while self.hw.line_cycle < LINE_CYCLES {
                self.z80.irq = if hold {
                    self.hw.vdp.frame_irq()
                } else {
                    self.hw.vdp.irq()
                };
                hold = false;
                #[cfg(feature = "trace")]
                {
                    let index = (line + total - active) % total;
                    let mclk = (index as u32 * LINE_CYCLES + self.hw.line_cycle) * 15;
                    let z = &self.z80;
                    crate::trace::z80(z.pc, mclk, z.a, z.irq, z.iff1);
                }
                self.hw.access = self.hw.line_cycle + self.access_offset();
                let start = self.hw.line_cycle;
                let c = self.z80.step(&mut self.hw);
                // The SG-1000 PSG's wait states follow the write.
                let wait = self.hw.line_cycle - start;
                self.hw.line_cycle += c;
                match self.hw.audio_write.take() {
                    Some(w) => {
                        // GPGX writes at the access time, after the sound
                        // ticks strictly before it (measured, ROADMAP
                        // 2026-12-04).
                        let at = (self.hw.access - start).clamp(1, c) - 1;
                        self.clock_audio(at);
                        self.hw.write_sound(w);
                        if matches!(w, AudioWrite::Psg(_) | AudioWrite::Stereo(_)) {
                            self.push_psg();
                        }
                        self.clock_audio(c - at + wait);
                    }
                    None => self.clock_audio(c + wait),
                }
            }
            self.debt = self.hw.line_cycle - LINE_CYCLES;
        }
        self.frames += 1;
    }

    /// GPGX counts an instruction's cycles before running it, so its port
    /// accesses see the time at the instruction's end.
    fn access_offset(&mut self) -> u32 {
        let z = &self.z80;
        if z.halted || (z.irq && z.iff1) {
            return 0;
        }
        let pc = z.pc;
        let mut code = [0; 4];
        for (i, b) in code.iter_mut().enumerate() {
            *b = self.hw.read(pc.wrapping_add(i as u16));
        }
        crate::cpu::z80::base_cycles(code)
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

    fn clock_audio(&mut self, mut cycles: u32) {
        if self.psg_acc >= 16 {
            self.psg_acc -= 16;
            self.hw.psg.tick();
            self.push_psg();
        }
        while cycles > 0 {
            let to_psg = 16 - self.psg_acc;
            let to_sample = SAMPLE_CYCLES - self.sample_cyc;
            let to_fm = if self.hw.fm_enabled {
                72 - self.hw.fm_cycles as u32
            } else {
                u32::MAX
            };
            let step = cycles.min(to_psg).min(to_sample).min(to_fm);
            cycles -= step;
            self.psg_acc += step;
            self.sample_cyc += step;
            if self.hw.fm_enabled {
                self.fm_sum += self.hw.fm_sample * step as i32;
                self.hw.fm_cycles += step as u8;
                if self.hw.fm_cycles >= 72 {
                    self.hw.fm_cycles -= 72;
                    self.hw.fm_sample = self.hw.fm.clock();
                }
            }
            if self.sample_cyc >= SAMPLE_CYCLES {
                self.sample_cyc -= SAMPLE_CYCLES;
                let (mut l, mut r) = self.psg_blip.step();
                let h = &self.hw;
                let fm_in = if h.fm_enabled && h.audio_control & 1 != 0 {
                    psg::to_mix(self.fm_sum / SAMPLE_CYCLES as i32)
                } else {
                    0
                };
                let (fm, _) = self.fm_delay.push((fm_in, 0));
                if h.fm_enabled {
                    let mute_psg = if h.mark3 {
                        h.audio_control & 1 != 0
                    } else {
                        h.japan && h.audio_control.wrapping_add(1) & 2 != 0
                    };
                    if mute_psg {
                        (l, r) = (0, 0);
                    }
                    l += fm;
                    r += fm;
                }
                self.fm_sum = 0;
                let (ol, or) = self.hp.output(l, r);
                self.audio.push(ol);
                self.audio.push(or);
            }
            if self.psg_acc >= 16 {
                self.psg_acc -= 16;
                self.hw.psg.tick();
                self.push_psg();
            }
        }
    }

    pub fn save_state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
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
        w.buf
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
        if !(6..=11).contains(&version) {
            return false;
        }
        let legacy = version == 6;
        let mut r = StateReader::new(&data[8..]);
        let rom = std::mem::take(&mut self.hw.rom);
        let mut next = self.clone();
        self.hw.rom = rom;
        if version >= 10 {
            next.z80.load(&mut r);
        } else {
            next.z80.load_legacy(&mut r);
        }
        let h = &mut next.hw;
        r.bytes_into(&mut h.ram);
        r.bytes_into(&mut h.sram);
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
            h.fm.load(&mut r);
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
        if r.bad
            || (!r.at_end() && !(allow_zero_pad && r.trailing_zero()))
            || next.debt > 313 * LINE_CYCLES
            || next.psg_acc > 16
            || next.sample_cyc >= SAMPLE_CYCLES
        {
            return false;
        }
        self.hw.ram.copy_from_slice(&next.hw.ram);
        self.hw.sram.copy_from_slice(&next.hw.sram);
        next.hw.rom = std::mem::take(&mut self.hw.rom);
        next.hw.rebank();
        next.hw.ram = std::mem::take(&mut self.hw.ram);
        next.hw.sram = std::mem::take(&mut self.hw.sram);
        next.audio = std::mem::take(&mut self.audio);
        *self = next;
        true
    }
}
