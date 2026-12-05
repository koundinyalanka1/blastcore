use super::*;
use crate::genesis::vdp::MAX_W;

const SMS: &[u8] = include_bytes!("../../tests/roms/sms_smoke.bin");
const GG: &[u8] = include_bytes!("../../tests/roms/gg_smoke.bin");
const SG: &[u8] = include_bytes!("../../tests/roms/sg_smoke.bin");

fn run(m: &mut Sms, frames: usize) {
    for _ in 0..frames {
        m.run_frame();
    }
}

fn pixel(m: &Sms, x: usize, y: usize) -> u32 {
    m.hw.vdp.frame[y * MAX_W + x]
}

#[test]
fn master_system_smoke_rom_renders_and_counts_frames() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    run(&mut m, 60);
    assert_eq!(m.hw.vdp.view(), (0, 0, 256, 192));
    let irqs = m.hw.ram[0].wrapping_sub(0xa8);
    assert!((58..=60).contains(&irqs), "frame IRQs {irqs}");
    assert_eq!(m.hw.ram[4], 0xb3, "ROM bank 3 through slot 2");
    assert_eq!((m.hw.ram[5], m.hw.sram[0]), (0x42, 0x42), "cartridge RAM");
    assert_eq!(pixel(&m, 64, 32), 0xff0000);
    assert_eq!(pixel(&m, 127, 39), 0xff0000);
    assert_eq!(pixel(&m, 128, 32), 0x00ff00);
    assert_eq!(pixel(&m, 100, 80), 0x0000ff, "sprite");
    assert_eq!(pixel(&m, 0, 0), 0, "tile 0 uses CRAM entry 0");
    assert!((59.0..60.0).contains(&m.fps()));
    let frames = m.audio.len() / 2;
    let expect = (m.sample_rate() / m.fps() * 60.0) as usize;
    assert!(frames.abs_diff(expect) < 10, "{frames} vs {expect}");
    assert!(m.audio.iter().any(|&s| s != m.audio[0]), "PSG tone");
}

#[test]
fn master_system_pad_pause_and_state() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    run(&mut m, 5);
    m.hw.buttons[0] = button::UP | button::B;
    run(&mut m, 2);
    assert_eq!(m.hw.ram[1] & 0x3f, 0x11);
    m.hw.buttons[0] = button::START;
    run(&mut m, 2);
    m.hw.buttons[0] = 0;
    run(&mut m, 1);
    assert_eq!(m.hw.ram[3], 1, "one Pause NMI per press");
    let state = m.save_state();
    let ram = m.hw.ram.as_ptr();
    run(&mut m, 10);
    let (frame, ram_after) = (m.hw.vdp.frame.clone(), m.hw.ram.clone());
    assert!(m.load_state(&state));
    assert_eq!(m.hw.ram.as_ptr(), ram, "RAM pointer stays stable");
    run(&mut m, 10);
    assert_eq!(
        (m.hw.vdp.frame.clone(), m.hw.ram.clone()),
        (frame, ram_after)
    );
    assert!(!m.load_state(&state[..state.len() - 1]));
    assert!(!m.load_state(b"garbage!"));
}

#[test]
fn game_gear_smoke_rom_uses_12_bit_cram_window_and_start_port() {
    let mut m = Sms::new(Model::GameGear, GG, false).unwrap();
    run(&mut m, 30);
    assert_eq!(m.hw.vdp.view(), (48, 24, 160, 144));
    assert_eq!(pixel(&m, 64, 32), 0xff0000);
    assert_eq!(pixel(&m, 128, 32), 0x00ff00);
    assert_eq!(pixel(&m, 100, 80), 0x0000ff);
    assert_eq!(pixel(&m, 60, 60), 0);
    m.hw.buttons[0] = button::START;
    assert_eq!(m.hw.input(0) & 0xc0, 0x40, "Start low, export region");
    run(&mut m, 2);
    assert_eq!(m.hw.ram[3], 0, "no Pause NMI on Game Gear");
    // The Game Gear I/O chip decodes the pad and control ports fully.
    let h = &mut m.hw;
    assert_eq!(h.input(0xc2), 0xff, "only $C0/$C1/$DC/$DD read the pads");
    assert_eq!(h.input(0xdc), h.input(0xc0));
    h.output(0x07, 0x00);
    assert_eq!(h.io_ctrl, 0xff, "$07 is not $3F");
    h.output(0x3f, 0x55);
    assert_eq!(h.io_ctrl, 0x55);
}

#[test]
fn codemasters_mapper_is_detected_and_banks() {
    let mut rom = vec![0u8; 0x20000];
    for (bank, chunk) in rom.chunks_mut(0x4000).enumerate() {
        chunk[0x100] = bank as u8;
    }
    rom[0x7fe6..0x7fea].copy_from_slice(&[0x34, 0x12, 0xcc, 0xed]);
    let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    m.hw.write(0x8000, 6);
    m.hw.write(0x4000, 5);
    assert_eq!(
        (m.hw.read(0x8100), m.hw.read(0x4100), m.hw.read(0x0100)),
        (6, 5, 0)
    );
}

