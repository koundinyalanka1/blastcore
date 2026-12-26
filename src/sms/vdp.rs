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
    /// screen, Game Gear power-on registers. As in Game Gear mode, TMS9918
    /// modes take their colours from the second CRAM palette.
    GgSms,
}

/// TMS9918A palette (index 0 is transparent and shows the backdrop).
const TMS: [u32; 16] = [
    0x000000, 0x000000, 0x21c842, 0x5edc78, 0x5455ed, 0x7d76fc, 0xd4524d, 0x42ebf5, 0xfc5554,
    0xff7978, 0xd4c154, 0xe6ce80, 0x21b03b, 0xc95bb4, 0xcccccc, 0xffffff,
];

/// Fixed 6-bit (BBGGRR) colours the Master System VDPs use for TMS9918 modes.
const TMS_SMS: [u8; 16] = [
    0x00, 0x00, 0x08, 0x0c, 0x10, 0x30, 0x01, 0x3c, 0x02, 0x03, 0x05, 0x0f, 0x04, 0x33, 0x15, 0x3f,
];

/// Bit i of each line marks a sprite slot that covers that line.
/// Only the Y bytes, sprite height, zoom and the display height affect
/// membership. X and pattern bytes are always read live in table order.
#[derive(Clone)]
struct Coverage {
    ys: [u8; 64],
    mode4_height: Option<i32>,
    size: i32,
    end: usize,
    lines: [u64; 241],
}

impl Coverage {
    fn build(ys: &[u8; 64], mode4_height: Option<i32>, size: i32) -> Self {
        let mut lines = [0; 241];
        let mut end = if mode4_height.is_some() { 64 } else { 32 };
        for (i, &y) in ys[..end].iter().enumerate() {
            if y == 208 && matches!(mode4_height, None | Some(192)) {
                end = i;
                break;
            }
            let mut y = i32::from(y);
            if y >= mode4_height.map_or(224, |h| h + 17) {
                y -= 256;
            }
            // Sprite parsing starts on line -1. Include the final active
            // line for display-off parsing.
            let start = (y + 1).clamp(0, 241) as usize;
            let end = (y + 1 + size).clamp(0, 241) as usize;
            for mask in &mut lines[start..end] {
                *mask |= 1 << i;
            }
        }
        Self {
            ys: *ys,
            mode4_height,
            size,
            end,
            lines,
        }
    }

    /// While the scheduler owns VRAM, a repeated lookup at the same
    /// table address needs no Y-byte scan until a data write. The
    /// horizontal position and pattern still come from live VRAM.
    #[inline]
    fn scan(
        cache: &mut Option<Box<Self>>,
        previous: &mut usize,
        table: usize,
        read: impl FnOnce() -> [u8; 64],
        height: Option<i32>,
        size: i32,
        line: i32,
    ) -> (u64, usize) {
        if table != usize::MAX
            && *previous == table
            && let Some(rows) = cache.as_ref()
            && rows.mode4_height == height
            && rows.size == size
        {
            return rows.at(line);
        }
        *previous = table;
        Self::refresh(cache, &read(), height, size, line)
    }

    fn at(&self, line: i32) -> (u64, usize) {
        (
            self.lines.get((line + 1) as usize).copied().unwrap_or(0),
            self.end,
        )
    }

    #[inline(never)]
    fn refresh(
        cache: &mut Option<Box<Self>>,
        ys: &[u8; 64],
        height: Option<i32>,
        size: i32,
        line: i32,
    ) -> (u64, usize) {
        let rows = cache.get_or_insert_with(|| Box::new(Self::build(ys, height, size)));
        if rows.mode4_height != height
            || rows.size != size
            || crate::background::different(&rows.ys, ys)
        {
            **rows = Self::build(ys, height, size);
        }
        rows.at(line)
    }
}

#[derive(Clone)]
pub struct Vdp {
    pub kind: Kind,
    /// The original Master System's 315-5124 VDP (also in the Mark III).
    /// As in GPGX: no 224 or 240-line modes; unused bits of the name
    /// table, colour table, pattern, sprite table and sprite pattern base
    /// registers mask addresses, as on the TMS9918. Only the first four
    /// sprite slots on a line can zoom horizontally. Fixed by the console,
    /// not saved in states.
    pub sms1: bool,
    pal: bool,
    pub vram: Vec<u8>,
    coverage: Option<Box<Coverage>>,
    /// Active sprite table, or MAX after a write or between frames.
    coverage_base: usize,
    pub(super) background: crate::background::Background<[u8; 11], 256, 256>,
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
    /// Sprites parsed one line ahead, double-buffered by `line & 1`:
    /// Mode 4 uses `[row, x, pattern, 0]`; TMS uses `[row, x, pattern, attr]`.
    obj: [[[u8; 4]; 8]; 2],
    obj_count: [u8; 2],
    /// Hardware sprites-per-line limit. When off, the sprites past it are
    /// drawn too, but the overflow and collision flags still follow the
    /// hardware. A frontend option, not saved in states.
    pub sprite_limit: bool,
    /// Run lines without drawing them, for a frame the frontend skips. The
    /// sprites are still parsed and checked for collisions, so the status
    /// flags are those of a drawn frame. Not saved.
    pub skip_render: bool,
    /// Sprites past the hardware limit, kept only when `sprite_limit` is off.
    extra: [Vec<[u8; 4]>; 2],
    /// The next line consumes the flag in either mode. Only TMS needs
    /// the fifth sprite index, so keep it out of the Mode 4 scanline path.
    spr_ovr: bool,
    spr_fifth: u8,
    /// First Mode 4 sprite collision: `(line << 8) | ((x + 13) >> 1)` (GPGX `spr_col`).
    spr_col: u16,
    /// Palette indices of the most recently rendered line (for HBlank `remap_line`).
    last_idx: [u8; 256],
    /// Only valid inside run_lines. Direct callers can edit CRAM or
    /// registers between frames and must recheck the full key.
    palette_ready: bool,
    /// `remap_line`'s colour for each palette index, and the CRAM, register
    /// 7, mode and kind it was built from: rebuilt when one of them changes.
    remap_key: Option<([u16; 32], u8, bool, Kind)>,
    remap_lut: [u32; 256],
    /// Active height latched at the start of the frame, as GPGX does.
    height: u16,
    pub frame: Vec<u32>,
    /// Borrowed from the libretro session for one unfiltered RGB565 frame.
    #[cfg(feature = "libretro")]
    pub(crate) direct: Vec<u16>,
    #[cfg(feature = "libretro")]
    lut565: [u16; 256],
    /// `gpgx-parity`: a height change waiting for the next frame (GPGX
    /// `bitmap.viewport.changed & 2`), and register 0 as GPGX's libretro
    /// layer saw it at the end of the last frame.
    #[cfg(feature = "gpgx-parity")]
    resize: bool,
    #[cfg(feature = "gpgx-parity")]
    reg0_seen: u8,
}

#[inline(always)]
fn store_mode4(out: &mut [u8; 256], idx: &[u8; 256], left_blank: bool) {
    // Clear priority and sprite flags four pixels at a time on
    // ARMv7 targets built without automatic NEON vectorization.
    #[cfg(target_arch = "arm")]
    for (dst, &src) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(idx.as_chunks::<4>().0)
    {
        *dst = (u32::from_ne_bytes(src) & 0x1f1f_1f1f).to_ne_bytes();
    }
    #[cfg(not(target_arch = "arm"))]
    for (dst, src) in out.iter_mut().zip(idx.iter()) {
        *dst = src & 0x1f;
    }
    if left_blank {
        out[..8].fill(0x40);
    }
}

impl Vdp {
    pub fn new(kind: Kind, pal: bool) -> Self {
        Self::new_inner(kind, pal, false)
    }

    /// Mark III VDP: 315-5124 with blank power-on registers (no SMS boot ROM).
    pub fn new_mark3(pal: bool) -> Self {
        Self::new_inner(Kind::Sms, pal, true)
    }

    fn new_inner(kind: Kind, pal: bool, mark3: bool) -> Self {
        // Without a BIOS, GPGX sets the registers the Master System boot ROM
        // leaves behind; Mark III leaves them blank; Game Gear name/pattern bases start at $FF.
        let mut regs = [0; 16];
        match kind {
            Kind::Sms if !mark3 => {
                regs[..7].copy_from_slice(&[0x36, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff]);
            }
            Kind::Gg | Kind::GgSms => regs[2..7].fill(0xff),
            _ => {}
        }
        regs[10] = 0xff;
        Self {
            kind,
            sms1: mark3,
            pal,
            vram: vec![0; 0x4000],
            coverage: None,
            coverage_base: usize::MAX,
            background: Default::default(),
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
            obj: [[[0; 4]; 8]; 2],
            obj_count: [0; 2],
            sprite_limit: true,
            skip_render: false,
            extra: [Vec::new(), Vec::new()],
            spr_ovr: false,
            spr_fifth: 0,
            spr_col: 0,
            last_idx: [0x40; 256],
            palette_ready: false,
            remap_key: None,
            remap_lut: [0; 256],
            height: 192,
            #[cfg(feature = "libretro")]
            direct: Vec::new(),
            #[cfg(feature = "libretro")]
            lut565: [0; 256],
            frame: vec![0; MAX_W * 240],
            #[cfg(feature = "gpgx-parity")]
            resize: false,
            #[cfg(feature = "gpgx-parity")]
            reg0_seen: 0,
        }
    }

