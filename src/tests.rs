use crate::{EmuError, MAX_ROM_BYTES, Machine};

fn rom(pc: u32, words: &[u16]) -> Vec<u8> {
    let mut bytes = 0x00ff_ff00u32.to_be_bytes().to_vec();
    bytes.extend(pc.to_be_bytes());
    for word in words {
        bytes.extend(word.to_be_bytes());
    }
    bytes
}

#[test]
fn reset_reads_big_endian_vectors_and_nop_advances_one_word() {
    let mut md = Machine::from_rom(rom(10, &[0xffff, 0x4e71])).unwrap();
    assert_eq!(
        (md.cpu.a[7], md.cpu.pc, md.cpu.sr),
        (0x00ff_ff00, 10, 0x2700)
    );
    md.step().unwrap();
    assert_eq!((md.cpu.pc, md.cpu.sr), (12, 0x2700));
}

#[test]
fn moveq_sign_extends_selects_register_and_sets_nzvc_but_not_x() {
    let mut md = Machine::from_rom(rom(8, &[0x7680, 0x7400, 0x7e7f])).unwrap();
    md.cpu.sr |= 0x1f;
    md.step().unwrap();
    assert_eq!((md.cpu.d[3], md.cpu.sr), (0xffff_ff80, 0x2718));
    md.step().unwrap();
    assert_eq!((md.cpu.d[2], md.cpu.sr), (0, 0x2714));
    md.step().unwrap();
    assert_eq!(
        (md.cpu.d[7], md.cpu.d[3], md.cpu.sr),
        (127, 0xffff_ff80, 0x2710)
    );
}

#[test]
fn bus_mirrors_64k_ram_and_masks_the_address_to_24_bits() {
    let mut md = Machine::from_rom(rom(8, &[])).unwrap();
    md.bus.write8(0xe0_1234, 0xab).unwrap();
    md.bus.write8(0xff_1235, 0xcd).unwrap();
    assert_eq!(md.bus.read16(0x01fe_1234), Ok(0xabcd));
    assert_eq!(md.bus.read32(0xffff_fffe), Ok(0x00ff));
    assert_eq!(md.bus.write8(0, 1), Err(EmuError::ReadOnly(0)));
    assert_eq!(
        md.bus.write8(0xa1_0000, 1),
        Err(EmuError::Unmapped(0xa1_0000))
    );
}

#[test]
fn bus_writes_big_endian_words_and_longs_across_ram_mirrors() {
    let mut md = Machine::from_rom(rom(8, &[])).unwrap();
    md.bus.write16(0x01ff_1234, 0xcafe).unwrap();
    assert_eq!(md.bus.read8(0xe0_1234), Ok(0xca));
    assert_eq!(md.bus.read8(0xe0_1235), Ok(0xfe));
    md.bus.write32(0xe0_fffe, 0x1234_abcd).unwrap();
    assert_eq!(md.bus.read16(0xff_fffe), Ok(0x1234));
    assert_eq!(md.bus.read16(0xff_0000), Ok(0xabcd));
}

#[test]
fn bus_rejects_odd_writes_before_touching_ram() {
    let mut md = Machine::from_rom(rom(8, &[])).unwrap();
    md.bus.write32(0xff_1000, 0x0123_4567).unwrap();
    assert_eq!(
        md.bus.write16(0x01ff_1001, 0xffff),
        Err(EmuError::Unaligned(0xff_1001))
    );
    assert_eq!(
        md.bus.write32(0xff_1001, 0),
        Err(EmuError::Unaligned(0xff_1001))
    );
    assert_eq!(md.bus.read32(0xff_1000), Ok(0x0123_4567));
}

#[test]
fn bus_long_write_keeps_first_word_when_second_word_wraps_into_rom() {
    let mut md = Machine::from_rom(rom(8, &[])).unwrap();
    assert_eq!(
        md.bus.write32(0xffff_fffe, 0xface_5555),
        Err(EmuError::ReadOnly(0))
    );
    assert_eq!(md.bus.read16(0xff_fffe), Ok(0xface));
    assert_eq!(md.bus.read16(0), Ok(0x00ff));
    assert_eq!(md.bus.write32(0x1ffe, 1), Err(EmuError::Unmapped(0x1ffe)));
    assert_eq!(md.bus.write16(0, 1), Err(EmuError::ReadOnly(0)));
}

