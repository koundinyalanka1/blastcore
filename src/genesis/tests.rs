use super::io::button;
use super::*;

const SMOKE: &[u8] = include_bytes!("../../tests/roms/genesis_smoke.bin");
const PICO: &[u8] = include_bytes!("../../tests/roms/pico_smoke.bin");

fn ram_word(g: &Genesis, a: usize) -> u16 {
    (g.hw.ram[a + 1] as u16) << 8 | g.hw.ram[a] as u16
}

#[test]
fn genesis_smoke_rom_renders_counts_vblanks_and_runs_z80() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    assert!(!g.pal());
    for _ in 0..10 {
        g.run_frame();
    }
    let vblanks = ram_word(&g, 0);
    assert!((8..=10).contains(&vblanks), "vblanks {vblanks}");
    assert_eq!((g.hw.vdp.width, g.hw.vdp.height), (320, 224));
    let px = |x: usize, y: usize| g.hw.vdp.frame[y * vdp::MAX_W + x];
    assert_eq!(px(0, 0), 0xffff_0000, "tile 1 = red");
    assert_eq!(px(8, 0), 0xff00_ff00, "tile 2 (DMA) = green");
    assert_eq!(px(16, 64), 0xff00_00ff, "sprite = blue");
    assert_eq!(px(100, 100), 0xff00_0000, "background");
    assert_eq!(g.hw.zram[0x1000], 0x5a);
    assert_ne!(g.hw.zram[0x1001], 0, "Z80 loop is running");
    assert!(g.audio.iter().any(|&s| s != 0), "PSG tone audible");
    let per_frame = g.audio.len() / 2 / 10;
    assert!(
        (885..=895).contains(&per_frame),
        "{per_frame} samples/frame"
    );
}

#[test]
fn genesis_pad_reaches_game_ram() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.run_frame();
    g.hw.io.buttons[0] = button::START | button::RIGHT;
    g.run_frame();
    g.run_frame();
    let th1 = g.hw.ram[0x3 ^ 1];
    let th0 = g.hw.ram[0x2 ^ 1];
    assert_eq!(th1 & 0x3f, 0x37, "RIGHT pressed with TH=1");
    assert_eq!(th0 & 0x3f, 0x13, "START with TH=0");
}

#[test]
fn genesis_state_round_trip_is_deterministic() {
    let mut a = Genesis::new(SMOKE, None).unwrap();
    for _ in 0..3 {
        a.run_frame();
    }
    let snap = a.save_state();
    let mut b = Genesis::new(SMOKE, None).unwrap();
    let (ram, sram) = (b.hw.ram.as_ptr(), b.hw.cart.sram.as_ptr());
    assert!(b.load_state(&snap));
    assert_eq!((ram, sram), (b.hw.ram.as_ptr(), b.hw.cart.sram.as_ptr()));
    assert!(!b.load_state(&snap[..snap.len() - 1]));
    a.audio.clear();
    b.audio.clear();
    for _ in 0..3 {
        a.run_frame();
        b.run_frame();
    }
    assert_eq!(a.hw.vdp.frame, b.hw.vdp.frame);
    assert_eq!(a.audio, b.audio);
    assert_eq!(a.hw.ram, b.hw.ram);
    assert_eq!(a.save_state(), b.save_state());
}

/// The header region field picks the console region as GPGX does.
#[test]
fn header_region_follows_gpgx() {
    let region = |field: &[u8; 4]| {
        let mut rom = SMOKE.to_vec();
        rom[0x1f0..0x1f4].copy_from_slice(field);
        let g = Genesis::new(&rom, None).unwrap();
        match (g.hw.io.export, g.pal()) {
            (true, false) => "USA",
            (false, false) => "Japan",
            (true, true) => "Europe",
            (false, true) => "Japan PAL",
        }
    };
    for (field, want) in [
        (b"JUE ", "USA"),
        (b"J   ", "Japan"),
        (b"E   ", "Europe"),
        (b"jue ", "USA"),
        (b"K   ", "Japan"),
        // Whole names: EUR would otherwise also list U.
        (b"EUR ", "Europe"),
        (b"Eur ", "Europe"),
        (b"jap ", "Japan"),
        // Hex digit and raw masks.
        (b"4   ", "USA"),
        (b"8   ", "Europe"),
        (b"2   ", "Japan PAL"),
        (b"\x08\0\0\0", "Europe"),
        (b"\x88   ", "Europe"),
        // Letters and digits mix: D (13) adds USA (Pong RAM's "EDITION").
        (b"EDIT", "USA"),
        // The fourth character counts too.
        (b"   J", "Japan"),
        (b"    ", "USA"),
    ] {
        assert_eq!(
            region(field),
            want,
            "{:?}",
            field.escape_ascii().to_string()
        );
    }
}

#[test]
fn pico_registers_pen_buttons_pages_and_state() {
    let mut g = Genesis::new(PICO, None).unwrap();
    assert!(g.hw.pico.is_some());
    assert!(Genesis::new(SMOKE, None).unwrap().hw.pico.is_none());
    let byte = |g: &Genesis, a: usize| g.hw.ram[a ^ 1];
    for _ in 0..30 {
        g.run_frame();
    }
    assert!((28..=30).contains(&ram_word(&g, 0)), "{}", ram_word(&g, 0));
    assert_eq!(byte(&g, 2), 0x40, "USA NTSC version");
    assert_eq!(byte(&g, 3), 0xff, "no buttons");
    assert_eq!((ram_word(&g, 4), ram_word(&g, 6)), (0x3c, 0x1fc));
    assert_eq!((byte(&g, 8), byte(&g, 9)), (0, 0x80));
    assert_eq!(g.hw.vdp.frame[0] & 0xffff, 0, "red backdrop");
    assert_ne!(g.hw.vdp.frame[0], 0);

    g.hw.io.buttons[0] = button::B | button::START | button::Z;
    if let Some(p) = &mut g.hw.pico {
        (p.pen_x, p.pen_y) = (0x100, 0x280);
    }
    g.run_frame();
    g.run_frame();
    assert_eq!(byte(&g, 3), !0x90u8, "red button and pen");
    assert_eq!((ram_word(&g, 4), ram_word(&g, 6)), (0x100, 0x280));
    assert_eq!(byte(&g, 8), 1, "page turns once per press");
    let state = g.save_state();
    g.hw.io.buttons[0] = button::X;
    g.run_frame();
    assert_eq!(g.hw.pico.unwrap().page, 0);
    assert!(g.load_state(&state));
    assert_eq!(g.hw.pico.unwrap().page, 1);
}

