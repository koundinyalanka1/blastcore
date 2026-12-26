//! Conformance against the MIT-licensed SingleStepTests/m68000 vectors.
//! Run: `SST_M68000=local-media/m68000-tests/v1 cargo test --release --lib m68000_vectors -- --ignored --nocapture`
#![allow(clippy::needless_range_loop)]

use super::*;
use std::{fs, path::PathBuf};

#[test]
fn cached_base_cycles_match_all_zero_bus_trials() {
    struct Trial(u16);
    impl M68kBus for Trial {
        fn read8(&mut self, _: u32) -> u8 {
            0
        }
        fn read16(&mut self, addr: u32) -> u16 {
            if addr == 0x1000 { self.0 } else { 0 }
        }
        fn write8(&mut self, _: u32, _: u8) {}
        fn write16(&mut self, _: u32, _: u16) {}
    }
    for op in 0..=u16::MAX {
        let mut cpu = M68000::new();
        cpu.pc = 0x1000;
        cpu.trial = true;
        let cycles = cpu.step(&mut Trial(op));
        assert!(cycles > 0 && cycles <= u16::MAX as u32);
        assert_eq!(base_cycles(op), cycles, "opcode {op:04x}");
        assert_eq!(base_cycles(op), cycles, "cached opcode {op:04x}");
    }
}

#[test]
fn move_cycles_and_illegal_encodings_match_the_addressing_modes() {
    // With zero operands every word and long access is aligned.
    for op in 0x1000u16..0x4000 {
        let byte = op >> 12 == 1;
        let long = op >> 12 == 2;
        let (sm, sr) = (op >> 3 & 7, op & 7);
        let (dm, dr) = (op >> 6 & 7, op >> 9 & 7);
        let illegal = (sm == 7 && sr > 4) || (dm == 7 && dr > 1) || (byte && (sm == 1 || dm == 1));
        let want = if illegal {
            34
        } else {
            let src = M68000::ea_time(sm, sr, long);
            let dst = if dm == 4 {
                4
            } else {
                M68000::ea_time(dm, dr, false)
            };
            4 + src + dst + if long && dm >= 2 { 4 } else { 0 }
        };
        assert_eq!(base_cycles(op), want, "MOVE {op:04x}");
    }
}

struct TestBus {
    mem: Vec<u8>,
    touched: Vec<u32>,
    /// Whether `read16_fast` answers: alternate cases take both paths of
    /// the instructions that use it.
    fast: bool,
}

impl M68kBus for TestBus {
    fn read8(&mut self, addr: u32) -> u8 {
        self.mem[addr as usize & 0xff_ffff]
    }
    fn read16(&mut self, addr: u32) -> u16 {
        let a = addr as usize & 0xff_fffe;
        u16::from_be_bytes([self.mem[a], self.mem[a + 1]])
    }
    fn write8(&mut self, addr: u32, v: u8) {
        let a = addr & 0xff_ffff;
        self.touched.push(a);
        self.mem[a as usize] = v;
    }
    fn write16(&mut self, addr: u32, v: u16) {
        let a = addr & 0xff_fffe;
        self.write8(a, (v >> 8) as u8);
        self.write8(a + 1, v as u8);
    }
    fn read16_fast(&mut self, addr: u32) -> Option<u16> {
        self.fast.then(|| self.read16(addr))
    }
}

struct State {
    regs: [u32; 19],
    prefetch: [u32; 2],
    ram: Vec<(u32, u16)>,
}

struct Cursor<'a>(&'a [u8], usize);
impl Cursor<'_> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.0[self.1..self.1 + 4].try_into().unwrap());
        self.1 += 4;
        v
    }
    fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes(self.0[self.1..self.1 + 2].try_into().unwrap());
        self.1 += 2;
        v
    }
    fn state(&mut self) -> State {
        self.u32();
        assert_eq!(self.u32(), 0x0123_4567);
        let mut regs = [0; 19];
        for r in &mut regs {
            *r = self.u32();
        }
        let prefetch = [self.u32(), self.u32()];
        let n = self.u32();
        let ram = (0..n).map(|_| (self.u32(), self.u16())).collect();
        State {
            regs,
            prefetch,
            ram,
        }
    }
}

