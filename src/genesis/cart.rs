//! Genesis cartridge: header, region, SRAM, I2C serial EEPROM (24Cxx), J-Cart,
//! the Sega SSF2 bank mapper, Pier Solar's board and the boards of the
//! cartridge database.

mod db;
mod spi;

use super::io::button;
use crate::state::{StateReader, StateWriter};
use db::{Read, Write};

/// A database board's answer to a read: its handler's value (GPGX handlers
/// return 32 bits; a byte read keeps the low byte, or at $A130xx the byte the
/// address selects), or the open bus the handler falls back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardRead {
    Data(u32),
    /// GPGX `m68k_read_bus_8`: the prefetch byte at PC | (address & 1).
    Bus8,
    /// GPGX `m68k_read_bus_16`: the prefetch word.
    Bus16,
}

/// $000000-$3FFFFF as a database board's mapper shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Remap {
    /// The default mapping, with the SSF2 and multi-game mappers.
    Off,
    /// Realtec after reset: the 8 KiB boot ROM at $7E000, mirrored.
    RealtecBoot,
    /// Realtec with ROM access enabled: bank n shows 64 KiB bank
    /// `(n & 7 & !size) | (bank & size)`.
    Realtec { size: u8, bank: u8 },
    /// $000000-$0FFFFF from 32 KiB banks `v` and `v | 1`, ORed into each
    /// 64 KiB bank's own address (GPGX `mapper_32k_w`).
    K32(u8),
    /// 64 KiB bank `v` throughout $000000-$0FFFFF (GPGX `mapper_64k_w`).
    K64(u8),
    /// Radica: bank n shows 64 KiB bank `n | index`; with `sram`,
    /// $200000-$3FFFFF is SRAM instead.
    Radica { index: u8, sram: bool },
    /// Quackshot REV A's 512 KiB ROM: VA20 drives ROM A18 and VA18, VA19
    /// and VA21 are not connected, so each 256 KiB half repeats through its
    /// 1 MiB (GPGX `md_cart_init`).
    Quackshot,
}

impl Remap {
    fn encode(self) -> [u8; 3] {
        match self {
            Self::Off => [0, 0, 0],
            Self::RealtecBoot => [1, 0, 0],
            Self::Realtec { size, bank } => [2, size, bank],
            Self::K32(v) => [3, v, 0],
            Self::K64(v) => [4, v, 0],
            Self::Radica { index, sram } => [5, index, sram as u8],
            Self::Quackshot => [6, 0, 0],
        }
    }

    fn decode([tag, x, y]: [u8; 3]) -> Self {
        match tag {
            1 => Self::RealtecBoot,
            2 => Self::Realtec {
                size: x & 6,
                bank: y & 6,
            },
            3 => Self::K32(x & 0x3f),
            4 => Self::K64(x & 15),
            5 => Self::Radica {
                index: x & 0x3f,
                sram: y != 0,
            },
            6 => Self::Quackshot,
            _ => Self::Off,
        }
    }
}

