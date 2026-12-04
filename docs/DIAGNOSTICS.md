# Differential diagnostics against Genesis Plus GX

These tools compare this core with a locally built Genesis Plus GX (GPGX)
libretro core. They are optional. The baseline (`scripts/check.sh`) never needs
them, and the GPGX build, its instrumentation and all ROMs stay in the ignored
`local-media/` folder. Libraries end in `.so` on Linux and `.dylib` on macOS;
the examples below use `.so`.

## Setup

- `bash scripts/setup-local-media.sh` fetches and builds everything below at
  pinned revisions (see [SETUP.md](SETUP.md)).
- GPGX source and build: `local-media/gpgx/`, built with `make -f Makefile.libretro`
  into `local-media/gpgx/genesis_plus_gx_libretro.so`. The setup script keeps an
  uninstrumented copy in `local-media/gpgx_ref.so`; keep one before adding trace
  hooks. `GPGX_CORE` overrides the reference core for every script.
- Homebrew ROMs: `local-media/roms/md/`, `local-media/roms/sms/`.
- Harness: `bash scripts/check-gpgx-diff.sh [rom frames]...` builds the release
  core and `target/libretro-check/core_diff` (`tests/core_diff.c`), then runs it.

## Frame and RAM comparison (`tests/core_diff.c`)

`core_diff <ours.so> <gpgx.so> <rom> <frames>` runs both cores in lockstep and
reports per ROM: frames whose video differs and frames whose work RAM differs.
Per-frame details (the first differing pixel or RAM byte) go to stderr.

Pixels are compared as 4-bit intensity levels per channel, the precision of
every VDP colour. GPGX repeats a 4-bit level in each output channel, so its
Mega Drive white is level 14 (about `$EE`). Blastcore spreads the Mega Drive's
15 levels over 0–255, so its white is `$FF`. The tool converts both cores back
to levels: Blastcore's output by the ROM extension (`.sms`, `.gg`, `.sg` and
`.sc` use the Master System VDP). Shadow and highlight levels are therefore
compared exactly. Dumps write each level times 17.

Environment:

| Variable | Meaning |
| --- | --- |
| `INPUT="first-last:id;..."` | Holds RetroPad button `id` on port 0 for frames `first..last`. |
| `DUMP="n,n,..."`, `DUMP_DIR=dir` | Writes `dir/ours_n.ppm` and `dir/ref_n.ppm` for those frames. |

## Sweeps (`scripts/sweep-gpgx.sh`)

```sh
cp target/libretro-check/core_diff target/core_diff
bash scripts/sweep-gpgx.sh "local-media/roms/sms/*" 600 mytag
bash scripts/sweep-gpgx.sh "local-media/roms/md/*" 600 mytag
```

Runs `core_diff` on every ROM (8 in parallel) with the roadmap's scripted input,
writes one line per ROM to `target/sweep_<tag>.txt` and prints totals
(`roms, diff frames, diff ram, identical`). Compare two tags per ROM to find
regressions:

```sh
join <(awk '{print $1,$4,$7}' target/sweep_a.txt | sort) \
     <(awk '{print $1,$4,$7}' target/sweep_b.txt | sort) | awk '$4>$2 || $5>$3'
```

`bash scripts/check-homebrew.sh` is the longer 1,500-frame run that also writes
a side-by-side montage to `target/homebrew/montage.png`.

## Cheat decoding (`scripts/check-gpgx-cheats.sh`)

`bash scripts/check-gpgx-cheats.sh [libretro.c] [count]` compiles GPGX's own
`decode_cheat()` from `local-media/gpgx/libretro/libretro.c` into a small
harness under `target/gpgx-cheats/`. It generates `count` codes (default
20,000) in each of the seven GPGX formats, plus every Game Genie letter in every
position, and decodes them with both cores. Any difference in address, data or
compare byte fails the ignored test `cheats::tests::decodes_like_gpgx`. Only
upper-case codes of the documented lengths are compared, because Blastcore also
accepts lower case and pasted lists. How codes are *applied* differs on purpose;
see `src/cheats.rs`.

## Z80 instruction trace (Master System, Game Gear, SG-1000)

Build the core with the opt-in `trace` feature; normal builds contain no trace
code or file I/O:

```sh
cargo build --release --offline --features libretro,trace --lib
SMS_ZTRACE=target/ours.txt target/core_diff target/release/libblastcore.so \
    local-media/gpgx_ref.so local-media/roms/sms/gemitas.sms 10
```

Each line is `PC master-clock A irqN iffN`, written before the instruction runs.
The master clock counts from the start of the frame (the VBlank line first, as
GPGX schedules it) in units of 15 per Z80 cycle (`src/trace.rs`).

For the GPGX side, add a temporary hook to the instruction loop of
`z80_run()` in `local-media/gpgx/core/z80/z80.c`, just before the opcode fetch,
printing `PC`, `Z80.cycles` (relative to the frame start), and `A` in the same
format, then rebuild the GPGX core. Use `dprintf(2, ...)` or write to a file
opened with the C library directly: the libretro build redirects `fprintf` to
its virtual file layer, and `fprintf(stderr, ...)` crashes there. Restore the
file afterwards (`git -C local-media/gpgx checkout core/`) and never commit
instrumented GPGX code.

Find the first divergence:

```sh
python3 scripts/compare-z80-trace.py target/gpgx.txt target/ours.txt [--no-a]
```

The script drops our entry just before an interrupt vector (`$0038`/`$0066`),
because GPGX logs the PC after accepting the interrupt. It prints the
surrounding instructions from both traces.

## Typical workflow

1. Sweep, then pick the ROM whose first differing RAM frame is earliest.
2. Dump that frame (`DUMP`) or trace it (`SMS_ZTRACE` plus the GPGX hook).
3. Fix the first divergence, add a unit test in `src/<system>/tests.rs`, rerun
   the sweep and the per-ROM regression `join`, then record the numbers in
   `ROADMAP.md`.