    fn mode4(&self) -> bool {
        self.kind != Kind::Tms && self.regs[0] & 4 != 0
    }

    pub fn code(&self) -> u8 {
        self.code
    }

    pub fn active_lines(&self) -> u16 {
        if self.kind != Kind::Tms && !self.sms1 {
            match (self.regs[0] & 0x06) | (self.regs[1] & 0x18) {
                0x0e => return 240,
                0x16 => return 224,
                _ => {}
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
        self.coverage_base = usize::MAX;
        self.palette_ready = false;
        #[cfg(feature = "gpgx-parity")]
        let resize = std::mem::take(&mut self.resize);
        #[cfg(not(feature = "gpgx-parity"))]
        let resize = true;
        if resize {
            self.height = self.active_lines();
        }
        self.height
    }

    /// `gpgx-parity`: when register 0 changed during a Master System frame,
    /// GPGX's libretro layer overwrites its viewport flags ("Force viewport
    /// update when SMS border changes" in `retro_run`) and so drops a height
    /// change made in that frame: Micro Machines, Cosmic Spacehead and
    /// Fantastic Dizzy stay at 192 lines there, cut off, while a Master
    /// System II shows their 224 lines.
    #[cfg(feature = "gpgx-parity")]
    pub fn gpgx_end_frame(&mut self, sms: bool) {
        if sms && self.regs[0] != self.reg0_seen {
            self.resize = false;
        }
        self.reg0_seen = self.regs[0];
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

    /// Pending line and frame interrupts.
    #[cfg(feature = "gpgx-parity")]
    pub fn pending(&self) -> (bool, bool) {
        (self.line_pending, self.status & 0x80 != 0)
    }

    pub fn frame_irq(&self) -> bool {
        self.status & 0x80 != 0 && self.regs[1] & 0x20 != 0
    }

    fn line_irq(&self) -> bool {
        self.kind != Kind::Tms && self.line_pending && self.regs[0] & 0x10 != 0
    }

    pub fn v_counter(&self, line: u16) -> u8 {
        let (jump, back) = match (self.pal, self.active_lines()) {
            (false, 192) => (0xda, 6),
            (false, 224) => (0xea, 6),
            (false, _) => (0x106, 6),
            (true, 192) => (0xf2, 57),
            (true, 224) => (0x102, 57),
            (true, _) => (0x10a, 57),
        };
        (if line <= jump { line } else { line - back }) as u8
    }

    pub fn read_status(&mut self) -> u8 {
        self.read_status_inner(None)
    }

    /// Cycle-accurate status read: on the line of a Mode 4 sprite collision,
    /// defer SCOL until the H-counter reaches the collision pixel (GPGX `vdp_z80_ctrl_r`).
    pub fn read_status_at(&mut self, line: u16, hc_next: u8) -> u8 {
        self.read_status_inner(Some((line, hc_next)))
    }

    fn read_status_inner(&mut self, timing: Option<(u16, u8)>) -> u8 {
        self.latch = false;
        // GPGX runs the Mega Drive's DMA-busy check on every console's
        // status read, which clears bit 1 of the TMS fifth-sprite number.
        #[cfg(feature = "gpgx-parity")]
        {
            self.status &= !2;
        }
        let mode4 = self.mode4();
        let mut v = self.status | if mode4 { 0x1f } else { 0 };
        self.status &= 0x1f;
        if let Some((line, hc)) = timing
            && v & 0x20 != 0
            && mode4
            && line == (self.spr_col >> 8)
            && (hc < (self.spr_col as u8) || hc > 0xf3)
        {
            self.status |= 0x20;
            v &= !0x20;
        }
        self.line_pending = false;
        v
    }

    /// If writing `v` to the control port will commit a register write, return its index.
    pub fn peek_ctrl_reg(&self, v: u8) -> Option<usize> {
        if !self.latch {
            return None;
        }
        match v >> 6 {
            2 | 3 if self.kind == Kind::Tms => Some((v & 7) as usize),
            2 => Some((v & 15) as usize),
            _ => None,
        }
    }

    /// Write the control port; returns `Some((reg, old, new))` when a register changed.
    pub fn write_ctrl(&mut self, v: u8) -> Option<(usize, u8, u8)> {
        if !self.latch {
            self.latch = true;
            self.first = v;
            if self.kind != Kind::Tms {
                self.addr = (self.addr & 0x3f00) | v as u16;
            }
            return None;
        }
        self.latch = false;
        self.code = v >> 6;
        self.addr = ((v as u16 & 0x3f) << 8) | self.first as u16;
        match self.code {
            0 => {
                self.buffer = self.vram[self.addr as usize];
                self.addr = (self.addr + 1) & 0x3fff;
                None
            }
            2 | 3 if self.kind == Kind::Tms => {
                let r = (v & 7) as usize;
                let old = self.regs[r];
                let d = self.first;
                self.regs[r] = d;
                if matches!(r, 0 | 7) {
                    self.palette_ready = false;
                }
                // TMS9918A 4K/16K VRAM address swizzle on R1 bit 7 toggle (GPGX `vdp_reg_w`).
                if r == 1 && (old ^ d) & 0x80 != 0 {
                    self.coverage_base = usize::MAX;
                    self.background.end();
                    let copy = self.vram.clone();
                    for i in (0..0x4000).step_by(2) {
                        let dst = if d & 0x80 != 0 {
                            (i & 0x203f) | ((i << 6) & 0x1000) | ((i >> 1) & 0x0fc0)
                        } else {
                            (i & 0x203f) | ((i >> 6) & 0x0040) | ((i << 1) & 0x1f80)
                        };
                        self.vram[dst] = copy[i];
                        self.vram[dst + 1] = copy[i + 1];
                    }
                }
                Some((r, old, d))
            }
            2 => {
                let r = (v & 15) as usize;
                let old = self.regs[r];
                #[cfg(feature = "gpgx-parity")]
                let mode = (self.regs[0] & 0x06) | (self.regs[1] & 0x18);
                let d = self.first;
                self.regs[r] = d;
                if matches!(r, 0 | 7) {
                    self.palette_ready = false;
                }
                #[cfg(feature = "gpgx-parity")]
                if (self.regs[0] & 0x06) | (self.regs[1] & 0x18) != mode
                    && self.active_lines() != self.height
                {
                    self.resize = true;
                }
                Some((r, old, d))
            }
            _ => None,
        }
    }

    pub fn write_data(&mut self, v: u8) {
        self.latch = false;
        let a = self.addr as usize;
        if self.kind == Kind::Tms {
            self.coverage_base = usize::MAX;
            self.background.write(a);
            self.vram[a] = v;
            self.addr = (self.addr + 1) & 0x3fff;
            return;
        }
        let mut buf = v;
        if self.code == 3 {
            self.palette_ready = false;
            if self.kind == Kind::Gg {
                if a & 1 == 0 {
                    self.gg_latch = v;
                } else {
                    self.cram[(a >> 1) & 31] = (v as u16) << 8 | self.gg_latch as u16;
                    buf = self.gg_latch;
                }
            } else {
                self.cram[a & 31] = v as u16;
            }
        } else {
            self.coverage_base = usize::MAX;
            self.background.write(a);
            self.vram[a] = v;
        }
        self.buffer = buf;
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
        let total = self.total_lines();
        // GPGX raises the frame flag at the end of the first VBlank line.
        if line == active + 1 && !early {
            self.status |= 0x80;
        }
        if line == 0 {
            self.vscroll = self.regs[9];
        }
        if line == total - 1 {
            self.line_counter = self.regs[10];
        } else if line == active {
            if self.line_counter == 0 {
                self.line_pending = true;
                return self.line_irq();
            }
        } else if line < active {
            if self.line_counter == 0 {
                self.line_counter = self.regs[10];
                self.line_pending = true;
                return self.line_irq();
            }
            self.line_counter -= 1;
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
            // The Game Gear VDP has no fixed TMS9918 palette: colour c is
            // CRAM entry 16 + c, in the CRAM's own format (GPGX
            // `color_update_m4`).
            Kind::Gg | Kind::GgSms => return self.color(16 + c),
            Kind::Sms => {}
        }
        let v = TMS_SMS[c] as u32;
        (((v & 3) * 85) << 16) | (((v >> 2 & 3) * 85) << 8) | ((v >> 4 & 3) * 85)
    }

    pub fn render_line(&mut self, y: usize) {
        self.palette_ready = false;
        self.render_scheduled_line(y);
    }

    /// While the scheduler owns the VDP, only port writes can
    /// change the palette, display mode or backdrop.
    pub(super) fn render_scheduled_line(&mut self, y: usize) {
        let mode4 = self.mode4();
        if mode4 {
            self.mode4_line(y);
        } else {
            self.tms_line(y);
        }
        if !self.skip_render {
            if !self.palette_ready {
                self.refresh_palette(mode4);
            }
            self.expand_line(y, mode4);
        }
    }

    /// Re-translate the cached palette indices of line `y` into RGB (GPGX `remap_line`).
    pub fn remap_line(&mut self, y: usize) {
        if !self.skip_render {
            let mode4 = self.mode4();
            self.refresh_palette(mode4);
            self.expand_line(y, mode4);
        }
    }

    fn refresh_palette(&mut self, mode4: bool) {
        let fixed = !mode4 && matches!(self.kind, Kind::Tms | Kind::Sms);
        if !self
            .remap_key
            .as_ref()
            .is_some_and(|(cram, bg, mode, kind)| {
                *bg == self.regs[7]
                    && *mode == mode4
                    && *kind == self.kind
                    && (fixed || *cram == self.cram)
            })
        {
            self.remap_lut = self.colours();
            #[cfg(feature = "libretro")]
            {
                self.lut565 = self.remap_lut.map(crate::palette::rgb565);
            }
            self.remap_key = Some((self.cram, self.regs[7], mode4, self.kind));
        }
        self.palette_ready = true;
    }

    fn expand_line(&mut self, y: usize, _mode4: bool) {
        #[cfg(feature = "libretro")]
        if !self.direct.is_empty() {
            let line = &mut self.direct[y * MAX_W..y * MAX_W + 256];
            if _mode4 {
                crate::palette::expand565::<32>(line, &self.last_idx, &self.lut565);
            } else {
                crate::palette::expand565::<16>(line, &self.last_idx, &self.lut565);
            }
            return;
        }
        let line = &mut self.frame[y * MAX_W..y * MAX_W + 256];
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        if !_mode4 {
            crate::palette::expand_tms(line, &self.last_idx, &self.remap_lut);
            return;
        }
        #[cfg(all(
            target_arch = "arm",
            target_endian = "little",
            any(target_os = "linux", target_os = "android")
        ))]
        if !crate::arm_neon::available() {
            crate::arm_neon::scalar_line(line.try_into().unwrap(), &self.last_idx, &self.remap_lut);
            return;
        } else if !_mode4 {
            // SAFETY: the OS advertises NEON and this is a TMS palette.
            unsafe {
                crate::arm_neon::expand_tms(
                    line.try_into().unwrap(),
                    &self.last_idx,
                    &self.remap_lut,
                );
            }
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if !_mode4 && std::is_x86_feature_detected!("ssse3") {
            // SAFETY: the CPU has SSSE3 and the TMS palette repeats.
            unsafe { crate::palette::expand_tms(line, &self.last_idx, &self.remap_lut) };
            return;
        }
        crate::palette::expand_sms(line, &self.last_idx, &self.remap_lut);
    }

    /// The RGB colour of each palette index. Index 0x40 is the backdrop;
    /// Mode 4 indexes the 32 CRAM entries, the TMS9918 modes the 16 fixed
    /// colours (colour 0 shows the backdrop).
    fn colours(&self) -> [u32; 256] {
        let (pal, mask, transparent0) = if self.mode4() {
            let pal: [u32; 32] = std::array::from_fn(|i| self.color(i));
            let mut lut = [pal[16 + (self.regs[7] as usize & 15)]; 33];
            lut[..32].copy_from_slice(&pal);
            (lut, 31, false)
        } else {
            let mut lut = [self.tms(self.regs[7]); 33];
            for (i, c) in lut.iter_mut().enumerate().take(16).skip(1) {
                *c = self.tms(i as u8);
            }
            (lut, 15, true)
        };
        let backdrop = pal[32];
        std::array::from_fn(|px| {
            if px == 0x40 || (transparent0 && px & 15 == 0) {
                backdrop
            } else {
                pal[px & mask]
            }
        })
    }

    // R0–R4 select the mode and the name, pattern and colour tables.
    // R7 selects text colours. Include the latched scroll and height.
    fn background_key(&self) -> [u8; 11] {
        let r = self.regs;
        [
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            r[7],
            r[8],
            self.vscroll,
            self.height as u8,
            self.kind as u8,
            self.sms1 as u8,
        ]
    }

    fn mode4_line(&mut self, y: usize) {
        let r = self.regs;
        // As in GPGX, the overflow flag found while parsing the previous
        // line is applied here, and sprites are parsed even with the display
        // off.
        self.status |= (std::mem::take(&mut self.spr_ovr) as u8) << 6;
        if r[1] & 0x40 == 0 {
            self.parse_sprites(y as i32);
            self.last_idx.fill(0x40);
            return;
        }
        let tall = self.height > 192;
        let name = if tall {
            ((r[2] as usize & 0x0c) << 10) | 0x700
        } else {
            (r[2] as usize & 0x0e) << 10
        };
        let hscroll = if r[0] & 0x40 != 0 && y < 16 {
            0x100
        } else {
            r[8] as usize
        };
        let shift = hscroll & 7;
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
        // Fine scrolling can push the last column into the spare bytes.
        // Keep tile priority and sprite coverage in spare bits of each
        // palette index until the line is complete.
        const PRIORITY: u8 = 0x20;
        const SPRITE: u8 = 0x80;
        let mut idx = [0u8; 256 + 8];
        let mut col_idx = (0x100 - hscroll) >> 3;
        // Fine HScroll shifts tiles right; the leftmost `shift` pixels are palette 0,
        // low priority, and tile fetching advances by one column (GPGX `render_bg_m4`).
        if shift != 0 {
            col_idx += 1;
        }
        let scrolled = y + self.vscroll as usize;
        let mut row = if tall { scrolled & 255 } else { scrolled % 224 };
        // Bound the 14-bit address space once for all tile and sprite reads.
        let vram = &self.vram[..0x4000];
        // A skipped frame needs no background: sprites collide only with sprites.
        if !self.skip_render {
            // Store unshifted tiles. A fine scroll only changes the
            // destination. Locked columns also depend on unscrolled Y.
            let mut key = self.background_key();
            key[6] = (hscroll >> 3) as u8;
            let index = if r[0] & 0x80 == 0 {
                key[7] = 0;
                row
            } else {
                y
            };
            let bg = &mut idx[shift..shift + 256];
            if let Some(cached) = self.background.get(index, key) {
                // A straight, cached row without sprites needs no temporary
                // copy. Sprite evaluation for the next line still runs.
                if shift == 0 && self.obj_count[y & 1] == 0 && self.extra[y & 1].is_empty() {
                    store_mode4(&mut self.last_idx, cached, r[0] & 0x20 != 0);
                    if (y as u16) + 1 < self.height {
                        self.parse_sprites(y as i32);
                    }
                    return;
                }
                bg.copy_from_slice(cached);
            } else {
                let mut pages = 0u64;
                for column in 0..32 {
                    if column == 24 && r[0] & 0x80 != 0 {
                        row = y;
                    }
                    let e = name + (((row >> 3) * 64) & nt_mask) + (col_idx & 0x1f) * 2;
                    col_idx += 1;
                    let entry = vram[e & 0x3fff] as usize | (vram[(e + 1) & 0x3fff] as usize) << 8;
                    let py = if entry & 0x400 != 0 {
                        7 - (row & 7)
                    } else {
                        row & 7
                    };
                    let tile = entry & 0x1ff;
                    let (t01, t23) = (tile & tile01, tile & tile23);
                    // Bits 11 and 12 become palette select and priority.
                    let attributes = ((entry >> 7) & 0x30) as u64 * BYTE_ONES;
                    let x0 = column * 8;
                    // Bitplanes 0-1 come from `t01`, 2-3 from `t23`.
                    let (a01, a23) = (t01 * 32 + py * 4, t23 * 32 + py * 4);
                    pages |= (1 << ((e & 0x3fff) >> 8)) | (1 << (a01 >> 8)) | (1 << (a23 >> 8));
                    let mut pixels =
                        row_pixels([vram[a01], vram[a01 + 1], vram[a23 + 2], vram[a23 + 3]]);
                    if entry & 0x200 != 0 {
                        pixels = pixels.swap_bytes();
                    }
                    bg[x0..x0 + 8].copy_from_slice(&(pixels | attributes).to_le_bytes());
                }
                self.background.put(index, key, pages, bg);
            }
        }
        let zoom = (r[1] & 1) as usize;
        let slot = y & 1;
        let hardware = self.obj_count[slot] as usize;
        // The 315-5124 magnifies the first four sprite slots, even on
        // sparse lines. GPGX instead excludes the last four in the list.
        let wide_slots = if !self.sms1 {
            usize::MAX
        } else if cfg!(feature = "gpgx-parity") {
            hardware.saturating_sub(4)
        } else {
            4
        };
        let mut collision_x = None;
        let mut record_collision = |sx: usize| {
            // Table order controls priority. The status flag
            // becomes visible in beam order, from left to right.
            collision_x = Some(match collision_x {
                Some(first) if cfg!(feature = "gpgx-parity") => first,
                Some(first) => sx.min(first),
                None => sx,
            });
        };
        // A skipped frame decodes sprites only to find the first collision,
        // which the sprites past the hardware limit never cause.
        let decode = match (self.skip_render, self.status & 0x20 != 0) {
            (false, _) => usize::MAX,
            (true, false) => hardware,
            (true, true) => 0,
        };
        // 315-5124: register 6 bits 0-1 mask sprite pattern bits 6-7.
        let sg_mask = if self.sms1 {
            0x3f | (r[6] as usize & 3) << 6
        } else {
            0xff
        };
        for (k, &[row, x, n, _]) in self.obj[slot][..hardware]
            .iter()
            .chain(&self.extra[slot])
            .enumerate()
            .take(decode)
        {
            let x = x as i32 - if r[0] & 8 != 0 { 8 } else { 0 };
            let n = (n as usize & sg_mask) | ((r[6] as usize & 4) << 6);
            let zoom = if k < wide_slots { zoom } else { 0 };
            let row = row as usize;
            let a = (n + (row >> 3)) * 32 + (row & 7) * 4;
            let pixels = row_pixels(std::array::from_fn(|p| vram[(a + p) & 0x3fff]));
            // Colour 0 neither shows nor collides.
            if pixels == 0 {
                continue;
            }
            #[cfg(target_pointer_width = "64")]
            if zoom == 0 && (0..=248).contains(&x) {
                let start = x as usize;
                let group = &mut idx[start..start + 8];
                let (composed, collisions) =
                    merge_mode4(u64::from_le_bytes(group.try_into().unwrap()), pixels);
                group.copy_from_slice(&composed.to_le_bytes());
                if collisions != 0 && k < hardware && self.status & 0x20 == 0 {
                    record_collision(start + collisions.trailing_zeros() as usize / 8);
                }
                continue;
            }
            let pixels = pixels.to_le_bytes();
            for px in 0..(8 << zoom) {
                let sx = x + px as i32;
                if !(0..256).contains(&sx) {
                    continue;
                }
                let c = pixels[px >> zoom];
                let sx = sx as usize;
                if c == 0 {
                    continue;
                }
                let dst = &mut idx[sx];
                if *dst & SPRITE != 0 {
                    // Sprites past the hardware limit never set the collision flag.
                    if k < hardware && self.status & 0x20 == 0 {
                        record_collision(sx);
                    }
                    continue;
                }
                // An opaque priority tile hides a sprite but does not
                // prevent that sprite colliding with a later one.
                if *dst & PRIORITY == 0 || *dst & 15 == 0 {
                    *dst = 16 | c;
                }
                *dst |= SPRITE;
            }
        }
        if let Some(x) = collision_x {
            self.spr_col = ((y as u16) << 8) | (((x + 13) >> 1) as u16);
            self.status |= 0x20;
        }
        if (y as u16) + 1 < self.height {
            self.parse_sprites(y as i32);
        }
        store_mode4(
            &mut self.last_idx,
            idx.first_chunk().unwrap(),
            r[0] & 0x20 != 0,
        );
    }

    /// GPGX `parse_satb_m4` / `parse_satb_tms`: find up to 8 (Mode 4) or 4 (TMS)
    /// sprites on the line after `line`, storing them in slot `(line + 1) & 1`.
    pub fn parse_sprites(&mut self, line: i32) {
        let slot = (line + 1) as usize & 1;
        self.extra[slot].clear();
        let r = self.regs;
        let h = self.height as i32;
        if !self.mode4() {
            // TMS9918A / SMS TMS sprite scan (GPGX `parse_satb_tms`).
            let mut count = 0;
            let mut i = 0usize;
            if r[1] & 0x10 == 0 {
                let sat = (r[5] as usize & 0x7f) << 7;
                let height = if r[1] & 2 != 0 { 16 } else { 8 };
                let entries = &self.vram[sat..sat + 128];
                if entries[0] == 0xd0 {
                    self.obj_count[slot] = 0;
                    self.tms_scan_index(0);
                    return;
                }
                let table = if self.background.active() {
                    sat
                } else {
                    usize::MAX
                };
                let (mut mask, end) = Coverage::scan(
                    &mut self.coverage,
                    &mut self.coverage_base,
                    table,
                    || {
                        let mut ys = [0u8; 64];
                        for (y, sprite) in ys.iter_mut().zip(entries.as_chunks::<4>().0) {
                            *y = sprite[0];
                        }
                        ys
                    },
                    None,
                    height << (r[1] & 1),
                    line,
                );
                i = end;
                while mask != 0 {
                    let n = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let row = (line as u8).wrapping_sub(entries[n * 4]) >> (r[1] & 1);
                    let o = [
                        row,
                        self.vram[sat + n * 4 + 1],
                        self.vram[sat + n * 4 + 2],
                        self.vram[sat + n * 4 + 3],
                    ];
                    if count == 4 {
                        // The optional extra sprites affect only the picture.
                        // Remember the first excess sprite even if we keep scanning.
                        if i == end && line < h {
                            self.spr_ovr = true;
                            if cfg!(feature = "gpgx-parity") {
                                self.spr_fifth = 0;
                            } else {
                                self.spr_fifth = n as u8;
                                i = n;
                            }
                        }
                        if self.sprite_limit {
                            i = n;
                            break;
                        }
                        self.extra[slot].push(o);
                    } else {
                        self.obj[slot][count] = o;
                        count += 1;
                    }
                }
            }
            self.obj_count[slot] = count as u8;
            self.tms_scan_index(i as u8);
            return;
        }
        let height = if r[1] & 2 != 0 { 16 } else { 8 };
        let base = (r[5] as usize & 0x7e) << 7;
        let sat = &self.vram[base..base + 256];
        // 315-5124: register 5 bit 0 masks bit 7 of the X and pattern entries.
        let xn = if self.sms1 && r[5] & 1 == 0 { 0 } else { 0x80 };
        if h == 192 && sat[0] == 208 {
            self.obj_count[slot] = 0;
            return;
        }
        let size = height << (r[1] & 1);
        let ys = sat.first_chunk::<64>().unwrap();
        let table = if self.background.active() {
            base
        } else {
            usize::MAX
        };
        let (mut mask, _) = Coverage::scan(
            &mut self.coverage,
            &mut self.coverage_base,
            table,
            || *ys,
            Some(h),
            size,
            line,
        );
        let mut count = 0;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let row = (line as u8).wrapping_sub(ys[i]) >> (r[1] & 1);
            let mut n = sat[xn + 1 + i * 2];
            if height == 16 {
                n &= 0xfe;
            }
            let o = [row, sat[xn + i * 2], n, 0];
            if count == 8 {
                self.spr_ovr |= (0..h).contains(&line);
                self.spr_fifth = 0;
                if self.sprite_limit {
                    break;
                }
                self.extra[slot].push(o);
                continue;
            }
            self.obj[slot][count] = o;
            count += 1;
        }
        self.obj_count[slot] = count as u8;
    }

