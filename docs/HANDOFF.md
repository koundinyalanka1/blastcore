# M14 RetroPal handoff (updated 2026-12-26)

Read this first, then `ROADMAP.md` (M14 and the [continuation point](../ROADMAP.md#release-path-and-continuation-point)) and `docs/RETROPAL.md`.

## Where the work stands (2026-12-26)

The work of 2026-12-25 and 2026-12-26 is on `main`, after `f84b280`. The newest
entries of the `ROADMAP.md` log describe it:

- **Both FM chips follow the die.** `src/chips/ym2413.rs` (Master System) and
  `src/chips/ym2612.rs` (Mega Drive) are new models. In every script tried they
  give the samples of GPGX's slow die-read cores, which GPGX does not use by
  default.
- **Fifty files work that GPGX does not run or shows wrongly**, 41 for the Mega
  Drive and 9 for the Game Gear.
- **Every difference from GPGX found so far has a known cause.** The lists are
  in [DIAGNOSTICS.md](DIAGNOSTICS.md#parity-builds-gpgx-parity).

`scripts/check.sh` and `scripts/check-mobile.sh` pass on this tree, and CI
passed all six jobs (baseline, Flutter and mobile, on Linux and macOS) at `204cf9d`
([run](https://github.com/koundinyalanka1/blastcore/actions/runs/51883933618)) and `c58f243`
([run](https://github.com/koundinyalanka1/blastcore/actions/runs/51889154219)). The new
YM2612 also makes a Mega Drive frame 3 to 16% cheaper in instructions.

**Go on here, in this order:**

1. Finish the parity sweep: 1,839 of the 2,293 Mega Drive ROMs have run. On the
   macOS host, `bash target/wip/resume.sh` runs the other 454 with two jobs and
   can be stopped and started again. Anywhere else, build a parity core and
   sweep the whole `md` folder ([how](DIAGNOSTICS.md#parity-builds-gpgx-parity)).
2. Make a new base for the shipping build, which has not been swept since the
   new YM2612. This is the main gap before a release:
   `JOBS=2 bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 tset5`.
   FM is now compared with GPGX's die-read chips, so the audio columns do not
   compare with `tset3`; video and RAM do.
3. Try a RetroPal beta on an Android phone, an iPhone and the slowest TV: 5 to 10
   games each, with saves from the current version. Listen to the music. Time
   how long a hack with a stale checksum takes to load.
4. Run on Linux what neither this host nor CI runs: `scripts/arm-count.sh` (no
   game may get slower) and `scripts/check-retroarch.sh`.
5. Then the next steps in `ROADMAP.md`.

**In a cloud session** (Linux, a fresh clone), start with step 4, which only
Linux can run, and a small version of step 2.

- `target/wip/`, `local-media/` and the 3,154-ROM test set are on the MacBook
  only, so step 1 and the full sweep of step 2 stay there.
- RetroPal's private repository has 200 cartridges in Git LFS, 50 for each of
  `md`, `sms`, `gg` and `sg`. With `$YAGE` as its checkout, this compares the
  shipping build with GPGX on them:

  ```sh
  git -C "$YAGE" lfs pull -I 'test-media/Blastcore/**' -X ''
  bash scripts/setup-local-media.sh gpgx
  bash scripts/sweep-test-set.sh "$YAGE/test-media/Blastcore" 10000 cloud1
  ```

- [SETUP.md](SETUP.md) lists the packages for step 4. Give `scripts/arm-count.sh`
  the same cartridges and `BASE=f84b280`, RetroPal's current pin.
- RetroPal's `scripts/probe_blastcore.py` hashes sound, picture and memory
  together, so its recorded hashes will not match once the pin moves. Between
  `f84b280` and `c58f243`, over its 600 frames, the sound changes in 49 of the 50
  Mega Drive and 11 of the 50 Master System cartridges, by design. Three pictures
  and 16 memory traces change as well, all on the Mega Drive. Fatal Labyrinth's
  memory differs from GPGX in as many frames as before, and the others come
  closer to it: 42 of the 50 now match GPGX in everything, up from 19. Game Gear
  and SG-1000 do not change. Record new hashes with the new pin.
- This repository is public. Keep ROMs, saves and frames of commercial games out
  of it.

**Do not load the MacBook heavily.** It restarted several times on 2026-12-25
and 2026-12-26, at least twice with about eight test processes running. The
cause is unknown: one restart was a watchdog reset, and there is no kernel panic
report. Use one or two jobs.

**`target/wip/`** (ignored by git, on this host only) holds the unfinished
sweep, the final builds (`sv/run6.dylib` shipping, `sv/runp5.dylib` parity) and
the tools that replay a script through Nuked OPN2. Do not run `cargo clean`
before the sweep is finished. Nuked's code must stay out of the repository.

**For RetroPal, when its pin moves to this work:**

- Save states are now Mega Drive version 20 and Master System version 14. States
  of the current pin load (Mega Drive from version 14, Master System from 6). An
  older Blastcore cannot load the new ones, and both sides of a netplay game need
  the same build.
- FM music sounds different in most games, by design.
- The C API, the exported symbols and the core options are the same.

**Hacks and normal games must both run** (the user, 2026-12-26). A Mega Drive
hack that stops because its header has an old checksum now gets the right one,
whether it is known or not, and a game that runs keeps its header
([how](DIAGNOSTICS.md#hacks-with-a-stale-checksum)). Five hacks of the test set
still show nothing, because the files are damaged. They need better copies.

## User decisions (2026-12-03)
- Existing RetroPal users must have no problems after the update; do whatever the GPGX→Blastcore swap needs to be clean.
- Saves: Blastcore keeps its **own** battery-save and state formats. GPGX saves and states are not converted, and SAVE_RAM is not made byte-identical to GPGX. There is no state importer.
- Option keys are `blastcore_<GPGX suffix>` with GPGX's value strings. RetroPal migrates stored `genesis_plus_gx_*` overrides to the new keys.
- Every option RetroPal shows must work. Keep meaningful GPGX features (cheats, FM and similar), not GPGX's hacks.
- The user allowed commits and pushes to both repos (Blastcore and RetroPal at `~/flutter_projects/yage`).

## Current branches and next checks

RetroPal’s `main` pins Blastcore `main` at `f84b280` in `scripts/libretro_cores.json`, since RetroPal’s `e829d689` (2026-12-20), and Blastcore’s iOS `expected_extensions` there end in `m3u`. Its committed Android libraries are that build since the same commit, and its iOS frameworks are built from the pin when the app is packaged on macOS. The integration began on RetroPal’s `blastcore-integration` branch, whose `1313a97` pinned Blastcore `0861e70` for all four Sega cartridge systems. The builds include Master System FM and all four NTSC presets. Existing RetroPal Sega settings migrate on load. New saves use `<game>.blastcore.sav` and `<rom>.blastcore.ssN`. Players’ GPGX files retain their original names.

Blastcore’s work now lands on `main`, and the `ROADMAP.md` log records each change with its checks. In the first integration, Blastcore’s `retropal-integration` branch carried the CI fixes: the local baseline and all mobile artifact checks passed, and GitHub Actions passed on Ubuntu and macOS at `8373f53` ([baseline run 47163335864](https://github.com/koundinyalanka1/blastcore/actions/runs/47163335864)). From its integration branch, RetroPal built a debug APK with all three Android ABIs and verified both iOS framework packages; the Flutter, Python, CTest and iPhone simulator loader/contract checks passed.

**2026-12-05 status (Blastcore `main`):** the 5-phase repository audit, commercial `tset1` triage Slices 1–5 and **M14h** (Mega Drive I2C 24Cxx serial EEPROM + Codemasters J-Cart + cartridge SRAM DB, Mega Drive state v17 with v12–v16 backward compatibility) are implemented and verified (`scripts/check.sh`, `scripts/check-mobile.sh`, `scripts/check-gpgx-cheats.sh`, 89/127 identical on 10,000-frame homebrew `hb_s5`). The 3,154-ROM commercial `tset2` sweep completed with **1,263/3,154 identical (+373 vs `tset1`)**, **2,501/3,154 video-exact**, **1,494/3,154 audio-exact**, **2,004/3,154 RAM-exact**, **0 Blastcore crashes**, and **0 video/RAM regressions**. That work is committed as `d261e77`. A later slice the same day halved the Mega Drive frame time (Sonic 2: 1.135 → 0.601 ms per frame on Apple silicon; GPGX 0.257) with output bit-identical to `d261e77` on 398 ROMs (`scripts/check-exact.sh`, new); see the ROADMAP log. The SVP slice (M14i) then added Virtua Racing's DSP: all three dumps match GPGX on every frame over 10,000 frames, and 397 other ROMs are bit-identical to the previous commit.

**2026-12-11 status (Blastcore `main`):** the review fixes and follow-ups of 2026-12-10 and the homebrew sweep of 2026-12-11 are merged into `main`. They cover player C API callbacks, netplay battery saves and durable saves, the Flutter plugin's teardown, Sega CD discs read from their files, netplay content fingerprints, an IPv6 host and rejection reasons (`smp_net_info.reject`, a field added to the C API), iOS audio recovery, and Flutter, Android and iOS checks in CI. Also covered: a faster Master System renderer and Z80 timing table, the 68000 address-error frame, and the documented deliberate differences and `gpgx-parity` builds in `docs/DIAGNOSTICS.md`. On the homebrew set, 90 of 127 ROMs match GPGX on every frame. With a parity build, 118 matched in a full sweep, and the two that the 68000 fix concerns match when run again. The `ROADMAP.md` log lists each change's checks, results and limitations. RetroPal’s pin moved to `a824acc` the same day; its Android libraries and iOS frameworks still need a rebuild to ship this work.

**2026-12-12 status (Blastcore `main`):** three more slices are merged. The 68000 `CHK` trap takes the time of the SingleStepTests vectors (38 or 40 cycles by how the bound comparison went), and those vectors' `STOP` cases now pass. The PSG and FM output reproduce GPGX’s treble response: GPGX plays high notes more quietly (2 dB at 8 kHz, 5 to 6 dB at 16 kHz), and a 9-tap filter now matches it within 0.17 dB (`scripts/check-tones.sh`). That changes every system’s audio slightly and raises the save-state versions to Mega Drive 19 and Master System 13; older states still load. A damaged save state can no longer overflow a pad’s 6-button timeout. On the homebrew set, 93 of 127 ROMs now match GPGX on every frame, and 123 with a `gpgx-parity` build. Blastcore also requires the latest stable Rust (`rust-version = "1.100"`), and CI no longer checks an older release. CI passed all six jobs at `717f836` (`check`, `flutter` and `mobile` on Ubuntu and macOS, rustc 1.100.1). RetroPal’s pin moved to `0198c3c` on 2026-12-14 (below); its build hosts need Rust 1.100 or newer.

**Local changes based on `8782aa9` (2026-12-12).** The 68000 now passes all
317,500 pinned cases for state and timing. See the [address-error probes](DIAGNOSTICS.md#68000-address-errors)
for a direct GPGX comparison and its scope. The new YM2413 sweep measured a
maximum difference of 0.10 dB after filtering. Master System states stay at
v13. A failed local battery write blocks guest joins. Public player snapshots
taken with borrowed battery RAM carry a marker that protects local saves on
reload. Older unmarked guest files cannot be distinguished from local states.
Older players cannot load marked files. Use matching builds for netplay.
See the [development log](../ROADMAP.md#release-path-and-continuation-point) for
host verification and outstanding platform checks. These changes are local.

**Local M14l update.** Libretro opens [M3U playlists](../README.md#multi-disc-sega-cd-games)
and offers disk control. RetroArch 1.20.0 passed swaps, state restore,
last-disc resume and loading a pre-playlist CUE state on Linux. New libretro
CD states add a 20-byte prefix that older builds cannot read. Changing
disc order or replacing a slot can prevent restoration. Check path handling
for all three CD extensions, disc selection and save slots in RetroPal.
Standalone player and Flutter playlist support remain open.

**Local rendering, controls and rollback update.** The Mega Drive renderer
unpacks a tile row at once. The first four sprite slots can zoom horizontally
on SMS1 and Mark III. Mode 4 reports the leftmost collision first. Test both
on physical hardware. Libretro requests one mask per joypad when available
and supports individual button calls otherwise. Check both frontend paths
when updating RetroPal. The threaded player and rollback code can omit
unpresented pictures while continuing emulation. Loads validate borrowed
RAM before copying it into the machine and retain the display buffer.
The save format is unchanged by these optimizations. See
[measuring frame time](DIAGNOSTICS.md#measuring-frame-time) for paired runs.

**Local Yage integration.** Tested Blastcore and the Yage native frontend
based on `04f1fe5` together on Linux. The loader implements environment
commands 65 and 66, releases temporary cartridge buffers and keeps the
original path valid. Its optional `test_blastcore` checks real games through
the native library. All 127 homebrew cases matched on replay. Unloading
the core now releases legacy options and leaves no heap-backed global CPU,
VDP or YM2612 tables. See the [development log](../ROADMAP.md#release-path-and-continuation-point).
The app still excludes Sega CD at import. Neither repository's local
changes have reached a mobile release.

**2026-12-14 status:** the Blastcore changes above are in `main` as `0198c3c`, where CI passed all six jobs, and RetroPal’s `main` pins that revision since `911704f`. Over 10,000 frames of the homebrew set, its pictures and exposed memory match those of the previous pin, `a824acc`, on 125 of 127 ROMs; the other two differ from their address-error crash screens on. RetroPal’s `0f1d397` then shipped Android libraries built from `0198c3c` with its own build script and NDK r30. With them, RetroPal’s Flutter suite, Python script suite, notices check and native host tests passed. All 127 homebrew ROMs also ran through RetroPal’s frontend on Linux, including a save-state replay, with no error or leak under AddressSanitizer. RetroPal’s `main` does not have the Yage loader changes yet (environment calls 65 and 66, `test_blastcore`): `native/yage_env_callback.c` there still acknowledges environment call 65 without applying it.

**2026-12-18 status (Blastcore `main`):** the speed work of 2026-12-15 to 2026-12-18 is merged into `main` after `d18e8a6`. It covers:
- the 68000's read path, scheduler, operand results and wait loops;
- the Z80's bus, wait loops and work per instruction;
- the YM2612's synthesis and vibrato, and the PSG's band-limited steps;
- the Mega Drive renderer and its fixed-size video and Z80 memory.

A race in the threaded player's `wait_frames`, which only the tests use, is also fixed.

Each speed-up leaves the output bit for bit as it was. `scripts/check-exact.sh` compared every frame, and with `HASH_STATE=1` every frame's save state, of the 112 Mega Drive ROMs (RetroPal's 50 commercial test cartridges and 62 homebrew). The changes that reach the 8-bit systems were also compared on the 215 Master System, Game Gear and SG-1000 ROMs (RetroPal's 150 and 65 homebrew). RetroPal's 600-frame trace probe matched 200 of 200 hashes.

On the x86-64 host, a Gunstar Heroes frame took 36% less CPU time at `c00a6f4` than at `d18e8a6`, and a Sonic 2 frame 42% less (2026-12-15). The later slices cut instruction counts further. Each audit covered all 112 Mega Drive games, and only one game runs more instructions than before a change: Williams Arcade's Greatest Hits, 0.06% more ARM64 instructions after the 2026-12-18 change (0.03% fewer on x86-64). Its fix is the first M14k speed candidate in `ROADMAP.md`. `scripts/arm-count.sh` makes those audits: it counts ARM64 instructions per frame under qemu-user and x86-64 instructions under callgrind ([DIAGNOSTICS.md](DIAGNOSTICS.md#counting-arm-instructions-scriptsarm-countsh)).

RetroPal pins `0b857b3` since its `9d5fdb9` (2026-12-18) and ships Android libraries of that build, so its next Android build has the speed-ups; its iOS frameworks get them when the app is next packaged on macOS. Against RetroPal’s previous pin `0198c3c`, every frame and every frame’s save state of the 327 ROMs is identical over 3,000 frames, so players’ save states carry over. Seven games run 3.1% (Sonic Chaos) to 62.2% (Williams Arcade's Greatest Hits) fewer ARM64 instructions per frame than at `0198c3c`.

**Next steps for later sessions:**
1. Follow the ordered accuracy and M14 slices in `ROADMAP.md` ("Next steps for later sessions"): the sweeps of the new YM2612 → the hardware checks still open → M14i (S&K lock-on, Game Genie and Action Replay with a game; the SVP and the unlicensed mappers are done) & M14k (overclock and device qualification). The outliers in video, RAM and sound that this list used to begin with are explained. Double field, render skip and loading states without copying the ROM are implemented.
2. RetroPal pins `f84b280` and ships its Android libraries since `e829d689`. For a later Blastcore `main`, move the pin, rebuild the Android libraries with RetroPal's build script, and run its Flutter, Python, notices and native checks and `scripts/probe_blastcore.py`. Pushing the libraries needs `lfs.github.com` among the cloud environment's allowed hosts, because Git LFS confirms each upload there. Rebase the Yage loader changes onto RetroPal’s `main` and push them, build the iOS frameworks from the pin on macOS with the latest stable Rust (1.100 or newer), and verify the new loader on both platforms. Repeat T4 and complete T3/T5/T6 qualification, including battery saves, FM audio, NTSC video, cheats, simulators, physical devices including 32-bit ARM TV, frame times on the slowest of them, and publisher sign-off.
3. Speed (M14k): continue with the candidates in `ROADMAP.md` ("M14k speed, next"), in order. Each must leave every frame identical (`scripts/check-exact.sh`), and no game may run more ARM64 or x86-64 instructions (`scripts/arm-count.sh` on every game).

Requested ROMs belong in `~/Downloads/retropal_test_roms`. Since 2026-12-04 that test set holds every Sega title requested below, except the Japanese Phantasy Star and Ys for the Master System (their USA versions are present). Its layout and the 10,000-frame sweep are in `docs/DIAGNOSTICS.md` ("Local test set").

  - Mega Drive: Sonic 1, Sonic 2, Phantasy Star IV, Wonder Boy in Monster World, SF2' Special Champion Edition, Virtua Racing, Super SF2, Sonic & Knuckles plus Sonic 3, Micro Machines 2.
  - Master System: Sonic, Phantasy Star (J), Ys (J), Micro Machines.
  - Game Gear: Sonic.
  - SG-1000: Flicky.

## Original implementation brief (2026-12-03)

These are the design notes used for the integration. Current status and pending checks are above.
1. Record the saves decision:
   - In `docs/RETROPAL.md`, update the contract rows "Battery saves … Verify in M14h" and the migration section.
   - In `ROADMAP.md` M14h, remove "SAVE_RAM byte for byte as GPGX". EEPROM support stays a feature.
2. **YM2413 (FM)**: write a new, independent `src/chips/ym2413.rs` and wire it into `src/sms/mod.rs`.
   - Chip: OPLL with 9 channels (6 plus 5 rhythm), one sample per 72 Z80 cycles (49716 Hz).
     - The instrument ROM is hardware data. Check the values against `core/sound/opll.c` (Nuked-OPLL) in the GPGX tree: `~/flutter_projects/yage/build/libretro-cores/genesis_plus_gx`.
     - Design notes: phase is 19-bit with 10-bit output, using a log-sin and exp table pair (output ±4084).
       - Carrier phase is `pg + 2*(mod>>1)`. Feedback is `(o0+o1) >> (9-FB)`.
       - MULT×2 table: 1,2,4,…,20,20,24,24,30,30.
       - KSL is OPL-style: `max(0, kslrom[f>>5]*2 - (8-blk)*16)`, shifted >>2 / >>1 / >>0 for KSL 1/2/3.
       - Total level: modulator TL×2; carrier volume×8 (units of 0.375 dB).
       - Envelope:
         - States are damp → attack → decay → sustain → release.
         - Release rate is 5 if SUS is set, else RR for sustained tones and 7 for percussive tones.
         - Only carriers release on key-off.
       - LFOs: AM is a 0..105 triangle stepped every 64 samples, using `>>3`. PM has 8 steps of 1024 samples, with depth from `fnum>>6`.
       - Rhythm: the HH/CYM phases keep running, with a 23-bit noise LFSR. Register mirrors: $19–$1F, $29–$2F and $39–$3F map to reg−9.
   - Mix: hold the latest FM sample into the 16-cycle PSG mix (`Sms::clock_audio`).
     - Scale melody ×1.95 against Blastcore's PSG, since a GPGX channel is ±2047×2 against a PSG channel of 4200 peak to peak, and Blastcore's PSG is 8191 peak to peak.
     - Rhythm is ×2 of melody. The FM status bit gates the output.
   - Ports (GPGX `memz80.c` semantics):
     - **Japanese SMS** decodes the full address. $F0 is address, $F1 is data.
       - $F2 write: the PSG is muted if `(d+1)&2`, FM status = `d&1`, and the register keeps `d`.
       - $F2 read returns `reg&3`, even with FM disabled (the register resets to 0).
       - Only $C0, $C1, $DC and $DD read the I/O chip; other ports read $FF.
     - **Export SMS**: FM writes go to ports $C0–$FF with `!(port&4)` (bit 0 selects data or address, bit 1 is status), with no PSG mute.
       - Read: `0xFF & (FM ? 0xF8|status : 0xFF) & (I/O enabled ? io : 0xFF)`.
   - Option `blastcore_ym2413` (auto, disabled, enabled). Auto means a Master System with region Japan NTSC.
     - GPGX also turns FM on for CRCs flagged `fm` in `sms_cart.c` game_list, for example Ys (J) 0x32759751 and many export titles. Decide whether to carry that list.
     - RetroPal's effective default is `disabled`.
   - Bump the SMS `STATE_MAGIC` to `\x07` and save the chip state. Add tests.
3. **NTSC filter** `blastcore_blargg_ntsc_filter` (disabled, monochrome, composite, svideo, rgb): an independent composite simulation that leaves the aspect unchanged.
4. Overscan and audio_filter are **not** needed. RetroPal only forces GPGX's defaults for them, so drop those pushes.
5. **RetroPal swap** (new branch from `ios-13-cores`):
   - `scripts/libretro_cores.json`: add a blastcore entry (repo `https://github.com/koundinyalanka1/blastcore.git`, ref `retropal-integration`) with an iOS framework `blastcore_libretro` and bundle `com.yourmateapps.retropal.blastcore`. Also update REQUIRED_CORES and the native notices (Apache-2.0).
   - `lib/core/core_catalog.dart`: `CoreRuntimeProfile._('blastcore', [sms, gg, md, sg1000], iosFramework: 'blastcore_libretro')`.
   - `lib/models/console_option.dart` (lines 449–520): rename the keys to `blastcore_*`.
   - `lib/models/core_runtime_profile.dart` (410–480): update the defaults.
   - `lib/services/emulator_service.dart` (3467–3497): drop ym2413_core, ym2612, enhanced_vscroll, overclock, overscan and audio_filter.
   - `native/yage_env_callback.c:829`: `is_multi_core` checks `genesis_plus_gx`.
   - Migrate `genesis_plus_gx_*` to `blastcore_*` in `_parseConsoleCoreOptions` (`lib/models/emulator_settings.dart`).
   - Update the Xcode embeds, Info.plist UTIs and RunnerTests.
   - Build the jniLibs (Git LFS) and iOS frameworks, then run flutter test, CTest and the python unittests.
6. After building, run `bash scripts/check.sh` and `scripts/check-mobile.sh`, add a ROADMAP log entry, then commit and push.
