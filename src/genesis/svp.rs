//! Sega Virtua Processor (SVP), the chip in Virtua Racing's cartridge: a
//! Samsung SSP1601 16-bit DSP, 128 KiB of DRAM and a memory controller that
//! the DSP programs through its external registers.
//!
//! The hardware follows notaz's SVP notes (GPGX `core/cart_hw/svp/svpdoc.txt`,
//! after Tasco Deluxe's guides). No SVP timing has been measured on hardware,
//! so the schedule is GPGX's, which the game is known to run correctly with:
//! [`LINE_CYCLES`] DSP instructions after each video line, a jump costing one
//! more, and the four polling loops of Virtua Racing's program parking the
//! DSP until the 68000 writes what they wait for.
//!
//! The DSP's program memory is 64K words: instruction RAM (IRAM) at
//! `$000-$3FF` and the first 128 KiB of the cartridge ROM above it, copied at
//! reset. Its external memory, reached through the `PMx` registers, holds the
//! whole ROM, the DRAM (word address `$180000`) and the IRAM (`$1C8000`).
//!
//! On the 68000 bus the DRAM is at `$300000-$31FFFF`, two "cell arrange"
//! views of its first 64 KiB at `$390000` and `$3A0000` read linear bitmaps as
//! VDP tiles, and the DSP's `XST` command register and its status are at
//! `$A15000-$A15005`.

use crate::state::{StateReader, StateWriter};

/// DSP instructions run after each video line (GPGX `SVP_cycles`): about
/// 12.6 million a second on NTSC.
pub const LINE_CYCLES: i32 = 800;

/// The DSP waits for the 68000 to write `XST`.
const WAIT_XST: u8 = 1;
/// The DSP waits for a 68000 word write to `$30FE06` or `$30FE08`.
const WAIT_FE06: u8 = 2;
const WAIT_FE08: u8 = 4;

const FLAG_L: u16 = 0x1000;
const FLAG_Z: u16 = 0x2000;
const FLAG_V: u16 = 0x4000;
const FLAG_N: u16 = 0x8000;

/// Register numbers in the instruction encoding.
const REG_A: usize = 3;
const REG_P: usize = 7;
/// Index of `XST` among the memory registers PM0, PM1, PM2, XST, PM4.
const PM_XST: usize = 3;
const PM_4: usize = 4;

#[derive(Clone)]
pub struct Svp {
    /// DSP program memory: IRAM, then ROM words `$400-$FFFF`.
    prog: Box<[u16; 0x10000]>,
    /// 64K words of DRAM.
    dram: Box<[u16; 0x10000]>,
    /// The DSP's two internal RAM banks: RAM0 at 0-255, RAM1 at 256-511.
    ram: [u16; 512],
    /// Pointer registers r0-r7 (r0-r3 index RAM0, r4-r7 RAM1).
    r: [u8; 8],
    x: u16,
    y: u16,
    /// Accumulator; register A is its upper word, AL its lower.
    a: u32,
    st: u16,
    stack: [u16; 6],
    sp: u16,
    pc: u16,
    /// PM0, PM1, PM2, XST and PM4 as plain registers.
    pm: [u16; 5],
    /// Memory controller word: mode in the upper half, address in the lower.
    pmc: u32,
    /// Programmed accesses of PM0-PM4, for reading and for writing.
    pmac: [[u32; 5]; 2],
    /// PMC has its address and waits for the mode word.
    pmc_addr: bool,
    /// PMC is complete: the next blind PMx access programs that register.
    pmc_set: bool,
    wait: u8,
    /// The last program word fetched, opcode or immediate.
    last: u16,
}

/// True if the cartridge carries the SVP (GPGX checks "SV" at `$1C8`).
pub fn present(rom: &[u8]) -> bool {
    rom.get(0x1c8..0x1ca) == Some(b"SV")
}

fn rom_word(rom: &[u8], word: usize) -> u16 {
    match rom.get(word * 2..word * 2 + 2) {
        Some(b) => u16::from_be_bytes([b[0], b[1]]),
        None => 0,
    }
}

/// Auto-increment of a memory register's mode word, in words.
fn increment(mode: u16) -> u32 {
    let n = (mode >> 11) & 7;
    if n == 0 {
        return 0;
    }
    let inc = 1u32 << if n == 7 { 7 } else { n - 1 };
    if mode & 0x8000 != 0 {
        inc.wrapping_neg()
    } else {
        inc
    }
}

/// Over-write mode: only the non-zero nibbles of `v` are written.
fn overwrite(dst: u16, v: u16) -> u16 {
    let mut out = dst;
    for mask in [0xf000, 0x0f00, 0x00f0, 0x000f] {
        if v & mask != 0 {
            out = out & !mask | v & mask;
        }
    }
    out
}

impl Svp {
    pub fn new(rom: &[u8]) -> Self {
        let mut s = Self {
            prog: vec![0; 0x10000].into_boxed_slice().try_into().unwrap(),
            dram: vec![0; 0x10000].into_boxed_slice().try_into().unwrap(),
            ram: [0; 512],
            r: [0; 8],
            x: 0,
            y: 0,
            a: 0,
            st: 0,
            stack: [0; 6],
            sp: 0,
            pc: 0,
            pm: [0; 5],
            pmc: 0,
            pmac: [[0; 5]; 2],
            pmc_addr: false,
            pmc_set: false,
            wait: 0,
            last: 0,
        };
        s.reset(rom);
        s
    }

