#[cfg(all(
    target_arch = "arm",
    target_endian = "little",
    any(target_os = "linux", target_os = "android")
))]
mod arm_neon;
mod background;
mod bus;
#[cfg(feature = "libretro")]
mod cheats;
pub mod chips;
pub mod cpu;
pub mod genesis;
#[cfg(feature = "libretro")]
mod libretro;
mod m68k;
#[cfg(any(feature = "libretro", feature = "player"))]
mod machine;
#[cfg(feature = "player")]
mod netplay;
mod palette;
#[cfg(feature = "player")]
pub mod player;
pub mod scd;
pub mod sms;
pub mod state;
#[cfg(feature = "trace")]
pub mod trace;

pub use bus::{Access, Bus, BusEvent, MAX_ROM_BYTES};
pub use m68k::M68k;
use std::fmt;

const M68K_DIVIDER: u64 = 7;
const M68K_BUS_TICKS: u64 = 4 * M68K_DIVIDER;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Region {
    Ntsc,
    Pal,
}

impl Region {
    pub const fn master_hz(self) -> u64 {
        match self {
            Self::Ntsc => 53_693_175,
            Self::Pal => 53_203_424,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EmuError {
    InvalidRomSize,
    Unmapped(u32),
    ReadOnly(u32),
    Unaligned(u32),
    UnsupportedOpcode { pc: u32, opcode: u16 },
    InvalidInterruptLevel(u8),
    ClockOverflow,
}

impl fmt::Display for EmuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRomSize => write!(f, "flat ROM must be 8..={MAX_ROM_BYTES} bytes"),
            Self::Unmapped(addr) => write!(f, "unmapped bus address ${addr:06X}"),
            Self::ReadOnly(addr) => write!(f, "write to read-only ROM at ${addr:06X}"),
            Self::Unaligned(addr) => write!(f, "unaligned word access at ${addr:06X}"),
            Self::UnsupportedOpcode { pc, opcode } => {
                write!(f, "unsupported opcode ${opcode:04X} at PC=${pc:08X}")
            }
            Self::InvalidInterruptLevel(level) => {
                write!(f, "interrupt level must be 0..=7, got {level}")
            }
            Self::ClockOverflow => f.write_str("master clock would overflow"),
        }
    }
}

impl std::error::Error for EmuError {}

pub struct Machine {
    pub bus: Bus,
    pub cpu: M68k,
    region: Region,
    ticks: u64,
    until_cpu: u64,
}

impl Machine {
    pub fn from_rom(rom: Vec<u8>) -> Result<Self, EmuError> {
        Self::from_rom_in_region(rom, Region::Ntsc)
    }

    pub fn from_rom_in_region(rom: Vec<u8>, region: Region) -> Result<Self, EmuError> {
        let bus = Bus::new(rom)?;
        let cpu = M68k::reset(&bus)?;
        Ok(Self {
            bus,
            cpu,
            region,
            ticks: 0,
            until_cpu: M68K_BUS_TICKS,
        })
    }

    pub fn region(&self) -> Region {
        self.region
    }

    /// Deterministic hard reset: clear work RAM, CPU and scheduler state.
    /// The work RAM allocation is retained for frontend memory observers.
    pub fn reset(&mut self) -> Result<(), EmuError> {
        let cpu = M68k::reset(&self.bus)?;
        self.bus.clear_work_ram();
        self.cpu = cpu;
        self.ticks = 0;
        self.until_cpu = M68K_BUS_TICKS;
        Ok(())
    }

    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    pub fn set_interrupt_level(&mut self, level: u8) -> Result<(), EmuError> {
        self.cpu.set_interrupt_level(level)
    }

    pub fn advance_ticks(&mut self, ticks: u64) -> Result<u64, EmuError> {
        self.advance_ticks_traced(ticks, |_| {})
    }

    pub fn advance_ticks_traced(
        &mut self,
        ticks: u64,
        mut trace: impl FnMut(BusEvent),
    ) -> Result<u64, EmuError> {
        let end = self
            .ticks
            .checked_add(ticks)
            .ok_or(EmuError::ClockOverflow)?;
        let mut retired = 0;
        while end - self.ticks >= self.until_cpu {
            self.ticks += self.until_cpu;
            let mut port = bus::CpuPort {
                bus: &mut self.bus,
                tick: self.ticks,
                trace: &mut trace,
            };
            let event = self.cpu.clock_event(&mut port);
            self.until_cpu = u64::from(self.cpu.next_event_cycles()) * M68K_DIVIDER;
            retired += u64::from(event?);
        }
        self.until_cpu -= end - self.ticks;
        self.ticks = end;
        Ok(retired)
    }

    pub fn step(&mut self) -> Result<(), EmuError> {
        while self.advance_ticks(self.until_cpu)? == 0 {}
        Ok(())
    }
}

#[cfg(test)]
mod tests;
