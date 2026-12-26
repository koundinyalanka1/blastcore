use super::*;

struct Ram {
    mem: Vec<u8>,
    out: Vec<(u16, u8)>,
}

impl Ram {
    fn new(prog: &[u8], at: usize) -> Self {
        let mut mem = vec![0; 0x10000];
        mem[at..at + prog.len()].copy_from_slice(prog);
        Self {
            mem,
            out: Vec::new(),
        }
    }
}

impl Z80Bus for Ram {
    fn read(&mut self, a: u16) -> u8 {
        self.mem[a as usize]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.mem[a as usize] = v;
    }
    fn input(&mut self, port: u16) -> u8 {
        port as u8
    }
    fn output(&mut self, port: u16, v: u8) {
        self.out.push((port, v));
    }
}

#[test]
fn halted_refresh_and_wake_up_match_individual_steps() {
    let mut ram = Ram::new(&[], 0);
    for ticks in [1, 4, 5, 227, 228, 1199] {
        for irq in [false, true] {
            let mut cpu = Z80::new();
            cpu.halted = true;
            cpu.r = 0xfe;
            cpu.hold = HOLD_INT;
            cpu.set_q(true);
            let mut slow = cpu.clone();
            slow.irq = irq;
            let mut cycles = 0;
            while cycles < ticks {
                cycles += slow.step(&mut ram);
            }
            assert_eq!(cpu.halt_until(irq, ticks), cycles);
            assert!(cpu.repeats(&slow));
            assert_eq!((cpu.r, cpu.cycles), (slow.r, slow.cycles));
            cpu.iff1 = true;
            assert_eq!(cpu.halt_until(true, ticks), 0);
            cpu.nmi();
            assert_eq!(cpu.halt_until(false, ticks), 0);
            assert_eq!(cpu.step(&mut ram), 11);
            assert_eq!(cpu.pc, 0x66);
        }
    }
}

fn run_until_halt(cpu: &mut Z80, bus: &mut Ram, limit: usize) -> u64 {
    for _ in 0..limit {
        if cpu.halted {
            return cpu.cycles;
        }
        cpu.step(bus);
    }
    panic!("no HALT within {limit} steps, pc={:04x}", cpu.pc);
}

#[test]
fn block_input_charges_each_port_read_once() {
    // INI, IND, INIR and INDR. A repeating instruction refetches both
    // opcode bytes. Only a taken repeat adds five T-states.
    let extra = if cfg!(feature = "gpgx-parity") { 4 } else { 0 };
    for op in [0xa2, 0xaa, 0xb2, 0xba] {
        let mut bus = Ram::new(&[0xed, op], 0);
        let mut cpu = Z80::new();
        cpu.set_bc(0x02be);
        cpu.set_hl(0x8000);
        let step = if op & 8 == 0 { 1 } else { -1 };
        let again = op & 0x10 != 0;
        assert_eq!(cpu.step(&mut bus), if again { 21 } else { 16 } + extra);
        assert_eq!(bus.mem[0x8000], 0xbe);
        assert_eq!((cpu.b, cpu.hl(), cpu.r), (1, (0x8000 + step) as u16, 2));
        if again {
            assert_eq!(cpu.pc, 0);
            assert_eq!(cpu.step(&mut bus), 16 + extra);
            assert_eq!(bus.mem[(0x8000 + step) as usize], 0xbe);
            assert_eq!((cpu.b, cpu.hl(), cpu.r), (0, (0x8000 + 2 * step) as u16, 4));
        }
        assert_eq!(cpu.pc, 2);
    }
}

#[test]
fn ld_a_r_observes_the_interrupt_acknowledge_and_wraps_only_seven_bits() {
    for nmi in [false, true] {
        let mut bus = Ram::new(&[0xed, 0x5f], if nmi { 0x66 } else { 0x38 });
        let mut cpu = Z80::new();
        cpu.r = 0xfd;
        cpu.iff1 = true;
        cpu.im = 1;
        if nmi {
            cpu.nmi();
        } else {
            cpu.irq = true;
        }
        assert_eq!(cpu.step(&mut bus), if nmi { 11 } else { 13 });
        assert_eq!(cpu.step(&mut bus), 9);
        let expected = if cfg!(feature = "gpgx-parity") {
            0xff
        } else {
            0x80
        };
        assert_eq!((cpu.a, cpu.r), (expected, expected));
    }
}