#[test]
fn menacer_spot_latches_hv_counter_and_raises_level_2() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hw.io.set_gun(Gun::Menacer);
    g.hw.io.write(5, 0x80);
    g.hw.io.gun_xy[0] = (100, 50);
    let v = &mut g.hw.vdp;
    (v.regs[0], v.regs[1], v.regs[11], v.regs[12]) = (0x16, 0x64, 0x08, 0x81);
    v.hv_latch = 0;
    g.gun_line(49);
    assert_eq!((g.hw.vdp.hv_latch, g.hw.vdp.ipl()), (0, 0));
    g.gun_line(50);
    // x = 100 * 289 / 320 = 90; H40 index 90 / 2 + 64 = 109.
    assert_eq!(g.hw.vdp.hv_latch, 0x10000 | 50 << 8 | 109);
    assert_eq!((g.hw.vdp.hv_counter(0), g.hw.vdp.ipl()), (0x326d, 2));
    g.hw.vdp.ack(2);
    g.gun_line(51);
    assert_eq!(
        (g.hw.vdp.hv_latch & 0xffff, g.hw.vdp.ipl()),
        (0x326d, 0),
        "latch held"
    );
    g.hw.vdp.write_ctrl(0x8014, 0);
    assert_eq!(g.hw.vdp.hv_latch, 0, "clearing R0 bit 1 releases the latch");
    g.gun_line(50);
    assert_eq!(g.hw.vdp.hv_latch >> 16, 2, "forced latch without R0 bit 1");
    g.gun_line(51);
    assert_eq!(g.hw.vdp.hv_latch, 0, "forced latch frees on other lines");
    let s = g.save_state();
    let mut h = Genesis::new(SMOKE, None).unwrap();
    assert!(h.load_state(&s));
}

#[test]
fn vdp_irq_ack_and_reset_follow_gpgx() {
    let mut v = vdp::Vdp::new(false);
    assert_eq!(
        v.regs[10], 0xff,
        "no line interrupt before the game sets R10"
    );
    (v.regs[0], v.regs[1]) = (0x10, 0x20);
    (v.vint_pending, v.hint_pending) = (true, true);
    v.ack(4);
    assert_eq!((v.vint_pending, v.hint_pending, v.ipl()), (false, true, 4));
    v.ack(4);
    assert_eq!(v.ipl(), 0);
}

#[test]
fn v_counter_wraps_per_mode() {
    let mut v = vdp::Vdp::new(false);
    v.hv_latch = 0;
    v.line = 229;
    v.regs[1] = 0x04;
    assert_eq!(v.hv_counter(0) >> 8, 0xe5, "mode 5 counts on to $EA");
    v.regs[1] = 0;
    assert_eq!(v.hv_counter(0) >> 8, 0xdf, "mode 4 wraps after $DA");
}

#[test]
fn cram_write_early_in_line_redraws_it() {
    let mut v = vdp::Vdp::new(false);
    v.regs[1] = 0x44;
    v.start_line(224, true);
    v.start_line(261, false);
    v.start_line(5, false);
    let row = |v: &vdp::Vdp| v.frame[5 * vdp::MAX_W];
    let before = row(&v);
    v.write_ctrl(0xc000, 0);
    v.write_ctrl(0x0000, 0);
    v.write_data(0x0e0e, 2000, true);
    assert_eq!(row(&v), before, "late in the line the change waits");
    v.write_ctrl(0xc000, 0);
    v.write_ctrl(0x0000, 0);
    v.write_data(0x00e0, 100, true);
    assert_ne!(row(&v), before, "within HBlank GPGX redraws the line");
}

#[test]
fn vsram_write_early_in_line_redraws_it_with_2_cell_scroll() {
    let mut v = vdp::Vdp::new(false);
    v.regs[1] = 0x44;
    v.regs[2] = 0x30; // plane A at $C000
    v.regs[4] = 0x07; // plane B at $E000
    v.regs[5] = 0x7c; // sprites at $F800
    v.regs[11] = 0x04; // 2-cell vertical scroll
    v.regs[12] = 0x81;
    v.regs[13] = 0x3c; // HScroll table at $F000 (not overlapping tile 0 at $0000)
    v.regs[15] = 2;
    // Every name entry is tile 0, whose only opaque row is row 0 (colour 1).
    v.write_ctrl(0x4000, 0);
    v.write_ctrl(0x0000, 0);
    v.write_data(0x1111, 0, false);
    v.write_data(0x1111, 0, false);
    v.write_ctrl(0xc002, 0);
    v.write_ctrl(0x0000, 0);
    v.write_data(0x0eee, 0, false);
    v.start_line(224, true);
    v.start_line(261, false);
    for l in 0..=5 {
        v.start_line(l, false);
    }
    let px = |v: &vdp::Vdp| v.frame[5 * vdp::MAX_W];
    let backdrop = px(&v);
    // Plane A column 0 scrolled by 3 shows tile row 0 on line 5.
    let scroll = |v: &mut vdp::Vdp, y: u16, cycle: u32| {
        v.write_ctrl(0x4000, 0);
        v.write_ctrl(0x0010, 0);
        v.write_data(y, cycle, true);
    };
    scroll(&mut v, 3, 2000);
    assert_eq!(px(&v), backdrop, "late in the line the change waits");
    scroll(&mut v, 3, 100);
    assert_ne!(px(&v), backdrop, "within HBlank GPGX redraws the line");
    v.regs[11] = 0;
    scroll(&mut v, 0, 100);
    assert_ne!(px(&v), backdrop, "full-screen scroll is not redrawn");
}

/// As in GPGX, a line is drawn after the 68000-memory DMA chunk that runs at
/// its start, so the chunk's data already shows on that line.
#[test]
fn memory_dma_chunk_shows_on_its_own_line() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.cpu.halted = true;
    // Distinct consecutive colours in work RAM, stored in GPGX byte order.
    for k in 0..0x8000usize {
        let c = ((k & 7) << 1 | (k >> 3 & 7) << 5 | (k >> 6 & 7) << 9) as u16;
        g.hw.ram[k * 2] = c as u8;
        g.hw.ram[k * 2 + 1] = (c >> 8) as u8;
    }
    let v = &mut g.hw.vdp;
    // Display and DMA on, H40, no interrupts, no address increment.
    for r in [0x8004, 0x8154, 0x8c81, 0x8f00, 0x8700] {
        v.write_ctrl(r, 0);
    }
    // 65,535 words from $FF0000 to CRAM colour 0, the backdrop. It runs past
    // the end of the frame.
    for r in [0x93ff, 0x94ff, 0x9500, 0x9680, 0x977f] {
        v.write_ctrl(r, 0);
    }
    v.write_ctrl(0xc000, 0);
    v.write_ctrl(0x0080, 0);
    g.run_frame();
    let c = g.hw.vdp.cram[0] as u32;
    let f = |v: u32| v * 255 / 7;
    let backdrop = 0xff00_0000 | f(c >> 1 & 7) << 16 | f(c >> 5 & 7) << 8 | f(c >> 9 & 7);
    let last = (g.hw.vdp.height - 1) * vdp::MAX_W;
    assert_eq!(g.hw.vdp.height, 224);
    assert_eq!(
        g.hw.vdp.frame[last], backdrop,
        "the last line shows the colour its DMA chunk wrote"
    );
    assert_ne!(g.hw.vdp.frame[last - vdp::MAX_W], backdrop);
}

