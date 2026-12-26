//! Motorola 68000 interpreter with instruction-level cycle timing.
//!
//! Timing follows the MC68000 user's manual tables (base time plus effective
//! address time). Bus accesses are logical word/byte transfers; prefetch is not
//! modelled except for the pipeline state visible in address-error frames.

use crate::state::{StateReader, StateWriter};

pub trait M68kBus {
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    /// A long read at an even, 24-bit address. Only combine the two
    /// words when both come from the same plain memory mapping.
    fn read32(&mut self, addr: u32) -> u32 {
        let hi = u32::from(self.read16(addr));
        let lo = u32::from(self.read16((addr + 2) & 0xff_ffff));
        hi << 16 | lo
    }
    fn write8(&mut self, addr: u32, value: u8);
    fn write16(&mut self, addr: u32, value: u16);
    /// A long write at an even, 24-bit address. Preserve both word
    /// transfers, including their order, on device or mapping edges.
    fn write32(&mut self, addr: u32, value: u32) {
        self.write16(addr, (value >> 16) as u16);
        self.write16((addr + 2) & 0xff_ffff, value as u16);
    }
    /// Interrupt acknowledge; return a vector number or `None` for autovector.
    fn irq_ack(&mut self, _level: u8) -> Option<u8> {
        None
    }
    /// The RESET instruction pulses the external reset line.
    fn reset_devices(&mut self) {}
    /// TAS write-back; the Mega Drive bus ignores it.
    fn tas_writeback(&self) -> bool {
        true
    }
    /// The opcode about to execute.
    fn opcode(&mut self, _op: u16) {}
    /// The program counter at the next data read, for open-bus prefetch bits.
    fn data_pc(&mut self, _pc: u32) {}
    /// A BRA or Bcc has just been taken back over at most 16 bytes,
    /// from `cpu.inst_pc()` to `cpu.pc`, `cpu.inst_cycles()` CPU cycles into
    /// the instruction: the close of a possible wait loop, which the bus's
    /// scheduler may fast-forward (the Mega Drive's `idle`).
    fn loop_branch(&mut self, _cpu: &mut M68000) {}
    /// A taken DBF may end a delay loop on a plain memory bus.
    fn delay_branch(&mut self, _cpu: &mut M68000) {}
    /// The word at even `addr` if the bus can read it inline and without a
    /// side effect (the Mega Drive's work RAM and plain ROM pages), as
    /// `read16` would; `None` leaves the read to `read16`.
    fn read16_fast(&mut self, _addr: u32) -> Option<u16> {
        None
    }
}

/// An opcode's cycle count with zeroed registers and memory: the fixed
/// per-opcode figure Musashi-based emulators such as GPGX use when an access
/// needs the time of the whole instruction.
pub fn base_cycles(op: u16) -> u32 {
    struct Zero(u16);
    impl M68kBus for Zero {
        fn read8(&mut self, _: u32) -> u8 {
            0
        }
        fn read16(&mut self, a: u32) -> u16 {
            if a == 0x1000 { self.0 } else { 0 }
        }
        fn write8(&mut self, _: u32, _: u8) {}
        fn write16(&mut self, _: u32, _: u16) {}
    }
    // Only a subset of instructions need the timing of a complete access.
    // Cache one trial per opcode on demand. A racing trial computes the
    // same value, and the entry publishes no other data. Static storage
    // also goes away with the library when a frontend unloads it.
    use std::sync::atomic::{AtomicU16, Ordering};
    static TABLE: [AtomicU16; 65536] = [const { AtomicU16::new(0) }; 65536];
    let entry = &TABLE[op as usize];
    let cycles = entry.load(Ordering::Relaxed);
    if cycles != 0 {
        return u32::from(cycles);
    }
    let mut cpu = M68000 {
        trial: true,
        pc: 0x1000,
        ..M68000::new()
    };
    let cycles = cpu.step(&mut Zero(op)) as u16;
    entry.store(cycles, Ordering::Relaxed);
    u32::from(cycles)
}

const C: u16 = 1;
const V: u16 = 2;
const Z: u16 = 4;
const N: u16 = 8;
const X: u16 = 16;
const SR_MASK: u16 = 0xa71f;

#[derive(Clone, Copy, Debug, Default)]
struct AddressError {
    addr: u32,
    write: bool,
    program: bool,
    not_inst: bool,
}

/// An address error, whose details are in [`M68000::fault`]. Being empty,
/// it leaves `R<u32>` and `R<Op>` eight bytes, returned in a register.
#[derive(Clone, Copy, Debug)]
struct Fault;

type R<T> = Result<T, Fault>;

#[derive(Clone, Copy)]
enum Op {
    D(u8),
    A(u8),
    M(u32),
    I(u32),
}

#[derive(Clone, Debug, Default)]
pub struct M68000 {
    pub d: [u32; 8],
    pub a: [u32; 8],
    pub pc: u32,
    sr: u16,
    /// Inactive stack pointer (USP in supervisor mode, SSP in user mode).
    other_sp: u32,
    pub stopped: bool,
    pub halted: bool,
    /// External interrupt priority level requested by devices (0..=7).
    pub ipl: u8,
    ipl_prev: u8,
    ir: u16,
    inst_pc: u32,
    trace_pending: bool,
    cycles: u32,
    /// The address error being raised, from where it is found to where
    /// [`M68000::address_error`] stacks it. Not saved: no state is saved
    /// in between.
    fault: AddressError,
    /// Total CPU cycles executed since power-on.
    pub total_cycles: u64,
    /// A `base_cycles` trial: in a `gpgx-parity` build its address errors
    /// (branches to odd addresses) must not ask for the table being built.
    trial: bool,
    #[cfg(feature = "gpgx-parity")]
    musashi: Musashi,
}

/// What GPGX's 68000 (Musashi) remembers of an exception until the next RTE,
/// where a real one is done once it has fetched the vector. Not saved.
#[cfg(feature = "gpgx-parity")]
#[derive(Clone, Debug, Default)]
struct Musashi {
    /// An address error: the next one halts.
    faulted: bool,
    /// An interrupt or trap: an address error's status word then says that
    /// no instruction was being processed.
    handling: bool,
}

fn sext8(v: u32) -> u32 {
    v as u8 as i8 as i32 as u32
}
fn sext16(v: u32) -> u32 {
    v as u16 as i16 as i32 as u32
}
fn mask(sz: u32) -> u32 {
    match sz {
        1 => 0xff,
        2 => 0xffff,
        _ => 0xffff_ffff,
    }
}
fn msb(sz: u32) -> u32 {
    match sz {
        1 => 0x80,
        2 => 0x8000,
        _ => 0x8000_0000,
    }
}
fn size_bits(bits: u16) -> Option<u32> {
    match bits & 3 {
        0 => Some(1),
        1 => Some(2),
        2 => Some(4),
        _ => None,
    }
}

impl M68000 {
    pub fn new() -> Self {
        Self {
            sr: 0x2700,
            ..Self::default()
        }
    }

    pub fn sr(&self) -> u16 {
        self.sr
    }

    pub fn usp(&self) -> u32 {
        if self.sr & 0x2000 != 0 {
            self.other_sp
        } else {
            self.a[7]
        }
    }

    pub fn ssp(&self) -> u32 {
        if self.sr & 0x2000 != 0 {
            self.a[7]
        } else {
            self.other_sp
        }
    }

    /// Debugger/test helper: set the full register file.
    pub fn set_state(&mut self, sr: u16, usp: u32, ssp: u32) {
        self.sr = sr & SR_MASK;
        if self.sr & 0x2000 != 0 {
            self.a[7] = ssp;
            self.other_sp = usp;
        } else {
            self.a[7] = usp;
            self.other_sp = ssp;
        }
    }

    pub fn set_sr(&mut self, value: u16) {
        let value = value & SR_MASK;
        if (value ^ self.sr) & 0x2000 != 0 {
            std::mem::swap(&mut self.a[7], &mut self.other_sp);
        }
        self.sr = value;
    }

    pub fn reset<B: M68kBus>(&mut self, bus: &mut B) {
        self.set_sr(0x2700);
        self.a[7] = u32::from(bus.read16(0)) << 16 | u32::from(bus.read16(2));
        self.pc = u32::from(bus.read16(4)) << 16 | u32::from(bus.read16(6));
        self.stopped = false;
        self.halted = self.pc & 1 != 0;
        self.ipl = 0;
        self.ipl_prev = 0;
        self.ir = 0;
        self.trace_pending = false;
        #[cfg(feature = "gpgx-parity")]
        {
            self.musashi = Musashi::default();
        }
        self.total_cycles += 40;
    }

    // ---------------------------------------------------------------- bus

    /// Word and long accesses check alignment on the whole 32-bit address,
    /// which an address error stacks, before the bus sees its low 24 bits.
    #[inline]
    fn rd<B: M68kBus>(&mut self, bus: &mut B, addr: u32, sz: u32) -> R<u32> {
        bus.data_pc(self.pc);
        if sz > 1 {
            self.align(addr, false)?;
        }
        let addr = addr & 0xff_ffff;
        match sz {
            1 => Ok(u32::from(bus.read8(addr))),
            2 => Ok(u32::from(bus.read16(addr))),
            _ => Ok(bus.read32(addr)),
        }
    }

    fn wr<B: M68kBus>(&mut self, bus: &mut B, addr: u32, sz: u32, v: u32) -> R<()> {
        if sz > 1 {
            self.align(addr, true)?;
        }
        let addr = addr & 0xff_ffff;
        match sz {
            1 => bus.write8(addr, v as u8),
            2 => bus.write16(addr, v as u16),
            _ => bus.write32(addr, v),
        }
        Ok(())
    }

    fn align(&mut self, addr: u32, write: bool) -> R<()> {
        if addr & 1 != 0 {
            self.raise(addr, write, false)
        } else {
            Ok(())
        }
    }

    /// Raises an address error at `addr`, outside the instruction stream.
    #[cold]
    fn raise<T>(&mut self, addr: u32, write: bool, program: bool) -> R<T> {
        self.fault = AddressError {
            addr,
            write,
            program,
            not_inst: false,
        };
        Err(Fault)
    }

    #[inline(always)]
    fn fetch<B: M68kBus>(&mut self, bus: &mut B) -> R<u32> {
        if self.pc & 1 != 0 {
            return self.raise(self.pc, false, true);
        }
        let v = bus.read16(self.pc & 0xff_ffff);
        self.pc = self.pc.wrapping_add(2);
        Ok(u32::from(v))
    }

