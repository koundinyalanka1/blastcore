//! Conformance against the MIT-licensed SingleStepTests/m68000 vectors.
//! Run: `SST_M68000=local-media/m68000-tests/v1 cargo test --release --lib m68000_vectors -- --ignored --nocapture`
#![allow(clippy::needless_range_loop)]

use super::*;
use std::{fs, path::PathBuf};

struct TestBus {
    mem: Vec<u8>,
    touched: Vec<u32>,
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
        if cpu.pc != f[18].wrapping_sub(4) {
            errs.push(format!(
                "pc={:08x} want {:08x}",
                cpu.pc,
                f[18].wrapping_sub(4)
            ));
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
            if errs.is_empty() {
                apass += 1;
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
        .filter(|p| p.to_string_lossy().contains(&filter))
        .collect();
    files.sort();
    let mut bus = TestBus {
        mem: vec![0; 1 << 24],
        touched: Vec::new(),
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
    let min: f64 = std::env::var("SST_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    assert!(passed as f64 >= min * total as f64);
}