#[test]
fn clock_chunks_produce_identical_traces_in_both_regions() {
    use crate::{Access, BusEvent, Region};
    for (region, hz) in [(Region::Ntsc, 53_693_175), (Region::Pal, 53_203_424)] {
        let run = |chunks: &[u64]| {
            let mut md = Machine::from_rom_in_region(rom(8, &[0x70ff, 0x4e71]), region).unwrap();
            let mut trace = Vec::new();
            let mut retired = 0;
            for &ticks in chunks {
                retired += md
                    .advance_ticks_traced(ticks, |event| trace.push(event))
                    .unwrap();
            }
            assert_eq!(md.region().master_hz(), hz);
            assert_eq!((md.ticks(), retired, md.cpu.pc), (57, 2, 12));
            (md.cpu, trace)
        };
        let whole = run(&[57]);
        assert_eq!(whole, run(&[0, 27, 1, 9, 0, 18, 2]));
        assert_eq!(
            whole.1,
            [
                BusEvent {
                    tick: 28,
                    address: 8,
                    access: Access::Read16(0x70ff)
                },
                BusEvent {
                    tick: 56,
                    address: 10,
                    access: Access::Read16(0x4e71)
                },
            ]
        );
    }
}

#[test]
fn clock_step_uses_remaining_ticks_and_fault_stops_at_the_failing_slot() {
    let mut md = Machine::from_rom(rom(8, &[0x70ff, 0x7100])).unwrap();
    assert_eq!(md.advance_ticks(27), Ok(0));
    assert_eq!((md.cpu.pc, md.cpu.d[0]), (8, 0));
    md.step().unwrap();
    assert_eq!((md.ticks(), md.cpu.pc, md.cpu.d[0]), (28, 10, u32::MAX));
    let mut trace = Vec::new();
    assert_eq!(
        md.advance_ticks_traced(1000, |e| trace.push(e)),
        Err(EmuError::UnsupportedOpcode {
            pc: 10,
            opcode: 0x7100
        })
    );
    assert_eq!(
        (md.ticks(), md.cpu.pc, trace.len(), trace[0].tick),
        (56, 10, 1, 56)
    );
}

#[test]
fn clock_rejects_overflow_without_moving_time() {
    let mut md = Machine::from_rom(rom(8, &[])).unwrap();
    assert_eq!(md.advance_ticks(1), Ok(0));
    assert_eq!(md.advance_ticks(u64::MAX), Err(EmuError::ClockOverflow));
    assert_eq!(md.ticks(), 1);
}

#[test]
fn move_immediates_and_registers_preserve_upper_lanes_and_extend_flag() {
    let mut md = Machine::from_rom(rom(
        8,
        &[
            0x223c, 0xffff, 0x0102, 0x123c, 0xab00, 0x323c, 0x8000, 0x3401,
        ],
    ))
    .unwrap();
    md.cpu.sr |= 0x13;
    md.cpu.d[2] = 0xabcd_1234;
    for (register, expected, sr, ticks) in [
        (1, 0xffff_0102, 0x2718, 84),
        (1, 0xffff_0100, 0x2714, 140),
        (1, 0xffff_8000, 0x2718, 196),
        (2, 0xabcd_8000, 0x2718, 224),
    ] {
        md.step().unwrap();
        assert_eq!(
            (md.cpu.d[register], md.cpu.sr, md.ticks()),
            (expected, sr, ticks)
        );
    }
}

#[test]
fn move_absolute_to_absolute_and_byte_load_use_mirrored_ram() {
    let words = [
        0x76ff, 0x33c3, 0x00e0, 0x1234, 0x33f9, 0x00ff, 0x1234, 0x00e1, 0x2222, 0x1839, 0x00ff,
        0x2223,
    ];
    let mut md = Machine::from_rom(rom(8, &words)).unwrap();
    for _ in 0..4 {
        md.step().unwrap();
    }
    assert_eq!(md.bus.read16(0xff_2222), Ok(0xffff));
    assert_eq!(
        (md.cpu.d[4], md.cpu.sr, md.cpu.pc, md.ticks()),
        (0xff, 0x2708, 32, 448)
    );
}

#[test]
fn move_long_has_two_separately_visible_write_slots_and_keeps_faulting_pc() {
    let mut md = Machine::from_rom(rom(8, &[0x23fc, 0xcafe, 0xbabe, 0x00ff, 0xfffe])).unwrap();
    assert_eq!(md.advance_ticks(167), Ok(0));
    assert_eq!(md.bus.read16(0xff_fffe), Ok(0));
    assert_eq!(md.advance_ticks(1), Ok(0));
    assert_eq!(md.bus.read16(0xff_fffe), Ok(0xcafe));
    assert_eq!(md.step(), Err(EmuError::ReadOnly(0)));
    assert_eq!((md.ticks(), md.cpu.pc, md.cpu.sr), (196, 8, 0x2700));
}

#[test]
fn move_truncated_extension_and_odd_word_operand_fault_before_retirement() {
    let mut short = Machine::from_rom(rom(8, &[0x23fc, 0xfeed])).unwrap();
    assert_eq!(short.step(), Err(EmuError::Unmapped(12)));
    assert_eq!((short.cpu.pc, short.ticks()), (8, 84));
    let mut odd = Machine::from_rom(rom(8, &[0x3039, 0x00ff, 0x0001])).unwrap();
    assert_eq!(odd.step(), Err(EmuError::Unaligned(0xff_0001)));
    assert_eq!((odd.cpu.pc, odd.cpu.d[0], odd.ticks()), (8, 0, 112));
}

