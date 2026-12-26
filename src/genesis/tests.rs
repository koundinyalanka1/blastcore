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
    let frame = b.hw.vdp.frame.as_ptr();
    b.hw.vdp.frame[0] = 0x123456;
    let initial = b.save_state();
    assert!(!b.load_state(&snap[..snap.len() - 1]));
    assert_eq!(b.save_state(), initial, "failed load changed the machine");
    assert_eq!(b.hw.vdp.frame.as_ptr(), frame);
    assert!(b.load_state(&snap));
    assert_eq!(b.hw.vdp.frame.as_ptr(), frame);
    assert_eq!(b.hw.vdp.frame[0], 0x123456);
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
fn title_calibration_moves_the_beam_latch_for_a_manually_selected_gun() {
    let mut rom = SMOKE.to_vec();
    rom[0x150..0x15a].copy_from_slice(b"BODY COUNT");
    let mut g = Genesis::new(&rom, None).unwrap();
    g.hw.io.set_gun(Gun::Justifiers);
    g.hw.io.write(5, 0x80);
    g.hw.io.gun_xy[0] = (100, 50);
    g.hw.vdp.regs[0] |= 2;
    g.hw.vdp.hv_latch = 0;
    g.gun_line(50);
    assert_eq!(g.hw.vdp.hv_latch, 0);
    g.gun_line(26);
    assert_eq!(g.hw.vdp.hv_latch, 0x10000 | 26 << 8 | (50 + 68));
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

/// Bad Omen: a 68000-memory DMA to VSRAM after a VRAM copy runs at the
/// word rate, not at the copy's half rate.
#[test]
fn memory_dma_after_a_vram_copy_runs_at_its_own_rate() {
    let mut v = vdp::Vdp::new(false);
    // Display and DMA on, H32, increment 2.
    for r in [0x8004, 0x8154, 0x8c00, 0x8f02] {
        v.write_ctrl(r, 0);
    }
    v.begin_line(224, true);
    // A 4-byte VRAM copy.
    for r in [0x9304, 0x9400, 0x9500, 0x9600, 0x97c0] {
        v.write_ctrl(r, 0);
    }
    v.write_ctrl(0x0000, 0);
    assert!(!v.write_ctrl(0x00c0, 0));
    // 40 words from $FF0000 to VSRAM: 161 words a line in VBlank.
    for r in [0x9328, 0x9400, 0x9500, 0x9680, 0x977f] {
        v.write_ctrl(r, 900);
    }
    v.write_ctrl(0x4000, 900);
    assert!(v.write_ctrl(0x0090, 900));
    let (dma, end) = v.mem_dma(900).unwrap();
    assert_eq!((dma.len, end), (40, 900 + 40 * 3420 / 161));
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
fn a_late_display_enable_parses_fewer_sprites_but_follows_every_link() {
    // Ranger-X turns the display on 752 master clocks into an HBlank: the
    // next line's parse then stops after 32 entries, yet entry 0 may still
    // link to entry 40.
    let mut v = sprite_vdp();
    let words = |v: &mut vdp::Vdp, a: u16, data: &[u16]| {
        v.write_ctrl(0x4000 | (a & 0x3fff), 0);
        v.write_ctrl(a >> 14, 0);
        for &d in data {
            v.write_data(d, 0, false);
        }
    };
    words(&mut v, 0xf800, &[128 + 100, 40]);
    words(&mut v, 0xf940, &[128 + 10, 0, 1, 128]);
    v.start_line(224, true);
    v.start_line(261, false);
    for l in 0..=8 {
        v.start_line(l, false);
    }
    v.write_ctrl(0x8104, 3000);
    v.start_line(9, false);
    v.write_ctrl(0x8144, 752);
    v.start_line(10, false);
    v.start_line(11, false);
    let px = |l: usize| v.frame[l * vdp::MAX_W];
    assert_ne!(px(10), px(9), "entry 40 is on line 10");
    assert_eq!(px(10), px(11));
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

/// `g`'s state as version 19 had it: the YM2612 between two whole samples,
/// with its registers apart and BUSY for `busy` master clocks from there on.
fn state_of_version_19(g: &mut Genesis, busy: u32) -> Vec<u8> {
    g.hw.end_ym_samples(1);
    g.hw.ym.flush();
    let mut state = g.save_state();
    state[7] = 0x13;
    let start = g.hw.snd.ym_next - YM_DIV;
    let written = |write: &mut dyn FnMut(&mut StateWriter)| {
        let mut w = StateWriter::new();
        write(&mut w);
        w.buf
    };
    let mut clocks = [g.cpu_mclk, g.z80_mclk, g.hw.snd.ym_next, g.hw.snd.psg_next];
    let new_clocks = written(&mut |w| clocks.iter().for_each(|&v| w.u32(v)));
    clocks[2] = start;
    let old_clocks = written(&mut |w| clocks.iter().for_each(|&v| w.u32(v)));
    let new_ym = written(&mut |w| g.hw.ym.save(w));
    let old_ym = written(&mut |w| {
        g.hw.ym.save_old(w, 19);
        w.u32(start + busy);
    });
    for (new, old) in [(new_ym, old_ym), (new_clocks, old_clocks)] {
        let at = state.windows(new.len()).position(|w| w == new).unwrap();
        state.splice(at..at + new.len(), old);
    }
    state
}

#[test]
fn state_of_version_18_loads_without_the_treble_filter() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    for v in [0x8f, 0x3f, 0x90] {
        g.hw.psg.write(v); // a tone, so the filter has a history
    }
    for _ in 0..3 {
        g.run_frame();
    }
    let bytes = |g: &Genesis| {
        let mut w = StateWriter::new();
        g.treble.save(&mut w);
        g.cd_delay.save(&mut w);
        w.buf
    };
    let fresh = Genesis::new(SMOKE, None).unwrap();
    assert_ne!(bytes(&g), bytes(&fresh));
    let mut old = state_of_version_19(&mut g, 10 * YM_CLK);
    // The filter's history and the CD delay sit just before the sound clock's
    // state.
    let mut snd = StateWriter::new();
    g.hw.snd.save(&g.hw.ym.out, &mut snd);
    let len = bytes(&g).len();
    let at = old.len() - snd.buf.len() - len;
    old.drain(at..at + len);
    let mut h = Genesis::new(SMOKE, None).unwrap();
    assert!(!h.load_state(&old), "a version 19 state needs the filter");
    old[7] = 0x12;
    assert!(h.load_state(&old));
    assert_eq!(h.hw.ram, g.hw.ram);
    assert_eq!(bytes(&h), bytes(&fresh));
    assert_eq!(h.hw.snd.ym_next, g.hw.snd.ym_next);
    assert_eq!((h.hw.ym.read(9, 0), h.hw.ym.read(10, 0)), (0x80, 0));
}

#[test]
fn sega_cd_audio_keeps_time_with_the_filtered_fm() {
    // The PCM and CD-DA skip the treble filter but are held back by the same
    // delay, so a PCM step and a DAC step made together leave together.
    let boot = include_bytes!("../../tests/roms/scd_boot.bin");
    let mut g = Genesis::new_cd(boot, None).unwrap();
    g.hp.bypass = true; // the filter's delay alone: exact levels
    g.hw.snd = SoundClock::new();
    g.audio.clear();
    let ym = |g: &mut Genesis, t: u32, reg: u8, v: u8| {
        g.hw.line_cycle = t;
        g.hw.z80_area_write(0xa0_4000, reg, false);
        g.hw.z80_area_write(0xa0_4001, v, false);
    };
    ym(&mut g, 0, 0x2b, 0x80); // DAC on
    ym(&mut g, 0, 0x2a, 0x80);
    g.mix_audio(10 * YM_DIV);
    ym(&mut g, 10 * YM_DIV, 0x2a, 0xff); // from sample 10
    g.hw.scd.as_mut().unwrap().hw.pcm.out = (3000, -3000);
    g.mix_audio(40 * YM_DIV);
    let left: Vec<i16> = g.audio.iter().step_by(2).copied().collect();
    let right: Vec<i16> = g.audio.iter().skip(1).step_by(2).copied().collect();
    let at = 10 + MIX_DELAY;
    let dac = 32 * ((127 * 64) >> 5);
    assert_eq!(left[at] - left[at - 1], dac + 3000, "{left:?}");
    assert_eq!(right[at] - right[at - 1], dac - 3000, "{right:?}");
    // Nothing else moves once the first sample is out of the delay.
    for (i, w) in left.windows(2).enumerate().skip(MIX_DELAY) {
        assert!(i + 1 == at || w[0] == w[1], "{left:?}");
    }
}

#[test]
fn psg_sample_runs_match_individual_clock_steps() {
    let mut fast = Genesis::new(SMOKE, None).unwrap();
    let mut slow = Genesis::new(SMOKE, None).unwrap();
    let mut at = 0;
    let mut seed = 123456u32;
    for step in 0..192 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut span = (seed >> 16) % 230 * YM_DIV;
        span += match step % 4 {
            0 => 0,
            1 => 1,
            2 => YM_DIV - 1,
            _ => seed % YM_DIV,
        };
        let end = at + span;
        for g in [&mut fast, &mut slow] {
            if step % 4 < 2 {
                let period = (seed >> 9) & 1023;
                g.hw.psg.write(0x80 | (period & 15) as u8);
                g.hw.psg.write((period >> 4) as u8);
                g.hw.psg.write(if step % 4 == 0 { 0x90 } else { 0x9f });
            }
            if step % 11 == 0 {
                g.hw.snd.psg_blip.set(700, -481, seed % YM_DIV, YM_DIV);
            }
        }
        fast.hw.psg_to(end);
        while at < end {
            at = (at + YM_DIV).min(end);
            slow.hw.psg_to(at);
        }
        let snapshot = |g: &Genesis| {
            let mut w = StateWriter::new();
            g.hw.psg.save(&mut w);
            g.hw.snd.psg_blip.save(&mut w);
            (g.hw.snd.psg_next, g.hw.snd.psg_end, w.buf)
        };
        assert_eq!(snapshot(&fast), snapshot(&slow), "clock {at}");
        assert_eq!(fast.hw.snd.psg_out, slow.hw.snd.psg_out, "samples at {at}");
        fast.hw.snd.psg_out.clear();
        slow.hw.snd.psg_out.clear();
    }
}

#[test]
fn psg_tones_have_gpgx_treble() {
    use crate::chips::treble::{GPGX_PSG_TONES, tone_amplitude};
    for (period, want) in GPGX_PSG_TONES[0] {
        let mut g = Genesis::new(SMOKE, None).unwrap();
        g.hw.psg.write(0x80 | (period & 15) as u8);
        g.hw.psg.write((period >> 4) as u8);
        g.hw.psg.write(0x90);
        g.audio.clear();
        g.mix_audio(YM_DIV * 12_000);
        let left: Vec<f64> = g
            .audio
            .iter()
            .step_by(2)
            .skip(4_000)
            .map(|&s| s as f64)
            .collect();
        let freq = 3_579_545.0 / 32.0 / period as f64;
        let db = 20.0 * (tone_amplitude(&left, freq, g.sample_rate()) / want).log10();
        assert!(db.abs() < 0.25, "period {period}: {db:.2} dB from GPGX");
    }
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
fn batched_sound_matches_scanline_mixing_at_bus_boundaries() {
    let mut batch = Genesis::new(SMOKE, None).unwrap();
    let mut lines = Genesis::new(SMOKE, None).unwrap();
    for k in 0..317 {
        for g in [&mut batch, &mut lines] {
            g.hw.frame_mclk = k * LINE_MCLK;
            // Include commands just before, at and beyond the line boundary.
            g.hw.line_cycle = [0, YM_DIV, LINE_MCLK - 1, LINE_MCLK, LINE_MCLK + 31][k as usize % 5];
            if k % 3 == 0 {
                g.hw.z80_area_write(0xa0_4000, 0x2b, false);
                g.hw.z80_area_write(0xa0_4001, 0x80, false);
                g.hw.z80_area_write(0xa0_4000, 0x2a, false);
                g.hw.z80_area_write(0xa0_4001, (k * 11) as u8, false);
            }
            if k % 5 == 0 {
                let v = [0x87, 0x03, 0x90, 0xe4, 0xf3, 0x9f][(k / 5) as usize % 6];
                g.hw.vdp_write(0xc0_0011, v, true, false);
            }
        }
        let t = (k + 1) * LINE_MCLK;
        lines.mix_audio(t);
        if ((k + 1) as usize).is_multiple_of(MIX_LINES) || k == 316 {
            batch.mix_audio(t);
            assert_eq!(batch.audio, lines.audio);
            assert!(batch.save_state() == lines.save_state(), "line {k}");
        }
    }
}

/// Register 1 bit 3 gives 240 lines at 60 Hz too, as in GPGX.
#[test]
fn a_picture_has_240_lines_at_both_rates() {
    for pal in [false, true] {
        let mut g = Genesis::new(SMOKE, Some((true, pal))).unwrap();
        g.run_frame();
        g.run_frame();
        assert_eq!(g.hw.vdp.height, 224);
        let vblanks = ram_word(&g, 0);
        g.hw.vdp.regs[1] |= 8;
        for _ in 0..3 {
            g.run_frame();
        }
        assert_eq!(g.hw.vdp.height, 240);
        assert_eq!(g.hw.vdp.total_lines(), if pal { 313 } else { 262 });
        assert_eq!(ram_word(&g, 0), vblanks + 3, "one VBlank interrupt a frame");
    }
}

#[test]
fn a_z80_dac_stream_keeps_the_ym_clock_at_frame_boundaries() {
    let rom = rom_with_header(0x4000, b"", b"");
    for pal in [false, true] {
        let mut g = Genesis::new(&rom, Some((true, pal))).unwrap();
        (g.hw.z80_reset, g.hw.z80_busreq) = (false, false);
        // Enable the DAC, select its data register, then write every 29
        // T-states. The bus access can land past the last line of a frame.
        for (port, value) in [(0, 0x2b), (1, 0x80), (0, 0x2a)] {
            g.hw.z80_area_write(0x4000 + port, value, false);
        }
        g.hw.zram[..6].copy_from_slice(&[0x32, 1, 0x40, 0x3c, 0x18, 0xfa]);
        let frame = u32::from(g.hw.vdp.total_lines()) * LINE_MCLK;
        let mut slipped = false;
        for n in 1..=32 {
            g.run_frame();
            slipped |= g.hw.ym_lead() != 0;
            assert_eq!(g.audio.len() / 2, (n * frame / YM_DIV) as usize);
        }
        // The diagnostic build reproduces the reference's clock slip.
        // Neither build should lose a host sample or mute the stream.
        assert_eq!(slipped, cfg!(feature = "gpgx-parity"), "PAL={pal}");
        assert!(g.audio.iter().any(|&s| s > 1000));
        assert!(g.audio.iter().any(|&s| s < -1000));
    }
}

#[test]
fn sound_chips_run_to_each_access() {
    // A DAC stream written twice a line keeps both values, and a level
    // sounds from the first sample on whose DAC slot (cycles 4 to 7) it
    // comes before.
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
    ym(&mut g, 2 * YM_DIV + 5, 0x2a, 0x00); // from sample 2
    ym(&mut g, 4 * YM_DIV + 7 * YM_CLK, 0x2a, 0xff); // from sample 5
    let delay = MIX_DELAY as u32;
    g.mix_audio((delay + 6) * YM_DIV);
    let left: Vec<i16> = g.audio.iter().step_by(2).copied().collect();
    // 9-bit DAC unit plus the ladder offset, five silent channels at +4 each.
    let hi = 32 * (((127 * 64) >> 5) + 4) + 20 * 32;
    let lo = 32 * (((-128 * 64) >> 5) - 3) + 20 * 32;
    assert_eq!(
        &left[delay as usize..delay as usize + 6],
        [hi, hi, lo, lo, lo, hi]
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

/// Dumps whose region letter was changed to U, and programs that run on one
/// console only, start on the console they accept.
#[test]
fn altered_region_fields_are_restored() {
    let parity = cfg!(feature = "gpgx-parity");
    let console = |(chk, sum), field: &[u8; 4]| {
        let mut rom = vec![0u8; 0x4000];
        rom[0x1f0..0x1f4].copy_from_slice(field);
        let g = Genesis::new(&with_checksums(rom, chk, sum, 0x300), None).unwrap();
        let header = g.hw.cart.read8(0x1f0);
        (header, g.hw.io.export, g.pal(), g.hw.io.version() & 15)
    };
    for (sums, right, export, pal) in [
        ((0xf418, 0xf418), b'E', true, true),   // The Chaos Engine
        ((0x77ae, 0xa95f), b'J', false, false), // Monster World IV [T+Eng]
        ((0x4184, 0x4184), b'E', true, false),  // Blades of Vengeance: EJU
    ] {
        let want = if parity {
            (b'U', true, false, 0)
        } else {
            (right, export, pal, 0)
        };
        assert_eq!(console(sums, b"UJE "), want, "{sums:04X?}");
    }
    // A cartridge that shares only one of the two sums keeps its field.
    assert_eq!(console((0xf418, 1), b"U   "), (b'U', true, false, 0));
    // Demolition Man (Beta) wants a console with a boot ROM.
    let version = u8::from(!parity);
    let beta = console((0xef34, 0xef34), b"U   ");
    assert_eq!(beta, (b'U', true, false, version));
}

/// The mapper takes its bit from D0-D7. Premier Manager writes the byte 0 to
/// $A130F0 before it uses its backup RAM and $FF after, so an even byte must
/// not switch the RAM (GPGX, and the parity build with it, loses the saves).
#[test]
fn a_byte_written_to_an_even_mapper_address_does_not_switch_backup_ram() {
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"PLAIN");
    let mut g = Genesis::new(&rom, None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.write8(0xa1_30f0, 0);
    bus.write8(0x20_0001, 0x5a);
    let kept = !cfg!(feature = "gpgx-parity");
    assert_eq!(bus.read8(0x20_0001) == 0x5a, kept);
    // A word has the bit on D0, whatever the address.
    bus.write16(0xa1_30f0, 1);
    bus.write8(0x20_0001, 0x5a);
    assert_eq!(bus.read8(0x20_0001), 0x5a);
    bus.write16(0xa1_30f0, 0);
    assert_ne!(bus.read8(0x20_0001), 0x5a);
}

/// Mode 4 ignores the registers above 10. A program that sets some of them
/// before it chooses a mode is heard all the same, because the boot ROM leaves
/// the VDP in mode 5 (Flavio's DMA Test, FMLITE; GPGX starts in mode 4).
#[test]
fn registers_above_10_are_open_until_register_1_is_written() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    let vdp = &mut g.hw.vdp;
    vdp.write_ctrl(0x8f02, 0);
    assert_eq!(vdp.regs[15] == 2, !cfg!(feature = "gpgx-parity"));
    vdp.write_ctrl(0x8104, 0); // Mode 5.
    vdp.write_ctrl(0x8f04, 0);
    assert_eq!(vdp.regs[15], 4);
    vdp.write_ctrl(0x8100, 0); // Mode 4.
    vdp.write_ctrl(0x8f06, 0);
    assert_eq!(vdp.regs[15], 4);
}

/// A program that adds itself up, with a stale checksum in its header. It
/// gets the right one if it stops because of the old one, whether it freezes,
/// counts on behind a still picture or flashes. One that runs, because it does
/// not look or because its test is reversed, keeps its header.
#[test]
fn a_stale_checksum_is_corrected_only_if_the_program_stops_for_it() {
    // LEA $200.W,A0; MOVE.W #$1EFF,D0; MOVEQ #0,D1; ADD.W (A0)+,D1; DBF;
    // MOVE.W #$8104,$C00004; CMP.W $18E.W,D1
    let sum = [
        0x41f8, 0x0200, 0x303c, 0x1eff, 0x7200, 0xd258, 0x51c8, 0xfffc, 0x33fc, 0x8104, 0x00c0,
        0x0004, 0xb278, 0x018e,
    ];
    // Color 0 := D2 & $EEE, and again after ADDQ #2,D2.
    let new_pictures = [
        0x23fc, 0xc000, 0x0000, 0x00c0, 0x0004, 0x3602, 0x0243, 0x0eee, 0x33c3, 0x00c0, 0x0000,
        0x5442, 0x323c, 0x7fff, 0x51c9, 0xfffe, 0x60de,
    ];
    let count = [0x5278, 0xf000, 0x60fa]; // ADDQ.W #1,$F000.W
    let flash = [
        0x23fc, 0xc000, 0x0000, 0x00c0, 0x0004, 0x0a42, 0x000e, 0x33c2, 0x00c0, 0x0000, 0x60ea,
    ];
    let (bne, beq, bra) = (0x6600, 0x6700, 0x6000);
    let frozen = [0x60fe];
    let cases: [(u16, &[u16], &[u16], bool); 7] = [
        (bne, &new_pictures, &frozen, true),
        (bne, &new_pictures, &count, true),
        (bne, &new_pictures, &flash, true),
        (bne, &count, &frozen, true),
        (beq, &new_pictures, &frozen, false),
        (bra, &new_pictures, &frozen, false),
        (bra, &frozen, &count, false),
    ];
    for (i, (branch, next, target, corrected)) in cases.into_iter().enumerate() {
        let mut rom = rom_with_header(0x4000, b"GM 00000000-00", b"HACK");
        // The branch goes to `target`, behind `next`.
        let over = 2 + 2 * next.len() as u16;
        let program = [&sum[..], &[branch, over], next, target].concat();
        for (at, word) in (0x200..).step_by(2).zip(program) {
            rom[at..at + 2].copy_from_slice(&word.to_be_bytes());
        }
        // A branch always taken must run on.
        let rom = with_checksums(rom, 0x1234, 0x5678, 0x3000);
        let g = Genesis::new(&rom, None).unwrap();
        let header = u16::from_be_bytes([g.hw.cart.read8(0x18e), g.hw.cart.read8(0x18f)]);
        let corrected = corrected && !cfg!(feature = "gpgx-parity");
        assert_eq!(header, if corrected { 0x5678 } else { 0x1234 }, "case {i}");
        assert_eq!(g.frames, 0);
    }
}

/// A '6' in the header's I/O field asks for a 6-button pad. Without a header
/// it is part of something else, and the pad gets three buttons.
#[test]
fn only_a_header_asks_for_a_six_button_pad() {
    let mut rom = rom_with_header(0x4000, b"GM 00000000-00", b"PADS");
    assert!(!Genesis::new(&rom, None).unwrap().hw.io.six_default);
    rom[0x190..0x192].copy_from_slice(b"J6");
    assert!(Genesis::new(&rom, None).unwrap().hw.io.six_default);
    rom[0x100..0x110].fill(0x4e);
    let parity = cfg!(feature = "gpgx-parity");
    assert_eq!(Genesis::new(&rom, None).unwrap().hw.io.six_default, parity);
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
        z80_ctl: 0,
        z80: false,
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
fn unused_addresses_read_the_prefetch_but_the_z80_reads_ff() {
    // GPGX returns the prefetched word at the 68000 PC from unused and, with
    // its default "System Lock-Ups" option, illegal addresses (Olympic Gold).
    let mut g = Genesis::new(SMOKE, None).unwrap();
    let mut bus = MainBus {
        hw: &mut g.hw,
        z80_ctl: 0,
        z80: false,
    };
    bus.hw.pc = 0x100; // "SEGA"
    assert_eq!(bus.read16(0x95_38d8), 0x5345, "32X area");
    assert_eq!(bus.read8(0x40_0001), 0x45, "expansion area, odd byte");
    assert_eq!(bus.read16(0xc0_0018), 0x5345, "unused VDP port");
    assert_eq!(bus.read8(0xa1_4000), 0x53, "TMSS register");
    // Through its bank window the Z80 reads $FF there (GPGX `zbank_unused_r`).
    g.hw.z80_bank = 0x40_0000;
    assert_eq!(ZBus(&mut g.hw).read(0x8006), 0xff);
    g.hw.z80_bank = 0x80_0000;
    assert_eq!(ZBus(&mut g.hw).read(0x8000), 0xff);
}

#[test]
fn the_multi_game_mapper_switches_only_to_a_page_with_a_reset_vector() {
    // Four 64 KiB pages; page 2 holds a game (reset PC $200), page 1 data.
    let mut rom = rom_with_header(0x4_0000, b"GM 00000000-00", b"MULTI");
    rom[0x1_0004..0x1_0008].copy_from_slice(&0x1234_5677u32.to_be_bytes());
    rom[0x2_0004..0x2_0008].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x2_0200] = 0x4e;
    rom[0x3_0005] = 3;
    let mut g = Genesis::new(&rom, None).unwrap();
    let mut bus = MainBus {
        hw: &mut g.hw,
        z80_ctl: 0,
        z80: false,
    };
    bus.write8(0xa1_3002, 0);
    assert_eq!(bus.read8(0x200), 0x4e, "page 2 at $000000");
    assert_eq!(bus.read16(0x1_0004), 0x0003, "page 3 at $010000");
    bus.write8(0xa1_3001, 0);
    assert_eq!(bus.read8(0x200), 0x4e, "page 1 has no reset vector");
    let state = g.save_state();
    let mut bus = MainBus {
        hw: &mut g.hw,
        z80_ctl: 0,
        z80: false,
    };
    bus.write8(0xa1_3000, 0);
    assert_eq!(bus.read8(0x200), 0x60, "back to page 0");
    assert!(g.load_state(&state));
    assert_eq!(g.hw.cart.read8(0x200), 0x4e, "the page is saved");
    g.reset();
    assert_eq!(g.hw.cart.read8(0x200), 0x60, "a reset maps page 0");
}

#[test]
fn copier_headers_are_stripped_with_or_without_the_smd_signature() {
    let mut rom: Vec<u8> = (0..0x8000u32).map(|i| (i * 7 + (i >> 8)) as u8).collect();
    rom[0x100..0x104].copy_from_slice(b"SEGA");
    // Each 16 KiB block holds the odd bytes, then the even ones.
    let interleaved: Vec<u8> = rom
        .chunks(0x4000)
        .flat_map(|c| {
            let odd = c.iter().skip(1).step_by(2);
            odd.chain(c.iter().step_by(2)).copied().collect::<Vec<_>>()
        })
        .collect();
    let headered = |body: &[u8], sig: bool| {
        let mut file = vec![0u8; 512];
        file[..2].copy_from_slice(&[2, 3]);
        if sig {
            file[8..10].copy_from_slice(&[0xaa, 0xbb]);
        }
        file.extend_from_slice(body);
        file
    };
    let image = |file: &[u8]| {
        let cart = Cart::new(file).unwrap();
        (0..rom.len() as u32)
            .map(|a| cart.read8(a))
            .collect::<Vec<_>>()
    };
    assert_eq!(image(&headered(&interleaved, true)), rom, "SMD file");
    // Langrisser Hikari II (J) (REV 00) [T+Chi]: no $AA $BB (GPGX's rule).
    assert_eq!(
        image(&headered(&interleaved, false)),
        rom,
        "unsigned SMD file"
    );
    assert_eq!(
        image(&headered(&rom, false)),
        rom,
        "plain dump behind a header"
    );

    // An odd number of 512-byte blocks with "SEGA" at $100 is a plain dump.
    let mut intro = rom[..0x4200].to_vec();
    intro[..4].copy_from_slice(&[0, 0xff, 0x80, 0]);
    let cart = Cart::new(&intro).unwrap();
    assert_eq!([cart.read8(1), cart.read8(0x4100)], [0xff, intro[0x4100]]);
}

#[test]
fn an_odd_size_rom_ends_with_a_zero_low_byte() {
    let mut rom = vec![0u8; 0x8001];
    rom[0x8000] = 0x12;
    let cart = Cart::new(&rom).unwrap();
    // GPGX's $FF padding overwrites the last byte.
    let last = if cfg!(feature = "gpgx-parity") {
        0xff
    } else {
        0x12
    };
    assert_eq!([cart.read8(0x8000), cart.read8(0x8001)], [last, 0]);
    assert_eq!(cart.read8(0x8002), 0xff, "past the ROM");
}

/// `rom` with header checksum `chk` and the word at `fix` set so that the
/// words from $200 sum to `real`: a match in the cartridge database.
fn with_checksums(mut rom: Vec<u8>, chk: u16, real: u16, fix: usize) -> Vec<u8> {
    rom[0x18e..0x190].copy_from_slice(&chk.to_be_bytes());
    rom[fix..fix + 2].fill(0);
    let sum = rom[0x200..].chunks(2).fold(0u16, |s, w| {
        s.wrapping_add(u16::from_be_bytes([w[0], w[1]]))
    });
    rom[fix..fix + 2].copy_from_slice(&real.wrapping_sub(sum).to_be_bytes());
    rom
}

fn main_bus(g: &mut Genesis) -> MainBus<'_> {
    MainBus {
        hw: &mut g.hw,
        z80_ctl: 0,
        z80: false,
    }
}

#[test]
fn the_plain_loop_observes_waits_and_both_widths_of_z80_control_writes() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.hw.step_event = false;
    bus.hw.add_stall(0);
    bus.write8(0xa1_1101, 1);
    assert!(!bus.hw.step_event);
    bus.write8(0xa1_1100, 1);
    assert!(bus.hw.step_event);
    assert_eq!(bus.z80_ctl, 5);
    bus.hw.step_event = false;
    bus.write16(0xa1_1200, 0);
    assert!(bus.hw.step_event);
    assert_eq!(bus.z80_ctl, 7);
    bus.hw.step_event = false;
    let before = bus.hw.stall;
    bus.hw.z80_wait();
    bus.hw.add_stall(0);
    assert!(bus.hw.step_event);
    assert_eq!(bus.hw.stall, before + 7);
}

#[test]
fn database_protection_registers_answer_the_68000_and_the_z80() {
    // Lion King 2: registers at $400000 and $400004, mask $FFFFFD.
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"PIRATE");
    let mut g = Genesis::new(&with_checksums(rom, 0xffff, 0x1d9b, 0x1_0000), None).unwrap();
    g.hw.pc = 0x100; // Open bus: the prefetch "SE".
    let mut bus = main_bus(&mut g);
    bus.write8(0x40_0000, 0x12);
    bus.write16(0x40_0006, 0x3456);
    assert_eq!(bus.read8(0x40_0002), 0x12, "mirrored by the mask");
    assert_eq!(bus.read16(0x40_0000), 0x0012, "word reads get the byte");
    assert_eq!(bus.read8(0x40_0004), 0x56, "word writes latch the low byte");
    assert_eq!(bus.read8(0x40_0001), b'E', "unmatched: open bus");
    assert_eq!(bus.read16(0x40_0008), b'S' as u16, "a byte of it for words");
    // The default multi-game mapper and SRAM switch are not on the board.
    bus.write8(0xa1_3001, 1);
    bus.write8(0xa1_30f1, 0);
    assert_eq!(bus.read8(0x200), 0x60);
    g.hw.z80_bank = 0x40_0000;
    assert_eq!(ZBus(&mut g.hw).read(0x8004), 0x56, "the Z80 reads them too");
    assert_eq!(
        ZBus(&mut g.hw).read(0x8001),
        b'E',
        "with the 68000's open bus"
    );
    let state = g.save_state();
    main_bus(&mut g).write8(0x40_0000, 0);
    assert!(g.load_state(&state));
    assert_eq!(
        main_bus(&mut g).read8(0x40_0000),
        0x12,
        "registers are saved"
    );
    g.reset();
    assert_eq!(main_bus(&mut g).read8(0x40_0000), 0x12, "and survive reset");
}

