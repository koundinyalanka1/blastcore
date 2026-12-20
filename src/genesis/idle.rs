//! Exact fast-forward of the 68000's wait loops.
//!
//! A game that has finished a frame's work often waits in a short loop: for
//! its VBlank handler to change a flag in work RAM (`TST.B (flag).w; BNE.S
//! *-4`), for the VDP status to show VBlank (`MOVE.W ($C00004).l,D0; BTST
//! #3,D0; BEQ.S *-10`, SGDK's wait) or for the V counter to reach a line.
//! That is a third to two thirds of the 68000's instructions in Sonic 2,
//! Phantasy Star IV, Soleil and most homebrew. Within one `run_until` call
//! nothing but the 68000 writes work RAM or changes its interrupt level (the
//! Z80 and the Mega-CD catch up after the call, and DMA writes video
//! memory). The VDP's VBlank, interlace and PAL flags, the status's prefetch
//! bits and the V counter change only between calls, which run no
//! instruction past the line's end. A status read clears the sprite flags,
//! which only drawing a line sets, and the pending command word, which only
//! a control port write sets; once a fill or copy has ended, it also clears
//! the DMA busy flag, so the last read decides that. Such a loop's
//! instructions only read. So once a pass, run in full within the call, has
//! left the registers and the status register as they were, every later
//! pass up to the call's target repeats it, except for bits from the
//! status's other flags and the H counter. No branch depends on those bits,
//! and a pass overwrites them before it reads them. The scheduler then
//! advances the clock, the bus refresh and the cycle count over the passes
//! that end before the target, and runs the rest as usual. That rest
//! rewrites the varying bits as the skipped passes would have left them and
//! makes the last status read.

use super::REFRESH_MCLK;
use super::cart::Cart;
use crate::cpu::m68000::{M68000, base_cycles};

/// No loop armed.
const NONE: u32 = u32::MAX;
/// The most instructions before a loop's branch.
const BODY: usize = 5;
/// Slots of the table of loops found not to qualify.
const REJECTED: usize = 32;
/// Frames between clearings of that table.
const RECHECK: u32 = 64;
/// The condition codes' entry in a [`Flow`], after D0-D7, with the bits of
/// the status register.
const CCR: usize = 8;
const C: u32 = 1;
const V: u32 = 2;
const Z: u32 = 4;
const N: u32 = 8;

/// The most code words of a loop, its branch included: the hook takes
/// branches back of up to 26 bytes.
const CODE: usize = 13;

/// The last loop found to qualify, and the machine state one pass must
/// repeat.
#[derive(Clone, Copy)]
pub(super) struct IdleLoop {
    /// The loop's first instruction, or `NONE`.
    head: u32,
    /// The branch back to `head`.
    branch: u32,
    /// The address registers its operands were located with.
    a: [u32; 8],
    /// Its code from `head` to the branch, as checked.
    code: [u16; CODE],
    words: usize,
    /// CPU cycles of each instruction of a pass, the branch last.
    cycles: [u32; BODY + 1],
    len: usize,
    /// The bits of D0-D7 and of the condition codes that may differ from
    /// pass to pass, which the comparison leaves out.
    vary: [u32; 9],
    /// Whether a pass leaves varying bits that its first instruction does not
    /// write, or reads the VDP's status after its first instruction.
    spare: bool,
    /// Whether an arrival armed the loop, the `run_until` call it came in
    /// (as `Hw::idle_loop` names it), and the state and `total_cycles` it
    /// left.
    armed: bool,
    call: u32,
    d: [u32; 8],
    sr: u16,
    total: u64,
    /// Loops found not to qualify, by their first instruction's address,
    /// not decoded again for up to `RECHECK` frames, and the frames since
    /// the table was cleared.
    rejected: [u32; REJECTED],
    /// A DBF can return to the start of a valid polling loop. Rejecting
    /// it as a NOP delay must leave the ordinary branch eligible.
    rejected_delays: [u32; REJECTED],
    frames: u32,
    /// Tests: no loop is a candidate.
    #[cfg(test)]
    pub(super) off: bool,
    /// Tests: the passes skipped.
    #[cfg(test)]
    pub(super) skipped: u64,
}