#[test]
fn z80_ldir_copies_and_times_block() {
    // LD HL,$0100; LD DE,$0200; LD BC,4; LDIR; HALT
    let mut bus = Ram::new(&[0x21, 0, 1, 0x11, 0, 2, 0x01, 4, 0, 0xed, 0xb0, 0x76], 0);
    bus.mem[0x100..0x104].copy_from_slice(b"Z80!");
    let mut cpu = Z80::new();
    let t = run_until_halt(&mut cpu, &mut bus, 100);
    assert_eq!(&bus.mem[0x200..0x204], b"Z80!");
    assert_eq!((cpu.bc(), cpu.hl(), cpu.de()), (0, 0x104, 0x204));
    assert_eq!(cpu.f & PF, 0);
    assert_eq!(t, 10 * 3 + 21 * 3 + 16 + 4);
}

#[test]
fn z80_daa_and_index_halves() {
    // LD A,$15; ADD A,$27; DAA; LD IX,$1234; LD IXL,A (DD 6F); HALT
    let prog = [
        0x3e, 0x15, 0xc6, 0x27, 0x27, 0xdd, 0x21, 0x34, 0x12, 0xdd, 0x6f, 0x76,
    ];
    let mut bus = Ram::new(&prog, 0);
    let mut cpu = Z80::new();
    run_until_halt(&mut cpu, &mut bus, 100);
    assert_eq!(cpu.a, 0x42);
    assert_eq!(cpu.ix, 0x1242);
    assert_eq!(cpu.hl(), 0);
}

#[test]
fn z80_im1_interrupt_waits_one_instruction_after_ei() {
    // IM 1; EI; NOP; HALT ... at $38: LD A,$5A; OUT ($10),A; HALT
    let mut bus = Ram::new(&[0xed, 0x56, 0xfb, 0x00, 0x76], 0);
    bus.mem[0x38..0x3d].copy_from_slice(&[0x3e, 0x5a, 0xd3, 0x10, 0x76]);
    let mut cpu = Z80::new();
    cpu.sp = 0x8000;
    cpu.irq = true;
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 3, "EI defers acceptance by one instruction");
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 4);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(cpu.pc, 0x38);
    cpu.irq = false;
    run_until_halt(&mut cpu, &mut bus, 100);
    assert_eq!(bus.out, vec![(0x5a10, 0x5a)]);
    assert_eq!(Z80::read16(&mut bus, 0x7ffe), 4);
}

#[test]
fn z80_nmi_is_taken_right_after_ei_but_not_inside_a_prefix_chain() {
    // EI; NOP: unlike INT, an NMI raised after EI is taken at once.
    let mut bus = Ram::new(&[0xfb, 0x00], 0);
    let mut cpu = Z80::new();
    cpu.sp = 0x8000;
    cpu.step(&mut bus);
    cpu.nmi();
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!((cpu.pc, Z80::read16(&mut bus, 0x7ffe)), (0x66, 1));
    // DD; DD; NOP: the NMI waits until the prefixed NOP has ended.
    let mut bus = Ram::new(&[0xdd, 0xdd, 0x00, 0x00], 0);
    let mut cpu = Z80::new();
    cpu.sp = 0x8000;
    cpu.step(&mut bus);
    cpu.nmi();
    assert_eq!(cpu.step(&mut bus), 8, "DD NOP");
    assert_eq!(cpu.pc, 3);
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!((cpu.pc, Z80::read16(&mut bus, 0x7ffe)), (0x66, 3));
}

