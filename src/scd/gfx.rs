//! Sega CD graphics ASIC: rotates and scales stamp maps into a word-RAM image
//! buffer one line per trace vector, after Genesis Plus GX `gfx.c`.

use crate::state::{StateReader, StateWriter};

#[derive(Clone, Default)]
pub struct Gfx {
    /// Registers `$58-$66` as words (`$58` low byte, `$5A`..`$66`).
    regs: [u16; 8],
    pub busy: bool,
    trace: u32,
    map: u32,
    dot_mask: u32,
    stamp_shift: u32,
    map_shift: u32,
    buffer_offset: u32,
    buffer_start: u32,
    per_line: u32,
    elapsed: u32,
}

fn rd16(word: &[u8], a: u32) -> u16 {
    let a = (a & 0x3_fffe) as usize;
    u16::from_be_bytes([word[a], word[a + 1]])
}

/// Stamp cell index after HFLIP/ROLL (GPGX `lut_cell`).
fn cell(i: u32) -> u32 {
    let mask = if i & 8 != 0 { 3 } else { 1 };
    let (mut row, mut col) = ((i >> 6) & mask, (i >> 4) & mask);
    if i & 4 != 0 {
        col ^= mask;
    }
    if i & 2 != 0 {
        (col, row) = (col ^ mask, row ^ mask);
    }
    if i & 1 != 0 {
        (col, row) = (row ^ mask, col);
    }
    row + col * (mask + 1)
}

/// Dot index within a cell after HFLIP/ROLL (GPGX `lut_pixel`).
fn pixel(i: u32) -> u32 {
    let (mut row, mut col) = ((i >> 6) & 7, (i >> 3) & 7);
    if i & 4 != 0 {
        col ^= 7;
    }
    if i & 2 != 0 {
        (col, row) = (col ^ 7, row ^ 7);
    }
    if i & 1 != 0 {
        (col, row) = (row ^ 7, col);
    }
    col + row * 8
}

/// Word-RAM write priority (`$FF8003` PM): 0 overwrite, 1 underwrite, 2 overwrite non-zero, 3 keep.
pub(crate) fn prio(pm: u8, old: u8, new: u8) -> u8 {
    let pick = |a: u8, b: u8, m: u8| if a & m != 0 { a & m } else { b & m };
    match pm {
        0 => new,
        1 => pick(old, new, 0x0f) | pick(old, new, 0xf0),
        2 => pick(new, old, 0x0f) | pick(new, old, 0xf0),
        _ => old,
    }
}

impl Gfx {
    pub fn reg_read(&self, r: u32) -> u8 {
        match r {
            0x58 => u8::from(self.busy) << 7,
            _ => {
                let w = self.regs[(r as usize - 0x58) >> 1];
                if r & 1 == 0 { (w >> 8) as u8 } else { w as u8 }
            }
        }
    }

    /// A sub-CPU byte write to `$58-$67`; the low byte of `$66` starts an operation.
    pub fn reg_write(&mut self, r: u32, v: u8) {
        let w = &mut self.regs[(r as usize - 0x58) >> 1];
        match r {
            0x58 => {}
            0x59 => *w = (v & 7) as u16,
            _ if r & 1 == 0 => *w = (*w & 0xff) | (v as u16) << 8,
            _ => *w = (*w & 0xff00) | v as u16,
        }
        if r == 0x67 {
            self.start();
        }
    }

    fn start(&mut self) {
        let r = self.regs;
        self.trace = ((r[7] as u32) << 2) & 0x3_fff8;
        let (dot, stamp, map, mask) = match (r[0] >> 1) & 3 {
            0 => (0x7_ffff, 15, 4, 0x3_fe00),
            1 => (0x7_ffff, 16, 3, 0x3_ff80),
            2 => (0x7f_ffff, 15, 8, 0x2_0000),
            _ => (0x7f_ffff, 16, 7, 0x3_8000),
        };
        (self.dot_mask, self.stamp_shift, self.map_shift) = (dot, stamp, map);
        self.map = ((r[1] as u32) << 2) & mask;
        self.buffer_offset = ((((r[2] & 0x1f) as u32) + 1) << 6) - 7;
        self.buffer_start = (((r[3] as u32) << 3) & 0x7_ffc0) + (r[4] & 0x3f) as u32;
        let w = (r[5] & 0x1ff) as u32;
        // GPGX counts 4 * 3 * (...) at 50 MHz; this clock is the 12.5 MHz sub-CPU.
        self.per_line = 3 * (4 + 2 * w + ((w + (r[4] & 3) as u32 + 3) >> 2));
        self.elapsed = 0;
        self.busy = true;
    }

