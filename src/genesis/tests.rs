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
    // swings 4,200 above them (GPGX's levels).
    let l = left(&g);
    let (lo, hi) = (*l.iter().min().unwrap(), *l.iter().max().unwrap());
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
fn states_without_the_sound_clock_or_output_filter_still_load() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    for _ in 0..3 {
        g.run_frame();
    }
    let state = g.save_state();
    // Version 14 lacks the Z80 MEMPTR, version 13 also the sound clock's
    // tail, version 12 also the filter's two channels.
    for (magic, cut) in [
        (STATE_MAGIC_0E, 2),
        (STATE_MAGIC_0D, 2 + SOUND_STATE),
        (STATE_MAGIC_0C, 2 + SOUND_STATE + 24),
    ] {
        let mut old = state.clone();
        old.truncate(old.len() - cut);
        old[..8].copy_from_slice(magic);
        let mut h = Genesis::new(SMOKE, None).unwrap();
        assert!(h.load_state(&old));
        assert_eq!(h.hw.ram, g.hw.ram);
        old.push(0);
        assert!(!h.load_state(&old));
    }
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
    g.mix_audio(6 * YM_DIV);
    let left: Vec<i16> = g.audio.iter().step_by(2).copied().collect();
    // 9-bit DAC unit plus the ladder offset, five silent channels at +4 each.
    let hi = 32 * (((127 * 64) >> 5) + 4) + 20 * 32;
    let lo = 32 * (((-128 * 64) >> 5) - 3) + 20 * 32;
    assert_eq!(left, [hi, hi, hi, lo, hi, hi]);
    // A PSG write from the 68000 first runs the PSG ticks before it.
    g.hw.line_cycle = 8 * YM_DIV;
    g.hw.vdp_write(0xc0_0011, 0x9f, true);
    assert!((8 * YM_DIV..8 * YM_DIV + PSG_DIV).contains(&g.hw.snd.psg_next));
}