#[test]
fn pointer_movea_sign_extends_words_preserves_longs_and_flags_and_rejects_bytes() {
    // Independently encoded base-68000 MOVEA and address-register MOVE forms.
    let mut md = Machine::from_rom(rom(
        8,
        &[
            0x347c, 0xff80, // MOVEA.W #$FF80,A2
            0x267c, 0x89ab, 0xcdef, // MOVEA.L #$89ABCDEF,A3
            0x384b, // MOVEA.W A3,A4
            0x2a4a, // MOVEA.L A2,A5
            0x320a, // MOVE.W A2,D1
            0x2c0b, // MOVE.L A3,D6
            0x3c41, // MOVEA.W D1,A6
        ],
    ))
    .unwrap();
    md.cpu.sr = 0x271f;
    md.cpu.d[1] = 0x1234_5678;
    for (reg, value, pc, ticks) in [
        (2, 0xffff_ff80, 12, 56),
        (3, 0x89ab_cdef, 18, 140),
        (4, 0xffff_cdef, 20, 168),
        (5, 0xffff_ff80, 22, 196),
    ] {
        md.step().unwrap();
        assert_eq!(
            (md.cpu.a[reg], md.cpu.sr, md.cpu.pc, md.ticks()),
            (value, 0x271f, pc, ticks)
        );
    }
    md.step().unwrap();
    assert_eq!((md.cpu.d[1], md.cpu.sr), (0x1234_ff80, 0x2718));
    md.step().unwrap();
    assert_eq!((md.cpu.d[6], md.cpu.sr), (0x89ab_cdef, 0x2718));
    md.cpu.sr = 0x2707;
    md.step().unwrap();
    assert_eq!(
        (md.cpu.a[6], md.cpu.sr, md.ticks()),
        (0xffff_ff80, 0x2707, 280)
    );

    // MOVEA also accepts memory sources. With (A0)+,A0 the loaded address
    // replaces the completed source increment rather than incrementing the load.
    for (size, value, stride, ticks) in [(3, 0xffff_8001, 2, 56), (2, 0x8001_2345, 4, 84)] {
        for mode in [2, 3] {
            for dest in [0, 7] {
                let opcode = (size << 12) | (dest << 9) | 0x0040 | (mode << 3);
                let mut md = Machine::from_rom(rom(8, &[opcode])).unwrap();
                md.cpu.a[0] = 0xff_1000;
                md.cpu.sr = 0x271f;
                md.bus.write32(0xff_1000, 0x8001_2345).unwrap();
                md.step().unwrap();
                assert_eq!(
                    (
                        md.cpu.a[usize::from(dest)],
                        md.cpu.pc,
                        md.cpu.sr,
                        md.ticks()
                    ),
                    (value, 10, 0x271f, ticks)
                );
                if dest != 0 {
                    assert_eq!(md.cpu.a[0], 0xff_1000 + if mode == 3 { stride } else { 0 });
                }
            }
        }
    }

    for opcode in [0x1040, 0x107c, 0x1008, 0x1088, 0x1058] {
        let mut md = Machine::from_rom(rom(8, &[opcode, 0x1234])).unwrap();
        md.cpu.a[0] = 0xff_1000;
        md.cpu.sr = 0x271f;
        let before = md.cpu.a;
        let mut trace = Vec::new();
        assert_eq!(
            md.advance_ticks_traced(100, |event| trace.push(event)),
            Err(EmuError::UnsupportedOpcode { pc: 8, opcode })
        );
        assert_eq!(
            (md.cpu.a, md.cpu.pc, md.cpu.sr, md.ticks()),
            (before, 8, 0x271f, 28)
        );
        assert_eq!(trace.len(), 1); // Reject before extensions or operand side effects.
    }
}