    /// TMS9918A status register, bits 6 and 4..0. Once the fifth sprite
    /// flag is set, scanning later rows must leave its index alone until
    /// the CPU reads status. GPGX keeps reporting the latest scan instead.
    #[inline]
    fn tms_scan_index(&mut self, index: u8) {
        if cfg!(feature = "gpgx-parity") || self.status & 0x40 == 0 {
            self.status = (self.status & 0xe0) | (index & 0x1f);
        }
    }

    fn tms_line(&mut self, y: usize) {
        let r = self.regs;
        if std::mem::take(&mut self.spr_ovr) {
            // A status read between sprite evaluation and this line can
            // release the previous latch. Publish the queued index then.
            if self.spr_fifth >= 4 {
                self.tms_scan_index(self.spr_fifth);
            }
            self.status |= 0x40;
        }
        if r[1] & 0x40 == 0 {
            self.parse_sprites(y as i32);
            self.last_idx.fill(0x40);
            return;
        }
        let mut idx = [0x40u8; 256];
        if y < 192 {
            let nt = (r[2] as usize & 15) << 10;
            let mode = ((r[0] & 0x02) | (r[1] & 0x18)) >> 1;
            let masked = self.kind == Kind::Tms || self.sms1;
            let mut pg_mask = (!0x3800usize ^ ((r[4] as usize) << 11)) & 0x3fff;
            let mut ct_mask = (!0x3fc0usize ^ ((r[3] as usize) << 6)) & 0x3fff;
            if !masked {
                pg_mask |= 0x1800;
                ct_mask |= 0x1fc0;
            }
            let row = y >> 3;
            // A skipped frame needs no background: sprites collide only with sprites.
            if !self.skip_render {
                let key = self.background_key();
                if let Some(bg) = self.background.get(y, key) {
                    // A plain background needs no sprite masks or temporary
                    // row. Still scan the next line and honour left blanking.
                    let slot = y & 1;
                    if self.obj_count[slot] == 0 && self.extra[slot].is_empty() {
                        self.last_idx = *bg;
                        if self.kind != Kind::Tms && r[0] & 0x20 != 0 {
                            self.last_idx[..8].fill(0x40);
                        }
                        if (y as u16) + 1 < self.height {
                            self.parse_sprites(y as i32);
                        }
                        return;
                    }
                    idx = *bg;
                } else {
                    let mut pages = 0u64;
                    let mut read = |addr: usize| {
                        pages |= 1 << (addr >> 8);
                        self.vram[addr]
                    };
                    match mode {
                        // Text (m1) and Text + G2 (m1x).
                        8 | 9 => {
                            let fg = 0x10 | (r[7] >> 4);
                            let bg = 0x10 | (r[7] & 15);
                            let pg_base = if mode == 9 {
                                (0x2000 + ((y & 0xc0) << 5)) & pg_mask
                            } else {
                                (r[4] as usize & 7) << 11
                            };
                            for col in 0..40 {
                                let n = read((nt + row * 40 + col) & 0x3fff) as usize;
                                let p = read((pg_base + n * 8 + (y & 7)) & 0x3fff);
                                for b in 0..6 {
                                    idx[8 + col * 6 + b] =
                                        if p & (0x80 >> b) != 0 { fg } else { bg };
                                }
                            }
                        }
                        // Invalid TMS modes (Text + Multicolor, with or without G2).
                        12 | 13 => {
                            let fg = 0x10 | (r[7] >> 4);
                            let bg = 0x10 | (r[7] & 15);
                            for col in 0..40 {
                                let x = 8 + col * 6;
                                idx[x..x + 4].fill(fg);
                                idx[x + 4..x + 6].fill(bg);
                            }
                        }
                        // Multicolor (m3) and Multicolor + G2 (m3x).
                        4 | 5 => {
                            let pg_base = if mode == 5 {
                                (0x2000 + ((y & 0xc0) << 5)) & pg_mask
                            } else {
                                (r[4] as usize & 7) << 11
                            };
                            let sub = (y >> 2) & 7;
                            for col in 0..32 {
                                let n = read((nt + row * 32 + col) & 0x3fff) as usize;
                                let c = read((pg_base + n * 8 + sub) & 0x3fff);
                                idx[col * 8..col * 8 + 4].fill(0x10 | (c >> 4));
                                idx[col * 8 + 4..col * 8 + 8].fill(0x10 | (c & 15));
                            }
                        }
                        // Graphics II (m2).
                        1 => {
                            let ct_base = (0x2000 + ((y & 0xc0) << 5)) & ct_mask;
                            let pg_base = (0x2000 + ((y & 0xc0) << 5)) & pg_mask;
                            for col in 0..32 {
                                let n = read((nt + row * 32 + col) & 0x3fff) as usize;
                                let name = n << 3;
                                let c = read((ct_base + (name & ct_mask) + (y & 7)) & 0x3fff);
                                let p = read((pg_base + name + (y & 7)) & 0x3fff);
                                idx[col * 8..col * 8 + 8].copy_from_slice(&tms_pixels(p, c));
                            }
                        }
                        // Graphics I (m0).
                        _ => {
                            let ct_base = (r[3] as usize) << 6;
                            let pg_base = (r[4] as usize & 7) << 11;
                            for col in 0..32 {
                                let n = read((nt + row * 32 + col) & 0x3fff) as usize;
                                let p = read((pg_base + n * 8 + (y & 7)) & 0x3fff);
                                let c = read((ct_base + (n >> 3)) & 0x3fff);
                                idx[col * 8..col * 8 + 8].copy_from_slice(&tms_pixels(p, c));
                            }
                        }
                    }
                    self.background.put(y, key, pages, &idx);
                }
            }
            // Sprites (GPGX `render_obj_tms`).
            let sg = (r[6] as usize & 7) << 11;
            let size = if r[1] & 2 != 0 { 16 } else { 8 };
            let mag = 1 + (r[1] & 1) as usize;
            let slot = y & 1;
            let hardware = self.obj_count[slot] as usize;
            // A skipped frame decodes sprites only to find a collision,
            // which the sprites past the hardware limit never cause.
            let decode = match (self.skip_render, self.status & 0x20 != 0) {
                (false, _) => usize::MAX,
                (true, false) => hardware,
                (true, true) => 0,
            };
            // `drawn`: an earlier sprite shows a pixel there. `hit`: an
            // earlier sprite within the hardware limit has a 1 bit there.
            // At most 32 pixels per sprite. One extra word lets a row
            // straddle two words even at the right edge of the screen.
            let mut drawn = [0u32; 9];
            let mut hit = [0u32; 9];
            let mut collided = false;
            for (k, &[row, xpos, name, attr]) in self.obj[slot][..hardware]
                .iter()
                .chain(&self.extra[slot])
                .enumerate()
                .take(decode)
            {
                // Colour 0 is transparent: its pixels neither show nor hide
                // the sprites behind (GPGX `render_obj_tms`).
                let color = attr & 15;
                let counted = k < hardware;
                let x = xpos as i32 - if attr & 0x80 != 0 { 32 } else { 0 };
                let name = name as usize & if size == 16 { 0xfc } else { 0xff };
                let row = row as usize;
                let width = size * mag;
                if x + width as i32 <= 0 {
                    continue;
                }
                let left = x.max(0) as usize;
                let skip = left as i32 - x;
                let visible = (width - skip as usize).min(256 - left);
                let clip = u32::MAX >> (32 - visible);
                let start = sg + name * 8 + row;
                let bytes = |offset: usize| {
                    let p = self.vram[(start + offset) & 0x3fffusize];
                    if mag == 1 {
                        u32::from(p.reverse_bits())
                    } else {
                        u32::from(DOUBLED[p as usize])
                    }
                };
                let mut bits = bytes(0usize);
                if size == 16 {
                    bits |= bytes(16usize) << (8 * mag);
                }
                bits = (bits >> skip) & clip;
                let i = left >> 5;
                let shift = left & 31;
                let mask = (u64::from(bits)) << shift;
                let old = u64::from(drawn[i]) | (u64::from(drawn[i + 1]) << 32);
                if counted {
                    if cfg!(feature = "gpgx-parity") {
                        // GPGX checks the box against earlier visible pixels.
                        collided |= old & (u64::from(clip) << shift) != 0;
                    } else {
                        // The hardware checks pattern bits, even for colour zero.
                        let earlier = u64::from(hit[i]) | (u64::from(hit[i + 1]) << 32);
                        collided |= earlier & mask != 0;
                        hit[i] |= mask as u32;
                        hit[i + 1] |= (mask >> 32) as u32;
                    }
                }
                if color != 0 {
                    drawn[i] |= mask as u32;
                    drawn[i + 1] |= (mask >> 32) as u32;
                    bits &= !((old >> shift) as u32);
                    while bits != 0 {
                        let sx = left + bits.trailing_zeros() as usize;
                        idx[sx] = 0x10 | color;
                        bits &= bits - 1;
                    }
                }
            }
            if collided {
                self.status |= 0x20;
            }
            if self.kind != Kind::Tms && r[0] & 0x20 != 0 {
                idx[..8].fill(0x40);
            }
        }
        if (y as u16) + 1 < self.height {
            self.parse_sprites(y as i32);
        }
        self.last_idx = idx;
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
        for slot in &self.obj {
            for o in slot {
                w.bytes(o);
            }
        }
        w.bytes(&self.obj_count);
        // One byte as before: 0 for no overflow, 1 for a flag without
        // an index (Mode 4 or an older state), 4..=31 for TMS.
        w.u8(if self.spr_ovr {
            self.spr_fifth.max(1)
        } else {
            0
        });
        w.u16(self.spr_col);
        w.u16(self.height);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_inner(r, false);
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) {
        self.load_inner(r, true);
    }

