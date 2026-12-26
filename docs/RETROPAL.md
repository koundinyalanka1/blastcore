# Shipping Blastcore in RetroPal

This is the plan and test strategy for replacing Genesis Plus GX (GPGX) with
Blastcore in RetroPal. RetroPal is the user's Flutter libretro frontend for
Android (phone and TV) and iOS (iPhone and iPad). The work items are tracked as
milestone **M14** in [ROADMAP.md](../ROADMAP.md#m14-ship-in-retropal-and-close-the-meaningful-gpgx-gaps).

## Decision

- **Scope.** Blastcore replaces RetroPal's `genesis_plus_gx` core for Mega
  Drive/Genesis, Master System, Game Gear and SG-1000, on Android and iOS.
- **Why.** RetroPal's progress document lists GPGX as a commercial-rights
  blocker: GPGX's licence does not allow ads or a paid remove-ads purchase, and
  RetroPal has no iOS build of it. Blastcore is an independent Apache-2.0
  implementation that uses GPGX only as a behavioural reference and test oracle.
  RetroPal's publisher still has to sign off on that rights claim (RetroPal
  Order 5). This document does not clear it.
- **How it ships.** Blastcore ships as the libretro core `blastcore_libretro`,
  built from a pinned revision of this repository by RetroPal's manifest-driven
  core builder, like every other RetroPal core. RetroPal's C frontend
  (`native/yage_*.c`) already provides options, cheats, battery saves, states,
  rewind, RetroAchievements, netplay, audio and video for every libretro core,
  so the Flutter plugin in `flutter/blastcore` is not on this path. The plugin
  stays available for other app hosts.
