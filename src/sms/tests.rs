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
fn port_timing_includes_prefixes_and_the_interrupt_delay_after_ei() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    for code in [
        [0xd3, 0x7f, 0, 0],    // OUT (n),A
        [0xdd, 0xdb, 0x7e, 0], // DD IN A,(n)
        [0xfd, 0xd3, 0x7f, 0], // FD OUT (n),A
        [0xed, 0x78, 0, 0],    // IN A,(C)
        [0xdd, 0xed, 0x79, 0], // DD OUT (C),A
        [0xfd, 0xed, 0xb3, 0], // FD OTIR
    ] {
        for pending in [false, true] {
            m.hw.ram[0] = 0xfb; // EI
            m.hw.ram[1..5].copy_from_slice(&code);
            m.hw.audio_write = None;
            m.hw.instr = (0, !pending);
            m.hw.line_cycle = 37;
            let cpu = &mut m.z80;
            cpu.reset();
            cpu.pc = 0xc000;
            cpu.irq = false;
            cpu.step(&mut m.hw);
            cpu.irq = pending;
            cpu.b = 2;
            cpu.c = 0x7f;
            cpu.step(&mut m.hw);
            assert_eq!(m.hw.instr, (0xc001, pending), "{code:x?}");
            let offset = if pending {
                0
            } else {
                crate::cpu::z80::base_cycles(code)
            };
            assert_eq!(m.hw.access(), 37 + offset, "{code:x?}");
        }
    }
}

#[test]
fn stack_writes_match_ordered_bus_writes_across_pages_and_mapper_registers() {
    for (model, rom) in [
        (Model::MasterSystem, SMS),
        (Model::GameGear, GG),
        (Model::Sg1000, SG),
    ] {
        let mut fast = Sms::new(model, rom, false).unwrap();
        let mut slow = fast.clone();
        for addr in [
            0xbfff_u16, 0xc000, 0xc3fe, 0xc3ff, 0xdfff, 0xffde, 0xffdf, 0xfffb, 0xfffc, 0xfffe,
            0xffff,
        ] {
            fast.hw.push_word(addr, 0x0318);
            slow.hw.write(addr.wrapping_add(1), 3);
            slow.hw.write(addr, 0x18);
            assert_eq!(fast.hw.read_map, slow.hw.read_map, "{model:?} {addr:x}");
            assert!(fast.save_state() == slow.save_state(), "{model:?} {addr:x}");
        }
    }
}

#[test]
fn pending_frame_irq_follows_register_writes_and_status_reads() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    let hw = &mut m.hw;
    hw.vdp.regs[1] &= !0x20;
    hw.vdp.set_frame_flag();
    for (enable, expected) in [(0x20, true), (0, false), (0x20, true)] {
        hw.vdp_ctrl_write(enable);
        assert_eq!(hw.vdp_irq, !expected, "first control byte");
        hw.vdp_ctrl_write(0x81);
        assert_eq!(hw.vdp_irq, expected, "register 1 committed");
    }
    assert_ne!(hw.vdp_status_read() & 0x80, 0);
    assert!(!hw.vdp_irq);
}