/// A display-on H40 VDP with an 8x8 sprite at x = 0 on lines 10-17.
fn sprite_vdp() -> vdp::Vdp {
    let mut v = vdp::Vdp::new(false);
    v.regs[1] = 0x44;
    v.regs[5] = 0x7c;
    v.regs[12] = 0x81;
    v.regs[15] = 2;
    let words = |v: &mut vdp::Vdp, cmd: [u16; 2], data: &[u16]| {
        v.write_ctrl(cmd[0], 0);
        v.write_ctrl(cmd[1], 0);
        for &d in data {
            v.write_data(d, 0, false);
        }
    };
    words(&mut v, [0x7800, 3], &[128 + 10, 0, 1, 128]);
    words(&mut v, [0x4020, 0], &[0x1111; 16]);
    words(&mut v, [0xc002, 0], &[0x0eee]);
    v
}

#[test]
fn sprite_y_comes_from_the_internal_table_copy() {
    let mut v = sprite_vdp();
    // Y lives in the internal copy, so a change the copy did not see is ignored.
    v.vram[0xf801] = 0;
    v.start_line(224, true);
    v.start_line(261, false);
    for l in 0..20 {
        v.start_line(l, false);
    }
    let px = |l: usize| v.frame[l * vdp::MAX_W];
    assert_eq!(px(9), px(18));
    assert_ne!(px(10), px(9), "sprite on lines 10-17");
    assert_eq!(px(10), px(17));
}

#[test]
fn display_switch_redraws_within_hblank_and_blanks_after() {
    let mut v = sprite_vdp();
    v.start_line(224, true);
    v.start_line(261, false);
    for l in 0..=10 {
        v.start_line(l, false);
    }
    // Off at pixel 100: the sprite at x = 0 was already drawn.
    v.write_ctrl(0x8104, 860 + 84 * 8);
    v.start_line(11, false);
    // On within HBlank: the line is drawn again.
    v.write_ctrl(0x8144, 500);
    v.start_line(12, false);
    // Off within HBlank: the line is blanked.
    v.write_ctrl(0x8104, 500);
    let px = |l: usize| v.frame[l * vdp::MAX_W];
    assert_ne!(px(10), px(9));
    assert_eq!(px(11), px(10));
    assert_eq!(px(12), px(9));
}

#[test]
fn audio_mix_has_gpgx_levels_and_no_dc() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hp.bypass = true;
    g.hw.psg.write(0x8f);
    g.hw.psg.write(0x3f); // tone 0 at the lowest pitch
    g.hw.psg.write(0x90); // full volume
    g.audio.clear();
    g.mix_audio(YM_DIV * 4000);
    let left = |g: &Genesis| g.audio.iter().step_by(2).copied().collect::<Vec<_>>();
    // Six silent FM channels rest at +4 DAC steps of 32 each; the PSG channel
    // swings 4,200 above them (GPGX's levels). Band-limiting adds brief edge
    // ringing, so check the settled half-wave plateaus (25th / 75th percentiles).
    let mut l = left(&g);
    l.sort_unstable();
    let (lo, hi) = (l[l.len() / 4], l[l.len() * 3 / 4]);
    assert_eq!((lo, hi), (24 * 32, 24 * 32 + 4200));
    // The output stage removes the offset.
    g.hp.bypass = false;
    g.audio.clear();
    g.mix_audio(YM_DIV * 40_000);
    let tail: Vec<i64> = left(&g)[30_000..].iter().map(|&s| s as i64).collect();
    let mean = tail.iter().sum::<i64>() / tail.len() as i64;
    assert!(mean.abs() < 50, "mean {mean}");
}

#[test]
fn states_round_trip_and_reject_trailing_bytes() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    for _ in 0..3 {
        g.run_frame();
    }
    let mut state = g.save_state();
    let mut h = Genesis::new(SMOKE, None).unwrap();
    assert!(h.load_state(&state));
    assert_eq!(h.hw.ram, g.hw.ram);
    state.push(0);
    assert!(!h.load_state(&state));
}

#[test]
fn sound_chips_run_to_each_access() {
    // A DAC stream written twice a line keeps both values, and a YM2612
    // write takes effect at the sample that starts at or after it.
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hp.bypass = true;
    g.hw.snd = SoundClock::new();
    g.audio.clear();
    let ym = |g: &mut Genesis, t: u32, reg: u8, v: u8| {
        g.hw.line_cycle = t;
        g.hw.z80_area_write(0xa0_4000, reg, false);
        g.hw.z80_area_write(0xa0_4001, v, false);
    };
    ym(&mut g, 0, 0x2b, 0x80); // DAC on
    ym(&mut g, 0, 0x2a, 0xff);
    ym(&mut g, 2 * YM_DIV + 5, 0x2a, 0x00); // during sample 2: from sample 3
    ym(&mut g, 4 * YM_DIV, 0x2a, 0xff); // at sample 4's start: from sample 4
    let delay = crate::chips::blip::DELAY as u32;
    g.mix_audio((delay + 6) * YM_DIV);
    let left: Vec<i16> = g.audio.iter().step_by(2).copied().collect();
    // 9-bit DAC unit plus the ladder offset, five silent channels at +4 each.
    let hi = 32 * (((127 * 64) >> 5) + 4) + 20 * 32;
    let lo = 32 * (((-128 * 64) >> 5) - 3) + 20 * 32;
    assert_eq!(
        &left[delay as usize..delay as usize + 6],
        [hi, hi, hi, lo, hi, hi]
    );
    // A PSG write from the 68000 first runs the PSG ticks before it.
    g.hw.line_cycle = (delay + 8) * YM_DIV;
    g.hw.vdp_write(0xc0_0011, 0x9f, true, false);
    assert!(((delay + 8) * YM_DIV..(delay + 8) * YM_DIV + PSG_DIV).contains(&g.hw.snd.psg_next));
}

#[test]
fn region_overrides_and_sram_write_protect_follow_gpgx() {
    let mut rom = vec![0u8; 0x4000];
    rom[0x1f0..0x1f4].copy_from_slice(b"JUE ");
    // Alisia Dragoon (E): product T-45033 and checksum 0x0F81 -> forced Europe PAL.
    rom[0x180..0x18b].copy_from_slice(b"GM T-45033 ");
    rom[0x18e..0x190].copy_from_slice(&0x0f81u16.to_be_bytes());
    let g = Genesis::new(&rom, None).unwrap();
    assert!(g.pal() && g.hw.io.export, "Alisia Dragoon (E) forced PAL");

    // SRAM write-protect bit ($A130F1 bit 1) and even-address ignore ($A130F0).
    let mut cart = Cart::new(&rom).unwrap();
    assert!(cart.sram_enabled);
    cart.write8(0x20_0001, 0x55);
    assert_eq!(cart.read8(0x20_0001), 0x55);
    cart.write_reg(0xa1_30f0, 0x00); // even byte ignored
    assert!(cart.sram_enabled);
    cart.write_reg(0xa1_30f1, 0x03); // enable + write-protect
    cart.write8(0x20_0001, 0xaa);
    assert_eq!(
        cart.read8(0x20_0001),
        0x55,
        "write-protected SRAM rejects writes"
    );
    cart.write_reg(0xa1_30f1, 0x00); // disable SRAM
    assert!(!cart.sram_enabled);
}