#[test]
fn tms9918_graphics_mode_1_and_sprites() {
    let mut v = Vdp::new(Kind::Tms, false);
    for (reg, val) in [
        (0, 0),
        (1, 0xc0),
        (2, 0x0e),
        (3, 0x80),
        (4, 0),
        (5, 0x76),
        (6, 3),
        (7, 0x04),
    ] {
        v.write_ctrl(val);
        v.write_ctrl(0x80 | reg);
    }
    v.vram[0x3800] = 1; // name (0,0) = pattern 1
    v.vram[0x0008..0x0010].fill(0xf0);
    v.vram[0x2000] = 0x6c; // patterns 0-7: fg 6 (red) bg 12 (green)
    v.vram[0x3b00..0x3b05].copy_from_slice(&[15, 40, 0, 15, 0xd0]);
    v.vram[0x1800] = 0x80;
    v.render_line(0);
    v.parse_sprites(15);
    v.render_line(16);
    assert_eq!(v.frame[0], 0xd4524d);
    assert_eq!(v.frame[4], 0x21b03b);
    assert_eq!(v.frame[16 * MAX_W + 40], 0xffffff, "sprite");
    assert_eq!(
        v.frame[16 * MAX_W + 41],
        0x21b03b,
        "transparent sprite pixel shows name 0"
    );
}

#[test]
fn sg1000_smoke_rom_renders_tms_graphics_and_pauses() {
    let mut m = Sms::new(Model::Sg1000, SG, false).unwrap();
    run(&mut m, 60);
    assert_eq!(m.hw.vdp.view(), (0, 0, 256, 192));
    assert!(
        (58..=60).contains(&m.hw.ram[0]),
        "frame IRQs {}",
        m.hw.ram[0]
    );
    assert_eq!(pixel(&m, 64, 32), 0xd4524d);
    assert_eq!(pixel(&m, 128, 32), 0x21c842);
    assert_eq!(pixel(&m, 100, 80), 0xffffff, "sprite");
    assert_eq!(pixel(&m, 0, 0), 0, "pattern 0 background colour 1");
    assert!(m.hw.sram.is_empty());
    assert!(m.audio.iter().any(|&s| s != m.audio[0]), "PSG tone");
    m.hw.buttons[0] = button::START;
    run(&mut m, 1);
    assert_eq!(m.hw.ram[3], 1, "Pause NMI");
}

#[test]
fn paddle_sports_pad_and_phaser_ports() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    let h = &mut m.hw;
    h.devices = [Device::Paddle, Device::SportsPad];
    h.analog = [(0xa5, 0), (0x3c, 0x7e)];
    h.buttons = [button::B, button::C];
    // Export paddle: TH output high selects the high nibble, low selects the low one.
    h.output(0x3f, 0xfd);
    assert_eq!(h.input(0xdc) & 0x3f, 0x2a, "high nibble, button 1 low");
    h.output(0x3f, 0xdd);
    assert_eq!(h.input(0xdc) & 0x3f, 0x05, "low nibble, TR low");
    // Sports Pad: each port-B TH edge advances X hi, X lo, Y hi, Y lo.
    let mut seq = vec![];
    for v in [0x77, 0xf7, 0x77, 0xf7] {
        h.output(0x3f, v);
        seq.push((h.input(0xdc) >> 6) | (h.input(0xdd) & 3) << 2);
    }
    assert_eq!(seq, [0x3, 0xc, 0x7, 0xe]);
    assert_eq!(
        h.input(0xdd) & 0x0c,
        0x04,
        "button 2 (TR) low, button 1 high"
    );
    // Phaser on port A: TH reads low near the beam; the second hit latches H.
    h.devices = [Device::Phaser, Device::Pad];
    h.output(0x3f, 0xff);
    h.line = 40;
    h.line_cycle = 0;
    h.gun_xy[0] = (h.h_counter() as i16 * 2, 42);
    assert_eq!(h.input(0xdd) & 0x40, 0, "TH low on the spot");
    h.input(0xdd);
    let x = (h.gun_xy[0].0 >> 1) as u8;
    assert_eq!(h.input(0x7f), x.wrapping_add(20), "X / 2 + 20");
    h.gun_xy[0] = (-1000, -1000);
    assert_eq!(h.input(0xdd) & 0x40, 0x40);
    let s = m.save_state();
    assert!(m.load_state(&s));
}

#[test]
fn terebi_oekaki_tablet_and_crc() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    let mut m = Sms::new(Model::Sg1000, SG, false).unwrap();
    assert!(
        m.hw.tablet.is_none(),
        "only the Terebi Oekaki cartridge has the tablet"
    );
    m.hw.tablet = Some(TABLET_RESET);
    m.hw.analog[0] = (0x12, 0x34);
    assert_eq!(m.hw.read(0x8000), 0x81, "busy, pen up");
    assert_eq!(m.hw.read(0xa000), 0x34, "Y axis after reset");
    m.hw.write(0x6000, 1);
    m.hw.buttons[0] = button::B;
    assert_eq!(m.hw.read(0x8000), 0x80, "busy after axis write, pen down");
    assert_eq!(m.hw.read(0xa000), 0x12, "X axis");
    assert_eq!(m.hw.read(0x8000), 0x00);
    let s = m.save_state();
    m.hw.write(0x6000, 0);
    assert!(m.load_state(&s));
    assert_eq!(m.hw.tablet, Some((0, false)));
}