#[test]
#[cfg(not(any(feature = "trace", feature = "gpgx-parity")))]
fn halted_lines_match_single_steps_through_pause_and_interrupts() {
    for model in [Model::MasterSystem, Model::GameGear, Model::Sg1000] {
        for enable in [0xf3, 0xfb] {
            // DI or EI, then HALT until woken
            let mut rom = vec![0; 0x8000];
            rom[..6].copy_from_slice(&[enable, 0x76, 0x04, 0xc3, 0, 0]);
            rom[0x38..0x3e].copy_from_slice(&[0xdb, 0xbf, 0x0c, 0xfb, 0xed, 0x4d]);
            rom[0x66..0x69].copy_from_slice(&[0x14, 0xed, 0x45]);
            let mut fast = Sms::new(model, &rom, false).unwrap();
            fast.hw.vdp.regs[0] |= 0x10;
            fast.hw.vdp.regs[1] |= 0x20;
            fast.hw.vdp.regs[10] = 7;
            let mut slow = fast.clone();
            for frame in 0..4 {
                let pad = if frame == 1 { button::START } else { 0 };
                fast.hw.buttons[0] = pad;
                slow.hw.buttons[0] = pad;
                fast.run_frame();
                slow.run_lines::<false>();
                assert!(
                    fast.save_state() == slow.save_state(),
                    "{model:?} {enable:x} {frame}"
                );
                assert_eq!(fast.audio, slow.audio);
                assert!(fast.hw.vdp.frame == slow.hw.vdp.frame);
            }
        }
    }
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
    let buffer = m.hw.vdp.frame.as_ptr();
    let sram = m.hw.sram.as_ptr();
    let current = m.save_state();
    assert!(!m.load_state(&state[..state.len() - 1]));
    assert_eq!(m.save_state(), current, "failed load changed the machine");
    assert_eq!(m.hw.vdp.frame.as_ptr(), buffer);
    assert!(m.load_state(&state));
    assert_eq!(m.hw.vdp.frame.as_ptr(), buffer);
    assert_eq!(m.hw.vdp.frame, frame);
    assert_eq!(m.hw.sram.as_ptr(), sram);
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
fn game_gear_tms_modes_take_colours_from_the_second_cram_palette() {
    // Twisty (PD) draws in Graphics I on the Game Gear with colours from
    // CRAM: colour c is entry 16 + c and transparent pixels show entry
    // 16 + R7. The Master System VDP uses its fixed palette instead.
    for (kind, cram, want) in [
        (
            Kind::Gg,
            [0x00f, 0x0f0, 0xf00],
            [0xff0000, 0x00ff00, 0x0000ff],
        ),
        (
            Kind::GgSms,
            [0x03, 0x0c, 0x30],
            [0xff0000, 0x00ff00, 0x0000ff],
        ),
        (
            Kind::Sms,
            [0x03, 0x0c, 0x30],
            [0x550000, 0x005500, 0x000055],
        ),
    ] {
        let mut v = Vdp::new(kind, false);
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
        // Entries 22 (colour 6), 28 (colour 12) and 20 (backdrop 4).
        let mut entries = [0u16; 32];
        (entries[22], entries[28], entries[20]) = (cram[0], cram[1], cram[2]);
        v.write_ctrl(0);
        v.write_ctrl(0xc0);
        for e in entries {
            v.write_data(e as u8);
            if kind == Kind::Gg {
                v.write_data((e >> 8) as u8);
            }
        }
        v.vram[0x3800..0x3802].copy_from_slice(&[1, 8]); // names (0,0), (1,0)
        v.vram[0x0008..0x0010].fill(0xf0);
        v.vram[0x2000] = 0x6c; // patterns 0-7: fg 6, bg 12
        v.vram[0x2001] = 0x60; // patterns 8-15: fg 6, bg 0 (transparent)
        v.render_line(0);
        assert_eq!([v.frame[0], v.frame[4], v.frame[8]], want, "{kind:?}");
    }
}

#[test]
fn copier_headers_are_dropped_from_any_odd_number_of_512_byte_blocks() {
    // A 24 KiB SG-1000 dump behind a header is 49 blocks long.
    let mut file = vec![0u8; 512];
    file.extend_from_slice(&SG[..0x6000]);
    let m = Sms::new(Model::Sg1000, &file, false).unwrap();
    assert_eq!(m.hw.rom[..0x6000], SG[..0x6000]);
    // An odd number of blocks with "SEGA" at $100 has no header.
    let mut plain = SG[..0x6200].to_vec();
    plain[0x100..0x104].copy_from_slice(b"SEGA");
    let m = Sms::new(Model::Sg1000, &plain, false).unwrap();
    assert_eq!(m.hw.rom[..0x6200], plain[..]);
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
    // Timing a port access peeks at the instruction's bytes, which must not
    // count as a read of the tablet.
    assert_eq!(m.hw.peek_mem(0x8000, false), (0x80, true));
    assert_eq!(m.hw.tablet, Some((0, true)), "a peek leaves it busy");
    let (operand, tablet) = m.hw.peek_slow(0x8000, true);
    assert!(!tablet);
    assert_eq!(m.hw.read_arg(0x8000), operand);
    assert_eq!(m.hw.bus, operand);
    assert_eq!(m.hw.read_op(0x8000), operand);
    assert_eq!(m.hw.last_fetch, operand);
    assert_eq!(m.hw.tablet, Some((0, true)), "fetches leave it busy");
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
    m.hw.output(0x3e, 0xac);
    assert_eq!(m.hw.read(0x0000), SMS[0], "cartridge still enabled");
    assert_eq!(m.hw.input(0xdc), 0xff, "I/O chip disabled");
    let state = m.save_state();
    m.hw.output(0x3e, 0xa8);
    assert!(m.load_state(&state));
    assert_eq!(m.hw.mem_ctrl, 0xac);
    m.hw.output(0x3e, 0xe8);
    assert_eq!(m.hw.read(0x0000), 0xff, "cartridge disabled");
    m.hw.ram[0] = 0x5a;
    assert_eq!(m.hw.read(0xc000), 0x5a, "work RAM still enabled");

    let mut gg = Sms::new(Model::GameGear, GG, false).unwrap();
    gg.hw.output(0x3e, 0xe8);
    assert_eq!(gg.hw.read(0x0000), GG[0], "Game Gear ignores port $3E");
}

/// A boot ROM run as content (Hang-On's BIOS 3.4) switches off its own slot.
/// As in GPGX, the image then stays in the BIOS slot and the cartridge slot
/// is empty: data reads there return the last opcode byte and opcode
/// fetches read $FF.
#[test]
fn a_cartridge_that_switches_off_its_slot_becomes_the_bios() {
    let mut rom = vec![0u8; 0x8000];
    rom[0] = 0x5a;
    let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    #[rustfmt::skip]
    let program = [
        0x3e, 0xe8, 0xd3, 0x3e, // both slots off: the image moves to the BIOS slot
        0x3a, 0x00, 0x00, 0x47, // B = open bus, the opcode $3A
        0x3e, 0xe0, 0xd3, 0x3e, // BIOS slot on
        0x3a, 0x00, 0x00, 0x4f, // C = the image, now as the BIOS
        0x3e, 0xa8, 0xd3, 0x3e, // cartridge slot on: empty
        0xc3, 0x00, 0x00,       // JP $0000
    ];
    m.hw.ram[..program.len()].copy_from_slice(&program);
    m.z80.pc = 0xc000;
    for _ in 0..11 {
        m.z80.step(&mut m.hw);
    }
    assert_eq!((m.z80.b, m.z80.c, m.z80.pc), (0x3a, 0x5a, 0));
    m.z80.step(&mut m.hw);
    assert_eq!(m.z80.pc, 0x38, "an opcode fetch reads $FF: RST $38");

    let state = m.save_state();
    let mut n = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    assert!(n.load_state(&state));
    assert_eq!(n.hw.read(0x0000), 0xff, "the cartridge slot stays empty");
    n.reset();
    assert_eq!(n.hw.mem_ctrl, 0xe0, "reset maps the BIOS");
    assert_eq!(n.hw.read(0x0000), 0x5a);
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
    // RAM powers up with $F0 on a Mark III and a Japanese 60 Hz Master
    // System, which Korean games rely on; not on a Mega Drive's converter.
    let ram = |console, japan, pal| {
        let force = Overrides {
            console: Some(console),
            japan: Some(japan),
            pal: Some(pal),
            ..Default::default()
        };
        Sms::with_cart(Model::MasterSystem, SMS, force, |_| None)
            .unwrap()
            .hw
            .ram[0x100]
    };
    assert_eq!(ram(Console::MarkIII, true, false), 0xf0);
    assert_eq!(ram(Console::MasterSystem2, true, false), 0xf0);
    assert_eq!(ram(Console::MasterSystem2, true, true), 0);
    assert_eq!(ram(Console::MasterSystem2, false, false), 0);
    assert_eq!(ram(Console::MegaDrive, true, false), 0);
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
    for (r, d) in [(0, v.regs[0] | 6), (1, v.regs[1] | 0x10)] {
        v.write_ctrl(d);
        v.write_ctrl(0x80 | r);
    }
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

/// GPGX moves a level written between two PSG ticks to the next one, which
/// swallows a short pulse and stretches or trims the others.
#[test]
fn a_psg_level_sounds_from_the_clock_of_its_write() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.hw.instr = (0, true); // the writes come in the first clock
    for v in [0x8f, 0x3f] {
        m.hw.psg.write(v); // tone 0 at the lowest pitch, still silent
    }
    for (clocks, volume) in [(16 * 40 + 4, 0x90), (8, 0x9f)] {
        m.hw.audio_write = Some(AudioWrite::Psg(volume));
        m.sound_write(clocks, 0, 1, 0);
    }
    m.clock_audio(SAMPLE_CYCLES * 40);
    let heard = m.audio.iter().any(|&s| s != 0);
    assert_eq!(heard, !cfg!(feature = "gpgx-parity"));
}

/// GPGX mutes the FM sound back to the last write to the chip.
#[test]
fn enabling_idle_fm_does_not_create_a_click_or_shift_sample_delivery() {
    // Wait until the analysis window is full. OUT ($F2),A enables the
    // mixer in frame 5, without touching any voice or PSG register.
    let mut rom = vec![0; 0x4000];
    rom[..14].copy_from_slice(&[
        0xf3, 0x01, 0, 0x20, // DI / LD BC,$2000
        0x0b, 0x78, 0xb1, 0x20, 0xfb, // DEC BC / LD A,B / OR C / JR NZ,-5
        0x3e, 0, 0xd3, 0xf2, 0x76, // LD A,n / OUT ($F2),A / HALT
    ]);
    let mut muted = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    rom[10] = 1;
    let mut enabled = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    for m in [&mut muted, &mut enabled] {
        m.set_fm(Some(true));
    }
    for frame in 1..=16 {
        muted.run_frame();
        enabled.run_frame();
        assert_eq!(enabled.hw.audio_control & 1, u8::from(frame >= 5));
        assert_eq!(muted.hw.audio_control & 1, 0);
        assert!(!enabled.audio.is_empty());
        assert_eq!(enabled.audio, muted.audio);
        assert!(enabled.audio.iter().all(|&s| s == 0));
        muted.audio.clear();
        enabled.audio.clear();
    }
}

#[test]
fn an_fm_mute_spares_the_sound_before_it() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.set_fm(Some(true));
    m.hp.bypass = true;
    m.hw.audio_control = 1;
    for (reg, value) in [(0x30, 0x30), (0x10, 0x80), (0x20, 0x19)] {
        m.hw.fm.set(reg, value);
    }
    m.clock_audio(SAMPLE_CYCLES * 400);
    m.audio.clear();
    m.hw.instr = (0, true); // the write comes in the first clock
    m.hw.audio_write = Some(AudioWrite::Control(0));
    m.sound_write(SAMPLE_CYCLES * 400, 0, 1, 0);
    m.clock_audio(SAMPLE_CYCLES * 400);
    let heard: Vec<bool> = m
        .audio
        .chunks(80)
        .map(|part| part.iter().any(|&s| s != 0))
        .collect();
    // The filters hold the sound back by a few samples.
    assert_eq!(heard.len(), 20);
    assert!(heard[..10].iter().all(|&h| h), "{heard:?}");
    assert!(heard[11..].iter().all(|&h| !h), "{heard:?}");
}