fn run_file(path: &PathBuf, bus: &mut TestBus) -> (usize, usize, usize, usize, usize, Vec<String>) {
    let data = fs::read(path).unwrap();
    let mut c = Cursor(&data, 0);
    assert_eq!(c.u32(), 0x1a3f_5d71);
    let count = c.u32() as usize;
    let (mut pass, mut cyc_ok, mut aerr, mut apass) = (0, 0, 0, 0);
    let mut fails = Vec::new();
    for _ in 0..count {
        c.u32();
        assert_eq!(c.u32(), 0xabc1_2367);
        c.u32();
        c.u32();
        let len = c.u32() as usize;
        let name = String::from_utf8_lossy(&data[c.1..c.1 + len]).to_string();
        c.1 += len;
        let init = c.state();
        let fin = c.state();
        c.u32();
        assert_eq!(c.u32(), 0x4567_89ab);
        let cycles = c.u32();
        let ntx = c.u32();
        let mut addr_err = false;
        for _ in 0..ntx {
            let tw = data[c.1];
            addr_err |= tw == 4 || tw == 5;
            c.1 += 5;
            if tw != 0 {
                c.1 += 20;
            }
        }
        for a in bus.touched.drain(..) {
            bus.mem[a as usize] = 0;
        }
        let pc = init.regs[18].wrapping_sub(4);
        bus.write16(pc, init.prefetch[0] as u16);
        bus.write16(pc.wrapping_add(2), init.prefetch[1] as u16);
        for &(a, v) in &init.ram {
            bus.write16(a, v);
        }
        let mut cpu = M68000::new();
        cpu.d.copy_from_slice(&init.regs[0..8]);
        cpu.a[..7].copy_from_slice(&init.regs[8..15]);
        cpu.set_state(init.regs[17] as u16, init.regs[15], init.regs[16]);
        cpu.pc = pc;
        bus.fast = !bus.fast;
        let used = cpu.step(bus);
        let f = &fin.regs;
        let mut errs = Vec::new();
        for i in 0..8 {
            if cpu.d[i] != f[i] {
                errs.push(format!("d{i}={:08x} want {:08x}", cpu.d[i], f[i]));
            }
        }
        for i in 0..7 {
            if cpu.a[i] != f[8 + i] {
                errs.push(format!("a{i}={:08x} want {:08x}", cpu.a[i], f[8 + i]));
            }
        }
        if cpu.usp() != f[15] {
            errs.push(format!("usp={:08x} want {:08x}", cpu.usp(), f[15]));
        }
        if cpu.ssp() != f[16] {
            errs.push(format!("ssp={:08x} want {:08x}", cpu.ssp(), f[16]));
        }
        if u32::from(cpu.sr()) != f[17] {
            errs.push(format!("sr={:04x} want {:04x}", cpu.sr(), f[17]));
        }
        // The vector's PC is two words past the next instruction, which the
        // prefetch queue holds. STOP stops without refilling it, so its PC is
        // the next instruction itself.
        let want_pc = if cpu.stopped {
            f[18]
        } else {
            f[18].wrapping_sub(4)
        };
        if cpu.pc != want_pc {
            errs.push(format!("pc={:08x} want {want_pc:08x}", cpu.pc));
        }
        for &(a, v) in &fin.ram {
            let got = bus.read16(a);
            if got != v {
                errs.push(format!("ram[{a:06x}]={got:04x} want {v:04x}"));
                break;
            }
        }
        if addr_err {
            aerr += 1;
            if errs.is_empty() && used == cycles {
                apass += 1;
            } else if fails.len() < 4 {
                fails.push(format!("{name}: {errs:?} cycles {used} want {cycles}"));
            }
            continue;
        }
        if errs.is_empty() {
            pass += 1;
            if used == cycles {
                cyc_ok += 1;
            } else if fails.len() < 3 {
                fails.push(format!("{name}: cycles {used} want {cycles}"));
            }
        } else if fails.len() < 3 {
            fails.push(format!("{name}: {}", errs.join(", ")));
        }
    }
    (count - aerr, pass, cyc_ok, aerr, apass, fails)
}