/// The pass to repeat.
pub(super) struct Pass {
    /// The CPU cycles of each instruction, the branch last.
    pub(super) cycles: [u32; BODY + 1],
    pub(super) len: usize,
    /// Leave the last pass that ends before the target to run as usual: it
    /// writes varying bits that a pass's first instruction does not, or reads
    /// the VDP's status after that instruction, and the pass after it may not
    /// reach that point before the target.
    pub(super) spare: bool,
}

/// Where a loop's code and operands come from: work RAM and the cartridge.
#[derive(Clone, Copy)]
pub(super) struct Mem<'a> {
    pub(super) ram: &'a [u8],
    pub(super) cart: &'a Cart,
}

/// The `rejected` slot of a loop starting at `head`.
fn slot(head: u32) -> usize {
    (head >> 1) as usize % REJECTED
}

impl IdleLoop {
    pub(super) fn new() -> Self {
        Self {
            head: NONE,
            branch: 0,
            a: [0; 8],
            code: [0; CODE],
            words: 0,
            cycles: [0; BODY + 1],
            len: 0,
            vary: [0; 9],
            spare: false,
            armed: false,
            call: 0,
            d: [0; 8],
            sr: 0,
            total: 0,
            rejected: [NONE; REJECTED],
            rejected_delays: [NONE; REJECTED],
            frames: 0,
            #[cfg(test)]
            off: false,
            #[cfg(test)]
            skipped: 0,
        }
    }

    /// Whether a branch back to `head` is worth `arrive`'s check: not a loop
    /// found not to qualify lately.
    #[inline]
    pub(super) fn candidate(&self, head: u32) -> bool {
        #[cfg(test)]
        if self.off {
            return false;
        }
        self.rejected[slot(head)] != head
    }

    #[inline]
    pub(super) fn delay_candidate(&self, head: u32) -> bool {
        #[cfg(test)]
        if self.off {
            return false;
        }
        self.rejected_delays[slot(head)] != head
    }

    pub(super) fn reject_delay(&mut self, head: u32) {
        self.rejected_delays[slot(head)] = head;
    }

    /// At the end of a frame: disarms the loop, since the names of
    /// `run_until` calls repeat from frame to frame. Every `RECHECK` frames,
    /// checks rejected loops again: code in work RAM, a bank switch or
    /// another address register may make one qualify. Only speed depends on
    /// this table, not the emulation.
    pub(super) fn new_frame(&mut self) {
        self.armed = false;
        self.frames += 1;
        if self.frames == RECHECK {
            self.frames = 0;
            self.rejected = [NONE; REJECTED];
            self.rejected_delays = [NONE; REJECTED];
        }
    }

    /// Called at a branch back to `cpu.pc`, from `cpu.inst_pc()`, that takes
    /// `branch_cycles`, before they count in `cpu.total_cycles`, with no
    /// interrupt pending, in the `run_until` call `call` names. Returns the
    /// pass to repeat once a full pass since the last arrival in the same
    /// call left the CPU as it was, but for the bits that may vary;
    /// otherwise arms the loop if it qualifies.
    pub(super) fn arrive(
        &mut self,
        cpu: &M68000,
        mem: Mem,
        branch_cycles: u32,
        call: u32,
    ) -> Option<Pass> {
        let (head, branch) = (cpu.pc, cpu.inst_pc());
        let known = head == self.head && branch == self.branch && cpu.a == self.a;
        if known && self.armed && self.call == call {
            let mut differ = (u32::from(cpu.sr()) ^ u32::from(self.sr)) & !self.vary[CCR];
            for r in 0..8 {
                differ |= (cpu.d[r] ^ self.d[r]) & !self.vary[r];
            }
            let pass: u32 = self.cycles[..self.len].iter().sum();
            if differ == 0 && cpu.total_cycles - self.total == u64::from(pass) {
                self.armed = false;
                return Some(Pass {
                    cycles: self.cycles,
                    len: self.len,
                    spare: self.spare,
                });
            }
        }
        if !(known && self.same_code(mem)) && !self.check(mem, cpu, head, branch) {
            self.head = NONE;
            self.armed = false;
            self.rejected[slot(head)] = head;
            return None;
        }
        self.cycles[self.len - 1] = branch_cycles;
        (self.armed, self.call) = (true, call);
        (self.d, self.sr, self.total) = (cpu.d, cpu.sr(), cpu.total_cycles);
        None
    }