    /// Reset: the DSP restarts at `$400` and the ROM part of its program
    /// memory is reloaded. IRAM, DRAM and the other registers keep their
    /// contents.
    pub fn reset(&mut self, rom: &[u8]) {
        for (w, p) in self.prog.iter_mut().enumerate().skip(0x400) {
            *p = rom_word(rom, w);
        }
        self.wait = 0;
        self.pmc_addr = false;
        self.pmc_set = false;
        self.pc = 0x400;
        self.sp = 0;
        self.st = 0;
    }

    /// Run the DSP for one video line.
    pub fn run(&mut self, rom: &[u8]) {
        let mut budget = LINE_CYCLES;
        loop {
            budget -= self.step(rom, budget);
            if budget <= 0 || self.wait != 0 {
                break;
            }
        }
    }

    fn fetch(&mut self) -> u16 {
        let w = self.prog[self.pc as usize];
        self.pc = self.pc.wrapping_add(1);
        self.last = w;
        w
    }

    /// Product register: X times Y times 2, signed.
    fn p(&self) -> u32 {
        (self.x as i16 as i32)
            .wrapping_mul(self.y as i16 as i32)
            .wrapping_mul(2) as u32
    }

    /// Z and N from a 32-bit result; arithmetic also clears L and V.
    fn flags(&mut self, v: u32, arith: bool) {
        self.st &= !(FLAG_Z | FLAG_N | if arith { FLAG_L | FLAG_V } else { 0 });
        if v == 0 {
            self.st |= FLAG_Z;
        } else {
            self.st |= (v >> 16) as u16 & FLAG_N;
        }
    }

    /// The ALU operation in bits 13-15 of `op` on the accumulator.
    // Keep the accumulator in the interpreter loop across ALU operations.
    #[inline(always)]
    fn alu(&mut self, op: u16, v: u32) {
        match op >> 13 {
            1 => {
                self.a = self.a.wrapping_sub(v);
                self.flags(self.a, true);
            }
            3 => self.flags(self.a.wrapping_sub(v), true),
            4 => {
                self.a = self.a.wrapping_add(v);
                self.flags(self.a, true);
            }
            5 => {
                self.a &= v;
                self.flags(self.a, false);
            }
            6 => {
                self.a |= v;
                self.flags(self.a, false);
            }
            7 => {
                self.a ^= v;
                self.flags(self.a, false);
            }
            _ => {}
        }
    }

    fn cond(&self, op: u16) -> bool {
        match op & 0xf0 {
            0x00 => true,
            0x50 => (self.st ^ (op << 5)) & FLAG_Z == 0,
            0x70 => (self.st ^ (op << 7)) & FLAG_N == 0,
            _ => false,
        }
    }

    /// A taken branch or a write to PC costs two cycles in total.
    fn jump(&mut self, to: u16) -> i32 {
        self.pc = to;
        2
    }

    fn push(&mut self, v: u16) {
        if self.sp >= 6 {
            self.sp = 0;
        }
        self.stack[self.sp as usize] = v;
        self.sp += 1;
    }

    fn pop(&mut self) -> u16 {
        self.sp = if self.sp == 0 { 5 } else { self.sp - 1 };
        self.stack[self.sp as usize]
    }

    fn read_reg(&mut self, r: usize, rom: &[u8]) -> u16 {
        match r {
            0 => 0xffff,
            1 => self.x,
            2 => self.y,
            3 => (self.a >> 16) as u16,
            4 => self.st,
            5 => self.pop(),
            6 => self.pc,
            7 => (self.p() >> 16) as u16,
            8..=12 => self.pm_read(r - 8, rom),
            14 => self.pmc_read(),
            15 => {
                // A blind read of AL cancels a half-set PMC.
                if self.last == 0x000f {
                    self.pmc_addr = false;
                    self.pmc_set = false;
                }
                self.a as u16
            }
            _ => 0,
        }
    }

    fn write_reg(&mut self, r: usize, v: u16) -> i32 {
        match r {
            1 => self.x = v,
            2 => self.y = v,
            3 => self.a = self.a & 0xffff | (v as u32) << 16,
            4 => self.st = v,
            5 => self.push(v),
            6 => return self.jump(v),
            8..=12 => self.pm_write(r - 8, v),
            14 => self.pmc_write(v),
            15 => self.a = self.a & 0xffff_0000 | v as u32,
            _ => {}
        }
        1
    }

    fn pmc_read(&mut self) -> u16 {
        let l = self.pmc as u16;
        if self.pmc_addr {
            self.pmc_set = true;
            self.pmc_addr = false;
            (l << 4) & 0xfff0 | (l >> 4) & 0xf
        } else {
            self.pmc_addr = true;
            l
        }
    }

    fn pmc_write(&mut self, v: u16) {
        if self.pmc_addr {
            self.pmc_set = true;
            self.pmc_addr = false;
            self.pmc = self.pmc & 0xffff | (v as u32) << 16;
        } else {
            self.pmc_addr = true;
            self.pmc = self.pmc & 0xffff_0000 | v as u32;
        }
    }