#[test]
#[ignore = "needs SST_M68000 pointing at SingleStepTests/m68000 v1"]
fn m68000_vectors() {
    let dir = std::env::var("SST_M68000").expect("set SST_M68000");
    let filter = std::env::var("SST_FILTER").unwrap_or_default();
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.ends_with(".json.bin") && name.contains(&filter)
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no vector files matched {filter:?}");
    let mut bus = TestBus {
        mem: vec![0; 1 << 24],
        touched: Vec::new(),
        fast: false,
    };
    let (mut total, mut passed, mut timed, mut aerrs, mut apassed) = (0, 0, 0, 0, 0);
    for f in &files {
        let (n, p, c, ae, ap, fails) = run_file(f, &mut bus);
        aerrs += ae;
        apassed += ap;
        total += n;
        passed += p;
        timed += c;
        let name = f.file_name().unwrap().to_string_lossy();
        println!("{name:28} {p:5}/{n} state, {c:5} cycles, addr-err {ap}/{ae}");
        for e in fails {
            println!("    {e}");
        }
    }
    println!(
        "TOTAL {passed}/{total} state, {timed} cycle-exact; address-error cases {apassed}/{aerrs}"
    );
    if filter.is_empty() {
        // The pinned v1 corpus. Do not silently pass a partial checkout.
        assert_eq!((files.len(), total, aerrs), (127, 261_894, 55_606));
    }
    assert!(total + aerrs > 0, "no test cases");
    let min: f64 =
        std::env::var("SST_MIN").map_or(1.0, |s| s.parse().expect("SST_MIN must be a fraction"));
    assert!((0.0..=1.0).contains(&min));
    assert!(
        timed as f64 >= min * total as f64,
        "ordinary state or cycle mismatch"
    );
    assert!(
        apassed as f64 >= min * aerrs as f64,
        "address-error state or cycle mismatch"
    );
}

struct WriteLogBus {
    mem: Vec<u8>,
    writes16: Vec<(u32, u16)>,
}

impl WriteLogBus {
    fn new() -> Self {
        Self {
            mem: vec![0; 0x10000],
            writes16: Vec::new(),
        }
    }
    fn put16(&mut self, addr: u32, v: u16) {
        let a = addr as usize;
        self.mem[a] = (v >> 8) as u8;
        self.mem[a + 1] = v as u8;
    }
    fn put32(&mut self, addr: u32, v: u32) {
        self.put16(addr, (v >> 16) as u16);
        self.put16(addr + 2, v as u16);
    }
}

impl M68kBus for WriteLogBus {
    fn read8(&mut self, addr: u32) -> u8 {
        self.mem[addr as usize & 0xffff]
    }
    fn read16(&mut self, addr: u32) -> u16 {
        let a = addr as usize & 0xfffe;
        u16::from_be_bytes([self.mem[a], self.mem[a + 1]])
    }
    fn write8(&mut self, addr: u32, v: u8) {
        self.mem[addr as usize & 0xffff] = v;
    }
    fn write16(&mut self, addr: u32, v: u16) {
        let a = addr & 0xffff;
        self.writes16.push((a, v));
        self.put16(a, v);
    }
}

#[test]
fn dbcc_checks_all_conditions_and_only_decrements_the_low_word() {
    let mut bus = WriteLogBus::new();
    bus.put16(0x1002, 0xfffa);
    for flags in 0..16 {
        let [c, v, z, n] = [C, V, Z, N].map(|bit| flags & bit != 0);
        // Even conditions T, HI, CC, NE, VC, PL, GE, GT. The following
        // odd condition inverts each, including DBF (always decrement).
        let even = [true, !(c || z), !c, !z, !v, !n, n == v, !z && n == v];
        for cc in 0..16u16 {
            bus.put16(0x1000, 0x50cd | cc << 8); // DBcc D5,$0FFC
            let met = even[usize::from(cc / 2)] ^ (cc & 1 != 0);
            for counter in [0u16, 1, 0xffff] {
                let mut cpu = M68000::new();
                cpu.pc = 0x1000;
                cpu.set_sr(0x2710 | flags);
                cpu.d[5] = 0x1234_0000 | u32::from(counter);
                let (pc, low, clocks) = if met {
                    (0x1004, counter, 12)
                } else if counter == 0 {
                    (0x1004, 0xffff, 14)
                } else {
                    (0x0ffc, counter - 1, 10)
                };
                let elapsed = cpu.step(&mut bus);
                assert_eq!(
                    (cpu.pc, cpu.d[5], cpu.sr(), elapsed),
                    (pc, 0x1234_0000 | u32::from(low), 0x2710 | flags, clocks),
                    "cc {cc}, flags {flags}, counter {counter}"
                );
            }
        }
    }
    assert!(bus.writes16.is_empty());
}

