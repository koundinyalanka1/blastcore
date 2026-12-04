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
    assert_eq!(h.input(0x7f), (h.gun_xy[0].0 >> 1) as u8);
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
    let m = Sms::new(Model::MasterSystem, &[0; 0x8000], false).unwrap();
    assert!(m.hw.mapper == Mapper::None, "48 KiB or less has no mapper");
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
        let mut m = Sms::new_with(Model::MasterSystem, SMS, false, Some(japan)).unwrap();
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
            // The first samples may still hold ticks from before the change.
            m.clock_audio(160);
            m.audio.clear();
            m.clock_audio(160);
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
    let l = left(&m);
    assert_eq!(
        (*l.iter().min().unwrap(), *l.iter().max().unwrap()),
        (0, 4200)
    );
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
    old.truncate(old.len() - 24);
    old[7] = 7;
    let mut n = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    assert!(n.load_state(&old));
    assert_eq!(n.hw.ram, m.hw.ram);
    old[7] = 9;
    assert!(!n.load_state(&old));
}