/// GPGX drops what its FM chip ran past the end of a frame for a write in the
/// frame's last instruction, but the chip has moved on.
#[test]
fn the_fm_chip_keeps_time_across_frames() {
    let mut rom = vec![0; 0x8000];
    // DI / LD A,$30 / loop: OUT ($F0),A / OUT ($F1),A / JR loop
    rom[..9].copy_from_slice(&[0xf3, 0x3e, 0x30, 0xd3, 0xf0, 0xd3, 0xf1, 0x18, 0xfa]);
    let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
    m.set_fm(Some(true));
    let clocks = |m: &Sms| {
        let mut w = StateWriter::new();
        m.hw.fm.save(&mut w);
        // After the 64 registers, their length and the address.
        let samples = u32::from_le_bytes(w.buf[69..73].try_into().unwrap());
        u64::from(samples) * 72 + u64::from(m.hw.fm_cycles)
    };
    run(&mut m, 2);
    let start = (clocks(&m), m.z80.cycles);
    run(&mut m, 60);
    let (fm, cpu) = (clocks(&m) - start.0, m.z80.cycles - start.1);
    if cfg!(feature = "gpgx-parity") {
        assert!((cpu + 4..cpu + 60 * 6 * 4).contains(&fm), "{fm} {cpu}");
    } else {
        assert_eq!(fm, cpu);
    }
}

#[test]
fn psg_tones_have_gpgx_treble() {
    use crate::chips::treble::{GPGX_PSG_TONES, tone_amplitude};
    for (period, want) in GPGX_PSG_TONES[1] {
        let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
        m.hw.psg.write(0x80 | (period & 15) as u8);
        m.hw.psg.write((period >> 4) as u8);
        m.hw.psg.write(0x90);
        m.audio.clear();
        m.clock_audio(SAMPLE_CYCLES * 12_000);
        let left: Vec<f64> = m
            .audio
            .iter()
            .step_by(2)
            .skip(4_000)
            .map(|&s| s as f64)
            .collect();
        let freq = 3_579_545.0 / 32.0 / period as f64;
        let db = 20.0 * (tone_amplitude(&left, freq, m.sample_rate()) / want).log10();
        assert!(db.abs() < 0.25, "period {period}: {db:.2} dB from GPGX");
    }
}

#[test]
fn fm_tones_have_gpgx_treble_and_damaged_mix_state_is_rejected() {
    use crate::chips::treble::tone_amplitude;
    // Custom patch from sms_fm_tones.asm and GPGX levels from check-tones.sh.
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.set_fm(Some(true));
    m.hw.audio_control = 1;
    for (i, v) in [0x21, 0x23, 0x3f, 0, 0, 0xf0, 0, 0].into_iter().enumerate() {
        m.hw.fm.set(i as u8, v);
    }
    for (fnum, want) in [(14, 4079.9), (220, 3211.4), (439, 2182.8)] {
        m.hw.fm.set(0x10, fnum as u8);
        m.hw.fm.set(0x20, 0x1e | (fnum >> 8) as u8);
        m.audio.clear();
        m.clock_audio(SAMPLE_CYCLES * 12_000);
        let left: Vec<f64> = m
            .audio
            .iter()
            .step_by(2)
            .skip(4000)
            .map(|&s| f64::from(s))
            .collect();
        let freq = f64::from(fnum) * 128.0 * 3.0 * 3_579_545.0 / 72.0 / 524_288.0;
        let db = 20.0 * (tone_amplitude(&left, freq, m.sample_rate()) / want).log10();
        assert!(db.abs() < 0.25, "F-number {fnum}: {db:.2} dB from GPGX");
    }
    let good = m.save_state();
    m.fm_sum = i32::MAX;
    let bad = m.save_state();
    assert!(m.load_state(&good));
    assert!(!m.load_state(&bad));
    assert_eq!(m.save_state(), good);
}

/// The state of `m`, with the FM chip as versions before 14 stored it.
fn state_with_old_fm(m: &Sms) -> Vec<u8> {
    let (mut new, mut old) = (StateWriter::new(), StateWriter::new());
    m.hw.fm.save(&mut new);
    m.hw.fm.save_v13(&mut old);
    let mut state = m.save_state();
    let at = state
        .windows(new.buf.len())
        .position(|w| w == new.buf.as_slice())
        .expect("FM bytes in the state");
    state.splice(at..at + new.buf.len(), old.buf);
    state
}

#[test]
fn state_of_version_13_loads_with_its_fm_layout() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    m.set_fm(Some(true));
    m.hw.audio_control = 1;
    for (reg, value) in [(0x33, 0x10), (0x13, 0xa3), (0x23, 0x19)] {
        m.hw.fm.set(reg, value);
    }
    run(&mut m, 2);
    let mut old = state_with_old_fm(&m);
    let mut n = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    n.set_fm(Some(true));
    assert!(!n.load_state(&old), "a version 14 state has another layout");
    old[7] = 13;
    assert!(n.load_state(&old));
    m.audio.clear();
    for m in [&mut m, &mut n] {
        run(m, 2);
    }
    assert!(m.audio.iter().any(|&s| s != 0));
    assert_eq!(m.audio, n.audio);
}

