//! Fast-forward a read-only Z80 polling loop while its inputs cannot change.
//!
//! Only the Z80 can write system RAM or switch memory banks during a frame.
//! Use a private bus for one trial pass. If the CPU and both bus latches
//! repeat, the same instruction boundaries will recur until an interrupt
//! changes or the frame ends. No trial access reaches an I/O device.

use super::{Hw, SLOW_PAGE, Z80, Z80Bus};

struct Probe<'a> {
    hw: &'a Hw,
    data: u8,
    opcode: u8,
    rejected: bool,
}

impl Z80Bus for Probe<'_> {
    fn read(&mut self, addr: u16) -> u8 {
        // Plain mapped pages have identical fetch and data bytes. Reject
        // open bus, patched ROM, mapper handlers and peripheral reads.
        if self.hw.read_map[addr as usize >> 10] == SLOW_PAGE {
            self.rejected = true;
            return 0;
        }
        self.data = self.hw.peek_mem(addr, false).0;
        self.data
    }

    fn read_op(&mut self, addr: u16) -> u8 {
        self.opcode = self.read(addr);
        self.opcode
    }

    fn write(&mut self, _: u16, _: u8) {
        self.rejected = true;
    }

    fn input(&mut self, _: u16) -> u8 {
        self.rejected = true;
        0
    }

    fn output(&mut self, _: u16, _: u8) {
        self.rejected = true;
    }

    fn refresh_access(&mut self) {
        self.rejected = true;
    }
}

#[derive(Default)]
struct Boundary {
    cpu: Z80,
    data: u8,
    opcode: u8,
    time: u32,
}

/// Local to one run of consecutive scanlines. A line can end anywhere
/// inside a pass, so keep every instruction boundary, including its latches.
#[derive(Default)]
pub(super) struct Idle {
    steps: [Boundary; 8],
    period: u32,
    fetches: u8,
    elapsed: u32,
}

impl Idle {
    pub(super) fn clear(&mut self) {
        self.period = 0;
    }

    #[inline(never)]
    fn find(&mut self, cpu: &Z80, hw: &Hw) {
        let mut bus = Probe {
            hw,
            data: hw.bus,
            opcode: hw.last_fetch,
            rejected: false,
        };
        let mut z = cpu.clone();
        let mut time = 0;
        for step in &mut self.steps {
            time += z.step(&mut bus);
            if bus.rejected || z.halted {
                return;
            }
            *step = Boundary {
                cpu: z.clone(),
                data: bus.data,
                opcode: bus.opcode,
                time,
            };
            if z.pc == cpu.pc {
                if bus.data == hw.bus && bus.opcode == hw.last_fetch && z.repeats(cpu) {
                    self.period = time;
                    self.fetches = z.r.wrapping_sub(cpu.r) & 0x7f;
                    self.elapsed = 0;
                }
                return;
            }
        }
    }

    pub(super) fn run(&mut self, cpu: &mut Z80, hw: &mut Hw, ticks: u32) -> u32 {
        if cpu.irq != hw.vdp_irq {
            self.clear();
        }
        if self.period == 0 {
            // Bound the cost for games doing useful work on every line.
            if hw.line & 7 != 0 {
                return 0;
            }
            cpu.irq = hw.vdp_irq;
            self.find(cpu, hw);
            if self.period == 0 {
                return 0;
            }
        }
        // Stop at the first instruction boundary at or beyond the target.
        // Using target - 1 includes a pass ending exactly on the boundary.
        let target = self.elapsed + ticks;
        let passes = (target - 1) / self.period;
        let offset = passes * self.period;
        let step = self
            .steps
            .iter()
            .find(|s| s.time >= target - offset)
            .unwrap();
        *cpu = step.cpu.clone();
        cpu.repeat_passes(passes, self.fetches, u64::from(self.period));
        hw.bus = step.data;
        hw.last_fetch = step.opcode;
        let end = offset + step.time;
        let advanced = end - self.elapsed;
        self.elapsed = end;
        advanced
    }
}
