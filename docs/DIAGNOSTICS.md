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

## Video, audio and gameplay comparison (`tests/core_diff.c`)

`core_diff <ours.so> <gpgx.so> <rom> <frames>` runs both cores in lockstep with
the same controller input. After every frame it compares three things:

- **Video:** every pixel, as described below.
- **Audio:** each core's sound over the last 64 ms.
- **Gameplay:** the work RAM that each core exposes. This is 64 KiB on the
  Mega Drive and 8 KiB on the Master System family; RetroAchievements reads
  the same memory.

It prints one tab-separated line on stdout:

```text
rom  frames  video  video_first  audio  audio_first  ram  ram_first  gain_db
```

`video`, `audio` and `ram` count the frames that differ in each.
`*_first` is the first frame that differs, or 0 if none does. `gain_db` is
the overall volume difference (see below). Details of the first five
differences of each kind, the DC offsets and a readable summary go to stderr.
The exit status is 1 when anything differs.

**Video.** Pixels are compared as 4-bit intensity levels per channel, the
precision of every VDP colour. GPGX repeats a 4-bit level in each output
channel, so its Mega Drive white is level 14 (about `$EE`). Blastcore spreads
the Mega Drive's 15 levels over 0–255, so its white is `$FF`. The tool
converts both cores back to levels; it decides how to read Blastcore's output
from the ROM extension (`.sms`, `.gg`, `.sg` and `.sc` use the Master System
VDP). Shadow and highlight levels are therefore compared exactly. Dumps write
each level times 17.

**Audio.** GPGX always outputs 44,100 Hz. Blastcore outputs at each system's
native rate: 53,267 Hz on the Mega Drive and 44,744 Hz on the Master System.
Samples therefore cannot be compared one by one. Instead, after every frame
the tool measures the last 64 ms of each stereo channel in both cores:

1. Both streams go through a 20 Hz high-pass filter, because real consoles
   are AC-coupled. The mean DC offset of each core is printed on stderr
   instead.
2. It measures the level in dBFS over the audible 50 Hz–16 kHz band (via
   Parseval power on the windowed DFT), so ultrasonic PSG carrier energy above
   GPGX's 22.05 kHz Nyquist does not skew level comparisons.
3. It measures the spectrum, as the share of energy in overlapping
   triangular bands from 50 Hz to 16 kHz. The bands are 40 Hz apart up to
   about 330 Hz, then a sixth of an octave (about two semitones) apart.

Energy counts from 50 Hz on and in full from 90 Hz. With a sharp edge, a loud
wave below 50 Hz would leak a different amount past it in each core, as their
output rates put the spectral lines at slightly different frequencies.

A constant volume difference is reported once, as `gain_db`: the median level
difference (ours minus GPGX) over frames where both cores are audible. Our
levels are corrected by that gain before frames are judged. A frame then
differs when, in either channel:

- one core is audible (above `AUDIO_FLOOR`, -60 dBFS) and the levels differ
  by more than `AUDIO_DB` (3 dB), or
- both are audible and more than `AUDIO_SHAPE` (25%) of the energy sits in
  different bands (total variation distance).

This catches wrong notes, missing channels or samples, wrong envelopes,
balance errors between chips and timing errors. It ignores resampling,
filtering above 16 kHz and a constant volume difference. The thresholds are
provisional: they were set on Sonic the Hedgehog, Alex Kidd in Miracle World
and Columns while the mixer still differed (see the 2026-12-04 log entries).
The mixer levels (M8s) and the treble response of the PSG, YM2612 and
YM2413 now agree within the tone test tolerance. Recheck the per-frame
thresholds with `AUDIO_LOG` before changing them.
The attack of a note can exceed the shape threshold on its own.

**Controls.** Port 1 is a pad driven by a script that depends only on the
frame number, so both cores always see the same input. RetroPad buttons map
the same way in both cores:

| System | RetroPad Y / B / A | L / X / R | Start |
| --- | --- | --- | --- |
| Mega Drive | A / B / C | X / Y / Z (6-button) | Start |
| Master System, SG-1000 | – / 1 / 2 | – | console Pause (NMI) |
| Game Gear | – / 1 / 2 | – | Start |

| Frames | Phase | Input |
| --- | --- | --- |
| 1–239 | boot | none: logos, intros and attract mode run |
| 240–2399 | menus | a 6-frame press every 60 frames, cycling through the buttons that start a game or confirm a menu entry: Mega Drive Start, Start, C, Start, B, A; Master System and SG-1000 1, 1, 2, 1, 2, 1; Game Gear Start, Start, 1, Start, 2, 1 |
| 2400 on | play | 48-frame segments, each holding a random direction (mostly right) while button 1/B or 2/C pulses at a random rate, with the third button (Mega Drive A, else button 1) at times. On the Mega Drive, X/Y/Z are pressed in about one segment in eight. Every 1,800 frames, Start or Pause is pressed twice, 60 frames apart: in play this pauses and resumes; on a title or game-over screen it starts a new game. |

A core that reads a light gun on port 1 (the Light Phaser games the
cartridge database names) gets the trigger from button 1 (B), aux A from
button 2 (A) and Start from Start. Its aim sweeps the screen as a triangle
wave, with periods of 240 frames in X and 180 in Y (`aim()`).

The harness explicitly requests the declared `lightgun` default. Set
`GUN_INPUT=touchscreen` to drive the pointer on the Phaser, Menacer and both
Justifier users with the same sweep. Button B supplies a single touch. Both
cores use touchscreen input when a frontend omits the option value.
GPGX's `check_variables` reuses one `retro_variable` for every key, so the
frontend must set `value = NULL` for every key it does not answer. Otherwise
the gun value leaks into other options, and The Castle hangs in `z80_run`.

**Do the controls reach the game?** `scripts/check-controls.sh <rom | folder>...`
runs each ROM with and without the script (`CONTROLS=off`) and compares the
per-frame hashes (`HASH_LOG`) to find the first frame the input changed each
core. Results go to `target/controls_<tag>.tsv`; `SAMPLE=n` spreads n picks
over each folder. Verdicts: `same` (both cores react on the same frame),
`differ`, `ours-only`, `ref-only`, and `none` (the input never reached the
game within the window). For `none`, extend `FRAMES` past the title screen.
A difference in the first response is meaningful only in context. If RAM
already diverged before the first input on frame 240, check timing, cartridge
mapping and the game's random seed before changing controller handling.

Environment:

| Variable | Meaning |
| --- | --- |
| `CONTROLS=auto\|md\|sms\|gg\|off` | Controller script. The default, `auto`, picks it from the ROM extension. |
| `SEED=n` | Varies the play phase (default 1). |
| `INPUT="first-last:id;..."` | Replaces the script: holds RetroPad button `id` (0 B, 1 Y, 2 Select, 3 Start, 4–7 Up/Down/Left/Right, 8 A, 9 X, 10 L, 11 R) for frames `first..last`. The earlier 600-frame sweeps used `300-305:3;500-505:3;700-705:8;900-905:3;1100-1105:8;1200-1260:7`. |
| `OPTIONS="name=value;..."` | Sets core options by the part of their key after `blastcore_` or `genesis_plus_gx_`, in whichever core has them. `ym2612=nuked (ym2612)` ([Mega Drive](#ym2612-against-the-die-read-core)) and `ym2413_core=nuked` ([Master System](#ym2413-against-the-die-read-core)) pick GPGX's FM chips that were read from the die. `core_diff` alone uses GPGX's defaults; the sweeps pick the die-read chips. |
| `DUMP="n,n,..."`, `DUMP_DIR=dir` | Writes `dir/ours_n.ppm` and `dir/ref_n.ppm` for those frames. |
| `WAV_DIR=dir` | Writes `dir/ours.wav` and `dir/ref.wav`, each at its core's own rate. |
| `AUDIO_LOG=file` | Writes `frame channel our_level ref_level shape` for every frame, with our level corrected by the gain. Use it to calibrate the thresholds. |
| `AUDIO_FLOOR`, `AUDIO_DB`, `AUDIO_SHAPE` | Audio thresholds (defaults -60, 3, 0.25). |
| `HASH_LOG=file` | Writes `frame ours ref`: a hash of each core's picture and work RAM per frame. |

On macOS, never overwrite a core library that a process has loaded, or
loaded before: the next process to load the rewritten file is killed (exit
137, no output). Delete the file, then copy it (the sweep scripts do).

## Sweeps (`scripts/sweep-gpgx.sh`)

```sh
bash scripts/check-gpgx-diff.sh           # builds the release core and core_diff
bash scripts/sweep-gpgx.sh local-media/roms/md 10000 mytag
BASE=mytag bash scripts/sweep-gpgx.sh local-media/roms/md 10000 newtag
```

The first argument is a folder, which is searched recursively for `.bin`,
`.md`, `.gen`, `.smd`, `.sms`, `.gg`, `.sg` and `.sc` files, or a quoted glob.
File names may contain spaces. The script copies the release core to
`target/sweep_<tag>.dylib` (or `.so`), so a rebuild cannot change a running
sweep. It also rebuilds `target/core_diff` when the source is newer. It then
runs every ROM on all CPUs and writes `core_diff`'s line per ROM to
`target/sweep_<tag>.tsv`. The second column holds `TIMEOUT` or `CRASH` when a
run failed. It prints the number of ROMs when it starts. As each ROM finishes, it
prints a progress line on stderr: the count, the elapsed time, an estimate of
the time left, and the first differing frame of each kind (or `same`):

```
[ 214/1956] 0:05:12, about 0:42:20 left  audio@3120 ram@4861   Sonic the Hedgehog (USA, Europe).md
```

Finally, it prints totals per folder: the number of ROMs that match on every
frame in video, audio and RAM together, and in each alone, the failed runs and
the mean gain.

| Variable | Meaning |
| --- | --- |
| `BASE=<tag>` | Also lists the ROMs that now diverge earlier than in `target/sweep_<tag>.tsv`, for each of video, audio and RAM, and new failures. Use it after every core change. |
| `JOBS=n` | Parallel runs (default: the CPU count). |
| `TIMEOUT=s` | Seconds per ROM (default 1800). |
| `LAST=1` | Keeps each ROM's last frame as PPMs under `target/sweep_<tag>/`. |
| `QUIET=1` | Drops the progress lines. |
| `CONTROLS`, `SEED`, `INPUT`, `AUDIO_*` | Passed to `core_diff`. |
| `OPTIONS` | Passed to `core_diff`. Since 2026-12-26 the default is `ym2612=nuked (ym2612);ym2413_core=nuked`, GPGX's die-read FM chips. `OPTIONS=` (empty) gives GPGX's own defaults, which every sweep of the shipping build up to `tset3` used. The audio columns of the two kinds are not comparable, so do not mix them in `BASE`. |

At 10,000 frames (2 min 47 s of play), a Mega Drive game takes about 17 s and
a Master System game about 7 s on an Apple M-series CPU. The 127 homebrew
ROMs take 3 minutes on 12 cores. The first differing frame is the most useful
number: after a divergence, the counts mostly measure how long the game kept
running apart. Those times are for GPGX's default chips. With its die-read
YM2612, GPGX runs about four times as many instructions per Mega Drive frame.

A sweep keeps every CPU busy for an hour or more. On a laptop, set `JOBS=2` or
so: the development MacBook restarted at least twice while about eight of these
processes ran (2026-12-26, cause unknown).

`bash scripts/check-homebrew.sh` runs this sweep over `local-media/roms`
(10,000 frames, tag `homebrew`). It also writes each ROM's last frame and a
side-by-side montage to `target/sweep_homebrew/montage.png` (needs Pillow).

## Local test set (user-supplied ROMs)

Commercial games cannot be redistributed, so the test set lives outside the
repository: on the development host it is `~/Downloads/retropal_test_roms`.
It was built on 2026-12-04 from the user's own GoodTools and No-Intro sets.
Dumps tagged bad `[b]`, overdump `[o]`, trainer `[t]` or hacked `[h…]` were
left out. So were Mega Drive fixed dumps `[f]` and cracked dumps `[c]` that
are not also verified `[!]`, and ROMs with identical contents; the verified
dump was kept first.

| Folder | ROMs | Source and notes |
| --- | --- | --- |
| `md/` | 1,956 | GoodGen. Verified, alternate, pirate, bad-checksum, region-changed and untagged dumps, as `.bin` (one `.smd`). |
| `md/Translations/` | 221 | Fan translations `[T…]` and the set's Russian folder. |
| `md/Hacks/`, `md/Homebrew/` | 23, 93 | ROMs named as hacks, and public-domain `(PD)` software. |
| `sms/` | 262 | Cylum's Master System collection (02-16-2021), with its own `Hacks/`, `Homebrew & Unlicensed/`, `Translations/` and `Unreleased/` folders. |
| `gg/` | 437 | GoodGG. The 20 `[S]` cartridges run in Master System mode and are named `.sms`. |
| `gg/Translations/`, `gg/Hacks/`, `gg/Homebrew/` | 51, 11, 32 | As for the Mega Drive. |
| `sg/` | 68 | SG-1000 collection. |
| `32x/` | 47 | 32X games (by header or by 32X boot code), kept apart: neither core emulates the 32X. |

Sweep the whole set (everything except `32x/`) at 10,000 frames:

```sh
bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 <tag>
BASE=<old tag> bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 <new tag>
```

This builds the release core and writes `target/sweep_<tag>_{md,sms,gg,sg}.tsv`.
A full pass should take one to two hours on 12 cores; it is mostly Mega
Drive. Never commit ROMs, results that embed ROM data, or frame dumps of
commercial games.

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

## Tone sweeps (`scripts/check-tones.sh`)

`bash scripts/check-tones.sh [our-core-library]` plays three authored ROMs in
both cores through `core_diff` with `WAV_DIR`. `tests/roms/sms_tones.asm`
steps the Master System PSG through 17 tone periods, from 500 Hz to 16 kHz.
`tests/roms/genesis_tones.s` does the same with the Mega Drive's PSG, then
plays a YM2612 sine at the same frequencies. `tests/roms/sms_fm_tones.asm`
uses a Japanese cartridge header to enable the YM2413 and plays a sustained
sine with a silent modulator at 17 frequencies. The script finds each tone by its
zero-crossing rate, measures its fundamental in both outputs and prints the
level in GPGX's output minus Blastcore's. It fails when one differs by more
than `TOLERANCE` dB (default 0.3). The WAV files stay in `target/tones/`.

GPGX renders the PSG and the YM2612 as band-limited steps at 44,100 Hz, and its
step kernel rolls off the treble. Against Blastcore's unfiltered output, a
tone was 2.2 dB quieter at 8 kHz and 5.8 dB quieter at 16 kHz.
The YM2413 already loses some high frequencies when the mixer averages
its output over each sample interval. Its remaining excess was 1.25 dB
at 8 kHz and 2.02 dB at 16 kHz. `src/chips/treble.rs` applies a separate
nine-tap filter to the YM2413 with the same four-sample delay as the PSG.
The largest difference in the 2026-12-12 sweep was 0.10 dB for YM2413 and
0.17 dB overall. This measures steady tones. Instruments, envelopes, rhythm
and transitions need their own tests. Sega CD PCM and CD-DA still take only
the delay because GPGX renders them without its band-limited kernel.

## YM2413 against the die-read core

GPGX has two YM2413 cores. The default, MAME's, approximates the chip; the
other, Nuked OPLL, was read from the chip's die and runs it operator by
operator. Compare the FM sound of a Master System game with that one:

```sh
OPTIONS="ym2413_core=nuked" target/core_diff target/work_par.dylib \
  local-media/gpgx_ref.dylib game.sms 10000
```

`src/chips/ym2413.rs` is an independent model that works out a whole sample
at a time. It puts out the same samples as Nuked OPLL for every register
script tried so far:

- 23 scripts for single instruments and drums;
- eight recorded games of 1.6 to 1.9 million samples each;
- 640 random scripts of 300,000 samples with writes in any operator's turn;
- 300 random scripts of 120,000 samples in which some values follow each
  other without a new address, as R-Type's do.

`random_writes_sound_like_the_die_read_chip` keeps the hash of one more. The
model leaves out the test register `$0F`, and allows for one change per
register within a sample.

Of the 262 Master System games in the test set, 47 play FM notes in 10,000
frames of scripted play. All 47 match a GPGX with its DC step and its late
mute corrected (both below) in every frame. Seven also match it as it is, and
the other 40 differ in 1 to 11 frames each, 129 in all.

## YM2612 against the die-read core

GPGX has two YM2612 cores as well. The default, derived from MAME's,
approximates the chip; the other, Nuked OPN2, was read from the die and runs
each of the 24 cycles of a sample. Compare the FM sound of a Mega Drive game
with that one:

```sh
OPTIONS="ym2612=nuked (ym2612)" target/core_diff target/work_par.dylib \
  local-media/gpgx_ref.dylib game.md 10000
```

The gain column then shows about -0.3 dB, because GPGX mixes this core a
little louder than its default one. `core_diff` allows for that.

`src/chips/ym2612.rs` is an independent model. It plays long stretches at
once, and goes turn by turn through a sample in which a register, a key or a
mode of the DAC changes. It puts out the same samples as Nuked OPN2, and gives
the same status reads, for every script tried with the final code:

- 900 random scripts of 211,000 samples, with writes and reads in any cycle;
- every access that Combat Cars makes in 3,000 frames (2.2 million samples).

Earlier versions of the model also matched on 5,800 more random scripts and on
a recording of Battletech (1.2 million samples).
`random_accesses_sound_like_the_die_read_chip` keeps the hash of one script.

**Not modelled:** the test register `$21`, and the bits of the test register
`$2C` other than 3 (the DAC's ninth bit) and 5 (the DAC in all slots). In 4,000
frames of each Mega Drive ROM of the test set, none writes anything but 0 to
`$21`, and the other bits of `$2C` that some games set have no effect.

The [parity results](#parity-builds-gpgx-parity) list what still differs in
games. All of it comes from GPGX's code around the chip.

## 68000 address errors

From the repository root, with the optional `m68k-vectors` and `gpgx` fixtures installed, run

```sh
SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib m68000_vectors -- --ignored --nocapture
bash scripts/check-address-errors.sh
```

The first command checks registers, the reported final memory and elapsed
cycles against SingleStepTests/m68000 v1 at `64b2531` (MAME's microcoded
model). It requires all 127 files, 261,894 ordinary cases and 55,606
address-error cases. Set `SST_FILTER=BSR` to isolate a family. An unmatched
filter fails. For investigation only, `SST_MIN` sets the minimum fraction
passing in each group, default 1. Run this check without `gpgx-parity`.

The second command builds four tiny cartridges under `target/` using the
authored smoke ROM header. The vector 3 handler copies its seven stack words
to work RAM and writes a completion marker. The script checks Blastcore's
words against the model and prints the local GPGX result for comparison.
A missing marker means the handler did not finish within three frames.

| Operation | Blastcore result | GPGX `51348f6` |
| --- | --- | --- |
| `MOVE.W (A0),D0` at odd A0 | Status `3015` | Status `0015` |
| `CLR.W (A0)` at odd A0 | Status `4255`, read before clearing | Status `0005`, write |
| `MOVE.W (1,PC),D0` at `0400` | Status `3036`, stacked PC `0402` | No completion marker |
| `BSR.S +1` at `0400` | Status `6116`, stacked PC `0403` | No completion marker |

These results cover the tested exception frames and timing. The core does
not simulate every prefetch or pin-level bus cycle. Physical console
measurements for these four probes remain open.

### Two input-dependent address errors

Both cores reach guest exception screens with the comparison harness's
default controller sequence. To reproduce the Blastcore register traces
on Linux, run from the repository root with the optional homebrew set.

```sh
CARGO_TARGET_DIR=target/trace cargo +stable build --locked --offline --release --features libretro,trace --lib
cc -std=gnu11 -O2 -Wall -Wextra -o target/core_hash tests/core_hash.c -ldl
so=target/trace/release/libblastcore.so
md=local-media/roms/md
MD_68KTRACE=target/ping.trace MD_68KTRACE_FRAMES=1179-1181 MD_68KTRACE_REGS=1 \
  target/core_hash "$so" "$md/pingouinbleu.bin" 1181 >target/ping.hash
MD_68KTRACE=target/rtg.trace MD_68KTRACE_FRAMES=5413-5415 MD_68KTRACE_REGS=1 \
  target/core_hash "$so" "$md/returntogenesis.bin" 5415 >target/rtg.hash
```

Trace frames count from zero. The frame numbers below count from one.

- **Pingouin Bleu, frame 1,181.** At `$00DACA` the guest reads `$6973`
  from ROM offset `$38980`, inside a string. Multiplying by four gives
  `$1A5CC`. At `$00DADE` the table lookup at `$27C06 + $1A5CC` wraps
  to ROM offset `$21D2` and stores `$88888888` at `$FF0D06`. The guest
  retrieves this object field at `$006BFE`. By `$006C3C`, A2 contains
  `$34293429`. The word read at `4(A2)` is odd and vector 3 takes
  control at `$000376`.
- **Return to Genesis, frame 5,415.** At `$05D102` the guest loads zero
  from `$FFEF56` into A2. It reads `$02000000` at address 6. Adding four
  selects the reset vector at address 4 on the 24-bit bus. The next lookup
  uses the bytes at `$202` as a pointer, `$27004AB9`. The long read at
  `$05D140` uses that odd address and enters vector 3 at `$00036E`.

For a control run, build `core_diff` as in [Setup](#setup) and disable input.

```sh
CONTROLS=off target/libretro-check/core_diff "$so" local-media/gpgx_ref.so "$md/pingouinbleu.bin" 1260
CONTROLS=off target/libretro-check/core_diff "$so" local-media/gpgx_ref.so "$md/returntogenesis.bin" 5494
```

Both control runs matched GPGX on video, audio and RAM through the last
frame without reaching these screens. The traces identify invalid pointer
chains. They leave open why each object acquired its value. Minimize the
controller sequence and compare object initialization before changing
emulation or attributing either failure to the game.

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

The trace format can also carry F and SP (`PC clock A irqN iffN F SP`):
add them to `trace::z80` and its call in `run_frame` for the session and to
the GPGX hook, then restore both. Comparing F found the power-on F = $40 and
the MEMPTR flags of `BIT n,(HL)` (M8u).

Find the first divergence:

```sh
python3 scripts/compare-z80-trace.py target/gpgx.txt target/ours.txt [--no-a]
```

The script drops our entry just before an interrupt vector (`$0038`/`$0066`),
because GPGX logs the PC after accepting the interrupt. It prints the
surrounding instructions from both traces.

## Mega Drive traces

The same `trace` build logs these on the Mega Drive. Frames count from zero.
`MD_68KTRACE_FRAMES=first-last` limits all of them except the Z80's, which
takes `SMS_ZTRACE_FRAMES`.

| Variable | Each line |
| --- | --- |
| `MD_68KTRACE=file` | 68000 instruction: `PC frame line clock`, with the master clock counted from the start of the line. `MD_68KTRACE_REGS=1` appends D0–D7, A0–A7 and SR. |
| `SMS_ZTRACE=file` | Z80 instruction, as above |
| `MD_FMLOG=file` | YM2612 access by either CPU: `frame clock w port value` for a write and `frame clock r port status` for a read of any of the four ports. The clock counts from the start of the frame. The first accesses of a frame can carry the number of the one before. |
| `MD_WATCH=address`, `MD_WATCH_LOG=file` | 68000 write to that byte of work RAM: `frame PC clock value` |
| `Z80_WATCH=address`, `Z80_WATCH_LOG=file` | Write to that byte of Z80 RAM by either CPU (fields in `src/trace.rs`) |

For the GPGX side, add a hook to the loop of `m68k_run()` in
`local-media/gpgx/core/m68k/m68kcpu.c` that prints the same fields, with the
precautions above: `v_counter` is the line and `m68k.cycles - mcycles_vdp` the
clock. Then list the first difference:

```sh
python3 scripts/compare-68k-trace.py target/gpgx.txt target/ours.txt
```

## Exact comparison between builds (`scripts/check-exact.sh`)

A change that should not alter the emulation, such as a speed-up or a
refactor, is checked against the previous revision rather than against GPGX:

```sh
bash scripts/check-exact.sh ~/Downloads/retropal_test_roms/md 3000
BASE=d261e77 REWIND=900,2700 bash scripts/check-exact.sh roms.txt 3000
FMT=rgb565 HASH_STATE=1 STATE_EVERY=37 bash scripts/check-exact.sh roms.txt 600
```

The script builds this tree's release core and, once per revision, `BASE`
(default `HEAD`) from a clean `git archive` export under `target/exact/`. Each
ROM runs in both builds through `tests/core_hash.c`, which prints for every
frame the hashes of the exact picture bytes, the audio samples, and the
exposed memory (`SAVE_RAM`, `SYSTEM_RAM`, `VIDEO_RAM`) under `core_diff`'s
controller script. The cache keys include the ROM path and contents, base
library, harness source and comparison settings. Replacing a ROM at the
same path triggers a fresh baseline run. Failed runs cannot populate the
cache. The script lists the first differing frame for each output and
returns a nonzero status for differences or failed comparisons.

The first argument is a folder (searched like the sweeps), a `.txt` or `.list`
file with one ROM path per line, or one ROM. `STATE_EVERY=n` saves and reloads
a state every n frames in both builds, and `REWIND=a,b` saves after frame `a`
and loads it back after frame `b`, which also checks that save states
round-trip exactly. `CONTROLS`, `SEED`, `BITMASKS=1` (one joypad query per user) and `OPTS="key=value;..."` (core
options) pass through.

Set `FMT=rgb565`, `FMT=0rgb1555` or `FMT=xrgb8888` to test that specific
libretro output. With `FMT` unset, the harness accepts the core's first
format. Each format uses its own cache. For mobile renderer changes, run
the exact comparison in both RGB565 and XRGB8888.

`bash scripts/check-libretro.sh` also compares each 16-bit output against
XRGB8888 converted by the harness on six synthetic systems. To repeat that
check on a cartridge, use the same core and controls for both runs.
`HASH_AS` changes only the bytes used for the picture hash.

```sh
hash=target/libretro-check/core_hash
core=target/libretro-check/blastcore_libretro.so  # .dylib on macOS
FMT=xrgb8888 HASH_AS=rgb565 HASH_STATE=1 "$hash" "$core" rom.gg 600 >target/expected.txt
FMT=rgb565 HASH_STATE=1 "$hash" "$core" rom.gg 600 >target/actual.txt
cmp target/expected.txt target/actual.txt
```

`SKIP=k` turns video off through `GET_AUDIO_VIDEO_ENABLE` on every frame but
each k-th. `HASH_STATE=1` adds the whole serialized state to each frame's
memory hash. The script sends the same skip schedule to both builds. To
compare skipped frames against fully drawn ones within a build, run the
two `skipped_frames_leave_the_machine_as_drawn_ones` tests. They compare
audio and state on every frame and the picture on each drawn frame.

```sh
SKIP=3 HASH_STATE=1 bash scripts/check-exact.sh roms.txt 3000
cargo +stable test --locked --offline --lib skipped_frames_leave_the_machine_as_drawn_ones
```

### Measuring frame time

`tests/core_bench.c` runs the game through a warmup, then reports the mean
time of `retro_run` with video on and with video off, followed by save and
load costs. All three frame passes have the requested length and run in
sequence, so the video-on and video-off passes cover different scenes.
Use `DETAIL=1` to see the median and 95th percentile for the drawn frames.
The default clock measures elapsed time. `CPU_TIME=1` uses process CPU time,
which excludes time waiting for the scheduler.

```sh
cc -std=gnu11 -O2 -Wall -Wextra -o target/core_bench tests/core_bench.c -ldl
FMT=rgb565 DETAIL=1 target/core_bench target/release/libblastcore.so rom.bin 3000
FMT=rgb565 DETAIL=1 target/core_bench local-media/gpgx_ref.so rom.bin 3000
```

For a paired comparison, save a copy of the previous release library as
`target/before.so` before rebuilding. Set `PAIR` to the second library.
Each core gets the same controller sequence and both draw every frame.
Their execution order alternates every frame. The reported change is the
second build's mean time relative to the first. Negative means less time.
Repeat with library order reversed. Use `core_hash` separately to compare
output. CPU time on the build host does not measure device presentation
latency, audio buffering or sustained thermal performance.

```sh
FMT=rgb565 CPU_TIME=1 PAIR=target/release/libblastcore.so \
  target/core_bench target/before.so rom.bin 1200
FMT=rgb565 CPU_TIME=1 PAIR=target/before.so \
  target/core_bench target/release/libblastcore.so rom.bin 1200
```

For isolated spikes, set `FRAME_TIMES=1` with `PAIR` to write a TSV
after timing ends. The columns give the zero-based controller script
frame, first library time in milliseconds and second library time in
milliseconds. A 900-frame warmup produces rows 900 through 1799. Compare
the same frame across several runs and both library orders to distinguish
repeatable slow scenes from individual scheduling delays. Swap the two
time columns when reversing library order. Use the ordinary `DETAIL=1`
summary as well to see the full tail, including intermittent stalls.

```sh
FRAME_TIMES=1 CPU_TIME=1 PAIR=target/release/libblastcore.so \
  target/core_bench target/before.so rom.bin 900 >target/frames.tsv
```

### Check playback timing and input

For a game with fixed region and frameskip disabled, use the same harness
to measure the audio clock and uncapped throughput. The second library is
optional. Compare like pixel formats and check both cores' reported rates.

```sh
FMT=rgb565 AV_SYNC=1 PAIR=local-media/gpgx_ref.so \
  target/core_bench target/release/libblastcore.so rom.bin 900 >target/sync.tsv
cargo +stable test --locked --offline --features libretro input_changes_picture_and_sound
```

The TSV reports one row per library in command order. Each core gets the
same scripted buttons. The first core to run alternates every frame.
With 900 warmup and 900 timed frames, the clock check covers all 1,800
frames, including startup. After each call, the signed offset in seconds
is the cumulative number of stereo sample pairs divided by `sample_hz`
minus the frame count divided by `target_fps`. The last offset is
`end_ms` and the largest absolute offset is `peak_ms`. Exit code 1
indicates that the first core exceeded two sample periods, missed audio
or an input poll, or produced anything other than one non-null picture
in a frame. The peer's counters are informational.

Only timed calls contribute to the FPS and frame-cost columns.
`wall_fps`, `p95_ms`, `p99_ms` and `over_budget` use elapsed time.
`cpu_fps`, `cpu_p99_ms` and `cpu_over_budget` use process CPU time.
Both FPS columns measure uncapped throughput. Each budget is the time
for one frame at the core's native rate. `wall_only_over_budget` counts
late calls whose CPU cost stayed within budget. Subtract this count
from `over_budget` to count calls late on both clocks. Waiting or host
scheduling can inflate elapsed time. The two clocks have different
resolution and the CPU measurement includes the inner wall-clock reads,
so an occasional call can exceed only the CPU budget.

To check whether the same script frames miss their deadlines across
builds, use `AV_ROWS` with `AV_SYNC=1`. Repeat with the libraries
swapped to check for an order effect.

```sh
FMT=rgb565 AV_SYNC=1 AV_ROWS=target/frames.tsv PAIR=target/previous.so \
  target/core_bench target/release/libblastcore.so rom.bin 9000 \
  >target/summary.tsv
FMT=rgb565 AV_SYNC=1 AV_ROWS=target/reverse-frames.tsv PAIR=target/release/libblastcore.so \
  target/core_bench target/previous.so rom.bin 9000 \
  >target/reverse-summary.tsv
python3 scripts/check-frame-pacing.py target/summary.tsv target/frames.tsv \
  target/reverse-summary.tsv target/reverse-frames.tsv --require-ahead
```

Use the same game, settings and device throughout. The files do not
record the game or library identities. Put the candidate first in the
first capture and second in the other. The checker reads both raw
summaries and both frame logs. It prints JSON with FPS and missed
deadlines in capture order, and the frame numbers that ran late
twice. It checks candidate audio delivery, input polls, video callbacks,
matching sample totals and the two-sample drift limit across both
orders. A reference may have a different audio clock. Its checks appear
separately.

Each frame log row includes stereo sample counts for the timed frame
(`frame_samples`) and the corresponding warmup frame
(`warmup_samples`, at `frame - timed`). The checker reconstructs the
audio clock from power-on, verifies totals, missing callbacks, peak and
final offsets against the summary and compares each core's delivery
across the two orders. `first_sample_mismatch` gives the first differing
zero-based frame, including warmup. Two legacy logs without those columns
still work and report `sample_frames_checked` as zero. Use the same log
format for both runs. These checks measure sample delivery to the frontend.
Speaker latency, display latency and the alignment of sound effects with
visible events need separate playback checks.

Exit status 1 means a failed candidate check. With
`--require-ahead`, ties and losses in either elapsed FPS comparison
also return 1. Malformed or inconsistent inputs return 2. Repeating
a deadline miss identifies a frame to investigate. It does not
establish the cause of a stall.

The extra TSV pairs `wall_ms` and `cpu_ms` for each
timed call. Frame numbers start at zero on boot, so the example records
9,000 through 17,999. Core 1 is the positional library and core 2 is
`PAIR`. The harness writes these rows after timing and keeps the summary
on standard output. Compare each duration with `1000 / target_fps` from
the corresponding core. Use a fresh path for each run. An existing file causes an error.

The Rust test
replays a save with and without a controller press and compares the first
changed frame of the test image and PSG sound. Clock checks alone cannot
detect an already delayed soundtrack. Measure the signed app on hardware
to check display queues, audio buffering, underruns and input latency.

### Repeatable FPS and audio sweeps

Use `scripts/sweep-frame-pacing.py` with a UTF-8 list containing one
cartridge path per line, relative to the current working directory. Build
`target/core_bench` as above. Choose an output directory for the raw
captures. Keep each device and set of test conditions separate.

```sh
python3 scripts/sweep-frame-pacing.py target/release/libblastcore.so \
  local-media/gpgx_ref.so roms.list target/pairs --frames 1200 \
  --label device1 --require-ahead --resume >target/pairs.tsv
```

The default is `FMT=rgb565`. Set `FMT=xrgb8888` to measure the other
path. In `AV_SYNC` mode the benchmark now requires both libraries to
accept the requested pixel format. Each game runs twice with the
candidate first and then second, each time with the specified number
of warmup frames and as many timed frames. The timeout is 900 seconds
per order unless overridden with `--timeout`.

- The TSV reports uncapped FPS combined across both orders (the
  harmonic mean of the equal-length rates), how many orders each
  clock won, total late calls, and zero-based frame numbers that missed
  twice. `checked` includes warmup. `mismatch` is blank when both orders
  agree on the stereo sample count for every frame.
- The summary counts an overall win only when both libraries pass the
  callback and audio checks and the candidate wins both elapsed
  comparisons. Failed candidate checks return 1. With `--require-ahead`
  any game without an overall win also returns 1. A missing file,
  invalid trace or failed command returns 2. Check the exit status
  before treating the table as complete.
- With `--resume`, completed pairs are read back and audited again.
  Each directory contains `run.json` with paths and content digests
  for the game, benchmark and both libraries, plus the format, options,
  host platform, label and frame count. Incomplete pairs cannot be reused.
  Repeating the same command rewrites the TSV in list order. For a new
  timing session, change the directory or label.

#### Continuous input replays and slow stretches

Use `--from-boot` to measure every call to `retro_run` from the first
frame, including startup, menus and transitions. The usual warmup is
omitted. `--window 600` reports consecutive 600-frame blocks (about ten
seconds at 60 Hz). The final block includes every remaining frame. The
raw rows start at frame zero and contain one `frame_samples` column.
The audit recomputes the running audio offset from those counts.

For a recorded playthrough, put just one ROM path in `one.list`. Supply
one **little-endian unsigned 16-bit libretro joypad mask** for player one
per frame from power-on, in order. Bit N is button ID N. Supply zero
when no buttons are down, including before the first press. The harness
rejects missing or extra bytes. The capture identity includes the
recording's content digest. Keep the same cartridge revision, initial
state, region, input mappings, options and seed. Verify that the replay
reaches the intended levels on each core. Identical inputs can diverge.

```sh
n=36000
python3 scripts/sweep-frame-pacing.py target/release/libblastcore.so \
  local-media/gpgx_ref.so one.list target/session --from-boot \
  --frames "$n" --pad-trace player1.pad --window 600 --require-ahead \
  >target/session.tsv
FMT=rgb565 PAD_TRACE=player1.pad BASE=649adbb \
  bash scripts/check-exact.sh one.list "$n"
```

For a paddle or Sports Pad, add `--axis-trace player1.xy` and set
`AXIS_TRACE=player1.xy` for the hash comparison. Each frame takes four
bytes, signed little-endian 16-bit left-stick X followed by Y. Zero is
center. The axis file can accompany the button file or run with the
built-in button script. Compare with a centered run to confirm that
the selected peripheral actually responds. A joypad recording alone
does not cover analog movement.

For a repeatable **scripted** workload, build `target/core_hash` and
run `target/core_hash --write-pad "$(head -n 1 one.list)" 36000 >script.pad`.
Use `script.pad` in both commands above. This exports the standard
menu and changing direction/button script using the extension and
`CONTROLS`/`SEED`. It cannot demonstrate level completion. Omit
`--pad-trace` to use the benchmark's built-in controls instead.
The same replay options work with `--adb`. Use a fresh output directory
for each recording or change `--label` to retest under another condition.

For each of `wall` and `cpu`, `windows` counts all blocks, `wins_both`
counts those won in each library order and `combined_wins` counts those
won by total time across the two orders. `min_pct` is the lowest combined
FPS gain, calculated as 100 × (reference time / candidate time − 1).
`worst_start` is the zero-based frame where that block begins. With
`--window`, `--require-ahead` also requires a strict elapsed win in both
orders in **every block**. Re-audit saved rows with another window size
using `--resume`. Core callback counts cannot measure speaker latency,
display latency or thermal throttling on a different device.

#### Paired measurements on an Android device

Use an authorized test device with a recent ADB client. Choose its serial
from `adb devices` and a CPU the shell is allowed to use. On a phone with
different core types, check the maximum frequencies and CPU topology
before selecting a low-power core. A pinned run measures that CPU. Repeat
without `--android-cpu` to include the Android scheduler.

```sh
bash scripts/check-mobile.sh android
abi=arm64-v8a
python3 scripts/sweep-frame-pacing.py \
  "target/mobile/android/$abi/libblastcore_libretro_android.so" \
  "local-media/android/$abi/gpgx.so" roms.list target/device-pairs \
  --bench "target/mobile/bench/$abi/core_bench" \
  --adb "$ANDROID_SERIAL" --android-cpu 0 --frames 12000 \
  --label cold-run-1 --require-ahead --resume >target/device-pairs.tsv
```

Supply a separately built Android libretro reference of the same ABI
at the path above. The NDK check builds the benchmark outside the library
directory. The benchmark runs as the ADB shell user and installs no app.
Use only cartridges you can copy to that device. ADB verifies each file
with `sha256sum` and transfers one cartridge at a time to a fresh private
directory under `/data/local/tmp`. The runner removes the files on exit.
A disconnect or forced termination may leave that directory behind.

The host retains both timing and sample traces. The cache key also
includes the model, primary ABI, OS fingerprint, a digest of the device
serial and the requested CPU. Use a fresh label when the thermal state,
power mode or test conditions change. Run long enough to measure throttling.
These core timings exclude the app's display queue, speaker latency and
power use. Check those separately in the signed app.

### Threaded player audio after changing playback

Use a UTF-8 list with one local game path per line. Paths are relative to
the working directory. An optional second argument names the system
directory for firmware. The probe writes no save data.

```sh
printf '%s\n' tests/roms/genesis_tones.bin >target/player.list
cargo +stable run --locked --offline --release --features player \
  --example player_audio -- target/player.list >target/player.tsv
```

The probe looks for a six-frame clip with sound every 120 frames from
frame 360 to 1,560. If none is audible, it scans the first 3,600 frames
in three-frame blocks, first with held buttons and then, if still silent,
with short taps after boot. The TSV records the chosen frame and clip length. A zero `nonzero_pairs` count means
the clip was silent and cannot establish whether old sound leaked.

At 44.1 and 48 kHz the probe stops the emulation thread on a frame
boundary and checks a state load, reset, device stop and restart, and
return from fast-forward. Each must yield 300 ms of silence while the
thread is stopped. Replaying the saved clip must then reproduce the
reference PCM at that rate exactly. A stale sample or replay mismatch
fails the run. This checks the player queue and resampler. Device
buffers and display timing still require an app running on the device.

### Paired timing on an Android test device

Build the optional harness for the phone's ABI. This example uses Linux,
NDK API 24 and arm64-v8a. For a 32-bit ARM device use
`armv7a-linux-androideabi24-clang` and the `armeabi-v7a` libraries.

```sh
bash scripts/check-mobile.sh android
"$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang" \
  -std=gnu11 -O2 -Wall -Wextra tests/core_bench.c -ldl -o target/core_bench_android
```

On a dedicated test device, put the harness, the two matching-ABI test
libraries and a permitted local test cartridge in a private test directory
under `/data/local/tmp`. For example, with the files named as below, run
from that directory in an ADB shell. The candidate comes from
`target/mobile/android/arm64-v8a/libblastcore_libretro_android.so`. Keep
the test loader, reference core and test content outside app packages.

```sh
DETAIL=1 PAIR=./candidate.so ./core_bench_android ./reference.so ./test.gg 3000
DETAIL=1 PAIR=./reference.so ./core_bench_android ./candidate.so ./test.gg 3000
```

Compare the mean, median, p95 and p99 per core in milliseconds. Repeat in
both orders after the device warms up. Record the device, ABI, OS, thermal
status, core commits, options and pixel format. Use `CPU_TIME=1` for a
separate CPU comparison. A wall-time pass includes scheduling delays.
For Sega CD provide the cue sheet, its tracks and the region's BIOS in
the working directory. Confirm the same gameplay scene on both cores.
Check frame pacing, audio underruns and power in the signed app separately.

### Counting ARM instructions (`scripts/arm-count.sh`)

The low-end phones and TV boxes RetroPal targets have in-order ARM cores,
whose frame time follows the instruction count more closely than an x86
host's does: a loop that the compiler vectorizes with NEON can save a quarter
of an ARM frame and nothing measurable on x86. `scripts/arm-count.sh` builds
the core as RetroPal does for Android (`aarch64-linux-android`, or
`armv7-linux-androideabi` with `ARCH=a32`), links it statically into
`tests/arm_count.c` with the NDK's clang, and runs it under qemu-user. It
plays `warm` frames (default 3000) of `core_bench`'s controller script, saves a
state, then counts every instruction of the next `frames` frames (default
30) from that state, the core and the C library alike, from qemu's `in_asm`
and `exec` logs (`tests/tb_count.c`). `BASE` measures another revision too,
built once from a clean export, and prints the change. Counting takes about a
second per frame. Linux only; it needs `qemu-user`, the NDK (`NDK`, else
`ANDROID_NDK_HOME` or `ANDROID_NDK_ROOT`) and the Rust Android targets.

```sh
sudo apt-get install qemu-user
NDK=~/Android/Sdk/ndk/<version> BASE=HEAD~1 bash scripts/arm-count.sh rom.gg 300 20
ARCH=a32 NDK=~/Android/Sdk/ndk/<version> bash scripts/arm-count.sh rom.bin
SETTLE=12 BASE=HEAD~1 bash scripts/arm-count.sh rom.gg 1200 36
```

`SETTLE` defaults to zero. The last example restores the state at frame
1200, runs 12 uncounted frames with continuing input to refill derived
caches, then measures frames 1212–1247. Measure both immediate and warmed
windows when changing how save states rebuild the renderer.

Use `FROM_BOOT=1 SETTLE=2 bash scripts/arm-count.sh rom.gg 10 3` to
measure frames 12–14 after an uninterrupted boot. This skips both
serialization and restore for each build. Only the measured window
contributes to the total, although tracing also processes the warmup,
so start with a short run. This is useful when a save state changes
audio timing or omits a hardware register.

To verify that an ARM build reproduces a host build after loading the same
state, compile `tests/arm_count.c` separately with `-DHASH_AV`. This replaces
the counters with one line per frame containing the number of video frames,
stereo sample pairs, a hash of dimensions and visible pixels, and a hash of
both audio channels. Both builds require one valid picture in the requested
format and at least one stereo sample pair per frame, including warmup and
settling. They exit with status 3 on missing or malformed output. The normal
build counts callbacks without hashing their contents. Use the same harness
revision for both measurements because the checks run inside the window.
For example, with the host and Android static libraries built as in
`scripts/arm-count.sh` and `cc_arm` set to the NDK's ARM64 clang driver,
run the following from the repository root.

```sh
dir=target/arm-count
cc -O2 -DHASH_AV tests/arm_count.c "$dir/target/release/libblastcore.a" \
  -lm -ldl -lpthread -o "$dir/hash-host"
"$cc_arm" -O2 -DHASH_AV -static tests/arm_count.c \
  "$dir/target/aarch64-linux-android/release/libblastcore.a" \
  -lm -ldl -Wl,--allow-multiple-definition -o "$dir/hash-arm"
run=$(mktemp -d "$dir/av.XXXXXX")
"$dir/hash-host" "$rom" 1200 "$run/state"
"$dir/hash-host" "$rom" 1200 "$run/state" 12 12 > "$run/host"
qemu-aarch64 "$dir/hash-arm" "$rom" 1200 "$run/state" 12 12 > "$run/arm"
test "$(wc -l < "$run/host")" -eq 12 && cmp "$run/host" "$run/arm"
```

The first invocation creates a new state. The other two restore it, settle
for 12 frames and hash frames 1212–1223. Use `export FMT=rgb565` before
the three runs to check the 16-bit path. For comparisons between cores,
record the format each core actually supplies. GPGX's libretro build uses
a 16-bit renderer even when the frontend requests XRGB8888.

Pass `-` in place of a state path to run the hash harness from boot.
For example, compare continuous output with restored output for the
same executable and video format before using a snapshot for timing.

```sh
"$dir/hash-host" "$rom" 1200 - 12 12 > "$run/boot"
cmp "$run/host" "$run/boot"
```

### Checking the response to Start

Use the host executable above to measure a game's response to a button
press. The script creates the state if missing. Reuse a state only with
the same ROM, warmup length and compatible builds. To check a second
build, link another copy of the same harness to its library.

```sh
FMT=rgb565 python3 scripts/check-response.py "$dir/hash-host" "$rom" "$run/state"
FMT=rgb565 python3 scripts/check-response.py "$dir/hash-host" "$rom" "$run/state" \
  --compare "$dir/hash-previous" --warm 1200 --settle 12 --frames 90
```

Both runs normally restore the same state and settle with the normal
controls. Pass `-` for the state to replay both branches from boot
instead. Rebuild all probe executables with the current harness first.
One replay releases Start throughout the measured window. The other
holds it for the first five frames. Other inputs stay identical. Frame
zero is the first measured frame. The script reports the first different
picture and the first different stereo sample pair, placing that pair in
the unpressed replay's frame. It compares the shared length of the
continuous audio streams because a sample can move across a callback
boundary without changing the sound. The peak absolute and final signed
differences in cumulative sample counts (released minus pressed) are
reported separately. An empty field means no change was detected.

With `--compare`, any change between builds in a picture hash, a stereo
sample or a per-frame sample count for the same inputs fails the check.
A difference in response times between picture and sound within one
game can be intentional. Try several scenes and use `AV_SYNC=1` with
`core_bench` for long-run clock drift. Display and speaker latency need
measurement on a device.

### Host instruction counts

`ARCH=host` counts this host's instructions instead, with a native build
under callgrind (`valgrind`, a few frames a second), which suits a check of
every game after a speed-up: an exact change makes none of them slower. Runs
for several ROMs may go in parallel:

```sh
ls test-media/md/* | tr '\n' '\0' |
  ARCH=host BASE=HEAD~1 xargs -0 -I{} -P4 bash scripts/arm-count.sh {} 3000 300
```

An instruction count is not a frame time: it does not weigh cache misses,
branch mispredictions or the cost of each instruction, so confirm a large
change on a device. The count is exact for a given build, so it compares
builds without the noise of host timing.

## Typical workflow

1. Sweep, then pick the ROM whose first differing frame is earliest, in RAM
   first, then video, then audio. A sweep of a parity build (below) leaves
   out the differences already explained. A RAM divergence soon after an input change
   points to input or timing; a video-only difference points to the VDP; an
   audio-only one points to the sound chips or the mixer.
2. Dump that frame (`DUMP`), write the audio (`WAV_DIR`), or trace it
   (`SMS_ZTRACE` plus the GPGX hook).
3. Fix the first divergence and add a unit test in `src/<system>/tests.rs`.
   Rerun the sweep with `BASE=<previous tag>` to catch regressions, then
   record the numbers in `ROADMAP.md`.

## Deliberate differences from GPGX (`51348f6`)

Where the real Sega hardware and GPGX `51348f6` disagree and the cause is a
documented omission or bug in GPGX, Blastcore keeps the hardware behaviour and
records the case here so sweeps do not treat it as a regression:

| Behaviour | Affected ROMs | Evidence in GPGX `51348f6` vs hardware | Regression test |
| --- | --- | --- | --- |
| 68000 Trace exception (SR bit 15) | `md/scorpionilluminati.bin` | ROM executes `ORI #$8000, SR` at `$03E4`; GPGX compiles Musashi with `M68K_EMULATE_TRACE OPT_OFF` (`m68kconf.h:56`). Real 68000 takes a vector-9 trace trap. | `cpu::m68000::tests::trace_clears_stop_takes_34_cycles_and_is_suppressed_by_aborted_traps` |
| Z80 `R` increment on INT/NMI acknowledge | 12 SMS `LD A, R` RNG titles (`cix`, `2048sanqui`, `bocksbirthday2003`, `racerrebooted`, `versus`, `picross`, `cye`, `waimanu`, `bocksbirthday2011ii`, `astroswab`, `blockquest`, `smschip8`) and `Missile Defense 3-D` | Real Z80 increments `R` on every M1 cycle including INT/NMI acknowledge; GPGX's MAME Z80 (`z80.c:3235, 3463`) omits `R++`, leaving `LD A, R` off by 1 per interrupt (verified on `cix.sms` frame 15 RAM `$000F`: `0B` vs `0A`). | `cpu::z80::tests::z80_im1_interrupt_waits_one_instruction_after_ei` |
| SMS ROM mirroring for non-power-of-two sizes | `sms/io.sms` (38,937 bytes) | GPGX `sms_cart.c:1094` computes `i % (slot.pages - 0x20)` instead of `(i - 0x20) % (slot.pages - 0x20)`, mis-mapping `$8000-$BFFF` (`37 % 7 = 2` instead of `5`) and crashing `io.sms` before clearing `$C000`. | `sms::tests::roms_without_a_mapper_mirror_like_gpgx` |
| SMS 224-line mode switch in the same frame | `sms/gemitas.sms` | ROM writes `R0=$06` and `R1=$30` in frame 7; GPGX `libretro/libretro.c:3965` assigns `bitmap.viewport.changed = 9` instead of `|= 9`, clearing bit 1 and breaking the 224-line viewport switch. | `sms::tests::mode4_height_fine_hscroll_scol_and_hblank_redraws` |
| YM2612 frame-boundary sample slip | Mega Drive FM audio-only titles (`Animaniacs (E)`, `Batman & Robin`, `Maou Renjishi`, `Lemmings (E)`, `Fatal Labyrinth`, etc.) | GPGX `core/sound/sound.c:477-520`: late-frame YM2612 accesses push `fm_cycles_start` past `frame_cycles`, and `sound_update()` discards the extra `fm_buffer[N]` sample and resets `fm_cycles_start = 0`, slipping 1 FM sample (~1,008 MCLK) every ~14 NTSC / ~28 PAL frames. With its die-read core, GPGX slips by single cycles of the chip (42 MCLK). Blastcore runs `SoundClock` continuously without dropping boundary samples. | `genesis::tests::sound_chips_run_to_each_access` |
| Z80 `INI`/`IND`/`INIR`/`INDR` +4 T-state double-count | `King's Quest - Quest for the Crown (USA).sms` (`ram@240` on Button 2) | Real Z80 takes 16 T-states for `INI`/`IND` and 21/16 for repeating/final `INIR`/`INDR`. GPGX `core/z80/z80.c:281,356,1279,1342` sets `cc_ed[0xa2/0xaa/0xb2/0xba]` to `16*15` MCLK and also adds `CC(ex, 0xa2/0xaa)` (`+4*15`), charging 20/25 T-states. | `cpu::z80::tests::z80_zex` (`zexall` 67/67) |
| 68000 odd-PC address error | `Translations/Prince of Persia (U) [T+Rus].bin` (at `$057E4B`), `Star Control (U) (REV 03) [a2][x].bin`, `Pretty Girl Mahjongg (Chinese).bin`, `Jantei Monogatari (J) [a1].bin`, `NHL 95 Elitserien (E) [c][!].bin` | Real 68000 traps vector 3 (Address Error) on an odd instruction fetch. GPGX `core/m68k/m68kconf.h:73` compiles Musashi with `M68K_CHECK_PC_ADDRESS_ERROR OPT_OFF` and continues executing at an odd PC. | `tests::misaligned_and_unmapped_fetches_do_not_advance_pc` |
| Level-2 EXT IRQ ack preserves pending H-INT | `Lethal Enforcers II - Gun Fighters (UJ) [!].bin` (`ram@803` when sweeping gun aim hits line 204) | On real VDP hardware, acknowledging a level-2 external (light-gun) interrupt clears only EXT and leaves a pending H-INT latched. GPGX `core/vdp_ctrl.c:1531-1569` (`vdp_68k_irq_ack(int int_level)`) ignores `int_level`, so a level-2 ack falls into its `else` branch and clears `hint_pending = 0`, dropping the next frame's line-261 H-INT. | `genesis::tests::level2_ext_ack_preserves_pending_hint` |
| Master System line interrupt raised on a line boundary, cancelled by a status read in the next instruction | `sms/porkpolis.sms` (`ram@24`: a return address on the stack at `$DFEE`) | When the line counter underflows with the Z80 exactly on the line boundary, GPGX `core/system.c:1204-1208` and `:1404-1408` (`system_frame_sms`) runs one more instruction (`z80_run(Z80.cycles + 1)`), then sets `Z80.irq_state = ASSERT_LINE` whatever that instruction did. If it read the status port, `vdp_z80_ctrl_r` (`core/vdp_ctrl.c:1438-1441`) has just cleared `hint_pending` and the IRQ, so GPGX takes an interrupt with none pending: Pork Polis's handler starts with `IN A,($BF)` on the boundary of line 182 and runs a second time after its `EI; RETI`. On the hardware the read, in that instruction's I/O cycle, clears the pending interrupt before the Z80 samples its interrupt input on the last cycle. | `sms::tests::a_status_read_on_the_line_boundary_cancels_the_line_interrupt` |
| 68000 address error: bits 15-5 of the stacked status word, and the exception's time | `md/pingouinbleu.bin` (`ram@1181`) and `md/returntogenesis.bin` (`ram@5415`). Under the scripted controls both crash into an "ADDRESS ERROR !" screen in both cores, at the same PC, and print the status word as `FUNC` (Pingouin Bleu: `$D075` here, `$0015` in GPGX) | The SingleStepTests/m68000 vectors, generated with MAME's microcoded 68000, stack the opcode's bits 15-5 above R/W, I/N and the function code (`$5655` for `ADDQ.W #3,(A0)`, `$5650`, at an odd address), and take 58 to 80 cycles: the instruction's cycles up to the access that faults, then the exception. GPGX `core/m68k/m68kcpu.h:1240-1252` (`m68ki_stack_frame_buserr`) leaves those bits clear. Its `:1380` charges 50 cycles less the instruction's table time ("undo the instruction's cycles"), but the `longjmp` out of the instruction already skipped that charge (`core/m68k/m68kcpu.c:311`), so an address error costs less than 50. Blastcore adds 50 to the cycles the instruction has used. Both cores stack all 32 bits of the access address. | `cpu::m68000::tests::an_address_error_stacks_the_whole_address_and_the_opcode_bits`; the double fault in `rejects_68020_only_cmpi_tst_checks_chk_movem_and_double_fault`, plus [four exception probes](#68000-address-errors) |
| 68000 `CHK` trap time for a negative Dn | None in the homebrew set | In the SingleStepTests/m68000 vectors (MAME's microcoded 68000) a trap takes 38 cycles plus the operand's when Dn is above the bound, or when Dn is negative and the bound less Dn overflows 16 bits, and 40 plus the operand's for any other negative Dn; all 1,523 `CHK` cases fit. GPGX `core/m68k/m68kops.h:5594-5599` (`m68k_op_chk_16_d` and the other modes) adds 2 cycles to its 38 (`core/m68k/m68kcpu.h:598`, vector 6) for every negative Dn, so it takes 40 for a negative Dn above a negative bound and where the subtraction overflows. | `cpu::m68000::tests::a_chk_trap_takes_38_or_40_cycles_by_how_it_compared` |
| YM2413 sound | All 47 games of the commercial set that play FM music | GPGX's default core (`ym2413_core=mame`) approximates the envelopes, the rhythm section and the DAC. Its `nuked` core, read from the die, is the reference here ([above](#ym2413-against-the-die-read-core)). | `chips::ym2413::tests::random_writes_sound_like_the_die_read_chip` |
| YM2413 register writes that the next address overtakes | `Shinobi (USA) (Rev-A).sms` (`audio@2399`) and other games with its sound driver | A channel takes up `$10-$38` once per sample, in the turn of its number, so a new address that comes first cancels the value. Yamaha asks for 84 clocks between writes. Shinobi's key-off loop leaves 72, and in GPGX's Nuked core a key-off then gets lost now and again, leaving its note to sound for about a second. The default core keeps every write, and so does Blastcore. Whether a console loses them depends on how the Z80 and the chip line up to the clock, for which there is no evidence yet. | `chips::ym2413::tests::a_write_reaches_each_operator_in_its_turn` |
| YM2413 frame-boundary slip | `Galaxy Force (USA).sms`, `After Burner (USA).sms`, `Aztec Adventure (USA).sms` | As with the YM2612 above: when the last instruction of a frame writes to the chip past the frame's end, GPGX's `sound_update` (`core/sound/sound.c:513-520`) drops what the chip already ran, so the chip is 2 or 3 operators ahead from then on. | `sms::tests::the_fm_chip_keeps_time_across_frames` |
| FM mute at the time of its write | `Space Harrier 3-D (USA).sms` (`audio@1403`) | Neither YM2413 core of GPGX runs the chip up to a write of the audio control port (`core/sound/sound.c:170-177`, `:278`), so switching FM off or on takes effect from the last FM write: 0.6 of a frame early here. | `sms::tests::an_fm_mute_spares_the_sound_before_it` |
| No DC step when FM is switched on | 40 of the 47 FM games, 1–9 frames each | GPGX's Nuked path sums the DAC with its idle level (`core/sound/sound.c:246-253`), so switching FM on moves the output by 576, a click that the high-pass filter then drains. Blastcore counts from the idle level. | `chips::ym2413::tests::random_writes_sound_like_the_die_read_chip` |
| PSG levels change at the write | `Blade Eagle 3-D (USA).sms` (436 frames from 74), `Double Hawk`, `Dynamite Dux`, `Rambo III`, `Captain Silver`, `Bomber Raid` (1–5 frames each) | GPGX moves a volume, noise or Game Gear stereo write to the chip's next 16-clock tick (`core/sound/psg.c:311-429`), so a short pulse comes out up to a tick longer or shorter, or not at all. | `sms::tests::a_psg_level_sounds_from_the_clock_of_its_write` |
| SG-1000 II cartridges use the discrete PSG | `Q-bert (Japan) (OM).sg` (`audio@418`) | GPGX picks the SN76489AN only for `SYSTEM_SG` (`core/sound/sound.c:366`), and its database marks this Othello Multivision cartridge `SYSTEM_SGII`, so it gets the Sega VDP's PSG with another noise register. The Multivision is a licensed SG-1000 with a TMS9918-family VDP, which has no PSG inside. That its separate chip is an SN76489AN is inferred, not checked on a board. | `sms::tests::every_sg1000_console_has_the_discrete_psg` |
| YM2612 sound and status | Most Mega Drive games, against GPGX's default core | That core approximates the chip. Two of its faults: a CSM key-on blocks the keys of every channel (`core/sound/ym2612.c:644`, `:679`; `Bonkers (JUE) [!].bin`), and vibrato in channel 3's special mode detunes all four operators by the channel's key code (`:1490-1495`; `Aladdin`, `Vectorman 2`, `X-Men 2`, `Spot Goes to Hollywood`, `Troy Aikman NFL Football`). It also takes up registers, and changes the busy and timer flags, at other clocks, which reaches the RAM of games that wait for them. Its `nuked` core, read from the die, is the reference here ([above](#ym2612-against-the-die-read-core)). | `chips::ym2612::tests::random_accesses_sound_like_the_die_read_chip`, `a_csm_key_on_blocks_only_channel_3s_keys`, `vibrato_keeps_each_channel_3_operators_own_detune` |
| The YM2612's DAC in all slots (`$2C` bit 5) | `Combat Cars` (2 dumps), `Universal Solder (U) [!].bin` | Their sound drivers set this test bit while the game is paused, which silences FM. GPGX's default core ignores the register, so held notes drone on through the pause. Its die-read core has the bit, and people who tried it on consoles report the same: [register `$2C`](https://gendev.spritesmind.net/forum/viewtopic.php?p=15103), [YM2612 documentation](https://gendev.spritesmind.net/forum/viewtopic.php?p=34253). One of them found that channel 5's panning has no effect in this mode; here it has, as in the die-read core. | `chips::ym2612::tests::a_test_bit_gives_the_dac_every_slot` |
| Steps too large for the output | The same three dumps, at the pause (22 and 28 frames in 10,000 for the two games) | The DAC in all slots is 24 times as loud, so switching it moves the level by more than 16 bits. GPGX's renderer then overflows its 32-bit sums (`core/sound/blip_buf.c:72`, `:518`, `:571`), and its high-pass filter follows the clipped output (`:399-404`). Blastcore's follows the whole step. With both corrected in a local GPGX build, Combat Cars and Universal Soldier match in every frame. | None: the unit test above covers the chip alone |
| Samples of the YM2612 after its reset | `Battletech (U) [!]`, `Chinese Chess (Unl)`, `Fire Mustang (J) [c][!]`, `Madden NFL 97 (F) [!]`, `Ottifants, The (G) (Beta)`, `Tecmo Super Hockey (U) [!]` (2 to 15 frames each); homebrew `projectmd` (76 frames) and `tgunii` (22) | With the die-read core only. GPGX adds up 24 cycles for a sample, and `YM3438_Reset` (`core/sound/sound.c:208-215`) restarts the chip but not that count, so from then on each sum mixes two samples. With the count restarted in a local GPGX build, all eight match in every frame. | `chips::ym2612::tests::reset_plays_what_has_ended_and_clears_the_rest` |
| Bytes written to even mapper addresses | `Premier Manager (E) [!].bin`, `Hybrid Front, The (J) [a1].bin` (`audio@369`) | The mapper's registers sit on D0–D7, the half of the bus that a byte written to an even address does not strobe. GPGX passes the byte on whatever its address (`core/mem68k.c:967-971`, `core/cart_hw/md_cart.c:2287-2311`). Premier Manager writes 0 to `$A130F0` before it uses its backup RAM and `$FF` after, so GPGX hides the RAM just when the game wants it. | `genesis::tests::a_byte_written_to_an_even_mapper_address_does_not_switch_backup_ram` |
| 64 KiB pages selected by writes to `$A13000-$A1305F` | `Olympic Gold - Barcelona 92 (U) [a1][c][!].bin` (`ram@1281`), `Sega Channel (JUE).bin` (`ram@10`) | GPGX gives every cartridge that its database does not know the mapper of multi-game cartridges (`core/cart_hw/md_cart.c:2290-2298`), and maps any page. These two have no such mapper, and in GPGX they go on in the middle of other data. Blastcore maps a page only if it starts with a reset vector into the ROM. | `genesis::tests::the_multi_game_mapper_switches_only_to_a_page_with_a_reset_vector` |
| 68000 address error in or after an exception handler | `FELIZ 2005!.bin` (`video@381`), `Dr. Robotnik's Mean Bean Machine (J) [x].bin` (`ram@1325`) | A 68000 halts if a second address error strikes while it still processes the first, before the handler's first instruction (M68000 User's Manual, 5.4.4 and 6.3.10). The status word's I/N bit likewise marks accesses of exception processing, not of the handler's instructions (6.3.9.1). GPGX remembers both until the next `RTE` (`core/m68k/m68kcpu.h:1345`, `:1366-1372`). FELIZ 2005! restarts from its handler without one and stays halted there after its second error. | `cpu::m68000::tests::a_second_address_error_without_an_rte_between_is_taken`, `an_address_error_in_a_handler_is_an_instructions` |
| Game Gear games converted to the Master System | The eight `GG2SMS` conversions in `gg/Hacks` (Berlin no Kabe, Frogger, Pac-Man, Pop Breaker, Power Strike II) | Their palettes hold Master System colours, and they read Start through the Pause button's NMI. GPGX's database does not list them, so it runs them as Game Gear cartridges: wrong colours, no Start, and a blank screen in Pop Breaker. Blastcore runs them in the Game Gear's own Master System mode. | `sms::carts::tests::cartridges_gpgx_does_not_know` |
| A cartridge that sets the Sega mapper's bank shift by accident | `Shining Force Gaiden - Final Conflict (J) [T+Eng29Nov2005_SFC].gg` | The translation writes `$06` to `$FFFC`, whose bits 0-1 shift the page numbers, and goes on in the wrong pages. GPGX's database already leaves the shift out for another build of the same translation (CRC `23BAC434`). No other ROM of the commercial set turns the shift on. | `sms::carts::tests::cartridges_gpgx_does_not_know` |
| Z80 IX at power-on, for one cartridge | The same translation | Only AF and SP have a known value at power-on, `$FFFF`; the other registers hold anything, and Sean Young's *The Undocumented Z80 Documented* (section 2.4) advises `$FFFF` for them too. GPGX clears them (`core/z80/z80.c:3386-3388`), and so does Blastcore for every other cartridge: most games push IX before they load it, so another value would only make their stacks differ. This loader returns to an address made of A and F, whose code gives control back only if IX is high. | `sms::tests::a_loader_that_needs_a_high_ix_gets_it_at_power_on` |
| VDP registers above 10 before register 1 is first written | In `md/Homebrew`: `Flavio's DMA Test`, `GYM Player` and `Raster Effects Test`, `Joystick Test Program`, `Sample Program - Indian Picture`, `Hentai Collection 1`; and `FMLITE.BIN` | Mode 4 ignores these registers, but the boot ROM of most consoles starts a program in mode 5, so one that writes them first is heard. GPGX starts in mode 4 unless its boot ROM option is on (`core/vdp_ctrl.c:462-470`, `:1586`), and shows nothing or stripes. The DMA test prints what a Genesis does, and Blastcore does the same. The rest of the boot ROM's settings are left out, as they would move the first VBlank of hundreds of games. | `genesis::tests::registers_above_10_are_open_until_register_1_is_written` |
| 6-button pad: when it forgets the pulses of TH | `Joystick Test Program (PD).bin`; `Samurai Shodown (U) [!].bin` (one frame of RAM) | The pad forgets them a time after the first one: 1.6 to 1.8 ms, measured by Ein Terakawa (*Interface Protocol of SEGA MegaDrive's 6-Button-Controller*). GPGX counts 27 line ends, and starts again at every pulse (`core/input_hw/gamepad.c:195-201`), so a program that reads the pad without a pause gets other buttons. Blastcore's pads take 1.73 ms, at any point of a line. The test program prints what it read on a Genesis, and its three screens now agree. | `genesis::io::tests::six_button_count_ends_a_time_after_its_first_pulse`, `six_button_mark_lasts_as_long_as_on_a_console` |
| Pad of a cartridge without a header | `Zany Golf (U) (REV 00) [c][!].bin` | GPGX connects a 6-button pad if the header's I/O field has a `6` (`core/loadrom.c:290-296`, `core/input_hw/input.c:85`). This cartridge has program code there, and reads the pad as one with three buttons, so X, Y, Z and Mode come out as directions. Blastcore looks only in a header that names SEGA. | `genesis::tests::only_a_header_asks_for_a_six_button_pad` |
| Region field, or console version, of known dumps | 12 dumps: `Monster World IV (J) [Pal]` and its translations `[T+Eng1.02]` and `[T-Eng_partial]`, `Sonic 2 Delta II v0.8` and `v0.9`, `Shinobi 3 (U) [T+Por]`, `Demolition Man (Beta)`, `blades_of_vengeance`, `chaos_engine`, `fifa_97`, `pebble_beach_golf`, `smurfs` | Each refuses, or crashes on, the console that its header asks for, mostly because the field's first letter was changed to `U`. Blastcore restores the field, and gives `Demolition Man (Beta)` a console of version 1. GPGX has such a list (`core/loadrom.c`, `get_region`) without these. | `genesis::tests::altered_region_fields_are_restored` |
| Checksum of hacks, translations and bad dumps | 20 dumps of the test set, such as `Contra - Hard Corps (U) [T+Rus]`, `Streets of Rage 2 (U) [T+Rus]` and `Thunder Force III (U)`, and any other hack like them | The game adds up its ROM and stops because the header still has an old sum. That happens on a console and in GPGX too. If the sum is wrong and the program refers to it, Blastcore runs the program unseen at load, for 7 to 20 seconds of its time. If it stops there and runs on with the right sum, the header gets that ([below](#hacks-with-a-stale-checksum)). | `genesis::tests::a_stale_checksum_is_corrected_only_if_the_program_stops_for_it` |
| The RAM of an Action Replay | `Pro Action Replay.bin`, `Pro Action Replay 2 V2.1.bin` | The device's own program keeps its stack and variables in RAM at `$420000` or `$600000`, on the cartridge. GPGX leaves writes there without a handler, and crashes. Blastcore puts 64 KiB there for a ROM whose first stack pointer lies in `$00400000-$007FFFFF`, and both menus work. No other ROM of the set has one there: seven come close, but with a top byte of `$44` or `$4E`. The codes that they patch into a game on top are not emulated. | `genesis::tests::an_action_replay_has_ram_of_its_own` |

### Parity builds (`gpgx-parity`)

The `gpgx-parity` Cargo feature makes a diagnostic build reproduce GPGX
behaviours that Blastcore deliberately does not share, so that a sweep shows
only the divergences nobody has explained yet. Never ship a core built with
it. Compare it with GPGX's die-read FM chips, as the sweeps do by default:
since 2026-12-26 it no longer has the faults of GPGX's default YM2612.
Sweep with it by passing the library as `sweep-gpgx.sh`'s fourth argument:

```sh
cargo build --release --offline --features libretro,gpgx-parity --lib --target-dir target/parity
cp target/parity/release/libblastcore.so target/sweep_par.so
bash scripts/sweep-gpgx.sh local-media/roms 10000 par target/sweep_par.so
```

| GPGX behaviour the feature reproduces | Code |
| --- | --- |
| Master System Mode 4 uses sprite table order for the first collision and excludes the last four active sprites from SMS1 horizontal zoom. The normal build uses the first collision along the scanline and zooms the first four slots on SMS1 and Mark III. | `src/sms/vdp.rs` (`mode4_line`). The synthetic tests cover sparse lists, zoom widths, collision timing and skipped frames. Hardware verification is open. |
| Z80: no `R` increment on interrupt or NMI acknowledge (table above) | `src/cpu/z80.rs` (`step_inner`) |
| Z80: `INI` and `IND` take 4 more T-states, after the read (table above) | `src/cpu/z80.rs` (`gpgx_extra`) |
| Master System: the IRQ line stays high after the instruction that follows a line interrupt raised on a line boundary, until a status read or an interrupt-enable change recomputes it (table above) | `src/sms/mod.rs` (`sticky`) |
| Master System: a 224-line mode change is dropped when register 0 also changed during the frame (`gemitas`, table above) | `src/sms/vdp.rs` (`gpgx_end_frame`) |
| Master System and SG-1000: later scans replace the TMS fifth-sprite index even while overflow is set, and a status read clears bit 1 of the number (GPGX's Mega Drive DMA check). The shipping core holds the first overflow index until the CPU reads status. | `src/sms/vdp.rs` (`tms_scan_index`, `read_status_inner`) |
| SG-1000: sprites collide where a sprite's box covers a pixel an earlier sprite shows, not where their 1 bits meet | `src/sms/vdp.rs` (`tms_line`) |
| 68000: divide by zero clears only C (the 68000 also clears V, sets Z and, for `DIVU`, copies bit 31 of the dividend into N); `DIVS` of `$80000000` by −1 gives a zero quotient instead of an overflow | `src/cpu/m68000.rs` |
| Mega Drive: Musashi checks for an interrupt right after an SR write with the level from before a VDP write inside that instruction | `src/genesis/mod.rs` (`writes_sr`) |
| Mega Drive: simultaneous VDP interrupt levels are ORed (2 and 4 make 6) instead of giving the higher | `src/genesis/mod.rs` (`irq_event`) |
| Mega Drive: the YM2612 frame-boundary slip (table above), in cycles of the chip as with GPGX's die-read core | `src/genesis/mod.rs` (`gpgx_slip`) |
| Mega Drive: sprite pixels off the screen edges collide with stale `linebuf[0]` markers (Madou Monogatari I) | `src/genesis/vdp.rs` (`gpgx_lb`) |
| Sega CD: the CD clocks per line are truncated to an integer (796 sub-CPU cycles on NTSC, 803.5 on PAL) | `src/scd/mod.rs` (`rate`) |
| 68000: an address error stacks a status word with bits 15-5 clear and takes 50 cycles less the instruction's table time (table above) | `src/cpu/m68000.rs` (`address_error`) |
| 68000: a `CHK` trap takes 40 cycles plus the operand's for every negative Dn, otherwise 38 (table above) | `src/cpu/m68000.rs` (`chk`) |
| YM2413: a value is lost if the next address comes before its channel takes it up (table above; GPGX's Nuked core only) | `src/chips/ym2413.rs` (`undo`) |
| Master System: the YM2413 frame-boundary slip (table above) | `src/sms/mod.rs` (`gpgx_slip`) |
| PSG levels change at the next tick (table above). The Mega Drive keeps the shipping timing: the other one changes none of the 36 games there that differ in audio alone. | `src/chips/psg.rs` (`held`) |
| SG-1000 II: the integrated PSG (table above) | `src/sms/mod.rs` (`gpgx_sg2`) |
| Master System and Game Gear: with a line interrupt due at the very start of a frame's first line, one instruction still sees the last frame's pads (`Super Smash T.V. (U) [!].gg`, `ram@6015`) | `src/sms/mod.rs` (`last_pads`) |
| Mega Drive: a byte written to an even mapper address reaches the mapper (table above) | `src/genesis/mod.rs` (`write8_full`) |
| 68000: an address error halts when another came since the last `RTE`, and is marked "not an instruction" in any handler (table above) | `src/cpu/m68000.rs` (`Musashi`) |
| Master System and Game Gear: only the cartridges of GPGX's own database get special treatment (table above) | `src/sms/carts.rs` (`MORE_CARTS`) |
| Mega Drive: mode 4 ignores registers above 10 from power-on (table above) | `src/genesis/vdp.rs` (`MODE_UNSET`) |
| 6-button pad: every pulse of TH starts the time again (table above) | `src/genesis/io.rs` (`count_rise`) |
| Mega Drive: the region field, the checksum and a `6` in the I/O field count as they are (table above) | `src/genesis/cart.rs` (`Cart::new`), `src/genesis/mod.rs` (`Genesis::new`, `Genesis::build`) |

The other entries in the table above (the trace exception, SMS ROM mirroring,
the odd-PC address error, the level-2 EXT acknowledge, the page mapper at
`$A13000`, the YM2413's DC step and late mute, GPGX's default YM2612, its count
of cycles after a YM2612 reset, and its renderer's limits) are not reproduced,
so ROMs that depend on them still differ in a parity build.

In the sweep of 2026-12-25 (`tset4p`, 10,000 frames of scripted play per ROM)
3,078 of the 3,154 ROMs of the commercial set match GPGX in every frame of
video, audio and work RAM. The other 76 have known reasons:

| ROMs | What differs | Reason |
| --- | --- | --- |
| 40 Master System games with FM music | Audio, in 1 to 11 frames each | GPGX's DC step and late mute (table above). With both corrected in a local GPGX build, all 40 match. |
| `Beavis and Butt-Head (Beta)`, `Bootloader`, `Command & Conquer (Beta)`, `Pro Action Replay`, `Pro Action Replay 2 V2.1`, `Sega Subor System Cartridge`, `SegaCD 68k BIOS (U)`, and in `Homebrew` `Fairlight Rip Intro 2`, `Magical Rip Intro 2` and `6`, `Pong Masters Intro 1`, `Scoopex Rip Intro 1` | No result | GPGX itself crashes. |
| `Prince of Persia (U) [T+Rus]`, `Star Control (U) (REV 03) [a2][x]`, `Pretty Girl Mahjongg (Chinese)`, `Jantei Monogatari (J) [a1]`, `NHL 95 Elitserien (E) [c][!]` | RAM first | GPGX runs on at an odd PC (table above). |
| `Olympic Gold - Barcelona 92 (U) [a1][c][!]`, `Sega Channel (JUE)` | RAM first | The page mapper at `$A13000` (table above). |
| 12 Mega CD BIOS images, run as cartridges | RAM; the video too in four | GPGX runs the main CPU a line ahead of the CD's and cuts polling loops short, so counters in such loops end up a few steps apart. |
| `Sonic the Hedgehog 2 - Ultimate Hack` `[a1]`, `[a2]`, `[a3]`, `[a7]` | Four bytes of RAM | Corrupt dumps, whose first instruction faults and whose handler returns to it. GPGX runs two more instructions after it halts the CPU. |
| `Thunder Force II (E)` | RAM from frame 420 | A bad dump that crashes in both cores. |

`tset4p` compared the Mega Drive with GPGX's default YM2612, whose two faults
the parity build then still copied. With the new `ym2612.rs` against the
die-read YM2612, **1,839 of the 2,293 Mega Drive ROMs** have run so far
(2026-12-26, 10,000 frames each; the other 454 were **not run**). Of those,
1,797 match in every frame. Of the 42 others, 35 are in the table above, and
the video and RAM of the other seven match:

| ROMs | What differs | Reason |
| --- | --- | --- |
| `Battletech (U) [!]`, `Chinese Chess (Unl)`, `Fire Mustang (J) [c][!]`, `Madden NFL 97 (F) [!]`, `Ottifants, The (G) (Beta)`, `Tecmo Super Hockey (U) [!]` | Audio, in 2 to 15 frames each | GPGX's count of cycles after a YM2612 reset (table of deliberate differences) |
| `Combat Cars (JUE) [!]`, and `Universal Solder (U) [!]` when run alone | Audio, in 22 and 28 frames | GPGX's renderer at the pause (same table) |

The first 1,644 of them ran before the DAC in all slots was added. Only
`Combat Cars` and `Universal Solder` use that, and both were run again.

### Auditing the 119 cartridge differences in 0.2.0-rc.1

This is a separate 200-game sample. The shipping comparison ran 10,000
frames per cartridge from power-on at `403c465` (same emulator source as
the tag). It used GPGX `51348f6`, the scripted controls with seed 1 and
both die-read FM chips. Only the differing cartridges needed a second
pass with `gpgx-parity`. A match requires identical video levels and work
RAM on every frame and audio inside the documented spectral and level
tolerances. A diagnostic match identifies a reference difference. It
does not certify the behavior of either emulator on a physical console.

| System | Games | Shipping matches | Rechecked | Matched on recheck | Remaining |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mega Drive | 50 | 18 | 32 | 32 | 0 |
| Master System | 50 | 16 | 34 | 24 | 10 audio only |
| Game Gear | 50 | 29 | 21 | 21 | 0 |
| SG-1000 | 50 | 18 | 32 | 32 | 0 |
| Total | 200 | 81 | 119 | 109 | 10 |

Isolated builds also replayed the same inputs with individual reference
behaviors enabled. Comparing `tests/core_hash.c` outputs exposed the following
effects even when a change was too small to cross the audio threshold.

- **Mega Drive.** Letting the YM2612 slip at the frame boundary changed
  audio and sometimes gameplay, including Comix Zone. Stale off-screen
  sprite markers affected work RAM in Alex Kidd, Phantasy Star IV and
  NFL 98. A synthetic Z80 DAC stream crossing NTSC and PAL frame ends
  checks the chip phase separately from the number of host samples.
- **8-bit systems.** Interrupt refresh counts and the extra four cycles of
  Z80 block input instructions can change random numbers, polling times and
  later play. Check `LD A,R` immediately inside both interrupt handlers,
  including the seven-bit wrap. Check INI, IND and both repeating forms.
  PSG tick rounding changes PCM even in games that pass the audio test.
  Sindbad Mystery also responds to TMS sprite collision rules. Removing
  only the sticky line interrupt from the diagnostic core changes memory
  at frame 1,209 in Game Gear OutRun and frame 1,031 in SMS Xenon 2.
- **Master System FM.** The ten residual cases total 29 audio frames.
  Nine start at the first FM enable and last three frames each. Megumi
  Rescue switches in frame 91 and differs for two frames starting at 92.
  Their video and RAM match for the full run in diagnostic mode. The
  following independent test isolates the reference's idle DAC step.

To repeat the comparison, use a separate clean checkout of `403c465` and
your own media. The second sweep may use just the differing games.

```sh
bash scripts/setup-local-media.sh gpgx
cargo +stable build --release --locked --offline --features libretro --lib
bash scripts/sweep-gpgx.sh "$ROMS" 10000 normal
cargo +stable build --release --locked --offline --features libretro,gpgx-parity --lib --target-dir target/parity
. scripts/env.sh
bash scripts/sweep-gpgx.sh "$ROMS" 10000 diagnostic "target/parity/release/libblastcore.$DYLIB"
```

The idle FM test writes no notes. It waits for the analysis window to fill,
then writes only the mixer control on frame 5. With the switch off both
cores stay silent. With the switch on, the reference measures −56.3, −50.4
and −57.7 dBFS on frames 5–7. Blastcore stays silent in both cases. The
second comparison therefore returns 1. Keep the normal audio thresholds.

```sh
python3 - <<'PY'
from pathlib import Path
for enabled in (0, 1):
    rom = bytearray(16384)
    rom[:14] = bytes.fromhex('f3 01 00 20 0b 78 b1 20 fb 3e 00 d3 f2 76')
    rom[10] = enabled
    Path(f'target/idle-{enabled}.sms').write_bytes(rom)
PY
for gate in 0 1; do
    OPTIONS='ym2413=enabled;ym2413_core=nuked' target/core_diff \
        "target/release/libblastcore.$DYLIB" "$GPGX_CORE" "target/idle-$gate.sms" 16
done
```

### Hacks with a stale checksum

Correcting every wrong checksum would repair 20 of the 772 Mega Drive dumps
that have one and break 27, whose test adds up another range or has been
reversed. So `src/genesis/checksum.rs` lets the program decide. It compares two
trials, one with each sum, and corrects the header only if the picture stops
changing (or everything does) with the old sum alone. The machine that plays
the game has not run by then, so saves, states and netplay see nothing of it.

Checked on the 2,293 Mega Drive files of the test set (2026-12-26):

- The rule corrects the 20 dumps that need it and no other file, in particular
  none of the 27.
- As a stand-in for hacks that are not in the set, each of the 1,466 clean
  games got a wrong sum. 461 were corrected. A run of 2,400 frames with a wrong
  sum found one more file that stops, the homebrew `FMLITE.BIN`. (Two builds of
  `Sonic 2 Delta II` stop as well, but only because their region is looked up by
  the sum.) A game that tests its sum later than that would be missed.
- A game with a right sum loads as before. For a wrong one the trials took 49 ms
  on average and 0.3 s at most on an Apple M4 Pro. Phones and TVs were **not
  measured**.

Five hacks of the set still show nothing, in GPGX as well, because the files are
damaged: four copies of `Sonic the Hedgehog 2 - Ultimate Hack` (`[a1]`, `[a2]`,
`[a3]`, `[a7]`), and `Prince of Persia (U) [T+Rus]`, in whose added code every
`$FF` has become `$00`.

### Choices that a console does not share

Blastcore follows GPGX in two places where a console does something else, as
the difference helps the player. (In a third, the checksums in the table above,
it helps where GPGX does not.)

- **240 lines at 60 Hz.** A Mega Drive set to 240 lines at 60 Hz never reaches
  its vertical sync, and the picture rolls. Both cores show a steady picture of
  240 lines (`genesis::tests::a_picture_has_240_lines_at_both_rates`).
- **New backup RAM is formatted.** A Sega CD leaves an empty backup RAM for its
  BIOS or a game to format. Both cores format it at power-on
  (`scd::tests::backup_ram_without_a_volume_is_formatted_at_power_on`).