#[test]
fn state_of_version_12_loads_without_the_treble_filter() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    run(&mut m, 1);
    for v in [0x8f, 0x3f, 0x90] {
        m.hw.psg.write(v); // a tone, so the filter has a history
    }
    run(&mut m, 2);
    let mut old = state_with_old_fm(&m);
    old.truncate(old.len() - (treble::TAPS - 1) * 8 - (treble::DELAY * 8 + 1));
    old[7] = 13;
    let mut n = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    assert!(!n.load_state(&old), "a version 13 state needs the filter");
    old[7] = 12;
    assert!(n.load_state(&old));
    assert_eq!(n.hw.ram, m.hw.ram);
    let bytes = |t: &Treble| {
        let mut w = StateWriter::new();
        t.save(&mut w);
        w.buf
    };
    assert_eq!(bytes(&n.treble), bytes(&Treble::new()));
    assert_ne!(bytes(&m.treble), bytes(&Treble::new()));
}

#[test]
fn state_of_version_7_loads_without_the_output_filter() {
    let mut m = Sms::new(Model::MasterSystem, SMS, false).unwrap();
    run(&mut m, 3);
    let mut old = state_with_old_fm(&m);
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
    // Strip the treble filter, the FM's alignment delay, the boot-ROM flag,
    // gg_io(4+6=10), fm_delay, psg_blip, and output filter(24).
    old.truncate(
        old.len()
            - (treble::TAPS - 1) * 8
            - (treble::DELAY * 8 + 1)
            - 1
            - 10
            - (blip::DELAY * 8 + 1)
            - (1 + 4 * 4 + blip::WIDTH * 8)
            - 24,
    );
    // Versions 6-8 keep a first-frame flag before the frame count and FM.
    let mut fm = StateWriter::new();
    m.hw.fm.save_v13(&mut fm);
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
        high_ix: false,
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
    let c = carts::find(0x76c5_bdfb).unwrap();
    assert_eq!(
        (c.console, c.board),
        (Console::GameGearSms, Board::Mapper(Mapper::Korea16kV2)),
        "Jang Pung II (SMS-GG)"
    );
    assert_eq!(
        carts::find(0xfba9_4148).unwrap().board,
        Board::Mapper(Mapper::Hicom)
    );
}

/// A ROM whose 1 KiB pages hold their own number in their first two bytes.
fn paged_rom(kb: usize) -> Vec<u8> {
    let mut rom = vec![0u8; kb << 10];
    for (k, page) in rom.chunks_mut(0x400).enumerate() {
        page[..2].copy_from_slice(&(k as u16).to_le_bytes());
    }
    rom
}

/// A Master System cartridge of `kb` KiB of `paged_rom` with `mapper`.
fn mapped(mapper: Mapper, kb: usize) -> Sms {
    let c = cart(Console::MasterSystem, Board::Mapper(mapper));
    with(Model::MasterSystem, &paged_rom(kb), c)
}

/// A page with no ROM: both bytes read $FF.
const NO: u16 = 0xffff;

/// The ROM's 1 KiB page at $0000, $2000, ... $A000, as data reads see it.
fn layout(m: &mut Sms) -> [u16; 6] {
    std::array::from_fn(|i| {
        let a = (i * 0x2000) as u16;
        u16::from_le_bytes([m.hw.read(a), m.hw.read(a + 1)])
    })
}

/// Register writes, then the `layout` they give (GPGX `sms_cart.c`).
type Step<'a> = (&'a [(u16, u8)], [u16; 6]);

fn check_mapper(mapper: Mapper, kb: usize, steps: &[Step]) {
    let mut m = mapped(mapper, kb);
    for (i, (writes, want)) in steps.iter().enumerate() {
        for &(a, v) in *writes {
            m.hw.write(a, v);
        }
        assert_eq!(layout(&mut m), *want, "{mapper:?} step {i}");
    }
    // A state keeps the mapping, and a reset restores the first one.
    let state = m.save_state();
    let mut n = mapped(mapper, kb);
    assert!(n.load_state(&state));
    assert_eq!(
        layout(&mut n),
        steps.last().unwrap().1,
        "{mapper:?} after a load"
    );
    n.reset();
    assert_eq!(layout(&mut n), steps[0].1, "{mapper:?} after a reset");
}

#[test]
fn korean_16k_mappers() {
    // Jang Pung II: $4000 and $8000, and the Sega registers with the first
    // 1 KiB banked too.
    check_mapper(
        Mapper::Korea16kV2,
        256,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (&[(0x4000, 5), (0x8000, 7)], [0, 8, 80, 88, 112, 120]),
            (&[(0xfffd, 3)], [48, 56, 80, 88, 112, 120]),
        ],
    );
    check_mapper(
        Mapper::Korea16kV1,
        256,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (&[(0xa000, 9)], [0, 8, 16, 24, 144, 152]),
        ],
    );
    check_mapper(
        Mapper::Msx16k,
        256,
        &[
            (&[], [0, 8, 0, 8, 0, 8]),
            (&[(0x9123, 4)], [0, 8, 0, 8, 64, 72]),
        ],
    );
    // 4-Pak All Action: $BFFF adds bits 4-5 of the $0000 page.
    check_mapper(
        Mapper::Multi16k,
        512,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (
                &[(0x3ffe, 0x12), (0x7fff, 3), (0xbfff, 1)],
                [288, 296, 48, 56, 272, 280],
            ),
        ],
    );
    check_mapper(
        Mapper::Zemina16k32k,
        256,
        &[
            (&[], [0, 8, 16, 24, 16, 24]),
            (&[(0x0000, 0xd0)], [0, 8, 64, 72, 80, 88]),
            (&[(0x0000, 0xf3)], [0, 8, 16, 24, 16, 24]),
        ],
    );
    check_mapper(
        Mapper::Hwasung,
        256,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (&[(0x2000, 1)], [0, 8, 48, 56, 64, 72]),
            (&[(0x2000, 0)], [0, 8, 16, 24, 32, 40]),
        ],
    );
}

