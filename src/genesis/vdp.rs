//! Sega Genesis VDP (315-5313), mode 5: VRAM/CRAM/VSRAM ports, DMA, HV
//! counter, interrupts and a scanline renderer (planes, window, sprites,
//! shadow/highlight, H32/H40, V28/V30, interlace mode 2 by field).

use crate::state::{StateReader, StateWriter};

pub const MAX_W: usize = 320;
pub const MAX_H: usize = 240;
pub const LINE_MCLK: u32 = 3420;

/// The registers end at 23. This byte after them is 1 until the program first
/// writes register 1. Mode 4, which a zero there selects, ignores registers
/// above 10, but the boot ROM of most consoles starts a program in mode 5,
/// and some set the others first (Flavio's DMA Test, FMLITE). GPGX shows
/// nothing then.
const MODE_UNSET: usize = 31;

/// H counter by master clock within the line, for H32 and H40 (lines start
/// where GPGX starts them, mid-HBlank). H32 counts every 20 clocks; H40 every
/// 16, except during HSYNC, where the slower external pixel clock applies.
static HCOUNT: [[u8; LINE_MCLK as usize]; 2] = [hcount(false), hcount(true)];

const fn hcount(h40: bool) -> [u8; LINE_MCLK as usize] {
    const HSYNC: [u32; 21] = [
        8, 8, 16, 17, 20, 20, 20, 18, 20, 20, 20, 19, 19, 20, 20, 20, 18, 20, 20, 20, 17,
    ];
    let (mut hc, jump, to, step): (u8, u8, u8, u32) = if h40 {
        (0xa5, 0xb6, 0xe4, 16)
    } else {
        (0x85, 0x93, 0xe9, 20)
    };
    let mut t = [0; LINE_MCLK as usize];
    let (mut c, mut n, mut sync) = (0, 0, usize::MAX);
    while c < LINE_MCLK as usize {
        t[c] = hc;
        c += 1;
        n += 1;
        let len = if sync < HSYNC.len() {
            HSYNC[sync]
        } else {
            step
        };
        if n == len {
            n = 0;
            if hc == jump {
                hc = to;
            } else {
                hc = hc.wrapping_add(1);
            }
            if h40 && hc == jump {
                sync = 0;
            } else if sync < HSYNC.len() {
                sync += 1;
            }
        }
    }
    t
}

/// CRAM `----BBB-GGG-RRR-` to a 9-bit palette index.
fn rgb(c: u16) -> usize {
    let c = c as usize;
    ((c >> 1) & 7) | ((c >> 5) & 7) << 3 | ((c >> 9) & 7) << 6
}

/// A 68000-memory DMA the system bus must perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemDma {
    pub src: u32,
    pub len: u32,
}

/// FIFO access slot positions within a line (GPGX measurements).
const FIFO_H32: [u32; 16] = [
    230, 510, 810, 970, 1130, 1450, 1610, 1770, 2090, 2250, 2410, 2730, 2890, 3050, 3350, 3370,
];
const FIFO_H40: [u32; 18] = [
    352, 820, 948, 1076, 1332, 1460, 1588, 1844, 1972, 2100, 2356, 2484, 2612, 2868, 2996, 3124,
    3364, 3380,
];

/// A sprite found on a line by the sprite-table scan.
#[derive(Clone, Copy, Default)]
struct Obj {
    attr: u16,
    xpos: u16,
    row: u16,
    size: u8,
}

/// The internal sprite table supplies Y, size and link. Bit n refers to
/// the nth link visited, so a cyclic list repeats sprites in the same order.
/// X and pattern attributes still come from live VRAM at evaluation time.
#[derive(Clone)]
struct SpriteRows {
    mode: Option<(bool, bool, bool, usize)>,
    // A late R5 write can evaluate the line just past the last active one.
    visible: [[u64; 2]; MAX_H + 1],
    entries: [(u16, u16, u8); 80],
}

impl SpriteRows {
    fn new() -> Self {
        Self {
            mode: None,
            visible: [[0; 2]; MAX_H + 1],
            entries: [(0, 0, 0); 80],
        }
    }

    fn rebuild(&mut self, sat: &[u8; 1024], mode: (bool, bool, bool, usize)) {
        let (h40, im2, odd, links) = mode;
        self.visible.fill([0; 2]);
        let (total, mask) = if h40 { (80, 127) } else { (64, 63) };
        let mut link = 0usize;
        for n in 0..total {
            let [hi, lo, size, next, ..] = sat.as_chunks::<8>().0[link & mask];
            let y = u16::from_be_bytes([hi, lo]) & if im2 { 0x3ff } else { 0x1ff };
            self.entries[n] = (link as u16 * 8, y, size & 15);
            // In IM2 a field visits every other row. Both fields display
            // exactly eight lines per cell, starting on the first matching row.
            let first = if im2 { (y + u16::from(!odd)) / 2 } else { y } as usize;
            let end = first + ((size & 3) as usize + 1) * 8;
            let start = first.saturating_sub(128);
            let stop = end.saturating_sub(128).min(MAX_H + 1);
            if start < stop {
                for bits in &mut self.visible[start..stop] {
                    bits[n >> 6] |= 1u64 << (n & 63);
                }
            }
            link = (next & 0x7f) as usize;
            if link == 0 || link >= links {
                break;
            }
        }
        self.mode = Some(mode);
    }
}

// One VSRAM snapshot per cached two-cell row. Allocate only for games that
// use the mode, and start cold with Background when cloning a VDP.
#[derive(Default)]
struct ColumnScroll(Vec<[u16; 40]>);

impl Clone for ColumnScroll {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Clone)]
pub struct Vdp {
    pub vram: Box<[u8; 0x10000]>,
    pub(super) background: crate::background::Background<[u16; 4], 328, 1024>,
    /// Internal copy of the sprite table: Y, size and link come from here,
    /// updated only by VRAM writes inside the table (GPGX `sat`).
    sat: Box<[u8; 0x400]>,
    sprite_rows: Box<SpriteRows>,
    /// Sprites for the next line, found one line ahead (GPGX `obj_info`).
    obj: [[Obj; 20]; 2],
    obj_count: [u8; 2],
    /// Hardware sprite limits (count and pixels per line). When off, the
    /// sprites past them are drawn too, but the status flags still follow the
    /// hardware. A frontend option, not saved in states.
    pub sprite_limit: bool,
    /// Run lines without drawing them, for a frame the frontend skips. The
    /// sprite pass still runs, so the collision flag, the sprite masking and
    /// the next line's sprites are those of a drawn frame. Not saved.
    pub skip_render: bool,
    /// Sprites past the per-line count, kept only when `sprite_limit` is off.
    extra: [[Obj; 60]; 2],
    extra_count: [u8; 2],
    /// A full sprite line masks x = 0 sprites on the next one (GPGX `spr_ovr`).
    spr_mask: bool,
    /// Sprite pixel limit for a redraw after a late display enable (0: line width).
    sprite_pixels: u32,
    pub cram: [u16; 64],
    column_scroll: ColumnScroll,
    pub vsram: [u16; 40],
    pub regs: [u8; 32],
    pending: bool,
    code: u8,
    addr: u16,
    /// Latched A15-A14 of `addr`, kept across first control words and register writes.
    addr_latch: u16,
    /// Second control word queued when a `MOVE.L` writes while 68k DMA is running.
    cached_write: Option<u16>,
    fill_pending: bool,
    /// VRAM fill/copy in progress: units left, copy (else fill), copy source,
    /// fill data, the line-relative master clock its current chunk ends at,
    /// and the status DMA busy flag.
    dma_len: u32,
    dma_copy: bool,
    dma_src: u16,
    fill_data: u16,
    dma_end: u32,
    dma_busy: bool,
    /// A 68000-memory DMA is in progress, and the next word it reads.
    dma_mem: bool,
    mem_src: u32,
    /// Line-relative master clocks at which each FIFO entry is written out,
    /// the next FIFO entry, and whether entries are byte (VRAM) writes.
    fifo: [u32; 4],
    fifo_idx: usize,
    /// Last words written through the FIFO; reads fill unused bits from the next entry.
    fifo_data: [u16; 4],
    fifo_byte: bool,
    pub vint_pending: bool,
    pub hint_pending: bool,
    /// Light-gun external interrupt (level 2) and HV latch (bit 16 latched, bit 17 forced).
    pub ext_pending: bool,
    pub hv_latch: u32,
    vint_flag: bool,
    vint_raised: bool,
    /// Status VBlank flag: set on the first VBlank line, kept through a
    /// mid-frame mode change and cleared on the last line (GPGX).
    vblank_flag: bool,
    /// Active lines of the current frame, latched when its VBlank began.
    frame_active: u16,
    /// Interlace flags latched at VBlank start (IM1/IM2 and IM2).
    interlaced: bool,
    im2: bool,
    sprite_ovf: bool,
    sprite_col: bool,
    /// GPGX's `linebuf[0]` sprite markers by buffer index (x + 32). Only the
    /// visible part and plane B's fine-scroll strip are redrawn each line, so
    /// a sprite pixel off either edge collides with any sprite drawn at that
    /// spot before, even frames earlier (diagnostic builds only).
    #[cfg(feature = "gpgx-parity")]
    gpgx_lb: [bool; 0x200],
    odd: bool,
    hint_counter: i16,
    pub pal: bool,
    pub line: u16,
    pub frame: Vec<u32>,
    /// Borrowed from the libretro session for one unfiltered RGB565 frame.
    #[cfg(feature = "libretro")]
    pub(crate) direct: Vec<u16>,
    #[cfg(feature = "libretro")]
    lut565: [u16; 256],
    /// Last active scanline before palette lookup, for HBlank remapping.
    /// Bits 0..5 select a colour (0 for R7), bits 6..7 its intensity.
    last_px: [u8; MAX_W],
    last_px_line: u16,
    pub width: usize,
    pub height: usize,
    palette: Vec<u32>,
    /// The 64 CRAM colours per intensity, in the order encoded by
    /// sh_merge (shadow, normal, highlight). Colour zero in each block
    /// is the current backdrop. The byte-indexed lut keeps the normal
    /// colours with backdrop at 0. Both caches are derived on demand.
    sh_colors: [u32; 256],
    colors_mask: u16,
    colors_blocks: u8,
    lut: [u32; 256],
}

impl Vdp {
    pub fn new(pal: bool) -> Self {
        let mut palette = vec![0; 512 * 3];
        for c in 0..512u32 {
            let comp = |v: u32, m: usize| -> u32 {
                match m {
                    0 => v * 255 / 7,
                    1 => v * 255 / 14,
                    _ => 128 + v * 127 / 7,
                }
            };
            for m in 0..3 {
                let r = comp(c & 7, m);
                let g = comp((c >> 3) & 7, m);
                let b = comp((c >> 6) & 7, m);
                palette[m * 512 + c as usize] = 0xff00_0000 | r << 16 | g << 8 | b;
            }
        }
        Self {
            background: Default::default(),
            vram: vec![0; 0x10000].into_boxed_slice().try_into().unwrap(),
            sat: vec![0; 0x400].into_boxed_slice().try_into().unwrap(),
            sprite_rows: Box::new(SpriteRows::new()),
            obj: [[Obj::default(); 20]; 2],
            obj_count: [0; 2],
            sprite_limit: true,
            skip_render: false,
            extra: [[Obj::default(); 60]; 2],
            extra_count: [0; 2],
            spr_mask: false,
            sprite_pixels: 0,
            cram: [0; 64],
            column_scroll: ColumnScroll::default(),
            vsram: [0; 40],
            // GPGX `vdp_reset` powers on with the line counter register at $FF.
            regs: {
                let mut r = [0; 32];
                r[10] = 0xff;
                r[MODE_UNSET] = u8::from(!cfg!(feature = "gpgx-parity"));
                r
            },
            pending: false,
            code: 0,
            addr: 0,
            addr_latch: 0,
            cached_write: None,
            fill_pending: false,
            dma_len: 0,
            dma_copy: false,
            dma_src: 0,
            fill_data: 0,
            dma_end: 0,
            dma_busy: false,
            dma_mem: false,
            mem_src: 0,
            fifo: [0; 4],
            fifo_idx: 0,
            fifo_data: [0; 4],
            fifo_byte: true,
            vint_pending: false,
            hint_pending: false,
            ext_pending: false,
            // The counter powers up latched at 0, as in GPGX.
            hv_latch: 0x10000,
            vint_flag: false,
            vint_raised: false,
            vblank_flag: false,
            frame_active: 192,
            interlaced: false,
            im2: false,
            sprite_ovf: false,
            sprite_col: false,
            #[cfg(feature = "gpgx-parity")]
            gpgx_lb: [false; 0x200],
            odd: false,
            hint_counter: 0xff,
            pal,
            line: 0,
            #[cfg(feature = "libretro")]
            direct: Vec::new(),
            #[cfg(feature = "libretro")]
            lut565: [0; 256],
            frame: vec![0; MAX_W * MAX_H],
            last_px: [0; MAX_W],
            last_px_line: u16::MAX,
            width: 256,
            height: 192,
            palette,
            sh_colors: [0; 256],
            colors_mask: 0,
            colors_blocks: 0,
            lut: [0; 256],
        }
    }