#[test]
fn database_registers_at_a130_read_as_words() {
    // Pocket Monster: registers shifted right at $A13000, $A13002 and $A1303E.
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"PIRATE");
    let mut g = Genesis::new(&with_checksums(rom, 0xd6fc, 0x1eb1, 0x1_0000), None).unwrap();
    g.hw.pc = 0x100;
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read16(0xa1_303e), 0x000f);
    assert_eq!(
        bus.read8(0xa1_303e),
        0x00,
        "an even byte read takes the upper half"
    );
    assert_eq!(bus.read8(0xa1_303f), b'E', "unmatched: open bus");
    bus.write8(0xa1_3000, 0x42);
    assert_eq!(bus.read16(0xa1_3000), 0x0021);
    assert_eq!(bus.read8(0x200), 0x60, "no multi-game mapper");
}

#[test]
fn realtec_boots_from_its_boot_rom_then_maps_fixed_banks() {
    // Whac-a-Critter: the 8 KiB boot ROM at $7E000 is everywhere after reset.
    let mut rom = rom_with_header(0x8_0000, b"GM 00000000-00", b"REALTEC");
    for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
        *b = (i >> 16) as u8 | 0x80;
    }
    rom[0x7_e000..0x7_e008].copy_from_slice(&[0, 0xff, 0xf0, 0, 0, 0, 0x01, 0x00]);
    rom[0x7_f234] = 0x5a;
    let mut g = Genesis::new(&with_checksums(rom, 0xffff, 0xf863, 0x6_0000), None).unwrap();
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read16(0x6), 0x0100, "the boot ROM's reset vector");
    assert_eq!(bus.read8(0x31_3234), 0x5a, "mirrored every 8 KiB");
    // ROM A16 (bank bit 1) fixed at 1: bank n shows (n & 5) | 2.
    bus.write8(0x40_2000, 1);
    bus.write8(0x40_4000, 1);
    bus.write8(0x40_0000, 1);
    assert_eq!(bus.read8(0x1000), 0x82, "bank 0 shows bank 2");
    assert_eq!(bus.read8(0x5_1000), 0x87, "bank 5 shows bank 7");
    assert_eq!(bus.read8(0x0c_1000), 0x86, "VA19-VA21 are not decoded");
    bus.write8(0x40_4000, 0);
    bus.write8(0x40_0000, 1);
    assert_eq!(bus.read8(0x1000), 0x82, "the mapping holds until reset");
    g.reset();
    assert_eq!(
        g.hw.cart.read8(0x31_3234),
        0x5a,
        "reset brings back the boot ROM"
    );
}