#[test]
fn main_bus_16bit_io_does_not_double_read_and_z80_bus_requires_not_reset() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hw.io.set_mouse(0, true);
    g.hw.io.write(4, 0x60);
    g.hw.io.write(1, 0x60);
    g.hw.io.write(1, 0x20); // TH low -> wait=2
    let mut bus = MainBus {
        hw: &mut g.hw,
        z80_ctl: None,
    };
    let w = bus.read16(0xa1_0002);
    assert_eq!(w >> 8, w & 0xff, "16-bit I/O read duplicates single byte");
    // While Z80 is held in reset (`z80_reset = true`), busreq alone does not grant Z80 RAM.
    bus.hw.z80_busreq = true;
    bus.hw.z80_reset = true;
    bus.hw.zram[0] = 0x42;
    bus.write8(0xa0_0000, 0x99);
    assert_eq!(
        bus.hw.zram[0], 0x42,
        "Z80 bus blocked while Z80 is in reset"
    );
    bus.hw.z80_reset = false;
    bus.write8(0xa0_0000, 0x99);
    assert_eq!(bus.hw.zram[0], 0x99);
    // 68000 writing $A07F11 must not reach the PSG.
    let psg_before = bus.hw.psg.clone();
    bus.write8(0xa0_7f11, 0x90);
    assert_eq!(format!("{:?}", bus.hw.psg), format!("{psg_before:?}"));
}

#[test]
fn z80_bank_blocks_work_ram_reads_and_vdp_interlace_hv_and_2cell_vscroll() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hw.ram[1] = 0x77; // byte at $E00000
    g.hw.z80_bank = 0xe0_0000;
    assert_eq!(
        ZBus(&mut g.hw).read(0x8000),
        0xff,
        "Z80 cannot read 68k Work RAM"
    );

    // Interlace IM1 and IM2 HV counter replaces bit 0 with bit 8.
    let mut v = Vdp::new(false);
    v.regs[0] = 0x04;
    v.regs[1] = 0x44;
    v.regs[12] = 0x87; // IM2 + H40
    v.hv_latch = 0;
    v.begin_line(224, true); // latches interlaced=true, im2=true, toggles odd
    v.line = 128; // 128 << 1 = 256 (0x100) -> bit 8 = 1 -> vc = 0x01
    assert_eq!(v.hv_counter(0) >> 8, 0x01);
    v.line = 10; // 10 << 1 = 20 (0x14) -> bit 8 = 0 -> vc = 0x14
    assert_eq!(v.hv_counter(0) >> 8, 0x14);
}

#[test]
fn vdp_2cell_vscroll_left_column_quirk_and_window_bug() {
    // 2-cell VScroll left-column quirk when fine HScroll != 0:
    // H32 uses 0 for pixels 0..fine, while H40 uses vsram[38] & vsram[39].
    let mut v = Vdp::new(false);
    v.regs[0] = 0x04;
    v.regs[1] = 0x44;
    v.regs[2] = 0x30; // Plane A at $C000
    v.regs[4] = 0x07; // Plane B at $E000
    v.regs[11] = 0x04; // 2-cell VScroll, full-screen HScroll
    v.regs[13] = 0x3c; // HScroll table at $F000
    v.regs[16] = 0x00; // 32x32 map
    // Tile 1 = color 1 everywhere, tile 2 = color 2 everywhere, tile 3 = color 3.
    v.vram[32..64].fill(0x11);
    v.vram[64..96].fill(0x22);
    v.vram[96..128].fill(0x33);
    // Palette colors 1, 2, 3 distinct.
    v.cram[1] = 0x000e; // red
    v.cram[2] = 0x00e0; // green
    v.cram[3] = 0x0e00; // blue
    // Row 0 of Plane A = tile 1, row 1 (y=8..15) = tile 2, row 2 (y=16..23) = tile 3.
    for col in 0..32usize {
        let a0 = 0xc000 + col * 2;
        v.vram[a0..a0 + 2].copy_from_slice(&1u16.to_be_bytes());
        let a1 = 0xc000 + (32 + col) * 2;
        v.vram[a1..a1 + 2].copy_from_slice(&2u16.to_be_bytes());
        let a2 = 0xc000 + (64 + col) * 2;
        v.vram[a2..a2 + 2].copy_from_slice(&3u16.to_be_bytes());
    }
    // HScroll A = 4 (fine = 4).
    v.vram[0xf000..0xf002].copy_from_slice(&4u16.to_be_bytes());
    // Column 0 VScroll = 16 (row 2 = blue), columns 38 & 39 = 8 (row 1 = green).
    v.vsram[0] = 16;
    v.vsram[38] = 8;
    v.vsram[39] = 8;
    // H32: pixels 0..4 use VScroll = 0 (row 0 = red), pixel 4 uses VScroll[0] = 16 (blue).
    v.regs[12] = 0x00;
    v.begin_line(0, false);
    v.draw_active_line();
    let is_red = |px: u32| (px >> 16) & 0xff > 0x80 && (px >> 8) & 0xff == 0 && (px & 0xff) == 0;
    let is_green = |px: u32| (px >> 16) & 0xff == 0 && (px >> 8) & 0xff > 0x80 && (px & 0xff) == 0;
    let is_blue = |px: u32| (px >> 16) & 0xff == 0 && (px >> 8) & 0xff == 0 && (px & 0xff) > 0x80;
    assert!(
        is_red(v.frame[0]),
        "H32 left partial column uses VScroll 0: {:08x}",
        v.frame[0]
    );
    assert!(
        is_blue(v.frame[4]),
        "H32 first full column uses vsram[0]: {:08x}",
        v.frame[4]
    );
    // H40: pixels 0..4 use vsram[38] & vsram[39] = 8 (row 1 = green).
    v.regs[12] = 0x81;
    v.begin_line(0, false);
    v.draw_active_line();
    assert!(
        is_green(v.frame[0]),
        "H40 left partial column uses vsram[38] & vsram[39]: {:08x}",
        v.frame[0]
    );
    assert!(
        is_blue(v.frame[4]),
        "H40 first full column uses vsram[0]: {:08x}",
        v.frame[4]
    );

    // Plane A Window Bug: window on left 0..16, fine HScroll = 4 -> pixels 16..20 repeat +16 px.
    let mut w = Vdp::new(false);
    w.regs[0] = 0x04;
    w.regs[1] = 0x44;
    w.regs[2] = 0x30; // Plane A at $C000
    w.regs[3] = 0x2c; // Window at $B000
    w.regs[4] = 0x07; // Plane B at $E000
    w.regs[12] = 0x81; // H40
    w.regs[13] = 0x3c; // HScroll at $F000
    w.regs[16] = 0x00; // 32x32
    w.regs[17] = 0x01; // Window covers x = 0..16 (left side)
    w.vram[32..64].fill(0x11);
    w.vram[64..96].fill(0x22);
    w.vram[96..128].fill(0x33);
    w.cram[1] = 0x000e;
    w.cram[2] = 0x00e0;
    w.cram[3] = 0x0e00;
    // Plane A columns: col 1 = tile 1 (red), col 2 = tile 2 (green), col 3 = tile 3 (blue).
    w.vram[0xc002..0xc004].copy_from_slice(&1u16.to_be_bytes());
    w.vram[0xc004..0xc006].copy_from_slice(&2u16.to_be_bytes());
    w.vram[0xc006..0xc008].copy_from_slice(&3u16.to_be_bytes());
    // HScroll A = 4 (fine = 4).
    // At x = 16: normal (16 - 4) = 12 -> col 1 (red). With window bug (+16): (32 - 4) = 28 -> col 3 (blue)!
    w.vram[0xf000..0xf002].copy_from_slice(&4u16.to_be_bytes());
    w.begin_line(0, false);
    w.draw_active_line();
    assert!(
        is_blue(w.frame[16]),
        "Window bug repeats +16px Plane A column for fine pixels: {:08x}",
        w.frame[16]
    );
    assert!(
        is_green(w.frame[20]),
        "Normal Plane A resumes at win_end + fine: {:08x}",
        w.frame[20]
    );
}