    /// A memory access through PMx, or None when the register acts as a
    /// plain register (PM0-XST with ST bits 5 and 6 clear).
    fn pm_access(&mut self, reg: usize, write: bool, v: u16, rom: &[u8]) -> Option<u16> {
        let w = write as usize;
        if self.pmc_set {
            // Only a blind access (`ld -, PMx` or `ld PMx, -`) programs the
            // register; any other access cancels the set PMC.
            self.pmc_set = false;
            if self.last & 0xff0f == 0 || self.last & 0xfff0 == 0 {
                self.pmac[w][reg] = self.pmc;
            }
            return Some(0);
        }
        self.pmc_addr = false;
        if reg != PM_4 && self.st & 0x60 == 0 {
            return None;
        }
        let pmac = self.pmac[w][reg];
        let (addr, mode) = (pmac as u16 as usize, (pmac >> 16) as u16);
        let out = if write {
            if mode & 0x43ff == 0x0018 {
                let d = &mut self.dram[addr];
                *d = if mode & 0x400 != 0 {
                    overwrite(*d, v)
                } else {
                    v
                };
                self.pmac[1][reg] = pmac.wrapping_add(increment(mode));
            } else if mode & 0xfbff == 0x4018 {
                // Cell increment: +1 from an even address, +31 from an odd one.
                let d = &mut self.dram[addr];
                *d = if mode & 0x400 != 0 {
                    overwrite(*d, v)
                } else {
                    v
                };
                self.pmac[1][reg] = pmac.wrapping_add(if addr & 1 != 0 { 31 } else { 1 });
            } else if mode & 0x47ff == 0x001c {
                self.prog[addr & 0x3ff] = v;
                self.pmac[1][reg] = pmac.wrapping_add(increment(mode));
            }
            0
        } else if mode & 0xfff0 == 0x0800 {
            self.pmac[0][reg] = pmac.wrapping_add(1);
            rom_word(rom, addr | ((mode as usize & 0xf) << 16))
        } else if mode & 0x47ff == 0x0018 {
            self.pmac[0][reg] = pmac.wrapping_add(increment(mode));
            self.dram[addr]
        } else {
            0
        };
        // PMC then reads back the register just used.
        self.pmc = self.pmac[w][reg];
        Some(out)
    }

    fn pm_read(&mut self, reg: usize, rom: &[u8]) -> u16 {
        // Word address of the instruction reading, for the polling loops.
        let at = self.pc.wrapping_sub(1);
        if let Some(v) = self.pm_access(reg, false, 0, rom) {
            if reg == PM_4 && v == 0 {
                match at {
                    0x042a => self.wait |= WAIT_FE08,
                    0x2789 => self.wait |= WAIT_FE06,
                    _ => {}
                }
            }
            return v;
        }
        let v = self.pm[reg];
        if reg == 0 {
            if v & 2 == 0 && matches!(at, 0x0400 | 0xc28f) {
                self.wait |= WAIT_XST;
            }
            self.pm[0] &= !2;
        }
        v
    }

    fn pm_write(&mut self, reg: usize, v: u16) {
        if self.pm_access(reg, true, v, &[]).is_some() {
            return;
        }
        if reg == PM_XST {
            self.pm[0] |= 1;
        }
        self.pm[reg] = v;
    }

    /// `(rX)` with modifier `m`: none, `+!`, `-` or `+` (the last two modulo
    /// 2^RPL when ST's RPL bits are set); r3 and r7 address words 0-3.
    fn ptr_read(&mut self, ri: usize, bank: usize, m: usize) -> u16 {
        let base = bank * 256;
        if ri == 3 {
            return self.ram[base + m];
        }
        let reg = bank * 4 + ri;
        let p = self.r[reg];
        let v = self.ram[base + p as usize];
        self.r[reg] = match m {
            0 => p,
            1 => p.wrapping_add(1),
            _ => {
                let next = if m == 3 {
                    p.wrapping_add(1)
                } else {
                    p.wrapping_sub(1)
                };
                match self.st & 7 {
                    0 => next,
                    rpl => {
                        let mask = (1u8 << rpl) - 1;
                        p & !mask | next & mask
                    }
                }
            }
        };
        v
    }

    /// A write through `(rX)`: `+` and `+!` both increment, without modulo.
    fn ptr_write(&mut self, ri: usize, bank: usize, m: usize, v: u16) {
        let base = bank * 256;
        if ri == 3 {
            self.ram[base + m] = v;
            return;
        }
        let reg = bank * 4 + ri;
        let p = self.r[reg];
        self.ram[base + p as usize] = v;
        self.r[reg] = match m {
            0 => p,
            2 => p.wrapping_sub(1),
            _ => p.wrapping_add(1),
        };
    }

    /// `((rX))`: the program word at the address in `(rX)`, which then
    /// increments. Only plain r0-r2/r4-r6 and r3/r7 with an offset are valid.
    fn ptr2_read(&mut self, ri: usize, bank: usize, m: usize) -> u16 {
        let i = match (ri, m) {
            (3, _) => bank * 256 + m,
            (_, 0) => bank * 256 + self.r[bank * 4 + ri] as usize,
            _ => return 0,
        };
        let at = self.ram[i];
        self.ram[i] = at.wrapping_add(1);
        self.prog[at as usize]
    }

    /// Pointer operand fields of `op`: (index, bank, modifier).
    fn ptr_fields(op: u16) -> (usize, usize, usize) {
        (
            op as usize & 3,
            (op as usize >> 8) & 1,
            (op as usize >> 2) & 3,
        )
    }

    fn ptr_reg(op: u16) -> usize {
        (op as usize >> 6) & 4 | op as usize & 3
    }

