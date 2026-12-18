# Setup

Blastcore builds and runs its checks on **macOS** (Apple silicon or Intel) and
**Linux** (including WSL). Run every command from the repository root. To find
the next task, read [AGENTS.md](../AGENTS.md) and the
[continuation point](../ROADMAP.md#release-path-and-continuation-point).

## Baseline toolchain

The baseline needs the latest stable Rust, 1.100 or newer (edition 2024),
through rustup, with rustfmt and Clippy, plus a C compiler:

| Host | C compiler |
| --- | --- |
| macOS | Xcode or the Command Line Tools (`xcode-select --install`) |
| Debian/Ubuntu | `sudo apt-get install -y build-essential` |

```sh
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
bash scripts/check.sh
```

The same `rustup` command updates an older stable install; Cargo refuses to
build the crate with a Rust older than its `rust-version`.

The crate has no third-party dependencies, so once the toolchain is installed
the baseline runs offline. It needs no ROM, BIOS, account, display or audio
device. It checks formatting, Clippy (all targets and features, warnings
denied), the default and all-feature test suites, a release build, the two CLI
signatures, the C ABI smoke test, the offline rcheevos check (skipped without
`local-media/`) and the RetroAchievements client check against a mock server.
It ends with `Baseline passed.`

## Local media for differential work

The continuation point measures the core against a local Genesis Plus GX build
on freeware homebrew. Fetch those tools and fixtures into the ignored
`local-media/` folder:

```sh
bash scripts/setup-local-media.sh          # everything except the 68000 vectors
bash scripts/setup-local-media.sh all      # also SingleStepTests/m68000 (~130 MiB)
```

This needs git, make, a C compiler and network access once. Each component is
pinned to a commit in the script, so sweep numbers stay comparable; change a pin
deliberately and record the new baseline in the roadmap. Setup verifies the
revision and detects missing tracked files. If a checkout is incomplete or
on a different revision, move it aside before rerunning. Local instrumentation
in existing files is preserved. CI sets `BLASTCORE_REQUIRE_RCHEEVOS=1` to fail
when either required header is missing. Local offline runs can omit the
two achievement checkouts.

| Component | Location | Used by |
| --- | --- | --- |
| `rcheevos`, `lrcommon` | `local-media/rcheevos`, `local-media/lrcommon` | `scripts/check-rcheevos.sh` (part of the baseline once present) |
| `gpgx` | `local-media/gpgx/genesis_plus_gx_libretro.{so,dylib}`; untouched copy `local-media/gpgx_ref.*` | `check-gpgx-diff.sh`, `check-address-errors.sh`, `check-tones.sh`, `sweep-gpgx.sh`, `check-homebrew.sh` |
| `roms` | `local-media/roms/md`, `local-media/roms/sms` (retrobrews `md-games`, `sms-games`; licence notes beside each game in `local-media/retrobrews/`) | sweeps |
| `z80` | `local-media/z80emu/testfiles/zex{doc,all}.com` | `ZEX=... cargo test --release --lib z80_zex -- --ignored` |
| `m68k-vectors` | `local-media/m68000-tests/v1` | `SST_M68000=... cargo test --release --lib m68000_vectors -- --ignored` |

Then follow [DIAGNOSTICS.md](DIAGNOSTICS.md).

## Optional tools

| Tool | Needed for | macOS | Debian/Ubuntu |
| --- | --- | --- | --- |
| m68k binutils, z80asm | `scripts/build-roms.sh` (rebuild authored test ROMs) | `brew install m68k-elf-binutils z80asm` | `apt-get install binutils-m68k-linux-gnu z80asm` |
| Flutter | `scripts/check-flutter.sh` (analyze plus Dart FFI, netplay and RA tests) | flutter.dev SDK | flutter.dev SDK |
| Android SDK and NDK, Rust Android targets, Python 3 | `scripts/check-mobile.sh android` (the RetroPal libretro core for every ABI, through `Makefile.libretro`), `check-flutter.sh --android` (all-ABI libraries plus a JNI export check), `flutter/blastcore/tool/build_android.sh` | Android Studio SDK; `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android` | same |
| Xcode, Rust iOS targets | `scripts/check-mobile.sh ios` (the RetroPal core for device and simulator), `check-flutter.sh --ios`, `flutter/blastcore/tool/build_ios.sh` (xcframework) | `rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios` | not available |
| RetroArch, Xvfb, xauth, Python 3 | `scripts/check-retroarch.sh` on Linux checks disc swaps and saved states with synthetic content. It needs local UDP for frontend commands. | not supported | `apt-get install retroarch xvfb xauth python3` |
| Python 3 with Pillow | the montage written by `check-homebrew.sh` | `pip install pillow` | `apt-get install python3-pil` |
| qemu-user, the Android NDK, valgrind | `scripts/arm-count.sh` counts instructions per frame on ARM64 or ARM32 under qemu-user, or with `ARCH=host` on this host under callgrind ([DIAGNOSTICS.md](DIAGNOSTICS.md#counting-arm-instructions-scriptsarm-countsh)) | not supported | `apt-get install qemu-user valgrind`, plus the NDK and the Rust Android targets above |

`tool/build_android.sh` and `scripts/check-mobile.sh` find the NDK through
`ANDROID_NDK_HOME`, or else the newest `$ANDROID_HOME/ndk/*`. `check-mobile.sh`
builds the libretro core the way RetroPal's core builder does and checks each
binary as RetroPal's verifier does; see [RETROPAL.md](RETROPAL.md).

CI (`.github/workflows/ci.yml`) runs these on every push: `check-mobile.sh
android host` on Linux with the NDK RetroPal's Gradle build pins
(30.0.16248370), `check-mobile.sh ios host` on macOS, and `check-flutter.sh`
with `--android` on Linux (NDK 27.2.12479018, the plugin's `ndkVersion`) and
`--ios` on macOS. There a skipped platform fails the job.

## Media, credentials and licensing

- Never commit ROMs, BIOS images, discs, saves or personal media. `local-media/`
  and `games/` are ignored. Automated checks use only the authored fixtures in
  `tests/roms/`.
- Sega CD runs need a user-supplied BIOS (`bios_CD_U.bin`, `_E` or `_J`) in the
  frontend's system directory; never distribute firmware.
- Live RetroAchievements testing requires explicit authorization, licensed media
  matching a published set, and an opt-in test account. The frontend owns login
  and submission: never put tokens in the core, logs or roadmap evidence.
- Genesis Plus GX is a behavioral reference under its own non-commercial
  licence. Build it locally for comparison only, and never copy its code into
  this independent implementation.
- Check the licensing of sources, fixtures and dependencies before any public
  distribution.