#[test]
fn custom_registers_shuffle_bits_and_bank_32_kib() {
    // Mulan: registers at $600001/3/5 (mask $F00007), 32 KiB banks above $700000.
    let mut rom = rom_with_header(0x20_0000, b"GM 00000000-00", b"PIRATE");
    for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
        *b = (i >> 15) as u8;
    }
    let mut g = Genesis::new(&with_checksums(rom, 0x0404, 0x1b40, 0x1f_0000), None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.write8(0x6a_bcd1, 0x83);
    for (mode, want) in [(0, 0x06), (1, 0x41), (2, 0x38), (3, 0xc1)] {
        bus.write8(0x60_0003, mode);
        assert_eq!(bus.read8(0x60_0005), want, "mode {mode}");
    }
    assert_eq!(bus.read8(0x60_0001), 0x83);
    bus.write8(0x70_0000, 2);
    // 32 KiB banks 2 and 3, ORed into each 64 KiB bank's address.
    assert_eq!(bus.read8(0x1000), 2);
    assert_eq!(bus.read8(0x9000), 3);
    assert_eq!(bus.read8(0x2_1000), 6, "bank 2: $20000 | $10000");
    assert_eq!(bus.read8(0x10_1000), 0x20, "only $000000-$0FFFFF");
    let state = g.save_state();
    g.reset();
    assert_eq!(g.hw.cart.read8(0x1000), 0, "the board resets its mapping");
    assert!(g.load_state(&state));
    assert_eq!(g.hw.cart.read8(0x9000), 3, "the mapping is saved");
    main_bus(&mut g).write8(0x70_0000, 0);
    assert_eq!(g.hw.cart.read8(0x9000), 1);
}

#[test]
fn radica_and_1800_in_1_menus_switch_banks_on_a130_reads() {
    let mut rom = rom_with_header(0x40_0000, b"GM 00000000-00", b"RADICA");
    for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
        *b = (i >> 16) as u8;
    }
    // Radica Volume 1: bank n shows bank n | index, index = address bits 1-6.
    let mut g = Genesis::new(
        &with_checksums(rom.clone(), 0x24f4, 0xfc84, 0x3f_0000),
        None,
    )
    .unwrap();
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read16(0xa1_3020), 0xffff);
    assert_eq!((bus.read8(0x1000), bus.read8(0x21_1000)), (0x10, 0x31));
    g.reset();
    assert_eq!(
        g.hw.cart.read8(0x1000),
        0x10,
        "the game stays mapped on reset"
    );
    // 1800-in-1: $A13018 selects $040000 and returns the largest menu.
    let mut g = Genesis::new(&with_checksums(rom, 0x3296, 0x2370, 0x3f_0000), None).unwrap();
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read16(0xa1_3018), 3);
    assert_eq!((bus.read8(0x1000), bus.read8(0x3d_1000)), (4, 1));
}

/// Checks the 68000's fast-path table for `g`'s cartridge
/// ([`cart::Cart::check_fast`]), then reads every fast page at sampled
/// addresses through the bus, whose debug build compares each fast read
/// with the full decode (the SVP, a Mega-CD, board registers). Returns the
/// fast pages as a mask of bits `a >> 16`.
fn check_fast_reads(g: &mut Genesis) -> u64 {
    let fast = g.hw.cart.check_fast();
    let mut bus = main_bus(g);
    for p in (0..64).filter(|p| fast >> p & 1 != 0) {
        for a in (p << 16..(p + 1) << 16).step_by(0x102) {
            bus.read16(a);
            bus.read8(a + 1);
        }
    }
    fast
}