/// Logs data byte accesses; instruction words come from `mem`.
struct ByteLogBus {
    mem: Vec<u8>,
    reads8: Vec<u32>,
    writes8: Vec<(u32, u8)>,
}

impl M68kBus for ByteLogBus {
    fn read8(&mut self, addr: u32) -> u8 {
        self.reads8.push(addr);
        0
    }
    fn read16(&mut self, addr: u32) -> u16 {
        let a = addr as usize & 0xfffe;
        u16::from_be_bytes([self.mem[a], self.mem[a + 1]])
    }
    fn write8(&mut self, addr: u32, v: u8) {
        self.writes8.push((addr, v));
    }
    fn write16(&mut self, _: u32, _: u16) {}
}

#[test]
fn scc_and_clr_write_memory_without_reading_it() {
    // As in GPGX, neither makes the 68000's read before the write: on the
    // Mega Drive's Z80 bus it would cost a second wait cycle (Universal
    // Driver Demo, Boogerman and other sound drivers set Z80 flags with ST).
    for (op, v) in [(0x50f9u16, 0xff), (0x4239, 0)] {
        let mut bus = ByteLogBus {
            mem: vec![0; 0x10000],
            reads8: Vec::new(),
            writes8: Vec::new(),
        };
        // ST $A00004 / CLR.B $A00004
        for (i, w) in [op, 0x00a0, 0x0004].iter().enumerate() {
            bus.mem[0x1000 + 2 * i..][..2].copy_from_slice(&w.to_be_bytes());
        }
        let mut cpu = M68000::new();
        cpu.pc = 0x1000;
        assert_eq!(cpu.step(&mut bus), 20, "{op:04x}");
        assert!(bus.reads8.is_empty(), "{op:04x} reads {:x?}", bus.reads8);
        assert_eq!(bus.writes8, [(0xa0_0004, v)], "{op:04x}");
    }
}

#[test]
fn divide_overflow_sets_v_and_n_and_clears_z_except_in_gpgx_parity() {
    let parity = cfg!(feature = "gpgx-parity");
    // DIVU #4, D3 and DIVS #-1, D3, each after a result of zero set Z.
    for (op, imm, d3) in [(0x86fc, 4, 0x4_0000), (0x87fc, 0xffff, 0x8000_0000)] {
        let mut bus = WriteLogBus::new();
        bus.put16(0x1000, op);
        bus.put16(0x1002, imm);
        let mut cpu = M68000::new();
        cpu.pc = 0x1000;
        cpu.d[3] = d3;
        cpu.sr = 0x2704; // Z
        cpu.step(&mut bus);
        let signed_min = op == 0x87fc && parity;
        // GPGX makes $80000000 / -1 a zero quotient rather than overflow.
        let want = if signed_min {
            (0, 0x2704)
        } else {
            (d3, 0x270a | if parity { 4 } else { 0 })
        };
        assert_eq!((cpu.d[3], cpu.sr), want, "{op:04x}");
    }
}

#[test]
fn move_long_predecrement_writes_low_word_before_high_word() {
    let mut bus = WriteLogBus::new();
    // MOVE.L D0, -(A0) = 0x2100
    bus.put16(0x1000, 0x2100);
    let mut cpu = M68000::new();
    cpu.pc = 0x1000;
    cpu.d[0] = 0x1234_5678;
    cpu.a[0] = 0x2004;
    cpu.step(&mut bus);
    assert_eq!(cpu.a[0], 0x2000);
    assert_eq!(bus.writes16, vec![(0x2002, 0x5678), (0x2000, 0x1234)]);
}