#[test]
fn graphic_board_nibble_sequence() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    let h = &mut m.hw;
    h.set_device(0, Device::GraphicBoard);
    h.analog[0] = (0xab, 0xcd);
    h.buttons[0] = 4;
    assert_eq!(h.input(0xdc) & 0x3f, 0x20, "busy while TR is high");
    let mut seq = vec![];
    for v in [0x2c, 0x0c, 0x2c, 0x0c, 0x2c, 0x0c, 0x2c] {
        h.output(0x3f, v);
        seq.push(h.input(0xdc) & 0x0f);
    }
    assert_eq!(
        seq,
        [0xb, 0xf, 0xf, 0xa, 0xb, 0xc, 0xd],
        "buttons, ID, X, Y"
    );
}

#[test]
fn master_tap_selects_pads_on_th_falling() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    let h = &mut m.hw;
    h.set_device(0, Device::MasterTap);
    h.tap_pads[..4].copy_from_slice(&[button::UP, button::DOWN, button::LEFT, button::RIGHT]);
    h.output(0x3f, 0x2d);
    let mut seq = vec![h.input(0xdc) & 0x0f];
    for v in [0x0d, 0x2d, 0x0d, 0x2d, 0x0d, 0x2d, 0x0d] {
        h.output(0x3f, v);
        seq.push(h.input(0xdc) & 0x0f);
    }
    assert_eq!(seq, [0xe, 0xd, 0xd, 0xb, 0xb, 0x7, 0x7, 0xe]);
    let s = m.save_state();
    assert!(m.load_state(&s));
}

#[test]
fn port_3e_disables_cartridge_and_io_on_master_system_only() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    let first = SMS[0];
    m.hw.output(0x3e, 0xe8);
    assert_eq!(m.hw.read(0x0000), 0xff, "cartridge disabled");
    m.hw.ram[0] = 0x5a;
    assert_eq!(m.hw.read(0xc000), 0x5a, "work RAM still enabled");
    m.hw.output(0x3e, 0xac);
    assert_eq!(m.hw.read(0x0000), first);
    assert_eq!(m.hw.input(0xdc), 0xff, "I/O chip disabled");
    let state = m.save_state();
    m.hw.output(0x3e, 0xa8);
    assert!(m.load_state(&state));
    assert_eq!(m.hw.mem_ctrl, 0xac);

    let mut gg = Sms::new(Model::GameGear, GG, false).unwrap();
    gg.hw.output(0x3e, 0xe8);
    assert_eq!(gg.hw.read(0x0000), GG[0], "Game Gear ignores port $3E");
}

#[test]
fn frame_flag_rises_after_the_first_vblank_line() {
    let mut v = Vdp::new(Kind::Sms, false);
    v.start_line(192, false);
    assert_eq!(v.read_status() & 0x80, 0);
    v.start_line(193, false);
    assert_ne!(v.read_status() & 0x80, 0);
}

#[test]
fn bios_less_power_on_matches_gpgx() {
    assert_eq!(
        Vdp::new(Kind::Sms, false).regs[..7],
        [0x36, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff]
    );
    assert_eq!(Vdp::new(Kind::Gg, false).regs[2], 0xff);
    let mut m = Sms::new(Model::MasterSystem, &[0; 0x8000], false).unwrap();
    assert!(m.hw.mapper == Mapper::None, "48 KiB or less has no mapper");
    let z = &m.z80;
    assert_eq!((z.a, z.f, z.sp, z.bc(), z.hl()), (0, 0x40, 0xdff0, 0, 0));
    (m.z80.a, m.z80.f, m.z80.sp, m.z80.pc) = (1, 2, 0x1234, 0x100);
    m.reset();
    let z = &m.z80;
    assert_eq!(
        (z.a, z.f, z.sp, z.pc),
        (1, 2, 0x1234, 0),
        "reset keeps AF, SP"
    );
}

#[test]
fn sprites_overflow_while_the_display_is_off() {
    // Power-on registers: Mode 4, display off, SAT at $3F00 (all Y = 0).
    let mut v = Vdp::new(Kind::Sms, false);
    v.render_line(0);
    assert_eq!(
        v.read_status() & 0x40,
        0,
        "flag comes one line after parsing"
    );
    v.render_line(1);
    assert_ne!(v.read_status() & 0x40, 0, "nine sprites on line 1");
}

#[test]
fn height_changes_take_effect_next_frame() {
    let mut v = Vdp::new(Kind::Sms, false);
    assert_eq!(v.begin_frame(), 192);
    v.regs[0] |= 6;
    v.regs[1] |= 0x10;
    assert_eq!(v.view().3, 192, "latched for the current frame");
    assert_eq!(v.begin_frame(), 224);
}

