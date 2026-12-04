//! SG-1000 (TMS9918A), Master System and Game Gear VDP: TMS9918 modes 0-3,
//! Mode 4 with 192/224/240 lines, line and frame interrupts, Game Gear CRAM.
//! The original Master System VDP (315-5124) is a variant of the Master
//! System kind (`Vdp::sms1`).

use crate::genesis::vdp::MAX_W;
use crate::state::{StateReader, StateWriter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tms,
    Sms,
    Gg,
    /// Game Gear VDP in Master System mode: Master System colours and
    /// screen, Game Gear power-on registers, TMS9918 modes take their
    /// colours from the second CRAM palette.
    GgSms,
}

/// TMS9918A palette (index 0 is transparent and shows the backdrop).
const TMS: [u32; 16] = [
    0x000000, 0x000000, 0x21c842, 0x5edc78, 0x5455ed, 0x7d76fc, 0xd4524d, 0x42ebf5, 0xfc5554,
    0xff7978, 0xd4c154, 0xe6ce80, 0x21b03b, 0xc95bba, 0xcccccc, 0xffffff,
];

/// Fixed 6-bit (BBGGRR) colours the SMS and Game Gear VDPs use for TMS9918 modes.
const TMS_SMS: [u8; 16] = [
    0x00, 0x00, 0x08, 0x0c, 0x10, 0x30, 0x01, 0x3c, 0x02, 0x03, 0x05, 0x0f, 0x04, 0x33, 0x15, 0x3f,
];

#[derive(Clone)]
pub struct Vdp {
    pub kind: Kind,
    /// The original Master System's 315-5124 VDP (also in the Mark III).
    /// As in GPGX: no 224 or 240-line modes; unused bits of the name
    /// table, colour table, pattern, sprite table and sprite pattern base
    /// registers mask addresses, as on the TMS9918; and only the first of
    /// the line's sprites are zoomed horizontally (GPGX `render_obj_m4`:
    /// all but the last four). Fixed by the console, not saved in states.
    pub sms1: bool,
    pal: bool,
    pub vram: Vec<u8>,
    pub cram: [u16; 32],
    pub regs: [u8; 16],
    addr: u16,
    code: u8,
    latch: bool,
    first: u8,
    buffer: u8,
    gg_latch: u8,
    status: u8,
    line_counter: u8,
    line_pending: bool,
    vscroll: u8,
    /// Mode 4 sprites parsed for the next line: row, X, pattern.
    obj: [[u8; 3]; 8],
    obj_count: u8,
    /// Hardware sprites-per-line limit. When off, the sprites past it are
    /// drawn too, but the overflow and collision flags still follow the
    /// hardware. A frontend option, not saved in states.
    pub sprite_limit: bool,
    /// Mode 4 sprites past the eighth, kept only when `sprite_limit` is off.
    extra: Vec<[u8; 3]>,
    spr_ovr: bool,
    /// Active height latched at the start of the frame, as GPGX does.
    height: u16,
    pub frame: Vec<u32>,
}

impl Vdp {
    pub fn new(kind: Kind, pal: bool) -> Self {
        // Without a BIOS, GPGX sets the registers the Master System boot ROM
        // leaves behind; Game Gear name and pattern bases start at $FF.
        let mut regs = [0; 16];
        match kind {
            Kind::Sms => regs[..7].copy_from_slice(&[0x36, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff]),
            Kind::Gg | Kind::GgSms => regs[2..7].fill(0xff),
            Kind::Tms => {}
        }
        regs[10] = 0xff;
        Self {
            kind,
            sms1: false,
            pal,
            vram: vec![0; 0x4000],
            cram: [0; 32],
            regs,
            addr: 0,
            code: 0,
            latch: false,
            first: 0,
            buffer: 0,
            gg_latch: 0,
            status: 0,
            line_counter: 0xff,
            line_pending: false,
            vscroll: 0,
            obj: [[0; 3]; 8],
            obj_count: 0,
            sprite_limit: true,
            extra: Vec::new(),
            spr_ovr: false,
            height: 192,
            frame: vec![0; MAX_W * 240],
        }
    }

