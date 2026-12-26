//! Exact fast-forward of the Z80's wait loops.
//!
//! The sound CPU spends most of its instructions waiting: for its interrupt
//! (`NOP; JP *-1`, HALT), for the 68000 to leave a command in Z80 RAM
//! (`LD A,(nn); OR A; JR Z,*-4`, or `LD A,D; OR E; JR Z,*-2` once its
//! interrupt handler has loaded DE), for the YM2612 (`BIT 0,(HL); JR Z,*-2`
//! on a timer, or on BUSY after a write) or for a delay to run out (`DEC A;
//! JR NZ,*-1`, `NOP; DJNZ *-1`). Within one `run_z80` call nothing but the
//! Z80 runs: the 68000 has run to the call's target before it, so nothing
//! else changes Z80 RAM or the interrupt line. So once a pass from an
//! instruction back to it has read nothing but Z80 RAM and an unchanging
//! YM2612 status, left Z80 RAM as it found it, made no other access with an
//! effect, not touched R and left the CPU as it was but for R's count of
//! opcode fetches and the cycle count ([`Z80::repeats`]), every later pass
//! repeats it in the same time, up to the call's target or the first pass
//! that would read a new status (`Hw::ym_status_change`). The loop then
//! advances the clock, R and the cycle count over those passes, makes their
//! last reads of the YM2612, which leave it as all of them would, and runs
//! the rest as usual. A counted delay changes its counter, so it has a check
//! of its own ([`Z80::delay_passes`]). The Z80 reports the
//! instructions a pass can end with, a short jump back or a step spent
//! halted ([`Z80Bus::jumped_back`]), and the pass being checked runs on a
//! bus of its own that notes what it does ([`PassBus`]), so the other
//! instructions pay nothing for the check.

use super::{Hw, LINE_MCLK, Z80_BUS_WAIT, Z80_JUMPED_BACK, ZBus};
use crate::cpu::z80::{Z80, Z80Bus};

/// The farthest a jump back may go for the instruction it lands on to be
/// checked as a loop's head.
pub(super) const SPAN: u16 = 24;
/// Arrivals at other heads during a check before the head is given up for
/// the latest of them.
const OTHERS: u8 = 4;
/// Arrivals at a head since a pass last repeated there before it is
/// rejected.
const STRIKES: u8 = 8;
/// Slots of the tables of rejected heads and of strikes.
const SLOTS: usize = 64;
/// Frames between clearings of those tables, by the console's frame count.
pub(super) const RECHECK: u64 = 64;
/// No head.
const NONE: u32 = u32::MAX;
/// Z80 RAM bytes a pass may change if it restores them.
const WRITES: usize = 8;

/// The CPU at the head of the pass being checked, and what lets a head be
/// checked again. Not saved: only speed depends on it, not the emulation.
pub(super) struct ZLoop {
    start: Z80,
    /// The head where a pass repeated last and that pass's master clock
    /// cycles: a check there needs twice that long to skip a pass.
    last: (u16, u32),
    /// The head struck last in each slot of `ZRam::rejected` and its
    /// strikes since a pass last repeated there.
    struck: [u16; SLOTS],
    strikes: [u8; SLOTS],
    /// Tests: no loop is checked.
    #[cfg(test)]
    pub(super) off: bool,
    /// Tests: the skips made.
    #[cfg(test)]
    pub(super) skipped: u64,
}

/// The passes after a pass that polled the YM2612 status last at frame
/// master clock `last`, each polling it `pass` later, that read it before it
/// changes at `change` (`change > last`).
fn polls_before(change: u32, last: u32, pass: u32) -> u32 {
    (change - 1 - last) / pass
}

fn slot(head: u16) -> usize {
    (head ^ head >> 6) as usize % SLOTS
}

/// Heads where no pass repeated lately, not checked again for up to
/// `RECHECK` frames. With Z80 RAM (`ZRam::rejected`), whose jumps back
/// consult it before they report.
pub(super) struct Rejected([u32; SLOTS]);