#[test]
fn z80_psg_write_applies_68k_bus_access_wait_before_ticking_psg() {
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.frame_mclk = 0;
    g.hw.snd.psg_next = PSG_DIV; // next PSG tick at 240 MCLK
    g.hw.z80_cycle = PSG_DIV - 30; // 210 MCLK: crosses 240 after the 45-MCLK bus wait
    let before = g.hw.snd.psg_next;
    ZBus(&mut g.hw).write(0x7f11, 0x80 | 0x05);
    assert_eq!(g.hw.z80_cycle, PSG_DIV - 30 + 3 * 15);
    assert_eq!(g.hw.z80_bus_wait, 1);
    assert_eq!(
        g.hw.snd.psg_next,
        before + PSG_DIV,
        "PSG must tick at 240 MCLK before applying a Z80 write at 210 + 45 MCLK"
    );
}

#[test]
fn interlace_starts_on_even_field_then_alternates() {
    let mut v = Vdp::new(false);
    v.regs[0] = 0x04;
    v.regs[1] = 0x44;
    v.regs[12] = 0x87; // IM2 + H40
    v.begin_line(224, true);
    assert_eq!(
        v.read_status(0, false) & 0x10,
        0,
        "first interlaced field must be even (odd=0)"
    );
    v.begin_line(224, true);
    assert_ne!(
        v.read_status(0, false) & 0x10,
        0,
        "second interlaced field must be odd (odd=1)"
    );
    v.begin_line(224, true);
    assert_eq!(
        v.read_status(0, false) & 0x10,
        0,
        "third interlaced field must return to even (odd=0)"
    );
    v.regs[12] = 0x81; // leave interlace
    v.begin_line(224, true);
    assert_eq!(v.read_status(0, false) & 0x10, 0);
}

#[test]
fn midline_display_toggle_remaps_line_with_current_cram() {
    let mut v = Vdp::new(false);
    v.regs[0] = 0x04;
    v.regs[1] = 0x44; // display on, Mode 5
    v.regs[12] = 0x81; // H40
    v.cram[0] = 0x0200; // dark blue backdrop
    v.begin_line(224, true);
    v.begin_line(261, false);
    v.begin_line(10, false);
    v.draw_active_line();
    let blue = v.frame[10 * vdp::MAX_W];
    assert_ne!(blue & 0xff, 0);

    // Update CRAM[0] to black after HBlank (> 860), so remap_in_hblank does not run yet.
    v.write_ctrl(0xc000, 950);
    v.write_ctrl(0x0000, 950);
    v.write_data(0x0000, 950, true);
    assert_eq!(v.frame[10 * vdp::MAX_W], blue);

    // Turning display off mid-line at cycle 1068 (x = 42) blanks 42..320 and remaps 0..42.
    v.write_ctrl(0x8104, 1068);
    assert_eq!(v.frame[10 * vdp::MAX_W] & 0x00ff_ffff, 0);
    assert_eq!(v.frame[10 * vdp::MAX_W + 41] & 0x00ff_ffff, 0);
    assert_eq!(v.frame[10 * vdp::MAX_W + 42] & 0x00ff_ffff, 0);
}

#[test]
fn cram_dma_ending_past_hblank_does_not_remap_current_line() {
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.ram[0..8].copy_from_slice(&[0x0e, 0x00, 0x0e, 0x00, 0x0e, 0x00, 0x0e, 0x00]);
    let v = &mut g.hw.vdp;
    v.regs[0] = 0x04;
    v.regs[1] = 0x54; // display on + DMA enabled
    v.regs[12] = 0x81; // H40 (active CRAM DMA rate = 18 words/line -> 190 MCLK/word)
    v.regs[15] = 0x02;
    v.cram[0] = 0x0000;
    v.begin_line(224, true);
    v.begin_line(261, false);
    v.begin_line(5, false);
    v.draw_active_line();
    let before = v.frame[5 * vdp::MAX_W];

    // Start a 4-word CRAM DMA at line_cycle = 600 (<= 860), which ends at 600 + 4*3420/18 = 1360 (> 860).
    v.write_ctrl(0x9304, 600);
    v.write_ctrl(0x9400, 600);
    v.write_ctrl(0x9500, 600);
    v.write_ctrl(0x9600, 600);
    v.write_ctrl(0x977f, 600); // source = $FF0000
    v.write_ctrl(0xc000, 600);
    assert!(v.write_ctrl(0x0080, 600));
    let end = g.hw.mem_dma(600).unwrap();
    assert!(end > 860);
    assert_eq!(g.hw.vdp.cram[0], 0x000e);
    assert_eq!(
        g.hw.vdp.frame[5 * vdp::MAX_W],
        before,
        "CRAM DMA finishing after HBlank must not remap already-drawn line"
    );
}

#[test]
fn stop_wakeup_advances_to_exact_target_mclk() {
    // Program that enters STOP #$2000 right away and lets VINT wake it at target = 788.
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    // $200: STOP #$2000; BRA.S -2
    rom[0x200..0x206].copy_from_slice(&[0x4e, 0x72, 0x20, 0x00, 0x60, 0xfe]);
    // $220: RTE
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.refresh = 10_000;
    // Step STOP #$2000, then idle to non-28-aligned target 788.
    g.run_until(788);
    assert_eq!(
        g.cpu_mclk, 788,
        "STOP must advance cpu_mclk to exact target without 28-MCLK overshoot"
    );
}