#[test]
fn fm_test_rom_plays_and_replays_on_a_japanese_master_system() {
    let mut rom = vec![0; 0x4000];
    let mut code = Vec::new();
    let mut out = |port, value| code.extend([0x3e, value, 0xd3, port]); // LD A,n / OUT (n),A
    out(0xf2, 1);
    for (reg, value) in [(0x30, 0x30), (0x10, 0xb0), (0x20, 0x19)] {
        out(0xf0, reg);
        out(0xf1, value);
    }
    code.extend([0xdb, 0xf2, 0x32, 0, 0xc0, 0x76]); // save detection result, HALT
    rom[..code.len()].copy_from_slice(&code);
    let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    run(&mut m, 3);
    assert_eq!(m.hw.ram[0], 1);
    assert!(m.audio.iter().any(|s| *s != 0));
    m.audio.clear();
    let state = m.save_state();
    run(&mut m, 2);
    let expected = std::mem::take(&mut m.audio);
    assert!(m.load_state(&state));
    run(&mut m, 2);
    assert_eq!(m.audio, expected);
    m.set_fm(Some(false));
    m.reset();
    m.audio.clear();
    run(&mut m, 3);
    assert_eq!(m.hw.ram[0], 0);
    assert!(m.audio.iter().all(|s| *s == 0));
}

#[test]
fn fm_port_decode_and_psg_mute_follow_the_board() {
    for japan in [true, false] {
        let force = Overrides {
            japan: Some(japan),
            pal: Some(false),
            ..Overrides::default()
        };
        let mut m = Sms::new_with(Model::MasterSystem, SMS, force).unwrap();
        m.hp.bypass = true; // check the mix itself
        m.set_fm(Some(true));
        m.hw.psg.write(0x90); // full-volume PSG channel at period 0
        m.hw.output(0x3e, 0xac); // remove pad contribution on the export board
        for value in 0..4 {
            m.hw.output(if japan { 0xf2 } else { 0xc3 }, value);
            m.hw.apply_audio_write();
            assert_eq!(
                m.hw.input(0xf2),
                if japan { value } else { 0xf8 | value & 1 }
            );
            // Let the band-limited PSG impulse settle past the change.
            m.clock_audio(SAMPLE_CYCLES * 40);
            m.audio.clear();
            m.clock_audio(SAMPLE_CYCLES * 4);
            assert_eq!(
                m.audio.iter().all(|s| *s == 0),
                japan && matches!(value, 1 | 2)
            );
        }
        m.hw.output(0x3e, 0xa8);
        m.hw.buttons[0] = button::UP;
        assert_eq!(m.hw.input(0xc4), if japan { 0xff } else { m.hw.pad_dc() });
        if !japan {
            assert_eq!(m.hw.input(0xc0), m.hw.pad_dc() & 0xf9);
        }
    }
}

#[test]
fn psg_mix_has_gpgx_level_and_no_dc() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.hp.bypass = true;
    for v in [0x8f, 0x3f, 0x90] {
        m.hw.psg.write(v); // tone 0 at the lowest pitch, full volume
    }
    m.audio.clear();
    m.clock_audio(SAMPLE_CYCLES * 4000);
    let left = |m: &Sms| m.audio.iter().step_by(2).copied().collect::<Vec<_>>();
    let mut l = left(&m);
    l.sort_unstable();
    assert_eq!((l[l.len() / 4], l[l.len() * 3 / 4]), (0, 4200));
    m.hp.bypass = false;
    m.audio.clear();
    m.clock_audio(SAMPLE_CYCLES * 40_000);
    let tail: Vec<i64> = left(&m)[30_000..].iter().map(|&s| s as i64).collect();
    let mean = tail.iter().sum::<i64>() / tail.len() as i64;
    assert!(mean.abs() < 50, "mean {mean}");
}

#[test]
fn state_of_version_7_loads_without_the_output_filter() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    run(&mut m, 3);
    let mut old = m.save_state();
    // Strip the 2-byte Z80 MEMPTR now inside Z80::save().
    let mut z = StateWriter::new();
    m.z80.save(&mut z);
    let wz_at = 8 + z.buf.len() - 2;
    old.drain(wz_at..wz_at + 2);
    // Replace the v11 VDP sprite block (2 slots of 8x4 + 2 counts + ovr + spr_col = 2*(8*(4+4))+6+1+2)
    // with the v7 single-slot layout (8*(4+3) + 1 + 1) using exact Vdp::save() location.
    let mut vw = StateWriter::new();
    m.hw.vdp.save(&mut vw);
    let vdp_at = old
        .windows(vw.buf.len())
        .position(|w| w == vw.buf.as_slice())
        .expect("vdp bytes in state");
    // In v11 Vdp::save, the tail after `line_pending` is:
    //   16 * (4-byte len + 4-byte entry) = 128, 4+2 (obj_count), 1 (spr_ovr), 2 (spr_col), 2 (height) = 139 bytes.
    // In v7..v10 Vdp::save, the tail after `line_pending` is:
    //   8 * (4-byte len + 3-byte entry) = 56, 1 (obj_count), 1 (spr_ovr), 2 (height) = 60 bytes.
    let tail_at = vdp_at + vw.buf.len() - 139;
    let mut leg = StateWriter::new();
    for i in 0..8 {
        let e = &old[tail_at + i * 8 + 4..tail_at + i * 8 + 7];
        leg.bytes(e);
    }
    leg.u8(old[tail_at + 128 + 4]); // obj_count[0]
    leg.bool(old[tail_at + 134] != 0); // spr_ovr
    leg.u16(u16::from_le_bytes([old[tail_at + 137], old[tail_at + 138]])); // height
    old.splice(tail_at..tail_at + 139, leg.buf);
    // Strip gg_io(4+6=10), fm_delay, psg_blip, and output filter(24).
    old.truncate(old.len() - 10 - (blip::DELAY * 8 + 1) - (1 + 4 * 4 + blip::WIDTH * 8) - 24);
    // Versions 6-8 keep a first-frame flag before the frame count and FM.
    let mut fm = StateWriter::new();
    m.hw.fm.save(&mut fm);
    let at = old.len() - fm.buf.len() - 6 - 8;
    old.insert(at, 0);
    old[7] = 7;
    let mut n = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    assert!(n.load_state(&old));
    assert_eq!(n.hw.ram, m.hw.ram);
    old[7] = 11;
    assert!(!n.load_state(&old));
}