#[test]
fn z80_reset_keeps_af_and_sp_and_interrupts_count_in_r() {
    let mut cpu = Z80::new();
    assert_eq!((cpu.a, cpu.f, cpu.sp), (0xff, 0xff, 0xffff), "power-on");
    // IM 1; EI; NOP; NOP, with an interrupt waiting.
    let mut bus = Ram::new(&[0xed, 0x56, 0xfb, 0x00, 0x00], 0);
    (cpu.a, cpu.f, cpu.sp, cpu.irq) = (0x12, 0x34, 0x8000, true);
    for _ in 0..4 {
        cpu.step(&mut bus);
    }
    assert_eq!(cpu.pc, 0x38);
    // Four instructions (IM 1 has two opcode fetches) and the acknowledge.
    let ack = if cfg!(feature = "gpgx-parity") { 0 } else { 1 };
    assert_eq!(cpu.r, 4 + ack);
    cpu.reset();
    assert_eq!((cpu.pc, cpu.r, cpu.iff1, cpu.im), (0, 0, false, 0));
    assert_eq!(
        (cpu.a, cpu.f, cpu.sp),
        (0x12, 0x34, 0x7ffe),
        "/RESET keeps AF and SP"
    );
}

#[test]
fn z80_state_round_trip() {
    let mut cpu = Z80::new();
    cpu.set_hl(0xbeef);
    cpu.ix = 0x1111;
    cpu.alt = [1, 2, 3, 4, 5, 6, 7, 8];
    cpu.im = 2;
    cpu.wz = 0x4321;
    let mut w = StateWriter::new();
    cpu.save(&mut w);
    let mut back = Z80::new();
    let mut r = StateReader::new(&w.buf);
    back.load(&mut r);
    assert!(!r.bad && r.at_end());
    assert_eq!(format!("{back:?}"), format!("{cpu:?}"));
}

#[test]
fn z80_q_latch_survives_state_round_trip() {
    // `INC A` changes F and `NOP` does not: Q set, then clear.
    let mut bus = Ram::new(&[0x3c, 0x00], 0);
    let mut cpu = Z80::new();
    for q in [1, 0] {
        cpu.step(&mut bus);
        assert_eq!(cpu.q(), q);
        let mut w = StateWriter::new();
        cpu.save(&mut w);
        let mut back = Z80::new();
        back.load(&mut StateReader::new(&w.buf));
        assert_eq!(back.q(), q);
        let mut again = StateWriter::new();
        back.save(&mut again);
        assert_eq!(again.buf, w.buf);
    }
}

#[test]
fn z80_f_set_from_outside_keeps_the_q_latch() {
    // At power-on, as the Master System sets it.
    let mut cpu = Z80::new();
    cpu.set_f(0x40);
    assert_eq!(cpu.q(), 0);
    // After `INC A`, which sets Q, and `NOP`, which clears it.
    let mut bus = Ram::new(&[0x3c, 0x00], 0);
    for q in [1, 0] {
        cpu.step(&mut bus);
        cpu.set_f(0x12);
        assert_eq!((cpu.f, cpu.q()), (0x12, q));
    }
}

#[test]
fn z80_scf_ccf_and_bounded_dd_prefix_stream() {
    // SCF preserves prior F & XY OR'd with A & XY.
    let mut bus = Ram::new(&[0x37, 0x3f, 0xdd, 0xdd, 0xdd, 0xdd], 0);
    let mut cpu = Z80::new();
    cpu.a = 0x08;
    cpu.f = 0x20;
    cpu.step(&mut bus);
    assert_eq!(cpu.f, 0x29, "SCF: (F|A)&XY | CF");
    cpu.a = 0x00;
    cpu.step(&mut bus);
    assert_eq!(cpu.f, 0x38, "CCF: keeps F&XY, sets HF from old CF");

    // An unbounded stream of DD prefixes advances 1 byte / 4 T-states per step without hanging.
    let mut mem = Ram::new(&[], 0);
    mem.mem.fill(0xdd);
    let mut cpu = Z80::new();
    assert_eq!(cpu.step(&mut mem), 4);
    assert_eq!(cpu.pc, 1);
    assert_eq!(super::base_cycles([0xdd, 0xdd, 0, 0]), 4);
    assert_eq!(super::base_cycles([0xdd, 0xed, 0xb0, 0]), 20);
}