    /// Whether the code of the loop last checked is still in place.
    fn same_code(&self, mem: Mem) -> bool {
        for k in 0..self.words {
            if word(mem, self.head + 2 * k as u32) != Some(self.code[k]) {
                return false;
            }
        }
        true
    }

    /// Checks the loop from `head` to the branch at `branch` and keeps it
    /// if it qualifies.
    fn check(&mut self, mem: Mem, cpu: &M68000, head: u32, branch: u32) -> bool {
        let Some(s) = body(mem, cpu, head, branch) else {
            return false;
        };
        let words = s.words;
        for (k, w) in self.code[..words].iter_mut().enumerate() {
            // `body` read each word of it.
            *w = word(mem, head + 2 * k as u32).unwrap_or(0);
        }
        (self.head, self.branch, self.a, self.words) = (head, branch, cpu.a, words);
        (self.cycles, self.len) = (s.cycles, s.len + 1);
        (self.vary, self.spare) = (s.flow.vary, s.spare);
        true
    }
}

/// The master clock, the next refresh and the count of whole passes after
/// repeating passes of `cycles` (CPU cycles, the branch last) from `t` with
/// the next refresh at `refresh`, as the scheduler would run them
/// instruction by instruction, up to the last pass that ends before
/// `target`, or the one before it with `spare`. A refresh stalls the first
/// instruction that starts at or after it by 2 cycles and sets the next 128
/// cycles later; between refreshes, whole passes advance in one step.
pub(super) fn passes(
    cycles: &[u32],
    mut t: u32,
    mut refresh: u32,
    target: u32,
    spare: bool,
) -> (u32, u32, u32) {
    let pass = 7 * cycles.iter().sum::<u32>();
    let branch = 7 * cycles[cycles.len() - 1];
    let last = pass - branch;
    let stalled = pass + 2 * 7;
    let mut passes = 0;
    // The master clock and the next refresh one pass earlier.
    let mut before = (t, refresh);
    while t < target {
        // A stall-free pass must end before target and its branch
        // must start before refresh. Bound the end by both deadlines
        // before dividing. An overdue refresh permits zero such passes.
        let limit = target.min(refresh.saturating_add(branch));
        let n = limit.saturating_sub(t + 1) / pass;
        if n > 0 {
            before = (t + (n - 1) * pass, refresh);
            t += n * pass;
            passes += n;
        }
        // Any further pass that could finish in time must stall.
        if target - t <= stalled {
            break;
        }
        if cycles.len() == 2 && stalled <= REFRESH_MCLK {
            // Exactly one stall, either at the first fetch or at the
            // branch. The next refresh is relative to that fetch.
            before = (t, refresh);
            let fetch = if t >= refresh { t } else { t + last };
            refresh = fetch + REFRESH_MCLK;
            t += stalled;
            passes += 1;
            continue;
        }
        // Longer passes may stall at any instruction, even repeatedly.
        let (mut end, mut next) = (t, refresh);
        for &c in cycles {
            if end >= next {
                next = end + REFRESH_MCLK;
                end += 2 * 7;
            }
            end += c * 7;
        }
        if end >= target {
            break;
        }
        before = (t, refresh);
        (t, refresh) = (end, next);
        passes += 1;
    }
    if spare && passes > 0 {
        return (before.0, before.1, passes - 1);
    }
    (t, refresh, passes)
}