    fn fetch_l<B: M68kBus>(&mut self, bus: &mut B) -> R<u32> {
        if self.pc & 1 != 0 {
            return self.raise(self.pc, false, true);
        }
        let value = bus.read32(self.pc & 0xff_ffff);
        self.pc = self.pc.wrapping_add(4);
        Ok(value)
    }

    fn push<B: M68kBus>(&mut self, bus: &mut B, sz: u32, v: u32) -> R<()> {
        self.a[7] = self.a[7].wrapping_sub(sz);
        self.wr(bus, self.a[7], sz, v)
    }

    fn pop<B: M68kBus>(&mut self, bus: &mut B, sz: u32) -> R<u32> {
        let v = self.rd(bus, self.a[7], sz)?;
        self.a[7] = self.a[7].wrapping_add(sz);
        Ok(v)
    }

    // ------------------------------------------------- effective addresses

    #[inline(always)]
    const fn ea_time(mode: u16, reg: u16, long: bool) -> u32 {
        let t = match mode {
            0 | 1 => 0,
            2 | 3 => 4,
            4 => 6,
            5 => 8,
            6 => 10,
            _ => match reg {
                0 => 8,
                1 => 12,
                2 => 8,
                3 => 10,
                4 => 4,
                _ => 0,
            },
        };
        if long && !(mode < 2) { t + 4 } else { t }
    }

    fn index<B: M68kBus>(&mut self, bus: &mut B, base: u32) -> R<u32> {
        let ext = self.fetch(bus)?;
        let r = ((ext >> 12) & 7) as usize;
        let mut idx = if ext & 0x8000 != 0 {
            self.a[r]
        } else {
            self.d[r]
        };
        if ext & 0x800 == 0 {
            idx = sext16(idx);
        }
        Ok(base.wrapping_add(sext8(ext)).wrapping_add(idx))
    }

    /// Compute the address of a control/memory mode without (An)+/-(An).
    const fn ea_valid(mode: u16, reg: u16) -> bool {
        mode < 7 || reg <= 4
    }

