# Blastcore 0.2.0-rc.1 qualification

[GitHub release](https://github.com/koundinyalanka1/blastcore/releases/tag/v0.2.0-rc.1) · [Source 8072ad2](https://github.com/koundinyalanka1/blastcore/commit/8072ad20cf2ff6f997952b63d167a360098ddd00) · [Installation](https://github.com/koundinyalanka1/blastcore/blob/v0.2.0-rc.1/packaging/INSTALL.md) · [Tag checks](https://github.com/koundinyalanka1/blastcore/actions/runs/51903377105)

This release candidate updates the YM2612 and YM2413 sound models and handles additional cartridge variants and stale-checksum hacks. It ships the libretro build with diagnostic parity mode disabled. Use your own games and, for Sega CD, your own BIOS. CHD and 32X remain unsupported.

## Packages

| Download | Requirements and test coverage |
| --- | --- |
| Linux x86-64 | glibc 2.34 or later. RetroArch 1.20.0, RetroPal native host and the 25-entry-point C smoke test. |
| Linux arm64 | glibc 2.34 or later. Native smoke test and ARM64 replay and timing checks. |
| Windows x86-64 | Microsoft Visual C++ x64 runtime. Native DLL load, callbacks, memory and replay checked in CI. |
| macOS universal | arm64 and x86-64 slices, ad hoc signature. Native smoke test on Apple silicon. No notarization. |
| Android | API 24 or later. arm64-v8a, armeabi-v7a and x86_64. Exports, dependencies, build IDs, 16 KB alignment and memory permissions checked. |
| iOS | iOS 15 or later. XCFramework with arm64 device and arm64 simulator slices. Embed and sign with the app at build time. |

Install the matching core and the accompanying `blastcore_libretro.info` in RetroArch's configured directories. RetroPal uses the same source revision with its own build, stripping and signing process. Its store app does not need runtime code downloads.

## Real games and upgrades

- The native RetroPal host played 50 games each on Mega Drive, Master System, Game Gear and SG-1000. For all 200, the same scripted input produced matching video, audio and work RAM after rewind and slot restore. Of those, 187 showed an input effect in the first window. The other 13 responded after longer warmups of 720, 1,520 or 3,000 frames.
- All 200 states saved by the previous RetroPal core at `f84b280` loaded in this build and produced identical output over two 120-frame replays. Back up states first. The new Mega Drive format is 20 and the 8-bit format is 14. Older builds cannot read them. GPGX states are incompatible.
- RetroArch 1.20.0 on Linux passed 12 save and load cases including Sonic 2, Sonic Blast, Sonic Chaos and Gulkave. Older RetroArch saves loaded and were resaved in the new formats for all four. Project fixtures covered Pico, CUE, ISO and multi-disc restoration. RetroArch ran under Xvfb with null audio. Separate native tests checked stereo sample counts.
- The 600-frame video, audio and memory traces matched across Linux x86-64 and ARM64 for all 200 cartridges. Compared with the previous pin, 49 Mega Drive and 11 Master System traces changed with the new chip models. No Game Gear or SG-1000 trace changed.

## Performance and audio timing

Median uncapped libretro frames per second are a measure of available CPU time. They exclude display, device sound output and app overhead. Each run used RGB565, 1,200 warmup frames and 1,200 timed frames with scripted controls. The reference is Genesis Plus GX `51348f6`. The ARM64 pass reversed the library load order for a second run and counts a win only when both passed.

| System | ARM64 Blastcore / GPGX | ARM64 wins | x86-64 Blastcore / GPGX | x86-64 wins |
| --- | ---: | ---: | ---: | ---: |
| Mega Drive | 3,344 / 2,504 | 50/50 | 2,518 / 1,898 | 49/50 |
| Master System | 12,245 / 7,931 | 50/50 | 12,877 / 10,844 | 42/50 |
| Game Gear | 13,995 / 9,082 | 50/50 | 11,500 / 7,802 | 50/50 |
| SG-1000 | 18,759 / 9,120 | 50/50 | 14,117 / 6,368 | 50/50 |

On Linux ARM64, Blastcore was ahead on all 200 games in both run orders. Across 480,000 timed frames there were no wall-clock or CPU budget misses, no audio or video delivery failures and a maximum sample timing error of 0.027743 ms.
The x86-64 pass reported no missed deadlines, absent video, missing audio or skipped input polls. Its maximum cumulative sample timing error was 0.027743 ms.

## Long comparison with Genesis Plus GX

Both emulators ran 10,000 scripted frames per game on the runtime source from `68e8fd2`. The release changes after that revision leave the emulator source unchanged. All 200 comparisons completed without a crash or timeout. These counts show how many games matched throughout the entire run under the project's video, audio and work RAM comparisons.

| System | Games | Video | Audio | RAM | All three |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mega Drive | 50 | 43 | 20 | 40 | 18 |
| Master System | 50 | 24 | 16 | 21 | 16 |
| Game Gear | 50 | 32 | 33 | 29 | 29 |
| SG-1000 | 50 | 20 | 20 | 19 | 18 |
| Total | 200 | 119 | 89 | 109 | 81 |

A single differing frame prevents a whole-game match. The audio comparison measures level and frequency bands. The timing checks above measure sample delivery against the core's video clock. They answer different questions. The project documents [deliberate hardware differences](https://github.com/koundinyalanka1/blastcore/blob/v0.2.0-rc.1/docs/DIAGNOSTICS.md#deliberate-differences-from-gpgx-51348f6).

The [follow-up audit](DIAGNOSTICS.md#auditing-the-119-cartridge-differences-in-020-rc1) reproduced all 119 differences. Enabling diagnostic reference behavior yielded 109 further matches. The ten remaining cases totaled 29 frames of audio differences at FM enable. The published binaries and the shipping counts above are unchanged. The subsequent TMS sprite status fix is on main.

## Remaining limits

These are scripted windows on hosted machines. Physical low-end phones and TVs, controller-to-screen latency, speaker latency, thermals, a signed app submission, commercial Pico and Sega CD games and a live RetroAchievements award remain unverified. The offline rcheevos memory and achievement tests passed on five systems. Results do not establish full game compatibility, exact GPGX output, or store approval.