#[test]
fn multi_game_16k_mappers() {
    // One mode mirrors $4000-$7FFF at $8000 with its halves swapped; the
    // others leave $8000-$BFFF empty.
    check_mapper(
        Mapper::Multi2x16kV1,
        512,
        &[
            (&[], [0, 8, 16, 24, NO, NO]),
            (&[(0xfffe, 0x45)], [64, 72, 80, 88, NO, NO]),
            (&[(0xfffe, 0x23)], [0, 8, 48, 56, 56, 48]),
        ],
    );
    check_mapper(
        Mapper::Multi2x16kV2,
        1024,
        &[
            (&[], [0, 8, 16, 24, NO, NO]),
            (&[(0xbffc, 0x06)], [96, 104, 112, 120, NO, NO]),
            (&[(0xbffc, 0xc5)], [512, 520, 80, 88, 88, 80]),
        ],
    );
    // A 32 KiB base, then 16 KiB pages within it ($FFE5 and $FFFE are
    // mirrors of $BFE5 and $BFEE).
    check_mapper(
        Mapper::Multi16k32kV1,
        1024,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (&[(0xffe5, 3)], [96, 104, 112, 120, 112, 120]),
            (
                &[(0xbfef, 0x12), (0xfffe, 5)],
                [96, 104, 176, 184, 128, 136],
            ),
        ],
    );
    check_mapper(
        Mapper::Multi16k32kV2,
        1024,
        &[
            (&[], [0, 8, 16, 24, 0, 8]),
            (&[(0xfff0, 2)], [64, 72, 80, 88, 64, 72]),
            (&[(0xffff, 3)], [64, 72, 80, 88, 112, 120]),
        ],
    );
    let mut m = mapped(Mapper::Multi16k32kV1, 1024);
    m.hw.write(0xffe5, 3);
    assert_eq!(m.hw.ram[0x1fe5], 3, "RAM keeps a register write");
}

#[test]
fn mappers_with_8k_pages() {
    check_mapper(
        Mapper::Msx8k,
        256,
        &[
            (&[], [0, 8, 0, 0, 0, 0]),
            (&[(0, 7), (1, 8), (2, 5), (3, 6)], [0, 8, 40, 48, 56, 64]),
        ],
    );
    // Nemesis: the last 8 KiB of its 128 KiB at $0000.
    check_mapper(
        Mapper::Nemesis,
        128,
        &[
            (&[], [120, 8, 0, 0, 0, 0]),
            (&[(2, 5)], [120, 8, 40, 0, 0, 0]),
        ],
    );
    // $2000-$3FFF repeats $A000-$BFFF.
    check_mapper(
        Mapper::Multi8k,
        512,
        &[
            (&[], [0, 0, 0, 0, 0, 0]),
            (
                &[(0x0200, 5), (0x0100, 3), (0x0000, 2), (0x03ff, 4)],
                [0, 40, 24, 32, 16, 40],
            ),
        ],
    );
    check_mapper(
        Mapper::Multi4x8k,
        512,
        &[
            (&[], [0, 8, 0, 0, 0, 0]),
            (&[(0x2000, 0x1f)], [0, 8, 0, 8, 16, 24]),
        ],
    );
    // Bit 7 clear maps page 60 at $0000-$3FFF; after a write of $FF to
    // $6000, the next write is XORed with $22.
    check_mapper(
        Mapper::Zemina4x8k,
        512,
        &[
            (&[], [480, 480, 8, 0, 24, 16]),
            (&[(0x8000, 0x84)], [56, 48, 40, 32, 56, 48]),
            (
                &[(0x8000, 0xff), (0x8000, 0x00)],
                [480, 480, 280, 272, 264, 256],
            ),
        ],
    );
    check_mapper(
        Mapper::Korea8k,
        256,
        &[
            (&[], [0, 8, 0, 0, 0, 0]),
            (
                &[(0x4000, 3), (0x6000, 4), (0x8000, 5), (0xa000, 6)],
                [0, 8, 24, 32, 40, 48],
            ),
            (&[(0xfffe, 3), (0xffff, 1)], [0, 8, 48, 56, 16, 24]),
        ],
    );
}

#[test]
fn janggun_reverses_the_bits_of_protected_data_reads() {
    let mut m = mapped(Mapper::Korea8k, 256);
    m.hw.write(0x4000, 0x81);
    // Page 1 (KiB 8) at $4000: data reads reverse $08 to $10, fetches don't.
    assert_eq!(m.hw.read(0x4000), 0x10);
    assert_eq!(m.hw.read(0x6000), 0x00);
    assert_eq!(m.hw.read_arg(0x4000), 0x08);
    assert_eq!(m.hw.read_op(0x4000), 0x08);
    m.hw.write(0x8000, 0x81);
    assert_eq!(m.hw.read(0x8000), 0x10);
    m.hw.write(0x4000, 1);
    assert_eq!(m.hw.read(0x4000), 0x08, "unprotected");
}

#[test]
fn mappers_with_32k_pages() {
    for (mapper, reg) in [(Mapper::Multi32k, 0x2000), (Mapper::Hicom, 0xffff)] {
        check_mapper(
            mapper,
            1024,
            &[
                (&[], [0, 8, 16, 24, 0, 8]),
                (&[(reg, 3)], [96, 104, 112, 120, 96, 104]),
            ],
        );
    }
    // Super Game 150/270 (2 MiB): the mode also maps the MSX BIOS at 1 MiB
    // and the last 8 KiB.
    const MSX: u16 = 1024;
    const LAST: u16 = 2040;
    check_mapper(
        Mapper::Multi32k16k,
        2048,
        &[
            (&[], [0, 8, 0, 8, LAST, LAST]),
            (&[(0xfff3, 0x0b)], [176, 184, 176, 184, LAST, LAST]),
            (&[(0xfffc, 0xa0)], [MSX, MSX + 8, 176, 184, 160, 168]),
            (&[(0xfffc, 0xe0)], [LAST; 6]),
        ],
    );
}