#[test]
fn pointer_copy_loop_retires_ten_instructions_in_686_ticks() {
    use crate::{Access, Region};
    let words = [
        0x207c, 0x00e0, 0x1000, // MOVEA.L #$E01000,A0
        0x227c, 0x00ff, 0x2000, // MOVEA.L #$FF2000,A1
        0x7002, // MOVEQ #2,D0
        0x22d8, // MOVE.L (A0)+,(A1)+
        0x5340, // SUBQ.W #1,D0
        0x66fa, // BNE to the MOVE
        0x4e71,
    ];
    for region in [Region::Ntsc, Region::Pal] {
        let run = |chunks: &[u64]| {
            let mut md = Machine::from_rom_in_region(rom(8, &words), region).unwrap();
            md.bus.write32(0xe0_1000, 0x1234_5678).unwrap();
            md.bus.write32(0xe0_1004, 0x89ab_cdef).unwrap();
            let mut trace = Vec::new();
            let mut retired = 0;
            for &chunk in chunks {
                retired += md
                    .advance_ticks_traced(chunk, |event| trace.push(event))
                    .unwrap();
            }
            assert_eq!(
                (retired, md.ticks(), md.cpu.pc, md.cpu.d[0], md.cpu.sr),
                (10, 686, 30, 0, 0x2704)
            );
            assert_eq!((md.cpu.a[0], md.cpu.a[1]), (0xe0_1008, 0xff_2008));
            for (offset, byte) in [0x12, 0x34, 0x56, 0x78, 0x89, 0xab, 0xcd, 0xef]
                .into_iter()
                .enumerate()
            {
                assert_eq!(md.bus.read8(0xff_2000 + offset as u32), Ok(byte));
                assert_eq!(md.bus.read8(0xe0_1000 + offset as u32), Ok(byte));
            }
            (md.cpu, trace)
        };
        let whole = run(&[686]);
        assert_eq!(whole, run(&[1; 686]));
        assert_eq!(whole, run(&[195, 1, 55, 1, 28, 140, 265, 1]));
        let operands: Vec<_> = whole
            .1
            .iter()
            .filter(|e| e.address >= 0xe0_0000)
            .map(|e| (e.tick, e.address, e.access))
            .collect();
        assert_eq!(
            operands,
            [
                (252, 0xe0_1000, Access::Read16(0x1234)),
                (280, 0xe0_1002, Access::Read16(0x5678)),
                (308, 0xff_2000, Access::Write16(0x1234)),
                (336, 0xff_2002, Access::Write16(0x5678)),
                (490, 0xe0_1004, Access::Read16(0x89ab)),
                (518, 0xe0_1006, Access::Read16(0xcdef)),
                (546, 0xff_2004, Access::Write16(0x89ab)),
                (574, 0xff_2006, Access::Write16(0xcdef)),
            ]
        );
    }
}

#[test]
fn pointer_same_a7_resolves_destination_after_source_and_indirect_does_not_increment() {
    use crate::Access;
    // Exercise byte/word/long same-register operands, including A7's byte stride.
    for (size, stride, value, read_ticks, total_ticks) in [
        (1, 2, 0x80, 28, 84),
        (3, 2, 0x8001, 28, 84),
        (2, 4, 0x8001_2345, 56, 140),
    ] {
        for reg in [0, 7] {
            for (src_mode, dst_mode) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
                let opcode = (size << 12) | (reg << 9) | (dst_mode << 6) | (src_mode << 3) | reg;
                let mut md = Machine::from_rom(rom(8, &[opcode])).unwrap();
                let reg = usize::from(reg);
                let stride = if size == 1 && reg != 7 { 1 } else { stride };
                let start = 0xff_1000;
                md.cpu.a[reg] = start;
                md.cpu.sr = 0x271f;
                md.bus
                    .write32(
                        start,
                        if size == 1 {
                            value << 24
                        } else if size == 3 {
                            value << 16
                        } else {
                            value
                        },
                    )
                    .unwrap();
                let mut trace = Vec::new();
                assert_eq!(
                    md.advance_ticks_traced(28 + read_ticks - 1, |e| trace.push(e)),
                    Ok(0)
                );
                assert_eq!(md.cpu.a[reg], start); // No increment on just a longword's high half.
                assert_eq!(md.advance_ticks_traced(1, |e| trace.push(e)), Ok(0));
                let dest = start + if src_mode == 3 { stride } else { 0 };
                assert_eq!((md.cpu.a[reg], md.cpu.pc, md.cpu.sr), (dest, 8, 0x271f));
                assert_eq!(
                    md.advance_ticks_traced(total_ticks - 28 - read_ticks - 1, |e| trace.push(e)),
                    Ok(0)
                );
                assert_eq!(md.cpu.a[reg], dest);
                assert_eq!(md.advance_ticks_traced(1, |e| trace.push(e)), Ok(1));
                assert_eq!(
                    (md.cpu.a[reg], md.cpu.pc, md.cpu.sr, md.ticks()),
                    (
                        dest + if dst_mode == 3 { stride } else { 0 },
                        10,
                        0x2718,
                        total_ticks
                    )
                );
                let actual = match size {
                    1 => u32::from(md.bus.read8(dest).unwrap()),
                    3 => u32::from(md.bus.read16(dest).unwrap()),
                    _ => md.bus.read32(dest).unwrap(),
                };
                assert_eq!(actual, value);
                assert_eq!(trace[1].address, start);
                let writes: Vec<_> = trace
                    .iter()
                    .filter(|e| matches!(e.access, Access::Write8(_) | Access::Write16(_)))
                    .collect();
                assert_eq!(writes[0].address, dest);
                if size == 1 && reg == 7 && src_mode == 3 && dst_mode == 3 {
                    assert_eq!(
                        (md.cpu.a[7], writes[0].access),
                        (start + 4, Access::Write8(0x80))
                    );
                    assert_eq!(
                        (md.bus.read8(start + 1), md.bus.read8(start + 3)),
                        (Ok(0), Ok(0))
                    );
                }
            }
        }
    }
}