/// Regions a cartridge header lists. With none listed the console is American.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Regions {
    pub japan: bool,
    pub japan_pal: bool,
    pub usa: bool,
    pub europe: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EepromSpec {
    address_bits: u8,
    size_mask: u16,
    pagewrite_mask: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EepromKind {
    X24C01,
    X24C02,
    C24C02,
    C24C04,
    C24C08,
    C24C16,
    C24C65,
}

impl EepromKind {
    const fn spec(self) -> EepromSpec {
        match self {
            Self::X24C01 => EepromSpec {
                address_bits: 7,
                size_mask: 0x007f,
                pagewrite_mask: 0x0003,
            },
            Self::X24C02 => EepromSpec {
                address_bits: 8,
                size_mask: 0x00ff,
                pagewrite_mask: 0x0003,
            },
            Self::C24C02 => EepromSpec {
                address_bits: 8,
                size_mask: 0x00ff,
                pagewrite_mask: 0x0007,
            },
            Self::C24C04 => EepromSpec {
                address_bits: 8,
                size_mask: 0x01ff,
                pagewrite_mask: 0x000f,
            },
            Self::C24C08 => EepromSpec {
                address_bits: 8,
                size_mask: 0x03ff,
                pagewrite_mask: 0x000f,
            },
            Self::C24C16 => EepromSpec {
                address_bits: 8,
                size_mask: 0x07ff,
                pagewrite_mask: 0x000f,
            },
            Self::C24C65 => EepromSpec {
                address_bits: 16,
                size_mask: 0x1fff,
                pagewrite_mask: 0x003f,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum I2cState {
    StandBy = 0,
    WaitStop = 1,
    GetDeviceAddr = 2,
    GetWordAddr7 = 3,
    GetWordAddrHigh = 4,
    GetWordAddrLow = 5,
    WriteData = 6,
    ReadData = 7,
}

impl I2cState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::WaitStop,
            2 => Self::GetDeviceAddr,
            3 => Self::GetWordAddr7,
            4 => Self::GetWordAddrHigh,
            5 => Self::GetWordAddrLow,
            6 => Self::WriteData,
            7 => Self::ReadData,
            _ => Self::StandBy,
        }
    }
}

/// Serial I2C EEPROM (X24C01..24C65) state machine backed by cartridge `sram`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EepromI2c {
    sda: u8,
    scl: u8,
    old_sda: u8,
    old_scl: u8,
    cycles: u8,
    rw: bool,
    device_addr: u16,
    word_addr: u16,
    buffer: u8,
    state: I2cState,
    spec: EepromSpec,
    scl_in_bit: u8,
    sda_in_bit: u8,
    sda_out_bit: u8,
}

impl EepromI2c {
    fn new(kind: EepromKind, scl_in_bit: u8, sda_in_bit: u8, sda_out_bit: u8) -> Self {
        Self {
            sda: 1,
            scl: 1,
            old_sda: 1,
            old_scl: 1,
            cycles: 0,
            rw: false,
            device_addr: 0,
            word_addr: 0,
            buffer: 0,
            state: I2cState::StandBy,
            spec: kind.spec(),
            scl_in_bit,
            sda_in_bit,
            sda_out_bit,
        }
    }

    fn reset(&mut self) {
        self.sda = 1;
        self.scl = 1;
        self.old_sda = 1;
        self.old_scl = 1;
        self.cycles = 0;
        self.rw = false;
        self.device_addr = 0;
        self.word_addr = 0;
        self.buffer = 0;
        self.state = I2cState::StandBy;
    }

    fn detect_start(&mut self) {
        if self.old_scl != 0 && self.scl != 0 && self.old_sda != 0 && self.sda == 0 {
            self.cycles = 0;
            if self.spec.address_bits == 7 {
                self.word_addr = 0;
                self.state = I2cState::GetWordAddr7;
            } else {
                self.device_addr = 0;
                self.state = I2cState::GetDeviceAddr;
            }
        }
    }

    fn detect_stop(&mut self) {
        if self.old_scl != 0 && self.scl != 0 && self.old_sda == 0 && self.sda != 0 {
            self.state = I2cState::StandBy;
        }
    }

    fn update(&mut self, sram: &mut [u8]) {
        let scl_fall = self.old_scl != 0 && self.scl == 0;
        let scl_rise = self.old_scl == 0 && self.scl != 0;
        match self.state {
            I2cState::StandBy => self.detect_start(),
            I2cState::WaitStop => self.detect_stop(),
            I2cState::GetWordAddr7 => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.cycles = 1;
                        self.state = if self.rw {
                            I2cState::ReadData
                        } else {
                            I2cState::WriteData
                        };
                        self.buffer = 0;
                    }
                } else if scl_rise {
                    if self.cycles > 0 && self.cycles < 8 {
                        self.word_addr |= (self.sda as u16) << (7 - self.cycles);
                    } else if self.cycles == 8 {
                        self.rw = self.sda != 0;
                    }
                }
            }
            I2cState::GetDeviceAddr => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.device_addr = (self.device_addr as u32)
                            .wrapping_shl(self.spec.address_bits as u32)
                            as u16;
                        self.cycles = 1;
                        if self.rw {
                            self.state = I2cState::ReadData;
                        } else {
                            self.word_addr = 0;
                            self.state = if self.spec.address_bits == 16 {
                                I2cState::GetWordAddrHigh
                            } else {
                                I2cState::GetWordAddrLow
                            };
                        }
                    }
                } else if scl_rise {
                    if self.cycles > 4 && self.cycles < 8 {
                        self.device_addr |= (self.sda as u16) << (7 - self.cycles);
                    } else if self.cycles == 8 {
                        self.rw = self.sda != 0;
                    }
                }
            }
            I2cState::GetWordAddrHigh => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.cycles = 1;
                        self.state = I2cState::GetWordAddrLow;
                    }
                } else if scl_rise && self.cycles > 0 && self.cycles < 9 {
                    let shift = 16 - self.cycles;
                    if (self.spec.size_mask as u32) < (1u32 << shift) {
                        self.device_addr >>= 1;
                    } else {
                        self.word_addr |= (self.sda as u16) << shift;
                    }
                }
            }
            I2cState::GetWordAddrLow => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.cycles = 1;
                        self.state = I2cState::WriteData;
                        self.buffer = 0;
                    }
                } else if scl_rise && self.cycles > 0 && self.cycles < 9 {
                    let shift = 8 - self.cycles;
                    if (self.spec.size_mask as u32) < (1u32 << shift) {
                        self.device_addr >>= 1;
                    } else {
                        self.word_addr |= (self.sda as u16) << shift;
                    }
                }
            }
            I2cState::ReadData => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.cycles = 1;
                    }
                } else if scl_rise && self.cycles == 9 {
                    if self.sda != 0 {
                        self.state = I2cState::WaitStop;
                    } else {
                        self.word_addr = self.word_addr.wrapping_add(1) & self.spec.size_mask;
                    }
                }
            }
            I2cState::WriteData => {
                self.detect_start();
                self.detect_stop();
                if scl_fall {
                    if self.cycles < 9 {
                        self.cycles += 1;
                    } else {
                        self.cycles = 1;
                    }
                } else if scl_rise {
                    if self.cycles > 0 && self.cycles < 9 {
                        self.buffer |= self.sda << (8 - self.cycles);
                    } else if self.cycles == 9 {
                        let idx = (self.device_addr | self.word_addr) as usize & (sram.len() - 1);
                        sram[idx] = self.buffer;
                        self.buffer = 0;
                        let pm = self.spec.pagewrite_mask;
                        self.word_addr = (self.word_addr & !pm) | ((self.word_addr + 1) & pm);
                    }
                }
            }
        }
        self.old_scl = self.scl;
        self.old_sda = self.sda;
    }

    fn output(&self, sram: &[u8]) -> u8 {
        if self.state == I2cState::ReadData {
            if self.cycles > 0 && self.cycles < 9 {
                let idx = (self.device_addr | self.word_addr) as usize & (sram.len() - 1);
                return (sram[idx] >> (8 - self.cycles)) & 1;
            }
        } else if self.cycles == 9 {
            return 0;
        }
        self.sda
    }

    fn write_pins(&mut self, data: u16, sram: &mut [u8]) {
        self.sda = ((data >> self.sda_in_bit) & 1) as u8;
        self.scl = ((data >> self.scl_in_bit) & 1) as u8;
        self.update(sram);
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.sda, self.scl, self.old_sda, self.old_scl, self.cycles] {
            w.u8(v);
        }
        w.bool(self.rw);
        w.u16(self.device_addr);
        w.u16(self.word_addr);
        w.u8(self.buffer);
        w.u8(self.state as u8);
    }

    fn load(&mut self, r: &mut StateReader) {
        self.sda = r.u8() & 1;
        self.scl = r.u8() & 1;
        self.old_sda = r.u8() & 1;
        self.old_scl = r.u8() & 1;
        self.cycles = r.u8().min(9);
        self.rw = r.bool();
        self.device_addr = r.u16();
        self.word_addr = r.u16();
        self.buffer = r.u8();
        self.state = I2cState::from_u8(r.u8());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Board {
    Standard,
    Ea,
    Sega,
    Acclaim16M,
    Acclaim32M,
    Codemasters { has_jcart: bool },
}

#[derive(Clone, Copy, Debug)]
struct BoardEntry {
    id: &'static [u8],
    sp: u32,
    chk: u16,
    board: Board,
    eeprom: Option<EepromKind>,
}

/// Cartridge hardware table for I2C EEPROM and Codemasters J-Cart boards.
const I2C_DB: &[BoardEntry] = &[
    BoardEntry {
        id: b"T-50176",
        sp: 0,
        chk: 0,
        board: Board::Ea,
        eeprom: Some(EepromKind::X24C01),
    }, // Rings of Power
    BoardEntry {
        id: b"T-50396",
        sp: 0,
        chk: 0,
        board: Board::Ea,
        eeprom: Some(EepromKind::X24C01),
    }, // NHLPA Hockey 93
    BoardEntry {
        id: b"T-50446",
        sp: 0,
        chk: 0,
        board: Board::Ea,
        eeprom: Some(EepromKind::X24C01),
    }, // John Madden Football 93
    BoardEntry {
        id: b"T-50516",
        sp: 0,
        chk: 0,
        board: Board::Ea,
        eeprom: Some(EepromKind::X24C01),
    }, // John Madden Football 93 (Championship Ed.)
    BoardEntry {
        id: b"T-50606",
        sp: 0,
        chk: 0,
        board: Board::Ea,
        eeprom: Some(EepromKind::X24C01),
    }, // Bill Walsh College Football
    BoardEntry {
        id: b" T-12046",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Mega Man - The Wily Wars
    BoardEntry {
        id: b" T-12053",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Rockman Mega World
    BoardEntry {
        id: b"MK-1215",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Evander Holyfield's Real Deal Boxing
    BoardEntry {
        id: b"MK-1228",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Greatest Heavyweights of the Ring (U)(E)
    BoardEntry {
        id: b"G-5538",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Greatest Heavyweights of the Ring (J)
    BoardEntry {
        id: b"PR-1993",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Greatest Heavyweights (Prototype)
    BoardEntry {
        id: b" G-4060",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Wonder Boy in Monster World
    BoardEntry {
        id: b"00001211",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Sports Talk Baseball
    BoardEntry {
        id: b"00004076",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Honoo no Toukyuuji Dodge Danpei
    BoardEntry {
        id: b"G-4524",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Ninja Burai Densetsu
    BoardEntry {
        id: b"00054503",
        sp: 0,
        chk: 0,
        board: Board::Sega,
        eeprom: Some(EepromKind::X24C01),
    }, // Game Toshokan
    BoardEntry {
        id: b"T-81033",
        sp: 0,
        chk: 0,
        board: Board::Acclaim16M,
        eeprom: Some(EepromKind::X24C02),
    }, // NBA Jam (J)
    BoardEntry {
        id: b"T-081326",
        sp: 0,
        chk: 0,
        board: Board::Acclaim16M,
        eeprom: Some(EepromKind::X24C02),
    }, // NBA Jam (UE)
    BoardEntry {
        id: b"T-081276",
        sp: 0,
        chk: 0,
        board: Board::Acclaim32M,
        eeprom: Some(EepromKind::C24C02),
    }, // NFL Quarterback Club
    BoardEntry {
        id: b"T-81406",
        sp: 0,
        chk: 0,
        board: Board::Acclaim32M,
        eeprom: Some(EepromKind::C24C04),
    }, // NBA Jam TE / Blockbuster Competition 2
    BoardEntry {
        id: b"T-081586",
        sp: 0,
        chk: 0,
        board: Board::Acclaim32M,
        eeprom: Some(EepromKind::C24C16),
    }, // NFL Quarterback Club '96
    BoardEntry {
        id: b"T-81476",
        sp: 0,
        chk: 0,
        board: Board::Acclaim32M,
        eeprom: Some(EepromKind::C24C65),
    }, // Frank Thomas Big Hurt Baseball
    BoardEntry {
        id: b"T-81576",
        sp: 0,
        chk: 0,
        board: Board::Acclaim32M,
        eeprom: Some(EepromKind::C24C65),
    }, // College Slam
    BoardEntry {
        id: b"T-120106",
        sp: 0,
        chk: 0,
        board: Board::Codemasters { has_jcart: false },
        eeprom: Some(EepromKind::C24C08),
    }, // Brian Lara Cricket
    BoardEntry {
        id: b"00000000",
        sp: 0x444e_4c44,
        chk: 0x168b,
        board: Board::Codemasters { has_jcart: true },
        eeprom: Some(EepromKind::C24C08),
    }, // Micro Machines Military
    BoardEntry {
        id: b"00000000",
        sp: 0x444e_4c44,
        chk: 0x165e,
        board: Board::Codemasters { has_jcart: true },
        eeprom: Some(EepromKind::C24C16),
    }, // Micro Machines Turbo Tournament 96
    BoardEntry {
        id: b"T-120096",
        sp: 0,
        chk: 0,
        board: Board::Codemasters { has_jcart: true },
        eeprom: Some(EepromKind::C24C16),
    }, // Micro Machines 2 - Turbo Tournament
    BoardEntry {
        id: b"T-120146",
        sp: 0,
        chk: 0,
        board: Board::Codemasters { has_jcart: false },
        eeprom: Some(EepromKind::C24C65),
    }, // Brian Lara Cricket 96 / Shane Warne Cricket
    BoardEntry {
        id: b"00000000",
        sp: 0xffff_fffc,
        chk: 0x168b,
        board: Board::Codemasters { has_jcart: true },
        eeprom: None,
    }, // Super Skidmarks
    BoardEntry {
        id: b"00000000",
        sp: 0xffff_fffc,
        chk: 0x165e,
        board: Board::Codemasters { has_jcart: true },
        eeprom: None,
    }, // Pete Sampras Tennis (J-Cart / Prototype)
    BoardEntry {
        id: b"T-120066",
        sp: 0,
        chk: 0,
        board: Board::Codemasters { has_jcart: true },
        eeprom: None,
    }, // Pete Sampras Tennis
    BoardEntry {
        id: b"T-123456",
        sp: 0,
        chk: 0,
        board: Board::Codemasters { has_jcart: true },
        eeprom: None,
    }, // Pete Sampras Tennis 96
    BoardEntry {
        id: b"XXXXXXXX",
        sp: 0,
        chk: 0xdf39,
        board: Board::Codemasters { has_jcart: true },
        eeprom: None,
    }, // Pete Sampras Tennis 96 (Prototype) / Super Skidmarks
];

/// A database board's registers and the mapping at power-on.
fn board_power_on(db: Option<&db::Entry>, rom: &[u8]) -> ([u8; 4], Remap) {
    match db {
        Some(e) if e.realtec => (e.regs, Remap::RealtecBoot),
        Some(e) => (e.regs, Remap::Off),
        None if is_quackshot_rev_a(rom) => ([0; 4], Remap::Quackshot),
        None => ([0; 4], Remap::Off),
    }
}

/// The original 512 KiB dump of Quackshot REV A.
fn is_quackshot_rev_a(rom: &[u8]) -> bool {
    rom.len() == 0x8_0000
        && contains_bytes(&rom[0x180..0x18e], b"00004054-01")
        && rom[0x18e..0x190] == [0xa4, 0xb3]
}

/// Whether the ROM is bank-switched at power-on, and its 512 KiB banks: the
/// SSF2 header, Pier Solar's board, or a 3 MiB Triple Play dump, whose upper
/// 1 MiB the board shows at $300000 (GPGX checks for $FF at $200000, as in
/// 4 MiB dumps). A bank-switched ROM shows nothing past $3FFFFF.
fn power_on_banks(rom: &[u8], sram_over_rom: bool) -> (bool, [u8; 8]) {
    if sram_over_rom && rom.get(0x20_0000).is_some_and(|&b| b != 0xff) {
        (true, [0, 1, 2, 3, 4, 5, 4, 5])
    } else {
        (
            rom.get(0x100..0x108) == Some(b"SEGA SSF") || is_t5740(rom),
            [0, 1, 2, 3, 4, 5, 6, 7],
        )
    }
}

/// Pier Solar's board, by its product code (GPGX's test).
fn is_t5740(rom: &[u8]) -> bool {
    rom.get(0x180..0x18e)
        .is_some_and(|product| contains_bytes(product, b"T-5740"))
}

#[derive(Clone, Debug)]
pub struct Cart {
    pub rom: Vec<u8>,
    rom_mask: usize,
    pub sram: Vec<u8>,
    pub sram_start: u32,
    pub sram_end: u32,
    pub sram_enabled: bool,
    pub sram_write_protect: bool,
    pub has_sram: bool,
    /// The last address the board decodes as SRAM (mirrored every 64 KiB).
    sram_map_end: u32,
    /// Triple Play's board maps SRAM over the ROM from power-on.
    sram_over_rom: bool,
    board: Board,
    eeprom: Option<EepromI2c>,
    acclaim_eeprom_mapped: bool,
    jcart_th: bool,
    banked: bool,
    banks: [u8; 8],
    /// The 64 KiB page shown at $000000 by the multi-game mapper; page n of
    /// $000000-$3FFFFF shows page `(page + n) & 63`.
    page: u8,
    /// The cartridge database's board for this ROM, and its registers.
    db: Option<&'static db::Entry>,
    regs: [u8; 4],
    /// The 64 KiB banks below $800000 whose reads and writes the board's
    /// handlers take.
    read_banks: u128,
    write_banks: u128,
    remap: Remap,
    /// Sega Net: the ROM takes writes (`mapper_seganet_w`).
    rom_writable: bool,
    /// Pier Solar's SPI EEPROM, present on its T-5740 board only.
    spi: Option<spi::EepromSpi>,
    pub regions: Regions,
    /// The version number of the console that the program needs.
    pub console_version: u8,
    /// For each 64 KiB page of $000000-$3FFFFF, the ROM offset of its
    /// first byte when every read in the page is a plain ROM read through
    /// a linear mapping, else [`SLOW`]: the 68000's fast path
    /// ([`Cart::fast_read16`], which leaves reads past the ROM's end to the
    /// full decode). Rebuilt by [`Cart::refresh_fast`] after anything that
    /// can change the mapping.
    fast: [u32; 64],
    /// Addresses below this exclusive page boundary map into the ROM
    /// unchanged. Reads still check the length, including short last pages.
    linear_end: u32,
    /// Pages a device decodes before the cartridge (the SVP's DRAM, a
    /// Mega-CD's boot ROM): never fast.
    no_fast: u64,
}

/// A [`Cart`] fast-path entry for a page whose reads take the full path.
const SLOW: u32 = u32::MAX;

/// Where Datel's two Pro Action Replays have 64 KiB of RAM: above the 4 MiB of
/// the game that they are plugged under, at $420000 or $600000. No other
/// cartridge starts with its stack there: a few have such an address, but with
/// a top byte that is not 0. (GPGX crashes when it loads an Action Replay.)
const ACTION_REPLAY_RAM: std::ops::Range<u32> = 0x40_0000..0x80_0000;

impl Cart {
    pub fn new(data: &[u8]) -> Result<Self, String> {
        let mut rom = strip_copier_header(data);
        if rom.len() < 0x200 {
            return Err("ROM smaller than the 512-byte vector table and header".into());
        }
        if rom.len() > 0xa0_0000 {
            return Err("ROM larger than 10 MiB".into());
        }
        // An odd-size file (a hack) ends on a high byte; its low byte reads 0,
        // as the hacks' checksum tools assume (Sonic Remix boots instead of
        // showing its checksum error).
        let odd = rom.len() % 2 == 1;
        if odd {
            rom.push(0);
        }
        let db = db::find(&rom);
        // GPGX byte-swaps after its database lookup and then pads with $FF,
        // which overwrites the last byte and leaves 0 after it.
        if cfg!(feature = "gpgx-parity") && odd {
            let n = rom.len();
            rom[n - 2] = 0xff;
        }
        let sums = sums(&rom);
        let mut console_version = 0;
        if !cfg!(feature = "gpgx-parity") {
            if let Some((_, field)) = REGION_FIELDS.iter().find(|(of, _)| *of == sums) {
                rom[0x1f0..0x1f4].copy_from_slice(*field);
            }
            console_version = u8::from(sums == NEEDS_VERSION_1);
            if STALE_CHECKSUMS.contains(&sums) {
                rom[0x18e..0x190].copy_from_slice(&sums.1.to_be_bytes());
            }
        }
        let be32 = |a: usize| u32::from_be_bytes([rom[a], rom[a + 1], rom[a + 2], rom[a + 3]]);
        let product = &rom[0x180..0x18e];
        let intl = &rom[0x150..0x180];
        let sp = be32(0);
        let checksum = sums.0;

        let (mut start, mut end, mut has_sram) = (0x20_0000u32, 0x20_ffffu32, false);
        let ra_detected = &rom[0x1b0..0x1b2] == b"RA";
        let (mut raw_start, mut raw_end) = (0u32, 0u32);
        if ra_detected {
            raw_start = be32(0x1b4) & 0xff_ffff;
            raw_end = be32(0x1b8) & 0xff_ffff;
            if contains_bytes(product, b"T-26013") {
                // Psy-O-Blade has an invalid SRAM header.
                (raw_start, raw_end) = (0x20_0001, 0x20_3fff);
            }
            if raw_start == 0xff_0000 {
                // Header names internal work RAM as external RAM; leave disabled.
                has_sram = false;
            } else {
                let (s, e) = if raw_start >= 0x80_0000 {
                    (0x20_0000, 0x20_ffff)
                } else if raw_start > raw_end || raw_end - raw_start >= 0x10000 {
                    (raw_start, raw_start.saturating_add(0xffff))
                } else {
                    (raw_start, raw_end)
                };
                start = s & 0xff_fffe;
                end = e | 1;
                has_sram = true;
            }
        } else if contains_bytes(product, b"T-50086") || contains_bytes(product, b"T-50286") {
            // PGA Tour Golf / Buck Rogers - Countdown to Doomsday.
            (start, end, has_sram) = (0x20_0000, 0x20_3fff, true);
        } else if contains_bytes(product, b"ACLD007") {
            // Winter Challenge.
            (start, end, has_sram) = (0x20_0000, 0x20_0fff, true);
        } else if contains_bytes(intl, b"SONIC & KNUCKLES") && rom.len() == 0x40_0000 {
            // Combined Sonic 3 & Knuckles ROM exposes Sonic 3's FRAM.
            (start, end, has_sram) = (0x20_0000, 0x20_3fff, true);
        } else if contains_bytes(product, b"T-113016")
            || contains_bytes(intl, b"SONIC THE HEDGEHOG 2")
        {
            // Pugsy (copy protection writes outside ROM) and Sonic 2 have no backup RAM.
            has_sram = false;
        } else if ACTION_REPLAY_RAM.contains(&sp) {
            (start, end, has_sram) = (sp & 0xff_0000, sp | 0xffff, true);
        } else if rom.len() <= 0x20_0000 {
            // Undeclared backup RAM still works on hardware with such boards.
            has_sram = true;
        }

        // Detect I2C EEPROM and Codemasters J-Cart boards (GPGX `eeprom_i2c_init`).
        let mut board = Board::Standard;
        let mut eeprom_kind = None;
        for entry in I2C_DB.iter().rev() {
            if contains_bytes(product, entry.id) {
                if entry.id[0] == b' ' && ra_detected && raw_end.saturating_sub(raw_start) > 2 {
                    break;
                }
                if (entry.chk == 0 || entry.chk == checksum) && (entry.sp == 0 || entry.sp == sp) {
                    board = entry.board;
                    eeprom_kind = entry.eeprom;
                    break;
                }
            }
        }
        if eeprom_kind.is_none()
            && board == Board::Standard
            && ra_detected
            && (rom[0x1b2] == 0xe8 || raw_end.saturating_sub(raw_start) < 2)
        {
            board = Board::Sega;
            eeprom_kind = Some(EepromKind::X24C01);
        }

        let eeprom = eeprom_kind.map(|kind| match board {
            Board::Ea => EepromI2c::new(kind, 6, 7, 7),
            Board::Sega => EepromI2c::new(kind, 1, 0, 0),
            Board::Acclaim16M => EepromI2c::new(kind, 1, 0, 1),
            Board::Acclaim32M => EepromI2c::new(kind, 0, 0, 0),
            Board::Codemasters { .. } => EepromI2c::new(kind, 1, 0, 7),
            Board::Standard => EepromI2c::new(kind, 1, 0, 0),
        });
        // Pier Solar's T-5740 board: three 512 KiB bank registers and an SPI
        // EEPROM, which is the save (GPGX `md_cart_init`).
        let spi = is_t5740(&rom).then(spi::EepromSpi::default);
        if eeprom.is_some() || spi.is_some() {
            has_sram = true;
        }

        // Boards that decode SRAM past the header's range (GPGX `md_cart_init`):
        // Barkley Shut Up and Jam 2 mirrors it through the upper 2 MiB, Triple
        // Play 96 and Triple Play Gold through $200000-$2FFFFF, over the 4 MiB
        // dumps' copy of it. A 3 MiB dump's upper 1 MiB then sits at $300000.
        let sram_over_rom =
            contains_bytes(product, b"T-172026") || contains_bytes(product, b"T-172116");
        // The Radica board with 128 KiB banks maps 8 KiB of SRAM through the
        // upper 2 MiB when it switches banks (GPGX `mapper_128k_radica_r`).
        let radica_sram = db.is_some_and(|e| e.time_r == Some(Read::Radica128k));
        if radica_sram {
            (start, end, has_sram) = (0x20_0000, 0x20_1fff, true);
        }
        let barkley = contains_bytes(product, b"T-119186") && start >= rom.len() as u32;
        let sram_map_end = if sram_over_rom {
            0x2f_ffff
        } else if barkley || radica_sram {
            0x3f_ffff
        } else {
            end | 0xffff
        };
        let (banked, banks) = power_on_banks(&rom, sram_over_rom);
        let regions = detect_regions(&rom, sums);
        let size = if spi.is_some() {
            spi::SIZE
        } else {
            ((end - start + 1) as usize)
                .next_power_of_two()
                .max(0x10000)
        };
        let rom_mask = if contains_bytes(intl, b"SONIC & KNUCKLES") {
            0x3f_ffff
        } else {
            rom.len().max(0x10000).next_power_of_two() - 1
        };
        let s3 = contains_bytes(intl, b"SONIC THE HEDGEHOG 3");
        let sram_enabled = eeprom.is_none()
            && spi.is_none()
            && has_sram
            && !s3
            && (start >= rom.len() as u32 || sram_over_rom);
        let init_byte = if contains_bytes(intl, b"Sonic 1 Remastered") {
            0x00
        } else {
            0xff
        };
        let (regs, remap) = board_power_on(db, &rom);
        let (read_banks, write_banks) = db.map_or((0, 0), |e| {
            let banks = (e.banks[0]..=e.banks[1]).fold(0u128, |m, b| m | 1 << (b & 0x7f));
            let on = |b: bool| if b { banks } else { 0 };
            (on(e.regs_r.is_some()), on(e.regs_w.is_some()))
        });
        let mut cart = Self {
            rom,
            rom_mask,
            sram: vec![init_byte; size],
            sram_start: start,
            sram_end: end,
            sram_enabled,
            sram_write_protect: false,
            has_sram,
            sram_map_end,
            sram_over_rom,
            board,
            eeprom,
            acclaim_eeprom_mapped: false,
            jcart_th: true,
            banked,
            banks,
            page: 0,
            db,
            regs,
            read_banks,
            write_banks,
            remap,
            rom_writable: false,
            spi,
            regions,
            console_version,
            fast: [SLOW; 64],
            linear_end: 0,
            no_fast: 0,
        };
        cart.refresh_fast();
        Ok(cart)
    }

    pub fn has_jcart(&self) -> bool {
        matches!(self.board, Board::Codemasters { has_jcart: true })
    }

    /// What a read above the first 4 MiB finds: the end of a larger ROM, or an
    /// Action Replay's RAM.
    pub fn linear_ext_read(&self, a: u32) -> Option<u8> {
        if self.sram_hit(a) {
            return Some(self.rom_or_sram_read8(a));
        }
        (!self.banked && (a as usize) < self.rom.len()).then(|| self.rom[a as usize])
    }

    /// The RAM that a frontend keeps in a file. An Action Replay has no battery.
    pub fn battery_ram(&mut self) -> Option<&mut Vec<u8>> {
        (self.has_sram && !ACTION_REPLAY_RAM.contains(&self.sram_start)).then_some(&mut self.sram)
    }

    pub fn reset(&mut self) {
        (self.banked, self.banks) = power_on_banks(&self.rom, self.sram_over_rom);
        match self.db {
            // Realtec's boot ROM returns and its registers clear.
            Some(e) if e.realtec => {
                self.remap = Remap::RealtecBoot;
                self.regs[..3].fill(0);
            }
            // Without GPGX's `bankshift` a board's mapping survives reset.
            Some(e) if !e.bankshift => {}
            _ => {
                self.remap = board_power_on(self.db, &self.rom).1;
                self.page = 0;
            }
        }
        let s3 = self
            .rom
            .get(0x150..0x180)
            .is_some_and(|intl| contains_bytes(intl, b"SONIC THE HEDGEHOG 3"));
        let header_sram = self.eeprom.is_none()
            && self.has_sram
            && !s3
            && (self.sram_start >= self.rom.len() as u32 || self.sram_over_rom);
        self.sram_enabled = header_sram || matches!(self.remap, Remap::Radica { sram: true, .. });
        self.sram_write_protect = false;
        self.acclaim_eeprom_mapped = false;
        self.jcart_th = true;
        if let Some(e) = &mut self.eeprom {
            e.reset();
        }
        self.refresh_fast();
    }

    fn sram_active(&self) -> bool {
        self.eeprom.is_none() && self.spi.is_none() && self.has_sram && self.sram_enabled
    }

    pub(super) fn sram_hit(&self, a: u32) -> bool {
        self.sram_active() && a >= self.sram_start & 0xff_0000 && a <= self.sram_map_end
    }

    #[inline(always)]
    fn fast_offset(&self, a: u32) -> Option<usize> {
        if a < self.linear_end {
            return Some(a as usize);
        }
        let base = *self.fast.get((a >> 16) as usize)?;
        (base != SLOW).then(|| base as usize + (a & 0xffff) as usize)
    }

    /// A word read at even `a` through the fast path: `None` above
    /// $3FFFFF and in pages that need the full decode.
    #[inline(always)]
    pub fn fast_read16(&self, a: u32) -> Option<u16> {
        let i = self.fast_offset(a)?;
        let w = self.rom.get(i..i + 2)?;
        Some(u16::from_be_bytes([w[0], w[1]]))
    }

    /// A long read fully inside the linear ROM prefix. Other reads
    /// go through both word decoders, including bank and device edges.
    #[inline(always)]
    pub(super) fn linear_read32(&self, a: u32) -> Option<u32> {
        if a + 2 >= self.linear_end {
            return None;
        }
        let i = a as usize;
        Some(u32::from_be_bytes(
            self.rom.get(i..i + 4)?.try_into().unwrap(),
        ))
    }

    /// A byte read through the fast path, as [`Cart::fast_read16`].
    #[inline(always)]
    pub fn fast_read8(&self, a: u32) -> Option<u8> {
        self.rom.get(self.fast_offset(a)?).copied()
    }

    /// Checks the fast-path table: every entry against a rebuild, and
    /// every byte and word read it answers against the full decode.
    /// Returns the fast pages as a mask of bits `a >> 16`.
    #[cfg(test)]
    pub(super) fn check_fast(&self) -> u64 {
        let mut fast = 0;
        for p in 0..64 {
            assert_eq!(self.fast[p as usize], self.fast_page(p), "page ${p:02X}");
            if self.fast[p as usize] == SLOW {
                assert_eq!(self.fast_read16(p << 16), None);
                continue;
            }
            fast |= 1 << p;
            // Only reads past the ROM's end are left to the full decode.
            let end = |a: u32, n: usize| self.fast[p as usize] as usize + (a & 0xffff) as usize + n;
            for a in (p << 16..(p + 1) << 16).step_by(2) {
                match self.fast_read16(a) {
                    Some(w) => assert_eq!(Some(w), self.read16(a, [0, 0]), "word ${a:06X}"),
                    None => assert!(end(a, 2) > self.rom.len(), "word ${a:06X}"),
                }
            }
            for a in (p << 16..(p + 1) << 16).step_by(0x3e) {
                for b in [a, a + 1] {
                    match self.fast_read8(b) {
                        Some(v) => assert_eq!(Some(v), self.read8_bus(b, [0, 0]), "byte ${b:06X}"),
                        None => assert!(end(b, 1) > self.rom.len(), "byte ${b:06X}"),
                    }
                }
            }
        }
        fast
    }

    /// Marks the pages a device decodes before the cartridge.
    pub fn set_no_fast(&mut self, pages: u64) {
        if self.no_fast != pages {
            self.no_fast = pages;
            self.refresh_fast();
        }
    }

    /// The state that changes the mapping after power-on, so that the
    /// handlers that may change it rebuild the fast-path table only when
    /// it did.
    fn map_key(&self) -> (Remap, u8, bool, [u8; 8], bool, bool) {
        (
            self.remap,
            self.page,
            self.banked,
            self.banks,
            self.sram_enabled,
            self.acclaim_eeprom_mapped,
        )
    }

    /// Runs a handler that may change the mapping, then rebuilds the
    /// fast-path table if it did.
    fn remapping<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let key = self.map_key();
        let r = f(self);
        if self.map_key() != key {
            self.refresh_fast();
        }
        r
    }

    fn refresh_fast(&mut self) {
        for p in 0..64 {
            self.fast[p as usize] = self.fast_page(p);
        }
        self.linear_end = (self
            .fast
            .iter()
            .enumerate()
            .take_while(|&(p, &base)| base == (p as u32) << 16)
            .count() as u32)
            << 16;
    }

    /// The ROM offset of page `p`'s first byte if all its word and byte
    /// reads are plain ROM reads through [`Cart::rom_offset`] that rise
    /// with the address, else [`SLOW`]: the conditions under which
    /// `MainBus` reads reach [`Cart::read16`] and [`Cart::read8_bus`] and
    /// they read the ROM. The ROM may end within the page (a ROM under 64
    /// KiB, or one whose size is not a multiple of it).
    fn fast_page(&self, p: u32) -> u32 {
        let a = p << 16;
        let end = a | 0xffff;
        let board_reads = self.db.is_some() && (self.read_banks >> p) & 1 != 0;
        // Pier Solar's board mirrors bytes of the ROM at $018100.
        let mirror = self.spi.is_some() && p == 1;
        let sram =
            self.sram_active() && end >= self.sram_start & 0xff_0000 && a <= self.sram_map_end;
        if (self.no_fast >> p) & 1 != 0 || self.board_area(a) || board_reads || mirror || sram {
            return SLOW;
        }
        // Every mapping is linear in pieces of 32 KiB or more, except the
        // Realtec boot ROM's 8 KiB mirror and a 32 KiB board showing one
        // half twice.
        let base = self.rom_offset(a);
        if self.remap == Remap::RealtecBoot
            || self.rom_offset(a | 0x8000) != base + 0x8000
            || self.rom_offset(end & !1) != base + 0xfffe
        {
            return SLOW;
        }
        // The mask is 2^n - 1 with n >= 16, so a page-aligned offset stays
        // whole under it.
        let base = base & self.rom_mask;
        if base & 0xffff != 0 || base >= self.rom.len() {
            return SLOW;
        }
        base as u32
    }

    /// The ROM offset of `a` in $000000-$3FFFFF, through the mappers.
    fn rom_offset(&self, a: u32) -> usize {
        let (a, bank) = (a as usize, (a >> 16) as usize);
        match self.remap {
            Remap::Off => {}
            Remap::RealtecBoot => return 0x7_e000 | (a & 0x1fff),
            Remap::Realtec { size, bank: b } => {
                let (size, b) = (size as usize, b as usize);
                return ((bank & 7 & !size) | (b & size)) << 16 | (a & 0xffff);
            }
            Remap::K32(v) if bank < 0x10 => {
                let half = v as usize | ((a >> 15) & 1);
                return bank << 16 | half << 15 | (a & 0x7fff);
            }
            Remap::K64(v) if bank < 0x10 => return (v as usize) << 16 | (a & 0xffff),
            Remap::Radica { index, .. } => return (bank | index as usize) << 16 | (a & 0xffff),
            Remap::Quackshot => return (a & 0x10_0000) >> 2 | (a & 0x3_ffff),
            Remap::K32(_) | Remap::K64(_) => {}
        }
        if self.page != 0 {
            ((bank + self.page as usize) & 0x3f) << 16 | (a & 0xffff)
        } else if self.banked {
            (self.banks[(a >> 19) & 7] as usize) << 19 | (a & 0x7_ffff)
        } else {
            a
        }
    }

    /// GPGX's default multi-game mapper (`mapper_64k_multi_w`): a write to
    /// $A13000-$A1305F shows 64 KiB page `a & 63` at $000000. A cartridge
    /// without the mapper ignores the write, so only a page that starts with
    /// a reset vector into the ROM is mapped; GPGX maps any, and a stray
    /// write then runs whatever lies there (Olympic Gold (U) [a1], Sega
    /// Channel).
    pub fn write_time(&mut self, a: u32) {
        self.remapping(|c| c.write_time_inner(a))
    }

    fn write_time_inner(&mut self, a: u32) {
        if self.rom.get(0x100..0x108) == Some(b"SEGA SSF") {
            return;
        }
        let page = a as usize & 0x3f;
        let vector = self.rom.get((page << 16) + 4..(page << 16) + 8);
        let pc = vector.map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]));
        if page == 0 || pc.is_some_and(|pc| pc & 1 == 0 && (pc as usize) < self.rom.len()) {
            self.page = page as u8;
        }
    }

    /// A byte read of $018100-$0181FF on Pier Solar's board, which mirrors
    /// the ROM's first 32 KiB there, so it reads $000100-$0001FF: the game
    /// expects that at startup (GPGX `mapper_t5740_r`; word reads and
    /// fetches see plain ROM).
    #[inline]
    pub fn byte_mirror(&self, a: u32) -> Option<u8> {
        (self.spi.is_some() && a & 0xff_ff00 == 0x01_8100).then(|| self.rom[(a & 0x7fff) as usize])
    }

    /// Whether a board's handlers take a read of `a` (24 bits): $A130xx, or
    /// a database board's register bank.
    #[inline]
    pub fn board_reads(&self, a: u32) -> bool {
        if self.spi.is_some() {
            return a >> 8 == 0xa130;
        }
        self.db.is_some_and(|e| {
            if a >> 8 == 0xa130 {
                e.time_r.is_some()
            } else {
                a < 0x80_0000 && (self.read_banks >> (a >> 16)) & 1 != 0
            }
        })
    }

    /// Whether a database board's handlers take a write to `a`: all of
    /// $A130xx, a register bank, or Sega Net's writable ROM.
    #[inline]
    pub fn board_writes(&self, a: u32) -> bool {
        if self.spi.is_some() {
            return a >> 8 == 0xa130;
        }
        self.db.is_some()
            && (a >> 8 == 0xa130
                || (a < 0x80_0000 && (self.write_banks >> (a >> 16)) & 1 != 0)
                || (self.rom_writable && a < 0x40_0000))
    }

    /// A read the board takes ([`Cart::board_reads`]). `pad` is player 1's
    /// buttons, which Top Shooter's board reads.
    pub fn board_read(&mut self, a: u32, pad: u16) -> BoardRead {
        self.remapping(|c| c.board_read_inner(a, pad))
    }

    fn board_read_inner(&mut self, a: u32, pad: u16) -> BoardRead {
        // Pier Solar's board answers $A130xx with the EEPROM's SO line.
        if let Some(s) = &self.spi {
            return BoardRead::Data(s.so() as u32);
        }
        let Some(e) = self.db else {
            return BoardRead::Bus8;
        };
        let handler = if a >> 8 == 0xa130 { e.time_r } else { e.regs_r };
        let hit = (0..4).find(|&i| a & e.mask[i] == e.addr[i]);
        let reg = hit.map(|i| self.regs[i] as u32);
        match handler {
            None => BoardRead::Bus8,
            Some(Read::Regs) => reg.map_or(BoardRead::Bus8, BoardRead::Data),
            Some(Read::Regs16) => reg.map_or(BoardRead::Bus16, |r| BoardRead::Data(r << 8)),
            Some(Read::Shifted) => reg.map_or(BoardRead::Bus8, |r| BoardRead::Data(r >> 1)),
            Some(Read::Tekken) if a & 0x0e == 0x02 => {
                BoardRead::Data((self.regs[0] as u32).wrapping_sub(1))
            }
            Some(Read::Tekken) => BoardRead::Bus16,
            Some(Read::Multi128k) => {
                let page = (a & 2) << 2 | (a & 4) | (a & 0x10) >> 3 | (a & 0x20) >> 5;
                self.page = (page << 1) as u8;
                BoardRead::Data(3)
            }
            Some(Read::Radica64k) => {
                let index = (a >> 1) as u8 & 0x3f;
                self.remap = Remap::Radica { index, sram: false };
                BoardRead::Data(0xffff)
            }
            Some(Read::Radica128k) => {
                let index = (a >> 1) as u8 & 0x3e;
                self.remap = Remap::Radica { index, sram: true };
                self.sram_enabled = true;
                BoardRead::Data(0xffff)
            }
            Some(Read::TopShooter) if a >= 0x20_2000 => {
                BoardRead::Data(self.sram[a as usize & 0xffff & (self.sram.len() - 1)] as u32)
            }
            Some(Read::TopShooter) => {
                // Held buttons pull their bits low.
                let low = |bits: &[(u16, u8)]| {
                    bits.iter()
                        .fold(0xffu8, |v, &(b, m)| if pad & b != 0 { v & !m } else { v })
                };
                let v = match a & 0xff {
                    // Shoot, bet, start.
                    0x43 => low(&[(button::A, 0x80), (button::B, 0x10), (button::START, 0x20)]),
                    // Service mode, next option.
                    0x45 => low(&[(button::UP, 0x08), (button::DOWN, 0x10)]),
                    // Insert 10 coins.
                    0x47 => low(&[(button::RIGHT, 0x03)]),
                    // Clear coins, insert coins.
                    0x49 => low(&[(button::LEFT, 0x03), (button::C, 0x01)]),
                    0x51 => 0xa5,
                    _ => return BoardRead::Bus8,
                };
                BoardRead::Data(v as u32)
            }
        }
    }

    /// A write the board takes ([`Cart::board_writes`]); `word` for a 16-bit
    /// write, whose data the handlers see whole.
    pub fn board_write(&mut self, a: u32, v: u32, word: bool) {
        self.remapping(|c| c.board_write_inner(a, v, word))
    }

    fn board_write_inner(&mut self, a: u32, v: u32, word: bool) {
        // Pier Solar's board (GPGX `mapper_t5740_w`): byte writes to $A13003,
        // $A13005 and $A13007 show one of 16 512 KiB banks at $280000,
        // $300000 and $380000; $A13009 drives the EEPROM. A word write
        // reaches GPGX's handler with its even address, which none decodes.
        if let Some(s) = &mut self.spi {
            match a & 0xff {
                n @ (0x03 | 0x05 | 0x07) => self.banks[n as usize / 2 + 4] = v as u8 & 0x0f,
                0x09 => s.write(v as u8, &mut self.sram),
                _ => {}
            }
            return;
        }
        let Some(e) = self.db else {
            return;
        };
        let handler = if a >> 8 == 0xa130 {
            e.time_w
        } else if a < 0x80_0000 && (self.write_banks >> (a >> 16)) & 1 != 0 {
            e.regs_w
        } else {
            return self.rom_write(a, v, word);
        };
        let hit = (0..4).find(|&i| a & e.mask[i] == e.addr[i]);
        match handler {
            Some(Write::Regs) => {
                if let Some(i) = hit {
                    self.regs[i] = v as u8;
                }
            }
            Some(Write::Custom) if a >> 16 > 0x6f => {
                self.remap = if v != 0 {
                    Remap::K32(v as u8 & 0x3f)
                } else {
                    Remap::Off
                };
            }
            Some(Write::Custom) => {
                if let Some(i) = hit {
                    self.regs[i] = v as u8;
                }
                let r = self.regs[0];
                self.regs[2] = match self.regs[1] & 3 {
                    0 => r << 1,
                    1 => r >> 1,
                    2 => r.rotate_left(4),
                    _ => r.reverse_bits(),
                };
            }
            Some(Write::CustomAlt) if a >> 16 > 0x5f => {
                self.remap = if v != 0 {
                    Remap::K64(v as u8 & 15)
                } else {
                    Remap::Off
                };
            }
            Some(Write::CustomAlt) => {
                if let Some(i) = hit {
                    self.regs[i] = v as u8;
                }
            }
            Some(Write::Realtec) => match a {
                0x40_2000 => self.regs[1] = (v as u8 & 3) << 1,
                0x40_4000 => self.regs[2] = (v as u8 & 3) << 1,
                // Once ROM access is enabled the mapping holds until reset.
                0x40_0000 if v & 1 != 0 && self.regs[0] == 0 => {
                    self.remap = Remap::Realtec {
                        size: self.regs[1],
                        bank: self.regs[2],
                    };
                    self.regs[0] = v as u8;
                }
                _ => {}
            },
            Some(Write::Multi256k) => {
                let page = (v & 1) << 2 | (v & 0xc0) >> 6;
                self.page = (page << 2) as u8;
            }
            Some(Write::Tekken) => match a & 0x0e {
                0x00 => self.regs[0] = 0,
                0x02 | 0x0c | 0x0e => {}
                n if v & 1 != 0 => self.regs[0] |= 1 << ((n - 4) >> 1),
                _ => {}
            },
            Some(Write::TopShooter) if a >= 0x20_2000 => {
                let m = self.sram.len() - 1;
                self.sram[a as usize & 0xffff & m] = v as u8;
            }
            Some(Write::SegaNet) if a & 0xff == 0xf1 => self.rom_writable = v & 1 == 0,
            None | Some(Write::TopShooter | Write::SegaNet) => {}
        }
    }

    /// Sega Net's writable ROM (SRAM where it is mapped).
    fn rom_write(&mut self, a: u32, v: u32, word: bool) {
        let bytes = [
            (a, if word { (v >> 8) as u8 } else { v as u8 }),
            (a | 1, v as u8),
        ];
        for &(a, b) in &bytes[..1 + word as usize] {
            if self.sram_hit(a) {
                let m = self.sram.len() - 1;
                self.sram[(a - (self.sram_start & 0xff_0000)) as usize & m] = b;
            } else {
                let i = self.rom_offset(a) & self.rom_mask;
                if let Some(r) = self.rom.get_mut(i) {
                    *r = b;
                }
            }
        }
    }

    fn rom_or_sram_read8(&self, a: u32) -> u8 {
        if self.sram_hit(a) {
            return self.sram[(a - (self.sram_start & 0xff_0000)) as usize & (self.sram.len() - 1)];
        }
        let idx = self.rom_offset(a) & self.rom_mask;
        if idx < self.rom.len() {
            self.rom[idx]
        } else {
            0xff
        }
    }

    fn eeprom_out_bit(&self) -> u8 {
        self.eeprom.map_or(1, |e| e.output(&self.sram))
    }

    fn jcart_read16(&self, pads: [u16; 2]) -> u16 {
        let p1 = jcart_pad_byte(pads[0], self.jcart_th) as u16;
        let p2 = jcart_pad_byte(pads[1], self.jcart_th) as u16;
        p1 | ((p2 & 0x3f) << 8)
    }

    /// 8-bit cartridge read for `$000000-$3FFFFF`. Returns `None` when an
    /// odd-only EEPROM register is read at an even byte (68000 prefetch open bus).
    pub fn read8_bus(&self, a: u32, jcart_pads: [u16; 2]) -> Option<u8> {
        match self.board {
            Board::Ea | Board::Sega | Board::Acclaim16M if (0x20_0000..=0x3f_ffff).contains(&a) => {
                if a & 1 != 0 {
                    let e = self.eeprom?;
                    Some(e.output(&self.sram) << e.sda_out_bit)
                } else {
                    None
                }
            }
            Board::Acclaim32M
                if self.acclaim_eeprom_mapped && (0x20_0000..=0x2f_ffff).contains(&a) =>
            {
                if a & 1 != 0 {
                    let e = self.eeprom?;
                    Some(e.output(&self.sram) << e.sda_out_bit)
                } else {
                    None
                }
            }
            Board::Codemasters { has_jcart } if (0x38_0000..=0x3f_ffff).contains(&a) => {
                if has_jcart {
                    let j = self.jcart_read16(jcart_pads);
                    if a & 1 != 0 {
                        Some((self.eeprom_out_bit() << 7) | (j as u8 & 0x7f))
                    } else {
                        Some((j >> 8) as u8)
                    }
                } else if a & 1 != 0 {
                    Some(self.eeprom_out_bit() << 7)
                } else {
                    None
                }
            }
            _ => Some(self.rom_or_sram_read8(a)),
        }
    }

    /// 16-bit cartridge read for `$000000-$3FFFFF` when mapped to EEPROM or J-Cart.
    pub fn read16_bus(&self, a: u32, jcart_pads: [u16; 2]) -> Option<u16> {
        match self.board {
            Board::Ea | Board::Sega | Board::Acclaim16M if (0x20_0000..=0x3f_ffff).contains(&a) => {
                let e = self.eeprom?;
                Some((e.output(&self.sram) as u16) << e.sda_out_bit)
            }
            Board::Acclaim32M
                if self.acclaim_eeprom_mapped && (0x20_0000..=0x2f_ffff).contains(&a) =>
            {
                let e = self.eeprom?;
                Some((e.output(&self.sram) as u16) << e.sda_out_bit)
            }
            Board::Codemasters { has_jcart } if (0x38_0000..=0x3f_ffff).contains(&a) => {
                let bit = (self.eeprom_out_bit() as u16) << 7;
                if has_jcart {
                    Some(bit | self.jcart_read16(jcart_pads))
                } else {
                    Some(bit)
                }
            }
            _ => None,
        }
    }

    /// Whether the board decodes `a` itself (EEPROM or J-Cart registers), so
    /// that [`Cart::read8_bus`] does not simply read ROM or SRAM there.
    fn board_area(&self, a: u32) -> bool {
        match self.board {
            Board::Standard => false,
            Board::Ea | Board::Sega | Board::Acclaim16M => (0x20_0000..=0x3f_ffff).contains(&a),
            Board::Acclaim32M => self.acclaim_eeprom_mapped && (0x20_0000..=0x2f_ffff).contains(&a),
            Board::Codemasters { .. } => (0x38_0000..=0x3f_ffff).contains(&a),
        }
    }

    /// 16-bit read at even `a` in `$000000-$3FFFFF`: the same word as two
    /// [`Cart::read8_bus`] calls, or `None` where the caller must make them
    /// (an EEPROM register's open-bus byte).
    #[inline]
    pub fn read16(&self, a: u32, jcart_pads: [u16; 2]) -> Option<u16> {
        if self.board_area(a) {
            return self.read16_bus(a, jcart_pads);
        }
        // SRAM is decoded by 64 KiB bank and the ROM mask is 2^n - 1, so an
        // even address and the next one resolve alike.
        if self.sram_hit(a) {
            let m = self.sram.len() - 1;
            let i = (a - (self.sram_start & 0xff_0000)) as usize;
            return Some(u16::from_be_bytes([
                self.sram[i & m],
                self.sram[(i + 1) & m],
            ]));
        }
        let idx = self.rom_offset(a) & self.rom_mask;
        // The ROM has an even length.
        Some(match self.rom.get(idx..idx + 2) {
            Some(w) => u16::from_be_bytes([w[0], w[1]]),
            None => 0xffff,
        })
    }

    pub fn read8(&self, a: u32) -> u8 {
        self.read8_bus(a, [0, 0]).unwrap_or(0xff)
    }

    pub fn write8(&mut self, a: u32, v: u8) {
        self.remapping(|c| c.write8_inner(a, v))
    }

    fn write8_inner(&mut self, a: u32, v: u8) {
        match self.board {
            Board::Ea | Board::Sega if (0x20_0000..=0x3f_ffff).contains(&a) => {
                if a & 1 != 0
                    && let Some(e) = &mut self.eeprom
                {
                    e.write_pins(v as u16, &mut self.sram);
                }
                return;
            }
            Board::Acclaim16M if (0x20_0000..=0x3f_ffff).contains(&a) => {
                if let Some(e) = &mut self.eeprom {
                    e.write_pins(v as u16, &mut self.sram);
                }
                return;
            }
            Board::Acclaim32M if (0x20_0000..=0x2f_ffff).contains(&a) => {
                if let Some(e) = &mut self.eeprom {
                    if a & 1 != 0 {
                        e.sda = v & 1;
                    } else {
                        e.scl = v & 1;
                    }
                    e.update(&mut self.sram);
                }
                return;
            }
            Board::Codemasters { .. } if (0x30_0000..=0x37_ffff).contains(&a) => {
                if let Some(e) = &mut self.eeprom {
                    e.write_pins(v as u16, &mut self.sram);
                }
                return;
            }
            Board::Codemasters { has_jcart } if (0x38_0000..=0x3f_ffff).contains(&a) => {
                if has_jcart {
                    self.jcart_th = v & 1 != 0;
                }
                return;
            }
            _ => {}
        }
        if self.sram_hit(a) && !self.sram_write_protect {
            let n = self.sram.len();
            self.sram[(a - (self.sram_start & 0xff_0000)) as usize & (n - 1)] = v;
        }
    }

    /// 16-bit cartridge write for `$000000-$3FFFFF`. Returns `true` if handled
    /// by an EEPROM or J-Cart board mapper.
    pub fn write16(&mut self, a: u32, v: u16) -> bool {
        self.remapping(|c| c.write16_inner(a, v))
    }

    fn write16_inner(&mut self, a: u32, v: u16) -> bool {
        match self.board {
            Board::Ea | Board::Sega | Board::Acclaim16M if (0x20_0000..=0x3f_ffff).contains(&a) => {
                if let Some(e) = &mut self.eeprom {
                    e.write_pins(v, &mut self.sram);
                }
                true
            }
            Board::Acclaim32M if (0x20_0000..=0x2f_ffff).contains(&a) => {
                self.acclaim_eeprom_mapped = v & 1 == 0;
                true
            }
            Board::Codemasters { .. } if (0x30_0000..=0x37_ffff).contains(&a) => {
                if let Some(e) = &mut self.eeprom {
                    e.write_pins(v, &mut self.sram);
                }
                true
            }
            Board::Codemasters { has_jcart } if (0x38_0000..=0x3f_ffff).contains(&a) => {
                if has_jcart {
                    self.jcart_th = v & 1 != 0;
                }
                true
            }
            _ => false,
        }
    }

    /// `$A130F1`-`$A130FF` (odd bytes only).
    pub fn write_reg(&mut self, a: u32, v: u8) {
        self.remapping(|c| c.write_reg_inner(a, v))
    }

    fn write_reg_inner(&mut self, a: u32, v: u8) {
        if a & 1 == 0 {
            return;
        }
        match a & 0xf {
            1 => {
                if v & 1 != 0 && self.eeprom.is_none() {
                    self.sram_enabled = self.has_sram;
                    self.sram_write_protect = v & 2 != 0;
                } else {
                    self.sram_enabled = false;
                    self.sram_write_protect = false;
                }
            }
            n => {
                let slot = (n >> 1) as usize;
                if slot > 0 && (self.banked || self.rom.len() > 0x40_0000) {
                    self.banked = true;
                    self.banks[slot] = v & 0x3f;
                }
            }
        }
    }

    pub fn restore_state(
        &mut self,
        sram: &[u8],
        sram_enabled: bool,
        banks: [u8; 8],
        sram_write_protect: bool,
        extra: Option<CartExtraState>,
    ) {
        self.sram.copy_from_slice(sram);
        self.sram_enabled = sram_enabled && self.eeprom.is_none() && self.spi.is_none();
        self.banks = banks;
        self.sram_write_protect = sram_write_protect;
        self.banked = power_on_banks(&self.rom, self.sram_over_rom).0
            || self.banks != [0, 1, 2, 3, 4, 5, 6, 7];
        self.page = extra.as_ref().map_or(0, |ex| ex.page);
        let (regs, remap) = board_power_on(self.db, &self.rom);
        (self.regs, self.remap, self.rom_writable) = extra
            .as_ref()
            .and_then(|ex| ex.board)
            .unwrap_or((regs, remap, false));
        if let Some(rom) = extra.as_ref().and_then(|ex| ex.rom.as_ref()) {
            self.rom.copy_from_slice(rom);
        }
        if let Some(ex) = extra {
            self.acclaim_eeprom_mapped = ex.acclaim_eeprom_mapped;
            self.jcart_th = ex.jcart_th;
            if let (Some(dst), Some(src)) = (&mut self.eeprom, ex.eeprom) {
                *dst = src;
            }
            if let (Some(dst), Some(src)) = (&mut self.spi, ex.spi) {
                *dst = src;
            }
        } else {
            self.acclaim_eeprom_mapped = false;
            self.jcart_th = true;
            if let Some(e) = &mut self.eeprom {
                e.reset();
            }
            if let Some(s) = &mut self.spi {
                *s = spi::EepromSpi::default();
            }
        }
        self.refresh_fast();
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.sram);
        w.bool(self.sram_enabled);
        w.bytes(&self.banks);
        w.bool(self.sram_write_protect);
        w.bool(self.acclaim_eeprom_mapped);
        w.bool(self.jcart_th);
        w.bool(self.eeprom.is_some());
        if let Some(e) = &self.eeprom {
            e.save(w);
        }
        w.u8(self.page);
        if self.db.is_some() {
            w.bytes(&self.regs);
            w.bytes(&self.remap.encode());
            w.bool(self.rom_writable);
        }
        if self.ram_rom() {
            w.bytes(&self.rom);
        }
        if let Some(s) = &self.spi {
            s.save(w);
        }
    }

    /// Sega Net's ROM, which games are copied into, belongs in save states
    /// (GPGX does not save it).
    fn ram_rom(&self) -> bool {
        self.db.is_some_and(|e| e.time_w == Some(Write::SegaNet))
    }

    /// `paged`: the state holds the multi-game mapper's page and the database
    /// board's state (version 18).
    pub fn load_extra(&self, r: &mut StateReader, paged: bool) -> CartExtraState {
        let acclaim_eeprom_mapped = r.bool();
        let jcart_th = r.bool();
        let has_eeprom = r.bool();
        let eeprom = if has_eeprom {
            let mut e = self
                .eeprom
                .unwrap_or_else(|| EepromI2c::new(EepromKind::X24C01, 1, 0, 0));
            e.load(r);
            Some(e)
        } else {
            None
        };
        let page = if paged { r.u8() & 0x3f } else { 0 };
        let board = (paged && self.db.is_some()).then(|| {
            let (mut regs, mut remap) = ([0; 4], [0; 3]);
            r.bytes_into(&mut regs);
            r.bytes_into(&mut remap);
            (regs, Remap::decode(remap), r.bool())
        });
        let rom = (paged && self.ram_rom()).then(|| {
            let mut rom = vec![0; self.rom.len()];
            r.bytes_into(&mut rom);
            rom
        });
        let spi = (paged && self.spi.is_some()).then(|| spi::EepromSpi::load(r));
        CartExtraState {
            acclaim_eeprom_mapped,
            jcart_th,
            eeprom,
            page,
            board,
            rom,
            spi,
        }
    }
}

pub struct CartExtraState {
    acclaim_eeprom_mapped: bool,
    jcart_th: bool,
    eeprom: Option<EepromI2c>,
    page: u8,
    /// The database board's registers, mapping and ROM write enable.
    board: Option<([u8; 4], Remap, bool)>,
    /// Sega Net's ROM image.
    rom: Option<Vec<u8>>,
    /// Pier Solar's EEPROM interface.
    spi: Option<spi::EepromSpi>,
}

fn jcart_pad_byte(buttons: u16, th: bool) -> u8 {
    let bit = |b: u16, shift: u8| if buttons & b != 0 { 0 } else { 1 << shift };
    if th {
        0x40 | bit(button::UP, 0)
            | bit(button::DOWN, 1)
            | bit(button::LEFT, 2)
            | bit(button::RIGHT, 3)
            | bit(button::B, 4)
            | bit(button::C, 5)
    } else {
        bit(button::UP, 0) | bit(button::DOWN, 1) | bit(button::A, 4) | bit(button::START, 5)
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Programs that refuse the console their region field asks for, by the
/// header's checksum and the sum of the words from $200, with the field that
/// they need. Most are dumps whose first region letter was changed to U. Two
/// of those games add up the header as well, and stop. GPGX runs none.
const REGION_FIELDS: [((u16, u16), &[u8; 4]); 11] = [
    ((0x1833, 0x1833), b"J   "), // Sonic 2 Delta II v0.8 (crashes overseas)
    ((0x3b8d, 0x3b8d), b"J   "), // Sonic 2 Delta II v0.9 (crashes overseas)
    ((0x4184, 0x4184), b"EJU "), // Blades of Vengeance (sums the header)
    ((0x5aad, 0x87c9), b"J   "), // Monster World IV [T-Eng_partial]
    ((0x72ef, 0x72ef), b"C   "), // FIFA Soccer 97 (sums the header)
    ((0x77ae, 0x77ae), b"J   "), // Monster World IV
    ((0x77ae, 0xa95f), b"J   "), // Monster World IV [T+Eng1.02]
    ((0x84a4, 0x84a4), b"E   "), // Pebble Beach Golf Links (E)
    ((0xc1da, 0xc1da), b"E   "), // The Smurfs (E)
    ((0xdc04, 0xdc04), b"U   "), // Shinobi III [T+Por] (B, for Brazil)
    ((0xf418, 0xf418), b"E   "), // The Chaos Engine (E)
];

/// Demolition Man (Beta) looks up the low bits of the console's version
/// number, not its region, in the string "JUxE", and wants the letter in its
/// region field. That has U, so it needs a console of version 1: the models
/// with a boot ROM.
const NEEDS_VERSION_1: (u16, u16) = (0xef34, 0xef34);

/// Hacks, translations and damaged dumps, by their header's checksum and the
/// sum of their words. The game adds itself up and stops if the header has
/// another sum, on a console too; here the header gets the right one. This is
/// a list because other dumps need the wrong one: in five the game's own test
/// has been reversed.
const STALE_CHECKSUMS: [(u16, u16); 20] = [
    (0x0c47, 0xce9a), // Soleil [T+Ita0.5]
    (0x0d1a, 0x908b), // ECCO [T+Ser1.0]
    (0x2121, 0x61c9), // Contra - Hard Corps [T+Rus]
    (0x264a, 0x3fd1), // Sonic The Hedgehog - Splats The Rabbit
    (0x28bc, 0x0000), // Phantasy Star II (J) [x]
    (0x2bca, 0x25e3), // Fatal Labyrinth, translated
    (0x4a20, 0x0678), // Thunder Force III (U)
    (0x4a20, 0xc8ca), // Thunder Force II (U)
    (0x4c92, 0x4fec), // Sonic The Hedgehog 2 - Omega
    (0x5b74, 0xb882), // Rambo III (REV 00) [p1]
    (0x6161, 0x5783), // California Games [T+Por]
    (0x65b4, 0x8ecf), // Super Monaco GP (REV 02) [T+Por]
    (0x65b5, 0x8ed0), // Super Monaco GP (REV 01) [T+Por]
    (0x7447, 0x93db), // Streets of Rage 2 [T+Por]
    (0x7447, 0xa38f), // Streets of Rage 2 [T+Rus]
    (0x7c50, 0xc884), // Two Crude Dudes (J) [x]
    (0x8f77, 0xd08a), // The Story of Thor [T+Rus]
    (0xdb77, 0xfe72), // Shove It! [T+Por]
    (0xe89b, 0xd716), // Altered Beast (REV 02) [T+Por]
    (0xed02, 0xfade), // Golden Axe (REV 00) [T+Por]
];

/// The header's checksum, and the sum of the words from $200.
fn sums(rom: &[u8]) -> (u16, u16) {
    let (words, _) = rom[0x200..].as_chunks::<2>();
    let sum = words
        .iter()
        .fold(0u16, |acc, &w| acc.wrapping_add(u16::from_be_bytes(w)));
    (u16::from_be_bytes([rom[0x18e], rom[0x18f]]), sum)
}

/// Header region detection with GPGX `loadrom.c`'s overrides for cartridges
/// whose header region field disagrees with the console they require.
fn detect_regions(rom: &[u8], (checksum, real_checksum): (u16, u16)) -> Regions {
    let product = &rom[0x180..0x18e];
    let force_pal = (contains_bytes(product, b"T-45033") && checksum == 0x0f81)
        || contains_bytes(product, b"T-69046-50")
        || contains_bytes(product, b"T-120106-00")
        || contains_bytes(product, b"T-97126 -50")
        || contains_bytes(product, b"T-113026-50")
        || contains_bytes(product, b"T-70096 -00")
        || (checksum == 0x0000 && real_checksum == 0x1f7f);
    if force_pal {
        return Regions {
            japan: false,
            japan_pal: false,
            usa: false,
            europe: true,
        };
    }
    if real_checksum == 0x532e && contains_bytes(product, b"1011-00") {
        return Regions {
            japan: true,
            japan_pal: false,
            usa: false,
            europe: false,
        };
    }
    parse_regions(&rom[0x1f0..0x1f4])
}

/// Reads the region field (`$1F0-$1F3`) the way GPGX `get_region` does, so a
/// cartridge gets the same automatic region in both cores. The names `EUR`,
/// `JAP` and `USA` (also `eur`, `Eur`, `jap`, `usa`) are taken whole. Otherwise
/// every character, in either case, adds regions: `U`, `J` or `K` and `E` name
/// one each; a hex digit or a byte below 16 is a mask (1 Japan, 2 Japan PAL,
/// 4 USA, 8 Europe); a byte from `$80` adds its low four bits.
fn parse_regions(f: &[u8]) -> Regions {
    let bits = match &f[..3] {
        b"EUR" | b"eur" | b"Eur" => 8,
        b"JAP" | b"jap" => 1,
        b"USA" | b"usa" => 4,
        _ => f.iter().fold(0, |bits, &c| {
            bits | match c.to_ascii_uppercase() {
                b'U' => 4,
                b'J' | b'K' => 1,
                b'E' => 8,
                c @ (0..=15 | 0x80..) => c & 15,
                c @ b'0'..=b'9' => c - b'0',
                c @ b'A'..=b'F' => c - b'A' + 10,
                _ => 0,
            }
        }),
    };
    Regions {
        japan: bits & 1 != 0,
        japan_pal: bits & 2 != 0,
        usa: bits & 4 != 0,
        europe: bits & 8 != 0,
    }
}

/// The ROM image in `data` without a copier's 512-byte header. An SMD file
/// ($AA $BB at bytes 8-9) has one, as has (GPGX `load_rom`) any file of an
/// odd number of 512-byte blocks without "SEGA" at $100. The image is
/// interleaved in 16 KiB blocks unless it reads "SEGA" at $100 itself: a
/// plain dump behind a header, which GPGX deinterleaves into garbage.
fn strip_copier_header(data: &[u8]) -> Vec<u8> {
    let n = data.len();
    let sega = |d: &[u8]| d.get(0x100..0x104) == Some(b"SEGA");
    let smd = n % 0x4000 == 512 && n > 512 && data[8] == 0xaa && data[9] == 0xbb;
    let odd_blocks = n > 512 && n.is_multiple_of(512) && (n / 512) % 2 == 1;
    if !smd && (!odd_blocks || sega(data)) {
        return data.to_vec();
    }
    let body = &data[512..];
    if sega(body) {
        body.to_vec()
    } else {
        deinterleave_smd(body)
    }
}

fn deinterleave_smd(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; data.len()];
    for (blk, chunk) in data.chunks(0x4000).enumerate() {
        let half = chunk.len() / 2;
        for i in 0..half {
            out[blk * 0x4000 + i * 2 + 1] = chunk[i];
            out[blk * 0x4000 + i * 2] = chunk[half + i];
        }
    }
    out
}