#[test]
fn sega_x_has_no_bank_shift() {
    let mut sega = mapped(Mapper::Sega, 1024);
    let mut x = mapped(Mapper::SegaX, 1024);
    for m in [&mut sega, &mut x] {
        m.hw.write(0xfffc, 1);
        m.hw.write(0xfffe, 2);
        m.hw.write(0xfffd, 3);
    }
    // The first 1 KiB stays; $FFFC bits 0-1 add 24 pages on the Sega mapper.
    assert_eq!(layout(&mut sega)[..3], [0, 27 * 16 + 8, 26 * 16]);
    assert_eq!(layout(&mut x)[..3], [0, 3 * 16 + 8, 2 * 16]);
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

/// The SG-1000 II cartridges in the database run on clones of the SG-1000
/// (Q*bert on the Othello Multivision), so they keep its discrete SN76489AN.
#[test]
fn every_sg1000_console_has_the_discrete_psg() {
    let consoles = [Console::Sg1000, Console::Sg1000II, Console::Sg1000IIRam];
    for (n, console) in consoles.into_iter().enumerate() {
        let m = with(Model::Sg1000, SG, cart(console, Board::NoMapper));
        // GPGX has the integrated chip in every console but the SG-1000.
        let discrete = n == 0 || !cfg!(feature = "gpgx-parity");
        assert_eq!(m.hw.psg.discrete, discrete, "{console:?}");
    }
    let sms = with(
        Model::MasterSystem,
        SMS,
        cart(Console::MasterSystem, Board::Sega),
    );
    assert!(!sms.hw.psg.discrete);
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
fn a_loader_that_needs_a_high_ix_gets_it_at_power_on() {
    let mut c = cart(Console::GameGear, Board::Sega);
    assert_eq!(with(Model::GameGear, SMS, c).z80.ix, 0);
    c.high_ix = true;
    assert_eq!(with(Model::GameGear, SMS, c).z80.ix, 0xffff);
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
    // The TMS9918A flags 1 bits that meet, transparent or not; GPGX checks
    // only the pixels the sprites in front show.
    assert_eq!(
        v.read_status() & 0x20 != 0,
        !cfg!(feature = "gpgx-parity"),
        "color-0 sprite in front"
    );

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
fn tms_sprites_collide_where_their_1_bits_meet() {
    let mut v = Vdp::new(Kind::Tms, false);
    (v.regs[1], v.regs[5], v.regs[6]) = (0xc0, 0x76, 0x03);
    // Pattern 0 has its left four pixels set, pattern 1 its right four.
    (v.vram[0x1800], v.vram[0x1808]) = (0xf0, 0x0f);
    // Both sprites at X=40 on line 16: the boxes overlap, the 1 bits do not.
    v.vram[0x3b00..0x3b09].copy_from_slice(&[15, 40, 0, 15, 15, 40, 1, 15, 0xd0]);
    v.parse_sprites(15);
    v.render_line(16);
    // GPGX flags any pixel of a box over a pixel an earlier sprite shows.
    assert_eq!(
        v.read_status() & 0x20 != 0,
        cfg!(feature = "gpgx-parity"),
        "boxes overlap"
    );
    // Sprite 1 four pixels left: its 1 bits meet sprite 0's.
    v.vram[0x3b05] = 36;
    v.parse_sprites(15);
    v.render_line(16);
    assert_ne!(v.read_status() & 0x20, 0, "1 bits meet");
}

#[test]
fn tms_fifth_sprite_number_reads_back() {
    let mut v = Vdp::new(Kind::Tms, false);
    (v.regs[1], v.regs[5]) = (0xc0, 0x76);
    // Sprites 3-7 are on line 16, so sprite 7 is the fifth.
    for (i, y) in [100, 100, 100, 15, 15, 15, 15, 15, 0xd0]
        .into_iter()
        .enumerate()
    {
        v.vram[0x3b00 + i * 4] = y;
    }
    v.parse_sprites(15);
    // GPGX's status read clears bit 1, a Mega Drive DMA flag, on every VDP.
    let number = if cfg!(feature = "gpgx-parity") { 5 } else { 7 };
    assert_eq!(v.read_status() & 0x1f, number);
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

#[test]
fn sega_bank_writes_and_word_reads_match_the_full_decoder() {
    for board in [Board::Sega, Board::Mapper(Mapper::SegaX), Board::Eeprom] {
        for kb in [17, 48, 128] {
            let mut m = with(
                Model::MasterSystem,
                &paged_rom(kb),
                cart(Console::MasterSystem, board),
            );
            let h = &mut m.hw;
            for control in [0, 1, 2, 3, 8, 0x10, 0x18, 0] {
                h.write(0xfffc, control);
                for (addr, value) in [
                    (0xfffd, 7),
                    (0xfffe, 2),
                    (0xffff, 3),
                    (0xffff, 3),
                    (0xffff, 0xff),
                    (0xfffe, 0),
                    (0xfffd, 0),
                ] {
                    h.write(addr, value);
                    assert_eq!(h.rom_map, h.rom_pages());
                    for page in 0..64 {
                        assert_eq!(h.read_map[page], h.page_source(page));
                        for offset in [0, 0x3fe, 0x3ff] {
                            let a = (page * 1024 + offset) as u16;
                            let b = a.wrapping_add(1);
                            let fetch = [h.read_arg(a), h.read_arg(b)];
                            assert_eq!(h.read_arg16(a), u16::from_le_bytes(fetch));
                            assert_eq!(h.bus, fetch[1]);
                            let data = [h.read(a), h.read(b)];
                            assert_eq!(h.read_data16(a), u16::from_le_bytes(data));
                            assert_eq!(h.bus, data[1]);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_read_map_matches_a_full_decode() {
    // A different byte at each ROM offset, so a wrong page shows.
    let rom: Vec<u8> = (0..0x4_0000u32)
        .map(|a| ((a >> 10) ^ (a * 7)) as u8)
        .collect();
    let boards = [
        (Model::MasterSystem, Console::MasterSystem, Board::Sega),
        (
            Model::MasterSystem,
            Console::MasterSystem,
            Board::Codemasters,
        ),
        (Model::MasterSystem, Console::MasterSystem, Board::NoMapper),
        (Model::GameGear, Console::GameGear, Board::Eeprom),
        (Model::Sg1000, Console::Sg1000, Board::Ram8K),
        (Model::Sg1000, Console::Sg1000II, Board::Ram8KLow),
        (Model::Sg1000, Console::Sg1000, Board::Ram2K),
    ];
    let mut seed = 0x2545_f491u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for (model, console, board) in boards {
        for size in [0x2000, 0xa000, 0x4_0000] {
            let mut m = with(model, &rom[..size], cart(console, board));
            for _ in 0..24 {
                // Mapper, Codemasters bank and memory-control writes, ROM
                // patches, and writes anywhere.
                let r = random();
                let v = (r >> 8) as u8;
                let h = &mut m.hw;
                match r & 7 {
                    0..=2 => h.write(0xfffc + (r >> 3 & 3) as u16, v),
                    3 => h.write([0, 0x4000, 0x8000][(r >> 3) as usize % 3], v),
                    4 => h.output(0x3e, v),
                    5 if r & 8 != 0 => h.set_rom_patches(vec![((r >> 16) as u16, v, None)]),
                    5 => h.set_rom_patches(Vec::new()),
                    _ => h.write((r >> 16) as u16, v),
                }
                for addr in 0..=0xffff {
                    assert_eq!(
                        m.hw.peek_mem(addr, false),
                        m.hw.peek_slow(addr, false),
                        "{board:?}, {size:#x} bytes, ${addr:04x}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_224_line_mode_starts_with_the_next_frame() {
    let mut v = Vdp::new(Kind::Sms, false);
    v.begin_frame();
    for (d, r) in [(0x06, 0x80), (0x10, 0x81)] {
        v.write_ctrl(d);
        v.write_ctrl(r);
    }
    assert_eq!(v.height(), 192, "not within the frame");
    // GPGX's libretro layer drops the change when register 0 also changed
    // during the frame; a Master System II shows the 224 lines.
    #[cfg(feature = "gpgx-parity")]
    v.gpgx_end_frame(true);
    let next = if cfg!(feature = "gpgx-parity") {
        192
    } else {
        224
    };
    assert_eq!(v.begin_frame(), next);
}

/// A line interrupt raised exactly on a line boundary is taken after the
/// next instruction: the Z80 samples its interrupt input on an instruction's
/// last cycle. If that instruction reads the VDP status, the read clears the
/// pending interrupt first and none is taken. GPGX asserts the IRQ line after
/// that instruction whatever it did (`gpgx-parity`), so its handler runs.
#[test]
fn a_status_read_on_the_line_boundary_cancels_the_line_interrupt() {
    for (first, taken) in [
        (&[0xdb, 0xbf][..], cfg!(feature = "gpgx-parity")), // IN A,($BF)
        (&[0x00], true),                                    // NOP
    ] {
        let mut rom = vec![0u8; 0x8000];
        // $0038: LD HL,$C000; INC (HL); IN A,($BF); EI; RETI
        rom[0x38..0x41].copy_from_slice(&[0x21, 0x00, 0xc0, 0x34, 0xdb, 0xbf, 0xfb, 0xed, 0x4d]);
        let spin = 0x100 + first.len();
        rom[0x100..spin].copy_from_slice(first);
        rom[spin..spin + 2].copy_from_slice(&[0x18, 0xfe]); // JR $
        let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
        let v = &mut m.hw.vdp;
        // Line interrupts on, frame interrupts off; the counter is 0, so it
        // underflows at the start of the frame's first line.
        (v.regs[0], v.regs[1], v.regs[10]) = (0x14, 0x40, 0);
        let total = v.total_lines();
        v.start_line(total - 1, false);
        v.regs[10] = 0xff;
        // The last instruction ended exactly on the boundary.
        m.debt = 0;
        (m.z80.pc, m.z80.sp, m.z80.im) = (0x100, 0xdff0, 1);
        (m.z80.iff1, m.z80.iff2) = (true, true);
        m.hw.ram[0] = 0;
        m.run_frame();
        assert_eq!(m.hw.ram[0], taken as u8, "first instruction {first:02x?}");
    }
}

/// A Game Gear loop polling START reads the frame's pads from its first
/// instruction on. GPGX runs that instruction ahead of the frame's input when
/// a line interrupt falls exactly on the frame's start (Super Smash T.V.).
#[test]
fn the_first_instruction_of_a_frame_reads_its_pads() {
    let parity = cfg!(feature = "gpgx-parity");
    // $0000: IN A,($00); $0002: LD ($C000),A; $0005: JR $0005.
    let mut rom = vec![0u8; 0x8000];
    rom[..7].copy_from_slice(&[0xdb, 0x00, 0x32, 0x00, 0xc0, 0x18, 0xfe]);
    for (hint, late) in [(false, false), (true, parity)] {
        let mut m = Sms::new(Model::GameGear, &rom, false).unwrap();
        // The line counter is 0, so it underflows on the frame's first line.
        let v = &mut m.hw.vdp;
        (v.regs[0], v.regs[1], v.regs[10]) = (4 | (u8::from(hint) << 4), 0x40, 0);
        let total = v.total_lines();
        v.start_line(total - 1, false);
        m.debt = 0;
        (m.z80.pc, m.z80.iff1) = (0, false);
        m.hw.buttons[0] = button::START;
        m.run_frame();
        assert_eq!(m.hw.ram[0] & 0x80 != 0, late, "line interrupt {hint}");
    }
}

#[test]
fn read_only_polls_replay_every_instruction_boundary_until_irq() {
    // LD A,($c001), OR A, JR Z back. Each pass is 29 T-states.
    let mut rom = vec![0u8; 0x8000];
    rom[..6].copy_from_slice(&[0x3a, 1, 0xc0, 0xb7, 0x28, 0xfa]);
    let mut fast = Sms::new(Model::GameGear, &rom, false).unwrap();
    fast.z80.iff1 = true;
    fast.z80.r = 0xf9;
    for _ in 0..3 {
        fast.z80.step(&mut fast.hw);
    }
    let mut slow = fast.clone();
    let mut idle = idle::Idle::default();
    for ticks in [29, 1, 16, 227, 213, 228, 200, 228, 201, 228] {
        let mut total = 0;
        while total < ticks {
            total += slow.z80.step(&mut slow.hw);
        }
        assert_eq!(idle.run(&mut fast.z80, &mut fast.hw, ticks), total);
        assert_eq!(fast.hw.bus, slow.hw.bus);
        assert_eq!(fast.hw.last_fetch, slow.hw.last_fetch);
        assert!(fast.save_state() == slow.save_state());
    }
    fast.hw.vdp_irq = true;
    assert_eq!(idle.run(&mut fast.z80, &mut fast.hw, 228), 0);
    assert_eq!(fast.z80.step(&mut fast.hw), 13);
    assert_eq!(fast.z80.pc, 0x38);
}

#[test]
fn poll_probe_never_commits_writes_ports_or_refresh_reads() {
    for code in [
        &[0x32, 0, 0xc0][..], // LD ($c000),A
        &[0xd3, 0x7f],        // OUT (PSG),A
        &[0xdb, 0xbf],        // IN A,(VDP status)
        &[0xed, 0x5f],        // LD A,R
        &[0xed, 0x4f],        // LD R,A
    ] {
        let mut rom = vec![0; 0x8000];
        rom[..code.len()].copy_from_slice(code);
        rom[code.len()..code.len() + 2]
            .copy_from_slice(&[0x18, 0u8.wrapping_sub(code.len() as u8 + 2)]);
        let mut m = Sms::new(Model::MasterSystem, &rom, false).unwrap();
        m.hw.vdp.set_frame_flag();
        m.hw.last_fetch = 0x18;
        m.hw.bus = rom[code.len() + 1];
        let state = m.save_state();
        assert_eq!(idle::Idle::default().run(&mut m.z80, &mut m.hw, 228), 0);
        assert!(state == m.save_state());
        assert!(m.hw.audio_write.is_none());
    }
}

#[test]
fn read_only_loops_match_single_steps_with_pause_and_line_interrupts() {
    let mut rom = vec![0u8; 0x8000];
    // EI, LD HL,$c001, BIT 0,(HL), JR Z back to BIT
    rom[..8].copy_from_slice(&[0xfb, 0x21, 1, 0xc0, 0xcb, 0x46, 0x28, 0xfc]);
    rom[0x38..0x3e].copy_from_slice(&[0xdb, 0xbf, 0x0c, 0xfb, 0xed, 0x4d]);
    rom[0x66..0x69].copy_from_slice(&[0x14, 0xed, 0x45]);
    for model in [Model::MasterSystem, Model::GameGear, Model::Sg1000] {
        let mut fast = Sms::new(model, &rom, false).unwrap();
        fast.hw.vdp.regs[0] |= 0x10;
        fast.hw.vdp.regs[1] |= 0x20;
        fast.hw.vdp.regs[10] = 15;
        let mut slow = fast.clone();
        for frame in 0..5 {
            fast.hw.buttons[0] = if frame == 2 { button::START } else { 0 };
            slow.hw.buttons[0] = fast.hw.buttons[0];
            fast.run_frame();
            slow.run_lines::<false>();
            assert!(fast.save_state() == slow.save_state(), "{model:?} {frame}");
            assert_eq!(fast.audio, slow.audio);
            assert!(fast.hw.vdp.frame == slow.hw.vdp.frame);
        }
    }
}

#[test]
fn sound_batching_preserves_edges_and_filter_history() {
    for model in [Model::MasterSystem, Model::GameGear, Model::Sg1000] {
        let mut batched = Sms::new(model, SMS, false).unwrap();
        batched.set_fm(Some(true));
        let mut split = batched.clone();
        for (n, v) in [0x81, 0, 0x90, 0xe7, 0xf0, 0x9f, 0xff, 0xa3, 0x08, 0xb0]
            .into_iter()
            .enumerate()
        {
            batched.hw.psg.write(v);
            split.hw.psg.write(v);
            let ticks = 6001 + n as u32;
            batched.clock_audio(ticks);
            for _ in 0..ticks / 228 {
                split.clock_audio(228);
            }
            split.clock_audio(ticks % 228);
            assert_eq!(batched.audio, split.audio);
            assert!(batched.save_state() == split.save_state());
        }
    }
}

#[test]
fn long_psg_intervals_keep_filter_cursors_and_stereo_levels() {
    for model in [Model::MasterSystem, Model::GameGear, Model::Sg1000] {
        let mut batch = Sms::new(model, SMS, false).unwrap();
        batch.set_fm(Some(false));
        let mut split = batch.clone();
        for (v, cycles) in [
            (0x8f, 51),
            (0x3f, 37),
            (0x90, 23_121),
            (0x9f, 60_000),
            (0x93, 9801),
        ] {
            for m in [&mut batch, &mut split] {
                m.hw.psg.stereo = 0xf0;
                m.hw.psg.write(v);
                m.push_psg();
            }
            batch.clock_audio(cycles);
            for _ in 0..cycles / 47 {
                split.clock_audio(47);
            }
            split.clock_audio(cycles % 47);
            assert_eq!(batch.audio, split.audio);
            assert!(batch.save_state() == split.save_state());
        }
    }
}

#[test]
fn counter_polls_respect_the_line_edge_and_interrupts() {
    for model in [Model::MasterSystem, Model::GameGear] {
        for code in [
            &[0xdb, 0x7e, 0xb8, 0x38, 0xfb][..],
            &[0xdb, 0x40, 0xfe, 82, 0x38, 0xfa][..],
            &[0xdb, 0x7e, 0xb9, 0x20, 0xfb][..],
        ] {
            let mut rom = vec![0; 0x8000];
            rom[..code.len()].copy_from_slice(code);
            let mut fast = Sms::new(model, &rom, false).unwrap();
            fast.z80.b = 82;
            fast.z80.c = 82;
            fast.z80.iff1 = true;
            fast.z80.r = 0xfe;
            let mut slow = fast.clone();
            let mut idle = idle::Idle::default();
            let mut saved = 0;
            for line in 0..84 {
                let debt = line as u32 % 13;
                for m in [&mut fast, &mut slow] {
                    m.hw.line = line;
                    m.hw.line_cycle = debt;
                    m.hw.vdp_irq = line == 83;
                }
                let advance = idle.run(&mut fast.z80, &mut fast.hw, 228 - debt);
                fast.hw.line_cycle += advance;
                saved += advance;
                for m in [&mut fast, &mut slow] {
                    while m.hw.line_cycle < 228 {
                        m.z80.irq = m.hw.vdp_irq;
                        let c = m.z80.step(&mut m.hw);
                        m.hw.line_cycle += c;
                    }
                }
                assert_eq!(fast.hw.bus, slow.hw.bus);
                assert_eq!(fast.hw.last_fetch, slow.hw.last_fetch);
                assert_eq!(fast.hw.instr, slow.hw.instr);
                assert_eq!(fast.hw.line_cycle, slow.hw.line_cycle);
                assert!(
                    fast.save_state() == slow.save_state(),
                    "line {line} code {code:?}"
                );
            }
            assert!(saved > 12000);
        }
    }
}

#[test]
fn counter_polls_match_the_interpreter_at_each_remaining_tick() {
    for model in [Model::MasterSystem, Model::GameGear] {
        for cond in [0x20, 0x28, 0x30, 0x38] {
            for immediate in [false, true] {
                let mut rom = vec![0; 0x8000];
                let jr = if immediate { 4 } else { 3 };
                rom[..6].copy_from_slice(&[0xdb, 0x7e, 0xfe, 80, cond, 0xfa]);
                if !immediate {
                    rom[2..5].copy_from_slice(&[0xb8, cond, 0xfb]);
                }
                let mut fast = Sms::new(model, &rom, false).unwrap();
                let mut slow = fast.clone();
                for line in [72, 80, 88] {
                    for pc in [0, 2, jr] {
                        for ticks in 1..=228 {
                            for m in [&mut fast, &mut slow] {
                                m.hw.line = line;
                                m.hw.line_cycle = 228 - ticks;
                                m.hw.instr = (0, false);
                                m.hw.vdp_irq = false;
                                m.hw.last_fetch = 37;
                                m.hw.bus = 19;
                                m.z80 = Z80::default();
                                m.z80.pc = pc;
                                m.z80.a = 72;
                                m.z80.b = 80;
                                m.z80.f = 0x41;
                                m.z80.r = 0xfe;
                            }
                            let mut idle = idle::Idle::default();
                            let elapsed = idle.run(&mut fast.z80, &mut fast.hw, ticks);
                            fast.hw.line_cycle += elapsed;
                            for m in [&mut fast, &mut slow] {
                                while m.hw.line_cycle < 228 {
                                    let c = m.z80.step(&mut m.hw);
                                    m.hw.line_cycle += c;
                                }
                            }
                            assert!(
                                fast.z80.repeats(&slow.z80),
                                "cond {cond:x}, line {line}, pc {pc}, ticks {ticks}"
                            );
                            assert_eq!(fast.z80.r, slow.z80.r);
                            assert_eq!(fast.z80.cycles, slow.z80.cycles);
                            assert_eq!(fast.hw.bus, slow.hw.bus);
                            assert_eq!(fast.hw.last_fetch, slow.hw.last_fetch);
                            assert_eq!(fast.hw.instr, slow.hw.instr);
                            assert_eq!(fast.hw.line_cycle, slow.hw.line_cycle);
                        }
                    }
                }
            }
        }
    }
}