    fn load_inner(&mut self, r: &mut StateReader, legacy: bool) {
        r.bytes_into(&mut self.vram);
        r.u16s_into(&mut self.cram);
        r.bytes_into(&mut self.regs);
        self.addr = r.u16() & 0x3fff;
        self.code = r.u8() & 3;
        self.first = r.u8();
        self.buffer = r.u8();
        self.gg_latch = r.u8();
        self.status = r.u8();
        self.line_counter = r.u8();
        self.vscroll = r.u8();
        self.latch = r.bool();
        self.line_pending = r.bool();
        if legacy {
            self.obj = [[[0; 4]; 8]; 2];
            for o in &mut self.obj[0] {
                let mut b = [0u8; 3];
                r.bytes_into(&mut b);
                *o = [b[0], b[1], b[2], 0];
            }
            let c = r.u8().min(8);
            self.obj_count = [c, 0];
            self.spr_ovr = r.bool();
            self.spr_fifth = 0;
            self.spr_col = 0;
        } else {
            for slot in &mut self.obj {
                for o in slot {
                    r.bytes_into(o);
                }
            }
            r.bytes_into(&mut self.obj_count);
            for c in &mut self.obj_count {
                *c = (*c).min(8);
            }
            self.spr_fifth = r.u8().min(31);
            self.spr_ovr = self.spr_fifth != 0;
            self.spr_col = r.u16();
        }
        let h = r.u16();
        if !matches!(h, 192 | 224 | 240) {
            r.bad = true;
        } else {
            self.height = h;
        }
        self.last_idx.fill(0x40);
        // Sprites past the hardware limit are not saved (see the Genesis VDP).
        self.extra[0].clear();
        self.extra[1].clear();
    }
}