#[test]
fn long_reads_match_both_word_transfers_through_mapping_boundaries() {
    let mut rom = rom_with_header(0x20000, b"GM 00000000-00", b"PLAIN");
    for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
        *b = (i >> 13) as u8 ^ i as u8;
    }
    let mut g = Genesis::new(&rom, None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.write16(0xff0000, 0x1122);
    bus.write16(0xff0002, 0x3344);
    bus.write16(0xfffffe, 0x5566);
    assert_eq!(bus.read32(0xff0000), 0x1122_3344);
    assert_eq!(bus.read32(0xe0fffe), 0x5566_1122);
    for enable in [1, 0] {
        bus.write8(0xa130f1, enable);
        for a in [
            0x400, 0xfffe, 0x1fffc, 0x1fffe, 0x20000, 0x1ffffe, 0x200000, 0x3ffffe, 0xff0002,
            0xfffffc, 0xfffffe,
        ] {
            let hi = bus.read16(a);
            let lo = bus.read16((a + 2) & 0xff_ffff);
            assert_eq!(
                bus.read32(a),
                u32::from(hi) << 16 | u32::from(lo),
                "address {a:x}"
            );
        }
    }
}

#[test]
fn long_writes_match_word_order_at_ram_edges_and_devices() {
    let rom = rom_with_header(0x20000, b"GM 00000000-00", b"PLAIN");
    let mut fast = Genesis::new(&rom, None).unwrap();
    let mut words = Genesis::new(&rom, None).unwrap();
    for (a, value) in [
        (0xe00000, 0x1133_5577u32),
        (0xe0fffc, 0xaabb_1122),
        (0xe0fffe, 0x2233_4455),
        (0xff0002, 0x0112_abc0),
        (0xfffffc, 0xffee_ddcc),
        (0xfffffe, 0x1234_5678),
        // The control and data ports accept two consecutive word writes.
        (0xc00004, 0x4000_0000),
        (0xc00000, 0x4321_8765),
    ] {
        main_bus(&mut fast).write32(a, value);
        let mut bus = main_bus(&mut words);
        bus.write16(a, (value >> 16) as u16);
        bus.write16((a + 2) & 0xff_ffff, value as u16);
        assert_eq!(fast.hw.ram, words.hw.ram);
        assert_eq!(fast.hw.vdp.vram, words.hw.vdp.vram);
    }
}

#[test]
fn the_fast_read_table_follows_every_mapper() {
    let all = u64::MAX;
    // ROMs of up to 2 MiB get SRAM at $200000 unless their header says
    // otherwise.
    let sram = 1 << 0x20;
    let fill = |rom: &mut Vec<u8>, shift: u32| {
        for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
            *b = (i >> shift) as u8 ^ i as u8;
        }
    };

    // A plain 1 MiB ROM mirrors through $3FFFFF. SRAM at $200000 (by
    // default, or from the header) leaves its page to the full decode
    // while $A130F1 enables it.
    let mut rom = rom_with_header(0x10_0000, b"GM 00000000-00", b"PLAIN");
    fill(&mut rom, 9);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    main_bus(&mut g).write8(0xa1_30f1, 0);
    assert_eq!(check_fast_reads(&mut g), all);
    rom[0x1b0..0x1bc]
        .copy_from_slice(&[b'R', b'A', 0xf8, 0x20, 0, 0x20, 0, 1, 0, 0x20, 0x3f, 0xff]);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert!(g.hw.cart.sram_enabled);
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    main_bus(&mut g).write8(0xa1_30f1, 0);
    assert_eq!(check_fast_reads(&mut g), all);
    main_bus(&mut g).write8(0xa1_30f1, 1);
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    // A Mega-CD in mode 1 leaves the cartridge low; its boot ROM does not.
    let mut bios = vec![0u8; 0x400];
    bios[0x100..0x104].copy_from_slice(b"BOOT");
    g.attach_cd(&bios, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    let mut cd = Genesis::new_cd(&bios, None).unwrap();
    cd.hw.cart = Cart::new(&rom).unwrap();
    cd.reset();
    assert_eq!(check_fast_reads(&mut cd), 0);

    // ROMs that end within a page, mirrored through $3FFFFF: reads past
    // the end are left to the full decode, which returns $FFFF.
    for size in [0x6000, 0x1_8000] {
        let mut rom = rom_with_header(size, b"GM 00000000-00", b"SHORT");
        fill(&mut rom, 9);
        let mut g = Genesis::new(&rom, None).unwrap();
        assert_eq!(check_fast_reads(&mut g), all & !sram, "{size:#x}");
        let word = |i: usize| u16::from_be_bytes([rom[i], rom[i + 1]]);
        let mut bus = main_bus(&mut g);
        assert_eq!(bus.read16(size as u32 - 2), word(size - 2));
        if size < 0x1_0000 {
            assert_eq!(bus.read16(size as u32), 0xffff);
            assert_eq!(bus.read16(0x31_0000 | (size as u32 - 2)), word(size - 2));
        } else {
            assert_eq!(bus.read16(0x1_8000), 0xffff);
            assert_eq!(bus.read16(0x3_7ffe), word(size - 2));
        }
    }

    // SSF2 banks above 4 MiB.
    let mut rom = rom_with_header(0x50_0000, b"GM 00000000-00", b"BANKED");
    fill(&mut rom, 11);
    let mut g = Genesis::new(&rom, None).unwrap();
    check_fast_reads(&mut g);
    main_bus(&mut g).write8(0xa1_30f3, 8);
    assert_eq!(check_fast_reads(&mut g), all);
    assert_eq!(
        main_bus(&mut g).read16(0x08_1234),
        u16::from_be_bytes([rom[0x40_1234], rom[0x40_1235]])
    );
    let state = g.save_state();
    g.reset();
    check_fast_reads(&mut g);
    assert!(g.load_state(&state));
    check_fast_reads(&mut g);
    assert_eq!(
        main_bus(&mut g).read8(0x08_1235),
        rom[0x40_1235],
        "the bank is saved"
    );

    // Realtec: the boot ROM's 8 KiB mirror, then fixed banks.
    let mut rom = rom_with_header(0x8_0000, b"GM 00000000-00", b"REALTEC");
    fill(&mut rom, 16);
    rom[0x7_e000..0x7_e008].copy_from_slice(&[0, 0xff, 0xf0, 0, 0, 0, 0x01, 0x00]);
    let mut g = Genesis::new(&with_checksums(rom, 0xffff, 0xf863, 0x6_0000), None).unwrap();
    assert_eq!(check_fast_reads(&mut g), 0);
    for (a, v) in [(0x40_2000, 1), (0x40_4000, 1), (0x40_0000, 1)] {
        main_bus(&mut g).write8(a, v);
    }
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    g.reset();
    assert_eq!(check_fast_reads(&mut g), 0);

    // Mulan's 32 KiB banks: an odd bank shows one half twice.
    let mut rom = rom_with_header(0x20_0000, b"GM 00000000-00", b"PIRATE");
    fill(&mut rom, 15);
    let mut g = Genesis::new(&with_checksums(rom, 0x0404, 0x1b40, 0x1f_0000), None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    main_bus(&mut g).write8(0x70_0000, 2);
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    let state = g.save_state();
    main_bus(&mut g).write8(0x70_0000, 3);
    assert_eq!(check_fast_reads(&mut g), all & !sram & !0xffff);
    assert!(g.load_state(&state));
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    main_bus(&mut g).write8(0x70_0000, 0);
    assert_eq!(check_fast_reads(&mut g), all & !sram);

    // Radica switches banks on $A130xx reads.
    let mut rom = rom_with_header(0x40_0000, b"GM 00000000-00", b"RADICA");
    fill(&mut rom, 16);
    let mut g = Genesis::new(&with_checksums(rom, 0x24f4, 0xfc84, 0x3f_0000), None).unwrap();
    check_fast_reads(&mut g);
    main_bus(&mut g).read16(0xa1_3020);
    check_fast_reads(&mut g);

    // The multi-game mapper's 64 KiB pages.
    let mut rom = rom_with_header(0x4_0000, b"GM 00000000-00", b"MULTI");
    rom[0x2_0004..0x2_0008].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    let mut g = Genesis::new(&rom, None).unwrap();
    main_bus(&mut g).write8(0xa1_3002, 0);
    assert_eq!(check_fast_reads(&mut g), all & !sram);
    assert_eq!(main_bus(&mut g).read16(0x0004), 0x0000);

    // Quackshot's 256 KiB halves.
    let mut rom = rom_with_header(0x8_0000, b"GM 00004054-01", b"QUACKSHOT");
    rom[0x18e..0x190].copy_from_slice(&[0xa4, 0xb3]);
    fill(&mut rom, 16);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all & !sram);

    // EEPROM and J-Cart boards decode their areas themselves; Acclaim's
    // 32 Mbit board maps its EEPROM in and out.
    let mut rom = rom_with_header(0x10_0000, b"GM MK-1215 -00", b"HOLYFIELD");
    fill(&mut rom, 9);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), 0xffff_ffff);
    let mut rom = rom_with_header(0x10_0000, b"GM T-120066-00", b"PETE SAMPRAS");
    fill(&mut rom, 9);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all >> 8 & !sram);
    let mut rom = rom_with_header(0x40_0000, b"GM T-81576 -00", b"COLLEGE SLAM");
    fill(&mut rom, 9);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all);
    main_bus(&mut g).write16(0x20_0000, 0);
    assert_eq!(check_fast_reads(&mut g), all & !(0xffff << 0x20));
    main_bus(&mut g).write16(0x20_0000, 1);
    assert_eq!(check_fast_reads(&mut g), all);

    // Pier Solar's banks, and its ROM bytes mirrored at $018100.
    let mut rom = rom_with_header(0x80_0000, b"GM T-574013-00", b"PIER SOLAR");
    fill(&mut rom, 13);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(check_fast_reads(&mut g) & 2, 0);
    main_bus(&mut g).write8(0xa1_3003, 0x3a);
    assert_eq!(check_fast_reads(&mut g), all & !2);

    // The SVP's DRAM.
    let mut g = Genesis::new(&svp_rom(&[0x60fe], &[0x4c00, 0x0400]), None).unwrap();
    assert_eq!(check_fast_reads(&mut g), all & !sram & !svp::Svp::PAGES);
}

#[test]
fn quackshot_rev_a_repeats_each_256_kib_half_through_1_mib() {
    let mut rom = rom_with_header(0x8_0000, b"GM 00004054-01", b"QUACKSHOT");
    rom[0x18e..0x190].copy_from_slice(&[0xa4, 0xb3]);
    for (i, b) in rom.iter_mut().enumerate().skip(0x400) {
        *b = (i >> 16) as u8;
    }
    let mut g = Genesis::new(&rom, None).unwrap();
    let c = &g.hw.cart;
    assert_eq!(
        (c.read8(0x1000), c.read8(0xc_1000)),
        (0, 0),
        "$0C0000: bank 0"
    );
    assert_eq!(
        (c.read8(0x13_1000), c.read8(0x1f_1000)),
        (7, 7),
        "upper half"
    );
    assert_eq!(
        (c.read8(0x31_1000), c.read8(0x2c_1000)),
        (5, 0),
        "VA21 unused"
    );
    g.reset();
    assert_eq!(g.hw.cart.read8(0x15_1000), 5, "after reset");
}

#[test]
fn sega_net_rom_takes_writes_until_protected() {
    // Game no Kanzume Otokuyou.
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"SEGANET");
    let mut g = Genesis::new(&with_checksums(rom, 0x0000, 0xf9d1, 0x1_0000), None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.write16(0x1000, 0xbeef);
    assert_eq!(bus.read16(0x1000), 0, "write-protected at power-on");
    bus.write8(0xa1_30f1, 0);
    bus.write16(0x1000, 0xbeef);
    bus.write8(0x1003, 0x42);
    assert_eq!((bus.read16(0x1000), bus.read8(0x1003)), (0xbeef, 0x42));
    bus.write8(0xa1_30f1, 1);
    bus.write16(0x1000, 0);
    assert_eq!(bus.read16(0x1000), 0xbeef);
    let state = g.save_state();
    main_bus(&mut g).write8(0xa1_30f1, 0);
    main_bus(&mut g).write16(0x1000, 0x1234);
    assert!(g.load_state(&state));
    assert_eq!(
        main_bus(&mut g).read16(0x1000),
        0xbeef,
        "states keep the ROM"
    );
    main_bus(&mut g).write16(0x1000, 0x1234);
    assert_eq!(
        main_bus(&mut g).read16(0x1000),
        0xbeef,
        "and its write protection"
    );
}