#[test]
fn delayed_irq_across_movem_advances_prev_start_by_variable_cycles() {
    // Program:
    //   $200: MOVE #$2000, SR               (46fc 2000 -> unmask IRQs)
    //   $204: MOVEM.L (A7)+, D0/D3-D6/A0-A1 (4cdf 0379 -> 7 regs -> 56 variable cycles)
    //   $208: NOP
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x20a]
        .copy_from_slice(&[0x46, 0xfc, 0x20, 0x00, 0x4c, 0xdf, 0x03, 0x79, 0x4e, 0x71]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.refresh = 10_000;
    // Execute MOVE #$2000, SR first (16 cycles = 112 MCLK -> cpu_mclk = 212).
    g.run_until(101);
    let movem_start = g.cpu_mclk;
    g.hw.vdp.regs[1] = 0x20;
    g.hw.vdp.raise_vint();
    g.hw.irq_hold = Some((0, 6));
    // Run the delayed MOVEM.L (68 cycles = 476 MCLK).
    g.run_until(movem_start + 1);
    assert_eq!(g.prev_ipl, 6);
    assert_eq!(
        g.prev_start,
        movem_start + 56 * 7,
        "delayed IRQ E-clock phase must include MOVEM.L's 56 variable cycles"
    );
}

fn rom_with_header(size: usize, product: &[u8], intl: &[u8]) -> Vec<u8> {
    let mut rom = vec![0u8; size.max(0x400)];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
    rom[0x150..0x150 + intl.len()].copy_from_slice(intl);
    rom[0x180..0x180 + product.len()].copy_from_slice(product);
    rom[0x1f0] = b'U';
    rom[0x200..0x202].copy_from_slice(&[0x60, 0xfe]); // BRA.S -2
    rom
}

#[test]
fn eeprom_i2c_7bit_x24c01_sega_and_ea_read_write_and_state_round_trip() {
    // Sega board (MK-1215): SCL=D1, SDA_IN=D0, SDA_OUT=D0 at $200001.
    let rom = rom_with_header(0x4000, b"GM MK-1215 -00", b"HOLYFIELD");
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    assert!(g.hw.cart.has_sram);
    assert!(!g.hw.cart.sram_enabled);
    assert_eq!(g.hw.cart.read8_bus(0x20_0000, [0, 0]), None);

    let drive = |c: &mut cart::Cart, scl: u8, sda: u8| {
        c.write8(0x20_0001, (scl << 1) | (sda & 1));
    };
    let send_byte = |c: &mut cart::Cart, byte: u8| -> u8 {
        for bit in (0..8).rev() {
            let b = (byte >> bit) & 1;
            drive(c, 0, b);
            drive(c, 1, b);
        }
        drive(c, 0, 1);
        let ack = c.read8(0x20_0001) & 1;
        drive(c, 1, 1);
        ack
    };
    let recv_byte = |c: &mut cart::Cart, send_ack: bool| -> u8 {
        let mut out = 0u8;
        for _ in 0..8 {
            drive(c, 0, 1);
            drive(c, 1, 1);
            out = (out << 1) | (c.read8(0x20_0001) & 1);
        }
        let a = if send_ack { 0 } else { 1 };
        drive(c, 0, a);
        drive(c, 1, a);
        out
    };

    // START -> write 0xA5, 0x5A starting at 7-bit address 0x12 (addr<<1 | 0) -> STOP.
    drive(&mut g.hw.cart, 1, 1);
    drive(&mut g.hw.cart, 1, 0);
    assert_eq!(send_byte(&mut g.hw.cart, 0x12 << 1), 0);
    assert_eq!(send_byte(&mut g.hw.cart, 0xa5), 0);
    // Mid-transaction save-state round-trip!
    let snap = g.save_state();
    assert_eq!(send_byte(&mut g.hw.cart, 0x5a), 0);
    drive(&mut g.hw.cart, 0, 0);
    drive(&mut g.hw.cart, 1, 0);
    drive(&mut g.hw.cart, 1, 1); // STOP
    assert_eq!(g.hw.cart.sram[0x12], 0xa5);
    assert_eq!(g.hw.cart.sram[0x13], 0x5a);

    // Restore mid-transaction snapshot and write a different second byte 0x3C.
    assert!(g.load_state(&snap));
    assert_eq!(g.hw.cart.sram[0x12], 0xa5);
    assert_eq!(g.hw.cart.sram[0x13], 0xff);
    assert_eq!(send_byte(&mut g.hw.cart, 0x3c), 0);
    drive(&mut g.hw.cart, 0, 0);
    drive(&mut g.hw.cart, 1, 0);
    drive(&mut g.hw.cart, 1, 1);

    // START -> read 2 bytes from 0x12 (addr<<1 | 1) -> NACK -> STOP.
    drive(&mut g.hw.cart, 1, 0);
    assert_eq!(send_byte(&mut g.hw.cart, (0x12 << 1) | 1), 0);
    assert_eq!(recv_byte(&mut g.hw.cart, true), 0xa5);
    assert_eq!(recv_byte(&mut g.hw.cart, false), 0x3c);
    drive(&mut g.hw.cart, 0, 0);
    drive(&mut g.hw.cart, 1, 0);
    drive(&mut g.hw.cart, 1, 1);

    // EA board (T-50396, NHLPA 93): SCL=D6, SDA=D7 via 16-bit writes at $200000.
    let ea_rom = rom_with_header(0x4000, b"GM T-50396 -00", b"NHLPA 93");
    let mut ea = cart::Cart::new(&ea_rom).unwrap();
    let ea_drive = |c: &mut cart::Cart, scl: u16, sda: u16| {
        assert!(c.write16(0x20_0000, (scl << 6) | ((sda & 1) << 7)));
    };
    ea_drive(&mut ea, 1, 1);
    ea_drive(&mut ea, 1, 0); // START
    for byte in [0x05u8 << 1, 0x77] {
        for bit in (0..8).rev() {
            let b = ((byte >> bit) & 1) as u16;
            ea_drive(&mut ea, 0, b);
            ea_drive(&mut ea, 1, b);
        }
        ea_drive(&mut ea, 0, 1);
        assert_eq!(ea.read16_bus(0x20_0000, [0, 0]), Some(0)); // ACK on D7
        ea_drive(&mut ea, 1, 1);
    }
    ea_drive(&mut ea, 0, 0);
    ea_drive(&mut ea, 1, 0);
    ea_drive(&mut ea, 1, 1); // STOP
    assert_eq!(ea.sram[0x05], 0x77);
}