/// 1 in each byte of a `u64`.
const BYTE_ONES: u64 = 0x0101_0101_0101_0101;

/// A bitplane byte spread to one bit per byte: byte `k`, in little-endian
/// order, holds bit `7 - k`, the plane's bit for pixel `k` of a tile row.
const SPREAD: [u64; 256] = {
    let mut t = [0; 256];
    let mut b = 0;
    while b < 256 {
        let mut k = 0;
        while k < 8 {
            t[b] |= ((b as u64 >> (7 - k)) & 1) << (8 * k);
            k += 1;
        }
        b += 1;
    }
    t
};

/// TMS graphics modes select one of two colours per pixel. The
/// per-byte product cannot carry because the multiplier is a nibble.
#[inline(always)]
fn tms_pixels(pattern: u8, colours: u8) -> [u8; 8] {
    let bg = colours & 15;
    let change = bg ^ (colours >> 4);
    let bits = SPREAD[pattern as usize] * u64::from(change);
    (bits ^ (BYTE_ONES * u64::from(0x10 | bg))).to_le_bytes()
}

/// Two copies of each pattern bit, leftmost pixel in the low bit.
const DOUBLED: [u16; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut b = 0;
        while b < 8 {
            table[n] |= (((n >> (7 - b)) & 1) as u16 * 3) << (b * 2);
            b += 1;
        }
        n += 1;
    }
    table
};