    pub fn h40(&self) -> bool {
        self.regs[12] & 1 != 0
    }
    pub fn pending(&self) -> bool {
        self.pending
    }
    pub fn frame_active(&self) -> u16 {
        self.frame_active
    }
    /// Whether the current frame is interlaced (mode 1 or 2), latched at VBlank start.
    pub fn interlaced(&self) -> bool {
        self.interlaced
    }
    /// Field parity of the current interlaced frame: `false` even, `true` odd.
    pub fn odd_field(&self) -> bool {
        self.odd
    }
    /// 192 lines until Mode 5 is enabled (the VDP powers up in Mode 4). A 60
    /// Hz console loses vertical sync at 240 lines; GPGX shows them, so that a
    /// PAL game run on one keeps its whole picture.
    pub fn active_lines(&self) -> u16 {
        match self.regs[1] & 12 {
            4 => 224,
            12 => 240,
            _ => 192,
        }
    }
    pub fn total_lines(&self) -> u16 {
        if self.pal { 313 } else { 262 }
    }
    fn display_on(&self) -> bool {
        self.regs[1] & 0x40 != 0
    }
    fn mode5(&self) -> bool {
        self.regs[1] & 4 != 0
    }
    fn inc(&self) -> u16 {
        self.regs[15] as u16
    }
    /// Width the current H32/H40 mode draws Plane A and the Window to: the
    /// frame's width unless the mode changed during the frame.
    fn mode_width(&self) -> u32 {
        (if self.h40() { 320 } else { 256 }).min(self.width as u32)
    }

    fn sat_base(&self) -> usize {
        (self.regs[5] as usize) << 9 & if self.h40() { 0xfc00 } else { 0xfe00 }
    }

    fn vram_write(&mut self, a: usize, v: u8) {
        self.background.write(a);
        self.vram[a] = v;
        let mask = if self.h40() { 0x3ff } else { 0x1ff };
        if a & !mask == self.sat_base() {
            let byte = &mut self.sat[a & mask];
            if a & 4 == 0 && *byte != v {
                self.sprite_rows.mode = None;
            }
            *byte = v;
        }
    }