#[test]
fn top_shooter_reads_buttons_and_tekken_counts_protection_bits() {
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"ARCADE");
    let mut g = Genesis::new(&with_checksums(rom, 0xffff, 0x3632, 0x1_0000), None).unwrap();
    g.hw.io.buttons[0] = button::A | button::RIGHT;
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read8(0x20_0043), 0x7f, "shoot");
    assert_eq!(bus.read8(0x20_0047), 0xfc, "insert coins");
    assert_eq!(bus.read8(0x20_0051), 0xa5);
    bus.write8(0x20_2001, 0x99);
    assert_eq!(bus.read8(0x20_2001), 0x99, "SRAM from $202000");

    // Tekken 3 Special: D0 of writes to $400004-$40000A sets counter bits.
    let rom = rom_with_header(0x2_0000, b"GM 00000000-00", b"TEKKEN");
    let mut g = Genesis::new(&with_checksums(rom, 0x0000, 0xc2f0, 0x1_0000), None).unwrap();
    let mut bus = main_bus(&mut g);
    bus.write16(0x40_0004, 1);
    bus.write16(0x40_0008, 0xff);
    bus.write16(0x40_000a, 0xfe);
    assert_eq!(bus.read16(0x40_0002), 4, "bits 0 and 2, minus one");
    bus.write16(0x40_0000, 0xff);
    assert_eq!(bus.read16(0x40_0002), 0xffff);
}

/// One byte each way over Pier Solar's SPI port ($A13009 writes SI = D0,
/// SCK = D1, /HOLD = D2, /CS = D3; $A130xx reads SO in D0), with SO sampled
/// after each rising clock edge.
fn spi_byte(bus: &mut MainBus<'_>, out: u8) -> u8 {
    (0..8).rev().fold(0, |acc, i| {
        let si = out >> i & 1;
        bus.write8(0xa1_3009, 0x4 | si);
        bus.write8(0xa1_3009, 0x6 | si);
        acc << 1 | bus.read8(0xa1_3001) & 1
    })
}

/// Selects the EEPROM, sends `bytes` and returns what came back.
fn spi_command(bus: &mut MainBus<'_>, bytes: &[u8]) -> Vec<u8> {
    bus.write8(0xa1_3009, 0x4);
    let back = bytes.iter().map(|&b| spi_byte(bus, b)).collect();
    bus.write8(0xa1_3009, 0xc);
    back
}

#[test]
fn pier_solar_board_banks_512_kib_pages_and_saves_to_its_spi_eeprom() {
    let mut rom = rom_with_header(0x80_0000, b"GM T-574013-00", b"PIER SOLAR");
    for bank in 0..16 {
        rom[bank << 19 | 0x1234] = 0x10 + bank as u8;
    }
    rom[0x1_8100..0x1_8104].copy_from_slice(&[1, 2, 3, 4]);
    let mut g = Genesis::new(&rom, None).unwrap();
    assert_eq!(
        g.hw.cart.sram.len(),
        0x1_0000,
        "the save is the 64 KiB EEPROM"
    );
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read8(0x28_1234), 0x15, "bank 5 at power-on");
    bus.write8(0xa1_3003, 0x3a); // 16 banks: D3-D0
    bus.write8(0xa1_3005, 0x07);
    bus.write8(0xa1_3007, 0x00);
    bus.write16(0xa1_3002, 0x0003); // ignored, as by GPGX
    assert_eq!(
        [
            bus.read8(0x28_1234),
            bus.read8(0x30_1234),
            bus.read8(0x38_1234)
        ],
        [0x1a, 0x17, 0x10]
    );
    assert_ne!(
        bus.read8(0x40_1234),
        0x18,
        "the upper 4 MiB only through the banks"
    );
    // Byte reads of $0181xx mirror the first 32 KiB; words read the ROM.
    assert_eq!(bus.read8(0x01_8100), bus.read8(0x100));
    assert_eq!(bus.read16(0x01_8100), 0x0102);

    // A write needs WREN; READ then streams the array.
    spi_command(&mut bus, &[0x02, 0x12, 0x34, 0xa5]);
    assert_eq!(
        spi_command(&mut bus, &[0x03, 0x12, 0x34, 0])[3],
        0xff,
        "not enabled"
    );
    spi_command(&mut bus, &[0x06]);
    assert_eq!(spi_command(&mut bus, &[0x05, 0])[1], 0x02, "WEL set");
    spi_command(&mut bus, &[0x02, 0x12, 0x7f, 0xa5, 0x5a]); // wraps in the page
    let back = spi_command(&mut bus, &[0x03, 0x12, 0x7f, 0, 0]);
    assert_eq!(back[3..], [0xa5, 0xff]);
    assert_eq!(bus.read8(0xa1_3000), 0, "SO reads in the odd byte");
    // BP1-BP0 = 3 protects everything.
    spi_command(&mut bus, &[0x01, 0x0c]);
    spi_command(&mut bus, &[0x02, 0x00, 0x00, 0x77]);
    let g = &mut g;
    assert_eq!(
        [
            g.hw.cart.sram[0x127f],
            g.hw.cart.sram[0x1200],
            g.hw.cart.sram[0]
        ],
        [0xa5, 0x5a, 0xff]
    );

    // Mid-command state survives a save state; a reset maps the banks back.
    let mut bus = main_bus(g);
    bus.write8(0xa1_3009, 0x4);
    for b in [0x03, 0x12] {
        spi_byte(&mut bus, b);
    }
    let state = g.save_state();
    let mut bus = main_bus(g);
    spi_byte(&mut bus, 0x7f);
    assert_eq!(spi_byte(&mut bus, 0), 0xa5);
    assert!(g.load_state(&state));
    let mut bus = main_bus(g);
    spi_byte(&mut bus, 0x00);
    assert_eq!(spi_byte(&mut bus, 0), 0x5a, "resumed at the address byte");
    assert_eq!(bus.read8(0x28_1234), 0x1a);
    g.reset();
    assert_eq!(main_bus(g).read8(0x28_1234), 0x15);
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
fn plane_a_stops_at_the_h32_width_after_a_mid_frame_switch() {
    // Zoom switches an H40 frame to H32 at line 3: the frame stays 320
    // wide and Plane B fills it, but Plane A ends at 256 pixels (GPGX
    // `window_clip`).
    let mut v = Vdp::new(false);
    v.regs[0] = 0x04;
    v.regs[1] = 0x44;
    v.regs[2] = 0x30; // Plane A at $C000
    v.regs[4] = 0x07; // Plane B at $E000
    v.regs[12] = 0x81; // H40
    v.regs[16] = 0x01; // 64x32
    v.vram[32..64].fill(0x11);
    v.vram[64..96].fill(0x22);
    v.cram[1] = 0x000e;
    v.cram[2] = 0x00e0;
    for c in 0..64 {
        v.vram[0xc000 + c * 2 + 1] = 1;
        v.vram[0xe000 + c * 2 + 1] = 2;
    }
    v.begin_line(0, false);
    v.regs[12] = 0x80;
    v.begin_line(5, false);
    v.draw_active_line();
    let px = |x: usize| v.frame[5 * vdp::MAX_W + x];
    let is_red = |p: u32| (p >> 16) & 0xff > 0x80 && (p >> 8) & 0xff == 0 && p & 0xff == 0;
    let is_green = |p: u32| (p >> 16) & 0xff == 0 && (p >> 8) & 0xff > 0x80 && p & 0xff == 0;
    assert_eq!(v.width, 320);
    assert!(is_red(px(255)), "Plane A: {:08x}", px(255));
    assert!(is_green(px(256)), "Plane B beyond 256: {:08x}", px(256));
    assert!(is_green(px(319)));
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
    assert_eq!(g.hw.z80_events, Z80_BUS_WAIT);
    assert_eq!(
        g.hw.snd.psg_next,
        before + PSG_DIV,
        "PSG must tick at 240 MCLK before applying a Z80 write at 210 + 45 MCLK"
    );
}

#[test]
fn a_ym2612_reset_begins_a_sample() {
    // The one cut short is one of the output's if most of it is over.
    for (cycles, samples) in [(0, 3), (12, 3), (13, 4), (23, 4)] {
        let mut g = Genesis::new(SMOKE, None).unwrap();
        let t = 3 * YM_DIV + cycles * YM_CLK;
        g.hw.reset_ym(t);
        assert_eq!((g.hw.snd.ym_next, g.hw.ym.out.len()), (t + YM_DIV, samples));
    }
}

#[test]
fn mixer_keeps_unpaired_samples_in_order_at_either_clock_boundary() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    g.hw.snd = SoundClock::new();
    g.audio.clear();
    let mut single = Genesis::new(SMOKE, None).unwrap();
    single.hw.snd = SoundClock::new();
    single.audio.clear();
    for (fm, psg) in [(0, 3), (5, 0), (216, 218), (219, 217), (0, 2)] {
        let samples = |n: i32| (0..n).map(|i| (i * 37, -i * 3));
        g.hw.ym.out.extend(samples(fm));
        g.hw.snd.psg_out.extend(samples(psg));
        g.mix_audio(0);
        for v in samples(fm) {
            single.hw.ym.out.push(v);
            single.mix_audio(0);
        }
        for v in samples(psg) {
            single.hw.snd.psg_out.push(v);
            single.mix_audio(0);
        }
        assert_eq!(g.audio, single.audio);
        assert_eq!(g.hw.ym.out, single.hw.ym.out);
        assert_eq!(g.hw.snd.psg_out, single.hw.snd.psg_out);
        assert!(g.save_state() == single.save_state());
    }
}

#[test]
fn dac_writes_split_constant_samples_at_the_exact_master_clock() {
    // The DAC has cycles 4 to 7 of a sample. A write up to the start of
    // cycle 3 comes before its slot, one after that of cycle 6 too late.
    let start = 16 * YM_DIV;
    for (time, before) in [
        (start - 1, 16),
        (start + 3 * YM_CLK, 16),
        (start + 6 * YM_CLK + 1, 17),
        (start + YM_DIV, 17),
    ] {
        let mut g = Genesis::new(SMOKE, None).unwrap();
        let hw = &mut g.hw;
        hw.ym.write(0, 0, 0x2b);
        hw.ym.write(0, 1, 0x80);
        hw.z80_instr = 0x4000;
        hw.z80_cycle = time;
        ZBus(hw).write(0x4000, 0x2a);
        ZBus(hw).write(0x4001, 0x81);
        hw.ym_to(32 * YM_DIV);
        assert_eq!(hw.snd.ym_next, 33 * YM_DIV);
        hw.ym.flush();
        assert_eq!(hw.ym.out.len(), 32);
        for (i, &sample) in hw.ym.out.iter().enumerate() {
            let level = if i < before { 24 } else { 26 };
            assert_eq!(sample, (level, level), "write at {time}, sample {i}");
        }
    }
}

#[test]
fn z80_waits_for_a_dma_at_its_access_and_repeats_after_the_wait() {
    // LDIR from the 68000 bank during a 68000-memory DMA (Vectorman's sound
    // driver): the read waits from its access time (the 16 table cycles) for
    // the DMA's end, then the 3-cycle bus access, then the 5-cycle repeat.
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.frame_mclk = 0;
    (g.hw.z80_reset, g.hw.z80_busreq) = (false, false);
    g.hw.zram[..2].copy_from_slice(&[0xed, 0xb0]);
    g.z80.pc = 0;
    g.z80.set_hl(0x8000);
    g.z80.set_de(0x1000);
    g.z80.set_bc(2);
    g.z80_mclk = 0;
    g.hw.dma_end = 1000;
    g.run_z80(1);
    assert_eq!(g.z80.pc, 0, "LDIR repeats");
    assert_eq!(g.z80_mclk, 1000 + 3 * 15 + 5 * 15);
    // Without a DMA the access comes 16 cycles in.
    g.run_z80(g.z80_mclk + 1);
    assert_eq!(g.z80.pc, 2);
    assert_eq!(g.z80_mclk, 1120 + 16 * 15 + 3 * 15);
}

#[test]
fn a_z80_read_after_ei_waits_from_its_access_with_the_interrupt_line_up() {
    // `EI` then `LD A,(HL)` from the 68000 bank with an interrupt waiting
    // (HardBall 3's sample player): the read still runs before the interrupt,
    // so its 7 T-states pass before the access and none are left after it.
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.frame_mclk = 0;
    (g.hw.z80_reset, g.hw.z80_busreq) = (false, false);
    g.hw.zram[..2].copy_from_slice(&[0xfb, 0x7e]);
    g.z80.pc = 0;
    g.z80.im = 1;
    g.z80.sp = 0x1000;
    g.z80.set_hl(0x8000);
    g.z80_mclk = 0;
    g.hw.z80_irq = true;
    g.hw.dma_end = 1000;
    g.run_z80(1);
    assert_eq!((g.z80.pc, g.z80_mclk), (1, 4 * 15), "EI");
    g.run_z80(4 * 15 + 1);
    assert_eq!((g.z80.pc, g.z80_mclk), (2, 1000 + 3 * 15), "LD A,(HL)");
    g.run_z80(1000 + 3 * 15 + 1);
    assert_eq!((g.z80.pc, g.z80_mclk), (0x38, 1045 + 13 * 15), "IM 1");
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

/// A ROM whose program at $200 points A0 at the VDP's control port and A4
/// at its data port, sets D1 to `d1` and runs `code`. It fills a 64 KiB
/// page, which the wait-loop check reads code from.
fn wait_rom(code: &[u16], d1: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x1_0000];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    // LEA ($C00004).l,A0; LEA ($C00000).l,A4; MOVEQ #d1,D1
    let start = [
        0x41f9,
        0x00c0,
        0x0004,
        0x49f9,
        0x00c0,
        0x0000,
        0x7200 | u16::from(d1),
    ];
    for (i, w) in start.iter().chain(code).enumerate() {
        rom[0x200 + 2 * i..0x202 + 2 * i].copy_from_slice(&w.to_be_bytes());
    }
    rom
}