fn cart(console: Console, board: Board) -> carts::Cart {
    carts::Cart {
        console,
        board,
        region: Region::Japan,
        fm: false,
        glasses: false,
        device: None,
    }
}

fn with(file: Model, rom: &[u8], c: carts::Cart) -> Sms {
    Sms::with_cart(file, rom, Overrides::default(), |_| Some(c)).unwrap()
}

#[test]
fn cartridge_database_entries() {
    let c = carts::find(0x092f_29d6).unwrap();
    assert_eq!(
        (c.console, c.board, c.region),
        (Console::Sg1000, Board::Ram8K, Region::Japan),
        "The Castle"
    );
    assert_eq!(
        carts::find(0x5359_762d).unwrap().device,
        Some(Device::Phaser)
    );
    let c = carts::find(0xfbe5_cfbb).unwrap();
    assert!(
        c.glasses && c.device == Some(Device::Phaser),
        "Missile Defense 3-D"
    );
    let c = carts::find(0x578a_8a38).unwrap();
    assert_eq!((c.board, c.console), (Board::Eeprom, Console::GameGear));
    assert_eq!(
        carts::find(0x5984_0fd6).unwrap().console,
        Console::GameGearSms
    );
    assert_eq!(carts::find(0x7f7f_009d).unwrap().console, Console::Sg1000II);
    assert!(carts::find(0x679e_1676).unwrap().fm, "Wonder Boy III");
    assert!(carts::find(0).is_none());
}

#[test]
fn sg1000_cartridge_ram_and_console_ram_sizes() {
    // The Castle: 8 KiB at $8000-$BFFF, mirrored, after the console's RAM.
    let mut m = with(Model::Sg1000, SG, cart(Console::Sg1000, Board::Ram8K));
    let h = &mut m.hw;
    assert_eq!(h.ram.len(), 0x4000);
    h.write(0x8001, 0x5a);
    assert_eq!((h.read(0xa001), h.ram[0x2001]), (0x5a, 0x5a));
    h.write(0xc001, 0x11);
    assert_eq!(
        (h.read(0xc401), h.ram[1]),
        (0x11, 0x11),
        "1 KiB console RAM"
    );
    // Othello: 2 KiB, mirrored.
    let mut m = with(Model::Sg1000, SG, cart(Console::Sg1000, Board::Ram2K));
    assert_eq!(m.hw.ram.len(), 0x2800);
    m.hw.write(0x8802, 0x33);
    assert_eq!((m.hw.read(0xb002), m.hw.ram[0x2002]), (0x33, 0x33));
    // RAM adapter A: 8 KiB at $2000-$3FFF on an SG-1000 II.
    let mut m = with(Model::Sg1000, SG, cart(Console::Sg1000II, Board::Ram8KLow));
    let h = &mut m.hw;
    h.write(0x3003, 0x44);
    assert_eq!((h.read(0x3003), h.ram[0x3003]), (0x44, 0x44));
    h.write(0xc7ff, 0x22);
    assert_eq!(
        (h.read(0xcfff), h.ram[0x7ff]),
        (0x22, 0x22),
        "2 KiB console RAM"
    );
    // RAM adapter B: 8 KiB console RAM; the plain SG-1000 II has 2 KiB.
    let m = with(
        Model::Sg1000,
        SG,
        cart(Console::Sg1000IIRam, Board::NoMapper),
    );
    assert_eq!(m.hw.ram.len(), 0x2000);
    let mut m = with(Model::Sg1000, SG, cart(Console::Sg1000II, Board::NoMapper));
    assert_eq!(m.hw.ram.len(), 0x800);
    run(&mut m, 30);
    assert_eq!(m.hw.vdp.view(), (0, 0, 256, 192));
}

#[test]
fn roms_without_a_mapper_mirror_like_gpgx() {
    // Each byte holds its 1 KiB page number.
    let rom: Vec<u8> = (0..0xa000u32).map(|a| (a >> 10) as u8).collect();
    let mut m = Sms::new(Model::Sg1000, &rom[..0x2000], false).unwrap();
    assert_eq!(m.hw.read(0x2400), 1, "8 KiB repeats through $7FFF");
    assert_eq!(m.hw.read(0x7c00), 7);
    assert_eq!(m.hw.read(0x8000), 0xff, "nothing past 32 KiB");
    let mut m = Sms::new(Model::Sg1000, &rom, false).unwrap();
    assert_eq!(m.hw.read(0x9c00), 39);
    assert_eq!(m.hw.read(0xa000), 32, "the 8 KiB past 32 KiB repeat");
}