#[test]
fn trace_clears_stop_takes_34_cycles_and_is_suppressed_by_aborted_traps() {
    let mut bus = WriteLogBus::new();
    bus.put32(9 * 4, 0x3000); // Trace vector
    bus.put32(4 * 4, 0x3100); // Illegal vector
    bus.put32(32 * 4, 0x3200); // TRAP #0 vector
    // STOP #$2700 with T=1 set beforehand
    bus.put16(0x1000, 0x4e72);
    bus.put16(0x1002, 0x2700);
    let mut cpu = M68000::new();
    cpu.set_state(0xa700, 0x4000, 0x5000);
    cpu.pc = 0x1000;
    cpu.step(&mut bus);
    assert!(cpu.stopped);
    let cyc = cpu.step(&mut bus);
    assert_eq!(cyc, 34, "trace exception takes 34 cycles");
    assert!(!cpu.stopped, "trace wakes the CPU from STOP");
    assert_eq!(cpu.pc, 0x3000);

    // ILLEGAL with T=1 must NOT leave trace_pending set on entry to vector 4.
    bus.put16(0x1100, 0x4afc);
    bus.put16(0x3100, 0x4e71); // NOP
    cpu.set_state(0xa700, 0x4000, 0x5000);
    cpu.pc = 0x1100;
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3100);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3102, "no spurious trace after ILLEGAL");

    // TRAP #0 with T=1 must NOT trace on entry to vector 32.
    bus.put16(0x1200, 0x4e40);
    bus.put16(0x3200, 0x4e71);
    cpu.set_state(0xa700, 0x4000, 0x5000);
    cpu.pc = 0x1200;
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3200);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3202, "no spurious trace after TRAP");
}

#[test]
fn a_chk_trap_takes_38_or_40_cycles_by_how_it_compared() {
    let mut bus = WriteLogBus::new();
    bus.put32(6 * 4, 0x3200); // CHK
    bus.put16(0x1010, 0x4181); // CHK.W D1, D0
    let parity = cfg!(feature = "gpgx-parity");
    // (D0, bound in D1, cycles), as MAME's microcoded 68000 takes them; a
    // parity build takes GPGX's 40 for every negative D0.
    let cases: [(u16, u16, u32); 5] = [
        (5, 10, 10),                                    // within the bound
        (11, 10, 38),                                   // above it
        (0xfffb, 0xfff6, if parity { 40 } else { 38 }), // -5: negative and above -10
        (0xfffb, 10, 40),                               // -5: negative within the bound
        // -30000: negative within 30000, but the bound less D0 overflows 16 bits.
        (0x8ad0, 0x7530, if parity { 40 } else { 38 }),
    ];
    for (dn, bound, cycles) in cases {
        let mut cpu = M68000::new();
        cpu.set_state(0x2700, 0x4000, 0x5000);
        cpu.pc = 0x1010;
        cpu.d[0] = u32::from(dn);
        cpu.d[1] = u32::from(bound);
        assert_eq!(cpu.step(&mut bus), cycles, "D0 {dn:04x}, bound {bound:04x}");
        let trapped = cycles != 10;
        assert_eq!(cpu.pc, if trapped { 0x3200 } else { 0x1012 });
        assert_eq!(cpu.sr() & 8 != 0, trapped && dn & 0x8000 != 0, "N");
    }
}

