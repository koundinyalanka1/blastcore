//! Genesis cartridge: header, region, SRAM, I2C serial EEPROM (24Cxx), J-Cart
//! and the Sega SSF2 bank mapper.

use super::io::button;
use crate::state::{StateReader, StateWriter};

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
    board: Board,
    eeprom: Option<EepromI2c>,
    acclaim_eeprom_mapped: bool,
    jcart_th: bool,
    banked: bool,
    banks: [u8; 8],
    pub regions: Regions,
}

impl Cart {
    pub fn new(data: &[u8]) -> Result<Self, String> {
        let mut rom = data.to_vec();
        if rom.len() % 0x4000 == 512 && rom.len() > 512 && rom[8] == 0xaa && rom[9] == 0xbb {
            rom = deinterleave_smd(&rom[512..]);
        }
        if rom.len() < 0x200 {
            return Err("ROM smaller than the 512-byte vector table and header".into());
        }
        if rom.len() > 0xa0_0000 {
            return Err("ROM larger than 10 MiB".into());
        }
        if rom.len() % 2 == 1 {
            rom.push(0xff);
        }
        let be32 = |a: usize| u32::from_be_bytes([rom[a], rom[a + 1], rom[a + 2], rom[a + 3]]);
        let product = &rom[0x180..0x18e];
        let intl = &rom[0x150..0x180];
        let sp = be32(0);
        let checksum = u16::from_be_bytes([rom[0x18e], rom[0x18f]]);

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
        if eeprom.is_some() {
            has_sram = true;
        }

        let ssf2_hdr = &rom[0x100..0x108] == b"SEGA SSF";
        let banked = ssf2_hdr;
        let regions = detect_regions(&rom);
        let size = ((end - start + 1) as usize)
            .next_power_of_two()
            .max(0x10000);
        let rom_mask = if contains_bytes(intl, b"SONIC & KNUCKLES") {
            0x3f_ffff
        } else {
            rom.len().max(0x10000).next_power_of_two() - 1
        };
        let s3 = contains_bytes(intl, b"SONIC THE HEDGEHOG 3");
        let sram_enabled = eeprom.is_none() && has_sram && !s3 && start >= rom.len() as u32;
        let init_byte = if contains_bytes(intl, b"Sonic 1 Remastered") {
            0x00
        } else {
            0xff
        };
        Ok(Self {
            rom,
            rom_mask,
            sram: vec![init_byte; size],
            sram_start: start,
            sram_end: end,
            sram_enabled,
            sram_write_protect: false,
            has_sram,
            board,
            eeprom,
            acclaim_eeprom_mapped: false,
            jcart_th: true,
            banked,
            banks: [0, 1, 2, 3, 4, 5, 6, 7],
            regions,
        })
    }

    pub fn has_jcart(&self) -> bool {
        matches!(self.board, Board::Codemasters { has_jcart: true })
    }

    pub fn linear_ext_read(&self, a: u32) -> Option<u8> {
        (!self.banked && (a as usize) < self.rom.len()).then(|| self.rom[a as usize])
    }

    pub fn reset(&mut self) {
        self.banks = [0, 1, 2, 3, 4, 5, 6, 7];
        self.banked = self.rom.get(0x100..0x108) == Some(b"SEGA SSF");
        let s3 = self
            .rom
            .get(0x150..0x180)
            .is_some_and(|intl| contains_bytes(intl, b"SONIC THE HEDGEHOG 3"));
        self.sram_enabled = self.eeprom.is_none()
            && self.has_sram
            && !s3
            && self.sram_start >= self.rom.len() as u32;
        self.sram_write_protect = false;
        self.acclaim_eeprom_mapped = false;
        self.jcart_th = true;
        if let Some(e) = &mut self.eeprom {
            e.reset();
        }
    }

    fn sram_hit(&self, a: u32) -> bool {
        if self.eeprom.is_some() || !self.has_sram || !self.sram_enabled {
            return false;
        }
        let bank_start = self.sram_start & 0xff_0000;
        let bank_end = self.sram_end | 0xffff;
        a >= bank_start && a <= bank_end
    }

    fn rom_or_sram_read8(&self, a: u32) -> u8 {
        if self.sram_hit(a) {
            return self.sram[(a - (self.sram_start & 0xff_0000)) as usize & (self.sram.len() - 1)];
        }
        let off = if self.banked {
            (self.banks[(a >> 19) as usize & 7] as usize) << 19 | (a as usize & 0x7_ffff)
        } else {
            a as usize
        };
        let idx = off & self.rom_mask;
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
        let off = if self.banked {
            (self.banks[(a >> 19) as usize & 7] as usize) << 19 | (a as usize & 0x7_ffff)
        } else {
            a as usize
        };
        let idx = off & self.rom_mask;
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
        match self.board {
            Board::Ea | Board::Sega if (0x20_0000..=0x3f_ffff).contains(&a) => {
                if a & 1 != 0 {
                    if let Some(e) = &mut self.eeprom {
                        e.write_pins(v as u16, &mut self.sram);
                    }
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
        self.sram_enabled = sram_enabled && self.eeprom.is_none();
        self.banks = banks;
        self.sram_write_protect = sram_write_protect;
        self.banked = self.rom.get(0x100..0x108) == Some(b"SEGA SSF")
            || self.banks != [0, 1, 2, 3, 4, 5, 6, 7];
        if let Some(ex) = extra {
            self.acclaim_eeprom_mapped = ex.acclaim_eeprom_mapped;
            self.jcart_th = ex.jcart_th;
            if let (Some(dst), Some(src)) = (&mut self.eeprom, ex.eeprom) {
                *dst = src;
            }
        } else {
            self.acclaim_eeprom_mapped = false;
            self.jcart_th = true;
            if let Some(e) = &mut self.eeprom {
                e.reset();
            }
        }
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
    }

    pub fn load_extra(&self, r: &mut StateReader) -> CartExtraState {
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
        CartExtraState {
            acclaim_eeprom_mapped,
            jcart_th,
            eeprom,
        }
    }
}

pub struct CartExtraState {
    acclaim_eeprom_mapped: bool,
    jcart_th: bool,
    eeprom: Option<EepromI2c>,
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

/// Header region detection with GPGX `loadrom.c`'s overrides for cartridges
/// whose header region field disagrees with the console they require.
fn detect_regions(rom: &[u8]) -> Regions {
    let product = &rom[0x180..0x18e];
    let checksum = u16::from_be_bytes([rom[0x18e], rom[0x18f]]);
    let real_checksum = rom[0x200..].chunks_exact(2).fold(0u16, |acc, w| {
        acc.wrapping_add(u16::from_be_bytes([w[0], w[1]]))
    });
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