#[test]
fn database_sets_peripheral_region_and_console() {
    let mut c = cart(Console::MasterSystem, Board::Sega);
    (c.region, c.device) = (Region::Europe, Some(Device::Phaser));
    let m = with(Model::MasterSystem, SMS, c);
    assert!(m.pal() && !m.hw.japan, "Europe: 50 Hz export console");
    assert_eq!(m.hw.devices, [Device::Phaser, Device::Pad]);
    let force = Overrides {
        model: None,
        console: None,
        japan: Some(true),
        pal: Some(false),
    };
    let m = Sms::with_cart(Model::MasterSystem, SMS, force, |_| Some(c)).unwrap();
    assert!(!m.pal() && m.hw.japan, "the frontend's region wins");
    // A Game Gear file the database lists as a Master System game.
    let m = with(
        Model::GameGear,
        SMS,
        cart(Console::MasterSystem, Board::Sega),
    );
    assert_eq!(m.hw.model, Model::MasterSystem);
    // A forced Game Gear runs other cartridges in Master System mode.
    let force = Overrides {
        model: Some(Model::GameGear),
        ..Overrides::default()
    };
    let m = Sms::new_with(Model::MasterSystem, SMS, force).unwrap();
    assert!(m.hw.model == Model::GameGear && m.hw.gg_sms);
}

#[test]
fn game_gear_runs_sms_mode_cartridges_like_a_master_system() {
    let mut m = with(
        Model::GameGear,
        SMS,
        cart(Console::GameGearSms, Board::Sega),
    );
    assert_eq!(m.hw.ram[0], 0, "no Master System BIOS value");
    run(&mut m, 60);
    assert_eq!(m.hw.vdp.view(), (0, 0, 256, 192));
    assert_eq!(pixel(&m, 64, 32), 0xff0000, "Master System CRAM");
    assert_eq!(pixel(&m, 100, 80), 0x0000ff, "sprite");
    assert_eq!(m.hw.input(0), 0xff, "no Game Gear registers");
    m.hw.buttons[0] = button::START;
    run(&mut m, 2);
    m.hw.buttons[0] = 0;
    run(&mut m, 1);
    assert_eq!(m.hw.ram[3], 1, "Start is Pause");
}

#[test]
fn glasses_games_skip_left_lens_frames() {
    let mut c = cart(Console::MasterSystem, Board::Sega);
    c.glasses = true;
    let mut m = with(Model::MasterSystem, SMS, c);
    run(&mut m, 30);
    m.hw.vdp.frame.fill(7);
    m.hw.ram[0x1ffb] = 1;
    run(&mut m, 1);
    assert!(
        m.hw.vdp.frame.iter().all(|&p| p == 7),
        "left lens: not drawn"
    );
    m.hw.ram[0x1ffb] = 0;
    run(&mut m, 1);
    assert_eq!(pixel(&m, 64, 32), 0xff0000);
}

#[cfg(any(feature = "libretro", feature = "player"))]
#[test]
fn glasses_games_draw_the_frames_a_frontend_skips() {
    // A left-lens frame shows the previous picture, so the right-lens frame
    // before it is drawn even when the frontend skips it.
    let mut c = cart(Console::MasterSystem, Board::Sega);
    c.glasses = true;
    let mut machine = crate::machine::Machine::Ms(Box::new(with(Model::MasterSystem, SMS, c)));
    machine.set_draw(false);
    let crate::machine::Machine::Ms(m) = &mut machine else {
        unreachable!()
    };
    run(m, 30);
    m.hw.vdp.frame.fill(7);
    run(m, 1);
    m.hw.ram[0x1ffb] = 1;
    run(m, 1);
    assert_eq!(pixel(m, 64, 32), 0xff0000, "the skipped right-lens frame");
}

#[test]
fn original_master_system_has_the_315_5124_vdp_and_an_open_bus() {
    // Japanese SMS1: an unused port returns the instruction's last byte.
    let mut rom = vec![0; 0x8000];
    rom[1] = 0xde;
    let mut m = with(
        Model::MasterSystem,
        &rom,
        cart(Console::MasterSystem, Board::Sega),
    );
    assert!(m.hw.vdp.sms1);
    m.hw.read(1);
    assert_eq!(m.hw.input(0xde), 0xde, "keyboard port: open bus");
    assert_eq!(m.hw.input(0x3e), 0xde);
    assert_eq!(m.hw.input(0xdc), 0xff, "pads");
    let mut m = with(
        Model::MasterSystem,
        &rom,
        cart(Console::MasterSystem2, Board::Sega),
    );
    assert!(!m.hw.vdp.sms1);
    m.hw.read(1);
    assert_eq!(m.hw.input(0xde), 0xff);

    // Tile 1 is solid colour 1 in bitplane 0, tile 2 in bitplane 0 too.
    let line = |sms1: bool, r2: u8, r3: u8, tile_row16: u8| {
        let mut v = Vdp::new(Kind::Sms, false);
        v.sms1 = sms1;
        (v.regs[1], v.regs[2], v.regs[3]) = (0xc0, r2, r3);
        v.cram[1] = 0x03;
        for t in [1, 2] {
            for y in 0..8 {
                v.vram[t * 32 + y * 4] = 0xff;
            }
        }
        v.vram[0x3800..0x3840]
            .iter_mut()
            .step_by(2)
            .for_each(|e| *e = 1);
        v.vram[0x3c00..0x3c40]
            .iter_mut()
            .step_by(2)
            .for_each(|e| *e = tile_row16);
        v.render_line(128);
        v.frame[128 * MAX_W + 64]
    };
    let red = 0xff0000;
    assert_eq!(line(false, 0xfe, 0xff, 0), 0, "SMS2: row 16 is at $3C00");
    assert_eq!(
        line(true, 0xfe, 0xff, 0),
        red,
        "register 2 bit 0 masks bit 10"
    );
    assert_eq!(line(true, 0xff, 0xff, 0), 0);
    assert_eq!(line(false, 0xff, 0xfe, 2), red);
    assert_eq!(line(true, 0xff, 0xfe, 2), 0, "register 3 masks the tile");

    let mut v = Vdp::new(Kind::Sms, false);
    (v.regs[0], v.regs[1]) = (0x06, 0x10);
    assert_eq!(v.active_lines(), 224);
    v.sms1 = true;
    assert_eq!(v.active_lines(), 192, "no 224-line mode");
}