    /// [`M68000::ea_inline`] in a function of its own, for the
    /// instructions that do not inline it.
    #[inline(never)]
    fn ea<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, sz: u32) -> R<Op> {
        self.ea_inline(bus, mode, reg, sz)
    }

    /// The operand at `mode` and `reg`, after its extension words and
    /// address register update. MOVE (for both its operands), TST and LEA,
    /// about a third of the instructions games run, inline it, so that the
    /// operand's kind folds into the read or write that follows.
    #[inline(always)]
    fn ea_inline<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, sz: u32) -> R<Op> {
        let r = reg as usize;
        Ok(match mode {
            0 => Op::D(reg as u8),
            1 => Op::A(reg as u8),
            2 => Op::M(self.a[r]),
            3 => {
                let a = self.a[r];
                let inc = if sz == 1 && r == 7 { 2 } else { sz };
                self.a[r] = a.wrapping_add(inc);
                Op::M(a)
            }
            4 => {
                let inc = if sz == 1 && r == 7 { 2 } else { sz };
                self.a[r] = self.a[r].wrapping_sub(inc);
                Op::M(self.a[r])
            }
            5 => {
                let d = sext16(self.fetch(bus)?);
                Op::M(self.a[r].wrapping_add(d))
            }
            6 => Op::M(self.index(bus, self.a[r])?),
            _ => match reg {
                0 => Op::M(sext16(self.fetch(bus)?)),
                1 => Op::M(self.fetch_l(bus)?),
                2 => {
                    let base = self.pc;
                    let d = sext16(self.fetch(bus)?);
                    Op::M(base.wrapping_add(d))
                }
                3 => {
                    let base = self.pc;
                    Op::M(self.index(bus, base)?)
                }
                _ => Op::I(match sz {
                    1 => self.fetch(bus)? & 0xff,
                    2 => self.fetch(bus)?,
                    _ => self.fetch_l(bus)?,
                }),
            },
        })
    }

    #[inline(always)]
    fn read_op<B: M68kBus>(&mut self, bus: &mut B, op: Op, sz: u32) -> R<u32> {
        Ok(match op {
            Op::D(r) => self.d[r as usize] & mask(sz),
            Op::A(r) => self.a[r as usize] & mask(sz),
            Op::M(a) => self.rd(bus, a, sz).inspect_err(|_| {
                if !cfg!(feature = "gpgx-parity") {
                    self.read_fault(a, sz);
                    // PC-relative operands use the program function code.
                    self.fault.program = matches!(self.ir & 0x3f, 0x3a | 0x3b);
                }
            })?,
            Op::I(v) => v,
        })
    }

    /// The PC saved by the 68000 reflects its prefetch stage at the
    /// failing word transfer. Normal instructions need no prefetch queue.
    #[cold]
    fn read_fault(&mut self, addr: u32, sz: u32) {
        let mode = (self.ir >> 3) & 7;
        let reg = self.ir & 7;
        // Paired memory operations account for both operands separately.
        if mode == 1 {
            return;
        }
        // Charge only the first word, even for a long operand. The decoder
        // has already charged any immediate data preceding this operand.
        self.cycles += Self::ea_time(mode, reg, false);
        match (mode, reg) {
            // The increment commits on the final word of a read.
            (3, _) if sz == 4 => self.a[reg as usize] = addr,
            (4, _) if sz == 2 => self.pc = self.pc.wrapping_add(2),
            // Displacement and index words (including PC relative) are still
            // in the pipeline. Absolute address extensions have advanced it.
            (5 | 6, _) | (7, 2 | 3) => self.pc = self.pc.wrapping_sub(2),
            _ => {}
        }
    }

    fn write_op<B: M68kBus>(&mut self, bus: &mut B, op: Op, sz: u32, v: u32) -> R<()> {
        match op {
            Op::D(r) => {
                let r = r as usize;
                self.d[r] = (self.d[r] & !mask(sz)) | (v & mask(sz));
            }
            Op::A(r) => self.a[r as usize] = v,
            Op::M(a) => self.wr(bus, a, sz, v)?,
            Op::I(_) => {}
        }
        Ok(())
    }

    /// ADDX/SUBX predecrement and CMPM postincrement use two address
    /// registers. On a fault keep the first operand's completed transfers.
    fn pair_read<B: M68kBus>(
        &mut self,
        bus: &mut B,
        reg: u16,
        sz: u32,
        predec: bool,
        second: bool,
    ) -> R<(Op, u32)> {
        let op = self.ea(bus, if predec { 4 } else { 3 }, reg, sz)?;
        let value = self.read_op(bus, op, sz).inspect_err(|_| {
            if !cfg!(feature = "gpgx-parity") {
                self.pc = self.pc.wrapping_add(2);
                self.cycles += if predec { 6 } else { 4 };
                if second {
                    self.cycles += sz * 2;
                }
                let addr = self.fault.addr;
                if predec && sz == 4 {
                    // Low word first, before committing the full decrement.
                    self.a[reg as usize] = addr.wrapping_add(4);
                    self.fault.addr = addr.wrapping_add(2);
                } else if !predec {
                    self.a[reg as usize] = if second { addr } else { addr.wrapping_add(2) };
                }
            }
        })?;
        Ok((op, value))
    }

    #[inline]
    fn read_ea<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, sz: u32) -> R<u32> {
        let op = self.ea(bus, mode, reg, sz)?;
        self.read_op(bus, op, sz)
    }

    // --------------------------------------------------------------- flags

    fn set_nz(&mut self, v: u32, sz: u32) {
        let v = v & mask(sz);
        self.sr &= !(N | Z | V | C);
        if v == 0 {
            self.sr |= Z;
        }
        if v & msb(sz) != 0 {
            self.sr |= N;
        }
    }

    fn flag(&mut self, f: u16, on: bool) {
        if on {
            self.sr |= f;
        } else {
            self.sr &= !f;
        }
    }

    fn add(&mut self, s: u32, d: u32, sz: u32, x: bool, keep_z: bool) -> u32 {
        let m = mask(sz);
        let (s, d) = (s & m, d & m);
        let r64 = u64::from(s) + u64::from(d) + u64::from(x);
        let r = (r64 as u32) & m;
        let hb = msb(sz);
        let carry = r64 > u64::from(m);
        let ovf = (!(s ^ d) & (s ^ r) & hb) != 0;
        let z = if keep_z {
            (self.sr & Z != 0) && r == 0
        } else {
            r == 0
        };
        self.sr &= !(X | N | Z | V | C);
        if carry {
            self.sr |= X | C;
        }
        if ovf {
            self.sr |= V;
        }
        if z {
            self.sr |= Z;
        }
        if r & hb != 0 {
            self.sr |= N;
        }
        r
    }

    /// d - s - x, setting X/N/Z/V/C (or N/Z/V/C for compares).
    fn sub(&mut self, s: u32, d: u32, sz: u32, x: bool, keep_z: bool, cmp: bool) -> u32 {
        let m = mask(sz);
        let (s, d) = (s & m, d & m);
        let r = d.wrapping_sub(s).wrapping_sub(u32::from(x)) & m;
        let hb = msb(sz);
        let borrow = u64::from(s) + u64::from(x) > u64::from(d);
        let ovf = ((s ^ d) & (d ^ r) & hb) != 0;
        let z = if keep_z {
            (self.sr & Z != 0) && r == 0
        } else {
            r == 0
        };
        self.sr &= if cmp {
            !(N | Z | V | C)
        } else {
            !(X | N | Z | V | C)
        };
        if borrow {
            self.sr |= if cmp { C } else { X | C };
        }
        if ovf {
            self.sr |= V;
        }
        if z {
            self.sr |= Z;
        }
        if r & hb != 0 {
            self.sr |= N;
        }
        r
    }

    /// One truth mask per combination of N, Z, V and C. All conditional
    /// instructions use the same four-bit selector.
    #[inline(always)]
    fn cond(&self, cc: u16) -> bool {
        const MASKS: [u16; 16] = {
            let mut masks = [0; 16];
            let mut flags = 0;
            while flags < 16 {
                let mut code = 0;
                while code < 16 {
                    if M68000::condition(flags as u16, code) {
                        masks[flags] |= 1 << code;
                    }
                    code += 1;
                }
                flags += 1;
            }
            masks
        };
        MASKS[usize::from(self.sr & 15)] & (1 << (cc & 15)) != 0
    }

    const fn condition(sr: u16, cc: u16) -> bool {
        let (c, v, z, n) = (sr & C != 0, sr & V != 0, sr & Z != 0, sr & N != 0);
        match cc & 15 {
            0 => true,
            1 => false,
            2 => !c && !z,
            3 => c || z,
            4 => !c,
            5 => c,
            6 => !z,
            7 => z,
            8 => !v,
            9 => v,
            10 => !n,
            11 => n,
            12 => n == v,
            13 => n != v,
            14 => !z && n == v,
            _ => z || n != v,
        }
    }

    // ---------------------------------------------------------- exceptions

    fn exception<B: M68kBus>(&mut self, bus: &mut B, vector: u32) -> R<()> {
        self.trace_pending = false;
        #[cfg(feature = "gpgx-parity")]
        {
            self.musashi.handling = true;
        }
        let old = self.sr;
        self.set_sr((old | 0x2000) & !0x8000);
        let r = (|| -> R<()> {
            self.push(bus, 4, self.pc)?;
            self.push(bus, 2, u32::from(old))?;
            let new_pc = self.rd(bus, vector * 4, 4)?;
            self.jump(new_pc)
        })();
        r.inspect_err(|_| {
            self.fault.not_inst = true;
        })
    }

    fn trap<B: M68kBus>(&mut self, bus: &mut B, vector: u32, cycles: u32) {
        self.cycles += cycles;
        if self.exception(bus, vector).is_err() {
            self.address_error(bus);
        }
    }

    /// Stacks the address error in [`M68000::fault`] and takes its vector.
    fn address_error<B: M68kBus>(&mut self, bus: &mut B) {
        let e = self.fault;
        self.trace_pending = false;
        // 50 cycles after those the instruction used before the access that
        // faulted (MAME's microcoded 68000 takes 58 to 80 in all). GPGX takes
        // 50 less the instruction's table time: it undoes a charge that its
        // longjmp out of the instruction has already skipped.
        self.cycles = if cfg!(feature = "gpgx-parity") && !self.trial {
            50u32.saturating_sub(base_cycles(self.ir))
        } else {
            self.cycles + 50
        };
        let old = self.sr;
        self.set_sr((old | 0x2000) & !0x8000);
        #[cfg(feature = "gpgx-parity")]
        if !self.trial && std::mem::replace(&mut self.musashi.faulted, true) {
            self.halted = true;
            return;
        }
        let fc = if old & 0x2000 != 0 { 4 } else { 0 } | if e.program { 2 } else { 1 };
        // Bits 15-5 of the status word repeat the opcode's (MAME's microcoded
        // 68000, in SingleStepTests); Musashi, and so GPGX, leaves them clear.
        // MOVE.W to -(An) has already latched the next instruction word.
        let ir = if !cfg!(feature = "gpgx-parity")
            && e.write
            && !e.not_inst
            && self.ir & 0xf1c0 == 0x3100
        {
            bus.read16(self.pc.wrapping_sub(2) & 0xff_ffff)
        } else {
            self.ir
        };
        let opcode = if cfg!(feature = "gpgx-parity") {
            0
        } else {
            ir & 0xffe0
        };
        #[cfg(feature = "gpgx-parity")]
        let e = AddressError {
            not_inst: e.not_inst | self.musashi.handling,
            ..e
        };
        let status =
            opcode | if e.write { 0 } else { 0x10 } | if e.not_inst { 0x08 } else { 0 } | fc;
        let frame = (|| -> R<()> {
            // The low halves reach the bus before the high halves. The
            // interleaved writes are visible if the stack points at I/O.
            self.push(bus, 2, self.pc)?;
            self.push(bus, 4, u32::from(old) << 16 | self.pc >> 16)?;
            self.push(bus, 2, u32::from(ir))?;
            self.push(bus, 2, e.addr)?;
            self.push(bus, 4, u32::from(status) << 16 | e.addr >> 16)?;
            let new_pc = self.rd(bus, 12, 4)?;
            self.jump(new_pc)
        })();
        if frame.is_err() {
            self.halted = true;
        }
    }

    /// Transfer control; an odd target faults while prefetching it.
    fn jump(&mut self, pc: u32) -> R<()> {
        if pc & 1 != 0 {
            return self.raise(pc, false, true);
        }
        self.pc = pc;
        Ok(())
    }

    fn privileged(&self) -> bool {
        self.sr & 0x2000 != 0
    }

    // ----------------------------------------------------------- execution

    /// Whether the next `step` decodes an instruction (rather than taking an
    /// interrupt or idling).
    pub fn next_is_instruction(&self) -> bool {
        self.can_execute(self.ipl & 7)
    }

    /// Check the level the scheduler already sampled. IPL zero cannot
    /// interrupt even if the previous instruction unmasked all levels.
    #[inline(always)]
    pub(crate) fn can_execute(&self, level: u8) -> bool {
        debug_assert_eq!(level, self.ipl & 7);
        !(self.halted | self.trace_pending | self.stopped)
            && (level == 0
                || (level <= ((self.sr >> 8) & 7) as u8 && (level != 7 || self.ipl_prev == 7)))
    }

    /// Whether `step` would only idle for 4 cycles (halted, or stopped with no
    /// pending trace or unmasked interrupt).
    pub fn is_idle(&self) -> bool {
        if self.halted {
            return true;
        }
        if self.trace_pending {
            return false;
        }
        let level = self.ipl & 7;
        let edge7 = level == 7 && self.ipl_prev != 7;
        self.stopped && !(level > ((self.sr >> 8) & 7) as u8 || edge7)
    }
    /// The opcode the last `step` decoded.
    pub fn opcode(&self) -> u16 {
        self.ir
    }

    /// The address of the instruction the last `step` decoded.
    pub fn inst_pc(&self) -> u32 {
        self.inst_pc
    }

    /// The CPU cycles of the current instruction so far.
    pub fn inst_cycles(&self) -> u32 {
        self.cycles
    }

    /// Execute one instruction (or interrupt entry) and return CPU cycles used.
    pub fn step<B: M68kBus>(&mut self, bus: &mut B) -> u32 {
        self.cycles = 0;
        if self.halted {
            self.cycles = 4;
        } else if self.trace_pending {
            self.trace_pending = false;
            self.stopped = false;
            self.trap(bus, 9, 34);
        } else {
            let level = self.ipl & 7;
            let edge7 = level == 7 && self.ipl_prev != 7;
            self.ipl_prev = level;
            let mask_level = ((self.sr >> 8) & 7) as u8;
            if level > mask_level || edge7 {
                self.stopped = false;
                self.interrupt(bus, level);
            } else if self.stopped {
                self.cycles = 4;
            } else {
                self.instruction_outlined(bus);
            }
        }
        self.total_cycles += u64::from(self.cycles);
        self.cycles
    }

    /// [`M68000::step`] for a caller that has found
    /// [`M68000::next_is_instruction`] true and changed nothing since: the
    /// same instruction, without testing again for a halt, a trace, an
    /// interrupt or a stop.
    #[inline]
    pub fn step_instruction<B: M68kBus>(&mut self, bus: &mut B) -> u32 {
        debug_assert!(self.next_is_instruction());
        self.sample_ipl();
        self.step_at_sampled_ipl(bus)
    }

    /// After the interrupt check, remember this level for edge detection.
    #[inline]
    pub(crate) fn sample_ipl(&mut self) {
        self.ipl_prev = self.ipl & 7;
    }

    /// As in step_instruction, but the scheduler has already sampled
    /// the interrupt level and verified it still holds.
    #[inline]
    pub(crate) fn step_at_sampled_ipl<B: M68kBus>(&mut self, bus: &mut B) -> u32 {
        debug_assert_eq!(self.ipl_prev, self.ipl & 7);
        debug_assert!(self.next_is_instruction());
        self.instruction(bus);
        self.total_cycles += u64::from(self.cycles);
        self.cycles
    }

    /// [`M68000::instruction`] in a function of its own, for `step`, so
    /// that only [`M68000::step_instruction`]'s callers inline the decoder.
    #[inline(never)]
    fn instruction_outlined<B: M68kBus>(&mut self, bus: &mut B) {
        self.instruction(bus)
    }

    #[inline(always)]
    fn instruction<B: M68kBus>(&mut self, bus: &mut B) {
        // Capture T before execution; any exception raised during the
        // instruction (illegal, privilege, trap, address error) clears
        // `trace_pending` via `exception()` / `address_error()`.
        self.trace_pending = self.sr & 0x8000 != 0;
        self.inst_pc = self.pc;
        // A successful opcode fetch starts the instruction at four
        // cycles. A fault before that fetch has consumed none.
        let Ok(op) = self.fetch(bus) else {
            self.cycles = 0;
            self.address_error(bus);
            return;
        };
        self.ir = op as u16;
        bus.opcode(op as u16);
        self.cycles = 4;
        if self.execute(bus, op as u16).is_err() {
            self.address_error(bus);
        } else if self.halted {
            self.trace_pending = false;
        }
    }

    fn interrupt<B: M68kBus>(&mut self, bus: &mut B, level: u8) {
        self.trace_pending = false;
        #[cfg(feature = "gpgx-parity")]
        {
            self.musashi.handling = true;
        }
        self.cycles += 44;
        let old = self.sr;
        let vector = bus.irq_ack(level).map_or(24 + u32::from(level), u32::from);
        self.set_sr(((old | 0x2000) & !0x8000 & !0x0700) | (u16::from(level) << 8));
        let r = (|| -> R<()> {
            self.push(bus, 4, self.pc)?;
            self.push(bus, 2, u32::from(old))?;
            let new_pc = self.rd(bus, vector * 4, 4)?;
            self.jump(new_pc)
        })();
        if r.is_err() {
            self.fault.not_inst = true;
            self.address_error(bus);
        }
    }

    fn illegal<B: M68kBus>(&mut self, bus: &mut B) -> R<()> {
        self.pc = self.inst_pc;
        let vector = match self.ir >> 12 {
            0xa => 10,
            0xf => 11,
            _ => 4,
        };
        self.trap(bus, vector, 30);
        Ok(())
    }

    fn privilege<B: M68kBus>(&mut self, bus: &mut B) -> R<()> {
        self.pc = self.inst_pc;
        self.trap(bus, 8, 30);
        Ok(())
    }

    // Always inlined, into `step_instruction`'s callers and
    // `instruction_outlined`: called once per instruction, the decoder's
    // register saves and restores cost the Mega Drive about 2% of a frame.
    #[inline(always)]
    fn execute<B: M68kBus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let rx = ((op >> 9) & 7) as usize;
        match op >> 12 {
            0x0 => self.group0(bus, op, mode, reg, rx),
            0x1 => self.op_move::<B, 1>(bus, op, mode, reg),
            0x2 => self.op_move::<B, 4>(bus, op, mode, reg),
            0x3 => self.op_move::<B, 2>(bus, op, mode, reg),
            // NOP, which some games run by the thousand, without a call;
            // LEA and TST, which inline the operand lookup, in functions
            // of their own: inlined into `group4`, it would have every other
            // instruction there save more registers.
            0x4 => match op {
                0x4e71 => Ok(()),
                _ if op & 0x1c0 == 0x1c0 => self.op_lea(bus, mode, reg, rx),
                0x4a00..=0x4abf => self.op_tst(bus, mode, reg, 1 << ((op >> 6) & 3)),
                _ => self.group4(bus, op, mode, reg, rx),
            },
            0x5 if op & 0xf8 == 0xc8 => self.dbcc(bus, op, reg),
            0x5 => self.group5(bus, op, mode, reg),
            0x6 => self.op_branch(bus, op),
            0x7 => {
                if op & 0x100 != 0 {
                    return self.illegal(bus);
                }
                let v = sext8(u32::from(op));
                self.d[rx] = v;
                self.set_nz(v, 4);
                Ok(())
            }
            0x8 => self.group8(bus, op, mode, reg, rx),
            0x9 | 0xd => self.add_sub(bus, op, mode, reg, rx, op >> 12 == 0xd),
            0xb => self.group_b(bus, op, mode, reg, rx),
            0xc => self.group_c(bus, op, mode, reg, rx),
            0xe => self.group_e(bus, op, mode, reg, rx),
            _ => self.illegal(bus),
        }
    }

    // ----------------------------------------------------------- group 0

    fn group0<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        if op & 0x100 != 0 {
            if mode == 1 {
                return self.movep(bus, op, reg, rx);
            }
            let bit = self.d[rx];
            return self.bit_op(bus, op, mode, reg, bit, false);
        }
        let kind = (op >> 9) & 7;
        if kind == 4 {
            let bit = self.fetch(bus)? & 0xff;
            return self.bit_op(bus, op, mode, reg, bit, true);
        }
        if op & 0x3f == 0x3c && matches!(kind, 0 | 1 | 5) {
            let imm = self.fetch(bus)? as u16;
            let to_sr = match (op >> 6) & 3 {
                0 => false,
                1 => true,
                _ => return self.illegal(bus),
            };
            if to_sr && !self.privileged() {
                return self.privilege(bus);
            }
            let cur = if to_sr { self.sr } else { self.sr & 0xff };
            let val = match kind {
                0 => cur | imm,
                1 => cur & imm,
                _ => cur ^ imm,
            };
            if to_sr {
                self.set_sr(val);
            } else {
                self.sr = (self.sr & 0xff00) | (val & 0x1f);
            }
            self.cycles += 16;
            return Ok(());
        }
        let Some(sz) = size_bits(op >> 6) else {
            return self.illegal(bus);
        };
        if kind == 7 || mode == 1 || !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        if mode == 7 && reg >= 2 {
            return self.illegal(bus);
        }
        let imm = if sz == 4 {
            self.fetch_l(bus)?
        } else {
            self.fetch(bus)? & mask(sz)
        };
        self.cycles += if sz == 4 { 8 } else { 4 };
        let dst = self.ea(bus, mode, reg, sz)?;
        let d = self.read_op(bus, dst, sz)?;
        let long = sz == 4;
        if mode == 0 {
            self.cycles += match (kind, long) {
                (6, true) => 2,
                (_, true) => 4,
                _ => 0,
            };
        } else {
            self.cycles += Self::ea_time(mode, reg, long)
                + if kind == 6 {
                    0
                } else if long {
                    8
                } else {
                    4
                };
        }
        let r = match kind {
            0 => {
                let r = d | imm;
                self.set_nz_keep_x(r, sz);
                r
            }
            1 => {
                let r = d & imm;
                self.set_nz_keep_x(r, sz);
                r
            }
            2 => self.sub(imm, d, sz, false, false, false),
            3 => self.add(imm, d, sz, false, false),
            5 => {
                let r = d ^ imm;
                self.set_nz_keep_x(r, sz);
                r
            }
            _ => {
                self.sub(imm, d, sz, false, false, true);
                return Ok(());
            }
        };
        self.write_op(bus, dst, sz, r)
    }

    fn set_nz_keep_x(&mut self, v: u32, sz: u32) {
        let x = self.sr & X;
        self.set_nz(v, sz);
        self.sr = (self.sr & !X) | x;
    }

    fn bit_op<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        bit: u32,
        stat: bool,
    ) -> R<()> {
        let kind = (op >> 6) & 3;
        if mode == 1 || !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        if kind != 0 && mode == 7 && reg >= 2 {
            return self.illegal(bus);
        }
        if stat && kind == 0 && mode == 7 && reg == 4 {
            return self.illegal(bus);
        }
        if mode == 0 {
            let b = bit & 31;
            let v = self.d[reg as usize];
            self.flag(Z, v & (1 << b) == 0);
            self.d[reg as usize] = match kind {
                0 => v,
                1 => v ^ (1 << b),
                2 => v & !(1 << b),
                _ => v | (1 << b),
            };
            self.cycles += match kind {
                0 => 2,
                2 => {
                    if b < 16 {
                        4
                    } else {
                        6
                    }
                }
                _ => {
                    if b < 16 {
                        2
                    } else {
                        4
                    }
                }
            } + if stat { 4 } else { 0 };
            return Ok(());
        }
        let b = bit & 7;
        if mode == 7 && reg == 4 {
            self.cycles += 2;
        }
        let dst = self.ea(bus, mode, reg, 1)?;
        let v = self.read_op(bus, dst, 1)?;
        self.flag(Z, v & (1 << b) == 0);
        self.cycles += Self::ea_time(mode, reg, false) + if stat { 4 } else { 0 };
        if kind != 0 {
            self.cycles += 4;
            let r = match kind {
                1 => v ^ (1 << b),
                2 => v & !(1 << b),
                _ => v | (1 << b),
            };
            self.write_op(bus, dst, 1, r)?;
        }
        Ok(())
    }

    fn movep<B: M68kBus>(&mut self, bus: &mut B, op: u16, reg: u16, rx: usize) -> R<()> {
        let disp = sext16(self.fetch(bus)?);
        let addr = self.a[reg as usize].wrapping_add(disp);
        let long = op & 0x40 != 0;
        let n = if long { 4 } else { 2 };
        if op & 0x80 != 0 {
            let v = self.d[rx];
            for i in 0..n {
                let byte = (v >> (8 * (n - 1 - i))) as u8;
                bus.write8(addr.wrapping_add(2 * i) & 0xff_ffff, byte);
            }
        } else {
            bus.data_pc(self.pc);
            let mut v = 0u32;
            for i in 0..n {
                v = v << 8 | u32::from(bus.read8(addr.wrapping_add(2 * i) & 0xff_ffff));
            }
            if long {
                self.d[rx] = v;
            } else {
                self.d[rx] = (self.d[rx] & 0xffff_0000) | v;
            }
        }
        self.cycles += if long { 20 } else { 12 };
        Ok(())
    }

    // -------------------------------------------------------------- MOVE

    // MOVE encodes the source as mode:register and the destination
    // as register:mode. Build one small timing table for each field.
    // A high bit on either operand rejects the whole instruction before
    // fetching extensions or changing an address register.
    const fn move_times(size: u32) -> [[u8; 64]; 2] {
        let mut times = [[0x80; 64]; 2];
        let mut i = 0;
        while i < 64 {
            let mode = (i >> 3) as u16;
            let reg = (i & 7) as u16;
            if size != 1 || mode != 1 {
                let cost = Self::ea_time(mode, reg, size == 4) as u8;
                if Self::ea_valid(mode, reg) {
                    times[0][i] = cost;
                }
                if mode != 7 || reg < 2 {
                    // Predecrement writes take two cycles less than reads.
                    times[1][(reg * 8 + mode) as usize] = if mode == 4 { cost - 2 } else { cost };
                }
            }
            i += 1;
        }
        times
    }

    // Specializing by size lets both operand decoders fold the bus
    // width, timing and partial-register writes into the addressing mode.
    fn op_move<B: M68kBus, const SIZE: u32>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
    ) -> R<()> {
        let sz = SIZE;
        let dmode = (op >> 6) & 7;
        let dreg = (op >> 9) & 7;
        let times = const { &Self::move_times(SIZE) };
        let read = times[0][op as usize & 63];
        let write = times[1][(op >> 6) as usize & 63];
        let extra = u32::from(read) + u32::from(write);
        if extra >= 0x80 {
            return self.illegal(bus);
        }
        let src = self.ea_inline(bus, mode, reg, sz)?;
        let v = self.read_op(bus, src, sz)?;
        // Source faults still see only the opcode fetch. Destination
        // faults see both operands' cycles, including extension words.
        self.cycles += extra;
        if dmode == 1 {
            self.a[dreg as usize] = if sz == 2 { sext16(v) } else { v };
            return Ok(());
        }
        if dmode == 0 {
            self.set_nz_keep_x(v, sz);
            return self.write_op(bus, Op::D(dreg as u8), sz, v);
        }
        let old = self.sr;
        self.set_nz_keep_x(v, sz);
        let dst_pc = self.pc;
        let dst = self.ea_inline(bus, dmode, dreg, sz)?;
        if !cfg!(feature = "gpgx-parity")
            && sz > 1
            && let Op::M(addr) = dst
            && addr & 1 != 0
        {
            self.move_write_fault(dst_pc, old, v);
        }
        if sz == 4 && dmode == 4 {
            let Op::M(addr) = dst else { unreachable!() };
            self.wr(bus, addr.wrapping_add(2), 2, v & 0xffff)?;
            return self.wr(bus, addr, 2, v >> 16);
        }
        self.write_op(bus, dst, sz, v)
    }

    /// MOVE can fault on the first destination word after completing the
    /// source. The bus order, address update and partial flags depend on
    /// which half of the operand is in the ALU (SingleStepTests MOVE.w/l).
    #[cold]
    fn move_write_fault(&mut self, dst_pc: u32, old: u16, value: u32) {
        let long = self.ir >> 12 == 2;
        let dmode = self.ir >> 6 & 7;
        let reg = (self.ir >> 9 & 7) as usize;
        let source = self.ir & 0x3f;
        let memory = (0x10..0x3c).contains(&source);
        let absolute_long = dmode == 7 && reg == 1;
        self.pc = dst_pc.wrapping_add(2);
        if absolute_long {
            if memory {
                // The second address word overlaps the source prefetch.
                self.cycles -= 4;
            } else {
                self.pc = self.pc.wrapping_add(2);
            }
        }
        if dmode == 3 {
            // A failed store never commits the postincrement.
            self.a[reg] = self.a[reg].wrapping_sub(if long { 4 } else { 2 });
        }
        if dmode == 4 {
            // The predecrement form prefetches before writing. On a long
            // transfer the low word faults before the decrement commits.
            self.cycles += 4;
            if long {
                self.a[reg] = self.a[reg].wrapping_add(4);
            }
        }
        if long {
            self.cycles -= 4; // No second word.
            if memory && (matches!(dmode, 2 | 3) || absolute_long) {
                self.set_nz_keep_x(value & 0xffff, 2);
            } else if !memory {
                match dmode {
                    2 | 3 => self.sr = old,
                    5 | 6 => self.sr |= old & (V | C),
                    _ => {}
                }
            }
        }
    }

    // ----------------------------------------------------------- group 4

    fn group4<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        match op {
            0x4afc => return self.illegal(bus),
            0x4e40..=0x4e4f => {
                self.trap(bus, 32 + u32::from(op & 15), 30);
                return Ok(());
            }
            0x4e50..=0x4e57 => {
                let d = sext16(self.fetch(bus)?);
                let r = reg as usize;
                self.push(bus, 4, self.a[r])?;
                self.a[r] = self.a[7];
                self.a[7] = self.a[7].wrapping_add(d);
                self.cycles += 12;
                return Ok(());
            }
            0x4e58..=0x4e5f => {
                let r = reg as usize;
                let v = self.rd(bus, self.a[r], 4).inspect_err(|_| {
                    if !cfg!(feature = "gpgx-parity") {
                        self.pc = self.pc.wrapping_add(2);
                        self.cycles += 4;
                    }
                })?;
                self.a[7] = self.a[r].wrapping_add(4);
                self.a[r] = v;
                self.cycles += 8;
                return Ok(());
            }
            0x4e60..=0x4e6f => {
                if !self.privileged() {
                    return self.privilege(bus);
                }
                if op & 8 == 0 {
                    self.other_sp = self.a[reg as usize];
                } else {
                    self.a[reg as usize] = self.other_sp;
                }
                return Ok(());
            }
            0x4e70 => {
                if !self.privileged() {
                    return self.privilege(bus);
                }
                bus.reset_devices();
                self.cycles += 128;
                return Ok(());
            }
            0x4e71 => return Ok(()),
            0x4e72 => {
                if !self.privileged() {
                    return self.privilege(bus);
                }
                let v = self.fetch(bus)? as u16;
                self.set_sr(v);
                self.stopped = true;
                return Ok(());
            }
            0x4e73 => {
                if !self.privileged() {
                    return self.privilege(bus);
                }
                let sr = self.pop(bus, 2)? as u16;
                let pc = self.pop(bus, 4)?;
                #[cfg(feature = "gpgx-parity")]
                {
                    self.musashi = Musashi::default();
                }
                self.set_sr(sr);
                self.cycles += 16;
                return self.jump(pc);
            }
            0x4e75 => {
                let pc = self.pop(bus, 4)?;
                self.cycles += 12;
                return self.jump(pc);
            }
            0x4e76 => {
                if self.sr & V != 0 {
                    self.trap(bus, 7, 30);
                }
                return Ok(());
            }
            0x4e77 => {
                let ccr = self.pop(bus, 2)? as u16;
                self.sr = (self.sr & 0xff00) | (ccr & 0x1f);
                let pc = self.pop(bus, 4)?;
                self.cycles += 16;
                return self.jump(pc);
            }
            _ => {}
        }
        if op & 0xff80 == 0x4e80 {
            // JSR / JMP
            if !Self::control(mode, reg) {
                return self.illegal(bus);
            }
            let Op::M(addr) = self.ea(bus, mode, reg, 4)? else {
                unreachable!()
            };
            let jsr = op & 0x40 == 0;
            // JSR prefetches the target before pushing the return address.
            // JMP still has the PC immediately after the opcode at this point.
            if addr & 1 != 0 && !cfg!(feature = "gpgx-parity") {
                self.cycles += Self::jmp_time(mode, reg);
                if !jsr {
                    self.pc = self.inst_pc.wrapping_add(2);
                }
                return self.jump(addr);
            }
            self.cycles += Self::jmp_time(mode, reg) + if jsr { 8 } else { 0 };
            if jsr {
                self.push(bus, 4, self.pc)?;
            }
            return self.jump(addr);
        }
        if op & 0x1c0 == 0x1c0 {
            return self.op_lea(bus, mode, reg, rx);
        }
        if op & 0x1c0 == 0x180 {
            return self.chk(bus, mode, reg, rx);
        }
        if op & 0x1c0 == 0x140 {
            return self.illegal(bus);
        }
        let size = (op >> 6) & 3;
        match (op >> 8) & 0xf {
            0x0 | 0x2 | 0x4 | 0x6 if size != 3 => {
                let sz = size_bits(size).unwrap();
                if mode == 1 || !Self::alterable(mode, reg) {
                    return self.illegal(bus);
                }
                let long = sz == 4;
                let dst = self.ea(bus, mode, reg, sz)?;
                // CLR checks alignment on its read before changing flags.
                // Keep the existing suppression of aligned dummy I/O reads.
                let d = if (op >> 9) & 3 == 1 {
                    if !cfg!(feature = "gpgx-parity")
                        && sz > 1
                        && let Op::M(addr) = dst
                    {
                        self.align(addr, false)
                            .inspect_err(|_| self.read_fault(addr, sz))?;
                    }
                    0
                } else {
                    self.read_op(bus, dst, sz)?
                };
                self.cycles += if mode == 0 {
                    if long { 2 } else { 0 }
                } else {
                    Self::ea_time(mode, reg, long) + if long { 8 } else { 4 }
                };
                let r = match (op >> 9) & 3 {
                    0 => {
                        let x = self.sr & X != 0;
                        self.sub(d, 0, sz, x, true, false)
                    }
                    1 => {
                        let x = self.sr & X;
                        self.sr = (self.sr & !(N | V | C)) | Z | x;
                        0
                    }
                    2 => self.sub(d, 0, sz, false, false, false),
                    _ => {
                        let r = !d & mask(sz);
                        self.set_nz_keep_x(r, sz);
                        r
                    }
                };
                self.write_op(bus, dst, sz, r)
            }
            0x0 => {
                // MOVE from SR (unprivileged on the 68000)
                if mode == 1 || !Self::alterable(mode, reg) {
                    return self.illegal(bus);
                }
                let dst = self.ea(bus, mode, reg, 2)?;
                if mode != 0 {
                    self.read_op(bus, dst, 2)?;
                }
                self.cycles += if mode == 0 {
                    2
                } else {
                    4 + Self::ea_time(mode, reg, false)
                };
                self.write_op(bus, dst, 2, u32::from(self.sr))
            }
            0x4 | 0x6 => {
                if mode == 1 || !Self::ea_valid(mode, reg) {
                    return self.illegal(bus);
                }
                let to_sr = op & 0x200 != 0;
                if to_sr && !self.privileged() {
                    return self.privilege(bus);
                }
                let v = self.read_ea(bus, mode, reg, 2)? as u16;
                self.cycles += 8 + Self::ea_time(mode, reg, false);
                if to_sr {
                    self.set_sr(v);
                } else {
                    self.sr = (self.sr & 0xff00) | (v & 0x1f);
                }
                Ok(())
            }
            0x8 => match size {
                0 => {
                    if mode == 1 || !Self::alterable(mode, reg) {
                        return self.illegal(bus);
                    }
                    let dst = self.ea(bus, mode, reg, 1)?;
                    let d = self.read_op(bus, dst, 1)?;
                    let r = self.bcd_sub(d, 0);
                    self.cycles += if mode == 0 {
                        2
                    } else {
                        4 + Self::ea_time(mode, reg, false)
                    };
                    self.write_op(bus, dst, 1, r)
                }
                1 => {
                    if mode == 0 {
                        let v = self.d[reg as usize].rotate_left(16);
                        self.d[reg as usize] = v;
                        self.set_nz_keep_x(v, 4);
                        return Ok(());
                    }
                    if !Self::control(mode, reg) {
                        return self.illegal(bus);
                    }
                    let Op::M(addr) = self.ea(bus, mode, reg, 4)? else {
                        unreachable!()
                    };
                    self.cycles += Self::lea_time(mode, reg) + 8;
                    self.push(bus, 4, addr)
                }
                _ => {
                    if mode == 0 {
                        let r = reg as usize;
                        if size == 2 {
                            let v = sext8(self.d[r]) & 0xffff;
                            self.d[r] = (self.d[r] & 0xffff_0000) | v;
                            self.set_nz_keep_x(v, 2);
                        } else {
                            self.d[r] = sext16(self.d[r]);
                            self.set_nz_keep_x(self.d[r], 4);
                        }
                        return Ok(());
                    }
                    self.movem(bus, op, mode, reg, false)
                }
            },
            0xa => {
                if size == 3 {
                    if mode == 1 || !Self::alterable(mode, reg) {
                        return self.illegal(bus);
                    }
                    let dst = self.ea(bus, mode, reg, 1)?;
                    let v = self.read_op(bus, dst, 1)?;
                    self.set_nz_keep_x(v, 1);
                    if mode == 0 {
                        self.write_op(bus, dst, 1, v | 0x80)?;
                    } else {
                        self.cycles += 6 + Self::ea_time(mode, reg, false);
                        if bus.tas_writeback() {
                            self.write_op(bus, dst, 1, v | 0x80)?;
                        }
                    }
                    return Ok(());
                }
                self.op_tst(bus, mode, reg, size_bits(size).unwrap())
            }
            0xc if size >= 2 => self.movem(bus, op, mode, reg, true),
            _ => self.illegal(bus),
        }
    }

    /// LEA: the control address at `mode` and `reg` into A`rx`.
    #[inline(never)]
    fn op_lea<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, rx: usize) -> R<()> {
        if !Self::control(mode, reg) {
            return self.illegal(bus);
        }
        let Op::M(addr) = self.ea_inline(bus, mode, reg, 4)? else {
            unreachable!()
        };
        self.a[rx] = addr;
        self.cycles += Self::lea_time(mode, reg);
        Ok(())
    }

    /// TST of `sz` bytes (1, 2 or 4) at `mode` and `reg`.
    #[inline(never)]
    fn op_tst<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, sz: u32) -> R<()> {
        if mode == 1 || !Self::alterable(mode, reg) {
            return self.illegal(bus);
        }
        let src = self.ea_inline(bus, mode, reg, sz)?;
        let v = self.read_op(bus, src, sz)?;
        self.cycles += Self::ea_time(mode, reg, sz == 4);
        self.set_nz_keep_x(v, sz);
        Ok(())
    }

    fn control(mode: u16, reg: u16) -> bool {
        matches!(mode, 2 | 5 | 6) || (mode == 7 && reg <= 3)
    }

    fn alterable(mode: u16, reg: u16) -> bool {
        mode < 7 || reg <= 1
    }

    fn jmp_time(mode: u16, reg: u16) -> u32 {
        match (mode, reg) {
            (2, _) => 4,
            (5, _) | (7, 0) | (7, 2) => 6,
            (6, _) | (7, 3) => 10,
            _ => 8,
        }
    }

    fn movem_time(mode: u16, reg: u16) -> u32 {
        match (mode, reg) {
            (2..=4, _) => 0,
            (6, _) | (7, 3) => 6,
            (7, 1) => 8,
            _ => 4,
        }
    }

    fn lea_time(mode: u16, reg: u16) -> u32 {
        match (mode, reg) {
            (2, _) => 0,
            (5, _) | (7, 0) | (7, 2) => 4,
            (6, _) | (7, 3) => 8,
            _ => 8,
        }
    }

    fn chk<B: M68kBus>(&mut self, bus: &mut B, mode: u16, reg: u16, rx: usize) -> R<()> {
        if mode == 1 || !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        let bound = self.read_ea(bus, mode, reg, 2)? as u16 as i16;
        self.cycles += 6 + Self::ea_time(mode, reg, false);
        let v = self.d[rx] as u16 as i16;
        self.sr &= !(Z | V | C | N);
        if v == 0 {
            self.sr |= Z;
        }
        if v < 0 || v > bound {
            if v < 0 {
                self.sr |= N;
            }
            // A trap takes 38 cycles plus the operand's, or 40. MAME's
            // microcoded 68000 compares Dn with the bound first and takes the
            // 2 more only for a negative Dn that passed that comparison, where
            // bound - Dn does not overflow. GPGX takes them for any negative Dn.
            let late = if cfg!(feature = "gpgx-parity") {
                v < 0
            } else {
                bound.checked_sub(v).is_some_and(|d| d >= 0)
            };
            self.trap(bus, 6, if late { 30 } else { 28 });
        }
        Ok(())
    }

    fn movem<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        to_regs: bool,
    ) -> R<()> {
        self.movem_transfer(bus, op, mode, reg, to_regs)
            .inspect_err(|_| {
                if !cfg!(feature = "gpgx-parity") {
                    self.fault.program = mode == 7 && matches!(reg, 2 | 3);
                    // MOVEM has fetched its mask and prefetched one further
                    // word before the first transfer in either direction.
                    self.pc = self.pc.wrapping_add(2);
                    self.cycles = 12 + Self::movem_time(mode, reg);
                }
            })
    }

    fn movem_transfer<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        to_regs: bool,
    ) -> R<()> {
        let sz = if op & 0x40 != 0 { 4 } else { 2 };
        let list = self.fetch(bus)?;
        let r = reg as usize;
        if to_regs {
            if mode < 2 || mode == 4 || !Self::ea_valid(mode, reg) || (mode == 7 && reg == 4) {
                return self.illegal(bus);
            }
            let mut addr = match mode {
                3 => self.a[r],
                _ => {
                    let Op::M(a) = self.ea(bus, mode, reg, sz)? else {
                        unreachable!()
                    };
                    a
                }
            };
            self.cycles += 8 + Self::movem_time(mode, reg);
            for i in 0..16 {
                if list & (1 << i) != 0 {
                    let v = self.rd(bus, addr, sz)?;
                    let v = if sz == 2 { sext16(v) } else { v };
                    if i < 8 {
                        self.d[i] = v;
                    } else {
                        self.a[i - 8] = v;
                    }
                    addr = addr.wrapping_add(sz);
                    self.cycles += sz * 2;
                }
            }
            // The 68000 performs one extra word read after the transfer.
            self.rd(bus, addr, 2)?;
            // (An)+ ends with the incremented address even when An is in the
            // list: the loaded value is lost (68000 manual, SingleStepTests).
            if mode == 3 {
                self.a[r] = addr;
            }
        } else {
            if mode < 2 || mode == 3 || !Self::alterable(mode, reg) {
                return self.illegal(bus);
            }
            if mode == 4 {
                let mut addr = self.a[r];
                let initial = self.a[r];
                for i in 0..16 {
                    if list & (1 << i) != 0 {
                        let idx = 15 - i;
                        addr = addr.wrapping_sub(sz);
                        let v = if idx < 8 {
                            self.d[idx]
                        } else if idx - 8 == r {
                            initial
                        } else {
                            self.a[idx - 8]
                        };
                        if sz == 4 {
                            self.wr(bus, addr.wrapping_add(2), 2, v & 0xffff)?;
                            self.wr(bus, addr, 2, v >> 16)?;
                        } else {
                            self.wr(bus, addr, 2, v)?;
                        }
                        self.cycles += sz * 2;
                    }
                }
                self.a[r] = addr;
                self.cycles += 4;
            } else {
                let Op::M(mut addr) = self.ea(bus, mode, reg, sz)? else {
                    unreachable!()
                };
                self.cycles += 4 + Self::movem_time(mode, reg);
                for i in 0..16 {
                    if list & (1 << i) != 0 {
                        let v = if i < 8 { self.d[i] } else { self.a[i - 8] };
                        self.wr(bus, addr, sz, v)?;
                        addr = addr.wrapping_add(sz);
                        self.cycles += sz * 2;
                    }
                }
            }
        }
        Ok(())
    }

    // ----------------------------------------------------------- group 5

    // DBcc fetches a single displacement, with no destination operand
    // decode or write cycle. Keep it out of ADDQ/SUBQ and Scc.
    fn dbcc<B: M68kBus>(&mut self, bus: &mut B, op: u16, reg: u16) -> R<()> {
        let cc = (op >> 8) & 15;
        let disp = sext16(self.fetch(bus)?);
        if cc != 1 && self.cond(cc) {
            self.cycles += 8;
            return Ok(());
        }
        let r = usize::from(reg);
        let value = self.d[r];
        if value as u16 == 0 {
            self.d[r] = value | 0xffff;
            self.cycles += 10;
            return Ok(());
        }
        // A taken branch never borrows from the high word. Hardware
        // prefetches before committing the decrement. Parity mode
        // preserves the previous ordering on an address fault.
        self.cycles += 6;
        let target = self.pc.wrapping_sub(2).wrapping_add(disp);
        if cfg!(feature = "gpgx-parity") {
            self.d[r] = value - 1;
            self.jump(target)?;
        } else {
            self.jump(target)?;
            self.d[r] = value - 1;
        }
        if cc == 1 && disp >= (-130i32) as u32 {
            bus.delay_branch(self);
        }
        Ok(())
    }

    fn group5<B: M68kBus>(&mut self, bus: &mut B, op: u16, mode: u16, reg: u16) -> R<()> {
        let cc = (op >> 8) & 15;
        if (op >> 6) & 3 == 3 {
            if !Self::alterable(mode, reg) {
                return self.illegal(bus);
            }
            let t = self.cond(cc);
            let dst = self.ea(bus, mode, reg, 1)?;
            if mode == 0 {
                self.cycles += if t { 2 } else { 0 };
            } else {
                // The 68000 reads a memory destination before writing it. As
                // for CLR, that read is not modelled (as in GPGX): on the Mega
                // Drive's Z80 bus it would add a second wait cycle, and sound
                // drivers that set Z80 flags with ST would drift from GPGX.
                self.cycles += 4 + Self::ea_time(mode, reg, false);
            }
            return self.write_op(bus, dst, 1, if t { 0xff } else { 0 });
        }
        let sz = size_bits(op >> 6).unwrap();
        if !Self::alterable(mode, reg) || (mode == 1 && sz == 1) {
            return self.illegal(bus);
        }
        let mut data = u32::from((op >> 9) & 7);
        if data == 0 {
            data = 8;
        }
        let sub = op & 0x100 != 0;
        if mode == 1 {
            let r = reg as usize;
            self.a[r] = if sub {
                self.a[r].wrapping_sub(data)
            } else {
                self.a[r].wrapping_add(data)
            };
            self.cycles += 4;
            return Ok(());
        }
        let long = sz == 4;
        let dst = if mode == 0 {
            Op::D(reg as u8)
        } else {
            self.ea(bus, mode, reg, sz)?
        };
        let d = self.read_op(bus, dst, sz)?;
        self.cycles += if mode == 0 {
            if long { 4 } else { 0 }
        } else {
            Self::ea_time(mode, reg, long) + if long { 8 } else { 4 }
        };
        let r = if sub {
            self.sub(data, d, sz, false, false, false)
        } else {
            self.add(data, d, sz, false, false)
        };
        self.write_op(bus, dst, sz, r)
    }

    /// Bcc and BRA, the commonest branches, with a byte displacement or a
    /// word one the bus reads inline. They make no call but the wait-loop
    /// hook's, so they save no registers; BSR and other word displacements
    /// go to `op_branch_long`.
    fn op_branch<B: M68kBus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let cc = (op >> 8) & 15;
        if cc == 1 {
            return self.op_branch_long(bus, op);
        }
        if op & 0xff == 0 {
            // `fetch` of the displacement: the opcode fetch left the PC even.
            let base = self.pc;
            let Some(disp) = bus.read16_fast(base & 0xff_ffff) else {
                return self.op_branch_long(bus, op);
            };
            if !self.cond(cc) {
                self.pc = base.wrapping_add(2);
                self.cycles += 8;
                return Ok(());
            }
            self.cycles += 6;
            if cfg!(feature = "gpgx-parity") {
                self.pc = base.wrapping_add(2);
            }
            self.jump(base.wrapping_add(sext16(u32::from(disp))))?;
            // Like the byte displacement below, but the loop also has
            // to fit the extension word. Its base is the extension PC.
            if disp >= 0xfff0 {
                bus.loop_branch(self);
            }
            return Ok(());
        }
        if !self.cond(cc) {
            self.cycles += 4;
            return Ok(());
        }
        self.cycles += 6;
        self.jump(self.pc.wrapping_add(sext8(u32::from(op))))?;
        // A short branch back: a displacement of -26 to -2 (-1 makes the
        // target odd, which `jump` refused).
        if op as u8 >= 0xe6 {
            bus.loop_branch(self);
        }
        Ok(())
    }

    /// BSR, and Bcc and BRA with a word displacement the bus does not read
    /// inline.
    #[inline(never)]
    fn op_branch_long<B: M68kBus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let cc = (op >> 8) & 15;
        let base = self.pc;
        let mut disp = sext8(u32::from(op));
        let word = op & 0xff == 0;
        if word {
            disp = sext16(self.fetch(bus)?);
        }
        let target = base.wrapping_add(disp);
        if cc == 1 {
            self.push(bus, 4, self.pc)?;
            self.cycles += 14;
            // Unlike JSR, BSR has pushed the return address and advanced
            // the PC to the branch target before the first target fetch.
            if !cfg!(feature = "gpgx-parity") {
                self.pc = target;
            }
            return self.jump(target);
        }
        if self.cond(cc) {
            self.cycles += 6;
            if !cfg!(feature = "gpgx-parity") {
                self.pc = base;
            }
            return self.jump(target);
        }
        self.cycles += 8;
        Ok(())
    }

    // ----------------------------------------------------------- group 8

    fn group8<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        let opm = (op >> 6) & 7;
        if opm == 3 || opm == 7 {
            return self.divide(bus, mode, reg, rx, opm == 7);
        }
        if opm == 4 && mode < 2 {
            return self.bcd(bus, op, mode, reg, rx, false);
        }
        self.logic(bus, op, mode, reg, rx, |a, b| a | b)
    }

    fn logic<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
        f: fn(u32, u32) -> u32,
    ) -> R<()> {
        let sz = size_bits(op >> 6).unwrap();
        let long = sz == 4;
        if !Self::ea_valid(mode, reg) || mode == 1 {
            return self.illegal(bus);
        }
        if op & 0x100 == 0 {
            let s = self.read_ea(bus, mode, reg, sz)?;
            self.cycles += Self::ea_time(mode, reg, long)
                + if long {
                    if mode == 0 || (mode == 7 && reg == 4) {
                        4
                    } else {
                        2
                    }
                } else {
                    0
                };
            let r = f(self.d[rx] & mask(sz), s);
            self.set_nz_keep_x(r, sz);
            self.d[rx] = (self.d[rx] & !mask(sz)) | (r & mask(sz));
            Ok(())
        } else {
            if !Self::alterable(mode, reg) || mode == 0 {
                return self.illegal(bus);
            }
            let dst = self.ea(bus, mode, reg, sz)?;
            let d = self.read_op(bus, dst, sz)?;
            self.cycles += Self::ea_time(mode, reg, long) + if long { 8 } else { 4 };
            let r = f(self.d[rx] & mask(sz), d);
            self.set_nz_keep_x(r, sz);
            self.write_op(bus, dst, sz, r)
        }
    }

    fn divide<B: M68kBus>(
        &mut self,
        bus: &mut B,
        mode: u16,
        reg: u16,
        rx: usize,
        signed: bool,
    ) -> R<()> {
        if mode == 1 || !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        let s = self.read_ea(bus, mode, reg, 2)?;
        self.cycles += Self::ea_time(mode, reg, false);
        let dividend = self.d[rx];
        if s == 0 {
            // GPGX clears only C (diagnostic builds); the 68000 also sets N
            // and Z (SingleStepTests).
            #[cfg(feature = "gpgx-parity")]
            {
                self.sr &= !C;
            }
            #[cfg(not(feature = "gpgx-parity"))]
            {
                self.sr &= !(V | C | N | Z);
                if !signed {
                    self.flag(N, dividend & 0x8000_0000 != 0);
                }
                self.flag(Z, true);
            }
            // Divide by zero takes 38 cycles plus EA time (GPGX, M68000UM).
            self.trap(bus, 5, 34);
            return Ok(());
        }
        self.sr &= !C;
        if signed {
            let dv = dividend as i32;
            let sv = s as u16 as i16 as i32;
            self.cycles += divs_cycles(dv, sv as i16);
            // GPGX gives $80000000 / -1 a zero quotient instead of an
            // overflow (diagnostic builds).
            #[cfg(feature = "gpgx-parity")]
            if dividend == 0x8000_0000 && sv == -1 {
                self.d[rx] = 0;
                self.sr = self.sr & !(N | V) | Z;
                return Ok(());
            }
            let q = (dv as i64) / (sv as i64);
            let rem = (dv as i64) % (sv as i64);
            if q > i64::from(i16::MAX) || q < i64::from(i16::MIN) {
                self.overflow_flags();
                return Ok(());
            }
            let q = q as u32 & 0xffff;
            self.d[rx] = ((rem as u32) << 16) | q;
            self.sr &= !V;
            self.flag(Z, q == 0);
            self.flag(N, q & 0x8000 != 0);
        } else {
            self.cycles += divu_cycles(dividend, s as u16);
            let q = dividend / s;
            let rem = dividend % s;
            if q > 0xffff {
                self.overflow_flags();
                return Ok(());
            }
            self.d[rx] = (rem << 16) | q;
            self.sr &= !V;
            self.flag(Z, q == 0);
            self.flag(N, q & 0x8000 != 0);
        }
        Ok(())
    }

    /// A divide overflow sets V and N and clears Z (SingleStepTests); GPGX
    /// leaves Z as it was (diagnostic builds).
    fn overflow_flags(&mut self) {
        self.sr |= V | N;
        #[cfg(not(feature = "gpgx-parity"))]
        {
            self.sr &= !Z;
        }
    }

    fn bcd<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
        add: bool,
    ) -> R<()> {
        if mode == 0 {
            let s = self.d[reg as usize] & 0xff;
            let d = self.d[rx] & 0xff;
            let r = if add {
                self.bcd_add(s, d)
            } else {
                self.bcd_sub(s, d)
            };
            self.d[rx] = (self.d[rx] & !0xff) | r;
            self.cycles += 2;
        } else {
            let _ = op;
            let s_op = self.ea(bus, 4, reg, 1)?;
            let s = self.read_op(bus, s_op, 1)?;
            let d_op = self.ea(bus, 4, rx as u16, 1)?;
            let d = self.read_op(bus, d_op, 1)?;
            let r = if add {
                self.bcd_add(s, d)
            } else {
                self.bcd_sub(s, d)
            };
            self.write_op(bus, d_op, 1, r)?;
            self.cycles += 14;
        }
        Ok(())
    }

    fn bcd_add(&mut self, s: u32, d: u32) -> u32 {
        let x = u32::from(self.sr & X != 0);
        let ss = d + s + x;
        let bc = ((d & s) | (!ss & d) | (!ss & s)) & 0x88;
        let dc = (((ss + 0x66) ^ ss) & 0x110) >> 1;
        let corf = (bc | dc) - ((bc | dc) >> 2);
        let rr = ss + corf;
        let carry = ((bc | (ss & !rr)) >> 7) & 1 != 0;
        let v = ((!ss & rr) >> 7) & 1 != 0;
        self.flag(X | C, carry);
        self.flag(V, v);
        self.flag(N, rr & 0x80 != 0);
        if rr & 0xff != 0 {
            self.sr &= !Z;
        }
        rr & 0xff
    }

    fn bcd_sub(&mut self, s: u32, d: u32) -> u32 {
        let x = u32::from(self.sr & X != 0);
        let dd = d.wrapping_sub(s).wrapping_sub(x);
        let bc = ((!d & s) | (dd & !d) | (dd & s)) & 0x88;
        let corf = bc - (bc >> 2);
        let rr = dd.wrapping_sub(corf);
        let carry = ((bc | (!dd & rr)) >> 7) & 1 != 0;
        let v = ((dd & !rr) >> 7) & 1 != 0;
        self.flag(X | C, carry);
        self.flag(V, v);
        self.flag(N, rr & 0x80 != 0);
        if rr & 0xff != 0 {
            self.sr &= !Z;
        }
        rr & 0xff
    }

    // ------------------------------------------------------ ADD / SUB

    fn add_sub<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
        is_add: bool,
    ) -> R<()> {
        let opm = (op >> 6) & 7;
        if !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        if opm == 3 || opm == 7 {
            let sz = if opm == 7 { 4 } else { 2 };
            let s = self.read_ea(bus, mode, reg, sz)?;
            let s = if sz == 2 { sext16(s) } else { s };
            self.a[rx] = if is_add {
                self.a[rx].wrapping_add(s)
            } else {
                self.a[rx].wrapping_sub(s)
            };
            self.cycles += Self::ea_time(mode, reg, sz == 4)
                + if sz == 2 || mode < 2 || (mode == 7 && reg == 4) {
                    4
                } else {
                    2
                };
            return Ok(());
        }
        let sz = size_bits(opm).unwrap();
        let long = sz == 4;
        if op & 0x100 != 0 && mode < 2 {
            // ADDX / SUBX
            let x = self.sr & X != 0;
            if mode == 0 {
                let s = self.d[reg as usize];
                let d = self.d[rx];
                let r = if is_add {
                    self.add(s, d, sz, x, true)
                } else {
                    self.sub(s, d, sz, x, true, false)
                };
                self.d[rx] = (self.d[rx] & !mask(sz)) | r;
                self.cycles += if long { 4 } else { 0 };
            } else {
                let (_, s) = self.pair_read(bus, reg, sz, true, false)?;
                let (d_op, d) = self.pair_read(bus, rx as u16, sz, true, true)?;
                let r = if is_add {
                    self.add(s, d, sz, x, true)
                } else {
                    self.sub(s, d, sz, x, true, false)
                };
                if sz == 4 {
                    let Op::M(a) = d_op else { unreachable!() };
                    self.wr(bus, a.wrapping_add(2), 2, r & 0xffff)?;
                    self.wr(bus, a, 2, r >> 16)?;
                } else {
                    self.write_op(bus, d_op, sz, r)?;
                }
                self.cycles += if long { 26 } else { 14 };
            }
            return Ok(());
        }
        if op & 0x100 == 0 {
            if mode == 1 && sz == 1 {
                return self.illegal(bus);
            }
            let s = self.read_ea(bus, mode, reg, sz)?;
            self.cycles += Self::ea_time(mode, reg, long)
                + if long {
                    if mode < 2 || (mode == 7 && reg == 4) {
                        4
                    } else {
                        2
                    }
                } else {
                    0
                };
            let d = self.d[rx];
            let r = if is_add {
                self.add(s, d, sz, false, false)
            } else {
                self.sub(s, d, sz, false, false, false)
            };
            self.d[rx] = (self.d[rx] & !mask(sz)) | r;
            Ok(())
        } else {
            if !Self::alterable(mode, reg) {
                return self.illegal(bus);
            }
            let dst = self.ea(bus, mode, reg, sz)?;
            let d = self.read_op(bus, dst, sz)?;
            self.cycles += Self::ea_time(mode, reg, long) + if long { 8 } else { 4 };
            let s = self.d[rx];
            let r = if is_add {
                self.add(s, d, sz, false, false)
            } else {
                self.sub(s, d, sz, false, false, false)
            };
            self.write_op(bus, dst, sz, r)
        }
    }

    // ----------------------------------------------------------- group B

    fn group_b<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        let opm = (op >> 6) & 7;
        if !Self::ea_valid(mode, reg) {
            return self.illegal(bus);
        }
        if opm == 3 || opm == 7 {
            let sz = if opm == 7 { 4 } else { 2 };
            let s = self.read_ea(bus, mode, reg, sz)?;
            let s = if sz == 2 { sext16(s) } else { s };
            self.cycles += 2 + Self::ea_time(mode, reg, sz == 4);
            self.sub(s, self.a[rx], 4, false, false, true);
            return Ok(());
        }
        let sz = size_bits(opm).unwrap();
        let long = sz == 4;
        if opm < 3 {
            if mode == 1 && sz == 1 {
                return self.illegal(bus);
            }
            let src = self.ea(bus, mode, reg, sz)?;
            let s = self.read_op(bus, src, sz)?;
            self.cycles += Self::ea_time(mode, reg, long) + if long { 2 } else { 0 };
            self.sub(s, self.d[rx], sz, false, false, true);
            return Ok(());
        }
        if mode == 1 {
            let (_, s) = self.pair_read(bus, reg, sz, false, false)?;
            let (_, d) = self.pair_read(bus, rx as u16, sz, false, true)?;
            self.sub(s, d, sz, false, false, true);
            self.cycles += if long { 16 } else { 8 };
            return Ok(());
        }
        if !Self::alterable(mode, reg) {
            return self.illegal(bus);
        }
        let dst = self.ea(bus, mode, reg, sz)?;
        let d = self.read_op(bus, dst, sz)?;
        self.cycles += if mode == 0 {
            if long { 4 } else { 0 }
        } else {
            Self::ea_time(mode, reg, long) + if long { 8 } else { 4 }
        };
        let r = d ^ (self.d[rx] & mask(sz));
        self.set_nz_keep_x(r, sz);
        self.write_op(bus, dst, sz, r)
    }

    // ----------------------------------------------------------- group C

    fn group_c<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        let opm = (op >> 6) & 7;
        if opm == 3 || opm == 7 {
            if mode == 1 || !Self::ea_valid(mode, reg) {
                return self.illegal(bus);
            }
            let s = self.read_ea(bus, mode, reg, 2)?;
            self.cycles += 34 + Self::ea_time(mode, reg, false);
            let r = if opm == 7 {
                let s16 = s as u16;
                let mut bits = (s16 << 1) ^ s16;
                let mut n = 0;
                while bits != 0 {
                    n += u32::from(bits & 1);
                    bits >>= 1;
                }
                self.cycles += 2 * n;
                ((self.d[rx] as u16 as i16 as i32) * (s16 as i16 as i32)) as u32
            } else {
                self.cycles += 2 * (s as u16).count_ones();
                (self.d[rx] & 0xffff) * (s & 0xffff)
            };
            self.d[rx] = r;
            self.set_nz_keep_x(r, 4);
            return Ok(());
        }
        if opm == 4 && mode < 2 {
            return self.bcd(bus, op, mode, reg, rx, true);
        }
        if opm == 5 && mode < 2 {
            let r = reg as usize;
            if mode == 0 {
                self.d.swap(rx, r);
            } else {
                self.a.swap(rx, r);
            }
            self.cycles += 2;
            return Ok(());
        }
        if opm == 6 && mode == 1 {
            std::mem::swap(&mut self.d[rx], &mut self.a[reg as usize]);
            self.cycles += 2;
            return Ok(());
        }
        self.logic(bus, op, mode, reg, rx, |a, b| a & b)
    }

    // ----------------------------------------------------------- group E

    fn group_e<B: M68kBus>(
        &mut self,
        bus: &mut B,
        op: u16,
        mode: u16,
        reg: u16,
        rx: usize,
    ) -> R<()> {
        let left = op & 0x100 != 0;
        if (op >> 6) & 3 == 3 {
            if op & 0x800 != 0 || mode < 2 || !Self::alterable(mode, reg) {
                return self.illegal(bus);
            }
            let kind = (op >> 9) & 3;
            let dst = self.ea(bus, mode, reg, 2)?;
            let v = self.read_op(bus, dst, 2)?;
            self.cycles += 4 + Self::ea_time(mode, reg, false);
            let r = self.shift(kind, left, v, 1, 2);
            return self.write_op(bus, dst, 2, r);
        }
        let sz = size_bits(op >> 6).unwrap();
        let count = if op & 0x20 != 0 {
            self.d[rx] & 63
        } else {
            let c = rx as u32;
            if c == 0 { 8 } else { c }
        };
        let kind = (op >> 3) & 3;
        let r = reg as usize;
        let v = self.d[r] & mask(sz);
        let res = self.shift(kind, left, v, count, sz);
        self.d[r] = (self.d[r] & !mask(sz)) | res;
        self.cycles += 2 + 2 * count + if sz == 4 { 2 } else { 0 };
        Ok(())
    }

    fn shift(&mut self, kind: u16, left: bool, v: u32, count: u32, sz: u32) -> u32 {
        let m = mask(sz);
        let hb = msb(sz);
        let mut v = v & m;
        let mut c = false;
        let mut ovf = false;
        let mut x = self.sr & X != 0;
        for _ in 0..count {
            match (kind, left) {
                (0, true) | (1, true) => {
                    c = v & hb != 0;
                    let nv = (v << 1) & m;
                    if kind == 0 && (nv ^ v) & hb != 0 {
                        ovf = true;
                    }
                    v = nv;
                    x = c;
                }
                (0, false) => {
                    c = v & 1 != 0;
                    v = (v >> 1) | (v & hb);
                    x = c;
                }
                (1, false) => {
                    c = v & 1 != 0;
                    v >>= 1;
                    x = c;
                }
                (2, true) => {
                    c = v & hb != 0;
                    v = ((v << 1) & m) | u32::from(x);
                    x = c;
                }
                (2, false) => {
                    c = v & 1 != 0;
                    v = (v >> 1) | if x { hb } else { 0 };
                    x = c;
                }
                (_, true) => {
                    c = v & hb != 0;
                    v = ((v << 1) & m) | u32::from(c);
                }
                _ => {
                    c = v & 1 != 0;
                    v = (v >> 1) | if c { hb } else { 0 };
                }
            }
        }
        self.sr &= !(N | Z | V | C);
        if kind == 2 {
            self.flag(X, x);
            c = x;
        } else if kind != 3 && count > 0 {
            self.flag(X, x);
        }
        self.flag(C, c && (count > 0 || kind == 2));
        self.flag(V, ovf);
        self.flag(Z, v == 0);
        self.flag(N, v & hb != 0);
        v
    }

    // -------------------------------------------------------- save states

    pub fn save(&self, w: &mut StateWriter) {
        for v in self.d.iter().chain(self.a.iter()) {
            w.u32(*v);
        }
        w.u32(self.pc);
        w.u16(self.sr);
        w.u32(self.other_sp);
        w.bool(self.stopped);
        w.bool(self.halted);
        w.u8(self.ipl);
        w.u8(self.ipl_prev);
        w.u64(self.total_cycles);
        w.bool(self.trace_pending);
        w.u16(self.ir);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_legacy(r);
        self.trace_pending = r.bool();
        self.ir = r.u16();
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) {
        for d in &mut self.d {
            *d = r.u32();
        }
        for a in &mut self.a {
            *a = r.u32();
        }
        self.pc = r.u32();
        self.sr = r.u16();
        self.other_sp = r.u32();
        self.stopped = r.bool();
        self.halted = r.bool();
        self.ipl = r.u8();
        self.ipl_prev = r.u8();
        self.total_cycles = r.u64();
        self.trace_pending = false;
        self.ir = 0;
    }
}

