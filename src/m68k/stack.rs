use super::{M68k, Phase};
use crate::{BusEvent, EmuError, bus::CpuPort};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum StackOp {
    Displacement,
    Push {
        pc: u32,
        resume: u32,
        sp: u32,
        low: bool,
        tail: u8,
    },
    Pop {
        sp: u32,
        high: Option<u16>,
    },
    Finish {
        pc: u32,
        sp: u32,
        cycles: u8,
    },
}

impl StackOp {
    pub(super) fn call(base: u32, sp: u32, displacement: i32, word: bool) -> Self {
        Self::Push {
            pc: base.wrapping_add_signed(displacement),
            resume: if word { base.wrapping_add(2) } else { base },
            sp: sp.wrapping_sub(4),
            low: false,
            tail: if word { 2 } else { 6 },
        }
    }

    pub(super) fn event(
        self,
        cpu: &mut M68k,
        bus: &mut CpuPort<'_, impl FnMut(BusEvent)>,
    ) -> Result<bool, EmuError> {
        let next = match self {
            Self::Displacement => {
                let base = cpu.pc.wrapping_add(2);
                let displacement = bus.read16(base)? as i16;
                Self::call(base, cpu.a[7], i32::from(displacement), true)
            }
            Self::Push {
                pc,
                resume,
                sp,
                low,
                tail,
            } => {
                if low {
                    bus.write16(sp.wrapping_add(2), resume as u16)?;
                    Self::Finish {
                        pc,
                        sp,
                        cycles: tail,
                    }
                } else {
                    bus.write16(sp, (resume >> 16) as u16)?;
                    Self::Push {
                        pc,
                        resume,
                        sp,
                        low: true,
                        tail,
                    }
                }
            }
            Self::Pop { sp, high: None } => Self::Pop {
                sp,
                high: Some(bus.read16(sp)?),
            },
            Self::Pop {
                sp,
                high: Some(high),
            } => {
                let low = bus.read16(sp.wrapping_add(2))?;
                Self::Finish {
                    pc: (u32::from(high) << 16) | u32::from(low),
                    sp: sp.wrapping_add(4),
                    cycles: 4,
                }
            }
            Self::Finish { pc, sp, .. } => {
                cpu.a[7] = sp;
                return Ok(cpu.retire(pc, None));
            }
        };
        cpu.phase = Phase::Stack(next);
        Ok(false)
    }
}