#[test]
fn mode4_height_fine_hscroll_scol_and_hblank_redraws() {
    let mut v = Vdp::new(Kind::Sms, false);
    // Both M1 and M3 set (0x1e) is 192 lines, not 224 (fixes Gemitas).
    (v.regs[0], v.regs[1]) = (0x06, 0x18);
    assert_eq!(v.active_lines(), 192);
    (v.regs[0], v.regs[1]) = (0x06, 0x08);
    assert_eq!(v.active_lines(), 240);
    (v.regs[0], v.regs[1]) = (0x06, 0x10);
    assert_eq!(v.active_lines(), 224);

    // Fine HScroll: pixels 0..shift are palette 0, NOT wrapped from column 31.
    let mut v = Vdp::new(Kind::Sms, false);
    (v.regs[0], v.regs[1], v.regs[2], v.regs[8]) = (0x04, 0x40, 0x0e, 3);
    v.cram[0] = 0x03; // palette 0 = red
    v.cram[1] = 0x0c; // palette 1 = green
    for row in 0..8 {
        v.vram[32 + row * 4] = 0xff; // tile 1 = color 1 everywhere
    }
    for col in 0..32 {
        v.vram[0x3800 + col * 2] = 1;
    }
    v.render_line(0);
    assert_eq!(v.frame[0], 0xff0000, "pixels 0..3 use palette 0");
    assert_eq!(v.frame[2], 0xff0000);
    assert_eq!(v.frame[3], 0x00ff00, "tiles start at x = shift");

    // Cycle-accurate Mode 4 SCOL deferral until collision H-counter.
    let mut v = Vdp::new(Kind::Sms, false);
    (v.regs[0], v.regs[1], v.regs[5], v.regs[6]) = (0x04, 0x40, 0x7f, 0x00);
    for row in 0..8 {
        v.vram[32 + row * 4] = 0xff;
    }
    // Two overlapping sprites at x = 80 -> collision at sx = 80, col_hc = (80 + 13) >> 1 = 46 (0x2e).
    v.vram[0x3f00] = 0xff;
    v.vram[0x3f01] = 0xff;
    v.vram[0x3f02] = 0xd0;
    v.vram[0x3f80..0x3f84].copy_from_slice(&[80, 1, 80, 1]);
    v.parse_sprites(-1);
    v.render_line(0);
    assert_eq!(
        v.read_status_at(0, 0x20) & 0x20,
        0,
        "SCOL deferred before pixel"
    );
    assert_ne!(
        v.read_status_at(0, 0x2e) & 0x20,
        0,
        "SCOL visible at collision pixel"
    );
    assert_eq!(
        v.read_status_at(0, 0x30) & 0x20,
        0,
        "SCOL cleared once read"
    );

    // Line-interrupt counter: does not decrement on line == active, reloads only on total - 1.
    let mut v = Vdp::new(Kind::Sms, false);
    v.regs[0] = 0x14;
    v.regs[10] = 2;
    v.start_line(261, false); // reload = 2
    assert!(!v.start_line(0, false)); // 2 -> 1
    assert!(!v.start_line(1, false)); // 1 -> 0
    assert!(v.start_line(2, false)); // 0 -> IRQ, reload = 2
    v.read_status();
    // On line == active (192) when counter != 0, counter stays unchanged (not decremented).
    v.start_line(192, false);
    assert!(!v.start_line(193, false));
}

#[test]
fn tms_transparent_sprites_and_4k_16k_swizzle() {
    let mut v = Vdp::new(Kind::Tms, false);
    (v.regs[1], v.regs[5], v.regs[6]) = (0xc0, 0x76, 0x03);
    v.vram[0x1800] = 0xff;
    // Sprite 0 is color 0 (transparent), Sprite 1 is color 15 (white) at same X=40.
    v.vram[0x3b00..0x3b09].copy_from_slice(&[15, 40, 0, 0, 15, 40, 0, 15, 0xd0]);
    v.parse_sprites(15);
    v.render_line(16);
    assert_eq!(v.frame[16 * MAX_W + 40], 0xffffff);
    assert_eq!(v.read_status() & 0x20, 0, "color-0 sprite does not collide");

    // 4K -> 16K -> 4K VRAM swizzle round-trip on R1 bit 7 toggle.
    let mut v = Vdp::new(Kind::Tms, false);
    for (i, b) in v.vram.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(37).wrapping_add((i >> 8) as u8);
    }
    let orig = v.vram.clone();
    v.write_ctrl(0x80);
    v.write_ctrl(0x81);
    assert_ne!(v.vram, orig, "4K->16K rearranged VRAM");
    v.write_ctrl(0x00);
    v.write_ctrl(0x81);
    assert_eq!(v.vram, orig, "16K->4K is exact inverse");
}