#[test]
fn pointer_faults_keep_only_completed_operand_increments_without_retirement() {
    use crate::Access;
    // Starter fault contract, not hardware bus/address-error exception frames.
    for (source, dest, error, ticks, source_after, events) in [
        (
            0xff_1001,
            0xff_2000,
            EmuError::Unaligned(0xff_1001),
            56,
            0xff_1001,
            1,
        ),
        (
            0xff_1000,
            0xff_2001,
            EmuError::Unaligned(0xff_2001),
            84,
            0xff_1002,
            2,
        ),
    ] {
        let mut md = Machine::from_rom(rom(8, &[0x32d8])).unwrap(); // MOVE.W (A0)+,(A1)+
        md.cpu.a[0] = source;
        md.cpu.a[1] = dest;
        md.cpu.sr = 0x271f;
        md.bus.write16(0xff_1000, 0xcafe).unwrap();
        md.bus.write32(0xff_2000, 0x1234_5678).unwrap();
        let mut trace = Vec::new();
        assert_eq!(md.advance_ticks_traced(ticks - 1, |e| trace.push(e)), Ok(0));
        assert_eq!(md.advance_ticks_traced(1, |e| trace.push(e)), Err(error));
        assert_eq!(
            (md.cpu.a[0], md.cpu.a[1], md.cpu.pc, md.cpu.sr, md.ticks()),
            (source_after, dest, 8, 0x271f, ticks)
        );
        assert_eq!(trace.len(), events);
        assert_eq!(md.bus.read32(0xff_2000), Ok(0x1234_5678));
    }

    // A7 byte source completion wraps the full 32-bit pointer before the
    // same-register destination fails in ROM. No destination increment is kept.
    let mut a7 = Machine::from_rom(rom(8, &[0x1edf])).unwrap();
    a7.cpu.a[7] = 0xffff_fffe;
    a7.cpu.sr = 0x271f;
    a7.bus.write8(0xff_fffe, 0x80).unwrap();
    let mut trace = Vec::new();
    assert_eq!(a7.advance_ticks_traced(56, |e| trace.push(e)), Ok(0));
    assert_eq!(a7.cpu.a[7], 0);
    assert_eq!(
        a7.advance_ticks_traced(28, |e| trace.push(e)),
        Err(EmuError::ReadOnly(0))
    );
    assert_eq!(
        (a7.cpu.a[7], a7.cpu.pc, a7.cpu.sr, a7.ticks()),
        (0, 8, 0x271f, 84)
    );
    assert_eq!(
        (trace.len(), trace[1].address, trace[1].access),
        (2, 0xff_fffe, Access::Read8(0x80))
    );

    // Destination extension faults also retain a completed source increment.
    let mut extension = Machine::from_rom(rom(8, &[0x33d8, 0x00ff])).unwrap();
    extension.cpu.a[0] = 0xff_1000;
    extension.cpu.sr = 0x271f;
    assert_eq!(extension.advance_ticks(111), Ok(0));
    assert_eq!(extension.advance_ticks(1), Err(EmuError::Unmapped(12)));
    assert_eq!(
        (
            extension.cpu.a[0],
            extension.cpu.pc,
            extension.cpu.sr,
            extension.ticks()
        ),
        (0xff_1002, 8, 0x271f, 112)
    );

    // A long source is incomplete if its second word faults: no increment/write.
    let mut read = Machine::from_rom(rom(8, &[0x22d8])).unwrap();
    read.cpu.a[0] = 8; // Opcode is the last readable ROM word.
    read.cpu.a[1] = 0xff_2000;
    read.cpu.sr = 0x271f;
    let mut trace = Vec::new();
    assert_eq!(read.advance_ticks_traced(83, |e| trace.push(e)), Ok(0));
    assert_eq!(
        read.advance_ticks_traced(1, |e| trace.push(e)),
        Err(EmuError::Unmapped(10))
    );
    assert_eq!(
        (
            read.cpu.a[0],
            read.cpu.a[1],
            read.cpu.pc,
            read.cpu.sr,
            read.ticks()
        ),
        (8, 0xff_2000, 8, 0x271f, 84)
    );
    assert_eq!(trace.len(), 2);
    assert_eq!(read.bus.read32(0xff_2000), Ok(0));

    // A destination's high word stays written, but only the completed source increments.
    for same_register in [false, true] {
        let mut write =
            Machine::from_rom(rom(8, &[if same_register { 0x20d8 } else { 0x22d8 }])).unwrap();
        let source = if same_register {
            0xffff_fffa
        } else {
            0xff_1000
        };
        write.cpu.a[0] = source;
        write.cpu.a[1] = 0xffff_fffe;
        write.cpu.sr = 0x271f;
        write.bus.write32(source, 0xcafe_babe).unwrap();
        let mut trace = Vec::new();
        assert_eq!(write.advance_ticks_traced(139, |e| trace.push(e)), Ok(0));
        assert_eq!(write.bus.read16(0xff_fffe), Ok(0xcafe));
        assert_eq!(
            write.advance_ticks_traced(1, |e| trace.push(e)),
            Err(EmuError::ReadOnly(0))
        );
        assert_eq!(
            (
                write.cpu.a[0],
                write.cpu.a[1],
                write.cpu.pc,
                write.cpu.sr,
                write.ticks()
            ),
            (source + 4, 0xffff_fffe, 8, 0x271f, 140)
        );
        assert_eq!(trace.len(), 4);
        assert_eq!(
            (trace[3].address, trace[3].access),
            (0xff_fffe, Access::Write16(0xcafe))
        );
        assert_eq!(write.bus.read16(0), Ok(0x00ff));
        // Retrying the failed transfer must not repeat the completed source increment.
        assert_eq!(write.step(), Err(EmuError::ReadOnly(0)));
        assert_eq!(write.cpu.a[0], source + 4);
    }
}

