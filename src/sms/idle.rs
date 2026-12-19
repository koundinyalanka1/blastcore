//! Fast-forward a read-only Z80 polling loop while its inputs cannot change.
//!
//! Only the Z80 can write system RAM or switch memory banks during a frame.
//! Use a private bus for one trial pass. If the CPU and both bus latches
//! repeat, the same instruction boundaries will recur until an interrupt
//! changes or the frame ends. No trial access reaches an I/O device.

use super::{Hw, Model, SLOW_PAGE, Z80, Z80Bus};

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
    counter: bool,
    period: u32,
    fetches: u8,
    elapsed: u32,
}

impl Idle {
    pub(super) fn clear(&mut self) {
        self.period = 0;
        self.counter = false;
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

    // A repeated IN A,(V counter); CP r/n; JR cc only reads a
    // constant until the beam enters the next line. Start at any of
    // the three instruction boundaries. Revalidate each line since
    // ordinary instructions ran at the preceding line end.
    #[inline(never)]
    fn counter_wait(&mut self, cpu: &mut Z80, hw: &mut Hw, ticks: u32) -> u32 {
        self.clear();
        let pc = hw.instr.0;
        let offset = cpu.pc.wrapping_sub(pc);
        if offset > 4
            || ticks < 80
            || !cpu.can_poll()
            || hw.model == Model::Sg1000
            || pc & 0x3ff > 1018
            || hw.read_map[pc as usize >> 10] == SLOW_PAGE
        {
            return 0;
        }
        let byte = |d| hw.peek_mem(pc + d, true).0;
        if byte(0) != 0xdb || byte(1) & 0xc1 != 0x40 {
            return 0;
        }
        let (jr, period) = match byte(2) {
            0xb8..=0xbd | 0xbf => (3, 27),
            0xfe => (4, 30),
            _ => return 0,
        };
        if !matches!(byte(jr), 0x20 | 0x28 | 0x30 | 0x38)
            || byte(jr + 1) != 0u8.wrapping_sub(jr as u8 + 2)
        {
            return 0;
        }
        let prefix = match offset {
            0 => 0,
            2 => 2,
            x if x == jr => 1,
            _ => return 0,
        };
        let mut elapsed = 0;
        // Run the partial pass and one complete pass on the real
        // bus. Their counter reads are at most 30 ticks into this
        // span. Neither CP nor JR has any I/O or interrupt effect.
        for step in 1..=prefix + 3 {
            elapsed += cpu.step(hw);
            if (step == prefix || step == prefix + 3) && cpu.pc != pc {
                return elapsed;
            }
        }
        // A taken JR sets WZ to pc. The completed pass has left A,
        // F, Q, WZ and both bus latches as all full repeats will.
        // Every skipped IN finishes before the line edge. Leave
        // a possible crossing read to the normal scheduler.
        let passes = (ticks - elapsed) / period;
        cpu.repeat_passes(passes, 3, u64::from(period));
        self.counter = true;
        elapsed + passes * period
    }

    // Keep the discovery work off the hot path once the loop has
    // repeated. A counter wait can consume ticks without arming a
    // cached period, whereas an ordinary loop starts at boundary zero.
    #[inline(never)]
    fn discover(&mut self, cpu: &mut Z80, hw: &mut Hw, ticks: u32) -> u32 {
        cpu.irq = hw.vdp_irq;
        if !self.counter {
            self.find(cpu, hw);
            if self.period != 0 {
                return 0;
            }
        }
        if cpu.pc.wrapping_sub(hw.instr.0) <= 4 {
            self.counter_wait(cpu, hw, ticks)
        } else {
            self.counter = false;
            0
        }
    }

    #[inline]
    pub(super) fn run(&mut self, cpu: &mut Z80, hw: &mut Hw, ticks: u32) -> u32 {
        if cpu.irq != hw.vdp_irq {
            self.clear();
        }
        if self.period == 0 {
            // Bound the cost for games doing useful work on every line.
            if hw.line & 7 != 0 && !self.counter {
                return 0;
            }
            let advanced = self.discover(cpu, hw, ticks);
            if self.period == 0 {
                return advanced;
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
