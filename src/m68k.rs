mod exception;
mod stack;

use crate::{Bus, BusEvent, EmuError, bus::CpuPort};
use exception::{Cause, SUPERVISOR, SystemOp};
use stack::StackOp;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Size {
    Byte,
    Word,
    Long,
}

impl Size {
    fn mask(self) -> u32 {
        match self {
            Self::Byte => 0xff,
            Self::Word => 0xffff,
            Self::Long => u32::MAX,
        }
    }

    fn nz(self, value: u32) -> u16 {
        let signed = match self {
            Self::Byte => i32::from(value as i8),
            Self::Word => i32::from(value as i16),
            Self::Long => value as i32,
        };
        if signed < 0 {
            8
        } else if signed == 0 {
            4
        } else {
            0
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Destination {
    Data(usize),
    Address(usize),
    Indirect { reg: usize, postincrement: bool },
    AbsoluteLong,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum MovePhase {
    Immediate,
    SourceAddress,
    Read(u32),
    DestinationAddress,
    Write(u32),
    WriteLow(u32),
    Complete,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct MoveOp {
    size: Size,
    dest: Destination,
    source_postincrement: Option<usize>,
    phase: MovePhase,
    next_pc: u32,
    high: Option<u16>,
    value: u32,
}

impl MoveOp {
    fn decode(opcode: u16, next_pc: u32, data: &[u32; 8], address: &[u32; 8]) -> Option<Self> {
        let size = match opcode >> 12 {
            1 => Size::Byte,
            2 => Size::Long,
            3 => Size::Word,
            _ => return None,
        };
        let dest = match ((opcode >> 6) & 7, (opcode >> 9) & 7) {
            (0, n) => Destination::Data(usize::from(n)),
            (1, n) if size != Size::Byte => Destination::Address(usize::from(n)),
            (mode @ 2..=3, n) => Destination::Indirect {
                reg: usize::from(n),
                postincrement: mode == 3,
            },
            (7, 1) => Destination::AbsoluteLong,
            _ => return None,
        };
        let mut op = Self {
            size,
            dest,
            source_postincrement: None,
            phase: MovePhase::Immediate,
            next_pc,
            high: None,
            value: 0,
        };
        match ((opcode >> 3) & 7, opcode & 7) {
            (0, n) => op.latch_source(data[usize::from(n)], address),
            (1, n) if size != Size::Byte => op.latch_source(address[usize::from(n)], address),
            (mode @ 2..=3, n) => {
                let reg = usize::from(n);
                op.phase = MovePhase::Read(address[reg]);
                op.source_postincrement = (mode == 3).then_some(reg);
            }
            (7, 1) => op.phase = MovePhase::SourceAddress,
            (7, 4) => {}
            _ => return None,
        }
        Some(op)
    }

    fn latch_source(&mut self, value: u32, address: &[u32; 8]) {
        self.value = value & self.size.mask();
        // Resolve the destination only after the entire source operand completes,
        // including its postincrement when both operands use the same An.
        self.phase = match self.dest {
            Destination::Data(_) | Destination::Address(_) => MovePhase::Complete,
            Destination::Indirect { reg, .. } => MovePhase::Write(address[reg]),
            Destination::AbsoluteLong => MovePhase::DestinationAddress,
        };
    }

    fn increment(&self, address: &mut [u32; 8], reg: usize) {
        let stride = match self.size {
            Size::Byte if reg != 7 => 1,
            Size::Byte | Size::Word => 2,
            Size::Long => 4,
        };
        address[reg] = address[reg].wrapping_add(stride);
    }

    fn finish_read(&mut self, value: u32, address: &mut [u32; 8]) {
        // Starter fault contract: commit increments per completed operand, not
        // per bus word or at instruction retirement. Earlier transfers survive faults.
        if let Some(reg) = self.source_postincrement {
            self.increment(address, reg);
        }
        self.latch_source(value, address);
    }

    fn finish_write(&mut self, address: &mut [u32; 8]) {
        if let Destination::Indirect {
            reg,
            postincrement: true,
        } = self.dest
        {
            self.increment(address, reg);
        }
        self.phase = MovePhase::Complete;
    }

    fn assemble(&mut self, word: u16, long: bool) -> Option<u32> {
        if !long {
            return Some(u32::from(word));
        }
        if let Some(high) = self.high.take() {
            Some((u32::from(high) << 16) | u32::from(word))
        } else {
            self.high = Some(word);
            None
        }
    }

    fn extension(
        &mut self,
        bus: &mut CpuPort<'_, impl FnMut(BusEvent)>,
        long: bool,
    ) -> Result<Option<u32>, EmuError> {
        let word = bus.read16(self.next_pc)?;
        self.next_pc = self.next_pc.wrapping_add(2);
        Ok(self.assemble(word, long))
    }

    fn cycle(
        &mut self,
        bus: &mut CpuPort<'_, impl FnMut(BusEvent)>,
        address: &mut [u32; 8],
    ) -> Result<(), EmuError> {
        match self.phase {
            MovePhase::Immediate => {
                if let Some(value) = self.extension(bus, self.size == Size::Long)? {
                    self.latch_source(value, address);
                }
            }
            MovePhase::SourceAddress | MovePhase::DestinationAddress => {
                if let Some(addr) = self.extension(bus, true)? {
                    self.phase = if self.phase == MovePhase::SourceAddress {
                        MovePhase::Read(addr)
                    } else {
                        MovePhase::Write(addr)
                    };
                }
            }
            MovePhase::Read(addr) => {
                if self.size == Size::Byte {
                    self.finish_read(u32::from(bus.read8(addr)?), address);
                } else {
                    let addr = if self.high.is_some() {
                        addr.wrapping_add(2)
                    } else {
                        addr
                    };
                    let word = bus.read16(addr)?;
                    if let Some(value) = self.assemble(word, self.size == Size::Long) {
                        self.finish_read(value, address);
                    }
                }
            }
            MovePhase::Write(addr) => {
                match self.size {
                    Size::Byte => bus.write8(addr, self.value as u8)?,
                    Size::Word => bus.write16(addr, self.value as u16)?,
                    Size::Long => {
                        bus.write16(addr, (self.value >> 16) as u16)?;
                        self.phase = MovePhase::WriteLow(addr.wrapping_add(2));
                        return Ok(());
                    }
                }
                self.finish_write(address);
            }
            MovePhase::WriteLow(addr) => {
                bus.write16(addr, self.value as u16)?;
                self.finish_write(address);
            }
            MovePhase::Complete => unreachable!("a completed MOVE is never pending"),
        }
        Ok(())
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Writeback {
    reg: usize,
    value: u32,
    ccr: u16,
}

impl Writeback {
    fn quick(opcode: u16, data: &[u32; 8]) -> Option<(Size, Self)> {
        if opcode & 0xf038 != 0x5000 {
            return None;
        }
        let size = match (opcode >> 6) & 3 {
            0 => Size::Byte,
            1 => Size::Word,
            2 => Size::Long,
            _ => return None,
        };
        let reg = usize::from(opcode & 7);
        let mask = size.mask();
        let lhs = data[reg] & mask;
        let rhs = match (opcode >> 9) & 7 {
            0 => 8,
            n => u32::from(n),
        };
        let (result, carry, overflow) = if opcode & 0x0100 != 0 {
            let result = lhs.wrapping_sub(rhs) & mask;
            (result, lhs < rhs, (lhs ^ rhs) & (lhs ^ result))
        } else {
            let result = lhs.wrapping_add(rhs) & mask;
            (result, lhs > mask - rhs, !(lhs ^ rhs) & (lhs ^ result))
        };
        let sign = (mask >> 1) + 1;
        let ccr =
            size.nz(result) | (u16::from(overflow & sign != 0) << 1) | (u16::from(carry) * 0x11);
        Some((
            size,
            Self {
                reg,
                value: (data[reg] & !mask) | result,
                ccr,
            },
        ))
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Phase {
    Fetch,
    Move(MoveOp),
    Stack(StackOp),
    System(SystemOp),
    BranchWord {
        taken: bool,
    },
    Retire {
        pc: u32,
        cycles: u8,
        write: Option<Writeback>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct M68k {
    pub d: [u32; 8],
    pub a: [u32; 8],
    pub pc: u32,
    pub sr: u16,
    phase: Phase,
    inactive_sp: u32,
    irq_level: u8,
    level_seven_edge: bool,
}

impl M68k {
    pub(crate) fn reset(bus: &Bus) -> Result<Self, EmuError> {
        let mut a = [0; 8];
        a[7] = bus.read32(0)?;
        Ok(Self {
            d: [0; 8],
            a,
            pc: bus.read32(4)?,
            sr: 0x2700,
            phase: Phase::Fetch,
            inactive_sp: 0,
            irq_level: 0,
            level_seven_edge: false,
        })
    }

    pub fn set_status(&mut self, status: u16) {
        if (self.sr ^ status) & SUPERVISOR != 0 {
            std::mem::swap(&mut self.a[7], &mut self.inactive_sp);
        }
        self.sr = status & 0xa71f;
    }

    pub(crate) fn set_interrupt_level(&mut self, level: u8) -> Result<(), EmuError> {
        if level > 7 {
            return Err(EmuError::InvalidInterruptLevel(level));
        }
        self.level_seven_edge |= self.irq_level < 7 && level == 7;
        self.irq_level = level;
        Ok(())
    }

    fn pending_interrupt(&mut self) -> Option<u8> {
        if std::mem::take(&mut self.level_seven_edge) {
            return Some(7);
        }
        let mask = ((self.sr >> 8) & 7) as u8;
        (self.irq_level > mask).then_some(self.irq_level)
    }

    pub(crate) fn next_event_cycles(&self) -> u8 {
        match self.phase {
            Phase::System(op) => op.cycles(),
            Phase::Retire { cycles, .. } | Phase::Stack(StackOp::Finish { cycles, .. }) => cycles,
            _ => 4,
        }
    }

    fn condition(&self, code: u16) -> bool {
        let (c, v, z, n) = (
            self.sr & 1 != 0,
            self.sr & 2 != 0,
            self.sr & 4 != 0,
            self.sr & 8 != 0,
        );
        let positive = match code >> 1 {
            0 => true,
            1 => !c && !z,
            2 => !c,
            3 => !z,
            4 => !v,
            5 => !n,
            6 => n == v,
            _ => !z && n == v,
        };
        positive != (code & 1 != 0)
    }

    fn branch(&mut self, taken: bool, displacement: i32, word: bool) {
        let base = self.pc.wrapping_add(2);
        let pc = if taken {
            base.wrapping_add_signed(displacement)
        } else if word {
            base.wrapping_add(2)
        } else {
            base
        };
        let cycles = match (taken, word) {
            (true, true) => 2,
            (true, false) => 6,
            _ => 4,
        };
        self.phase = Phase::Retire {
            pc,
            cycles,
            write: None,
        };
    }

    fn retire(&mut self, pc: u32, write: Option<Writeback>) -> bool {
        if let Some(write) = write {
            self.d[write.reg] = write.value;
            self.sr = (self.sr & !0x001f) | write.ccr;
        }
        self.pc = pc;
        self.phase = Phase::Fetch;
        true
    }

    fn finish_move(&mut self, op: MoveOp) -> bool {
        if op.phase != MovePhase::Complete {
            self.phase = Phase::Move(op);
            return false;
        }
        if let Destination::Address(n) = op.dest {
            self.a[n] = if op.size == Size::Word {
                i32::from(op.value as i16) as u32
            } else {
                op.value
            };
            return self.retire(op.next_pc, None);
        }
        if let Destination::Data(n) = op.dest {
            self.d[n] = (self.d[n] & !op.size.mask()) | op.value;
        }
        self.sr = (self.sr & !0x000f) | op.size.nz(op.value);
        self.retire(op.next_pc, None)
    }

    pub(crate) fn clock_event(
        &mut self,
        bus: &mut CpuPort<'_, impl FnMut(BusEvent)>,
    ) -> Result<bool, EmuError> {
        let next_pc = self.pc.wrapping_add(2);
        match self.phase {
            Phase::Fetch => {
                if let Some(level) = self.pending_interrupt() {
                    self.phase = Phase::System(SystemOp::enter(self, Cause::Autovector(level)));
                    return Ok(false);
                }
            }
            Phase::System(op) => return op.event(self, bus),
            Phase::Move(mut op) => {
                op.cycle(bus, &mut self.a)?;
                return Ok(self.finish_move(op));
            }
            Phase::BranchWord { taken } => {
                let displacement = bus.read16(next_pc)? as i16;
                self.branch(taken, i32::from(displacement), true);
                return Ok(false);
            }
            Phase::Stack(op) => return op.event(self, bus),
            Phase::Retire { pc, write, .. } => return Ok(self.retire(pc, write)),
        }
        let opcode = bus.read16(self.pc)?;
        match opcode {
            0x4e71 => Ok(self.retire(next_pc, None)),
            0x4e73 | 0x46fc => {
                self.phase = Phase::System(if self.sr & SUPERVISOR == 0 {
                    SystemOp::enter(self, Cause::Privilege)
                } else if opcode == 0x4e73 {
                    SystemOp::rte(self.a[7])
                } else {
                    SystemOp::write_status()
                });
                Ok(false)
            }
            0x4e75 => {
                self.phase = Phase::Stack(StackOp::Pop {
                    sp: self.a[7],
                    high: None,
                });
                Ok(false)
            }
            0x6100..=0x61ff => {
                let displacement = opcode as u8 as i8;
                self.phase = Phase::Stack(if displacement == 0 {
                    StackOp::Displacement
                } else {
                    StackOp::call(next_pc, self.a[7], i32::from(displacement), false)
                });
                Ok(false)
            }
            op if op & 0xf100 == 0x7000 => {
                let value = i32::from(op as u8 as i8) as u32;
                self.d[usize::from((op >> 9) & 7)] = value;
                self.sr = (self.sr & !0x000f) | Size::Long.nz(value);
                Ok(self.retire(next_pc, None))
            }
            0x6000..=0x60ff | 0x6200..=0x6fff => {
                let taken = self.condition((opcode >> 8) & 15);
                let displacement = opcode as u8 as i8;
                if displacement == 0 {
                    self.phase = Phase::BranchWord { taken };
                } else {
                    self.branch(taken, i32::from(displacement), false);
                }
                Ok(false)
            }
            _ => {
                if let Some((size, write)) = Writeback::quick(opcode, &self.d) {
                    if size != Size::Long {
                        return Ok(self.retire(next_pc, Some(write)));
                    }
                    self.phase = Phase::Retire {
                        pc: next_pc,
                        cycles: 4,
                        write: Some(write),
                    };
                    return Ok(false);
                }
                let op = MoveOp::decode(opcode, next_pc, &self.d, &self.a).ok_or(
                    EmuError::UnsupportedOpcode {
                        pc: self.pc,
                        opcode,
                    },
                )?;
                Ok(self.finish_move(op))
            }
        }
    }
}