    /// Advance `c` sub-CPU clocks; returns true when the operation completes (IRQ1).
    pub fn tick(&mut self, c: u32, word: &mut [u8], pm: u8) -> bool {
        self.elapsed += c;
        loop {
            if self.regs[6] & 0xff == 0 {
                self.busy = false;
                return true;
            }
            if self.elapsed < self.per_line {
                return false;
            }
            self.elapsed -= self.per_line;
            self.render(word, pm);
            self.buffer_start += 8;
            self.regs[6] -= 1;
        }
    }

    fn render(&mut self, word: &mut [u8], pm: u8) {
        let mode = self.regs[0];
        let stamp_mask = if mode & 2 != 0 { 0x7fc } else { 0x7ff };
        let mut x = (rd16(word, self.trace) as u32) << 8;
        let mut y = (rd16(word, self.trace + 2) as u32) << 8;
        let dx = rd16(word, self.trace + 4) as i16 as u32;
        let dy = rd16(word, self.trace + 6) as i16 as u32;
        self.trace = (self.trace + 8) & 0x3_ffff;
        let dm = self.dot_mask;
        let mut idx = self.buffer_start;
        for _ in 0..self.regs[5] & 0x1ff {
            let wrap = if mode & 1 != 0 { dm } else { 0xff_ffff };
            (x, y) = (x & wrap, y & wrap);
            let mut px = 0;
            if (x | y) & !dm == 0 {
                let cell_at = (x >> self.stamp_shift) | ((y >> self.stamp_shift) << self.map_shift);
                let sd = rd16(word, self.map + 2 * cell_at);
                let mut si = ((sd & stamp_mask) as u32) << 8;
                if si != 0 {
                    let f = ((sd >> 13) & 7) as u32;
                    let size = (mode as u32 & 2) << 2;
                    si |= cell(f | size | ((y >> 8) & 0xc0) | ((x >> 10) & 0x30)) << 6;
                    si |= pixel(f | ((x >> 8) & 0x38) | ((y >> 5) & 0x1c0));
                    let b = word[((si >> 1) & 0x3_ffff) as usize];
                    px = if si & 1 != 0 { b & 15 } else { b >> 4 };
                }
            }
            let a = ((idx >> 1) & 0x3_ffff) as usize;
            let old = word[a];
            let new = if idx & 1 != 0 {
                px | (old & 0xf0)
            } else {
                (px << 4) | (old & 0x0f)
            };
            word[a] = prio(pm, old, new);
            idx += if idx & 7 != 7 { 1 } else { self.buffer_offset };
            x = x.wrapping_add(dx);
            y = y.wrapping_add(dy);
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16s(&self.regs);
        w.bool(self.busy);
        for v in [
            self.trace,
            self.map,
            self.dot_mask,
            self.stamp_shift,
            self.map_shift,
            self.buffer_offset,
            self.buffer_start,
            self.per_line,
            self.elapsed,
        ] {
            w.u32(v);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> bool {
        r.u16s_into(&mut self.regs);
        self.busy = r.bool();
        [
            self.trace,
            self.map,
            self.dot_mask,
            self.stamp_shift,
            self.map_shift,
            self.buffer_offset,
            self.buffer_start,
            self.per_line,
            self.elapsed,
        ] = std::array::from_fn(|_| r.u32());
        !r.bad && (!self.busy || self.per_line > 0) && self.stamp_shift < 32 && self.map_shift < 32
    }
}
