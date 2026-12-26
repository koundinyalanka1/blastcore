//! Zilog Z80 interpreter, including undocumented opcodes and X/Y flags.

use crate::state::{StateReader, StateWriter};

pub trait Z80Bus {
    fn read(&mut self, addr: u16) -> u8;
    /// An opcode fetch (M1 cycle): an instruction's first byte, or the one
    /// after a prefix. A plain read unless the bus tells them apart.
    fn read_op(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }
    /// An operand fetch: an instruction's displacement or immediate byte.
    fn read_arg(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }
    /// Little-endian operand and data reads, in bus order. A mapper
    /// may combine them only when both addresses have no side effects.
    fn read_arg16(&mut self, addr: u16) -> u16 {
        u16::from_le_bytes([self.read_arg(addr), self.read_arg(addr.wrapping_add(1))])
    }
    fn read_data16(&mut self, addr: u16) -> u16 {
        u16::from_le_bytes([self.read(addr), self.read(addr.wrapping_add(1))])
    }
    /// PUSH writes the high byte first. Only ordinary RAM may combine
    /// these two writes. The address is the final stack pointer.
    fn push_word(&mut self, addr: u16, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        self.write(addr.wrapping_add(1), hi);
        self.write(addr, lo);
    }
    fn write(&mut self, addr: u16, value: u8);
    /// Timing context for a possible port access. The address includes
    /// any index prefix. An interrupt held off by EI can still be pending.
    fn port_instruction(&mut self, _pc: u16, _irq_pending: bool) {}
    fn input(&mut self, port: u16) -> u8;
    fn output(&mut self, port: u16, value: u8);
    /// Data bus value during an interrupt acknowledge.
    fn irq_vector(&mut self) -> u8 {
        0xff
    }
    /// `LD A,R` or `LD R,A`: the program reads or sets the refresh counter,
    /// which every opcode fetch advances. Nothing by default.
    fn refresh_access(&mut self) {}
    /// A taken `JR`, `DJNZ` or `JP` from the jump at `from` back to `to`
    /// (`to <= from`), or a step spent halted (`from == to`): where a pass
    /// of a wait loop can end. Nothing by default.
    fn jumped_back(&mut self, _from: u16, _to: u16) {}
}

/// Cycles an instruction takes on its untaken path (no branch, no repeat),
/// from its first bytes. GPGX adds these before the instruction's memory
/// accesses, so a Z80 access happens at this offset from the start.
pub fn base_cycles(code: [u8; 4]) -> u32 {
    base_cycles_of(|i| code[i])
}

/// `base_cycles`, reading the instruction's byte `i` as `byte(i)` only if
/// it needs it: the opcode, the byte after a prefix, the one after `ED`
/// under `DD` or `FD`, and the fourth after `DD CB` or `FD CB`.
#[inline]
pub fn base_cycles_of(mut byte: impl FnMut(usize) -> u8) -> u32 {
    let i = match byte(0) {
        0xcb => 256 + byte(1) as usize,
        0xed => 512 + byte(1) as usize,
        0xdd | 0xfd => match byte(1) {
            0xdd | 0xfd => return 4,
            0xed => return 4 + CYCLES[512 + byte(2) as usize] as u32,
            0xcb => 1024 + byte(3) as usize,
            op => 768 + op as usize,
        },
        op => op as usize,
    };
    CYCLES[i] as u32
}

/// `base_cycles` by group, 256 opcodes each: the least of four trial runs
/// (BC 1 or $100, flags clear or set) from memory holding only the
/// instruction's bytes, without the time GPGX adds after the accesses
/// (`Z80::step_inner`). `tests::base_cycles_match_trials_on_fresh_memory`
/// runs them again for every entry `base_cycles` returns. A table built at
/// first use would cost each lookup a check and the first one the build.
#[rustfmt::skip]
static CYCLES: [u8; 5 * 256] = [
    // Plain.
    4, 10, 7, 6, 4, 4, 7, 4, 4, 11, 7, 6, 4, 4, 7, 4,
    8, 10, 7, 6, 4, 4, 7, 4, 12, 11, 7, 6, 4, 4, 7, 4,
    7, 10, 16, 6, 4, 4, 7, 4, 7, 11, 16, 6, 4, 4, 7, 4,
    7, 10, 13, 6, 11, 11, 10, 4, 7, 11, 13, 6, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    7, 7, 7, 7, 7, 7, 4, 7, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
    5, 10, 10, 10, 10, 11, 7, 11, 5, 10, 10, 8, 10, 17, 7, 11,
    5, 10, 10, 11, 10, 11, 7, 11, 5, 4, 10, 11, 10, 8, 7, 11,
    5, 10, 10, 19, 10, 11, 7, 11, 5, 4, 10, 4, 10, 8, 7, 11,
    5, 10, 10, 4, 10, 11, 7, 11, 5, 6, 10, 4, 10, 8, 7, 11,
    // CB.
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 12, 8, 8, 8, 8, 8, 8, 8, 12, 8,
    8, 8, 8, 8, 8, 8, 12, 8, 8, 8, 8, 8, 8, 8, 12, 8,
    8, 8, 8, 8, 8, 8, 12, 8, 8, 8, 8, 8, 8, 8, 12, 8,
    8, 8, 8, 8, 8, 8, 12, 8, 8, 8, 8, 8, 8, 8, 12, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    8, 8, 8, 8, 8, 8, 15, 8, 8, 8, 8, 8, 8, 8, 15, 8,
    // ED.
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    12, 12, 15, 20, 8, 14, 8, 9, 12, 12, 15, 20, 8, 14, 8, 9,
    12, 12, 15, 20, 8, 14, 8, 9, 12, 12, 15, 20, 8, 14, 8, 9,
    12, 12, 15, 20, 8, 14, 8, 18, 12, 12, 15, 20, 8, 14, 8, 18,
    12, 12, 15, 20, 8, 14, 8, 8, 12, 12, 15, 20, 8, 14, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    16, 16, 16, 16, 8, 8, 8, 8, 16, 16, 16, 16, 8, 8, 8, 8,
    16, 16, 16, 16, 8, 8, 8, 8, 16, 16, 16, 16, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    // DD/FD.
    8, 14, 11, 10, 8, 8, 11, 8, 8, 15, 11, 10, 8, 8, 11, 8,
    12, 14, 11, 10, 8, 8, 11, 8, 16, 15, 11, 10, 8, 8, 11, 8,
    11, 14, 20, 10, 9, 9, 12, 8, 11, 15, 20, 10, 9, 9, 12, 8,
    11, 14, 17, 10, 23, 23, 19, 8, 11, 15, 17, 10, 8, 8, 11, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    9, 9, 9, 9, 9, 9, 19, 9, 9, 9, 9, 9, 9, 9, 19, 9,
    19, 19, 19, 19, 19, 19, 8, 19, 8, 8, 8, 8, 9, 9, 19, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    8, 8, 8, 8, 9, 9, 19, 8, 8, 8, 8, 8, 9, 9, 19, 8,
    9, 14, 14, 14, 14, 15, 11, 15, 9, 14, 14, 23, 14, 21, 11, 15,
    9, 14, 14, 15, 14, 15, 11, 15, 9, 8, 14, 15, 14, 4, 11, 15,
    9, 14, 14, 23, 14, 15, 11, 15, 9, 8, 14, 8, 14, 12, 11, 15,
    9, 14, 14, 8, 14, 15, 11, 15, 9, 10, 14, 8, 14, 4, 11, 15,
    // DD/FD CB, by the opcode after the offset.
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
];