    /// Execute an instruction or a run of identical shifts within the line budget.
    fn step(&mut self, rom: &[u8], budget: i32) -> i32 {
        let op = self.fetch();
        let d = (op as usize >> 4) & 15;
        let s = op as usize & 15;
        match op >> 9 {
            // ld d, s
            0x00 => match op {
                0 => {}
                0x0065 => {
                    // ld PC, STACK (return)
                    let pc = self.pop();
                    return self.jump(pc);
                }
                0x0037 => self.a = self.p(), // ld A, P moves all 32 bits
                _ => {
                    let v = self.read_reg(s, rom);
                    return self.write_reg(d, v);
                }
            },
            // ld d, (ri)
            0x01 => {
                let (ri, bank, m) = Self::ptr_fields(op);
                let v = self.ptr_read(ri, bank, m);
                if d == REG_A {
                    self.a = self.a & 0xffff | (v as u32) << 16;
                } else {
                    return self.write_reg(d, v);
                }
            }
            // ld (ri), s
            0x02 => {
                let v = if d == REG_A {
                    (self.a >> 16) as u16
                } else {
                    self.read_reg(d, rom)
                };
                let (ri, bank, m) = Self::ptr_fields(op);
                self.ptr_write(ri, bank, m, v);
            }
            // ld A, adr
            0x03 => self.a = self.a & 0xffff | (self.ram[op as usize & 0x1ff] as u32) << 16,
            // ldi d, imm
            0x04 => {
                let v = self.fetch();
                return self.write_reg(d, v);
            }
            // ld d, ((ri))
            0x05 => {
                let (ri, bank, m) = Self::ptr_fields(op);
                let v = self.ptr2_read(ri, bank, m);
                return self.write_reg(d, v);
            }
            // ldi (ri), imm
            0x06 => {
                let v = self.fetch();
                let (ri, bank, m) = Self::ptr_fields(op);
                self.ptr_write(ri, bank, m, v);
            }
            // ld adr, A
            0x07 => self.ram[op as usize & 0x1ff] = (self.a >> 16) as u16,
            // ld d, ri
            0x09 => {
                let v = self.r[Self::ptr_reg(op)] as u16;
                return self.write_reg(d, v);
            }
            // ld ri, s
            0x0a => {
                let v = self.read_reg(d, rom);
                self.r[Self::ptr_reg(op)] = v as u8;
            }
            // ldi ri, simm
            0x0c..=0x0f => self.r[(op as usize >> 8) & 7] = op as u8,
            // OP A, s: P and A take part with all 32 bits
            0x10 | 0x30 | 0x40 | 0x50 | 0x60 | 0x70 => {
                let v = match s {
                    REG_P => self.p(),
                    REG_A => self.a,
                    _ => (self.read_reg(s, rom) as u32) << 16,
                };
                self.alu(op, v);
            }
            // OP A, (ri)
            0x11 | 0x31 | 0x41 | 0x51 | 0x61 | 0x71 => {
                let (ri, bank, m) = Self::ptr_fields(op);
                let v = self.ptr_read(ri, bank, m);
                self.alu(op, (v as u32) << 16);
            }
            // OP A, adr
            0x13 | 0x33 | 0x43 | 0x53 | 0x63 | 0x73 => {
                let v = self.ram[op as usize & 0x1ff];
                self.alu(op, (v as u32) << 16);
            }
            // OPi A, imm
            0x14 | 0x34 | 0x44 | 0x54 | 0x64 | 0x74 => {
                let v = self.fetch();
                self.alu(op, (v as u32) << 16);
            }
            // OP A, ((ri))
            0x15 | 0x35 | 0x45 | 0x55 | 0x65 | 0x75 => {
                let (ri, bank, m) = Self::ptr_fields(op);
                let v = self.ptr2_read(ri, bank, m);
                self.alu(op, (v as u32) << 16);
            }
            // OP A, ri
            0x19 | 0x39 | 0x49 | 0x59 | 0x69 | 0x79 => {
                let v = self.r[Self::ptr_reg(op)];
                self.alu(op, (v as u32) << 16);
            }
            // OPi simm
            0x1c | 0x3c | 0x4c | 0x5c | 0x6c | 0x7c => self.alu(op, (op as u32 & 0xff) << 16),
            // mpys, mpya, mld: accumulate the product of the previous
            // operands, then load X from (ri) and Y from (rj).
            0x1b | 0x4b | 0x5b => {
                match op >> 9 {
                    0x1b => {
                        self.a = self.a.wrapping_sub(self.p());
                        self.flags(self.a, false);
                    }
                    0x4b => {
                        self.a = self.a.wrapping_add(self.p());
                        self.flags(self.a, false);
                    }
                    _ => {
                        self.a = 0;
                        self.st &= 0x0fff;
                    }
                }
                let o = op as usize;
                self.x = self.ptr_read(o & 3, 0, (o >> 2) & 3);
                self.y = self.ptr_read((o >> 4) & 3, 1, (o >> 6) & 3);
            }
            // call cond, addr
            0x24 => {
                let to = self.fetch();
                if self.cond(op) {
                    self.push(self.pc);
                    return self.jump(to);
                }
            }
            // ld d, (A): program memory at A's upper word
            0x25 => {
                let v = self.prog[(self.a >> 16) as usize];
                return self.write_reg(d, v);
            }
            // bra cond, addr
            0x26 => {
                let to = self.fetch();
                if self.cond(op) {
                    return self.jump(to);
                }
            }
            // Consecutive unconditional shifts only expose the final
            // flags. Stop at a line boundary or after one parked step.
            0x48 if matches!(op, 0x9002 | 0x9003) => {
                let mut cycles = 1;
                let mut a = self.a;
                loop {
                    a = if op == 0x9003 {
                        a << 1
                    } else {
                        ((a as i32) >> 1) as u32
                    };
                    if cycles >= budget || self.wait != 0 || self.prog[self.pc as usize] != op {
                        break;
                    }
                    self.pc = self.pc.wrapping_add(1);
                    cycles += 1;
                }
                self.a = a;
                self.flags(a, false);
                return cycles;
            }
            // mod cond, op
            0x48 if self.cond(op) => {
                match op & 7 {
                    2 => self.a = ((self.a as i32) >> 1) as u32,
                    3 => self.a <<= 1,
                    6 => self.a = self.a.wrapping_neg(),
                    7 if (self.a as i32) < 0 => self.a = self.a.wrapping_neg(),
                    _ => {}
                }
                self.flags(self.a, false);
            }
            _ => {}
        }
        1
    }