    /// Finds the sprites on line `line + 1` (GPGX `parse_satb_m5`).
    fn parse_sprites(&mut self, line: i32) {
        let h40 = self.h40();
        let max = if h40 { 20 } else { 16 };
        let mode = (h40, self.im2, self.im2 && self.odd, self.width / 4);
        if self.sprite_rows.mode != Some(mode) {
            self.sprite_rows.rebuild(&self.sat, mode);
        }
        let next = (line + 1) as usize;
        let slot = next & 1;
        let mut visible = self.sprite_rows.visible[next];
        // A late display enable shortens the scan to 32 links.
        if self.sprite_pixels != 0 {
            visible = [visible[0] & 0xffff_ffff, 0];
        }
        if visible == [0; 2] {
            self.obj_count[slot] = 0;
            self.extra_count[slot] = 0;
            return;
        }
        let base = self.sat_base();
        let l = if self.im2 {
            (next as u16 + 128) * 2 + self.odd as u16
        } else {
            next as u16 + 128
        };
        let (mut count, mut extra) = (0, 0);
        'scan: for (i, mut bits) in visible.into_iter().enumerate() {
            while bits != 0 {
                let n = i * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if count == max {
                    self.sprite_ovf = true;
                    if self.sprite_limit || extra == self.extra[slot].len() {
                        break 'scan;
                    }
                }
                let (offset, y, size) = self.sprite_rows.entries[n];
                let e = base + offset as usize;
                let o = Obj {
                    attr: self.word(e + 4),
                    xpos: self.word(e + 6) & 0x1ff,
                    row: l - y,
                    size,
                };
                if count < max {
                    self.obj[slot][count] = o;
                    count += 1;
                } else {
                    self.extra[slot][extra] = o;
                    extra += 1;
                }
            }
        }
        self.obj_count[slot] = count as u8;
        self.extra_count[slot] = extra as u8;
    }

    fn word(&self, a: usize) -> u16 {
        let a = a & 0xfffe;
        (self.vram[a] as u16) << 8 | self.vram[a + 1] as u16
    }

    /// Interrupt level requested of the 68000.
    pub fn ipl(&self) -> u8 {
        if self.vint_pending && self.regs[1] & 0x20 != 0 {
            6
        } else if self.hint_pending && self.regs[0] & 0x10 != 0 {
            4
        } else if self.ext_pending && self.regs[11] & 8 != 0 {
            2
        } else {
            0
        }
    }

    /// Like GPGX, any acknowledge drops a pending level 2, and a level 4 or
    /// 6 acknowledge clears an enabled pending VINT first (Fatal Rewind).
    pub fn ack(&mut self, level: u8) {
        self.ext_pending = false;
        if level < 4 {
        } else if self.vint_pending && self.regs[1] & 0x20 != 0 {
            (self.vint_pending, self.vint_flag) = (false, false);
        } else {
            self.hint_pending = false;
        }
    }

    pub fn vblank(&self) -> bool {
        self.vblank_flag
    }

    /// `clear_vint`: Z80 reads clear the VINT flag; the 68000 clears it on acknowledge.
    pub fn read_status(&mut self, line_cycle: u32, clear_vint: bool) -> u16 {
        self.pending = false;
        if self.dma_busy && self.dma_len == 0 && line_cycle >= self.dma_end {
            self.dma_busy = false;
        }
        let vblank = self.vblank();
        // GPGX's cycle-accurate HBLANK window, and the VINT flag as seen by
        // an instruction that ends after the interrupt point.
        let (start, end, vint) = if self.h40() {
            (228, 872, 788)
        } else {
            (280, 860, 770)
        };
        let hblank = (start..end).contains(&line_cycle);
        let early = self.line == self.frame_active && line_cycle >= vint && !self.vint_raised;
        let fifo = if line_cycle >= self.fifo[(self.fifo_idx + 3) & 3] {
            0x200
        } else if line_cycle < self.fifo[self.fifo_idx] {
            0x100
        } else {
            0
        };
        let s = 0x3400
            | fifo
            | ((self.vint_flag || early) as u16) << 7
            | (self.sprite_ovf as u16) << 6
            | (self.sprite_col as u16) << 5
            | ((self.odd && self.interlaced) as u16) << 4
            | ((vblank || !self.display_on()) as u16) << 3
            | (hblank as u16) << 2
            | (self.dma_busy as u16) << 1
            | self.pal as u16;
        self.sprite_ovf = false;
        self.sprite_col = false;
        self.vint_flag &= !clear_vint;
        s
    }

    pub fn hv_counter(&self, line_cycle: u32) -> u16 {
        let h = match self.hv_latch {
            0 => HCOUNT[self.h40() as usize][(line_cycle % LINE_MCLK) as usize] as u16,
            l if self.mode5() => return l as u16,
            // Mode 4 freezes only the H counter.
            l => l as u16 & 0xff,
        };
        // An access past the line end already sees the next line, as in GPGX.
        let l = if line_cycle >= LINE_MCLK {
            (self.line + 1) % self.total_lines()
        } else {
            self.line
        };
        // Past the last count of the mode the counter wraps negative
        // (GPGX `vc_table`); mode 4 (R1 bit 2 clear) wraps after 192 lines.
        const MAX: [[u16; 2]; 4] = [[0xda, 0xf2], [0xea, 0x102], [0xda, 0xf2], [0x106, 0x10a]];
        let max = MAX[(self.regs[1] as usize >> 2) & 3][self.pal as usize];
        let v = if l > max {
            l.wrapping_sub(self.total_lines())
        } else {
            l
        };
        let v = if self.interlaced {
            let mut vc = v << (self.im2 as u16);
            vc = (vc & !1) | ((vc >> 8) & 1);
            vc & 0xff
        } else {
            v & 0xff
        };
        v << 8 | (h & 0xff)
    }

    /// Returns whether a 68000-memory DMA started; run it with `mem_dma`.
    pub fn write_ctrl(&mut self, v: u16, line_cycle: u32) -> bool {
        if !self.pending {
            if self.dma_mem && self.dma_len > 0 {
                // 68k is frozen during a bus DMA; apply the second control word once it completes.
                self.cached_write = Some(v);
                return false;
            }
            self.addr = self.addr_latch | (v & 0x3fff);
            self.code = (self.code & 0x3c) | (v >> 14) as u8;
            if v & 0xc000 == 0x8000 {
                let r = ((v >> 8) & 0x1f) as usize;
                if r < 24 && (self.mode5() || r <= 10 || self.regs[MODE_UNSET] != 0) {
                    if r == 1 {
                        self.regs[MODE_UNSET] = 0;
                    }
                    let old_r0 = self.regs[0];
                    let old_r12 = self.regs[12];
                    let mode5 = self.mode5();
                    let border = self.regs[7] & 0x3f;
                    let toggled = r == 1 && (self.regs[1] ^ v as u8) & 0x40 != 0;
                    self.regs[r] = v as u8;
                    if toggled && self.line < self.frame_active && !self.vblank_flag {
                        self.display_toggled(line_cycle);
                    }
                    if matches!(r, 2..=4)
                        && line_cycle <= 860
                        && self.line < self.frame_active
                        && !self.vblank_flag
                        && self.display_on()
                        && self.mode5()
                    {
                        self.draw_line(self.line);
                    }
                    if r == 7 && v as u8 & 0x3f != border {
                        self.remap_in_hblank(line_cycle);
                    }
                    // A table move within HBlank re-scans the next line (Madoh Monogatari I).
                    if r == 5
                        && line_cycle <= 860
                        && self.line < self.frame_active
                        && !self.vblank_flag
                        && self.display_on()
                        && self.mode5()
                    {
                        self.parse_sprites(self.line as i32);
                    }
                    if r == 12 && (old_r12 ^ v as u8) & 1 != 0 {
                        let new_w = if self.h40() { 320 } else { 256 };
                        if self.vblank_flag {
                            self.width = new_w;
                        } else if self.line <= 2 {
                            self.width = new_w;
                            for y in 0..=self.line {
                                self.draw_line(y);
                            }
                        }
                    }
                    if r == 0 && mode5 && (old_r0 ^ v as u8) & 2 != 0 {
                        // Latch the counter, or let it run again (only on bit 1 edge).
                        self.hv_latch = 0;
                        if v & 2 != 0 {
                            self.hv_latch = self.hv_counter(line_cycle) as u32 | 0x10000;
                        }
                    } else if r == 1 && mode5 != self.mode5() {
                        // Leaving Mode 5 latches the counter; entering it
                        // keeps the latch only when register 0 asks for it.
                        if mode5 {
                            self.hv_latch = self.hv_counter(line_cycle) as u32 | 0x10000;
                        } else {
                            self.hv_latch = 0;
                            if self.regs[0] & 2 != 0 {
                                self.hv_latch = self.hv_counter(line_cycle) as u32 | 0x10000;
                            }
                        }
                    }
                }
            } else {
                self.pending = self.mode5();
            }
            self.fifo_byte = self.code & 6 == 0;
            return false;
        }
        self.pending = false;
        self.addr_latch = (v & 3) << 14;
        self.addr = self.addr_latch | (self.addr & 0x3fff);
        self.code = (self.code & 3) | ((v >> 2) & 0x3c) as u8;
        self.fifo_byte = self.code & 6 == 0;
        if self.code & 0x20 == 0 || self.regs[1] & 0x10 == 0 {
            return false;
        }
        let len = match (self.regs[19] as u32) | (self.regs[20] as u32) << 8 {
            0 => 0x10000,
            n => n,
        };
        match self.regs[23] >> 6 {
            2 => {
                // Busy until the data port write starts the fill.
                self.fill_pending = true;
                self.dma_busy = true;
                self.dma_end = u32::MAX;
                false
            }
            3 => {
                self.dma_len = len;
                self.dma_copy = true;
                self.dma_src = (self.regs[21] as u16) | (self.regs[22] as u16) << 8;
                self.dma_update(line_cycle, false);
                false
            }
            _ => {
                self.mem_src = ((self.regs[23] as u32 & 0x7f) << 17)
                    | (self.regs[22] as u32) << 9
                    | (self.regs[21] as u32) << 1;
                self.dma_len = len;
                self.dma_mem = true;
                // An earlier VRAM copy must not halve this transfer's rate.
                self.dma_copy = false;
                true
            }
        }
    }

    pub fn finish_dma(&mut self, len: u32) {
        let s = ((self.regs[22] as u32) << 8 | self.regs[21] as u32) + len;
        self.regs[21] = s as u8;
        self.regs[22] = (s >> 8) as u8;
        self.regs[19] = 0;
        self.regs[20] = 0;
        self.code &= !0x20;
    }

    fn store(&mut self, v: u16) {
        match self.code & 0xf {
            1 => {
                let a = (self.addr & 0xfffe) as usize;
                let [hi, lo] = v.to_be_bytes();
                let (x, y) = if self.addr & 1 != 0 {
                    (lo, hi)
                } else {
                    (hi, lo)
                };
                self.vram_write(a, x);
                self.vram_write(a + 1, y);
            }
            3 => {
                let color = &mut self.cram[((self.addr >> 1) & 0x3f) as usize];
                if *color != v & 0xeee {
                    *color = v & 0xeee;
                    self.colors_blocks = 0;
                }
            }
            5 => {
                let i = ((self.addr >> 1) & 0x3f) as usize;
                if i < 40 {
                    self.vsram[i] = v & 0x7ff;
                }
            }
            _ => {}
        }
        self.addr = self.addr.wrapping_add(self.inc());
    }

    /// A DMA whose source answers one access late (Sega CD word RAM, the SVP
    /// cartridge; GPGX `vdp_ctrl.c`): the first destination word is skipped
    /// and the transfer is one word shorter.
    pub fn skip_first_dma_word(&mut self) {
        if self.dma_mem && self.dma_len > 0 {
            self.addr = self.addr.wrapping_add(self.inc());
            self.dma_len -= 1;
        }
    }

    /// One word of a 68000-to-VDP DMA.
    pub fn dma_word(&mut self, v: u16, line_cycle: u32) {
        self.fifo_data[self.fifo_idx] = v;
        self.fifo_idx = (self.fifo_idx + 1) & 3;
        let i = ((self.addr >> 1) & 0x3f) as usize;
        let cram = (self.code & 0xf == 3).then(|| self.cram[i]);
        let vsram = self.code & 0xf == 5;
        self.store(v);
        if cram.is_some_and(|c| c != self.cram[i])
            && (self.display_on() || i == (self.regs[7] & 0x3f) as usize)
        {
            self.remap_in_hblank(line_cycle);
        }
        if vsram && self.regs[11] & 4 != 0 && self.display_on() {
            self.redraw_in_hblank(line_cycle);
        }
    }

    /// Returns the master clocks a 68000 write waits for a full FIFO.
    pub fn write_data(&mut self, v: u16, line_cycle: u32, cpu: bool) -> u32 {
        self.pending = false;
        let mut stall = 0;
        // During active display, writes leave the FIFO only at access slots.
        if cpu && !self.vblank() && self.display_on() {
            let mut c = line_cycle;
            let last = self.fifo[(self.fifo_idx + 3) & 3];
            if c < last {
                let oldest = self.fifo[self.fifo_idx];
                if c < oldest {
                    // GPGX rounds to 68000 clocks counted from the frame start.
                    let frame =
                        (self.line + self.total_lines() - self.frame_active) % self.total_lines();
                    let base = frame as u32 * LINE_MCLK;
                    stall = (base + oldest).div_ceil(7) * 7 - base - line_cycle;
                }
                c = last;
            }
            let slots: &[u32] = if self.h40() { &FIFO_H40 } else { &FIFO_H32 };
            let n = slots.len() as u32;
            let (line, c) = (c / LINE_MCLK, c % LINE_MCLK);
            let slot = slots.iter().position(|&t| c < t).unwrap_or(slots.len()) as u32
                + self.fifo_byte as u32;
            self.fifo[self.fifo_idx] = (line + slot / n) * LINE_MCLK + slots[(slot % n) as usize];
        }
        let cycle = line_cycle + stall;
        self.fifo_data[self.fifo_idx] = v;
        self.fifo_idx = (self.fifo_idx + 1) & 3;
        let i = ((self.addr >> 1) & 0x3f) as usize;
        let cram = (self.code & 0xf == 3).then(|| self.cram[i]);
        let vsram = self.code & 0xf == 5;
        self.store(v);
        if cram.is_some_and(|c| c != self.cram[i])
            && (self.display_on() || i == (self.regs[7] & 0x3f) as usize)
        {
            self.remap_in_hblank(cycle);
        }
        // With 2-cell vertical scroll, a VSRAM write within HBlank also redraws
        // the line, as GPGX `vdp_bus_w` does (Adventures of Batman & Robin).
        if vsram && self.regs[11] & 4 != 0 && self.display_on() {
            self.redraw_in_hblank(cycle);
        }
        if self.fill_pending {
            self.fill_pending = false;
            self.dma_len = match (self.regs[19] as u32) | (self.regs[20] as u32) << 8 {
                0 => 0x10000,
                n => n,
            };
            self.dma_copy = false;
            self.fill_data = v;
            self.dma_update(cycle, true);
        }
        stall
    }

    /// Runs as much of a VRAM fill/copy as fits before the end of the current
    /// line (or of VBlank), at GPGX's per-line VDP access rates.
    /// The next 68000-memory DMA chunk at `cycle` of the line, if one is in
    /// progress: the words to transfer (finish with `dma_chunk_done`) and the
    /// line-relative master clock the 68000 is held until.
    pub fn mem_dma(&mut self, cycle: u32) -> Option<(MemDma, u32)> {
        if !self.dma_mem {
            return None;
        }
        let len = self.dma_chunk(cycle, false);
        let src = self.mem_src;
        self.mem_src = (src & 0xfe_0000) | (src.wrapping_add(2 * len) & 0x1_ffff);
        Some((MemDma { src, len }, self.dma_end))
    }

    pub fn mem_dma_active(&self) -> bool {
        self.dma_mem
    }

    pub fn dma_chunk_done(&mut self, line_cycle: u32) -> bool {
        if self.dma_mem && self.dma_len == 0 {
            self.dma_mem = false;
            self.finish_dma((self.regs[19] as u32) | (self.regs[20] as u32) << 8);
            if let Some(w) = self.cached_write.take() {
                return self.write_ctrl(w, line_cycle);
            }
        }
        false
    }

    /// Plans as much of the DMA as fits before the end of the current line
    /// (or of VBlank) at GPGX's per-line access rates; returns its units.
    fn dma_chunk(&mut self, cycle: u32, fill_start: bool) -> u32 {
        let blank = self.vblank() || !self.display_on();
        let mut rate = [[16u32, 18], [166, 204]][blank as usize][self.h40() as usize];
        if self.dma_copy || (self.dma_mem && self.code & 6 == 0) {
            // A VRAM word or a copy's read and write takes two slots.
            rate >>= 1;
        } else if self.dma_mem {
            // Refresh slots are lost to CRAM/VSRAM DMA with the display off.
            rate = match rate {
                166 => 161,
                204 => 198,
                r => r,
            };
        }
        let mut cycle = cycle;
        if fill_start {
            // The initial data port write takes two slots.
            cycle += 2 * (LINE_MCLK / rate);
        }
        // GPGX's 32-bit arithmetic: a start past the line end wraps, and the
        // whole transfer then completes at once.
        let mut avail = if self.vblank() {
            ((self.total_lines() - 1 - self.line) as u32 * LINE_MCLK).wrapping_sub(cycle)
        } else {
            LINE_MCLK.wrapping_sub(cycle)
        };
        let mut units = avail.wrapping_mul(rate) / LINE_MCLK;
        if self.dma_len < units {
            units = self.dma_len;
            avail = units * LINE_MCLK / rate;
        }
        self.dma_end = cycle.wrapping_add(avail);
        // The 68000 is held during memory DMA, so only it sees no busy flag.
        self.dma_busy |= !self.dma_mem;
        self.dma_len -= units;
        units
    }

    fn dma_update(&mut self, cycle: u32, fill_start: bool) {
        let units = self.dma_chunk(cycle, fill_start);
        if units == 0 {
            return;
        }
        for _ in 0..units {
            if self.dma_copy {
                if self.code & 0x10 != 0 {
                    let v = self.vram[(self.dma_src ^ 1) as usize];
                    self.vram_write((self.addr ^ 1) as usize, v);
                }
                self.dma_src = self.dma_src.wrapping_add(1);
                self.addr = self.addr.wrapping_add(self.inc());
            } else if self.code & 0xf == 1 {
                let fill_hi = (self.fifo_data[(self.fifo_idx + 3) & 3] >> 8) as u8;
                self.vram_write((self.addr ^ 1) as usize, fill_hi);
                self.addr = self.addr.wrapping_add(self.inc());
            } else {
                // CRAM/VSRAM DMA fill reads from the next available FIFO slot.
                let next_fifo = self.fifo_data[self.fifo_idx];
                self.store(next_fifo);
            }
        }
        if self.dma_len == 0 {
            let len = (self.regs[19] as u32) | (self.regs[20] as u32) << 8;
            self.finish_dma(len);
        }
    }

    pub fn read_data(&mut self) -> u16 {
        self.pending = false;
        let next = self.fifo_data[self.fifo_idx];
        let v = match self.code & 0x1f {
            0 => self.word(self.addr as usize),
            4 => {
                let i = ((self.addr >> 1) & 0x3f) as usize;
                self.vsram[if i < 40 { i } else { 0 }] | next & !0x7ff
            }
            8 => self.cram[((self.addr >> 1) & 0x3f) as usize] | next & !0xeee,
            0xc => self.vram[(self.addr ^ 1) as usize] as u16 | next & !0xff,
            _ => 0,
        };
        self.addr = self.addr.wrapping_add(self.inc());
        v
    }

    /// Starts a scanline and draws it; `start` marks the frame's first
    /// (VBlank) line. Returns true when VINT fires.
    pub fn start_line(&mut self, line: u16, start: bool) -> bool {
        let vint = self.begin_line(line, start);
        self.draw_active_line();
        vint
    }

    /// Draws the current line if it is in active display, or parses line 0's
    /// sprites on the final VBlank line (`total_lines() - 1`) after its DMA chunk.
    pub fn draw_active_line(&mut self) {
        if self.line < self.frame_active && !self.vblank_flag {
            self.draw_line(self.line);
        } else if self.line == self.total_lines() - 1 && self.display_on() && self.mode5() {
            self.parse_sprites(-1);
        }
    }

    /// Line bookkeeping at the start of each scanline, before it is drawn.
    pub fn begin_line(&mut self, line: u16, start: bool) -> bool {
        self.line = line;
        self.vint_raised = false;
        // GPGX latches frame height and interlace state at VBlank start.
        if start {
            // CRAM may have been edited directly between frames.
            self.colors_blocks = 0;
            self.vblank_flag = true;
            self.frame_active = line;
            let new_interlaced = self.regs[12] & 2 != 0;
            self.im2 = self.regs[12] & 6 == 6;
            if !self.interlaced && new_interlaced {
                self.odd = true;
            }
            self.interlaced = new_interlaced;
            if self.interlaced {
                self.odd = !self.odd;
            } else {
                self.odd = false;
            }
        } else if line == self.total_lines() - 1 {
            self.vblank_flag = false;
        }
        if self.dma_end != u32::MAX {
            self.dma_end = self.dma_end.saturating_sub(LINE_MCLK);
        }
        for f in &mut self.fifo {
            *f = f.saturating_sub(LINE_MCLK);
        }
        if start {
            // GPGX empties the FIFO timing and clears DMA busy at each frame
            // start; an unfinished fill or copy sets it again below.
            self.fifo = [0; 4];
            self.dma_busy = false;
            self.dma_end = 0;
        }
        // The VBlank chunk already runs to the end of VBlank.
        if self.dma_len > 0 && !self.dma_mem && (start || !self.vblank()) {
            self.dma_update(0, false);
        }
        if line == 0 {
            self.width = if self.h40() { 320 } else { 256 };
            self.height = self.frame_active as usize;
        }
        start
    }

    /// True on the first line of VBlank.
    pub fn vblank_start(&self) -> bool {
        self.vblank_flag && self.line == self.frame_active
    }

    /// Line interrupt counter, clocked at the start of each line as in GPGX.
    /// True when it raises the line interrupt.
    pub fn end_line(&mut self, line: u16) -> bool {
        if line == self.frame_active || (!self.vblank_flag && line != self.total_lines() - 1) {
            self.hint_counter -= 1;
            if self.hint_counter < 0 {
                self.hint_counter = self.regs[10] as i16;
                self.hint_pending = true;
                return true;
            }
        } else {
            self.hint_counter = self.regs[10] as i16;
        }
        false
    }

    pub fn raise_vint(&mut self) {
        self.vint_flag = true;
        self.vint_pending = true;
        self.vint_raised = true;
    }

    /// GPGX `vdp_reg_w` register 1: switching the display within HBlank
    /// redraws the line; later it blanks the part before or after the switch.
    fn display_toggled(&mut self, line_cycle: u32) {
        let (line, on) = (self.line, self.display_on());
        if line_cycle <= 860 {
            if on && line_cycle > 360 {
                self.sprite_pixels = 128;
            }
            self.draw_line(line);
            self.sprite_pixels = 0;
            return;
        }
        let x = ((line_cycle - 860) / if self.h40() { 8 } else { 10 } + 16) as usize;
        if x < self.width {
            let (from, to) = if on {
                self.draw_line(line);
                (0, x)
            } else {
                (x, self.width)
            };
            if self.skip_render {
                return;
            }
            if self.last_px_line == line {
                self.last_px[from..to].fill(0);
                self.remap_line_pixels(line);
            } else {
                let row = line as usize * MAX_W;
                let bg =
                    self.palette[rgb(self.cram[(self.regs[7] & 0x3f) as usize] & self.cram_mask())];
                self.fill_pixels(row + from..row + to, bg);
            }
        }
    }

    fn fill_pixels(&mut self, range: std::ops::Range<usize>, bg: u32) {
        #[cfg(feature = "libretro")]
        if !self.direct.is_empty() {
            self.direct[range].fill(crate::palette::rgb565(bg));
            return;
        }
        self.frame[range].fill(bg);
    }

    /// Re-evaluates `frame` pixels on `line` from `last_px` tags using current CRAM/R7.
    fn remap_line_pixels(&mut self, line: u16) {
        let row = line as usize * MAX_W;
        let mask = self.cram_mask();
        let bgc = self.cram[(self.regs[7] & 0x3f) as usize] & mask;
        #[cfg(feature = "libretro")]
        if !self.direct.is_empty() {
            // An R12 write can change the mode after this line was
            // composed. Use the saved intensities, not the current mode.
            let used = self.last_px[..self.width].iter().fold(0, |a, b| a | b);
            if used < 64 {
                self.refresh_colors(mask, 1);
                self.expand_direct::<64>(row, bgc);
            } else {
                self.refresh_colors(mask, 3);
                self.expand_direct::<192>(row, bgc);
            }
            return;
        }
        for x in 0..self.width {
            let tag = self.last_px[x] as usize;
            let index = tag & 63;
            let c = if index == 0 {
                bgc
            } else {
                self.cram[index] & mask
            };
            self.frame[row + x] = self.palette[(tag >> 6) * 512 + rgb(c)];
        }
    }

    /// Draws a line and finds the sprites for the next (GPGX `render_line`).
    fn draw_line(&mut self, line: u16) {
        self.render(line);
        if self.display_on() && self.mode5() && line + 1 < self.frame_active {
            self.parse_sprites(line as i32);
        }
    }

    /// Palette-only HBlank remap for CRAM / R7 changes (GPGX `remap_line`).
    /// Only pixels change: a redraw keeps the sprite flags.
    fn remap_in_hblank(&mut self, line_cycle: u32) {
        if self.skip_render {
            return;
        }
        if line_cycle <= 860 && self.line < self.frame_active && !self.vblank_flag {
            if self.last_px_line == self.line {
                if !self.display_on() || !self.mode5() {
                    let row = self.line as usize * MAX_W;
                    let bg = self.palette
                        [rgb(self.cram[(self.regs[7] & 0x3f) as usize] & self.cram_mask())];
                    self.fill_pixels(row..row + MAX_W, bg);
                } else {
                    self.remap_line_pixels(self.line);
                }
            } else {
                let flags = (self.sprite_col, self.spr_mask);
                self.render(self.line);
                (self.sprite_col, self.spr_mask) = flags;
            }
        }
    }

    /// GPGX redraws the current line when VSRAM changes within 860 master clocks.
    fn redraw_in_hblank(&mut self, line_cycle: u32) {
        if line_cycle <= 860 && self.line < self.frame_active && !self.vblank_flag {
            let flags = (self.sprite_col, self.spr_mask);
            self.draw_line(self.line);
            (self.sprite_col, self.spr_mask) = flags;
        }
    }

    /// R0 bit 2 selects full 9-bit CRAM vs 3-bit LSB palette (GPGX `color_update_m5`).
    fn cram_mask(&self) -> u16 {
        if self.regs[0] & 4 != 0 { 0xeee } else { 0x222 }
    }

    fn refresh_colors(&mut self, mask: u16, blocks: u8) {
        // The colours of the 64 CRAM entries by intensity, worked out again
        // only when CRAM, its mask or the blocks this line needs change.
        // The scheduler owns CRAM across the active lines. Every port or
        // DMA write passes through store. Standalone lines can follow a
        // direct edit of the public array, so always refresh them.
        if self.colors_blocks < blocks || self.colors_mask != mask || !self.background.active() {
            #[cfg(feature = "libretro")]
            if !self.direct.is_empty() {
                // Store intensity banks in HBlank tag order. A direct
                // frame never needs the intermediate 32-bit palette.
                for m in 0..blocks as usize {
                    let bank = &mut self.lut565[m * 64..m * 64 + 64];
                    let colors = &self.palette[m * 512..m * 512 + 512];
                    for (dst, &v) in bank.iter_mut().zip(&self.cram) {
                        *dst = crate::palette::rgb565(colors[rgb(v & mask)]);
                    }
                }
                self.colors_mask = mask;
                self.colors_blocks = blocks;
                return;
            }
            // Shadow/highlight pixels encode shadow, normal and highlight
            // as 0, 1 and 2, while the palette stores normal first.
            for m in 0..blocks as usize {
                let block = &self.palette[m * 512..m * 512 + 512];
                let start = [64, 0, 128][m];
                for (c, &v) in self.sh_colors[start..start + 64].iter_mut().zip(&self.cram) {
                    *c = block[rgb(v & mask)];
                }
            }
            self.lut[..64].copy_from_slice(&self.sh_colors[64..128]);
            self.colors_mask = mask;
            self.colors_blocks = blocks;
        }
    }

    #[cfg(feature = "libretro")]
    fn expand_direct<const COLORS: usize>(&mut self, row: usize, bgc: u16) {
        let index = rgb(bgc);
        for bank in 0..COLORS / 64 {
            self.lut565[bank * 64] = crate::palette::rgb565(self.palette[bank * 512 + index]);
        }
        crate::palette::expand565::<COLORS>(
            &mut self.direct[row..row + self.width],
            &self.last_px[..self.width],
            &self.lut565,
        );
    }

    fn render(&mut self, line: u16) {
        if self.skip_render {
            // Nothing is shown: only the sprite pass runs, for the collision
            // flag and the masking state the next line inherits.
            if self.display_on() && self.mode5() {
                self.sprites(line, self.im2, &mut [0; MAX_W]);
            }
            return;
        }
        let w = self.width;
        let row = line as usize * MAX_W;
        let mask = self.cram_mask();
        let bgc = self.cram[(self.regs[7] & 0x3f) as usize] & mask;
        let bg = self.palette[rgb(bgc)];
        self.last_px_line = line;
        if !self.display_on() || !self.mode5() {
            // GPGX blanks the visible part of its line buffer.
            #[cfg(feature = "gpgx-parity")]
            self.gpgx_lb[32..32 + w].fill(false);
            self.last_px[..MAX_W].fill(0);
            self.fill_pixels(row..row + MAX_W, bg);
            return;
        }
        let im2 = self.im2;
        let vline = if im2 {
            line as u32 * 2 + self.odd as u32
        } else {
            line as u32
        };
        let mut a = [0u8; MAX_W];
        let mut b = [0u8; MAX_W];
        let mut s = [0u8; MAX_W];
        self.plane(1, line as u32, vline, im2, &mut b);
        self.plane(0, line as u32, vline, im2, &mut a);
        self.window(line as u32, vline, im2, &mut a);
        let masked = self.spr_mask;
        self.sprites(line, im2, &mut s);
        if !self.sprite_limit {
            self.unlimited_sprites(line, im2, masked, &mut s);
        }
        let sh = self.regs[12] & 8 != 0;
        let blank_left = self.regs[0] & 0x20 != 0;
        self.refresh_colors(mask, if sh { 3 } else { 1 });
        let frame = &mut self.frame[row..row + w];
        let tags = &mut self.last_px[..w];
        if !sh {
            self.lut[0] = bg;
            #[cfg(target_arch = "arm")]
            {
                let slot = (line & 1) as usize;
                let empty =
                    self.obj_count[slot] == 0 && (self.sprite_limit || self.extra_count[slot] == 0);
                compose_normal(frame, tags, &self.lut, &a, &b, &s, empty);
            }
            #[cfg(not(target_arch = "arm"))]
            {
                // The ordinary redraw tags are the palette indices. Both
                // transparent planes select the backdrop in slot zero.
                let slot = (line & 1) as usize;
                if self.obj_count[slot] == 0 && (self.sprite_limit || self.extra_count[slot] == 0) {
                    for x in 0..w {
                        tags[x] = over(a[x], b[x]) & 63;
                    }
                } else {
                    for x in 0..w {
                        // Sprite drawing only writes opaque pixels. Empty
                        // positions are already zero, as is a blank plane.
                        let planes = over(a[x], b[x]);
                        tags[x] = opaque_over(s[x], planes) & 63;
                    }
                }
                #[cfg(feature = "libretro")]
                if !self.direct.is_empty() {
                    if blank_left {
                        tags[..8].fill(0);
                    }
                    self.expand_direct::<64>(row, bgc);
                    return;
                }
                crate::palette::expand(frame, tags, &self.lut);
            }
        } else {
            // Colour zero in each intensity is always the backdrop.
            // R7 can change without a CRAM change, including a switch to
            // CRAM slot zero, so read it from the source palette.
            let i = rgb(bgc);
            self.sh_colors[0] = self.palette[512 + i];
            self.sh_colors[64] = bg;
            self.sh_colors[128] = self.palette[1024 + i];
            let t = layer_tables();
            // On 32-bit ARM without guaranteed NEON, a single lookup
            // pass also wins here. Other builds can vectorize the planes.
            if cfg!(target_arch = "arm") {
                for x in 0..w {
                    let (pa, pb, ps) = (a[x] as usize, b[x] as usize, s[x] as usize);
                    let c = t.sh_merge[(t.sh_bg[pb << 7 | pa] as usize) << 7 | ps] as usize;
                    frame[x] = self.sh_colors[c];
                    tags[x] = t.sh_tag[c];
                }
            } else {
                // Without a sprite either plane's priority bit selects
                // normal intensity, even on a transparent pixel. Compute
                // these independently before applying the sprite operators.
                for x in 0..w {
                    tags[x] = sh_planes(a[x], b[x]);
                }
                for (i, group) in s[..w].as_chunks::<8>().0.iter().enumerate() {
                    if u64::from_ne_bytes(*group) == 0 {
                        continue;
                    }
                    for (offset, &ps) in group.iter().enumerate() {
                        let x = i * 8 + offset;
                        let bg = t.sh_bg[(b[x] as usize) << 7 | a[x] as usize];
                        tags[x] = t.sh_merge[(bg as usize) << 7 | ps as usize];
                    }
                }
                #[cfg(feature = "libretro")]
                if !self.direct.is_empty() {
                    // The merge table numbers shadow before normal. The
                    // HBlank tags and the direct palette put normal first.
                    for tag in tags.iter_mut() {
                        *tag ^= u8::from(*tag < 128) << 6;
                    }
                    if blank_left {
                        tags[..8].fill(0);
                    }
                    self.expand_direct::<192>(row, bgc);
                    return;
                }
                for (pixel, tag) in frame.iter_mut().zip(tags.iter_mut()) {
                    let c = *tag as usize;
                    *pixel = self.sh_colors[c];
                    *tag = t.sh_tag[c];
                }
            }
        }
        if blank_left {
            let n = w.min(8);
            tags[..n].fill(0);
            frame[..n].fill(bg);
        }
    }

    /// Plane layout from register 16: (cells across, bytes per row shift,
    /// vertical pixel mask). Rows always wrap inside the 8 KiB name table, so
    /// oversized and invalid size codes alias as on hardware.
    fn plane_layout(&self, im2: bool) -> (u32, u32, u32) {
        let w = self.regs[16] as usize & 3;
        let h = (self.regs[16] >> 4) as u32 & 3;
        let rows = 0xff | h << 8;
        let rows = if im2 { rows << 1 | 1 } else { rows };
        ([32, 64, 32, 128][w], [6, 7, 0, 8][w], rows)
    }

    /// Row `ty` of the cell a name-table `entry` selects, flipped as it says:
    /// eight colours, the leftmost in the top nibble, and the attribute
    /// bits shared by the row (`d6` priority, `d5-d4` palette).
    #[inline(always)]
    fn cell_row(&self, entry: u16, ty: u32, im2: bool) -> (u32, u8) {
        let rows = if im2 { 16 } else { 8 };
        let ty = if entry & 0x1000 != 0 {
            rows - 1 - ty
        } else {
            ty
        };
        let tile = if im2 {
            (entry & 0x3ff) as usize * 64
        } else {
            (entry & 0x7ff) as usize * 32
        };
        // Four aligned bytes: a cell row never crosses the end of VRAM.
        let a = (tile + ty as usize * 4) & 0xfffc;
        let mut row = u32::from_be_bytes([
            self.vram[a],
            self.vram[a + 1],
            self.vram[a + 2],
            self.vram[a + 3],
        ]);
        if entry & 0x800 != 0 {
            row = reverse_nibbles(row);
        }
        (row, ((entry >> 13) as u8) << 4)
    }

    /// The eight pixels of [`cell_row`](Self::cell_row) as `put_cells` draws
    /// them in a whole cell, left to right.
    #[inline(always)]
    fn cell_pixels(&self, entry: u16, ty: u32, im2: bool) -> [u8; 8] {
        let rows = if im2 { 16 } else { 8 };
        let ty = if entry & 0x1000 != 0 {
            rows - 1 - ty
        } else {
            ty
        };
        let tile = if im2 {
            (entry & 0x3ff) as usize * 64
        } else {
            (entry & 0x7ff) as usize * 32
        };
        let a = (tile + ty as usize * 4) & 0xfffc;
        let row = u32::from_be_bytes([
            self.vram[a],
            self.vram[a + 1],
            self.vram[a + 2],
            self.vram[a + 3],
        ]);
        // The leftmost pixel ends up in the top byte: big-endian order left
        // to right, little-endian flipped.
        let x = spread(row) | (u64::from(entry >> 13) * 0x1010_1010_1010_1010);
        if entry & 0x800 != 0 {
            x.to_le_bytes()
        } else {
            x.to_be_bytes()
        }
    }

    // A tile occupies an aligned 32 bytes, or 64 in interlace mode 2.
    // All of its rows are on the same 1 KiB page.
    #[inline(always)]
    fn pattern_page(entry: u16, im2: bool) -> u64 {
        1u64 << ((entry >> if im2 { 4 } else { 5 }) & 63)
    }

    /// Draws whole cells from the name-table row at `names`, starting at
    /// column `col` and wrapping by `col_mask`.
    #[inline(always)]
    fn whole_cells(
        &self,
        out: &mut [[u8; 8]],
        names: usize,
        mut col: u32,
        col_mask: u32,
        ty: u32,
        im2: bool,
    ) -> u64 {
        let mut pages = 0;
        for dst in out {
            let entry = self.word(names + col as usize * 2);
            pages |= Self::pattern_page(entry, im2);
            *dst = self.cell_pixels(entry, ty, im2);
            col = (col + 1) & col_mask;
        }
        pages
    }

    fn plane(
        &mut self,
        which: usize,
        screen_line: u32,
        vline: u32,
        im2: bool,
        out: &mut [u8; MAX_W],
    ) {
        let (cells, shift, hmask) = self.plane_layout(im2);
        let base = if which == 0 {
            ((self.regs[2] as usize) & 0x38) << 10
        } else {
            ((self.regs[4] as usize) & 7) << 13
        };
        let hs_base = ((self.regs[13] as usize) & 0x3f) << 10;
        let line = screen_line as usize;
        let hs_off = match self.regs[11] & 3 {
            0 => 0,
            1 => (line & 7) * 4,
            2 => (line & !7) * 4,
            _ => line * 4,
        };
        let hs = self.word(hs_base + hs_off + which * 2) as u32 & 0x3ff;
        let fine = hs & 15;
        let rows = if im2 { 16 } else { 8 };
        let wmask = cells * 8 - 1;
        let per_col = self.regs[11] & 4 != 0;
        // Left-most partial column vertical scroll in 2-cell mode: 0 in H32,
        // VSRAM[38] & VSRAM[39] for both planes in H40 (GPGX `render_bg_m5_vs`).
        let left_vs = if self.h40() {
            (self.vsram[38] & self.vsram[39]) as u32
        } else {
            0
        };
        // Window bug on Plane A: when the Window sits on the left (`start > 0`)
        // and Plane A has fine HScroll (`fine != 0`), the first `fine` pixels
        // of Plane A repeat the next 2-cell column (offset +16 pixels).
        let mut width = self.width as u32;
        let (win_start, win_bug) = if which == 0 {
            let r18 = self.regs[18];
            let vp = (r18 & 0x1f) as u32 * 8;
            let in_v = if r18 & 0x80 != 0 {
                screen_line >= vp
            } else {
                screen_line < vp
            };
            let r17 = self.regs[17];
            let hp = (r17 & 0x1f) as u32 * 16;
            // Sharing a line with the Window, Plane A stops at the current
            // mode's width (its last column overflowing by `fine`), or is
            // off if the Window takes the line (GPGX `window_clip`).
            let sw = self.mode_width();
            width = if !in_v && (r17 & 0x80 == 0 && hp > sw || r17 & 0x80 != 0 && hp == 0) {
                0
            } else {
                width.min(sw + fine)
            };
            let hp = hp.min(self.width as u32);
            if !in_v && r17 & 0x80 == 0 && hp > 0 && fine != 0 {
                (hp, true)
            } else {
                (0, false)
            }
        } else {
            (0, false)
        };
        // With one vertical scroll value the whole row uses one aligned
        // name table row. Keep an extra tile for fine horizontal scrolling.
        // Index by source Y so a vertical scroll can reuse its rows too.
        if !per_col && !win_bug && width == self.width as u32 {
            let py = (vline + self.vsram[which] as u32) & hmask;
            let names = base + (((py / rows) << shift) & 0x1fc0) as usize;
            let index = which * 256 + (py as usize & 255);
            let px = hs.wrapping_neg() & wmask;
            let col = px / 8;
            let tx = (px & 7) as usize;
            let key = [
                names as u16,
                // Tile row in bits 0..3, interlace in bit 4 and
                // plane width in cells (32, 64 or 128) above it.
                (py % rows) as u16 | (im2 as u16) << 4 | cells as u16,
                col as u16,
                width as u16,
            ];
            let w = width as usize;
            if let Some(row) = self.background.get(index, key) {
                out[..w].copy_from_slice(&row[tx..tx + w]);
            } else {
                let mut tiles = [[0u8; 8]; 41];
                let patterns = self.whole_cells(
                    &mut tiles[..w / 8 + 1],
                    names,
                    col,
                    wmask / 8,
                    py % rows,
                    im2,
                );
                let pages = patterns | (1u64 << (names >> 10));
                let row = tiles.as_flattened();
                self.background.put(index, key, pages, row);
                out[..w].copy_from_slice(&row[tx..tx + w]);
            }
            return;
        }

        if per_col && !win_bug && width == self.width as u32 {
            // Vertical scroll changes on aligned pairs in the source
            // plane. Decode one pair per VSRAM entry, then crop both
            // ends together. The leading pair has its own scroll rule.
            self.column_pairs(which, base, hs, vline, im2, out);
            return;
        }

        // Draw in runs that share a vertical scroll value and a horizontal
        // offset, one cell row at a time.
        let mut x = 0;
        while x < width {
            let in_partial = if win_bug {
                x >= win_start && x < win_start + fine
            } else {
                x < fine
            };
            let mut end = if win_bug && x < win_start {
                win_start
            } else if in_partial {
                if win_bug { win_start + fine } else { fine }
            } else {
                width
            };
            let vs = if !per_col {
                self.vsram[which] as u32
            } else if in_partial {
                left_vs
            } else {
                // Two-cell columns start `fine` pixels in.
                let rel = x.saturating_sub(fine);
                end = end.min(if x < fine {
                    fine
                } else {
                    fine + (rel / 16 + 1) * 16
                });
                self.vsram[((rel >> 4) as usize * 2 + which).min(39)] as u32
            };
            let end = end.min(width);
            let skew = if win_bug && in_partial { 16 } else { 0 };
            let py = (vline + vs) & hmask;
            let ty = py % rows;
            let names = base + (((py / rows) << shift) & 0x1fc0) as usize;
            while x < end {
                let px = x.wrapping_add(skew).wrapping_sub(hs) & wmask;
                let tx = px & 7;
                let n = (8 - tx).min(end - x);
                if n == 8 {
                    // Aligned: every whole cell left in the run at once.
                    let n = (end - x) & !7;
                    let run = &mut out[x as usize..(x + n) as usize];
                    self.whole_cells(run.as_chunks_mut().0, names, px / 8, wmask / 8, ty, im2);
                    x += n;
                    continue;
                }
                let entry = self.word(names + (px / 8) as usize * 2);
                let (row, attr) = self.cell_row(entry, ty, im2);
                put_cells(&mut out[x as usize..(x + n) as usize], row, tx, attr);
                x += n;
            }
        }
    }

    #[inline(never)]
    fn column_pairs(
        &mut self,
        which: usize,
        base: usize,
        hs: u32,
        vline: u32,
        im2: bool,
        out: &mut [u8; MAX_W],
    ) {
        let (cells, shift, hmask) = self.plane_layout(im2);
        let wmask = cells * 8 - 1;
        let fine = hs & 15;
        let rows = if im2 { 16 } else { 8 };
        let left_vs = if self.h40() {
            u32::from(self.vsram[38] & self.vsram[39])
        } else {
            0
        };
        // Full-plane keys use 64-byte aligned name rows. Tag two-cell
        // entries in the low bits and check the entire scroll table,
        // including the last pair used by both planes at the left edge.
        let index = which * 256 + (vline as usize & 255);
        let key = [
            (base as u16) | 1 | (im2 as u16) << 1 | (self.h40() as u16) << 2,
            vline as u16,
            hs as u16,
            self.width as u16 | u16::from(self.regs[16] & 0x33),
        ];
        let start = 16 - fine as usize;

        if self.column_scroll.0.get(index) == Some(&self.vsram)
            && let Some(row) = self.background.get(index, key)
        {
            out[..self.width].copy_from_slice(&row[..self.width]);
            return;
        }
        let mut pages = 0;
        // One leading pair plus 20 visible pairs. Pad the end so that
        // even with no fine scrolling the cache can copy its 328 bytes.
        let mut pairs = [[[0u8; 8]; 2]; 22];
        let mut px = fine.wrapping_sub(hs) & wmask;
        let mut draw = |pair: &mut [[u8; 8]; 2], vs: u32, px: u32| {
            let py = (vline + vs) & hmask;
            let names = base + (((py / rows) << shift) & 0x1fc0) as usize;
            let a = names + (px / 4) as usize;
            // The pair is 4-byte aligned, so its names share a page.
            let l = self.word(a);
            let r = self.word(a + 2);
            pages |= (1u64 << (a >> 10)) | Self::pattern_page(l, im2) | Self::pattern_page(r, im2);
            pair[0] = self.cell_pixels(l, py % rows, im2);
            pair[1] = self.cell_pixels(r, py % rows, im2);
        };
        if fine != 0 {
            draw(&mut pairs[0], left_vs, px.wrapping_sub(16) & wmask);
        }
        for (i, pair) in pairs[1..=self.width / 16].iter_mut().enumerate() {
            draw(pair, self.vsram[2 * i + which] as u32, px);
            px = (px + 16) & wmask;
        }
        let row = &pairs.as_flattened().as_flattened()[start..];
        if self.background.put(index, key, pages, row) {
            if self.column_scroll.0.is_empty() {
                self.column_scroll.0.resize(512, [0; 40]);
            }
            self.column_scroll.0[index] = self.vsram;
        }
        out[..self.width].copy_from_slice(&row[..self.width]);
    }

    fn window(&self, line: u32, vline: u32, im2: bool, out: &mut [u8; MAX_W]) {
        let r17 = self.regs[17];
        let r18 = self.regs[18];
        let vp = (r18 & 0x1f) as u32 * 8;
        let in_v = if r18 & 0x80 != 0 {
            line >= vp
        } else {
            line < vp
        };
        let hp = (r17 & 0x1f) as u32 * 16;
        let h40 = self.h40();
        let base = ((self.regs[3] as usize) & if h40 { 0x3c } else { 0x3e }) << 10;
        let wcells = if h40 { 64 } else { 32 };
        let rows = if im2 { 16 } else { 8 };
        // A full-line Window spans the frame; one sharing the line with
        // Plane A stops at the current mode's width (GPGX `window_clip`).
        let sw = self.mode_width();
        let (from, to) = if in_v {
            (0, self.width as u32)
        } else if r17 & 0x80 != 0 {
            (hp.min(sw), sw)
        } else {
            (0, hp.min(sw))
        };
        let names = base + ((vline / rows) * wcells) as usize * 2;
        let mut x = from;
        while x < to {
            let tx = x & 7;
            let n = (8 - tx).min(to - x);
            if n == 8 {
                let n = (to - x) & !7;
                let run = &mut out[x as usize..(x + n) as usize];
                self.whole_cells(
                    run.as_chunks_mut().0,
                    names,
                    x / 8,
                    u32::MAX,
                    vline % rows,
                    im2,
                );
                x += n;
                continue;
            }
            let (row, attr) =
                self.cell_row(self.word(names + (x / 8) as usize * 2), vline % rows, im2);
            put_cells(&mut out[x as usize..(x + n) as usize], row, tx, attr);
            x += n;
        }
    }

    /// Draws the sprites found for `line` (GPGX `render_obj_m5`).
    fn sprites(&mut self, line: u16, im2: bool, out: &mut [u8; MAX_W]) {
        let slot = (line & 1) as usize;
        let rows = if im2 { 16 } else { 8 };
        let max_pixels = match self.sprite_pixels {
            0 => self.width as u32,
            n => n,
        };
        let (mut pixels, mut masked) = (0, false);
        #[cfg(feature = "gpgx-parity")]
        let mut ste = self.gpgx_line_buffer(line);
        for i in 0..self.obj_count[slot] as usize {
            let o = self.obj[slot][i];
            if o.xpos != 0 {
                self.spr_mask = true;
            } else if self.spr_mask {
                masked = true;
            }
            let sx = o.xpos as i32 - 128;
            let cw = ((o.size >> 2) & 3) as u32 + 1;
            let ch = (o.size & 3) as u32 + 1;
            let mut width = cw * 8;
            pixels += width;
            if sx + width as i32 > 0 && sx < self.width as i32 && !masked {
                if pixels > max_pixels {
                    width -= pixels - max_pixels;
                }
                // A skipped frame decodes pixels only to find a collision.
                if self.skip_render && self.sprite_col {
                    width = 0;
                }
                let attr = o.attr;
                let mut ry = o.row as u32;
                if attr & 0x1000 != 0 {
                    ry = ch * rows - 1 - ry;
                }
                let cy = ry / rows;
                let w = self.width as i32;
                for cx in 0..width / 8 {
                    let tcx = if attr & 0x800 != 0 { cw - 1 - cx } else { cx };
                    let tile = (attr & 0x7ff).wrapping_add((tcx * ch + cy) as u16) & 0x7ff;
                    // The flips already chose the cell and the row.
                    let ent = (attr & 0xe000) | tile;
                    let (mut row, bits) = self.cell_row(ent & !0x1800, ry % rows, im2);
                    if attr & 0x800 != 0 {
                        row = reverse_nibbles(row);
                    }
                    let x0 = sx + (cx * 8) as i32;
                    if row == 0 {
                        continue;
                    }
                    if x0 >= 0 && x0 + 8 <= w {
                        let dst = &mut out[x0 as usize..x0 as usize + 8];
                        self.sprite_col |= merge_sprite(dst.try_into().unwrap(), row, bits);
                        continue;
                    }
                    for px in 0..8 {
                        let x = x0 + px;
                        let c = (row >> (28 - 4 * px)) as u8 & 15;
                        #[cfg(feature = "gpgx-parity")]
                        if c != 0 && (x < 0 || x >= w) {
                            let lb = ste.as_mut().unwrap_or(&mut self.gpgx_lb);
                            let hit = std::mem::replace(&mut lb[(x + 32) as usize], true);
                            self.sprite_col |= hit;
                        }
                        if c == 0 || x < 0 || x >= w {
                            continue;
                        }
                        let slot = &mut out[x as usize];
                        if *slot & 15 == 0 {
                            *slot = bits | c;
                        } else {
                            self.sprite_col = true;
                        }
                    }
                }
            }
            if pixels >= max_pixels {
                self.spr_mask = pixels >= self.width as u32;
                return;
            }
        }
        self.spr_mask = false;
    }

    /// GPGX `render_bg_m5` before the sprites: the visible part of
    /// `linebuf[0]` and, with plane B finely scrolled, a strip from 16 + the
    /// scroll to the line end + the scroll are redrawn. In shadow/highlight
    /// mode the sprites go to a buffer cleared to the width + 64, returned.
    #[cfg(feature = "gpgx-parity")]
    fn gpgx_line_buffer(&mut self, line: u16) -> Option<[bool; 0x200]> {
        let w = self.width;
        let hs_off = match self.regs[11] & 3 {
            0 => 0,
            1 => (line as usize & 7) * 4,
            2 => (line as usize & !7) * 4,
            _ => line as usize * 4,
        };
        let hs_base = ((self.regs[13] as usize) & 0x3f) << 10;
        let shift = (self.word(hs_base + hs_off + 2) & 15) as usize;
        self.gpgx_lb[32..32 + w].fill(false);
        if shift != 0 {
            self.gpgx_lb[16 + shift..32].fill(false);
            self.gpgx_lb[32 + w..32 + w + shift].fill(false);
        }
        (self.regs[12] & 8 != 0).then_some([false; 0x200])
    }

    /// With the sprite limit off, draw what the hardware pass left out: the
    /// sprites past the pixel limit and past the per-line count, behind every
    /// sprite already drawn. Masking still applies; the status flags do not
    /// change. `masked` is the line-to-line mask state before the hardware pass.
    fn unlimited_sprites(&self, line: u16, im2: bool, masked: bool, out: &mut [u8; MAX_W]) {
        let slot = (line & 1) as usize;
        let rows = if im2 { 16 } else { 8 };
        let list = self.obj[slot][..self.obj_count[slot] as usize]
            .iter()
            .chain(&self.extra[slot][..self.extra_count[slot] as usize]);
        let (mut seen, mut cut) = (masked, false);
        for o in list {
            if o.xpos != 0 {
                seen = true;
            } else if seen {
                cut = true;
            }
            if cut {
                return;
            }
            let sx = o.xpos as i32 - 128;
            let cw = ((o.size >> 2) & 3) as u32 + 1;
            let ch = (o.size & 3) as u32 + 1;
            if sx + (cw * 8) as i32 <= 0 || sx >= self.width as i32 {
                continue;
            }
            let attr = o.attr;
            let mut ry = o.row as u32;
            if attr & 0x1000 != 0 {
                ry = ch * rows - 1 - ry;
            }
            let cy = ry / rows;
            let w = self.width as i32;
            for cx in 0..cw {
                let tcx = if attr & 0x800 != 0 { cw - 1 - cx } else { cx };
                let tile = (attr & 0x7ff).wrapping_add((tcx * ch + cy) as u16) & 0x7ff;
                let ent = (attr & 0xe000) | tile;
                let (mut row, bits) = self.cell_row(ent & !0x1800, ry % rows, im2);
                if attr & 0x800 != 0 {
                    row = reverse_nibbles(row);
                }
                let x0 = sx + (cx * 8) as i32;
                for px in 0..8 {
                    let x = x0 + px;
                    let c = (row >> (28 - 4 * px)) as u8 & 15;
                    if c != 0 && x >= 0 && x < w && out[x as usize] & 15 == 0 {
                        out[x as usize] = bits | c;
                    }
                }
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.vram[..]);
        w.u16s(&self.cram);
        w.u16s(&self.vsram);
        w.bytes(&self.regs);
        for b in [
            self.pending,
            self.fill_pending,
            self.vint_pending,
            self.hint_pending,
            self.vint_flag,
            self.sprite_ovf,
            self.sprite_col,
            self.odd,
        ] {
            w.bool(b);
        }
        w.u8(self.code);
        w.u16(self.addr);
        w.i32(self.hint_counter as i32);
        w.u16(self.line);
        w.bool(self.ext_pending);
        w.u32(self.hv_latch);
        w.u32(self.dma_len);
        w.bool(self.dma_copy);
        w.u16(self.dma_src);
        w.u16(self.fill_data);
        w.u32(self.dma_end);
        w.bool(self.dma_busy);
        w.bool(self.dma_mem);
        w.u32(self.mem_src);
        for f in self.fifo {
            w.u32(f);
        }
        w.u8(self.fifo_idx as u8);
        w.bool(self.fifo_byte);
        for d in self.fifo_data {
            w.u16(d);
        }
        w.bool(self.vblank_flag);
        w.u16(self.frame_active);
        w.bytes(&self.sat[..]);
        for (list, &n) in self.obj.iter().zip(&self.obj_count) {
            w.u8(n);
            for o in list {
                w.u16(o.attr);
                w.u16(o.xpos);
                w.u16(o.row);
                w.u8(o.size);
            }
        }
        w.bool(self.spr_mask);
        w.u16(self.addr_latch);
        w.bool(self.cached_write.is_some());
        w.u16(self.cached_write.unwrap_or(0));
        w.bool(self.interlaced);
        w.bool(self.im2);
    }

    pub fn load(&mut self, r: &mut StateReader) {
        self.load_legacy(r);
        self.addr_latch = r.u16() & 0xc000;
        let has_cached = r.bool();
        let cached = r.u16();
        self.cached_write = has_cached.then_some(cached);
        self.interlaced = r.bool();
        self.im2 = r.bool();
    }

    pub fn load_legacy(&mut self, r: &mut StateReader) {
        r.bytes_into(&mut self.vram[..]);
        r.u16s_into(&mut self.cram);
        r.u16s_into(&mut self.vsram);
        r.bytes_into(&mut self.regs);
        self.pending = r.bool();
        self.fill_pending = r.bool();
        self.vint_pending = r.bool();
        self.hint_pending = r.bool();
        self.vint_flag = r.bool();
        self.sprite_ovf = r.bool();
        self.sprite_col = r.bool();
        self.odd = r.bool();
        self.code = r.u8();
        self.addr = r.u16();
        self.addr_latch = self.addr & 0xc000;
        self.cached_write = None;
        self.hint_counter = r.i32() as i16;
        self.line = r.u16();
        if self.line >= self.total_lines() {
            r.bad = true;
            self.line = 0;
        }
        self.ext_pending = r.bool();
        self.hv_latch = r.u32() & 0x3ffff;
        self.dma_len = r.u32().min(0x10000);
        self.dma_copy = r.bool();
        self.dma_src = r.u16();
        self.fill_data = r.u16();
        self.dma_end = r.u32();
        self.dma_busy = r.bool();
        self.dma_mem = r.bool();
        self.mem_src = r.u32();
        for f in &mut self.fifo {
            *f = r.u32();
        }
        self.fifo_idx = (r.u8() & 3) as usize;
        self.fifo_byte = r.bool();
        for d in &mut self.fifo_data {
            *d = r.u16();
        }
        self.vblank_flag = r.bool();
        self.frame_active = r.u16();
        if !matches!(self.frame_active, 0 | 192 | 224 | 240) {
            r.bad = true;
            self.frame_active = self.active_lines();
        }
        r.bytes_into(&mut self.sat[..]);
        self.sprite_rows.mode = None;
        for (list, n) in self.obj.iter_mut().zip(&mut self.obj_count) {
            *n = r.u8().min(20);
            for o in list {
                o.attr = r.u16();
                o.xpos = r.u16() & 0x1ff;
                o.row = r.u16() & 0x3f;
                o.size = r.u8() & 15;
            }
        }
        self.spr_mask = r.bool();
        self.interlaced = self.regs[12] & 2 != 0;
        self.im2 = self.regs[12] & 6 == 6;
        // Sprites past the hardware limit are not saved: drop any parsed
        // before the load, so a loaded state draws the same as a replay.
        self.extra_count = [0; 2];
        self.last_px_line = u16::MAX;
        self.width = if self.h40() { 320 } else { 256 };
        self.height = if self.frame_active == 0 {
            self.active_lines() as usize
        } else {
            self.frame_active as usize
        };
    }
}