    fn mode4(&self) -> bool {
        self.kind != Kind::Tms && self.regs[0] & 4 != 0
    }

    pub fn active_lines(&self) -> u16 {
        if self.mode4() && !self.sms1 && self.regs[0] & 2 != 0 {
            if self.regs[1] & 0x10 != 0 {
                return 224;
            }
            if self.regs[1] & 8 != 0 && self.pal {
                return 240;
            }
        }
        192
    }

    /// The active height latched for this frame: its VBlank line.
    pub fn height(&self) -> u16 {
        self.height
    }

    /// The frame flag, raised early by a status read (`Hw::late_status`).
    pub fn set_frame_flag(&mut self) {
        self.status |= 0x80;
    }

    pub fn total_lines(&self) -> u16 {
        if self.pal { 313 } else { 262 }
    }

    /// Latch the active height; mode changes take effect next frame.
    pub fn begin_frame(&mut self) -> u16 {
        self.height = self.active_lines();
        self.height
    }

    /// Visible window as (x, y, width, height) inside the frame buffer.
    pub fn view(&self) -> (usize, usize, usize, usize) {
        let h = self.height as usize;
        if self.kind == Kind::Gg {
            (48, (h - 144) / 2, 160, 144)
        } else {
            (0, 0, 256, h)
        }
    }

    pub fn irq(&self) -> bool {
        self.frame_irq() || self.line_irq()
    }

    pub fn frame_irq(&self) -> bool {
        self.status & 0x80 != 0 && self.regs[1] & 0x20 != 0
    }

    fn line_irq(&self) -> bool {
        self.mode4() && self.line_pending && self.regs[0] & 0x10 != 0
    }

    pub fn v_counter(&self, line: u16) -> u8 {
        let (jump, back) = match (self.pal, self.active_lines()) {
            (false, 192) => (0xda, 6),
            (false, _) => (0xea, 6),
            (true, 192) => (0xf2, 57),
            (true, 224) => (0x102, 57),
            (true, _) => (0x10a, 57),
        };
        (if line <= jump { line } else { line - back }) as u8
    }

    pub fn read_status(&mut self) -> u8 {
        self.latch = false;
        let v = self.status | if self.regs[0] & 4 != 0 { 0x1f } else { 0 };
        self.status &= 0x1f;
        self.line_pending = false;
        v
    }

    pub fn write_ctrl(&mut self, v: u8) {
        if !self.latch {
            self.latch = true;
            self.first = v;
            self.addr = (self.addr & 0x3f00) | v as u16;
            return;
        }
        self.latch = false;
        self.code = v >> 6;
        self.addr = ((v as u16 & 0x3f) << 8) | self.first as u16;
        match self.code {
            0 => {
                self.buffer = self.vram[self.addr as usize];
                self.addr = (self.addr + 1) & 0x3fff;
            }
            2 | 3 if self.kind == Kind::Tms => self.regs[(v & 7) as usize] = self.first,
            2 => self.regs[(v & 15) as usize] = self.first,
            _ => {}
        }
    }

    pub fn write_data(&mut self, v: u8) {
        self.latch = false;
        let a = self.addr as usize;
        if self.code == 3 && self.kind != Kind::Tms {
            if self.kind == Kind::Gg {
                if a & 1 == 0 {
                    self.gg_latch = v;
                } else {
                    self.cram[(a >> 1) & 31] = (v as u16) << 8 | self.gg_latch as u16;
                }
            } else {
                self.cram[a & 31] = v as u16;
            }
        } else {
            self.vram[a] = v;
        }
        self.buffer = v;
        self.addr = (self.addr + 1) & 0x3fff;
    }