/// Compose eight fully visible, unzoomed Mode 4 pixels. Bit 7 in each
/// byte records sprite coverage even behind an opaque priority tile.
/// Return the new pixels and a mask of sprite overlaps in beam order.
#[cfg(target_pointer_width = "64")]
#[inline(always)]
fn merge_mode4(dst: u64, pixels: u64) -> (u64, u64) {
    const NIBBLE: u64 = 15 * BYTE_ONES;
    // Adding 15 to each colour sets bit 4 iff the colour was nonzero.
    // Each sum is at most 30, so adjacent bytes stay independent.
    let opaque = |n: u64| ((n + NIBBLE) & (16 * BYTE_ONES)) << 3;
    let sprite = opaque(pixels);
    let priority = ((dst & (32 * BYTE_ONES)) << 2) & opaque(dst & NIBBLE);
    let visible = sprite & !(dst | priority);
    let mask = (visible >> 7) * 255;
    let merged = (dst & !mask) | ((pixels | (16 * BYTE_ONES)) & mask);
    (merged | sprite, dst & sprite)
}

/// The colours of a Mode 4 tile row's eight pixels from its four bitplanes,
/// one per byte, leftmost pixel in the low byte (`to_le_bytes` gives them
/// left to right).
#[inline(always)]
fn row_pixels(planes: [u8; 4]) -> u64 {
    SPREAD[planes[0] as usize]
        | SPREAD[planes[1] as usize] << 1
        | SPREAD[planes[2] as usize] << 2
        | SPREAD[planes[3] as usize] << 3
}

#[cfg(test)]
mod sprite_limit_tests {
    use super::*;

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn mode4_groups_match_individual_colours_priority_and_collisions() {
        for bg in 0..=u8::MAX {
            for color in 0..16 {
                let mut dst = std::array::from_fn(|i| bg.wrapping_add(i as u8 * 31));
                let src = std::array::from_fn(|i| (color + i as u8 * 7) & 15);
                let (actual, overlap) =
                    merge_mode4(u64::from_le_bytes(dst), u64::from_le_bytes(src));
                let mut expected = [0u8; 8];
                for (i, (d, c)) in dst.iter_mut().zip(src).enumerate() {
                    if c == 0 {
                        continue;
                    }
                    if *d & 128 != 0 {
                        expected[i] = 128;
                        continue;
                    }
                    if *d & 32 == 0 || *d & 15 == 0 {
                        *d = 16 | c;
                    }
                    *d |= 128;
                }
                assert_eq!(actual.to_le_bytes(), dst);
                assert_eq!(overlap.to_le_bytes(), expected);
            }
        }
    }

    #[test]
    fn tms_status_ignores_mode4_register_bit_and_collision_position() {
        let mut v = Vdp::new(Kind::Tms, false);
        // Register 0 bit 2 selects Mode 4 only on later VDPs.
        v.write_ctrl(4);
        v.write_ctrl(0x80);
        v.status = 0x65;
        v.spr_col = (7 << 8) | 100;
        assert_eq!(v.read_status_at(7, 10), 0x65);
        assert_eq!(v.read_status_at(7, 120), 5);
    }

    #[test]
    #[cfg(not(feature = "gpgx-parity"))]
    fn fifth_sprite_stays_latched_until_read_even_with_extra_sprites() {
        for limit in [true, false] {
            for skip in [true, false] {
                let mut v = Vdp::new(Kind::Tms, false);
                v.sprite_limit = limit;
                v.skip_render = skip;
                v.regs[1] = 0x40;
                v.regs[5] = 0x7e;
                // Line 8 has sprites 0, 1, 2, 3, 5 and 6. Sprite 0 leaves
                // on line 9, so the fifth sprite there is number 6.
                for (n, y) in [0, 7, 7, 7, 80, 7, 7, 0xd0].into_iter().enumerate() {
                    v.vram[0x3f00 + n * 4] = y;
                }
                v.parse_sprites(7);
                v.render_line(8);
                // The first overflow is visible. The next is in the pipeline.
                let mut saved = StateWriter::new();
                v.save(&mut saved);
                let mut loaded = Vdp::new(Kind::Tms, false);
                loaded.sprite_limit = limit;
                loaded.skip_render = skip;
                let mut reader = StateReader::new(&saved.buf);
                loaded.load(&mut reader);
                assert!(!reader.bad);
                for chip in [&mut v, &mut loaded] {
                    let mut unread = chip.clone();
                    unread.render_line(9);
                    unread.vram[0x3f00] = 0xd0;
                    unread.render_line(10);
                    assert_eq!(unread.read_status() & 0x5f, 0x45);
                    assert_eq!(chip.read_status() & 0x5f, 0x45);
                    assert_eq!(chip.read_status() & 0x40, 0);
                    chip.vram[0x3f00] = 0xd0;
                    chip.render_line(9);
                    assert_eq!(chip.read_status() & 0x5f, 0x46);
                    chip.render_line(10);
                    assert_eq!(chip.read_status() & 0x5f, 0);
                }
            }
        }
    }

    #[test]
    fn tms_row_and_sprite_masks_match_individual_pixels() {
        for p in 0..=255u8 {
            for c in 0..=255u8 {
                let expected =
                    std::array::from_fn(|i| 16 | if p & (128 >> i) != 0 { c >> 4 } else { c & 15 });
                assert_eq!(tms_pixels(p, c), expected);
            }
        }
        let mut v = Vdp::new(Kind::Tms, false);
        v.regs[6] = 4;
        v.regs[5] = 0x7f;
        for n in 0..128 {
            v.vram[0x2000 + n] = (n as u8).wrapping_mul(53) ^ 0xa3;
        }
        // Put transparent and opaque sprites across the screen edges
        // and across the 32-bit word boundaries in the occupancy mask.
        for zoom in 0..=1 {
            for big in 0..=1 {
                v.regs[1] = 0x40 | big << 1 | zoom;
                for x in 0..=255u8 {
                    let sprites = [
                        [0, x, 0, 0x81],
                        [2, x, 4, 0],
                        [4, x.wrapping_add(3), 8, 3],
                        [6, x.wrapping_sub(2), 12, 4],
                    ];
                    v.obj[0][..4].copy_from_slice(&sprites);
                    v.obj_count[0] = 4;
                    v.status = 0;
                    v.tms_line(0);
                    let mut expected = [0x10; 256];
                    let mut hit = [false; 256];
                    let mut collision = false;
                    for [row, xx, name, attr] in sprites {
                        let left = i32::from(xx) - i32::from(attr >> 7) * 32;
                        for dx in 0..(8 << (big + zoom)) {
                            let pos = left + dx;
                            if !(0..256).contains(&pos) {
                                continue;
                            }
                            let i = pos as usize;
                            let col = (dx >> zoom) as usize;
                            let pat = 0x2000 + name as usize * 8 + (col / 8) * 16;
                            let on = v.vram[pat + row as usize] & (128 >> (col % 8)) != 0;
                            collision |= if cfg!(feature = "gpgx-parity") {
                                expected[i] != 0x10
                            } else {
                                on && hit[i]
                            };
                            hit[i] |= on;
                            if on && expected[i] == 0x10 {
                                expected[i] |= attr & 15;
                            }
                        }
                    }
                    assert_eq!(v.last_idx, expected, "size {big} zoom {zoom} x {x}");
                    assert_eq!(v.status & 0x20 != 0, collision);
                }
            }
        }
    }