/// The eight 4-bit pixels of a cell row in reverse order (horizontal flip).
#[inline(always)]
fn reverse_nibbles(row: u32) -> u32 {
    let r = row.swap_bytes();
    (r & 0x0f0f_0f0f) << 4 | (r >> 4) & 0x0f0f_0f0f
}

/// Nibble `i` of `row` to byte `i`.
#[inline(always)]
fn spread(row: u32) -> u64 {
    let x = u64::from(row);
    let x = (x | x << 16) & 0x0000_ffff_0000_ffff;
    let x = (x | x << 8) & 0x00ff_00ff_00ff_00ff;
    (x | x << 4) & 0x0f0f_0f0f_0f0f_0f0f
}

/// Merge eight visible sprite pixels. Adding 15 sets bit 4 of each
/// nonzero nibble without carrying between bytes. Palette and priority
/// apply only to opaque pixels, and the first sprite wins a collision.
#[inline(always)]
fn merge_sprite(dst: &mut [u8; 8], row: u32, attr: u8) -> bool {
    const LOW: u64 = 0x0f0f_0f0f_0f0f_0f0f;
    const ONE: u64 = 0x0101_0101_0101_0101;
    let pixels = spread(row);
    let occupied = |x: u64| (((x & LOW) + LOW) >> 4) & ONE;
    let mask = occupied(pixels);
    let colors = pixels | (mask * u64::from(attr));
    let prev = u64::from_be_bytes(*dst);
    if prev == 0 {
        *dst = colors.to_be_bytes();
        return false;
    }
    let old = occupied(prev);
    *dst = (prev | (colors & !(old * 255))).to_be_bytes();
    mask & old != 0
}