fn divu_cycles(dividend: u32, divisor: u16) -> u32 {
    let divisor = u32::from(divisor) << 16;
    let mut dividend = dividend;
    if dividend >= divisor {
        return 6;
    }
    let mut mcycles = 38;
    let hdivisor = divisor;
    for _ in 0..15 {
        let temp = dividend;
        dividend <<= 1;
        if temp & 0x8000_0000 != 0 {
            dividend = dividend.wrapping_sub(hdivisor);
        } else {
            mcycles += 2;
            if dividend >= hdivisor {
                dividend = dividend.wrapping_sub(hdivisor);
                mcycles -= 1;
            }
        }
    }
    mcycles * 2 - 4
}

fn divs_cycles(dividend: i32, divisor: i16) -> u32 {
    let mut mcycles = 6;
    if dividend < 0 {
        mcycles += 1;
    }
    let abs_dividend = dividend.unsigned_abs();
    let abs_divisor = u32::from(divisor.unsigned_abs());
    if (abs_dividend >> 16) >= abs_divisor {
        return (mcycles + 2) * 2 - 4;
    }
    let mut aquot = abs_dividend / abs_divisor;
    mcycles += 55;
    if divisor >= 0 {
        if dividend >= 0 {
            mcycles -= 1;
        } else {
            mcycles += 1;
        }
    }
    for _ in 0..15 {
        if (aquot as i16) >= 0 {
            mcycles += 1;
        }
        aquot <<= 1;
    }
    mcycles * 2 - 4
}

#[cfg(test)]
mod tests;