    // Solid opaque sprites on scanline zero, with a transparent background.
    fn sprite_row(sms1: bool, zoom: bool, positions: &[u8], skip: bool) -> Vdp {
        let mut v = Vdp::new(Kind::Sms, false);
        v.sms1 = sms1;
        v.skip_render = skip;
        v.regs[0] = 4;
        v.regs[1] = 0x40 | u8::from(zoom);
        v.regs[2] = 0xff;
        v.regs[5] = 0x7f;
        v.regs[6] = 3;
        v.cram[17] = 0x3f;
        v.vram[32] = 0xff;
        for (i, &x) in positions.iter().enumerate() {
            v.vram[0x3f00 + i] = 0xff;
            v.vram[0x3f80 + i * 2] = x;
            v.vram[0x3f81 + i * 2] = 1;
        }
        v.vram[0x3f00 + positions.len()] = 0xd0;
        v.parse_sprites(-1);
        v.render_line(0);
        v
    }

    #[test]
    fn priority_masks_colour_but_preserves_sprite_collisions() {
        let mut v = sprite_row(false, false, &[0, 0], false);
        v.read_status();
        v.vram[0x3801] = 0x10; // High-priority tile zero
        v.vram[0] = 0xf0; // Four opaque pixels, four transparent
        v.render_line(0);
        assert_eq!(&v.last_idx[..8], &[1, 1, 1, 1, 17, 17, 17, 17]);
        assert_eq!(v.read_status_at(0, 6) & 0x20, 0x20);
        v.regs[0] |= 0x20; // Left-column blanking is applied last
        v.render_line(0);
        assert_eq!(&v.last_idx[..8], &[0x40; 8]);
        assert_eq!(v.read_status_at(0, 6) & 0x20, 0x20);
    }

    #[test]
    fn original_vdp_horizontal_zoom_depends_on_sprite_slot() {
        let x = [0, 24, 48, 72, 96, 120, 144, 168];
        for count in 1..=8 {
            for sms1 in [true, false] {
                let v = sprite_row(sms1, true, &x[..count], false);
                for (i, &left) in x[..count].iter().enumerate() {
                    let wide = !sms1
                        || if cfg!(feature = "gpgx-parity") {
                            i + 4 < count
                        } else {
                            i < 4
                        };
                    let start = left as usize;
                    let width = if wide { 16 } else { 8 };
                    assert!(
                        v.frame[start..start + width].iter().all(|&p| p == 0xffffff),
                        "SMS1={sms1}, sprite {i} of {count}"
                    );
                    assert_eq!(v.frame[start + width], 0);
                }
            }
        }
    }