/// Spread the eight nibbles into separate bytes. Transparent pixels may
/// carry palette bits: both compositors test just the low nibble for opacity,
/// and shadow/highlight needs the priority even on transparent pixels.
#[inline(always)]
fn put_cells(out: &mut [u8], row: u32, from: u32, attr: u8) {
    let pixels = (spread(row) | (u64::from(attr) * 0x0101_0101_0101_0101)).to_be_bytes();
    if out.len() == 8 {
        out.copy_from_slice(&pixels);
    } else {
        let first = from as usize;
        out.copy_from_slice(&pixels[first..first + out.len()]);
    }
}

/// The pixel shown of two layers, `front` drawn over `back` where their
/// priorities tie: an opaque high-priority pixel, then an opaque low one,
/// else none (0). Pixels are d6 priority, d5-d4 palette and d3-d0 colour,
/// 0 being transparent. Sprites over plane A over plane B is
/// `over(s, over(a, b))`.
const fn over(front: u8, back: u8) -> u8 {
    let front = if front & 15 == 0 { 0 } else { front };
    let back = if back & 15 == 0 { 0 } else { back };
    opaque_over(front, back)
}

// With transparent pixels already zeroed, an opaque low-priority
// colour is 1..63 and an opaque high-priority colour is 65..127.
const fn opaque_over(front: u8, back: u8) -> u8 {
    if front > (back & 0x40) { front } else { back }
}

