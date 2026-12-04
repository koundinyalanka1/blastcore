//! 93C46 serial EEPROM on Game Gear sports cartridges (World Series Baseball,
//! Majors Pro Baseball): 64 16-bit words behind a Microwire interface. The
//! game maps it at $8000 through bit 3 of $FFFC; writes there drive chip
//! select (bit 2), clock (bit 1) and data in (bit 0), reads return chip
//! select, data out and the clock pin high. Behaviour follows Genesis Plus
//! GX (`eeprom_93c.c`), including its sequential reads (93C46B). The words
//! live in the first 128 bytes of the cartridge save RAM, low byte first.

use crate::state::{StateReader, StateWriter};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    /// Waiting for a start bit.
    #[default]
    Start,
    /// Shifting in the 2-bit command and 6-bit address.
    Opcode,
    Write,
    Read,
    /// Command done; waits for chip select to drop.
    Standby,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Eeprom {
    /// Mapped at $8000.
    pub enabled: bool,
    cs: bool,
    clk: bool,
    out: bool,
    bits: u8,
    write_enable: bool,
    opcode: u8,
    buffer: u16,
    step: Step,
}

impl Default for Eeprom {
    fn default() -> Self {
        Self {
            enabled: false,
            cs: false,
            clk: false,
            out: true,
            bits: 0,
            write_enable: false,
            opcode: 0,
            buffer: 0,
            step: Step::Start,
        }
    }
}

fn word(mem: &[u8], a: u8) -> u16 {
    let a = (a as usize & 0x3f) * 2;
    u16::from_le_bytes([mem[a], mem[a + 1]])
}

fn set_word(mem: &mut [u8], a: u8, v: u16) {
    let a = (a as usize & 0x3f) * 2;
    mem[a..a + 2].copy_from_slice(&v.to_le_bytes());
}

impl Eeprom {
    /// $FFFC: bit 3 maps the chip at $8000; bit 7 resets it (and unmaps it).
    pub fn control(&mut self, v: u8) {
        if v & 0x80 != 0 {
            *self = Self::default();
        } else {
            self.enabled = v & 8 != 0;
        }
    }

    pub fn read(&self) -> u8 {
        (self.cs as u8) << 2 | 2 | self.out as u8
    }

    /// The serial lines written at $8000; `mem` holds the 64 words.
    pub fn write(&mut self, v: u8, mem: &mut [u8]) {
        let (din, clk, cs) = (v & 1 != 0, v & 2 != 0, v & 4 != 0);
        if !cs {
            if self.cs {
                (self.out, self.step) = (true, Step::Start);
            }
        } else if clk && !self.clk {
            self.clock(din, mem);
        }
        (self.cs, self.clk) = (cs, clk);
    }

    /// One rising clock edge with chip select high.
    fn clock(&mut self, din: bool, mem: &mut [u8]) {
        match self.step {
            Step::Start if din => (self.opcode, self.bits, self.step) = (0, 0, Step::Opcode),
            Step::Opcode => {
                self.opcode |= (din as u8) << (7 - self.bits);
                self.bits += 1;
                if self.bits == 8 {
                    self.command(mem);
                }
            }
            Step::Write => {
                self.buffer |= (din as u16) << (15 - self.bits);
                self.bits += 1;
                if self.bits == 16 {
                    if self.write_enable {
                        if self.opcode & 0x40 != 0 {
                            set_word(mem, self.opcode, self.buffer);
                        } else {
                            for a in 0..64 {
                                set_word(mem, a, self.buffer);
                            }
                        }
                    }
                    self.step = Step::Standby;
                }
            }
            Step::Read => {
                self.out = self.buffer >> (15 - self.bits) & 1 != 0;
                self.bits += 1;
                if self.bits == 16 {
                    // Reading on continues with the next word.
                    self.opcode = self.opcode.wrapping_add(1);
                    (self.bits, self.buffer) = (0, word(mem, self.opcode));
                }
            }
            _ => {}
        }
    }