#[test]
fn delay_branches_preserve_each_clock_and_register() {
    for &(reg, count, nops) in &[
        (0, 0, 0),
        (1, 1, 3),
        (2, 2, 0),
        (3, 35, 7),
        (7, 65535, 1),
        (7, 55, 41),
        (6, 65535, 0),
    ] {
        let mut code = vec![0x4e71; nops];
        code.extend_from_slice(&[0x51c8 | reg, 0xfffe - 2 * nops as u16, 0x4e72, 0x2700]);
        let rom = wait_rom(&code, 0);
        for refresh in [1, 44, 77, 92, 98, 300, 4000] {
            let mut fast = Genesis::new(&rom, Some((true, false))).unwrap();
            let mut slow = Genesis::new(&rom, Some((true, false))).unwrap();
            for g in [&mut fast, &mut slow] {
                g.cpu.pc = 0x20e;
                g.cpu_mclk = 0;
                g.hw.refresh = refresh;
                g.cpu.d[reg as usize] = 0xabcd0000 | count;
            }
            slow.hw.idle.off = true;
            for target in [127, 255, 354, 553, 1280, 1801, 3333, 5500] {
                for g in [&mut fast, &mut slow] {
                    g.run_until(target);
                }
                assert_eq!(fast.cpu_mclk, slow.cpu_mclk);
                assert_eq!(fast.hw.refresh, slow.hw.refresh);
                assert_eq!(fast.prev_start, slow.prev_start);
                assert_eq!(fast.cpu.total_cycles, slow.cpu.total_cycles);
                assert!(
                    fast.save_state() == slow.save_state(),
                    "D{reg} {count} {target}"
                );
            }
            if count == 65535 && !cfg!(feature = "trace") {
                assert!(fast.hw.idle.skipped > 20);
            }
        }
    }
}

#[test]
fn wait_loops_fast_forward_exactly_within_a_call() {
    // Each loop runs on line 0 with the display on, outside VBlank, and
    // ends in STOP #$2700 if it exits. Whether some pass must be skipped:
    let forms: [(&[u16], bool); 17] = [
        // Two status reads with a word branch out of the loop.
        (
            &[
                0x3039, 0x00c0, 4, 0x0800, 3, 0x6600, 14, 0x3039, 0x00c0, 4, 0x0800, 3, 0x67e6,
            ],
            true,
        ),
        (
            &[
                0x3039, 0x00c0, 4, 0x0800, 2, 0x6600, 14, 0x3039, 0x00c0, 4, 0x0800, 3, 0x67e6,
            ],
            false,
        ),
        // A constant MOVEA can precede a VBlank wait. A time-varying
        // HBlank test or two different assignments cannot qualify.
        (&[0x207c, 0x00c0, 4, 0x3010, 0x0800, 3, 0x67f2], true),
        (&[0x227c, 0x00c0, 4, 0x3011, 0x0800, 2, 0x67f2], false),
        (&[0x247c, 0x00ff, 0, 0x247c, 0x00c0, 4, 0x60f2], false),
        // TST.W ($FF0000).l; BEQ.S
        (&[0x4a79, 0x00ff, 0x0000, 0x67f8], true),
        // MOVE.W ($C00004).l,D1; BTST #3,D1; BEQ.S (Soleil)
        (&[0x3239, 0x00c0, 0x0004, 0x0801, 0x0003, 0x67f4], true),
        // Word displacement from the extension PC. VBlank is stable
        // within this call, but HBlank can change under the reader.
        (
            &[0x3239, 0x00c0, 0x0004, 0x0801, 0x0003, 0x6700, 0xfff4],
            true,
        ),
        (&[0x3010, 0x0240, 0x0004, 0x6600, 0xfff8], false),
        // MOVE.W (A0),D0; MOVE.W D0,D1; BTST #3,D1; BEQ.S (SGDK). The
        // varying status bits reach D1 after the loop's first instruction,
        // so the last whole pass before the target runs as usual.
        (&[0x3010, 0x3200, 0x0801, 0x0003, 0x67f6], true),
        // BTST #3,($C00005).l; BEQ.S
        (&[0x0839, 0x0003, 0x00c0, 0x0005, 0x67f6], true),
        // CMP.B 8(A4),D1; BNE.S: the V counter against line $70.
        (&[0xb22c, 0x0008, 0x66fa], true),
        // MOVE.W (A0),D0; ANDI.W #4,D0; BNE.S: HBlank ends within a call.
        (&[0x3010, 0x0240, 0x0004, 0x66f8], false),
        // BTST #7,($C00005).l; BEQ.S: the VINT flag may rise within one.
        (&[0x0839, 0x0007, 0x00c0, 0x0005, 0x67f6], false),
        // CMP.B 9(A4),D1; BNE.S: the H counter.
        (&[0xb22c, 0x0009, 0x66fa], false),
        // MOVE.W D1,D2; MOVE.W (A0),D1; BTST #3,D1; BEQ.S and ANDI.W
        // #$FFFF,D1; MOVE.W (A0),D1; ...: the first instruction reads D1's
        // varying bits.
        (&[0x3401, 0x3210, 0x0801, 0x0003, 0x67f6], false),
        (&[0x0241, 0xffff, 0x3210, 0x0801, 0x0003, 0x67f4], false),
    ];
    for (code, skips) in forms {
        let mut prog = code.to_vec();
        prog.extend_from_slice(&[0x4e72, 0x2700]);
        let rom = wait_rom(&prog, 0x70);
        let run = |skip: bool, start: u32, target: u32| {
            let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
            g.hw.vdp.regs[1] = 0x44;
            g.hw.idle.off = !skip;
            g.cpu_mclk = start;
            g.hw.refresh = start + 300;
            g.run_until(target);
            let c = &g.cpu;
            let cpu = (
                c.d,
                c.a,
                c.sr(),
                c.pc,
                c.total_cycles,
                g.cpu_mclk,
                g.hw.refresh,
            );
            (cpu, g.save_state(), g.hw.idle.skipped)
        };
        let mut skipped = 0;
        for start in (0..700).step_by(53) {
            // Long loops need two complete passes to validate and one
            // spare pass to preserve the second status read.
            let end = if code.len() == 13 { 3350 } else { 2000 };
            for target in (start + 1300..start + end).step_by(31) {
                let (fast, slow) = (run(true, start, target), run(false, start, target));
                assert_eq!(fast.0, slow.0, "{code:04x?} from {start} to {target}");
                assert!(fast.1 == slow.1, "{code:04x?} from {start} to {target}");
                skipped += fast.2;
            }
        }
        // Trace builds log every instruction instead.
        let skips = skips && !cfg!(feature = "trace");
        assert_eq!(skipped > 0, skips, "{code:04x?}");
    }
}

#[test]
fn wait_loops_leave_the_last_status_read_to_run() {
    // A VRAM fill ends within the call while NOP; BTST #3,($C00005).l;
    // BEQ.S waits for VBlank. Once the fill has ended, a status read clears
    // the DMA busy flag, so the last read before the target must run, also
    // when it falls in the last whole pass.
    for len in [1u16, 2, 3] {
        let prog = [
            // MOVE.W #$8154,(A0): display, DMA and mode 5 on. Then
            // increment 2, length `len` and a fill.
            0x30bc,
            0x8154,
            0x30bc,
            0x8f02,
            0x30bc,
            0x9300 | len,
            0x30bc,
            0x9400,
            0x30bc,
            0x9780,
            // MOVE.L #$40000080,(A0): VRAM write at 0 with DMA.
            0x20bc,
            0x4000,
            0x0080,
            // MOVE.W #$1234,(A4): the fill starts.
            0x38bc,
            0x1234,
            // NOP; BTST #3,($C00005).l; BEQ.S; STOP #$2700
            0x4e71,
            0x0839,
            0x0003,
            0x00c0,
            0x0005,
            0x67f4,
            0x4e72,
            0x2700,
        ];
        let rom = wait_rom(&prog, 0);
        let run = |skip: bool, start: u32, target: u32| {
            let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
            g.hw.idle.off = !skip;
            g.cpu_mclk = start;
            g.hw.refresh = start + 300;
            g.run_until(target);
            (g.save_state(), g.hw.idle.skipped)
        };
        let mut skipped = 0;
        for start in (0..200).step_by(67) {
            for target in (start + 1100..3400).step_by(7) {
                let (fast, slow) = (run(true, start, target), run(false, start, target));
                assert!(fast.0 == slow.0, "fill of {len} from {start} to {target}");
                skipped += fast.1;
            }
        }
        assert!(skipped > 0 || cfg!(feature = "trace"), "fill of {len}");
    }
}

#[test]
fn wait_loops_fast_forward_whole_frames_exactly() {
    // Each waits for VBlank to end, then for it to start (the V counter
    // forms: for line $E0, then line 0), counts the frame at $FF0010 and
    // waits again.
    let waits: [&[u16]; 4] = [
        // SGDK: MOVE.W (A0),D0; MOVE.W D0,D1; BTST #3,D1; BNE.S/BEQ.S
        &[
            0x3010, 0x3200, 0x0801, 0x0003, 0x66f6, 0x3010, 0x3200, 0x0801, 0x0003, 0x67f6,
        ],
        // MOVE.W ($C00004).l,D1; BTST #3,D1; BNE.S/BEQ.S
        &[
            0x3239, 0x00c0, 0x0004, 0x0801, 0x0003, 0x66f4, 0x3239, 0x00c0, 0x0004, 0x0801, 0x0003,
            0x67f4,
        ],
        // The same VBlank transitions with BNE.W and BEQ.W.
        &[
            0x3239, 0x00c0, 0x0004, 0x0801, 0x0003, 0x6600, 0xfff4, 0x3239, 0x00c0, 0x0004, 0x0801,
            0x0003, 0x6700, 0xfff4,
        ],
        // CMP.B 8(A4),D1; BNE.S; CMPI.B #0,8(A4); BNE.S
        &[0xb22c, 0x0008, 0x66fa, 0x0c2c, 0x0000, 0x0008, 0x66f8],
    ];
    for wait in waits {
        // MOVE.W #$8144,($C00004).l: display on.
        let mut prog = vec![0x33fc, 0x8144, 0x00c0, 0x0004];
        prog.extend_from_slice(wait);
        // ADDQ.W #1,($FF0010).l; BRA.W back to the waits.
        let back = -(2 * wait.len() as i16 + 8);
        prog.extend_from_slice(&[0x5279, 0x00ff, 0x0010, 0x6000, back as u16]);
        let rom = wait_rom(&prog, 0xe0);
        let mut fast = Genesis::new(&rom, None).unwrap();
        let mut slow = Genesis::new(&rom, None).unwrap();
        slow.hw.idle.off = true;
        for frame in 0..6 {
            fast.run_frame();
            slow.run_frame();
            assert!(
                fast.save_state() == slow.save_state(),
                "{wait:04x?} frame {frame}"
            );
        }
        let skipped = fast.hw.idle.skipped;
        assert!(
            skipped > 1000 || cfg!(feature = "trace"),
            "{wait:04x?}: {skipped}"
        );
        assert!(ram_word(&fast, 0x10) >= 4, "{wait:04x?}: frames counted");
    }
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
    g.hw.refresh = 10_000;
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
    g.hw.refresh = 10_000;
    // Execute MOVE #$2000, SR first (16 cycles = 112 MCLK -> cpu_mclk = 212).
    g.run_until(101);
    let movem_start = g.cpu_mclk;
    g.hw.vdp.regs[1] = 0x20;
    g.hw.vdp.raise_vint();
    g.hw.irq_hold = Some((0, 6));
    // Run the delayed MOVEM.L (68 cycles = 476 MCLK); the VBlank follows
    // in the same run.
    g.run_until(movem_start + 1);
    assert_eq!(g.cpu.pc, 0x220);
    assert_eq!(
        g.hw.irq_mclk,
        (movem_start + 56 * 7) as i64,
        "delayed IRQ E-clock phase must include MOVEM.L's 56 variable cycles"
    );
}