/// Compose a normal-intensity line after sprite evaluation has set the
/// collision and masking flags. Both paths preserve the HBlank redraw tags.
#[cfg(target_arch = "arm")]
#[inline(always)]
fn compose_normal(
    frame: &mut [u32],
    tags: &mut [u8],
    lut: &[u32; 256],
    a: &[u8; MAX_W],
    b: &[u8; MAX_W],
    sprites: &[u8; MAX_W],
    empty: bool,
) {
    #[cfg(all(
        target_endian = "little",
        any(target_os = "linux", target_os = "android")
    ))]
    if crate::arm_neon::available() && tags.len().is_multiple_of(16) {
        // SAFETY: the CPU advertises NEON for this process.
        unsafe { crate::arm_neon::merge_md(tags, a, b, sprites) };
        crate::palette::expand(frame, tags, lut);
        return;
    }
    // Scalar cores benefit from a single pass and no second lookup
    // on rows with no sprites.
    if empty {
        for x in 0..tags.len() {
            let tag = priority_merge(a[x], b[x]) & 63;
            tags[x] = tag;
            frame[x] = lut[tag as usize];
        }
    } else {
        for x in 0..tags.len() {
            let tag = priority_tag(sprites[x], a[x], b[x]);
            tags[x] = tag;
            frame[x] = lut[tag as usize];
        }
    }
}

/// Each 7-bit layer pixel carries priority, palette and colour. The
/// result uses the same encoding, so both merges share one 16 KiB table.
#[cfg(any(target_arch = "arm", test))]
#[inline(always)]
fn priority_merge(a: u8, b: u8) -> u8 {
    static PRIORITY: [u8; 1 << 14] = {
        let mut table = [0; 1 << 14];
        let mut i = 0;
        while i < table.len() {
            table[i] = over((i >> 7) as u8, (i & 127) as u8);
            i += 1;
        }
        table
    };
    // Only seven bits identify a layer pixel. Mask the upper index
    // explicitly so scalar ARM does not branch on every table lookup.
    debug_assert!(a < 128 && b < 128);
    PRIORITY[usize::from(a & 127) << 7 | usize::from(b)]
}

#[cfg(any(target_arch = "arm", test))]
#[inline(always)]
fn priority_tag(sprite: u8, a: u8, b: u8) -> u8 {
    priority_merge(sprite, priority_merge(a, b)) & 63
}

/// Shadow/highlight has additional priority and intensity rules. Index by
/// the first pixel shifted left by 7 bits, or'd with the second.
struct LayerTables {
    sh_bg: [u8; 1 << 14],
    sh_merge: [u8; 1 << 15],
    sh_tag: [u8; 256],
}

fn layer_tables() -> &'static LayerTables {
    // Keep these pure lookup tables in read-only library pages. A frontend
    // may repeatedly load and unload the core in one process.
    static TABLES: LayerTables = {
        let mut t = LayerTables {
            sh_bg: [0; 1 << 14],
            sh_merge: [0; 1 << 15],
            sh_tag: [0; 256],
        };
        let mut i = 0;
        while i < 192 {
            let mode = [1u8, 0, 2][i >> 6];
            t.sh_tag[i] = (mode << 6) | (i & 63) as u8;
            i += 1;
        }
        i = 0;
        while i < t.sh_bg.len() {
            t.sh_bg[i] = sh_bg((i >> 7) as u8, (i & 0x7f) as u8);
            i += 1;
        }
        i = 0;
        while i < t.sh_merge.len() {
            t.sh_merge[i] = sh_merge((i >> 7) as u8, (i & 0x7f) as u8);
            i += 1;
        }
        t
    };
    &TABLES
}