    pub fn read_data(&mut self) -> u8 {
        self.latch = false;
        let v = self.buffer;
        self.buffer = self.vram[self.addr as usize];
        self.addr = (self.addr + 1) & 0x3fff;
        v
    }

    /// Line-start events: frame flag (unless a status read at the end of
    /// the previous line already raised it, `early`), line counter and
    /// scroll latch. Returns whether a line interrupt was raised at this
    /// line's start.
    pub fn start_line(&mut self, line: u16, early: bool) -> bool {
        let active = self.height;
        // GPGX raises the frame flag at the end of the first VBlank line.
        if line == active + 1 && !early {
            self.status |= 0x80;
        }
        if line == 0 {
            self.vscroll = self.regs[9];
        }
        if line <= active {
            if self.line_counter == 0 {
                self.line_counter = self.regs[10];
                self.line_pending = true;
                return self.line_irq();
            }
            self.line_counter -= 1;
        } else {
            self.line_counter = self.regs[10];
        }
        false
    }

    fn color(&self, i: usize) -> u32 {
        let v = self.cram[i & 31] as u32;
        if self.kind == Kind::Gg {
            (((v & 15) * 17) << 16) | (((v >> 4 & 15) * 17) << 8) | ((v >> 8 & 15) * 17)
        } else {
            (((v & 3) * 85) << 16) | (((v >> 2 & 3) * 85) << 8) | ((v >> 4 & 3) * 85)
        }
    }

    fn tms(&self, c: u8) -> u32 {
        let c = c as usize & 15;
        match self.kind {
            Kind::Tms => return TMS[c],
            Kind::GgSms => return self.color(16 + c),
            _ => {}
        }
        let v = TMS_SMS[c] as u32;
        (((v & 3) * 85) << 16) | (((v >> 2 & 3) * 85) << 8) | ((v >> 4 & 3) * 85)
    }

    pub fn render_line(&mut self, y: usize) {
        let mut line = [0u32; 256];
        if self.mode4() {
            self.mode4_line(y, &mut line);
        } else {
            self.tms_line(y, &mut line);
        }
        self.frame[y * MAX_W..y * MAX_W + 256].copy_from_slice(&line);
    }

