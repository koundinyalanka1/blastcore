# Blastcore

A dependency-free Rust emulator of the Sega Mega Drive/Genesis, Sega CD, Pico, Master System, Game Gear and SG-1000. Genesis Plus GX is a behavioral reference; this is an independent implementation, not a port. Start with the [milestone roadmap](ROADMAP.md); [docs/SETUP.md](docs/SETUP.md) sets up macOS or Linux, and [AGENTS.md](AGENTS.md) summarizes how to continue the work.

## Get the libretro core

Download a [GitHub release](https://github.com/koundinyalanka1/blastcore/releases)
and follow [the installation guide](packaging/INSTALL.md). Release candidates
include desktop RetroArch cores, Android libraries and an iOS XCFramework.
RetroPal builds from a pinned commit. See the [release notes](packaging/RELEASE.md)
for save compatibility and remaining qualification work.

**Status — playable release candidate.** `genesis::Genesis`
combines a 68000, Z80, VDP, YM2612, PSG, pads, SRAM, serial EEPROM, the SSF2
mapper, the J-Cart and Virtua Racing's SVP chip. The libretro
core outputs video, audio, input, SRAM and save states, and advertises
RetroAchievements support. rcheevos maps its memory like Genesis Plus GX and
awards an achievement offline. Commercial cartridge testing covers a limited sample. SG-1000, Master System and Game Gear (`src/sms/`) load by file
extension; Pico cartridges are detected from the header (pen on the RetroPad
pointer). Sega CD hardware (sub-CPU, gate array, PRG/word RAM, PCM) runs
from the user's BIOS (`bios_CD_U.bin`, `_E` or `_J` in the frontend system
directory, chosen by disc region) and reads data tracks from `.cue` or `.iso`
images, with CD-DA audio tracks and the graphics ASIC. Disc images are read a
sector at a time from their files rather than loaded whole, and libretro
frontends are asked to pass them by path. The libretro core also supports
[multi-disc playlists](#multi-disc-sega-cd-games). CHD is not supported.

Genesis ports take 6- or 3-button pads, the Mega Mouse, a Sega Team Player or
the EA 4-Way Play, a Sega Activator or an XE-1AP, and port B also takes a Menacer or Justifiers light gun,
selected as libretro port devices. Master System ports also take the Paddle
Control, Sports Pad, Light Phaser, Graphic Board or Master Tap. The SG-1000 Terebi Oekaki tablet follows the
frontend pointer.

## Run it

Use the latest stable Rust (1.100 or newer) and a working native linker. No BIOS, external ROM, window system or audio hardware is needed for the built-in demo.

```sh
cargo run --locked --offline --quiet
```

The demo reads the initial supervisor stack pointer and program counter from the ROM, then executes `MOVEQ #-1,D0` and `NOP`:

```text
Reset: SSP=00FFFF00 PC=00000008
Steps=2 PC=0000000C D0=FFFFFFFF SR=2708
```

To inspect your own flat, big-endian cartridge image (8 bytes to 4 MiB), pass its path. With no step count the CLI prints reset state without executing; a second argument attempts that many instructions.

```sh
cargo run --locked --offline -- local-media/homebrew.bin
cargo run --locked --offline -- local-media/homebrew.bin 1
```

On Windows, if the default MSVC toolchain cannot find `link.exe` and the Windows GNU Rust toolchain is installed, use `cargo +stable-x86_64-pc-windows-gnu run --locked --offline`. No toolchain override is needed for the project itself.

## The starter machine

The CLI demo and diagnostics run `blastcore::Machine`, the crate's original starter: a flat cartridge bus and a 68000 subset (`src/m68k.rs`). The consoles above use the complete interpreter in `cpu::m68000` instead, so the limits in this section are the starter's alone.

`Machine::from_rom` mounts read-only cartridge bytes and resets the 68000. It defaults to NTSC; `Machine::from_rom_in_region` also accepts PAL. The bus supports byte, word and long reads/writes into 64 KiB of work RAM mirrored across `$E00000–$FFFFFF`. Odd word/long addresses, unmapped accesses and writes to ROM return errors. A long access is two ordered word transfers.

`Machine::step` runs to the next instruction retirement, including from mid-instruction. `advance_ticks(n)` returns the number retired in `n` master ticks; `advance_ticks_traced(n, callback)` also streams successful bus transfers. Tick zero is after reset. On error the clock stops at the failing event; earlier writes remain visible. Debugger bus inspection does not advance the clock or enter the trace. This models logical CPU transfers, not bus pins, prefetch or wait states.

The CPU supports `NOP`, `MOVEQ`, and `MOVE.B/W/L` with immediate, data-register, absolute-long, address-indirect and postincrement sources (where legal) and data-register or memory destinations using those supported address modes. `MOVEA.W/L` and word/long address-register sources are also present; byte address-register forms are rejected. `ADDQ/SUBQ.B/W/L` on data registers set the five condition flags. `BRA`, `BSR` and all fourteen conditional branches accept short and word displacements. `BSR` and `RTS` support nested calls using A7. Internal execution delays advance time without inventing bus transactions. The starter has no VDP, sound or controllers.

`Machine::set_interrupt_level(0..=7)` drives the external interrupt request (0 deasserts). It is sampled between instructions. Entry selects the autovector, stacks SR and PC on the supervisor stack, and raises the mask. Entry is not a retired instruction; `step()` continues to the next instruction retirement. `RTE` restores the six-byte frame. `MOVE #imm,SR` and `RTE` from user mode take privilege vector 8. For debugger changes to supervisor mode, use `M68k::set_status` so the active A7 bank follows the S bit. Bus/address faults are still host diagnostics, not hardware exception frames.

### RAM signature diagnostic

```sh
cargo run --locked --offline -- --diagnostic --trace
```

The built-in program writes a long across two RAM mirrors, patches one byte, then reads it back through a different mirror into D1. Without `--trace` it prints just the check result:

```text
Ticks=476 Steps=3 PC=00000020 D1=52555354 RAM=52555354
```

`52555354` spells `RUST`. The check exits unsuccessfully on a mismatch. Run `cargo test --locked --offline` for the full regression suite.

## Checks and libretro core

After setting up macOS or Linux as described in [docs/SETUP.md](docs/SETUP.md), run:

```sh
bash scripts/check.sh
```

The optional `libretro` feature builds the core (`cargo build --release --features libretro`).
The independent C smoke test (`tests/libretro_smoke.c`) dlopens it, plays the
authored `tests/roms/genesis_smoke.bin` and checks video, audio, input, memory
and save states. `scripts/check-rcheevos.sh` builds rcheevos from
`local-media/rcheevos` (it skips if that is absent), maps memory with
`rc_libretro` and triggers a local achievement on Mega Drive, Master System,
Game Gear, SG-1000 and a synthetic Sega CD disc. `scripts/check-retroarch.sh`
runs the core in RetroArch headless on every system. It saves and loads states,
boots a CUE and an ISO directly, and checks disc changes and state restoration
with a two-disc playlist.
RetroPad mapping: Y/B/A map to
A/B/C, L/X/R to X/Y/Z, Start to Start and Select to Mode. Artifacts are in
`target/libretro-check/`; the core is `blastcore_libretro.so` on Linux and
`blastcore_libretro.dylib` on macOS. `scripts/build-roms.sh` rebuilds the test
ROMs; this needs m68k binutils and `z80asm` (see the setup guide).

The core takes Genesis Plus GX's core options (as `blastcore_*` keys with the
same values) and its cheat code formats. `make -f Makefile.libretro` builds it
the way the RetroPal app's core builder does, for Android, iOS or the host, and
`scripts/check-mobile.sh` verifies the Android and iOS libraries. The plan for
replacing Genesis Plus GX in RetroPal is in [docs/RETROPAL.md](docs/RETROPAL.md).