/// What a pass does to each data register's bits and the condition codes
/// (entry [`CCR`]): which bits it has written, which it read before writing
/// them (as they were at the loop's head), and which may differ from pass
/// to pass; and how many times it has read the VDP's status.
#[derive(Clone, Copy, Default)]
struct Flow {
    written: [u32; 9],
    live: [u32; 9],
    vary: [u32; 9],
    status: u32,
}

impl Flow {
    /// Reads bits `m` of entry `r`; returns those of them that may vary.
    fn read(&mut self, r: usize, m: u32) -> u32 {
        self.live[r] |= m & !self.written[r];
        self.vary[r] & m
    }

    /// Writes bits `m` of entry `r`, of which bits `v` may vary.
    fn write(&mut self, r: usize, m: u32, v: u32) {
        self.written[r] |= m;
        self.vary[r] = self.vary[r] & !m | v & m;
    }

    /// The flags of a logical result within `m` whose bits `v` may vary: N
    /// and Z from it, V and C clear.
    fn logic(&mut self, v: u32, m: u32) {
        let sign = m & !(m >> 1);
        let n = if v & sign != 0 { N } else { 0 };
        let z = if v & m != 0 { Z } else { 0 };
        self.write(CCR, N | Z | V | C, n | z);
    }

    /// The flags of a comparison: all may vary if an operand's bits may.
    fn compare(&mut self, v: u32) {
        self.write(CCR, N | Z | V | C, if v != 0 { N | Z | V | C } else { 0 });
    }
}

/// An instruction's source operand.
#[derive(Clone, Copy)]
enum Src {
    /// A data register.
    D(usize),
    /// An address register (no instruction of a pass writes one), immediate
    /// data or memory, of which bits `0` may vary from pass to pass.
    Fixed(u32),
}

impl Src {
    /// Reads bits `m`; returns those of them that may vary.
    fn read(self, flow: &mut Flow, m: u32) -> u32 {
        match self {
            Src::D(r) => flow.read(r, m),
            Src::Fixed(v) => v & m,
        }
    }
}

/// What [`body`] found about a loop.
struct Shape {
    /// All code words, including a possible branch extension.
    words: usize,
    /// The CPU cycles of the instructions before the branch.
    cycles: [u32; BODY + 1],
    len: usize,
    flow: Flow,
    spare: bool,
}

/// The loop from `head` up to the branch at `branch`, if each instruction
/// only reads (registers, immediate data, work RAM, the VDP's status or HV
/// counter) and writes only the flags or a data register, and the code is
/// in work RAM or plain ROM; and if no branch depends on bits that may vary
/// from pass to pass, which no pass reads before writing them.
fn body(mem: Mem, cpu: &M68000, head: u32, branch: u32) -> Option<Shape> {
    // Bcc or BRA back to the head. Include a word displacement in
    // the code checked on subsequent calls, even for a loop in RAM.
    let op = word(mem, branch)?;
    if op & 0xf000 != 0x6000 || op & 0x0f00 == 0x0100 {
        return None;
    }
    let mut words = (branch.checked_sub(head)? / 2) as usize + 1;
    let disp = if op & 0xff == 0 {
        words += 1;
        word(mem, branch.checked_add(2)?)? as i16 as u32
    } else {
        op as u8 as i8 as u32
    };
    if words > CODE || branch.wrapping_add(2).wrapping_add(disp) != head {
        return None;
    }
    let mut flow = Flow::default();
    // The bits the first instruction writes and its status reads: the part
    // of a pass that the scheduler always runs as usual after the skip.
    let (mut first, mut first_status) = ([0; 9], 0);
    let mut cycles = [0; BODY + 1];
    let (mut pc, mut n) = (head, 0);
    while pc < branch {
        if n == BODY {
            return None;
        }
        let (len, c) = reader(mem, cpu, pc, head, branch, &mut flow)?;
        if n == 0 {
            (first, first_status) = (flow.written, flow.status);
        }
        cycles[n] = c;
        n += 1;
        pc += len;
    }
    if pc != branch || flow.read(CCR, condition(op)) != 0 {
        return None;
    }
    let (mut stale, mut spare) = (0, 0);
    for r in 0..9 {
        stale |= flow.live[r] & flow.vary[r];
        spare |= flow.vary[r] & !first[r];
    }
    // A varying bit read at the head would make passes differ.
    if stale != 0 {
        return None;
    }
    // The last status read before the target may fall in the last whole pass
    // unless the first instruction makes it.
    let spare = spare != 0 || flow.status != first_status;
    Some(Shape {
        words,
        cycles,
        len: n,
        flow,
        spare,
    })
}