#[test]
fn eeprom_i2c_acclaim_32m_bankswitch_and_16bit_24c65_addressing() {
    let mut rom = rom_with_header(0x30_0000, b"GM T-81576 -00", b"COLLEGE SLAM");
    rom[0x20_0000..0x20_0002].copy_from_slice(&[0xbe, 0xef]);
    let mut c = cart::Cart::new(&rom).unwrap();

    // At reset, $200000-$2FFFFF reads cartridge ROM, not EEPROM.
    assert_eq!(c.read16_bus(0x20_0000, [0, 0]), None);
    assert_eq!(c.read8(0x20_0000), 0xbe);
    assert_eq!(c.read8(0x20_0001), 0xef);

    // 16-bit write with D0=0 maps EEPROM reads; D0=1 restores ROM reads.
    assert!(c.write16(0x20_0000, 0));
    assert_eq!(c.read16_bus(0x20_0000, [0, 0]), Some(1));
    assert_eq!(c.read8_bus(0x20_0000, [0, 0]), None); // open bus on even byte

    // Acclaim 32M uses even-byte write8 for SCL (D0) and odd-byte write8 for SDA (D0).
    let set_scl = |c: &mut cart::Cart, v: u8| c.write8(0x20_0000, v & 1);
    let set_sda = |c: &mut cart::Cart, v: u8| c.write8(0x20_0001, v & 1);
    let send = |c: &mut cart::Cart, byte: u8| -> u8 {
        for bit in (0..8).rev() {
            set_scl(c, 0);
            set_sda(c, (byte >> bit) & 1);
            set_scl(c, 1);
        }
        set_scl(c, 0);
        set_sda(c, 1);
        let ack = c.read8(0x20_0001) & 1;
        set_scl(c, 1);
        ack
    };
    set_scl(&mut c, 1);
    set_sda(&mut c, 1);
    set_sda(&mut c, 0); // START
    assert_eq!(send(&mut c, 0xa0), 0); // device write
    assert_eq!(send(&mut c, 0x12), 0); // 16-bit addr high (0x1234)
    assert_eq!(send(&mut c, 0x34), 0); // 16-bit addr low
    assert_eq!(send(&mut c, 0x9b), 0); // data byte
    set_scl(&mut c, 0);
    set_sda(&mut c, 0);
    set_scl(&mut c, 1);
    set_sda(&mut c, 1); // STOP
    assert_eq!(c.sram[0x1234], 0x9b);

    // Random read at 0x1234: dummy write of address, repeated START, device read.
    set_sda(&mut c, 0); // START
    assert_eq!(send(&mut c, 0xa0), 0);
    assert_eq!(send(&mut c, 0x12), 0);
    assert_eq!(send(&mut c, 0x34), 0);
    set_scl(&mut c, 0);
    set_sda(&mut c, 1);
    set_scl(&mut c, 1);
    set_sda(&mut c, 0); // repeated START
    assert_eq!(send(&mut c, 0xa1), 0); // device read
    let mut got = 0u8;
    for _ in 0..8 {
        set_scl(&mut c, 0);
        set_scl(&mut c, 1);
        got = (got << 1) | (c.read8(0x20_0001) & 1);
    }
    assert_eq!(got, 0x9b);

    // Switch back to ROM reads.
    assert!(c.write16(0x20_0000, 1));
    assert_eq!(c.read16_bus(0x20_0000, [0, 0]), None);
    assert_eq!(c.read8(0x20_0000), 0xbe);
}

#[test]
fn codemasters_jcart_pads_and_24c16_eeprom() {
    // J-Cart without EEPROM (Pete Sampras Tennis, T-120066).
    let pst_rom = rom_with_header(0x4000, b"GM T-120066-00", b"PETE SAMPRAS");
    let mut pst = cart::Cart::new(&pst_rom).unwrap();
    assert!(pst.has_jcart());
    // Idle TH=1: pad3=0x7f, pad4=0x3f<<8, eeprom_out(1)<<7 -> 0x3fff.
    assert_eq!(pst.read16_bus(0x38_fffe, [0, 0]), Some(0x3fff));
    // Press UP+B on pad3 and C on pad4 with TH=1.
    let w = pst
        .read16_bus(0x38_fffe, [button::UP | button::B, button::C])
        .unwrap();
    assert_eq!(w & 0xff, 0x80 | 0x40 | (0x3f & !0x11));
    assert_eq!(w >> 8, 0x3f & !0x20);
    // Toggle TH=0 via write to $38FFFE: pad3=0x33, pad4=0x33<<8, bit7=1 -> 0x33b3.
    assert!(pst.write16(0x38_fffe, 0));
    assert_eq!(pst.read16_bus(0x38_fffe, [0, 0]), Some(0x33b3));
    let w0 = pst
        .read16_bus(0x38_fffe, [button::START, button::A])
        .unwrap();
    assert_eq!(w0 & 0xff, 0x80 | (0x33 & !0x20));
    assert_eq!(w0 >> 8, 0x33 & !0x10);

    // J-Cart + 24C16 EEPROM (Micro Machines 2, T-120096): write at $300000, read SDA on bit 7 at $380000.
    let mm2_rom = rom_with_header(0x4000, b"GM T-120096-50", b"MICRO MACHINES 2");
    let mut mm2 = cart::Cart::new(&mm2_rom).unwrap();
    assert!(mm2.has_jcart());
    let drive = |c: &mut cart::Cart, scl: u16, sda: u16| {
        assert!(c.write16(0x30_0000, (scl << 1) | (sda & 1)));
    };
    drive(&mut mm2, 1, 1);
    drive(&mut mm2, 1, 0); // START
    // Device address block 3 (A2..A0 = 011 -> 0xA6), word address 0x22 -> 0x322, value 0xE4.
    for byte in [0xa6u8, 0x22, 0xe4] {
        for bit in (0..8).rev() {
            let b = ((byte >> bit) & 1) as u16;
            drive(&mut mm2, 0, b);
            drive(&mut mm2, 1, b);
        }
        drive(&mut mm2, 0, 1);
        let ack = (mm2.read16_bus(0x38_0000, [0, 0]).unwrap() >> 7) & 1;
        assert_eq!(ack, 0);
        drive(&mut mm2, 1, 1);
    }
    drive(&mut mm2, 0, 0);
    drive(&mut mm2, 1, 0);
    drive(&mut mm2, 1, 1); // STOP
    assert_eq!(mm2.sram[0x322], 0xe4);
}