/// A handler may leave an address error without RTE (FELIZ 2005! starts the
/// program again), and the next error is then an ordinary one. Only a fault
/// while the exception is stacked halts a 68000; GPGX halts here.
#[test]
fn a_second_address_error_without_an_rte_between_is_taken() {
    let mut bus = WriteLogBus::new();
    bus.put32(3 * 4, 0x3300);
    bus.put16(0x1000, 0x3010); // MOVE.W (A0),D0
    bus.put16(0x3300, 0x4e71); // NOP
    let mut cpu = M68000::new();
    cpu.set_state(0x2700, 0x4000, 0x5000);
    for halts in [false, cfg!(feature = "gpgx-parity")] {
        cpu.pc = 0x1000;
        cpu.a[0] = 0x2001;
        cpu.step(&mut bus);
        assert_eq!(cpu.halted, halts);
        if !halts {
            assert_eq!(cpu.pc, 0x3300);
            cpu.step(&mut bus);
        }
    }
    // An RTE ends it.
    cpu.reset(&mut bus);
    cpu.set_state(0x2700, 0x4000, 0x5000);
    bus.put16(0x3300, 0x4e73);
    for _ in 0..3 {
        cpu.pc = 0x1000;
        cpu.step(&mut bus);
        assert_eq!((cpu.pc, cpu.halted), (0x3300, false));
        // Drop the seven-word frame's first four words, as handlers do.
        cpu.a[7] += 8;
        cpu.step(&mut bus);
        assert!(!cpu.halted);
    }
}

/// The status word's I/N bit tells whether the exception processing itself
/// faulted. An instruction of a handler is an instruction all the same (Mean
/// Bean Machine (J) [x] crashes in one); GPGX sets the bit until the RTE.
#[test]
fn an_address_error_in_a_handler_is_an_instructions() {
    let mut bus = WriteLogBus::new();
    bus.put32(3 * 4, 0x3300);
    bus.put32(4 * 4, 0x3100);
    bus.put16(0x1000, 0x4afc); // ILLEGAL
    bus.put16(0x3100, 0x3010); // MOVE.W (A0),D0
    let mut cpu = M68000::new();
    cpu.set_state(0x2700, 0x4000, 0x5000);
    cpu.pc = 0x1000;
    cpu.a[0] = 0x2001;
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3100);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x3300);
    let status = bus.read16(cpu.a[7]);
    let marked = cfg!(feature = "gpgx-parity");
    assert_eq!(status & 0x1f, 0x15 | if marked { 8 } else { 0 });
}

#[test]
fn rejects_68020_only_cmpi_tst_checks_chk_movem_and_double_fault() {
    let mut bus = WriteLogBus::new();
    bus.put32(4 * 4, 0x3100); // Illegal
    bus.put32(6 * 4, 0x3200); // CHK
    bus.put32(3 * 4, 0x3301); // Odd Address Error vector -> double fault

    let mut cpu = M68000::new();
    // CMPI.W #0, 0(PC) (0x0c7a) and TST.W A0 (0x4a48) and TST.W #0 (0x4a7c) are 68020-only.
    for op in [0x0c7a_u16, 0x4a48, 0x4a7c] {
        bus.put16(0x1000, op);
        cpu.set_state(0x2700, 0x4000, 0x5000);
        cpu.pc = 0x1000;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, 0x3100, "opcode {op:04x} must trap Illegal");
    }

    // CHK.W D1, D0: 10 cycles no trap, 38 for a trap above the bound.
    bus.put16(0x1010, 0x4181);
    cpu.set_state(0x2700, 0x4000, 0x5000);
    cpu.pc = 0x1010;
    cpu.d[0] = 5;
    cpu.d[1] = 10;
    assert_eq!(cpu.step(&mut bus), 10);
    cpu.pc = 0x1010;
    cpu.d[0] = 11;
    assert_eq!(cpu.step(&mut bus), 38);
    assert_eq!(cpu.pc, 0x3200);

    // MOVEM.L (A0)+, D0/A0 (0x4cd8, mask 0x0101) loads D0, then A0 ends with
    // the incremented address, not the loaded value (Ex-Mutants clears its
    // registers this way from a table at $986E).
    bus.put16(0x1020, 0x4cd8);
    bus.put16(0x1022, 0x0101);
    bus.put32(0x2000, 0x1234_5678);
    bus.put32(0x2004, 0xdead_beef);
    cpu.set_state(0x2700, 0x4000, 0x5000);
    cpu.pc = 0x1020;
    cpu.a[0] = 0x2000;
    cpu.step(&mut bus);
    assert_eq!([cpu.d[0], cpu.a[0]], [0x1234_5678, 0x2008]);

    // Double fault on odd Address Error vector halts the CPU instead of looping.
    bus.put16(0x1030, 0x3010); // MOVE.W (A0), D0
    cpu.set_state(0x2700, 0x4000, 0x5000);
    cpu.pc = 0x1030;
    cpu.a[0] = 0x2001; // odd -> address error -> vector 3 is 0x3301 (odd) -> halt
    let cyc = cpu.step(&mut bus);
    // The opcode's 4 cycles, a 4-cycle failed word read, then 50. GPGX takes 50 less the 8 in its table.
    assert_eq!(
        cyc,
        if cfg!(feature = "gpgx-parity") {
            42
        } else {
            58
        }
    );
    assert!(cpu.halted);

    // Save/load preserves trace_pending and ir.
    let mut w = StateWriter::new();
    cpu.trace_pending = true;
    cpu.ir = 0x1234;
    cpu.save(&mut w);
    let mut back = M68000::new();
    let mut r = StateReader::new(&w.buf);
    back.load(&mut r);
    assert!(!r.bad && r.at_end());
    assert!(back.trace_pending);
    assert_eq!(back.ir, 0x1234);
}