#[test]
fn control_quick_arithmetic_sets_all_five_flags_at_operand_width() {
    for (opcode, before, after, ccr, ticks) in [
        (0x5203, 0x1234_007f, 0x1234_0080, 0x0a, 28),
        (0x5303, 0x1234_0080, 0x1234_007f, 0x02, 28),
        (0x5303, 0xabcd_1200, 0xabcd_12ff, 0x19, 28),
        (0x5243, 0xabcd_ffff, 0xabcd_0000, 0x15, 28),
        (0x5083, 0xffff_fff8, 0, 0x15, 56),
        (0x5183, 8, 0, 4, 56),
    ] {
        let mut md = Machine::from_rom(rom(8, &[opcode])).unwrap();
        md.cpu.d[3] = before;
        md.cpu.sr = 0x271f;
        assert_eq!(md.advance_ticks(ticks - 1), Ok(0));
        assert_eq!((md.cpu.d[3], md.cpu.sr, md.cpu.pc), (before, 0x271f, 8));
        assert_eq!(md.advance_ticks(1), Ok(1));
        assert_eq!(
            (md.cpu.d[3], md.cpu.sr, md.cpu.pc),
            (after, 0x2700 | ccr, 10)
        );
    }
}

#[test]
fn control_branches_cover_all_condition_pairs_without_modifying_flags() {
    for (condition, yes, no) in [
        (2, 0, 1),
        (2, 0, 4),
        (3, 4, 0),
        (4, 0, 1),
        (5, 1, 0),
        (6, 0, 4),
        (7, 4, 0),
        (8, 0, 2),
        (9, 2, 0),
        (10, 0, 8),
        (11, 8, 0),
        (12, 10, 2),
        (13, 8, 10),
        (14, 10, 4),
        (15, 4, 10),
    ] {
        for (flags, pc, ticks) in [(yes, 12, 70), (no, 10, 56)] {
            let mut md = Machine::from_rom(rom(8, &[0x6002 | (condition << 8)])).unwrap();
            let sr = 0x2710 | flags;
            md.cpu.sr = sr;
            md.step().unwrap();
            assert_eq!((md.cpu.pc, md.ticks(), md.cpu.sr), (pc, ticks, sr));
        }
    }
}

#[test]
fn control_word_branches_use_extension_address_as_base_and_ff_is_short() {
    for (opcode, flags, pc, ticks) in [(0x6000, 0, 8, 70), (0x6700, 4, 8, 70), (0x6700, 0, 12, 84)]
    {
        let mut md = Machine::from_rom(rom(8, &[opcode, 0xfffe])).unwrap();
        md.cpu.sr |= flags;
        md.step().unwrap();
        assert_eq!((md.cpu.pc, md.ticks()), (pc, ticks));
    }
    let mut md = Machine::from_rom(rom(8, &[0x60ff])).unwrap();
    md.step().unwrap();
    assert_eq!((md.cpu.pc, md.ticks()), (9, 70));
    assert_eq!(md.step(), Err(EmuError::Unaligned(9)));
}

#[test]
fn control_countdown_replays_identically_across_internal_delays() {
    let run = |chunks: &[u64]| {
        let mut md = Machine::from_rom(rom(8, &[0x7003, 0x5340, 0x66fc, 0x4e71])).unwrap();
        let mut events = Vec::new();
        let mut retired = 0;
        for &chunk in chunks {
            retired += md
                .advance_ticks_traced(chunk, |e| events.push((e.tick, e.address)))
                .unwrap();
        }
        assert_eq!(
            (md.cpu.pc, md.cpu.d[0], md.cpu.sr, retired, md.ticks()),
            (16, 0, 0x2704, 8, 336)
        );
        events
    };
    let trace = run(&[336]);
    assert_eq!(trace, run(&[1; 336]));
    assert_eq!(
        trace,
        [
            (28, 8),
            (56, 10),
            (84, 12),
            (154, 10),
            (182, 12),
            (252, 10),
            (280, 12),
            (336, 14)
        ]
    );
}