#[test]
fn cart_db_sram_overrides_and_sram_hack_guard() {
    // Pugsy disables undeclared SRAM.
    let pugsy = cart::Cart::new(&rom_with_header(0x4000, b"GM T-113016-00", b"PUGSY")).unwrap();
    assert!(!pugsy.has_sram);

    // Sonic 2 disables undeclared SRAM.
    let s2 = cart::Cart::new(&rom_with_header(
        0x4000,
        b"GM 00001051-00",
        b"SONIC THE HEDGEHOG 2",
    ))
    .unwrap();
    assert!(!s2.has_sram);

    // Sonic 3 starts with SRAM disabled at power-on until $A130F1 enables it.
    let mut s3_rom = rom_with_header(0x4000, b"GM MK-1079 -00", b"SONIC THE HEDGEHOG 3");
    s3_rom[0x1b0..0x1bc].copy_from_slice(&[
        b'R', b'A', 0xf8, 0x20, 0x00, 0x20, 0x00, 0x01, 0x00, 0x20, 0x03, 0xff,
    ]);
    let mut s3 = cart::Cart::new(&s3_rom).unwrap();
    assert!(s3.has_sram);
    assert!(!s3.sram_enabled);
    s3.write_reg(0xa1_30f1, 1);
    assert!(s3.sram_enabled);

    // Wily Wars with SRAM-patched header (range > 2) keeps parallel SRAM instead of EEPROM.
    let mut ww_hack = rom_with_header(0x4000, b"GM T-12046 -00", b"MEGA MAN");
    ww_hack[0x1b0..0x1bc].copy_from_slice(&[
        b'R', b'A', 0xf8, 0x20, 0x00, 0x20, 0x00, 0x01, 0x00, 0x20, 0x3f, 0xff,
    ]);
    let mut ww_h = cart::Cart::new(&ww_hack).unwrap();
    assert!(ww_h.sram_enabled);
    ww_h.write8(0x20_0001, 0x42);
    assert_eq!(ww_h.read8(0x20_0001), 0x42);

    // Unpatched Wily Wars (range 0) selects Sega X24C01 EEPROM.
    let mut ww_orig = rom_with_header(0x4000, b"GM T-12046 -00", b"MEGA MAN");
    ww_orig[0x1b0..0x1bc].copy_from_slice(&[
        b'R', b'A', 0xe8, 0x40, 0x00, 0x20, 0x00, 0x01, 0x00, 0x20, 0x00, 0x01,
    ]);
    let ww_o = cart::Cart::new(&ww_orig).unwrap();
    assert!(!ww_o.sram_enabled);
    assert_eq!(ww_o.read16_bus(0x20_0000, [0, 0]), Some(1));
}

/// A 2 MiB cartridge with the SVP: `m68k` at `$200`, the DSP's `dsp` at
/// word `$400`.
fn svp_rom(m68k: &[u16], dsp: &[u16]) -> Vec<u8> {
    let mut rom = rom_with_header(0x20_0000, b"GM 00000000-00", b"SVP TEST");
    rom[0x1c8..0x1ca].copy_from_slice(b"SV");
    for (i, w) in m68k.iter().enumerate() {
        rom[0x200 + 2 * i..0x202 + 2 * i].copy_from_slice(&w.to_be_bytes());
    }
    for (i, w) in dsp.iter().enumerate() {
        rom[0x800 + 2 * i..0x802 + 2 * i].copy_from_slice(&w.to_be_bytes());
    }
    rom
}

#[test]
fn svp_cartridge_passes_commands_and_dram_between_68000_and_dsp() {
    let m68k = [
        0x33fc, 0x1234, 0x00a1, 0x5000, // move.w #$1234, $A15000: command to the DSP
        0x3039, 0x00a1, 0x5004, // loop: move.w $A15004, d0
        0x0800, 0x0000, // btst #0, d0: the DSP wrote XST
        0x67f4, // beq.s loop
        0x33f9, 0x00a1, 0x5000, 0x00ff, 0x0000, // move.w $A15000, $FF0000
        0x33f9, 0x0030, 0x0000, 0x00ff, 0x0002, // move.w $300000, $FF0002
        0x60fe, // bra.s *
    ];
    let dsp = [
        0x0038, 0xb802, 0x4d50, 0x0400, // wait for the 68000 to write XST
        0x003b, 0x9801, // ld A, XST; addi 1
        0x0840, 0x0060, // ldi ST, $60: PM1 reaches memory
        0x08e0, 0x0000, 0x08e0, 0x0018, // PMC: DRAM word 0
        0x0090, 0x0093, // ld PM1, - (program it); ld PM1, A
        0x0840, 0x0000, // ldi ST, 0: XST is a register again
        0x00b3, // ld XST, A: answer the 68000
        0x4c00, 0x0411, // bra *
    ];
    let rom = svp_rom(&m68k, &dsp);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert!(g.hw.svp.is_some());
    for _ in 0..3 {
        g.run_frame();
    }
    assert_eq!(ram_word(&g, 0), 0x1235, "the DSP's answer in XST");
    assert_eq!(ram_word(&g, 2), 0x1235, "the DSP's DRAM write");
    // States carry the SVP; one cut short of it is refused.
    let snap = g.save_state();
    let mut h = Genesis::new(&rom, None).unwrap();
    assert!(h.load_state(&snap));
    assert_eq!(h.save_state(), snap);
    assert!(!h.load_state(&snap[..snap.len() - 8]));
    // Other cartridges have no SVP and no DRAM at $300000.
    assert!(Genesis::new(SMOKE, None).unwrap().hw.svp.is_none());
}

#[test]
fn svp_dram_dma_reaches_vram_one_word_late() {
    let rom = svp_rom(&[0x60fe], &[0x4c00, 0x0400]);
    let mut g = Genesis::new(&rom, None).unwrap();
    g.cpu.halted = true;
    let svp = g.hw.svp.as_mut().unwrap();
    for (i, w) in [0x1111u16, 0x2222, 0x3333, 0x4444].into_iter().enumerate() {
        svp.write16(0x30_0000 + 2 * i as u32, w);
    }
    let mut bus = MainBus {
        hw: &mut g.hw,
        z80_ctl: None,
    };
    // DMA on, increment 2, 4 words from $300000 to VRAM $0000.
    for r in [
        0x8114, 0x8f02, 0x9304, 0x9400, 0x9500, 0x9600, 0x9718, 0x4000, 0x0080,
    ] {
        bus.write16(0xc0_0004, r);
    }
    g.run_frame();
    assert_eq!(
        g.hw.vdp.vram[..10],
        [0, 0, 0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0, 0],
        "the first word keeps VRAM, the last source word is lost"
    );
}

#[test]
fn skipped_frames_leave_the_machine_as_drawn_ones() {
    let mut drawn = Genesis::new(SMOKE, None).unwrap();
    let mut skipping = Genesis::new(SMOKE, None).unwrap();
    for frame in 0..180 {
        let skip = frame % 3 != 0;
        skipping.hw.vdp.skip_render = skip;
        drawn.hw.io.buttons = [(frame / 20 % 2) as u16 * button::A, 0];
        skipping.hw.io.buttons = drawn.hw.io.buttons;
        drawn.run_frame();
        skipping.run_frame();
        assert_eq!(skipping.save_state(), drawn.save_state(), "frame {frame}");
        assert_eq!(
            std::mem::take(&mut skipping.audio),
            std::mem::take(&mut drawn.audio),
            "frame {frame}"
        );
        if !skip {
            assert!(skipping.hw.vdp.frame == drawn.hw.vdp.frame, "frame {frame}");
        }
    }
}
