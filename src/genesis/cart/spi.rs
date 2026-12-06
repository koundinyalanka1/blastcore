//! The 64 KiB SPI serial EEPROM (25xx512 type) of Pier Solar's T-5740
//! board. A write to the board's port drives SI (bit 0), SCK (bit 1), /HOLD
//! (bit 2) and /CS (bit 3); SO reads back in bit 0. Opcodes, addresses and
//! data shift in MSB first on rising clock edges, and data shifts out on them
//! too, as GPGX models the part (its behaviour is the reference here).

use crate::state::{StateReader, StateWriter};

/// The EEPROM's size: the board saves all of it.
pub const SIZE: usize = 0x1_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Opcode,
    Address,
    Write,
    Read,
    /// Waiting for /CS to go high.
    Standby,
}

#[derive(Clone, Copy, Debug)]
pub struct EepromSpi {
    clk: bool,
    so: bool,
    /// Bit 1 is the write enable latch, bits 2-3 protect sectors (BP0/BP1).
    status: u8,
    opcode: u8,
    shift: u8,
    addr: u16,
    bits: u8,
    phase: Phase,
}

impl Default for EepromSpi {
    fn default() -> Self {
        Self {
            clk: false,
            so: true,
            status: 0,
            opcode: 0,
            shift: 0,
            addr: 0,
            bits: 0,
            phase: Phase::Opcode,
        }
    }
}

impl EepromSpi {
    /// The SO line.
    pub fn so(&self) -> u8 {
        self.so as u8
    }

    /// Drives the port with `v`; `mem` is the EEPROM's array.
    pub fn write(&mut self, v: u8, mem: &mut [u8]) {
        let clk = v & 2 != 0;
        // With /HOLD low the part ignores its inputs.
        if v & 4 != 0 {
            if v & 8 != 0 {
                // Deselected: the operation ends.
                (self.bits, self.opcode, self.so) = (0, 0, true);
                self.phase = Phase::Opcode;
            } else if clk && !self.clk {
                self.rising_edge(v & 1, mem);
            }
        }
        self.clk = clk;
    }

    fn rising_edge(&mut self, si: u8, mem: &mut [u8]) {
        self.bits += 1;
        match self.phase {
            Phase::Opcode => {
                self.opcode = self.opcode << 1 | si;
                if self.bits < 8 {
                    return;
                }
                match self.opcode {
                    0x04 => self.status &= !2,
                    0x06 => self.status |= 2,
                    _ => {}
                }
                self.phase = match self.opcode {
                    // WRSR
                    0x01 => Phase::Write,
                    // WRITE, READ
                    0x02 | 0x03 => Phase::Address,
                    // RDSR
                    0x05 => Phase::Read,
                    // WRDI, WREN and the opcodes the part lacks
                    _ => Phase::Standby,
                };
                self.shift = if self.opcode == 0x05 { self.status } else { 0 };
                self.addr = 0;
            }
            Phase::Address => {
                self.addr = self.addr << 1 | si as u16;
                if self.bits < 16 {
                    return;
                }
                if self.opcode & 1 != 0 {
                    self.shift = mem[self.addr as usize];
                    self.phase = Phase::Read;
                } else {
                    self.shift = 0;
                    self.phase = Phase::Write;
                }
            }
            Phase::Write => {
                self.shift = self.shift << 1 | si;
                if self.bits < 8 {
                    return;
                }
                if self.opcode & 1 != 0 {
                    // WRSR sets only BP0 and BP1, and ends the operation.
                    self.status = self.status & 2 | self.shift & 0x0c;
                    self.phase = Phase::Standby;
                } else {
                    // BP1-BP0 protect the upper quarter, half or all of it.
                    let protected = [SIZE, 0xc000, 0x8000, 0][self.status as usize >> 2 & 3];
                    if self.status & 2 != 0 && (self.addr as usize) < protected {
                        mem[self.addr as usize] = self.shift;
                    }
                    self.shift = 0;
                    // A sequential write wraps within its 128-byte page.
                    self.addr = self.addr & !0x7f | self.addr.wrapping_add(1) & 0x7f;
                }
            }
            Phase::Read => {
                self.so = self.shift >> (8 - self.bits) & 1 != 0;
                if self.bits < 8 {
                    return;
                }
                if self.opcode == 0x03 {
                    self.addr = self.addr.wrapping_add(1);
                    self.shift = mem[self.addr as usize];
                }
            }
            Phase::Standby => {}
        }
        self.bits = 0;
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bool(self.clk);
        w.bool(self.so);
        w.u8(self.status);
        w.u8(self.opcode);
        w.u8(self.shift);
        w.u16(self.addr);
        w.u8(self.bits);
        w.u8(self.phase as u8);
    }

    pub fn load(r: &mut StateReader) -> Self {
        let mut s = Self {
            clk: r.bool(),
            so: r.bool(),
            status: r.u8() & 0x0e,
            opcode: r.u8(),
            shift: r.u8(),
            addr: r.u16(),
            bits: r.u8() & 15,
            phase: Phase::Opcode,
        };
        s.phase = match r.u8() {
            1 => Phase::Address,
            2 => Phase::Write,
            3 => Phase::Read,
            4 => Phase::Standby,
            _ => Phase::Opcode,
        };
        s
    }
}