#[test]
fn codemasters_ram_sega_c000_ram_mark3_ports_and_gg_io() {
    // Codemasters starts at banks [0, 1, 0] and maps 8 KiB cart RAM at $A000-$BFFF when bank1 bit 7 is set.
    let mut rom = vec![0u8; 0x20000];
    for (bank, chunk) in rom.chunks_mut(0x4000).enumerate() {
        chunk[0x100] = bank as u8;
    }
    rom[0x7fe6..0x7fea].copy_from_slice(&[0x34, 0x12, 0xcc, 0xed]);
    let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    assert_eq!(m.hw.read(0x8100), 0, "Codemasters slot 2 starts at bank 0");
    m.hw.write(0x4000, 0x81);
    m.hw.write(0xa005, 0x5c);
    assert_eq!(
        m.hw.read(0xa005),
        0x5c,
        "Codemasters 8 KiB cart RAM at $A000-$BFFF"
    );

    // Sega $FFFC bit 4 maps lower 16 KiB cart RAM at $C000-$FFFF.
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.hw.ram[0x10] = 0x11;
    m.hw.write(0xfffc, 0x10);
    m.hw.write(0xc010, 0x22);
    assert_eq!(m.hw.read(0xc010), 0x22);
    assert_eq!(
        m.hw.ram[0x10], 0x11,
        "internal work RAM untouched while cart RAM mapped"
    );
    m.hw.write(0xfffc, 0x00);
    assert_eq!(m.hw.read(0xc010), 0x11);

    // Mark III: blank VDP regs, FM-70 auto-disables pads on read, ignores $3E/$3F.
    let force = Overrides {
        console: Some(Console::MarkIII),
        ..Overrides::default()
    };
    let mut m3 = Sms::new_with(Model::MasterSystem, SMS, force).unwrap();
    assert!(m3.hw.mark3 && m3.hw.vdp.sms1);
    assert_eq!(m3.hw.vdp.regs[..7], [0; 7]);
    m3.set_fm(Some(true));
    m3.hw.buttons[0] = button::UP;
    m3.hw.output(0xf2, 1);
    m3.hw.apply_audio_write();
    assert_eq!(m3.hw.input(0xf2), 0xf9, "FM-70 disables pads on read");
    assert_eq!(m3.hw.input(0xdc), m3.hw.pad_dc());

    // Game Gear writable I/O ports $01-$05 and SG-1000 unused $40-$7F.
    let mut gg = Sms::new(Model::GameGear, GG, false).unwrap();
    gg.hw.output(0x02, 0x00);
    gg.hw.output(0x01, 0x5a);
    gg.hw.output(0x03, 0xa5);
    gg.hw.output(0x05, 0xff);
    assert_eq!(
        (
            gg.hw.input(1),
            gg.hw.input(2),
            gg.hw.input(3),
            gg.hw.input(5)
        ),
        (0x5a, 0x00, 0xa5, 0xf8)
    );
    let mut sg = Sms::new(Model::Sg1000, SG, false).unwrap();
    assert_eq!(sg.hw.input(0x7e), 0xff, "SG-1000 has no V-counter port");

    // SportsPad nibble counter survives save/load without % 3 corruption.
    let mut sp = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    sp.hw.set_device(0, Device::SportsPad);
    for _ in 0..3 {
        sp.hw.output(0x3f, 0x00);
        sp.hw.output(0x3f, 0x20);
    }
    let dev_before = sp.hw.dev;
    let state = sp.save_state();
    assert!(sp.load_state(&state));
    assert_eq!(sp.hw.dev, dev_before);
}

#[test]
fn skipped_frames_leave_the_machine_as_drawn_ones() {
    for (model, rom) in [
        (Model::MasterSystem, SMS),
        (Model::GameGear, GG),
        (Model::Sg1000, SG),
    ] {
        let mut drawn = Sms::new(model, rom, false).unwrap();
        let mut skipping = Sms::new(model, rom, false).unwrap();
        for frame in 0..180 {
            let skip = frame % 3 != 0;
            skipping.hw.vdp.skip_render = skip;
            drawn.run_frame();
            skipping.run_frame();
            assert_eq!(
                skipping.save_state(),
                drawn.save_state(),
                "{model:?} frame {frame}"
            );
            assert_eq!(
                std::mem::take(&mut skipping.audio),
                std::mem::take(&mut drawn.audio),
                "{model:?} frame {frame}"
            );
            if !skip {
                assert!(
                    skipping.hw.vdp.frame == drawn.hw.vdp.frame,
                    "{model:?} frame {frame}"
                );
            }
        }
    }
}
