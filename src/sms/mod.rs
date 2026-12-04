//! SG-1000, Master System and Game Gear: Z80, TMS9918/Mode 4 VDP, SN76489 PSG,
//! Sega and Codemasters mappers, 32 KiB cartridge RAM, pads and Pause NMI.

#[cfg(test)]
mod tests;
pub mod vdp;

use crate::chips::{dc_block::DcBlock, psg, psg::Psg, ym2413::Ym2413};
use crate::cpu::z80::{Z80, Z80Bus};
use crate::genesis::{NTSC_MCLK, PAL_MCLK, io::button};
use crate::state::{StateReader, StateWriter};
use vdp::{Kind, Vdp};

// Cartridge checksums with a known FM soundtrack in the GPGX database.
const FM_CARTS: &[u32] = &[
    0x01d67c0b, 0x05ea5353, 0x07301f83, 0x0c6fac4e, 0x0e333b6e, 0x11645549, 0x156948f9, 0x1890f407,
    0x1a390b93, 0x1c951f8e, 0x21a21352, 0x22cca9bb, 0x29bc7fad, 0x2bcdb8fa, 0x2f2e3bc9, 0x301a59aa,
    0x3084cf11, 0x31b8040b, 0x32759751, 0x3cff6e80, 0x4077efd9, 0x42fc47ee, 0x4752cae7, 0x47fa618d,
    0x4847bc91, 0x48651325, 0x48d44a13, 0x4cc11df9, 0x4e684ec0, 0x516ed32e, 0x51bd14be, 0x5589d8d2,
    0x56bd2455, 0x58d5fc48, 0x5b5f9106, 0x5cbfe997, 0x5dabfdc3, 0x6586bd1f, 0x6605d36a, 0x679e1676,
    0x6bd5c2bf, 0x6c827520, 0x70e89681, 0x79ac8e7f, 0x7abc70e9, 0x7e0ef8cb, 0x8132ab2c, 0x871562b0,
    0x8cbef0c1, 0x8ecd201c, 0x908e7524, 0x91a0fc4e, 0x955a009e, 0x98e4ae4a, 0x9a8b28ec, 0x9afab511,
    0x9e9deb18, 0xa04cf71a, 0xa3ef13cb, 0xa4852757, 0xa4ac35d8, 0xa51376fe, 0xa55d89f3, 0xa6fa42d0,
    0xaa7d6f45, 0xaab67ec3, 0xabd48ad2, 0xac6009a7, 0xae920e4b, 0xb1da6a30, 0xb52d60c8, 0xb746a6f5,
    0xb81f6fa5, 0xb8b141f9, 0xb9fdf6d9, 0xbb54b6b0, 0xbba2fe98, 0xbba74147, 0xbea27d5c, 0xbf0411ad,
    0xc0ce19b1, 0xc13896d5, 0xc547eb1b, 0xc722fb42, 0xd11d32e4, 0xd29889ad, 0xd6f43dda, 0xd8c4165b,
    0xde9f8517, 0xdfb0b161, 0xe030e66c, 0xe1fff1bb, 0xe421e466, 0xe7f62e6d, 0xe8511b08, 0xe8b82066,
    0xf97e9875, 0xf9dbb533, 0xfbf96c81, 0xff614eb3,
];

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
/// Version 6 had no FM, version 7 no output filter.
const STATE_MAGIC: &[u8; 8] = b"SMSMS\x00\x00\x08";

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
    pub ram: Vec<u8>,
    pub sram: Vec<u8>,
    rom: Vec<u8>,
    mapper: Mapper,
    banks: [u8; 3],
    ram_ctrl: u8,
    io_ctrl: u8,
    /// Master System memory control (port $3E): bit 6 disables the
    /// cartridge slot, bit 2 the I/O chip. $A8 is the value the BIOS leaves.
    mem_ctrl: u8,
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
    fn bank(&self, bank: u8, off: u16) -> u8 {
        let a = bank as usize * 0x4000 + (off as usize & 0x3fff);
        self.rom[a % self.rom.len()]
    }

    pub fn set_device(&mut self, p: usize, d: Device) {
        self.devices[p] = d;
        self.dev[p] = d.reset_state();
    }

    fn h_counter(&self) -> u8 {
        ((self.access % LINE_CYCLES * 171 / LINE_CYCLES) as u8).wrapping_add(0xf4)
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
                            self.h_latch = Some((gx >> 1) as u8);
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
        let rom = match (self.mapper, addr) {
            (_, 0x8000 | 0xa000) if self.tablet.is_some() => return self.tablet_read(addr),
            (_, 0xc000..) => return self.ram[addr as usize & (self.ram.len() - 1)],
            _ if self.mem_ctrl & 0x40 != 0 => return 0xff,
            (Mapper::None, _) => self.rom.get(addr as usize).copied().unwrap_or(0xff),
            (Mapper::Sega, ..0x400) => self.rom[addr as usize],
            (Mapper::Sega, 0x8000..) if self.ram_ctrl & 8 != 0 => {
                return self.sram
                    [((self.ram_ctrl as usize >> 2) & 1) * 0x4000 + (addr as usize & 0x3fff)];
            }
            _ => self.bank(self.banks[addr as usize >> 14], addr),
        };
        if self.rom_patches.is_empty() {
            return rom;
        }
        self.rom_patches
            .iter()
            .find(|&&(a, _, compare)| a == addr && compare.is_none_or(|c| c == rom))
            .map_or(rom, |&(_, data, _)| data)
    }

    fn write(&mut self, addr: u16, v: u8) {
        match (self.mapper, addr) {
            (_, 0x6000) if self.tablet.is_some() => self.tablet = Some(((v & 1) ^ 1, true)),
            (_, 0xc000..) => {
                let mask = self.ram.len() - 1;
                self.ram[addr as usize & mask] = v;
                if self.mapper == Mapper::Sega && addr >= 0xfffc {
                    match addr {
                        0xfffc => self.ram_ctrl = v,
                        _ => self.banks[(addr - 0xfffd) as usize] = v,
                    }
                }
            }
            (Mapper::Sega, 0x8000..) if self.ram_ctrl & 8 != 0 => {
                self.sram[((self.ram_ctrl as usize >> 2) & 1) * 0x4000 + (addr as usize & 0x3fff)] =
                    v
            }
            (Mapper::Codemasters, 0x0000 | 0x4000 | 0x8000) => self.banks[addr as usize >> 14] = v,
            _ => {}
        }
    }

    fn input(&mut self, port: u16) -> u8 {
        let port = port as u8;
        if self.model == Model::GameGear && port < 7 {
            return match port {
                0 => {
                    let start = self.buttons[0] & button::START != 0;
                    (!start as u8) << 7 | (!self.japan as u8) << 6
                }
                1..=5 => [0x7f, 0xff, 0x00, 0xff, 0x00][port as usize - 1],
                _ => 0xff,
            };
        }
        if self.model == Model::MasterSystem && port >= 0xc0 {
            if self.japan {
                if port == 0xf2 {
                    return self.audio_control & 3;
                }
                if !matches!(port, 0xc0 | 0xc1 | 0xdc | 0xdd) {
                    return 0xff;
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
        match port & 0xc1 {
            0x40 if self.access >= LINE_CYCLES => {
                let next = (self.line + 1) % self.vdp.total_lines();
                self.vdp.v_counter(next)
            }
            0x40 => self.vdp.v_counter(self.line),
            0x41 => self.h_latch.unwrap_or_else(|| self.h_counter()),
            0x80 => self.vdp.read_data(),
            0x81 => self.vdp.read_status(),
            0xc0 | 0xc1 if self.mem_ctrl & 4 != 0 => 0xff,
            0xc0 => self.pad_dc(),
            0xc1 => self.pad_dd(),
            _ => 0xff,
        }
    }

    fn output(&mut self, port: u16, v: u8) {
        let port = port as u8;
        if self.model == Model::GameGear && port < 7 {
            if port == 6 {
                self.audio_write = Some(AudioWrite::Stereo(v));
            }
            return;
        }
        if self.fm_enabled
            && port >= 0xc0
            && (if self.japan {
                (0xf0..=0xf2).contains(&port)
            } else {
                port & 4 == 0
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
            0x00 if self.model == Model::MasterSystem => self.mem_ctrl = v,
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
            0x40 | 0x41 => {
                self.audio_write = Some(AudioWrite::Psg(v));
                // SG-1000: the SN76489AN READY pin holds Z80 WAIT for 32 clocks.
                if self.model == Model::Sg1000 {
                    self.line_cycle += 32;
                }
            }
            0x80 => self.vdp.write_data(v),
            0x81 => self.vdp.write_ctrl(v),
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
    mix: (i32, i32, u32),
    pause: bool,
    fresh: bool,
    /// The AC-coupled output stage.
    pub hp: DcBlock,
    pub audio: Vec<i16>,
    pub frames: u64,
}

impl Sms {
    pub fn new(model: Model, rom: &[u8], pal: bool) -> Result<Self, &'static str> {
        Self::new_with(model, rom, pal, None)
    }

    /// `japan` forces a Japanese (`true`) or export (`false`) console instead
    /// of the one the header asks for.
    pub fn new_with(
        model: Model,
        rom: &[u8],
        pal: bool,
        japan: Option<bool>,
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
        let tablet = (model == Model::Sg1000 && crc32(rom) == 0xdd4a_661b).then_some(TABLET_RESET);
        // GPGX maps ROMs of 48 KiB or less without a mapper.
        let mapper = if rom.len() <= 0xc000 {
            Mapper::None
        } else if data.len() >= 0x10000 && word(0x7fe6) + word(0x7fe8) == 0x10000 {
            Mapper::Codemasters
        } else {
            Mapper::Sega
        };
        // Like GPGX, a missing header or a Japanese region code means a
        // Japanese console.
        let header = [0x1ff0, 0x3ff0, 0x7ff0]
            .into_iter()
            .find(|&o| o < rom.len() && data.get(o..o + 8) == Some(b"TMR SEGA"));
        let japan = japan.unwrap_or(
            model == Model::Sg1000 || header.is_none_or(|o| matches!(data[o + 15] >> 4, 3 | 5)),
        );
        let fm_auto = model == Model::MasterSystem
            && ((japan && !pal) || FM_CARTS.binary_search(&crc32(rom)).is_ok());
        let kind = match model {
            Model::Sg1000 => Kind::Tms,
            Model::MasterSystem => Kind::Sms,
            Model::GameGear => Kind::Gg,
        };
        let mut sms = Self {
            z80: Z80::new(),
            hw: Hw {
                model,
                // SG-1000: 1 KiB mirrored through $C000-$FFFF, as GPGX exposes to RA.
                ram: vec![
                    0;
                    if model == Model::Sg1000 {
                        0x400
                    } else {
                        0x2000
                    }
                ],
                sram: vec![0; if model == Model::Sg1000 { 0 } else { 0x8000 }],
                rom: data,
                mapper,
                banks: [0, 1, 2],
                ram_ctrl: 0,
                io_ctrl: 0xff,
                mem_ctrl: 0xa8,
                japan,
                vdp: Vdp::new(kind, pal),
                psg: Psg::new(),
                fm: Ym2413::default(),
                fm_auto,
                fm_enabled: fm_auto,
                audio_control: 0,
                fm_cycles: 0,
                fm_sample: 0,
                buttons: [0; 2],
                devices: [Device::Pad; 2],
                analog: [(128, 128); 2],
                gun_xy: [(-1000, -1000); 2],
                tap_pads: [0; 8],
                dev: [(0x40, 0); 2],
                phaser: 0,
                h_latch: None,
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
            mix: (0, 0, 0),
            pause: false,
            fresh: true,
            hp: DcBlock::new(0),
            audio: Vec::new(),
            frames: 0,
        };
        sms.reset();
        // GPGX powers the Z80 on with every register pair cleared.
        (sms.z80.a, sms.z80.f) = (0, 0);
        if model == Model::MasterSystem {
            // Japanese RAM powers up with $F0, which some Korean games rely on.
            if japan {
                sms.hw.ram.fill(0xf0);
            }
            // Without a BIOS, mirror the port $3E value the BIOS leaves at $C000.
            sms.hw.ram[0] = 0xa8;
        }
        Ok(sms)
    }

    pub fn reset(&mut self) {
        self.z80.reset();
        self.z80.sp = 0xdff0;
        let h = &mut self.hw;
        h.banks = [0, 1, 2];
        h.ram_ctrl = 0;
        h.io_ctrl = 0xff;
        h.mem_ctrl = 0xa8;
        (h.dev, h.phaser, h.h_latch) = (h.devices.map(Device::reset_state), 0, None);
        if h.tablet.is_some() {
            (h.tablet, h.analog[0]) = (Some(TABLET_RESET), (128, 128));
        }
        let sprite_limit = h.vdp.sprite_limit;
        h.vdp = Vdp::new(h.vdp.kind, self.pal);
        h.vdp.sprite_limit = sprite_limit;
        // The PSG's first tick falls at time 0 (`Psg::new`).
        self.psg_acc = 16;
        self.mix = (0, 0, 0);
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
        self.fresh = true;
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
        for line in (active..total).chain(0..active) {
            self.hw.line = line;
            let was = self.hw.vdp.irq();
            let hint = self.hw.vdp.start_line(line, self.fresh);
            if line == total - 1 {
                self.hw.vdp.parse_sprites(-1);
                // Start/Pause is the console Pause button (NMI) except on
                // Game Gear; GPGX samples it at the start of the last line.
                let pause = self.hw.buttons[0] & button::START != 0;
                if pause && !self.pause && self.hw.model != Model::GameGear {
                    self.z80.nmi();
                }
                self.pause = pause;
            }
            // GPGX draws each line at its start.
            if line < active {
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
                        self.clock_audio(c - at + wait);
                    }
                    None => self.clock_audio(c + wait),
                }
            }
            self.debt = self.hw.line_cycle - LINE_CYCLES;
        }
        self.fresh = false;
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

    fn clock_audio(&mut self, cycles: u32) {
        self.psg_acc += cycles;
        while self.psg_acc >= 16 {
            self.psg_acc -= 16;
            self.hw.psg.tick();
            let h = &mut self.hw;
            let (mut l, mut r) = h.psg.output();
            if h.fm_enabled {
                h.fm_cycles += 16;
                if h.fm_cycles >= 72 {
                    h.fm_cycles -= 72;
                    h.fm_sample = h.fm.clock();
                }
                if h.japan && h.audio_control.wrapping_add(1) & 2 != 0 {
                    (l, r) = (0, 0);
                }
                if h.audio_control & 1 != 0 {
                    l += h.fm_sample;
                    r += h.fm_sample;
                }
            }
            self.mix = (self.mix.0 + l, self.mix.1 + r, self.mix.2 + 1);
            if self.mix.2 == SAMPLE_CYCLES / 16 {
                // GPGX's level, measured: 4,200 per PSG channel at full volume;
                // the YM2413 keeps its level relative to the PSG.
                let n = self.mix.2 as i32;
                let (l, r) = self
                    .hp
                    .output(psg::to_mix(self.mix.0 / n), psg::to_mix(self.mix.1 / n));
                self.audio.push(l);
                self.audio.push(r);
                self.mix = (0, 0, 0);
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
        for v in [self.debt, self.psg_acc, self.mix.2] {
            w.u32(v);
        }
        w.i32(self.mix.0);
        w.i32(self.mix.1);
        w.bool(self.pause);
        w.bool(self.fresh);
        w.u64(self.frames);
        w.u8(h.audio_control);
        w.u8(h.fm_cycles);
        w.i32(h.fm_sample);
        h.fm.save(&mut w);
        self.hp.save(&mut w);
        w.buf
    }

    /// Restore a state; RAM allocations keep their addresses for frontends.
    pub fn load_state(&mut self, data: &[u8]) -> bool {
        let version = match data.get(..8) {
            Some(m) if m[..7] == STATE_MAGIC[..7] => m[7],
            _ => return false,
        };
        if !(6..=8).contains(&version) {
            return false;
        }
        let legacy = version == 6;
        let mut r = StateReader::new(&data[8..]);
        let mut next = self.clone();
        next.z80.load(&mut r);
        let h = &mut next.hw;
        r.bytes_into(&mut h.ram);
        r.bytes_into(&mut h.sram);
        r.bytes_into(&mut h.banks);
        h.ram_ctrl = r.u8();
        h.io_ctrl = r.u8();
        h.mem_ctrl = r.u8();
        let mut b = [0; 7];
        r.bytes_into(&mut b);
        h.dev = [(b[0], b[1] % 3), (b[2], b[3])];
        h.phaser = b[4] & 1;
        h.h_latch = (b[6] != 0).then_some(b[5]);
        let mut t = [0; 2];
        r.bytes_into(&mut t);
        if h.tablet.is_some() {
            h.tablet = Some((t[0] & 1, t[1] != 0));
        }
        h.vdp.load(&mut r);
        h.psg.load(&mut r);
        next.debt = r.u32();
        next.psg_acc = r.u32();
        next.mix.2 = r.u32();
        next.mix.0 = r.i32();
        next.mix.1 = r.i32();
        next.pause = r.bool();
        next.fresh = r.bool();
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
        if r.bad
            || !r.at_end()
            || next.debt > 313 * LINE_CYCLES
            || next.psg_acc > 16
            || next.mix.2 >= SAMPLE_CYCLES / 16
        {
            return false;
        }
        self.hw.ram.copy_from_slice(&next.hw.ram);
        self.hw.sram.copy_from_slice(&next.hw.sram);
        next.hw.ram = std::mem::take(&mut self.hw.ram);
        next.hw.sram = std::mem::take(&mut self.hw.sram);
        next.audio = std::mem::take(&mut self.audio);
        *self = next;
        true
    }
}