    #[test]
    fn mode4_collision_follows_visible_pixels_even_on_skipped_frames() {
        for skip in [true, false] {
            // The first pair in table order hits at x=200. The beam reaches
            // the later pair at x=20 first.
            let mut v = sprite_row(false, false, &[196, 200, 16, 20], skip);
            let hc = if cfg!(feature = "gpgx-parity") {
                106
            } else {
                16
            };
            assert_eq!(v.read_status_at(0, hc - 1) & 0x20, 0);
            assert_eq!(v.read_status_at(0, hc) & 0x20, 0x20);
            assert_eq!(v.read_status() & 0x20, 0, "reading acknowledges collision");
            // Only a magnified sprite spans the 12-pixel separation.
            let mut v = sprite_row(true, true, &[0, 12], skip);
            assert_eq!(v.read_status() & 0x20 != 0, !cfg!(feature = "gpgx-parity"));
        }
    }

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
        v.render_line(0);
        (v.frame[8 * 8 + 4], v.frame[255], v)
    }

    #[test]
    fn mode4_overflow_cannot_replay_an_older_tms_index() {
        let (_, _, mut v) = line_with_9_sprites(true);
        // Consume a queued TMS overflow in Mode 4. The new overflow is
        // from nine Mode 4 sprites and must carry no TMS sprite number.
        v.spr_fifth = 13;
        v.render_line(1);
        v.read_status();
        v.regs[0] = 0;
        v.regs[5] = 0x7e;
        v.vram[0x3f00] = 0xd0; // The next TMS scan ends at sprite zero.
        v.status = 5;
        let mut state = StateWriter::new();
        v.save(&mut state);
        // RC1 stores a boolean here and has no pending index.
        assert_eq!(state.buf[state.buf.len() - 5], 1);
        let mut loaded = Vdp::new(Kind::Sms, false);
        loaded.load(&mut StateReader::new(&state.buf));
        for chip in [&mut v, &mut loaded] {
            chip.render_line(2);
            let expected = if cfg!(feature = "gpgx-parity") {
                0x40 // Diagnostic mode reports the new scan.
            } else {
                0x45 // Hardware retains the old index.
            };
            assert_eq!(chip.read_status() & 0x5f, expected);
        }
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

    /// Line 0 with nine sprites, the first two overlapping, in Mode 4 or in
    /// the TMS9918 Graphics I mode, drawn or skipped. Returns the VDP state
    /// and line 0 of the picture, which starts grey.
    fn colliding_line(mode4: bool, skip: bool) -> (Vec<u8>, Vec<u32>, Vdp) {
        let mut v = Vdp::new(if mode4 { Kind::Sms } else { Kind::Tms }, false);
        v.regs[0] = if mode4 { 0x04 } else { 0 };
        v.regs[1] = 0x40;
        v.regs[5] = if mode4 { 0x7f } else { 0x7e };
        let sat = 0x3f00;
        v.regs[6] = 0;
        v.regs[7] = 0x01;
        v.cram[17] = 0x3f;
        for row in 0..8 {
            if mode4 {
                v.vram[32 + row * 4] = 0xff;
            } else {
                v.vram[8 + row] = 0xff;
            }
        }
        for i in 0..9usize {
            let x = i.saturating_sub(1) as u8 * 8;
            if mode4 {
                v.vram[sat + i] = 0xff;
                v.vram[sat + 0x80 + i * 2] = x;
                v.vram[sat + 0x81 + i * 2] = 1;
            } else {
                v.vram[sat + i * 4..sat + i * 4 + 4].copy_from_slice(&[0xff, x, 1, 15]);
            }
        }
        v.vram[if mode4 { sat + 9 } else { sat + 36 }] = 0xd0;
        v.parse_sprites(-1);
        v.frame.fill(0x808080);
        v.skip_render = skip;
        v.render_line(0);
        let mut w = StateWriter::new();
        v.save(&mut w);
        (w.buf, v.frame[..256].to_vec(), v)
    }

    #[test]
    fn a_skipped_line_keeps_the_sprite_state_and_draws_nothing() {
        for mode4 in [true, false] {
            let (drawn, picture, v) = colliding_line(mode4, false);
            assert!(
                v.status & 0x20 != 0 && v.spr_ovr,
                "mode 4 {mode4}: collision and overflow"
            );
            assert_ne!(picture[4], 0x808080, "mode 4 {mode4}: drawn");
            let (skipped, untouched, _) = colliding_line(mode4, true);
            assert_eq!(
                skipped, drawn,
                "mode 4 {mode4}: the same flags and next-line sprites"
            );
            assert!(
                untouched.iter().all(|&p| p == 0x808080),
                "mode 4 {mode4}: nothing drawn"
            );
        }
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;

    /// Line 0 in Mode 4 decoded one pixel at a time, as `mode4_line` did
    /// before it decoded eight at a time: the background (name table at
    /// $3800, no masks) and eight side-by-side sprites of eight pixels whose
    /// first row is on this line. Returns the palette indices and the number of
    /// sprite pixels that high-priority tiles hide.
    fn reference_line(v: &Vdp) -> ([u8; 256], usize) {
        let hscroll = v.regs[8] as usize;
        let shift = hscroll & 7;
        let row = v.vscroll as usize % 224;
        let pixel =
            |a: usize, bit: usize| (0..4).fold(0u8, |c, p| c | (v.vram[a + p] >> bit & 1) << p);
        let mut idx = [0u8; 256];
        let mut prio = [false; 256];
        let mut col = (0x100 - hscroll) >> 3;
        if shift != 0 {
            col += 1;
        }
        for column in 0..32 {
            let e = 0x3800 + (row >> 3) * 64 + (col & 0x1f) * 2;
            col += 1;
            let entry = v.vram[e] as usize | (v.vram[e + 1] as usize) << 8;
            let py = if entry & 0x400 != 0 {
                7 - (row & 7)
            } else {
                row & 7
            };
            for px in 0..8 {
                let x = shift + column * 8 + px;
                if x >= 256 {
                    break;
                }
                let bit = if entry & 0x200 != 0 { px } else { 7 - px };
                let c = pixel((entry & 0x1ff) * 32 + py * 4, bit);
                idx[x] = c | ((entry >> 7) & 0x10) as u8;
                prio[x] = entry & 0x1000 != 0 && c != 0;
            }
        }
        let mut hidden = 0;
        for i in 0..8 {
            let x = v.vram[0x3f80 + i * 2] as usize;
            let n = v.vram[0x3f81 + i * 2] as usize;
            for px in 0..8 {
                let c = pixel(n * 32, 7 - px);
                if c != 0 {
                    if prio[x + px] {
                        hidden += 1;
                    } else {
                        idx[x + px] = 16 | c;
                    }
                }
            }
        }
        (idx, hidden)
    }

    #[test]
    fn cached_tms_line_without_sprites_still_scans_the_next_line() {
        for kind in [Kind::Tms, Kind::Sms] {
            let mut v = Vdp::new(kind, false);
            v.regs[0] = 0x20;
            v.regs[1] = 0x40;
            v.regs[5] = 0x20;
            // The sprite starts at y = 1. The next entry terminates the list.
            v.vram[0x1000..0x1005].copy_from_slice(&[0, 12, 2, 9, 0xd0]);
            v.background.begin(&v.vram, 256);
            v.render_line(0);
            assert_eq!(v.obj_count, [0, 1]);
            let expected = v.last_idx;
            let status = v.status;
            v.last_idx.fill(0xff);
            v.obj_count[1] = 0;
            v.status = 0;
            v.render_line(0);
            assert_eq!(v.last_idx, expected);
            assert_eq!(v.status, status);
            assert_eq!(v.obj_count, [0, 1]);
            if kind == Kind::Sms {
                assert_eq!(&v.last_idx[..8], &[0x40; 8]);
            }
        }
    }

    #[test]
    fn background_cache_keeps_scroll_locks_and_tracks_active_writes() {
        for kind in [Kind::Tms, Kind::Sms, Kind::Gg, Kind::GgSms] {
            let mut v = Vdp::new(kind, false);
            v.regs[1] = 0x40;
            for (i, x) in v.vram.iter_mut().enumerate() {
                *x = ((i * 37) ^ (i >> 8)) as u8;
            }
            for step in 0..32u8 {
                v.regs[0] = [0x04, 0x44, 0x84, 0x02][step as usize / 8];
                v.regs[8] = step;
                v.vscroll = step.wrapping_mul(13);
                v.vram[0x3800] ^= 1;
                v.background.begin(&v.vram, 256);
                for y in [0, 1, 23, 189] {
                    for change in [false, false, true] {
                        if change {
                            v.addr = 0x3800;
                            v.write_data(step);
                            v.addr = 0;
                            v.write_data(0xaa);
                        }
                        let mut fresh = v.clone();
                        v.render_line(y);
                        fresh.render_line(y);
                        assert_eq!(v.last_idx, fresh.last_idx, "{kind:?} {step} {y}");
                        assert_eq!(v.status, fresh.status);
                    }
                }
                v.background.end();
            }
        }
    }

    #[test]
    fn scheduled_sprite_tables_track_writes_mode_changes_and_direct_edits() {
        for kind in [Kind::Tms, Kind::Sms, Kind::Gg, Kind::GgSms] {
            let mut v = Vdp::new(kind, false);
            for frame in 0..4 {
                v.vram.fill(0);
                for (index, data) in v.vram.iter_mut().enumerate() {
                    *data = (index as u8).wrapping_mul(7).wrapping_add(frame);
                }
                v.begin_frame();
                v.background.begin(&v.vram, 256);
                for line in -1..192 {
                    if line % 11 == 3 {
                        v.regs[5] ^= 2;
                    }
                    if line % 13 == 1 {
                        v.regs[1] ^= 3;
                    }
                    if line % 17 == 2 {
                        v.regs[0] ^= 4;
                    }
                    if line % 5 == 3 {
                        v.addr = (u16::from(v.regs[5] & 0x7e) << 7) + 4;
                        v.code = 1;
                        v.write_data(line as u8);
                    }
                    let mut fresh = v.clone();
                    fresh.coverage = None;
                    fresh.parse_sprites(line);
                    v.parse_sprites(line);
                    assert_eq!(v.obj_count, fresh.obj_count);
                    assert_eq!(v.obj, fresh.obj);
                    assert_eq!(v.extra, fresh.extra);
                    assert_eq!(v.status, fresh.status);
                    assert_eq!(v.spr_ovr, fresh.spr_ovr);
                }
                v.background.end();
            }
        }
    }

    #[test]
    fn sprite_coverage_matches_y_scan_with_wrap_zoom_and_terminators() {
        let mut ys = std::array::from_fn(|i| (i as u8).wrapping_mul(17));
        for mode4 in [None, Some(192), Some(224), Some(240)] {
            let h = mode4.unwrap_or(192);
            let count = if mode4.is_none() { 32 } else { 64 };
            for size in [8, 16, 32] {
                for stop in [0, 9, count - 1] {
                    ys[stop] = 208;
                    let coverage = Coverage::build(&ys, mode4, size);
                    assert_eq!(coverage.end, if h == 192 { stop } else { count });
                    for line in -1..h {
                        let mut bits = 0u64;
                        for (i, &y) in ys[..count].iter().enumerate() {
                            let mut y = i32::from(y);
                            if h == 192 && y == 208 {
                                break;
                            }
                            if y > mode4.map_or(223, |h| h + 16) {
                                y -= 256;
                            }
                            if (0..size).contains(&(line - y)) {
                                bits |= 1 << i;
                            }
                        }
                        assert_eq!(coverage.lines[(line + 1) as usize], bits);
                    }
                    ys[stop] = 255;
                }
            }
        }
    }

    #[test]
    fn mode4_rows_match_a_pixel_by_pixel_decode() {
        let mut v = Vdp::new(Kind::Sms, false);
        v.regs[0] = 0x04;
        v.regs[1] = 0x40;
        v.regs[5] = 0x7f;
        v.regs[6] = 0x00;
        // Random tiles, flips, palettes and priorities (xorshift32).
        let mut seed = 0x1234_5678u32;
        for b in v.vram.iter_mut() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *b = seed as u8;
        }
        for i in 0..8 {
            v.vram[0x3f00 + i] = 0xff;
            v.vram[0x3f80 + i * 2] = (i * 32 + i * 3) as u8;
            v.vram[0x3f81 + i * 2] = (i * 17 + 5) as u8;
        }
        v.vram[0x3f08] = 0xd0;
        let mut hidden = 0;
        for (hscroll, vscroll) in [(0, 0), (3, 5), (8, 77), (13, 130), (255, 223), (100, 15)] {
            v.regs[8] = hscroll;
            v.vscroll = vscroll;
            v.parse_sprites(-1);
            v.render_line(0);
            let (idx, h) = reference_line(&v);
            assert_eq!(v.last_idx, idx, "scroll {hscroll}, {vscroll}");
            hidden += h;
        }
        assert!(hidden > 0, "some sprite pixels are behind tiles");
    }

    #[test]
    fn scheduled_lines_follow_colour_writes_and_direct_frame_edits() {
        for kind in [Kind::Tms, Kind::Sms, Kind::Gg, Kind::GgSms] {
            let mut v = Vdp::new(kind, false);
            v.regs[0] = 0x24;
            v.regs[1] = 0x40;
            v.vram[0] = 0xff;
            v.begin_frame();
            let check = |v: &mut Vdp| {
                let mut cold = v.clone();
                cold.remap_key = None;
                cold.render_line(0);
                v.render_scheduled_line(0);
                assert_eq!(v.remap_lut, cold.remap_lut);
                assert_eq!(v.frame[..256], cold.frame[..256]);
            };
            check(&mut v);
            check(&mut v);
            if kind != Kind::Tms {
                v.write_ctrl(if kind == Kind::Gg { 2 } else { 1 });
                v.write_ctrl(0xc0);
                v.write_data(0x0c);
                check(&mut v);
                if kind == Kind::Gg {
                    v.write_data(0x07);
                    check(&mut v);
                }
            }
            v.write_ctrl(5);
            v.write_ctrl(0x87);
            check(&mut v);
            v.write_ctrl(0x20);
            v.write_ctrl(0x80);
            check(&mut v);
            v.regs[0] = 0x24;
            v.begin_frame();
            check(&mut v);
            v.cram[1] = 0x30;
            v.begin_frame();
            check(&mut v);
        }
    }

    /// `remap_line` keeps its colour table while CRAM, register 7, the mode
    /// and the kind stay the same; after a change to any of them a line
    /// remaps as on a VDP that built no table yet.
    #[test]
    fn the_remap_table_follows_its_inputs() {
        let mut v = Vdp::new(Kind::Sms, false);
        // Mode 4 with the left column blank (backdrop); tile 0 row 0 is
        // colour 1, so the rest of the line shows CRAM entry 1.
        v.regs[0] = 0x24;
        v.regs[1] = 0x40;
        v.vram[0] = 0xff;
        v.render_line(0);
        let changes: [fn(&mut Vdp); 5] = [
            |v| v.cram[1] = 0x0c,
            |v| v.cram[16] = 0x30,
            |v| v.regs[7] = 0x02,
            |v| v.kind = Kind::Gg,
            |v| v.regs[0] = 0x20,
        ];
        for (i, change) in changes.iter().enumerate() {
            let before = v.frame[..256].to_vec();
            change(&mut v);
            v.remap_line(0);
            let mut fresh = v.clone();
            fresh.remap_key = None;
            fresh.remap_line(0);
            assert_eq!(v.frame[..256], fresh.frame[..256], "change {i}");
            assert_ne!(v.frame[..256], before[..], "change {i} shows");
        }
    }
}