    // ---- 68000 side ----

    /// The 64 KiB pages of the 68000's address space that
    /// [`Svp::read16`] answers, as a mask of bits `a >> 16`.
    pub const PAGES: u64 = 1 << 0x30 | 1 << 0x31 | 1 << 0x39 | 1 << 0x3a;

    /// A word of the DRAM (`$300000-$31FFFF`) or of a cell-arrange view
    /// (`$390000-$3AFFFF`); None elsewhere.
    pub fn read16(&self, a: u32) -> Option<u16> {
        let offset = match a & 0xff_0000 {
            0x30_0000 | 0x31_0000 => a & 0x1_fffe,
            0x39_0000 => (a & 0xe002) | ((a & 0x7c) << 6) | ((a & 0x1f80) >> 5),
            0x3a_0000 => (a & 0xf002) | ((a & 0x3c) << 6) | ((a & 0xfc0) >> 4),
            _ => return None,
        };
        Some(self.dram[offset as usize >> 1])
    }

    pub fn read8(&self, a: u32) -> Option<u8> {
        let w = self.read16(a & !1)?;
        Some(if a & 1 == 0 { (w >> 8) as u8 } else { w as u8 })
    }

    /// A 68000 word write; true if it hit the DRAM. A non-zero word at
    /// `$30FE06` or `$30FE08` releases the DSP polling it.
    pub fn write16(&mut self, a: u32, v: u16) -> bool {
        if !(0x30_0000..=0x31_ffff).contains(&a) {
            return false;
        }
        self.dram[(a as usize & 0x1_fffe) >> 1] = v;
        if v != 0 {
            match a {
                0x30_fe06 => self.wait &= !WAIT_FE06,
                0x30_fe08 => self.wait &= !WAIT_FE08,
                _ => {}
            }
        }
        true
    }

    /// A 68000 byte write; true if it hit the DRAM.
    pub fn write8(&mut self, a: u32, v: u8) -> bool {
        if !(0x30_0000..=0x31_ffff).contains(&a) {
            return false;
        }
        let w = &mut self.dram[(a as usize & 0x1_fffe) >> 1];
        *w = if a & 1 == 0 {
            *w & 0x00ff | (v as u16) << 8
        } else {
            *w & 0xff00 | v as u16
        };
        true
    }

    /// `$A15000-$A15005`: XST (mirrored at `$A15002`), then the status word
    /// whose bit 0 (the DSP wrote XST) clears when read. None elsewhere.
    pub fn reg_read16(&mut self, a: u32) -> Option<u16> {
        match a & 0xfe {
            0 | 2 => Some(self.pm[PM_XST]),
            4 => {
                let v = self.pm[0];
                self.pm[0] &= !1;
                Some(v)
            }
            _ => None,
        }
    }

    pub fn reg_read8(&mut self, a: u32) -> Option<u8> {
        let w = self.reg_read16(a & !1)?;
        Some(if a & 1 == 0 { (w >> 8) as u8 } else { w as u8 })
    }

