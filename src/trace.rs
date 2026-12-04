//! Opt-in instruction trace for differential debugging against GPGX
//! (`--features trace`). Normal builds contain none of this I/O.

use std::io::{LineWriter, Write};
use std::sync::{Mutex, OnceLock};

type Sink = Option<Mutex<LineWriter<std::fs::File>>>;

/// Appends one line per Master System / Game Gear / SG-1000 Z80 instruction
/// to the file named by `SMS_ZTRACE`: PC, master clocks since the frame
/// start (VBlank line first, as in GPGX), A, IRQ line and IFF1.
pub fn z80(pc: u16, mclk: u32, a: u8, irq: bool, iff1: bool) {
    static SINK: OnceLock<Sink> = OnceLock::new();
    let sink = SINK.get_or_init(|| {
        let path = std::env::var_os("SMS_ZTRACE")?;
        Some(Mutex::new(LineWriter::new(
            std::fs::File::create(path).ok()?,
        )))
    });
    if let Some(Ok(mut w)) = sink.as_ref().map(Mutex::lock) {
        let _ = writeln!(
            w,
            "{pc:04X} {mclk} {a:02X} irq{} iff{}",
            irq as u8, iff1 as u8
        );
    }
}