#[test]
fn an_address_error_stacks_the_whole_address_and_the_opcode_bits() {
    // ADDQ.W #3, (A0) and ADD.W ($B173).W, D5 read, and MOVE.W D0, (A0)
    // writes, odd addresses whose top byte the bus does not see
    // (SingleStepTests ADD.w cases 001 and 002, MOVE.w case 004). The frame
    // keeps all 32 bits, as MAME's microcoded 68000 and GPGX stack them.
    // Bits 15-5 of its status word repeat the opcode's, which GPGX leaves
    // clear: Pingouin Bleu and Return to Genesis print both fields.
    let parity = cfg!(feature = "gpgx-parity");
    for (code, a0, addr, read) in [
        (&[0x5650u16][..], 0x83e3_b751u32, 0x83e3_b751u32, 0x10),
        (&[0xda78, 0xb173], 0, 0xffff_b173, 0x10),
        (&[0x3080], 0x8000_1235, 0x8000_1235, 0),
    ] {
        let mut bus = WriteLogBus::new();
        bus.put32(3 * 4, 0x3000);
        for (i, &w) in code.iter().enumerate() {
            bus.put16(0x1000 + 2 * i as u32, w);
        }
        let mut cpu = M68000::new();
        cpu.set_state(0x2700, 0x4000, 0x5000);
        cpu.pc = 0x1000;
        cpu.a[0] = a0;
        cpu.step(&mut bus);
        let sp = 0x5000 - 14;
        assert_eq!((cpu.pc, cpu.ssp()), (0x3000, sp), "{:04x}", code[0]);
        let word = |i: usize| {
            u32::from(u16::from_be_bytes([
                bus.mem[sp as usize + 2 * i],
                bus.mem[sp as usize + 2 * i + 1],
            ]))
        };
        let opcode = u32::from(code[0]);
        // Data access in supervisor mode: I/N 0, function code 5.
        let status = if parity { 0 } else { opcode & 0xffe0 } | read | 5;
        assert_eq!(
            [word(0), word(1) << 16 | word(2), word(3)],
            [status, addr, opcode],
            "{opcode:04x}"
        );
    }
}