impl Rejected {
    pub(super) fn new() -> Self {
        Self([NONE; SLOTS])
    }

    #[inline(always)]
    pub(super) fn has(&self, head: u16) -> bool {
        self.0[slot(head)] == u32::from(head)
    }
}

/// What the pass being checked did that can rule it out.
struct PassLog {
    /// An access with an effect but a Z80 RAM write, a read of the VDP or
    /// of 68000 memory, a read of a new YM2612 status or of what its other
    /// ports still have of the last, an access to R or more changed bytes
    /// than `WRITES`.
    touched: bool,
    /// The Z80 RAM bytes the pass changed, as offsets, with their values
    /// before it: the first `changed`.
    writes: [(u16, u8); WRITES],
    changed: usize,
    /// The YM2612 status the pass read and the frame master clock of its
    /// latest read.
    polled: Option<(u8, u32)>,
    /// Its latest read of another YM2612 port, with that port.
    other: Option<(u8, u32)>,
}

impl PassLog {
    fn new() -> Self {
        Self {
            touched: false,
            writes: [(0, 0); WRITES],
            changed: 0,
            polled: None,
            other: None,
        }
    }

    /// A write that changes Z80 RAM byte `a` from `old`.
    fn wrote(&mut self, a: u16, old: u8) {
        if self.writes[..self.changed].iter().any(|w| w.0 == a) {
            return;
        }
        if self.changed == WRITES {
            self.touched = true;
            return;
        }
        self.writes[self.changed] = (a, old);
        self.changed += 1;
    }

    /// Whether `zram` holds again what the pass found.
    fn restored(&self, zram: &[u8; 0x2000]) -> bool {
        self.writes[..self.changed]
            .iter()
            .all(|&(a, v)| zram[a as usize] == v)
    }

    /// A read of `v` from YM2612 port `port` at frame master clock `t`.
    fn read_ym(&mut self, port: u8, v: u8, t: u32) {
        if port != 0 {
            // The last status read, until it fades.
            self.touched |= v != 0;
            self.other = Some((port, t));
            return;
        }
        match self.polled {
            Some((first, _)) if first != v => self.touched = true,
            Some((first, _)) => self.polled = Some((first, t)),
            None => self.polled = Some((v, t)),
        }
    }

    /// The pass's last reads of the YM2612: each port with its time.
    fn ym_reads(&self) -> impl Iterator<Item = (u8, u32)> {
        let polled = self.polled.map(|(_, t)| (0, t));
        polled.into_iter().chain(self.other)
    }
}

/// The bus of the pass being checked: `ZBus`, noting in `log` the accesses
/// that can rule the pass out. Its own instance of the CPU, which runs only
/// for checks, so the bus of every other instruction stays as it was.
struct PassBus<'a> {
    hw: &'a mut Hw,
    log: &'a mut PassLog,
}

impl Z80Bus for PassBus<'_> {
    #[inline]
    fn read(&mut self, a: u16) -> u8 {
        if a < 0x4000 {
            return self.hw.zram[(a & 0x1fff) as usize];
        }
        self.read_other(a)
    }

    #[inline]
    fn write(&mut self, a: u16, v: u8) {
        if a < 0x4000 {
            let m = &mut self.hw.zram[(a & 0x1fff) as usize];
            if *m != v {
                self.log.wrote(a & 0x1fff, *m);
                *m = v;
            }
            return;
        }
        self.log.touched = true;
        ZBus(&mut *self.hw).write_full(a, v)
    }

    fn input(&mut self, port: u16) -> u8 {
        ZBus(&mut *self.hw).input(port)
    }

    fn output(&mut self, port: u16, v: u8) {
        ZBus(&mut *self.hw).output(port, v)
    }

    fn refresh_access(&mut self) {
        self.log.touched = true;
    }

    #[inline]
    fn jumped_back(&mut self, from: u16, to: u16) {
        ZBus(&mut *self.hw).jumped_back(from, to)
    }
}