/// The condition codes a Bcc's condition reads.
fn condition(op: u16) -> u32 {
    match (op >> 8) & 0xf {
        0 | 1 => 0,
        2 | 3 => C | Z,
        4 | 5 => C,
        6 | 7 => Z,
        8 | 9 => V,
        10 | 11 => N,
        12 | 13 => N | V,
        _ => N | V | Z,
    }
}

/// A code or operand word whose read has no side effect: work RAM, or a
/// cartridge page of plain ROM.
fn word(mem: Mem, a: u32) -> Option<u16> {
    let a = a & 0xff_ffff;
    if a & 1 != 0 {
        return None;
    }
    if a >= 0xe0_0000 {
        let i = (a & 0xffff) as usize;
        Some(u16::from(mem.ram[i + 1]) << 8 | u16::from(mem.ram[i]))
    } else {
        mem.cart.fast_read16(a)
    }
}

/// The bits that may vary from pass to pass of a `size`-byte operand read at
/// `a`, if the read has no side effect or only those of a status read: none
/// in work RAM; in the VDP's status (which every 68000 read reaches, whatever
/// the cartridge), all but the prefetch bits, interlace, VBlank and PAL; in
/// the HV counter, the H counter. Counts the status reads in `flow`.
fn operand(a: u32, size: u32, flow: &mut Flow) -> Option<u32> {
    let a = a & 0xff_ffff;
    if size > 1 && a & 1 != 0 {
        return None;
    }
    if a >= 0xe0_0000 {
        return (a + size <= 0x100_0000).then_some(0);
    }
    if size == 4 || !(0xc0_0000..=0xdf_ffff).contains(&a) || a & 0xe7_00e0 != 0xc0_0000 {
        return None;
    }
    let vary = match a & 0x1c {
        4 => {
            flow.status += 1;
            0x03e6
        }
        8 | 0xc => 0x00ff,
        _ => return None,
    };
    Some(match (size, a & 1) {
        (2, _) => vary,
        (_, 0) => vary >> 8,
        _ => vary & 0xff,
    })
}

/// The bits of a `size`-byte operand.
fn mask(size: u32) -> u32 {
    if size == 4 { !0 } else { (1 << (8 * size)) - 1 }
}