#[cfg(not(feature = "gpgx-parity"))]
#[test]
fn odd_branch_targets_fault_at_distinct_prefetch_stages() {
    // SingleStepTests BSR, JSR, JMP, DBcc. Use a supervisor stack and
    // check the seven word transfers in bus order as well as final memory.
    for (op, ext, target, pc, cycles, call) in [
        (0x6101, 0, 0x1003, 0x1003, 68, true),  // BSR.s
        (0x6100, 5, 0x1007, 0x1007, 68, true),  // BSR.w
        (0x4ea8, 1, 0x2001, 0x1004, 60, false), // JSR (1,A0)
        (0x4ee8, 1, 0x2001, 0x1002, 60, false), // JMP (1,A0)
        (0x51c8, 1, 0x1003, 0x1004, 60, false), // DBF D0
        (0x6000, 3, 0x1005, 0x1002, 60, false), // BRA.w
    ] {
        let mut bus = WriteLogBus::new();
        bus.put32(12, 0x3000);
        bus.put16(0x1000, op);
        bus.put16(0x1002, ext);
        let mut cpu = M68000::new();
        cpu.set_state(0x2700, 0x4000, 0x5000);
        cpu.pc = 0x1000;
        cpu.a[0] = 0x2000;
        cpu.d[0] = 10;
        assert_eq!(cpu.step(&mut bus), cycles, "{op:04x}");
        let sp = if call { 0x5000 - 4 } else { 0x5000 };
        assert_eq!((cpu.pc, cpu.ssp(), cpu.d[0]), (0x3000, sp - 14, 10));
        if call {
            assert_eq!(bus.read16(sp + 2), if ext == 0 { 0x1002 } else { 0x1004 });
        }
        let writes = &bus.writes16;
        assert_eq!(
            &writes[writes.len() - 7..],
            &[
                (sp - 2, pc),
                (sp - 6, 0x2700),
                (sp - 4, 0),
                (sp - 8, op),
                (sp - 10, target),
                (sp - 14, op & 0xffe0 | 0x16),
                (sp - 12, 0),
            ],
            "{op:04x}"
        );
    }
}

#[cfg(not(feature = "gpgx-parity"))]
#[test]
fn address_error_keeps_only_completed_operand_effects() {
    // Opcode, extension, initial and final A0, fault address, stacked PC,
    // cycles and the low five bits of the status word.
    for (op, ext, initial, final_a, fault, pc, cycles, fc) in [
        (0x4258, 0, 0x2001, 0x2003, 0x2001, 0x1002, 58, 0x15), // CLR.W (A0)+
        (0x4a98, 0, 0x2001, 0x2001, 0x2001, 0x1002, 58, 0x15), // TST.L (A0)+
        (0x303a, 1, 0, 0, 0x1003, 0x1002, 62, 0x16),           // MOVE.W (1,PC),D0
        (0x4cd8, 1, 0x2001, 0x2001, 0x2001, 0x1006, 62, 0x15), // MOVEM.L (A0)+,D0
        (0x48e0, 1, 0x2005, 0x2005, 0x2003, 0x1006, 62, 5),    // MOVEM.L A7,-(A0)
        (0x4e58, 0, 0x2001, 0x2001, 0x2001, 0x1004, 58, 0x15), // UNLK A0
        (0xd388, 0, 0x2005, 0x2005, 0x2003, 0x1004, 60, 0x15), // ADDX.L -(A0),-(A1)
        (0x20c0, 0, 0x2001, 0x2001, 0x2001, 0x1004, 58, 5),    // MOVE.L D0,(A0)+
        (0x3100, 0x4e71, 0x2003, 0x2001, 0x2001, 0x1004, 62, 5), // MOVE.W D0,-(A0)
    ] {
        let mut bus = WriteLogBus::new();
        bus.put32(12, 0x3000);
        bus.put16(0x1000, op);
        bus.put16(0x1002, ext);
        let mut cpu = M68000::new();
        cpu.set_state(0x271b, 0x4000, 0x5000);
        cpu.pc = 0x1000;
        cpu.a[0] = initial;
        assert_eq!(cpu.step(&mut bus), cycles, "{op:04x}");
        assert_eq!(
            (cpu.pc, cpu.a[0], cpu.ssp()),
            (0x3000, final_a, 0x4ff2),
            "{op:04x}"
        );
        let ir = if op == 0x3100 { ext } else { op };
        assert_eq!(bus.read16(0x4ff2), ir & 0xffe0 | fc, "{op:04x}");
        assert_eq!(bus.read16(0x4ff6), fault);
        assert_eq!(bus.read16(0x4ff8), ir);
        assert_eq!(
            bus.read16(0x4ffa),
            if op == 0x3100 { 0x2714 } else { 0x271b }
        );
        assert_eq!(bus.read16(0x4ffe), pc);
    }
}