#[test]
fn stack_nested_short_and_word_calls_restore_both_return_addresses() {
    let words = [
        0x6106, 0x4e71, 0xffff, 0xffff, 0x6100, 6, 0x4e75, 0xffff, 0x742a, 0x4e75,
    ];
    let mut md = Machine::from_rom(rom(8, &words)).unwrap();
    let sp = md.cpu.a[7];
    md.cpu.sr = 0x2713;
    md.step().unwrap();
    assert_eq!(
        (
            md.cpu.pc,
            md.cpu.a[7],
            md.bus.read32(sp - 4),
            md.cpu.sr,
            md.ticks()
        ),
        (16, sp - 4, Ok(10), 0x2713, 126)
    );
    md.step().unwrap();
    assert_eq!(
        (md.cpu.pc, md.cpu.a[7], md.bus.read32(sp - 8), md.ticks()),
        (24, sp - 8, Ok(20), 252)
    );
    md.step().unwrap();
    for (pc, stack, ticks) in [(20, sp - 4, 392), (10, sp, 504), (12, sp, 532)] {
        md.step().unwrap();
        assert_eq!(
            (md.cpu.pc, md.cpu.a[7], md.cpu.sr, md.ticks()),
            (pc, stack, 0x2710, ticks)
        );
    }
    assert_eq!(md.cpu.d[2], 42);
}

#[test]
fn stack_negative_call_from_ram_preserves_the_full_return_pc() {
    let mut md = Machine::from_rom(rom(0x00e1_0020, &[])).unwrap();
    md.bus.write16(0xe1_0020, 0x61fc).unwrap();
    md.bus.write16(0xe1_001e, 0x4e75).unwrap();
    let sp = md.cpu.a[7];
    md.step().unwrap();
    assert_eq!(
        (md.cpu.pc, md.bus.read32(sp - 4)),
        (0xe1_001e, Ok(0xe1_0022))
    );
    md.step().unwrap();
    assert_eq!((md.cpu.pc, md.cpu.a[7], md.ticks()), (0xe1_0022, sp, 238));
}

#[test]
fn stack_faults_do_not_commit_sp_or_pc_and_do_not_undo_prior_transfers() {
    let mut call = Machine::from_rom(rom(0x0100_0008, &[0x6102])).unwrap();
    call.cpu.a[7] = 2;
    assert_eq!(call.step(), Err(EmuError::ReadOnly(0)));
    assert_eq!(
        (call.cpu.pc, call.cpu.a[7], call.bus.read16(0xff_fffe)),
        (0x0100_0008, 2, Ok(0x0100))
    );
    let mut ret = Machine::from_rom(rom(8, &[0x4e75])).unwrap();
    ret.cpu.a[7] = 0xff_0001;
    assert_eq!(ret.step(), Err(EmuError::Unaligned(0xff_0001)));
    assert_eq!((ret.cpu.pc, ret.cpu.a[7]), (8, 0xff_0001));
}

fn interrupt_rom(main: &[u16], handler: &[u16]) -> Vec<u8> {
    let mut image = rom(0x100, &[]);
    image.resize(0x160, 0);
    for vector in [8, 28, 31] {
        image[vector * 4..vector * 4 + 4].copy_from_slice(&0x140u32.to_be_bytes());
    }
    for (start, words) in [(0x100, main), (0x140, handler)] {
        for (slot, word) in image[start..].as_chunks_mut::<2>().0.iter_mut().zip(words) {
            slot.copy_from_slice(&word.to_be_bytes());
        }
    }
    image
}

#[test]
fn irq_signature_finishes_store_before_entry_and_rte_resumes_exact_state() {
    let main = [
        0x46fc, 0x2000, 0x23fc, 0x5255, 0x5354, 0x00ff, 0x0010, 0x4e71,
    ];
    let image = interrupt_rom(&main, &[0x722a, 0x4e73]);
    for chunk in [1, 308] {
        let mut md = Machine::from_rom(image.clone()).unwrap();
        let sp = md.cpu.a[7];
        md.step().unwrap();
        assert_eq!((md.cpu.sr, md.ticks()), (0x2000, 112));
        assert_eq!(md.advance_ticks(28), Ok(0));
        md.set_interrupt_level(4).unwrap();
        assert_eq!(md.advance_ticks(168), Ok(1));
        assert_eq!(
            (md.cpu.pc, md.bus.read32(0xff_0010)),
            (0x10e, Ok(0x5255_5354))
        );
        for _ in 0..308 / chunk {
            assert_eq!(md.advance_ticks(chunk), Ok(0));
        }
        assert_eq!(
            (md.cpu.pc, md.cpu.sr, md.cpu.a[7], md.ticks()),
            (0x140, 0x2400, sp - 6, 616)
        );
        assert_eq!(
            (md.bus.read16(sp - 6), md.bus.read32(sp - 4)),
            (Ok(0x2000), Ok(0x10e))
        );
        md.set_interrupt_level(0).unwrap();
        md.step().unwrap();
        md.step().unwrap();
        assert_eq!(
            (md.cpu.pc, md.cpu.sr, md.cpu.a[7], md.cpu.d[1]),
            (0x10e, 0x2000, sp, 42)
        );
        md.step().unwrap();
        assert_eq!((md.cpu.pc, md.ticks()), (0x110, 812));
    }
}

