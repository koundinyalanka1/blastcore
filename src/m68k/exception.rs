use super::{M68k, Phase};
use crate::{BusEvent, EmuError, bus::CpuPort};

pub(super) const SUPERVISOR: u16 = 0x2000;

pub(super) enum Cause {
    Autovector(u8),
    Privilege,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Frame {
    sp: u32,
    words: [u16; 3],
    index: u8,
}

impl Frame {
    fn address(self) -> u32 {
        self.sp.wrapping_add(2 * u32::from(self.index))
    }
    fn pc(self) -> u32 {
        (u32::from(self.words[1]) << 16) | u32::from(self.words[2])
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum State {
    Push {
        frame: Frame,
        vector: u32,
        tail: u8,
    },
    Vector {
        addr: u32,
        sp: u32,
        high: Option<u16>,
        tail: u8,
    },
    Dispatch {
        pc: u32,
        sp: u32,
        cycles: u8,
    },
    Pop(Frame),
    Restore(Frame),
    StatusImmediate,
    ApplyStatus(u16),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) struct SystemOp(State);

impl SystemOp {
    pub(super) fn enter(cpu: &mut M68k, cause: Cause) -> Self {
        let saved = cpu.sr;
        let supervisor = (saved | SUPERVISOR) & !0x8000;
        let (vector, status, tail) = match cause {
            Cause::Autovector(level) => (
                24 + u32::from(level),
                (supervisor & !0x0700) | (u16::from(level) << 8),
                20,
            ),
            Cause::Privilege => (8, supervisor, 10),
        };
        cpu.set_status(status);
        let frame = Frame {
            sp: cpu.a[7].wrapping_sub(6),
            words: [saved, (cpu.pc >> 16) as u16, cpu.pc as u16],
            index: 0,
        };
        Self(State::Push {
            frame,
            vector: vector * 4,
            tail,
        })
    }

    pub(super) fn rte(sp: u32) -> Self {
        Self(State::Pop(Frame {
            sp,
            words: [0; 3],
            index: 0,
        }))
    }
    pub(super) fn write_status() -> Self {
        Self(State::StatusImmediate)
    }
    pub(super) fn cycles(self) -> u8 {
        match self.0 {
            State::Dispatch { cycles, .. } => cycles,
            State::ApplyStatus(_) => 8,
            _ => 4,
        }
    }

    pub(super) fn event(
        self,
        cpu: &mut M68k,
        bus: &mut CpuPort<'_, impl FnMut(BusEvent)>,
    ) -> Result<bool, EmuError> {
        let next = match self.0 {
            State::Push {
                mut frame,
                vector,
                tail,
            } => {
                bus.write16(frame.address(), frame.words[usize::from(frame.index)])?;
                frame.index += 1;
                if frame.index == 3 {
                    State::Vector {
                        addr: vector,
                        sp: frame.sp,
                        high: None,
                        tail,
                    }
                } else {
                    State::Push {
                        frame,
                        vector,
                        tail,
                    }
                }
            }
            State::Vector {
                addr,
                sp,
                high: None,
                tail,
            } => State::Vector {
                addr,
                sp,
                high: Some(bus.read16(addr)?),
                tail,
            },
            State::Vector {
                addr,
                sp,
                high: Some(high),
                tail,
            } => {
                let low = bus.read16(addr + 2)?;
                State::Dispatch {
                    pc: (u32::from(high) << 16) | u32::from(low),
                    sp,
                    cycles: tail,
                }
            }
            State::Dispatch { pc, sp, .. } => {
                cpu.a[7] = sp;
                cpu.pc = pc;
                cpu.phase = Phase::Fetch;
                return Ok(false);
            }
            State::Pop(mut frame) => {
                frame.words[usize::from(frame.index)] = bus.read16(frame.address())?;
                frame.index += 1;
                if frame.index == 3 {
                    State::Restore(frame)
                } else {
                    State::Pop(frame)
                }
            }
            State::Restore(frame) => {
                cpu.a[7] = frame.sp.wrapping_add(6);
                cpu.set_status(frame.words[0]);
                return Ok(cpu.retire(frame.pc(), None));
            }
            State::StatusImmediate => State::ApplyStatus(bus.read16(cpu.pc.wrapping_add(2))?),
            State::ApplyStatus(status) => {
                cpu.set_status(status);
                return Ok(cpu.retire(cpu.pc.wrapping_add(4), None));
            }
        };
        cpu.phase = Phase::System(Self(next));
        Ok(false)
    }
}