    fn mode4_line(&mut self, y: usize, out: &mut [u32; 256]) {
        let r = self.regs;
        let backdrop = self.color(16 + (r[7] as usize & 15));
        // As in GPGX, the overflow flag found while parsing the previous
        // line is applied here, and sprites are parsed even with the display
        // off.
        self.status |= (std::mem::take(&mut self.spr_ovr) as u8) << 6;
        if r[1] & 0x40 == 0 {
            self.parse_sprites(y as i32);
            out.fill(backdrop);
            return;
        }
        let tall = self.active_lines() > 192;
        let name = if tall {
            ((r[2] as usize & 0x0c) << 10) | 0x700
        } else {
            (r[2] as usize & 0x0e) << 10
        };
        let hscroll = if r[0] & 0x40 != 0 && y < 16 {
            0
        } else {
            r[8] as usize
        };
        // 315-5124: register 2 bit 0 masks name table address bit 10, and
        // registers 3 and 4 mask the tile number for bitplanes 0-1 and 2-3.
        let (nt_mask, tile01, tile23) = if self.sms1 {
            (
                !0x400 | (r[2] as usize & 1) << 10,
                1 | (r[3] as usize) << 1,
                0x3f | (r[4] as usize & 7) << 6,
            )
        } else {
            (!0, 0x1ff, 0x1ff)
        };
        let mut idx = [0u8; 256];
        let mut prio = [false; 256];
        for (x, (px, pr)) in idx.iter_mut().zip(prio.iter_mut()).enumerate() {
            let vs = if r[0] & 0x80 != 0 && x >= 192 {
                0
            } else {
                self.vscroll as usize
            };
            let row = if tall { (y + vs) & 255 } else { (y + vs) % 224 };
            let sx = x.wrapping_sub(hscroll) & 255;
            let e = name + (((row >> 3) * 64) & nt_mask) + (sx >> 3) * 2;
            let entry =
                self.vram[e & 0x3fff] as usize | (self.vram[(e + 1) & 0x3fff] as usize) << 8;
            let py = if entry & 0x400 != 0 {
                7 - (row & 7)
            } else {
                row & 7
            };
            let bit = if entry & 0x200 != 0 {
                sx & 7
            } else {
                7 - (sx & 7)
            };
            let tile = entry & 0x1ff;
            let (t01, t23) = (tile & tile01, tile & tile23);
            let c = (0..4).fold(0, |c, p| {
                let a = if p < 2 { t01 } else { t23 } * 32 + py * 4 + p;
                c | ((self.vram[a] >> bit) & 1) << p
            });
            *px = c | ((entry >> 7) & 0x10) as u8;
            *pr = entry & 0x1000 != 0 && c != 0;
        }
        let zoom = 1 + (r[1] & 1) as usize;
        let mut drawn = [false; 256];
        let hardware = self.obj_count as usize;
        let list: Vec<[u8; 3]> = self.obj[..hardware]
            .iter()
            .chain(&self.extra)
            .copied()
            .collect();
        // 315-5124: register 6 bits 0-1 mask sprite pattern bits 6-7.
        let sg_mask = if self.sms1 {
            0x3f | (r[6] as usize & 3) << 6
        } else {
            0xff
        };
        for (k, &[row, x, n]) in list.iter().enumerate() {
            let x = x as i32 - if r[0] & 8 != 0 { 8 } else { 0 };
            let n = (n as usize & sg_mask) | ((r[6] as usize & 4) << 6);
            let zoom = if self.sms1 && k + 4 >= hardware {
                1
            } else {
                zoom
            };
            let row = row as usize;
            let a = (n + (row >> 3)) * 32 + (row & 7) * 4;
            for px in 0..8 * zoom {
                let sx = x + px as i32;
                if !(0..256).contains(&sx) {
                    continue;
                }
                let bit = 7 - px / zoom;
                let c = (0..4).fold(0, |c, p| {
                    c | ((self.vram[(a + p) & 0x3fff] >> bit) & 1) << p
                });
                let sx = sx as usize;
                if c == 0 {
                    continue;
                }
                if drawn[sx] {
                    // Sprites past the hardware limit never set the collision flag.
                    if k < hardware {
                        self.status |= 0x20;
                    }
                    continue;
                }
                drawn[sx] = true;
                if !prio[sx] {
                    idx[sx] = 16 | c;
                }
            }
        }
        if (y as u16) + 1 < self.height {
            self.parse_sprites(y as i32);
        }
        for (x, o) in out.iter_mut().enumerate() {
            *o = if r[0] & 0x20 != 0 && x < 8 {
                backdrop
            } else {
                self.color(idx[x] as usize)
            };
        }
    }

    /// GPGX `parse_satb_m4`: find up to eight sprites on the line after
    /// `line`; a ninth sets the overflow flag for display lines.
    pub fn parse_sprites(&mut self, line: i32) {
        if !self.mode4() {
            return;
        }
        let r = self.regs;
        let h = self.height as i32;
        let height = if r[1] & 2 != 0 { 16 } else { 8 };
        let sat = (r[5] as usize & 0x7e) << 7;
        // 315-5124: register 5 bit 0 masks bit 7 of the X and pattern entries.
        let xn = if self.sms1 && r[5] & 1 == 0 { 0 } else { 0x80 };
        let mut count = 0;
        self.extra.clear();
        for i in 0..64 {
            let mut y = self.vram[sat + i] as i32;
            if y == 208 && h == 192 {
                break;
            }
            if y > h + 16 {
                y -= 256;
            }
            let row = (line - y) >> (r[1] & 1);
            if (0..height).contains(&row) {
                let mut n = self.vram[sat + xn + 1 + i * 2];
                if height == 16 {
                    n &= 0xfe;
                }
                let o = [row as u8, self.vram[sat + xn + i * 2], n];
                if count == 8 {
                    self.spr_ovr |= (0..h).contains(&line);
                    if self.sprite_limit {
                        break;
                    }
                    self.extra.push(o);
                    continue;
                }
                self.obj[count] = o;
                count += 1;
            }
        }
        self.obj_count = count as u8;
    }