- **What parity means.** Anything a RetroPal user can see or do with GPGX must
  also work with Blastcore. That covers the options RetroPal shows or sets,
  cheats, battery saves, states, RetroAchievements, netplay, input devices and
  speed. Blastcore then closes the rest of GPGX's *meaningful* feature set:
  filters, FM sound, EEPROM carts, lock-on, extra mappers and Sega CD extras. It
  does not copy GPGX's internal implementation choices, such as which YM2612 or
  YM2413 emulator to run, its DTACK and address-error hacks, or its CD
  precache. [Contract](#contract) lists each item and its status.

## Build integration

RetroPal builds cores from `scripts/libretro_cores.json` with `make`. Blastcore
provides `Makefile.libretro`, which accepts the variables RetroPal passes and
builds the core with Cargo. Every Rust target needs `rustup target add`.

| RetroPal passes | Blastcore does |
| --- | --- |
| `CC=<NDK clang>` (Android), for example `aarch64-linux-android26-clang` | Picks the Rust target from the compiler name (`aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`) and links with that `CC` |
| `platform=ios-arm64`, `CC=<xcrun wrapper>`, optional `IOSSDK` | `aarch64-apple-ios` for the device. Simulator: `RUST_TARGET=aarch64-apple-ios-sim` or `x86_64-apple-ios`, or `IOSSDK=iphonesimulator` |
| `LDFLAGS+=...` (16 KiB pages, build ID) | Passes each flag to the linker |
| `SHARED=...` (install name, `_retro_*` exports, `-dead_strip`, `__TEXT,__retropal_rev` provenance) | Passes each flag to the linker (`-dynamiclib` is implied) |
| `TARGET=<file>` | Copies the release cdylib to that path |
| `GIT_VERSION=" <rev>"` | Appended to `library_version` |

`scripts/check-mobile.sh` builds every artifact through that makefile with the
same variables and verifies what RetroPal's verifier checks. On Android that is
the ELF type, 16 KiB `PT_LOAD` alignment, the end of the `GNU_RELRO` page
([Android's 16 KB checks](https://developer.android.com/guide/practices/page-sizes)),
a GNU build ID, the exported `retro_*` symbols and the NEEDED libraries.
On iOS it is the arm64 Mach-O dylib, minimum iOS 15, platform (device or
simulator), install name, exports and the provenance section. Both checks
reject an executable stack or a segment initially writable and executable.

Keep the interpreter in the signed app bundle. The Android and iOS builds
do not need JIT permissions or a downloaded core. Keep test cartridges, BIOS
files and the GPGX reference build outside the bundle. Before release, check
the final APK's ZIP alignment and test on a 16 KB device. Review content
rights, privacy, age restrictions and any catalog, reporting or universal
link requirements that apply to software offered through the app. Guest
code should have no access to native APIs or personal data. See
[Apple 2.5.2 and 4.7](https://developer.apple.com/app-store/review/guidelines/)
and [Android's guidance on dynamic code loading](https://developer.android.com/privacy-and-security/risks/dynamic-code-loading).

## Contract

**Option keys.** Blastcore's options are named `blastcore_<GPGX suffix>` and
take GPGX's value strings, for example `blastcore_region_detect` with
`auto|ntsc-u|pal|ntsc-j`. RetroPal's change is therefore a mechanical key
rename plus a one-time migration of stored per-console overrides. Blastcore offers
`SET_CORE_OPTIONS_V2` when the frontend reports options version 2 or higher, and
otherwise falls back to `SET_VARIABLES`. RetroPal reports version 0, so it
receives the `SET_VARIABLES` definitions. Blastcore never uses the v1 call,
which RetroPal acknowledges and then discards.

| Area | GPGX in RetroPal today | Blastcore requirement | Status |
| --- | --- | --- | --- |
| Core files | `libgenesis_plus_gx_libretro_android.so`; no iOS framework | `libblastcore_libretro_android.so` (arm64-v8a, armeabi-v7a, x86_64); `blastcore_libretro.framework` (device and simulator) | Done (M14b): `scripts/check-mobile.sh` passes |
| Registry options (shown in Console Options) | `region_detect`, `aspect_ratio`, `no_sprite_limit`, `blargg_ntsc_filter`, `lcd_filter`, `ym2413` | The same six, with every value RetroPal offers | Done: region, aspect and sprite limit (M14c), LCD (M14f). Implemented: NTSC filter (M14f), YM2413 (M14g) |
| Options set on every device | `frameskip=auto`, `frameskip_threshold=45`, `enhanced_vscroll=disabled`, `overclock=100%` | `frameskip` and its threshold, through RetroPal's audio buffer status callback (environment 62/63) | Done (M14e). `enhanced_vscroll` and `overclock` are hacks whose pinned values equal Blastcore's fixed behaviour; RetroPal drops those two pushes |
| Options set on TV | `system_hw` (`game gear`, `master system`, `mega drive / genesis`, `sg-1000 II`), `overscan`, `left_border`, `gg_extra`, `audio_filter` all `disabled`; `ym2413_core=mame`; `ym2612=mame (ym2612)` | `system_hw`, `left_border` and `gg_extra` | Done: `system_hw`, `left_border`, `gg_extra` (M14c). RetroPal drops the default overscan and audio filter settings. The YM chip-core choices do not apply to Blastcore, which has one implementation of each; RetroPal drops those pushes |
| Cheats | `retro_cheat_set` with Game Genie, Pro Action Replay and raw codes | GPGX's formats. MD: Game Genie `ABCD-EFGH`, patch or PAR `AAAAAA:DDDD`. SMS/GG: Game Genie `DDA-AAA[-RRR]`, Action Replay `00AA-AADD`, Fusion RAM `AAAA:DD`, Fusion ROM `RRAAAA:DD`. Codes can be joined with `+`. ROM patches are applied in place (SMS/GG only when the compare byte matches). Work-RAM and Sega CD RAM writes repeat every frame | Done (M14d). Every code decodes as GPGX's own decoder decodes it (`scripts/check-gpgx-cheats.sh`). Differences, on purpose: a byte-sized RAM code writes the byte it names, where GPGX's little-endian builds write the other byte of that 68000 word; lower case and lists separated by spaces, newlines, commas or semicolons are accepted; a cheat is identified by its index, so editing it replaces its codes |
| Content | The local Yage loader applies per-extension overrides (environment 65) and supplies extended file information (66) during load. | Blastcore copies cartridge data during load so Yage can then release its temporary buffer. The core requests CUE, ISO and M3U by path and reads sectors on demand. | Verified on Linux with 127 cartridge games and a loader contract test. RetroPal still excludes Sega CD at import. Mobile releases need both changes. |
| Disc changes | RetroPal integration needs verification | The core offers the extended libretro disk interface with a basic fallback. Eject before changing images, then close the tray. | Tested with RetroArch. Wire up and test the controls and playlist file access in RetroPal. Keep disc order stable for saved states. |
| RetroAchievements memory | `SYSTEM_RAM` and `SAVE_RAM` in GPGX layout; Sega CD descriptors | Same layout; the offline rcheevos check covers every system | Done (`scripts/check-rcheevos.sh`) |
| Battery saves | `SAVE_RAM` bridged to `<rom>.sav` | Uses Blastcore’s native battery layout and a separate save location in RetroPal | Native round-trip covered by the player tests. Serial EEPROM carts (24Cxx I2C) and the Codemasters J-Cart are emulated, and EEPROM contents go through `SAVE_RAM` like SRAM (M14h). Persistence on RetroPal devices is qualified in M14o |
| States, rewind | GPGX format | Blastcore format with a magic header and full validation. GPGX states are rejected without side effects. The size is fixed for a loaded game | Done: rejection test (M14c). RetroPal keys state slots by core (migration below) |
| Netplay | Input-delay lockstep | Deterministic frames and RAM for identical inputs; states reproduce the same future | Done: replay-determinism test (M14c). Two-device run in T5 |
| Audio | 44,100 Hz | Blastcore reports the native mix rate (53,267 Hz on an NTSC Mega Drive). RetroPal trusts a reported rate between 8 and 192 kHz | Check at T5. If Android rejects the rate, add a 44.1 kHz output stage (M14m) |
| Video | RGB565 software path | XRGB8888 with RGB565 and 0RGB1555 fallbacks; 256/320 × 224/240 and 160 × 144; aspect per option; geometry updates on mode changes | Done; aspect option in M14c |
| Input | GPGX RetroPad layout (Y/B/A = A/B/C, L/X/R = X/Y/Z, Select = Mode) and GPGX device subclasses | Identical | Done |
| Extensions | `m3u\|mdx\|md\|smd\|gen\|bin\|cue\|iso\|chd\|bms\|sms\|gg\|sg\|68k\|sgd` | Blastcore supports `bin\|md\|gen\|smd\|sms\|gg\|sg\|sc\|cue\|iso\|m3u` | Add `mdx`, `68k`, `sgd`, `bms` and `chd` with their formats (M14i, M14l) |
| 32-bit ARM TVs | GPGX needed `-DALIGN_LONG` (SIGBUS from misaligned store-multiple on a Sony BRAVIA BF1) | Pass RetroPal's store-multiple scan on armeabi-v7a, and run on that TV class | T1 scan; T6 device |
| Threading | `serialized` execution model | Blastcore's libretro core is single-threaded | Done |
| Speed | GPGX's C interpreters, with frameskip set to auto | Full speed on the slowest supported phones and TVs with interpreters only, since the App Store does not allow JIT compilation. A speed-up may not change any output or slow any game | Each speed-up is exact (`scripts/check-exact.sh`) and audited on every game (`scripts/arm-count.sh`); after the 2026-12-18 change one game, Williams Arcade's Greatest Hits, runs 0.06% more ARM64 instructions, and its fix is the next speed task. At `c00a6f4` (2026-12-15), on an x86-64 host, a Mega Drive frame took 1.24 to 1.80 times GPGX's CPU time and an 8-bit frame 1.54 to 2.13 times. Against `0198c3c`, `0b857b3` runs 3% to 62% fewer ARM64 instructions per frame on seven games. Frame times on devices: T6 |

## Test strategy

Each tier runs where it is cheapest. Tiers 0 to 3 run in this repository and need
neither RetroPal nor a phone. Tiers 4 to 6 run in RetroPal, which is the test
vehicle for everything user-visible. Real ROMs follow RetroPal's policy: they
come from `/Users/koundinya/Downloads/retropal_test_roms`, from RetroPal's
private Git LFS samples in `test-media/Blastcore/` or from this repo's ignored
`games/`. They are never committed to Blastcore, and no automated baseline
depends on them.

| Tier | Where | What | Command or procedure |
| --- | --- | --- | --- |
| T0 Baseline | Blastcore, every change | Formatting, Clippy, unit and ABI tests, CLI signatures, C smoke test, offline RA checks | `bash scripts/check.sh` |
| T1 Artifacts | Blastcore, host with NDK and Xcode | Build every RetroPal artifact through `Makefile.libretro` with RetroPal's variables, then verify ELF and Mach-O properties and run RetroPal's store-multiple scan on armeabi-v7a | `bash scripts/check-mobile.sh` |
| T2 Contract | Blastcore, host | Every option key and value RetroPal uses is declared and accepted through both the `SET_VARIABLES` and v2 paths, and changing it has an observable effect. Cheat decoding and application. Foreign-state rejection. Fixed state size. Rollback determinism: save, run N frames and hash, then reload, run N frames and compare | `cargo test --features libretro`, plus the C contract test in `check.sh`; `scripts/check-gpgx-cheats.sh` compares cheat decoding with GPGX's decoder |
| T3 Differential | Blastcore, local media | Compare against GPGX at RetroPal's pin `51348f6`: homebrew sweeps, real ROMs (frames and work RAM), plus native battery round trips | `scripts/check-gpgx-diff.sh`, `sweep-gpgx.sh`, `check-homebrew.sh` ([DIAGNOSTICS.md](DIAGNOSTICS.md)) |
| T4 RetroPal host suites | RetroPal branch | RetroPal's binary-pin tests against the Blastcore binaries (extensions, option values, `setOption` values, console options, settings wiring, iOS core host), plus its native C tests and script tests (manifest, builder, notices), and its 600-frame trace probe of the 200 private samples against a recorded reference | `flutter test`, the `native/test` CTest suite, `python3 -m unittest` in `scripts/`, `python3 scripts/probe_blastcore.py` |
| T5 Emulator and simulator | RetroPal on the Android emulator (x86_64) and iOS simulator | Per console, with a real ROM: boot to animated frames, input, audio pitch and continuity, battery save → unload → reload, state round trip, one cheat of each format, every registry option toggled and observed, RA hash identity, and a 10-minute two-instance netplay run without desync | Manual checklist recorded in the ROADMAP log; RetroPal's simulator qualification |
| T6 Devices | Physical iPhone, iPad, arm64 Android phone, Android TV (including a 32-bit ARM model) | Release build without a debugger: sustained full speed, no audio underruns, thermals, frameskip under load, controllers | RetroPal Orders 3 and 6 |

**Real ROMs.** The user's local test set (`retropal_test_roms`, swept as the
3,154 commercial ROMs of `tset2`; layout in
[DIAGNOSTICS.md](DIAGNOSTICS.md#local-test-set-user-supplied-roms)) holds every
title requested in the [handoff](HANDOFF.md) except the Japanese Phantasy Star
and Ys, whose USA versions it has. RetroPal keeps 200 private samples, 50 per
system, in Git LFS at `test-media/Blastcore/`; its trace probe and Blastcore's
exact comparisons and speed audits run on them.

### Gates

| Gate | Requires | Unlocks |
| --- | --- | --- |
| G1 Artifacts | T0 and T1 pass | RetroPal can pin a Blastcore revision on a branch |
| G2 Contract | T2 passes; registry options, pushes and cheats implemented (M14c–M14g) | RetroPal swaps its catalog to Blastcore on that branch |
| G3 Qualification | T3 on real ROMs with no unexplained user-visible difference; T4 and T5 pass | The swap merges; GPGX remains only as a fallback build |
| G4 Release | T6 passes; publisher rights sign-off | Ship; remove GPGX from RetroPal's packaged binaries, notices and store copy |

## RetroPal integration branch

RetroPal commit `1313a97` on `blastcore-integration` includes the following changes. They are in RetroPal's `main`, which pins Blastcore `f84b280` and ships its Android libraries since `e829d689` (2026-12-20).

| File | Change |
| --- | --- |
| `scripts/libretro_cores.json` | New `blastcore` entry: repository, 40-character revision, `makefile: Makefile.libretro`, `make_target`, `output: libblastcore_libretro_android.so` and the `ios` block (framework `blastcore_libretro`, bundle ID `com.yourmateapps.retropal.blastcore`) |
| `scripts/libretro_manifest.py` | The integration branch requires `blastcore` for the Sega cartridge systems |
| `scripts/build_libretro_cores.sh` | Pass the output filename and pinned Git version to the Blastcore makefile. The GPGX special cases (`platform=unix`, `-DALIGN_LONG`, its store-multiple failure) stay GPGX-only |
| `scripts/native_notices.py` | `'blastcore': 'Blastcore'` with the Apache-2.0 notice |
| `lib/core/core_catalog.dart` | `CoreRuntimeProfile._('blastcore', [sms, gg, md, sg1000], iosFramework: 'blastcore_libretro')` replaces the GPGX profile |
| `lib/models/console_option.dart` | The `_genesis` registry keys become `blastcore_*` with the same values |
| `lib/models/core_runtime_profile.dart` | Effective defaults use the new keys |
| `lib/services/emulator_service.dart` | Rename the pushes to `blastcore_*`; drop `ym2413_core`, `ym2612`, `enhanced_vscroll`, `overclock`, `overscan` and `audio_filter` |
| `native/yage_env_callback.c` | Add `blastcore` to the `is_multi_core` list so it receives the same environment handling as GPGX. Options version 0 keeps it on `SET_VARIABLES` |
| Settings storage | One-time migration of stored `genesis_plus_gx_*` per-console overrides to `blastcore_*` |
| State slots | Use `<rom>.blastcore.ssN` for native slots and their sidecars |
| Tests | Update the GPGX expectations in `core_extensions_against_binaries_test`, `core_setoption_values_against_binaries_test`, `core_cheat_support_against_binaries_test` (Blastcore's `retro_cheat_set` is a real function, so md/sms/gg/sg1000 keep their cheat editor), `console_core_options_test`, `settings_wiring_test`, `vulkan_readback_ir_test`, `test_core_builder.py`, `test_libretro_manifest.py` and `AppleNativeLoaderTests.swift` |
| Docs | `docs/ARCHITECTURE.md` core table; the GPGX row in `docs/IMPLEMENTATION_PROGRESS.md` |

## Migration for existing users

- **Battery saves.** Keep existing GPGX files for use with their original core.
  RetroPal writes new battery saves as `<game>.blastcore.sav`. A shared extension or matching
  file size cannot identify a cartridge’s byte layout. EEPROM carts save
  through the same `SAVE_RAM` path (M14h).
- **States:** the formats are incompatible. Blastcore returns `false` for a GPGX
  state and leaves the running game untouched.
- **Options:** per-console overrides are renamed. The values do not change.
- **Cheats:** the same code strings decode to the same patches. One behaviour
  changes: a Mega Drive RAM code whose value fits in a byte now writes the byte
  it names, as GPGX intends and does on big-endian hosts. GPGX's Android and iOS
  builds wrote the other byte of that word. Codes from published lists start
  working; a code a user moved by one address to work around GPGX stops
  working. T3 and T5 confirm this with a real game.
- **RetroAchievements:** game hashes depend on the ROM, not the core, and the
  memory layout is identical. Whether RetroAchievements accepts a new core name
  in hardcore mode has to be checked with RetroAchievements during T5.