/// Opcodes that, after DD/FD, use IXH/IXL/IYH/IYL; GPGX's (MAME's) table
/// gives them one cycle more than the unprefixed form plus 4.
fn uses_index_half(op: u8) -> bool {
    let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
    match x {
        0 => matches!(z, 4..=6) && matches!(y, 4 | 5),
        1 => y != 6 && z != 6 && (matches!(y, 4 | 5) || matches!(z, 4 | 5)),
        2 => matches!(z, 4 | 5),
        _ => false,
    }
}

const CF: u8 = 0x01;
const NF: u8 = 0x02;
const PF: u8 = 0x04;
const XF: u8 = 0x08;
const HF: u8 = 0x10;
const YF: u8 = 0x20;
const ZF: u8 = 0x40;
const SF: u8 = 0x80;
const XY: u8 = XF | YF;

fn sz(v: u8) -> u8 {
    (v & (SF | XY)) | if v == 0 { ZF } else { 0 }
}

fn szp(v: u8) -> u8 {
    sz(v) | if v.count_ones() & 1 == 0 { PF } else { 0 }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Idx {
    Hl,
    Ix,
    Iy,
}

#[derive(Clone, Debug, Default)]
pub struct Z80 {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    /// Shadow A, F, B, C, D, E, H, L.
    pub alt: [u8; 8],
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    pub pc: u16,
    pub i: u8,
    pub r: u8,
    pub iff1: bool,
    pub iff2: bool,
    pub im: u8,
    pub halted: bool,
    /// Level-triggered maskable interrupt line.
    pub irq: bool,
    nmi_pending: bool,
    /// Interrupts held until the next instruction ends: `HOLD_INT` after
    /// `EI`, `HOLD_ALL` inside a DD/FD prefix chain.
    hold: u8,
    /// F as the last instruction found it. The Q latch, set when an
    /// instruction changes F, is `q`: only the saved state and `repeats`
    /// read it, so no instruction works it out.
    f_in: u8,
    /// MEMPTR, the internal address latch: `BIT n,(HL)` copies its high
    /// byte's bits 5 and 3 into the flags. Set as in GPGX (MAME's core).
    pub wz: u16,
    pub cycles: u64,
    /// `gpgx-parity`: T-states GPGX adds after the instruction's accesses.
    #[cfg(feature = "gpgx-parity")]
    gpgx_extra: u32,
}

/// `Z80::hold` after `EI`: the maskable interrupt waits one instruction.
const HOLD_INT: u8 = 1;
/// `Z80::hold` after a DD/FD prefix that another prefix follows: no
/// interrupt, not even NMI, is taken before the instruction ends.
const HOLD_ALL: u8 = 2;

impl Z80 {
    /// Power-on: AF and SP read `$FFFF` on an NMOS Z80.
    pub fn new() -> Self {
        let mut z = Self::default();
        z.reset();
        (z.a, z.f, z.f_in, z.sp) = (0xff, 0xff, 0xff, 0xffff);
        z
    }

    /// The /RESET line clears only PC, I, R, the interrupt state and HALT;
    /// AF, SP and the other registers keep their values (GPGX `z80_reset`).
    pub fn reset(&mut self) {
        self.pc = 0;
        self.i = 0;
        self.r = 0;
        self.iff1 = false;
        self.iff2 = false;
        self.im = 0;
        self.halted = false;
        self.hold = 0;
        self.nmi_pending = false;
        self.wz = 0;
    }

    /// The Q latch: 1 if the last instruction changed F.
    fn q(&self) -> u8 {
        u8::from(self.f != self.f_in)
    }

    /// Sets the Q latch: any F but this one stands for a set Q.
    fn set_q(&mut self, q: bool) {
        self.f_in = if q { !self.f } else { self.f };
    }

    /// Sets F from outside an instruction, as at power-on: the Q latch, which
    /// only instructions change, keeps its value.
    pub fn set_f(&mut self, f: u8) {
        let q = self.q() != 0;
        self.f = f;
        self.set_q(q);
    }

    pub fn nmi(&mut self) {
        self.nmi_pending = true;
    }

    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }
    pub fn set_bc(&mut self, v: u16) {
        [self.b, self.c] = v.to_be_bytes();
    }
    pub fn set_de(&mut self, v: u16) {
        [self.d, self.e] = v.to_be_bytes();
    }
    pub fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }
    pub fn set_af(&mut self, v: u16) {
        [self.a, self.f] = v.to_be_bytes();
    }

    fn inc_r(&mut self) {
        self.r = (self.r & 0x80) | (self.r.wrapping_add(1) & 0x7f);
    }

    fn fetch<B: Z80Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read_arg(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    /// An opcode byte (M1 cycle).
    fn fetch_op<B: Z80Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read_op(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16<B: Z80Bus>(&mut self, bus: &mut B) -> u16 {
        let value = bus.read_arg16(self.pc);
        self.pc = self.pc.wrapping_add(2);
        value
    }

    /// A taken `JR` or `DJNZ`, its displacement `d` fetched.
    #[inline(always)]
    fn jump_rel<B: Z80Bus>(&mut self, bus: &mut B, d: i8) {
        let from = self.pc.wrapping_sub(2);
        self.pc = self.pc.wrapping_add(d as u16);
        self.wz = self.pc;
        if d < -1 {
            bus.jumped_back(from, self.pc);
        }
    }

    fn read16<B: Z80Bus>(bus: &mut B, a: u16) -> u16 {
        bus.read_data16(a)
    }

    fn write16<B: Z80Bus>(bus: &mut B, a: u16, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        bus.write(a, lo);
        bus.write(a.wrapping_add(1), hi);
    }

    fn push<B: Z80Bus>(&mut self, bus: &mut B, v: u16) {
        self.sp = self.sp.wrapping_sub(2);
        bus.push_word(self.sp, v);
    }

    fn pop<B: Z80Bus>(&mut self, bus: &mut B) -> u16 {
        let v = Self::read16(bus, self.sp);
        self.sp = self.sp.wrapping_add(2);
        v
    }

    fn idx_reg(&self, x: Idx) -> u16 {
        match x {
            Idx::Hl => self.hl(),
            Idx::Ix => self.ix,
            Idx::Iy => self.iy,
        }
    }

    fn set_idx_reg(&mut self, x: Idx, v: u16) {
        match x {
            Idx::Hl => self.set_hl(v),
            Idx::Ix => self.ix = v,
            Idx::Iy => self.iy = v,
        }
    }

    fn rp(&self, p: u8, x: Idx) -> u16 {
        match p {
            0 => self.bc(),
            1 => self.de(),
            2 => self.idx_reg(x),
            _ => self.sp,
        }
    }

    fn set_rp(&mut self, p: u8, x: Idx, v: u16) {
        match p {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_idx_reg(x, v),
            _ => self.sp = v,
        }
    }

    /// Register 0..7 except 6; H/L become the index halves under a prefix.
    fn reg(&self, r: u8, x: Idx) -> u8 {
        match r {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => (self.idx_reg(x) >> 8) as u8,
            5 => self.idx_reg(x) as u8,
            _ => self.a,
        }
    }

    fn set_reg(&mut self, r: u8, x: Idx, v: u8) {
        match r {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => {
                let o = self.idx_reg(x);
                self.set_idx_reg(x, (o & 0xff) | (v as u16) << 8);
            }
            5 => {
                let o = self.idx_reg(x);
                self.set_idx_reg(x, (o & 0xff00) | v as u16);
            }
            _ => self.a = v,
        }
    }

    /// Address of `(HL)` or `(IX+d)`, fetching the displacement.
    fn mem_addr<B: Z80Bus>(&mut self, bus: &mut B, x: Idx) -> u16 {
        match x {
            Idx::Hl => self.hl(),
            _ => {
                let d = self.fetch(bus) as i8;
                self.wz = self.idx_reg(x).wrapping_add(d as u16);
                self.wz
            }
        }
    }

    fn cond(&self, y: u8) -> bool {
        let f = self.f;
        match y {
            0 => f & ZF == 0,
            1 => f & ZF != 0,
            2 => f & CF == 0,
            3 => f & CF != 0,
            4 => f & PF == 0,
            5 => f & PF != 0,
            6 => f & SF == 0,
            _ => f & SF != 0,
        }
    }

    fn alu(&mut self, op: u8, v: u8) {
        let a = self.a;
        match op {
            0 | 1 => {
                let c = if op == 1 { self.f & CF } else { 0 };
                let r = a as u16 + v as u16 + c as u16;
                let res = r as u8;
                self.f = sz(res)
                    | if (a ^ v ^ res) & 0x10 != 0 { HF } else { 0 }
                    | if (a ^ !v) & (a ^ res) & 0x80 != 0 {
                        PF
                    } else {
                        0
                    }
                    | if r > 0xff { CF } else { 0 };
                self.a = res;
            }
            2 | 3 | 7 => {
                let c = if op == 3 { self.f & CF } else { 0 };
                let r = (a as u16).wrapping_sub(v as u16).wrapping_sub(c as u16);
                let res = r as u8;
                self.f = (sz(res) & !XY)
                    | NF
                    | if (a ^ v ^ res) & 0x10 != 0 { HF } else { 0 }
                    | if (a ^ v) & (a ^ res) & 0x80 != 0 {
                        PF
                    } else {
                        0
                    }
                    | if r > 0xff { CF } else { 0 };
                if op == 7 {
                    self.f |= v & XY;
                } else {
                    self.f |= res & XY;
                    self.a = res;
                }
            }
            4 => {
                self.a &= v;
                self.f = szp(self.a) | HF;
            }
            5 => {
                self.a ^= v;
                self.f = szp(self.a);
            }
            _ => {
                self.a |= v;
                self.f = szp(self.a);
            }
        }
    }

    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.f = (self.f & CF)
            | sz(r)
            | if v & 0xf == 0xf { HF } else { 0 }
            | if v == 0x7f { PF } else { 0 };
        r
    }

    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.f = (self.f & CF)
            | sz(r)
            | NF
            | if v & 0xf == 0 { HF } else { 0 }
            | if v == 0x80 { PF } else { 0 };
        r
    }

    fn add16(&mut self, a: u16, b: u16) -> u16 {
        let r = a as u32 + b as u32;
        let res = r as u16;
        self.f = (self.f & (SF | ZF | PF))
            | ((res >> 8) as u8 & XY)
            | if (a ^ b ^ res) & 0x1000 != 0 { HF } else { 0 }
            | if r > 0xffff { CF } else { 0 };
        res
    }

    fn adc16(&mut self, a: u16, b: u16) -> u16 {
        let r = a as u32 + b as u32 + (self.f & CF) as u32;
        let res = r as u16;
        self.f = ((res >> 8) as u8 & (SF | XY))
            | if res == 0 { ZF } else { 0 }
            | if (a ^ b ^ res) & 0x1000 != 0 { HF } else { 0 }
            | if (a ^ !b) & (a ^ res) & 0x8000 != 0 {
                PF
            } else {
                0
            }
            | if r > 0xffff { CF } else { 0 };
        res
    }

    fn sbc16(&mut self, a: u16, b: u16) -> u16 {
        let r = (a as u32)
            .wrapping_sub(b as u32)
            .wrapping_sub((self.f & CF) as u32);
        let res = r as u16;
        self.f = ((res >> 8) as u8 & (SF | XY))
            | NF
            | if res == 0 { ZF } else { 0 }
            | if (a ^ b ^ res) & 0x1000 != 0 { HF } else { 0 }
            | if (a ^ b) & (a ^ res) & 0x8000 != 0 {
                PF
            } else {
                0
            }
            | if r > 0xffff { CF } else { 0 };
        res
    }

    fn rot(&mut self, op: u8, v: u8) -> u8 {
        let c = self.f & CF;
        let (r, nc) = match op {
            0 => (v.rotate_left(1), v >> 7),
            1 => (v.rotate_right(1), v & 1),
            2 => ((v << 1) | c, v >> 7),
            3 => ((v >> 1) | (c << 7), v & 1),
            4 => (v << 1, v >> 7),
            5 => ((v >> 1) | (v & 0x80), v & 1),
            6 => ((v << 1) | 1, v >> 7),
            _ => (v >> 1, v & 1),
        };
        self.f = szp(r) | nc;
        r
    }

    fn bit(&mut self, b: u8, v: u8, xy: u8) {
        let set = v & (1 << b);
        self.f = (self.f & CF)
            | HF
            | (xy & XY)
            | if set == 0 { ZF | PF } else { 0 }
            | if b == 7 && set != 0 { SF } else { 0 };
    }

    fn daa(&mut self) {
        let a = self.a;
        let mut diff = 0;
        let mut c = self.f & CF;
        if self.f & HF != 0 || a & 0xf > 9 {
            diff |= 6;
        }
        if c != 0 || a > 0x99 {
            diff |= 0x60;
            c = CF;
        }
        let n = self.f & NF;
        let r = if n != 0 {
            a.wrapping_sub(diff)
        } else {
            a.wrapping_add(diff)
        };
        let h = if n != 0 {
            self.f & HF != 0 && a & 0xf < 6
        } else {
            a & 0xf > 9
        };
        self.a = r;
        self.f = szp(r) | n | c | if h { HF } else { 0 };
    }

    /// Execute one instruction or interrupt response; returns T-states.
    #[inline(always)]
    pub fn step<B: Z80Bus>(&mut self, bus: &mut B) -> u32 {
        let t = self.step_deferred(bus);
        self.cycles += t as u64;
        t
    }

    /// The scheduler can add several steps' T-states to `cycles` at
    /// once, before the next observer (idle-loop checks or frame end).
    #[inline(always)]
    pub(crate) fn step_deferred<B: Z80Bus>(&mut self, bus: &mut B) -> u32 {
        let t = self.step_inner(bus);
        #[cfg(feature = "gpgx-parity")]
        let t = t + std::mem::take(&mut self.gpgx_extra);
        t
    }

    /// Whether the CPU is as it was at `before`, every register and latch
    /// but R's count of opcode fetches and the cycle count: a pass of a loop
    /// that, with the memory it reads unchanged, the next passes repeat.
    pub fn repeats(&self, before: &Z80) -> bool {
        let regs = |z: &Z80| (z.a, z.f, z.b, z.c, z.d, z.e, z.h, z.l, z.alt);
        let addr = |z: &Z80| (z.ix, z.iy, z.sp, z.pc, z.wz, z.i, z.r & 0x80);
        let ctl = |z: &Z80| {
            let flags = (z.iff1, z.iff2, z.halted, z.irq, z.nmi_pending);
            (flags, z.im, z.hold, z.q())
        };
        regs(self) == regs(before) && addr(self) == addr(before) && ctl(self) == ctl(before)
    }

    /// Advances the CPU over `passes` more passes of such a loop at once,
    /// each of `m1` opcode fetches (modulo 128) and `cycles` T-states.
    pub fn repeat_passes(&mut self, passes: u32, m1: u8, cycles: u64) {
        let fetches = (u64::from(m1) * u64::from(passes)) as u8;
        self.r = (self.r & 0x80) | (self.r.wrapping_add(fetches) & 0x7f);
        self.cycles += cycles * u64::from(passes);
    }

    /// Whether the next step runs an instruction before any interrupt: the
    /// one after `EI`, or the rest of a prefix chain.
    pub(crate) fn irq_held(&self) -> bool {
        !self.halted && self.hold != 0
    }

    pub(crate) fn can_poll(&self) -> bool {
        !self.halted && !self.nmi_pending && self.hold == 0 && !(self.irq && self.iff1)
    }

    /// Run a halted CPU to the first M1 boundary at or beyond `ticks`.
    /// The caller guarantees a constant IRQ level and no bus side effects
    /// from HALT. Leave a possible wake-up to the ordinary interrupt path.
    pub(crate) fn halt_until(&mut self, irq: bool, ticks: u32) -> u32 {
        debug_assert!(self.halted);
        if self.nmi_pending || (irq && self.iff1) || ticks == 0 {
            return 0;
        }
        self.irq = irq;
        self.hold = 0;
        let fetches = ticks.div_ceil(4);
        self.repeat_passes(fetches, 1, 4);
        fetches * 4
    }

    /// At a counted delay loop, `code` from `pc` on: `DJNZ` back over up to
    /// five `NOP`s, or `DEC r` and `JR NZ` or `JP NZ` back to it. With no
    /// interrupt to take before it ends, runs at once the passes that jump
    /// back, as many as fit in `max` T-states, and returns the T-states it
    /// ran. It leaves the last pass, which falls through, to run as usual.
    /// `None` when `code` is no such loop.
    pub fn delay_passes(&mut self, code: [u8; 8], max: u32) -> Option<u32> {
        let nops = code.iter().take_while(|&&b| b == 0).count();
        let jp_back = u16::from_le_bytes([code[2], code[3]]) == self.pc;
        // The counter (a `reg` index), and each pass's opcode fetches and
        // T-states.
        let (y, m1, t) = if nops <= 5 && code[nops] == 0x10 && code[nops + 1] == !(nops as u8 + 1) {
            (0, nops as u32 + 1, 4 * nops as u32 + 13)
        } else if code[0] & 0xc7 == 0x05 && code[0] != 0x35 && code[1] == 0x20 && code[2] == 0xfd {
            ((code[0] >> 3) & 7, 2, 16)
        } else if code[0] & 0xc7 == 0x05 && code[0] != 0x35 && code[1] == 0xc2 && jp_back {
            ((code[0] >> 3) & 7, 2, 14)
        } else {
            return None;
        };
        if self.halted || self.nmi_pending || self.hold != 0 || (self.irq && self.iff1) {
            return Some(0);
        }
        let count = self.reg(y, Idx::Hl);
        let n = (max / t).min(u32::from(count.saturating_sub(1)));
        if n == 0 {
            return Some(0);
        }
        if code[nops] == 0x10 {
            self.b -= n as u8;
        } else {
            // The last pass's DEC sets the flags.
            let v = self.dec8(count - n as u8 + 1);
            self.set_reg(y, Idx::Hl, v);
        }
        // As the taken jump back leaves them, whatever came before.
        (self.wz, self.f_in) = (self.pc, self.f);
        self.repeat_passes(n, m1 as u8, u64::from(t));
        Some(n * t)
    }

    // Always inlined: left to LLVM, a change to the Master System VDP moved
    // this out of `step` and made frames without video about 7% slower.
    #[inline(always)]
    fn step_inner<B: Z80Bus>(&mut self, bus: &mut B) -> u32 {
        // Most cycles start an opcode. Keep the interrupt and HALT
        // tests on one branch, except on 32-bit ARM where combining
        // them costs more instructions than the separate tests.
        if cfg!(target_arch = "arm") || (self.irq & self.iff1) | self.nmi_pending | self.halted {
            // `EI` holds back only the maskable interrupt (Zilog UM0080; GPGX
            // and MAME take an NMI right after it).
            if self.nmi_pending && self.hold != HOLD_ALL {
                self.nmi_pending = false;
                self.halted = false;
                self.iff1 = false;
                // GPGX's MAME core does not count the acknowledge's M1 cycle.
                #[cfg(not(feature = "gpgx-parity"))]
                self.inc_r();
                self.push(bus, self.pc);
                (self.pc, self.wz) = (0x66, 0x66);
                return 11;
            }
            if self.irq && self.iff1 && self.hold == 0 {
                self.halted = false;
                self.iff1 = false;
                self.iff2 = false;
                #[cfg(not(feature = "gpgx-parity"))]
                self.inc_r();
                let vector = bus.irq_vector();
                let t = match self.im {
                    2 => {
                        self.push(bus, self.pc);
                        self.pc = Self::read16(bus, (self.i as u16) << 8 | vector as u16);
                        19
                    }
                    1 => {
                        self.push(bus, self.pc);
                        self.pc = 0x38;
                        13
                    }
                    _ => {
                        // Mode 0 executes the bus value; only RST opcodes are modelled.
                        self.push(bus, self.pc);
                        self.pc = (vector & 0x38) as u16;
                        13
                    }
                };
                self.wz = self.pc;
                return t;
            }
            if self.halted {
                self.hold = 0;
                self.inc_r();
                bus.jumped_back(self.pc, self.pc);
                return 4;
            }
        }
        self.hold = 0;
        self.f_in = self.f;
        self.exec(bus)
    }

    // Inline the decoder in optimized builds to keep registers live
    // across successive steps.
    #[inline(always)]
    fn exec<B: Z80Bus>(&mut self, bus: &mut B) -> u32 {
        self.inc_r();
        let op = self.fetch_op(bus);
        // A constant opcode folds the register, flag and timing choices
        // in exec_main into the dispatch. Prefixes still use the shared
        // decoder. No fetch, interrupt or instruction boundary is skipped.
        {
            macro_rules! plain {
                ($($byte:literal),* $(,)?) => {
                    match op {
                        $($byte => self.exec_main(bus, $byte, Idx::Hl),)*
                        0xcb | 0xdd | 0xed | 0xfd => self.prefixed(bus, op),
                    }
                }
            }
            plain!(
                0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
                0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b,
                0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29,
                0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37,
                0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45,
                0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f, 0x50, 0x51, 0x52, 0x53,
                0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f, 0x60, 0x61,
                0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x6d, 0x6e, 0x6f,
                0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7d,
                0x7e, 0x7f, 0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b,
                0x8c, 0x8d, 0x8e, 0x8f, 0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
                0x9a, 0x9b, 0x9c, 0x9d, 0x9e, 0x9f, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
                0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5,
                0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc0, 0xc1, 0xc2, 0xc3,
                0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xcc, 0xcd, 0xce, 0xcf, 0xd0, 0xd1, 0xd2,
                0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xdb, 0xdc, 0xde, 0xdf, 0xe0, 0xe1,
                0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xeb, 0xec, 0xee, 0xef, 0xf0,
                0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfe, 0xff,
            )
        }
    }

    #[inline(never)]
    fn prefixed<B: Z80Bus>(&mut self, bus: &mut B, mut op: u8) -> u32 {
        let mut x = Idx::Hl;
        let mut t = 0;
        if op == 0xdd || op == 0xfd {
            x = if op == 0xdd { Idx::Ix } else { Idx::Iy };
            t = 4;
            op = self.fetch_op(bus);
            if op == 0xdd || op == 0xfd {
                // Chained DD/FD prefix: act as a 4 T-state NOP and defer interrupts
                // so an unbounded stream of prefixes cannot hang `step()`.
                self.pc = self.pc.wrapping_sub(1);
                self.hold = HOLD_ALL;
                return 4;
            }
            self.inc_r();
        }
        match op {
            0xcb => t + self.exec_cb(bus, x),
            0xed => {
                bus.port_instruction(
                    self.pc.wrapping_sub(1 + u16::from(x != Idx::Hl)),
                    self.irq && self.iff1,
                );
                t + self.exec_ed(bus)
            }
            _ => t + self.exec_main(bus, op, x) + (x != Idx::Hl && uses_index_half(op)) as u32,
        }
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn exec_main<B: Z80Bus>(&mut self, bus: &mut B, op: u8, x: Idx) -> u32 {
        let xx = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        let ix = x != Idx::Hl;
        match xx {
            0 => match z {
                0 => match y {
                    0 => 4,
                    1 => {
                        std::mem::swap(&mut self.a, &mut self.alt[0]);
                        std::mem::swap(&mut self.f, &mut self.alt[1]);
                        4
                    }
                    2 => {
                        let d = self.fetch(bus) as i8;
                        self.b = self.b.wrapping_sub(1);
                        if self.b != 0 {
                            self.jump_rel(bus, d);
                            13
                        } else {
                            8
                        }
                    }
                    3 => {
                        let d = self.fetch(bus) as i8;
                        self.jump_rel(bus, d);
                        12
                    }
                    _ => {
                        let d = self.fetch(bus) as i8;
                        if self.cond(y - 4) {
                            self.jump_rel(bus, d);
                            12
                        } else {
                            7
                        }
                    }
                },
                1 => {
                    if q == 0 {
                        let v = self.fetch16(bus);
                        self.set_rp(p, x, v);
                        10
                    } else {
                        let d = self.idx_reg(x);
                        self.wz = d.wrapping_add(1);
                        let r = self.add16(d, self.rp(p, x));
                        self.set_idx_reg(x, r);
                        11
                    }
                }
                2 => match (p, q) {
                    (0 | 1, 0) => {
                        let a = if p == 0 { self.bc() } else { self.de() };
                        bus.write(a, self.a);
                        self.wz = (self.a as u16) << 8 | (a.wrapping_add(1) & 0xff);
                        7
                    }
                    (2, 0) => {
                        let a = self.fetch16(bus);
                        Self::write16(bus, a, self.idx_reg(x));
                        self.wz = a.wrapping_add(1);
                        16
                    }
                    (3, 0) => {
                        let a = self.fetch16(bus);
                        bus.write(a, self.a);
                        self.wz = (self.a as u16) << 8 | (a.wrapping_add(1) & 0xff);
                        13
                    }
                    (0 | 1, _) => {
                        let a = if p == 0 { self.bc() } else { self.de() };
                        self.a = bus.read(a);
                        self.wz = a.wrapping_add(1);
                        7
                    }
                    (2, _) => {
                        let a = self.fetch16(bus);
                        let v = Self::read16(bus, a);
                        self.set_idx_reg(x, v);
                        self.wz = a.wrapping_add(1);
                        16
                    }
                    _ => {
                        let a = self.fetch16(bus);
                        self.a = bus.read(a);
                        self.wz = a.wrapping_add(1);
                        13
                    }
                },
                3 => {
                    let v = self.rp(p, x);
                    let v = if q == 0 {
                        v.wrapping_add(1)
                    } else {
                        v.wrapping_sub(1)
                    };
                    self.set_rp(p, x, v);
                    6
                }
                4 | 5 => {
                    let inc = z == 4;
                    if y == 6 {
                        let a = self.mem_addr(bus, x);
                        let v = bus.read(a);
                        let r = if inc { self.inc8(v) } else { self.dec8(v) };
                        bus.write(a, r);
                        if ix { 19 } else { 11 }
                    } else {
                        let v = self.reg(y, x);
                        let r = if inc { self.inc8(v) } else { self.dec8(v) };
                        self.set_reg(y, x, r);
                        4
                    }
                }
                6 => {
                    if y == 6 {
                        let a = self.mem_addr(bus, x);
                        let v = self.fetch(bus);
                        bus.write(a, v);
                        if ix { 15 } else { 10 }
                    } else {
                        let v = self.fetch(bus);
                        self.set_reg(y, x, v);
                        7
                    }
                }
                _ => {
                    let keep = self.f & (SF | ZF | PF);
                    match y {
                        0..=3 => {
                            let a = self.a;
                            let c = self.f & CF;
                            let (r, nc) = match y {
                                0 => (a.rotate_left(1), a >> 7),
                                1 => (a.rotate_right(1), a & 1),
                                2 => ((a << 1) | c, a >> 7),
                                _ => ((a >> 1) | (c << 7), a & 1),
                            };
                            self.a = r;
                            self.f = keep | (r & XY) | nc;
                        }
                        4 => self.daa(),
                        5 => {
                            self.a = !self.a;
                            self.f = (self.f & (SF | ZF | PF | CF)) | HF | NF | (self.a & XY);
                        }
                        6 => {
                            self.f = keep | ((self.f | self.a) & XY) | CF;
                        }
                        _ => {
                            let c = self.f & CF;
                            self.f = keep | ((self.f | self.a) & XY) | if c != 0 { HF } else { CF };
                        }
                    }
                    4
                }
            },
            1 => {
                if op == 0x76 {
                    self.halted = true;
                    return 4;
                }
                if y == 6 {
                    let a = self.mem_addr(bus, x);
                    bus.write(a, self.reg(z, Idx::Hl));
                    if ix { 15 } else { 7 }
                } else if z == 6 {
                    let a = self.mem_addr(bus, x);
                    let v = bus.read(a);
                    self.set_reg(y, Idx::Hl, v);
                    if ix { 15 } else { 7 }
                } else {
                    let v = self.reg(z, x);
                    self.set_reg(y, x, v);
                    4
                }
            }
            2 => {
                if z == 6 {
                    let a = self.mem_addr(bus, x);
                    let v = bus.read(a);
                    self.alu(y, v);
                    if ix { 15 } else { 7 }
                } else {
                    let v = self.reg(z, x);
                    self.alu(y, v);
                    4
                }
            }
            _ => match z {
                0 => {
                    if self.cond(y) {
                        self.pc = self.pop(bus);
                        self.wz = self.pc;
                        11
                    } else {
                        5
                    }
                }
                1 => {
                    if q == 0 {
                        let v = self.pop(bus);
                        if p == 3 {
                            self.set_af(v);
                        } else {
                            self.set_rp(p, x, v);
                        }
                        10
                    } else {
                        match p {
                            0 => {
                                self.pc = self.pop(bus);
                                self.wz = self.pc;
                                10
                            }
                            1 => {
                                let (b, c, d, e, h, l) =
                                    (self.b, self.c, self.d, self.e, self.h, self.l);
                                self.b = self.alt[2];
                                self.c = self.alt[3];
                                self.d = self.alt[4];
                                self.e = self.alt[5];
                                self.h = self.alt[6];
                                self.l = self.alt[7];
                                self.alt[2..8].copy_from_slice(&[b, c, d, e, h, l]);
                                4
                            }
                            2 => {
                                self.pc = self.idx_reg(x);
                                4
                            }
                            _ => {
                                self.sp = self.idx_reg(x);
                                6
                            }
                        }
                    }
                }
                2 => {
                    let from = self.pc.wrapping_sub(1);
                    let a = self.fetch16(bus);
                    if self.cond(y) {
                        self.pc = a;
                        if a <= from {
                            bus.jumped_back(from, a);
                        }
                    }
                    self.wz = a;
                    10
                }
                3 => match y {
                    0 => {
                        let from = self.pc.wrapping_sub(1);
                        self.pc = self.fetch16(bus);
                        self.wz = self.pc;
                        if self.pc <= from {
                            bus.jumped_back(from, self.pc);
                        }
                        10
                    }
                    2 => {
                        bus.port_instruction(
                            self.pc.wrapping_sub(1 + u16::from(ix)),
                            self.irq && self.iff1,
                        );
                        let n = self.fetch(bus);
                        bus.output((self.a as u16) << 8 | n as u16, self.a);
                        self.wz = (self.a as u16) << 8 | (n.wrapping_add(1) as u16);
                        11
                    }
                    3 => {
                        bus.port_instruction(
                            self.pc.wrapping_sub(1 + u16::from(ix)),
                            self.irq && self.iff1,
                        );
                        let n = self.fetch(bus);
                        let port = (self.a as u16) << 8 | n as u16;
                        self.a = bus.input(port);
                        self.wz = port.wrapping_add(1);
                        11
                    }
                    4 => {
                        let v = Self::read16(bus, self.sp);
                        Self::write16(bus, self.sp, self.idx_reg(x));
                        self.set_idx_reg(x, v);
                        self.wz = v;
                        19
                    }
                    5 => {
                        let de = self.de();
                        self.set_de(self.hl());
                        self.set_hl(de);
                        4
                    }
                    6 => {
                        self.iff1 = false;
                        self.iff2 = false;
                        4
                    }
                    7 => {
                        self.iff1 = true;
                        self.iff2 = true;
                        self.hold = HOLD_INT;
                        4
                    }
                    _ => unreachable!("CB prefix handled earlier"),
                },
                4 => {
                    let a = self.fetch16(bus);
                    self.wz = a;
                    if self.cond(y) {
                        self.push(bus, self.pc);
                        self.pc = a;
                        17
                    } else {
                        10
                    }
                }
                5 => {
                    if q == 0 {
                        let v = if p == 3 { self.af() } else { self.rp(p, x) };
                        self.push(bus, v);
                        11
                    } else {
                        // p == 0: CALL nn (prefixes were consumed earlier).
                        let a = self.fetch16(bus);
                        self.push(bus, self.pc);
                        (self.pc, self.wz) = (a, a);
                        17
                    }
                }
                6 => {
                    let v = self.fetch(bus);
                    self.alu(y, v);
                    7
                }
                _ => {
                    self.push(bus, self.pc);
                    self.pc = (y as u16) * 8;
                    self.wz = self.pc;
                    11
                }
            },
        }
    }

    fn exec_cb<B: Z80Bus>(&mut self, bus: &mut B, x: Idx) -> u32 {
        if x != Idx::Hl {
            let a = self.mem_addr(bus, x);
            let op = self.fetch(bus);
            let y = (op >> 3) & 7;
            let z = op & 7;
            let v = bus.read(a);
            let r = match op >> 6 {
                0 => self.rot(y, v),
                1 => {
                    self.bit(y, v, (a >> 8) as u8);
                    return 16;
                }
                2 => v & !(1 << y),
                _ => v | (1 << y),
            };
            bus.write(a, r);
            if z != 6 {
                self.set_reg(z, Idx::Hl, r);
            }
            return 19;
        }
        self.inc_r();
        let op = self.fetch_op(bus);
        let y = (op >> 3) & 7;
        let z = op & 7;
        let mem = z == 6;
        let a = self.hl();
        let v = if mem { bus.read(a) } else { self.reg(z, x) };
        let r = match op >> 6 {
            0 => self.rot(y, v),
            1 => {
                let xy = if mem { (self.wz >> 8) as u8 } else { v };
                self.bit(y, v, xy);
                return if mem { 12 } else { 8 };
            }
            2 => v & !(1 << y),
            _ => v | (1 << y),
        };
        if mem {
            bus.write(a, r);
            15
        } else {
            self.set_reg(z, x, r);
            8
        }
    }

    fn exec_ed<B: Z80Bus>(&mut self, bus: &mut B) -> u32 {
        self.inc_r();
        let op = self.fetch_op(bus);
        // A repeating block transfer fetches ED B0 again for every
        // byte. Specialize its direction and operation, still executing
        // just one byte so interrupts and self-modifying code remain live.
        if op == 0xb0 {
            return self.block(bus, 6, 0);
        }
        let xx = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        match (xx, z) {
            (1, 0) => {
                let v = bus.input(self.bc());
                if y != 6 {
                    self.set_reg(y, Idx::Hl, v);
                }
                self.f = (self.f & CF) | szp(v);
                // GPGX sets MEMPTR for A only.
                if y == 7 {
                    self.wz = self.bc().wrapping_add(1);
                }
                12
            }
            (1, 1) => {
                let v = if y == 6 { 0 } else { self.reg(y, Idx::Hl) };
                bus.output(self.bc(), v);
                if y == 7 {
                    self.wz = self.bc().wrapping_add(1);
                }
                12
            }
            (1, 2) => {
                let hl = self.hl();
                self.wz = hl.wrapping_add(1);
                let v = self.rp(p, Idx::Hl);
                let r = if q == 0 {
                    self.sbc16(hl, v)
                } else {
                    self.adc16(hl, v)
                };
                self.set_hl(r);
                15
            }
            (1, 3) => {
                let a = self.fetch16(bus);
                if q == 0 {
                    Self::write16(bus, a, self.rp(p, Idx::Hl));
                } else {
                    let v = Self::read16(bus, a);
                    self.set_rp(p, Idx::Hl, v);
                }
                self.wz = a.wrapping_add(1);
                20
            }
            (1, 4) => {
                let v = self.a;
                self.a = 0;
                self.alu(2, v);
                8
            }
            (1, 5) => {
                self.pc = self.pop(bus);
                self.wz = self.pc;
                self.iff1 = self.iff2;
                14
            }
            (1, 6) => {
                self.im = match y & 3 {
                    2 => 1,
                    3 => 2,
                    _ => 0,
                };
                8
            }
            (1, 7) => match y {
                0 => {
                    self.i = self.a;
                    9
                }
                1 => {
                    bus.refresh_access();
                    self.r = self.a;
                    9
                }
                2 | 3 => {
                    if y == 3 {
                        bus.refresh_access();
                    }
                    self.a = if y == 2 { self.i } else { self.r };
                    self.f = (self.f & CF) | sz(self.a) | if self.iff2 { PF } else { 0 };
                    9
                }
                4 | 5 => {
                    let hl = self.hl();
                    let m = bus.read(hl);
                    self.wz = hl.wrapping_add(1);
                    let a = self.a;
                    let (na, nm) = if y == 4 {
                        ((a & 0xf0) | (m & 0x0f), (a << 4) | (m >> 4))
                    } else {
                        ((a & 0xf0) | (m >> 4), (m << 4) | (a & 0x0f))
                    };
                    bus.write(hl, nm);
                    self.a = na;
                    self.f = (self.f & CF) | szp(na);
                    18
                }
                _ => 8,
            },
            (2, 0..=3) if y >= 4 => self.block(bus, y, z),
            _ => 8,
        }
    }

    #[inline(always)]
    fn block<B: Z80Bus>(&mut self, bus: &mut B, y: u8, z: u8) -> u32 {
        let dec = y & 1 != 0;
        let repeat = y >= 6;
        let step = |v: u16| {
            if dec {
                v.wrapping_sub(1)
            } else {
                v.wrapping_add(1)
            }
        };
        let hl = self.hl();
        match z {
            0 => {
                let v = bus.read(hl);
                bus.write(self.de(), v);
                self.set_hl(step(hl));
                self.set_de(step(self.de()));
                let bc = self.bc().wrapping_sub(1);
                self.set_bc(bc);
                let n = v.wrapping_add(self.a);
                self.f = (self.f & (SF | ZF | CF))
                    | (n & XF)
                    | ((n << 4) & YF)
                    | if bc != 0 { PF } else { 0 };
                if repeat && bc != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.wz = self.pc.wrapping_add(1);
                    return 21;
                }
                16
            }
            1 => {
                let v = bus.read(hl);
                let r = self.a.wrapping_sub(v);
                self.wz = step(self.wz);
                self.set_hl(step(hl));
                let bc = self.bc().wrapping_sub(1);
                self.set_bc(bc);
                let h = (self.a ^ v ^ r) & HF;
                let n = r.wrapping_sub(if h != 0 { 1 } else { 0 });
                self.f = (self.f & CF)
                    | (sz(r) & !XY)
                    | NF
                    | h
                    | (n & XF)
                    | ((n << 4) & YF)
                    | if bc != 0 { PF } else { 0 };
                if repeat && bc != 0 && r != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.wz = self.pc.wrapping_add(1);
                    return 21;
                }
                16
            }
            _ => {
                let v;
                let k;
                if z == 2 {
                    // GPGX charges INI and IND 4 more T-states, after the read.
                    #[cfg(feature = "gpgx-parity")]
                    {
                        self.gpgx_extra = 4;
                    }
                    v = bus.input(self.bc());
                    self.wz = step(self.bc());
                    bus.write(hl, v);
                    let c = if dec {
                        self.c.wrapping_sub(1)
                    } else {
                        self.c.wrapping_add(1)
                    };
                    k = v as u16 + c as u16;
                    self.b = self.b.wrapping_sub(1);
                } else {
                    v = bus.read(hl);
                    self.b = self.b.wrapping_sub(1);
                    self.wz = step(self.bc());
                    bus.output(self.bc(), v);
                    k = v as u16 + step(hl) as u8 as u16;
                }
                self.set_hl(step(hl));
                let b = self.b;
                self.f = sz(b)
                    | if v & 0x80 != 0 { NF } else { 0 }
                    | if k > 0xff { HF | CF } else { 0 }
                    | if ((k as u8 & 7) ^ b).count_ones() & 1 == 0 {
                        PF
                    } else {
                        0
                    };
                if repeat && b != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    return 21;
                }
                16
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        for v in [
            self.a, self.f, self.b, self.c, self.d, self.e, self.h, self.l,
        ] {
            w.u8(v);
        }
        w.bytes(&self.alt);
        for v in [self.ix, self.iy, self.sp, self.pc] {
            w.u16(v);
        }
        w.u8(self.i);
        w.u8(self.r);
        w.bool(self.iff1);
        w.bool(self.iff2);
        w.u8(self.im);
        w.bool(self.halted);
        w.bool(self.irq);
        w.bool(self.nmi_pending);
        w.u8(self.hold);
        w.u8(self.q());
        w.u64(self.cycles);
        w.u16(self.wz);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_legacy(r);
        self.wz = r.u16();
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) {
        self.a = r.u8();
        self.f = r.u8();
        self.b = r.u8();
        self.c = r.u8();
        self.d = r.u8();
        self.e = r.u8();
        self.h = r.u8();
        self.l = r.u8();
        r.bytes_into(&mut self.alt);
        self.ix = r.u16();
        self.iy = r.u16();
        self.sp = r.u16();
        self.pc = r.u16();
        self.i = r.u8();
        self.r = r.u8();
        self.iff1 = r.bool();
        self.iff2 = r.bool();
        self.im = r.u8();
        self.halted = r.bool();
        self.irq = r.bool();
        self.nmi_pending = r.bool();
        // States before the prefix hold stored a bool: 1 was `EI`'s hold.
        self.hold = r.u8().min(HOLD_ALL);
        self.set_q(r.u8() != 0);
        self.cycles = r.u64();
        self.wz = 0;
    }
}

#[cfg(test)]
mod tests;