    fn tms_line(&mut self, y: usize, out: &mut [u32; 256]) {
        let r = self.regs;
        let backdrop = self.tms(r[7]);
        out.fill(backdrop);
        if r[1] & 0x40 == 0 || y >= 192 {
            return;
        }
        let pick = |c: u8| if c == 0 { backdrop } else { self.tms(c) };
        let nt = (r[2] as usize & 15) << 10;
        let (text, g2, multi) = (r[1] & 0x10 != 0, r[0] & 2 != 0, r[1] & 8 != 0);
        let masked = self.kind == Kind::Tms || self.sms1;
        let row = y >> 3;
        if text {
            let (fg, bg) = (pick(r[7] >> 4), pick(r[7] & 15));
            for col in 0..40 {
                let n = self.vram[nt + row * 40 + col] as usize;
                let p = self.vram[((r[4] as usize & 7) << 11) + n * 8 + (y & 7)];
                for b in 0..6 {
                    out[8 + col * 6 + b] = if p & (0x80 >> b) != 0 { fg } else { bg };
                }
            }
            return;
        }
        for col in 0..32 {
            let n = self.vram[nt + row * 32 + col] as usize;
            if multi {
                let c =
                    self.vram[((r[4] as usize & 7) << 11) + n * 8 + (row & 3) * 2 + ((y >> 2) & 1)];
                out[col * 8..col * 8 + 4].fill(pick(c >> 4));
                out[col * 8 + 4..col * 8 + 8].fill(pick(c & 15));
                continue;
            }
            let (p, c) = if g2 {
                let i = (row >> 3) * 256 + n;
                // Unused base bits mask the pattern and colour addresses on
                // the TMS9918 and 315-5124, not on later VDPs.
                let (pi, ci) = if masked {
                    (
                        i & ((r[4] as usize & 3) << 8 | 0xff),
                        i & ((r[3] as usize & 0x7f) << 3 | 7),
                    )
                } else {
                    (i, i)
                };
                (
                    self.vram[((r[4] as usize & 4) << 11) + pi * 8 + (y & 7)],
                    self.vram[((r[3] as usize & 0x80) << 6) + ci * 8 + (y & 7)],
                )
            } else {
                (
                    self.vram[((r[4] as usize & 7) << 11) + n * 8 + (y & 7)],
                    self.vram[((r[3] as usize) << 6) + n / 8],
                )
            };
            for b in 0..8 {
                out[col * 8 + b] = pick(if p & (0x80 >> b) != 0 { c >> 4 } else { c & 15 });
            }
        }
        let sat = (r[5] as usize & 0x7f) << 7;
        let sg = (r[6] as usize & 7) << 11;
        let size = if r[1] & 2 != 0 { 16 } else { 8 };
        let mag = 1 + (r[1] & 1) as usize;
        let mut drawn = [false; 256];
        let mut count = 0;
        for i in 0..32 {
            let sy = self.vram[sat + i * 4];
            if sy == 0xd0 {
                break;
            }
            let top = if sy >= 0xe0 {
                sy as i32 - 255
            } else {
                sy as i32 + 1
            };
            let line = y as i32 - top;
            if line < 0 || line >= (size * mag) as i32 {
                continue;
            }
            count += 1;
            let extra = count > 4;
            if extra {
                if self.status & 0x40 == 0 {
                    self.status = (self.status & 0xe0) | 0x40 | i as u8;
                }
                if self.sprite_limit {
                    break;
                }
            }
            let attr = self.vram[sat + i * 4 + 3];
            let x = self.vram[sat + i * 4 + 1] as i32 - if attr & 0x80 != 0 { 32 } else { 0 };
            let name = self.vram[sat + i * 4 + 2] as usize & if size == 16 { 0xfc } else { 0xff };
            let row = line as usize / mag;
            for px in 0..size * mag {
                let sx = x + px as i32;
                let col = px / mag;
                let b = self.vram[sg + name * 8 + (col >> 3) * 16 + row];
                if !(0..256).contains(&sx) || b & (0x80 >> (col & 7)) == 0 {
                    continue;
                }
                let sx = sx as usize;
                if drawn[sx] {
                    if !extra {
                        self.status |= 0x20;
                    }
                    continue;
                }
                drawn[sx] = true;
                if attr & 15 != 0 {
                    out[sx] = self.tms(attr);
                }
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.vram);
        w.u16s(&self.cram);
        w.bytes(&self.regs);
        w.u16(self.addr);
        for v in [
            self.code,
            self.first,
            self.buffer,
            self.gg_latch,
            self.status,
        ] {
            w.u8(v);
        }
        w.u8(self.line_counter);
        w.u8(self.vscroll);
        w.bool(self.latch);
        w.bool(self.line_pending);
        for o in &self.obj {
            w.bytes(o);
        }
        w.u8(self.obj_count);
        w.bool(self.spr_ovr);
        w.u16(self.height);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.vram);
        r.u16s_into(&mut self.cram);
        r.bytes_into(&mut self.regs);
        self.addr = r.u16() & 0x3fff;
        self.code = r.u8();
        self.first = r.u8();
        self.buffer = r.u8();
        self.gg_latch = r.u8();
        self.status = r.u8();
        self.line_counter = r.u8();
        self.vscroll = r.u8();
        self.latch = r.bool();
        self.line_pending = r.bool();
        for o in &mut self.obj {
            r.bytes_into(o);
        }
        self.obj_count = r.u8().min(8);
        self.spr_ovr = r.bool();
        self.height = r.u16();
        // Sprites past the hardware limit are not saved (see the Genesis VDP).
        self.extra.clear();
    }
}