impl PassBus<'_> {
    #[inline(never)]
    fn read_other(&mut self, a: u16) -> u8 {
        // The YM2612's area: no side effect but bringing the chip up to
        // date, and a pass may read its status while that holds.
        if a <= 0x7eff {
            let t = self.hw.ym_time(true);
            let v = self.hw.z80_area_read(a as u32, true);
            if a < 0x6000 {
                self.log.read_ym((a & 3) as u8, v, t);
            }
            return v;
        }
        self.log.touched = true;
        ZBus(&mut *self.hw).read_full(a)
    }
}

impl ZLoop {
    pub(super) fn new() -> Self {
        Self {
            start: Z80::default(),
            last: (0, 0),
            struck: [0; SLOTS],
            strikes: [0; SLOTS],
            #[cfg(test)]
            off: false,
            #[cfg(test)]
            skipped: 0,
        }
    }

    /// Every `RECHECK` frames: checks rejected heads again.
    #[cold]
    pub(super) fn recheck(&mut self, rejected: &mut Rejected) {
        *rejected = Rejected::new();
        self.strikes = [0; SLOTS];
    }

    /// After a jump back to `cpu.pc` by less than `SPAN`, or a step spent
    /// halted, at master clock `mclk`, in the `run_z80` call that runs to
    /// `target`: runs a counted delay's passes at once, or checks the loop
    /// there. Returns the master clock cycles it ran and skipped. Kept out
    /// of `run_z80`, whose loop would otherwise keep more of its registers
    /// on the stack.
    #[inline(never)]
    pub(super) fn arrive(&mut self, cpu: &mut Z80, hw: &mut Hw, mclk: u32, target: u32) -> u32 {
        #[cfg(test)]
        if self.off {
            return 0;
        }
        // The call ends with this instruction.
        if mclk >= target {
            return 0;
        }
        if let Some(t) = self.delay(cpu, hw, target - mclk) {
            return t;
        }
        // Too little of the call is left for the pass checked to end in it
        // and another to be skipped. A pass longer than half a line never
        // leaves room for both, as a call runs a line at most: struck.
        if cpu.pc == self.last.0 && target - mclk < 2 * self.last.1 {
            if 2 * self.last.1 > LINE_MCLK {
                self.strike(&mut hw.zram.rejected, cpu.pc);
            }
            return 0;
        }
        self.check(cpu, hw, mclk, target)
    }

    /// At a counted delay loop in Z80 RAM, whose count, not its state,
    /// repeats: runs at once the passes that fit in `left` master clock
    /// cycles and returns the cycles they took. `None` elsewhere.
    fn delay(&mut self, cpu: &mut Z80, hw: &Hw, left: u32) -> Option<u32> {
        let head = cpu.pc;
        let op = hw.zram[head as usize & 0x1fff];
        if head >= 0x4000 - 8 || !(op == 0 || op == 0x10 || op & 0xc7 == 0x05) {
            return None;
        }
        let code = std::array::from_fn(|i| hw.zram[(head as usize + i) & 0x1fff]);
        let t = cpu.delay_passes(code, left / 15)?;
        if t > 0 {
            self.repeated(head);
            self.count_skip();
        }
        Some(t * 15)
    }