#[inline(always)]
const fn sh_planes(a: u8, b: u8) -> u8 {
    (over(a, b) & 63) | ((a | b) & 0x40)
}

/// GPGX `make_lut_bg_ste`: the front plane pixel, with d7 set when either
/// plane pixel has priority (the background is then not shadowed).
const fn sh_bg(bx: u8, ax: u8) -> u8 {
    let (bf, bp, b) = (bx & 0x7f, bx & 0x40, bx & 15);
    let (af, ap, a) = (ax & 0x7f, ax & 0x40, ax & 15);
    let mut c = match (ap != 0, bp != 0) {
        (true, _) if a != 0 => af,
        (true, _) => bf,
        (false, true) if b != 0 => bf,
        (false, true) => af,
        _ if a != 0 => af,
        _ => bf,
    };
    c |= (ap | bp) << 1;
    if c & 15 == 0 { c & 0x80 } else { c }
}

/// GPGX `make_lut_bgobj_ste`: d5-d0 colour, d7-d6 intensity (0 shadow,
/// 1 normal, 2 highlight). Sprite colours 0x3e/0x3f highlight or shadow
/// what is under them; colour 14 of palettes 0-2 is never shadowed.
const fn sh_merge(bx: u8, sx: u8) -> u8 {
    let (bf, bp, b, bi) = (bx & 0x3f, bx & 0x40, bx & 15, (bx & 0x80) >> 1);
    let (sf, sp, s) = (sx & 0x3f, sx & 0x40, sx & 15);
    let c = if s != 0 && (sp != 0 || bp == 0 || b == 0) {
        match sf {
            0x3f => bf,
            0x3e => bf | if bx & 0x80 != 0 { 0x80 } else { 0x40 },
            0x0e | 0x1e | 0x2e => sf | 0x40,
            _ => sf | sp | bi,
        }
    } else {
        bf | bi
    };
    if c & 15 == 0 { c & 0xc0 } else { c }
}

#[cfg(test)]
mod sh_tests {
    use super::{layer_tables, over, priority_tag, sh_bg, sh_merge};

    #[test]
    fn empty_sprite_row_clears_both_counts_and_keeps_overflow() {
        let mut v = super::Vdp::new(false);
        v.obj_count = [3, 2];
        v.extra_count = [4, 5];
        v.sprite_ovf = true;
        v.parse_sprites(-1);
        assert_eq!(v.obj_count, [0, 2]);
        assert_eq!(v.extra_count, [0, 5]);
        assert!(v.sprite_ovf);
    }

    #[test]
    fn sprite_masks_match_the_link_walk_across_modes_and_writes() {
        let mut v = super::Vdp::new(false);
        v.width = 320;
        v.regs[12] = 1;
        v.regs[5] = 0x78;
        let base = v.sat_base();
        // Cycle through links 0, 1, 2, 1, 2, ... including link 64+
        // in the traversal. Repeated entries must count toward overflow.
        for (i, y, next) in [(0, 128u16, 1), (1, 131, 2), (2, 138, 1)] {
            let a = base + i * 8;
            let [hi, lo] = y.to_be_bytes();
            for (j, byte) in [hi, lo, 0x0b, next, 0x80, i as u8, 0, 157]
                .into_iter()
                .enumerate()
            {
                v.vram_write(a + j, byte);
            }
        }
        for trial in 0..24 {
            v.im2 = trial & 1 != 0;
            v.odd = trial & 2 != 0;
            v.regs[12] = u8::from(trial & 4 == 0);
            v.sprite_limit = trial & 8 != 0;
            v.width = if trial & 16 == 0 { 320 } else { 256 };
            let h40 = v.h40();
            let max = if h40 { 20 } else { 16 };
            for n in 0..=240usize {
                v.sprite_pixels = if n % 5 == 0 { 128 } else { 0 };
                if n % 33 == 0 {
                    let y = ((128 + n as u16) << v.im2 as u32) + 1;
                    for (j, byte) in y.to_be_bytes().into_iter().enumerate() {
                        v.vram_write(base + 8 + j, byte);
                    }
                }
                v.vram_write(base + 15, n as u8);
                v.sprite_ovf = false;
                v.parse_sprites(n as i32 - 1);
                let total = if v.sprite_pixels != 0 {
                    32
                } else if h40 {
                    80
                } else {
                    64
                };
                let mut expected = Vec::new();
                let mut link = 0usize;
                for _ in 0..total {
                    let e = link * 8;
                    let a = e & if h40 { 1023 } else { 511 };
                    let y = u16::from_be_bytes([v.sat[a], v.sat[a + 1]]);
                    let size = v.sat[a + 2] & 15;
                    let (l, y, rows) = if v.im2 {
                        (2 * (n + 128) + usize::from(v.odd), y & 1023, 16)
                    } else {
                        (n + 128, y & 511, 8)
                    };
                    let row = (l as u16).wrapping_sub(y);
                    if row < rows * u16::from((size & 3) + 1) {
                        expected.push((
                            v.word(base + e + 4),
                            v.word(base + e + 6) & 511,
                            row,
                            size,
                        ));
                    }
                    link = usize::from(v.sat[a + 3] & 127);
                    if link == 0 || link >= v.width / 4 {
                        break;
                    }
                }
                let slot = n & 1;
                assert_eq!(v.sprite_ovf, expected.len() > max);
                assert_eq!(v.obj_count[slot] as usize, expected.len().min(max));
                if v.sprite_limit {
                    expected.truncate(max);
                }
                let actual: Vec<_> = v.obj[slot][..v.obj_count[slot] as usize]
                    .iter()
                    .chain(&v.extra[slot][..v.extra_count[slot] as usize])
                    .map(|o| (o.attr, o.xpos, o.row, o.size))
                    .collect();
                assert_eq!(actual, expected, "trial {trial} row {n}");
            }
        }
    }

    #[test]
    fn packed_sprite_merge_matches_individual_pixels() {
        for incoming in 0..=255u32 {
            for front in 0..=255u32 {
                let mut row = 0;
                let mut expected = [0u8; 8];
                for (i, pixel) in expected.iter_mut().enumerate() {
                    if incoming & (1 << i) != 0 {
                        row |= (i as u32 + 8) << (28 - 4 * i);
                    }
                    if front & (1 << i) != 0 {
                        *pixel = 0x21 + i as u8;
                    }
                }
                let mut actual = expected;
                let hit = super::merge_sprite(&mut actual, row, 0x70);
                for (i, pixel) in expected.iter_mut().enumerate() {
                    if *pixel == 0 && incoming & (1 << i) != 0 {
                        *pixel = 0x78 + i as u8;
                    }
                }
                assert_eq!(actual, expected);
                assert_eq!(hit, incoming & front != 0);
            }
        }
    }

