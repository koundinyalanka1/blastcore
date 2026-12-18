# Working on Blastcore

Blastcore is an independent Rust emulator of the Sega hardware that Genesis Plus GX covers: Mega Drive/Genesis, Sega CD, Pico, Master System, Game Gear and SG-1000. It ships as a libretro core, as a threaded player with a C API, and as a Flutter plugin with rollback netplay. Work from the repository root on macOS or Linux; set up with [docs/SETUP.md](docs/SETUP.md).

Start at the development log and the continuation point in `ROADMAP.md` rather than reimplementing completed milestones. The CPUs, all Sega systems, the libretro core, the threaded player, the Flutter plugin and netplay already exist, as do the RetroPal build integration, core options, frameskip and cheats (M14b–M14e); do not recreate them. Work one accepted slice at a time, and record each change in the log with its check command, observed result and remaining limitations. Mark any check you could not run as **not run**. Differential tooling against Genesis Plus GX is in [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md). RA means **RetroAchievements**; RetroArch frontend support is a separate requirement.

## Checks

```sh
bash scripts/check.sh
```

The script checks formatting, Clippy for all targets/features, both default and all-feature tests, a release build, CLI signatures, the C ABI smoke test, the offline rcheevos check (skipped without `local-media/`) and the RetroAchievements client check. The no-argument demo should end with `Steps=2 PC=0000000C D0=FFFFFFFF SR=2708`. The RAM diagnostic should end with `Ticks=476 Steps=3 PC=00000020 D1=52555354 RAM=52555354`; append `--trace` to inspect its 17 transfers. `cargo +stable test --locked --offline --lib irq_signature` isolates the interrupt-and-return diagnostic. Optional checks: `scripts/check-mobile.sh [android] [ios] [host]` (the RetroPal Android and iOS core artifacts), `scripts/check-flutter.sh [--android] [--ios]`, `scripts/check-retroarch.sh` (Linux), `scripts/check-gpgx-cheats.sh` and the GPGX sweeps in DIAGNOSTICS.md. A speed-up must leave every frame identical (`scripts/check-exact.sh`) and no game slower: `scripts/arm-count.sh` counts instructions per frame on ARM64 under qemu-user and on x86-64 under callgrind.

## Rules

- Keep the emulator core deterministic; platform I/O belongs in the frontends.
- Use synthetic or redistributable fixtures in automation. `local-media/` and `games/` hold optional local media only; the baseline must not depend on them.
- Genesis Plus GX is a behavioral reference, not a source of code.
- After a C ABI change, keep `include/sega_player.h` and `flutter/blastcore/src/sega_player.h` identical, regenerate the iOS symbol list (`python3 flutter/blastcore/tool/keep_symbols.py`), and rebuild the Android library and APK.
- Files use LF line endings (`.gitattributes`); the shell scripts fail with CRLF.
- RetroPal builds the libretro core with `make -f Makefile.libretro` and its own variables ([docs/RETROPAL.md](docs/RETROPAL.md), milestone M14). After changing the build, the exported symbols or the core options, run `scripts/check-mobile.sh`. Core option keys are `blastcore_<GPGX suffix>` with GPGX's value strings; RetroPal stores them, so do not rename a key or value.