A speed-up must leave every output bit unchanged and no game slower.
`scripts/check-exact.sh` compares this tree's frames, audio, memory and, with
`HASH_STATE=1`, save states with another revision's, and `scripts/arm-count.sh`
counts each frame's instructions on ARM64 under qemu-user, or on the host under
callgrind ([docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md#exact-comparison-between-builds-scriptscheck-exactsh)).

## Multi-disc Sega CD games

In a libretro frontend such as RetroArch, load a UTF-8 `.m3u` file with one
image per line. Paths are relative to the playlist. Labels are optional.

```text
#EXTM3U
#EXTINF:-1,Part one
Disc 1/Game.cue
#EXTINF:-1,Part two
Disc 2/Game.iso
```

Keep every image and its tracks available. The core opens them at startup
and reads sectors as needed. Empty playlists, nested playlists and missing
images fail to load. Use **Disc Control** to eject, select a disc and close
the tray. Swapping keeps the running machine and its backup RAM intact.

New libretro Sega CD states restore the tray and disc selection. Keep the
same images in the same order. States store the slot and a fingerprint of
sampled disc data, so they cannot recreate files or manually added slots.
Load older single-disc states by opening the original CUE or ISO directly.
Older cores cannot read the new CD states. On a fresh launch RetroArch can
resume the last manual selection, even if a state later selected another disc.
Playlist support is limited to libretro.

## Optional test ROMs

The baseline needs no ROM downloads or accounts: it uses the authored fixtures
in `tests/roms/`. For differential work against Genesis Plus GX,
`scripts/setup-local-media.sh` fetches freeware homebrew and reference tools into
the ignored `local-media/` folder (see [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md)).
Never commit ROMs, BIOS images or saves. Commercial-game compatibility is not
claimed.