    #[test]
    fn cell_rows_and_clipped_edges_follow_nibble_order() {
        for attr in (0..128).step_by(16) {
            for row in [0, 0x0123_4567, 0x89ab_cdef, 0xfe10_7a08, u32::MAX] {
                let mut out = [0; 8];
                for first in 0..8 {
                    for n in 1..=8 - first {
                        super::put_cells(&mut out[..n], row, first as u32, attr);
                        for (i, &pixel) in out[..n].iter().enumerate() {
                            assert_eq!(pixel, attr | ((row >> (28 - 4 * (first + i))) & 15) as u8);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_arch = "arm")]
    #[test]
    fn normal_lines_match_every_plane_and_sprite_priority() {
        let lut = std::array::from_fn(|i| 0xff00_0000 | (i as u32 * 0x10307));
        let mut output = [0; super::MAX_W + 2];
        let mut tags = [255; super::MAX_W + 2];
        for w in [256, 320] {
            for offset in (0..128 * 128 * 128).step_by(w) {
                let a = std::array::from_fn(|i| ((offset + i) >> 7 & 127) as u8);
                let b = std::array::from_fn(|i| ((offset + i) >> 14 & 127) as u8);
                let sprites = std::array::from_fn(|i| ((offset + i) & 127) as u8);
                super::compose_normal(
                    &mut output[1..=w],
                    &mut tags[1..=w],
                    &lut,
                    &a,
                    &b,
                    &sprites,
                    false,
                );
                for i in 0..w {
                    let tag = over(sprites[i], over(a[i], b[i])) & 63;
                    assert_eq!(tags[i + 1], tag);
                    assert_eq!(output[i + 1], lut[tag as usize]);
                }
                assert_eq!((output[0], output[w + 1]), (0, 0));
                assert_eq!((tags[0], tags[w + 1]), (255, 255));
            }
        }
    }

    #[test]
    fn layer_tables_match_the_priority_order() {
        // Front to back: high-priority sprite, A, B, then the low ones.
        let chain = |s: u8, a: u8, b: u8| {
            let lit = |p: u8| p & 15 != 0;
            [
                (s, true),
                (a, true),
                (b, true),
                (s, false),
                (a, false),
                (b, false),
            ]
            .into_iter()
            .find(|&(p, high)| lit(p) && (p & 0x40 != 0) == high)
            .map_or(0, |(p, _)| p)
        };
        let t = layer_tables();
        for s in 0..0x80u8 {
            for a in 0..0x80u8 {
                for b in 0..0x80u8 {
                    let top = over(s, over(a, b));
                    assert_eq!(priority_tag(s, a, b), top & 63);
                    assert_eq!(top, chain(s, a, b), "s={s:02x} a={a:02x} b={b:02x}");
                }
                assert_eq!(super::priority_merge(s, a), over(s, a));
                let bg = sh_bg(s, a);
                let plain = super::sh_planes(a, s);
                assert_eq!(plain, sh_merge(bg, 0));
                assert_eq!(plain ^ 0x40, t.sh_tag[plain as usize]);
                assert_eq!(t.sh_bg[(s as usize) << 7 | a as usize], bg);
                for p in 0..0x80u8 {
                    assert_eq!(t.sh_merge[(bg as usize) << 7 | p as usize], sh_merge(bg, p));
                }
            }
        }
    }

    #[test]
    fn shadow_highlight_follows_gpgx() {
        let low = sh_bg(0x01, 0x02);
        assert_eq!(sh_merge(low, 0), 0x02, "low-priority planes are shadowed");
        assert_eq!(
            sh_merge(sh_bg(0x01, 0x42), 0),
            0x42,
            "a priority plane is normal"
        );
        assert_eq!(
            sh_merge(low, 0x3e),
            0x42,
            "highlight lifts a shadow to normal"
        );
        assert_eq!(
            sh_merge(sh_bg(0x41, 0x02), 0x7e),
            0x81,
            "and normal to highlight"
        );
        assert_eq!(
            sh_merge(sh_bg(0x41, 0x02), 0x3e),
            0x41,
            "a priority plane hides low sprites"
        );
        assert_eq!(sh_merge(sh_bg(0x41, 0x02), 0x7f), 0x01, "shadow operator");
        assert_eq!(sh_merge(low, 0x0e), 0x4e, "colour 14 is never shadowed");
        assert_eq!(
            sh_merge(low, 0x05),
            0x05,
            "low sprite over shadow is shadowed"
        );
    }
}

#[cfg(test)]
mod sprite_limit_tests {
    use super::*;

    /// 21 opaque 8x8 sprites side by side on line 0 in H40, where the
    /// hardware draws 20 per line. Returns the 21st sprite's pixel, the
    /// backdrop and the VDP.
    fn line_with_21_sprites(limit: bool) -> (u32, u32, Vdp) {
        let mut v = Vdp::new(false);
        v.regs[1] = 0x44;
        v.regs[12] = 0x81;
        v.regs[5] = 0x7c;
        v.width = 320;
        v.cram[1] = 0x0eee;
        v.sprite_limit = limit;
        v.vram[32..64].fill(0x11);
        let base = v.sat_base();
        for i in 0..21usize {
            let link = if i == 20 { 0 } else { i as u16 + 1 };
            let words = [0x0080, link, 0x0001, 128 + i as u16 * 8];
            for (k, w) in words.into_iter().enumerate() {
                v.vram_write(base + i * 8 + k * 2, (w >> 8) as u8);
                v.vram_write(base + i * 8 + k * 2 + 1, w as u8);
            }
        }
        v.parse_sprites(-1);
        v.render(0);
        (v.frame[20 * 8 + 4], v.frame[319], v)
    }

    #[test]
    fn lifting_the_limit_draws_more_sprites_but_keeps_the_flags() {
        let (pixel, backdrop, v) = line_with_21_sprites(true);
        assert_eq!(pixel, backdrop, "the hardware stops at 20 sprites");
        assert!(v.sprite_ovf && !v.sprite_col);
        assert_ne!(v.frame[19 * 8 + 4], backdrop, "the 20th is drawn");
        let (pixel, backdrop, v) = line_with_21_sprites(false);
        assert_ne!(pixel, backdrop, "the 21st sprite is drawn");
        assert!(v.sprite_ovf && !v.sprite_col, "flags as on hardware");
    }

    /// Line 0 with 21 sprites, the first two overlapping, drawn or skipped.
    /// Returns the VDP state and line 0 of the picture, which starts grey.
    fn colliding_line(skip: bool) -> (Vec<u8>, Vec<u32>, Vdp) {
        let mut v = Vdp::new(false);
        v.regs[1] = 0x44;
        v.regs[12] = 0x81;
        v.regs[5] = 0x7c;
        v.width = 320;
        v.frame_active = 224;
        v.cram[1] = 0x0eee;
        v.vram[32..64].fill(0x11);
        let base = v.sat_base();
        for i in 0..21usize {
            let link = if i == 20 { 0 } else { i as u16 + 1 };
            let x = 128 + i.saturating_sub(1) as u16 * 8;
            let words = [0x0080, link, 0x0001, x];
            for (k, w) in words.into_iter().enumerate() {
                v.vram_write(base + i * 8 + k * 2, (w >> 8) as u8);
                v.vram_write(base + i * 8 + k * 2 + 1, w as u8);
            }
        }
        v.parse_sprites(-1);
        v.frame.fill(0x808080);
        v.skip_render = skip;
        v.draw_line(0);
        let mut w = StateWriter::new();
        v.save(&mut w);
        (w.buf, v.frame[..MAX_W].to_vec(), v)
    }

    /// GPGX keeps sprite pixels drawn off the left edge in its line buffer's
    /// margin, so a sprite there collides with itself on the next line unless
    /// plane B's fine scroll redraws that strip (Madou Monogatari I).
    #[cfg(feature = "gpgx-parity")]
    #[test]
    fn off_screen_sprite_pixels_collide_with_earlier_lines_in_gpgx() {
        for (scroll, collides) in [(0, true), (4, false)] {
            let mut v = Vdp::new(false);
            v.regs[1] = 0x44;
            v.regs[12] = 0x81;
            v.regs[5] = 0x7c;
            v.regs[13] = 0x3c;
            v.width = 320;
            v.frame_active = 224;
            v.vram[32..96].fill(0x11);
            v.vram_write(0xf003, scroll);
            // One 8x16 sprite, 4 pixels off the left edge.
            let base = v.sat_base();
            for (k, w) in [0x0080u16, 0x0100, 0x0001, 124].into_iter().enumerate() {
                v.vram_write(base + k * 2, (w >> 8) as u8);
                v.vram_write(base + k * 2 + 1, w as u8);
            }
            v.parse_sprites(-1);
            v.draw_line(0);
            assert!(!v.sprite_col, "a lone sprite");
            v.draw_line(1);
            assert_eq!(v.sprite_col, collides, "plane B fine scroll {scroll}");
        }
    }

    #[test]
    fn a_skipped_line_keeps_the_sprite_state_and_draws_nothing() {
        let (drawn, picture, v) = colliding_line(false);
        assert!(
            v.sprite_col && v.sprite_ovf,
            "the line collides and overflows"
        );
        assert_ne!(picture[4], 0x808080, "drawn");
        let (skipped, untouched, _) = colliding_line(true);
        assert_eq!(
            skipped, drawn,
            "the same flags, masking and next-line sprites"
        );
        assert!(untouched.iter().all(|&p| p == 0x808080), "nothing drawn");
    }
}

#[cfg(test)]
mod cell_tests {
    use super::*;

    fn xorshift(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    /// A display-enabled H40 VDP with random VRAM, so the planes show every
    /// palette, priority and flip.
    fn noisy_vdp(seed: &mut u32) -> Vdp {
        let mut v = Vdp::new(false);
        v.regs[1] = 0x44;
        v.regs[12] = 0x81;
        v.width = 320;
        for b in v.vram.iter_mut() {
            *b = xorshift(seed) as u8;
        }
        for c in v.cram.iter_mut() {
            *c = xorshift(seed) as u16 & 0xeee;
        }
        v
    }

    #[test]
    fn column_pairs_match_individual_scrolled_pixels() {
        let mut seed = 0x7e19_7a11;
        let mut v = noisy_vdp(&mut seed);
        v.regs[2] = 0x38;
        v.regs[4] = 6;
        v.regs[11] = 4;
        v.regs[13] = 0x28;
        for width in [256, 320] {
            v.width = width;
            v.regs[12] = u8::from(width == 320);
            for im2 in [false, true] {
                let rows = if im2 { 16 } else { 8 };
                for mode in 0..16 {
                    v.regs[16] = mode & 3 | (mode >> 2) << 4;
                    let (cells, shift, hmask) = v.plane_layout(im2);
                    for fine in 0..16 {
                        let hs = xorshift(&mut seed) & 0x3f0 | fine;
                        let y = xorshift(&mut seed) % 224;
                        let line = if im2 { 2 * y + 1 } else { y };
                        for vs in &mut v.vsram {
                            *vs = xorshift(&mut seed) as u16;
                        }
                        for (which, base) in [(0, 0xe000), (1, 0xc000)] {
                            let a = 0xa000 + which * 2;
                            v.vram[a..a + 2].copy_from_slice(&(hs as u16).to_be_bytes());
                            v.background.begin(&v.vram[..], 512);
                            let mut out = [0; MAX_W];
                            v.plane(which, y, line, im2, &mut out);
                            let mut cached = [0; MAX_W];
                            v.plane(which, y, line, im2, &mut cached);
                            assert_eq!(out, cached);
                            v.background.end();
                            for (x, &pixel) in out[..width].iter().enumerate() {
                                let x = x as u32;
                                let vs = if x < fine {
                                    if width == 320 {
                                        v.vsram[38] & v.vsram[39]
                                    } else {
                                        0
                                    }
                                } else {
                                    v.vsram[2 * ((x - fine) / 16) as usize + which]
                                };
                                let px = x.wrapping_sub(hs) % (cells * 8);
                                let py = (line + u32::from(vs)) & hmask;
                                let name = base + (((py / rows) << shift) & 0x1fc0) + 2 * (px / 8);
                                let entry = v.word(name as usize);
                                let (row, attr) = v.cell_row(entry, py % rows, im2);
                                let colour = (row >> (28 - 4 * (px % 8))) as u8 & 15;
                                assert_eq!(
                                    pixel,
                                    attr | colour,
                                    "{width} {im2} {mode} {fine} {which} {x}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn column_cache_rechecks_scroll_and_names_during_redraws() {
        let mut v = noisy_vdp(&mut 0x2987_25fa);
        v.regs[2] = 0x38;
        v.regs[11] = 4;
        v.regs[13] = 0x28;
        v.vram[0xa000..0xa002].copy_from_slice(&13u16.to_be_bytes());
        v.vram[0xe000..0xe800].fill(0);
        v.vram[..32].fill(0x11);
        v.vram[4..8].fill(0x22);
        v.vram[32..64].fill(0x33);
        let draw = |v: &mut Vdp| {
            let mut out = [0; MAX_W];
            v.plane(0, 0, 0, false, &mut out);
            out
        };
        v.background.begin(&v.vram[..], 512);
        assert_eq!(draw(&mut v)[45], 1);
        v.vsram[4] = 1;
        assert_eq!(draw(&mut v)[45], 2);
        v.vsram[38] = 1;
        v.vsram[39] = 1;
        assert_eq!(draw(&mut v)[0], 2);
        v.regs[11] = 0;
        assert_eq!(draw(&mut v)[45], 1);
        v.regs[11] = 4;
        assert_eq!(draw(&mut v)[45], 2);
        v.vram_write(0xe009, 1);
        assert_eq!(draw(&mut v)[45], 3);
        v.vram_write(36, 0x44);
        assert_eq!(draw(&mut v)[45], 4);
        // Restore the original name before the next snapshot. An
        // uncacheable redraw must not replace the old scroll table.
        v.vsram[4] = 0;
        assert_eq!(draw(&mut v)[45], 3);
        v.vram_write(0xe009, 0);
        v.background.end();
        v.background.begin(&v.vram[..], 512);
        assert_eq!(draw(&mut v)[45], 1);
        v.background.end();
        v.vram[0] = 0x55;
        v.background.begin(&v.vram[..], 512);
        assert_eq!(draw(&mut v)[45], 5);
        v.background.end();
    }

    #[test]
    fn plane_cache_tracks_fine_scroll_flips_pattern_writes_and_direct_vram_edits() {
        let mut seed = 0x9e37_79b9;
        let mut v = noisy_vdp(&mut seed);
        v.regs[2] = 0x38;
        v.regs[4] = 0x06;
        v.regs[13] = 0x28;
        for im2 in [false, true] {
            for mode in [0, 1, 2, 3] {
                v.regs[16] = mode;
                v.im2 = im2;
                for step in 0..16 {
                    // Direct edits before the snapshot, including both
                    // scroll words and an entire pattern row.
                    v.vram[0xa000..0xa004].copy_from_slice(&[0, step, 0, step]);
                    v.vram[0xe000..0xe100].fill(0);
                    v.vram[..4].fill(step.wrapping_mul(17));
                    v.background.begin(&v.vram[..], 512);
                    for n in 0..3 {
                        if n == 2 {
                            // Active-display changes to both a name and a
                            // referenced pattern in the other plane.
                            v.vram_write(0xe001, 1);
                            v.vram_write(0, 0xa5);
                            v.vram_write(if im2 { 64 } else { 32 }, 0x5a);
                        }
                        for y in [0, 1, 17, 223] {
                            v.render(y);
                            let mut fresh = v.clone();
                            fresh.render(y);
                            assert_eq!(v.last_px, fresh.last_px);
                            let start = y as usize * MAX_W;
                            assert_eq!(
                                v.frame[start..start + 320],
                                fresh.frame[start..start + 320]
                            );
                        }
                    }
                    v.background.end();
                }
            }
        }
    }

    #[test]
    fn whole_cells_draw_what_cell_rows_draw() {
        let mut seed = 0x1234_5678;
        let v = noisy_vdp(&mut seed);
        for entry in (0..=u16::MAX).step_by(7) {
            for im2 in [false, true] {
                for ty in 0..if im2 { 16 } else { 8 } {
                    let (row, attr) = v.cell_row(entry, ty, im2);
                    let mut want = [0; 8];
                    put_cells(&mut want, row, 0, attr);
                    assert_eq!(
                        v.cell_pixels(entry, ty, im2),
                        want,
                        "{entry:04x} {ty} {im2}"
                    );
                }
            }
        }
    }

    #[cfg(all(feature = "libretro", not(target_arch = "arm")))]
    #[test]
    fn direct_rgb565_matches_cram_writes_and_hblank_intensity_changes() {
        let mut seed = 0x7e19_7a11;
        let mut rgb = noisy_vdp(&mut seed);
        let mut native = rgb.clone();
        native.direct = vec![0; MAX_W * 240];
        for width in [256, 320] {
            for v in [&mut rgb, &mut native] {
                v.width = width;
                v.regs[12] = u8::from(width == 320);
                v.begin_line(224, true);
                v.background.begin(&v.vram[..], 512);
            }
            for line in 0..64 {
                let color = xorshift(&mut seed) as u16;
                for remap in [false, true] {
                    for v in [&mut rgb, &mut native] {
                        v.regs[7] = (line & 63) as u8;
                        if remap {
                            v.regs[12] ^= 8;
                            v.code = 3;
                            v.addr = line * 2;
                            v.store(color);
                            v.remap_line_pixels(line);
                        } else {
                            if line % 3 == 0 {
                                v.regs[0] ^= 0x24;
                            }
                            v.render(line);
                        }
                    }
                    let start = line as usize * MAX_W;
                    let row = start..start + width;
                    assert_eq!(native.last_px, rgb.last_px);
                    assert!(
                        native.direct[row.clone()]
                            .iter()
                            .zip(&rgb.frame[row])
                            .all(|(&actual, &p)| actual == crate::palette::rgb565(p)),
                        "line {line} width {width} remap {remap}"
                    );
                }
            }
            rgb.background.end();
            native.background.end();
        }
    }

    #[test]
    fn scheduled_colours_follow_port_writes_and_direct_frame_edits() {
        let mut seed = 0x9e37_79b9;
        let mut v = noisy_vdp(&mut seed);
        for frame in 0..8 {
            // The caller may set CRAM without going through the ports.
            v.cram.fill(if frame & 1 == 0 { 0xeee } else { 0 });
            v.begin_line(224, true);
            v.background.begin(&v.vram[..], 512);
            for line in 0..64 {
                if line % 3 == 1 {
                    v.code = 3;
                    v.addr = (xorshift(&mut seed) & 126) as u16;
                    v.store(xorshift(&mut seed) as u16);
                }
                if line % 7 == 2 {
                    v.regs[0] ^= 4;
                }
                if line % 11 == 3 {
                    v.regs[12] ^= 8;
                }
                v.render(line);
                let mut fresh = v.clone();
                fresh.colors_blocks = 0;
                fresh.render(line);
                let row = line as usize * MAX_W;
                assert_eq!(v.frame[row..row + 320], fresh.frame[row..row + 320]);
                assert_eq!(v.sh_colors, fresh.sh_colors);
                assert_eq!(v.lut, fresh.lut);
            }
            v.background.end();
        }
    }

    #[test]
    fn the_colour_cache_follows_cram_its_mask_and_shadow_highlight() {
        let mut seed = 0x9e37_79b9;
        let mut v = noisy_vdp(&mut seed);
        for step in 0..400 {
            let r = xorshift(&mut seed);
            match r % 5 {
                0 => v.cram[(r >> 8) as usize & 63] = (r >> 16) as u16 & 0xeee,
                1 => v.regs[0] ^= 4,
                2 => v.regs[12] ^= 8,
                3 => v.regs[7] = (r >> 8) as u8 & 0x3f,
                _ => {
                    for c in v.cram.iter_mut() {
                        *c = xorshift(&mut seed) as u16 & 0xeee;
                    }
                }
            }
            let line = (r >> 24) as u16 % 224;
            v.render(line);
            let mut fresh = v.clone();
            fresh.colors_blocks = 0;
            fresh.render(line);
            let row = line as usize * MAX_W;
            assert_eq!(
                v.frame[row..row + 320],
                fresh.frame[row..row + 320],
                "step {step}"
            );
            assert_eq!(v.last_px, fresh.last_px, "step {step}");
            // Redraw tags use the raw palette, including R7 for all
            // three backdrop intensities, without the cached colour tables.
            fresh.remap_line_pixels(line);
            assert_eq!(
                v.frame[row..row + v.width],
                fresh.frame[row..row + v.width],
                "remap {step}"
            );
        }
    }
}
