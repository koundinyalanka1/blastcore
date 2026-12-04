use crate::EmuError;

pub const MAX_ROM_BYTES: usize = 4 * 1024 * 1024;
const ADDRESS_MASK: u32 = 0xff_ffff;
const RAM_BASE: u32 = 0xe0_0000;
pub(crate) const RAM_BYTES: usize = 0x10000;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Access {
    Read8(u8),
    Read16(u16),
    Write8(u8),
    Write16(u16),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct BusEvent {
    pub tick: u64,
    pub address: u32,
    pub access: Access,
}

pub(crate) struct CpuPort<'a, F> {
    pub bus: &'a mut Bus,
    pub tick: u64,
    pub trace: &'a mut F,
}

impl<F: FnMut(BusEvent)> CpuPort<'_, F> {
    fn record(&mut self, addr: u32, access: Access) {
        (self.trace)(BusEvent {
            tick: self.tick,
            address: addr & ADDRESS_MASK,
            access,
        });
    }

    pub fn read8(&mut self, addr: u32) -> Result<u8, EmuError> {
        let value = self.bus.read8(addr)?;
        self.record(addr, Access::Read8(value));
        Ok(value)
    }

    pub fn read16(&mut self, addr: u32) -> Result<u16, EmuError> {
        let value = self.bus.read16(addr)?;
        self.record(addr, Access::Read16(value));
        Ok(value)
    }

    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), EmuError> {
        self.bus.write8(addr, value)?;
        self.record(addr, Access::Write8(value));
        Ok(())
    }

    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), EmuError> {
        self.bus.write16(addr, value)?;
        self.record(addr, Access::Write16(value));
        Ok(())
    }
}

pub struct Bus {
    rom: Vec<u8>,
    ram: Vec<u8>,
}

impl Bus {
    pub(crate) fn clear_work_ram(&mut self) {
        self.ram.fill(0);
    }

    pub(crate) fn new(rom: Vec<u8>) -> Result<Self, EmuError> {
        if !(8..=MAX_ROM_BYTES).contains(&rom.len()) {
            return Err(EmuError::InvalidRomSize);
        }
        Ok(Self {
            rom,
            ram: vec![0; RAM_BYTES],
        })
    }

    pub fn read8(&self, addr: u32) -> Result<u8, EmuError> {
        let addr = addr & ADDRESS_MASK;
        if addr >= RAM_BASE {
            return Ok(self.ram[(addr as usize) & (RAM_BYTES - 1)]);
        }
        self.rom
            .get(addr as usize)
            .copied()
            .ok_or(EmuError::Unmapped(addr))
    }

    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), EmuError> {
        let addr = addr & ADDRESS_MASK;
        if addr >= RAM_BASE {
            self.ram[(addr as usize) & (RAM_BYTES - 1)] = value;
            Ok(())
        } else if (addr as usize) < self.rom.len() {
            Err(EmuError::ReadOnly(addr))
        } else {
            Err(EmuError::Unmapped(addr))
        }
    }

    fn aligned(addr: u32) -> Result<u32, EmuError> {
        let addr = addr & ADDRESS_MASK;
        if addr & 1 == 0 {
            Ok(addr)
        } else {
            Err(EmuError::Unaligned(addr))
        }
    }

    pub fn read16(&self, addr: u32) -> Result<u16, EmuError> {
        let addr = Self::aligned(addr)?;
        Ok(u16::from_be_bytes([
            self.read8(addr)?,
            self.read8(addr + 1)?,
        ]))
    }

    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), EmuError> {
        let addr = Self::aligned(addr)?;
        let [high, low] = value.to_be_bytes();
        self.write8(addr, high)?;
        self.write8(addr + 1, low)
    }

    pub fn read32(&self, addr: u32) -> Result<u32, EmuError> {
        let high = u32::from(self.read16(addr)?);
        let low = u32::from(self.read16(addr.wrapping_add(2))?);
        Ok((high << 16) | low)
    }

    pub fn write32(&mut self, addr: u32, value: u32) -> Result<(), EmuError> {
        self.write16(addr, (value >> 16) as u16)?;
        self.write16(addr.wrapping_add(2), value as u16)
    }
}