#[test]
fn irq_respects_mask_latches_level_seven_edge_and_rejects_invalid_level() {
    let mut md = Machine::from_rom(interrupt_rom(&[0x4e71, 0x4e71], &[0x4e73])).unwrap();
    md.set_interrupt_level(4).unwrap();
    assert_eq!(
        md.set_interrupt_level(8),
        Err(EmuError::InvalidInterruptLevel(8))
    );
    md.step().unwrap();
    assert_eq!(md.cpu.pc, 0x102);
    md.set_interrupt_level(7).unwrap();
    assert_eq!(md.advance_ticks(308), Ok(0));
    assert_eq!(md.cpu.pc, 0x140);
    md.step().unwrap();
    md.step().unwrap();
    assert_eq!(md.cpu.pc, 0x104);
    md.set_interrupt_level(0).unwrap();
    md.set_interrupt_level(7).unwrap();
    md.set_interrupt_level(0).unwrap();
    assert_eq!(md.advance_ticks(308), Ok(0));
    assert_eq!(md.cpu.pc, 0x140);
}

#[test]
fn irq_privilege_frame_uses_supervisor_stack_and_rte_restores_user_stack() {
    for privileged in [0x4e73, 0x46fc] {
        let mut md =
            Machine::from_rom(interrupt_rom(&[0x46fc, 0x0015, privileged], &[0x4e73])).unwrap();
        let ssp = md.cpu.a[7];
        md.step().unwrap();
        assert_eq!((md.cpu.sr, md.cpu.a[7]), (0x15, 0));
        md.cpu.a[7] = 0xff_8000;
        assert_eq!(md.advance_ticks(238), Ok(0));
        assert_eq!(
            (md.cpu.pc, md.cpu.a[7], md.cpu.sr),
            (0x140, ssp - 6, 0x2015)
        );
        assert_eq!(
            (md.bus.read16(ssp - 6), md.bus.read32(ssp - 4)),
            (Ok(0x15), Ok(0x104))
        );
        md.step().unwrap();
        assert_eq!(
            (md.cpu.pc, md.cpu.sr, md.cpu.a[7]),
            (0x104, 0x15, 0xff_8000)
        );
    }
}

#[test]
fn irq_asserted_level_reappears_after_rte_lowers_mask() {
    let mut md = Machine::from_rom(interrupt_rom(&[0x46fc, 0x2000, 0x4e71], &[0x4e73])).unwrap();
    md.step().unwrap();
    for level in [4, 7] {
        md.set_interrupt_level(level).unwrap();
        for _ in 0..2 {
            assert_eq!(md.advance_ticks(308), Ok(0));
            assert_eq!(md.cpu.pc, 0x140);
            md.step().unwrap();
            assert_eq!((md.cpu.pc, md.cpu.sr), (0x104, 0x2000));
        }
        md.set_interrupt_level(0).unwrap();
    }
}

#[test]
fn irq_frame_fault_reports_the_failed_transfer_without_retiring() {
    let mut md = Machine::from_rom(interrupt_rom(&[0x4e71], &[0x4e73])).unwrap();
    md.cpu.set_status(0x2000);
    md.cpu.a[7] = 4;
    md.set_interrupt_level(4).unwrap();
    assert_eq!(md.advance_ticks(308), Err(EmuError::ReadOnly(0)));
    assert_eq!(
        (md.cpu.pc, md.cpu.a[7], md.ticks(), md.bus.read16(0xff_fffe)),
        (0x100, 4, 84, Ok(0x2000))
    );
}

#[test]
fn invalid_image_sizes_are_rejected() {
    for size in [0, 7, MAX_ROM_BYTES + 1] {
        assert!(matches!(
            Machine::from_rom(vec![0; size]),
            Err(EmuError::InvalidRomSize)
        ));
    }
    assert!(Machine::from_rom(vec![0; MAX_ROM_BYTES]).is_ok());
}

#[test]
fn unknown_opcode_does_not_advance_pc() {
    let mut md = Machine::from_rom(rom(8, &[0x7100])).unwrap();
    assert_eq!(
        md.step(),
        Err(EmuError::UnsupportedOpcode {
            pc: 8,
            opcode: 0x7100
        })
    );
    assert_eq!(md.cpu.pc, 8);
}

#[test]
fn misaligned_and_unmapped_fetches_do_not_advance_pc() {
    for (pc, error) in [(9, EmuError::Unaligned(9)), (10, EmuError::Unmapped(10))] {
        let mut md = Machine::from_rom(rom(pc, &[0x4e71])).unwrap();
        assert_eq!(md.step(), Err(error));
        assert_eq!(md.cpu.pc, pc);
    }
}