#[test]
fn delayed_irq_through_a_looping_dbf_takes_the_phase_two_cycles_early() {
    // $200: MOVE #$2000, SR; $204: DBF D0, $204 (Virtual Bart's register
    // upload loop lets a DBF through when it enables a pending VBlank).
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x208].copy_from_slice(&[0x46, 0xfc, 0x20, 0x00, 0x51, 0xc8, 0xff, 0xfe]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.hw.refresh = 10_000;
    g.run_until(101);
    g.cpu.d[0] = 5;
    let dbf_start = g.cpu_mclk;
    g.hw.vdp.regs[1] = 0x20;
    g.hw.vdp.raise_vint();
    g.hw.irq_hold = Some((0, 6));
    g.run_until(dbf_start + 1);
    assert_eq!(
        (g.cpu.pc, g.cpu.d[0]),
        (0x220, 4),
        "one DBF, then the VBlank"
    );
    // Musashi charges -2 cycles inside the handler, before the table's 12.
    assert_eq!(g.hw.irq_mclk, (dbf_start - 2 * 7) as i64);
}

#[test]
fn an_interrupt_an_sr_write_unmasks_is_taken_before_the_run_ends() {
    // $200: MOVE #$2000, SR; $204: BRA.S $204. The VBlank handler at $220
    // is an RTE. Comix Zone's HBlank handler ends past the line with its RTE
    // and must take the next pending HBlank before the line counter moves on.
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x206].copy_from_slice(&[0x46, 0xfc, 0x20, 0x00, 0x60, 0xfe]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.hw.refresh = 10_000;
    g.hw.vdp.regs[1] = 0x20;
    g.hw.vdp.raise_vint();
    // The MOVE to SR starts one cycle before the end of the run.
    g.run_until(101);
    assert_eq!(g.cpu.pc, 0x220, "VBlank entered within the same run");
    assert_eq!(g.hw.vdp.ipl(), 0, "and acknowledged");
    // With nothing pending the RTE returns and the run stops at its end.
    let end = g.cpu_mclk + 1;
    g.run_until(end);
    assert_eq!(g.cpu.pc, 0x204);
}

#[test]
fn a_vblank_enabled_at_the_end_of_a_frame_is_taken_in_that_frame() {
    // Hellfire: $200 MOVE.W #$8174, (A5) enables a pending VBlank and ends
    // past the frame's last line. GPGX runs the next instruction ($204 MOVE
    // #$2500, SR) and enters the interrupt inside the write, so the wait for
    // the E clock counts from this frame's start, not from the next one's.
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x20a]
        .copy_from_slice(&[0x3a, 0xbc, 0x81, 0x74, 0x46, 0xfc, 0x25, 0x00, 0x60, 0xfe]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.frame_line = 261;
    g.cpu_mclk = LINE_MCLK - 5;
    g.hw.refresh = 10_000;
    g.cpu.a[5] = 0xc0_0004;
    g.hw.vdp.regs[1] = 0x54;
    g.hw.vdp.raise_vint();
    g.run_until(LINE_MCLK);
    assert_eq!(g.cpu.pc, 0x220, "VBlank entered in the same run");
    let held_start = 261 * LINE_MCLK + LINE_MCLK - 5 + 12 * 7;
    assert_eq!(g.hw.irq_mclk, i64::from(held_start));
}

#[test]
fn a_move_l_enabling_a_pending_vblank_takes_it_with_its_own_start_phase() {
    // Flashback: $204 MOVE.L #$80048174, 4(A0) writes registers 0 and 1,
    // enabling a pending VBlank. GPGX lets no instruction through after a
    // MOVE.L: it takes the interrupt inside the second write, before adding
    // the instruction's 24 cycles, so the E-clock phase is its start.
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x20e].copy_from_slice(&[
        0x46, 0xfc, 0x23, 0x00, 0x21, 0x7c, 0x80, 0x04, 0x81, 0x74, 0x00, 0x04, 0x60, 0xfe,
    ]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.hw.refresh = 10_000;
    g.cpu.a[0] = 0xc0_0000;
    g.hw.vdp.regs[1] = 0x54;
    g.hw.vdp.raise_vint();
    g.run_until(101);
    let start = g.cpu_mclk;
    g.run_until(start + 1);
    assert_eq!(g.cpu.pc, 0x220, "VBlank entered in the same run");
    assert_eq!(g.hw.irq_mclk, start as i64);
}