/// The length in bytes and CPU cycles of an instruction at `pc` that reads
/// only registers, immediate data, work RAM or the VDP's status and HV
/// counter and leaves only the flags or a data register changed. Accept
/// TST, CMP, CMPI, BTST, AND, ANDI to a data register, MOVE to a data
/// register, NOP, an idempotent immediate MOVEA.L or a conditional
/// branch out of the loop (from `head` to the branch back at
/// `branch`), not taken, since a pass that takes it does not return.
/// Applies it to `flow`.
fn reader(
    mem: Mem,
    cpu: &M68000,
    pc: u32,
    head: u32,
    branch: u32,
    flow: &mut Flow,
) -> Option<(u32, u32)> {
    let op = word(mem, pc)?;
    if op == 0x4e71 {
        return Some((2, base_cycles(op)));
    }
    if op & 0xf000 == 0x6000 && op & 0x0f00 >= 0x0200 {
        let long = op & 0xff == 0;
        let disp = if long {
            word(mem, pc.wrapping_add(2))? as i16 as u32
        } else {
            op as u8 as i8 as u32
        };
        let target = pc.wrapping_add(2).wrapping_add(disp);
        if (head..=branch).contains(&target) || flow.read(CCR, condition(op)) != 0 {
            return None;
        }
        // Not taken: 4 cycles more for the opcode, 8 with a displacement word.
        return Some(if long { (4, 12) } else { (2, 8) });
    }
    let (mode, reg, ss) = ((op >> 3) & 7, (op & 7) as usize, (op >> 6) & 3);
    let sized = 1u32 << ss;
    // Operand size, immediate bytes before the address's extension, and
    // whether the source may be an address register or immediate data.
    let (size, imm, an, data) = match op {
        _ if op & 0xff00 == 0x4a00 && ss != 3 => (sized, 0, false, false),
        _ if op & 0xff00 == 0x0c00 && ss != 3 => (sized, sized.max(2), false, false),
        _ if op & 0xff00 == 0x0200 && ss != 3 && mode == 0 => (sized, sized.max(2), false, false),
        _ if op & 0xffc0 == 0x0800 => (if mode == 0 { 4 } else { 1 }, 2, false, false),
        _ if op & 0xf1c0 == 0x0100 && mode != 1 => (if mode == 0 { 4 } else { 1 }, 0, false, false),
        _ if op & 0xf100 == 0xb000 && ss != 3 => (sized, 0, ss != 0, true),
        _ if op & 0xf100 == 0xc000 && ss != 3 => (sized, 0, false, true),
        _ if op & 0xc1c0 == 0 && op & 0x3000 != 0 => {
            let size = match op >> 12 {
                1 => 1,
                3 => 2,
                _ => 4,
            };
            (size, 0, size != 1, true)
        }
        // MOVEA.L #address,An. A loop can reload a port address on
        // each pass. Only accept a write of the existing value. Every
        // occurrence must agree, even if the same An is written twice.
        // The code words and all address registers are part of the key.
        _ if op & 0xf1ff == 0x207c => {
            let hi = word(mem, pc.wrapping_add(2))?;
            let lo = word(mem, pc.wrapping_add(4))?;
            let value = u32::from(hi) << 16 | u32::from(lo);
            return (cpu.a[usize::from(op >> 9 & 7)] == value).then(|| (6, base_cycles(op)));
        }
        _ => return None,
    };
    let ext = pc.wrapping_add(2 + imm);
    let (ext_len, src) = match (mode, reg) {
        (0, _) => (0, Src::D(reg)),
        (1, _) if an => (0, Src::Fixed(0)),
        (2, _) => (0, Src::Fixed(operand(cpu.a[reg], size, flow)?)),
        (5, _) => {
            let a = cpu.a[reg].wrapping_add(word(mem, ext)? as i16 as u32);
            (2, Src::Fixed(operand(a, size, flow)?))
        }
        (7, 0) => (
            2,
            Src::Fixed(operand(word(mem, ext)? as i16 as u32, size, flow)?),
        ),
        (7, 1) => {
            let a = u32::from(word(mem, ext)?) << 16 | u32::from(word(mem, ext + 2)?);
            (4, Src::Fixed(operand(a, size, flow)?))
        }
        (7, 4) if data => (size.max(2), Src::Fixed(0)),
        _ => return None,
    };
    // The immediate data are code too.
    for k in (2..2 + imm + ext_len).step_by(2) {
        word(mem, pc.wrapping_add(k))?;
    }
    let (m, dn) = (mask(size), (op >> 9) as usize & 7);
    match op {
        // TST
        _ if op & 0xff00 == 0x4a00 => {
            let v = src.read(flow, m);
            flow.logic(v, m);
        }
        // CMPI
        _ if op & 0xff00 == 0x0c00 => {
            let v = src.read(flow, m);
            flow.compare(v);
        }
        // ANDI to a data register: the immediate's clear bits clear.
        _ if op & 0xff00 == 0x0200 => {
            let hi = if size == 4 { word(mem, pc + 2)? } else { 0 };
            let lo = word(mem, pc + imm)?;
            let keep = (u32::from(hi) << 16 | u32::from(lo)) & m;
            let v = flow.read(reg, keep);
            flow.write(reg, m, v);
            flow.logic(v, m);
        }
        // BTST with a static bit number: only that bit.
        _ if op & 0xffc0 == 0x0800 => {
            let bit = u32::from(word(mem, pc + 2)?) & (8 * size - 1);
            let v = src.read(flow, 1 << bit);
            flow.write(CCR, Z, if v != 0 { Z } else { 0 });
        }
        // BTST with the bit number in a data register.
        _ if op & 0xf1c0 == 0x0100 => {
            let v = flow.read(dn, 8 * size - 1) | src.read(flow, m);
            flow.write(CCR, Z, if v != 0 { Z } else { 0 });
        }
        // CMP
        _ if op & 0xf100 == 0xb000 => {
            let v = src.read(flow, m) | flow.read(dn, m);
            flow.compare(v);
        }
        // AND to a data register.
        _ if op & 0xf100 == 0xc000 => {
            let v = src.read(flow, m) | flow.read(dn, m);
            flow.write(dn, m, v);
            flow.logic(v, m);
        }
        // MOVE to a data register.
        _ => {
            let v = src.read(flow, m);
            flow.write(dn, m, v);
            flow.logic(v, m);
        }
    }
    Some((2 + imm + ext_len, base_cycles(op)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `passes`, one pass at a time, instruction by instruction.
    fn naive(
        cycles: &[u32],
        mut t: u32,
        mut refresh: u32,
        target: u32,
        spare: bool,
    ) -> (u32, u32, u32) {
        let mut steps = vec![(t, refresh)];
        loop {
            let (mut end, mut next) = (t, refresh);
            for &c in cycles {
                if end >= next {
                    next = end + REFRESH_MCLK;
                    end += 2 * 7;
                }
                end += c * 7;
            }
            if end >= target {
                let n = (steps.len() - 1).saturating_sub(spare.into());
                let (t, refresh) = steps[n];
                return (t, refresh, n as u32);
            }
            (t, refresh) = (end, next);
            steps.push((t, refresh));
        }
    }

    #[test]
    fn passes_at_refresh_and_target_boundaries() {
        // Straddle a full refresh period with the stall included.
        let loops: &[&[u32]] = &[&[4, 10], &[114, 10], &[116, 10], &[118, 10], &[4, 8, 10]];
        let start = 134;
        for &cycles in loops {
            let branch = start + 7 * cycles[..cycles.len() - 1].iter().sum::<u32>();
            let end = branch + 7 * cycles[cycles.len() - 1];
            for at in [start, branch, end, end + REFRESH_MCLK] {
                for refresh in [at - 1, at, at + 1, u32::MAX] {
                    for target in end - 1..=end + 15 {
                        for spare in [false, true] {
                            assert_eq!(
                                passes(cycles, start, refresh, target, spare),
                                naive(cycles, start, refresh, target, spare),
                                "{cycles:?} refresh={refresh} target={target} spare={spare}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn passes_match_instruction_by_instruction() {
        let mut seed = 0x1234_5678u32;
        let mut rand = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        for _ in 0..20_000 {
            let len = 1 + rand(BODY as u32 + 1) as usize;
            let cycles: Vec<u32> = (0..len).map(|_| 4 + 2 * rand(12)).collect();
            let t = rand(4000);
            let refresh = t.saturating_sub(REFRESH_MCLK) + rand(2 * REFRESH_MCLK);
            let target = t + 1 + rand(5000);
            let spare = rand(2) == 1;
            assert_eq!(
                passes(&cycles, t, refresh, target, spare),
                naive(&cycles, t, refresh, target, spare),
                "{cycles:?} t={t} refresh={refresh} target={target} spare={spare}"
            );
        }
    }
    #[test]
    fn rejecting_a_delay_preserves_a_wait_at_the_same_address() {
        let mut loops = IdleLoop::new();
        let head = 0x800;
        loops.reject_delay(head);
        assert!(!loops.delay_candidate(head));
        assert!(loops.candidate(head));
        for _ in 0..RECHECK {
            loops.new_frame();
        }
        assert!(loops.delay_candidate(head));
    }
}
