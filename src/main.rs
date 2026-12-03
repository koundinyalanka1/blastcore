use blastcore::{MAX_ROM_BYTES, Machine};
use std::{env, error::Error, fs::File, io::Read, path::PathBuf, process::ExitCode};

const DEMO: [u8; 12] = [0x00, 0xff, 0xff, 0x00, 0, 0, 0, 8, 0x70, 0xff, 0x4e, 0x71];
const USAGE: &str = "Usage: blastcore [ROM [STEPS]] | --diagnostic [--trace]\nNo ROM: run the built-in two-instruction demo. With a flat ROM: inspect reset, or step STEPS instructions. --diagnostic: run the RAM signature check.";
const SIGNATURE: u32 = u32::from_be_bytes(*b"RUST");
const DIAGNOSTIC_TICKS: u64 = 476;

fn diagnostic_rom() -> Vec<u8> {
    let words: [u16; 16] = [
        0x00ff, 0xff00, 0, 8, 0x23fc, 0x5255, 0x5300, 0x00e0, 0xfffe, 0x13fc, 0x0054, 0x00e1,
        0x0001, 0x2239, 0x00fe, 0xfffe,
    ];
    words.into_iter().flat_map(u16::to_be_bytes).collect()
}

fn diagnostic(trace: bool) -> Result<(), Box<dyn Error>> {
    let mut md = Machine::from_rom(diagnostic_rom())?;
    let retired = md.advance_ticks_traced(DIAGNOSTIC_TICKS, |event| {
        if trace {
            println!(
                "{:3} ${:06X} {:X?}",
                event.tick, event.address, event.access
            );
        }
    })?;
    let ram = md.bus.read32(0xfe_fffe)?;
    println!(
        "Ticks={} Steps={retired} PC={:08X} D1={:08X} RAM={ram:08X}",
        md.ticks(),
        md.cpu.pc,
        md.cpu.d[1]
    );
    if (retired, md.cpu.pc, md.cpu.d[1], ram) != (3, 32, SIGNATURE, SIGNATURE) {
        return Err("RAM signature diagnostic failed".into());
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let (rom, steps) = if let Some(path) = args.next() {
        if path == "--help" || path == "-h" {
            println!("{USAGE}");
            return Ok(());
        }
        if path == "--diagnostic" {
            let trace = match args.next() {
                None => false,
                Some(flag) if flag == "--trace" && args.next().is_none() => true,
                _ => return Err(USAGE.into()),
            };
            return diagnostic(trace);
        }
        let steps = match args.next() {
            None => 0,
            Some(arg) => arg
                .to_string_lossy()
                .parse::<u64>()
                .map_err(|_| "STEPS must be a nonnegative integer")?,
        };
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let path = PathBuf::from(path);
        let mut bytes = Vec::new();
        File::open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .take(MAX_ROM_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        (bytes, steps)
    } else {
        (DEMO.to_vec(), 2)
    };
    let mut machine = Machine::from_rom(rom)?;
    println!(
        "Reset: SSP={:08X} PC={:08X}",
        machine.cpu.a[7], machine.cpu.pc
    );
    for _ in 0..steps {
        machine.step()?;
    }
    println!(
        "Steps={steps} PC={:08X} D0={:08X} SR={:04X}",
        machine.cpu.pc, machine.cpu.d[0], machine.cpu.sr
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blastcore::{Access, BusEvent, Region};

    #[test]
    fn signature_rom_replays_identical_transfers_one_tick_at_a_time() {
        for region in [Region::Ntsc, Region::Pal] {
            let run = |chunk| {
                let mut md = Machine::from_rom_in_region(diagnostic_rom(), region).unwrap();
                let mut events = Vec::new();
                let mut retired = 0;
                while md.ticks() < DIAGNOSTIC_TICKS {
                    retired += md.advance_ticks_traced(chunk, |e| events.push(e)).unwrap();
                }
                assert_eq!(
                    (retired, md.cpu.pc, md.cpu.d[1], md.bus.read32(0xfe_fffe)),
                    (3, 32, SIGNATURE, Ok(SIGNATURE))
                );
                events
            };
            let events = run(DIAGNOSTIC_TICKS);
            assert_eq!(events, run(1));
            assert_eq!(events.len(), 17);
            let writes: Vec<_> = events
                .iter()
                .copied()
                .filter(|e| matches!(e.access, Access::Write8(_) | Access::Write16(_)))
                .collect();
            assert_eq!(
                writes,
                [
                    BusEvent {
                        tick: 168,
                        address: 0xe0_fffe,
                        access: Access::Write16(0x5255)
                    },
                    BusEvent {
                        tick: 196,
                        address: 0xe1_0000,
                        access: Access::Write16(0x5300)
                    },
                    BusEvent {
                        tick: 336,
                        address: 0xe1_0001,
                        access: Access::Write8(0x54)
                    },
                ]
            );
        }
    }
}