#[cfg(test)]
mod sprite_limit_tests {
    use super::*;

    /// Nine opaque Mode 4 sprites side by side on line 0, where the hardware
    /// draws eight. Returns the ninth sprite's pixel, the backdrop and the VDP.
    fn line_with_9_sprites(limit: bool) -> (u32, u32, Vdp) {
        let mut v = Vdp::new(Kind::Sms, false);
        v.regs[0] = 0x04;
        v.regs[1] = 0x40;
        v.regs[5] = 0x7f;
        v.regs[6] = 0x00;
        v.regs[7] = 0x00;
        v.cram[17] = 0x3f;
        v.sprite_limit = limit;
        for row in 0..8 {
            v.vram[32 + row * 4] = 0xff;
        }
        let sat = 0x3f00;
        for i in 0..9 {
            v.vram[sat + i] = 0xff;
            v.vram[sat + 0x80 + i * 2] = i as u8 * 8;
            v.vram[sat + 0x81 + i * 2] = 1;
        }
        v.vram[sat + 9] = 0xd0;
        v.parse_sprites(-1);
        let mut out = [0u32; 256];
        v.mode4_line(0, &mut out);
        (out[8 * 8 + 4], out[255], v)
    }

    #[test]
    fn lifting_the_limit_draws_more_sprites_but_keeps_the_flags() {
        let (pixel, backdrop, v) = line_with_9_sprites(true);
        assert_eq!(pixel, backdrop, "the hardware stops at eight sprites");
        assert!(v.spr_ovr && v.status & 0x20 == 0);
        let (pixel, backdrop, v) = line_with_9_sprites(false);
        assert_ne!(pixel, backdrop, "the ninth sprite is drawn");
        assert!(v.spr_ovr && v.status & 0x20 == 0, "flags as on hardware");
    }
}