    fn command(&mut self, mem: &mut [u8]) {
        let a = self.opcode;
        self.bits = 0;
        self.step = Step::Standby;
        match a >> 6 {
            1 => (self.buffer, self.step) = (0, Step::Write),
            2 => (self.buffer, self.step, self.out) = (word(mem, a), Step::Read, false),
            3 if self.write_enable => set_word(mem, a, 0xffff),
            3 => {}
            // Extended commands: write all, erase all, write enable/disable.
            _ => match a >> 4 & 3 {
                1 => (self.buffer, self.step) = (0, Step::Write),
                2 if self.write_enable => mem[..128].fill(0xff),
                2 => {}
                e => self.write_enable = e == 3,
            },
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        let step = self.step as u8;
        let flags = [self.enabled, self.cs, self.clk, self.out, self.write_enable]
            .iter()
            .enumerate()
            .fold(0, |f, (i, &b)| f | (b as u8) << i);
        w.bytes(&[flags, self.bits, self.opcode, step]);
        w.u16(self.buffer);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        let mut b = [0; 4];
        r.bytes_into(&mut b);
        let bit = |i: u8| b[0] >> i & 1 != 0;
        (self.enabled, self.cs, self.clk) = (bit(0), bit(1), bit(2));
        (self.out, self.write_enable) = (bit(3), bit(4));
        self.bits = b[1];
        self.opcode = b[2];
        self.step = match b[3] {
            0 => Step::Start,
            1 => Step::Opcode,
            2 => Step::Write,
            3 => Step::Read,
            4 => Step::Standby,
            _ => {
                r.bad = true;
                Step::Start
            }
        };
        self.buffer = r.u16();
        r.bad |= self.bits >= 16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clock `n` bits of `v`, most significant first, with chip select high.
    fn send(e: &mut Eeprom, mem: &mut [u8], v: u32, n: u32) {
        for i in (0..n).rev() {
            let d = (v >> i & 1) as u8;
            e.write(4 | d, mem);
            e.write(6 | d, mem);
        }
    }

    fn deselect(e: &mut Eeprom, mem: &mut [u8]) {
        e.write(0, mem);
    }

    fn read_word(e: &mut Eeprom, mem: &mut [u8]) -> u16 {
        (0..16).fold(0, |v, _| {
            e.write(4, mem);
            e.write(6, mem);
            v << 1 | (e.read() & 1) as u16
        })
    }

    #[test]
    // Commands are grouped as start bit, opcode and address.
    #[allow(clippy::unusual_byte_groupings)]
    fn writes_need_enable_and_reads_continue_to_the_next_word() {
        let mut mem = vec![0xff; 0x8000];
        let mut e = Eeprom::default();
        e.control(0x08);
        assert!(e.enabled);
        assert_eq!(e.read(), 0x03, "idle: data out high, clock pin high");
        // Write while disabled: ignored.
        send(&mut e, &mut mem, 0b1_01_000011, 9);
        send(&mut e, &mut mem, 0x1234, 16);
        deselect(&mut e, &mut mem);
        assert_eq!(word(&mem, 3), 0xffff);
        // Enable (00 11xxxx), then write word 3 and word 4.
        send(&mut e, &mut mem, 0b1_00_110000, 9);
        deselect(&mut e, &mut mem);
        for (a, v) in [(3, 0x1234), (4, 0xabcd)] {
            send(&mut e, &mut mem, 0b1_01_000000 | a, 9);
            send(&mut e, &mut mem, v, 16);
            deselect(&mut e, &mut mem);
        }
        assert_eq!(&mem[6..10], &[0x34, 0x12, 0xcd, 0xab], "low byte first");
        // Read word 3; the dummy 0 comes right after the address.
        send(&mut e, &mut mem, 0b1_10_000011, 9);
        assert_eq!(e.read() & 1, 0);
        assert_eq!(read_word(&mut e, &mut mem), 0x1234);
        assert_eq!(read_word(&mut e, &mut mem), 0xabcd);
        deselect(&mut e, &mut mem);
        assert_eq!(e.read(), 0x03);
        // Erase word 4, then erase all after disabling: kept.
        send(&mut e, &mut mem, 0b1_11_000100, 9);
        deselect(&mut e, &mut mem);
        assert_eq!(word(&mem, 4), 0xffff);
        send(&mut e, &mut mem, 0b1_00_000000, 9);
        deselect(&mut e, &mut mem);
        send(&mut e, &mut mem, 0b1_00_100000, 9);
        deselect(&mut e, &mut mem);
        assert_eq!(word(&mem, 3), 0x1234);
        let mut w = StateWriter::new();
        e.save(&mut w);
        let mut back = Eeprom::default();
        let mut r = StateReader::new(&w.buf);
        back.load(&mut r);
        assert!(!r.bad && r.at_end());
        assert_eq!(back, e);
        e.control(0x88);
        assert_eq!(e, Eeprom::default(), "reset also unmaps");
    }
}