/// Runs a CP/M exerciser (zexdoc/zexall) with a minimal BDOS.
fn run_cpm(path: &str) -> String {
    let com = std::fs::read(path).expect("read .com");
    let mut bus = Ram::new(&com, 0x100);
    bus.mem[0] = 0x76;
    bus.mem[5] = 0xc9;
    bus.mem[6] = 0x00;
    bus.mem[7] = 0xf0;
    let mut cpu = Z80::new();
    cpu.pc = 0x100;
    cpu.sp = 0xf000;
    let mut text = String::new();
    loop {
        match cpu.pc {
            0 => break,
            5 => match cpu.c {
                2 => {
                    text.push(cpu.e as char);
                    print!("{}", cpu.e as char);
                }
                9 => {
                    let mut a = cpu.de();
                    while bus.mem[a as usize] != b'$' {
                        text.push(bus.mem[a as usize] as char);
                        print!("{}", bus.mem[a as usize] as char);
                        a = a.wrapping_add(1);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        cpu.step(&mut bus);
    }
    text
}

#[test]
#[ignore = "needs ZEX pointing at zexdoc.com or zexall.com"]
fn z80_zex() {
    let path = std::env::var("ZEX").expect("ZEX");
    let text = run_cpm(&path);
    assert!(!text.contains("ERROR"), "exerciser reported errors");
    assert!(text.contains("Tests complete"));
}

#[test]
fn base_cycles_exclude_taken_extras() {
    for (code, t) in [
        ([0xcb, 0x7e, 0, 0], 12),
        ([0xed, 0xb0, 0, 0], 16),
        ([0x10, 0, 0, 0], 8),
        ([0x20, 0, 0, 0], 7),
        ([0xdd, 0x7e, 0, 0], 19),
        ([0xfd, 0xcb, 0, 0x7e], 20),
        ([0x32, 0, 0x40, 0], 13),
        ([0xfd, 0x67, 0, 0], 9),
        ([0xdd, 0x26, 0, 0], 12),
        ([0xdd, 0x66, 0, 0], 19),
    ] {
        assert_eq!(super::base_cycles(code), t, "{code:02x?}");
    }
}

/// Every entry `base_cycles` can return equals the shortest of four
/// trials, each on fresh memory holding only the instruction's bytes.
#[test]
fn base_cycles_match_trials_on_fresh_memory() {
    struct Fresh(Vec<u8>);
    impl Z80Bus for Fresh {
        fn read(&mut self, a: u16) -> u8 {
            self.0[a as usize]
        }
        fn write(&mut self, _: u16, _: u8) {}
        fn input(&mut self, _: u16) -> u8 {
            0
        }
        fn output(&mut self, _: u16, _: u8) {}
    }
    let trials = |bytes: &[u8]| {
        [(1, 0), (1, 0xff), (0x100, 0), (0x100, 0xff)]
            .into_iter()
            .map(|(bc, f)| {
                let mut mem = vec![0; 0x10000];
                mem[..bytes.len()].copy_from_slice(bytes);
                let mut z = Z80::new();
                z.set_bc(bc);
                z.f = f;
                z.step_inner(&mut Fresh(mem))
            })
            .min()
            .unwrap()
    };
    for op in 0..=255u8 {
        let mut codes = vec![vec![0xcb, op], vec![0xed, op], vec![0xdd, 0xcb, 0, op]];
        // Prefixes start the other groups.
        if !matches!(op, 0xcb | 0xed | 0xdd | 0xfd) {
            codes.extend([vec![op], vec![0xdd, op]]);
        }
        for bytes in codes {
            let mut code = [0; 4];
            code[..bytes.len()].copy_from_slice(&bytes);
            assert_eq!(base_cycles(code), trials(&bytes), "{code:02x?}");
        }
    }
}

#[test]
fn base_cycles_reads_only_the_bytes_the_timing_needs() {
    // The opcode alone for `OUT (n),A`, the byte after a prefix, the one
    // after `ED` under `FD`, and the fourth after `DD CB`.
    for (code, read) in [
        ([0xd3, 0x7f, 0, 0], 1),
        ([0xed, 0x79, 0, 0], 2),
        ([0xdd, 0x21, 0, 0], 2),
        ([0xfd, 0xed, 0x44, 0], 3),
        ([0xdd, 0xcb, 0x05, 0x46], 4),
    ] {
        let mut end = 0;
        let t = base_cycles_of(|i| {
            end = end.max(i + 1);
            code[i]
        });
        assert_eq!((t, end), (base_cycles(code), read), "{code:02x?}");
    }
}
