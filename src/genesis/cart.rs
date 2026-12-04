//! Genesis cartridge: header, region, SRAM and the Sega SSF2 bank mapper.

use crate::state::{StateReader, StateWriter};

/// Regions a cartridge header lists. With none listed the console is American.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Regions {
    pub japan: bool,
    pub japan_pal: bool,
    pub usa: bool,
    pub europe: bool,
}

#[derive(Clone, Debug)]
pub struct Cart {
    pub rom: Vec<u8>,
    pub sram: Vec<u8>,
    pub sram_start: u32,
    pub sram_end: u32,
    pub sram_enabled: bool,
    pub has_sram: bool,
    banked: bool,
    banks: [u8; 8],
    pub regions: Regions,
}

impl Cart {
    pub fn new(data: &[u8]) -> Result<Self, String> {
        let mut rom = data.to_vec();
        if rom.len() % 0x4000 == 512 && rom.len() > 512 && rom[8] == 0xaa && rom[9] == 0xbb {
            rom = deinterleave_smd(&rom[512..]);
        }
        if rom.len() < 0x200 {
            return Err("ROM smaller than the 512-byte vector table and header".into());
        }
        if rom.len() > 0xa0_0000 {
            return Err("ROM larger than 10 MiB".into());
        }
        if rom.len() % 2 == 1 {
            rom.push(0xff);
        }
        let be32 = |a: usize| u32::from_be_bytes([rom[a], rom[a + 1], rom[a + 2], rom[a + 3]]);
        let (mut start, mut end, mut has_sram) = (0x20_0000, 0x20_ffff, false);
        if &rom[0x1b0..0x1b2] == b"RA" {
            let s = be32(0x1b4) & 0xff_fffe;
            let e = be32(0x1b8) | 1;
            if e > s && e - s < 0x10_0000 {
                start = s;
                end = e;
                has_sram = true;
            }
        }
        if !has_sram && rom.len() <= 0x20_0000 {
            // Undeclared backup RAM still works on hardware with such boards.
            has_sram = true;
        }
        let banked = rom.len() > 0x40_0000 || &rom[0x100..0x108] == b"SEGA SSF";
        let regions = parse_regions(&rom[0x1f0..0x1f4]);
        let size = ((end - start + 1) as usize)
            .next_power_of_two()
            .max(0x10000);
        Ok(Self {
            rom,
            sram: vec![0xff; size],
            sram_start: start,
            sram_end: end,
            sram_enabled: data.len() <= 0x20_0000,
            has_sram,
            banked,
            banks: [0, 1, 2, 3, 4, 5, 6, 7],
            regions,
        })
    }

    fn sram_hit(&self, a: u32) -> bool {
        self.has_sram && self.sram_enabled && a >= self.sram_start && a <= self.sram_end
    }

    pub fn read8(&self, a: u32) -> u8 {
        if self.sram_hit(a) {
            return self.sram[(a - self.sram_start) as usize & (self.sram.len() - 1)];
        }
        let off = if self.banked {
            (self.banks[(a >> 19) as usize & 7] as usize) << 19 | (a as usize & 0x7_ffff)
        } else {
            a as usize
        };
        if off < self.rom.len() {
            self.rom[off]
        } else if self.rom.len().is_power_of_two() {
            self.rom[off & (self.rom.len() - 1)]
        } else {
            0xff
        }
    }

    pub fn write8(&mut self, a: u32, v: u8) {
        if self.sram_hit(a) {
            let n = self.sram.len();
            self.sram[(a - self.sram_start) as usize & (n - 1)] = v;
        }
    }

    /// `$A130F1`-`$A130FF` (odd bytes).
    pub fn write_reg(&mut self, a: u32, v: u8) {
        match a & 0xf {
            1 => self.sram_enabled = v & 1 != 0 || self.rom.len() <= 0x20_0000,
            n => {
                if self.banked {
                    self.banks[(n >> 1) as usize] = v & 0x3f;
                }
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.sram);
        w.bool(self.sram_enabled);
        w.bytes(&self.banks);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.sram);
        self.sram_enabled = r.bool();
        r.bytes_into(&mut self.banks);
    }
}

/// Reads the region field (`$1F0-$1F3`) the way GPGX `get_region` does, so a
/// cartridge gets the same automatic region in both cores. The names `EUR`,
/// `JAP` and `USA` (also `eur`, `Eur`, `jap`, `usa`) are taken whole. Otherwise
/// every character, in either case, adds regions: `U`, `J` or `K` and `E` name
/// one each; a hex digit or a byte below 16 is a mask (1 Japan, 2 Japan PAL,
/// 4 USA, 8 Europe); a byte from `$80` adds its low four bits.
fn parse_regions(f: &[u8]) -> Regions {
    let bits = match &f[..3] {
        b"EUR" | b"eur" | b"Eur" => 8,
        b"JAP" | b"jap" => 1,
        b"USA" | b"usa" => 4,
        _ => f.iter().fold(0, |bits, &c| {
            bits | match c.to_ascii_uppercase() {
                b'U' => 4,
                b'J' | b'K' => 1,
                b'E' => 8,
                c @ (0..=15 | 0x80..) => c & 15,
                c @ b'0'..=b'9' => c - b'0',
                c @ b'A'..=b'F' => c - b'A' + 10,
                _ => 0,
            }
        }),
    };
    Regions {
        japan: bits & 1 != 0,
        japan_pal: bits & 2 != 0,
        usa: bits & 4 != 0,
        europe: bits & 8 != 0,
    }
}

fn deinterleave_smd(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; data.len()];
    for (blk, chunk) in data.chunks(0x4000).enumerate() {
        let half = chunk.len() / 2;
        for i in 0..half {
            out[blk * 0x4000 + i * 2 + 1] = chunk[i];
            out[blk * 0x4000 + i * 2] = chunk[half + i];
        }
    }
    out
}