#[test]
fn disabling_a_masked_vblank_updates_the_level_before_the_next_instruction() {
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    // MOVE.W #$8154,(A5) disables VINT, followed by MOVEQ #42,D0.
    rom[0x200..0x206].copy_from_slice(&[0x3a, 0xbc, 0x81, 0x54, 0x70, 0x2a]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.hw.refresh = 10_000;
    g.cpu.a[5] = 0xc0_0004;
    g.hw.vdp.regs[1] = 0x74;
    g.hw.vdp.raise_vint();
    assert_eq!(g.hw.vdp.ipl(), 6);
    g.run_until(100 + 12 * 7 + 1);
    assert_eq!(g.cpu.d[0], 42);
    assert_eq!(g.cpu.ipl, 0);
    assert_eq!(g.prev_ipl, 0);
    assert_eq!(g.cpu.pc, 0x206);
    assert!(g.hw.irq_hold.is_none());
}

#[test]
fn an_sr_write_let_through_ahead_of_a_delayed_vblank() {
    // Slaughter Sport: $200 MOVE.W #$8174, (A5) enables a pending VBlank
    // while an HBlank is pending too, and $204 MOVE #$2000, SR is let
    // through. GPGX enters the HBlank inside the SR write (acknowledging the
    // VBlank) and the VBlank preempts it at once; the 68000 itself sees
    // level 6 by then, takes the VBlank and leaves the HBlank pending.
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0x00ff_f000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x0000_0200u32.to_be_bytes());
    rom[0x70..0x74].copy_from_slice(&0x0000_0240u32.to_be_bytes());
    rom[0x78..0x7c].copy_from_slice(&0x0000_0220u32.to_be_bytes());
    rom[0x200..0x20a]
        .copy_from_slice(&[0x3a, 0xbc, 0x81, 0x74, 0x46, 0xfc, 0x20, 0x00, 0x60, 0xfe]);
    rom[0x220..0x222].copy_from_slice(&[0x4e, 0x73]);
    rom[0x240..0x242].copy_from_slice(&[0x4e, 0x73]);
    let mut g = Genesis::new(&rom, Some((true, false))).unwrap();
    g.cpu_mclk = 100;
    g.hw.refresh = 10_000;
    g.cpu.a[5] = 0xc0_0004;
    g.hw.vdp.regs[0] = 0x14;
    g.hw.vdp.regs[1] = 0x54;
    g.hw.vdp.hint_pending = true;
    g.hw.vdp.raise_vint();
    let sp = g.cpu.a[7];
    // The run ends after the VDP write only once the let-through instruction
    // has run and the delayed interrupt has been entered.
    g.run_until(101);
    assert_eq!(g.cpu.pc, 0x220, "in the VBlank handler");
    let parity = cfg!(feature = "gpgx-parity");
    assert_eq!(g.cpu.a[7], sp - if parity { 12 } else { 6 });
    assert_eq!(g.hw.vdp.hint_pending, !parity);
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

/// Datel's two Pro Action Replays start with their stack in RAM of their own,
/// above the 4 MiB of the game that they are plugged under. It has no battery.
#[test]
fn an_action_replay_has_ram_of_its_own() {
    for base in [0x42_0000u32, 0x60_0000] {
        let mut rom = rom_with_header(0x2_0000, b"GM 31415926-54", b"");
        rom[..4].copy_from_slice(&(base + 0x5dc).to_be_bytes());
        let mut g = Genesis::new(&rom, None).unwrap();
        let mut bus = main_bus(&mut g);
        bus.write16(base, 0x1234);
        bus.write8(base + 0xffff, 0x56);
        bus.write8(base + 0x1_0000, 0x78);
        assert_eq!(bus.read16(base), 0x1234);
        assert_eq!(bus.read8(base + 0xffff), 0x56);
        assert_ne!(bus.read8(base + 0x1_0000), 0x78);
        assert!(g.hw.cart.battery_ram().is_none());
        let state = g.save_state();
        let mut h = Genesis::new(&rom, None).unwrap();
        assert!(h.load_state(&state));
        assert_eq!(main_bus(&mut h).read16(base), 0x1234);
    }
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

#[test]
fn boards_that_decode_sram_past_the_header_mirror_it() {
    // Header SRAM at $200001 up to $20xxFF (odd bytes).
    let sram_header = |rom: &mut [u8], end: u8| {
        rom[0x1b0..0x1bc].copy_from_slice(&[
            b'R', b'A', 0xf8, 0x20, 0x00, 0x20, 0x00, 0x01, 0x00, 0x20, end, 0xff,
        ]);
    };
    // Barkley Shut Up and Jam 2 declares $200001-$200FFF but keeps its saves
    // at $230001: the board mirrors SRAM through the upper 2 MiB.
    let mut rom = rom_with_header(0x20_0000, b"GM T-119186-00", b"BARKLEY");
    sram_header(&mut rom, 0x0f);
    let mut c = cart::Cart::new(&rom).unwrap();
    c.write8(0x23_0001, 0x5a);
    assert_eq!(c.read8(0x23_0001), 0x5a);
    assert_eq!(c.read8(0x3f_0001), 0x5a, "mirrored every 64 KiB");
    assert_eq!(c.read8(0x20_0001), 0x5a);
    // Another title with that header decodes only the header's bank.
    let mut rom = rom_with_header(0x20_0000, b"GM T-000000-00", b"OTHER");
    sram_header(&mut rom, 0x0f);
    let mut c = cart::Cart::new(&rom).unwrap();
    c.write8(0x23_0001, 0x5a);
    assert_eq!(c.read8(0x23_0001), 0);

    // Triple Play maps SRAM over $200000-$2FFFFF from power-on, where the
    // 4 MiB dumps hold a copy of it; ROM continues at $300000.
    let mut rom = rom_with_header(0x40_0000, b"GM T-172116-00", b"TRIPLE PLAY");
    sram_header(&mut rom, 0xff);
    rom[0x20_0000..0x30_0000].fill(0xff);
    rom[0x30_0000] = 0x33;
    let mut c = cart::Cart::new(&rom).unwrap();
    c.write8(0x2f_0001, 0x5a);
    assert_eq!(c.read8(0x20_0001), 0x5a);
    assert_eq!(c.read8(0x30_0000), 0x33);
    // A 3 MiB dump's upper 1 MiB appears at $300000, under SRAM at $200000.
    let mut rom = rom[..0x30_0000].to_vec();
    rom[0x20_0000] = 0x44;
    let mut c = cart::Cart::new(&rom).unwrap();
    assert_eq!(c.read8(0x30_0000), 0x44);
    assert_eq!(c.read8(0x20_0001), 0xff);
    c.reset();
    assert_eq!(c.read8(0x30_0000), 0x44, "after a reset");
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
        z80_ctl: 0,
        z80: false,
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

#[test]
fn mode_1_keeps_the_cartridge_low_and_puts_the_mega_cd_at_400000() {
    let mut g = Genesis::new(SMOKE, None).unwrap();
    assert_ne!(main_bus(&mut g).read8(0xa1_0001) & 0x20, 0, "no CD unit");
    let mut bios = vec![0u8; 0x400];
    bios[0x100..0x104].copy_from_slice(b"BOOT");
    g.attach_cd(&bios, None).unwrap();
    let mut bus = main_bus(&mut g);
    assert_eq!(bus.read8(0xa1_0001) & 0x20, 0, "CD unit attached");
    assert_eq!(bus.read8(0x100), SMOKE[0x100]);
    assert_eq!(bus.read8(0x40_0100), b'B');
    assert_eq!(bus.read8(0xa1_2001), 2, "sub-CPU held, bus requested");
    bus.write8(0x42_0001, 0x5a); // PRG-RAM
    bus.write8(0x60_0002, 0xa5); // 2M Word RAM
    assert_eq!((bus.read8(0x42_0001), bus.read8(0x60_0002)), (0x5a, 0xa5));
    let s = g.hw.scd.as_ref().unwrap();
    assert_eq!((s.hw.prg[1], s.hw.word[2]), (0x5a, 0xa5));
    assert!(g.attach_cd(&bios[..0x100], None).is_err());
}

#[test]
fn level2_ext_ack_preserves_pending_hint() {
    let mut v = Vdp::new(false);
    v.regs[11] = 0x08; // EXT interrupt enabled; H-INT masked (R0 bit 4 clear)
    v.hint_pending = true;
    v.ext_pending = true;
    assert_eq!(v.ipl(), 2);
    v.ack(2);
    assert!(!v.ext_pending, "level-2 ack clears EXT");
    assert!(
        v.hint_pending,
        "level-2 ack must not clear a latched H-INT (Lethal Enforcers II)"
    );
    v.regs[0] = 0x10; // Re-enabling H-INT exposes the still-pending line IRQ
    assert_eq!(v.ipl(), 4);
    v.ack(4);
    assert!(!v.hint_pending);
}

#[test]
fn z80_wait_loops_fast_forward_exactly() {
    let set_de = |g: &mut Genesis| g.z80.set_de(0x1800);
    let none = |_: &mut Genesis| {};
    type Setup = fn(&mut Genesis);
    let loops: [(&[u8], Setup, bool); 25] = [
        // NOP; JP $0000.
        (&[0x00, 0xc3, 0x00, 0x00], none, true),
        // LD A,D; OR E; JR Z,*-2 with DE clear.
        (&[0x7a, 0xb3, 0x28, 0xfc], |g| g.z80.set_de(0), true),
        // BIT 0,(HL); JR Z,*-2: the first pass's flags differ (MEMPTR).
        (&[0xcb, 0x46, 0x28, 0xfc], |g| g.z80.set_hl(0x1000), true),
        // DJNZ $ from B = 0 (256 passes); JR $.
        (&[0x10, 0xfe, 0x18, 0xfe], |g| g.z80.b = 0, true),
        // LD B,5; DJNZ $; JR $0000: the delay ends within each call.
        (&[0x06, 0x05, 0x10, 0xfe, 0x18, 0xfa], none, true),
        // LD B,9; NOP; NOP; DJNZ *-2; JR $0000.
        (
            &[0x06, 0x09, 0x00, 0x00, 0x10, 0xfc, 0x18, 0xf8],
            none,
            true,
        ),
        // LD A,40; DEC A; JR NZ,*-1; JR $0000: the flags of each DEC.
        (&[0x3e, 0x28, 0x3d, 0x20, 0xfd, 0x18, 0xf9], none, true),
        // LD C,30; DEC C; JP NZ,$0002; JR $0000.
        (
            &[0x0e, 0x1e, 0x0d, 0xc2, 0x02, 0x00, 0x18, 0xf8],
            none,
            true,
        ),
        // CALL $0010; JR $0000, with $0010: LD A,(DE); BIT 7,A; RET Z;
        // JR $. Each pass stores the same return address.
        (
            &[
                0xcd, 0x10, 0x00, 0x18, 0xfb, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x1a, 0xcb, 0x7f,
                0xc8, 0x18, 0xfe,
            ],
            set_de,
            true,
        ),
        // LD A,R; AND 1; JR Z,*+3; NOP; XOR A; JR $0000: each pass leaves
        // the same registers, but R picks its length.
        (
            &[0xed, 0x5f, 0xe6, 0x01, 0x28, 0x01, 0x00, 0xaf, 0x18, 0xf6],
            none,
            false,
        ),
        // A YM2612 data write, then LD A,($4000); RLCA; JR C,*-4 until the
        // busy flag clears; JR $.
        (
            &[
                0x3e, 0x2b, 0x32, 0x00, 0x40, 0x3e, 0x00, 0x32, 0x01, 0x40, 0x3a, 0x00, 0x40, 0x07,
                0x38, 0xfa, 0x18, 0xfe,
            ],
            none,
            true,
        ),
        // A YM2612 data write, then LD A,($4000); RLCA; JR C,*-4 until the
        // busy flag clears, over and over: passes that read the same status
        // until it changes.
        (
            &[
                0x3e, 0x2b, 0x32, 0x00, 0x40, 0xaf, 0x32, 0x01, 0x40, 0x3a, 0x00, 0x40, 0x07, 0x38,
                0xfa, 0x18, 0xef,
            ],
            none,
            true,
        ),
        // Timer A every 16 samples (TA $3F0); then, over and over, clear its
        // flag and LD A,($4000); RRCA; JR NC,*-4 until it is set again.
        (
            &[
                0x3e, 0x24, 0x32, 0x00, 0x40, 0x3e, 0xfc, 0x32, 0x01, 0x40, 0x3e, 0x27, 0x32, 0x00,
                0x40, 0x3e, 0x15, 0x32, 0x01, 0x40, 0x3a, 0x00, 0x40, 0x0f, 0x30, 0xfa, 0x18, 0xee,
            ],
            none,
            true,
        ),
        // Timer B every 16 samples (TB $FF), polled with LD A,($4000);
        // AND 2; JP Z,$0014.
        (
            &[
                0x3e, 0x26, 0x32, 0x00, 0x40, 0x3e, 0xff, 0x32, 0x01, 0x40, 0x3e, 0x27, 0x32, 0x00,
                0x40, 0x3e, 0x2a, 0x32, 0x01, 0x40, 0x3a, 0x00, 0x40, 0xe6, 0x02, 0xca, 0x14, 0x00,
                0x18, 0xec,
            ],
            none,
            true,
        ),
        // Timer A every 4 samples, each pass polling twice and going on the
        // first status: LD A,(HL); LD B,A; LD A,(HL); LD A,B; RRCA; JR NC.
        // BUSY clearing or the flag setting between the two leaves the CPU
        // as the pass found it, but the next pass reads the new status.
        (
            &[
                0x3e, 0x24, 0x32, 0x00, 0x40, 0x3e, 0xff, 0x32, 0x01, 0x40, 0x3e, 0x27, 0x32, 0x00,
                0x40, 0x3e, 0x15, 0x32, 0x01, 0x40, 0x21, 0x00, 0x40, 0x7e, 0x47, 0x7e, 0x78, 0x0f,
                0x30, 0xf9, 0x18, 0xea,
            ],
            none,
            true,
        ),
        // LD A,($4001); RLCA; JR NC,*-4: a port that has no status to give.
        (&[0x3a, 0x01, 0x40, 0x07, 0x30, 0xfa], none, true),
        // A YM2612 data write and LD A,($4000); then LD A,($4001); RLCA;
        // JR C,*-4 for as long as that port gives the status last read.
        (
            &[
                0x3e, 0x2b, 0x32, 0x00, 0x40, 0x32, 0x01, 0x40, 0x3a, 0x00, 0x40, 0x3a, 0x01, 0x40,
                0x07, 0x38, 0xfa, 0x18, 0xfe,
            ],
            none,
            false,
        ),
        // LD A,($8000): a 68000-bus read through the bank window; JR $-3.
        (&[0x3a, 0x00, 0x80, 0x18, 0xfb], none, false),
        // INC (HL); JR $-1: each pass writes a new value.
        (&[0x34, 0x18, 0xfd], |g| g.z80.set_hl(0x1100), false),
        // INC (HL); DEC (HL); JR $-2: each pass restores what it changes.
        (&[0x34, 0x35, 0x18, 0xfc], |g| g.z80.set_hl(0x1100), true),
        // INC A; JR $-1: each pass leaves A one higher.
        (&[0x3c, 0x18, 0xfd], none, false),
        // A YM2612 data write in each pass, which sets BUSY anew; JR $0000.
        (
            &[
                0x3e, 0x2b, 0x32, 0x00, 0x40, 0xaf, 0x32, 0x01, 0x40, 0x18, 0xf5,
            ],
            none,
            false,
        ),
        // JR to LD A,5; JR back to the head LD R,A; JR $-2: each pass sets
        // R, which the first came to with another count.
        (
            &[0x18, 0x04, 0xed, 0x4f, 0x18, 0xfc, 0x3e, 0x05, 0x18, 0xf8],
            none,
            false,
        ),
        // HALT with interrupts off.
        (&[0x76], none, true),
        // IM 1; EI; JR $: the routine runs in the calls with the line up.
        (&[0xed, 0x56, 0xfb, 0x18, 0xfe], none, true),
    ];
    for (prog, setup, skips) in loops {
        let skipped = z80_loop_skips(prog, setup, 1);
        // Trace builds log every instruction instead.
        let skips = skips && !cfg!(feature = "trace");
        assert_eq!(skipped > 0, skips, "{prog:02x?}: {skipped} passes skipped");
    }
}

#[test]
fn z80_wait_loop_passes_restore_at_most_eight_bytes() {
    let set_hl_de = |g: &mut Genesis| {
        g.z80.set_hl(0x1234);
        g.z80.set_de(0x5678);
    };
    // PUSH HL and POP HL four times, then PUSH DE and POP DE four times;
    // JR $0000: each pass changes eight bytes of stack and restores them.
    let eight = [
        0xe5, 0xe5, 0xe5, 0xe5, 0xe1, 0xe1, 0xe1, 0xe1, 0xd5, 0xd5, 0xd5, 0xd5, 0xd1, 0xd1, 0xd1,
        0xd1, 0x18, 0xee,
    ];
    let skipped = z80_loop_skips(&eight, set_hl_de, 4);
    assert_eq!(
        skipped > 0,
        !cfg!(feature = "trace"),
        "{skipped} passes skipped"
    );
    // The same five times: ten bytes, more than a pass may change.
    let ten = [
        0xe5, 0xe5, 0xe5, 0xe5, 0xe5, 0xe1, 0xe1, 0xe1, 0xe1, 0xe1, 0xd5, 0xd5, 0xd5, 0xd5, 0xd5,
        0xd1, 0xd1, 0xd1, 0xd1, 0xd1, 0x18, 0xea,
    ];
    assert_eq!(z80_loop_skips(&ten, set_hl_de, 4), 0);
}

#[test]
fn z80_wait_loops_longer_than_half_a_line_are_set_aside() {
    // Six EX (SP),HL; JR $0000: 126 T-states a pass, more than half a line,
    // so no call leaves room to check a pass and skip another. Once a pass
    // has repeated, eight arrivals reject the head.
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.frame_mclk = 0;
    (g.hw.z80_reset, g.hw.z80_busreq) = (false, false);
    g.hw.zram[..8].copy_from_slice(&[0xe3, 0xe3, 0xe3, 0xe3, 0xe3, 0xe3, 0x18, 0xf8]);
    g.z80.sp = 0x1ff0;
    g.z80_mclk = 0;
    for _ in 0..48 {
        g.run_z80(LINE_MCLK);
        g.z80_mclk -= LINE_MCLK;
    }
    // Trace builds log every instruction instead.
    assert_eq!(g.hw.zram.rejected.has(0), !cfg!(feature = "trace"));
}

/// The IM 1 routine at $0038 of the programs `z80_loop_calls` runs: it
/// counts interrupts at $1000.
const Z80_LOOP_HANDLER: &[u8] = &[
    0xf5, 0x3a, 0x00, 0x10, 0x3c, 0x32, 0x00, 0x10, 0xf1, 0xfb, 0xed, 0x4d,
];

/// Runs `prog` from $0000, with `Z80_LOOP_HANDLER` at $0038, over 48
/// `run_z80` calls from master clock `first`, `scale` times as long as a
/// line's few, with the interrupt line up in some, and with wait loops
/// fast-forwarded if `skip`. Returns the clock and the state after each
/// call, and the skips made.
fn z80_loop_calls(
    prog: &[u8],
    setup: fn(&mut Genesis),
    skip: bool,
    first: u32,
    scale: u32,
) -> (Vec<(u32, Vec<u8>)>, u64) {
    let mut g = Genesis::new(SMOKE, Some((true, false))).unwrap();
    g.hw.frame_mclk = 0;
    (g.hw.z80_reset, g.hw.z80_busreq) = (false, false);
    g.hw.zram[..prog.len()].copy_from_slice(prog);
    g.hw.zram[0x38..0x38 + Z80_LOOP_HANDLER.len()].copy_from_slice(Z80_LOOP_HANDLER);
    g.z80.sp = 0x1ff0;
    setup(&mut g);
    g.zloop.off = !skip;
    g.z80_mclk = first;
    let mut states = Vec::new();
    let mut target = first;
    for call in 0..48u32 {
        target += (600 + call * 337 % 1700) * scale;
        g.hw.z80_irq = call % 7 == 3;
        g.run_z80(target);
        g.hw.ym.flush();
        states.push((g.z80_mclk, g.save_state()));
    }
    (states, g.zloop.skipped)
}

/// Runs `prog` as `z80_loop_calls` does from a few first clocks, with and
/// without fast-forwards, checks that both leave the same clock and state
/// after every call and returns the skips made.
fn z80_loop_skips(prog: &[u8], setup: fn(&mut Genesis), scale: u32) -> u64 {
    let mut skipped = 0;
    for first in [0, 7, 15, 200] {
        let fast = z80_loop_calls(prog, setup, true, first, scale);
        let slow = z80_loop_calls(prog, setup, false, first, scale);
        for (call, (f, s)) in fast.0.iter().zip(&slow.0).enumerate() {
            assert_eq!(f.0, s.0, "{prog:02x?} from {first}, call {call}");
            assert!(f.1 == s.1, "{prog:02x?} from {first}, call {call}");
        }
        skipped += fast.1;
    }
    skipped
}