    /// Runs passes from the head at `cpu.pc`, as `run_z80` would but on a
    /// `PassBus`, until one repeats, when it advances the CPU over the later
    /// passes that fit, or the head is rejected, or the call, the pass or
    /// the check ends otherwise. Returns the master clock cycles it ran and
    /// skipped.
    fn check(&mut self, cpu: &mut Z80, hw: &mut Hw, mclk: u32, target: u32) -> u32 {
        let mut head = cpu.pc;
        let mut t = mclk;
        let mut from = t;
        let mut log = PassLog::new();
        let mut others = 0;
        self.start.clone_from(cpu);
        loop {
            // `run_z80` goes on at the call's end, at an interrupt the CPU is
            // about to take and in code outside Z80 RAM.
            let z = &*cpu;
            if t >= target || (z.irq && z.iff1) || z.pc >= 0x4000 {
                return t - mclk;
            }
            hw.z80_cycle = t;
            hw.z80_instr = if z.halted { u16::MAX } else { z.pc };
            let instr = hw.z80_instr;
            let c = cpu.step(&mut PassBus {
                hw: &mut *hw,
                log: &mut log,
            });
            let events = std::mem::take(&mut hw.z80_events);
            t = if events & Z80_BUS_WAIT != 0 {
                hw.z80_resume(instr, c)
            } else {
                t + c * 15
            };
            if log.touched {
                self.strike(&mut hw.zram.rejected, head);
                return t - mclk;
            }
            if events & Z80_JUMPED_BACK == 0 {
                continue;
            }
            if cpu.pc != head {
                // A delay within the pass runs on as at any arrival; other
                // heads count against this one.
                if let Some(d) = self.delay(cpu, hw, target.saturating_sub(t)) {
                    t += d;
                    continue;
                }
                others += 1;
                if others < OTHERS {
                    self.strike(&mut hw.zram.rejected, cpu.pc);
                    continue;
                }
                head = cpu.pc;
            } else if cpu.repeats(&self.start) && log.restored(&hw.zram) {
                // At least one instruction's time.
                let pass = t - from;
                // A pass that polled the YM2612 polls it `pass` later each
                // time: the passes up to the first that would see the status
                // change. If that is the next one, the wait is as good as
                // over: a strike.
                let polls = log.polled.map_or(u32::MAX, |(v, at)| {
                    polls_before(hw.ym_status_change(v), at, pass)
                });
                if polls > 0 {
                    self.repeated(head);
                    self.last = (head, pass);
                    let n = (target.saturating_sub(t) / pass).min(polls);
                    if n > 0 {
                        let m1 = cpu.r.wrapping_sub(self.start.r);
                        cpu.repeat_passes(n, m1, cpu.cycles - self.start.cycles);
                        for (port, at) in log.ym_reads() {
                            hw.read_ym(port, at + n * pass);
                        }
                        self.count_skip();
                    }
                    return t + n * pass - mclk;
                }
            }
            if self.strike(&mut hw.zram.rejected, head) {
                return t - mclk;
            }
            // Checks a pass from here.
            from = t;
            log = PassLog::new();
            others = 0;
            self.start.clone_from(cpu);
        }
    }

    /// An arrival at `head` where no pass repeated: rejects it, and returns
    /// true, at the `STRIKES`th since one last did.
    fn strike(&mut self, rejected: &mut Rejected, head: u16) -> bool {
        let s = slot(head);
        if self.struck[s] != head {
            (self.struck[s], self.strikes[s]) = (head, 0);
        }
        self.strikes[s] += 1;
        if self.strikes[s] < STRIKES {
            return false;
        }
        (rejected.0[s], self.strikes[s]) = (u32::from(head), 0);
        true
    }

    /// An arrival at `head` where a pass repeated (or a delay ran on):
    /// clears its strikes.
    fn repeated(&mut self, head: u16) {
        let s = slot(head);
        if self.struck[s] == head {
            self.strikes[s] = 0;
        }
    }

    /// Passes were skipped: counted for the tests.
    fn count_skip(&mut self) {
        #[cfg(test)]
        {
            self.skipped += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::polls_before;

    #[test]
    fn polls_stop_before_the_status_changes() {
        // Polls at 400 and 700 read before 1000; one at 1000 reads the change.
        assert_eq!(polls_before(1000, 100, 300), 2);
        assert_eq!(polls_before(1001, 100, 300), 3);
        assert_eq!(polls_before(101, 100, 300), 0);
    }
}
