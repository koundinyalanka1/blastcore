//! Opt-in instruction traces for differential debugging against GPGX
//! (`--features trace`). Normal builds contain none of this I/O.

use std::io::{LineWriter, Write};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// The Mega Drive frame the 68000 trace last saw, for `watch`.
static FRAME: AtomicU64 = AtomicU64::new(0);

/// A trace file and the frames (counted from 0) it keeps.
struct Trace {
    sink: Option<Mutex<LineWriter<std::fs::File>>>,
    frames: RangeInclusive<u64>,
}

impl Trace {
    /// Opens the file named by the `path` variable; the `frames` variable
    /// (`first-last`) limits the frames.
    fn open(path: &str, frames: &str) -> Self {
        let frames = std::env::var(frames)
            .ok()
            .and_then(|s| {
                let (a, b) = s.split_once('-')?;
                Some(a.trim().parse().ok()?..=b.trim().parse().ok()?)
            })
            .unwrap_or(0..=u64::MAX);
        let sink = std::env::var_os(path)
            .and_then(|path| std::fs::File::create(path).ok())
            .map(|f| Mutex::new(LineWriter::new(f)));
        Self { sink, frames }
    }

    fn line(&self, frame: u64, args: std::fmt::Arguments) {
        if !self.frames.contains(&frame) {
            return;
        }
        if let Some(Ok(mut w)) = self.sink.as_ref().map(Mutex::lock) {
            let _ = w.write_fmt(args);
            let _ = w.write_all(b"\n");
        }
    }
}

/// Appends one line per Master System / Game Gear / SG-1000 Z80 instruction
/// to the file named by `SMS_ZTRACE`: PC, master clocks since the frame
/// start (VBlank line first, as in GPGX), A, IRQ line and IFF1.
/// `SMS_ZTRACE_FRAMES=first-last` keeps only those frames.
pub fn z80(frame: u64, pc: u16, mclk: u32, a: u8, irq: bool, iff1: bool) {
    static TRACE: OnceLock<Trace> = OnceLock::new();
    TRACE
        .get_or_init(|| Trace::open("SMS_ZTRACE", "SMS_ZTRACE_FRAMES"))
        .line(
            frame,
            format_args!("{pc:04X} {mclk} {a:02X} irq{} iff{}", irq as u8, iff1 as u8),
        );
}

/// Appends one line per Mega Drive 68000 instruction to the file named by
/// `MD_68KTRACE`: PC, frame, VDP line and master clock within the line,
/// before the bus refresh delay (GPGX's `v_counter` and
/// `m68k.cycles - mcycles_vdp`). `MD_68KTRACE_FRAMES=first-last` keeps only
/// those frames; `MD_68KTRACE_REGS=1` appends D0-D7 and A0-A7.
pub fn m68k(frame: u64, pc: u32, line: u16, mclk: u32, d: &[u32; 8], a: &[u32; 8]) {
    FRAME.store(frame, Ordering::Relaxed);
    static TRACE: OnceLock<(Trace, bool)> = OnceLock::new();
    let (trace, regs) = TRACE.get_or_init(|| {
        let regs = std::env::var_os("MD_68KTRACE_REGS").is_some();
        (Trace::open("MD_68KTRACE", "MD_68KTRACE_FRAMES"), regs)
    });
    let regs = Regs(if *regs { Some((d, a)) } else { None });
    trace.line(frame, format_args!("{pc:06X} {frame} {line} {mclk}{regs}"));
}

/// The registers of a 68000 trace line, each after a space.
struct Regs<'a>(Option<(&'a [u32; 8], &'a [u32; 8])>);

impl std::fmt::Display for Regs<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for r in self.0.into_iter().flat_map(|(d, a)| d.iter().chain(a)) {
            write!(f, " {r:08X}")?;
        }
        Ok(())
    }
}

/// Appends a line to the file named by `MD_WATCH_LOG` (default
/// `md_watch.txt`) for each 68000 write to the work RAM byte `MD_WATCH`
/// (hex, `$FF0000`-based offset or full address): frame, PC of the writing
/// instruction, frame master clock and the byte written.
pub fn watch(pc: u32, mclk: u32, addr: u32, v: u8) {
    static WATCH: OnceLock<Option<(u32, Trace)>> = OnceLock::new();
    let w = WATCH.get_or_init(|| {
        let a = std::env::var("MD_WATCH").ok()?;
        let a = u32::from_str_radix(a.trim_start_matches("0x").trim_start_matches('$'), 16).ok()?;
        if std::env::var_os("MD_WATCH_LOG").is_none() {
            // SAFETY: called once, before the trace file is opened.
            unsafe { std::env::set_var("MD_WATCH_LOG", "md_watch.txt") };
        }
        Some((
            a & 0xffff,
            Trace::open("MD_WATCH_LOG", "MD_68KTRACE_FRAMES"),
        ))
    });
    if let Some((a, t)) = w
        && *a == addr & 0xffff
    {
        let frame = FRAME.load(Ordering::Relaxed);
        t.line(frame, format_args!("{frame} {pc:06X} {mclk} {v:02X}"));
    }
}

/// Like `watch`, for writes to the Mega Drive's Z80 RAM byte `Z80_WATCH`
/// (log `Z80_WATCH_LOG`, default `z80_watch.txt`). `who` is the 68000 PC,
/// or `1000000 + PC` (`1FFFFFF` if unknown) for a Z80 write; `t` is that
/// CPU's clock.
pub fn zwatch(who: u32, t: u32, addr: u32, v: u8) {
    static WATCH: OnceLock<Option<(u32, Trace)>> = OnceLock::new();
    let w = WATCH.get_or_init(|| {
        let a = std::env::var("Z80_WATCH").ok()?;
        let a = u32::from_str_radix(a.trim_start_matches("0x").trim_start_matches('$'), 16).ok()?;
        if std::env::var_os("Z80_WATCH_LOG").is_none() {
            // SAFETY: called once, before the trace file is opened.
            unsafe { std::env::set_var("Z80_WATCH_LOG", "z80_watch.txt") };
        }
        Some((
            a & 0x1fff,
            Trace::open("Z80_WATCH_LOG", "MD_68KTRACE_FRAMES"),
        ))
    });
    if let Some((a, t_)) = w
        && *a == addr & 0x1fff
    {
        let frame = FRAME.load(Ordering::Relaxed);
        t_.line(frame, format_args!("{frame} {who:07X} {t} {v:02X}"));
    }
}