    /// A 68000 word write to `$A15000` or `$A15002` sets XST and status bit
    /// 1 and releases a DSP waiting for it. Byte writes are ignored.
    pub fn reg_write16(&mut self, a: u32, v: u16) {
        if a & 0xfd == 0 {
            self.pm[PM_XST] = v;
            self.pm[0] |= 2;
            self.wait &= !WAIT_XST;
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16s(&self.prog[..0x400]);
        w.u16s(&self.dram[..]);
        w.u16s(&self.ram);
        w.bytes(&self.r);
        for v in [self.x, self.y, self.st, self.sp, self.pc, self.last] {
            w.u16(v);
        }
        w.u32(self.a);
        w.u16s(&self.stack);
        w.u16s(&self.pm);
        w.u32(self.pmc);
        for v in self.pmac.iter().flatten() {
            w.u32(*v);
        }
        w.bool(self.pmc_addr);
        w.bool(self.pmc_set);
        w.u8(self.wait);
    }

    pub fn load(&mut self, r: &mut StateReader) -> bool {
        r.u16s_into(&mut self.prog[..0x400]);
        r.u16s_into(&mut self.dram[..]);
        r.u16s_into(&mut self.ram);
        r.bytes_into(&mut self.r);
        for v in [
            &mut self.x,
            &mut self.y,
            &mut self.st,
            &mut self.sp,
            &mut self.pc,
            &mut self.last,
        ] {
            *v = r.u16();
        }
        self.a = r.u32();
        r.u16s_into(&mut self.stack);
        r.u16s_into(&mut self.pm);
        self.pmc = r.u32();
        for v in self.pmac.iter_mut().flatten() {
            *v = r.u32();
        }
        self.pmc_addr = r.bool();
        self.pmc_set = r.bool();
        self.wait = r.u8();
        !r.bad && self.sp <= 6 && self.wait & !7 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 MiB ROM with the SVP header whose DSP program (word `$400` on) is
    /// `code`.
    fn machine(code: &[u16]) -> (Svp, Vec<u8>) {
        let mut rom = vec![0u8; 0x20_0000];
        rom[0x1c8..0x1ca].copy_from_slice(b"SV");
        for (i, w) in code.iter().enumerate() {
            rom[0x800 + i * 2..0x802 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        (Svp::new(&rom), rom)
    }

    /// Step until the DSP reaches word address `end`.
    fn run_to(s: &mut Svp, rom: &[u8], end: u16) {
        for _ in 0..100 {
            if s.pc == end {
                return;
            }
            s.step(rom, 1);
        }
        panic!("program did not reach {end:04x}, pc {:04x}", s.pc);
    }

    #[test]
    fn shifts_stop_at_budget_wait_and_pc_wrap() {
        for shift in [0x9002, 0x9003] {
            let (mut s, rom) = machine(&[shift; 6]);
            s.a = 0x8000_0003;
            s.st = FLAG_L | FLAG_V | FLAG_Z;
            s.pc = 0xffff;
            s.prog[0xffff] = shift;
            s.prog[0] = shift;
            s.prog[1] = shift;
            let mut single = s.clone();
            assert_eq!(s.step(&rom, 2), 2);
            for _ in 0..2 {
                assert_eq!(single.step(&rom, 1), 1);
            }
            assert_eq!((s.a, s.st, s.pc, s.last), (single.a, single.st, 1, shift));
            s.pc = 0x400;
            s.wait = WAIT_XST;
            s.run(&rom);
            assert_eq!(s.pc, 0x401);
            s.wait = 0;
            assert_eq!(s.step(&rom, 10), 5);
            assert_eq!(s.pc, 0x406);
        }
    }

    #[test]
    fn accumulator_indirect_loads_preserve_the_low_word_and_return_pops_pc() {
        let (mut s, rom) = machine(&[0x0234, 0x0435, 0x0065]);
        // ld A,(r0+!), ld (r1+!),A and ld PC,STACK.
        s.a = 0xaaaa_1357;
        s.r[0] = 9;
        s.r[1] = 12;
        s.ram[9] = 0x8001;
        s.push(0x1234);
        assert_eq!(s.step(&rom, 1), 1);
        assert_eq!((s.a, s.r[0]), (0x8001_1357, 10));
        assert_eq!(s.step(&rom, 1), 1);
        assert_eq!((s.ram[12], s.r[1]), (0x8001, 13));
        assert_eq!(s.step(&rom, 1), 2);
        assert_eq!((s.pc, s.sp, s.last), (0x1234, 0, 0x0065));
    }

    #[test]
    fn detects_the_svp_header() {
        let (_, rom) = machine(&[]);
        assert!(present(&rom));
        assert!(!present(&rom[..0x1c9]));
        assert!(!present(&[0u8; 0x200]));
    }

    #[test]
    fn alu_flags_and_32_bit_operands() {
        let code = [
            0x0830, 1, // ldi A, 1: the upper word only
            0x2800, 2, // subi A, 2
            0x0810, 3, // ldi X, 3
            0x0820, 5,      // ldi Y, 5
            0x0037, // ld A, P: all 32 bits of X * Y * 2
            0x8003, // add A, A: 32 bits
            0xb800, // andi 0
        ];
        let (mut s, rom) = machine(&code);
        run_to(&mut s, &rom, 0x404);
        assert_eq!(s.a, 0xffff_0000);
        assert_ne!(s.st & FLAG_N, 0);
        run_to(&mut s, &rom, 0x40a);
        assert_eq!(s.a, 60);
        assert_eq!(s.st & (FLAG_N | FLAG_Z), 0);
        run_to(&mut s, &rom, 0x40b);
        assert_eq!((s.a, s.st & FLAG_Z), (0, FLAG_Z));
    }

    #[test]
    fn accumulator_shifts_negation_and_abs() {
        let code = [
            0x0830, 0xfffe, // ldi A, -2
            0x9002, // sar: -1
            0x9007, // abs: 1
            0x9003, // shl: 2
            0x9006, // neg: -2
            0x9156, // neg if Z: not taken
        ];
        let (mut s, rom) = machine(&code);
        run_to(&mut s, &rom, 0x403);
        assert_eq!(s.a, 0xffff_0000);
        run_to(&mut s, &rom, 0x404);
        assert_eq!(s.a, 0x0001_0000);
        run_to(&mut s, &rom, 0x406);
        assert_eq!(s.a, 0xfffe_0000);
        assert_ne!(s.st & FLAG_N, 0);
        run_to(&mut s, &rom, 0x407);
        assert_eq!(s.a, 0xfffe_0000);
    }

    #[test]
    fn pointer_modifiers_modulo_and_fixed_r3() {
        let code = [
            0x0840, 2,      // ldi ST, 2: modulo 4
            0x1803, // ldi r0, 3
            0x021c, // ld X, (r0+): wraps to 0 within the window
            0x041b, // ld (r3|10), X: RAM0 word 2
            0x1904, // ldi r1, 4
            0x0229, // ld Y, (r1-): wraps to 7
            0x1a03, // ldi r2, 3
            0x0226, // ld Y, (r2+!): no modulo
            0x1803, // ldi r0, 3
            0x041c, // ld (r0+), X: writes never wrap
        ];
        let (mut s, rom) = machine(&code);
        s.ram[3] = 0x1234;
        run_to(&mut s, &rom, 0x404);
        assert_eq!((s.x, s.r[0]), (0x1234, 0));
        run_to(&mut s, &rom, 0x405);
        assert_eq!(s.ram[2], 0x1234);
        run_to(&mut s, &rom, 0x407);
        assert_eq!(s.r[1], 7);
        run_to(&mut s, &rom, 0x409);
        assert_eq!(s.r[2], 4);
        run_to(&mut s, &rom, 0x40b);
        assert_eq!(s.r[0], 4);
    }

    #[test]
    fn indirect_program_reads_and_multiply_accumulate() {
        let code = [
            0x0a10, // ld X, ((r0)): program word at RAM0[r0], which increments
            0x4a20, // ld Y, (A): program word at A's upper word
            0xb700, // mld (r4), (r0): A = 0, X = RAM0[r0], Y = RAM1[r4]
            0x9700, // mpya: A += X * Y * 2, load the next operands
            0x3700, // mpys: A -= X * Y * 2
        ];
        let (mut s, rom) = machine(&code);
        s.prog[0x10] = 0x7777;
        s.ram[0] = 0x10;
        s.prog[0x20] = 0x0003;
        s.a = 0x0020_0000;
        run_to(&mut s, &rom, 0x402);
        assert_eq!((s.x, s.y, s.ram[0]), (0x7777, 3, 0x11));
        s.ram[0] = 6;
        s.ram[256] = 0xfffe; // -2
        run_to(&mut s, &rom, 0x404);
        assert_eq!(s.a, (6 * -2 * 2i32) as u32);
        run_to(&mut s, &rom, 0x405);
        assert_eq!(s.a, 0);
        assert_ne!(s.st & FLAG_Z, 0);
    }

    #[test]
    fn call_return_and_conditional_branches() {
        let code = [
            0x4800, 0x0405, // call $405
            0x4c00, 0x0408, // bra $408
            0x0000, //
            0x0830, 0x0000, // $405: ldi A, 0 (loads set no flags)
            0x0065, // ret
            0xb800, // $408: andi 0: Z
            0x4d70, 0x0400, // bra n=1: not taken
            0x4d50, 0x040e, // bra z=1, $40e
            0x0000, //
        ];
        let (mut s, rom) = machine(&code);
        run_to(&mut s, &rom, 0x405);
        assert_eq!((s.sp, s.stack[0]), (1, 0x402));
        run_to(&mut s, &rom, 0x402);
        assert_eq!(s.sp, 0);
        run_to(&mut s, &rom, 0x408);
        run_to(&mut s, &rom, 0x40e);
    }

    #[test]
    fn dram_through_pm_with_increment_overwrite_and_cell_modes() {
        let (mut s, rom) = machine(&[]);
        s.st = 0x60;
        // PM1 writes DRAM from word $0010, incrementing by 2.
        s.pmac[1][1] = 0x1018 << 16 | 0x0010;
        s.pm_write(1, 0xabcd);
        s.pm_write(1, 0x1234);
        assert_eq!((s.dram[0x10], s.dram[0x12]), (0xabcd, 0x1234));
        assert_eq!(s.pmc, 0x1018 << 16 | 0x0014);
        // Over-write mode keeps the old nibbles where the new ones are zero.
        s.pmac[1][2] = 0x0418 << 16 | 0x0010;
        s.pm_write(2, 0x0f00);
        assert_eq!(s.dram[0x10], 0xafcd);
        // Cell increment: +1 from an even address, +31 from an odd one.
        s.pmac[1][0] = 0x4018 << 16 | 0x0020;
        for v in 1..=3 {
            s.pm_write(0, v);
        }
        assert_eq!((s.dram[0x20], s.dram[0x21], s.dram[0x40]), (1, 2, 3));
        // PM4 reads backwards by 1.
        s.pmac[0][4] = 0x8818 << 16 | 0x0012;
        assert_eq!(s.pm_read(4, &rom), 0x1234);
        assert_eq!(s.pm_read(4, &rom), 0);
        assert_eq!(s.pmac[0][4] as u16, 0x0010);
        // Without ST bits 5 and 6, PM0-PM2 are plain registers.
        s.st = 0;
        s.pm_write(1, 0x4444);
        assert_eq!((s.pm[1], s.dram[0x14]), (0x4444, 0));
    }

    #[test]
    fn pmc_programs_a_register_through_a_blind_access() {
        let code = [
            0x08e0, 0x0040, // ldi PMC, $0040: address
            0x08e0, 0x0818, // ldi PMC, $0818: DRAM, increment 1
            0x00a0, // ld PM2, -: programs PM2 for writing
            0x08a0, 0x5555, // ldi PM2, $5555
            0x00e0, // ld PMC, -: $FFFF as the address of a new pair
            0x000e, // ld -, PMC: reads it back, rotated, and completes the pair
        ];
        let (mut s, rom) = machine(&code);
        s.st = 0x60;
        run_to(&mut s, &rom, 0x407);
        assert_eq!(s.pmac[1][2], 0x0818 << 16 | 0x0041);
        assert_eq!(s.dram[0x40], 0x5555);
        assert!(!s.pmc_addr && !s.pmc_set);
        assert_eq!(s.pmc, 0x0818 << 16 | 0x0041);
        run_to(&mut s, &rom, 0x408);
        assert!(s.pmc_addr && !s.pmc_set);
        run_to(&mut s, &rom, 0x409);
        assert!(!s.pmc_addr && s.pmc_set);
        assert_eq!(s.pmc as u16, 0xffff);
        s.pmc = 0x1234;
        s.pmc_set = false;
        s.pmc_addr = true;
        assert_eq!(s.pmc_read(), 0x2343);
    }

    #[test]
    fn rom_reads_and_iram_writes_through_pm() {
        let (mut s, mut rom) = machine(&[]);
        rom[0x1_2344..0x1_2346].copy_from_slice(&[0xbe, 0xef]);
        s.st = 0x20;
        s.pmac[0][1] = 0x0800 << 16 | 0x91a2;
        assert_eq!(s.pm_read(1, &rom), 0xbeef);
        assert_eq!(s.pmac[0][1] as u16, 0x91a3);
        // IRAM ($1C8000 words), increment 1.
        s.pmac[1][4] = 0x081c << 16 | 0x8005;
        s.pm_write(4, 0x4321);
        assert_eq!(s.prog[5], 0x4321);
    }

    #[test]
    fn xst_handshake_with_the_68000() {
        let (mut s, _rom) = machine(&[]);
        // The DSP writes XST: status bit 0, cleared by the 68000's read.
        s.pm_write(PM_XST, 0x55aa);
        assert_eq!(s.reg_read16(0xa1_5000), Some(0x55aa));
        assert_eq!(s.reg_read16(0xa1_5004), Some(1));
        assert_eq!(s.reg_read16(0xa1_5004), Some(0));
        // The 68000 writes XST: status bit 1, cleared by the DSP's PM0 read.
        s.wait = WAIT_XST;
        s.reg_write16(0xa1_5002, 0x1234);
        assert_eq!(s.wait, 0);
        assert_eq!(s.pm_read(PM_XST, &[]), 0x1234);
        assert_eq!(s.pm_read(0, &[]), 2);
        assert_eq!(s.pm_read(0, &[]), 0);
        assert_eq!(s.reg_read8(0xa1_5001), Some(0x34));
        assert_eq!(s.reg_read16(0xa1_5006), None);
        s.reg_write16(0xa1_5004, 0x9999);
        assert_eq!(s.pm[PM_XST], 0x1234);
    }

    #[test]
    fn dram_and_cell_views_on_the_68000_bus() {
        let (mut s, _rom) = machine(&[]);
        assert!(s.write16(0x30_0102, 0xa55a));
        assert!(s.write8(0x31_0001, 0x77));
        assert_eq!(s.read16(0x30_0102), Some(0xa55a));
        assert_eq!(s.read8(0x30_0103), Some(0x5a));
        assert_eq!(s.dram[0x8000], 0x0077);
        assert_eq!(s.read16(0x32_0000), None);
        assert!(!s.write16(0x39_0000, 1));
        // Cell view 1: byte address bits 2-6 pick the row, 7-12 the column.
        s.dram[0x82] = 0xbeef;
        assert_eq!(s.read16(0x39_0084), Some(0xbeef));
        // Cell view 2: bits 2-5 and 6-11.
        s.dram[3] = 0xcafe;
        assert_eq!(s.read16(0x3a_0042), Some(0xcafe));
        assert_eq!(s.read8(0x3a_0043), Some(0xfe));
        // A DSP polling $30FE06/$30FE08 is released by a non-zero word only.
        s.wait = WAIT_FE08 | WAIT_FE06;
        s.write16(0x30_fe08, 0);
        assert_eq!(s.wait, WAIT_FE08 | WAIT_FE06);
        s.write16(0x30_fe08, 1);
        s.write16(0x30_fe06, 1);
        assert_eq!(s.wait, 0);
    }

    #[test]
    fn polling_loop_parks_until_the_68000_writes_xst() {
        let code = [
            0x0038, // $400: ld A, PM0
            0xb802, // andi 2
            0x4d50, 0x0400, // bra z=1, $400
            0x0810, 0x0001, // ldi X, 1
            0x4c00, 0x0406, // bra $406
        ];
        let (mut s, rom) = machine(&code);
        s.run(&rom);
        assert_eq!((s.wait, s.pc), (WAIT_XST, 0x401));
        // Parked, the DSP runs one instruction per line.
        s.run(&rom);
        assert_eq!(s.pc, 0x402);
        s.reg_write16(0xa1_5000, 7);
        s.run(&rom);
        assert_eq!((s.x, s.wait), (1, 0));
    }

    #[test]
    fn a_line_runs_800_cycles_and_jumps_cost_one_more() {
        // $400: addi 1; bra $400 -- three cycles per pass.
        let (mut s, rom) = machine(&[0x9801, 0x4c00, 0x0400]);
        s.run(&rom);
        assert_eq!(s.a >> 16, 267);
    }

    #[test]
    fn state_round_trip() {
        let (mut s, rom) = machine(&[0x0830, 0x1234, 0x4c00, 0x0402]);
        s.dram[7] = 9;
        s.prog[3] = 4;
        s.run(&rom);
        let mut w = StateWriter::new();
        s.save(&mut w);
        let (mut t, _) = machine(&[]);
        assert!(t.load(&mut StateReader::new(&w.buf)));
        let mut w2 = StateWriter::new();
        t.save(&mut w2);
        assert_eq!(w.buf, w2.buf);
        assert_eq!((t.a >> 16, t.dram[7], t.prog[3]), (0x1234, 9, 4));
        assert!(!t.load(&mut StateReader::new(&w.buf[..100])));
    }
}
