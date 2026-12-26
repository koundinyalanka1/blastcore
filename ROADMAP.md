# Roadmap: a portable Sega emulator in Rust

Build an independent emulator of the **hardware** that Genesis Plus GX targets, not a wrapper around the GX core. First ship a playable cartridge-based Genesis/Mega Drive; then share the proven components across the other systems. GX is a behavioral reference, not a source of implementation code. Its [upstream README](https://github.com/ekeeke/Genesis-Plus-GX/blob/master/README.md) describes its scope and license; the [libretro core guide](https://docs.libretro.com/library/genesis_plus_gx/) also covers Pico. 32X and Saturn are out of scope.

**Status (2026-12-03):** every system Genesis Plus GX covers except 32X is implemented end to end: Mega Drive/Genesis, SG-1000, Master System, Game Gear, Pico and Sega CD (user-supplied BIOS), with the GPGX peripherals. The core ships as a **libretro core** (RetroArch-tested, offline rcheevos-verified RetroAchievements memory maps) and as a **threaded player** with a C ABI, a Flutter plugin for Android, Android TV and iOS, local 8-player multiplayer and online rollback netplay. Open: commercial-game and live RetroAchievements qualification, iOS runs on a simulator or device (the simulator build now passes on macOS), real-controller and cross-device netplay tests, the remaining homebrew differences against GPGX listed at the [continuation point](#release-path-and-continuation-point), and [M14](#m14-ship-in-retropal-and-close-the-meaningful-gpgx-gaps): shipping in RetroPal in place of GPGX, with the rest of GPGX's user-visible features. Differential tooling is described in [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md).

**Release requirements:** a loadable libretro core with RetroAchievements verified in an achievement-capable frontend. Neither a passing CLI test nor an advertised capability flag satisfies them; live awards still need an authorized account and licensed game.

**Working rules:** work one accepted slice at a time from the continuation point, record each change with its check command, observed result and limitations in the development log, and keep the baseline (`scripts/check.sh`) independent of `local-media/`. RA means **RetroAchievements**; RetroArch is one frontend. Set up macOS or Linux with [docs/SETUP.md](docs/SETUP.md).

## First deliverable: headless bring-up (M0)

M0 remains the minimal smoke test. With no downloaded assets, `cargo run --offline` should boot from two big-endian 68000 reset vectors, execute `MOVEQ #-1,D0` and `NOP`, and finish with `PC=0000000C` and `D0=FFFFFFFF`. It should also load a flat user-supplied ROM, expose mirrored work RAM, and report unsupported opcodes or bus accesses rather than silently skipping them. **This is not yet a game player.**

## Implementation route

Each gate is an observable result, not just a module to create. M1–M8 are the path to the first Genesis release; later milestones expand the compatibility claim.

| Milestone | Build | Exit gate |
| --- | --- | --- |
| M1 · Bus and clock | Give the machine an integer master clock; schedule bus/device events without host time. Add word/long writes, memory-map decoding, PAL/NTSC profiles and timestamped bus traces. | A generated bus diagnostic verifies byte lanes, RAM mirrors and boundary accesses. Advancing the same number of ticks in different chunk sizes gives the same trace. |
| M2 · Motorola 68000 | Add effective-address decoding, flags, arithmetic, branches, stack, exceptions, interrupts and instruction timing. Replace starter diagnostics with hardware behavior where appropriate. | Run licensed instruction vectors for every implemented family. A tiny ROM writes a RAM signature, takes an interrupt and returns to the expected PC/SR. |
| M3 · Genesis VDP | Model control/data ports, VRAM/CRAM/VSRAM, planes, window, sprites, scrolling, DMA/FIFO and interrupt timing. Render scanlines from clocked state, not from host refresh. | A homebrew ROM draws a known tile and overlapping sprites. Compare framebuffer hashes and H/V interrupt positions in both PAL and NTSC. |
| M4 · Z80 and arbitration | Add a tested Z80, sound RAM, banked access, bus request/grant and reset handshake; schedule both CPUs against the same clock. | A 68000 diagnostic uploads a Z80 routine, releases reset and reads its RAM signature after regaining the bus. |
| M5 · Sound | Implement PSG tone/noise and YM2612 operators, timers and DAC. Timestamp register writes, mix and resample outside the chip models. | Fixed register scripts produce expected periods, timer events and sample counts. Compare waveforms with documented tolerances; changing host audio buffer size must not change emulated state. |
| M6 · Input and cartridges | Add region/version I/O, 3/6-button pad handshakes, cartridge headers, region selection, SRAM/EEPROM and bank switching. Keep storage I/O outside the core. | A controller diagnostic sees every scripted button, including six-button timeouts. Mapper tests select distinct banks and a battery save round-trips across restarts. |
| M7 · Playable libretro core | Provide the libretro C ABI around the same headless machine: frame stepping, video/audio/input callbacks, save RAM, serialization and achievement-visible memory. | Load the shared core in RetroArch and a second libretro frontend, play a redistributable fixture and pass the save/replay and offline achievement-memory checks below. |
| M8 · Genesis release | Package the core and its `.info` metadata for Windows, Linux and macOS. Qualify frontend interoperability, RetroAchievements, determinism and performance. | Require a recognized Genesis title and a legitimate award through a RetroAchievements-capable frontend. Publish the tested core/frontend versions, platform, game hash, mode and known failures; sustain real-time playback on a named host. |
| M9 · Sega 8-bit family | Reuse the Z80 and PSG; add SG-1000 video/memory, then Mark III/Master System Mode 4, mappers and optional FM. Add Game Gear viewport, palette, stereo and model-specific I/O. | A permitted diagnostic or homebrew title per model verifies memory mapping, video, audio and input; test documented backward-compatibility modes separately. |
| M10 · Sega/Mega CD | Build on M1–M8: sub-68000, gate array, word/program RAM arbitration, CD controller, sector timing, graphics ASIC, PCM/CD-DA and backup RAM. Start with one disc format and explicit BIOS/region selection. | With a user-provided matching BIOS, boot a homebrew disc, verify sector checksums, play an audio track, and resume a save state across a seek. Never distribute firmware. |
| M11 · Special hardware and peripherals | Track features by target: Genesis SVP, lock-on and unusual boards; Pico pen/page input and ADPCM; multitaps, mice, light guns and 8-bit accessories. Record unsupported variants explicitly. | Every claimed device has an input/register trace or permitted test title and a reproducible pass criterion. Matrix rows without evidence remain unsupported. |
| M12 · GX-scope release | Pin the reference version and settings for differential runs. Triage mismatches against hardware documentation or captures rather than copying reference quirks. Package supported hosts and document media formats and limitations. | Re-run the published matrix from a clean checkout; release binaries, fixture provenance and known deviations together. Claim compatibility only for measured systems and features. |

## Work packages for the remaining milestones

These are **planned** tasks, not supported features. The critical path to a playable Genesis is: execute a small boot program → draw a frame → respond to input and produce sound → replay the same session from a save state → qualify a release. Video port tests, Z80 instruction tests, and sound-register scripts can start independently. Integrate each through the machine bus and clock before counting it as working in a game. The other Sega systems do not block the first Genesis release.

### M2: finish the 68000 in reviewable slices

M2e is retained below as an implemented regression baseline; M2f is the next
implementation slice. All later rows remain planned until their evidence exists.

| Order | Scope | Evidence needed to close the slice |
| --- | --- | --- |
| M2e · Pointer moves (implemented) | `MOVEA.W/L`, `(An)` and `(An)+` are present. Keep source resolution separate from destination resolution when the same register appears twice. | Preserve the four M2e acceptance regressions. Compare the copy loop's destination bytes, final pointers and ticks, not just its final PC. |
| M2f · Remaining addresses | Add predecrement, absolute-short, displacements, brief index and PC-relative modes. Define which modes each operand size and instruction may legally use; do not silently accept later 68020 encodings. | Table-driven cases cover negative displacements, sign extension, A7 alignment and a transfer across the 24-bit boundary. A trace shows which address was used and when its register changed. |
| M2g · Instruction families | Track legal base-68000 encodings by family. Bring up compare/test and arithmetic first, then shifts/bits, jumps, multi-register transfers and the remaining system instructions. | For each family, use a licensed vector or independently derived case with initial registers, memory, flags and cycles. Include zero, carry/borrow, overflow, and a register or flag that must **not** change. Keep untested encodings visible. |
| M2h · Faults and timing | Separate legal-but-unimplemented instructions from hardware illegal-instruction traps. Replace host diagnostics with hardware bus/address-error frames only when the frame format, stacked PC and transfer order are specified. | Force an odd fetch, a second-word fault and an exception-entry fault. Compare the frame bytes, prior writes, vector fetch and resulting CPU state against an independent reference. Keep the existing IRQ/`RTE` diagnostic green. |

### M3–M6: integrate the Genesis hardware

| Work package | Build order | Integration check |
| --- | --- | --- |
| M3a · First pixel | Implement the VDP control-word latch, address selection, data port and auto-increment before rendering. Then load a two-color tile and a palette through ports, not by editing video memory in a test. | A headless ROM draws a known pattern. Check selected pixel coordinates and a frame hash; a mismatch should distinguish wrong memory contents from wrong rendering. |
| M3b · Raster timing | Add plane/window priority, then sprite overlap and limits. Schedule scanlines, H/V interrupts, FIFO and DMA on the master clock. | Change a register partway through a frame and record the first affected line. Replay DMA and interrupt events with one-tick and larger budgets in each region; compare within the **same** region. |
| M4 · Second CPU | Test the Z80 on isolated memory first. Then connect sound RAM, reset, bus requests and its banked window. Specify ordering when both CPUs have an event at the same tick. | The 68000 uploads a Z80 routine, grants it the bus, and later reads its signature. Trace the grant and first Z80 fetch; a denied transfer must not appear as completed. |
| M5 · Audible output | Start with one PSG channel, then noise, YM2612 key-on/envelopes, timers, DAC and the mixer. Feed the core timestamped writes independently of an audio device. | With output set to 48 kHz and a zero initial sample phase, one emulated second produces 48,000 stereo frames. Compare sample counts and timer events exactly across buffer sizes; document tolerances separately for hardware waveform comparisons. |
| M6 · Interaction and persistence | Add three-button input and region identification before the six-button handshake. Prove one mapper and one save device independently before expanding board support. | Replay timestamped presses, including a handshake timeout. Write distinct values in two banks, restart the machine, reload the battery save and check both mapping and contents. A bad save must not overwrite a good one. |

### M7–M8: libretro and RetroAchievements release checks

**Existing M7a foundation:** the optional `libretro` feature, ABI declarations,
Rust callback tests, C dynamic-loading smoke test and diagnostic `.info` metadata
are present. They expose raw work RAM but explicitly disable achievements. Video
is black, audio is silence and input is only polled. Retain this foundation and
integrate the real devices; do not rebuild it or count it as a playable M7 core.

1. **Load the actual library.** Keep the Rust machine independent of libretro; put the C ABI in a thin `cdylib` adapter. Package `*_libretro.dll`, `*_libretro.so` or `*_libretro.dylib` with a matching `.info` file and a distinct core name. Start an offline ABI smoke test alongside M2: resolve the required `retro_*` symbols and exercise init → content load → run → reset → unload → second load → deinit. Reject invalid content cleanly; optional environment callbacks may be unavailable, and Rust panics must not cross the ABI.
2. **Play and replay.** Each `retro_run` advances one emulated frame, polls frontend input and delivers video and PCM using the reported geometry, region timing and sample rate. Boot a redistributable game in RetroArch and a second frontend; record the first input response and audio output. Compare 120 frames of replay through `retro_serialize`/`retro_unserialize` against the headless runner, including pending device events. Check battery-save persistence separately from save states. Run replay tests outside Hardcore mode.
3. **Prove the achievement memory contract offline.** Expose stable `RETRO_MEMORY_SYSTEM_RAM` and, where present, `RETRO_MEMORY_SAVE_RAM` via `retro_get_memory_data`/`retro_get_memory_size`. Publish system-specific descriptors with `RETRO_ENVIRONMENT_SET_MEMORY_MAPS`; advertise `RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS` for verified configurations. Test pointers and sizes after reset and state restore, and fresh mappings after unloading/reloading content. Genesis has 64 KiB of work RAM, not a separate RAM bank per bus mirror. Use the existing `RUST` diagnostic: compare even/odd byte reads at achievement offsets `$FFFE/$FFFF` and `$0000/$0001` against a pinned, supported reference core. Existing Genesis sets depend on byte-lane conventions; an endian flag or a correct 68000 word read alone is not proof. A local achievement condition must trigger on the expected emulated frame through the frontend-facing map, with no account, network or award submission.
4. **Verify a real achievement end to end.** The frontend handles game hashing/identification, login, achievement evaluation, notifications and submission; the emulator supplies the correct content and live memory. With authorized media matching a published set and an opt-in test account, use normal gameplay in RetroArch to earn a known achievement in Casual/Softcore mode. Verify the game/set ID and that the award persists after restarting the frontend. Record versions, content hash, achievement ID and mode, never credentials. If that check cannot be run, mark it **not run** and leave M8 open. Frontends without achievements must still play normally.
5. **Qualify Hardcore and distribution separately.** Verify the frontend enforces Hardcore restrictions on state loading, rewind and cheats; do not add core options that bypass them. A successful Casual unlock does not establish official core approval, Hardcore eligibility or leaderboard support. Confirm the applicable RetroAchievements support status before advertising those modes. Run the offline suite on all three target OSes and measure sustained playback/underruns on a named host; offline ABI tests do not replace a real frontend run.

Integration references: [libretro core API](https://docs.libretro.com/development/cores/developing-cores/), [libretro memory monitoring](https://docs.libretro.com/guides/memorymonitoring/), [Genesis byte-lane compatibility discussion](https://github.com/RetroAchievements/rcheevos/issues/302), [RetroAchievements emulator support](https://docs.retroachievements.org/general/emulator-support-and-issues.html) and [Hardcore requirements](https://docs.retroachievements.org/general/hardcore-compliance-requirements.html).

### M9–M12: expand without losing the Genesis baseline

For each additional system, repeat frontend loading, content identification and achievement-memory checks against **that system's** map and an available published set. In particular, verify disc/playlist identification for Sega CD rather than reusing a cartridge hash. Record systems with no published set or no verified integration separately; a Genesis pass does not establish achievement support for them.

| Milestone | First useful slice | What unlocks the next claim |
| --- | --- | --- |
| M9 · 8-bit family | Reuse the tested Z80/PSG, but give each machine its own memory map and video mode. Start with an SG-1000 boot; next add Master System Mode 4 and mappers; then Game Gear palette, viewport and stereo. | Keep a separate model/region row for each diagnostic. A Master System pass is not a Game Gear or backward-compatibility pass. Re-run the Genesis suite after shared-chip changes. |
| M10 · CD | First parse a synthetic mixed-mode disc and verify track boundaries, sector contents and seeks without firmware. Next connect the sub-CPU and shared RAM, then the CD controller, PCM/CD-DA and backup RAM. | Run the boot and mid-seek restore checks only with an authorized BIOS and test disc. If media is unavailable, report **not run** for boot; a passing parser test cannot substitute for it. |
| M11 · Boards and peripherals | Choose one device with an available diagnostic. Implement its bus/input behavior independently: for example, a bank change, a Pico pen/page transition or a multitap port selection. | Record the device revision, input sequence and observed register response. Re-test a base machine with the device absent before claiming support. |
| M12 · Distribution | Freeze the claimed system/format list, fixture manifest, reference settings and known deviations. Audit distribution rights for dependencies and fixtures before packaging. | From a clean checkout, reproduce the matrix; unpack each release artifact and run its smoke test. Publish checksums and distinguish verified, failing and untested combinations. |

### Evidence to leave for the next session

For each slice, record **fixture and provenance → initial model/region/state → input or tick budget → expected vs. observed result → exact reproduction command**. If a comparison fails, attach the first differing bus event, scanline or audio sample rather than only a screenshot. Do not replace a failing expected value with the emulator's current output without independent evidence. End the handoff with one next unblocked test and the hardware gap it closes; use [AGENTS.md](AGENTS.md) for the current offline verification commands.

### Release dependency order and evidence matrix

M2 completion unlocks reliable cartridge boot; M3–M6 integrate through M1's clock
and bus. M7a ABI checks can run now, but M7 gameplay depends on working CPU, video,
sound and input. M8 depends on M7 plus frontend memory parity, authorized live RA
verification and platform qualification. M9–M11 expand only after preserving the
Genesis baseline; M12 closes the measured scope, not assumed GX parity. Do not
assign calendar promises until each predecessor's hardware gaps are measured.

Maintain one evidence row per model/region/frontend/platform and media revision:

| Claim | Current status | Evidence required for release |
| --- | --- | --- |
| Headless Genesis bus and 68000 | Implemented; every ordinary SingleStepTests case | Exact signatures, pointer/IRQ regressions and clock-chunk equivalence on Linux. |
| Libretro ABI | Implemented; playable | All mandatory symbols loaded and called from C, lifecycle/reentry and memory-lifetime regressions. |
| Genesis video/audio/input | Implemented; GPGX homebrew sweep (M8) | M3–M6 chip diagnostics and a permitted interactive fixture. |
| Playable libretro Genesis | RetroArch headless pass; second frontend not run | RetroArch plus a second frontend, synchronized video/audio/input, battery save and 120-frame state replay. |
| RetroAchievements offline mapping | Pass (rcheevos, all systems) | Pinned reference comparison for byte lanes and a local condition at the expected frame. |
| Live Casual/Softcore achievement | Not run | Authorized game hash, set/achievement ID, versions, award persistence and opt-in account; no credentials in evidence. |
| Hardcore / leaderboards | Not verified | Separate policy/support eligibility and frontend restriction checks; no inference from Casual success. |
| Windows/Linux/macOS release | Linux and macOS build and pass the baseline; Windows not built; none qualified | Native artifacts and `.info`, clean-install frontend runs, checksums and measured real-time performance. |
| Additional Sega systems | Implemented (M9–M11); SMS sweep M9e | Separate M9–M11 fixtures, content identification, mappings and compatibility rows. |

Every future matrix row must contain fixture source/license/hash, expected and
actual output, exact command or manual steps, core/frontend versions, host,
region, status (**pass**, **fail**, **not run**) and a link to retained evidence.
Offline CI never supplies a live award or desktop-playability result. A release
must document save-state format/version handling, supported media and mapper
limits, known failures, source/dependency licensing and artifact provenance.

## M14: ship in RetroPal and close the meaningful GPGX gaps

RetroPal, the user's Flutter libretro frontend for Android, Android TV and iOS,
replaces Genesis Plus GX with Blastcore's libretro core (`blastcore_libretro`)
for the Mega Drive/Genesis, Master System, Game Gear and SG-1000.
[docs/RETROPAL.md](docs/RETROPAL.md) records the decision, the build and option
contract, the test tiers T0–T6 and the gates G1–G4. This section tracks the work.

**Scope.** Blastcore does what GPGX does wherever a user can see or use the
difference: options, cheats, saves, filters, sound, peripherals, mappers and
Sega CD features. It does not copy GPGX's internal choices or its workarounds
([not planned](#not-planned-for-m14)). RetroPal's options are mandatory, so gate
G2 needs M14c–M14g. Each slice lands with tests in this repository; anything
that needs a real ROM, RetroPal or a device is qualified in M14o.

| Slice | Work | Pass criterion | Status |
| --- | --- | --- | --- |
| M14a · Plan | `docs/RETROPAL.md`: decision, contract, tiers, gates and the RetroPal change list. | The user accepts the plan. | Done 2026-12-03 |
| M14b · RetroPal artifacts | `Makefile.libretro` and `scripts/build-libretro.sh` accept RetroPal's make variables. `scripts/check-mobile.sh` repeats RetroPal's ELF and Mach-O checks, including its armeabi-v7a store-multiple scan. | `bash scripts/check-mobile.sh` passes for arm64-v8a, armeabi-v7a, x86_64, iOS device, iOS simulator and the host. | Done 2026-12-03 |
| M14c · Core options | Declared through `SET_VARIABLES` or `SET_CORE_OPTIONS_V2` as `blastcore_<GPGX suffix>` with GPGX's values: `system_hw`, `region_detect`, `vdp_mode`, `aspect_ratio`, `left_border`, `gg_extra`, `no_sprite_limit`. A model or region change rebuilds the machine and keeps battery RAM and the memory pointers a frontend holds. | A libretro test per option; foreign states rejected; replays deterministic. | Done 2026-12-03 |
| M14d · Cheats | GPGX's seven code formats. ROM codes patch the Mega Drive ROM in place, or each Master System ROM read while the compare byte matches. RAM codes, and Sega CD PRG-RAM and word RAM codes, are written every frame. | Decoding identical to GPGX's decoder (`scripts/check-gpgx-cheats.sh`); unit and libretro tests. | Done 2026-12-03; a real-game check per format is in M14o |
| M14e · Frameskip | `frameskip` (disabled, auto, manual) and `frameskip_threshold` through the audio buffer status callback; minimum audio latency; `GET_AUDIO_VIDEO_ENABLE`. | Skipped frames present no pixels; the callback is dropped when frameskip is off. | Done 2026-12-03. Since 2026-12-05 a skipped frame is run without drawing (M14k) |
| M14f · Video options | LCD ghosting and independent NTSC monochrome, composite, S-video and RGB filters with GPGX output widths. | Pixel, geometry and option-change tests. Physical TV throughput is T6. | Implemented. RetroPal drops the default overscan push. |
| M14g · Sound options | YM2413 FM on Master System and Mark III, including Japanese ports, export board, instrument ROM, user patches and rhythm. | Authored test ROM, register scripts and state replay. Real-game listening is M14o. | FM implemented. RetroPal drops its default audio filter push. Other mixer options are outside the swap. |
| M14h · Saves | Blastcore keeps its native battery and state formats. RetroPal preserves legacy files separately. Serial EEPROM boards (24Cxx I2C: X24C01, X24C02, 24C02, 24C04, 24C08, 24C16, 24C65 across EA, Sega, Acclaim 16M/32M and Codemasters mappers + header fallback), saved through `SAVE_RAM`. J-Cart (two extra pads on the cartridge). | Native battery round trips on real SRAM and EEPROM games (T3) and authored EEPROM protocol tests. | Core I2C EEPROM, J-Cart and cartridge SRAM DB implemented and verified on authored tests and 25 commercial ROMs (Mega Drive state v17); on-device RetroPal persistence qualification is in M14o |
| M14i · Cartridges and boot | Extensions `mdx` (decoded), `68k`, `sgd`, `bms`. Master System mappers: the Korean boards, MSX 8 KiB, 4-Pak All Action, Zemina and the rest of GPGX's list; SG-1000 RAM expansion boards. SVP (Virtua Racing). Lock-on: Sonic & Knuckles (`sk.bin`, `sk2chip.bin`), then the Game Genie and Action Replay devices (user-supplied ROMs). Realtec and the unlicensed Mega Drive mappers and protection chips GPGX handles. The `bios` option (TMSS, Master System and Game Gear BIOS from the system directory). `system_hw` details: Master System cartridges on a Mega Drive (Power Base Converter), Game Gear in Master System mode, Master System 1 and Mark III VDP differences. GPGX's ROM database (PAL-only titles, region, FM and peripheral detection). | An authored or permitted test per board; the same database decision as GPGX per listed checksum; S&K lock-on boots with the user's files. | SVP done 2026-12-05: Virtua Racing (all three dumps) identical to GPGX over 10,000 frames. The rest open |
| M14j · Input options | `gun_input` touchscreen (the pointer aims and fires light guns, which phones need), `gun_cursor` crosshair, `invert_mouse`, and GPGX's per-game light-gun offsets. | libretro tests with pointer input; the crosshair is drawn at the aim point. | Core and RetroPal touch forwarding complete and verified in T4/T5 (Android emulator, iPhone & iPad simulators, 2026-12-06). Physical-device gameplay (T6) remains open. |
| M14k · Speed and render modes | Skip VDP rendering on frames that frameskip drops, keeping the sprite overflow and collision flags. Load states without copying the cartridge ROM, since rewind loads one every few frames. Cut the frame time for low-end Android and 32-bit ARM TVs without changing any output. `render` double field (interlace mode 2 at 448 lines). `overclock` 100–500%. | A run with skipped frames leaves RAM and state identical to a fully rendered run; state load time measured before and after; speed-ups identical in every output bit (`scripts/check-exact.sh`); interlace output height; overclock stays deterministic. | State loads copy no ROM (Mega Drive save 6–11 µs, load 14–21 µs). Mega Drive frame time halved with identical output (2026-12-05), then cut again from 2026-12-15 to 2026-12-18 with every frame and state identical: against `0198c3c`, seven games run 3% to 62% fewer ARM64 instructions per frame, and RetroPal ships that build (`0b857b3`) since its `9d5fdb9`. Skipped frames run without drawing, with every frame's state identical to a drawn run (2026-12-05). `blastcore_render=double field` (448/480 lines), filter/pack optimizations (−28% to −33% filter cost), RetroPal UI exposure, and Sonic 2 / T5 emulator & simulator verification done 2026-12-06. Open: physical TV/device checks (T6), `overclock`, and the speed candidates at the continuation point |
| M14l · Sega CD extras | CHD images; `m3u` playlists and the disk control interface; `system_bram` (per BIOS or per game), `cart_bram` and `cart_size` (backup RAM cartridge); `cdda_volume`, `pcm_volume`; `add_on` (MegaSD/MSU-MD CD audio for cartridge games); the M10 gaps real discs need (mode-2 sectors, subcode, 1M dot and cell views). CHD needs a dependency decision first: the crate has none, so either an in-tree reader or a reviewed pure-Rust crate under a compatible licence. | Synthetic discs and playlists; backup RAM file names and contents as GPGX; MSU-MD with an authored test. | Libretro M3U and disc controls tested in RetroArch on 2026-12-12. Remaining formats, options and RetroPal checks open. |
| M14m · 44.1 kHz output | Resample the mix to 44.1 kHz in the libretro core. | Needed only if T5 shows Android or iOS mishandling the native rates (53,267 Hz Mega Drive, 44,744 Hz Master System). | Not needed per T5 (2026-12-06): Android OpenSL ES (`SLPlaybackRateItf`) and iOS CoreAudio (`AudioConverter`/`AudioQueue`) both play native 53,267 Hz and 44,744 Hz cleanly with 0 underruns/errors; kept only as a T6 32-bit TV contingency. |
| M14n · RetroPal branch | The RetroPal change list in docs/RETROPAL.md. Also confirm that RetroPal keeps cheats identical on both netplay devices (or disables them there) and blocks them in RetroAchievements hardcore. | RetroPal's T4 suites pass on the branch. | Integrated on `blastcore-integration` (T4: 1,247 Flutter, 123 Python, 14 CTest passed; T5 Android emulator & iPhone/iPad simulators passed 2026-12-06). RetroPal's `main` carries the integration, pins `0b857b3` and ships its Android libraries since `9d5fdb9` (2026-12-18; T4: 1,229 Flutter, 151 Python, 15 CTest passed). Two-device netplay and T6 physical devices remain open. |
| M14o · Qualification and release | T3 differential on real ROMs (frames, RAM, `SAVE_RAM`, a known code per cheat format); the T5 checklist on the Android emulator and iOS simulator; T6 devices, including a 32-bit ARM TV; the publisher's rights sign-off. | Gates G3 and G4. | T5 passed on Android 16 arm64 emulator, iPhone 18 Pro and iPad Pro 13-inch (M5) simulators (2026-12-06). T6 physical devices (phone, iPhone, iPad, 32-bit ARM TV) remain open, and RetroPal has not yet packaged the iOS frameworks of its current pin (`0b857b3`), whose artifacts Blastcore's CI builds and checks. |

**Order of work.** M14f and M14g complete RetroPal's option set (G2). Then come
M14h (EEPROM blocks G3) and the M14k render skip, both done. M14n is in RetroPal's `main`. M14o needs physical devices and the publisher’s sign-off. M14i and M14l continue GPGX parity after M14j; M14m happens only if T5 needs it.

### RetroPal graphics, gameplay and audio quality plan

Compare each candidate with the currently pinned Blastcore build in the same
RetroPal build, on the same device, using the same ROM, input recording, display
mode and audio route. Record the core and frontend revisions. Use GPGX to
investigate emulation differences. Use the device comparison to judge what the
player sees, hears and feels. The thresholds below are proposed release targets.

| Order | Work | Acceptance evidence |
| --- | --- | --- |
| 1. Recover interlaced picture detail (M14k) | Add opt-in `blastcore_render=double field` and retain the `single field` default. Combine successive fields for 448- or 480-line output. Expose the choice in RetroPal’s Mega Drive Console Options when it pins the supporting core. | An authored pattern places distinct colours on known even and odd rows. Check both field orders, mode changes, skipped frames and rewind. Check that the original display aspect, audio sample count, game RAM and input replay agree across modes. Capture Sonic 2 split-screen in motion as well as stills to judge detail and combing. |
| 2. Tune scaling and frame pacing | Compare RetroPal’s existing nearest and sharp-bilinear paths at phone, tablet and 1080p TV sizes. Use scrolling tiles, small text and Game Gear sprites. Measure the cost of NTSC, LCD and double-field options separately before choosing device defaults. | Save matched screenshots and scrolling captures. Check pixel aspect, cropping, text legibility and shimmer. Record p95/p99 frame time, presented and skipped frames after warm-up. Target p99 emulation plus presentation work below one native frame period in the default profile, including on the 32-bit TV. |
| 3. Improve controls and gameplay | Route Sega touchscreen coordinates through RetroPal’s displayed game rectangle, including rotation and letterboxing. Check Bluetooth and wired pads, D-pad menu navigation, two-player routing and reconnect on TV. Investigate the Lethal Enforcers II RAM difference starting at frame 803 with the recorded gun input. | Verify corner and centre hits, trigger release, both Justifiers and independent player inputs. Compare input-to-first-visible-response against the pinned build on the same display. Replay the same inputs through save/load and rewind. Complete the existing ten-minute two-instance netplay check. |
| 4. Qualify audio fidelity and continuity | Capture PSG, YM2612, YM2413 and Sega CD PCM/CD-DA scenes, including quiet notes, percussion and stereo transitions. Compare pitch, channel balance and audible-band spectra at matched loudness. Measure the native-rate mix through the Android and iOS output paths before deciding on a 44.1 kHz option (M14m). | Record underruns, clipping and start/end A/V offset during a 30-minute session at native speed. Target zero sustained-play underruns, no new clipping and drift under one video frame. Check pause/resume and audio-route changes separately. Use level-matched listening to review audible differences before changing mixer defaults. |

**Device release gate (M14o).** Run the shared boot, input, video, audio and
save/reload checks in RetroPal on an Android emulator and an iOS simulator.
Then run release builds on an arm64 Android phone, iPhone, iPad and Android TV,
including a 32-bit ARM TV. Use touch and a rotated viewport on mobile, and a
controller throughout the TV session. Record device, OS, refresh rate, audio
route, warm-up, frame times, input latency, underruns and thermal slowdown for
each run. Physical-device results determine which enhancements ship enabled
on each platform. Build artifacts and host checks cover packaging separately.

### Not planned for M14

These GPGX options choose between implementations or work around broken
software. They are not features a player needs, so Blastcore leaves them out and
RetroPal stops pushing the ones it sets.

- `ym2612` and `ym2413_core` choose between the MAME and Nuked chip emulators.
  Blastcore has one YM2612 and will have one YM2413. A model 1 / model 2 sound
  choice (YM2612 or YM3438) can be added if users ask for it.
- `enhanced_vscroll` and `enhanced_vscroll_limit` are a column-scroll
  enhancement; RetroPal pins them off.
- `force_dtack` and `addr_error` turn off hardware lock-ups and 68000 address
  errors for ROM hacks made on lax emulators. Address-error exceptions are an
  open M2 gap; if implementing them breaks ROM hacks, revisit `addr_error`.
- `cd_latency` and `cd_precache` switch CD access-time emulation and image
  preloading. Blastcore always emulates access time and reads the image on
  demand.
- `show_advanced_audio_settings` only shows or hides M14g's per-channel volumes.

## Boundaries that keep the work testable

- The library owns cartridge bytes, buses, chips and emulated time. The CLI or future frontend owns files, wall time, windows and audio devices. Tests can drive the same core with no display or sleeps.
- Start with generated bytes and redistributable diagnostics. Record license, content hash, region, input sequence and expected result for every shared fixture. Keep personal cartridges, discs, firmware and saves outside Git.
- On a mismatch, capture the first differing instruction, bus event, scanline or sample. Reduce it to a small regression before changing the core. Keep strict starter errors distinct from real hardware exceptions and open-bus behavior.

## Development log and continuation point

| Increment | Decision and observed result | Reproduce |
| --- | --- | --- |
| M0 · Headless starter | Built the independent cartridge bus, reset path, two-instruction demo and CLI. The demo retired two instructions and six initial core tests passed. | `cargo test --locked --offline`; `cargo run --locked --offline --quiet` |
| M1a · Bus writes | Added aligned big-endian word writes and high-word-first long writes. Odd addresses fail before mutation. A long write at `$FFFFFE` commits its first word to RAM, then faults on ROM at `$000000`; it is two bus transfers, not an atomic store. Three new regressions initially failed to compile because the write APIs were absent. All four `bus_` tests now pass on local Ubuntu Linux. Windows GNU linked the new tests but Windows denied launching the executable; no permissions were changed. | `cargo test --locked --offline --lib bus_` |
| M1b · Clock and tracing | Added NTSC/PAL oscillator profiles, an integer master tick counter, and a streaming trace of successful CPU bus transfers. No trace storage or wall clock is required. A slot completes every four CPU cycles (28 master ticks); reset is already complete at tick zero. Split budgets and instruction stepping share the same scheduler. The original demo's opcode reads occur at ticks 28 and 56 in both regions. All 12 core tests passed on Linux, including overflow and fault boundaries. | `cargo test --locked --offline --lib clock_` |
| M1 gate / M2a · Data transfer | Implemented `MOVE.B/W/L` for immediate, data-register and absolute-long sources, with data-register and absolute-long destinations. Opcode, extensions and data transfers run in separate slots. Four red CPU tests now pass, including a second-word store fault. The original signature ROM retired three instructions in 476 ticks, with 17 transfers and `RUST` in RAM and D1. The trace matched one-tick-at-a-time execution in both regions. All 17 tests passed on Linux. | `cargo test --locked --offline`; `cargo run --locked --offline -- --diagnostic --trace` |
| M2b · Counted loops | Added register-direct `ADDQ/SUBQ.B/W/L`, `BRA` and all fourteen `Bcc` conditions for short and word displacements. The scheduler now distinguishes internal delays from bus transfers: a taken branch costs 10 CPU cycles; an untaken short/word branch costs 8/12. Four red tests now pass. A three-iteration decrement loop retired eight instructions in 336 master ticks, ending at PC `$10` with D0 zero and Z set, with identical traces across tick budgets. | `cargo test --locked --offline --lib control_` |
| M2c · Subroutine stack | Added short/word `BSR` (18 CPU cycles) and `RTS` (16). Return addresses are 32-bit big-endian values on A7. The starter commits SP and PC at retirement; a fault does not undo earlier successful RAM transfers. Three red tests now pass, including nested calls, a backward call from RAM, and stack bus faults. Nested calls restored the original SP and returned to the caller; the test finished at tick 532. Linux Clippy passed with warnings denied. | `cargo test --locked --offline --lib stack_` |
| M2d · Interrupt/return diagnostic | Added interrupt lines, autovectors 25–31, six-byte supervisor frames, user/supervisor A7 banking, `MOVE #imm,SR`, privilege vector 8 and `RTE`. A level-4 request during a store was deferred until `RUST` was in RAM. The handler returned to `$10E` with the original SR and SP; the resumed program reached `$110` at tick 812. Five IRQ tests pass. Reviewing the 68000 manual caught an edge case: a held level 7 also retriggers if `RTE` lowers the mask below 7. A regression failed before that correction and passes after it. | `cargo test --locked --offline --lib irq_` |
| M2g · Full 68000 interpreter (standalone) | Added `cpu::m68000`, a complete independent 68000 interpreter behind an `M68kBus` trait, plus `state` serialization primitives. It implements the documented opcodes, effective-address modes, exceptions, trace, interrupts and cycle timing. The MIT-licensed SingleStepTests/m68000 v1 vectors (127 files, run outside automation) contain 261,894 cases without address errors. Of these, 260,664 match final state and 259,129 also match cycle counts. STOP is the only family with state mismatches. Remaining gaps: STOP mismatches 1,230 cases on PC; CHK and some Bcc timings are off by 2–4 cycles; address-error stack frames match only 4,650 of 55,606 cases. Not yet wired into `Machine`; the legacy starter CPU still drives the CLI and ABI checks. | `SST_M68000=local-media/m68000-tests/v1 cargo test --offline --release --lib m68000_vectors -- --ignored --nocapture` |
| M4a · Z80 interpreter (standalone) | Added `cpu::z80` behind a `Z80Bus` trait. It covers all documented and undocumented opcodes (CB/ED/DD/FD/DDCB), undocumented X/Y flags, IM 0/1/2, NMI, the one-instruction delay after `EI`, HALT, block transfers, T-state timing and save state. Four automated unit tests pass: LDIR timing, DAA with IX halves, IM 1 acceptance and a state round-trip. With the redistributable zexdoc/zexall exercisers (run outside automation), every test group printed OK, with no ERROR lines; each run took about 39 s in release. Not yet wired to a Genesis bus. | `cargo test --offline --lib z80_`; `ZEX=local-media/z80emu/testfiles/zexall.com cargo test --offline --release --lib z80_zex -- --ignored --nocapture` |
| M3–M6a · Genesis system (first pass) | Added `genesis::Genesis`, which wires the new 68000 and Z80 to a 64 KiB work RAM stored in GPGX byte order, plus 8 KiB Z80 RAM, Z80 bus request/reset/bank, VDP, SN76489 PSG, YM2612, I/O and cartridge. VDP: ports, DMA (68000/fill/copy), HV counter, H/V interrupts, planes, window, sprites, shadow/highlight, H32/H40 and V28/V30. YM2612: operators, envelopes, LFO, timers, channel 3/CSM and DAC. Pads support the 3- and 6-button protocols. Cartridges support SMD deinterleave, header regions, SRAM and the SSF2 mapper. The scheduler interleaves per scanline and outputs audio at the YM rate. The authored `tests/roms/genesis_smoke.s` ROM renders CPU- and DMA-written tiles and a sprite. It also counts VBlanks, reads pad 1, starts a Z80 program and plays a PSG tone. Seven unit and ROM tests pass, including deterministic save-state replay. Gaps: SSG-EG, I2C EEPROM, exact DMA bandwidth, mid-line raster effects, interlace output (only one field per frame) and Mode 4 inside the Genesis VDP. Still not compared against GPGX frames. | `cargo test --offline --lib genesis`; `bash scripts/build-roms.sh` |
| M7b · playable libretro core | Rewrote `src/libretro.rs` on top of `genesis::Genesis`. Video is XRGB8888, with RGB565 and 0RGB1555 fallbacks, at the live 256/320 x 224/240 size. Audio is the YM2612+PSG mix at 53,267 Hz. Pads use the GPGX RetroPad layout, with input descriptors and a 3/6-button device switch. `SAVE_RAM` is 64 KiB of cartridge RAM. Save states are fixed-size and versioned, and RAM pointers stay stable across load. NTSC/PAL region and timing are reported. RA memory follows GPGX: no memory maps, little-endian-word work RAM at RA `$000000` and SRAM at `$010000`. `SET_SUPPORT_ACHIEVEMENTS` is true. `tests/libretro_smoke.c` is a 25-symbol C frontend that plays the smoke ROM and checks pixels, about 53.3k audio frames per 60 frames, Start input, SRAM and serialize/unserialize replay. `scripts/check-rcheevos.sh` builds rcheevos, maps memory with `rc_libretro` (Mega Drive) and awards `0xH0000>=30` on frame 30. Gaps: not yet run in RetroArch, no core options, no commercial-game RA qualification. | `bash scripts/check.sh` (includes both C checks) |
| M8a · GPGX differential | `tests/core_diff.c` and `scripts/check-gpgx-diff.sh` (optional; skips without a locally built GPGX core) run one ROM in both libretro cores. They compare every frame at 3 bits per channel and the 64 KiB work RAM. `Genesis::run_frame` now uses the GPGX frame phase: the VBlank line first, then active display. Smoke ROM, 300 frames: 299 frames are pixel-identical. Frame 1 differs because GPGX shows the power-on Mode 4 256x192 screen, which needs Mode 4 inside the VDP. RAM differs only in the VBlank counter, which is one ahead: our first VINT is taken one frame before GPGX's. | `bash scripts/check-gpgx-diff.sh` |
| M7c · RetroArch run | Ran Ubuntu RetroArch 1.7.3 (apt) headless under `xvfb-run` with the GL video driver and null audio/input. Command: `retroarch -L target/release/libblastcore.so tests/roms/genesis_smoke.bin --max-frames=180`. The core loaded, negotiated XRGB8888, reported `SET_SUPPORT_ACHIEVEMENTS: yes` and ran 180 frames with exit code 0. No RA account was used, so there was no live login or award. | manual, see command |
| M9a · SG-1000, Master System, Game Gear | Added `src/sms/`, which reuses the Z80 and PSG. The VDP covers the TMS9918 modes (Graphics I/II, text, multicolor, 4 sprites per line with fifth-sprite and collision flags). Mode 4 covers 192/224/240 lines, the scroll locks and left-column mask, 8 sprites per line with zoom, overflow and collision, line and frame interrupts, and the V/H counters. CRAM is 6-bit on SMS and 12-bit on Game Gear, with the GG 160x144 window. The Sega mapper has 32 KiB of cartridge RAM; the Codemasters mapper is detected by its header checksum. Other features: SMS/SG Pause NMI, GG Start and stereo ports, region from the `TMR SEGA` header, the BIOS-less `$A8` at `$C000` on SMS, and SG-1000 PSG wait states. The VDP's first frame after reset has no VINT, like GPGX (Genesis too). libretro picks the system from the extension (`.sms`, `.gg`, `.sg`/`.sc`). It exposes 8 KiB `SYSTEM_RAM` and 32 KiB `SAVE_RAM`, matching rcheevos `$0000`/`$2000`. New authored z80asm ROMs: `sms_smoke`, `gg_smoke`, `sg_smoke`. Results: 6 unit tests plus a libretro test for all three systems, and rcheevos (Master System) awards on frame 31. GPGX diff over 300 frames: Genesis is identical after frame 1; SMS/GG/SG are pixel-identical from frame 3. SMS/GG RAM differs only in the frame-IRQ counter, which is one ahead (init completes one VINT earlier than in GPGX). Gaps: YM2413 FM, SMS1 VDP quirks, Korean/other mappers, the GG-in-SMS mode, light phaser and paddle. | `cargo test --lib sms`; `bash scripts/check-gpgx-diff.sh <rom.sms> 300` |
| M11a · Sega Pico | Pico cartridges are detected by `SEGA PICO` in the header and run on the Genesis machine. The Pico registers at `$800000` cover version, buttons, pen X/Y in GPGX's ranges and the page mask. ADPCM reads idle, like GPGX, and the `$A1xxxx` I/O area is open bus. The Storyware page moves with X/Z (RetroPad L/R) and is saved in states. libretro maps the RetroPad pointer to the pen and Start/pointer press to the pen button. New authored ROM: `pico_smoke`. GPGX diff over 300 frames: RAM is identical every frame, and video differs only on frame 1 (GPGX's power-on Mode 4 frame). Gaps: uPD7759 ADPCM audio, Pico peripherals beyond the tablet. | `cargo test --lib pico`; `bash scripts/check-gpgx-diff.sh tests/roms/pico_smoke.bin 300` |
| M11b · Mega Mouse, multitaps and light guns | `src/genesis/io.rs` emulates the Mega Mouse TH/TR/TL handshake from GPGX `mouse.c`: TH low starts the nine-nibble sequence (ID `$B,$F,$F`, X/Y sign, Start/A/C/B, X and Y bytes), each TR edge advances it and TL acknowledges two reads later; motion and handshake state are saved. libretro advertises 6-button, 3-button and Mega Mouse port devices (`SET_CONTROLLER_INFO`) and maps the frontend mouse like GPGX (left/right/middle = B/C/A, wheel down = Start, Y up). Note: GPGX has no Pico ADPCM (uPD7759) either; Pico ADPCM status reads idle in both. | `cargo test --lib mega_mouse` and `--features libretro mega_mouse` | Both pass. Sega Team Player (per port, GPGX `teamplayer.c`: handshake `$3,$F,$0,$0`, four 6-button IDs, then RLDU/SACB/MXYZ nibbles per pad) and EA 4-Way Play (both ports; port B UP+DOWN low latches TH/TR/TL to select one of four pads on port A, detection `$7C`) are port devices; frontend users fill multitap pads in port order. Checks: `cargo test --lib team_player four_way_play` and `--features libretro team_player`, both pass. Not done: overflow bits (GPGX leaves them unset too), Port-B Sega Menacer and Konami Justifiers follow GPGX `lightgun.c`: on the aimed line with port B control bit 7 set, the VDP raises level 2 (R11 bit 3) and latches the HV counter (H from the GPGX H32/H40 tables, Menacer X scaled 289/320, or 304/320 on Sega CD, plus offset 64); without R0 bit 1 the latch is forced for that line only; Justifier TR selects the gun and TH high returns `$30`. libretro maps lightgun trigger/aux A/aux B/start to A/B/C/Start. Checks: `cargo test --lib menacer` and `--features libretro menacer`, both pass. Master System ports take the Paddle Control (nibble select from TH, free-running on Japanese consoles), Sports Pad (port TH edges step X hi/lo, Y hi/lo) and Light Phaser (TH low within ±5 lines/±60 px of the beam, the second hit latches H); a TH low-to-high write to `$3F` latches the `$7F` H counter as in GPGX. libretro maps analog X/Y, RetroPad B/A and lightgun trigger like GPGX. Check: `cargo test --lib paddle_sports_pad_and_phaser`, passes. The Sega Activator (GPGX `activator.c`: TH edge restarts, D0 edges step ID `$4` then four sensor nibbles, D1 echoes D0) is a Genesis port device; libretro RetroPad id k drives sensor k+1 (GPGX's libretro core exposes no Activator mapping). Check: `cargo test --lib activator`, passes. The SG-1000 Terebi Oekaki tablet (GPGX `terebi_oekaki.c`: `$6000` write selects X/Y and sets busy, `$8000` reads busy/pen-up, `$A000` the axis) is enabled for the cartridge with CRC-32 `DD4A661B`, as GPGX does; libretro drives it from the pointer. Check: `cargo test --lib terebi_oekaki`, passes with an authored test (the commercial cartridge is not used). The Master System Graphic Board (GPGX `graphic_board.c`: TR high reads busy `$60`, TR edge restarts, TH edges step buttons, ID `$F`/`$F`, X hi/lo, Y hi/lo) is a port device; libretro maps the pointer position and mouse left/middle/right to Pen/Do/Menu as GPGX does. Check: `cargo test --lib graphic_board`, passes. The Dempa XE-1AP analog pad (GPGX `xe_1ap.c`: TH falling restarts 12 nibble cycles of buttons, stick and throttle channels; TL = cycle parity, TR = busy for a 3-read latency) is a Genesis port device with GPGX's libretro layout. Check: `cargo test --lib xe_1ap`, passes. The Master System Master Tap (GPGX `gamepad.c` `mastertap_*`: each TH falling edge selects the next of four pads) takes users 1-4 on port A and the next four on port B. Check: `cargo test --lib master_tap`, passes. Not done: GPGX per-game gun X/Y offsets (title-specific tables), 3-button pads inside a Team Player (all report 6-button), EEPROM boards, SVP, lock-on, YM2413. |
| M7d · frontend and RA qualification | `scripts/check-retroarch.sh` runs RetroArch 1.7.3 headless (Xvfb, GL video, null audio/input) on every system's authored content (Genesis, Pico, SMS, GG, SG-1000, and a synthetic Sega CD CUE/ISO from `scripts/make-scd-disc.sh` booting the authored BIOS stand-in from `system_directory`). Over RetroArch's UDP command interface it issues SAVE_STATE then LOAD_STATE and checks the content loaded, the state file was written and RetroArch reloaded it; SRAM is written to `saves/` on exit. Result: all six PASS (state sizes 206,191 Genesis/Pico, 57,604 SMS/GG, 17,668 SG-1000, 1,085,572 Sega CD bytes). `tests/rcheevos_check.c` now takes `md|sms|gg|sg|scd`, captures `SET_MEMORY_MAPS`, answers `GET_SYSTEM_DIRECTORY`, computes the official rcheevos hash (buffer for cartridges, `rc_hash_generate_from_file` for the CUE) and awards a local achievement on each: all five award on frame 31, mapping $20000 (MD), $A000 (SMS/GG), $6000 (SG) and $B0000 (Sega CD) bytes. SG-1000 `SYSTEM_RAM` is now 1 KiB as in GPGX/rcheevos. Gaps: no live RA login/award (needs an account and licensed media); controller selection is covered by Rust libretro tests, not by RetroArch. | `bash scripts/check-retroarch.sh`; `bash scripts/check-rcheevos.sh` |
| M13a · threaded player library | New cargo feature `player` (`src/player.rs`, C header `include/sega_player.h`) for app frontends such as Flutter (`dart:ffi`). `src/machine.rs` now holds the content/machine selection shared with the libretro core. Threads: emulation (input latched once per frame, each frame runs whole under the machine lock), presenter (calls the host's `smp_present_cb` so it can upload to a GPU surface off the emulation thread), and the host audio callback (`smp_read_audio`, linear resampling to the device rate with +/-0.5% dynamic rate control). Pacing follows the audio device when it pulls, else a frame timer; fast-forward and frameskip for low-end devices; `smp_load` reports emulation time per frame period. RA: `smp_frame_callback` runs on the emulation thread after each frame (for `rc_client_do_frame`), `smp_read_memory` serves the rcheevos address space (MD/Sega CD/SMS/GG/SG-1000, GPGX byte order) and `smp_console_id` the rcheevos console id. SRAM persists to `<save_dir>/<name>.srm`; states save/load by path. Tests (7): threaded output (state, RGBA frame, RA bytes) equals a direct machine run for MD/SMS/GG; state replay; frame callback reads memory each frame; audio-driven pacing at 40-80 fps with a 48 kHz pull; SRAM persistence; RA address limits; C API null safety and RGB565 copy. Cross-builds for `aarch64-linux-android`, `armv7-linux-androideabi` and `x86_64-linux-android` with NDK r27 export all 23 `smp_` symbols. Gaps: only pads and pointer input (no peripherals yet), no on-device measurement. | `cargo test --features player --lib player` |
| M13b · RetroAchievements client | `flutter/blastcore/src/sega_ra.{h,c}` wraps rcheevos `rc_client` (vendored v12.5.0, MIT, `third_party/rcheevos`) for app hosts: login (password/token), hardcore toggle, identify-and-load by RA hash with the player's console id, `rc_client_do_frame` on the emulation thread via the player frame hook, idle, progress serialize for save states, game/achievement list JSON. HTTP requests, login/game results and RA events go to a thread-safe JSON message queue that the host (Dart) drains and answers with `sega_ra_http_response`. `tests/ra_client_check.c` + `scripts/check-ra-client.sh` (in `check.sh`) run it against a mock RA server: login, game hash 9a0be068acee253b92ab0419540e0684 identified (same as the rcheevos hash check), achievement `0xH0000>=30` triggered and its `awardachievement` request sent while the threaded player ran (44 frames). Gaps: no live retroachievements.org session (needs an account and licensed media). | `bash scripts/check-ra-client.sh` |
| M13c · Flutter plugin and local multiplayer | `flutter/blastcore`: Dart API over `dart:ffi` (`SegaPlayer`, `SegaView`, `RetroAchievements`, `SegaButtons`), Android/Android TV (Kotlin + `src/sega_android.c`: SurfaceProducer `ANativeWindow` texture fed from the presenter thread, AAudio low-latency stream with device-change reopen, per-device gamepad/remote routing via a `Window.Callback` wrapper) and iOS (Swift: IOSurface/Metal-compatible `CVPixelBuffer` texture, AVAudioEngine source node, GameController per-player slots; `tool/build_ios.sh` xcframework). Player gains `smp_set_port_device`/`smp_user_count`: Team Player (x2 = 8 players), EA 4-Way Play and Master Tap, routed in libretro user order (`Machine::route_users`). Tests: Rust `multitaps_route_players_in_libretro_order`, `two_players_drive_both_ports`; Dart (`scripts/check-flutter.sh`, Linux FFI builds) player frames/video/memory/states/audio, 8-player Team Player, and RA login/identify/unlock/award through the Dart HTTP bridge against a local HTTP mock (User-Agent includes the rcheevos clause). On-device: the example debug APK (arm64/armv7/x86_64, minSdk 26) runs on an Android 14 TV emulator (x86_64, 1080p); the GPU texture shows the smoke ROM, the AAudio stream opens and starts, `sega-emu` uses ~4% CPU, and switching to Team Player works. Fixed: the Rust `.so` now has `SONAME libblastcore.so` so `libsega_host.so` resolves it inside the APK. Gaps: on-device gamepad routing not exercised with physical controllers; iOS code is unbuilt here (needs macOS/Xcode); online netplay is M13d. | `bash scripts/check-flutter.sh` |
| M10a · Sega CD core hardware | `src/scd/` adds the sub-68000 at 12.5 MHz, synced to the main CPU per line segment. Gate array: main `$A12000-$A1203F` and sub `$FF8000-$FF81FF` registers cover reset/bus request, PRG-RAM write protect and bank, 2M DMNA/RET hand-over, 1M interleaved banks, comm flags/words, the HINT vector, the stopwatch, the timer (level 3), IFL2 (level 2), CDD level 4 at 75 Hz, and font expansion. Memory: 512 KiB PRG-RAM, 256 KiB word RAM, 8 KiB backup RAM. Sound: an RF5C164 PCM (`src/chips/rf5c164.rs`) mixed into the Genesis output. `Genesis::new_cd` maps the boot ROM at `$000000`. State saves keep allocations stable. Authored `scd_boot` boot ROM + `scd_sub` sub program: they exercise PRG loading, sub reset, IFL2, comm, DMNA/RET, timer IRQ, PCM and BRAM. Disc: `src/scd/cd.rs` parses CUE sheets (multi-FILE, MODE1/2048, MODE1/2352, AUDIO, PREGAP) and ISO/raw images; the CDD implements stop/TOC/play/seek/pause/resume/scan/tray commands with seek latency, 75 Hz sector reads and RS checksums; the LC8951 CDC decodes mode-1 sectors into its 16 KiB buffer with DECI/DTEI level-5 interrupts, host reads from both CPUs and timed DMA (16 clocks/byte) to PCM, PRG-RAM and 2M/1M word RAM. libretro: `.cue/.iso` content boots `bios_CD_U/E/J.bin` from the frontend system directory, picked by the disc region. CD-DA: audio tracks of BIN/CUE images (raw little-endian 2352-byte frames) play at 44.1 kHz resampled into the mix, gated by the `$FF8036` DM bit, with the LC7883 fader (`$FF8034`, one volume step per CD sample as in GPGX `cdd_read_audio`); state saves the fader and current frame. Graphics ASIC (`src/scd/gfx.rs`): `$FF8058-$FF8067` stamp size/map size/repeat, stamp map base, image buffer size/start/offset, H/V dot counts and trace-vector start; renders one line per trace vector with GPGX's HFLIP/ROLL stamp lookups and PM write priorities into word RAM, at 3 x (4 + 2W + (W + offset + 3)/4) sub clocks per line, then raises IRQ1; it pauses while 2M word RAM belongs to the main CPU. Gaps: mode-2 sectors, CHD, subcode, and 1M dot/cell image views. RetroAchievements: the core publishes GPGX's `SET_MEMORY_MAPS` layout (68KRAM `$FF0000`, PRGRAM `$80020000`, WORDRAM `$200000`) with word-swapped PRG/word-RAM mirrors refreshed each frame and after state loads, so rcheevos' Sega CD virtual map (`$000000` RAM, `$010000` PRG-RAM, `$090000` word RAM) sees GPGX byte order; the test checks the descriptors and mirror order; `scripts/check-rcheevos.sh` runs rcheevos' Sega CD map and hash on a synthetic disc (see M7d). | `cargo test --lib scd` (6 tests: boot ROM, word-RAM 1M, CDD/CDC host+DMA, CUE layout, CD-DA fader, graphics ASIC), `rf5c164`, and `--features libretro sega_cd_image` |
| M8b · real homebrew sweep | `scripts/check-homebrew.sh` (optional; skips without the GPGX core) runs every ROM under ignored `local-media/roms/{md,sms,gg,sg}` for 1,500 frames in both cores with scripted Start/A/Right presses (`tests/core_diff.c` now takes `INPUT=from-to:id;...` and `DUMP=n,...` with `DUMP_DIR`) and writes ours/ref PPMs, `summary.txt` and `montage.png` to `target/homebrew/`. Fixtures: the freeware retrobrews `md-games` (73) and `sms-games` (54) collections, Cave Story MD v0.8.8 and sverx SMS Test Suite v0.38; none are committed. Fixes found by it: SMS ROMs under 32 KiB panicked on load (header read past the end; 5 games); the Master System ignored port `$3E` memory control, so SMS Test Suite reported the wrong model (now "Master System II"); SMS/GG VDPs in TMS9918 modes now use the fixed SMS colour table instead of TMS9918 colours (Baca Chase backdrop); plane size codes now alias inside the 8 KiB name table as GPGX does (invalid code 2 was treated as 128 cells); and 68000-to-VDP DMA now holds the 68000 for the GPGX slot rate (16/18 slots per line active, 166/204 blanking, two per VRAM word) instead of a flat 4 cycles per word. The DMA fix stops Junkbots' VBlank handler racing the main loop's DMA setup, which had started a 64 K-word DMA over VRAM. Limits: final frames still differ in gameplay state for many games because CPU timing is not cycle-identical to GPGX (Rad Rhino, IK+ Deluxe, Rick Dangerous 2, MSA reach different scenes); GPGX itself shows a black screen on SMS Test Suite and Io. | `bash scripts/check-homebrew.sh` |
| M8c · power-on timing | Both CPUs now leave reset where GPGX starts them: line 159 of the frame after power-on plus 1,004 master clocks (`power_on_mclk`), so the first frames no longer run ~100 extra lines of code. The Genesis VDP reports 192 active lines until Mode 5 is enabled, as it powers up in Mode 4 (output size and VBlank line match GPGX during boot). SMS region follows the header country code (missing header or code 3/5 means Japan) and Japanese Master System RAM powers up as `$F0`. `tests/core_diff.c` RAM messages now count the differing bytes. 600-frame sweep against GPGX: Master System (65 ROMs) differing frames 9,368 → 6,576, differing RAM snapshots 34,411 → 24,929, fully identical ROMs 2 → 22; Mega Drive (61 ROMs) differing frames 12,252 → 11,959, RAM snapshots 32,622 → 32,069, fully identical 0 → 2. Limits: most Mega Drive RAM still diverges from frame ~4 because 68000/Z80 instruction timing and bus wait states are not cycle-identical to GPGX; Mode 4 rendering on the Genesis VDP is still blank. | `bash scripts/check-homebrew.sh` with `FRAMES=600` |
| M8d · Mega Drive timing | Instruction traces of Junkbots now match GPGX for 765,000 instructions (60 frames). Changes: the 40-cycle reset exception; the 68000 bus refresh (2 cycles every 128, with GPGX's per-instruction skips); 1-cycle Z80-bus waits; interrupt acknowledge with E-clock wait states; VBlank-to-VINT delay of 770/788 clocks (H32/H40); a 4-entry VDP FIFO that stalls writes at the H32/H40 access slots; fill, copy and 68000-memory DMA run line by line at GPGX's per-line rates (68000 held while memory DMA runs, busy flag for fill/copy); H counter by master clock including the slower H40 HSYNC pixel clock; the HV counter powers up latched at 0 and is latched or released on Mode 4/5 and register 0 changes; the 6-button counter times out after 26 lines and pads are 6-button only when the header lists them (new explicit `6-Button Pad` libretro device). 600-frame sweep against GPGX, Mega Drive (61 ROMs): differing frames 11,959 → 3,113, fully identical ROMs 2 → 21; Junkbots: 1 differing frame. Master System unchanged (6,576 frames, 22 identical). Limits: titles such as Scorpion Illuminati, Red Queen Rampage, Wacky Willy and Rad Rhino still drift (likely Z80/YM timing); light-gun H positions still use a linear mapping. | `bash scripts/check.sh`; `bash scripts/check-homebrew.sh` with `FRAMES=600` |
| M8e · Mega Drive status timing | 68000 VDP status reads are timed at the end of the current instruction, as in GPGX; the HBLANK flag uses GPGX's windows (H32 280–860, H40 228–872 clocks); the VINT flag shows early to an instruction ending after the VINT point and is cleared by the 68000 interrupt acknowledge (Z80 reads still clear it); unused status bits return the prefetched word at the 68000 PC; a discrete YM2612 drives status only at port 0 and holds BUSY for 32 FM clocks after a data write; DMA busy and end time reset at frame start. Instruction traces now match GPGX for 2.2–2.9 million instructions (200 frames) in Junkbots, Rad Rhino and Shattering Jaws. 600-frame sweep, Mega Drive (61 ROMs): differing frames 3,113 → 2,857, differing RAM snapshots 19,908 → 14,761; Vilq 271 → 1 differing frames. Limits: Scorpion Illuminati sets the 68000 trace bit, which GPGX does not emulate, so its differences are expected; Red Queen Rampage and Wacky Willy still drift after input. | `bash scripts/check.sh`; `bash scripts/check-homebrew.sh` with `FRAMES=600` |
| M8f · Z80 synchronisation | Writes to Z80 BUSREQ/RESET now synchronise both CPUs as in GPGX: a stopping Z80 first runs up to the 68000's time, and a restarting Z80 resumes at the 68000's time instead of replaying the stopped interval; the V counter read after the line end already reports the next line; CLR no longer performs its dummy read (matching GPGX, and avoiding side effects on VDP/I/O ports). Wacky Willy and Red Queen Rampage now keep 68000 RAM identical to GPGX for 400 frames with input. 600-frame sweep, Mega Drive (61 ROMs): differing frames 2,857 → 1,740, differing RAM snapshots 14,761 → 11,272, fully identical ROMs 21 → 24. Limits: Rad Rhino and Junkbots still drift after input starts at frame 300 (pad TH input latency is not modelled yet); Scorpion Illuminati differs because GPGX does not emulate the trace bit. | `bash scripts/check.sh`; `bash scripts/check-homebrew.sh` with `FRAMES=600` |
| M8g · pad TH latency | `src/genesis/io.rs`: when TH changes from a low output to an input, the pad sees the pull-up 172 master clocks later (GPGX `gamepad[].Latency`, Decap Attack); the latency is frame-relative, carried across frames and saved in save states. Diagnosis: with scripted input, Junkbots' 68000 instruction stream and timestamps now match GPGX for all 4.49 million instructions to frame 302 and every pad read returns the same value except the very first (TH state before any I/O write), yet 64-65 bytes of RAM ($FEC4-$FFB2) differ from frame 300, so the remaining drift comes from data read from another device (VDP, Z80 RAM or YM), not CPU timing. | `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` all pass; 600-frame Mega Drive sweep unchanged (1,740 differing frames, 24 identical ROMs). Android APK not rebuilt: no C ABI change. |
| M8h · HINT timing, VDP/BUSACK open bus | `src/genesis/mod.rs`, `vdp.rs`, `io.rs`: the line-interrupt counter is now clocked at the start of each line as in GPGX, not 2,560 master clocks in (Rad Rhino took every HINT ~2,520 clocks late). VSRAM, CRAM and 8-bit VRAM reads fill unused bits from the next FIFO word; `$A11100/1` return the prefetched opcode around the BUSACK bit; pad control registers reset to 0 and TH transitions use the delayed TH state. Diagnosis: Junkbots' data reads from `$A00000-$DFFFFF` now match GPGX for 400 frames; Rad Rhino's 808,796 VDP status reads to frame 313 match in time and value. | `cargo test --features libretro --lib` (79 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 1,740 → 891 differing frames, 11,272 → 7,307 differing RAM snapshots, 24 → 25 identical ROMs (Rad Rhino, Gravity Pig, Error Rush and Glass Breaker now keep identical RAM for all 600 frames and differ on at most 4 frames). Android APK not rebuilt: no C ABI change. |
| M8i · delayed IRQ, latched VBlank, serial ports | `src/genesis/mod.rs`, `vdp.rs`, `io.rs`: a VDP control write (other than `MOVE.L`) that raises the interrupt level lets one more instruction run first, without a refresh slot, and the interrupt uses that instruction's E-clock phase (GPGX `m68k_set_irq_delay`). The VBlank status flag, frame height, VINT, rendering, the H-Int counter and FIFO rounding now use the active-line count latched when VBlank starts, so switching from Mode 4 (192 lines) to Mode 5 (224) during VBlank no longer ends VBlank early or raises a second VINT. The serial registers `$A1000F-$A1001F` hold GPGX's reset values ($FF/$FF/$FB TxData) and mask S-Ctrl writes to `$F8`. Diagnosis: MegaMindTris' 68000 trace now matches GPGX instruction for instruction and in time for 14 frames (148,000 instructions); its RAM matches until frame 539. Racer still differed here; M8j matches it. | `cargo test --features libretro --lib` (80 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 891 → 832 differing frames, 7,307 → 4,944 differing RAM snapshots, 25 → 29 identical ROMs (MegaMindTris 593 → 50 differing RAM snapshots, Plataforma Ultimate 0). Android APK not rebuilt: no C ABI change. |
| M8j · IRQ acknowledge, R10 reset, Z80 bus, divide by zero | `src/genesis/mod.rs`, `vdp.rs`, `src/cpu/m68000.rs`: as in GPGX, a level 4 or 6 acknowledge clears an enabled pending VINT before HINT. When the delayed instruction after a VDP write raises the level again (Racer, Crazy Driver and Ultimate Tetris write `$8016` then `$8174`), the 68000 keeps the first level until the next acknowledge, register 0/1 write or line start. GPGX loses one VINT this way; whether hardware does too is unverified. VDP register 10 powers on as `$FF`, so no line interrupt fires before a game sets it. Without BUSREQ, `$A00000-$A0FFFF` reads return the prefetched opcode, writes are ignored and the Z80-bus wait does not apply. Divide by zero takes 38 cycles plus EA time, not 40. | `cargo test --features libretro --lib` (81 pass), SingleStepTests DIVU/DIVS still 100%, `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 832 → 831 differing frames, 4,944 → 1,800 differing RAM snapshots, 29 identical ROMs. Racer, Crazy Driver, Ultimate Tetris, Bomb X, ASCII War and Virtua Worm now keep identical RAM for all 600 frames. Genesis Poker drops from 574 to 355 differing RAM snapshots. Android APK not rebuilt: no C ABI change. |
| M8k · V counter by mode, Z80 access to the 68000 bus | `src/genesis/mod.rs`, `vdp.rs`: the V counter wraps negative after the mode's last count (GPGX `vc_table`: `$DA`/`$EA` NTSC, `$F2`/`$102` PAL, `$106`/`$10A` 240-line), so Mode 4 now wraps after 192 lines. Each Z80 read or write of the VDP (`$7F00-$7FFF`) or the banked 68000 window waits 3 Z80 cycles after the instruction, first waiting for a running 68000-memory DMA chunk to end; if that DMA continues on the next line, the Z80 waits for it there too (GPGX `z80_request_68k_bus_access`, `zstate & 4`); the wait flag is saved in save states. Diagnosis: IK+ Deluxe's Z80 trace now matches GPGX in PC and time for 3.0 million instructions to frame 402, where a YM2612 BUSY poll loop (`$14CB`, `BIT 7,(HL)`) runs one extra time: GPGX stamps Z80 accesses at the end of the instruction, this core at its start. Two Cyclops Fight still differs by 15 master clocks at Z80 trace index 2,444,632. | `cargo test --features libretro --lib` (82 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 831 differing frames (unchanged), 1,800 → 1,164 differing RAM snapshots, 29 identical ROMs (MegaMindTris 50 → 10). Android APK not rebuilt: no C ABI change. |
| M8l · Z80 access time | `src/cpu/z80.rs`, `src/genesis/mod.rs`: like GPGX, which counts an instruction's cycles before running it, a Z80 instruction's memory and I/O accesses are stamped at the instruction's untaken-path cycle count (`z80::base_cycles`, derived by running each opcode on a flat bus; branch and repeat extras excluded), so YM2612 BUSY, VDP H/V counter and bank-window accesses happen at the same time as in GPGX. IK+ Deluxe's BUSY poll at `$14CB` now exits on the same iteration. | `cargo test --features libretro --lib` (83 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 831 differing frames, 1,164 → 1,065 differing RAM snapshots, 29 identical ROMs; IK+ Deluxe 99 → 0 differing RAM snapshots, no other ROM changed. Android APK not rebuilt: no C ABI change. |
| M8m · Z80 index-half timing | `src/cpu/z80.rs`: DD/FD instructions that use IXH, IXL, IYH or IYL take one cycle more than the unprefixed form plus 4 (9 for `LD IYH,A`, 12 for `LD IXH,n`), as in GPGX's MAME-derived `cc_xy` table; every other base cycle count now equals GPGX's `cc_op`, `cc_cb`, `cc_ed`, `cc_xy` and `cc_xycb` tables. Two Cyclops Fight runs `LD IYH,A` in its Z80 driver at `$030A`. | `cargo test --features libretro --lib` (83 pass), zexdoc passes, `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame sweep: Mega Drive 1,065 → 955 differing RAM snapshots, 831 → 832 differing frames, 29 identical ROMs (Two Cyclops Fight 100 → 0 and MegaMindTris 10 → 0 differing RAM snapshots); Master System unchanged (6,576 frames). Android APK not rebuilt: no C ABI change. |
| M8n · HBlank colour redraw | `src/genesis/vdp.rs`: as in GPGX (`remap_line`), a CRAM data-port write that changes a colour, or a register 7 write that changes the backdrop index, within 860 master clocks of an active line's start redraws that line (CRAM only when the display is on or the backdrop entry changed); sprite overflow/collision flags are kept. Bomb on Basic City and others change the backdrop at the start of line 1. Genesis Poker's remaining RAM difference is stacked condition codes: after a divide by zero GPGX leaves N/Z unchanged, while this core sets them as the 68000 does (SingleStepTests), so the interrupt frames it pushes differ; gameplay frames match, so this is kept as an expected difference like Scorpion Illuminati's trace bit. | `cargo test --features libretro --lib` (84 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 832 → 787 differing frames, 955 differing RAM snapshots (unchanged), 29 → 43 identical ROMs; no ROM got worse. Android APK not rebuilt: no C ABI change. |
| M8o · GPGX sprite pipeline | `src/genesis/vdp.rs`: as in GPGX, sprite Y, size and link come from an internal copy of the sprite table that only VRAM writes inside the table update (data port, DMA fill and copy). Each line's sprites are found while the previous line is drawn (line 0 at frame start), a register 5 write within 860 master clocks of a line's start re-scans the next line, x = 0 masking carries to the next line after a full sprite line, the last sprite is cut at the pixel limit, and only the scan sets the overflow flag. Save states carry the copy and both sprite lists (Genesis state version `0x0c`). | `cargo test --features libretro --lib` (85 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 787 → 774 differing frames (Plataforma Ultimate 14 → 1), RAM unchanged, no ROM got worse. |
| M8p · shadow/highlight and display switches | `src/genesis/vdp.rs`: shadow/highlight composition follows GPGX's `make_lut_bg_ste`/`make_lut_bgobj_ste` (a priority plane pixel hides low-priority sprites and operators; colour 14 of palettes 0-2 is never shadowed). Switching the display (register 1 bit 6) within 860 master clocks of a line's start redraws the line (sprite pixels limited to 128 when enabled after 360); later it blanks the line before or after the switch point, as GPGX `vdp_reg_w` does. | `cargo test --features libretro --lib` (87 pass), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Mega Drive sweep: 774 → 756 differing frames, 43 → 53 identical ROMs, RAM unchanged, no ROM got worse. |
| M9b · Master System line timing | `src/sms/`: as in GPGX `system_frame_sms`, the frame-interrupt flag rises at the end of the first VBlank line (start of line 193 for 192-line modes) instead of its start, and each active line is drawn at its start instead of its end, so mid-line VDP writes affect the next line. | `cargo test --features libretro --lib` (88 pass, new `frame_flag_rises_after_the_first_vblank_line`), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Master System sweep (65 ROMs): 6,576 → 4,406 differing frames, 24,736 → 18,978 differing RAM snapshots, 22 → 39 identical ROMs. Astro Force (+9 frames), Lander 1 and Battleships (RAM only) got slightly worse. |
| M9c · Master System power-on and small ROMs | `src/sms/`: without a BIOS the VDP starts with the registers GPGX's `vdp_reset` forces (Master System `$36,$80,$FF×5`; Game Gear registers 2–6 `$FF`; register 10 `$FF`), so games that never set the name-table base (Chappie's Ears, Block Quest, Lost Raider) find it at `$3800`. ROMs of 48 KiB or less use no mapper, as GPGX `sms_cart_init` does, so writes to `$FFFD-$FFFF` no longer bank. | `cargo test --features libretro --lib` (89 pass, new `bios_less_power_on_matches_gpgx`), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Master System sweep: 4,406 → 2,927 differing frames, 18,978 → 18,103 differing RAM snapshots, 39 → 43 identical ROMs, no ROM worse. |
| M9d · Master System sprite parsing | `src/sms/vdp.rs`: Mode 4 sprites are parsed one line ahead into a cache, as GPGX `parse_satb_m4` does (Y > height+16 wraps, `$D0` ends the list only in 192-line mode, zoom halves the row, 8×16 clears pattern bit 0). Parsing continues while the display is off and before line 0, and a ninth sprite raises the overflow flag on the following line, so games polling `$BF` with the display off see `$DF` like GPGX. Status reads add the unused low bits only when register 0 selects Mode 4. Port `$3F` outputs read back as GPGX models them, with Japanese consoles masking stored levels. Master System save states move to version 5. | `cargo test --features libretro --lib sms` (14 pass, new `sprites_overflow_while_the_display_is_off`), `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; 600-frame Master System sweep: 18,103 → 18,067 differing RAM snapshots, 2,927 differing frames and 43 identical ROMs unchanged, no ROM worse. Freeway and Little Sokoban now match through frame 7. |
| M9e · Master System interrupt and port timing | `src/sms/mod.rs`, `src/sms/vdp.rs`: the active height is latched at the start of each frame (`Vdp::begin_frame`), so mode changes take effect next frame as in GPGX. Port reads and writes see the line cycle at the instruction's end (`access`, derived from `cpu::z80::base_cycles`), matching GPGX's count-then-execute Z80 loop; the V counter of an access past the line end reads the next line. A line interrupt raised exactly on a line boundary is latched only after the next instruction. Pause (NMI) is sampled at the start of the last line, as GPGX does. Opt-in `trace` feature (`src/trace.rs`, `SMS_ZTRACE`) and `scripts/sweep-gpgx.sh`, `scripts/compare-z80-trace.py` are kept for differential work (docs/DIAGNOSTICS.md). Master System save states move to version 6. | `bash scripts/check.sh`, `check-rcheevos.sh`, `check-retroarch.sh`, `check-flutter.sh` pass; new `height_changes_take_effect_next_frame`. `bash scripts/sweep-gpgx.sh "local-media/roms/sms/*" 600 final`: 2,927 → 1,469 differing frames, 18,067 → 7,903 differing RAM snapshots, 43 → 54 identical ROMs. Per ROM against M9d, only Gemitas has more differing frames (590 → 596; its RAM differences fall 593 → 311). |
| M13d · online rollback netplay | `src/netplay.rs` (feature `player`): 2-4 devices in a star around the host, up to 8 players through disjoint user masks. The host snapshots its save state (SRAM included) and port devices when the last guest joins and streams it in 1 KiB chunks; guests load it, so frame 0 is identical everywhere. Local input is scheduled 0-8 frames ahead; missing remote input repeats the last known value; a misprediction restores the state ring and re-runs the frames (audio of re-run frames is dropped, the frame callback and RetroAchievements see only real frames). A device stalls rather than run more than 8 frames past fully confirmed input. Input packets resend every unacknowledged frame (12 per origin) until acknowledged, so loss needs no extra retransmits. Every 60 confirmed frames devices compare an FNV-1a hash of the state. Pacing: with host audio the resampler trims up to 1% when this device is ahead; with the frame timer it skips a frame. Transports: UDP (`smp_net_host/join`, default port 7845) or app-carried packets (`smp_net_relay`, `smp_net_receive`, `smp_net_next_packet`) for relay servers. `sega_ra.c` turns hardcore off while a session is active. Dart: `hostNetplay`, `joinNetplay`, `relayNetplay`, `netplay` status. Tests: in-memory network with latency (2 devices) and with 1-in-5 input loss (4 devices) end bit-identical to an offline run of the combined inputs, with hash checks and no desyncs; guests mirror the host's Team Player and state; mismatched content is rejected; UDP loopback players match the offline run; Flutter tests cover UDP and relay sessions. Limits: not tried across real networks or with NAT traversal (needs port forwarding or a relay you host); pausing one device stalls the others and ends the session after 5 s; no automatic resync after a desync; a joined guest cannot be replaced mid-session. | `cargo test --offline --features player --lib netplay`; `bash scripts/check-flutter.sh` |
| M14a–M14b · RetroPal artifacts | RetroPal replaces GPGX with this libretro core (docs/RETROPAL.md). `Makefile.libretro` builds it with RetroPal's make variables for Android (arm64-v8a, armeabi-v7a, x86_64), iOS (device, simulator) and the host; `scripts/check-mobile.sh` repeats RetroPal's ELF and Mach-O checks. Details in the 2026-12-03 M14 log entry. | `bash scripts/check-mobile.sh` |
| M14c · Core options | `src/libretro/options.rs`: GPGX's options as `blastcore_*` keys with its values, through `SET_VARIABLES` or `SET_CORE_OPTIONS_V2`. Model and region changes rebuild the machine and keep battery RAM and frontend pointers. `no_sprite_limit` draws sprites past the line limit without changing the hardware flags. | `cargo test --offline --features libretro --lib libretro::tests`; `cargo test --offline --lib sprite_limit` |
| M14d · Cheats | `src/cheats.rs`: GPGX's seven code formats, decoded exactly as GPGX decodes them; ROM patches in place (Mega Drive) or per read with a compare byte (Master System); RAM writes before every frame. | `cargo test --offline --features libretro --lib cheat`; `bash scripts/check-gpgx-cheats.sh` |
| M14e · Frameskip and LCD filter | Frameskip through the audio buffer status callback, the minimum audio latency, `GET_AUDIO_VIDEO_ENABLE`, and GPGX's LCD ghosting. | `cargo test --offline --features libretro --lib -- frameskip lcd_ghosting` |
| M8q · Homebrew rendering parity | `tests/core_diff.c` now compares 4-bit colour levels. MegaMindTris and Project MD differed only because Blastcore's Mega Drive white is `$FF` where GPGX's is `$EE`. `src/genesis/cart.rs` reads the header region field as GPGX does, so Pong RAM runs at 60 Hz. With 2-cell vertical scroll, a VSRAM write early in an active line redraws the line (Mega Cheril Perils). An active line is drawn after its 68000-memory DMA chunk (Wacky Willy, Pingouin Bleu). Details in the 2026-12-04 entry. | `cargo test --offline --lib -- header_region vsram_write_early memory_dma_chunk`; `bash scripts/sweep-gpgx.sh "local-media/roms/md/*" 600 <tag>` |
| M8r · 10,000-frame video, audio and gameplay comparison | `tests/core_diff.c` adds audio and scripted controls to its comparison. Audio is compared as level and spectrum per 64 ms window, with the overall gain reported once as `gain_db`. The scripted controls cover the Mega Drive, Master System/SG-1000 and Game Gear: boot, menu presses, then play, with Pause/Start every 1,800 frames. Its output is one tab-separated line with the first differing frame of each kind. `scripts/sweep-gpgx.sh` takes folders, handles names with spaces and prints totals per folder; `BASE=<tag>` lists ROMs that diverge earlier. The new `scripts/sweep-test-set.sh` sweeps the local test set of user-supplied ROMs, and `check-homebrew.sh` now runs 10,000 frames. Over 10,000 frames on homebrew, 49 of 62 Mega Drive and 14 of 65 Master System ROMs keep identical video, and 51 and 26 identical RAM. Blastcore's mix is 11 dB quieter (Mega Drive) or 6 dB louder (Master System) than GPGX's and carries a DC offset. Details in the 2026-12-04 entry. | `bash scripts/check-homebrew.sh`; `bash scripts/sweep-test-set.sh <root> 10000 <tag>` |
| M8s · Audio levels, output filter and PSG timing | Probe ROMs measured GPGX's output. `src/chips/psg.rs`, `src/chips/ym2612.rs`, the new `src/chips/dc_block.rs`, `src/genesis/mod.rs` and `src/sms/mod.rs` now produce the same mix: a PSG channel at full volume is 4,200 peak to peak on every system, a YM2612 output unit is 32 with the discrete chip's ladder offsets, and both systems high-pass their output with an 11.6 ms time constant. PSG periods 0 and 1 toggle on every tick. Master System sound writes take effect at the instruction's access time, on GPGX's tick grid. Save states move to Mega Drive version 13 and Master System version 8, and the previous versions still load. Over 10,000 frames of homebrew, 43 of 65 Master System and 24 of 62 Mega Drive ROMs now match GPGX's audio (18 and 0 before M8s), and the gain is 0.1 dB. Details in the 2026-12-04 audio entry. | `cargo test --offline --lib -- psg dc_block ym_dac audio_mix state_`; `BASE=hb_mix bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_psg` |
| M8t · Sound chips at the access time; SG-1000 PSG | `src/genesis/mod.rs`: the YM2612 and the PSG now run to each CPU access of either chip (writes, YM2612 status reads, the Z80 reset), as GPGX's `fm_update` and `psg_update` do. Before, they ran once per line after both CPUs. Each output sample is mixed once both chips have passed it. `src/chips/psg.rs`: the SG-1000 gets GPGX's discrete SN76489AN: period 0 acts as $400, and the noise register has 15 bits, tapped at bits 1 and 2. Every PSG latches channel 1's attenuation at power-on, starts with its outputs low and its first tick at time 0, and syncs the noise counter to tone 2 when the noise follows it. Mega Drive save states move to version 14. Over 10,000 frames of homebrew, 31 of 62 Mega Drive and 45 of 65 Master System ROMs match GPGX's audio (24 and 43 with M8s). Four of five SG-1000 games sampled match it on every one of 3,000 frames. | `cargo test --offline --lib -- psg sound_chips states_without`; `BASE=hb_psg bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_snd2` |
| M8u · 8-bit cartridge database, SMS1 console, late status reads, Z80 MEMPTR | `src/sms/carts.rs` holds GPGX's 8-bit cartridge database (302 entries by CRC-32, treated as compatibility data). It sets the console, mapper, region/PAL, FM, 3-D glasses and peripheral (Light Phaser, paddle, Sports Pad, Graphic Board, Master Tap); a frontend's forced console or controller still wins. Added: SG-1000 II (2 KiB) and the 2/8 KiB SG-1000 RAM boards in GPGX's RAM layout; mapper-less ROM mirroring; the Game Gear running SMS cartridges (`Kind::GgSms`: SMS palette and screen, Start is Pause, no GG ports); the 93C46 EEPROM of the GG sports games (`src/sms/eeprom.rs`); GPGX's 3-D glasses skip of left-lens frames; cartridge RAM powering up as $FF; full GG pad-port decode. Light Phaser: H counter from GPGX's table at the access time, port $7F latched from power-on, offsets 16/20 per game, first hit latches. The original Master System (171 database entries) gets the 315-5124 VDP (`Vdp::sms1`): no 224/240-line modes, unused base-register bits mask name table, tile, sprite table and sprite pattern addresses, and only the line's first sprites zoom horizontally (GPGX: all but the last four). Its unused ports read the open bus (the instruction's last byte). A VDP status read at the end of a line sees the next line (GPGX `vdp_z80_ctrl_r`): on the VBlank line it raises the frame flag, and the read clears it, so no frame interrupt follows; in the display the next line is drawn early. The first frame now raises the frame flag: the M9a exception predates the M8c power-on timing. Z80: power-on F = $40 and SP = $DFF0, and a reset keeps AF and SP. MEMPTR (WZ) follows GPGX, so `BIT n,(HL)` takes X/Y from it (also on the Mega Drive Z80). States: Master System version 9 (EEPROM, MEMPTR; no first-frame byte), Mega Drive version 15 (MEMPTR); older versions load. Tooling: core_diff answers GPGX's gun option with `lightgun` (a NULL value means touchscreen, and GPGX reuses one struct for every key), aims a light gun scripted on port 1, and writes per-frame hashes (`HASH_LOG`). New `scripts/check-controls.sh`. Sweep scripts now delete the library copy before copying it, because macOS kills processes that load a library rewritten in place. Results: 29 database ROMs (phaser, paddle, glasses, EEPROM, GG-SMS, SG RAM boards) over 3,000 frames against GPGX: 9 identical in video, audio and RAM (Castle of Illusion GG-SMS twice, Majors Pro Baseball, World Series Baseball, Prince of Persia, Super Tetris (K), Gangster Town, Rambo III, Wonder Boy III), and RAM-identical also The Castle, Q*bert, WSB '95, Operation Wolf, Space Gun, Woody Pop, Zaxxon 3-D. Before, most diverged from frames 1–20 or never read the gun. Homebrew over 10,000 frames (tag `hb_db`, built before MEMPTR): Master System identical 8 → 10, audio 45 → 46, RAM 26 → 30; 8-bit differing frames video 122,479 → 122,362, audio 48,183 → 42,581, RAM 175,243 → 170,490; Mega Drive unchanged. Controls check on a 160-ROM test-set sample (before the gun fixes): 155 react on the same frame in both cores. Blades of Vengeance (MD) never reacts in 3,000 frames; The Castle reacts at 2400 vs 240; the phaser games and WSB '95 differed until the fixes above. Limits: Missile Defense 3-D diverges at frame 41 on `LD A,R` (R $6C vs $49), so some instruction class increments R differently. Not fixed: Fantastic Dizzy RAM 194, Shooting Gallery 307, Wanted 1166, Assault City, Rescue Mission, Megumi Rescue, the 3-D games' audio, Q*bert's two sprite pixels (TMS sprite timing), The Castle video 238 and cix's audio, which now diverges at frame 1374 instead of 6384. Also open: Korean and other mappers (`Board::Other` still uses the header heuristic), Mark III port decode and register init, the documented hardware SMS1 zoom (first four sprites, to verify), the YM2413 off with the WB3/Mônica Japan override, and SG-1000 II forced from options still getting 1 KiB. **Not run:** the homebrew sweep with MEMPTR, `check-controls.sh` after the fixes, `check-mobile.sh` (no export or ABI change), `check-flutter.sh`, `check-retroarch.sh`. | `cargo test --offline --lib -- sms eeprom z80 states_without`; `bash scripts/check.sh` (passed: 112 + 149 library tests); `BASE=hb_snd2 bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_db`; `core_diff` over the 29 database ROMs at 3,000 frames |

References: [Mega Drive oscillators and CPU divider](https://github.com/rhargreaves/mega-drive-midi-interface/wiki/Sound-chip-timings-with-PAL-vs.-NTSC); 68000 [MOVE](http://amiga.nvg.org/amiga/MC680x0_Sections/timmove.HTML), [branch](http://amiga.nvg.org/amiga/MC680x0_Sections/timspec.HTML), [system instruction](http://amiga.nvg.org/amiga/MC680x0_Sections/timmisc.HTML) and [exception timings](http://amiga.nvg.org/amiga/MC680x0_Sections/timexcept.HTML); [Motorola user's manual, §6, interrupt priority](https://www.alldatasheet.es/html-pdf/547563/FREESCALE/MC68000/48210/98/MC68000.html). Trace entries describe logical transfers, not pin-level prefetch, wait states or interrupt-acknowledge pins. Debugger bus reads and reset-vector reads are not traced.

## Release path and continuation point

| State | Milestones | Status (updated 2026-12-18) |
| --- | --- | --- |
| Complete | M0–M2 | The 68000 matches the pinned SingleStepTests model on all 261,894 ordinary cases and 55,606 address errors in state and cycles. [Direct probes and limits](docs/DIAGNOSTICS.md#68000-address-errors). |
| Complete | M3–M6 | Genesis VDP, Z80, PSG, YM2612, controllers, cartridge mappers/SRAM. |
| Complete, accuracy work ongoing | M7–M8 | Libretro core (AV, input, SRAM, save states, RA memory map) passes RetroArch and offline rcheevos checks. Mega Drive timing and rendering follow GPGX (M8d–M8q). Video, audio and RAM are compared over 10,000 frames of scripted play (M8r), and the audio output matches GPGX's levels, filter, PSG and sound-chip timing (M8s–M8t) and its treble response (2026-12-11). |
| Complete | M9–M11 | SG-1000, Master System, Game Gear, Pico, Sega CD (BIOS user-supplied) and the peripherals listed above. |
| Complete, device validation partial | M13 | Threaded player, Flutter plugin, local 8-player and online rollback netplay. Android/Android TV emulator validated; iOS simulator build passed on macOS but has not been run; app builds now happen in RetroPal; no real controllers or cross-device netplay tested. |
| Open | M12 | Named releases, published compatibility matrix, commercial-game and live RA qualification. Do not equate homebrew parity with full GX parity. |
| In progress | M14 | Ship in RetroPal in place of GPGX. Done: artifacts, core options, frameskip, the LCD filter, the sprite limit option, cheats, I2C 24Cxx serial EEPROM and Codemasters J-Cart (M14h), the SVP for Virtua Racing (M14i), a halved Mega Drive frame time, the render skip for skipped frames and the exact speed-ups of 2026-12-15 to 2026-12-18 (M14k). RetroPal's `main` carries the integration, with FM, NTSC presets and save isolation, and ships Android libraries of `0b857b3`. Double field is implemented. M14i/l cartridge and CD work, M14k overclock and further speed work, and M14o release qualification remain open ([M14](#m14-ship-in-retropal-and-close-the-meaningful-gpgx-gaps)). |

**Handoff (updated 2026-12-18):** start with [docs/HANDOFF.md](docs/HANDOFF.md), which has the user's decisions, the state and the ordered next steps.


**Current priority: M14.** Continue
[M14](#m14-ship-in-retropal-and-close-the-meaningful-gpgx-gaps) in its order of
work. Continue the RetroPal integration and qualification from the handoff. The
accuracy slice below is the second track: take it up when M14 is blocked on
media or on RetroPal.

**Accuracy plan (user decision, 2026-12-04): match GPGX first, then the
hardware.**

1. *GPGX parity.* Blastcore should behave like GPGX `51348f6` (RetroPal's pin)
   in video, audio and gameplay (work RAM) over 10,000 frames of scripted play
   on the whole local test set ([docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md#local-test-set-user-supplied-roms)).
   Fix the earliest divergences first. GPGX remains a behavioural reference,
   not a source of code.
2. *Beyond GPGX.* Once a system is at parity, Blastcore may deviate from GPGX
   only where the real console is shown to behave differently. The evidence
   must be a hardware test ROM result, a documented hardware measurement or a
   recording from a console. Each deliberate difference gets a unit test and
   a row in a "Deliberate differences from GPGX" table in
   `docs/DIAGNOSTICS.md`, created with the first one, so sweeps can tell it
   from a regression. Decide with the user, case by case, whether RetroPal
   users need an option to keep GPGX's behaviour. Known candidates: the 68000
   trace bit (Scorpion Illuminati), 68000 address-error frames, and GPGX's
   ROM-database overrides.

**Continuation point (2026-12-05, after `tset2`).** The local media are set up
on the macOS host (GPGX `51348f6`, retrobrews `md-games` with 62 ROMs and
`sms-games` with 65). The test set of user-supplied ROMs holds 2,293 Mega
Drive, 531 Game Gear, 262 Master System and 68 SG-1000 ROMs (3,154 total; see
DIAGNOSTICS.md). Both the `tset1` baseline (after audit Phases 1–5) and `tset2`
(after commercial triage Slices 1–5 + M14h EEPROM/J-Cart) have completed over
10,000 frames per ROM with **0 crashes in Blastcore** (all 12 Mega Drive
`CRASH 139` exits are `SIGSEGV` inside GPGX `51348f6`) and **0 video or RAM
regressions** from `tset1` to `tset2`:

| System (`tset1` → `tset2`, 10,000 frames) | ROMs | Identical | Video | Audio | RAM | Failed (GPGX) | Gain (dB) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Mega Drive (`md`, `Hacks`, `Homebrew`, `Translations`) | 2,293 | 461 → **809** (+348) | 1,877 → **1,966** (+89) | 577 → **989** (+412) | 1,459 → **1,513** (+54) | 12 → 12 | +0.13 |
| Master System (`sms`, 5 subfolders) | 262 | 95 → **99** (+4) | 135 → **135** (+0) | 110 → **115** (+5) | 123 → **123** (+0) | 0 → 0 | +0.13 |
| Game Gear (`gg`, 4 subfolders) | 531 | 328 → **332** (+4) | 374 → **374** (+0) | 359 → **363** (+4) | 344 → **344** (+0) | 0 → 0 | +0.10 |
| SG-1000 (`sg`) | 68 | 6 → **23** (+17) | 6 → **26** (+20) | 26 → **27** (+1) | 24 → **24** (+0) | 0 → 0 | +0.16 |
| **Total (`tset1` → `tset2`)** | **3,154** | **890 → 1,263 (+373)** | **2,392 → 2,501 (+109)** | **1,072 → 1,494 (+422)** | **1,950 → 2,004 (+54)** | **12 → 12** | **+0.12** |

Mutually exclusive remaining divergences in `tset2` (TSVs saved in
`target/sweep_tset2_{md,sms,gg,sg}.tsv`):

| System | Identical | Audio-only | Video-only | Video+Audio only | RAM-only | RAM+Video/Audio | GPGX crash |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Mega Drive (2,293) | 809 | 700 | 1 | 3 | 157 | 611 | 12 |
| Master System (262) | 99 | 22 | 1 | 1 | 6 | 133 | 0 |
| Game Gear (531) | 332 | 9 | 3 | 0 | 20 | 167 | 0 |
| SG-1000 (68) | 23 | 1 | 0 | 0 | 1 | 43 | 0 |

RetroPal qualification titles (from [docs/HANDOFF.md](docs/HANDOFF.md)) in `tset2` (10,000 frames):
- **100% identical (`v=0 a=0 r=0`):** Mega Drive `Virtua Racing (U)` (since the 2026-12-05 SVP slice; `tset2` predates it), `Sonic the Hedgehog (JUE)`, `Sonic the Hedgehog 2 (JUE)`, `Sonic the Hedgehog 3 (U)`, `Sonic & Knuckles`, `Street Fighter 2 Special Champion Edition (U/E)`, `Super Street Fighter II (U/E/J)`; Master System `Sonic the Hedgehog (USA)`; Game Gear `Sonic The Hedgehog (U) (V1.0/V1.1)`.
- **Video-exact (`v=0`):** Mega Drive `Phantasy Star IV (4)` (`v=0 a=0 r=9@2938`), `Wonder Boy In Monster World (UE)` (`v=0 a=19@728 r=0`), `Micro Machines 2 (JUE) (J-Cart)` (`v=0 a=265@566 r=0`); Master System `Phantasy Star (USA) (Rev-A)` (`v=0 a=345@2571 r=5407@1660`).
- **Open:** Master System `Ys - The Vanished Omens (USA)` (`a@15 r@303`), `Micro Machines (Europe)` (`v@242 r@251`); SG-1000 `Flicky (Japan)` (`r@256 v@258`).

Homebrew over 10,000 frames with scripted controls (`bash
scripts/check-homebrew.sh`; the M8r baseline is tag `homebrew`, the current
state tag `hb_s5` on the macOS host; the `hb_rf` rows come from a Linux cloud
container, whose TSV was not kept):

| System | ROMs | Identical in video, audio and RAM | Video | Audio | RAM | Gain (ours − GPGX) |
| --- | --- | --- | --- | --- | --- | --- |
| Mega Drive, M8r | 62 | 0 | 49 | 0 | 51 | −11.3 dB |
| Master System, M8r | 65 | 3 | 14 | 18 | 26 | +5.9 dB |
| Mega Drive, M8s | 62 | 18 | 49 | 24 | 51 | +0.1 dB |
| Master System, M8s | 65 | 7 | 14 | 43 | 26 | +0.1 dB |
| Mega Drive, M8t | 62 | 24 | 49 | 31 | 51 | +0.1 dB |
| Master System, M8t | 65 | 8 | 14 | 45 | 26 | +0.1 dB |
| Mega Drive, M8u | 62 | 24 | 49 | 31 | 51 | +0.1 dB |
| Master System, M8u | 65 | 10 | 14 | 46 | 30 | +0.1 dB |
| Mega Drive, audit Phases 1–5 (`hb_p5`) | 62 | 35 | 54 | 40 | 51 | +0.2 dB |
| Master System, audit Phases 1–5 (`hb_p5`) | 65 | 43 | 46 | 50 | 45 | +0.2 dB |
| Mega Drive, triage Slices 1–5 + M14h (`hb_s5`) | 62 | 46 | 54 | 52 | 51 | +0.2 dB |
| Master System, triage Slices 1–5 + M14h (`hb_s5`) | 65 | 43 | 46 | 51 | 45 | +0.1 dB |
| Mega Drive, review follow-ups (`hb_rf`, 2026-12-11) | 62 | 47 | 55 | 53 | 52 | +0.2 dB |
| Master System, review follow-ups (`hb_rf`, 2026-12-11) | 65 | 43 | 46 | 51 | 45 | +0.1 dB |
| Mega Drive, treble response (`hb_tr`, 2026-12-11) | 62 | **48** | **55** | **54** | **52** | 0.0 dB |
| Master System, treble response (`hb_tr`, 2026-12-11) | 65 | **45** | **46** | **53** | **45** | 0.0 dB |

With a `gpgx-parity` build ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity)),
123 of the 127 match GPGX on every frame (`hb_trp`, 2026-12-11, with the
treble filter; 118 in `hb_par`, before it and the 68000 address-error change).

### Next steps for later sessions (ordered)

Work one accepted slice at a time, compare sweeps with the newest base of each
set (homebrew: `hb_tr`, or `hb_trp` for a `gpgx-parity` build, both 2026-12-11
on Linux, `hb_s5` on the macOS host; commercial: `tset3`, or `tset4p` for a
`gpgx-parity` build, both 2026-12-25), and record each
slice in the log below. Since 2026-12-26 the sweeps compare FM with GPGX's
die-read chips, so their audio columns do not compare with those bases: set
`OPTIONS=` to repeat an old one. The
Phase 1–5 audit and the `tset1` triage (Slices 1–5 + M14h) reached `main` in
`d261e77`; the log entries of 2026-12-10 to 2026-12-12 are merged into `main`
(the last on 2026-12-12). For changes that must not alter the output
(speed-ups, refactors), `bash scripts/check-exact.sh` compares every frame
bit for bit with the previous revision ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#exact-comparison-between-builds-scriptscheck-exactsh)).

1. **Finish the sweeps of the new YM2612.** The chip itself is done (2026-12-26, below). First run the 454 Mega Drive ROMs that the parity sweep has not reached, then a new base for the shipping build over all 3,154 ROMs, both with GPGX's die-read FM chips (the sweeps' new default). After that, try a RetroPal beta on a phone, an iPhone and the slowest TV ([steps](docs/HANDOFF.md)). Use `JOBS=2` on the MacBook, which restarted at least twice under heavier sweeps.
2. **Files that fail in both cores.** The survey of 2026-12-25 looked at the last picture of every file after 6,000 frames of scripted play. It cannot show a game that breaks later or needs a certain input. `Super 1998 Sonic 6` needs an unknown mapper.
3. **Hardware checks still open:** the first four zoom slots and leftmost Mode 4 collision of the Master System VDP; what a console does with YM2413 writes that come too close together; the PSG of an Othello Multivision.
4. **The parity sweep has no unexplained difference left** (`tset4p`, 2026-12-25, and the 1,839 Mega Drive ROMs run since against the die-read YM2612). Run it again after changes to timing, and look at any ROM that is not in the [lists](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity). In the homebrew set `returntogenesis`, `scorpionilluminati`, `io.sms`, and for a few frames `projectmd` and `tgunii`, still differ for known reasons. `asciiwar` is settled: it matches the die-read chip.
5. **M14i (Cartridges/hardware) and M14k (Performance) for RetroPal G3/G4:**
   - **M14i:** the SVP, GPGX's unlicensed Mega Drive boards (`src/genesis/cart/db.rs`) and its Master System mappers (`src/sms/carts.rs`) are done. Open: Sonic & Knuckles lock-on (`sk.bin`/`sk2chip.bin`), the Game Genie and Action Replay with a game on top, extensions (`mdx`/`68k`/`sgd`/`bms`), the BIOS option and the Power Base Converter.
   - **M14k:** the render skip, the state loads without a ROM copy, the halved Mega Drive frame time (2026-12-05), `blastcore_render=double field`, NTSC/LCD/pack filter optimizations (−28% to −33%), RetroPal Mega Drive option exposure, and Sonic 2 / T5 Android & iOS verification (2026-12-06) are done. Open: physical TV/device qualification (T6) and `overclock`. Speed: on a Linux x86-64 cloud host with RetroPal's commercial test set (2026-12-15, at `c00a6f4`, after the wait-loop skip and the YM2612, memory, renderer and scheduler speed-ups), a Mega Drive frame takes 1.24 to 1.80 times GPGX's CPU time and a Master System, Game Gear or SG-1000 frame 1.54 to 2.13 times (medians of five runs; single runs vary by up to a quarter on that host). Earlier figures (2.0 to 2.4 and 1.5 to 2.0 times on the same games before those slices; 3.3 to 3.5 and 2.4 to 2.6 times with homebrew ROMs on 2026-12-11; about 2.2 and 5 times on Apple silicon on 2026-12-05) came from other hosts, games or revisions, so compare ratios only on one host.
   - **M14k speed, next (2026-12-20)**. Recheck the three Game Gear gaps on Linux AArch64 and the five Genesis gaps on Android AArch64 separately. Keep all 327 games in the regression sweep.
     1. Prioritize Comix Zone, Papi Commando Remix, VilQ Adventure, Virtua Worm 2 and MegaGames 3 in 1 on Android. Keep Error Rush in x86-64 checks. Check CPU and YM2612 costs and sprite-heavy frames. Keep tracking Sonic 3 deadline misses separately from average FPS.
     2. Check Game Gear LCD and extended-screen output in The Ottifants, Ren & Stimpy and both Sonic games. Recheck off-screen sprite collisions, Space Hawks on Master System and Bank Panic on SG-1000. Keep testing ARMv7 from boot, including Sonic Blast, Sonic 2 and Virtua Racing.
     3. Use both library orders with `AV_SYNC=1 AV_ROWS=...`. Measure speaker and display timing, sustained power and temperature on low-end devices. Check signed builds and real Pico and Sega CD media with any required BIOSes.
   - **M14l:** Libretro M3U and disc controls work. Next verify RetroPal handling and continue Sega CD CHD, backup RAM options, audio controls and MSU-MD. M14j core input and RetroPal Sega touch forwarding are complete and verified in T4/T5.
6. **Next commercial sweep and RetroPal qualification (`M14o`):**
   - `BASE=<previous tag> bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 <tag>` sweeps the shipping build. For a parity sweep, build it first as [DIAGNOSTICS.md](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity) shows.
   - Build RetroPal's iOS Blastcore frameworks. RetroPal's `main` pins Blastcore `f84b280` and ships Android jniLibs of that build since `e829d689` (2026-12-20). Build the `iphoneos` frameworks on macOS and complete T6 physical-device qualification (arm64 Android phone, iPhone, iPad, Android TV including 32-bit ARM TV, 30-minute thermal/A-V listening check, and 10-minute two-device netplay).
   - For a later pin, rebuild RetroPal's Android jniLibs with `python3 scripts/core_builder.py build --platform android --core blastcore`, or with `CORE_FILTER=blastcore bash scripts/build_libretro_cores.sh --pinned` where the Obelisk submodule is not initialized. Both rewrite RetroPal's notices; commit the libraries with the pin. Pushing them needs `lfs.github.com` among the cloud environment's allowed hosts, because Git LFS confirms each upload there.
7. **Known standing notes:**
   - `cpu::m68000::base_cycles` derives per-opcode cycles on a synthetic bus; validate data-dependent opcodes if a VDP-status trace points there.
   - Genesis Poker's RAM difference is expected (M8n).
   - Deliberate differences from GPGX `51348f6`, each with its games and its test, are tracked in [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md#deliberate-differences-from-gpgx-51348f6). A `gpgx-parity` build reproduces most of them, with other GPGX artifacts, for sweeps ([Parity builds](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity)).
   - Rebuild the Android library and APK after any C ABI change (see `AGENTS.md`).

**Historical verification:** the earlier M2d handoff passed 29 tests on Ubuntu.
That count predates M2e and M7a and is not the current baseline. The dated log
entries below record the current checkout's verification. No milestone after M1
is marked complete solely on the strength of starter or ABI tests.

### 2026-12-26 · Continuous RGB565 rendering and gameplay measurements

The 11 games consistently behind rc.1 in the longer repeat test at
`649adbb` were Doki Doki Penguin Land, Klax, Mortal Kombat II, Shining
Force, Virtua Racing, Zoop, Aztec Adventure, Battletoads in Battlemaniacs,
Galactic Protector, Power Strike and Shinobi. Compiler profile trials did
not resolve the set. No code generation flags changed.

- For plain RGB565 on 64-bit hosts the VDP writes final pixels into a
  session buffer. The callback pitch is 640 bytes, including padding on
  narrower views. The palette and cropped origin follow the active
  machine. Genesis reuses the scanline tags for palette changes during
  HBlank, including the original intensities after a mode change. TMS
  uses a 16-entry shuffle on SSSE3 and NEON. AArch64 also handles the
  32-, 64- and 192-colour cases with table lookups. Filtered, LCD,
  crosshair and double-field output still use the existing compositor.
- The first ARM64 pass won all 200 session averages against GPGX, yet
  Waialae Golf lost a block. Barkley Shut Up and Jam!, Rambo III and
  Super League lagged rc.1. Removing the extra conversion in
  shadow/highlight and HBlank fixed those regressions. The next run
  still lost three of Galactic Protector's 60 blocks against GPGX.
  Mode 4 now merges fully visible, unzoomed sprites eight pixels at a
  time on 64-bit hosts. Priority tiles hide colour without hiding
  collisions. Clipped and magnified sprites keep pixel-by-pixel handling.
- No changes to game timing, audio synthesis, controller polling, save
  layout, CPU budgets, frame skipping or core options. No title checks,
  scene selection, code generation at runtime or reference core code.
  No media, recordings or reference binaries are packaged.

**Reproduction.** The [replay instructions](docs/DIAGNOSTICS.md#continuous-input-replays-and-slow-stretches)
cover host and ADB runs. On hosted Linux ARM64, use the 50 cartridges
per system from the same Yage set at `de8dec1`, auto region, default
options, RGB565 and a fresh load for each order. Export the standard
`core_hash --write-pad` stream (seed 1). Run the identical input through
each build with `scripts/sweep-frame-pacing.py --from-boot --window 600`
and `--pad-trace`. Compare to GPGX `51348f6` and separately to
`403c465` (same runtime source as rc.1). Compare every video, audio
and exposed-memory fingerprint to `649adbb`. Extended sessions also
compare native output with `FMT=xrgb8888 HASH_AS=rgb565`. Every timed
frame counts from power-on. Both library orders must lead to count a
win. FPS is uncapped core throughput, separate from display rate.

| System | Cartridges | Median Blastcore FPS | Median GPGX FPS | Both orders vs GPGX | Both orders vs rc.1 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Genesis | 50 | 4,027 | 2,636 | 50 | 50 |
| Master System | 50 | 15,485 | 7,951 | 50 | 50 |
| Game Gear | 50 | 19,335 | 9,002 | 50 | 50 |
| SG-1000 | 50 | 17,984 | 8,209 | 50 | 50 |

- ARM64 run 51924542400. All 200 sessions at 6,000 frames and 19 at
  36,000 frames led both references on both elapsed and CPU time in both
  orders in all 3,140 blocks. Lowest combined elapsed gain in a block
  was 1.81% vs GPGX and 2.20% vs rc.1. Session gains for the original 11
  at 36,000 frames ranged from 3.29% to 28.41% vs rc.1. Extended runs
  restart at power-on and repeat the initial input. The other eight
  were the four Genesis follow-ups above plus Ariel, Kinetic Connection,
  Home Mahjong and Serizawa Hachidan no Tsumeshogi.
- All 1,884,000 frame fingerprints matched. No deadline misses, absent
  audio, bad video, missed input polls or cross-order sample count
  differences over 7,536,000 timed Blastcore frames. Maximum cumulative
  sample-clock offset 0.027743 ms. This checks delivery to the frontend.
- ARM64 run 51925013014. Added a left-stick recording to the same
  button script for Galactic Protector, Megumi Rescue and Woody Pop.
  X followed a full-scale triangle of period 240 frames with Y centered.
  Both cores responded. Relative to centered input, fingerprints changed
  in 35,879, 35,910 and 35,871 frames respectively in each emulator.
  All 108,000 candidate frames matched the previous implementation
  with that input. All 180 blocks won against both references.
- Linux x86-64 runs 51924686345 and 51925101519. All 11 desktop
  rechecks led GPGX for the 12,000-frame session, though Galactic
  Protector lost a 600-frame block by 5.64%. Exerion trailed rc.1.
  Three repeats led `649adbb` in all blocks with identical output.
  In contrast, 4,788 frames differed from rc.1 starting at zero-based
  frame 5,881 following the earlier TMS overflow fix. The two builds
  do not execute the same workload there. Keep the accuracy fix.
- Native palette, HBlank remapping and sprite priority/collision tests
  passed. `scripts/check-libretro.sh` covers all six systems with
  authored fixtures. The Yage commercial-use license audit passed.
  No public test depends on commercial media.

These are scripted inputs. They can leave a game in menus, an early
level or attract mode. Home Mahjong produced just 19 distinct pictures
even after 36,000 frames. A full playthrough needs a recording that
reaches the intended levels and verification on each core. No claim
of complete game coverage or universal performance follows from these
measurements. Physical low-tier Android and Apple hardware, thermal
soak, controller/display and speaker latency, commercial Pico and
Sega CD games, a live RetroAchievements award and signed store
distribution **not run**. Keep stable promotion pending.

### 2026-12-26 · Sprite overflow and SSP1601 performance follow-up

After the [first fix](https://github.com/koundinyalanka1/blastcore/commit/fce8e7d),
47 of the 200 cartridges ran slower than rc.1 in both orders in a short run.
Retested those 47 and the four changed games in both orders at 1,200,
2,400 and 2,400 timed frames. Six were behind in every order. Virtua
Racing was the only one more than 1% behind on median wall FPS (−2.92%).
Four Android AArch64 frames still executed the same 11,291,626
instructions per frame. Equal instruction counts do not guarantee
equal throughput.

- Tried four SSP1601 dispatch changes separately. Keeping just the ALU
  inline in the interpreter was the smallest change and won both orders
  in all three 2,400-frame trials (+0.49% to +0.51% against rc.1).
  Every variant matched all 10,000 frame hashes. No opcode, wait state,
  DSP budget or sample timing changed.
- Keep the queued overflow as a boolean for Mode 4. Track the fifth TMS
  sprite separately and combine the two only at the save boundary. A
  Mode 4 overflow discards a stale TMS index. The regression test covers
  mode changes with and without a state restore, including a saved flag
  with no index.
- `FMT=rgb565 BASE=403c465 bash scripts/arm-count.sh <rom> 1200 4`,
  Android AArch64 under QEMU. The split flag alone saved 576 instructions
  per frame in OutRun (GG), Greendog, Bonanza Bros. and Battletoads (SMS).
  The remaining differences against rc.1 were +0.00% to +0.02%.
- Combining the inline ALU and the sprite change still left Virtua Racing
  3.15% behind rc.1 on hosted Linux ARM64 despite 3.11% fewer Android
  instructions. A separate trace of the SSP1601 found runs of identical
  shifts, indirect accumulator transfers and stack returns in the hot path.
  The interpreter now dispatches those transfers and returns directly.
  It executes repeated unconditional shifts together, charging one cycle
  each, without crossing a line or running extra steps while parked.
- Replayed the three further variants on ARM64 with `FMT=rgb565
  target/core_hash <core> <rom> 10000`. Each matched every rc.1
  frame in Virtua Racing. With both changes together, two
  `scripts/sweep-frame-pacing.py --frames 1200` trials gave +0.21%
  and +0.01% against rc.1. The library order wins split evenly. Treat
  this as a tie. Both audio clocks met the sample delivery checks.
- `cargo +stable test --lib --locked --offline genesis::svp::tests`
  passed 16 tests, including PC wrap, cycle budget, parking, sign,
  accumulator low word, pointer updates and return-stack behavior.
  Of the 50 Mega Drive cartridges, only Virtua Racing had the SVP header.
  The other systems never enter the DSP. No state, option, ABI or
  release version change.

Performance on physical phones and TVs, end-to-end speaker latency,
commercial Pico and Sega CD play and a live RetroAchievements award
**not run**. These measurements do not clear those release gates.

### 2026-12-26 · Cartridge audit and the first TMS sprite overflow

The [119-game review](docs/DIAGNOSTICS.md#auditing-the-119-cartridge-differences-in-020-rc1)
reproduced the shipping results from `403c465`. Run `tests/core_diff.c` as
in `scripts/sweep-gpgx.sh` against `51348f6`, 10,000 scripted frames for each
of the 200 private cartridges. All ran. Replaying the 119 differences in
diagnostic mode matched video and work RAM in all 119, and audio in 109.
All 29 remaining audio frames fell at FM enable. A silent synthetic ROM
reproduced the reference transient. The production mixer stays silent.

The TMS9918A status register identifies the fifth sprite on the first
overflowing line until read. A subsequent scan could replace the index,
even with zero if the table ended immediately. Removing the visual
sprite limit used to change the number too. Preserve the unread latch
and queue the next line's index separately in the existing one-byte
overflow field. Old 0/1 states still load. Only Mode 4 uses the Mode 4
status mask and collision position. No frontend option or ABI changes.

- `cargo +stable test --locked --offline --lib fifth_sprite` reproduced
  $40 instead of $45 before the fix. Tests cover adjacent overflows,
  status reads, unlimited sprites, frameskip and save/load. Added Z80
  interrupt refresh and block-input tests, a PAL/NTSC Z80 DAC stream
  and an idle FM gate test, including diagnostic timing expectations.
- `FMT=rgb565 target/core_hash <core> <rom> 10000` for each build on
  Linux ARM64 found changes in four SG-1000 games. Choplifter and
  Hustle Chumy changed only in memory. Exerion and Sindbad Mystery
  changed in video and audio too. All four already differed from GPGX.
  Rechecked those changes directly with `core_diff`. The other 196
  replays were bit-identical. The shipping match count remains 81/200.
- `scripts/sweep-frame-pacing.py --frames 1200`, RGB565, two library
  orders on hosted Linux ARM64. All 200 led GPGX in both orders. Median
  uncapped FPS (core / GPGX) were 3,353 / 2,514 on Mega Drive, 12,309 /
  7,984 on Master System, 13,668 / 8,982 on Game Gear and 13,860 /
  8,137 on SG-1000. Zero wall or CPU misses or delivery failures in
  480,000 timed frames. Maximum sample error 0.027743 ms. In a separate
  comparison against the previous build the median per-game FPS changes
  rounded to 0.0%, +0.3%, +0.1% and +0.3% respectively. Individual
  measurements fluctuate. These runs do not establish a speedup over rc.1.
- Formatting and all-feature Clippy passed. The sandbox denied loopback
  sockets in three all-feature tests. Running `cargo +stable test --locked
  --offline --lib --all-features -- netplay::tests player::tests` with
  loopback access passed all 34.
- `BLASTCORE_LIBRETRO=<new core> bash scripts/check-retroarch.sh <four cartridges>`
  passed 12 cases in RetroArch 1.20.0 under Xvfb. The frontend used
  null audio. Sample timing was checked separately.

Physical VDP captures, sustained low-end phone and TV runs, commercial
Pico and Sega CD media, speaker latency and a live RetroAchievements
award **not run**. The stable release gates remain open.

### 2026-12-26 · RetroArch test readiness after publication

[Publication](https://github.com/koundinyalanka1/blastcore/actions/runs/51906612971)
verified the ten successful tag checks and SHA-256 sums for the original
six archives. The Windows build at `81760a9` produced the expected LF.
A separate frontend run on that packaging commit failed the disc selection
check with no captured disc log. A seven-second delayed launch of RetroArch
1.20.0 on Linux reproduced a startup race. The fixed five-second wait sent
tray commands too early and the frontend attempted to load an empty slot.
This demonstrates one failure mode. The original runner's timing is unknown.

`scripts/check-retroarch.sh` now waits for a PLAYING response, checks each
save slot before proceeding and reports disc indices and fingerprints on
failure. With the same seven-second delay it restored disc two. Running
`BLASTCORE_LIBRETRO=<tagged Linux core> bash scripts/check-retroarch.sh <four cartridges>`
passed all 12 cases. No core, tag or app changes. Physical devices and
live achievements **not run**.

### 2026-12-26 · Release checks and Windows archive metadata

The [qualification report](docs/RELEASE-0.2.0-rc.1.md) records real games,
coverage limits and the two benchmark hosts. All ten checks passed at
`8072ad2`, including both `scripts/check.sh` runs, Flutter, desktop package
smokes, RetroArch and `scripts/check-mobile.sh`. The tagged Windows archive
had CRLF in REVISION and the Linux publication step rejected the final CR.
Write LF bytes on every host. The verifier now compares the full record with
both valid endings for previously built archives. The binaries, ABI, options
and tag stay unchanged.

Run the verification step from `.github/workflows/ci.yml` against the six
tagged artifacts. All six matched the version, revision and core metadata.
A wrong digit and an extra line both failed. The downloaded Linux x86-64
core matched the one tested in RetroArch. Four older RetroArch saves loaded
and resaved in the new formats. Rebuilding the tagged Windows archive with
the new writer, physical device testing, live awards and the full Mac-only
set were **not run**.

### 2026-12-26 · First libretro release candidate (M12, M14)

The shipping code at `68e8fd2` replaces the FM models used in the previous
RetroPal pin `f84b280`. The new state sizes differ by −14 bytes for a Mega
Drive sample and +26 bytes on the three 8-bit samples. The instruction-count
host used to reject these before calling the reader. It now passes the actual
length as RetroPal does. Building `tests/arm_count.c` with `-DHASH_AV` against
both cores, saving at frame 60 and resuming for 10 frames passed once on each
of the four systems. No core ABI or option changed.

`BLASTCORE_LIBRETRO=<library> bash scripts/check-retroarch.sh <four cartridges>`
on Linux with RetroArch 1.20.0, Xvfb, GL and null audio passed all 12 cases,
including Sonic 2 (MD), Sonic Blast (SMS), Sonic Chaos (GG), Gulkave (SG),
Pico and CD fixtures, and the disc 2 → 1 → 2 state check. The RetroPal native
host also passed a Sonic 2 save, rewind and replay using its own callbacks.

`scripts/package-libretro.py` stages an explicit file set. Desktop archives
use a native C host to verify the version, extensions and all 25 entry points.
Mobile archives reuse the output of `scripts/check-mobile.sh`. Candidate tags
require baseline, Flutter, mobile and desktop jobs before publication. At
this step cross-platform packages, live RetroAchievements, physical devices,
and the Mac-only 3,154-file sweep were **not run**. Keep M12 open.

### 2026-12-26 · Any hack with a stale checksum runs

Host: macOS 27.2 on Apple silicon, Rust 1.100. ROMs and results stay local.

The user asked that hacks and normal games both run. A hack often keeps the
original's checksum, and about a third of all games stop when it is wrong. The
list of 20 known dumps (entry of 2026-12-25) could not help any other hack.
`src/genesis/checksum.rs` replaces it: a program whose header has a wrong sum is
tried out at load, with that sum and with the right one, and gets the right one
only if it stops without it.
[DIAGNOSTICS.md](docs/DIAGNOSTICS.md#hacks-with-a-stale-checksum) has the rule
and its limits.

| Check | Observed result and remaining limitation |
| --- | --- |
| All 2,293 Mega Drive files of the test set | The same 20 dumps corrected as by the list, and no other. The 27 that need their wrong sum keep it. |
| 1,466 clean games with a wrong sum put in, as stand-ins for hacks | 461 stop on a console and are corrected here. One homebrew file that stops is missed. A test later than 2,400 frames into the game was **not looked for**. |
| Load time (Apple M4 Pro) | None for a right sum. Otherwise 49 ms on average, 0.3 s at most. **Not measured** on phones and TVs. |
| `a_stale_checksum_is_corrected_only_if_the_program_stops_for_it` | Pass: frozen, counting behind a still picture, flashing, a reversed test, and programs that run anyway. |
| Picture, sound and memory of 122 files against the build before, 900 frames | Identical, among them the 20 corrected dumps and the 27 |
| `bash scripts/check.sh`; `bash scripts/check-mobile.sh` | Pass: 353 library tests, 426 with all features; the Android, iOS and host cores. `scripts/arm-count.sh` and `scripts/check-retroarch.sh` (Linux) were **not run**; the change does no work once a game runs. |
| Hacks that still show nothing | Five damaged files, in GPGX as well. |

### 2026-12-26 · The YM2612 follows the die

Host: macOS 27.2 on Apple silicon, Rust 1.100. ROMs and sweep results stay local.

`src/chips/ym2612.rs` is a new, independent model of the chip, to the cycle.
GPGX's default core approximates it; its slow `ym2612=nuked (ym2612)` option,
read from the die, is the reference. The model puts out the same samples and
status reads as that one, at a fraction of its cost.
[DIAGNOSTICS.md](docs/DIAGNOSTICS.md#ym2612-against-the-die-read-core) says how
to compare and what is left out.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Samples and status reads as from the die: when each operator and channel takes up a register, the envelopes, LFO, timers and busy flag, the order of the sums, and the DAC. | Replays against Nuked OPN2 (local tools); `random_accesses_sound_like_the_die_read_chip` | 900 random scripts of 211,000 samples and 3,000 frames of Combat Cars: no sample and no read differs. Earlier versions matched on 5,800 more scripts and on Battletech, which was **not run** again. **Not modelled:** the test register `$21`, and the bits of `$2C` other than 3 and 5. |
| `$2C` bit 5 gives the DAC all slots. Combat Cars and Universal Soldier silence their music with it during a pause; in GPGX's default core held notes drone on. | `a_test_bit_gives_the_dac_every_slot`; both games against the die-read core | Silent, as people report from consoles ([links](docs/DIAGNOSTICS.md#deliberate-differences-from-gpgx-51348f6)). **Not checked** on a console by us. |
| The sweeps compare FM with GPGX's die-read chips by default (`OPTIONS` in `scripts/sweep-gpgx.sh`). | The sweeps below | Audio columns do not compare with `tset3` and earlier. |
| The parity build no longer copies the two faults of GPGX's default YM2612. The frame-boundary slip now counts cycles of the chip. | Parity sweep, 10,000 frames per ROM, 1,839 of 2,293 Mega Drive ROMs | 1,797 match in every frame. The other 42 have known reasons: 35 as in `tset4p`, 6 a cycle count that GPGX does not restart with the chip, and Combat Cars, whose pause overflows GPGX's renderer. **Not run:** the other 454 ROMs. The first 1,644 ran before `$2C` bit 5 was added, which changes only the two games above. |
| Homebrew Mega Drive set, parity build, before `$2C` bit 5. | `core_diff`, 10,000 frames each | 58 of 62 match, `asciiwar` among them. `projectmd` and `tgunii` match once GPGX's cycle count is corrected; `returntogenesis` and `scorpionilluminati` were known. |
| Shipping build, before `$2C` bit 5, 78 Mega Drive games, 3,000 frames. | `core_diff` with the die-read YM2612 | 34 match in every frame, against 10 with the old model. The rest are deliberate differences or were **not looked into** one by one. |
| Mega Drive states are version 20. Versions 14 to 19 still load. | `states_of_earlier_versions_play_on` | Pass. A note held across the load may differ in its last bits. Builds before this one cannot load the new states. |
| Speed against the build of `tset3` | Instructions of a normal frame, frames 1,200 to 1,800 of 24 games (OS counters, Apple M4 Pro) | 17 Mega Drive games take 2.7 to 16.2% fewer; seven 8-bit games are unchanged (within 0.3%). Against GPGX with its default YM2612, a Mega Drive frame takes 0.47 to 0.83 times the instructions and 0.42 to 0.72 times the cycles. GPGX with its die-read chip takes 18 to 22 million instructions a frame, this build 1.3 to 4.2 million. |
| Tone levels | `bash scripts/check-tones.sh` | Pass, 0.17 dB at most. |
| Baseline and mobile cores | `bash scripts/check.sh`; `bash scripts/check-mobile.sh` | Pass: 353 library tests, 426 with all features, both demo lines and the C checks; the Android (arm64, armv7, x86-64), iOS and host cores. |
| **Not run** | A sweep of the shipping build with this change; `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, `scripts/arm-count.sh` (Linux); Sega CD and Pico software; phones and TVs | The C ABI did not change. |

### 2026-12-25 · Files that GPGX does not run, and the end of the parity sweep

Host: macOS 27.2 on Apple silicon, Rust 1.100. ROMs and sweep results stay local.

**Files that fail in both cores.** A comparison with GPGX counts these as
matches. So the shipping build ran each of the 3,154 files of the commercial
set alone for 6,000 frames, and the last picture of each was looked at; the
Mega Drive files also ran with each region's console forced. Fifty files that
GPGX does not run, or shows wrongly, now work:

| Files | Reason | Fix |
| ---: | --- | --- |
| 20 Mega Drive | Hacks, translations and bad dumps whose game adds up the ROM and stops because the header still has an old sum | The right sum, for these dumps only (`STALE_CHECKSUMS`) |
| 12 Mega Drive | The region field asks for a console that the game refuses or crashes on; one needs a console with a boot ROM | The original field, or version 1 of the console (`REGION_FIELDS`, `NEEDS_VERSION_1`) |
| 7 Mega Drive homebrew | They write VDP registers above 10 before register 1 | The VDP hears them, as after the boot ROM (`MODE_UNSET`) |
| 2 Mega Drive | Datel's Pro Action Replays keep their stack in RAM of their own; GPGX crashes | 64 KiB of it (`ACTION_REPLAY_RAM`). Their menus work; the codes they patch into a game are **not emulated**. |
| 8 Game Gear | Conversions to the Master System that need its palette and Pause button | The Game Gear's Master System mode (`MORE_CARTS`) |
| 1 Game Gear | A translation of Shining Force Gaiden that starts with IX high and sets the mapper's bank shift by accident | Both, for this dump only |

What is left has other causes: bad dumps, missing hardware (X-Band,
LaserActive, Sega Channel), hacks that crash on a console too, and `Super 1998
Sonic 6`, whose mapper is **unknown**. 772 Mega Drive dumps have a wrong sum in
their header. Correcting them all would break 27 and repair 20, so the list
stays closed; a hack that is not on it still stops, as on a console. (Since
2026-12-26 such hacks run too; see above.)

**Parity sweep (`tset4p`)**, as `tset3p` in the entry below, with the fixes of
both entries and GPGX's Nuked YM2413 core for the Master System:

| System | ROMs | Identical in video, audio and RAM | Video | Audio | RAM |
| --- | ---: | ---: | ---: | ---: | ---: |
| SG-1000 | 68 | 68 | 68 | 68 | 68 |
| Master System | 262 | 222 | 262 | 222 | 262 |
| Game Gear | 531 | 531 | 531 | 531 | 531 |
| Mega Drive | 2,293 | 2,257 | 2,274 | 2,279 | 2,257 |

The other 76 have [known reasons](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity):
two faults of GPGX in the sound of 40 Master System games, 12 files that crash
it, and 24 more that run into something GPGX does not emulate or that no
console would run.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| The Z80 instruction after an `EI` counts its bus wait from its access, also with an interrupt waiting. | `a_z80_read_after_ei_waits_from_its_access_with_the_interrupt_line_up`; HardBall 3 | HardBall 3 matches (it differed in 1,292 frames of sound and 425 of RAM). |
| An interrupt raised by a VDP write is taken after one more instruction, also at the very end of a line. | `a_vblank_enabled_at_the_end_of_a_frame_is_taken_in_that_frame`; Hellfire (U) | Matches. |
| A byte written to an even address of `$A130F0-$A130FF` does not reach the mapper. | `a_byte_written_to_an_even_mapper_address_does_not_switch_backup_ram`; Premier Manager | Its saves work. GPGX hides the RAM just when the game writes to it. |
| A second 68000 address error is taken unless the first is still in progress. | `a_second_address_error_without_an_rte_between_is_taken`, `an_address_error_in_a_handler_is_an_instructions`; FELIZ 2005! | It restarts as its author meant, and stays halted in GPGX. |
| 240 lines also at 60 Hz, as in GPGX. | `a_picture_has_240_lines_at_both_rates`; Robocop vs The Terminator (U) [T+Rus] | Matches. A console would lose vertical sync. |
| Backup RAM of a Sega CD is formatted at power-on, as in GPGX. | `backup_ram_without_a_volume_is_formatted_at_power_on` | Pass. **Not checked** with a commercial game: the set has none. |
| A 6-button pad forgets the pulses of TH 1.73 ms after the first, to the clock. GPGX counts line ends from the last. | `six_button_count_ends_a_time_after_its_first_pulse`, `six_button_mark_lasts_as_long_as_on_a_console`; Joystick Test Program | Its three screens agree with the values it prints for a Genesis: `0117` where a console's lie between `0110` and `0120`. Of the commercial games only one frame of Samurai Shodown changes. |
| A `6` in the I/O field asks for a 6-button pad only in a header that names SEGA. | `only_a_header_asks_for_a_six_button_pad`; Zany Golf (REV 00) | It has code there, and reads a pad with three buttons. |
| Two YM2612 faults of GPGX reproduced in the parity build only: CSM key-on, and vibrato in channel 3's special mode. | `a_csm_key_on_blocks_only_channel_3s_keys`, `vibrato_keeps_each_channel_3_operators_own_detune` | 13 games match. |
| `core_diff` fades the lowest band in between 50 and 90 Hz. | The parity sweep | A sharp edge at 50 Hz made 20-odd games differ in a few frames each, by how the two output rates put a wave below 50 Hz. |
| The YM2413 also takes two values for one register within a sample. | 300 random scripts, R-Type; `a_second_value_for_a_register_gets_there_a_turn_sooner` | R-Type, the last Master System game that differed for a reason of ours, matches GPGX with its two faults corrected. |
| Shipping sweep `tset3`, 10,000 frames. | `BASE=tset2 bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 tset3` | 1,510 of 3,154 ROMs match GPGX in every frame (`tset2`: 1,263): 1,048 Mega Drive, 102 Master System, 336 Game Gear, 24 SG-1000. 210 differ earlier than in `tset2`. The parity build matches GPGX in 179 of those, so deliberate differences are the cause; 30 more are Master System games with FM music, and one is Sega Channel. |
| Shipping builds before and after the fixes of this entry, in two steps. | Picture, sound and memory of every frame (`tests/core_hash.c`): 2,293 Mega Drive files for 3,000 frames, and the 861 others | Only the 50 files above change, and Zany Golf (REV 00) and one frame of Samurai Shodown (U). A first form of the pad's time also changed Ottifants (E) and True Lies (F); the exact one does not. |
| Speed against `f84b280`, for this entry and the one below. | Instructions per frame of 24 games (`tests/core_bench.c`, 1,800 frames, Apple M4 Pro) | 17 Mega Drive games take 0.05 to 0.33% fewer. Seven 8-bit games without FM music take 0.05 to 0.30% more. |
| Baseline and mobile cores. | `bash scripts/check.sh`; `bash scripts/check-mobile.sh` | Pass: 345 library tests, 418 with all features, both demo lines and the C checks; the Android (arm64, armv7, x86-64), iOS and host cores. |
| **Not run** | `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, `scripts/arm-count.sh` (Linux) | The C ABI did not change. The register rule and the backup RAM were **not tried** with Sega CD or Pico software. |

### 2026-12-25 · The YM2413 follows the die, and the whole test set in a parity build

Host: macOS 27.2 on Apple silicon, Rust 1.100. ROMs and sweep results stay local.

**Parity sweep of the commercial set (`tset3p`).** A `gpgx-parity` build of
`f84b280` against GPGX `51348f6`, 10,000 frames of scripted play per ROM:

| System | ROMs | Identical in video, audio and RAM | Video | Audio | RAM |
| --- | ---: | ---: | ---: | ---: | ---: |
| SG-1000 | 68 | 67 | 68 | 67 | 68 |
| Master System | 262 | 223 | 262 | 223 | 262 |
| Game Gear | 531 | 530 | 530 | 530 | 530 |
| Mega Drive | 2,293 | 2,215 | 2,271 | 2,236 | 2,252 |

GPGX itself crashes on 12 of the Mega Drive ROMs. These are parity figures: the
shipping build differs in more games, by the documented GPGX faults that it
does not share. The last such sweep of the shipping build is `tset2`.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| `core_diff` takes `OPTIONS="name=value;..."` for core options, so the FM sound can be compared with GPGX's Nuked OPLL instead of its default MAME core. | `OPTIONS="ym2413_core=nuked" target/core_diff ...` | Used for every FM figure below. |
| `src/chips/ym2413.rs` rewritten as an independent model of the chip, a sample at a time: operator order, when each operator sees a write, the envelope generator, the rhythm section's phases and noise, and the DAC. | Replays against Nuked OPLL (local tools); `random_writes_sound_like_the_die_read_chip` | 23 instrument and drum scripts, seven recorded games of 1.9 million samples and 640 random scripts of 300,000 samples: no sample differs. **Not modelled:** the test register `$0F`. (Two values for one register within a sample came later the same day, above.) |
| 39 games that set up the FM chip (36 of them play notes on it), parity build against GPGX with its Nuked core. The set has 47 games that play FM notes; [DIAGNOSTICS.md](docs/DIAGNOSTICS.md#ym2413-against-the-die-read-core) has the figures for all of them. | `core_diff`, 10,000 frames each | Differing audio frames fell from 22,529 with the old model to 100, all from two GPGX faults: a DC step as FM is switched on and a mute that reaches back in time. With those two corrected in a local GPGX build, all 39 games match in every frame. Against GPGX's default core 22,207 frames differ, as that core is itself an approximation. |
| Two more GPGX faults reproduced in the parity build only: the YM2413 loses its place at the end of some frames, and PSG levels wait for the next tick. | Same; `the_fm_chip_keeps_time_across_frames`, `a_psg_level_sounds_from_the_clock_of_its_write`, `an_fm_mute_spares_the_sound_before_it` | They explained every difference left in nine games, among them the PSG-only ones in Double Hawk, Dynamite Dux and Rambo III. The PSG change also settled the homebrew game Block Quest. |
| Q\*bert keeps the discrete SN76489AN of the SG-1000 in the shipping build. The parity build follows GPGX, which gives SG-1000 II cartridges the integrated chip. | `every_sg1000_console_has_the_discrete_psg`; `core_diff` | SG-1000: 68 of 68 identical in the parity build. The Othello Multivision's chip is inferred, **not checked** on a board. |
| Master System states are version 14, with the new FM layout. Versions 6–13 still load. | `state_of_version_13_loads_with_its_fm_layout`, `a_version_13_state_plays_on` | Pass. A note held across the load may differ in its last bits. |
| Speed. Envelopes that cannot move are skipped by one bit mask per timer step. | `CPU_TIME=1 PAIR=... target/core_bench`, 3,000 frames, both orders | The first exact version cost 57 ns a sample against 31 ns before; now 30.5 ns. Four FM games run 1–6% faster than at `f84b280`; Phantasy Star and Sonic the Hedgehog are unchanged. `scripts/arm-count.sh` was **not run** (Linux only). |
| Nothing else changes. | `bash scripts/check-exact.sh roms.txt 3000` with 108 games of all four systems | 103 identical to `f84b280`; the other five are FM games and differ in audio only. |
| Homebrew set, parity build. | `core_diff`, 10,000 frames each | 123 of 126 identical. `asciiwar`, `scorpionilluminati` and `io.sms` were known. |
| Baseline | `bash scripts/check.sh` | Pass: 324 default and 397 all-feature library tests, libretro smoke, offline rcheevos and the RA client check. `scripts/check-mobile.sh`, `scripts/check-flutter.sh` and `scripts/check-retroarch.sh` were **not run**. |

### 2026-12-20 · Longer Genesis replays and release checkpoint (M14k)

Retain the emulator from `8ad4ae7`. The [checks on main](https://github.com/koundinyalanka1/blastcore/actions/runs/50617424435)
passed on Linux, macOS, both mobile targets and both Flutter builds
at `981d431`, which added device measurements without changing the core.

Repeat the paired sweep below with `--frames 12000` and RGB565. Each
game runs 12,000 warmup and 12,000 timed frames in each order. The
table reports uncapped elapsed FPS on two Linux runners. These are
the ten selected replays. They do not replace the 327 shorter runs.

| Game | Neoverse-N2 main | GPGX | EPYC 7763 main | GPGX |
| --- | ---: | ---: | ---: | ---: |
| Error Rush | 3,744 | 3,981 | 3,256 | 3,213 |
| Rick Dangerous 2 | 3,159 | 3,207 | 2,436 | 2,441 |
| Virtua Worm 2 | 3,549 | 3,489 | 3,051 | 2,783 |
| Gravity Pig | 3,616 | 3,357 | 2,568 | 2,752 |
| Papi Commando Remix | 2,569 | 2,510 | 1,869 | 1,789 |
| Comix Zone | 2,473 | 2,326 | 1,796 | 1,724 |
| MegaGames 3 in 1 | 2,368 | 2,199 | 1,709 | 1,630 |
| VilQ Adventure | 3,060 | 2,523 | 2,342 | 1,911 |
| Sonic Blast (Master System) | 14,703 | 6,852 | 9,929 | 4,786 |
| Space Hawks | 5,867 | 5,822 | 3,234 | 3,937 |

Main won both orders on eight games on the N2 and seven on the EPYC.
Rick Dangerous 2 split orders on the EPYC. Neither runner recorded
a missed deadline on main over 240,000 timed frames. Both libraries
passed the callback checks. Peak audio clock error on main was
0.0214272 ms. Physical device FPS, speaker latency and thermal
measurements were **not run**.

#### Experiments held back

- Compare `d2387e5` (defer 68000 cycle accounting) and `14a3e96`
  (packed YM2612 panning and deferred phase masking) against main.
  With `HASH_STATE=1 STATE_EVERY=37`, `core_hash` matched video,
  PCM, memory and state through frame 12,000 on all eight Genesis
  games on both hosts. `scripts/check-response.py` with 1,200 warmup,
  12 settle and 180 replay frames matched both Start input paths on
  all 112 Genesis games. The cycle change increased instruction
  counts on 51 Genesis games on both ARM64 targets and 75 on x86-64.
- The YM2612 build reduced instructions on all 112 Genesis games.
  Median changes were −0.803% on Linux ARM64, −0.801% on Android
  ARM64 and −0.385% on x86-64. Use the 36-frame QEMU and 12-frame
  Callgrind windows below. It led GPGX on 108/112 Android ARM64
  counts. The longer EPYC run still showed a loss on Error Rush
  (3,143 vs 3,219 FPS), where main had won. Recheck this workload
  before promotion.
- The isolated Game Gear LCD build `db1027e` saved work on 50/50
  Game Gear titles on both ARM64 targets and x86-64. It increased
  work on other systems, including 13 Android ARM64 and 137 x86-64
  cases. Storing the difference between PSG channels in `afeb087`
  increased Android ARM64 work on 205/215 games. Both matched the
  215-game frame, sound and state checks described below.
- `cb82c25` aligns the 68000 operand sign bit before setting NZVC.
  The CPU vectors matched 261,894 states and cycle counts and
  55,606 address errors. It reduced Linux ARM64 work on all 112
  Genesis games but raised x86-64 counts on five. Keep it separate.

### 2026-12-20 · Device frame checks and the 327-cartridge rerun (M14k)

Recheck main `8ad4ae7` with both library orders and the same frame and
sample checks used for `7ead7d2`. The host results depend on CPU and
workload. The Android figures below count instructions on a guest CPU.

#### Native host timings

Use `FMT=rgb565 python3 scripts/sweep-frame-pacing.py <library> local-media/gpgx_ref.so all.list pairs --bench ./core_bench --frames 1200 --resume`.
On Linux Neoverse-N2, each column shows median uncapped FPS across
games. Each rate combines both orders after 1,200 warmup frames per
order. The final column counts games with less elapsed time in both
orders. Process CPU time gave the same winners.

| System | Main FPS | GPGX FPS | Both orders |
| --- | ---: | ---: | ---: |
| Genesis | 3,524.7 | 2,637.6 | 109/112 |
| Game Gear | 14,083.0 | 9,122.2 | 50/50 |
| Master System | 13,368.7 | 7,962.2 | 115/115 |
| SG-1000 | 13,847.0 | 8,125.0 | 50/50 |
| All cartridges | 11,829.1 | 6,783.5 | 324/327 |

The three Genesis losses were Error Rush (3,724 vs 3,977), Rick
Dangerous 2 (3,144 vs 3,218) and Virtua Worm 2 (3,535 vs 3,553).
Master System Sonic Blast reached 13,369 vs 6,828. On an AMD EPYC
9V74, repeat the same command on a 22-game priority list. Main won
both orders on 20, including Sonic Blast (11,617 vs 6,227). It lost
on Gravity Pig (3,313 vs 3,403) and Space Hawks (4,401 vs 5,228).
Both games won on the N2.

The N2 and EPYC runs covered 784,800 and 52,800 timed frames per
core. Main missed zero deadlines on either clock. Both libraries
passed the per-frame audio and video delivery checks, with a maximum
audio clock error of 0.0214272 ms on main. These checks measure core
callbacks. They cannot detect latency in a phone's display or speakers.

#### Android and additional experiments

For Android ARM64, use the API 24 NDK harness described below, with
1,200 warmup, 12 settling and 36 measured frames per game. On
`qemu-aarch64 -cpu cortex-a53` main beat GPGX on instruction count
on 315/327 cartridges. There were 107/112 Genesis, 45/50 Game Gear,
114/115 Master System and 49/50 SG-1000 wins. In addition to the
five Genesis gaps recorded below, the losses were The Ottifants,
Ren & Stimpy, Sonic 2, Defenders of Oasis, Space Harrier, Space Hawks
and Bank Panic.

- On the same Android run, packing the YM2612 stereo sum in `8f5f91a`
  lowered work on 112/112 Genesis games (median −0.636%). Five
  unrelated 8-bit runs added 4 to 8 instructions over 36 frames.
  With the 12-frame x86-64 Callgrind check, Genesis improved by a
  median 0.254%, with 215 unchanged. Specializing 68000 TST in
  `4295421` increased work relative to `8f5f91a` on 43 Genesis
  games on Android and 31 on x86-64. Keep the TST change separate.
- On both native hosts, the two experimental builds matched main
  under `HASH_STATE=1 STATE_EVERY=37 ./core_hash <library> <rom> 600`
  in RGB565 on all 327 and XRGB8888 on 112 Genesis games. Six
  6,000-frame checks and the Pico and Sega CD rewind fixtures also
  matched. The TST build passed 261,894 state and cycle cases plus
  55,606 address errors. The maximum tone difference for both
  experiments was 0.17 dB. Use the vector and tone commands below.
- The mapper and LCD build `ba57b25` beat GPGX on 214/215 Android
  8-bit counts, missing Bank Panic by 1.90%. It also increased work
  against main on 22 Android and 16 x86-64 games. Keep it separate.
  All 215 matched in RGB565 and XRGB8888, including a further 50
  Game Gear replays each with the extended view and LCD filter.
- On Android ARMv7 from boot, the NEON impulse loop in `6e44d30`
  saved instructions on 53/62 games against main with the other
  nine unchanged. All measured pictures and PCM matched the host.
  Baku Baku Animal went from 1,574,005 to 1,254,038 instructions
  per frame against 1,263,169 for GPGX. The five `chips::blip::tests`
  passed on `qemu-arm -cpu cortex-a7` and on
  `-cpu cortex-a7,neon=off,vfp-d32=off`, checking the advertised
  hardware capability first. Disabling NEON alone was an invalid
  QEMU configuration.

#### Measuring a connected Android device

The [device instructions](docs/DIAGNOSTICS.md#paired-measurements-on-an-android-device)
use `--adb SERIAL` and optional `--android-cpu N` on the existing paired
sweep. Verify each transfer, preserve the extension, run both orders,
pull both audio and timing traces and clean up the temporary directory.
The resume identity includes the OS build, model, ABI, CPU selection
and a digest of the serial. The benchmark is a separate shell executable.
No app, packaged core, runtime download or ROM distribution changes.

- [Checks for `71f683a`](https://github.com/koundinyalanka1/blastcore/actions/runs/50616818246)
  passed `bash scripts/check.sh` on Linux and macOS. The Python sweep
  tests substitute the ADB transport, run the host benchmark in both
  orders and check verified transfers, cache identity, corrupt transfers,
  invalid device selection and cleanup.
- `bash scripts/check-mobile.sh android` used NDK 30.0.16248370 to
  build the benchmark for API 24
  arm64-v8a, armeabi-v7a and x86_64 and check the core libraries.
  The iOS packaging and both Flutter checks also passed.
- **Not run** on a physical Android or iOS device. Device FPS, Android
  shell permissions and affinity, thermals, sustained battery use,
  end-to-end audio latency and store review remain unverified.

### 2026-12-20 · 68000 timing, YM2612 clocks and sample queues (M14k)

Starting at `1e7a922`, [`67acf52`](https://github.com/koundinyalanka1/blastcore/commit/67acf520292ef47c04d8c1280ac03780873d8325)
looks up MOVE operand costs and legality by size, mode and register.
Charge the cycles after the source read so a fault still reports the
right phase. Poll loops bound a run by both the next refresh and the
target before dividing. Two-instruction loops can account for a
single refresh directly. Tests check 12,288 MOVE encodings and 2,720
refresh and deadline combinations against the previous rules.

The YM2612 can emit constant runs between register accesses when
all envelopes are off and timers, CSM, LFO and SSG-EG are inactive.
Run one clock first, then account for feedback, phase, envelope
counter wrap and the DAC's held channel. Tests compare 174,480 clocks
and the next key-on, and split audio at DAC writes one master clock
either side of a sample boundary. The stereo treble filter uses
widening NEON multiplies on AArch64. x86-64 checks for AVX2 before
packing RGB565 in groups of 16 pixels, leaving the tail to scalar code.

[`7ead7d2`](https://github.com/koundinyalanka1/blastcore/commit/7ead7d24132bb463331a848aef74f0c533ee3e68)
stores YM2612 and PSG output in contiguous buffers. Mix their common
prefix and retain any leading samples of the faster chip in order.
The state layout, audio rates, CPU clocks, draw schedule and ABI
stay unchanged. No JIT, runtime code download, app pin or bundled
media change.

#### Correctness

- `bash scripts/check.sh` passed on Linux and macOS for
  [the CPU and FM changes](https://github.com/koundinyalanka1/blastcore/actions/runs/50607690358)
  and [the mixer](https://github.com/koundinyalanka1/blastcore/actions/runs/50607719809).
  Each run also passed both mobile packaging and Flutter jobs.
- On native AArch64 and x86-64 Linux, compare each build with the
  starting revision using `FMT=rgb565 HASH_STATE=1 STATE_EVERY=37 ./core_hash <library> <rom> 600`
  from `tests/core_hash.c`. All 327 cartridges (200 additional and 127
  homebrew) matched per frame for video, PCM, exposed memory and state.
  Repeating with XRGB8888 on 50 Genesis and 50 Game Gear cartridges
  also matched. With `REWIND=150,330`, the Pico and Sega CD fixtures
  matched in RGB565, XRGB8888 and 0RGB1555.
- [Additional checks](https://github.com/koundinyalanka1/blastcore/actions/runs/50607100183)
  on both architectures used the same 68000, YM2612 and mixer code
  with experimental video and PSG changes in `5db4f9c`.
  `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib cpu::m68000::tests -- --include-ignored --nocapture`
  passed 261,894 CPU state and cycle cases and 55,606 address errors.
  `GPGX_CORE=local-media/gpgx_ref.so bash scripts/check-tones.sh <library>`
  measured a maximum difference of 0.17 dB against a 0.30 dB limit.
  `FMT=rgb565 HASH_STATE=1 STATE_EVERY=37 BASE=1e7a922 bash scripts/check-exact.sh local-media/roms 1200`
  matched 127 of 127 homebrew cartridges.

#### Work per frame

Use the `tests/arm_count.c` harness with RGB565 and the same state
after 1,200 scripted frames. Settle for 12 frames, then count 36 on
Linux AArch64 with `qemu-aarch64 -cpu cortex-a53` and the QEMU 8.1.1
counter described below. Compare the live video and PCM hashes to
the host using `-DHASH_AV` before counting. All 11,772 frames matched
per build. GPGX `51348f6` used its own state. Count 12 frames on
Linux x86-64 using `valgrind --tool=callgrind --toggle-collect=arm_count_window`.
Use one toolchain per comparison.

| System | Games | Median AArch64 change | Median x86-64 change | Fewer AArch64 instructions than GPGX |
| --- | ---: | ---: | ---: | ---: |
| Genesis | 112 | −1.959% | −6.647% | 109 |
| Master System | 115 | −0.590% | −10.394% | 115 |
| Game Gear | 50 | −0.736% | −5.489% | 47 |
| SG-1000 | 50 | −0.508% | −11.907% | 50 |
| Total | 327 | −0.883% | −8.769% | 321 |

Both `67acf52` and `7ead7d2` reduced instructions on all 327 games
against `1e7a922` on both targets. The table gives the combined change.
The mixer alone reduced Genesis work on all 112 games by a median
0.814% on AArch64 and 0.802% on x86-64. On the 215 other cartridges
it added one AArch64 instruction per frame and left x86-64 counts
unchanged. The six remaining AArch64 gaps against GPGX were The
Ottifants (+6.34%), Comix Zone (+3.67%), Ren & Stimpy (+3.53%),
Game Gear Sonic 2 (+2.79%), VilQ Adventure (+2.59%) and MegaGames
3 in 1 (+1.74%). Earlier ARM results used different builds.

#### Frame timing and sample delivery

Run `FMT=rgb565 python3 scripts/sweep-frame-pacing.py <candidate> <peer> all.list pairs --bench ./core_bench --frames 1200 --resume`.
On Linux Neoverse-V3, `7ead7d2` beat GPGX in both library orders in
elapsed and process CPU time on all 327 games. Each rate below is the
median of the per-cartridge uncapped FPS over both orders. The
1,200 warmup frames per order are excluded.

| System | Blastcore FPS | GPGX FPS | Games faster in both orders |
| --- | ---: | ---: | ---: |
| Genesis | 4,722.8 | 3,189.8 | 112/112 |
| Master System | 18,105.4 | 9,179.5 | 115/115 |
| Game Gear | 19,036.1 | 10,407.8 | 50/50 |
| SG-1000 | 18,689.8 | 9,094.0 | 50/50 |

Both cores passed the input, picture and sample-delivery checks.
Across 784,800 timed Blastcore frames there were zero late frames
on either clock. Peak audio clock error was 0.0214272 ms. Sonic
Blast on Master System reached 17,505 vs 7,909 FPS. Sonic 2 reached
3,253 vs 2,896 on Genesis and 11,907 vs 9,087 on Game Gear.

Against `1e7a922` on that runner, `7ead7d2` won both orders on 222,
split on 102 and lost both on Virtua Racing (−0.81%), Break an Egg
(−0.39%) and Griel's Quest (−0.21%). Median paired gain was 1.44%.
Compared with `67acf52` alone, the mixer's median Genesis throughput
fell 0.33% on Neoverse-V3 and 0.49% on an AMD EPYC 7763. Reduced
instruction counts do not guarantee lower elapsed time.

On the EPYC, both candidates beat `1e7a922` in both orders on the
35-game priority set. Against GPGX, `7ead7d2` won both on 29, split
Comix Zone and lost both on MegaGames 3 in 1, Papi Commando Remix,
Error Rush, Rick Dangerous 2 and Space Hawks. Both cores passed A/V
checks, with no late Blastcore frames.

Keep the separate `5db4f9c` LCD, PSG and RGB565 experiments off
main. They led GPGX on 324 of 327 AArch64 instruction counts and
322 of 327 Neoverse-N2 timings in both orders, but seven Master
System games needed more AArch64 instructions than `1e7a922`.
Physical low-end devices, sustained power and heat, speaker and
display latency, signed store packages, store review and real Pico
and Sega CD titles were **not run**. These checks cover core callback
timing and emulation work over the tested segments.

#### 68000 interrupt scheduling

[`41857f8`](https://github.com/koundinyalanka1/blastcore/actions/runs/50609489078)
collects stalls, interrupt transitions and Z80 control writes in
one event flag. [`b8a29ab`](https://github.com/koundinyalanka1/blastcore/actions/runs/50609656873)
samples the interrupt level once at the start of a plain instruction
run. A VDP control write that changes the level ends the run even if
the level falls. The regression test disables a masked VBlank and
checks the level seen by the very next instruction. All six project
checks passed for each change.

For 112 Genesis games, repeat the RGB565 state comparison above for
1,200 frames against `7ead7d2`. All matched. Repeat the 68000 vectors
and tone sweeps with `b8a29ab`. All state, cycle and address-error
cases passed again and the largest tone difference was 0.17 dB.
The event flag alone added 0.0014% work on Pingouin Bleu. Together
the changes reduced instruction counts on 112 of 112 games against
`7ead7d2` on both Linux targets, median 1.827% on AArch64 and 1.478%
on x86-64. All 112 now led GPGX in the Linux AArch64 window, including
Comix Zone (0.97%), MegaGames 3 in 1 (0.76%) and VilQ Adventure
(0.37%).

The 327-game Linux AArch64 repeat with `b8a29ab` kept the
215 other instruction counts unchanged from `7ead7d2`, so the
full result was 324/327 ahead of GPGX. The remaining games were
The Ottifants, Ren & Stimpy and Sonic 2 on Game Gear. All 327
matched video, audio and state over 1,200 frames.

#### Longer repeats and controls

With `--frames 12000` on Neoverse-N2, `7ead7d2` beat `1e7a922`
in both orders on all three short-run losses. Virtua Racing gained
0.87%, Break an Egg 0.50% and Griel's Quest 1.07%. These repeats
used a different CPU. Against GPGX, `7ead7d2` won both orders on
13 of 16, split Klax and lost both on Papi Commando Remix and
Virtua Worm 2. Repeating the ten Genesis games with the interrupt
changes gave ten wins in both orders. There were no A/V failures
or missed Blastcore deadlines in any of these comparisons.

| Genesis title | `b8a29ab` FPS | GPGX FPS |
| --- | ---: | ---: |
| Comix Zone | 2,468 | 2,327 |
| Gravity Pig | 3,613 | 3,356 |
| Klax | 3,370 | 3,244 |
| MegaGames 3 in 1 | 2,353 | 2,190 |
| Papi Commando Remix | 2,559 | 2,507 |
| Sonic 2 | 3,065 | 2,509 |
| Sonic 3 | 2,663 | 2,139 |
| VilQ Adventure | 3,057 | 2,519 |
| Virtua Racing | 1,400 | 1,122 |
| Virtua Worm 2 | 3,526 | 3,479 |

On both hosts, repeat the 600-frame state comparison in RGB565 and
XRGB8888 and run
`FMT=rgb565 python3 scripts/check-response.py <probe> <rom> <state> --compare <base-probe> --warm 1200 --settle 12 --frames 180`
using `tests/arm_count.c` with `-DHASH_AV`. Compare `7ead7d2` on 327
games and `b8a29ab` on 112 Genesis games against `1e7a922`.
Both the Start-down and Start-up replays matched their counterparts
in video hashes and stereo samples. Comparing the two input choices,
178 games changed the picture, 215 changed audio and 165 changed
both. All ended with the same number of sample pairs. The remaining
99 games did not respond in either stream in this window.

#### Android builds and remaining work

For NDK 27.2.12479018 API 24, the static `tests/arm_count.c` programs
initially aborted before `main`. Bionic rejected an 8-byte aligned
TLS segment. Reserve one aligned byte of native TLS in this harness
only. `llvm-readelf -l` reported alignment 0x20 for ARMv7 and 0x40
for AArch64. Both passed startup and the replay checks. Use
`scripts/arm-count.sh` with `FMT=rgb565 SETTLE=12`, 1,200 warmup and 36
counted frames to reproduce the window. The sweeps linked the same
static harness with the NDK and used QEMU block counters. The reference
was built separately using NDK Clang for each architecture.

- On `qemu-aarch64 -cpu cortex-a53`, `7ead7d2` reduced work on
  327/327 against `1e7a922` and led GPGX on 313/327. With `b8a29ab`,
  Genesis improved on 112/112 against both earlier builds, median
  −3.81% vs `1e7a922`. The lead over GPGX grew from 99/112 on
  `1e7a922` to 107/112. Remaining gaps were Comix Zone (+4.08%),
  VilQ Adventure (+3.44%), MegaGames 3 in 1 (+3.00%), Papi Commando
  Remix (+1.26%) and Virtua Worm 2 (+0.07%).
- With `ARCH=a32 FROM_BOOT=1` and `qemu-arm -cpu cortex-a7`,
  `7ead7d2` improved all 14 priority games against `1e7a922` but
  beat GPGX on only Sonic Blast and Virtua Racing. `b8a29ab` reduced
  work further on all eight Genesis games, beating GPGX on three.
  Video and PCM matched the host for every measured frame on both
  Android targets.
- Keep the combined LCD, Mode 4 sprite and dense PSG build `cb8deda`
  separate. It led GPGX on all 327 Linux AArch64 windows but raised
  Android AArch64 instruction counts on 38 games against `1e7a922`.
  The separate `533694d` trial raised x86-64 work on 65 Master System
  and all 50 SG-1000 games against `7ead7d2`. With packed YM2612
  panning in `0a09847` the combined Android build led on 321/327.
  Recheck that mixer independently of the shared 8-bit changes.
  Device FPS, audio latency at the speaker and store approval remain
  unverified.

### 2026-12-20 · Cartridge results for the CPU, FM and LCD trials (M14k)

The verification branch compares three changes in sequence against
`47f8573`. The first two are the 68000 wait loop and YM2612 experiments
described below. [`fb7bcaa`](https://github.com/koundinyalanka1/blastcore/commit/fb7bcaa38e7a58c0ea98715dac06a79719b84915)
limits native Game Gear Mode 4 rendering to the LCD when the frontend
uses the cropped view. Sprite evaluation and collisions still run on
hidden rows. Extended display, glasses and SMS compatibility keep the
full frame. Its [baseline](https://github.com/koundinyalanka1/blastcore/actions/runs/50604263814)
passed on macOS and Linux including the mobile and Flutter checks.

- `FMT=rgb565 HASH_STATE=1 STATE_EVERY=37 BASE=<parent> bash scripts/check-exact.sh all.list 600`
  on [127 homebrew games](https://github.com/koundinyalanka1/blastcore/actions/runs/50604573906/job/156146908023)
  and equivalent paired `tests/core_hash.c` runs on 200 additional
  cartridges matched across the changes. Each build reproduced the
  picture, PCM, exposed memory and state over 196,200 frames with
  periodic restores. On 50 Game Gear games the LCD change also matched
  its parent at XRGB8888 with default options, `gg_extra` enabled and
  `lcd_filter` enabled, 600 frames per configuration.
- `FMT=rgb565 python3 scripts/sweep-frame-pacing.py <candidate> <peer> all.list pairs --bench ./core_bench --frames 1200 --resume`
  ran both library orders on x86-64 Linux. The table compares
  `fb7bcaa` with GPGX `51348f6`. Each row reports the median uncapped
  FPS on one runner. The two collections ran on separate machines.

| Collection | System | Blastcore | GPGX | Won both | Split | Lost both |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Additional | Genesis | 2,517 | 2,101 | 46 | 0 | 4 |
| Additional | Game Gear | 11,168 | 7,553 | 49 | 0 | 1 |
| Additional | Master System | 8,819 | 6,670 | 49 | 1 | 0 |
| Additional | SG-1000 | 10,727 | 5,523 | 50 | 0 | 0 |
| Homebrew | Genesis | 3,604 | 2,724 | 59 | 0 | 3 |
| Homebrew | Master System | 12,701 | 7,295 | 64 | 0 | 1 |

All 784,800 timed candidate frames met their deadlines. Both cores
passed the input, video and sample-delivery checks. Peak candidate
clock error was 0.02143 ms. Sonic Blast on Master System reached
9,189 vs 5,667 FPS. Sonic 2 still trailed on Genesis (1,824 vs 1,897)
and Game Gear (6,585 vs 6,623). The LCD change beat its parent on all
50 Game Gear cartridges in both orders, median gain 8.54%. Against
`47f8573` the combined candidate lost both orders on 15 additional and
89 homebrew games. Shared-runner timings vary. Repeat on the same CPU
before attributing a difference to an individual change.

#### AArch64 work per game

The Linux AArch64 static build used `tests/arm_count.c`, a QEMU 8.1.1
translation-block counter between the two `arm_count_mark` calls and
`qemu-aarch64 -cpu cortex-a53`. After 1,200 scripted frames, restore a
common Blastcore state, settle for 12 frames and measure frames
1,212–1,247. GPGX used its own state. All four Blastcore builds matched
the host's RGB565 and PCM hashes for every measured frame. Instruction
counts depend on the toolchain and target. The Android counts in the
earlier entries belong to a different build.

| Change vs its immediate parent | Set | Less work | Equal | More work | Median change |
| --- | --- | ---: | ---: | ---: | ---: |
| 68000 `e9d9675` | 112 Genesis | 96 | 15 | 1 | −0.107% |
| YM2612 `e2e1b80` | 112 Genesis | 40 | 0 | 72 | +0.044% |
| LCD `fb7bcaa` | 50 Game Gear | 35 | 0 | 15 | −0.417% |

Against GPGX the baseline led on 317 games and the combined trial
on 319. Remaining gaps were Comix Zone (+5.76%), VilQ Adventure
(+4.66%), MegaGames 3 in 1 (+3.69%), The Ottifants (+2.48%),
Ren & Stimpy (+1.59%), Papi Commando Remix (+1.57%), Virtua Worm 2
(+0.56%) and Klax (+0.39%). Keep all three changes on the verification
branch. Gravity Pig cost 0.026% more with the 68000 change, active
sound drivers need cheaper FM handling and the display change added
work on 113 of 115 Master System games. Repeat the whole set before
acceptance. Physical low-end device FPS, speaker and display latency,
thermal soak, signed store builds and real Pico and Sega CD media were
**not run** in this sweep.

### 2026-12-20 · Resumable FPS and audio sweeps (M14k)

`scripts/sweep-frame-pacing.py` measures each cartridge with both
library orders. It stores both summaries and frame logs together only
after checking both captures. On `--resume`, the run settings, paths
and content digests select the pair and the checker reads the traces
again. `--require-ahead` requires two elapsed wins and passing audio,
video and input checks for both cores on every game. `AV_SYNC=1` now
requires each library to accept the requested pixel format.

- [Verification run](https://github.com/koundinyalanka1/blastcore/actions/runs/50600065303)
  of `bash scripts/check.sh` passed on Linux and macOS, including
  `python3 tests/test_frame_pacing.py` (seven tests) and
  `python3 tests/test_frame_sweep.py` (two tests). The sweep tests
  ran separate copies of the same core on authored Genesis and Game
  Gear images, with 330 warmup and 330 timed frames per order. They
  checked partial recovery, reuse of a complete pair, rejection of
  a damaged trace, separate pixel formats and invalidation after a
  same-length cartridge replacement. These runs check the harness
  and provide no speed comparison with GPGX.
- The new runner against the local 327-game set and physical phone
  timing were **not run**. Use the command in `docs/DIAGNOSTICS.md`
  on the 32-game queue first. The earlier FPS table below used the
  original paired captures.

### 2026-12-20 · Genesis timing experiments awaiting game measurements (M14k)

These two changes are on the verification branch. Neither is part of
the published emulator or the 327-game measurements below.

- [`e9d9675`](https://github.com/koundinyalanka1/blastcore/commit/e9d9675e6c0772a0a4768f3622136f12e486dea9)
  bounds a wait loop by the earlier of the scheduler target and
  the next refresh plus the final branch duration. The scheduler can
  then divide once. A two-instruction pass short enough to fit one
  refresh period with a stall uses the exact fetch that stalled.
  [CI](https://github.com/koundinyalanka1/blastcore/actions/runs/50599568532)
  passed `bash scripts/check.sh` on Linux and macOS, including
  2,720 new boundary cases, the randomized comparison with individual
  instructions, and the whole-frame test with loop skipping disabled.
- [`e2e1b80`](https://github.com/koundinyalanka1/blastcore/commit/e2e1b8083036eada3b8ac69cf3c2ff077f8e0094)
  adds batching between YM2612 accesses with all envelopes off and
  timers, LFO, CSM key activity and SSG-EG inactive. It refreshes
  pending register changes before testing SSG-EG. The ordinary sample
  path supplies the level, including DAC panning and ladder offsets.
  [CI](https://github.com/koundinyalanka1/blastcore/actions/runs/50599781158)
  passed `bash scripts/check.sh` on both hosts with 313 default,
  386 all-feature and 30 libretro library tests. Across 84 cases the
  batched output matched 174,480 individual clocks, serialized state
  and 64 more clocks per case after key-on. A Z80 DAC write one master
  clock before, on or after a sample edge selected the expected first
  changed sample. Both experiments passed the Android and iOS
  packaging and Flutter checks.
- Real-game `scripts/check-exact.sh`, paired FPS, ARM instruction
  counts and device playback were **not run** for these candidates.
  Compare each against its parent before accepting either. In
  particular, check the cost of the audio guard in games with active
  FM music and repeat Sonic 2 frame 2,295 on an isolated CPU.

### 2026-12-20 · Exact 16-bit video and audio checks (M14k)

`tests/core_hash.c` used to accept the first pixel format offered by the
core. An exact comparison with `FMT=rgb565` could therefore exercise
XRGB8888. The harness now negotiates the requested format, rejects an
invalid selection or pitch and optionally converts XRGB8888 to a 16-bit
reference image before hashing. `scripts/check-exact.sh` keys its cache
on both `FMT` and `HASH_AS`.

- [CI for `ff851a6`](https://github.com/koundinyalanka1/blastcore/actions/runs/50599223311)
  ran `bash scripts/check.sh` on Linux and macOS. Both passed. The
  libretro check compared 12 frames per format on the authored Genesis,
  Master System, Game Gear, SG-1000, Pico and Sega CD fixtures. RGB565
  and 0RGB1555 matched the independently packed XRGB8888 frames.
  Audio, exposed RAM and full state hashes matched through
  `STATE_EVERY=5 REWIND=4,9`. The invalid format check passed.
- `bash scripts/check-mobile.sh android host` on Linux and
  `bash scripts/check-mobile.sh ios host` on macOS passed for this
  revision. The emulator and packaged core code are unchanged.
- `FMT=rgb565 HASH_STATE=1 STATE_EVERY=37 bash scripts/check-exact.sh roms.list 600`
  over the local cartridge set was **not run** with this harness.
  Physical device timing and speaker latency were **not run**.

### 2026-12-20 · Cartridge performance retest queue (M14k)

These measurements come from the 19 December local trial Q100, based
on `7e00872`. The published performance baseline remains `3cb1cbb`.
Q100 has **not passed** the full acceptance checks. Keep its results
separate from release data and from the later 68000 and RGB565 trials.

Using the QEMU counter and `tests/arm_count.c` markers described below,
restore frame 1,200 and run `FMT=rgb565` on Cortex-A53 for 12 settling
frames and 36 measured frames. All 327 instruction counts fell versus
`3cb1cbb`. The lead columns count games using fewer instructions than
GPGX `51348f6`. These measurements do not establish device FPS.

| System | Games | Baseline leads | Q100 leads | Median reduction vs baseline |
| --- | ---: | ---: | ---: | ---: |
| Genesis | 112 | 96 | 97 | 1.529% |
| Master System | 115 | 114 | 115 | 3.630% |
| Game Gear | 50 | 44 | 47 | 5.994% |
| SG-1000 | 50 | 49 | 50 | 5.586% |
| All | 327 | 303 | 309 | 2.793% |

Start with these 12 largest gaps. The percentages are the extra
instructions per frame relative to GPGX in the same window.

| System | Game | Extra work |
| --- | --- | ---: |
| Genesis | Comix Zone | 13.0% |
| Genesis | papicommandoremix | 10.7% |
| Genesis | vilqadventure | 9.8% |
| Genesis | errorrush | 9.6% |
| Genesis | MegaGames 3in1 Vol. 1 | 8.8% |
| Genesis | virtuaworm2 | 5.9% |
| Game Gear | The Ottifants | 5.9% |
| Game Gear | Ren & Stimpy | 5.8% |
| Genesis | rickdangerous2 | 5.7% |
| Genesis | Road Rash II | 5.7% |
| Genesis | Klax | 4.2% |
| Genesis | radrhino | 3.0% |

The other five Genesis gaps were Streets of Rage 2, Crack Down,
Gunstar Heroes, Barkley Shut Up and Jam! and Premier Manager 97.
Recheck both Game Gear Sonic titles to cover the remaining Game Gear
gap. Include Sonic Blast (Brazil), Golden Axe, Space Hawks, Waimanu
and Alex Kidd in Shinobi World on Master System, Flicky, Orguss,
Champion Soccer, Wonder Boy and Bank Panic on SG-1000, and Barbarian,
Sonic 2 and Sonic 3 on Genesis. That gives 32 retests before a full
sweep.

- The 12-frame XRGB8888 counts after restore improved on all 327
  games for ARMv7 NEON, AArch64 and x86-64. With NEON off, Bloki,
  Galactic Revenge, Acid Reflux and Disney's Ariel the Little Mermaid
  regressed by up to 0.266%. A revised scalar loop cleared those four
  in an 11-game spot check. The full rerun still needs verification.
- In the paired `FMT=rgb565 AV_SYNC=1` run with 1,200 warmup and
  1,200 timed frames per order, Genesis Sonic 2 frame 2,295 exceeded
  its 16.69 ms budget in both orders. Restoring 12 frames earlier
  reproduced the live picture and PCM on the host, both ARMv7 paths
  and AArch64. Over 100 shared-host replays the frame delivered
  889 stereo pairs every time. Median process CPU time was 1.123 ms,
  with one CPU miss and five elapsed misses. Recheck on an isolated
  CPU before attributing the spike to emulation.
- `bash scripts/check-tones.sh "$core"` passed with a maximum
  difference of 0.17 dB. The synthetic Pico and Sega CD cases matched
  for 600 frames each with state hashing and rewind. The full
  `bash scripts/check.sh` and 327-game `scripts/check-exact.sh`
  results remain unconfirmed for this trial. Physical device timing,
  real Pico and Sega CD gameplay, and iOS qualification were **not run**.

### 2026-12-19 · Audio delivery on each emulated frame (M14k)

The optional `AV_ROWS` log in `tests/core_bench.c` now records stereo
sample counts at each frame, including the warmup. Measurements still
time only `retro_run`. The writes and clock checks run after timing.
`scripts/check-frame-pacing.py` reconstructs the sample clock from
those counts and checks the totals, missing audio, peak and final
offsets against the summary at the core's own rates. It detects a
sample moving between frames even when the totals and peaks match.
Two older logs can still be compared. They report zero frames checked
for per-frame sample agreement.

- `bash scripts/check.sh` passed 309 default, 382 all-feature and 30
  libretro tests, the CLI signatures, C ABI, five offline rcheevos
  maps and the threaded RetroAchievements client.
- `python3 tests/test_frame_pacing.py` passed seven tests, including
  changed warmup and timed delivery, mixed formats and invalid counts.
- Built with `cc -std=gnu11 -O3 -Wall -Wextra -Werror tests/core_bench.c -ldl`
  and ran both orders against GPGX as in the results below. For the
  next eight cartridges per system, prioritizing remaining speed
  gaps, all 76,800 corresponding frames matched sample counts across
  orders (2,400 per title, including warmup). Ran the remaining 295
  cartridges for 600 frames per order. All 253,800 corresponding
  frames across the 327 games matched. The largest Blastcore
  clock error was 0.0214272 ms. Rechecking the earlier 327 pairs with
  the updated checker reproduced the elapsed and CPU win counts.
- Compared the additional 52 RetroPal audio scripts below against
  GPGX on Linux, 301,200 frames per core. In the walking script,
  Wonder Boy III first produced nonzero PCM on frame 2,834 in both.
  The resulting tails differed (28 frames with nonzero PCM against
  20). The 17 other games produced zero-valued samples on all three
  scripts in both cores. Audibility in other scenes is unverified.
- Cross-built the benchmark using Android NDK r30 API 24 Clang for
  arm64-v8a, armeabi-v7a and x86_64. `scripts/check-android-segments.py`
  passed all three executables. No core binaries, ABIs or store
  packaging changed. Phone playback and iOS builds were **not run**.

### 2026-12-19 · Paired performance across the cartridge set (M14k)

On Linux x86-64, ran `tests/core_bench.c` with
`FMT=rgb565 AV_SYNC=1 AV_ROWS="$log" PAIR="$peer"` on core
`3cb1cbb` and GPGX `51348f6`. Used both library orders, alternating
the first core each frame and replaying the same controls. Pinned
both runs to the same CPU, with 1,200 warmup and 1,200 timed frames
per order. Checked each pair with `scripts/check-frame-pacing.py`.
Combining the two timed intervals for each game gives its uncapped
FPS (total frames divided by total elapsed seconds). The two FPS
columns below are the medians of those per-game rates. The win
counts compare each order separately.

| System | Blastcore FPS | GPGX FPS | Both faster | Split | Both slower |
| --- | ---: | ---: | ---: | ---: | ---: |
| Genesis | 1,083.4 | 1,024.3 | 76 | 15 | 21 |
| Master System | 4,762.1 | 3,440.0 | 104 | 4 | 7 |
| Game Gear | 4,069.3 | 3,225.9 | 39 | 6 | 5 |
| SG-1000 | 5,280.1 | 3,375.7 | 50 | 0 | 0 |
| Total | 3,735.4 | 2,707.3 | 269 | 25 | 33 |

The separate process CPU clock put Blastcore ahead in both orders
on 270 games, split on 20 and behind twice on 37. Of 784,800 timed
Blastcore frames, 472 exceeded the game-specific elapsed deadline
and 316 exceeded it in process CPU time. Neither clock recorded
a late frame at the same index in both orders for any game. The
largest core audio clock error across warmup and timing was
0.0214272 ms. All 327 had matching total sample counts across
orders, with input polls, video and audio every frame.
The measurements describe host throughput. Physical phone timing,
display and speaker latency were **not run**.

### 2026-12-19 · Device builds and timing follow-up for 3cb1cbb (M14k)

- `bash scripts/check-mobile.sh android host ios` passed Android API 24
  builds for arm64-v8a, armeabi-v7a and x86_64 with NDK r30. The
  three shared libraries measured 1,561,568, 1,185,236 and 1,579,776
  bytes. Segment checks included 16 KiB alignment and disallowed
  writable executable segments. The ARMv7 scan reported zero flagged
  store-multiple loops. The host passed the 25-symbol ABI smoke test.
  iOS was **not run** because Xcode and the iOS SDK were unavailable.
- `bash scripts/check-tones.sh "$core"` passed the PSG, YM2612 and
  YM2413 sweeps against GPGX with a maximum 0.17 dB difference
  in the measured fundamentals (limit 0.30 dB).
- `bash scripts/check-retroarch.sh` passed the six authored system
  fixtures in headless RetroArch. All seven single-content runs
  saved and reloaded states, including both ISO and CUE. Loading
  the M3U state restored disc two after selecting disc one.
- With `FMT=rgb565`, the local ARMv7 Linux builds of the
  `tests/arm_count.c` harness ran 1,200 frames from power-on,
  then 12 settling and 36 measured frames under
  `qemu-arm -cpu cortex-a7`. The same 114 cartridges used fewer
  instructions than `58a53e2` in every case (median −5.568%).
  The count ahead of GPGX rose from 41 to 63 with all earlier leads
  intact. Genesis reached 27/47, Master System 15/25, Game Gear
  14/24 and SG-1000 7/18. Sonic Blast was 32.554% below GPGX,
  Virtua Racing 2.484% below and Sonic 3 still 7.210% above.
  The selection emphasizes difficult games. CPU work and frontend
  checks leave physical phone timing and store qualification open.

### 2026-12-19 · Cartridge CPU waits, scanlines and sound (M14k)

Advance plain 68000 DBF delays through verified NOPs, charging bus
refresh and leaving the final branch and scheduler boundary to normal
execution. Accept unchanged immediate MOVEA.L reloads in short polling
loops. A rejected delay has a separate cache so that a DBF and an
ordinary poll sharing one address cannot disqualify each other. That
case had doubled the instruction count in Williams Arcade's Greatest
Hits during development. The final build reduced AArch64 RGB565
work there by 3.657%. On Z80, combine the common interrupt and HALT
checks where profitable and handle V-counter waits within one scanline.
Recheck the code and execute a real pass before skipping repeats.

During scheduled rendering, track Genesis palette changes at the
writes and cache sprite Y positions on the Master System family until a
relevant write. Keep sprite evaluation, collision and overflow timing
even when reusing the background. Expand indexed TMS colours in blocks
on supported CPUs. For Genesis without CD audio, mix in groups of 64
lines and drain the PSG impulse response before repeating a constant
sample. Unit periods still toggle every tick. Use widening signed
multiplies for the existing nine-tap filter on 32-bit ARM Linux and
Android. Save formats, input scripts, sample rates and C and libretro ABIs
are unchanged.

- `bash scripts/check.sh` passed 309 default, 382 all-feature and 30
  libretro library tests, the two CLI signatures, ABI smoke, all five
  offline rcheevos maps and the threaded RA client.
- `BASE=a84f4ec HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh "$list" 600`
  matched all 327 games for 600 frames apiece. Synthetic Pico and
  Sega CD fixtures also matched for 600 frames each with `REWIND=150,330`.
- `cargo +stable clippy --target armv7-linux-androideabi --lib --tests --release --features libretro -- -D warnings`
  passed in an isolated copy. Static tests under
  `qemu-arm -cpu cortex-a7` and `-cpu cortex-a7,neon=off` passed
  the five treble filter tests on each configuration.
- The `-DHASH_AV` variant of `tests/arm_count.c` matched 12 frames
  of output per game from frame 1,200 in XRGB8888 and RGB565
  against the earlier native build. All 23,544 comparisons of video
  and stereo audio matched across AArch64 and ARMv7 with and without
  NEON. Both synthetic fixtures matched in both formats on all three
  targets and each used fewer instructions than before.
- Repeated the native RetroPal `6305ce6` Linux replay described below.
  All 327 games and 114 additional audio scripts matched the earlier
  video, PCM, RAM, sample totals and timing results after rewind and
  restore. Input affected all 327. The scripts produced audible
  samples in 309 and left 18 Master System scenes silent. Peak
  sample-clock error was at most 0.024811 ms. A longer trial with
  walking and alternating buttons, without Pause, found nonzero
  samples in Wonder Boy III at frame 2,834 and replayed them
  exactly, bringing confirmed games with sound to 310. Seventeen
  titles still produced only zero-valued samples over 17,400 frames
  each across the three additional scripts.

As in the ARM video entry below, a local QEMU instruction counter
uses the markers in `tests/arm_count.c`. Compare with `58a53e2`
after restoring frame 1,200. Count 12 XRGB8888 frames immediately
or 36 RGB565 frames after 12 settling frames. The ARMv7 and x86-64
baselines reused binaries with identical code and read-only data.

| CPU and output | Lower than previous | Median change |
| --- | ---: | ---: |
| ARMv7 NEON XRGB8888 | 327/327 | −6.200% |
| ARMv7 scalar XRGB8888 | 327/327 | −7.061% |
| AArch64 XRGB8888 | 327/327 | −4.573% |
| x86-64 XRGB8888 | 327/327 | −3.104% |
| AArch64 RGB565 | 327/327 | −5.050% |

AArch64 RGB565 used fewer instructions than GPGX `51348f6` on
303/327 games, up from 287. Genesis reached 96/112, Master System
114/115, Game Gear 44/50 and SG-1000 49/50. Sonic Blast (Brazil)
used 36.713% fewer. Comix Zone still used 14.385% more.

`FMT=rgb565 AV_SYNC=1 AV_ROWS=forward.frames PAIR="$peer" ./core_bench "$core" "$rom" 1200`
and the reverse order on a shared x86-64 host gave 18/32 elapsed
FPS wins in both orders and 26/32 process CPU wins in both. The
selection had eight games per cartridge system. Median uncapped
FPS was 1,875 vs 1,677 and 2,005 vs 1,584. All 32 delivered audio,
video and input polling throughout, with at most 0.021428 ms of
sample-clock error. Seven frames missed the elapsed budget in both
orders. Only Sonic 3 frame 1,272 also missed the CPU budget twice.
Across 100 replays its median CPU time was 1.020 ms and three missed
the 16.69 ms budget. All seven repeated frames matched live A/V hashes
on ARMv7 with and without NEON and AArch64 when replayed from 12
frames earlier. They used fewer instructions on both NEON targets.
With the benchmark alone on CPU 2, 100 replays of frame 1,272
had zero CPU misses and two elapsed misses. A second group of
32 games covered the remaining 24 AArch64 losses plus the two
narrowest wins per system. Ten won both FPS passes, nine split
and 13 lost both. Median FPS was 1,153 vs 1,231 and 1,242 vs
1,297. The largest clock error was 0.020115 ms or less and no frame
missed the budget in both orders. Device frame pacing is still open.

QEMU counts measure CPU work. Elapsed times vary with host load.
**Not run** with Callgrind, commercial Pico or Sega CD media, or
physical low-end phones and TVs. Display, speaker and thermal
performance and store review remain unverified.

### 2026-12-19 · Check both frame-pacing captures together (M14k)

`python3 scripts/check-frame-pacing.py forward.tsv forward.frames reverse.tsv reverse.frames --require-ahead`
takes two paired `AV_SYNC=1` summaries and their `AV_ROWS` logs.
The candidate is core 1 then core 2. Check the series against each
summary before matching late frames. Report both clocks, require
candidate callback delivery and equal sample totals across orders,
and apply the two-sample drift limit to the candidate in both slots.
With the flag, an elapsed FPS tie or loss in either order also fails.

- `python3 -B -m unittest discover -s tests -p 'test_*.py'` passed 13
  tests. Four cover swapped order, a reference with another resampler,
  loss of the FPS lead, missed candidate audio, excessive drift and
  malformed logs. Two 120-frame paired runs of the Genesis tones
  fixture against GPGX also passed the candidate callback checks.
- Rechecking the 32 paired captures for `58a53e2` reproduced all
  per-game FPS win counts and repeated deadline counts for both
  clocks, including 23 games ahead in both elapsed FPS passes.
- `bash scripts/check.sh` passed (300 default, 373 all-feature and 30
  libretro library tests, both CLI checks, the C ABI smoke test, all
  five offline rcheevos maps and the threaded RA client).
- The raw logs identify core slots and frame numbers. The operator
  must keep the game and settings fixed and reverse the library order.
  **Not run** with physical Android or iOS device captures.

### 2026-12-19 · ARM video composition and colour conversion (M14k)

ARMv7 Linux and Android check the OS capability bit before using
NEON. For normal Genesis lines, merge the two background planes and
sprites in groups of 16, keeping the priority rules, transparency
and HBlank redraw indices. Sprite evaluation and collision detection
still run. Compare VRAM snapshots in blocks, including when alignment
differs. The scalar ARMv7 path uses groups of words. AArch64 RGB565
conversion deinterleaves 16 pixels with one LD4. The scalar tail,
display timing, sound generation and public interfaces are unchanged.

- `BASE=a84f4ec HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh "$list" 600`
  matched all 327 games on x86-64. The tested build and the final
  renderer produced identical x86-64 libretro code and read-only data.
  Synthetic Pico and Sega CD also matched for 600 frames with
  `REWIND=150,330`.
- A static ARMv7 Linux test build under `qemu-arm -cpu cortex-a7`
  and `-cpu cortex-a7,neon=off` passed five focused tests per CPU,
  including all 2,097,152 priority combinations and 20,480 individual
  byte mutations in differently aligned VRAM pages. An isolated
  AArch64 build of `convert` under `qemu-aarch64 -cpu cortex-a53`
  matched scalar RGB565 for every 24-bit colour, unaligned rows and
  all 16 tail lengths (16,900,096 pixels).
- A local frame hash variant of `tests/arm_count.c` restored each
  game's state at frame 1,200 and checked 12 consecutive frames of
  video and PCM against the previous x86-64 build. Both pixel formats
  matched on ARMv7 with and without NEON and on AArch64, covering
  23,544 frame comparisons. Both ARMv7 paths also matched the two
  synthetic fixtures and used fewer instructions on both.

The instruction counts use the local QEMU plugin at the same frame
markers as `scripts/arm-count.sh`. Each percentage below compares
with the libretro build at `e89df29`. The 12-frame XRGB8888 pass
started just after restore. The 36-frame RGB565 pass followed 12
settling frames. The ARMv7 RGB565 subset ran from power-on through
frame 1,212 without a state load. The last column counts games using
fewer instructions than GPGX `51348f6` on the same workload.

| CPU and output | Lower than previous | Median change | Ahead of GPGX |
| --- | ---: | ---: | ---: |
| ARMv7 NEON XRGB8888 | 327/327 | −3.440% | — |
| ARMv7 scalar XRGB8888 | 327/327 | −2.250% | — |
| ARMv7 NEON RGB565 | 50/50 | −3.457% | 17/50 |
| AArch64 RGB565 | 327/327 | −1.053% | 287/327 |

ARMv7 RGB565 improved by a median 13.759% over 18 Genesis games.
Ristar and Game Gear Micro Machines 2 crossed ahead. Sonic Blast
(Brazil) used 26.143% fewer instructions than GPGX. Sonic 2 still
used 5.418% more and Virtua Racing 0.542% more. AArch64 RGB565
improved from 282 wins to 287, including 90/112 Genesis, 110/115
Master System, 41/50 Game Gear and 46/50 SG-1000.

A local copy of RetroPal `6305ce6`'s `native/test/test_blastcore.c`
also recorded frame counts and PCM timing on Linux. At least one
input script affected video or RAM for every game. All 327 matched
the original 90-frame video, audio and RAM hashes on rewind and
file restoration. The first scripts found nonzero audio in 195 games.
Alternate start times and movement scripts found 114 more, for 309.
The other 18 Master System games remained silent in the sampled
scenes. Peak sample-clock error across these replays was 0.024811 ms
or less. Silence cannot establish audible sync.

The 12-frame XRGB8888 counts have sub-frame run-to-run variation.
Two x86-64 measurements with identical library code and read-only
data differed by −130 to +298 instructions per entire window.
Repeated AArch64 measurements with identical code differed by −44
to +40. The renderer had one delta outside that range, +48 on
Dating Sim. Three paired reruns gave −40, +4 and zero. There is no
measured XRGB8888 speed claim on these two targets. QEMU instruction counts are a proxy for CPU work. The host
FPS checks use elapsed time separately. Callgrind was **not run**
because Valgrind was unavailable.

A fresh set of 32 games excluded the earlier 50 and the following
32. For each cartridge system take four games whose FPS winner
changed with library order, then four more with high CPU deadline
miss counts or p99 frame times. Repeat
`FMT=rgb565 AV_SYNC=1 AV_ROWS="$new_file" PAIR="$peer" taskset -c 2 "$bench" "$primary" "$game" 1200`
with the library and game orders reversed. Each core ran 1,200
warmup and 1,200 measured frames per game and order. These are
median uncapped FPS on shared x86-64 Linux. A win requires higher
elapsed FPS in both passes.

| System | Blastcore 1 | GPGX 1 | Blastcore 2 | GPGX 2 | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Genesis | 568 | 513 | 514 | 507 | 4/8 |
| Master System | 2,228 | 1,671 | 1,990 | 1,274 | 5/8 |
| Game Gear | 3,137 | 2,604 | 3,785 | 2,851 | 7/8 |
| SG-1000 | 3,393 | 2,130 | 3,148 | 2,055 | 7/8 |
| All | 2,183 | 1,705 | 2,264 | 1,494 | 23/32 |

Seven games switched winners. Battletoads in Battlemaniacs and
Zippy Race lost both passes. Blastcore had higher process CPU FPS
in both orders in 27 games. All 153,600 Blastcore calls delivered
audio, video and input polls. Peak audio clock error stayed within
0.021428 ms. Over 76,800 timed frames Blastcore missed 455 elapsed
deadlines and GPGX 527. Five same-frame misses repeated in Blastcore
and three in GPGX. On process CPU time the totals were 170 and 202
with one and zero repeated misses, respectively.

Replayed all five repeated Blastcore misses from a save 12 frames
earlier. Video and samples matched uninterrupted playback on x86-64
and both ARM architectures, including ARMv7 with NEON disabled.
ARM64 instructions fell 0.36–0.59% and ARMv7 NEON 3.10–16.90% on
those frames. Rambo III frame 1,596 was the one repeated CPU miss.
These comparisons do not identify the cause of elapsed-time stalls.

`bash scripts/check.sh` passed 300 default, 373 all-feature and 30
libretro library tests, both CLI signatures, the C smoke test,
offline rcheevos and the RetroAchievements client. Release Clippy
with `--features libretro --lib --tests -- -D warnings` passed on
both Android ARM targets. `bash scripts/check-mobile.sh` passed
arm64-v8a, armeabi-v7a, x86_64 and host packaging checks. This
remains an interpreter build with the same 25 exported symbols.

**Not run** on a physical low-tier device, with actual Pico or Sega
CD games, or on iOS (Xcode unavailable). Device playback latency
and storefront review remain unverified.

### 2026-12-19 · Pace the player at the source clock (M14k)

The producer waits once its 64 ms target is exceeded. It enqueues
whole video frames, so a healthy queue can hold up to one extra
frame. Treat that interval as normal in `Audio::read`. Keep the
existing rate correction outside it and the independent netplay
adjustment. No timing or ABI change in the libretro core.

- `cargo +stable test --locked --offline --lib --features player -- frame_sized_refills`
  tests PAL and NTSC, 44.1 and 48 kHz playback, variable pull sizes,
  low and excessive fill and netplay trim. A local 30-second model
  also ran 96 combinations of native clocks, output rates and pull
  sizes. The previous controller accelerated the sample clock by
  19.49–24.49 ms. The new one stayed at the nominal ratio.
- A local release probe captured PCM from the same game inputs for
  both versions of `Audio::read`. It refilled through `Audio::enqueue`
  up to the producer stop condition before every simulated 10 ms
  callback and kept the device active. The measured sample position
  was the emitted pair count minus queue length plus fractional phase.
  The gameplay clock check used emulated frame time minus the unplayed
  queue duration, compared with the duration requested by the device.
  All 327 games ran for 30 seconds at both rates. No queue emptied
  during 1,962,000 simulated pulls per version. Of the 327 games, 296
  produced nonzero sound in this script. With `a84f4ec`, median peak
  gameplay clock error was 19.797 ms and the worst was 23.936 ms.
  After the change the median was 0.020115 ms and 653 of 654 runs
  stayed below 0.021428 ms. Sonic Blast fell from 23.935 to 0.021428 ms
  and Sonic 2 from 19.786 to 0.017433 ms. The pre-pull queue still held
  about 64–84 ms. No speaker or display latency is included.
- One initial run of Plataforma Ultimate at 44.1 kHz reached 11.062 ms.
  Simulating a 251 ms device interruption before pull 903 reproduced
  the original row exactly. The inactive-device cap discarded 589
  sample pairs and reset a fractional phase of 0.688988, accounting
  for a jump of 11.044560 ms. Three independent reruns and an
  explicitly active-device run agreed exactly and stayed below
  0.017433 ms. The first run did not record scheduling pauses directly.
- `bash scripts/check.sh` on the isolated player build passed 299
  default, 372 all-feature and 30 libretro library tests, both CLI
  checks, the C smoke test, offline rcheevos and the RetroAchievements
  client. Both C headers matched and
  `python3 flutter/blastcore/tool/keep_symbols.py --check` passed.
- **Not run** with physical output hardware. A libretro host such as
  RetroPal has its own audio clock and queue.

### 2026-12-19 · Longer paired runs and late-frame replay (M14k)

For the next 32 games outside the first 50, include every remaining
ARM64 RGB565 loss or loss in both initial host FPS runs. Repeat
`FMT=rgb565 AV_SYNC=1 AV_ROWS="$new_file" PAIR="$peer" taskset -c 2 "$bench" "$primary" "$game" 1200`
in both orders with a fresh file each time. Each pass had 1,200 warmup
and 1,200 timed frames with the same Blastcore core as `e89df29`.

| Shared x86-64 host | Blastcore | GPGX |
| --- | ---: | ---: |
| Median uncapped FPS, first order | 546 | 575 |
| Median uncapped FPS, reverse order | 531 | 534 |
| Elapsed deadline misses, first / reverse | 596 / 781 | 574 / 764 |
| Same elapsed deadline missed twice | 29 | 25 |
| Same CPU deadline missed twice | 12 | 10 |

Blastcore won both FPS runs in eight games, split ten and lost both
in fourteen. The 153,600 Blastcore calls had no missing audio, video
or input polls. Peak audio clock error was below 0.020115 ms.
Replaying the 24 previously quiet games with three control sequences
for 3,600 frames each in a local `tests/core_bench.c` probe found sound
in six. Both cores agreed on the onset and on the remaining 18 silent
Master System games. This does not establish that later scenes play
correctly.

RetroPal's native Linux `test_blastcore` at `6305ce6` ran the core
with a local sample counter. All 327 games matched 90 frames of
video, PCM and system RAM after both rewind and file restore. Input
changed the video or RAM of 306 games after 239 warmup frames, 15
after 600 and four after 1,200. Williams Arcade's Greatest Hits and
Tro-Now needed 3,000 in this search. The 90-frame clips had nonzero
audio in 195 games. Relative to each clip's start, the largest
deviation from the nominal frame clock was 0.024811 ms. This checks
libretro callbacks in the host before playback by the sound device.
A separate 4,200-frame `tests/core_diff.c` run reached gameplay in
Williams Arcade and reported zero differing video, audio or RAM
frames against GPGX using its audio comparison tolerances.

The four repeat CPU misses on Sonic 2 and Virtua Racing were
replayed from saves 12 frames before each target in a local
`tests/arm_count.c` probe.
The target picture and sound matched continuous play. Compared with
`3e44ccf`, `e89df29` executed fewer instructions in all four cases
on x86-64 (0.36–0.61%), ARM64 (0.25–0.48%) and ARMv7 (4.07–8.93%).
The host deadline misses remain unexplained. Low-end phone timing
was **not run**.

### 2026-12-19 · Discard old audio at playback transitions (M14k)

The threaded player now queues PCM before publishing the completed frame.
The machine lock also covers that enqueue so a load cannot be followed
by an old frame's samples. The producer releases the machine before
waiting for the audio device. A successful load, reset, guest adoption
of host state, audio device stop or offline return from fast-forward
clears the queue and the interpolation offset. A failed load preserves
sound. Fast-forward and inactive devices keep at most the normal 64 ms
queue target. Disabled devices collect no samples.

- A local C probe used `smp_set_frame_callback` to pause at frames 1,200,
  1,500, 1,800 and 2,100 with fast-forward and 48 kHz output. It pulled
  14,400 stereo pairs after a control stop, a load of the initial save,
  reset and return to normal speed. Before the fix seven of eight
  cartridges retained nonzero samples after loading, and six after each
  of the other two transitions. The last nonzero pair reached 254.729 ms.
  Afterward all 24 transition pulls contained only zeros. Six of eight
  control clips had nonzero sound after the change.
- `cargo +stable run --locked --offline --release --features player --example player_audio -- "$list"`
  checks the four transitions in `docs/DIAGNOSTICS.md` at both 44.1 and
  48 kHz. The short scan covered 327 games. Further input scripts searched
  the 73 silent results and then the remaining 24. Nonzero scenes covered
  112 Genesis, 97 Master System, 50 Game Gear and 50 SG-1000 games.
  All 2,616 replays matched exactly, including 2,472 with nonzero samples.
  None leaked old audio. The other 18 Master System scenes stayed silent
  and cannot demonstrate removal of queued sound. Five synthetic content
  paths also passed the release example.
- `bash scripts/check.sh` passed with 299 default, 371 all-feature and
  30 libretro library tests, both CLI signatures, the C smoke test,
  rcheevos and the RetroAchievements client. A cold compile had used 132
  seconds of the 180-second libretro test limit. `scripts/check-libretro.sh`
  now builds tests first with `--no-run` and retains the full deadlock
  timeout for execution. All-target Clippy passed after the additional
  tap search. The public C headers still match, and
  `python3 flutter/blastcore/tool/keep_symbols.py --check` passed.
  The Android audio stub passed 2,000 concurrent error and shutdown
  trials under AddressSanitizer with leak detection. The mobile packaging
  and response Python tests passed (four and five tests).
- **Not run** on a physical device or with the Flutter SDK or Xcode.
  This fix cannot recall samples already submitted to device buffers.
  The tests cover the threaded player. A libretro frontend manages its
  own playback queue.

### 2026-12-19 · Paired FPS and clock checks at `e89df29` (M14k)

`cc -std=gnu11 -O2 -Wall -Wextra -Werror tests/core_bench.c -ldl -o "$bench"`
and `FMT=rgb565 AV_SYNC=1 PAIR="$peer" taskset -c 2 "$bench" "$primary" "$game" "$frames"`
compared Blastcore and GPGX `51348f6` in both library orders. The first
32 cartridges used 900 warmup and 900 timed frames each, the remaining
295 used 600 and 600. The two cores also alternated which ran first
on each frame. The table shows median uncapped elapsed FPS across
games on a shared x86-64 Linux host. A win requires higher FPS in
both passes. The final column also requires fewer ARM64 instructions
in the separate 36-frame RGB565 measurement.

| System | Blastcore 1 | GPGX 1 | Blastcore 2 | GPGX 2 | Wins | Wins plus ARM64 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | 740 | 623 | 692 | 689 | 67/112 | 66/112 |
| Master System | 3,444 | 2,383 | 3,254 | 2,465 | 96/115 | 95/115 |
| Game Gear | 3,554 | 2,917 | 2,745 | 2,341 | 39/50 | 34/50 |
| SG-1000 | 3,113 | 2,394 | 3,609 | 2,394 | 45/50 | 42/50 |
| All | 2,310 | 1,683 | 2,164 | 1,620 | 247/327 | 237/327 |

Of 327 games, 49 switched winner and 31 lost both passes. On process
CPU time Blastcore won both passes in 251 games. Rick Dangerous 2,
Error Rush, Mega Cheril Perils and Waimanu repeatedly lagged on both
clocks. Master System Sonic Blast (Brazil) led 3,316 to 2,496 and
4,119 to 3,041 FPS. Cross-session changes in elapsed time can include
other work on the VM, so only compare the cores within a pair.

Of 205,800 timed calls per build per pass, Blastcore missed 993 then
1,269 frame deadlines. Of those, 387 then 664 also exceeded the CPU
budget. Genesis accounted for 766 then 987 elapsed misses. In eight
separate runs of 9,000 warmup plus 9,000 timed frames, Virtua Racing
missed 770 deadlines, including 462 also late on CPU time. Genesis
Sonic 2 missed 130, including 54 also late on CPU time. These are
real misses in the test environment. Average throughput alone does
not establish consistent delivery.

All 823,200 paired Blastcore calls and 144,000 extended calls delivered
picture, audio and input callbacks. Peak cumulative audio clock error
was 0.0214272 ms. All eight extended runs ended within 0.005364 ms of
the expected duration. **Not run** on a phone or TV. These checks
stop at the core callbacks, before host resampling and device output.

`bash scripts/check-mobile.sh` passed Android API 24 on arm64-v8a,
armeabi-v7a and x86_64 and the host C smoke test. The standalone
benchmark kit compared against `3e44ccf` includes the three ABI pairs
and the timing harness. Its SHA-256 manifest verified. iOS **not run**
because this host lacks Xcode.

#### Rechecking late frames

A separate pair of runs used the two Blastcore revisions and the
same 9,000 plus 9,000 script. Recording both clocks by frame before
sorting for percentiles made it possible to compare repeated misses.
Use `AV_ROWS=target/first.tsv AV_SYNC=1` with the paired command above,
then reverse the libraries and use a new file. The initial local probe
sent those same rows to standard error, which also carries GPGX logs.
The checked-in harness writes a dedicated TSV after timing. A 120-frame
Genesis tones check with one core and both pair orders reproduced the
summary FPS, p99 and deadline counts from the individual rows. A missing
`AV_SYNC` or an occupied path returned 2 and left existing data intact.

| Game | Build | FPS 1 / 2 | Elapsed misses 1 / 2 | CPU misses 1 / 2 | Repeated elapsed / CPU |
| --- | --- | ---: | ---: | ---: | ---: |
| Sonic 2 | `3e44ccf` | 287 / 367 | 310 / 217 | 160 / 119 | 9 / 2 |
| Sonic 2 | `e89df29` | 286 / 375 | 314 / 194 | 162 / 95 | 10 / 5 |
| Virtua Racing | `3e44ccf` | 183 / 190 | 407 / 388 | 205 / 155 | 14 / 2 |
| Virtua Racing | `e89df29` | 190 / 192 | 401 / 407 | 175 / 167 | 20 / 1 |

Sonic 2 frames 10,850, 11,356 and 14,782 and Virtua Racing frame
17,522 exceeded the CPU budget in both new runs and neither old one.
Picture, input and audio callback counts, sample totals and audio
clock errors agreed across builds. Miss counts changed direction
between runs for each game. The results do not show a consistent
improvement in frame deadlines.

### 2026-12-19 · ARM palettes, Genesis line timing and YM2413 silence (M14k)

- The little-endian ARMv7 Linux and Android builds read the OS hardware
  capability flag once. On CPUs supporting NEON, the core packs 16 RGB565
  pixels per iteration and expands eight Master System, Game Gear or
  SG-1000 pixels from the palette. Other CPUs and partial rows retain
  their scalar paths. The vector code is part of the binary. It needs
  neither executable memory allocation nor downloaded code.
- The ARM64 palette conversion uses a single interleaved load for the
  second half of the 32-colour palette. With that half's alpha unused,
  the previous compiler output used several loads and table shuffles.
  This also resolved an intermediate increase of 54 instructions over
  12 frames of James Bond 007. Mode 4 clears priority and sprite bits
  four pixels at a time on ARMv7.
- Genesis advances a single line counter from VBlank, updates each bank
  of controller timeouts separately and skips empty sprite rows after
  clearing both counts. Tests cover damaged timers, wraparound and
  retaining a pending sprite overflow.
- YM2413 now gets the shared operator tables once per active sample.
  When all envelopes are off and feedback has drained, it still clocks
  noise, modulation and programmed phase increments. State loading
  reconstructs the shortcut. Tests compare against the full path
  through clock rollover, rhythm key-on and restored feedback.

#### Cartridge instruction counts

All 327 cartridges took fewer instructions than `3e44ccf` in each of the
four comparisons. The table gives median percentage changes. All builds
used the same `tests/arm_count.c` from `3e44ccf` with the QEMU 7.2
instruction counter. The first three columns measure XRGB8888 over the
first 12 frames from the frame-1200 state. ARM64 uses Android Cortex-A53
emulation and ARMv7 uses Linux hard float under an emulated Cortex-A7.
For ARM64 RGB565 the measurement covers frames 1212–1247 after 12
settling frames. GPGX `51348f6` uses its own states. Wins count strict
reductions in the RGB565 window.

| System | ARM64 | ARMv7 | x86-64 | RGB565 vs prior | RGB565 vs GPGX | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | −0.789 | −0.389 | −1.058 | −0.768 | −18.159 | 87/112 |
| Master System | −0.647 | −24.362 | −0.042 | −0.677 | −31.471 | 109/115 |
| Game Gear | −0.559 | −22.991 | −0.045 | −0.583 | −26.103 | 40/50 |
| SG-1000 | −0.516 | −10.243 | −0.020 | −0.512 | −21.843 | 46/50 |
| All | −0.651 | −12.877 | −0.058 | −0.677 | −24.457 | 282/327 |

Odeio Carros, After Burner and Shinobi moved ahead of GPGX. The remaining
45 comprise 25 Genesis, six Master System, ten Game Gear and four SG-1000
titles. Small differences can reflect code layout or a particular scene.

With `FMT=rgb565 qemu-arm -cpu cortex-a7 -plugin "$meter" "$probe" "$rom" 1200 - 36 12`,
50 distinct titles ran from power-on across both Blastcore builds and
GPGX. These were the 39 earlier titles plus the next twelve, with Mega
Cheril Perils in both. Blastcore used fewer instructions in 50/50 against
the earlier build (median −27.702%). Wins over GPGX rose from 5 to 15
on this difficult subset, with 3/18 Genesis, 7/11 Master System, 1/12
Game Gear and 4/9 SG-1000. The median gap was still +12.457%. Sonic
Blast on Master System used 41.615% fewer instructions than before and
23.693% fewer than GPGX.

#### Verification

- `BASE=3e44ccf HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/scroll/ref.list 600`
  matched all 196,200 host frames across 200 private and 127 homebrew
  cartridges. This covered pictures, samples, exposed memory and sampled
  save states. The final palette adjustment affects ARM64 alone.
- With `-DHASH_AV` the same 327 states matched 12 frames of picture,
  audio and sample counts against the previous host build on ARM64
  and ARMv7 in both formats and on ARMv7 with NEON disabled in RGB565.
  A standalone palette test matched scalar lookup and guards for
  2,097,152 pixels on each of the three configurations. Both 90-frame
  branches of `FMT=rgb565 python3 scripts/check-response.py "$probe" "$rom" "$state" --compare "$old"`
  matched for every cartridge.
- Synthetic Pico and Sega CD each matched 600 frames with
  `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330` and the ARM picture and
  sound checks. Both used fewer instructions over 12 frames in both
  formats on both ARM targets. Synthetic CD wall-time results changed
  winner with run order, so no speed conclusion follows.
- `bash scripts/check.sh` passed 299 default and 369 all-feature library
  tests (2 and 3 ignored), CLI checks, 30 libretro tests, C smoke, five
  offline achievement checks and the client award. The sandbox denied
  three UDP tests on the first run. All three and the complete rerun
  passed with local UDP available. Release library Clippy with
  `--features libretro -- -D warnings` passed on both Android ARM targets.
  The focused Linux ARMv7 release tests passed under `qemu-arm -cpu cortex-a7`
  with and without NEON (17 per configuration).
- **Not run** on physical low-end devices. Real Pico and CD software,
  iOS and Xcode, signed app presentation, measured speaker latency,
  thermals and store review remain unverified.

### 2026-12-19 · Continuous boot timing and Start probes (M14k)

- `tests/arm_count.c` accepts `-` instead of a state to run the input
  script from power-on without serializing or restoring. The same
  callback checks run throughout warmup, settling and measurement.
  `FROM_BOOT=1` selects this path in `scripts/arm-count.sh`. The Start
  replay also accepts `-` and skips creating a state for either build.
- On Master System Sonic Blast (Brazil), at frame 1200 on emulated
  Cortex-A7, the reference core's own native ARMv7 save and reload
  changed audio hashes on 31 of the next 36 measured frames after
  settling for 12. Sample counts differed on 21, pictures on none.
  Blastcore at `3e44ccf` matched its uninterrupted run on all three
  measures. Use uninterrupted boot for ARMv7 comparisons.
- Built the Linux hard-float ARMv7 harness and both cores with the same
  VFPv3-D16 baseline, measured under QEMU 7.2 with
  `FMT=rgb565 qemu-arm -cpu cortex-a7 -plugin "$meter" "$probe" "$rom" 1200 - 36 12`
  and a local counter between the two harness markers. Against GPGX
  `51348f6` the 39 targeted games at `3e44ccf` took a median 45.72%
  more instructions. Blastcore led 2/12 Genesis, 0/10 Master System,
  0/8 Game Gear and 3/9 SG-1000. This difficult subset and ABI are
  separate from the 327-game ARM64 sweep.
- `FROM_BOOT=1 SETTLE=2 FMT=rgb565 ARCH=a64 bash scripts/arm-count.sh "$rom" 10 3`
  returned 1,050,235 instructions per frame on Sonic Blast. The same
  command without `FROM_BOOT` matched. `FROM_BOOT=3` failed as intended.
  `bash -n scripts/arm-count.sh` and both C builds with `-O2 -Wall -Wextra -Werror`
  passed. `python3 -I tests/test_response.py` passed five tests.
- The host hash harness gave identical output with `1200 - 36 12` and
  with the corresponding state in all six games. The two branches of
  `FMT=rgb565 python3 scripts/check-response.py "$probe" "$rom" - --compare "$second"`
  passed 90 frames each, and response timings matched the state-based
  check. Tested Sonic Blast, Wonder Boy III, After Burner, Bank Panic
  and Sonic 2 on both Genesis and Game Gear.
- **Not run** on physical devices, iOS or with real Pico and Sega CD
  games. The diagnostic changes do not enter the shipping core.

### 2026-12-19 · Paired FPS and late frames at `3e44ccf` (M14k)

Built `tests/core_bench.c` with `cc -std=gnu11 -O2 -Wall -Wextra -Werror`
and `-ldl`. Ran two passes of `FMT=rgb565 AV_SYNC=1 PAIR=local-media/gpgx_ref.so taskset -c 2`
with the harness, Blastcore, a local game and the frame count. The
first half warmed up each game. Both passes alternated which core ran
first on each frame. The 32 priority games ran for 1,800 frames each
and the other 295 for 1,200 each, or 205,800 timed frames per core
per pass. FPS values below are uncapped per-game medians on a shared
Linux x86-64 VM with other builds running. GPGX was `51348f6`.

| System | FPS 1 | GPGX 1 | FPS 2 | GPGX 2 | Faster twice | Also fewer ARM64 instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | 1,233 | 1,181 | 1,045 | 949 | 68/112 | 65 |
| Master System | 4,867 | 3,708 | 4,038 | 2,693 | 100/115 | 97 |
| Game Gear | 5,416 | 4,212 | 5,149 | 3,871 | 38/50 | 35 |
| SG-1000 | 4,911 | 3,460 | 4,804 | 3,283 | 48/50 | 45 |
| All | 4,051 | 2,973 | 2,744 | 2,197 | 254/327 | 242 |

- Blastcore led 271 games in the first pass and 266 in the second.
  The winner changed in 29. Six games had elapsed p99 above the frame
  budget in the first pass and seven in the repeat. The first pass had
  152 late frames. The repeat added CPU timing columns and recorded 298
  late frames. Of those, 235 also exceeded the CPU budget and 63 did
  so only by elapsed time. One more exceeded just the CPU budget. The
  two clocks are sampled separately. Genesis accounted for 195 elapsed
  misses in the repeat, 150 of which also exceeded the CPU budget.
- Every Blastcore frame in both passes and eight extended 18,000-frame
  runs delivered audio, video and an input poll. Peak cumulative clock
  error was under 0.022 ms. All eight extended runs finished within
  0.0054 ms of the expected time, with 84 late frames including 48
  in Virtua Racing and 26 in Sonic 2. This checks sample timing inside
  the core. Game-specific effects, the device mixer and scanout can
  introduce their own latency.
- `bash scripts/check-mobile.sh` passed Android NDK r30 on arm64-v8a,
  armeabi-v7a and x86_64, plus the host smoke test and 25 exports. The
  offline Android benchmark kit pairs this revision with `7cbcea2`.
  Checked the 16 KiB ELF alignment and `sha256sum -c SHA256SUMS` for
  all three ABIs. The kit excludes games, BIOS files and GPGX.
  **Not run** on physical devices or iOS (no Xcode), with real Sega
  CD or Pico media, or through App Store or Play review.

### 2026-12-19 · Two-cell scrolling, sprite priority and sound (M14k)

- The Genesis row cache now handles two-cell vertical scroll. Each
  entry checks the full scroll table, fine scroll, plane layout and
  interlace, plus the name and pattern pages it read. A rejected
  insertion leaves the old scroll snapshot intact. The additional
  40 KiB is allocated on the first cacheable two-cell line and stays
  out of saves and clones. On 32-bit ARM a line with empty sprite
  lists uses one priority lookup per pixel. Sprite evaluation still
  runs for masking and collisions.
- The 68000 reuses the bus between scheduler events, starts cycle
  accounting at the successful fetch and combines a long write within
  a single work RAM mirror. Trace, device and wraparound writes still
  issue the two transfers in order. The SVP keeps fixed-size memories
  and accounts for branch cycles against a local budget. The Z80
  records an instruction's starting clock and uses the PC to decide
  whether an access needs a time calculation.
- Direct 8-bit word accesses check one two-byte slice. Interrupt
  sampling still delays the first instruction on the line when required.
  The scheduler reuses the colour table across scanlines until a port
  write invalidates it. Public render calls and frame starts recheck
  direct edits. TMS background hits with no sprites still evaluate
  the next line. The band-limited PSG filter uses a second copy of each
  tap row to handle wraparound in one fixed-length pass. This costs
  about 8 KiB of shared lookup data.
- Tests cover cached and cold rows, scroll and pattern changes on
  redraws, ordered long writes, all priority combinations, TMS scanning,
  palette changes through ports and direct edits, and mono and stereo
  filter updates at every phase and buffer position.

#### Instruction counts

Each of the 327 cartridges took fewer instructions than `7cbcea2` in
all four windows. The checks used the same guarded `tests/arm_count.c`
for both builds, with a QEMU 7.2 instruction counter. The first
three columns show median percentage change in XRGB8888 over frames
1200–1211, immediately after loading the same state. The two RGB565
columns use the Android ARM64 build under Cortex-A53 emulation, with
12 settling frames followed by frames 1212–1247. GPGX `51348f6` used
its own states. Wins count strict reductions against GPGX. The ARMv7
build used Linux hard float on an emulated Cortex-A7.

| System | ARM64 | ARMv7 | x86-64 | RGB565 vs prior | RGB565 vs GPGX | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | −2.85 | −7.91 | −1.46 | −2.87 | −17.55 | 86/112 |
| Master System | −2.43 | −2.88 | −2.52 | −2.58 | −27.36 | 107/115 |
| Game Gear | −2.40 | −2.78 | −2.36 | −2.63 | −25.63 | 40/50 |
| SG-1000 | −2.81 | −3.24 | −3.81 | −3.03 | −21.47 | 46/50 |
| All | −2.58 | −3.45 | −2.30 | −2.72 | −23.40 | 279/327 |

Fourteen titles crossed ahead, including Sonic 2, Sonic 3, Virtua
Racing and RoboCop 3. The 48 remaining gaps include Comix Zone,
Waimanu, The Ottifants and Bank Panic on SG-1000. The ARMv7 sprite
change corrected two small synthetic regressions. On Pico and Sega
CD fixtures, 12 frames took 16.0% and 3.0% fewer ARMv7 instructions
respectively. The ARM64 and x86-64 text and read-only data sections
were byte-identical before and after the ARMv7-only change.

#### Audio and correctness

- With `-DHASH_AV`, each of 327 states produced 12 pictures and audio
  batches matching the prior host run in XRGB8888 on both ARM builds
  and in RGB565 on ARM64. The 90-frame Start replays from the entry
  below matched both branches across builds in all games. Synthetic
  Pico and Sega CD passed 600 frames each with `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330`,
  plus the ARM callback comparison and 1,800-frame clock checks.
- `BASE=7cbcea2 HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/scroll/ref.list 600`
  matched pictures, audio, exposed memory and sampled states for 327/327
  cartridges over 196,200 frames. The list contains 200 private cartridges
  and 127 homebrew games. The media and states stay local.
- `bash scripts/check.sh` passed formatting, Clippy, default and all-feature
  library runs (296 and 366 passed, 2 and 3 ignored), binary and CLI tests,
  30 libretro tests, C smoke, five offline rcheevos tests and the client
  award. With `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib cpu::m68000::tests -- --include-ignored --nocapture`,
  12 tests passed, including all 261,894 state and timing vectors and
  55,606 address errors. Release Clippy with `--target aarch64-linux-android --features libretro -- -D warnings`
  passed for the library. `python3 -I tests/test_mobile_checks.py` passed
  all four tests.
- `cc -std=gnu11 -O2 -Wall -Wextra -Werror tests/core_bench.c -ldl -o target/core_bench`
  now reports process CPU p99 and deadline misses separately. With local
  test clocks after warmup, two elapsed misses included one CPU miss and
  one elapsed-only miss. The p99 values were 31 ms elapsed and 24 ms CPU.
- **Not run** on low-tier phones, TVs or iOS, with real CD or Pico games,
  or through store review. Instruction counts do not measure wall time,
  power, speaker latency or graphics presentation.

### 2026-12-19 · Input, picture and audio response (M14k)

- Added a Start-button replay to the optional `-DHASH_AV` build of
  `tests/arm_count.c` and `scripts/check-response.py`. The diagnostic
  compares a continuous stream of stereo sample pairs and maps the first
  difference back to a video frame. The count-only build is unchanged.
  `python3 -I tests/test_response.py` passed four tests, including an
  unchanged sound split differently across callbacks. The smoke ROM
  created and restored a state, and the probe rejected an invalid mode
  and a comparison executable built without hashes.
- For each of the 327 cartridges, ran
  `FMT=rgb565 python3 scripts/check-response.py "$current" "$rom" "$state" --compare "$previous"`
  with the harness linked to `7cbcea2` and `05c2cbb`. Each replay restored
  frame 1200 and ran 12 settling frames. One held Start for five frames
  and one left it released. All 90 measured frames in each branch matched
  across builds for picture hashes, stereo samples and callback lengths.
  The refreshed counter harness also reproduced 265 ARM64 RGB565 wins
  against GPGX for `7cbcea2` using the same checks on both cores.
- Between the two inputs, 154 scenes changed both outputs, 52 changed
  sound alone, 17 changed picture alone and 104 showed no change. Of the
  154, 44 changed on the same frame and 90 were within one frame. In
  Waimanu the first different sample pair was 679 in frame zero and the
  first different picture was frame one. Virtua Racing changed picture
  in frame three and audio in frame four. Sonic Blast on Master System
  changed audio in frame three with no picture change in this window.
  Game-specific responses can differ by design. Physical input, display
  and speaker latency and additional scenes were **not run** in this test.

### 2026-12-19 · Timings and the next twelve cartridge titles (M14k)

At `7cbcea2`, the 327 pairs used `tests/core_bench.c` with
`AV_SYNC=1 FMT=rgb565 PAIR=local-media/gpgx_ref.so`. Each previous
priority title ran 900 warmup and 900 timed frames. The remaining
295 ran 600 plus 600. The two cores alternated first place in the
execution order. The table shows median uncapped wall FPS on one
pinned Linux x86-64 CPU. Other tests and builds were active on the
host. Both wins require a higher wall FPS and a lower instruction
count on the separate Android ARM64 RGB565 test described below.

| System | Games | Blastcore FPS | GPGX FPS | FPS wins | Both wins | Calls over budget |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | 112 | 871 | 880 | 69 | 60 | 447 |
| Master System | 115 | 3,331 | 2,525 | 104 | 97 | 75 |
| Game Gear | 50 | 4,233 | 3,883 | 39 | 34 | 34 |
| SG-1000 | 50 | 3,994 | 2,866 | 48 | 44 | 15 |
| All | 327 | 2,781 | 2,091 | 260 | 235 | 571 |

- All games averaged at least 3.49 times their native rate. In 22 games
  p99 exceeded the frame budget. Of 205,800 timed calls, 571 exceeded
  it. Sonic Blast ran at 3,890 vs 3,224 FPS without a late call. Virtua
  Racing ran at 231 vs 241 and had 26 late calls. The shared host can
  delay either core, especially during concurrent builds. Repeat close comparisons on device.
- All 411,600 Blastcore frames included one picture, audio and input
  polling. Sample counts and clock offsets matched the prior build.
  Eight more runs with 9,000 warmup and 9,000 timed frames each passed
  the same checks. The largest cumulative error was 0.0214272 ms.
  Each long run ended within 0.0054 ms. Of the 324 late calls during
  long runs, Virtua Racing accounted for 226 and Sonic 2 for 70.
  The callback clock does not measure display or speaker latency.
- For the next pass, the three largest remaining ARM64 gaps per system
  outside the current twelve are Comix Zone, Break an Egg, ASCII War,
  After Burner, Xenon 2, Golden Axe Warrior, The Ottifants, Ren & Stimpy,
  Sonic the Hedgehog (Game Gear), Bank Panic (SG-1000), Champion Soccer
  and Orguss. The 48 profiles include inlined work. Repeat counts varied
  by up to four instructions in the 36-frame windows.
- `bash scripts/check-mobile.sh` passed on host and Android with NDK r30,
  API 24, arm64-v8a, armeabi-v7a and x86_64. The device kit pairs this
  revision with `05c2cbb` and includes the same harness. ELF alignment,
  symbols and checksums passed. Physical phones and TVs, Xcode, app
  submissions and real CD and Pico games were **not run**.

### 2026-12-19 · Genesis scrolling, 68000 reads and Z80 port timing (M14k)

Starting from `75bfc72`, the Genesis renderer decodes two-cell vertical
scroll in aligned pairs and crops the edges once. A pixel-by-pixel test
covers both planes, 16 fine scroll positions, H32/H40, all size codes
and interlace. The common plane cache key fits in eight bytes. The
68000 scheduler keeps the running clock local between event checks.
Aligned long reads in linear ROM or a single work RAM mirror share the
lookup. Device, bank, mirror and 24-bit wrap boundaries still issue two
ordered word transfers. Tests compare both paths at the boundaries.

The 8-bit bus now recognizes direct ROM pages with one comparison.
Only potentially port-using instructions publish port timing context.
The test covers prefixed instructions and the IRQ delay after EI.
The renderer compares palette state by reference and omits CRAM
comparisons in fixed-palette modes.

The 327-game set and QEMU counters follow the previous entry. Immediate
XRGB8888 windows (1200–1211) used fewer instructions in every game on
Android ARM64, Linux ARMv7 and Linux x86-64. Median savings were 2.85%,
1.92% and 2.88%. The Android ARM64 RGB565 runs (1212–1247 after 12
settling frames) improved in all 327 as well. GPGX is the same local
`51348f6` reference. These counts model work on a Cortex-A53. Separate
save states and a common input script can reach different scenes.

| System | Games | Median reduction vs prior | Median reduction vs GPGX | Below GPGX instruction count |
| --- | ---: | ---: | ---: | ---: |
| Genesis | 112 | 0.84% | 13.92% | 79 |
| Master System | 115 | 3.86% | 24.82% | 103 |
| Game Gear | 50 | 4.45% | 23.59% | 38 |
| SG-1000 | 50 | 5.56% | 18.94% | 45 |
| All | 327 | 2.73% | 20.89% | 265 |

Aerial Assault, Bomb Jack, Yamato and GP World crossed ahead among
the next 12 games. Mega Cheril Perils and Return to Genesis used
7.18% and 9.06% fewer instructions but still exceeded GPGX. Profiles
also point to the band-limited PSG synthesizer in Space Hawks.

The comparisons above use the same preceding `tests/arm_count.c` for
both builds. The revised harness rejects silent callback failures
during warmup, settling and measurement. A discarded renderer prototype
had returned early inside `retro_run`, looking artificially fast.
Local mock tests compiled with and without `-DHASH_AV` accepted single
and batch sound, rejected nine malformed or missing output cases with
exit 3 and built with `-Wall -Wextra -Werror`.

- `bash scripts/check.sh` passed, including 291 default and 361
  all-feature library tests (two and three ignored), both binary
  runs, 30 libretro tests, C ABI, offline achievements and threaded
  client checks. Android ARM64 release Clippy with libretro and
  `-D warnings` passed. `python3 -I tests/test_mobile_checks.py` passed four tests.
- `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --release --locked --offline --lib cpu::m68000::tests -- --include-ignored --nocapture`
  matched 261,894 instruction states and cycle counts plus 55,606
  address-error cases.
- The synthetic Pico and Sega CD fixtures matched 600 frames with
  state hashing and reloads. Both delivered 1,800 frames with peak
  audio error under 0.018 ms in `AV_SYNC=1`. Instruction counts
  fell on both ARM targets for both fixtures.
- `BASE=75bfc72 HASH_STATE=1 STATE_EVERY=37 bash scripts/check-exact.sh <list> 600`
  matched video, audio, memory and serialized state on 196,200 frames
  across 327 games. Separate `-DHASH_AV` runs against the prior host
  matched frames 1200–1211 on all 327 games in both formats on Android
  ARM64 and in XRGB8888 on Linux ARMv7.

Device frame pacing, display and speaker latency, retail Pico and CD,
Xcode and store review were **not run**. The changes add no dynamic
code generation, executable downloads or new media.

### 2026-12-19 · Audio timing and the next 32 games (M14k)

Compared `05c2cbb` with `5c61bef` (core `a45d021`) and the local GPGX
reference `51348f6`. The set includes 50 private titles per cartridge
system and 127 additional homebrew games. The longer timing checks
cover the eight private titles per system with the largest ARM64
RGB565 gaps outside the previous 26-game sample. These 32 include Road Rash II, Streets of Rage 2,
Virtua Racing, Woody Pop, Golden Axe Warrior, Defenders of Oasis,
Sonic the Hedgehog (Game Gear), Bank Panic and Wonder Boy (SG-1000).

- The Genesis cartridge tracks how far its first contiguous identity
  mapping extends. Bank changes still rebuild it. The YM2612 recomputes
  modulation on a change of LFO step, while frequency and level writes
  retain their original timing. The YM2413 skips waveform calculations
  for pairs of off envelopes, advancing both phases and feedback.
- The schedulers total Z80 cycles across instructions, committing them
  at loop checks, sound events and scheduling boundaries. SG-1000 PSG
  waits still advance sound separately. A stack push to one work RAM
  page can share a lookup. The new bus test compares edge cases against
  high-byte-first writes, including mapper registers and address wrap.
  The DC blocker fills runs of silence only at exact zero.
- `AV_SYNC=1` in [the timing harness](docs/DIAGNOSTICS.md#check-playback-timing-and-input)
  reports native frame rate, wall and process CPU throughput, p95, p99,
  over-budget calls, input and output counters and audio offset. A local
  negative control detected a three-sample lead even when corrected on
  the next frame, plus missing polls or audio and null, missing or
  duplicate images. The libretro test replays the same state with and
  without Right. The first changed video and sound callbacks agreed on
  the first frame for all four cartridge systems in both PAL and NTSC.

#### Per-game performance

The first three columns of instruction changes compare against
`5c61bef` at frames 1200–1211, using the same QEMU 7.2 counters as in
the previous entry. All 327 games improved on all three architectures.
The last comparison uses Android ARM64, Cortex-A53, frames 1212–1247,
with 12 settling frames and RGB565 requested from both cores. Each core
loads its own state and may reach a different scene. Negative percentages
mean fewer instructions. Each percentage is a median across games.

| System | Games | ARM64 vs prior | ARMv7 vs prior | x86-64 vs prior | ARM64 RGB565 vs prior | ARM64 RGB565 vs GPGX | Wins vs GPGX |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | 112 | −2.03% | −1.58% | −2.62% | −2.06% | −13.08% | 77 |
| Master System | 115 | −4.70% | −3.13% | −3.42% | −4.62% | −20.69% | 101 |
| Game Gear | 50 | −3.10% | −2.72% | −2.48% | −3.27% | −20.33% | 35 |
| SG-1000 | 50 | −5.16% | −5.00% | −4.19% | −4.95% | −14.16% | 38 |
| All | 327 | −2.92% | −2.37% | −2.93% | −2.97% | −17.97% | 251 |

The 36-frame ARM64 counts improved for every game in both formats.
In RGB565 the wins against GPGX grew from 216 to 251 of 327, including
124 to 148 of 200 on the private set. All 32 selected titles improved
against the prior build (median −3.74%).
Woody Pop (SMS) and Serizawa Hachidan no Tsumeshogi (SG-1000) moved
ahead of GPGX. In the default formats, Blastcore used fewer ARM64
instructions in 265 of 327, with Blastcore in XRGB8888 and GPGX
in 16-bit video.

#### Host FPS and synchronization

`FMT=rgb565 AV_SYNC=1 PAIR=local-media/gpgx_ref.so target/core_bench target/release/libblastcore.so game.bin 900`
is the equivalent invocation for the 32 selected games. The other
295 use 600. Each number specifies both the warmup length and the timed
length. Both cores receive the same scripted input and alternate running
first. The table gives medians across games from a repeat on a single
pinned x86-64 Linux worker, with ARM tests assigned to other CPUs.
These are uncapped core throughputs on a shared VM. Target rates were
59.923 or 49.701 FPS. Timing the core excludes display and audio devices.

| System | Wall FPS | GPGX wall FPS | Wall wins | CPU FPS | GPGX CPU FPS | Peak audio offset (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Genesis | 948 | 979 | 66 | 962 | 1,026 | 0.0182695 |
| Master System | 3,863 | 2,858 | 96 | 3,847 | 2,852 | 0.0214272 |
| Game Gear | 3,820 | 3,077 | 39 | 3,851 | 3,078 | 0.0201143 |
| SG-1000 | 4,472 | 2,911 | 45 | 4,669 | 2,929 | 0.0201143 |
| All | 2,829 | 2,130 | 246 | 2,881 | 2,191 | 0.0214272 |

- 327 of 327 averaged at least the target frame rate in the repeat.
  220 beat GPGX on both wall FPS and ARM64 RGB565 instructions.
  Only six of the 32 selected titles beat GPGX on wall FPS.
  341 of 205,800 timed calls ran over one frame budget.
  The first run, overlapping other tests and builds, had 2,865 such
  calls. Old Towers went from 46 to 876 FPS and Oh Mummy from 59 to
  822 FPS between runs. Virtua Racing still exceeded its frame budget
  25 times in 900 timed calls. The VM is sensitive to scheduling.
- Both 411,600-frame passes delivered a picture, audio and input polling
  on every frame. Peak cumulative audio error was 0.0214272 ms.
  Counts and offsets agreed between runs. Eight `AV_SYNC=1` sessions
  of 18,000 frames each also passed, covering Sonic 2 and Virtua Racing,
  Sonic Blast and Woody Pop, Sonic Chaos and The Ottifants, Bank Panic
  and Serizawa Hachidan no Tsumeshogi. The peak offset stayed below
  0.022 ms and all eight finished within 0.006 ms. Virtua Racing had
  104 over-budget calls among the final 9,000. Input scripts do not guarantee
  identical gameplay scenes or progression. The callback clock cannot
  verify soundtrack content or latency at a speaker.
- `tests/arm_count.c` with `-DHASH_AV` matched prior host video and sound
  at frames 1200–1211 in all 327 games on ARM64 (XRGB8888 and RGB565)
  and ARMv7 (XRGB8888). The 44 RGB565 profiles include inlined work.
  Pete Sampras Tennis varied by four of 44 million instructions across
  repeated QEMU block counts. Treat close results as provisional.
- `bash scripts/check-mobile.sh` passed on Linux and Android with NDK r30,
  API 24, ARM64, ARMv7 and x86-64. The packaging checks include 16 KiB
  alignment, library dependencies, exports and non-executable stacks.

#### Checks

- `BASE=5c61bef HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/tier/all.list 600`
  matched all 196,200 frames of video, audio, exposed memory and serialized
  state across 327 games, with a save and restore every 37 frames.
- `bash scripts/check.sh` passed formatting, Clippy, 288 default and
  358 all-feature library tests (two and three ignored), the binary tests,
  30 libretro tests, CLI signatures, C ABI smoke, five offline achievement
  maps and the threaded client award. The controller test also passed
  with both branches explicitly restored, including a targeted
  `cargo +stable test --locked --offline --all-features --lib input_changes_picture_and_sound`.
  `python3 -I tests/test_mobile_checks.py` passed all four checks.
  Release Clippy passed with `--lib --target aarch64-linux-android --features libretro -- -D warnings`.
- The synthetic Pico and Sega CD fixtures matched 600 frames each with
  `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330` and passed 1,800 frames
  each with `AV_SYNC=1`. ARM64 instruction counts fell 0.99% and 0.15%
  respectively, ARMv7 counts fell 0.20% and 0.05%. The disc still uses
  slightly more ARM64 instructions than two revisions ago.
- Real Pico and Sega CD games with a retail BIOS, signed apps, Xcode,
  physical low-tier devices, thermals, display and audio output latency
  and store review were **not run**. No JIT, executable downloads, new
  core options, ABI, store packaging or app pin changes.

### 2026-12-19 · Genesis frame times and Sonic Blast on main (M14k)

Compared `a45d021` with `94e7b65` (core `90f50b3`). The reference was
GPGX `51348f6`. The local list contained 50 private games per cartridge
system plus 62 Mega Drive and 65 Master System homebrew games.

- The Genesis scheduler reuses the sampled 68000 interrupt level. The
  YM2612 computes tremolo-adjusted operator levels when the envelope,
  registers or held waveform change. The mixer drains its queues every
  16 lines and at frame end. Bus accesses still advance the chips at
  their original times. Sega CD keeps line-by-line mixing for PCM and
  CD-DA. The temporary queues grew to 64 samples, with unchanged state
  serialization at frame boundaries.
- Shadow/highlight rendering first merges the planes, then resolves
  sprite operators in occupied eight-pixel spans. Transparent pixels
  still carry priority. ARMv7 retains one pass because the split raised
  Ristar's instruction count 5.49% in a trial without guaranteed NEON.
- Sonic Blast (Brazil, SMS) was spending about 9% of a warmed ARM64
  profile rebuilding memory maps. A Sega bank select now updates one
  window and skips aliases. Mapper control writes still rebuild the
  maps. Direct Z80 word reads share a page lookup, with byte reads for
  device pages, crossings and address wrap. The 8-bit systems share
  one DC decay when both histories agree on a constant input. ARM64
  uses two NEON tables per colour component for these 32-colour
  palettes plus the backdrop.
- Added `FRAME_TIMES=1` for paired `tests/core_bench.c` runs. The TSV
  retains both timings for each script frame in argument order. It is
  written after the last timed call. See [DIAGNOSTICS.md](docs/DIAGNOSTICS.md).

#### Accuracy and build checks

- `BASE=94e7b65 HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/tier/all.list 600`
  matched all 196,200 frames across 327 games, including exact video,
  audio, exposed memory and serialized state.
- `tests/arm_count.c` built with `-DHASH_AV` compared callbacks for
  frames 1200–1211 against the previous Linux host core. All 327 games matched
  in XRGB8888 on ARMv7 and in both XRGB8888 and RGB565 on ARM64.
  The three `src/palette.rs` tests also passed in an Android ARM64
  static test binary under `qemu-aarch64 -cpu cortex-a53`.
- `HASH_STATE=1 STATE_EVERY=47 SKIP=3 REWIND=600,1050` with
  `tests/core_hash.c` matched 1,800 frames each in RoboCop 3, Williams
  Arcade’s Greatest Hits, Sonic 2, Sonic the Hedgehog (SMS), Sonic Blast
  (SMS), Sonic Chaos (GG) and Championship Lode Runner (SG-1000).
  All seven used fewer instructions on both ARM targets at frames
  3000–3011. Sonic Blast fell 7.63% on ARM64 and 4.72% on ARMv7.
- `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib cpu::m68000::tests -- --include-ignored --nocapture`
  passed 261,894 ordinary state and cycle checks and 55,606 address
  errors. New tests cover sound batching at chip accesses, AM and
  attenuation, shadow priorities, mapper aliases and word reads,
  DC filter history and palette expansion.
- `bash scripts/check.sh` passed formatting, Clippy, 287 default and
  356 all-feature library tests (two and three ignored), both binary
  tests, 29 libretro tests, CLI signatures, the C ABI smoke test,
  five offline rcheevos maps and the threaded client award.
  ARM64 release Clippy with `--target aarch64-linux-android --features libretro -- -D warnings`
  and all four `python3 -I tests/test_mobile_checks.py` checks passed.
- `bash scripts/check-mobile.sh` passed on Linux and Android. NDK r30
  API 24 built ARM64, ARMv7 and x86-64 with 25 exports, 16 KiB segment
  checks, non-executable stacks, allowed dependencies and no text relocations.
  No JIT, downloadable code, added content, new core options, ABI or
  app pin changes. Physical Android and Apple devices, Xcode, signed
  app frame pacing, thermals and store review were **not run** here.

#### Work per frame

QEMU 7.2 used the previous entry's Android ARM64 Cortex-A53 and Linux
ARMv7 hard-float Cortex-A7 block counters and x86-64 individual
instruction counter. The first window uses frames 1200–1211 from a
saved state. Warm measurements settle for 12 frames and count frames
1212–1247. Each percentage is the median of the individual game ratios.
Negative means less work. GPGX uses its own states and can reach a
different scene with the same inputs. Default Blastcore requests
XRGB8888 and GPGX uses 16-bit video.

| System | Games | ARM64 vs main | ARMv7 vs main | x86-64 vs main | Warm ARM64 vs main | Warm ARM64 vs GPGX | Wins vs GPGX |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mega Drive / Genesis | 112 | −3.05% | −2.57% | −2.78% | −3.08% | −13.51% | 76 |
| Master System | 115 | −3.74% | −2.16% | −1.92% | −4.70% | −17.40% | 88 |
| Game Gear | 50 | −5.06% | −2.25% | −2.43% | −6.18% | −19.72% | 34 |
| SG-1000 | 50 | −3.73% | −2.84% | −2.40% | −3.90% | −14.61% | 37 |
| All | 327 | −3.60% | −2.49% | −2.56% | −3.79% | −15.78% | 235 |

All 327 games used fewer instructions than main in both ARM64 windows
and the initial ARMv7 and x86-64 windows.
Against GPGX the first ARM64 window used 12.37% fewer instructions at
the median and won 233/327. The following warmed ARM64 comparison
requests RGB565 from both cores on the private set of 50 games per system.
All 200 of these counts fell against main, with 124 wins against GPGX
compared with 116 on the previous build.

| System | RGB565 vs main | RGB565 vs GPGX | Wins vs GPGX |
| --- | ---: | ---: | ---: |
| Mega Drive / Genesis | −3.54% | −7.91% | 30 |
| Master System | −3.79% | −7.84% | 32 |
| Game Gear | −5.97% | −17.56% | 33 |
| SG-1000 | −3.68% | −10.04% | 29 |
| All | −3.82% | −10.04% | 124 |

Sega CD and Pico used synthetic fixtures. Both matched for 600 frames
with `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330` and for 12 ARM
callback frames. Pico's immediate count fell 3.63% on ARM64 and 3.11%
on ARMv7. Sega CD fell 0.29% on ARMv7 but rose 0.27% on ARM64, also
over 120 frames after settling. The extra work was in the idle YM2612.
A separate trial branching on all six channels being silent raised
the count again and slowed all eight Genesis probes by a median 3.11%
relative to the candidate. It was discarded. Retail Pico and Sega CD
games were **not run** because no such media or retail CD BIOS were
available.

#### Frame times and outliers

`FRAME_TIMES=1 CPU_TIME=1 PAIR="$second" taskset -c 2 target/tail/trace "$first" "$rom" 900`
used the C benchmark on Linux x86-64. It warmed both cores for 900
frames, measured the next 900 and alternated execution order each
frame. Each game ran again with the libraries reversed. We averaged
each statistic over both orders before calculating per-game ratios.
The shared VM had large swings in CPU time, including during the
baseline. These numbers cannot establish a device latency lead.

| Comparison | Games | Mean CPU | Wins | Median frame | p95 CPU | p99 CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Previous Blastcore, all | 26 | −2.45% | 18 | −6.83% | −4.00% | +1.16% |
| Previous Blastcore, Genesis | 8 | −3.52% | 6 | −7.00% | −4.80% | +2.03% |
| GPGX default, all | 26 | −12.84% | 20 | −12.63% | −0.90% | −12.70% |
| GPGX default, Genesis | 8 | −4.19% | 5 | −0.53% | +3.75% | −17.31% |
| GPGX RGB565, all | 26 | −7.00% | 14 | −5.80% | −7.14% | −7.30% |
| GPGX RGB565, Genesis | 8 | +1.12% | 3 | +7.61% | +3.58% | −5.27% |

Two more paired rounds on CPU 3 repeated the eight Genesis games
against main and GPGX RGB565. For each game we took the median of the
three rounds' ratios, then the median across games. A second calculation
took each script frame's median across all six observations first, which
reduces the influence of isolated stalls.

| Genesis comparison | Aggregation | Mean CPU | Median frame | p95 CPU | p99 CPU |
| --- | --- | ---: | ---: | ---: | ---: |
| Previous Blastcore | Three rounds | −3.76% | −6.97% | −4.80% | −4.17% |
| GPGX RGB565 | Three rounds | +3.73% | +8.11% | +12.14% | −4.11% |
| Previous Blastcore | Per frame | −6.44% | −6.38% | −8.12% | −6.91% |
| GPGX RGB565 | Per frame | +5.21% | +8.35% | +16.29% | +21.37% |

All eight Genesis games had lower mean CPU time in the three-round
comparison with main. Six improved at p95 and six at p99. At p95,
RoboCop 3 rose 0.44% and Gunstar Heroes 5.39%. At p99 Ristar rose
7.06% and Phantasy Star IV 9.99%. The increase in p99 for the first
round alone did not hold across repeats at the median. Individual
spikes still need on-device investigation.

Sonic Blast's earlier 1.72% slowdown did not recur. With 2,400 warm-up
and 2,400 measured frames in both orders, three rounds gave a median
change of −3.09% in mean CPU time and −7.46% in p95 against `90f50b3`.
Against the pre-regression `4deeffa`, the changes were −15.47% and
−8.31%. Taking the median of each frame's six observations first
gave −10.52% and −6.66% against `90f50b3`. This last method measures
recurring costs and suppresses isolated stalls.

For an independent view of spikes we counted ARM64 instructions between
`retro_run` entries in the marked window for frames 1212–1331. All eight
Genesis probes improved against main at p95, p99 and maximum. Median
changes were −3.34%, −2.95% and −3.08%. Against the 16-bit GPGX build,
the same Genesis p95 and p99 counts were still 11.73% and 13.53% higher.
Comix Zone frame 1239 reached 6.69 million instructions compared with
4.28 million on a median frame. Plane rendering and VDP status reads
increased along with 68000 logic. Sonic 2 frame 1274 had more MOVE and
group 0 work. Gunstar Heroes frame 1250 had extra PSG transitions.
These remain targets for the next pass.

### 2026-12-18 · Genesis 68000, YM2612 and sprites on main (M14k)

Fast-forwarded main to `52511dc`. The following measurements compare
`90f50b3` with that revision (same core as `4deeffa`).

- The 68000 uses a compile-time condition table, handles DBcc separately
  and takes register-direct paths for MOVE and ADDQ/SUBQ. In the ordinary
  instruction loop a pending IPL is rechecked. A rise from zero during
  the loop goes through the existing control-write delay or mid-instruction
  interrupt handling. The scheduler also recognizes verified wait loops
  ending in Bcc.W or BRA.W, including the displacement word in the code
  check. This removed a regression in Pongram, which waits on VBlank
  with word branches. Its immediate ARM64 count fell 60%.
- The YM2612 keeps each channel's four active phase increments together.
  Pitch writes and vibrato transitions update them. An envelope tick
  can skip a channel until its fastest active rate can advance. Phase
  changes, writes, key events and state restores force rechecks.
- The VDP caches which linked sprite entries can reach each line (about
  4.3 KiB). The masks follow traversal order, including repeated links.
  SAT edits, field or mode changes and restores invalidate the cache.
  X and pattern reads still use live VRAM. Eight-pixel merges preserve
  priority and collisions. One-byte redraw tags retain intensity and
  backdrop selection for palette changes during HBlank.
- All systems clip the DC blocker's wide accumulator directly to i16
  and append stereo pairs together. Save formats, core options, public
  interfaces and app pins stay unchanged.

#### Accuracy and mobile builds

- `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib cpu::m68000::tests -- --include-ignored --nocapture`
  passed all 261,894 ordinary cases in both state and cycles and all
  55,606 address errors. New tests cover every DBcc condition and flag
  combination at three counter values, word branches against single
  stepping, sprite evaluation against a link walk, packed pixels against
  scalar merging and 65,536 YM2612 samples against unmasked ticks.
- `BASE=52511dc HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/tier/all.list 600`
  matched every frame's video, audio, exposed memory and serialized state
  for 327/327 games (196,200 frames). The local list includes 50 private
  games for each of the four cartridge systems below and 62 Mega Drive
  and 65 Master System homebrew games.
- `tests/arm_count.c` with `-DHASH_AV` compared frames 1200–1211 with
  the previous host build after loading the same state. All 327 matched
  in XRGB8888 on ARMv7 and in both XRGB8888 and RGB565 on ARM64.
  This caught an ARM64-only difference in the high byte of Genesis
  pixels when the backdrop moved to index zero. NEON now uses the
  high bytes of the first 16 colours. Both `src/palette.rs` tests passed
  as an Android static test under `qemu-aarch64 -cpu cortex-a53`.
- The six longer probes from the previous entry matched the baseline
  for 1,800 frames each with `HASH_STATE=1 STATE_EVERY=47 SKIP=3 REWIND=600,1050`.
  At frames 3000–3011 all six used fewer instructions on both ARM targets.
  The Pico and Sega CD fixtures matched for 600 frames with
  `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330` and for 12 frames in the
  ARM callback checks. Pico used 9.91% fewer ARM64 and 4.06% fewer ARMv7
  instructions, Sega CD 1.56% and 0.80%. Retail Pico and Sega CD gameplay
  was **not run**. Real cartridges, discs and a retail CD BIOS for these
  two systems were unavailable.
- `bash scripts/check.sh` passed formatting, Clippy, 283 default and
  352 all-feature library tests (two and three ignored), both binary
  tests, 29 libretro tests, the CLI signatures, C ABI smoke, five offline
  rcheevos maps and the threaded client award. ARM64 release Clippy with
  `--target aarch64-linux-android --features libretro -- -D warnings`
  and all four `python3 -I tests/test_mobile_checks.py` tests passed.
  `bash scripts/check-mobile.sh host` and `bash scripts/check-mobile.sh android ios`
  passed on Linux and Android. NDK r30 API 24 built ARM64, ARMv7 and
  x86-64 with 25 exports, 16 KiB segment checks, non-executable stacks,
  allowed dependencies and no text relocations. The script skipped iOS.

#### Work per frame and time per frame

QEMU 7.2 used the same compiler targets, controller sequence, saved states
and GPGX `51348f6` reference as the previous entry. ARM counts use the
translation block counter on Android ARM64 (Cortex-A53) and Linux ARMv7
hard-float (Cortex-A7). On x86-64 the block counter reported different
totals for unchanged 8-bit code after a layout change. Both x86-64 builds
were measured again with a counter on each executed instruction between
the `arm_count_mark` calls. An independent instruction-by-instruction
audit of 28 games confirmed the ARM improvements. Totals differed from
the block counter by at most 0.00011% on ARM64 and matched on ARMv7.

Immediate counts cover frames 1200–1211. Warmed counts use `SETTLE=12`
and frames 1212–1247. Negative values mean fewer instructions per frame
at the median of the individual game ratios. Wins count games using fewer
instructions than GPGX in the warmed window.

| System | Games | ARM64 vs base | ARMv7 vs base | x86-64 vs base | Warm ARM64 vs base | Warm ARM64 vs GPGX | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mega Drive / Genesis | 112 | −7.28% | −5.77% | −9.47% | −7.54% | −10.20% | 70 |
| Master System | 115 | −0.65% | −0.32% | −0.55% | −0.67% | −13.46% | 81 |
| Game Gear | 50 | −0.71% | −0.36% | −0.59% | −0.77% | −15.47% | 32 |
| SG-1000 | 50 | −0.65% | −0.40% | −0.60% | −0.71% | −11.80% | 30 |
| All | 327 | −0.93% | −0.43% | −0.70% | −1.06% | −12.09% | 213 |

All 327 games used fewer instructions than the base in each of these
four runs. In the immediate ARM64 window the median change against GPGX
was −9.24% and 207/327 games used fewer instructions.

GPGX uses its own states and can reach a different scene. The default
comparison requests XRGB8888 from Blastcore while GPGX renders in 16 bits.
The private set was also run with `FMT=rgb565` for both cores. Each system
has 50 games in this set.

| System | Warm vs base | Warm vs GPGX | Wins | RGB565 vs GPGX | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mega Drive / Genesis | −7.71% | −6.66% | 28 | −4.75% | 27 |
| Master System | −0.61% | −7.83% | 32 | −4.68% | 30 |
| Game Gear | −0.77% | −15.47% | 32 | −13.30% | 32 |
| SG-1000 | −0.71% | −11.80% | 30 | −7.23% | 27 |
| All | −0.86% | −9.03% | 122 | −5.89% | 116 |

All 200 RGB565 counts decreased against Blastcore's preceding build.
The Genesis median fell 7.59% in this format.

`CPU_TIME=1 DETAIL=1 PAIR="$second" taskset -c 2 target/tier/benchdetail "$first" "$rom" 900`
used `tests/core_bench.c` on Linux x86-64. It alternated the order of
the cores each frame after 900 warm-up frames. Reversing the library
arguments gave a second pair. The ratios below use the average of both
orders before taking the median across games. The matched RGB565 run
used CPU 3. Other tests shared this host.

| Comparison | Games | Mean CPU time | Wins | p95 CPU time | Genesis mean | Genesis wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Previous Blastcore | 26 | −3.50% | 20 | −2.66% | −9.31% | 8/8 |
| GPGX, default | 26 | −12.92% | 19 | +0.57% | −0.82% | 4/8 |
| GPGX, RGB565 | 26 | −10.39% | 16 | +8.26% | +0.12% | 4/8 |

Against GPGX, Genesis p95 CPU time rose 9.01% with default video and
10.57% in RGB565. The instruction count lead did not produce a clear
Genesis timing lead. The biggest remaining warmed ARM64 gaps in the
private set include Comix Zone (+29%), Xenon 2 (+23%), Ren & Stimpy
(+44%) and Bank Panic (+34%).

Six 8-bit games measured slower than the previous Blastcore in the
900-frame CPU run. Repeating at 2,400 warm-up and 2,400 measured frames
left three slower. With the other benchmarks idle, three additional
paired repeats per game gave median changes of −0.06% for Phantasy Star,
+1.72% for Sonic Blast, −2.53% for Micro Machines 2, −1.20% for Championship
Lode Runner, −2.92% for Super Tank and −0.44% for Space Invaders. Sonic
Blast varied from −4.29% to +1.93%. Keep it in the timing checks. Fewer
instructions on every game did not guarantee lower CPU time on every run.

The emulator continues to use built-in interpreters. No JIT, executable
memory allocation, downloaded code, ROMs, BIOS files or reference core
were added. Physical low-tier Android and iOS performance, signed app
pacing, power, thermals, Apple builds and store review were **not run**.
The Linux host lacks devices and Xcode. The proxy measurements cannot
establish a device lead or certify store compliance.

### 2026-12-18 · Sega CPU dispatch, TMS sprites and FM audio (M14k)

Core `4deeffa` compared with `671ecda`. Performance changes target the
interpreters and their audio and video paths. The core needs no JIT, executable memory allocation
or downloaded code. There are no dependency, ABI, option, save format or
app pin changes. No commercial ROMs, retail BIOS files or GPGX code are included.

- The Z80 dispatches each ordinary opcode to a constant case of the same
  decoder. Prefixes use the shared path. The LDIR case still fetches the
  instruction and transfers one byte per step. Interrupts and writes to
  the instruction itself can intervene. The Mega Drive scheduler uses
  `base_cycles_of` to read only the bytes needed to determine Z80 timing.
- Mega Drive, Pico and Sega CD share separate byte, word and long MOVE
  paths in the 68000. The VDP reads the Y coordinate, size and link of a
  sprite together. Lines with no objects can skip the sprite priority
  comparison. Shadow/highlight blending indexes colour and redraw tags
  directly, including changes to the R7 backdrop between CRAM writes.
- TMS Graphics I and II expand a pattern byte into eight colours at once.
  Sprite row masks track opaque pixels and collision bits separately,
  including colour zero, early clock, magnification and clipping. Parity
  builds retain their separate collision rule.
- The FM chips use a YM2612 envelope increment table and YM2413 voice
  parameters derived on register writes and state loads. Two nine-step
  table lookups advance the YM2413 noise register. The PSG caches volume
  levels and advances counters through an edge in a single pass. Without
  FM, the 8-bit mixer emits multiple samples between PSG edges. Once the
  impulse and treble histories have settled it rotates the cursors and
  still runs the DC blocker on every sample.
- On little-endian ARM64 with NEON, the libretro RGB565 conversion packs
  16 pixels at once. Short row tails keep the scalar path. The normal
  XRGB8888 path still uses the existing frame directly.

#### Correctness and packaging

`bash scripts/check.sh` passed formatting, Clippy, 278 default and
347 all-feature library tests (2 and 3 ignored respectively), a binary
test in each configuration, 29 libretro tests, the release build, CLI
signatures, C ABI smoke, five offline rcheevos maps and the threaded
client award. `cargo +stable clippy --locked --offline --lib --release --target aarch64-linux-android --features libretro -- -D warnings` also passed.

The tests cover 65,536 TMS pattern/colour combinations, sprite masks
against a pixel loop, Mega Drive palette redraws, all 262,144 envelope
rate/counter pairs, 65,536 YM2413 samples with register changes and
restores against a signature from the base, PSG edge transitions and
long stereo intervals split into 47-cycle steps.

`BASE=671ecda HASH_STATE=1 STATE_EVERY=37 JOBS=1 bash scripts/check-exact.sh target/tier/all.list 600`
matched video, audio, exposed memory and serialized state on **327/327**
games for 196,200 frames. The list contains 50 private games per system
in `local-media/yage/test-media/Blastcore/{md,sms,gg,sg}` and 62 Mega Drive
and 65 Master System homebrews in `local-media/roms/{md,sms}`.

The [ARM harness](docs/DIAGNOSTICS.md#counting-arm-instructions-scriptsarm-countsh)
now has a separate `-DHASH_AV` build. The first version of these callbacks
matched every frame's visible pixels, dimensions, audio samples and counts
between the previous host build and both new ARM builds at frames 1200–1211
for all 327 games (3,924 frames per ARM target). The checked-in version,
built with `-Wall -Wextra -Werror`, matched on both ARM targets in XRGB8888
and RGB565 at frames 1212–1223 for RoboCop 3, Williams Arcade's Greatest
Hits, Sonic 2, Sonic on Master System, Sonic Chaos and Championship Lode
Runner. On these games `tests/core_hash.c` with
`HASH_STATE=1 STATE_EVERY=47 SKIP=3 REWIND=600,1050` also matched for 1,800
frames each. All six used fewer ARM64 and ARMv7 instructions at 3000–3011.

The Pico and Sega CD fixtures from `tests/roms/pico_smoke.bin` and
`bash scripts/make-scd-disc.sh` matched for 600 frames each with `HASH_STATE=1 STATE_EVERY=37 REWIND=150,330`
and in both 12-frame ARM audio/video checks. Instruction counts fell 4.64%
on ARM64 and 0.36% on ARMv7 for Pico, 0.70% and 0.09% for Sega CD. Real
Pico and Sega CD gameplay was **not run**. No retail media or CD BIOS for
these systems was available.

#### Instruction counts and timing

The QEMU 7.2 block counter used the markers in `tests/arm_count.c` on
ARM64 (Android NDK r30, Cortex-A53), ARMv7 (Linux hard-float, Cortex-A7)
and x86-64. Android's 32-bit static runtime did not start under QEMU.
Restore the frame-1200 state on both Blastcore builds with identical
inputs. Count 12 frames immediately, then in a separate ARM64 run use
`SETTLE=12` and count 36 frames from 1212 to 1247. The equivalent commands
are `BASE=671ecda bash scripts/arm-count.sh "$rom" 1200 12` and
`SETTLE=12 BASE=671ecda bash scripts/arm-count.sh "$rom" 1200 36`.
The earlier cached Blastcore results did not reproduce the latter window.
With explicit settling, the previous build used 4.51% more instructions
than GPGX at the median and won 146/327. These measurements supersede
the previous entry's 5.76% and 141/327 for that comparison.

GPGX `51348f6` used its own states and the same script. The two cores may
reach different scenes. In the default frontend test Blastcore supplies
XRGB8888 and GPGX renders in 16 bits. A second pass requests RGB565 from
both cores. On 26 private games GPGX's ARM64 audio/video hashes matched
its own host after loading a state. ARMv7 matched on only 10 and a further
homebrew failed to run, so the ARMv7 comparison with GPGX is excluded.

Values below are median per-game changes in instructions per frame.
Negative numbers mean less work. The final column counts games using fewer
instructions than GPGX in the warmed window.

| System | Games | ARM64 vs base | ARMv7 vs base | x86-64 vs base | Warm ARM64 vs base | Warm ARM64 vs GPGX | Wins |
|---|---:|---:|---:|---:|---:|---:|---:|
| Mega Drive / Genesis | 112 | −8.33% | −4.87% | −6.83% | −8.45% | +0.03% | 56 |
| Master System | 115 | −15.84% | −12.87% | −14.80% | −15.75% | −12.99% | 81 |
| Game Gear | 50 | −7.03% | −5.01% | −6.93% | −7.94% | −14.88% | 32 |
| SG-1000 | 50 | −19.41% | −16.81% | −19.79% | −19.05% | −11.19% | 29 |
| All | 327 | −10.23% | −6.31% | −8.95% | −10.78% | −8.88% | 198 |

Every game used fewer instructions than the base in all four measurements.
In the immediate ARM64 window the median change against GPGX was −5.60%
and 188/327 games used fewer instructions.

The private set alone (50 games per system) gave these warmed ARM64
comparisons. The RGB565 column uses the same requested pixel format for
both cores. Both columns count the same 36 frames.

| System | Default vs GPGX | Wins | RGB565 vs GPGX | Wins |
|---|---:|---:|---:|---:|
| Mega Drive / Genesis | +4.20% | 23 | +6.10% | 21 |
| Master System | −7.44% | 32 | −4.17% | 29 |
| Game Gear | −14.88% | 32 | −12.71% | 32 |
| SG-1000 | −11.19% | 29 | −6.62% | 27 |
| All | −7.04% | 116 | −4.17% | 109 |

The NEON conversion reduced instructions in all 200 RGB565 runs relative
to the otherwise optimized build with scalar Rust packing (median −5.77%).
The first attempt at a four-way load let LLVM split the red channel into
individual byte moves. Two interleaved loads and three unzips kept it in
vector registers. A standalone Android static test of the same conversion
under `qemu-aarch64 -cpu cortex-a53` passed all 16,777,216 RGB inputs and
the padded and partial row test. The final ARM64 callback comparison also
matched the host base on all 327 games for 12 frames in **both** formats.
The ARMv7 and x86-64 code sections were byte-identical before and after
the ARM64 conversion change.

`CPU_TIME=1 DETAIL=1 PAIR="$second" taskset -c 2 target/bench "$first" "$rom" 900`
with `tests/core_bench.c` used 900 warm-up and 900 measured frames on
Linux x86-64, with other checks running. Alternate order each frame,
repeat with libraries reversed and average each core's two means per game.
Across eight private Mega Drive titles and six per 8-bit system, mean CPU
time fell a median 9.54% against the base (25/26 wins). The per-game p95
fell in all 26 by a median 6.72%. Williams Arcade's Greatest Hits took
2.16% more mean CPU time in the initial pair. In six alternating-order
runs at each length its pooled change was +0.47% over 900 measured frames
and +0.49% over 2,400. The corresponding median changes were −2.16% and
−0.37%. A consistent timing improvement for this game remains unproven.

Against GPGX the median change in mean CPU time was −13.07% (17/26 wins).
By system it was +11.79% for Mega Drive, −16.99% for Master System,
−1.83% for Game Gear and −30.45% for SG-1000. The median change in p95
was −0.63% (14/26 wins).

A breakdown by symbol of the 50 private Mega Drive games before changing
RGB565 packing reproduced their warmed ARM64 totals. Among the 27 games
above GPGX the median share in `Genesis::run_until` was 18.11%, including
inlined 68000 dispatch. The YM2612 clock accounted for 15.46%. Comix Zone
spent 25.7% in the former and 15.5% in the latter. Prioritize these paths
and retain games with heavy sprite and pattern updates in the sample.

`python3 -I tests/test_mobile_checks.py` passed four tests and
`bash scripts/check-mobile.sh` passed Android arm64-v8a, armeabi-v7a and
x86_64 ELF, dependency, symbol and 16 KiB alignment checks, plus the
25-symbol host smoke test. iOS builds were **not run** because this Linux
host has no Xcode. Signed APK/AAB and IPA tests, device timing, thermal and
power checks, and App Store and Play Store review were **not run**.
Instruction counts and Linux CPU times cannot establish a device lead
or certify a store submission.

### 2026-12-18 · Z80 polling, Sega video and audio across all six systems (M14k)

Base `2ada3c2`. The 327-game inventory below has 200 private cartridges and
127 homebrew games. Pico and Sega CD use the project's authored fixtures.
The core stays interpreter-only. No ROM, BIOS, reference code, runtime
download, new executable-memory requirement or shipping pin change is included.

- Master System, Game Gear and SG-1000 can advance through a short,
  read-only Z80 loop. A private trial has to repeat the CPU and both bus
  latches. The probe rejects writes, port I/O, slow pages and refresh
  register accesses. It preserves instruction boundaries, cycle and refresh
  counts and stops reusing a pass on interrupt changes. Tracing and parity
  keep individual steps. Ordinary work RAM writes bypass mapper decoding
  only on direct pages below the high mapper registers.
- All six systems reuse decoded background pixels. The VDP snapshots VRAM
  in 64 pages at active display, tracks which name and pattern pages
  each cached row uses and excludes active writes immediately. This covers
  direct VRAM edits between frames. Palette changes, sprite evaluation and
  interrupts remain live. Derived rows are allocated on first display,
  about 240 KiB per 16-bit VDP or 86 KiB per 8-bit VDP including the
  snapshot. They are absent from save states. The 8-bit VDP also reuses
  per-line sprite masks while Y positions and mode settings agree.
- Little-endian AArch64 with NEON uses table lookups for colour expansion.
  On ARMv7 the normal Mega Drive priority compositor uses a 16 KiB table
  shared by its two merges. Without this change RoboCop 3 and Sonic 2
  executed 1.83% and 2.52% more ARMv7 instructions in the immediate window.
  Shadow/highlight keeps its own intensity rules.
- The PSG mixers keep the scheduled counter edge across sample boundaries.
  The 8-bit scheduler runs audio up to sound writes and the end of the frame
  and specializes mixing according to FM availability.
- The diagnostic tools now accept `SETTLE` after a state load and report
  median, p95 and p99 times for each library in paired `DETAIL=1` runs.
  See [Android device timing](docs/DIAGNOSTICS.md#paired-timing-on-an-android-test-device).

#### Checks

`bash scripts/check.sh` passed formatting, Clippy, 274 default library
tests (2 ignored), 342 all-feature library tests (3 ignored), one binary
test per configuration, the CLI signatures, 28 libretro tests, C ABI smoke,
five offline rcheevos maps and the client award. The priority test covers
all 2,097,152 three-layer combinations. New tests also cover poll exits,
refresh wrap, pause, IRQ timing, audio edges, scroll locks, VRAM changes
and sprite Y wrap, zoom and terminators. `python3 -I tests/test_mobile_checks.py`
passed all four tests.

`BASE=2ada3c2 HASH_STATE=1 STATE_EVERY=37 JOBS=2 bash scripts/check-exact.sh target/tier/all.list 600`
matched video, audio, exposed memory and serialized state for **327/327**
games over 196,200 frames, reloading every 37 frames. The list covers
`local-media/roms/{md,sms}` and
`local-media/yage/test-media/Blastcore/{md,sms,gg,sg}`.

For Pico and Sega CD, use `bash scripts/make-scd-disc.sh target/gear/fixtures`
and copy `tests/roms/pico_smoke.bin` there as `pico.md`. In that directory,
`HASH_STATE=1 STATE_EVERY=37 REWIND=150,330 "$hash" "$core" "$game" 600`
with `tests/core_hash.c` and absolute paths gave identical output for both
builds on the Pico cartridge and the generated cue sheet. Both ARM targets
also matched the host base's video hashes over frames 1200–1211 on each
fixture. The corresponding instruction reductions were 36.09% on ARM64
and 29.72% on ARMv7 for Pico, 7.94% and 7.91% for Sega CD. Real Pico and
Sega CD games and a retail CD BIOS were unavailable, so gameplay on these
two systems was **not run**.

#### Instruction counts and paired timing

Use the previous log entry's QEMU 7.2 block counter and baseline states at
frame 1200 with the libretro input script and XRGB8888. The immediate
window measures 1200–1211. The warmed window measures 1212–1247 after
12 uncounted frames from that same state. GPGX `51348f6` uses its own
state and the same controls. Games may reach different scenes in the two
emulators. ARM64 uses the NDK build under Cortex-A53 emulation. ARMv7
uses a Linux hard-float static build under Cortex-A7 emulation because
the Android 32-bit static runtime could not start under QEMU here.
The x86-64 counter measures the same 12 frames. These are instruction
counts, which do not measure device frame time or power.

Each percentage is the median per-game change. Negative means fewer
instructions. The last column counts games below GPGX in the warmed window.

| System | Games | ARM64 vs base | ARMv7 vs base | x86-64 vs base | ARM64 vs GPGX | Warm ARM64 vs GPGX | Warm wins |
|---|---:|---:|---:|---:|---:|---:|---:|
| Mega Drive / Genesis | 112 | −12.20% | −17.23% | −11.76% | +9.53% | +9.88% | 40 |
| Master System | 115 | −44.55% | −29.42% | −37.11% | +3.99% | +3.92% | 55 |
| Game Gear | 50 | −53.73% | −37.36% | −46.98% | +7.69% | −2.67% | 27 |
| SG-1000 | 50 | −36.96% | −25.72% | −27.88% | +14.58% | +12.36% | 19 |
| All | 327 | −35.25% | −24.05% | −27.67% | +8.29% | +5.76% | 141 |

Every game used fewer instructions than the base on each architecture
in the immediate window. For just the 200 private cartridges the ARM64
median fell 37.24% against the base. In the warmed window 83 of those
200 beat GPGX with a median 7.93% more instructions across the 200.

A temporary video callback in `tests/arm_count.c` hashed the dimensions and
every visible XRGB8888 pixel by row. All 3,924 frames per ARM target
matched the host base after restoring the gameplay states. The 32-bit
priority change left the ARM64 and x86-64 executable text sections
byte-identical. At frames 3000–3011, RoboCop 3, Williams Arcade's Greatest
Hits, Sonic 2, Sonic on Master System, Sonic Chaos and Championship Lode
Runner each used fewer instructions on both ARM targets. Williams fell
25.35% on ARM64 and 25.94% on ARMv7. On the same six titles, `tests/core_hash.c`
with `HASH_STATE=1 STATE_EVERY=47 SKIP=3 REWIND=600,1050` matched the
base over 1,800 frames each, including the first drawn frame after rewind.

`SETTLE=2 BASE=2ada3c2 bash scripts/arm-count.sh "$gg" 3 1` reported
frame 5 on both builds for Sonic Chaos. Negative settle counts were
rejected. The NEON palette check passed all 65 indices, both high bytes
and partial chunks using a static C entry point under QEMU. The Android
Rust test runner could not start under this emulator.

`CPU_TIME=1 DETAIL=1 PAIR="$other" taskset -c 2 target/bench "$first" "$rom" 900`
on Linux x86-64 used the updated `tests/core_bench.c` with XRGB8888 on
26 private games (8 Mega Drive and 6 each on the other cartridge systems).
Each pair alternated execution order per frame for 900 warm-up and 900
measured frames. Repeat with the library order reversed, average each
core's two means per game and take the median percentage change. Other
checks were running on this host.

The candidate used less CPU time than the base in all 26 games, a median
31.15% reduction. Mean time fell 5.76% on Mega Drive, 38.04% on Master
System, 31.29% on Game Gear and 34.86% on SG-1000 at the respective
medians. The averaged p95 time improved on 22/26 games. Against GPGX,
12/26 used less mean CPU time, with a median 2.24% more overall. The
per-system changes in the same order were +21.58%, −3.40%, +0.88% and
−20.88%. The median change for p95 was +13.45% against GPGX. Timing
on this shared host is noisy, especially in the slowest frames.

`bash scripts/check-mobile.sh` passed Android and host checks. After the
32-bit compositor change, `bash scripts/check-mobile.sh android` passed
again with NDK r30 for arm64-v8a (1,502,232 bytes), armeabi-v7a
(1,119,804 bytes, zero flagged loops) and x86_64 (1,503,232 bytes).
All three passed ELF segment checks including 16 KiB page alignment and
depend only on libc, libdl and libm. The paired timing harness also built
for all three with the API 24 compilers and `-Wall -Wextra -Werror`.
iOS builds were **not run** because this Linux host has no Xcode.
Physical low-tier Android/iOS testing, thermal and power measurements,
final APK/AAB and IPA checks and store review were **not run**.
The emulator comparison remains open on devices.

### 2026-12-18 · YM2612 attenuation, Z80 HALT and mobile checks (M14k)

Base `b77a4e4`. The local test set combines the 127 homebrew games with
RetroPal's 200 private cartridges at `9d5fdb9`. No media or reference core is
part of the change.

- The YM2612 keeps each channel's four phase counters together for the
  four increments and the wrap mask. Serialization still interleaves them
  with the operators in the old order. It computes the attenuation before
  tremolo when a register, key, envelope or SSG transition changes it.
  Tremolo can only add attenuation. With all four levels at least 0x340
  the operator network yields zero for any phase. Feedback still drains
  over two samples, MEM over one, and the DAC holds the sixth channel.
  Only channels with no running envelopes skip envelope updates. Both
  state readers reconstruct the derived values.
- A halted 8-bit Z80 can take the remaining four-cycle fetches of a
  scanline together. A pending NMI, an enabled IRQ or a line interrupt
  delayed by one instruction keeps the ordinary steps. Tracing and the
  parity build also keep them. The scheduler no longer stores the start
  cycle or tests HALT for every instruction's port timing. The SG-1000 PSG
  write uses the saved start even after READY has added its wait.
  The VDP interrupt level is evaluated at the start of the line, after status
  reads and when R0 or R1 is written. A debug assertion checks it on every
  step. The one-step delay before a line interrupt still uses the frame
  interrupt alone. The Z80 now passes the fetch type to memory decoding
  directly, avoiding two writes to a bus flag per opcode or operand.
  Opcode and operand fetches still bypass the tablet, EEPROM and Janggun
  data read handlers. The tablet test checks both the busy bit and the
  fetched value on the bus.
- The ARM counter accepts both disassembled QEMU blocks and raw OBJD-T
  blocks, and the script stops on a failed warm-up. The Android check now
  detects writable data caught in the trailing 16 KiB RELRO page, including
  a second writable segment on that page. Both mobile checks reject an
  executable stack or a segment initially writable and executable.

#### Checks

`bash scripts/check.sh` passed formatting, Clippy, 266 default library tests
(2 ignored), 334 all-feature library tests (3 ignored), one binary test in
each mode, both CLI signatures, 28 libretro tests, the C ABI smoke test,
all five offline rcheevos maps and the client award in the threaded player.

`cargo +stable test --locked --offline --lib -- halted_ silent_channels cached_phase`
passed four tests covering refresh wrap, interrupt wake-up, paused and
interrupted scanlines against individual steps, the exact silence threshold,
DAC hold and 20,000 register changes. `python3 -I tests/test_mobile_checks.py`
passed four tests, including invalid segment layouts and a mixed-format QEMU
trace. Debian QEMU 10.0.13 previously yielded only unknown blocks here.
`bash scripts/arm-count.sh local-media/roms/md/barbarian.bin 5 1` now counts
the Android ARM64 frame.

For the exact comparison the local file `target/tier/all.list` contains
one game path per line from `local-media/roms/{md,sms}` and
`local-media/yage/test-media/Blastcore/{md,sms,gg,sg}`. The command was
`BASE=b77a4e4 HASH_STATE=1 STATE_EVERY=37 JOBS=2 bash scripts/check-exact.sh target/tier/all.list 600`.
It hashes video, audio, exposed memory and full serialized state each frame
and reloads a save every 37 frames. All 327 games matched the base across
600 frames each, 196,200 frames in total.

The Android builds from `bash scripts/check-mobile.sh` passed with NDK r30
for arm64-v8a (1,463,632 bytes), armeabi-v7a (1,060,228 bytes and zero
flagged store loops) and x86_64 (1,463,272 bytes). All three depend only
on libc, libdl and libm. The host library passed the 25-symbol C ABI smoke
test. iOS device and simulator builds were **not run**
because Xcode is unavailable on this host. Final APK/AAB and IPA
packaging, store review and physical device or thermal tests were **not run**.
RetroPal's existing shipping pin is unchanged.

#### Performance method

The libretro builds use the default interpreter and XRGB8888. Each game was
warmed for 1,200 frames with the input script in `tests/arm_count.c`.
Both Blastcore revisions started from the same baseline state. The reference
used its own state at the same frame. For the set, a temporary QEMU 7.2
plugin accumulated translated block lengths between the two
`arm_count_mark` calls, with states prepared by native builds. To use the
repository's log counter on a single game run
`QEMU_CPU=cortex-a53 BASE=b77a4e4 bash scripts/arm-count.sh "$rom" 1200 12`
with the NDK and Rust Android targets installed. QEMU versions, CPU models
and C library builds can affect exact counts. These counts describe
guest instructions in frames 1200–1211. Device timing still needs a hardware test.

The 26-game subset comprises eight Mega Drive games and six per 8-bit
system. The Android ARM64 build ran under QEMU with the Cortex-A53 CPU
model. Android ARMv7 counts were **not run** because Bionic startup
failed on a restricted personality syscall. For this sample
the Cortex-A7 model ran an ARMv7 Linux build instead. The x86-64 instruction
counts also used QEMU.

For native timing, build `tests/core_bench.c` with `cc -O2 -o target/bench tests/core_bench.c -ldl`.
Run `CPU_TIME=1 PAIR="$other" taskset -c 2 target/bench "$first" "$rom" 900`
on Linux x86-64. Each pair warms up for 900 frames and measures CPU time for
the next 900 with video on, alternating which core runs first on each frame.
GPGX `51348f6` and Blastcore each ran the same inputs from boot. Differences
in emulation can lead to different scenes. Other tests were running on the
same host.

#### Results

All 327 games executed fewer ARM64 instructions in the 12-frame window.
The table shows reductions from `b77a4e4`. Each game has equal weight.

| System | Games | Median reduction | Range |
| --- | ---: | ---: | ---: |
| Mega Drive | 112 | 3.91% | 0.63–13.45% |
| Master System | 115 | 4.21% | 1.67–56.13% |
| Game Gear | 50 | 4.17% | 3.17–36.59% |
| SG-1000 | 50 | 3.97% | 2.30–53.03% |
| All | 327 | 4.15% | 0.63–56.13% |

All 26 games in the subset also executed fewer instructions on Linux ARMv7
(median reduction 4.93%) and x86-64 (3.82%). The largest reductions come
from games that spend much of each scanline halted.

Host CPU time fell in 21 of the 26 initial pairs, with a 4.68% median
reduction across all 26. Rechecking the other five in reverse order and
then in the original order left three with higher medians across the
three pairs. Phantasy Star (SMS) took 2.33% more time, Sonic Chaos (GG)
0.89% more and Super Tank (SG-1000) 23.99% more. Super Tank alone ranged
from 4.33% less to 34.52% more, so a single timing is unreliable.

After the builds and other sweeps finished, five more pairs per flagged
game on CPU 2, alternating library order between runs, gave lower medians
for all five. CPU time fell by 0.90% for Sonic 2 (Mega Drive), 1.83% for
Phantasy Star, 3.80% for Sonic Chaos, 8.84% for Super Tank and 3.28% for
Space Invaders (SG-1000). Some individual pairs still took longer. Treat
small differences as inconclusive.

Against GPGX, Blastcore executed fewer ARM64 instructions in 2 of 26 games
and used less host CPU time in 3 of 26. Median ratios of Blastcore to GPGX
were 1.88 for ARM64 instructions and 1.37 for host CPU time. Game Gear
had the largest gap, at 2.35 and 1.73 respectively in six games. Next,
profile ordinary 8-bit Z80 execution and VDP rendering, and measure sustained
frame times on physical entry-level devices before updating the app pin.

### 2026-12-18 · RetroPal pins `0b857b3` and ships its Android libraries

RetroPal's `9d5fdb9` moves its Blastcore pin from `0198c3c` to `0b857b3`, points
`submodules/blastcore` there, and replaces its three Blastcore Android
libraries (armeabi-v7a, arm64-v8a and x86_64) with libraries built from the new
pin. It also regenerates RetroPal's Android notices and records the change in
RetroPal's `docs/IMPLEMENTATION_PROGRESS.md` and `docs/ARCHITECTURE.md`. Host:
Linux x86-64 with 4 CPUs, Rust 1.100.1, Android NDK r30 (`30.0.16248370`) and
Flutter 3.50.1.

- **What reaches RetroPal:** the M14k speed work of 2026-12-14 to 2026-12-18 and nothing else in the core it loads. The extension string, core options, libretro entry points, `Makefile.libretro` and the state versions (Mega Drive 19, Master System 13) are those of `0198c3c`, so RetroPal keeps its iOS `expected_extensions`.
- **Same output as the old pin:** compared directly with `0198c3c`, every frame's picture, audio, work RAM and whole serialized state is identical over 3,000 frames on all 327 ROMs: RetroPal's 200 samples and Blastcore's 127 homebrew ROMs. A state saved by either build therefore loads in the other. RetroPal's own 600-frame trace probe reproduces its reference file, recorded at `0198c3c` on macOS arm64, on Linux x86-64.
- **Speed:** on seven games, ARM64 instructions per frame fall by 3.1% (Sonic Chaos, Game Gear) to 62.2% (Williams Arcade's Greatest Hits). Williams, the one game the 2026-12-18 audit found slower than at `6ec4712`, is still much faster than RetroPal's previous build.
- **Build:** RetroPal's own script built the libraries with `--pinned`, as on 2026-12-14, because `core_builder.py` first checks the Obelisk submodule, which this session leaves uninitialized. It passed the licence audit and verified each library's exports, build ID, 16 KB alignment, stripping and dependencies. The libraries grew by 63 to 87 KiB.
- **Through RetroPal's frontend:** the scratch harness of 2026-12-14 (not committed) ran the 127 homebrew ROMs through RetroPal's `native/` sources with a Linux build of `0b857b3`, also under AddressSanitizer.
- **Push:** Git LFS now confirms each upload at `lfs.github.com`. The first push to RetroPal's `main` was refused until the user allowed that host in the cloud environment; the second went through.

Limitations: RetroPal builds its iOS frameworks from the pin when the app is
packaged on macOS, which this Linux host cannot do; Blastcore's CI built and
checked RetroPal's iOS artifacts at `0b857b3`. No device, emulator or simulator
ran the new libraries, and the instruction counts come from qemu-user, not from
a phone's clock.

| Check | Observed result |
| --- | --- |
| RetroPal: `python3 -I scripts/libretro_manifest.py --update --core blastcore`; `submodules/blastcore` checked out at the pin | Pin `0b857b3b7f0d3f0ee91ef3d72a84c6a9a4270e95`, resolved from `main`. |
| RetroPal: `CORE_FILTER=blastcore ANDROID_NDK_HOME=<NDK r30> bash scripts/build_libretro_cores.sh --pinned` | Built all three ABIs from `0b857b3`; licence audit and verification passed. Build IDs: armeabi-v7a `149eccf7…`, arm64-v8a `ebba4f26…`, x86_64 `74abcd42…`. Sizes: 843,920, 1,192,200 and 1,273,120 bytes, up from 779,816, 1,103,064 and 1,183,936. The `libc++_shared.so` copies are byte-identical; the notices differ only in Blastcore's revision and source link. |
| The three libraries searched for their strings; `llvm-nm -D --defined-only` on arm64-v8a against the `0198c3c` build; RetroPal's `libretro_manifest.py --verify` with `llvm-readelf` | `0b857b3` and the unchanged extension string in each; the same 25 exports; all three verified. |
| `HASH_STATE=1 BASE=0198c3c bash scripts/check-exact.sh <folder> 3000` on RetroPal's `test-media/Blastcore/{md,sms,gg,sg}` and `local-media/roms/{md,sms}` | Identical on every frame, and in every frame's whole serialized state: 50 of 50 Mega Drive, 50 of 50 Master System, 50 of 50 Game Gear and 50 of 50 SG-1000 samples, 62 of 62 homebrew Mega Drive and 65 of 65 homebrew Master System ROMs (327 of 327). |
| RetroPal: `python3 scripts/probe_blastcore.py` | 200 of 200 samples completed 600 frames, and the output equals `docs/measurements/blastcore-600-frame-traces.txt`. |
| `NDK=<r30> BASE=0198c3c bash scripts/arm-count.sh <rom> 3000 30`: ARM64 instructions per frame, frames 3000 to 3029 | Williams Arcade's Greatest Hits 6,727,102 → 2,544,706 (−62.17%); Robocop 3 7,704,299 → 3,640,682 (−52.74%); Sonic the Hedgehog 2 9,232,920 → 5,273,650 (−42.88%); Streets of Rage 2 9,378,502 → 5,470,286 (−41.67%); Gunstar Heroes 8,829,319 → 6,257,266 (−29.13%); Sonic the Hedgehog (Master System) 2,543,647 → 2,455,535 (−3.46%); Sonic Chaos (Game Gear) 2,664,765 → 2,581,055 (−3.14%). |
| RetroPal: `flutter analyze` and `flutter test` on Flutter 3.50.1, analytics suppressed | No issues; 1,229 tests passed, 2 skipped. The first run failed 4 tests on the arm64-v8a Obelisk library, a Git LFS pointer file in this checkout; they passed once it was fetched. |
| RetroPal: `python3 -m unittest discover -s scripts`, with the pin committed | 151 tests passed, 9 skipped. The 4 iOS build tests, which compare the manifest's pin with the committed one, pass once the pin is committed. |
| RetroPal: `python3 -m unittest scripts/test_libretro_manifest.py`, `python3 scripts/native_notices.py android --check`, `dart run tool/check_core_catalog.dart`, `scripts/libretro_manifest.py --validate` and `--check-buildable`, `ctest --test-dir build/native-test` | 27 tests passed, notices current, 21 Android cores in the catalog, manifest valid (21 cores, 0 unresolved) and pinned, 15 of 15 native tests passed. |
| Scratch frontend harness over the 127 homebrew ROMs (62 Mega Drive, 65 Master System) | All 127 passed, with 127 load and unload cycles in one process. Each ROM's line (picture size, colours, audio per frame, state calls and replay) equals the `0198c3c` run's, apart from the final frame's colour count, which the harness has reported since. |
| The same harness built with `-fsanitize=address` and run with `ASAN_OPTIONS=detect_leaks=1:halt_on_error=1` | All 127 passed with no error or leak reported. |
| A fresh clone of RetroPal's `main` at `9d5fdb9`, then `git lfs pull` of the three libraries | Each library's SHA-256 matches the build; the manifest and `submodules/blastcore` name `0b857b3`. |
| RetroPal's iOS build, `core_builder.py validate`, device, emulator or simulator runs | **not run**: no Xcode on Linux, and `core_builder.py` stops at the uninitialized Obelisk submodule. |

### 2026-12-18 · Less work per Z80 instruction (M14k)

Scope: game-neutral cuts in the Z80's cost per instruction on the Mega
Drive, Master System, Game Gear and SG-1000, with identical output.

Changes:
- `src/cpu/z80.rs`: `base_cycles`, the time GPGX counts before an
  instruction's accesses, reads a table written out in the source
  (`CYCLES`, 5 × 256 entries). It was built from trial runs at first use,
  which cost every lookup a check, and the first one about 529,000 ARM64
  instructions. `tests::base_cycles_match_trials_on_fresh_memory` still
  runs the trials for every entry. `base_cycles_of` reads only the bytes
  the time depends on: for `OUT (n),A`, the opcode alone.
- `src/cpu/z80.rs`: the Q latch, set when an instruction changes F, is no
  longer worked out after each instruction. Only the saved state and
  `repeats` read it. The CPU keeps F as the instruction found it (`f_in`),
  and Q is whether F differs from it. `Z80::set_f` sets F from outside an
  instruction and keeps Q, as the Master System's power-on does.
- `src/sms/mod.rs`: `Hw::access` reads the running instruction's bytes
  through `base_cycles_of`, and the loop of `run_frame` marks its rare
  sound-write branch cold.
- `src/genesis/mod.rs`: `run_z80` keeps the Z80's clock in a local while it
  runs. It is now an inlined test. A Z80 that the 68000 holds (BUSREQ or
  RESET) only has its clock moved, and `run_z80_to`, out of line, runs the
  others. Before, a held Z80 cost each line a call that saved and restored
  six register pairs.
- Tests: `base_cycles_reads_only_the_bytes_the_timing_needs` (five
  instructions and the bytes each reads),
  `z80_q_latch_survives_state_round_trip` (`INC A` sets Q and `NOP` clears
  it, through a save and a load) and
  `z80_f_set_from_outside_keeps_the_q_latch`.

How the layout was found: with the table alone, the 8-bit games ran 0.06%
more x86-64 instructions (103 of 150 slower; Championship Lode Runner
+0.57%). x86-64's `run_frame` had kept each step's cycle count in a
callee-saved register, one more `mov` per Z80 instruction. Marking the
sound-write branch cold removed the move but left `Hw::access` and the PSG
write out of line there. Pacar, with 755 sound writes a frame, then ran
0.34% more host instructions (the 2026-12-15 audit kept that path inline
for Pacar). Forced inline, they brought the move back. Reading only the
bytes the time needs made `access` cheap enough: Pacar then ran 3.28% fewer.
With the table alone, `ZLoop::arrive`, which has its own copy of the CPU's
code, ran up to 3,800 more ARM64 instructions a frame in 11 of 111 Mega
Drive games, through code layout (at most +0.10%, in Robocop 3). With the Q
latch change it runs 1,500 fewer than before (Robocop 3), so the two changes
land together. With the clock in a local, a call on a held Z80 jumped to a
shared epilogue, one more instruction a call (263 a frame in barbarian,
bombx, crazycars, errorrush and asciiwar). The inlined test removes the call.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib z80`; `… --lib base_cycles` | 23 passed, 1 ignored; 4 passed. |
| Six changes to the new code, each run against the tests above: `base_cycles_of` reading the fourth byte first; the saved state writing a clear Q; a load ignoring the saved Q; F not kept before an instruction; Q inverted; `set_f` dropping Q | The tests fail on all six. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1` over 3000 frames; `STATE_EVERY=7` over 2000 frames | Identical in all six runs: 50 of 50 and 62 of 62 over 3000 frames, again with `HASH_STATE=1`, and over 2000 frames with `STATE_EVERY=7`. |
| RetroPal's 600-frame trace probe | 200 of 200 hashes match the reference. |
| `BASE=6ec4712 bash scripts/check-exact.sh <folder> 3000` on the 50 commercial Master System, 50 Game Gear, 50 SG-1000 and 65 homebrew Master System ROMs; again with `HASH_STATE=1`; `STATE_EVERY=7` over 2000 frames on the Game Gear and Master System sets | Identical in all ten runs: 50, 50, 50 and 65 of each set over 3000 frames, again with `HASH_STATE=1`, and 50 of 50 on both sets with `STATE_EVERY=7`. |
| `ARCH=host BASE=6ec4712 bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −0.48% (Sensible Soccer −1.19% to Williams Arcade's Greatest Hits −0.03%), homebrew mean −0.81% (bottled −2.05% to racer −0.07%). tgunii −1.34%, Robocop 3 −0.61%, Gunstar Heroes −0.52%, Sonic 2 −0.51%. |
| `ARCH=host BASE=6ec4712 bash scripts/arm-count.sh <rom> 3000 300` on the 150 Master System, Game Gear and SG-1000 ROMs | Every game faster, none slower: Game Gear mean −1.92% (Micro Machines 2 −7.74% to Battleship −0.23%), Master System mean −1.42% (Golden Axe Warrior −3.19% to R-Type −0.54%), SG-1000 mean −0.97% (Pacar −3.81% to The Castle −0.18%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `6ec4712`, on all 112 Mega Drive ROMs | Mean −1.16%. 111 games faster and one slower: Williams Arcade's Greatest Hits, +0.06% (1,523 instructions a frame; see the limitations). Commercial mean −0.95% (NFL 98 −1.96% to Ristar −0.05%), homebrew mean −1.32% (bottled −3.19% to asciiwar, bombx and pongram −0.10%). tgunii −2.31%, Earthworm Jim −1.81%, Gunstar Heroes −1.25%, Sonic 2 −0.79%, Robocop 3 −0.60%. Instruction counts, not device timings. |
| ARM64 the same way, against `6ec4712`, on 36 of the 150 Master System, Game Gear and SG-1000 ROMs, 12 of each: every fifth ROM of each set, and Pacar, Lode Runner, Micro Machines 2, After Burner and both Jurassic Park games | Every game faster, none slower: mean −3.20%; Game Gear mean −3.80% (Micro Machines 2 −7.97% to The Ottifants −2.75%), Master System mean −2.75% (Jurassic Park −4.80% to Aztec Adventure −1.56%), SG-1000 mean −3.06% (Pacar −5.25% to Super Tank −2.18%). Instruction counts, not device timings. |
| `size` of the ARM64 count program | Code 2,714,706 bytes at `6ec4712`, 2,705,970 with this change: the code that built the table is gone. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 262 default and 331 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here, and the Mega-CD's Z80 runs this same code; no build, export or option change. |

Remaining limitations:
- Williams Arcade's Greatest Hits runs 0.06% more ARM64 instructions a
  frame (1,523), though 0.03% fewer x86-64 instructions. Its sound driver
  waits in a loop that `ZLoop::arrive` checks on each of the 262 lines.
  `Z80::repeats` now works Q out of F and the F the last instruction found:
  4 more instructions a call. In `arrive`, LLVM keeps the NMI vector, stored
  to PC and MEMPTR as one word, 0x00660066, in a register across the
  check's loop: 6 instructions a call, 4 net of the cheaper Q update.
  `run_until`, which now holds the held-Z80 test, and `run_z80_to` together
  run 2.2 fewer a line. The fix is the first M14k speed candidate in the
  continuation point.
- The Mega Drive's `z80_time` and `z80_resume` still copy four bytes of the
  instruction before they look its time up.
- The 30-frame ARM64 window includes the table build that `6ec4712` ran
  once per process, about 529,000 instructions (17,600 a frame). It counts
  in the 8-bit games and in the Mega Drive games whose Z80 reaches the
  sound chips or the 68000's bus. Without it, over frames 3030 to 3059
  (from 30- and 60-frame windows), tgunii runs 1.99% fewer instructions a
  frame, not 2.31%, and Micro Machines 2 7.34% fewer, not 7.97%.

### 2026-12-17 · The Z80's wait loops skipped exactly (M14k)

Scope: a game-neutral cut in the Mega Drive's Z80 cost, with identical
output. The sound CPU spends most of its instructions waiting: for its
interrupt (`NOP; JP *-1`, HALT), for the 68000 to leave a command in Z80 RAM
(`LD A,(nn); OR A; JR Z,*-4`), for a YM2612 timer or BUSY flag (`BIT
0,(HL); JR Z,*-2`, `LD A,($4000); RRCA; JR NC,*-4`) or for a delay count to
run out (`DEC A; JR NZ,*-1`, `NOP; DJNZ *-1`). Within one `run_z80` call
nothing but the Z80 runs: the 68000 has run to the call's target before it,
so nothing else changes Z80 RAM or the interrupt line. A pass of a loop that
reads only Z80 RAM and an unchanging YM2612 status, leaves Z80 RAM as it
found it, does not touch R and leaves every register as it found it (but
R's count of opcode fetches) repeats in the same time, up to the call's
target or the first pass that would read a new status.

Changes:
- `src/cpu/z80.rs`: the `Z80Bus` trait reports where a pass can end
  (`jumped_back`: a taken `JR`, `DJNZ` or `JP` back, or a step spent halted)
  and the accesses to R (`refresh_access`: `LD A,R` and `LD R,A`). Both do
  nothing by default, so the Master System, Game Gear and SG-1000 bus runs
  the same code. `repeats` compares every register and latch but R's fetch
  count and the cycle count; `repeat_passes` advances R and the cycles over
  n passes; `delay_passes` runs at once the passes of a counted delay
  (`DJNZ` over up to five `NOP`s, `DEC r` with `JR NZ` or `JP NZ`) when no
  interrupt can come first.
- `src/genesis/z80_idle.rs` (new): at a jump back of less than 24 bytes,
  `ZLoop::arrive` runs a counted delay at once or checks the loop there. The
  check runs passes as `run_z80` would, but on a bus of its own (`PassBus`)
  that notes what each pass does. A read outside Z80 RAM other than the
  YM2612's, a write outside Z80 RAM, an access to R, a status read that
  differs from the pass's first, or more than eight changed Z80 RAM bytes
  rule the pass out. A pass may change up to eight bytes if it restores
  them, so a `CALL`, `PUSH` or `POP` in a loop does not rule it out. Once a
  pass repeats, the CPU advances over the later passes that fit before the
  call's target, and before the first that would read the YM2612 status
  change: when BUSY ends (`ym_busy`) or a timer next sets its flag
  (`Ym2612::samples_to_flag`). Heads where eight arrivals found no repeat
  are rejected, and every 64 frames checked again. At the head where a pass
  last repeated, an arrival checks nothing unless twice that pass's time is
  left in the call, room to check a pass and skip another. A pass longer
  than half a line never leaves that room, so such an arrival also counts
  against the head.
- `src/genesis/mod.rs`: `run_z80` tests one event word after each
  instruction (`z80_events`: a bus wait or a jump back) where it tested the
  bus-wait count, reads the interrupt line once a call, and calls `arrive`
  only after a jump back. The rejected heads sit in the Z80 RAM allocation
  (`ZRam`), which the bus already reaches, so `Hw` keeps the layout it had.
- `src/chips/ym2612.rs`: `samples_to_flag`. `refresh_freq` works out each
  slot's F-number and key code once, and its four rates one by one.
- `src/machine.rs`: `Machine::run` is `#[inline]`.
- Tests: `z80_wait_loops_fast_forward_exactly` runs 23 programs with and
  without the skip, from four starting clocks over 48 calls with the
  interrupt line raised in some, requires the same clock and save state
  after every call, and requires skips in exactly the 17 that can skip:
  five counted delays, three loops that wait on a register or Z80 RAM, a
  call in a loop, a pass that changes a byte and restores it, two waits for
  BUSY after a write, waits for timers A and B, two polls a pass that
  straddle a change, HALT, and a loop the interrupt routine runs in. It
  requires none in a loop whose length R picks, one that sets R, one that
  reads 68000 memory, one that writes the YM2612 each pass, or one that
  increments a register or a byte.
  `z80_wait_loop_passes_restore_at_most_eight_bytes` checks the limit on
  changed bytes, `polls_stop_before_the_status_changes` the last pass
  before a new status, and
  `z80_wait_loops_longer_than_half_a_line_are_set_aside` that the head of a
  126-T-state pass is rejected once a pass has repeated there.

How the layout was found: with each pass's notes kept on the bus every
instruction uses (a store for each changed Z80 RAM byte and each status
read), every Z80 instruction paid for them, and Columns and Earthworm Jim
ran 0.04% and 0.07% more ARM64 instructions than before. The check now runs
on its own bus, with its own copy of the CPU's code, so other instructions
only test the event word. LLVM then laid out `run_z80`'s loop with a `cbnz`
and a `b` where one `cbz` had closed it, 1.2 more ARM64 instructions per Z80
instruction; `std::hint::cold_path()` in the event branch keeps the test as
the loop's branch back. The audits then found three effects of code moving
between LLVM's codegen units, none in the new code: `Machine::run` was no
longer inlined into `retro_run` (21 more x86-64 instructions a frame in
every 8-bit game), `refresh_freq` became a rolled loop over the slots (537
more ARM64 instructions a frame in asciiwar), and the 256-byte table, in
`Hw` at first, moved `Hw::ram` beyond the reach of a paired load in
`Hw::idle_loop` (80 more in barbarian). The changes to
`src/machine.rs` and `refresh_freq`, and the table in `ZRam`, remove them.
Clearing the tables on the console's own frame count, with one test a frame,
removed the last 2 instructions a frame. The first full audit then found
starchaser 1.10% slower on ARM64 (1.01% on the host), and Golden Axe and
MegaGames 3in1 0.06% and 0.16%. Their sound drivers wait in passes of 125
T-states or more, longer than half a line, and starchaser's about 190
checks a frame each ran a pass on the check's bus with no room left to skip
another. With the rule for the head where a pass last repeated, starchaser
runs 0.24% fewer ARM64 instructions than before the change, Golden Axe
0.16% and MegaGames 3in1 0.14%.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib z80` | 20 passed, 1 ignored. |
| 24 changes to the new code, each run against the tests above: no note of an access to R, of a changed byte, of a write or of a read outside Z80 RAM, of a status read, or of a status that differs, or the notes ignored; changed bytes past the eighth not noted; restored bytes not compared; registers not compared; R's fetches or a pass's time one too many; one pass too many skipped; polls counted up to the change; a bus wait's time ignored; and in `refresh_freq`, a rate from the wrong register, `RR` without its low bit, the key code wrong for the increment or a rate, and channel 3's special F-numbers ignored; and at the head where a pass last repeated, no count against the head, one pass's time left where two are needed, or a whole line where half | The tests fail on all 24. Two more changes survive and are harmless: without the check's exit at an interrupt, the CPU takes it in the check, which matters only to the time of a stack access outside Z80 RAM; and without the delay inside a pass, it is checked as passes, only slower. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1` over 3000 frames; `STATE_EVERY=7` over 2000 frames | Identical in all six runs: 50 of 50 and 62 of 62 over 3000 frames, again with `HASH_STATE=1`, and over 2000 frames with `STATE_EVERY=7`. |
| RetroPal's 600-frame trace probe | 200 of 200 hashes match the reference. |
| `ARCH=host BASE=72abd1b bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Mean −2.43%, from −16.82% (Tecmo Super Bowl) to −0.00%; none slower. starchaser −0.69%, Golden Axe −0.52%. |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `72abd1b`, on all 112 Mega Drive ROMs | Mean −2.45%, from −19.32% (Tecmo Super Bowl) to −0.00%; none slower. ultimatetetris −14.67%, glassbreakermd −13.53%, racer −13.48%. |
| `ARCH=host BASE=72abd1b bash scripts/arm-count.sh <rom> 3000 300` on the 150 Master System, Game Gear and SG-1000 ROMs; ARM64 against `72abd1b` on six of them | Host: mean −0.06%, from −0.37% to −0.02%; none slower. ARM64: Action Fighter −0.06%, Jurassic Park −0.07%, Aerial Assault −0.08%, Ms. Pac-Man −0.07%, Bank Panic −0.07%, Lode Runner −0.06%. |
| `size` of the ARM64 count program | Code 2,689,770 bytes at `72abd1b`, 2,714,706 with this change: the check's own copy of the CPU's code. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 259 default and 328 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here, and the Mega-CD's Z80 runs this same loop; no build, export or option change. |

Remaining limitations:
- A loop whose pass takes more than half a line, 114 T-states, is set
  aside: no `run_z80` call leaves room to check one of its passes and skip
  another. The sound driver of Columns, Fatal Labyrinth, Doki Doki Penguin
  Land, Ultimate Qix and Paddle Fighter waits in a 396-T-state pass, about
  three quarters of its Z80 time, and reads R in each pass; starchaser's
  waits in a 125-T-state pass.
- Each `run_z80` call that reaches a loop runs a pass of it on the check's
  bus before it skips, even when the call before checked the same loop.
- Trace builds run every instruction.

### 2026-12-17 · A wait for a player frame lasts until the frame is published

Scope: a race in the threaded player, found when `bash scripts/check.sh`
failed on a loaded host.

Changes:
- `src/player.rs`: the emulation thread counts a frame (`frames`, which
  `smp_frame_count` reads) before the frame callback runs, and publishes the
  image after it. `Player::wait_frames`, which the tests use, returned once
  the count reached the frame, so `copy_frame` could still find the frame
  before it, or none: `concurrent_c_calls_share_one_player_and_start_once`
  failed 2 of 16 runs at `72abd1b` with `assertion failed: frame > 0`. The
  video state now also keeps the frames run by its latest update
  (`Video::ran`), set under its lock with the image, and `wait_frames`
  waits on that. `smp_frame_count` and the frame callback see the count as
  before.
- Test: `waiting_for_a_frame_lasts_until_it_is_published` waits for the
  frame whose callback is running, then requires `copy_frame` to return it.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --all-features --lib waiting_for_a_frame_lasts` | 6 of 6 runs pass; without the change to `src/player.rs`, 4 of 4 fail (`copy_frame` returns 0). |
| `cargo +stable test --locked --offline --all-features --lib concurrent_c_calls_share_one_player` | 24 of 24 runs pass, against 14 of 16 at `72abd1b`. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 324 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, device runs | **not run**: no C ABI, build, export or option change; the plugin copies a frame from the present callback, which runs after the frame is published. |

### 2026-12-17 · YM2612 vibrato increments cached, frequencies recomputed per channel (M14k)

Scope: a game-neutral cut in the YM2612's cost per sample, with identical
output. Two pieces of per-sample work repeated results that rarely change:
- Each channel with vibrato (PMS not 0) worked out its four phase increments
  with the LFO's offset again every sample (the operator's F-number, a table
  lookup, then DT and MUL), although a vibrato step lasts four LFO steps, 20
  samples or more.
- A write to the timer control register $27, or to any channel's F-number,
  DT/MUL or rate register, made the next sample work out all 24 operators'
  phase increments, key codes and envelope rates again. Sound drivers write
  $27 to acknowledge each timer overflow. In Earthworm Jim, whose driver
  does so about 155 times a frame, this took about a third of the YM2612's
  instructions once the vibrato increments were cached.

Changes (`src/chips/ym2612.rs`):
- `pm_incs` keeps each channel's increments with vibrato for the PMS and
  vibrato step in `pm_key`, and works them out again when either changes or
  the channel's registers do. Neither is saved: they follow from the
  registers.
- `freq_stale` marks channels rather than the whole chip. A write marks the
  channel it addresses; CH3's special F-numbers mark channel 3; a $27 write
  marks channel 3 only when it changes the CH3 mode bits, the only bits of
  $27 that frequencies follow.
- The two recomputations run out of line (`refresh_freq`, `refresh_pm`).
  The increments without vibrato are kept apart from the key codes (`incs`,
  `kcs`), and the operators' phases advance in a loop of their own after
  the six channels' outputs, as before but no longer inside the output loop.
- The test `cached_phase_increments_and_rates_follow_every_register_write`
  now also checks, after each of its 20,000 random writes (which include
  $27 and CH3's special F-numbers on both parts), the cached increments
  with vibrato and their key, the SSG-EG flag and each operator's phase
  step, the DAC's channel included.

How the layout was found: with both caches written inline in the sample
code, ARM64 counts fell on every game measured, but 13 of the first 18
homebrew games ran 0.47% to 0.83% more x86-64 instructions on the host
audit. Callgrind put all of it in `Ym2612::clock`, 25 instructions a sample
for each cache, which no game's work explained: barbarian uses neither
vibrato nor frequent writes. Per instruction, LLVM had merged the two ways
of loading a channel's increments by selecting addresses, and kept more
values on the stack. Out of line and with the separate arrays, barbarian's
sample code took 1.5% more instructions than before the change; with the
phase loop, 7.3% fewer. On ARM64 that layout took 0.4% to 0.7% fewer
instructions than the inline one.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib ym` | 14 passed. |
| Ten changes to the new code, each run against the test above: the wrong channel for part 1; the CH3 mode bit ignored; CH3's special F-numbers, the $90 registers or the $50 registers left unmarked; the vibrato key not cleared or the vibrato refresh never run; the DAC's channel advanced; a phase step one too large; the vibrato step masked to 4 bits | The test fails on all ten. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1` over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe | 200 of 200 hashes match. |
| `ARCH=host BASE=c32ed65 bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −5.58% (NFL 98 −27.46% to Virtua Racing −0.33%), homebrew mean −2.04% (astroperdido −17.74% to megamindtris −0.38%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `c32ed65`, on all 112 Mega Drive ROMs | Every game fewer, none more: commercial mean −5.30% (NFL 98 −26.30% to Virtua Racing −0.50%), homebrew mean −2.18% (astroperdido −16.45% to goldrush −0.63%). Earthworm Jim −19.45%, College Slam −17.79%, Streets of Rage 2 −9.50%, Sonic 2 −5.30%, Comix Zone −5.11%. Instruction counts, not device timings. |
| `size` of the ARM64 count program | Code 2,688,690 bytes at `c32ed65`, 2,689,770 with this change. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 323 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here, and the Mega-CD uses this same YM2612; no build, export or option change. |

Remaining limitation: a channel's write still makes the next sample work
out all four of its operators again, whichever register changed.

### 2026-12-16 · 68000 operand lookup inlined into MOVE, TST and LEA, and NOP without a call (M14k)

Scope: a game-neutral cut in the cost of the 68000 instructions games run
most, with identical output. The operand lookup, `ea`, was a call for every
instruction that takes an effective address, so the read or write that
followed decided the operand's kind (register, memory or immediate) again.
MOVE, TST and LEA are about a third of the instructions games run.

Changes (`src/cpu/m68000.rs`):
- `ea_inline` holds the lookup and is always inlined; `ea` calls it for the
  other instructions. MOVE (for both its operands), TST and LEA inline it,
  and `read_op`, which reads the operand, is always inlined too, so the
  operand's kind folds into the access that follows.
- `execute` runs NOP without a call, and LEA and TST each in a function of
  its own rather than in group 4's handler: inlined there, they made every
  other instruction of the group save more registers.

| Check | Observed result and remaining limitation |
| --- | --- |
| `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib m68000_vectors -- --ignored --nocapture` | 261,894 of 261,894 ordinary cases in state and cycles and 55,606 of 55,606 address-error cases. Optional local media. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1` over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe | 200 of 200 hashes match. |
| `ARCH=host BASE=2b8604f bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −2.24% (Grand Slam Tennis −4.63% to NFL 98 −0.17%), homebrew mean −2.41% (asciiwar −10.47% to tronow −0.11%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `2b8604f`, on all 112 Mega Drive ROMs | Every game fewer, none more: commercial mean −2.88% (Grand Slam Tennis −5.54% to NFL 98 −0.52%), homebrew mean −2.96% (asciiwar −11.09% to goplanes −0.23%). Road Rash II −5.13%, Castlevania −4.35%, Gunstar Heroes −4.03%, Sonic 2 −3.96%, Streets of Rage 2 −3.19%, Mickey Mania −3.13%, Phantasy Star IV −1.66%. Instruction counts, not device timings. |
| The same for two earlier versions, on the seven games above and asciiwar | With TST and LEA inlined into group 4's handler, asciiwar took 1.18% more instructions: 94% of what it runs is NOP (an opcode histogram), which went through that handler, whose prologue then saved three more registers. With them in functions of their own, asciiwar took 3.54% more through the tests ahead of NOP; NOP's own case turned that into the 11.09% fewer above. |
| `size` of the ARM64 count program | Code 2,668,546 bytes at `2b8604f`, 2,688,690 with this change. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 323 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here, and the Mega-CD's sub 68000 runs this same CPU code; no build, export or option change. |

Remaining limitation: the other instructions still call `ea`.

### 2026-12-15 · 68000 operand results returned in registers (M14k)

Scope: a game-neutral cut in the cost of every 68000 operand, with
identical output. Each bus access, operand and instruction step returns a
`Result` whose error carried the address error's details: the address,
read or write, the function code and the instruction flag. That made an
operand's result 16 bytes, which the ARM64 build returned through memory,
and every step passed the details up. `fetch` and `ea_time`, called from
most handlers, were also not always inlined.

Changes (`src/cpu/m68000.rs`):
- The error is now an empty `Fault`. `raise` stores the details in a new
  field, `M68000::fault`, where `address_error` reads them to stack the
  frame. An operand's result shrinks from 16 to 8 bytes and a step's from 8
  to 1, both returned in a register. The adjustments made on the way up (a
  PC-relative read's function code, a paired read's address, the exception
  flag, MOVEM's function code) now change the field. It is not saved: no
  state is saved between a fault and its stacking.
- `Op` keeps its register numbers as bytes.
- `fetch` and `ea_time` are always inlined.

| Check | Observed result and remaining limitation |
| --- | --- |
| `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib m68000_vectors -- --ignored --nocapture` | 261,894 of 261,894 ordinary cases in state and cycles and 55,606 of 55,606 address-error cases, each stacking the frame from the new field. Optional local media. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1` over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe | 200 of 200 hashes match. |
| `ARCH=host BASE=c00a6f4 bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −1.79% (Road Rash II −3.70% to Super League −0.32%), homebrew mean −1.96% (errorrush −4.36% to goplanes −0.30%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `c00a6f4`, on all 112 Mega Drive ROMs | Every game fewer, none more: commercial mean −2.42% (Fatal Labyrinth −5.49% to NFL 98 −0.51%), homebrew mean −2.43% (asciiwar −6.20% to downforce −0.30%). Gunstar Heroes −3.91%, Castlevania −3.53%, Road Rash II −3.39%, Streets of Rage 2 −2.94%, Sonic 2 −2.85%, Mickey Mania −2.55%, Phantasy Star IV −1.41%. Instruction counts, not device timings. |
| The same with only the two inline attributes | Castlevania, Sonic 2 and Road Rash II 0.19% to 0.27% fewer instructions: the compact result gives most of the gain. |
| `size` of the ARM64 count program | Code 2,671,534 bytes at `c00a6f4`, 2,668,546 with this change. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 323 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here, and the Mega-CD's sub 68000 runs this same CPU code; no build, export or option change. |

Remaining limitation: the operand lookup, `ea`, is still a call for every
instruction that takes an effective address.

### 2026-12-15 · Speed against GPGX measured again (M14k)

Scope: the cost of a frame against Genesis Plus GX after the wait-loop skip
and the YM2612, memory, renderer and scheduler entries above, on the games
of the earlier measurement (the 30% entry below). No code change.

| Check | Observed result and remaining limitation |
| --- | --- |
| `CPU_TIME=1 taskset -c 3 tests/core_bench <core> <rom> 3000`: Blastcore `c00a6f4` with XRGB8888 as in RetroPal, GPGX (`local-media/gpgx_ref.so`) with `FMT=rgb565`, its own format; five runs each, alternating, on an otherwise idle Linux x86-64 cloud host; medians | CPU milliseconds per frame with video, Blastcore against GPGX: Sonic 2 0.605 against 0.407 (1.49 times), Gunstar Heroes 0.704 against 0.391 (1.80), Streets of Rage 2 0.715 against 0.457 (1.56), Comix Zone 0.833 against 0.475 (1.75), Contra: Hard Corps 0.404 against 0.325 (1.24), Phantasy Star IV 0.413 against 0.316 (1.31); Master System Sonic 0.217 against 0.110 (1.97), Game Gear Sonic Chaos 0.256 against 0.120 (2.13), SG-1000 Bomb Jack 0.193 against 0.125 (1.54). |
| The same, three runs each alternating `d18e8a6`, `eb9ee6c` and `c00a6f4` | Medians: Gunstar Heroes 1.047, 0.827 and 0.670 ms; Sonic 2 1.081, 0.872 and 0.625 ms. CPU time follows the instruction counts of the entries above. Single runs vary by up to a quarter on this host (Gunstar Heroes at `c00a6f4`: 0.547 to 0.691 ms), so a one-run figure, like those of the 30% entry, can be off by as much. |

Remaining limitation: timings from one x86-64 host; ARM devices are
measured in T6. The 8-bit systems, which these speed-ups did not change,
now have the highest ratios, at about a third of a Mega Drive frame's cost.

### 2026-12-15 · 68000 instructions run back to back in the Mega Drive scheduler (M14k)

Scope: a game-neutral cut in the scheduler's cost per 68000 instruction,
with identical output. `Genesis::run_until` took every instruction through
one general step: the delayed and stale interrupt records, whether the next
step decodes an instruction, the bus refresh, and after the instruction the
refresh it may cover, the delayed-interrupt bookkeeping, a Z80 control
write, a mid-instruction interrupt, the stall and an SR write at the target.
On ARM64 that took about 125 instructions per 68000 instruction besides the
instruction itself (Castlevania: Bloodlines).

Changes (`src/genesis/mod.rs`):
- `run_plain` runs instructions back to back while no interrupt is held
  back or stale: the interrupt level, the decode test, the refresh at the
  fetch, the instruction, the refresh it covers and the time. An
  instruction that writes BUSREQ or RESET, has an interrupt raised inside a
  VDP write, stalls, or writes SR as the target passes is finished by
  `finish_step`; a held interrupt, an interrupt to take, a halt, a stop or a
  trace leaves the next step to the general path.
- `finish_step` is the general step's code after the CPU step, moved
  unchanged into a function both paths call. The general path now runs
  instructions through `M68000::step`, so the decoder is inlined only into
  the fast loop.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib` | 255 pass, among them the scheduler's delayed-interrupt, SR-write and wait-loop tests and `irq_signature`. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1`, which also hashes each frame's save state, over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=128ed5e bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −2.90% (Crack Down −5.71% to Super League −0.58%), homebrew mean −3.11% (asciiwar −12.84% to tronow −0.64%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `128ed5e` | Road Rash II −4.11%, Castlevania −3.43%, Gunstar Heroes −3.41%, Sonic 2 −3.05%, Streets of Rage 2 −2.94%, Mickey Mania −2.59%, Phantasy Star IV −1.05%. Instruction counts, not device timings. |
| The same ARM64 count on all 112 Mega Drive ROMs for the YM2612, memory, renderer and scheduler entries together, against the wait-loop skip (`222b68d`) | Every game faster, none slower: commercial mean −20.21% (Frogger −26.23% to Virtua Racing −9.88%), homebrew mean −20.97% (pingouinbleu −33.34% to mega-cheril-perils −14.71%). |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 323 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here; no build, export or option change. |

Remaining limitation: in Castlevania 7,894 of 7,907 instructions a frame now
stay in the fast loop, which with the opcode fetch and dispatch still costs
about 100 ARM64 instructions per 68000 instruction before its handler runs.
The Mega-CD's sub 68000 is unchanged.

### 2026-12-15 · Mega Drive line colours kept and whole cells drawn at once (M14k)

Scope: a game-neutral speed-up of the Mega Drive renderer with identical
output. On ARM64 the compositor and the plane renderer took 1.89 million
instructions a frame in Castlevania: Bloodlines (frames 3000 to 3029). The
compositor worked out the colours of all 64 CRAM entries on every line, 192
with shadow and highlight, and looked each pixel's colour up through a mask;
the plane renderer handled every cell as a possibly partial one, 52
instructions a cell.

Changes (`src/genesis/vdp.rs`):
- The CRAM colours of each palette block are kept with the CRAM contents,
  CRAM mask and number of blocks they came from, and worked out again only
  when the line finds one of them different, whichever way CRAM changed
  (port, DMA, state load or a test's direct write). The backdrop is read
  from them.
- Without shadow and highlight, each pixel's tag is worked out as a byte, 16
  pixels per vector instruction, widened into the 16-bit tags that the
  mid-line palette remap keeps, and turned into colours through a 256-entry
  table eight pixels at a time, with no mask.
- The plane and window loops draw every whole cell of an aligned run at
  once: one 8-byte store a cell, 30 instructions. The row is read and spread
  in big-endian order, and a flipped cell is byte-swapped after spreading
  instead of having its nibbles reversed first. Partial cells take the old
  path.
- The internal copy of the sprite table is a fixed-size array, and the link
  limit is read once a line.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib cell_tests` | `whole_cells_draw_what_cell_rows_draw`: every 7th name-table entry, each row, with and without double interlace, against `cell_row` and `put_cells`. `the_colour_cache_follows_cram_its_mask_and_shadow_highlight`: 400 random CRAM, mask, shadow/highlight and backdrop changes, each line's pixels and tags compared with a render from an empty cache. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1`, which also hashes each frame's save state, over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=eca9654 bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −11.19% (Williams Arcade's Greatest Hits −16.19% to Virtua Racing −5.06%), homebrew mean −12.16% (pingouinbleu −21.98% to mega-cheril-perils −5.09%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `eca9654` | Phantasy Star IV −14.32%, Castlevania −10.26% (the colour cache and table −4.27%, whole cells −3.97%, the big-endian spread −1.74%, the sprite table −0.65%), Streets of Rage 2 −9.99%, Road Rash II −9.93%, Sonic 2 −9.76%, Gunstar Heroes −9.59%, Mickey Mania −8.63%. Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 255 default and 323 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here; no build, export or option change. |

Remaining limitation: the shadow and highlight compositor, sprites and the
Master System renderer are unchanged.

### 2026-12-15 · Video and Z80 memory as fixed-size arrays (M14k)

Scope: a game-neutral speed-up with identical output. VRAM (64 KiB) and Z80
RAM (8 KiB) were vectors, so every index, though masked to the memory's
size, also had its bounds checked: the compiler cannot know a vector's
length. Both are now boxed arrays of their size (`Vdp::vram` in
`src/genesis/vdp.rs`, `Hw::zram` in `src/genesis/mod.rs`), where a masked
index needs no check, and the four bytes of a cell row are one load. Save
states keep their layout. Work RAM stays a vector: `Machine::memory` hands
it out as one, and `Machine::adopt` swaps it into a machine rebuilt for new
options so that frontends' pointers stay valid.

| Check | Observed result and remaining limitation |
| --- | --- |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `HASH_STATE=1`, which also hashes each frame's save state, over 3000 frames; `STATE_EVERY=7` over 2000 frames | 112 of 112 identical on every frame, 112 of 112 with every frame's state identical, 112 of 112 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=91afd9b bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −3.09% (Williams Arcade's Greatest Hits −4.55% to Rambo III −1.79%), homebrew mean −3.06% (pingouinbleu −4.78% to asciiwar −1.40%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `91afd9b` | Phantasy Star IV −3.52%, Castlevania −2.59% (VRAM −2.00%, Z80 RAM −0.60%), Streets of Rage 2 −2.52%, Sonic 2 −2.49%, Road Rash II −2.43%, Mickey Mania −2.30%, Gunstar Heroes −2.23%. Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 253 default and 321 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here; no build, export or option change. |

### 2026-12-15 · YM2612 synthesis with folded tables and one operator network per algorithm (M14k)

Scope: a game-neutral speed-up with identical output. After the 68000, the
YM2612 cost the most on ARM64: 1.64 million instructions a frame in
Castlevania: Bloodlines (frames 3000 to 3029), a fifth of the frame. Each
operator looked up the log-sine and exponential ROMs in several steps, chose its
inputs with a run-time match on the algorithm, and each envelope step worked
out its rate again from the registers. Method as in the entry below.

Changes (`src/chips/ym2612.rs`):
- The two ROMs are folded into one table each, built once: the log-sine of
  all 1,024 phases with the sign in bit 0, and the signed output of every
  total attenuation below 0xd00. An operator's output is an addition and two
  reads; attenuations from 0x340, which the ROMs turn into 0, fall past the
  second table's end. The YM2413 reads the same tables through `op_out`.
- One copy of the operator network for each of the eight algorithms (a
  const generic), chosen once per channel and sample.
- Each operator's four envelope rates are kept and worked out again with the
  phase increments when a frequency, block, detune, multiple, key-scale or
  rate register changes (writes to `$50` to `$8F` now also mark them). They
  are not saved: loading a state works them out again. An envelope step of 0
  leaves the level as it is.
- A channel whose four envelopes are all off is silent: its outputs and its
  next MEM value are 0, without running the network; its phases still
  advance. An envelope turns off only at attenuation 0x3ff, so a state load
  sets that level on operators whose envelope is off, which only a damaged
  state can contradict.

Silent channels are common: of the channel samples in 3,000 frames, 69% have
every envelope off in Road Rash II, 59% in Sonic & Knuckles and Paddle
Fighter, 57% in Streets of Rage 2, 38% in Columns, 13% in Alex Kidd in the
Enchanted Castle and 1.6% in Mickey Mania (a scratch build that counted
them, not committed). Two other tests did worse on ARM64. Working out all
four attenuations first and skipping the channel when each is at least
0x340 made Castlevania 1.17% slower and Road Rash II no faster. Testing each
operator's attenuation before its output made Castlevania 0.07% slower and
Road Rash II 0.99% faster; the envelope test kept costs Castlevania 0.02%
and saves Road Rash II 1.50%.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib ym2612` | 14 tests pass, three new: `folded_tables_give_the_rom_lookups` compares every phase with every attenuation either chip passes against the ROM lookups; `cached_phase_increments_and_rates_follow_every_register_write` compares the kept rates and increments with fresh ones after each of thousands of random writes; `an_envelope_loaded_off_is_silent` loads a state with an envelope off at 0x100. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs and the 50 commercial Master System ROMs; `STATE_EVERY=7` on the Mega Drive sets over 2000 frames; `HASH_STATE=1`, which also hashes each frame's save state, on the Mega Drive sets over 3000 frames | 162 of 162 identical on every frame; 112 of 112 with a state saved and loaded every 7 frames; 112 of 112 with every frame's state identical. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=222b68d bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −6.09% (Mickey Mouse - Minnie's Magical Adventure 2 −9.68% to Earthworm Jim −1.79%), homebrew mean −5.61% (pingouinbleu −9.85% to gravitypig −2.47%). |
| ARM64, frames 3000 to 3029 from the state `eb9ee6c` saves at frame 3000, against `222b68d` | Phantasy Star IV −8.66%, Castlevania −6.23%, Gunstar Heroes −5.48%, Sonic 2 −5.40%, Mickey Mania −5.27%, Streets of Rage 2 −5.18%, Road Rash II −4.96%. Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 253 default and 321 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here; no build, export or option change. |

Remaining limitation: a channel with any envelope on runs its whole network,
even when every operator is too quiet to be heard.

### 2026-12-15 · Wait loops fast-forwarded with identical output (M14k)

Scope: a game-neutral speed-up with identical output. Games that have
finished a frame's work spin in a short loop until the next frame, and the
68000 ran every pass of it. Method as in the entries below: host
instructions per frame over frames 3000 to 3299 and ARM64 instructions per
frame over frames 3000 to 3029, from a state saved at frame 3000, against
`eb9ee6c`; exactness with `scripts/check-exact.sh`.

Findings (a scratch build that logged every short loop and its passes, not
committed; callgrind's and qemu's per-instruction counts):
- Many games wait by polling, and nothing in the loop changes state: a work
  RAM flag that the VBlank handler changes (Phantasy Star IV `TST.B
  ($EF12).w; BNE.S`, 547 passes a frame; Columns, Alex Kidd, College Slam),
  the VDP status for VBlank (SGDK's `MOVE.W ($C00004).l,D0; BTST #3,D0;
  BEQ.S`, 3,007 passes a frame in `30yearsofnintendont`; Soleil) or the V
  counter (BasiEgaXorz's `CMP.B 8(A4),D1; BNE.S`, 4,851 passes a frame in
  `barbarian`).
- Others do work while they wait and cannot be skipped exactly: Castlevania:
  Bloodlines and David Robinson's Supreme Court step a random number
  generator, Comix Zone switches tasks. Gunstar Heroes calls a dispatcher
  (`JSR`) and Road Rash II compares the whole HV counter; neither is
  covered yet. Such games pay for the hook and gain nothing from the skip:
  a first version made 9 commercial and 13 homebrew games up to 0.75%
  slower on the host, and Grand Slam Tennis 0.39% slower on ARM64.
- Where that cost came from: a hook that took the cycles as an argument
  turned `self.cycles += 6` into a load, add and store; a larger loop record
  moved fields the scheduler uses on every instruction to another
  addressing form; disarming the loop on each `run_until` call cost three
  instructions per call (263 a frame). Copying the deferred Z80 write (an
  `Option<(bool, bool)>`) out of the bus after each step, which saved an
  instruction on x86-64, took two byte loads on ARM64 where the old code
  took one. Moving word-displacement
  branches out of line cost ARM64 about six instructions each (Castlevania
  runs 925 a frame). The homebrew games under 64 KiB had no fast page, so
  the check could not read their loops; the entry below fixed that.

Changes:
- `src/cpu/m68000.rs`: a taken Bcc or BRA back over at most 16 bytes calls
  the bus's new `loop_branch` hook. Bcc and BRA now run in a function that
  makes no call but the hook's and saves no registers: those with a byte
  displacement, and those with a word displacement that the bus reads
  inline through its new `read16_fast` (the Mega Drive's work RAM and plain
  ROM pages). BSR and the other word displacements moved to
  `op_branch_long`. The conformance test's bus answers `read16_fast` on
  every other case, so both paths run against the vectors.
- `src/genesis/idle.rs` (new), `src/genesis/mod.rs`: the Mega Drive bus
  checks the loop once and keeps the result with its code. It qualifies
  with at most four instructions before the branch (TST, CMP, CMPI, BTST,
  AND and ANDI to a data register, MOVE to a data register, NOP, branches
  out that are not taken), operands in registers, immediate data, work RAM,
  the VDP status or the HV counter, and code in work RAM or plain ROM. A
  pass over D0 to D7 and the flags marks the bits that may differ from pass
  to pass (the status's DMA, HBlank, sprite, VINT and FIFO bits and the H
  counter); a loop qualifies only if no branch depends on them and no pass
  reads them before writing them. Once a whole pass within one `run_until`
  call has left the registers and the status register as they were, outside
  those bits, the scheduler advances the clock, the bus refresh and the
  cycle count over the whole passes that end before the call's target, and
  runs the rest as usual. The last whole pass also runs as usual when it
  writes varying bits that its first instruction does not, or reads the
  status after its first instruction: a status read clears the DMA busy flag
  once a fill or copy has ended, so the last read before the target must
  happen. A review of the first version found that case
  (`wait_loops_leave_the_last_status_read_to_run`).
- Why the output cannot change: within one call, nothing but the 68000
  writes work RAM or changes its interrupt level (the Z80, the Mega-CD and
  the SVP catch up after the call; DMA writes video memory); the VBlank,
  interlace and PAL flags, the status's prefetch bits and the V counter
  change only between calls; a status read clears the sprite flags and the
  pending command word, which only drawing a line and a control port write
  set. Trace builds skip nothing.
- Speed details: the bus keeps a deferred BUSREQ or RESET write in one byte
  that starts at zero, so the scheduler builds the bus for each step with
  one store and tests the write with one load; the bus refresh time moved
  into the hardware record, where the scheduler and the skip both read it;
  the call's target and line name a `run_until` call, and the loop is
  disarmed between frames instead of on every call; loops found not to
  qualify are remembered for 64 frames; the loop record is boxed.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib wait_loops`, `passes_match_instruction_by_instruction` | Ten loop forms, five that skip and five that must not (HBlank, the VINT flag, the H counter, and two that read varying bits first), from 14 starts to 23 targets each with the skip on and off: the same registers, clocks, refresh and whole state. A fill DMA that ends within the call while the loop reads the status in its second instruction, 3 lengths from 3 starts to every 7th target. Three VBlank waits over 6 whole frames, the state compared each frame. `passes` against a pass-by-pass model in 20,000 random cases. Four injected bugs each fail a test: no spare pass, the HBlank bit taken as stable, no check for varying bits read first, and no spare pass for a late status read. |
| `SST_M68000=local-media/m68000-tests/v1 cargo test --release --lib m68000_vectors -- --ignored` | 261,894 of 261,894 in state and cycles and 55,606 of 55,606 address errors (Bcc 1,830 and 670, BSR 1,229 and 1,271), with the inline displacement read on every other case. |
| `BASE=eb9ee6c bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `STATE_EVERY=7` on both over 2000 frames; `HASH_STATE=1`, which also hashes each frame's save state, over 3000 frames with the YM2612 speed-up that follows applied on top | 112 of 112 identical on every frame; 112 of 112 with a state saved and loaded every 7 frames; 112 of 112 with every frame's state identical. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=eb9ee6c bash scripts/arm-count.sh <rom> 3000 300` on the 112 Mega Drive ROMs | Every game faster, none slower: commercial mean −15.00% (Williams Arcade's Greatest Hits −35.16%, Robocop 3 −31.61%, World Cup Italia 90 −30.35%, Soleil −29.31%, Phantasy Star IV −27.74%; least Wolverine −0.06%, David Robinson's Supreme Court −0.12%, Castlevania −0.18%), homebrew mean −18.90% (pingouinrose −44.73% to mega-cheril-perils −0.10%). |
| ARM64, frames 3000 to 3029, as `NDK=<r30> BASE=eb9ee6c bash scripts/arm-count.sh <rom> 3000 30` builds and counts them, from the state `eb9ee6c` saves at frame 3000, on the 112 Mega Drive ROMs | Every game faster, none slower: mean −18.50%; commercial mean −16.22% (Williams Arcade's Greatest Hits −38.37%, Robocop 3 −34.25%, World Cup Italia 90 −32.62%, Phantasy Star IV −32.49%; least Wolverine −0.15%, David Robinson's Supreme Court −0.17%, Castlevania −0.26%), homebrew mean −20.34% (pingouinrose −46.81% to genpoker −0.26%). Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 251 default and 319 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| Sega CD and Pico media, `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: there are no Sega CD or Pico images here; no build, export or option change. |

Remaining limitations: loops that call a subroutine, compare the whole HV
counter, load an address register at their head (`goldrush`,
`returntogenesis`) or have more than four instructions run as before. A
loop is skipped only within one `run_until` call, so its passes in the
first part of each call run in full. The Mega-CD's main 68000 runs its
code from the boot ROM, program RAM and word RAM, which the check does not
read, so its loops pay for the hook without a skip; the sub 68000 has no
hook. Neither is measured.

### 2026-12-15 · Small cartridges read through the fast path (M14k)

Scope: a game-neutral speed-up with identical output, found while auditing
a wait-loop speed-up on the homebrew set. The 68000's fast read path
(`Cart::fast_read16`, a table of 64 KiB pages that `Cart::refresh_fast`
rebuilds) served only pages that the ROM covers in full. A ROM under 64
KiB therefore had no fast page, and every instruction fetch and ROM read
took the full decode; so did the last page of a ROM whose size is not a
multiple of 64 KiB. The fast reads already check the ROM's end and leave
reads past it to the full decode, which returns $FFFF there.
`Cart::fast_page` (`src/genesis/cart.rs`) now accepts a page that the ROM
only partly covers. `Cart::check_fast` accepts a fast read that declines
only past the ROM's end, and the mapper test adds two such ROMs (24 KiB
and 96 KiB), their mirrors and the reads past their end.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib the_fast_read_table_follows_every_mapper`, debug and release | Passes; with the old rule the new case fails. Debug builds also compare every fast read with the full decode. |
| `BASE=636f925 bash scripts/check-exact.sh <folder> 3000` on the 62 homebrew and 50 commercial Mega Drive ROMs; `STATE_EVERY=7` on the homebrew set over 2000 frames | 112 of 112 identical on every frame; 62 of 62 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entries below) | 200 of 200 hashes match. |
| `ARCH=host BASE=636f925 bash scripts/arm-count.sh <rom> 3000 300` on the 29 homebrew ROMs whose size is not a multiple of 64 KiB (all 50 commercial ROMs are) | The five under 64 KiB: pongram (4 KiB) −15.80%, starchaser −12.37%, odeiocarros −11.62%, scorpionilluminati −9.89%, crazydriver −9.38%. Nine others faster by up to 0.68% (redqueenrampage), 15 unchanged to the instruction, none slower. |
| `NDK=<r30> BASE=636f925 bash scripts/arm-count.sh <rom> 3000 30` (ARM64, frames 3000 to 3029) | pongram −17.90%, starchaser −14.09%, odeiocarros −13.36%, crazydriver −11.72%, scorpionilluminati −11.61%, virtuaworm −0.01%. Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 247 default and 315 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: no build, export or option change. |

Remaining limitation: pages that a device decodes before the cartridge (the
Mega-CD's boot ROM, the SVP's DRAM) still take the full decode, as do the
Mega-CD's program and word RAM.

### 2026-12-15 · Fewer stores per 68000 instruction (M14k)

Scope: a game-neutral cut in the Mega Drive scheduler's cost per 68000
instruction, with identical output. `Genesis::run_until` wrote three rarely
set interrupt records back on every instruction: the held level
(`irq_hold.take()`), the stale level (cleared on every path that did not use
it) and the mid-instruction flag (`mem::take`). `5293ef1`
(`src/genesis/mod.rs`) tests each and writes it only when it is set.

| Check | Observed result and remaining limitation |
| --- | --- |
| `BASE=945c34d bash scripts/check-exact.sh <folder> 3000` on the 50 commercial and 62 homebrew Mega Drive ROMs; `STATE_EVERY=7` on the commercial set over 2000 frames | 112 of 112 identical on every frame; 50 of 50 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entry below) | 200 of 200 hashes match. |
| `ARCH=host BASE=945c34d bash scripts/arm-count.sh <rom> 3000 300` on the 50 commercial Mega Drive games | Every game faster: −0.58% to −1.53%, mean −0.99%. |
| `NDK=<r30> BASE=945c34d bash scripts/arm-count.sh <rom> 3000 30` (ARM64, frames 3000 to 3029) | Gunstar Heroes −1.07%, Sonic 2 −1.23%, Soleil −1.17%. Instruction counts, not device timings. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 247 default and 315 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: no build, export or option change. |

### 2026-12-15 · No game slower: every cartridge checked after the speed-ups (M14k)

Scope: check each of the 200 commercial cartridges below for a slowdown from
the speed-ups, and fix every slower game while keeping the gains. Method:
host instructions per frame over frames 3000 to 3299 (in play, under
`core_bench`'s controller script) from a state saved at frame 3000, for
`d18e8a6` (before the speed-ups) and `356b5d0`. `b892721` adds this
measurement as `ARCH=host BASE=<rev> bash scripts/arm-count.sh <rom> 3000
300`; the audit ran with an equivalent scratch harness on the same libretro
builds, whose counts the committed tool reproduces to 21 instructions per
frame (Soukoban 2,162,692 against 2,162,713).

Findings at `356b5d0` against `d18e8a6`:
- Mega Drive: all 50 faster, by 15.6% (Virtua Racing) to 28.3% (Williams
  Arcade's Greatest Hits).
- Master System, Game Gear, SG-1000: 143 of 150 faster (means −2.31%,
  −2.17% and −2.08%), but seven slower: SG-1000 Championship Lode Runner
  +0.93%, Soukoban +0.82%, The Castle +0.66%, Gulkave +0.49% and Sega Flipper
  +0.41%, Master System Gauntlet +0.35%, Game Gear Mortal Kombat II +0.29%.
- Cause, from callgrind's per-instruction costs (`--dump-instr=yes`): since
  `5ab034c`, `Sms::run_frame`'s Z80 loop ran 36 instead of 34 of its own
  instructions per Z80 instruction. The loop took the pending sound write
  (`audio_write.take()`) and kept it across the sound chips' catch-up, and
  with the larger band-limited step inlined there, the register allocator
  spilled the write's two bytes to the stack before the test, on every
  instruction (Soukoban: 13,881 instructions a frame, +27,500 host
  instructions). ARM64 counts of these games did not change with `5ab034c`
  (Soukoban 1,912,038 at `8fae1ed` and `356b5d0`); the fix lowers both.

Changes:
- `b892721` tooling (`scripts/arm-count.sh`, `tests/arm_count.c`,
  DIAGNOSTICS.md): `ARCH=host` counts the host's instructions under callgrind,
  inside the harness's new `arm_count_window`; runs for several ROMs may go in
  parallel.
- `9fb92ad` Master System, Game Gear and SG-1000 scheduler
  (`src/sms/mod.rs`): the loop only tests whether a write is pending, with no
  store on the usual path, and `Sms::sound_write` takes the write after the
  catch-up. A first version that moved the write path out of line also fixed
  the seven but made Pacar, with 755 sound writes a frame, 1.5% slower; this
  one keeps the path inline.

| Check | Observed result and remaining limitation |
| --- | --- |
| `BASE=356b5d0 bash scripts/check-exact.sh <folder> 3000` on the commercial Master System, Game Gear and SG-1000 sets and the 65 homebrew Master System ROMs; `STATE_EVERY=7` on the Game Gear set over 2000 frames | 215 of 215 identical on every frame (picture, audio, `SAVE_RAM`, `SYSTEM_RAM`, `VIDEO_RAM`); 50 of 50 with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (as in the entry below) | 200 of 200 hashes match. |
| Host instructions per frame of all 150 8-bit games, frames 3000 to 3299 | Every game faster than at both revisions. Against `356b5d0`: Master System −0.46% to −1.44% (mean −0.94%), Game Gear −0.90% to −2.73% (mean −1.17%), SG-1000 −0.67% to −3.22% (mean −1.57%); against `d18e8a6` the means are −3.23%, −3.32% and −3.62%. The seven, against `d18e8a6`: Lode Runner −2.31%, Soukoban −2.37%, The Castle −2.28%, Gulkave −2.38%, Sega Flipper −2.19%, Gauntlet −0.34%, Mortal Kombat II −2.36%; Pacar −2.01%. |
| `NDK=<r30> BASE=356b5d0 bash scripts/arm-count.sh <rom> 3000 30` (ARM64, frames 3000 to 3029) | Pacar −0.29%, Soukoban −1.42%, Bomb Jack −0.47%, Master System Sonic −0.44%, Gauntlet −0.31%, Game Gear Mortal Kombat II −1.38%, Sonic Chaos −0.45%. Instruction counts, not device timings. |
| `bash scripts/check.sh` at `9fb92ad` | Baseline passed: formatting, Clippy (all targets and features), 247 default and 315 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: no build, export or option change. |

### 2026-12-15 · Mega Drive frame cost down 30% with identical output (M14k)

Scope: full speed on RetroPal's low-end phones and TV boxes, with changes
that hold for every game and stay interpreters (the App Store allows no JIT,
and Google Play's 16 KB page rule already holds for the shipped libraries).
Test set: the 200 commercial cartridges RetroPal keeps for Blastcore in its
private `test-media/Blastcore` (50 each of Mega Drive, Master System, Game
Gear and SG-1000). Host: Linux x86-64 with 4 CPUs, Rust 1.100.1. No C ABI,
build, export, core option or save-state format changed.

Baseline against GPGX `51348f6` (`bash scripts/sweep-gpgx.sh <folder> 10000
<tag>`, 10,000 frames under `core_diff`'s controller script, at `d18e8a6`;
identical means every frame matched):

| System (50 ROMs each) | Identical | Video | Audio | RAM | `gpgx-parity` build: identical, video, audio, RAM |
| --- | --- | --- | --- | --- | --- |
| Mega Drive | 23 | 44 | 25 | 40 | 49, 50, 49, 50 |
| Master System | 19 | 24 | 20 | 21 | 43, 50, 43, 50 |
| Game Gear | 29 | 32 | 33 | 29 | 50, 50, 50, 50 |
| SG-1000 | 18 | 20 | 20 | 19 | 49, 50, 49, 50 |

A `gpgx-parity` build reproduces GPGX's known deviations, so every one of the
200 games matches GPGX in video and memory on all 10,000 frames, and every
difference of the normal build in those two outputs comes from the documented
deliberate differences. Nine games still differ in audio alone: Master System
`After Burner` (`a=22@1312`), `Aztec Adventure` (`a=214@81`), `Captain Silver`
(`a=3@1183`), `Galactic Protector` (`a=6@3721`), `Megumi Rescue` (`a=29@282`),
`Shinobi` (`a=5@790`) and `SpellCaster` (`a=2@4287`), SG-1000 `Q-bert`
(`a=845@418`, item 4 below) and Mega Drive `David Robinson's Supreme Court`
(`a=1@6043`). No ROM failed or timed out.

Changes, each its own commit:
- `3e5a599` Mega Drive bus (`src/genesis/{cart,mod,svp}.rs`): the 68000's
  reads and writes of work RAM, and its reads of cartridge pages that hold
  plain ROM through a linear mapping, skip the full address decode. The
  cartridge keeps each 64 KiB page's ROM offset, rebuilt when a mapper
  register, the SRAM switch, a reset or a state load changes the mapping;
  pages that a board, SRAM, the SVP or a Mega-CD decodes first stay on the
  full path. Debug builds compare every fast read with the full decode, and
  `the_fast_read_table_follows_every_mapper` walks the table through the
  mappers and boards.
- `4ba7ac0` YM2612 (`src/chips/ym2612.rs`): a channel borrows its state
  instead of copying it, works out its tremolo once, and writes its feedback,
  memory and phases once; the SSG-EG pass runs only while an operator has
  SSG-EG on.
- `53ae4c7` Mega Drive scheduler (`src/cpu/m68000.rs`, `src/genesis/mod.rs`):
  once the scheduler has found that the next step is an instruction, it runs
  it through `M68000::step_instruction` instead of testing for a halt, a
  trace, an interrupt and a stop again, skips the idle test, and works out
  the line's base time once per run.
- `d8cb8b8` Mega Drive Z80 (`src/genesis/mod.rs`): its reads and writes of its
  own RAM take an inline fast path (trace builds keep the full write path for
  its watch hook); the Z80 loop tests BUSREQ and RESET once per run, since only
  the 68000 changes them; a YM2612 status read works out its time once; the
  68000 scheduler stores an interrupt's E-clock reference only on the steps
  that can acknowledge one.
- `8fae1ed` CPU cores (`src/cpu/{m68000,z80}.rs`): the 68000 decoder is
  inlined into the scheduler's instruction step, with an out-of-line copy for
  `step`, and the Z80's `exec` and `exec_main` into its `step`; called once per
  instruction, they saved and restored most registers each time.
- `5ab034c` PSG band-limited steps (`src/chips/blip.rs`): `Blip::set` adds
  its 32 taps in two contiguous runs instead of through a wrapped index, which
  the compiler vectorizes (NEON on ARM), and works out one tap for both sides
  when the left and right deltas are equal (every mono PSG step, and a Game
  Gear step heard on both sides).
- `a681b84` tooling: `scripts/arm-count.sh` counts the ARM instructions of a
  window of frames under qemu-user, for the Android ABIs as RetroPal builds
  them (DIAGNOSTICS.md, "Counting ARM instructions").

| Check | Observed result and remaining limitation |
| --- | --- |
| `BASE=d18e8a6 bash scripts/check-exact.sh <folder> 3000` after each commit, on the 50 commercial and 62 homebrew Mega Drive ROMs; after `8fae1ed` and `5ab034c` also on the commercial Master System, Game Gear and SG-1000 sets and the 65 homebrew Master System ROMs | Identical on every frame (picture, audio, `SAVE_RAM`, `SYSTEM_RAM`, `VIDEO_RAM`) each time: 112 of 112, and 327 of 327 after `8fae1ed` and after `5ab034c`. |
| `STATE_EVERY=7 BASE=d18e8a6 bash scripts/check-exact.sh <folder> 2000` on the commercial Mega Drive set after `3e5a599`, `53ae4c7`, `d8cb8b8` and `8fae1ed`, and on the Game Gear set after `5ab034c` | 50 of 50 identical each time, with a state saved and loaded every 7 frames. |
| RetroPal's 600-frame trace probe (`scripts/probe_blastcore.py`'s method: `core_hash`, `CONTROLS=auto SEED=1 STATE_EVERY=300`, the 200 ROMs) against `docs/measurements/blastcore-600-frame-traces.txt` | 200 of 200 hashes match after each commit. |
| Host instructions per frame (`valgrind --tool=callgrind --toggle-collect=retro_run tests/core_bench`, 200 frames, RGB565 output, which costs about 3.6% of a frame that RetroPal does not pay because it takes XRGB8888) | Sonic 2: `d18e8a6` 11.45 M → `3e5a599` 10.11 M → `4ba7ac0` 9.50 M → `53ae4c7` 9.09 M → `d8cb8b8` 8.44 M → `8fae1ed` **8.01 M** (−30%). `8fae1ed` alone: Master System Sonic −1.2%, Game Gear Sonic Chaos −1.9%, SG-1000 Bomb Jack −3.6%. The library grew 17 KB. `5ab034c` alone: Sonic Chaos −6.0%, Master System Sonic +0.2%, Bomb Jack +0.35% (x86 runs the scalar loop well; the change is for ARM, next row). |
| ARM instructions per frame of `5ab034c` against `8fae1ed` (`NDK=<r30> BASE=8fae1ed bash scripts/arm-count.sh <rom> <warm> <frames>`, and `ARCH=a32`) | ARM64, frames 3000 to 3029 in play: Sonic 2 9.45 M → **9.35 M** (−1.1%), Master System Sonic 2.59 M → **2.55 M** (−1.3%), Sonic Chaos 2.72 M → **2.68 M** (−1.6%), Bomb Jack 2.40 M → **2.37 M** (−1.0%). Sonic Chaos's title music (frames 300 to 359): 5.35 M → **3.88 M** (−27%); 32-bit ARM, frames 300 to 319: 6.70 M → **6.05 M** (−9.8%, without NEON, see below). On x86, CPU time over 3000 frames did not move beyond noise (0.245 to 0.262 ms per frame for either build). Instruction counts, not device timings. |
| `CPU_TIME=1 tests/core_bench <core> <rom> 3000` (Blastcore with XRGB8888 as in RetroPal, GPGX with `FMT=rgb565`, its own format), one run each on an idle host | CPU milliseconds per frame with video, `d18e8a6` → `8fae1ed` (GPGX): Sonic 2 1.077 → **0.842** (0.398); Gunstar Heroes 1.045 → **0.790** (0.393); Streets of Rage 2 1.234 → **0.937** (0.477); Comix Zone 1.198 → **0.966** (0.442); Contra: Hard Corps 0.907 → **0.734** (0.327); Phantasy Star IV 0.907 → **0.772** (0.322); Master System Sonic 0.216 → **0.203** (0.112); Game Gear Sonic Chaos 0.256 → **0.251** (0.127); SG-1000 Bomb Jack 0.210 → **0.195** (0.129). A Mega Drive frame now costs 2.0 to 2.4 times GPGX's on this host (2.3 to 2.8 before) and an 8-bit frame 1.5 to 2.0 times. Timings from one x86-64 host; ARM devices are measured in T6. |
| `cargo +stable test --locked --offline --all-features --lib` and Clippy with all features and with none after each commit; the Slice A commit also on its own | 315 passed (314 before the new mapper test); Clippy clean. |
| RetroPal's 600-frame probe at `5ab034c` | 200 of 200 hashes match. |
| `bash scripts/check.sh` at `8fae1ed`, and again at `a681b84` | Baseline passed both times: formatting, Clippy (all targets and features), 247 default and 315 all-feature library tests, the release build, both CLI signatures, 28 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, device runs | **not run**: no build, export or option change; RetroPal's libraries are rebuilt when it moves its pin. |

Findings for later slices:
- RetroPal's frontend accepts any pixel format the core asks for, so Blastcore
  hands it XRGB8888 without converting it; `core_bench` with `FMT=rgb565`
  includes a conversion RetroPal does not pay.
- Rust's `armv7-linux-androideabi` target is VFPv3-D16 without NEON, unlike
  the NDK's armeabi-v7a default since r21, so the 32-bit ARM library (the
  lowest-end TV boxes) has no vector code: 152 vector instructions against
  about 1,500 when built with NEON. `-C target-feature=+neon` is being phased
  out for that target (Rust 1.100 warns it will become an error); Rust's
  `thumbv7neon-linux-androideabi` target is the supported route, but every
  build environment, RetroPal's included, would need it installed. RetroPal's
  minimum is Android 7.0 (API 24), and the NDK documents NEON on every device
  that shipped with API 21 or later.
- In Sonic Chaos (Game Gear) 30% of a frame was the PSG's band-limited steps
  (`Blip::set`): with a tone near the top of its range, the output changes
  several times per sample. `5ab034c` vectorizes them; on ARM64 that title
  music now costs 27% fewer instructions.

### 2026-12-14 · RetroPal ships Android libraries of `0198c3c`

RetroPal's `0f1d397` replaces its three Blastcore Android libraries
(armeabi-v7a, arm64-v8a and x86_64), which were still the `4ca94e6` build after
the pin moved (next entry), with libraries built from the pinned `0198c3c`. It
also updates the RetroPal test that reads the shipped library and the Blastcore
section of RetroPal's `docs/IMPLEMENTATION_PROGRESS.md`. Host: Linux x86-64 with
4 CPUs, Rust 1.100.1, Android NDK r30 (`30.0.16248370`, from Google's
repository with its SHA-1 checked) and Flutter 3.50.1.

- **Build:** RetroPal's own script built the libraries. `core_builder.py`, its usual entry point, first checks the Obelisk submodule, which this session leaves uninitialized, so the script ran directly with `--pinned`. It passed the licence audit and verified each library's exports, build ID, 16 KB alignment, stripping and dependencies. Each library embeds `bin|md|gen|smd|sms|gg|sg|sc|cue|iso|m3u` and `0198c3c`, and the arm64-v8a library exports the same 25 symbols as the `4ca94e6` build. The `libc++_shared.so` copies and the notices the script rewrites came out identical to RetroPal's committed files.
- **Extension test:** RetroPal's `test/core_extensions_against_binaries_test.dart` expects the new string and lists `m3u` among Blastcore's documented gaps, because RetroPal does not import Sega CD.
- **Through RetroPal's frontend:** a scratch harness, not committed to either repository, compiles RetroPal's `native/` sources the way `native/test` does. It drives a Linux build of `0198c3c` through `yage_core_set_core`, `yage_core_load_rom`, `yage_core_run_frame` and RetroPal's state files. Each ROM runs 900 frames with Start and A presses and must produce sound and, in one of the frames sampled every 30, more than one colour. It then saves a state, runs 120 frames, loads the state and runs them again, and both runs must give the same pictures and audio.

Limitations: RetroPal builds its iOS frameworks from the pin when the app is
packaged on macOS, which this Linux host cannot do. No device, emulator or
simulator ran the new libraries. RetroPal's frontend still acknowledges
environment call 65 without applying it, so it buffers each cartridge as before.
The Yage loader changes of 2026-12-12 that apply it are not in RetroPal's `main`.

| Check | Observed result |
| --- | --- |
| RetroPal: `CORE_FILTER=blastcore ANDROID_NDK_HOME=<NDK r30> bash scripts/build_libretro_cores.sh --pinned` | Built all three ABIs from `0198c3c`; licence audit and verification passed. Build IDs: armeabi-v7a `df0983ea…`, arm64-v8a `02c07c54…`, x86_64 `4a164824…`. Notices: 414 for 21 cores, unchanged. |
| The three libraries searched for their strings; `llvm-nm -D --defined-only` on arm64-v8a against the `4ca94e6` build | The new extension string and `0198c3c` present and the old string absent in each; the same 25 exports. |
| RetroPal: `flutter analyze` and `flutter test` on Flutter 3.50.1, analytics suppressed | No issues; 1,229 tests passed, 2 skipped. |
| RetroPal: `python3 -m unittest discover -s scripts`, with the arm64-v8a libraries fetched from Git LFS | 151 tests passed, 9 skipped. The 8 errors that LFS pointer files cause are gone. |
| RetroPal: `python3 scripts/native_notices.py android --check`, `dart run tool/check_core_catalog.dart`, `scripts/libretro_manifest.py --validate` and `--check-buildable`, `ctest --test-dir build/native-test` | Notices current, 21 Android cores in the catalog, manifest valid and pinned, 15 of 15 native tests passed. |
| Scratch frontend harness over the 127 homebrew ROMs (62 Mega Drive, 65 Master System) | All 127 passed, with 127 load and unload cycles in one process. Digger Chan shows one colour at frame 900 and ten in earlier samples, the same with `a824acc`. |
| The same harness built with `-fsanitize=address` and run with `ASAN_OPTIONS=detect_leaks=1:halt_on_error=1` | All 127 passed with no error or leak reported. The frontend is instrumented; the core's heap goes through the tracked `malloc`. |
| A fresh clone of RetroPal's `main`, then `git lfs pull` of the three libraries | Each library's SHA-256 matches the build. |
| RetroPal's iOS build, `core_builder.py validate`, device, emulator or simulator runs | **not run**: no Xcode on Linux, and `core_builder.py` stops at the uninitialized Obelisk submodule. |

### 2026-12-14 · RetroPal pins `0198c3c`

RetroPal's `main` pins Blastcore `0198c3c` since `911704f`, up from `a824acc`,
moved with RetroPal's own `libretro_manifest.py --update`. Host: Linux x86-64
with 4 CPUs, Rust 1.100.1.

- **Extensions:** the core now advertises `m3u`, and RetroPal's iOS build (`build_ios_native.py`) requires the manifest's `expected_extensions` string, NUL-terminated, in the framework. A release build of `0198c3c` contains `bin|md|gen|smd|sms|gg|sg|sc|cue|iso|m3u` and no longer the old string, so the manifest entry gained `m3u` with the pin. RetroPal's `test/core_extensions_against_binaries_test.dart` reads the shipped Android library, still the `4ca94e6` build, so it keeps the old string until that library is rebuilt.
- **RetroPal's frontend:** it answers `GET_INPUT_BITMASKS` and builds each port's joypad mask in libretro bit order (`native/yage_input.c`), and it stores the disk control interface (environment calls 13, 57 and 58). It still acknowledges environment call 65 without applying it and does not answer 66; the core needs neither for cartridges. The Yage loader changes of 2026-12-12 (below) are not in RetroPal's `main`.
- **Notices and documentation:** the Android notices were regenerated with `native_notices.py`'s functions on a clean `0198c3c` checkout and Rust 1.100.1. Only Blastcore's revision and source link changed; the NDK's libc++ notice was carried over. RetroPal's `docs/IMPLEMENTATION_PROGRESS.md` ("Blastcore pin · 14 December 2026") lists what the pin changes there.

Limitation: RetroPal's committed Android libraries are still the `4ca94e6` build.
There is no Android NDK, Xcode or Flutter here to rebuild them or the iOS
frameworks, or to run RetroPal's Dart tests. (Later the same day, RetroPal's
`0f1d397` shipped the Android libraries and ran its Dart tests; see the entry above.)

| Check | Observed result |
| --- | --- |
| `BASE=a824acc bash scripts/check-exact.sh local-media/roms 10000` at `0198c3c` | 125 of 127 identical in video and memory: 16 identical throughout and 109 different only in audio. `pingouinbleu` (`video@1190 memory@1181`) and `returntogenesis` (`video@5424 memory@5415`) differ from their address-error crash. |
| A release libretro build of `0198c3c` (`cargo +stable build --release --features libretro --lib`), searched for the extension strings | Contains `bin\|md\|gen\|smd\|sms\|gg\|sg\|sc\|cue\|iso\|m3u` followed by NUL; the old string followed by NUL is absent. |
| RetroPal at `911704f`: `python3 scripts/libretro_manifest.py --validate` and `--check-buildable`, `python3 -m unittest scripts/test_libretro_manifest.py`, `python3 scripts/license_audit.py --core blastcore --tree <0198c3c checkout>`, `python3 -m unittest discover -s scripts` | Manifest valid and pinned, 27 manifest tests passed, licence audit passed. The script suite ran 151 tests with 8 errors, all in tests that read other cores' Android libraries (Git LFS pointers here), the same 8 as before the change. Before the pin was committed, four `test_build_ios_native` tests also failed; they require a pin bump to be committed before packaging. |
| CI `baseline` workflow on `0198c3c` | Passed: `check`, `flutter` and `mobile` on `ubuntu-latest` and `macos-latest`. |
| RetroPal's Android and iOS core builds, `native_notices.py android --check`, `core_builder.py validate`, `flutter test`, device runs | **not run**: no Android NDK, Xcode or Flutter here. `core_builder.py validate` stops at the uninitialized Obelisk submodule, which this session leaves uninitialized. |

### 2026-12-12 · Native Yage integration and core unload (M14k, M14l)

- The local Yage checkout at `04f1fe5` now applies Libretro extension overrides and answers extended game info during load. The old frontend acknowledged a path-only request while buffering the file. The loader contract test reproduced that failure before the fix. Blastcore requests paths for CUE, ISO and M3U and explicitly requests temporary input buffers for cartridges. The frontend can release its copy after load. `cargo +stable test --locked --offline --features libretro --lib region_and_timing_options_rebuild` passed with the input overwritten and freed before reset and region changes.
- Release host build in Yage used `cmake -S native -B build/linux-host -DCMAKE_BUILD_TYPE=Release` and `cmake --build build/linux-host -j4`. Set `YAGE_BLASTCORE_LIBRARY` and `YAGE_BLASTCORE_ROM` as CMake paths for its `native/test` project. `ctest --test-dir build/native-test --output-on-failure` passed all 21 registered checks including the optional game test. Running `test_blastcore LIBRARY ROM` across 62 Mega Drive and 65 Master System homebrew games matched the prior build on video, audio and work RAM over 90 frames after 239 idle frames. The same digests matched after rewind and file restore. The extra frontend buffer fell from 3,479–4,063,232 bytes per title to zero after loading. The initial input changed video or RAM for 119 games. Later probes covered all eight others, including Digger Chan with `509 2` as the idle-frame count and Yage key mask.
- LeakSanitizer initially reported 199,498 bytes after Cave Story and 2,890 after Blockquest when the frontend unloaded the library. The 68000 now caches timing trials per opcode in static atomic entries. Z80 timing uses an inline array and a four-byte trial bus. VDP shadow/highlight and YM2612 phase modulation tables are read-only library data. The version string lives in the library and legacy option strings belong to the core until deinit. This increased the unstripped Linux library by 104,664 bytes. With `ASAN_OPTIONS=detect_leaks=1:halt_on_error=1` both native tests passed, including a run for each title. A separate instrumented loader exercised 48 load, run and unload cycles with no reported leaks. This checks allocator activity through the host, not full Rust sanitizer instrumentation.
- `cargo +stable test --locked --offline --features libretro --lib -- cached_base_cycles phase_modulation_matches core_options_are_declared region_and_timing_options_rebuild` passed all four, covering every 68000 opcode and all 32,768 phase modulation entries. `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib m68000_vectors -- --ignored --nocapture` passed 261,894 regular and 55,606 address-error vectors. `ZEX=local-media/z80emu/testfiles/zexall.com cargo +stable test --locked --offline --release --lib z80_zex -- --ignored --nocapture` passed all 67 groups. `bash scripts/check-tones.sh` measured a maximum difference of 0.17 dB and `bash scripts/check-gpgx-cheats.sh` matched 140,256 codes.
- `BLASTCORE_REQUIRE_RCHEEVOS=1 BLASTCORE_REQUIRE_IPV6=1 bash scripts/check.sh` passed 246 default and 314 all-feature library tests (overlapping, two and three ignored respectively), both CLI checks, 28 libretro tests, 25 exports, five offline achievement maps and a mock unlock. `tests/core_hash.c` matched the previous performance build over all 76,200 public frame records and five 720-frame comparisons with state hashing, filters, controller masks, rewind and skipped video. `bash scripts/check-retroarch.sh` passed all eight paths with null audio. `bash scripts/check-mobile.sh` passed host packaging.
- On Linux, `taskset -c 3 build/linux-host/switch PRIOR CURRENT CAVE_STORY BLOCKQUEST` measured process CPU from opening a session through its first frame over 12 trials per game per build. Median cost fell from 8.33 to 5.49 ms for Cave Story and rose from 0.91 to 0.97 ms for Blockquest. With `FMT=rgb565 CPU_TIME=1 PAIR=SECOND taskset -c 3 target/quality/paired FIRST ROM 1200` using `tests/core_bench.c` in both orders, the mean per-frame change ranged from −4.98% for Silver Valley to +1.43% for Blockquest. Order affected the measurements. The switch harness and raw timings are in the local verification bundle. No overall speed advantage established.
- **Not run** here were the Flutter UI, Android and iOS builds, mobile devices, commercial games, real Sega CD media, listening tests and live achievements. The mobile SDKs, Flutter, media and devices were unavailable. Yage still excludes Sega CD at import. Its manifest and packaged mobile cores are unchanged.

### 2026-12-12 · Rendering, controls, rollback and state copies (M8u, M14j, M14k)

- Mega Drive tiles now unpack eight pixels together, including clipped edge tiles. The normal path resolves priorities before colour lookup. Shadow and highlight keep their tables. The CPU checks variable refresh timing only when the instruction can reach the next refresh. `cargo +stable test --locked --offline --lib genesis::` passed 91 tests, including all 2,097,152 normal sprite and plane combinations and a scalar comparison across every clipping interval.
- Two new Mode 4 tests initially failed. A lone magnified sprite was too narrow on the original SMS VDP, and sprite table order could delay the collision flag. SMS1 and Mark III now magnify the first four active slots horizontally. Later VDPs magnify all slots. The earliest overlapping pixel on the line determines the status clock, including when skipping a frame. Priority and sprite coverage share the line buffer. Even a hidden sprite can collide. `cargo +stable test --locked --offline --lib sms::` passed 55 tests. Adding `--features gpgx-parity` and filtering on `sms::vdp::` passed seven with the reference rules. Physical VDP checks **not run**.
- Libretro queries a joypad mask when the frontend supports it and falls back to per-button reads. Two standard pads take two mask reads per frame. Disconnected Master System pads no longer send input or Pause. Tests cover the two paths, tap routing, bit 15, unplug and reconnect. `SAMPLE=160 JOBS=3 FRAMES=600 TAG=quality bash scripts/check-controls.sh local-media/roms/md local-media/roms/sms` reported 118 equal first input effects, seven with no effect in either core and two other results. Extending those nine to 3,000 frames gave 125/127 equal first changes to video or work RAM overall. `bocksbirthday2003.sms` responded on 485 vs 425 and `io.sms` on 240 vs 2,400. RAM first diverged on 209 and 1 respectively, before the first press. See the [Z80 and mirroring differences](docs/DIAGNOSTICS.md#deliberate-differences-from-gpgx-51348f6). This check does not measure end-to-end input latency.
- The player and rollback replay skip drawing unpublished frames. Audio and sprite processing continue. The player, libretro and rollback now reuse audio and snapshot storage. `cargo +stable test --locked --offline --features player --lib unpublished_frames` and the same command with `replay_reuses_history` each passed. Tests compare resumed pixels, state, replay audio and history buffer addresses against uninterrupted play.
- State readers borrow RAM until every field validates. Loading preserves the output allocation, memory exposed to frontends and existing save formats. Two buffer identity tests failed before this change. `cargo +stable test --locked --offline --lib -- genesis_state_round_trip_is_deterministic master_system_pad_pause_and_state borrowed_blocks` passed all three after it, including rejection of truncated input. A glibc allocation counter on the authored Genesis and SMS smoke fixtures measured 1,980 allocation calls down to zero over 180 warm drawn frames on each, with the same counts for skipped frames. Over 500 warm saves the counts fell from 4,500 and 4,000 to zero. Over 500 restores they fell from 4,500 to 2,500 and 2,000 to 500 respectively. Counts vary with content, frontend and allocator.
- See [measuring frame time](docs/DIAGNOSTICS.md#measuring-frame-time) for paired timing, process CPU time and frame percentiles. The hash harness and exact-check cache now support `BITMASKS=1`.
- On Linux x86-64 (EPYC 7763), compiled `cc -std=gnu11 -O2 -Wall -Wextra -Werror -o target/paired tests/core_bench.c -ldl` and ran `FMT=rgb565 CPU_TIME=1 PAIR=./new.so taskset -c 3 target/paired ./before.so "$rom" 1200` in both library orders. Compared with the previous playlist build, mean CPU time per drawn frame fell 14.0% on cavestory, 13.4% on asciiwar, 13.0% on rickdangerous, 8.0% on blockquest and 3.2% on silvervalley. Each pair used 1,200 warmup and 1,200 timed frames. One additional pair per title with `PAIR=local-media/gpgx_ref.so` gave Blastcore/GPGX time ratios of 2.46, 3.10, 2.55, 0.99 and 1.80 in that order. Treat blockquest as a tie given the noise. These are five homebrew workloads on a shared host. They do not establish real device latency or a general speed lead.
- Built the libretro release with `cargo +stable build --locked --offline --release --features libretro --lib` and compared `tests/core_hash.c` against a saved copy of the earlier playlist build. The video, audio and work RAM hash records matched on all 127 public titles over 600 frames each. This preserves the earlier GPGX result of 115/127 within the project's comparison thresholds. Five more 720-frame runs (`cavestory`, `asciiwar`, `cix`, `blockquest` and `silvervalley`) also matched with state hashing, legacy vs mask input, filtering, skipped frames, periodic save/restore and rewind. `BITMASKS=1 JOBS=2 HASH_STATE=1 REWIND=90,150 STATE_EVERY=23 SKIP=3 bash scripts/check-exact.sh tests/roms/genesis_smoke.bin 260` matched `8782aa9` throughout.
- `BLASTCORE_REQUIRE_RCHEEVOS=1 BLASTCORE_REQUIRE_IPV6=1 bash scripts/check.sh` passed formatting, Clippy, overlapping default and all-feature library suites (244 and 312 passed, two and three ignored), one CLI test per build, 28 libretro tests, both signatures, 25 exports, five offline achievement maps and a mock unlock. `bash scripts/check-retroarch.sh` passed all eight content paths under Xvfb with null audio. `bash scripts/check-mobile.sh` passed host packaging. Android, iOS, Flutter, RetroPal, live achievements, listening, commercial media and device qualification **not run**. The NDK, Xcode, Flutter, game catalog and devices were unavailable here.

### 2026-12-12 · Sega CD playlists and disc control in libretro (M14l)

- The libretro core and info file advertise `m3u`. The core requests full paths for CUE, ISO and M3U, opens every listed image, and reads sectors on demand. [Playlist usage](README.md#multi-disc-sega-cd-games) covers relative paths and optional labels. The basic and extended disk interfaces support the tray, selection, append, replacement, removal, path and label queries, and a one-shot initial index checked against the image path. A stale bookmark falls back to the first entry.
- Ejecting cancels pending seeks, silences buffered CD-DA and prevents reads while open. A swap preserves backup RAM, controller RAM, the fader and frontend memory addresses. Reset and option rebuilds preserve the selection and open tray. No player ABI changes.
- Libretro CD states now carry a 20-byte prefix with a version, slot and 64-bit fingerprint of the track table and sampled sectors. The machine state carries the tray status. Loading validates the target before committing the change. Keep the original list order and images. Sampling can miss changes elsewhere on a disc. Manually added slots are not recreated. Load older single-image states on the original direct CUE or ISO. Older cores cannot load the new CD states. Cartridge, standalone player and rollback formats are unchanged by this slice.
- `cargo +stable test --locked --offline --lib scd::tests` passed 16 tests. `cargo +stable test --locked --offline --features libretro --lib libretro::tests::discs` passed three, including invalid playlists, empty trays, stable BRAM, rejected restores, legacy states and both callback interfaces.
- `bash scripts/check-retroarch.sh` passed all eight paths in RetroArch 1.20.0 on Linux under Xvfb. For the two-image synthetic playlist, the test read the index and fingerprint in three saved states. Manual changes selected discs 2 then 1. Loading the first state restored disc 2. A separate restart with the same configuration and `DISK_EJECT_TOGGLE`, `DISK_NEXT`, `DISK_EJECT_TOGGLE`, `QUIT` resumed disc 2. RetroArch's restart bookmark tracks the last manual selection even when loading a state changes the running disc. A direct CUE state saved with the previous build loaded and resaved on this build.
- `BLASTCORE_REQUIRE_RCHEEVOS=1 BLASTCORE_REQUIRE_IPV6=1 bash scripts/check.sh` passed formatting, Clippy, 239 default and 303 all-feature library tests (overlapping), the CLI tests and release signatures, 26 libretro tests, 25 exports, five offline achievement maps and a mock unlock. `bash scripts/check-mobile.sh` passed host packaging. `JOBS=3 BASE=final600 bash scripts/sweep-gpgx.sh local-media/roms 600 playlist600` matched all three metrics on 115/127 titles, video on 117, audio on 123 and RAM on 115, zero failed runs. Sorted rows were identical to the previous build.
- **Not run** for this slice were real multi-disc games, the full 10,000-frame catalog, physical hardware, audio listening, live achievements, Flutter, Android, iOS, macOS and RetroPal checks. This host lacks Flutter, the Android NDK and Xcode. CHD, backup RAM options, other M14l items and integration outside libretro remain open.

### 2026-12-12 · Two homebrew address-error traces

- Built the release core with `cargo +stable build --locked --offline --release --features libretro,trace --lib`. [The commands and register values](docs/DIAGNOSTICS.md#two-input-dependent-address-errors) reproduce an out-of-range table lookup in Pingouin Bleu and a zero object field in Return to Genesis. They lead to odd-address reads on frames 1,181 and 5,415. The register traces and frame hashes matched before and after the playlist changes.
- `CONTROLS=off` runs of `core_diff` against GPGX matched video, audio and RAM on all 1,260 and 5,494 frames respectively. With scripted input both cores still reach the exception screens. The cause of the invalid object data remains open. No game-specific changes were made. Physical-console reproduction was **not run**.

### 2026-12-12 · Guest saves and safe player callbacks

Based on `8782aa9`, tested on Linux x86-64 with Rust 1.100.1.

- A UDP or relay guest now finishes the local battery save before starting a session. A failed write preserves local progress and permits a retry. UDP returns false. The C relay stays idle and the Dart extension throws `StateError`. The final pre-join write holds the machine lock briefly, which can delay a frame on slow storage.
- A new guest snapshot carries an `SMPGUEST` marker and version byte 1. Loading it after disconnect or in a fresh player keeps the host's battery data out of the guest's save file. Loading an ordinary local state restores writes. Local, libretro and rollback formats are unchanged. Old players cannot load marked snapshots. Old guest snapshots have no marker and remain indistinguishable from local ones.
- Concurrent C calls use shared references and synchronized worker handles. Closing joins both workers before freeing the handle. The host must finish its own calls first. Frame callbacks use the fast memory path only for their own machine. A read of a busy second machine returns zero. Both C headers document this contract. No exported signatures or structures changed.
- **Checked** with `BLASTCORE_REQUIRE_IPV6=1 BLASTCORE_REQUIRE_RCHEEVOS=1 bash scripts/check.sh`. All 19 player tests passed, including forced save failures, retry on both transports, guest snapshots across close and reopen, callback reads of idle and busy players, and concurrent C startup, input, audio and frame copying. The three independent review reproductions that failed on the base commit passed. The Flutter regression test in `test/netplay_test.dart` is **not run** here because the SDK is absent.

### 2026-12-12 · Fixture and comparison reliability

- `bash scripts/setup-local-media.sh all` verified all seven pinned checkouts. New fetches start in a temporary directory. Scratch checkouts with no HEAD, an incorrect HEAD and a missing tracked header all failed as intended and the off-pin file survived. Local modifications to existing files remain allowed. CI sets `BLASTCORE_REQUIRE_RCHEEVOS=1` so missing headers fail `bash scripts/check-rcheevos.sh`. Verified that local runs without that setting still skip absent headers.
- `JOBS=1 bash scripts/check-exact.sh <scratch>/game.bin 16` passed both with the smoke fixture and after copying the tone ROM over the same path. The base cache now uses ROM contents and path, the hashing harness, base library and comparison settings. Failed runs do not populate the cache. `check-homebrew.sh` stops on a build failure. Shell syntax checks passed. The handoff now lists double-field rendering as implemented.

### 2026-12-12 · 68000 exception frames and timing

- The default core accounts for the point of failure in operand reads, paired memory operations, MOVE, CLR, MOVEM, UNLK and control transfers. It preserves completed transfers, register updates and partial flags, uses the program function code for PC-relative reads, and stacks the seven words in bus order. The diagnostic `gpgx-parity` configuration retains the earlier compatibility choices.
- `SST_M68000=local-media/m68000-tests/v1 cargo +stable test --locked --offline --release --lib m68000_vectors -- --ignored --nocapture` passed **261,894/261,894 ordinary** and **55,606/55,606 address-error** cases in state and cycles. Previously 19,394 address-error states matched and their cycles were unchecked. BSR 1,271, JSR 1,159, MOVEM.L 1,196 and MOVEM.W 1,182 now all pass. A full run requires the expected corpus size and defaults to a perfect score for each group. Verified that `SST_FILTER=DOES_NOT_EXIST` fails.
- `bash scripts/check-address-errors.sh` matched all four expected frames, up from one on `8782aa9`. The pinned GPGX build completed two handlers with different status words and left two completion markers unset. See [probe results](docs/DIAGNOSTICS.md#68000-address-errors). The reference is MAME's microcoded model. Physical-console checks and comprehensive bus timing are **not run**.
- `JOBS=2 bash scripts/check-exact.sh <two-game list> 10000` reported expected memory and video changes against `8782aa9` in both existing homebrew address-error screens. In `pingouinbleu` the first changed memory is frame 1,181 and video 1,190. The printed PC changes from `6C40` to `6C3E`. In `returntogenesis` it is memory 5,415 and video 5,424, PC `5D144` to `5D142`. Frame dumps confirmed that both builds reach the same error screens. Audio hashes were unchanged. Neither underlying game failure is resolved.

### 2026-12-12 · Master System FM response and final verification

- Added an authored Japanese Master System sine sweep (`tests/roms/sms_fm_tones.asm`, reproducible with z80asm 1.8). A dedicated nine-tap integer filter corrects the YM2413 after sample averaging. Its delay matches the PSG. The v13 FM delay stored four samples paired with four unused zeros. New saves keep the four pending samples in place and use those spare slots for four earlier samples. Tests cover both directions, exact replay, bypass and rejection of an out-of-range partial mix.
- `bash scripts/check-tones.sh` measured a maximum YM2413 difference of 2.02 dB before and 0.10 dB after over 17 tones. The largest difference over all 68 tones was 0.17 dB with the existing 0.30 dB tolerance. Steady sine levels do not qualify instrument envelopes, rhythm or real-device playback.
- `bash scripts/check-gpgx-diff.sh` matched 300 smoke frames. `JOBS=3 BASE=setup600 bash scripts/sweep-gpgx.sh local-media/roms 600 final600` matched 115/127 titles on all three metrics, 117 video, 123 audio and 115 RAM, with no failed runs. The sorted results matched the base run. Repeating the 12 differences with a diagnostic `libretro,gpgx-parity` build matched 10. The exceptions were `scorpionilluminati` and `io`, the documented trace and ROM mirroring differences. This short sweep is separate from the historical 10,000-frame results.
- Focused 10,000-frame `core_diff` runs against GPGX `51348f6` with `AUDIO_LOG` and the diagnostic build reproduced two audio outliers with identical video and RAM. All 19 `asciiwar` mismatches were spectral, peaking at 35.7% on the left at frame 3,650. The only `blockquest` mismatch was a quiet level difference at frame 7,070 (−56.2 and −59.4 dBFS). No thresholds changed. Investigate the YM2612 instrument in `asciiwar` and the earlier normal-build timing divergence in `blockquest` separately.
- The final `BLASTCORE_REQUIRE_RCHEEVOS=1 BLASTCORE_REQUIRE_IPV6=1 bash scripts/check.sh` passed formatting, Clippy, 238 default and 299 all-feature library tests (overlapping sets), the CLI test in each build, release signatures, 23 libretro tests, 25 exports, five offline achievement maps and a mock achievement unlock. `bash scripts/check-mobile.sh host`, `bash scripts/check-gpgx-cheats.sh` (140,256 codes), both player header comparison and `python3 flutter/blastcore/tool/keep_symbols.py --check` passed. The standalone AddressSanitizer Android audio simulation passed 2,000 error/stop races with leak checking enabled.
- **Not run** for these changes were the full 10,000-frame catalog, commercial media, physical hardware, RetroArch, live achievements, Flutter/Dart (`bash scripts/check-flutter.sh` skipped), Android and iOS builds, macOS CI, RetroPal packaging and device qualification. The diagnostic parity build is for investigation only.

### 2026-12-12 · The latest stable Rust

At the user's request, Blastcore now builds and is checked with the latest
stable Rust only. Host: Linux x86-64 with 4 CPUs, Rust 1.100.1.

- **Minimum:** `rust-version` in `Cargo.toml` named the oldest release that built the crate. It now names 1.100, the latest stable release (1.100.1 is its point release). The README and `docs/SETUP.md` ask for the latest stable Rust, 1.100 or newer; Cargo refuses to build the crate with an older one, and the setup command, `rustup toolchain install stable`, also updates an older install.
- **CI:** the `msrv` job, which checked that oldest release, is removed. The `check`, `flutter` and `mobile` jobs already install the latest stable Rust.
- **Clippy:** lints gated on `rust-version` may now suggest anything stabilized up to 1.100; none fires.
- **This host:** stable Rust was updated from 1.97.0 to 1.100.1 (`rustup update stable`), so `scripts/check.sh` and the other scripts, which call `cargo +stable`, run on 1.100.1.
- **RetroPal:** its build scripts pin no Rust release and use the build host's. Once RetroPal's pin moves past this change, its build hosts need Rust 1.100 or newer; the current pin, `a824acc`, is unaffected.

Limitation: when CI's stable moves past 1.100, nothing checks that 1.100 itself
still builds the crate. Raise `rust-version` when the code needs a newer release.

| Check | Observed result |
| --- | --- |
| `cargo +stable clippy --locked --offline --all-targets --all-features -- -D warnings` (Rust 1.100.1, `rust-version = "1.100"`) | Passed with no new lint. |
| `bash scripts/check.sh` (Rust 1.100.1, Linux) | Passed: 234 default + 294 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `bash scripts/check-mobile.sh host` (the host core through `Makefile.libretro`) | Passed: 25 symbols and the C ABI smoke test; the artifacts match RetroPal's packaging checks. |
| `scripts/check-mobile.sh android ios`, `scripts/check-flutter.sh` | **not run** here: no Android NDK or Xcode. CI's `mobile` and `flutter` jobs build them with the latest stable Rust (next row). |
| CI `baseline` workflow on `717f836`, the push of this work to `main` ([run 48961138217](https://github.com/koundinyalanka1/blastcore/actions/runs/48961138217)) | Passed: `check`, `flutter` and `mobile` on `ubuntu-latest` and `macos-latest`. The Ubuntu `check` job ran rustc 1.100.1 and passed 234 default + 294 all-feature lib tests. |

### 2026-12-12 · A damaged pad timeout in a save state

The save-state fuzzer of 2026-12-10 (a scratch harness, not in the repository)
damaged random bytes of whole states, which rarely reach the end of a state,
where the audio state is. A run that damaged only the last 3,000 bytes, for the
treble entry below, panicked outside the audio code, on the Pico: "attempt to
add with overflow" at `src/genesis/io.rs:202`. Each pad's 6-button counter has
a timeout that counts lines up to 26, and the state stores it as a byte; a
damaged 255 overflowed on the next line. A release build wrapped it to 0. Every
other counter in `io.rs` is bounded before it moves. The timeouts now wrap
explicitly, as the band-limiter's and the DC blocker's sums do, so release
output is unchanged. Host: Linux x86-64 with 4 CPUs, Rust 1.100.1.

Regression: `genesis::io::tests::a_damaged_timeout_cannot_overflow` loads a
state with both timeouts at 255 and runs a line, then sets the 4 Way Play's
four timeouts to 255 and runs another. It panics on the previous code.

Limitation: the fuzzer is not in the repository, so damaged states are tested
only by the unit tests that each fix added.

| Check | Observed result |
| --- | --- |
| `cargo test --locked --offline --lib a_damaged_timeout_cannot_overflow` | Passes. With `*t += 1` restored, it panics at that addition. |
| Mutation fuzzer with overflow checks (scratch harness), the last 3,000 bytes of states damaged, 1,500 per system, the same seed as the treble entry's run | No panic: 7,234 damaged states loaded and ran (Mega Drive 1,277, Pico 1,264, Sega CD 1,462, Master System 1,083, Game Gear 1,098, SG-1000 1,050). Before the fix, 8 of the Pico states panicked at the timeout. |
| `bash scripts/check.sh` (Rust 1.100.1, Linux) | Passed: 234 default + 294 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh` | **not run**: no build, export, option or C ABI change. |

### 2026-12-11 · GPGX's treble response

In the homebrew sweep Blastcore's audio came out 0.1 to 0.2 dB louder than
GPGX's on average, and several ROMs differed on bright sounds, such as the
hi-hat of `projectmd` at the 3 dB threshold. Tone sweeps found the cause: GPGX
plays high notes more quietly. Host: Linux x86-64 with 4 CPUs, Rust 1.97.0,
GPGX `51348f6`.

- **Cause:** the harness runs GPGX with its optional low-pass off (`audio_filter`, which RetroPal also leaves off), so the difference is in GPGX's output stage. GPGX renders each PSG and YM2612 change as a band-limited step in a 44,100 Hz buffer (`blip_add_delta`, for its high-quality PSG and FM), and that step kernel rolls off the treble. Blastcore's band-limited PSG steps keep the treble, and it outputs the YM2612 at the chip's own rate.
- **Measurement:** two new ROMs play tone sweeps. `tests/roms/sms_tones.asm` steps the Master System PSG through 17 periods, from 500 Hz to 16 kHz; `tests/roms/genesis_tones.s` does the same with the Mega Drive's PSG, then plays a YM2612 sine (algorithm 7, one operator) at the same frequencies. `scripts/build-roms.sh` builds both. `scripts/check-tones.sh` plays them in both cores through `core_diff`, finds each tone by its zero-crossing rate and compares the levels of its fundamental ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#tone-sweeps-scriptscheck-tonessh)). GPGX's level less Blastcore's:

  | Tone | 4 kHz | 8 kHz | 11.2 kHz | 16 kHz |
  | --- | --- | --- | --- | --- |
  | Mega Drive PSG or FM | −0.73 dB | −2.03 dB | −3.18 dB | −5.23 dB |
  | Master System PSG | −0.76 dB | −2.16 dB | −3.45 dB | −5.80 dB |

  On the Mega Drive the PSG and the FM differ by the same amount, within 0.14 dB, so one filter serves both.
- **Filter:** `src/chips/treble.rs` is a symmetric 9-tap filter in integer arithmetic, so every platform produces the same samples. Its two tap sets are least-squares fits to that response at each system's native NTSC rate: 53,267 Hz for the Mega Drive's PSG and FM mix, 44,744 Hz for the PSG of the Master System, Game Gear and SG-1000. It delays them by 4 samples. With it, the largest difference over the 51 tones is 0.17 dB, against 5.79 dB before. The filter keeps its last 8 inputs twice over in a ring, so they always form one run and a new input moves nothing. A first version that shifted them took 5.8 to 6.2 ns per stereo sample in a scratch benchmark; the ring takes 3.8 to 4.4 ns, with the same output. A Master System frame takes 4 to 5% longer (`astroforce.sms`: 0.159 to 0.165 ms with video, 0.098 to 0.103 ms without); on the Mega Drive the change is within the run-to-run spread (`cavestory.bin`: 1.151 to 1.145 ms).
- **Sources that skip it:** GPGX renders the Sega CD's PCM and CD-DA without its band-limited kernel, so they skip the filter. They pass through a delay line of the same length instead (19 samples, with the PSG's), so they stay in step with the PSG and FM as before. The YM2413 skips the filter too: Blastcore averages it over each output sample, which already loses some treble, and there is no tone ROM for it yet.
- **Save states:** Mega Drive version 19 (217 bytes more: the filter's history and the Sega CD delay line) and Master System version 13 (97 bytes more: the filter's history and the FM's matching delay). Older states load with them cleared.
- **The bypass for tests** (`DcBlock::bypass`, which checks the raw mix) now applies `treble::FLAT`, the filter's delay without filtering, so each source keeps its timing there too.
- **Damaged states:** the filter sums in 64 bits, and the mixers' arithmetic now wraps, as the band-limiter's and the DC blocker's does, so a damaged save state cannot panic a debug build there. A mutation fuzzer that damaged the end of save states found no panic in the audio path; it found one in the pad timeout (the entry "A damaged pad timeout in a save state").
- **Homebrew set, 10,000 frames each, default build (`hb_tr`, against `hb_rf`):** 93 of 127 identical in video, audio and RAM, against 90: `fixitfelixjr`, `gotris` and `nanowars8k` now match on every frame. 107 match in audio (104 before); video (101) and RAM (97) are unchanged. 19 ROMs have fewer differing audio frames (`projectmd` 383 to 263, first at frame 1371 instead of 569; `asciiwar` 31 to 19), none has more, and no ROM diverges earlier. The mean level difference fell from +0.2 dB (Mega Drive) and +0.1 dB (Master System) to 0.0 dB.
- **`gpgx-parity` build (`hb_trp`, against `hb_par`):** 123 of 127 identical, against 118 (60 of 62 Mega Drive, 63 of 65 Master System; 125 each in video, in audio and in RAM). `projectmd`, `gotris` and `nanowars8k` match since the filter, `pingouinbleu` and `returntogenesis` since the 68000 address-error change. Still differing: `scorpionilluminati` and `io.sms` (deliberate differences the feature does not reproduce), `asciiwar` (19 audio frames; see the limitations) and `blockquest` (1 audio frame, 7,070; 7 from frame 4,547 before).

Regressions:
- `chips::treble::tests::responses_follow_gpgx_measured_against_blastcore` (each tap set's response within 0.25 dB of the measured table, and within 0.02 dB of flat at 500 Hz), `a_level_passes_exactly_after_the_delay` (also `FLAT`, sample for sample), `output_is_the_direct_convolution_across_save_and_load` (random input with extreme values, saved and loaded every 50 samples, against a plain convolution with each tap set) and `a_damaged_state_cannot_overflow`.
- `genesis::tests::psg_tones_have_gpgx_treble` and `sms::tests::psg_tones_have_gpgx_treble`: full-volume PSG tones at 499 Hz and 11.2 kHz come out within 0.25 dB of their level in GPGX's output. With the filter forced off, the 11.2 kHz tone is 3.18 dB too loud on the Mega Drive and 3.45 dB on the Master System.
- `genesis::tests::sega_cd_audio_keeps_time_with_the_filtered_fm`: a PCM step and a DAC step made together leave the mixer together. It fails with the PCM undelayed or delayed only by the PSG's 15 samples.
- `genesis::tests::state_of_version_18_loads_without_the_treble_filter` and `sms::tests::state_of_version_12_loads_without_the_treble_filter`.

Limitations:
- The YM2413 has not been measured. The measured PSG response and the two cores' FM resampling put Blastcore's YM2413 about 1.2 dB brighter than GPGX's at 8 kHz and 2 dB at 16 kHz.
- The tap sets are fitted at the NTSC rates; the PAL rates, 0.9% lower, were not measured. The Sega CD's PCM and CD-DA were not measured either.
- The filter reproduces GPGX's resampler, not a console's analog output.
- `asciiwar` still differs, in the timbre of one YM2612 instrument rather than in the output stage: from its key-on in frame 3636, the harmonics of the notes it plays on channels 3 and 4 (311 and 467 Hz) differ from GPGX's by up to 12 dB while the levels agree. A scratch write log in each core shows both receive the same 227,836 YM2612 writes at the same master clocks, so the difference is in the synthesis (continuation point, item 4).

| Check | Observed result |
| --- | --- |
| `bash scripts/check-tones.sh` (release build of this tree, GPGX `51348f6`) | Passed: the largest difference over the 51 tones is 0.17 dB. With the build before the filter (`target/exact/base-14a456d.so`): 5.79 dB, exit 1. |
| `QUIET=1 BASE=hb_rf bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_tr` | 93/127 identical (Mega Drive 48/62, Master System 45/65), video 101, audio 107, RAM 97, 0 failed, 0.0 dB (+0.16 and +0.13 dB in `hb_rf`). 19 ROMs have fewer differing audio frames, none more; none diverges earlier. |
| `gpgx-parity` sweep (`cargo build --release --offline --features libretro,gpgx-parity --lib --target-dir target/parity`), `BASE=hb_par`, tag `hb_trp` | 123/127 identical (60/62, 63/65), video, audio and RAM 125 each, 0 failed, 0.0 dB; none diverges earlier. |
| `BASE=14a456d bash scripts/check-exact.sh local-media/roms 10000` | 111 of 127 differ, in audio only: the 62 Mega Drive ROMs from frame 1 and 49 Master System ROMs. None differs in video, memory or length. The other 16, all Master System, are identical. |
| `core_hash` over 1,000 frames of the 127 ROMs, the shifting filter against the ring | Identical on every frame of every ROM. |
| `target/exact/core_bench <library> <rom> 3000`, 7 runs alternating `14a456d`, the shifting filter and the ring; medians | With video, ms per frame: `astroforce.sms` 0.159, 0.168, 0.165; `cavestory.bin` 1.151, 1.179, 1.145. Without: 0.098, 0.109, 0.103 and 0.826, 0.851, 0.755 (the Mega Drive figures vary by up to 0.4 ms between runs). States: Mega Drive 208,277 → 208,494 bytes, Master System 58,455 → 58,552. |
| The new tests against mutations | `psg_tones_have_gpgx_treble` fails with the filter off (3.18 and 3.45 dB); `sega_cd_audio_keeps_time_with_the_filtered_fm` fails with the PCM undelayed or delayed 15 samples; `output_is_the_direct_convolution_across_save_and_load` fails with the history saved in the ring's order rather than oldest first. |
| Mutation fuzzer with overflow checks (scratch harness), the last 3,000 bytes of states damaged, 1,500 per system | 7,226 damaged states loaded and run (Mega Drive 1,277, Pico 1,256, Sega CD 1,462, Master System 1,083, Game Gear 1,098, SG-1000 1,050): no panic in the audio path. One panic elsewhere, `src/genesis/io.rs:202` (add with overflow, a Pico state), fixed in the entry "A damaged pad timeout in a save state". |
| `bash scripts/check.sh` (Rust 1.97.0, Linux); `cargo +1.100.1 clippy --all-targets --all-features -- -D warnings` | Passed: 233 default + 293 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh` | **not run**: no build, export, option or C ABI change. |

### 2026-12-11 · 68000 `CHK` trap time and the `STOP` vectors

Outside the address-error cases, two instructions still failed SingleStepTests/m68000
`64b2531`: `STOP` in 1,230 cases, and `CHK` in time only, in 924. Host: Linux
x86-64 with 4 CPUs, Rust 1.97.0.

- **`CHK` trap time:** every trap took 40 cycles plus the operand's. In the vectors (MAME's microcoded 68000) a trap takes 38 plus the operand's when Dn is above the bound, and 40 for a negative Dn within it, except where the bound less Dn overflows 16 bits, which takes 38 too. That rule fits all 1,523 `CHK` cases. The microcode apparently compares Dn with the bound first and tests its sign only when that comparison passes. GPGX takes 38 plus 2 for any negative Dn (`core/m68k/m68kops.h:5594-5599`, `m68kcpu.h:598`). Blastcore now takes the microcode's time; a `gpgx-parity` build takes GPGX's ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#deliberate-differences-from-gpgx-51348f6)). Regressions:
  - `cpu::m68000::tests::a_chk_trap_takes_38_or_40_cycles_by_how_it_compared`: no trap, a trap above the bound, a negative Dn above a negative bound, a negative Dn within the bound, and one where the subtraction overflows, in both builds.
  - `rejects_68020_only_cmpi_tst_checks_chk_movem_and_double_fault` asserted 40 cycles for a trap above the bound; it now asserts 38.
- **`STOP` vectors:** every failing `STOP` case is one where the CPU stops; those that raise a privilege violation passed. In each, the vector's PC and prefetch words are the initial ones: `STOP` loads SR from the immediate already in the prefetch queue and refills nothing. The harness subtracts 4 from a vector's PC because after other instructions the queue holds the next two words, so for a stopped CPU it expected the PC of the `STOP` itself. Blastcore's PC is the next instruction, which is what it stacks when an interrupt ends the stop. The harness now compares a stopped CPU's PC unadjusted; `STOP` itself is unchanged.
- All 261,894 ordinary cases now match in state and in cycles (260,664 and 259,740 before). The address-error cases are unchanged: 19,394 of 55,606.

Limitation: nothing here traps on `CHK` outside the vectors and unit tests, so the change is checked against those alone.

| Check | Observed result |
| --- | --- |
| `SST_M68000=local-media/m68000-tests/v1 cargo test --release --lib m68000_vectors -- --ignored --nocapture` | 261,894 of 261,894 ordinary cases in state and in cycles; `STOP` 2,500 of 2,500, `CHK` 1,523 of 1,523 in time. Address-error cases 19,394 of 55,606, as before. |
| The `CHK` vectors grouped by a scratch parser (`python3 -I`) | No trap: 10 cycles plus the operand's. A trap above the bound: 38 plus the operand's in every addressing mode. A negative Dn within the bound: 38 or 40. With a register operand, the overflow rule gives each of the 376 cases its time. |
| `a_chk_trap_takes_38_or_40_cycles_by_how_it_compared`, default and `--features gpgx-parity` | Passes in both builds. Fails with every trap at 40, without the overflow clause, and with GPGX's rule in the default build. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux); `cargo +1.100.1 clippy --all-targets --all-features -- -D warnings`; `cargo check --all-targets --all-features` on the minimum Rust release then declared | Passed: 224 default + 284 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `BASE=fa5e005 bash scripts/check-exact.sh local-media/roms 10000` | 127 of 127 identical over 10,000 frames. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh` | **not run**: no build, export, option or C ABI change. |

### 2026-12-11 · Homebrew sweep against GPGX

The review follow-ups below change no output on the homebrew set. This entry
compares the branch with GPGX `51348f6` on that set, sorts out what still
differs, and measures the speed ratio again. Host: Linux x86-64 with 4 CPUs,
Rust 1.97.0, GPGX built by `scripts/setup-local-media.sh gpgx`.

- **Sweep (`hb_rf`):** the 127 retrobrews ROMs at `73c8a65`, 10,000 frames each: 90 identical in video, audio and RAM (47 of 62 Mega Drive, 43 of 65 Master System), 101 identical in video, 104 in audio and 97 in RAM, no failures, gain +0.1 dB. That is one more Mega Drive ROM than `hb_s5` in each measure. `hb_s5` was recorded on the macOS host and its TSV is not here, so the ROM is not identified. `check-exact.sh` against `main` (`4ca94e6`) found the 127 ROMs identical on every frame, so the branch's changes since `main` alter nothing in this set.
- **A parity build sorts the 37 ROMs that differ.** The `gpgx-parity` feature reproduces GPGX behaviours that Blastcore deliberately does not share. [DIAGNOSTICS.md](docs/DIAGNOSTICS.md#parity-builds-gpgx-parity) now lists its 12 cases and gives the commands for a parity sweep. That sweep (`hb_par`) found 118 of 127 identical (57 Mega Drive, 61 Master System; 123 in video, 122 in audio, 123 in RAM). The 28 ROMs it made identical are the `LD A,R` titles except `blockquest`, then `gemitas`, `genpoker`, `porkpolis` (next item) and 14 more: `bombonbasiccity`, `dragonscastle`, `fixitfelixjr`, `megaflappysis`, `miniplanets`, `msa`, `ohmummy`, `papicommandotennis`, `vilqadventure`, `2048grz`, `breadandbutterworld`, `scope`, `shootingstars` and `swordstrike`. The documented behaviours therefore account for those 14; the sweep does not say which behaviour accounts for each ROM. Nine ROMs still differ:
  - `scorpionilluminati` and `io.sms`: deliberate differences that the feature does not reproduce.
  - `pingouinbleu` and `returntogenesis`: both crash into a 68000 address-error screen in both cores, which print slightly different frames (the address-error item below).
  - Five differ in audio only: `projectmd` (63 frames, the hi-hat at the 3 dB threshold), `asciiwar` (31), `nanowars8k` (35), `blockquest` (7) and `gotris` (4).
- **Master System line interrupt on a line boundary (`porkpolis`):** RAM differs from frame 24, in a return address on the stack at `$DFEE`. The game's interrupt handler starts with `IN A,($BF)`, and in frame 24 that instruction begins exactly on the boundary of line 182, where a line interrupt is raised. GPGX runs the instruction, then asserts the IRQ whatever it did (`core/system.c:1204-1208`). The status read has just cleared the interrupt, so GPGX runs the handler a second time after its `EI; RETI`. Blastcore takes the interrupt only if the VDP still requests it after that instruction, because the Z80 samples its interrupt input on the instruction's last cycle and the read clears the request before then. The parity build already reproduced GPGX (its `sticky` flag). The case is now the ninth deliberate difference in DIAGNOSTICS.md. Regression: `sms::tests::a_status_read_on_the_line_boundary_cancels_the_line_interrupt` checks that a status read on the boundary takes no interrupt (a parity build takes one) and that a `NOP` there does. With the latch forced off (`hold = false`), the interrupt comes before the status read and the test fails.
- **Speed against GPGX:** `tests/core_bench.c` on this host, the median of 5 runs alternating with GPGX, 3,000 frames each. A Mega Drive frame takes 3.3 to 3.5 times GPGX's: `cavestory.bin` 1.049 ms against 0.315, `bottled.md` 0.923 against 0.272, `xump2.bin` 1.285 against 0.363. A Master System frame takes 2.4 to 2.6 times: `astroforce.sms` 0.159 against 0.065, `silvervalley.sms` 0.173 against 0.067, `swordstrike.sms` 0.171 against 0.071, `waimanu.sms` 0.184 against 0.071. The figures of 2026-12-05 (about 2.2 and 5 times) came from Apple silicon and commercial games, before the Master System's two speed-ups (`Sms::access` and the Mode 4 renderer), so the two sets do not compare directly. Compare ratios on one host.
- **Evaluated, not changed:** a Mega Drive state load zero-fills three new buffers: `calloc` under `Genesis::load_state_inner` costs 69.7 M instructions over 500 loads, about 139,000 per load, against about 573,000 for its copies (callgrind on `tests/core_bench.c` with `cavestory.bin`). A whole load takes about 20 µs (the allocation item of the review follow-ups), under 2% of a Mega Drive frame even if a state were loaded every frame.
- **68000 address-error frame and time:** under the scripted controls, `pingouinbleu` (frame 1181) and `returntogenesis` (frame 5415) crash into an "ADDRESS ERROR !" screen in both cores, at the same PC and SR. The screens print two fields of the stacked frame that differed. The first is the access address. The 68000 computes 32-bit addresses and drives only the low 24 bits onto the bus, but Blastcore cut the address to 24 bits before checking its alignment, so its frame lost the top byte (`$0029342D` where GPGX stacks `$3429342D`). Word and long accesses now check the whole address and mask it only for the bus. The SingleStepTests/m68000 vectors, generated with MAME's microcoded 68000 (`scripts/setup-local-media.sh m68k-vectors`), stack all 32 bits as GPGX does: 19,394 of their 55,606 address-error cases now match, against 4,622 before. The second is the status word: in the vectors its bits 15-5 repeat the opcode's, as Blastcore already stacked them, while GPGX leaves them clear. The exception's time differed too. Blastcore charged a flat 50 cycles and dropped those the instruction had used; the vectors take 58 to 80. It now adds 50 to the cycles used up to the fault: 8,696 cases match exactly (none before), and the mean error falls from 11.7 to 5.7 cycles (now −14 to +12). GPGX charges 50 less the instruction's table time. The status word and the time are now the tenth deliberate difference in DIAGNOSTICS.md, and the parity build reproduces both; with it, both ROMs match GPGX on all 10,000 frames. `base_cycles`, which times each opcode in a trial run, now gives the new time for the trial branches to odd addresses, which make no access it times. A first parity version asked `base_cycles` for an opcode's time while those trials were still filling the table, and the all-feature tests deadlocked; the trial CPUs are now marked so their address errors do not ask. Regressions:
  - `cpu::m68000::tests::an_address_error_stacks_the_whole_address_and_the_opcode_bits`: two reads and a write at odd addresses with a top byte, in both builds. It fails with the mask before the read check or before the write check (`$00E3B751` and `$00001235` stacked), and without the opcode bits.
  - The double fault in `rejects_68020_only_cmpi_tst_checks_chk_movem_and_double_fault` now takes 54 cycles (42 in a parity build).
  Limitations:
  - 36,212 address-error cases still differ from the microcode: the stacked PC (2 or 4 bytes off for most addressing modes), flags and post-increments applied before the fault, the `JSR` and `BSR` frames, and `CLR` and `Scc`, which here skip the read the 68000 makes before writing (as GPGX does). The time can still be 14 cycles off. This matters only to a program that recovers from an address error; the homebrew ROMs that take one only crash.
  - The default build still differs from GPGX on both ROMs' crash screens, by design.
- **RetroPal pin:** RetroPal's `main` pins Blastcore `a824acc` since `37b7756`, moved with RetroPal's own `libretro_manifest.py --update`. Its Android notices were regenerated for the pin with `native_notices.py`'s functions on a clean `a824acc` checkout and Rust 1.100.1. Only Blastcore's revision and source link changed; the NDK's libc++ notice was carried over. RetroPal's `docs/IMPLEMENTATION_PROGRESS.md` ("Blastcore pin · 11 December 2026") lists what the pin changes there. Limitation: RetroPal's committed Android libraries are still the `4ca94e6` build (the `arm64-v8a` one reports `0.2.0 4ca94e6`). There is no Android NDK or Xcode here to rebuild them or the iOS frameworks.

| Check | Observed result |
| --- | --- |
| `QUIET=1 bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_rf` (`73c8a65`) | 90/127 identical (Mega Drive 47/62, Master System 43/65), video 101, audio 104, RAM 97, 0 failed, +0.1 dB (Mega Drive +0.2 dB). |
| `BASE=4ca94e6 bash scripts/check-exact.sh local-media/roms 10000` | 127 of 127 identical over 10,000 frames. |
| `gpgx-parity` sweep: `cargo build --release --offline --features libretro,gpgx-parity --lib --target-dir target/parity`, then `sweep-gpgx.sh local-media/roms 10000 hb_par <that library>` | 118/127 identical (57/62, 61/65), video 123, audio 122, RAM 123, 0 failed. |
| `core_diff` with `SMS_ZTRACE` (`--features libretro,trace`) on `porkpolis.sms`, against GPGX with a temporary trace hook in `z80_run` (removed; the in-place GPGX build was rebuilt and matches `local-media/gpgx_ref.so`) | Both cores reach the handler's `IN A,($BF)` at master clock 861,840 of frame 24, a line boundary. GPGX keeps the IRQ asserted after it and runs the handler again at 864,270; Blastcore returns to `$00AB`. |
| `sms::tests::a_status_read_on_the_line_boundary_cancels_the_line_interrupt`, default and `--features gpgx-parity` | Passes in both builds; fails with `hold = false` (the handler runs: `1` against `0`). |
| `target/exact/core_bench <library> <rom> 3000` ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#exact-comparison-between-builds-scriptscheck-exactsh)), 5 runs per ROM alternating GPGX (`local-media/gpgx_ref.so`) and a release libretro build of this tree; medians | With video, GPGX → Blastcore, ms per frame: `cavestory.bin` 0.315 → 1.049, `bottled.md` 0.272 → 0.923, `xump2.bin` 0.363 → 1.285, `astroforce.sms` 0.065 → 0.159, `silvervalley.sms` 0.067 → 0.173, `swordstrike.sms` 0.071 → 0.171, `waimanu.sms` 0.071 → 0.184. Without video: 0.229 → 0.728, 0.195 → 0.641, 0.278 → 1.011, 0.034 → 0.102, 0.040 → 0.120, 0.046 → 0.116, 0.038 → 0.133. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux); `cargo +1.100.1 clippy --all-targets --all-features -- -D warnings`; `cargo check --all-targets --all-features` on the minimum Rust release then declared | Passed: 222 default + 282 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh` | **not run**: only a test and documentation changed. |
| `SST_M68000=local-media/m68000-tests/v1 cargo test --release --lib m68000_vectors -- --ignored --nocapture` (SingleStepTests/m68000 `64b2531`, from `scripts/setup-local-media.sh m68k-vectors`), address-error change | 260,664 of 261,894 cases match in state and 259,740 in cycles, as before. Address-error cases: 19,394 of 55,606 match (4,622 at `05cc632`). Their times, from a temporary print in the test: 8,696 exact (none before), mean error 5.7 cycles (11.7 before), −14 to +12 (−30 to −8 before). |
| `BASE=05cc632 bash scripts/check-exact.sh local-media/roms 10000`, address-error change | 125 of 127 identical. `pingouinbleu` (`video@1190 memory@1181`) and `returntogenesis` (`video@5424 memory@5415`) differ from their crash on. |
| `core_diff` against GPGX, 10,000 frames, on those two ROMs | Default build: `pingouinbleu` `v=8811@1190 r=8820@1181`, `returntogenesis` `v=4577@5424 r=4586@5415`, the deliberate status word and time. `gpgx-parity` build: no frame differs in either. With the parity status word but Blastcore's time, 5 and 1 frames still differed in RAM. |
| `an_address_error_stacks_the_whole_address_and_the_opcode_bits` against mutations | Fails with the mask before the read check (`$00E3B751` stacked), before the write check (`$00001235`), and without the opcode bits (`$0015`). |
| `cargo test --lib --all-features` with the first parity version | Hung: four test threads waited on the `OnceLock` of `base_cycles`, which a trial branch to an odd address had re-entered. Passes with the trial CPUs marked. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), address-error change; Clippy with warnings denied on 1.100.1 (all targets and features) and for `x86_64-pc-windows-gnu`; `cargo check --all-targets --all-features` on the minimum Rust release then declared; `cargo check --target wasm32-unknown-unknown --lib` | Passed: 223 default + 283 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh` | **not run**: no build, export, option or C ABI change. |
| `BASE=4ca94e6 bash scripts/check-exact.sh local-media/roms 10000` at `a824acc`, for the RetroPal pin | 125 of 127 identical. `pingouinbleu` (`video@1190 memory@1181`) and `returntogenesis` (`video@5424 memory@5415`) differ: the address-error change. |
| RetroPal at `37b7756`: `python3 scripts/libretro_manifest.py --validate` and `--check-buildable`, `python3 -m unittest scripts/test_libretro_manifest.py`, `python3 scripts/license_audit.py --core blastcore --tree <a824acc checkout>`, `python3 -m unittest discover -s scripts` | Manifest valid and pinned, 27 manifest tests passed, license audit passed. The script suite ran 150 tests with 8 errors, all in tests that read other cores' Android libraries (Git LFS pointers here); the same 8 fail without the change. |
| RetroPal's Android and iOS core builds, `native_notices.py android --check`, `flutter test`, device runs | **not run**: no Android NDK or Xcode here. |

### 2026-12-10 · Review follow-ups

Open items from the review entry below, one slice at a time.

- **Sega CD discs read from their files:** a disc's files were read whole into memory (`std::fs::read`, then copied once more into an `Arc<[u8]>`). Because the core reports `need_fullpath=false`, a libretro frontend also read a bare `.iso` into memory before calling the core, which ignored that buffer and read the file itself. Opening a 600 MB `.iso` through the player C API peaked at 1,231,620 kB resident, before any frontend copy. `src/scd/cd.rs` now keeps each file of an image open (`Image`) and reads a sector or CD-DA frame at its offset when the drive reaches it (`read_exact_at` on Unix, `seek_read` on Windows; other targets still read the file whole). A WAVE track keeps only the offset and length of its `data` chunk; the chunk scan stops after 1,024 chunks, so a damaged file cannot stall the load. A read past the end of a file, or one that fails (a file cut short while the disc is in, say), gives zeros, as a missing sector did before. The libretro core asks frontends to pass `.cue` and `.iso` content by path (`SET_CONTENT_INFO_OVERRIDE`, `need_fullpath` for `cue|iso` only); RetroArch 1.18 then skips reading it ("Content loading skipped"). With the same image, peak resident memory after opening is 5,948 kB. Regressions: `scd::tests::an_opened_disc_reads_as_it_would_from_memory` (every sector and CD-DA frame of an opened cue sheet, with raw sectors and a WAVE file, equals the in-memory reading; a truncated file reads zeros; a directory and a missing file are refused) and an assertion on the override in `libretro::tests::sega_cd_image_boots_bios_from_system_directory`, which fails without the core change; that test also boots a bare ISO passed with no data. `scripts/check-retroarch.sh` now also runs a bare ISO and, for discs, expects "Content loading skipped" where cartridges log "Loading content file". Limitations:
  - The image files must not change while the disc is in, and each file of a cue sheet stays open meanwhile (up to 99, as GPGX keeps its track files open).
  - Images are opened with `std::fs`, not the frontend's VFS, as before.
  - RetroPal does not handle environment 65, so it still reads a bare `.iso` whole into its own buffer (up to 512 MiB) and keeps it for the session; the core no longer adds a second copy. Its `.cue` loads read only the sheet. RetroPal can drop the buffer by honouring the override.
- **Netplay game check and IPv6 host:** the host compared an FNV-1a hash of the first MiB of each device's content file. A revision or hack that differs past the first MiB could therefore join and then desync, a Sega CD was compared by its cue sheet text alone (not its BIOS or disc), and the same game as an SMD copier dump was refused. Devices now compare `Machine::content_hash`: FNV-1a over the console and the cartridge ROM as loaded (copier header and SMD interleaving removed), plus, for Sega CD, the boot ROM and `Disc::fingerprint`. That covers the track table, the data track's sectors 0-15 and 16 more spread over it, and the middle CD-DA frame of each audio track, and is the same for raw or 2048-byte sectors and for BIN or WAVE audio. The player computes it when a session starts instead of reading the file when it opens. The protocol version is now 2, so builds with the old check refuse each other instead of comparing different hashes. `Udp::listen` bound IPv4 and tried IPv6 only if that failed, so guests on IPv6-only networks could not reach a host. It now binds IPv6, which also takes IPv4 where the system makes sockets dual-stack, and adds an IPv4 socket on the same port where one can still be bound (Windows); each peer keeps the socket it came from. The C header, the Dart docs and the plugin README describe both. Regressions: `player::tests::netplay_compares_the_game_as_loaded` (a revision that differs at 1.5 MiB is refused and the SMD dump joins; with the previous fingerprint the revision joined and the test timed out), `netplay::tests::the_game_check_hashes_the_console_rom_and_disc`, `scd::tests::a_disc_fingerprint_follows_its_tracks_and_sampled_data` and `netplay::tests::a_udp_host_answers_guests_over_ipv4_and_ipv6`, whose IPv6 half CI requires (`BLASTCORE_REQUIRE_IPV6`). Limitations:
  - Disc sectors outside the sample are not compared; a difference there shows up in the state hashes every 60 frames.
  - A refused guest sees only `REASON_REJECTED`, not whether the game, the version or a full session caused it.
  - This container has no IPv6 (an IPv6 socket fails with `EAFNOSUPPORT`), so here the UDP test ran its IPv4 half and `listen` took its IPv4-only path.
- **iOS audio recovery:** `SegaAudio` started its `AVAudioEngine` once. The system stops the engine when another app interrupts the audio session (a call, Siri, an alarm), when the output route or its format changes (headphones, Bluetooth, AirPlay), and when the media services restart, so sound stayed off until the app reopened audio; Android already reopens its stream on a device change. The class now restarts the engine on `AVAudioEngineConfigurationChange` for its engine, on the end of an interruption that asks to resume (otherwise when the app is next active), and with a new engine after `mediaServicesWereResetNotification`. Each start connects a new source node at the output's current rate and passes that rate to `smp_set_audio_rate`. The render block filled at most 4,096 frames and left the rest of a longer buffer as it was; it now fills every frame, a scratch buffer at a time, with silence for what the player cannot supply (`smp_read_audio` returns 0 while the rate is unset). A failed start no longer drops the audio object, so a later event can start it. Limitations: it has not been run on a device or simulator and has no automated test; the macOS `flutter` CI job (next item) type-checks it.
- **Flutter plugin in CI:** the plugin check (`scripts/check-flutter.sh`) ran only by hand. The CI workflow now has a `flutter` job on `ubuntu-latest` and `macos-latest`. It downloads Flutter 3.50.1 from Google's release storage, verifies the archive's SHA-256 and turns analytics off. Then it runs the check: the Android audio race harness under AddressSanitizer, `flutter analyze` and the Dart tests over FFI. On macOS the job passes `--ios`, which builds the iOS xcframework and now also type-checks the plugin's Swift with `swiftc -typecheck` against the iOS simulator SDK and Flutter's framework, so a Swift change that does not compile fails CI. `tool/build_ios.sh` passes `-no_warning_for_no_symbols` to `libtool`, which printed 31 warnings about empty objects from Rust's standard library and rcheevos. Limitations:
  - The job builds no Android library: `--android` needs the NDK.
  - Nothing runs the Swift; an app build and a device or simulator run still need Xcode.
- **Master System video speed:** `render_line`, including `remap_line`, took 2.82 G of a Master System run's 6.40 G instructions (44%; callgrind on `tests/core_bench.c` with `astroforce.sms`: 600 frames into play, 600 of play, 600 of play without video, then 500 state saves and loads). Mode 4 decoded each background pixel from its four bitplanes separately, and `remap_line` rebuilt a 33-entry palette on every line and tested every pixel for the backdrop. A tile row is now decoded eight pixels at a time. A 256-entry table spreads each bitplane byte to one bit per byte, a horizontal flip reverses the bytes, and the palette bit and the priority mask apply to all eight pixels at once. Sprite rows use the same table, and a sprite row with no pixels is skipped. `remap_line` looks each palette index up in a 256-entry colour table, which it rebuilds only when CRAM, register 7, the mode or the VDP kind changes. Over the same run, `render_line` fell to 1.19 G instructions and the whole run to 4.79 G. With the smaller renderer, LLVM stopped inlining the Z80's `step_inner` into `step`, and frames without video became about 7% slower. `step_inner` is now always inlined, which restores their speed. Regressions: `sms::vdp::render_tests::mode4_rows_match_a_pixel_by_pixel_decode` compares a line of random tiles, flips, palettes and priorities under eight sprites, at six scroll positions, with the previous pixel-by-pixel decode, and the previous renderer passes it too. `the_remap_table_follows_its_inputs` changes each input of the table in turn and compares the remapped line with that of a VDP that has built no table. Each of four injected bugs fails one of the two: a dropped flip, ignored tile priority, and the kind or register 7 left out of the table's key. Limitations:
  - The TMS9918 modes (the SG-1000's, and the Master System's older modes) still decode pixel by pixel; only their colours use the new table.
  - No Game Gear or SG-1000 ROM was at hand. Master System ROMs run as a Game Gear use its Master System mode, so only the unit test covers the Game Gear's own 12-bit colours. They come from the unchanged colour function, which runs again when the kind changes.
- **Z80 timing table:** `cpu::z80::base_cycles` builds its table the first time a Z80 runs, from 5,120 trial runs of single instructions. Each trial ran on a newly allocated, zeroed 64 KiB bus, so the build zero-filled 320 MiB during the first frame. All trials now share one bus. It drops writes, so clearing the instruction's bytes after its trials leaves it zeroed for the next. The first call took 5.8 ms and now takes about 0.12 ms (release build, Linux x86-64). Regression: `cpu::z80::tests::base_cycles_match_trials_on_fresh_memory` checks every entry `base_cycles` can return against the same four trials, each on fresh memory, as the table was built before; the previous code passes it too.
- **Evaluated, not changed:**
  - Mega Drive memory reads take 12.4% of a Mega Drive run's instructions (`MainBus::read16` 10.0%, `read8` 2.4%; callgrind on `tests/core_bench.c` with `cavestory.bin`, 300 frames per phase). A ROM word costs about 86 instructions, through checks for the Pico, the SVP, database boards, the board type, the SRAM window, mapper remaps, the multi-game page and banks. A page table for plain ROM would skip them. But it would have to be rebuilt at the 22 places where `cart.rs` changes a page, bank, remap or SRAM enable, and on the Pico, SVP, Sega CD and database-board paths. The homebrew ROMs here use none of those mappers, so a stale table could not be ruled out here; that needs the commercial sweeps in `docs/DIAGNOSTICS.md`.
  - Per-frame allocations. `Machine::run` hands each frame's audio to the caller and starts the next frame from an empty buffer. Growing it costs under 0.3% of a Master System run's instructions and 0.04% of a Mega Drive run's. A Mega Drive save state (208,277 bytes) takes 9 µs to write and 20 µs to load; a Master System one takes 3 µs and 11 µs. Against frames of about 1 ms and 0.17 ms, a frontend that saves every frame for rewind, or netplay saving for rollback, spends about 1% of a Mega Drive frame on it, allocation included. Reusing these buffers would change the `run` and `save_state` interfaces for well under 1%.
- **Android and iOS checks in CI:** `scripts/check-mobile.sh` and `check-flutter.sh --android` could not run here (the NDK download from `dl.google.com` is blocked), and `check-mobile.sh ios` needs Xcode, so the RetroPal artifacts were last checked by hand. CI now has a `mobile` job. On `ubuntu-latest` it runs `check-mobile.sh android host` with NDK 30.0.16248370, the version RetroPal's Gradle build pins, which the Ubuntu 26.04 runner image already has. On `macos-latest` it runs `check-mobile.sh ios host`. The Linux `flutter` job adds `--android`, with NDK 27.2.12479018 from the plugin's `build.gradle.kts`, installed by the runner's `sdkmanager` when the image lacks it. Locally these scripts skip a platform whose toolchain is missing; in CI a skip fails the job. `docs/SETUP.md` and the plugin README describe the coverage. Limitation: these are build and packaging checks; nothing runs the Android or iOS libraries on a device or emulator.
- **Netplay rejection reasons:** a refused guest saw only `REASON_REJECTED` (a limitation of the netplay item above), so an app could not tell its player to load another game, update the app or choose another player. The host's REJECT packet now ends with a reason byte, and `Status::reject` (`smp_net_info.reject` in the C API, `SegaNetStatus.rejection` in Dart) reports it: another protocol version, another game (or console), a session that already has all its devices, or players that are taken (or none free). The guest adds one reason of its own, a state that did not load: the host's when joining, or a saved frame a rollback needed. Both of those already ended the session as rejected. A REJECT without the byte (from an earlier build), or with a value this build does not know, reads as unknown. An earlier guest ignores the byte, so the protocol stays at version 2. The host read a whole HELLO before its version, so a HELLO of another version that is shorter than this one got no answer, and its guest waited 30 seconds for the connect timeout. The host now refuses on the version byte alone. The struct gains a field at its end (72 to 80 bytes). Both copies of the header are identical, and the iOS symbol list is unchanged because no function was added. Regressions:
  - `netplay::tests::a_refused_guest_learns_why`: each reason the host sends, in that order of precedence; unknown and missing reasons on the guest; and a state that does not load.
  - `netplay::tests::the_status_struct_keeps_the_c_layout`.
  - The reason assertions added to `mismatched_game_is_rejected_and_bye_ends_the_host` and `player::tests::netplay_compares_the_game_as_loaded`.
  - The Dart test "a rejected guest learns why": another game, then the host's player, read through FFI.
  Limitations:
  - A program built against the previous header passes a 72-byte `smp_net_info`, which this library overruns by 8 bytes. The plugin ships with its own build of the library, and RetroPal does not use the player API.
  - No app in this repository depends on the plugin, so there is no APK to rebuild. CI's `flutter (ubuntu-latest)` job builds the Android libraries.

| Check | Observed result |
| --- | --- |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), Sega CD streaming | Passed: 217 default + 272 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| `cargo +1.100.1 clippy --all-targets --all-features -- -D warnings`; `cargo check --all-targets --all-features` on the minimum Rust release then declared | Passed. |
| `cargo clippy --target x86_64-pc-windows-gnu --all-targets --all-features -- -D warnings`; `cargo check --target wasm32-unknown-unknown --lib` | Passed. These only compile the Windows `seek_read` path and the whole-file fallback; neither has been run. |
| `bash scripts/check-retroarch.sh` (RetroArch 1.18.0, Xvfb) | Passed on all seven runs; the Sega CD cue sheet and the bare ISO each saved and loaded a 1,090,040-byte state, and RetroArch logged the `cue` and `iso` overrides. With the previous script the cue sheet failed only on the "Loading content file" line. |
| Peak resident memory after `smp_open` of a sparse 600 MB `.iso` (scratch C program, synthetic boot ROM) | `049f4c4`: 1,231,620 kB. Now: 5,948 kB. |
| `scripts/check-mobile.sh` | **not run**: the NDK download (`dl.google.com`) is blocked here. The build, exported symbols and core options are unchanged. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), netplay | Passed: 218 default + 276 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. |
| Clippy with warnings denied on 1.97 and 1.100.1 (all targets, with and without features) and for `x86_64-pc-windows-gnu`; `cargo check --all-targets --all-features` on the minimum Rust release then declared | Passed. |
| `bash scripts/check-flutter.sh` (Flutter 3.50.1, Linux host), netplay | Passed: 2,000 Android audio races, no analyzer issues, 10/10 Dart tests including UDP and relayed netplay. The header change is comment-only: both copies are identical and `keep_symbols.py` leaves the iOS symbol list unchanged. |
| `player::tests::netplay_compares_the_game_as_loaded` with the previous `src/player.rs` | Fails: the revision joined (both devices running at frame 1,797) and the test timed out waiting for the rejection. |
| CI `baseline` workflow on `0b3eb34` (Sega CD streaming) and `97cee81` (netplay) | Passed on both: `ubuntu-latest` (Ubuntu 26.04), `macos-latest` (macOS 26, arm64) and `msrv`. With `BLASTCORE_REQUIRE_IPV6` set, `a_udp_host_answers_guests_over_ipv4_and_ipv6` passed with its IPv6 half on both runners, so the dual-stack host takes IPv4 and IPv6 guests on Linux and macOS. |
| iOS audio: device or simulator run | **not run**: no macOS or Xcode here. CI type-checks the Swift (next row) but does not run it. |
| CI `baseline` workflow on `305f593` (Flutter job) | Passed: `check` on `ubuntu-latest` and `macos-latest`, `msrv`, and both `flutter` jobs. Each `flutter` job passed 2,000 Android audio races, found no analyzer issues and passed 10/10 Dart tests. The macOS job built the iOS xcframework and printed `PASS: iOS xcframework built; the plugin's Swift type-checks`, so the iOS audio rewrite compiles for the iOS 13 simulator target. |
| CI `baseline` workflow on `c8d0320` (job names, `libtool` flag) | Passed: `check` on `ubuntu-latest` and `macos-latest`, `msrv`, `flutter (ubuntu-latest)` and `flutter (macos-latest)`. The macOS job's `libtool` step printed no "has no symbols" warnings (31 before). |
| `bash scripts/check-exact.sh local-media/roms/sms 3000` (65 Master System homebrew ROMs; Master System video, against `c8d0320`) | 65 of 65 identical in picture, audio and memory on every frame. Also identical with `OPTS` set to `blastcore_system_hw=game gear`, `mark-III` and `sg-1000` and to `blastcore_no_sprite_limit=enabled`, and with `SKIP=3`, `STATE_EVERY=7`, `REWIND=1000,1500` and `HASH_STATE=1`. |
| `bash scripts/check-exact.sh local-media/roms/md 3000` (62 Mega Drive homebrew ROMs) | 62 of 62 identical, so the Z80 inlining changes nothing on the Mega Drive either. |
| `tests/core_bench.c`, median of 5 alternating runs against `c8d0320` | Master System with video, 3,000 frames: `astroforce.sms` 0.225 → 0.151 ms, `silvervalley.sms` 0.237 → 0.168, `swordstrike.sms` 0.241 → 0.174, `waimanu.sms` 0.251 → 0.179 (28-33% less). Without video: 0.096 → 0.096, 0.115 → 0.117, 0.116 → 0.118, 0.127 → 0.126 ms. Mega Drive, 2,000 frames: `cavestory.bin` 1.011 → 0.996 ms, `bottled.md` 0.936 → 0.911, `xump2.bin` 1.291 → 1.288. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), Master System video | Passed: 220 default + 278 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. Clippy with warnings denied on 1.100.1 and `cargo check --all-targets --all-features` on the minimum Rust release then declared also pass. |
| CI `baseline` workflow on `38152df` (Master System video) | Passed: `check` on `ubuntu-latest` and `macos-latest`, `msrv` and both `flutter` jobs, so the new renderer tests also pass on macOS arm64. |
| First `base_cycles` call (temporary release-mode test, three runs) | Before: 5.84, 5.84 and 5.82 ms. After: 0.11, 0.13 and 0.11 ms. |
| `bash scripts/check-exact.sh local-media/roms/sms 3000` and `local-media/roms/md 3000` against `38152df` (Z80 timing table) | 65 of 65 and 62 of 62 identical. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), Z80 timing table | Passed: 221 default + 279 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. Clippy with warnings denied on 1.100.1 also passes. |
| CI `baseline` workflow on `1ea1c80` (Z80 timing table) | Passed: `check` on `ubuntu-latest` and `macos-latest`, `msrv` and both `flutter` jobs. |
| Mega Drive read and allocation profiles (callgrind on `tests/core_bench.c`: `cavestory.bin` and `astroforce.sms`) | Figures in the "Evaluated, not changed" item above; no code change. |
| CI `baseline` workflow on `876338f` (Android and iOS checks) | Passed, all seven jobs, with no platform skipped. `mobile (ubuntu-latest)`, NDK 30.0.16248370: arm64-v8a 1,214,472 bytes, armeabi-v7a 851,252 bytes (0 store-multiple 16-byte loops), x86_64 1,217,088 bytes, each needing only `libc.so`, `libdl.so` and `libm.so`; host smoke test passed. `mobile (macos-latest)`: `iphoneos` 1,075,248 bytes and `iphonesimulator` 1,067,488 bytes, one system library each; host smoke test passed. `flutter (ubuntu-latest)` with `--android`, NDK 27.2.12479018: `PASS: Android libraries built; the JNI glue exports every Kotlin external fun`. |
| `bash scripts/check.sh` (Rust 1.97.0, Linux), netplay rejection reasons | Passed: 221 default + 281 all-feature lib tests, demo and diagnostic lines as expected, 23 libretro tests, C ABI smoke test, 5 offline rcheevos maps, `rc_client` award. `cargo +1.100.1 clippy --all-targets --all-features -- -D warnings` and `cargo check --all-targets --all-features` on the minimum Rust release then declared passed. |
| `bash scripts/check-flutter.sh` (Flutter 3.50.1, Linux host), netplay rejection reasons | Passed: 2,000 Android audio races, no analyzer issues, 11/11 Dart tests, including the new rejection test. Both headers are identical, and `keep_symbols.py --check` passed. |
| `a_refused_guest_learns_why` with the host reading the whole HELLO first; with the guest ignoring the reason byte | Fails in both: a shorter HELLO of another version got no answer; the guest read every reason as unknown, which also fails `netplay_compares_the_game_as_loaded`. |
| Android APK | **not run**: no app in this repository depends on the plugin. |

### 2026-12-10 · Review fixes: player callbacks, saves, plugin teardown, toolchain, damaged input, metadata

A repository review found memory-safety and save-data bugs on the threaded player and Flutter plugin path, overflows on damaged save states and cue sheets, and build and documentation drift. RetroPal is not on the player path: it loads `blastcore_libretro` through its own C frontend (`native/yage_*.c`), so the player and plugin fixes do not change RetroPal's build. In the core it loads, the changes are the damaged-input fixes (release output unchanged), the lint rewrites and the metadata.

- **Callback unregistration (player C API):** `smp_set_frame_callback` and `smp_set_present_callback` returned while a call of the old callback was still running, so callers that free the user data afterwards (`sega_ra_unload_game` and `sega_ra_destroy`, Android `nativeDetach`, iOS `detach`) could use freed memory. A scratch program saw the setter return mid-call in 100 of 100 attempts per callback, and 0 of 100 after the fix. Each callback now runs under its own lock (`Slot` in `src/player.rs`); a setter takes that lock before returning unless its thread is inside that callback, so a callback can still clear itself. `include/sega_player.h` (and its identical plugin copy) documents the guarantee and that the frame callback runs with the machine locked. The header change is comment-only, so the iOS symbol list is unchanged. Regressions: `player::tests::clearing_a_callback_waits_for_the_call_in_progress` (fails on the previous code) and `player::tests::a_frame_callback_can_clear_itself`.
- **Netplay guest battery saves:** a guest loads the host's state, battery RAM included, and closing the player then wrote that RAM over the guest's own `.srm` (a scratch program left the guest's file with 32,767 bytes of the host's data and none of its own). The session now records when a guest adopts the host's state (`Session::adopted_host_state`); from then on the player skips SRAM writes (`save_sram` returns true without writing, including on close) until a local `load_state` succeeds. Joining as a guest first writes the guest's own battery RAM, so progress made before joining is kept. Regression: `player::tests::netplay_guest_keeps_its_own_battery_save` (fails on the previous code). Limitation: a state saved on the guest during a session holds the host's battery RAM, and loading it later makes that RAM local again.
- **Toolchain:** `scripts/check.sh` failed on Rust 1.97 because Clippy's `needless_range_loop` flagged `src/chips/ym2413.rs` (CI passed on 1.100.1); the loop now iterates the patch bytes. `rust-version` said 1.85, but 1.87 fails with 23 errors (let-chains, `Default` for raw pointers), so it was raised to the first release that builds the crate in `Cargo.toml`, the README and `docs/SETUP.md`. CI gained an `msrv` job that ran `cargo check --locked --offline --all-targets --all-features` on that release. As first pushed, this change left the baseline failing, because Clippy enables lints gated on `rust-version` once it allows the feature they suggest: `collapsible_if` for let-chains and `manual_is_multiple_of` on 1.97, plus `chunks_exact_to_as_chunks` on CI's 1.100.1. Their 19 sites now use let-chains, `is_multiple_of` and `as_chunks`; `cargo clippy --all-targets --all-features -- -D warnings` passes on both releases (the CI run for the earlier push failed on the `type_complexity` lint above). The baseline still runs Clippy with warnings denied on the newest stable, so a later stable release can add lints that fail it.
- **Plugin teardown:** a `SegaView` sends `detach` without waiting, and `SegaPlayer.close()` freed the native player at once, so platform code could detach (and an attached view could stay registered on) a freed player; a RetroAchievements game left loaded made `RetroAchievements.dispose` call into a freed player. A package-internal `PlayerLinks` (`lib/src/lifecycle.dart`) now tracks attach/detach calls, attached textures and close hooks per player: `close()` unloads the RetroAchievements game, detaches remaining views and waits for every platform call before freeing; `loadGame` on a closed player throws. On Android, `on_error` started a detached reopen thread that `nativeAudioStop` did not wait for before freeing the audio struct (AddressSanitizer on a host harness with a fake AAudio reported a heap-use-after-free in `reopen`); stop now waits for outstanding reopen threads. Regressions: Dart `close waits for a view that is still detaching`, `close detaches a view still showing the player`, `closing the player unloads its game first` (all three fail on the previous Dart code) and `test/native/android_audio_race.c` (2,000 error/stop races under AddressSanitizer, run by `scripts/check-flutter.sh`). The plugin README no longer says RetroPal depends on the plugin.
- **Durable saves:** battery saves and `smp_save_state` files were written in place with `std::fs::write`, so a crash or power loss mid-write left a truncated file; and on mobile, battery RAM reached disk only on `close` or an explicit `saveSram()`, while Android and iOS can end a backgrounded app without closing it. Saves now go through `<file>.tmp`, `fsync` and a rename (plus a directory sync on Unix); `save_sram` copies the RAM under the machine lock and writes outside it. While a `SegaView` shows a player, an `AppLifecycleListener` writes battery saves when the app is paused. Regressions: `player::tests::battery_saves_are_replaced_whole` (a blocked temporary file must leave the previous save whole; fails on the previous code) and Dart `a view writes battery saves when the app is paused` (no save file with the previous `lifecycle.dart`).
- **Damaged input:** a mutation fuzzer over save states and ROMs (six systems; scratch harness, not in the repository) found that a damaged state can overflow the PSG band-limiter's sums (`src/chips/blip.rs`, 4 distinct panics in 9,000 states with overflow checks, none in release builds) and, once those were fixed, the DC blocker's (`src/chips/dc_block.rs`). The cue parser had the same class of bug: a negative or huge `mm:ss:ff`, or thousands of `PREGAP` lines, overflowed its frame arithmetic, which panics a debug build and gives a release build nonsense track offsets. The arithmetic of both filters now wraps explicitly, as a release build's already did, so release output is unchanged. The cue parser reads two-digit fields, as GPGX's does, and refuses a sheet whose sums overflow. Regressions: `chips::blip::tests::a_damaged_state_cannot_overflow`, `chips::dc_block::tests::a_damaged_state_cannot_overflow` and `scd::tests::damaged_cue_sheets_are_refused` (each overflows on the previous code).
- **Trace feature:** the `trace` feature's watch logs set their default file names with `std::env::set_var`, which is unsound once another thread can read the environment (a libretro frontend's or the player's); `Trace::open` now takes the default instead.
- **Metadata and docs:**
  - `packaging/blastcore_libretro.info` names Sega CD in `display_name`, `systemname` and `database`. It lists the three CD BIOS files as optional firmware and no longer says no BIOS is required. It now has `memory_descriptors = "true"`, since a Sega CD publishes memory maps.
  - `library_version` now comes from `CARGO_PKG_VERSION`. The crate is 0.2.0, the version the core has always reported, so the string RetroPal stores as `coreVersion` is unchanged (`0.2.0` before and after).
  - The libretro module doc no longer describes a Genesis-only core.
  - The README no longer calls the project a starter or presents the starter CLI machine's limits as the emulator's.
  - The M14k note no longer names the removed `Sms::access_offset`.
  - A `--features player` build no longer warns that `attach_cd` is unused.
- **RetroArch check:** `scripts/check-retroarch.sh` failed on every system with RetroArch 1.18.0, the Ubuntu 24.04 package, and also failed at `4ca94e6`. The causes were in RetroArch and the script, not the core:
  - RetroArch 1.18 clears the current core info when no info file matches the core's file name (`core_info_list_get_info`). A core loaded with `-L` from Cargo's output therefore counted as having no save states.
  - RetroArch 1.18 logs `Loading state "<path>"` without the colon the script looked for.
  - It sorts states into per-core folders by default.

  The script now installs the core as `blastcore_libretro` beside `packaging/blastcore_libretro.info`, which also tests the info file. It turns off state sorting and compression and accepts both log formats.

| Check | Observed result |
| --- | --- |
| `bash scripts/check.sh` (Rust 1.97.0, Linux) | Passed: `fmt`, Clippy with warnings denied, 216 default + 271 all-feature lib tests, 1 CLI test, demo `Steps=2 PC=0000000C D0=FFFFFFFF SR=2708`, diagnostic `Ticks=476 Steps=3 PC=00000020 D1=52555354 RAM=52555354`, 23 libretro tests, 25-symbol C ABI smoke test, all 5 offline rcheevos maps, `rc_client` award while the threaded player ran. Before this work it failed at Clippy on 1.97. |
| CI `baseline` workflow (GitHub Actions: Rust 1.100.1 on `ubuntu-latest` and `macos-latest`; `msrv` on the minimum release then declared) | Passed on the lint fix (`f319641`), all three jobs. On `3812754` and `6abf932` the Ubuntu baseline and `msrv` passed. The macOS job was cancelled after about 15 minutes in the queue, before any runner picked it up. The runs for earlier pushes of this branch failed at Clippy (`type_complexity`, then the MSRV-gated lints), as described above. |
| `cargo +1.100.1 clippy --locked --offline --all-targets --all-features -- -D warnings`; `cargo +1.100.1 fmt --all -- --check` | Passed locally on the final tree. |
| `cargo check --locked --offline --all-targets --all-features` on the minimum Rust release then declared | Passed. |
| `bash scripts/check-flutter.sh` (Flutter 3.50.1, Linux host) | Passed: `android audio: 2000 error/stop races passed` under AddressSanitizer, `flutter analyze` found no issues, 10/10 Dart tests. |
| Each new regression test against the code before its fix | Fails there, as noted in each item above; the AddressSanitizer harness reports a heap-use-after-free in `reopen` with the previous `sega_android.c`. |
| Mutation fuzzer with overflow checks (scratch harness; Mega Drive, Pico, Sega CD, Master System, Game Gear, SG-1000) | Before: 4 distinct panics in 9,000 damaged states, all in `blip.rs`; none in 6,000 damaged ROMs or in a release build. After: no panics in 9,000 damaged states (8,860 loaded and run); no panics in 1,800 damaged ROMs with a new seed, each loaded and run for 90 frames. |
| `scripts/check-mobile.sh`; `scripts/check-flutter.sh --android` | **not run**: this environment's network policy blocks the Android NDK download (`dl.google.com`). The JNI glue was instead type-checked against stub headers (clang `gnu11` and `c11`, gcc `gnu11`, `-Wall -Wextra -Werror`), and its audio stop path was run under AddressSanitizer with a fake AAudio. |
| `scripts/check-flutter.sh --ios`; iOS app builds | **not run**: they need macOS and Xcode. |
| `bash scripts/check-retroarch.sh` (RetroArch 1.18.0, Ubuntu 24.04 package, under Xvfb) | Passed with the script fix: RetroArch saved and loaded a state on each system. Sizes in bytes: Mega Drive and Pico 208,304; Master System and Game Gear 58,480; SG-1000 18,544; Sega CD 1,090,040. RetroArch's core info cache shows the new display name, system names, notes and three optional BIOS entries. |
| GPGX sweeps (`docs/DIAGNOSTICS.md`) | **not run**. The emulation changes are wrapping arithmetic that matches a release build's and lint rewrites with the same semantics; the libretro tests, C smoke test and RetroArch check pass. |
| RetroPal (`koundinyalanka1/yage`) build and tests | **not run**: RetroPal builds Blastcore's `main` (pinned at `4ca94e6`) and loads only the libretro core, so it picks up this work once the branch is merged and the pin is bumped (M14o). |

### 2026-12-06 · RetroPal quality plan (Steps 1–4) and T5 Android/iOS qualification

Completed all four implementation and simulator/emulator qualification slices of the RetroPal graphics, gameplay, and audio quality plan across Blastcore and RetroPal (`blastcore-integration`).

**Blastcore changes:**
- **Step 1 (M14k commercial verification):** verified `blastcore_render=single field` and `double field` against GPGX `51348f6` on Sonic 2 2-Player VS split-screen (1,350 frames) and Combat Cars (1,200 frames): 0 video, 0 audio and 0 RAM diffs.
- **Step 2 (filter/frame-time optimization):** replaced per-frame heap allocations in `src/libretro/ntsc.rs` (`render_into` stack buffers) and `src/libretro.rs` (`ghost_into`, `pack_frame_into`, zero-copy XRGB8888, tight RGB565/0RGB1555 `convert`); bit-exact via `core_hash`, reducing filter overhead by 28–33%.
- **Step 3 (controls & Lethal Enforcers II):** diagnosed the Lethal Enforcers II frame-803 RAM difference as a GPGX bug (`vdp_68k_irq_ack` ignores `int_level` and clears `hint_pending` on a level-2 EXT light-gun ACK), documented as Entry #8 in `docs/DIAGNOSTICS.md` with regression `genesis::tests::level2_ext_ack_preserves_pending_hint`. Updated `src/sms/mod.rs` (`title_device`) and `src/libretro.rs` (`port_device`) so `blastcore_gun_input=touchscreen` preserves auto-detected title light guns across generic single-player default port setup (`port 0 = JOYPAD` on SMS, `port 1 = NONE` on MD/Sega CD), with regression `touchscreen_preserves_title_light_guns_across_default_port_setup`. Added a static `V2_OPTIONS_INTL` pointer chain in `src/libretro/options.rs` so RetroPal's ELF binary option auditor resolves Blastcore's declared V2 options cleanly.
- **Step 4 (audio audit):** audited Sonic 2, Streets of Rage 2, Phantasy Star (SMS) and Sonic 1 (GG): 0 clipped samples, DC offset −0.2 to +0.9 LSB, RMS within +0.1 to +0.2 dB of GPGX.

**RetroPal (`blastcore-integration`) changes:**
- **Console options & input routing:** exposed `blastcore_render` (`single field` default / `double field`) on Mega Drive and `blastcore_gun_cursor` on Mega Drive and Master System (`lib/models/console_option.dart`), pushed `blastcore_gun_input` (`touchscreen` on mobile, `lightgun` on TV) in `lib/services/emulator_service.dart`, and synced `ios/RunnerTests/QualificationContract.json` and `ios/RunnerTests/RunnerTests.swift`.
- **Sega touchscreen pointer forwarding:** added `RETRO_DEVICE_ID_POINTER_COUNT`, enabled `RETRO_DEVICE_POINTER` on Ports 0 and 1 with multi-touch count (`1..16`) in `native/yage_input.c` and `native/yage_libretro.c` (covered by `native/test/test_run_frame_contract.c`), and added `mapScreenTouchToPointer` (letterboxing, custom crop, 0/90/180/270° rotation) plus `_SegaPointerOverlay` (below `VirtualGamepad`) in `lib/utils/graphics_quality.dart` and `lib/widgets/game_display.dart`.
- **Scaling & mid-game resolution sync:** honored `coreReportedAspectRatio` and added `allowAnamorphicInteger` (`320×448` / `640×224` integer scaling to match progressive `320×224` in Authentic Pixel mode) in `lib/utils/graphics_quality.dart` and `lib/widgets/game_display.dart` (`test/display_viewport_test.dart`). Fixed Android mid-game resolution tracking (`320×224 ↔ 320×448`, `640×224 ↔ 640×448`) in `native/yage_frame_loop.c` and `native/yage_video.c`.
- **iOS core-inventory fix caught in live simulator testing:** `ios/Runner/AppDelegate.swift` checked `FileManager.default.isExecutableFile` on embedded `*_libretro.framework` binaries, which returned `false` after iOS `installd` stripped `+x` (reporting `0 packaged cores` and hiding all games); fixed to check for a readable regular file (`dlopen` does not require `+x`), restoring all 14 packaged cores.

| Check | Observed result |
| --- | --- |
| Blastcore `bash scripts/check.sh` | Passed (`fmt`, Clippy 0 warnings, 213 default + 264 all-feature lib tests incl. loopback UDP netplay, 1 CLI test, release signatures, 23 libretro tests, 25-symbol C ABI smoke test, all 5 offline rcheevos maps, mock `rc_client` award). |
| Blastcore `bash scripts/check-mobile.sh` | Passed: `arm64-v8a` (1,210,608 B), `armeabi-v7a` (848,104 B, 0 store-multiple 16-byte loops), `x86_64` (1,215,408 B), `iphoneos` (1,074,176 B), `iphonesimulator` (1,066,432 B) and host smoke test. |
| RetroPal T4 host suites (`flutter test -r compact`, `ctest --test-dir build/native-test`, `python3 -m unittest discover -s scripts`, `build_ios_native.py check-inputs`) | Passed: 1,247/1,247 Flutter tests (incl. ELF binary option audits against rebuilt Blastcore `.so`s and viewport/pointer tests), 14/14 native CTest, 123/123 Python tests. |
| RetroPal T5 Android emulator (`pdfhelper_api36_16kb`, Android 16 API 36, `arm64-v8a`, 16 KiB pages, 1080×2400) | Passed across Sonic 2 (`320×224 ↔ 320×448` double-field in Auto Optimized & Authentic Pixel, plus Blargg NTSC Composite `640×224 ↔ 640×448`, 59.9 fps, 0.8–2.4 ms `retro_run`), Lethal Enforcers II (Justifiers Port B live tap tracking), Gangster Town (Light Phaser Port A live trigger & title entry), Phantasy Star (SMS+YM2413), Sonic 1 (GG `160×144` 6:5 PAR) and Bomb Jack (SG-1000). Native `53,267 Hz` (MD) and `44,744 Hz` (SMS/GG/SG) OpenSL ES with `SLPlaybackRateItf` elastic adaptation: 0 underruns, 0 overflows, 0 blit fails. |
| RetroPal T5 iOS simulator XCTest qualification (`RealRomQualificationTests/test_blastcore_libretro`, `testEveryBundledCoreHasAQualificationCase`, `AppleNativeLoaderTests`, `verify_app`) on iPhone 18 Pro and iPad Pro 13-inch (M5) | Passed 4/4 tests + `verify_app` on both simulators with updated `libyage_core.a` and local `blastcore_libretro.framework`: `md` Sonic 2 (`1,871`/`1,858` fps), `sms` Phantasy Star (`5,846`/`5,865` fps), `gg` Sonic 1 (`6,129`/`6,056` fps), `sg1000` Bomb Jack (`7,454`/`7,162` fps) — verifying all `QualificationContract.json` settings rows, SRAM, save states, 3-step rewind, RetroAchievements maps/unlocks/mastery and cheats. |
| RetroPal T5 live iOS app on iPhone 18 Pro (7 cases) & iPad Pro 13-inch M5 (4 clean cases) | Passed: `14 packaged cores` detected; Sonic 2 live mid-game transition `320×224 → 320×448` (`aspect=1.3061`) verified visually on both iPhone and iPad; Lethal Enforcers II & Gangster Town auto-preserved light guns with visible crosshairs; Phantasy Star, Sonic 1 (GG 6:5 PAR) and Bomb Jack ran cleanly. CoreAudio `AudioConverter`/`AudioQueue` ran natively (`53,267.0 Hz` MD and `44,744.3 Hz` SMS/GG/SG → `48,000.0 Hz`, `4 × 384` frames) with 0 errors, 0 queue reopens and 0 unhealthy heartbeats. |

**M14m decision:** core-side 44.1 kHz resampling is **not needed** based on T5 Android OpenSL ES and iOS CoreAudio results; revisit only if T6 physical 32-bit ARM TV testing shows OpenSL resampling overhead at 53,267 Hz.

**Not run:** T6 physical-device release qualification (physical arm64 Android phone, iPhone, iPad, Android TV including 32-bit ARM Sony BRAVIA BF1, physical Bluetooth/wired controller & TV D-pad routing, 30-minute thermal/A-V drift listening session, 10-minute two-device netplay), RetroPal `scripts/libretro_cores.json` pin bump + release `iphoneos` IPA export (pending Blastcore commit/push), `scripts/check-flutter.sh`, and `scripts/check-retroarch.sh` (Linux-only).

### 2026-12-06 · Double-field interlaced output (M14k)

Implemented Quality Plan Step 1 in the libretro core. Added the opt-in
`blastcore_render` option (`single field` default, `double field` opt-in) via
both `SET_VARIABLES` and `SET_CORE_OPTIONS_V2`, and read-only
`Vdp::interlaced()` / `Vdp::odd_field()` accessors (`src/genesis/vdp.rs`,
`src/libretro/options.rs`, `src/libretro.rs`).

When `blastcore_render=double field` is active on an interlaced Mega Drive or
Sega CD frame, `Session` weaves successive fields into a packed `w × (h * 2)`
buffer (even fields on rows `2*y`, odd fields on rows `2*y + 1`) for 448-line
(V28) or 480-line (PAL V30) output while preserving the original single-field
display aspect ratio across all five `blastcore_aspect_ratio` choices.
`max_height` remains `240` by default and switches to `480` (emitting
`SET_SYSTEM_AV_INFO` when toggled on at runtime) only when `double field` is
enabled on a Mega Drive/Sega CD session. Entering interlace, resizing (H32/H40,
V28/V30), resetting, loading a state/rewinding or toggling the option clears
the weave buffer and seeds both rows from the first incoming field so missing
opposite-field rows are never black or stale. Skipped frames do not overwrite
the weave buffer from stale `vdp.frame` pixels, and leaving interlace during a
skipped frame invalidates it. XRGB8888 without filters passes the weave buffer
directly; RGB565/0RGB1555, LCD ghosting, NTSC filtering (`640 × 448`) and light
gun crosshairs work on the doubled frame without mutating the persistent weave
buffer. No C ABI signature or save-state format changed. `tests/core_diff.c`
was extended to 480 lines and an optional `RENDER` environment variable.

| Check | Observed result |
| --- | --- |
| `cargo +stable test --locked --offline --features libretro --lib libretro::tests` | 22/22 pass, including three new authored IM2 pattern ROM tests (`double_field_interlace_weaves_both_field_orders_and_handles_mode_changes`, `double_field_preserves_aspect_audio_ram_replay_and_handles_skip_and_rewind`, `double_field_works_with_rgb565_ntsc_lcd_and_crosshairs`) verifying 6 distinct plane colours and an IM2 sprite across both field orders (`even->odd` and `odd->even`), H40/H32/IM1/progressive/PAL V30 (480-line) transitions, frameskip, rewind, identical display aspect/audio/RAM/state across modes, and RGB565+NTSC+LCD+crosshair output. |
| Differential against `local-media/gpgx_ref.dylib` (`51348f6`) with `tests/core_diff.c` on the authored IM2 pattern ROM (120 frames) | `RENDER="single field"`: 0 video, 0 audio, 0 RAM diffs (+0.1 dB). `RENDER="double field"`: 0 audio, 0 RAM diffs; Frame 2 (first interlaced frame) differs only on odd rows where Blastcore seeds the missing field instead of leaving black; Frames 3–120 (all 320×448 rows) have 0 pixel diffs. With scripted H40 → H32 → progressive → IM2 transitions (`INPUT="20-21:1;60-61:3;80-81:8"`): only the 4 initial entry/resize frames differ on seeded odd rows; all 116 steady-state frames match pixel-for-pixel. All five authored smoke ROMs match GPGX over 300 frames with `RENDER="double field"`. |
| `tests/core_hash.c` on the authored IM2 pattern ROM (120 frames, `HASH_STATE=1`) | Exact audio, memory and serialized-state hashes match frame-for-frame across `single field`, `double field`, and `double field` with `SKIP=3`. |
| Baseline checks (`scripts/check.sh` components + `cargo +stable test --locked --offline --all-features --lib udp_netplay_matches_offline_run` with loopback + Clippy across default/`libretro`/`all-features`) | Passed: `fmt`, Clippy 0 warnings, 212 default and 262 all-feature library tests (2/3 ignored), CLI tests and demo/diagnostic signatures, `irq_signature`, 22 libretro tests, 25-symbol C ABI smoke test (`max_height == 240` default), all 5 offline rcheevos maps, and the mock `rc_client` award. |
| `bash scripts/check-mobile.sh` | Passed: `arm64-v8a` (1,215,664 B), `armeabi-v7a` (849,020 B, 0 store-multiple 16-byte loops), `x86_64` (1,219,096 B), `iphoneos` (1,074,984 B), `iphonesimulator` (1,067,232 B) and macOS host smoke test. |

**Not run:** Sonic 2 split-screen motion and still capture (commercial ROM outside repo), exposing `blastcore_render` in RetroPal’s Mega Drive Console Options, RetroPal T4–T6 runs on Android emulator, iOS simulator, and physical Android phone, iPhone, iPad, and 32-bit ARM Android TV, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh` (Linux-only).

### 2026-12-06 · RetroPal quality plan

The [quality plan](#retropal-graphics-gameplay-and-audio-quality-plan) orders
the next slices and defines the comparisons for TV, Android and iOS.
Check: `git diff --check` passed. T5/T6 runtime qualification for this plan:
**not run**. An exploratory interlace smoke test reached 448 lines but failed
its expected row-colour check. The first implementation slice must establish
a known per-field reference before claiming correct field order.

### 2026-12-06 · Touchscreen light guns and Mega Mouse options (M14j)

The libretro core exposes `blastcore_gun_input`, `blastcore_gun_cursor` and
`blastcore_invert_mouse` through both option APIs. Select `touchscreen` to
aim and fire the Light Phaser, Menacer or either Justifier. Additional contacts
map to B (two), Start (three) and C (four). The declared default is `lightgun`.
A frontend that supplies no value gets GPGX's pointer fallback.

The Mega Drive and Sega CD select the gun from the international title in the
cartridge header or disc sector zero. A frontend can override port B. The game’s
calibration applies when the beam latches the HV counter. The optional blue and
red crosshairs follow the displayed aim through border cropping and NTSC scaling.
At the positive coordinate limit the beam reaches the end of the scanline or
frame, while the cursor centre stays visible on the last pixel.

| Check | Observed result |
| --- | --- |
| `bash scripts/check.sh` | Passed. 212 default and 259 all-feature library tests passed, plus the CLI test in both configurations. All 19 libretro tests, both diagnostic signatures, C ABI smoke, five offline rcheevos maps and the mock RA client passed. The UDP netplay test needed loopback access. |
| `bash scripts/check-mobile.sh` | Passed on arm64-v8a, armeabi-v7a, x86_64, iOS device, iOS simulator and macOS host. The host smoke test found all 25 expected exports. |
| `cargo +stable build --locked --offline --release --lib --features libretro,gpgx-parity --target-dir target/m14j-parity`, then `cc -std=gnu11 -O2 -Wall -Wextra -o target/m14j-diff tests/core_diff.c -ldl -lm` and `GUN_INPUT=touchscreen target/m14j-diff target/m14j-parity/release/libblastcore.dylib local-media/gpgx_ref.dylib "$rom" 3000` per local title | All five matched GPGX video for all 3,000 frames. Gangster Town (USA), Body Count (Europe) and Menacer 6-in-1 matched audio and RAM too. Rescue Mission (USA) matched RAM and differed in nine audio frames. Lethal Enforcers II (UJ) differed in 1,675 RAM snapshots starting at frame 803 and two audio frames. A native-lightgun probe with the same aim and trigger reproduced those counts. |

**Not run:** physical touchscreen and controller sessions, RetroArch gameplay,
and RetroPal device qualification. RetroPal still needs to send pointer events
for Sega games. The Lethal Enforcers II RAM difference remains open.

The preceding 8-bit parity sweep used 3,000 frames per ROM with its original
controller script. The archived `target/scratch/res/nmi_8bit.tsv` records
861/861 video and RAM matches, with 810 also matching audio. That full sweep
predates the touchscreen checks above.

### 2026-12-05 · Skipped frames run without drawing (M14k)

Scope: RetroPal sets `blastcore_frameskip=auto` for every Sega game, and its
frame loop also asks cores to drop video work through
`GET_AUDIO_VIDEO_ENABLE` when a device falls behind. Until now Blastcore drew
every skipped frame anyway, so skipping one saved almost nothing and frameskip
could not help a slow phone or TV box catch up; GPGX does save that time. Now
a skipped frame runs everything a game can observe and draws nothing. No C
ABI, build, export, core option or save-state format changed.

Changes:
- `src/genesis/vdp.rs`: with `skip_render`, a line runs only the sprite pass,
  for the collision flag and the masking the next line inherits, and the
  sprite search for the next line. The planes, the window, the compositing,
  HBlank palette remaps and partial-line blanking are skipped. Once the
  collision flag is set, no more sprite pixels are decoded until a status read
  clears it.
- `src/sms/vdp.rs`: likewise for Mode 4 and the TMS9918 modes. Sprites are
  decoded only until the first collision, and the background and the palette
  remap are skipped. The TMS9918 sprite pass no longer collects a list per
  line.
- `src/machine.rs`, `src/libretro.rs`: `Machine::set_draw`; `retro_run` runs a
  frame it skips without drawing it.
- `tests/core_hash.c`, `scripts/check-exact.sh`: `SKIP=k` turns video off on
  every frame but each k-th, and `HASH_STATE=1` hashes the whole serialized
  state after every frame
  ([DIAGNOSTICS.md](docs/DIAGNOSTICS.md#exact-comparison-between-builds-scriptscheck-exactsh)).
- Tests: one per VDP (a line with two overlapping sprites and an overflow,
  drawn and skipped, gives byte-identical VDP state and leaves the skipped
  picture untouched); one per machine (Mega Drive, Master System, Game Gear,
  SG-1000: 180 frames, two in three skipped, with identical save states and
  audio on every frame and an identical picture on every shown frame); the
  libretro frameskip test now checks that a skipped `retro_run` does not draw.
- 3-D glasses games show the previous picture on their left-lens frames, so
  in those games every frame the frontend runs is drawn (a test covers it).

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --features libretro --lib -- skipped glasses frameskip` | 7 pass: both VDP tests, both machine tests, both 3-D glasses tests and the libretro frameskip test. The 3-D glasses test fails without its fix. |
| `bash scripts/check-exact.sh <398 ROMs> 3000` against `fbf1de6` (the 2026-12-05 sample: 253 Mega Drive, 61 Master System, 59 Game Gear, 25 SG-1000) | 398 of 398 identical: shown frames, audio and memory are unchanged. |
| `SKIP=3 HASH_STATE=1 bash scripts/check-exact.sh <398 ROMs> 3000` | 395 of 398 identical: on every frame the audio and the whole serialized state match a build that draws every frame, and so does the picture of every shown frame. The three that differed in video only were 3-D glasses games (`Poseidon Wars 3-D`, `Space Harrier 3-D`, `OutRun 3-D`), fixed as above; with the fix all seven 3-D games in the test set are identical with `SKIP=3` and `SKIP=2`. |
| `SKIP=7 HASH_STATE=1 bash scripts/check-exact.sh <40 Master System and Game Gear ROMs> 3000` | 40 of 40 identical with six frames in seven skipped. |
| Negative control: the same check with the sprite pass removed from skipped Mega Drive lines | 16 of 20 ROMs differ in state within 1,500 frames, so the check detects a lost collision flag or sprite mask. |
| `tests/core_bench.c`, 3,000 frames after 3,000 frames of play, idle machine | Milliseconds per skipped frame, before → after (GPGX `51348f6` in brackets): `Sonic the Hedgehog 2` 0.603 → **0.442** (0.202); `Phantasy Star IV` 0.516 → **0.386** (0.174); `Gunstar Heroes` 0.548 → **0.437** (0.208); `Ranger-X` 0.615 → **0.461** (0.214); `Sonic the Hedgehog 3` 0.628 → **0.468** (0.221); `Streets of Rage 2` 0.609 → **0.440** (0.210); `Vectorman` 0.549 → **0.383** (0.184); `Virtua Racing` 0.763 → **0.660** (0.457); Master System `Sonic` 0.284 → **0.228** (0.036); Game Gear `Sonic` 0.330 → **0.249** (0.043); SG-1000 `Flicky` 0.264 → **0.231** (0.030). Shown frames cost the same as before. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 161 default and 203 all-feature tests, release build, CLI signatures, 17 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, the test-set sweep | **not run**: no build, export, option or C ABI change, and shown frames are bit-identical to `fbf1de6`. |

Limitations: a skipped frame leaves the last drawn picture in the frame
buffer, which libretro frontends do not show (the core passes no pixels).
The LCD ghosting filter blends shown frames only, as before. The threaded
player (feature `player`) still draws every frame, rollback replays included.
A skipped Mega Drive frame still costs about twice GPGX's; the remaining time
is in the CPUs, the sound chips and the scheduler.

### 2026-12-05 · Virtua Racing's SVP chip (M14i)

Scope: Virtua Racing is the only cartridge with Sega's SVP chip, a Samsung
SSP1601 DSP that draws the 3-D scene. Without it the game diverged from GPGX
at frame 34 (RAM) and 41 (video) in `tset2`, and the race view stayed empty.
The chip is written independently from notaz's hardware notes
(`svpdoc.txt`); GPGX `51348f6` is the behavioural reference for when the DSP
runs. Host: macOS on Apple silicon. No C ABI, build, export or core option
changed.

Changes:
- `src/genesis/svp.rs` (new): the SSP1601 interpreter (registers, 6-level
  stack, pointer registers with modulo modifiers, multiply-accumulate, calls
  and conditional branches, accumulator shifts, negation and absolute value),
  its 1 KiB instruction RAM and 128 KiB DRAM, and the memory controller
  (PM0–PM4 reads and writes of DRAM with auto-increment and overwrite mode,
  cell-arranged writes, instruction-RAM writes and ROM reads, programmed
  through PMC). The 68000 sees the DRAM at `$300000–$31FFFF`, its cell views
  at `$390000` and `$3A0000`, and XST and the status register at
  `$A15000–$A15004`.
- Timing follows GPGX: after the CPUs finish each line, the DSP runs 800
  instructions, and a taken jump costs one more. The four polling loops at
  DSP addresses `$400`, `$42A`, `$2789` and `$C28F` park it until the 68000
  writes XST or a non-zero word to `$30FE06` or `$30FE08`.
- `src/genesis/mod.rs`: the chip is present when the header has `SV` at
  `$1C8`. The 68000 bus, VDP DMA, reset, the line schedule and save states
  are connected to it.
- `src/genesis/vdp.rs`: a VDP DMA from the SVP's address range skips its first
  destination word and loses its last source word, as one from Sega CD word
  RAM does (`skip_first_dma_word`).
- Save states: the Mega Drive state keeps the v17 magic. A Virtua Racing state
  ends with the SVP block (342,537 B in all), and a Virtua Racing state saved
  before this slice is rejected. Other games' states do not change.

| Check | Observed result and remaining limitation |
| --- | --- |
| `cargo +stable test --locked --offline --lib svp` | 16 pass. Fourteen are DSP and bus unit tests. Two are machine tests: a command and a DRAM result passed between the 68000 and the DSP, including a state round trip and a rejected truncated state; and a DRAM DMA that reaches VRAM one word late. |
| `target/core_diff <Blastcore> <GPGX 51348f6> "<rom>" 10000` for `Virtua Racing (U)`, `(E) [!]` and `(E) [a1]` | All three are identical to GPGX on every one of 10,000 frames of scripted play: 0 video, 0 audio and 0 RAM frames differ (gain 0.3 dB). Before: `v@41 r@34`. |
| `bash scripts/check-exact.sh <397 ROMs> 3000` (the 2026-12-05 sample without Virtua Racing) against `dd6985c` | 397 of 397 identical on every frame: no other game changed. |
| `tests/core_bench.c`, `Virtua Racing (U)` | 0.771 ms per frame (GPGX 0.498); state save 26 µs, load 42 µs. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), 157 default and 198 all-feature tests, release build, CLI signatures, 17 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, the test-set sweep | **not run**: no build, export, option or C ABI change. `tset2` predates this slice; the next sweep includes it. |

Limitations: the DSP's timing is GPGX's model, a fixed 800 instructions per
line with idle loops recognised by address, not a measured SSP1601 timing.
Virtua Racing needs nothing more, but another SVP program would need its own
idle addresses. The DSP fetches its program from a copy of the first 128 KiB
of ROM, taken at load and reset, so a ROM cheat there reaches it only after a
reset. No result from a real console has been compared.

### 2026-12-05 · Mega Drive frame time halved with identical output (M14k)

Scope: RetroPal runs on low-end Android phones and 32-bit ARM TV boxes and
saves a rewind state every 5 frames, so the cost of a frame decides which
devices play at full speed. At `d261e77` a Mega Drive frame cost 4–5 times
GPGX's and a Master System frame 5 times. This slice lowers that cost without
changing a single output bit. Host: macOS on Apple silicon, Rust 1.100.1. No C
ABI, build, export, core option or save-state format changed.

Changes:
- Mega Drive VDP (`src/genesis/vdp.rs`): the planes, the window and the
  sprites fetch each cell row once as one 32-bit word (horizontal flip by
  nibble reversal) instead of decoding every pixel; the planes render in runs
  of constant vertical scroll; the compositor looks up the line's normal,
  shadow and highlight colours once per line.
- libretro (`src/libretro.rs`): XRGB8888 output without the NTSC or LCD
  filter hands the machine's frame buffer to the frontend instead of copying
  it (the lifecycle guard keeps the machine unchanged during the callback);
  the conversions reuse one buffer.
- Mega Drive bus (`src/genesis/{cart,mod}.rs`): 16-bit cartridge reads take one
  access for ROM, banked ROM and SRAM; board areas (EEPROM, J-Cart) keep the
  byte path. The interrupt acknowledge works out its E-clock phase only when
  an interrupt is taken.
- YM2612 (`src/chips/ym2612.rs`): operator output reads the shared tables
  without copying them, and the SSG-EG update borrows the operator.
- Master System family (`src/sms/{mod,vdp}.rs`): bank offsets are computed on
  bank-register writes instead of a modulo per ROM read; Mode 4 tiles and
  sprites fetch their four bitplanes once; the line's palette remap uses a
  33-entry table.
- New optional tools: `scripts/check-exact.sh` with `tests/core_hash.c` (exact
  per-frame comparison with another revision) and `tests/core_bench.c` (frame,
  state save and state load time), documented in
  [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md#exact-comparison-between-builds-scriptscheck-exactsh).

| Check | Observed result and remaining limitation |
| --- | --- |
| `bash scripts/check-exact.sh <list> 3000` on 398 ROMs sampled from the local test set (253 Mega Drive, 61 Master System, 59 Game Gear, 25 SG-1000) | **398 of 398 identical** to `d261e77` on every frame: picture bytes, audio samples, `SAVE_RAM`, `SYSTEM_RAM` and `VIDEO_RAM`, under `core_diff`'s controller script. |
| `REWIND=900,2700 bash scripts/check-exact.sh <40 Master System and Game Gear ROMs> 3000`; `STATE_EVERY=5 bash scripts/check-exact.sh <20 ROMs> 3000` | 40 of 40 and 20 of 20 identical: rewinding and a save-and-load every 5 frames (RetroPal's rewind interval) reproduce the base build exactly. |
| `BASE=317345d bash scripts/check-exact.sh <20 ROMs> 600` | The tool reports differences: 20 of 20 differ from the older commit (`Burning Force` `video@455`, the Slice 4 fix). |
| `tests/core_bench.c`, 3,000 timed frames after 3,000 frames of play, idle machine | Milliseconds per frame with video, `d261e77` → now (GPGX `51348f6`): `Sonic the Hedgehog 2 (JUE)` 1.135 → **0.601** (0.257); `Phantasy Star IV` 1.009 → **0.522** (0.212); `Gunstar Heroes (U)` 1.000 → **0.566** (0.269); `Ranger-X (U)` 1.135 → **0.628** (0.325); `Sonic the Hedgehog 3 (U)` 1.230 → **0.674** (0.309); `Streets of Rage 2 (U)` 1.156 → **0.634** (0.291); `Vectorman (U)` 1.045 → **0.546** (0.247); Master System `Sonic the Hedgehog (USA)` 0.341 → **0.306** (0.063); Game Gear `Sonic The Hedgehog (U) (V1.0)` 0.370 → **0.340** (0.068). Mega Drive states: save 6–11 µs, load 14–21 µs (208,276 B); Master System and Game Gear: 3 µs and 7 µs (58,454 B). Neither `load_state` copies the cartridge ROM, so the M14k state-load item is done. |
| Profile (`sample`, Sonic 2, after the change) | VDP 28 %, 68000 and its bus 28 %, YM2612 15 %, scheduler and mixing 15 %, Z80 10 %. The Mega Drive is still about 2.2 times GPGX per frame and the Master System family about 5 times; "no video" costs the same as a full frame because skipped frames are still rendered (the M14k render skip). Timings are from one Apple silicon host; phones and TV boxes are slower in proportion and are measured in T6. |
| `bash scripts/check.sh` | Baseline passed: formatting, Clippy (all targets and features), default and all-feature tests, release build, CLI signatures, 17 libretro tests, the 25-symbol C ABI smoke test, 5 rcheevos maps and the `rc_client` award. |
| `scripts/check-mobile.sh`, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh`, the test-set sweep | **not run**: no build, export or option change, and the output is bit-identical to `d261e77`, so the `tset2` results stand. |

### 2026-12-05 · Commercial re-comparison sweep (`tset2` vs `tset1`)

Scope: full 3,154-ROM commercial differential sweep (`tset2`) against GPGX
`51348f6` at 10,000 frames per ROM, measuring commercial triage Slices 1–5 and
M14h (I2C EEPROM + Codemasters J-Cart) against `tset1`. Host: macOS on Apple
silicon. No code, C ABI, build, export, option or save-state format changed.

| Check | Observed result and remaining limitation |
| --- | --- |
| `BASE=tset1 bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 tset2` | Completed across all 3,154 ROMs (`target/sweep_tset2_{md,sms,gg,sg}.tsv`). **Totals (`tset1` → `tset2`):** identical **890 → 1,263 (+373)**, video **2,392 → 2,501 (+109)**, audio **1,072 → 1,494 (+422)**, RAM **1,950 → 2,004 (+54)**, mean gain **+0.12 dB**, **0 Blastcore crashes** (all 12 failures are the same GPGX `SIGSEGV` crashes). **Regressions:** **0 video regressions** and **0 RAM regressions** across all four systems; the 54 earlier audio lines (45 MD, 4 SMS, 5 GG, 0 SG) stem from `core_diff.c`'s shift to audible-band (50 Hz–16 kHz) level measurement and typically accompany large drops in total differing audio frames (e.g. `Mario Lemieux Hockey` 304 → 14, `Double Dragon` 28 → 4). Only **9 video-only / video+audio-only ROMs** remain across all 3,154 titles (4 MD, 2 SMS, 3 GG, 0 SG). Per-system breakdown, RetroPal qualification title status and ordered next steps are recorded in the [continuation point](#release-path-and-continuation-point). **Not run:** `scripts/check-controls.sh` (`SAMPLE=160`), RetroPal pin bump & T3–T6 device qualification, `scripts/check-flutter.sh`, `scripts/check-retroarch.sh` (Linux-only), live RetroAchievements. |

### 2026-12-04 · Commercial test-set triage (`tset1`, Slices 1–5) and M14h EEPROM / J-Cart

Scope: root-cause fixes from the 3,154-ROM `tset1` differential sweep across
SG-1000 video, audio comparison & YM2413/Z80 sound timing, Mega Drive VDP /
DMA / 68000 interrupt & `STOP` timing, and M14h Mega Drive I2C serial EEPROM +
Codemasters J-Cart + cartridge SRAM overrides. Host: macOS on Apple silicon,
Rust/Cargo 1.100.1, Apple clang 21.0.0. No C ABI signature or RetroPal
`blastcore_*` core option key/value changed; Mega Drive save states moved from
v16 to v17 (with v12–v16 backward-compatible loaders).

| Slice / Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Slice 1 (SG-1000 TMS9918 video): fixed RGB565 channel quantization in `tests/core_diff.c` and `TMS[13]` (`0xc95bba` → `0xc95bb4`) in `src/sms/vdp.rs`. | `BASE=tset1_sg bash scripts/sweep-gpgx.sh ~/Downloads/retropal_test_roms/sg 10000 sg_t1` | All 68 SG-1000 ROMs: identical **6 → 22**, video **6 → 26**, **0 video-only failures remain**. |
| Slice 2 (12 Mega Drive `CRASH 139` exits): isolated all 12 crashing ROMs under Blastcore vs `local-media/gpgx_ref.dylib`. | Individual `core_diff` / standalone core runs on the 12 ROMs | Confirmed **0 crashes in Blastcore** across all 3,154 ROMs; all 12 `SIGSEGV` exits occur inside GPGX `51348f6`. |
| Slice 3 (Audio clusters): `tests/core_diff.c` now computes `measure()` level in dBFS from audible-band (50 Hz–16 kHz) Parseval power, eliminating ultrasonic PSG period-0/1 false positives; `src/chips/ym2413.rs` upgraded to 16-bit fractional phase (`& 0x03ff_ffff`, `>> 16`), fixed `EG_INC` row 1, hardware OPLL `clock()` order, 210-step `LFO_AM`, carrier Damp phase reset and key-off transition (`attenuation >= 124`); `src/genesis/mod.rs` (`z80_bus_access`) applies `3 * 15` MCLK wait (and `dma_end`) to `z80_cycle` immediately during Z80 68k-bus reads/writes. | `cargo +stable test --locked --offline --lib -- ym2413`; 10,000-frame `core_diff` on all 26 SMS audio-only ROMs and targeted MD ultrasonic / Z80-bus ROMs | Ultrasonic false positives eliminated (`F-22 Interceptor` 4/4 `1647@4 → 0@0`, `Scooby Doo` `538@18 → 0@0`, `Road Blasters` `61@29 → 0@0`, `Batman & Robin` `305@18 → 33@833`). All 26 SMS audio-only ROMs @ 10,000 frames: differing audio frames dropped **4,376 → 871 (−80.1%)**, 5/26 now 100% identical. `X-Men 2 - Clone Wars`: `a=203@158 → a=118@1693` (0 diffs frames 1–1,692). Documented upstream GPGX `51348f6` YM2612 frame-boundary sample slip (`core/sound/sound.c:477-520`) in `docs/DIAGNOSTICS.md`. |
| Slice 4 (Frame-240 input, early RAM & video-only clusters): `src/genesis/mod.rs` (`mem_dma`) passes DMA chunk end cycle to `vdp.dma_word(w, end)`; `src/genesis/vdp.rs` initializes `odd = true` on interlace entry so the first field is even (`odd = false`), and mid-line display toggles remap pixels via `remap_line_pixels`; `src/genesis/mod.rs` (`run_until`) wakes `STOP` at exact `target` MCLK without 28-MCLK overshoot and advances `prev_start` by variable-cycle instruction length (`var_cycles * 7`) across `irq_hold` before E-clock waits. | 5 new unit tests in `src/genesis/tests.rs`; `core_diff` on affected commercial ROMs (2,000–10,000 frames) | `World Cup Soccer` & `World Cup Italia 90` @ 10,000 frames: `v=5@385 / v=4@381 → v=0@0 a=0@0 ram=0@0`; `Censor 3D Demo` & `Censor C64 Picture Demo` @ 1,000 frames: `v=8483@20 → 0@0`; `Burning Force` @ 2,000 frames: `v=9506@455 → v=0@0 ram=0@0`; `Traysia` @ 2,000 frames: `ram=732@240 → 0@0`; `Fatman (J)` @ 2,000 frames: `v=6@735 a=1@473 → v=0@0 a=0@0` (`dmclk=+0`); `Another World` & `Out of this World` @ 2,000 frames: `a@13/14 ram@7/8 → v=0@0 a@1444/1467 ram@1434/1473`. Documented upstream GPGX Z80 `INI`/`IND`/`INIR`/`INDR` +4 T-state double-count (`King's Quest (USA).sms`) and Musashi `M68K_CHECK_PC_ADDRESS_ERROR OPT_OFF` (`Prince of Persia [T+Rus]`) in `docs/DIAGNOSTICS.md`. |
| Slice 5 (M14h · Mega Drive I2C serial EEPROM, Codemasters J-Cart & cartridge SRAM DB): implemented `EepromI2c` (`X24C01`, `X24C02`, `24C02`, `24C04`, `24C08`, `24C16`, `24C65`) backed by `Cart::sram` (`SAVE_RAM`), all five board mappers (`Ea`, `Sega`, `Acclaim16M`, `Acclaim32M` with `$200000` bankshift, `Codemasters` with J-Cart `$380000-$3FFFFF` extra 3-button pads), all 33 I2C/J-Cart database entries + header fallback + SRAM-hack guard, and cartridge SRAM overrides (`src/genesis/{cart,io,mod}.rs`, `src/libretro.rs`). Bumped Mega Drive state to v17 (`SMGEN\x00\x00\x11`) with v12–v16 compatibility. | 4 new unit tests in `src/genesis/tests.rs` (40/40 Genesis tests pass); 2,000-frame `core_diff` on 25 commercial EEPROM & J-Cart ROMs | All 25 commercial EEPROM/J-Cart ROMs eliminated early EEPROM/J-Cart hangs/crashes: 23/25 `v=0@0`, 8/25 100% identical (`Blockbuster Competition 2`, `Frank Thomas Big Hurt Baseball`, `NFL Quarterback Club`, `Mega Man - The Wily Wars`, `NHLPA NHL '93`, `Rings of Power`, `Pete Sampras Tennis`, `Pete Sampras Tennis 96`), and `Micro Machines 2/96/Military`, `Brian Lara Cricket / 96`, `Shane Warne Cricket`, `Super Skidmarks`, `Wonder Boy in Monster World (UE)` all `v=0@0 ram=0@0`. |
| Verification (`Slice 6`): full baseline, mobile artifacts, cheat differential, smoke ROMs, and 127-ROM homebrew sweep. | `cargo +stable fmt --all -- --check`; `cargo +stable clippy` (default, `libretro`, `player`, all-features); default tests (141+1, 2 ignored) & all-features tests (182+1 incl. `udp_netplay_matches_offline_run`, 3 ignored); release build; CLI demo/diagnostic signatures; `irq_signature`; `scripts/check-libretro.sh`; `scripts/check-rcheevos.sh`; `scripts/check-ra-client.sh`; `scripts/check-gpgx-cheats.sh`; `scripts/check-mobile.sh`; 300-frame `core_diff` on all five smoke ROMs; `QUIET=1 BASE=hb_p5 bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_s5` | All Clippy subsets 0 warnings; all unit, CLI, 17 libretro, 25-symbol C smoke, 5 rcheevos maps, `rc_client` award (frame 59), and 140,256 GPGX cheat codes pass. `check-mobile.sh` passes on arm64-v8a (1,120,120 B), armeabi-v7a (788,396 B, 0 store-multiple loops), x86_64 (1,122,584 B), iphoneos (984,656 B), iphonesimulator (976,192 B) and host. All five smoke ROMs (`genesis`, `sms`, `gg`, `sg`, `pico` with `CONTROLS=off`) match GPGX 100% (0 diffs, +0.1 dB). `hb_s5` homebrew sweep: **89/127 identical** (46/62 MD, 43/65 SMS; +11 vs `hb_p5`), **100/127 video**, **103/127 audio** (+13 vs `hb_p5`), **96/127 RAM**, 0 failures, +0.1 dB gain. One earlier audio line (`projectmd.bin` 1106 → 569) is a 13.3 kHz hi-hat sitting at 3.13 dB vs the 3.0 dB `AUDIO_DB` threshold under in-band `measure()` (0 video/RAM diffs). **Not run:** `scripts/check-flutter.sh`, `scripts/check-retroarch.sh` (Linux only), `m68000_vectors` (not fetched), live RetroAchievements, and full commercial `tset2` sweep (ready for user). |

### 2026-12-04 · Full repository audit and five-phase bug-fix pass

Scope: comprehensive audit and phase-by-phase bug fixes across sound chips,
CPUs and state serialization, Mega Drive/Genesis, 8-bit SMS/Game Gear/SG-1000,
Sega CD, cheats, libretro, the threaded player and rollback netplay. Host:
macOS on Apple silicon, Rust/Cargo 1.100.1, Apple clang 21.0.0. No C ABI
signature or RetroPal `blastcore_*` core option key/value changed.

| Phase / Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Phase 1 (Sound chips & audio): added integer Kaiser-sinc BLEP (`src/chips/blip.rs`, 32-tap 64-phase, `DELAY = 15`) and stereo `blip::Delay` aligning FM/CD with PSG; fixed YM2612 shared address latch, SSG-EG, LFO AM/PM, CSM/Ch3, key-on/off and reset (`src/chips/ym2612.rs`); fixed YM2413 address masking, percussion channels, sustain/release and modulator freeze (`src/chips/ym2413.rs`); fixed PSG edge cases (`src/chips/psg.rs`); updated Mega Drive state to v16 and SMS state to v10 (with legacy loaders). | `cargo +stable test --locked --offline --lib -- blip ym psg`; `QUIET=1 BASE=hb_head bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_p1` | Homebrew audio: MD 31 → 40 (+9), SMS 46 → 50 (+4); total identical 37 → 45 (+8), 0 failures. Three marginal single-frame note-attack audio shifts (`msa`, `gotris`, `waimanu`). |
| Phase 2 (CPUs & state reader): guarded `StateReader` against huge length overflow (`src/state.rs`); fixed 68000 68020-only `CMPI`/`TST` PC-relative rejection, `CHK` flags/timing, `MOVEM` predecrement/postincrement, double-fault halt, `STOP` trace/wakeup, trace timing and aborted-trap trace suppression (`src/cpu/m68000.rs`); fixed Z80 `SCF`/`CCF` X/Y flags, bounded `DD`/`FD` prefix chains and `base_cycles` (`src/cpu/z80.rs`). | `cargo +stable test --locked --offline --lib -- m68000 z80 state`; `ZEX=local-media/z80emu/testfiles/zexall.com cargo +stable test --locked --offline --release --lib z80_zex -- --ignored`; `hb_p2` sweep | All unit tests pass; ZEXALL 67/67 groups OK; `hb_p2` 0 regressions. SingleStepTests/m68000 (`m68000_vectors`) **not run** (not fetched). |
| Phase 3 (Mega Drive / Genesis): fixed cartridge header/SRAM write-protect/bank mirroring (`src/genesis/cart.rs`); fixed I/O serial registers, 16-bit port reads without double-reading and Z80 bus access while in reset (`src/genesis/io.rs`, `src/genesis/mod.rs`); fixed VDP HBlank display-enable redraws, early CRAM/VSRAM redraws, 2-cell VScroll left-column quirk, Plane A Window Bug, Interlace HV counter, sprite Y internal-table copy and VDP IRQ ack/reset (`src/genesis/vdp.rs`); added `Scd::main_peek8`. | `cargo +stable test --locked --offline --lib genesis`; `QUIET=1 BASE=hb_p2 bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_p3` | MD video 49 → 54 (+5), MD identical 32 → 35 (+3), 0 regressions. All five previously open MD video-only homebrew titles (`fixitfelixjr`, `mega-cheril-perils`, `papicommandoremix`, `shatteringjaws`, `tgunii`) are now 0-diff in video. |
| Phase 4 (SMS / Game Gear / SG-1000): fixed Mode 4 active height decode (192/224/240), fine HScroll left-column blanking and column-24 VScroll lock, double-buffered sprite parsing, cycle-accurate `SCOL` (`read_status_at`), HBlank R1–R5/R7 redraws/remapping, full TMS9918 7-mode pipeline with transparent color-0 sprites and SG-1000 4K/16K VRAM swizzle, line-IRQ counter, Mark III VDP (`Vdp::new_mark3`), SMS state v11 (`src/sms/vdp.rs`); fixed per-console port decoding (SG-1000/Mark III/JP SMS/GG), Codemasters initial banks and `$A000-$BFFF` cart RAM, Sega `$FFFC` cart RAM/bank shift, `Sms::reset()`, last-wins ROM cheat lookup, and `Setup::console` preservation (`src/sms/mod.rs`, `src/machine.rs`, `src/libretro/options.rs`). | `cargo +stable test --locked --offline --lib sms`; `QUIET=1 BASE=hb_p3 bash scripts/sweep-gpgx.sh local-media/roms/sms 10000 hb_p4_sms` | SMS identical 13 → 43 (+30), SMS video 14 → 46 (+32), SMS RAM 44 → 45 (+1), 0 regressions. Catalogued four proven upstream GPGX `51348f6` bugs/omissions (`scorpionilluminati.bin`, Z80 `R++` on INT/NMI, `io.sms`, `gemitas.sms`) in `docs/DIAGNOSTICS.md`. |
| Phase 5 (Sega CD, RF5C164, cheats, libretro, player, netplay): fixed RF5C164 reset pan, unused-reg reads, immediate `ST`/`ON` addr reload and loop behavior (`src/chips/rf5c164.rs`); implemented Sega CD Main 1M Cell and Sub 1M Dot views (with PM priority), Sub `$FF8002` `wp` protection, `$FF8001` peripheral reset, Stopwatch read/clear, `$FF8033` L1-only pending clear, CDC DMA halting on BUSREQ/Main Word RAM, constant 2,352-byte CD-DA save-state size, `CD_SCAN`, CUE BOM/blank lines/`INDEX 00`, and Sega CD `SAVE_RAM` BRAM + 256 KiB RA Word RAM (`src/scd/{cd,gfx,mod}.rs`, `src/machine.rs`); fixed SMS RAM cheat mask and SCD 1M Word RAM cheat translation (`src/cheats.rs`); parked resized RAM buffers across option rebuilds (`retired_mem`), wired Sega CD option rebuilds, fixed SMS Master Tap / MD Mega Mouse user indexing and button/clamp mapping, preserved 4-Way Play on Port 1 `DEVICE_JOYPAD`, added `retro_unserialize` zero-padded legacy buffer support and `retro_reset` cleanup (`src/libretro.rs`); fixed `Player::drop` lost-wakeup deadlock, `Audio::read` underrun phase reset, dotted `.srm` filenames, oversized relay packet drops, overflow guards and active-netplay local mutation guards (`src/player.rs`); validated `WELCOME` state length, rejected spoofed guest input origins / `start + count` overflow, extended multi-guest sync timeout and checked `resimulate` `load_state` (`src/netplay.rs`). | `cargo +stable clippy` (default, `libretro`, `player`, all-features); `cargo +stable test` (130+1 default, 171+1 all-features incl. `udp_netplay_matches_offline_run`); `bash scripts/check-libretro.sh`; `bash scripts/check-rcheevos.sh`; `bash scripts/check-ra-client.sh`; `bash scripts/check-gpgx-cheats.sh`; `bash scripts/check-mobile.sh`; `QUIET=1 BASE=hb_head bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_p5`; 300-frame `core_diff` on all five authored smoke ROMs | All Clippy subsets 0 warnings; all 171 all-feature tests + CLI signatures + 17 libretro tests + 25-symbol C smoke test + all 5 rcheevos maps + `rc_client` award (frame 69) + 140,256 GPGX cheat codes pass. `check-mobile.sh` passes on arm64-v8a (1,092,256 B), armeabi-v7a (770,556 B, 0 store-multiple loops), x86_64 (1,093,728 B), iphoneos (967,696 B), iphonesimulator (959,104 B) and host. Final `hb_p5` homebrew sweep: **78/127 identical** (35/62 MD, 43/65 SMS), **100/127 video**, **90/127 audio**, **96/127 RAM**, 0 failures, +0.2 dB gain. All five smoke ROMs (`genesis`, `sms`, `gg`, `sg`, `pico` with `CONTROLS=off`) match GPGX 100% over 300 frames (0 video, 0 audio, 0 RAM diffs, +0.1 dB). **Not run:** `scripts/check-flutter.sh` (`flutter` not in PATH), `scripts/check-retroarch.sh` (Linux only), `m68000_vectors` (not fetched) and `scripts/sweep-test-set.sh` (ready for user). |

### 2026-12-04 · Sound chips at the access time and the SG-1000 PSG (M8t)

Scope: Mega Drive sound timing, the PSG's power-on state and noise sync, the
SG-1000's discrete PSG and the Mega Drive save format. Host: macOS on Apple
silicon. No C ABI, build, export or core option changed. The local GPGX source
(`local-media/gpgx`) was read as a behavioural reference for its sound
timing.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Mega Drive: a `SoundClock` runs the YM2612 and the PSG to the access time before every write to either chip, every YM2612 status read and every Z80 reset, as GPGX's `fm_update` and `psg_update` do. Before, both ran once per line after both CPUs, so every write took effect at the line's start, only a line's last DAC value was heard and the timer flags were up to a line late. YM2612 samples start every 1,008 master clocks and PSG ticks come every 240, both from power-on, and an access affects the ones from its time on. Each output sample is mixed once both chips have passed it. The 68000's accesses are at the instruction's start, as GPGX counts its cycles after the instruction. | `cargo test --offline --lib sound_chips`: a DAC write during a sample takes effect at the next one, and a write at a sample's start at that sample; a PSG write runs the ticks before it. `BASE=hb_psg bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_snd` | Mega Drive homebrew: 31 of 62 ROMs match GPGX's audio and 24 in everything (24 and 18 before). No video or RAM result changed, so timer polling does not explain the RAM differences. A probe with a Z80 streaming a 2.2 kHz sine to the DAC 2.3 times a line matches GPGX within 0.3 dB with either core, because sample-and-hold at the 15.7 kHz line rate barely changes so low a tone. |
| PSG: channel 1's attenuation is latched at power-on, so a data byte before any latch sets its volume. Selecting noise on tone 2's rate syncs the noise counter to tone 2's. Outputs start low and the first tick falls at time 0, as GPGX's first transition does. Before, the outputs started high with the first tick one tick later: tones came out the same, but the noise register shifted on the opposite edges. The Master System starts with a tick pending (`psg_acc` 16, which states may now hold). | `cargo test --offline --lib psg`; the two PSG probes; `BASE=hb_psg bash scripts/sweep-gpgx.sh local-media/roms 10000 hb_snd2` | The probes still match GPGX on every frame. The noise sync alone moved four Master System ROMs earlier (Picross 2465 → 202, at a periodic-noise note on tone 2). With the start aligned, none is earlier than with M8s. Scope moves from 20 to 8659, Blockquest from 542 to 3553, Astroswab from 3056 to 3185. Master System homebrew: 45 of 65 match in audio and 8 in everything (43 and 7). Project MD now differs in one frame, 608, a note's attack at 0.254, where M8s differed in three. |
| SG-1000: `Psg::new_discrete`, GPGX's model of the SN76489AN. Period 0 acts as $400, and the noise register has 15 bits, tapped at bits 1 and 2, reset to $4000. | `cargo test --offline --lib discrete_psg`; `core_diff` over 3,000 frames on five SG-1000 games from the test set | Bank Panic, Bomb Jack, Champion Golf and Chack'n Pop match GPGX's audio on every frame (130, 23, 6 and 255 differing frames before). Borderline differs from frame 1523, after its RAM diverges at 873. GPGX's register cycles through 11,811 states. A maximal 15-bit sequence would have 32,767, so check the SN76489AN's taps against hardware or SMS Power's notes before deviating (phase 2). |
| Save states: Mega Drive version 14 stores the sound clock. Its two positions take the slots of version 13's remainders, followed by 146 bytes after the filter. Versions 13 and 12 still load, and the sound clock restarts. | `cargo test --offline --lib states_without` | Both old versions load; a trailing byte is rejected. |
| Baseline | `bash scripts/check.sh` | Passed: default 104 library + 1 CLI tests (2 ignored), all features 141 + 1 (3 ignored), 16 libretro tests, the C smoke test, five rcheevos maps and the RA client. The first run stopped on two Clippy precedence lints in the new test, which were then fixed. The smoke ROMs match GPGX over 300 frames, except SG-1000 frame 2 (known). **Not run:** `check-mobile.sh` and the Android APK (no build, export, option or ABI change), `check-flutter.sh`, `check-retroarch.sh` (Linux only) and the test-set sweep (the user runs it). |
| `scripts/sweep-gpgx.sh` (and so `sweep-test-set.sh`) prints the number of ROMs at the start and a progress line per finished ROM on stderr: count, elapsed time, estimated time left and first differing frames. A lock directory keeps the count in order across parallel runs. `QUIET=1` turns the lines off. | Thirteen Master System homebrew ROMs at 300 frames, with and without `QUIET` | The count runs 1–13 in order, no lock is left behind, and the TSV and totals are unchanged. The user had stopped the first test-set run because it printed nothing for most of an hour. |

### 2026-12-04 · Audio levels, output filter and PSG timing (M8s)

Scope: the Mega Drive and Master System mixers, the YM2612 output, the PSG,
Master System sound-write timing and both save-state formats. Host: macOS on
Apple silicon. No C ABI, build, export or core option changed.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Measured GPGX's output with hand-encoded probe ROMs. A 68000 table player (Mega Drive) and a Z80 one (Master System, Game Gear) played: PSG tones at each attenuation, white noise, YM2612 sines (TL 0, 16 and 40, one to six channels), DAC squares and a DAC step, and YM2413 sine and violin voices. | `core_diff` with `WAV_DIR`; RMS and Goertzel amplitudes over the middle of each segment | In GPGX, a PSG channel at full volume is 4,200 peak to peak (unipolar) on both systems, in 2 dB steps. A YM2612 output unit is ×32, and each channel adds the discrete chip's ladder offset: +4 when its output is ≥ 0, −3 below, ±4 on a side panned off; the DAC also gets it. The output is high-passed with an 11.6 ms time constant (512 samples at 44.1 kHz) and clipped to 16 bits. The YM2413 sine keeps its level relative to the PSG. Its built-in violin differs because GPGX defaults to MAME's instrument table, while Blastcore uses the die-shot ROM; this is a candidate deliberate difference. The Sega CD PCM and CD-DA levels were not measured, since there is no BIOS on this host. The probe generators are not yet in the repository. |
| Mix: `psg::to_mix` scales the PSG to 4,200. `Ym2612::clock` outputs ×32 with the ladder offsets. `chips::dc_block` applies the output high-pass at each system's own rate, in integer arithmetic so every platform gives the same samples. | `cargo test --offline --lib -- dc_block ym_dac audio_mix psg_mix` | Probe gain 0.1 dB; the DAC, FM, panning leak and PSG fundamentals agree within about 1%. Over 10,000 homebrew frames (tag `hb_mix`) the gain is 0.1 dB on both systems, and 22 Mega Drive and 20 Master System ROMs match in audio (0 and 18 before). No video or RAM result changed. |
| PSG: periods 0 and 1 toggle on every tick instead of holding the output high. They now average half the level, as GPGX and the hardware's 112 kHz toggle do, and a channel leaving period 0 starts in the phase set by the tick count. Master System: sound writes (PSG, Game Gear stereo, YM2413 and audio control) take effect after the ticks strictly before the instruction's access time. The power-on hold now clocks its last partial line; without it, Blastcore's tick grid ran 2 cycles behind GPGX's. The SG-1000 PSG wait states now count as audio time; before, they were dropped from it. | A probe of period 0 and 1 levels; a probe of two channels leaving period 0 with gaps of 2–9 ticks and of 32–47 cycles; `cargo test --offline --lib psg` | Both probes match GPGX on every frame. Bloki (two channels at one period, or a harmonic on another channel) first differed at frame 105 in 307 frames; now at frame 8503 in 59. Homebrew over 10,000 frames (tag `hb_psg`): 43 of 65 Master System ROMs match in audio and 7 in everything (20 and 3 with `hb_mix`); on the Mega Drive 24 and 18 (22 and 17). Six ROMs diverge earlier than with `hb_mix`. In Scope, frame 20 is the attack of its first note, at a spectrum distance of 0.276 against the 0.25 threshold. Astroswab moves from frame 3086 to 3056. The four Mega Drive ROMs are left to the Mega Drive timing slice (continuation point, item 1). |
| Save states: Mega Drive version 13 and Master System version 8 add the filter's state. Versions 12 and 6–7 still load, with the filter cleared. | `cargo test --offline --lib state_` | Old states load. |
| Baseline | `bash scripts/check.sh` | Passed: default 100 library + 1 CLI tests (2 ignored), all features 137 + 1 (3 ignored), 16 libretro tests, the C smoke test, five rcheevos maps and the RA client. **Not run:** `check-mobile.sh` and the Android APK (no build, export, option or ABI change), `check-flutter.sh`, `check-retroarch.sh` (Linux only) and the test-set sweep (the user runs it). |

### 2026-12-04 · Local test set and 10,000-frame comparison

Scope: the local test set of user-supplied commercial ROMs and the comparison
tooling (M8r); the core is unchanged. Host: macOS on Apple silicon. No C ABI,
build, export, core option or save-state format changed.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Test set in `~/Downloads/retropal_test_roms`, built from the user's GoodGen, GoodGG, Cylum (Master System) and SG-1000 sets: Mega Drive 1,956 + 221 translations + 23 hacks + 93 public-domain; Game Gear 437 + 51 + 11 + 32; Master System 262; SG-1000 68; 32X 47 kept apart. Bad, overdumped, trainer, hacked and fixed dumps, cracked dumps that are not verified, and identical contents were left out. One inner zip of the Mega Drive set (Cliffhanger, Russian) was corrupt. | Extraction checked each member's CRC-32; files were created, never overwritten | Every game the M14 handoff requested is present, except the Japanese Phantasy Star and Ys for the Master System (the USA versions are present). Nothing was downloaded. |
| `tests/core_diff.c`: audio comparison. Each core's last 64 ms per channel is high-passed at 20 Hz and measured as a level and a spectrum. The spectrum is the share of energy in 42 triangular bands from 50 Hz to 16 kHz. The median gain is reported once and removed before each frame is judged. Thresholds: 3 dB, 25% of the energy, floor −60 dBFS. Also: `WAV_DIR`, `AUDIO_LOG` and the DC offsets. | WAV dumps and long-window spectra of Sonic the Hedgehog, Alex Kidd and Columns | The streams align within 2 ms. Without the high-pass, Blastcore's DC wander made up 26% of Alex Kidd's energy, below 10 Hz. With it, the median spectrum distance is 5% for Alex Kidd and 16% for Sonic; Sonic's FM/PSG balance differs. The thresholds are provisional until the mix matches. |
| `tests/core_diff.c`: scripted controls for the Mega Drive, Master System/SG-1000 and Game Gear. The script is a pure function of the frame number (`SEED` varies it), and `INPUT` still overrides it. The output is a tab-separated line with the first differing frame of each kind. | The old and new `core_diff` with the old 600-frame `INPUT` on six homebrew ROMs | Video and RAM counts are identical between the tools. The Master System RAM differences from frame 1 predate this change. The old sweep's "identical" counted video only. |
| `scripts/sweep-gpgx.sh`: folders (recursive) or globs, names with spaces, TSV output, totals per folder, `BASE`, `JOBS`, `TIMEOUT`, `LAST`. New `scripts/sweep-test-set.sh`. `check-homebrew.sh` uses the sweep at 10,000 frames. | `bash scripts/check-homebrew.sh` | 127 ROMs in 2 min 58 s on 12 cores, no failure. Results are in the table at the continuation point. Mega Drive 10,000 frames take about 17 s per ROM and Master System about 7 s. The montage needs Pillow, which this host's `/usr/bin/python3` lacks. |
| Baseline and smoke ROMs | `bash scripts/check.sh`; `bash scripts/check-gpgx-diff.sh`; `core_diff` on the Master System, Game Gear and SG-1000 smoke ROMs (300 frames, copied with their extensions) | The baseline passed: default 92 library + 1 CLI tests (2 ignored), all features 129 + 1 (3 ignored), 16 libretro tests, the C smoke test, five rcheevos maps and the RA client. Every smoke ROM matches GPGX in video, audio and RAM, except SG-1000 frame 2 (known). Gain: Mega Drive −6.2 dB (a PSG tone only), Master System family +5.9 dB. |
| Test-set sweep | `bash scripts/sweep-test-set.sh ~/Downloads/retropal_test_roms 10000 tset1` | **Not run**: waiting for the user's go-ahead. Also not run: `check-mobile.sh`, `check-flutter.sh` and `check-retroarch.sh` (no core, build or ABI change). |

### 2026-12-04 · Local media on macOS and homebrew rendering parity

Scope: the local media setup on the macOS host, the first sweep baseline there,
a more exact `core_diff`, and three Mega Drive fixes (M8q). Host: macOS 27.2.1
on Apple silicon, Rust 1.100.1, Apple clang 21.0.0. No C ABI, build, export,
core option or save-state format changed.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Local media: GPGX `51348f6` (built as a `.dylib`), retrobrews `md-games` (62 ROMs), `sms-games` (65) and z80emu; rcheevos and libretro-common were already present. | `bash scripts/setup-local-media.sh` | Completed in 16 s. The 68000 vectors (`all`) were not fetched. |
| Baseline with the media present | `bash scripts/check.sh` | Pass, now including the offline rcheevos check: all five maps award (Mega Drive, SG-1000 and Sega CD on frame 31; Master System and Game Gear on frame 32). |
| Z80 exerciser on this host | `ZEX=local-media/z80emu/testfiles/zexall.com cargo +stable test --offline --release --lib z80_zex -- --ignored` | Pass: 67 groups OK, no ERROR lines, 33 s. |
| Sweep baseline before any change (tag `mac0`) | `bash scripts/check-gpgx-diff.sh`, then both 600-frame sweeps | Smoke ROM identical for 300 frames, including frame 1. Mega Drive: 756 differing frames, 955 RAM snapshots, 54 of 62 ROMs identical. Master System: 1,469, 7,903, 54 of 65. These are the Linux figures exactly; the pinned set's extra Mega Drive ROM is identical. |
| `tests/core_diff.c` compared the top 3 bits of each channel. It packed pixels as `r \| g<<3 \| b<<6` in a byte, which dropped blue's top bit. Blastcore spreads the Mega Drive's 15 levels over 0–255 (white `$FF`). GPGX repeats 4-bit levels (white `$EE`). So shadow and highlight half-steps could fall into different 3-bit buckets. MegaMindTris's and Project MD's highlighted pixels (`9AB` against `89A`, `888` against `777`) are the same level, and their VDP registers and CRAM match GPGX. The tool now compares 4-bit levels and converts Blastcore's Mega Drive output back to its levels by ROM extension. | Both sweeps with the unchanged core (tag `mac1`); authored smoke ROMs for every system | Mega Drive 641 differing frames, 56 identical. Only MegaMindTris (62 → 0) and Project MD (53 → 0) changed. The Master System sweep and the smoke ROMs are unchanged. SG-1000's known startup frame 2 differs under both tools. Blastcore keeps its full-range Mega Drive white; matching GPGX's `$EE` would be a separate output decision. |
| Header region (`src/genesis/cart.rs`): Pong RAM's region field holds `EDIT` (from "EDITION"). Blastcore ignored hex digits once a region letter appeared, so it chose Europe and ran Pong RAM at 50 Hz. GPGX also reads `D` as hex 13 and picks USA. The parser now follows GPGX `get_region`: the names `EUR`, `JAP` and `USA`, otherwise all four characters in either case, `K`, hex digits, raw masks and Japan PAL. | `cargo test --offline --lib header_region` | Pass; the test fails on `EDIT` and `EUR` with the old parser. Both cores now pick the same region for all 62 Mega Drive ROMs (60 USA, 2 Europe). Pong RAM 5 → 0 differing frames: its 64 KiB VRAM clear now ends on GPGX's frame. GPGX's product-code overrides (six PAL titles, a Radica cartridge, a Korean title) belong to the M14i ROM database. A cartridge whose field the parsers read differently now starts in another region than before. |
| VSRAM redraw (`src/genesis/vdp.rs`): with 2-cell vertical scroll, a VSRAM data-port write within 860 master clocks of an active line's start redraws the line, as in GPGX `vdp_bus_w`. | `cargo test --offline --lib vsram_write_early` | Pass; fails before. Mega Cheril Perils 31 → 0 differing frames in 600. |
| DMA before drawing (`src/genesis/mod.rs`, `vdp.rs`): `start_line` is split into `begin_line` and `draw_active_line`, and the frame loop runs the line's 68000-memory DMA chunk between them. GPGX runs `vdp_dma_update` before `render_line`; fill and copy already ran first. | `cargo test --offline --lib memory_dma_chunk` | Pass; before, the last line showed the previous chunk's colour. Wacky Willy 6 → 0 and Pingouin Bleu 3 → 0 differing frames. |
| Totals after the changes (tag `mac3`) | `bash scripts/check.sh`; both 600-frame sweeps; `bash scripts/check-homebrew.sh` | Baseline passed: default 92 library + 1 CLI tests (2 ignored), all features 129 + 1 (3 ignored), 16 libretro tests, the C smoke test, five rcheevos maps and the RA client. Mega Drive 596 differing frames, 955 RAM snapshots (all expected), 60 of 62 identical, no ROM worse. Master System unchanged. Over 1,500 frames, 56 of 62 Mega Drive and 26 of 65 Master System ROMs are fully identical, with no crash. The remaining differences are listed at the continuation point. **Not run:** `check-mobile.sh` and the Android APK (no build, export or ABI change), `check-flutter.sh`, `check-retroarch.sh` (Linux only) and the 68000 vectors (not fetched). |

### 2026-12-04 · RetroPal branch and migration checks

RetroPal commit `1313a97` on `blastcore-integration` uses Blastcore `0861e70`. The settings migration preserves existing values and gives newer keys precedence in a mixed backup. The regression test covers distinct battery, resume and sidecar filenames and verifies that original legacy bytes survive new saves.

| Check | Observed result |
| --- | --- |
| `bash scripts/check.sh` and `bash scripts/check-mobile.sh` | Both passed locally, including rcheevos, loopback netplay, three Android ABIs, both iOS targets and host C ABI. Hosted Ubuntu and macOS passed in run 47163335864 at `8373f53`. |
| RetroPal `flutter test --no-pub`, `python3 -m unittest discover -s scripts`, `ctest --test-dir build/native-test` | 1,244 Flutter, 123 Python and 14 native tests passed. |
| RetroPal `core_builder.py verify --platform all`, debug APK inspection, iPhone simulator XCTest | The APK carries the three verified Blastcore binaries and Apache license. Both iOS receipts match the pin. Two loader tests and the bundled qualification case inventory passed. |
| T3/T5/T6 | Commercial-game save cross-loading, audio/visual comparisons, on-device Sega gameplay and TV throughput were **not run**. The requested Sega ROMs were unavailable. |

### 2026-12-03 · Master System FM and NTSC video

`cargo +stable test --offline --all-features --lib -- ntsc fm_ ym2413 core_options_are_declared` passed seven tests. The authored SMS ROM detects FM, plays a preset and replays identical audio after loading. A user patch produces 440 Hz, all five drums sound, and port aliases and PSG muting follow the selected board. The core reads v6 SMS states with a reset FM unit and writes v7. Auto recognises the 100 FM cartridge checksums. The OPLL is a sample-rate model. Commercial soundtrack comparison was **not run**.

NTSC presets run before libretro pixel packing. The 320-pixel and 256-pixel modes become 640 and 602 pixels respectively, with the original display aspect. `bash scripts/check.sh` passed including five rcheevos maps, the client award and the C smoke test. `bash scripts/check-mobile.sh` passed on all three Android ABIs, iOS device/simulator and the host. Physical TV speed and visual qualification were **not run**.

### 2026-12-03 · CI audio pacing and save formats

Ubuntu run 47157108656 recorded 39.73 fps during the audio test’s 500 ms sampling window. The test now waits for each device batch and checks emulated frame count against sample demand and queue capacity. `cargo +stable test --offline --all-features --lib audio_is_resampled` passed on macOS. The next Ubuntu run passed. Hosted macOS then reported “Missing prerequisite: cargo”. Both baseline scripts now retain the runner’s PATH and honour CARGO_HOME. M14h keeps Blastcore’s native save formats. Automatic GPGX imports are deferred because cartridges differ in SRAM mapping and EEPROM support. Commercial save cross-loading was **not run**.

### 2026-12-03 · M14a–M14e: Blastcore as RetroPal's Sega core

Scope: the plan for replacing Genesis Plus GX in RetroPal, mobile build
integration, core options, frameskip, the LCD filter, the sprite limit option
and cheats. Default emulation is unchanged: each new behaviour sits behind a
core option or a frontend call. Host: macOS 27.2 on Apple silicon, Rust 1.100.1,
Apple clang 21.0.0, Xcode 27.2, Android NDK 30.0.16248370. No RetroPal file was
changed.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| M14a: `docs/RETROPAL.md` records the decision, the build and option contract, test tiers T0–T6, gates G1–G4 and the RetroPal change list; M14 above tracks the work. | None (document) | The RetroPal edits are proposals only: RetroPal's working tree has uncommitted work, so its T4 suites were **not run**. |
| M14b: `Makefile.libretro` and `scripts/build-libretro.sh` take RetroPal's make variables (`CC`, `platform`, `IOSSDK`, `LDFLAGS`, `SHARED`, `TARGET`, `GIT_VERSION`), pick the Rust target from the compiler, link with RetroPal's flags and append the revision to `library_version`. `scripts/check-mobile.sh` builds with RetroPal's exact variables and repeats its checks, including the armeabi-v7a store-multiple scan. | `bash scripts/check-mobile.sh` | Pass. arm64-v8a 937,624 B, armeabi-v7a 665,164 B (0 store-multiple 16-byte loops), x86_64 940,104 B: each NEEDED only `libc`, `libdl` and `libm`, has 16 KiB `PT_LOAD` alignment, a build ID, no W+X segment and exactly the 25 `retro_*` exports. iphoneos 825,416 B and iphonesimulator 815,680 B: thin arm64 `MH_DYLIB`, one `LC_BUILD_VERSION` (iOS 15.0), `LC_UUID`, RetroPal's install name and provenance section, `libSystem` only. The host smoke test passes. RetroPal's own builder and verifier were **not run**; RetroPal strips the library after building, which this check does not. Rust's standard library adds thread-local sections on iOS; RetroPal applies its thread-agnostic check only to cothread cores. |
| M14c: core options (`src/libretro/options.rs`): `system_hw`, `region_detect`, `vdp_mode`, `aspect_ratio`, `left_border`, `gg_extra`, `lcd_filter`, `frameskip`, `frameskip_threshold` and `no_sprite_limit`, as `blastcore_*` keys with GPGX's values. `SET_CORE_OPTIONS_V2` is used when the frontend reports version 2, otherwise `SET_VARIABLES` (RetroPal's path). A model or region change rebuilds the machine from the kept ROM, re-applies port devices and cheats, keeps the battery RAM and the memory pointers the frontend holds, and reports the new timing with `SET_SYSTEM_AV_INFO`; geometry changes go through `SET_GEOMETRY`. | `cargo test --offline --features libretro --lib libretro::tests` | 15 pass, among them `core_options_are_declared_through_both_option_apis`, `region_and_timing_options_rebuild_the_machine_and_keep_saves` (PAL 49.70 fps, then NTSC 59.92 fps with one `SET_SYSTEM_AV_INFO`, the same battery buffer and byte), `aspect_ratio_option_follows_gpgx` and `foreign_states_are_rejected_and_replays_are_deterministic`. Sega CD content is not rebuilt on a region change. The Power Base Converter, Game Gear-in-SMS and SMS1 VDP variants of `system_hw` are M14i. |
| M14e: frameskip through RetroPal's audio buffer status callback (auto skips on underrun, manual below the occupancy threshold, at most 60 frames in a row), the minimum audio latency, and `GET_AUDIO_VIDEO_ENABLE` (a frontend that acknowledges without writing keeps video on). | `frameskip_and_disabled_video_present_no_pixels` | Pass: skipped frames reach the frontend as NULL frames, the reported latency is 128 ms at 59.92 fps, and turning frameskip off unregisters the callback. The machine still renders skipped frames (M14k). |
| M14f (part): `lcd_filter` ghosting, as GPGX's filter: a darkening channel keeps 204/256 of the previous frame. | `lcd_ghosting_keeps_80_percent_of_a_darkening_channel` | Pass (255 → 0 shows 203). |
| `no_sprite_limit`: both VDPs draw sprites past the per-line limit into otherwise transparent pixels. Overflow and collision flags stay as hardware sets them, so game logic is unchanged. Console reset keeps the setting, and a state load drops extra sprites parsed before it, so a loaded state draws like a replay. | `cargo test --offline --lib sprite_limit` | 2 pass (21 sprites on an H40 line, 9 on a Mode 4 line). GPGX declares this option at `51348f6`, but its core ignores it, so there is no reference output. |
| M14d: cheats (`src/cheats.rs`, `retro_cheat_reset`, `retro_cheat_set`) in GPGX's seven formats. Mega Drive ROM codes patch the ROM in place and are undone in reverse order. Master System ROM codes apply on each ROM read while the compare byte matches. Work RAM codes, and Sega CD PRG-RAM and word RAM codes, are written before every frame. Cheats are keyed by the frontend's index; codes may be joined with `+` or listed with spaces, newlines, commas or semicolons. | `cargo test --offline --features libretro --lib cheat`; `bash scripts/check-gpgx-cheats.sh <RetroPal>/build/libretro-cores/genesis_plus_gx/libretro/libretro.c` | 7 tests pass, including a libretro test in which a RAM code holds the smoke ROM's VBlank counter and a ROM code survives a machine rebuild. 140,256 generated codes decode exactly as GPGX's `decode_cheat` decodes them (seven formats, plus every Game Genie letter in every position). The GPGX source was RetroPal's build tree at `51348f6`, because `local-media/` is not set up. A Mega Drive byte RAM code writes the byte it names; GPGX's little-endian builds write the other byte of that word. Applying codes was **not run** on a real game (M14o). |
| Metadata and docs: `packaging/blastcore_libretro.info` now advertises cheats and core options; `Cargo.toml` gains `license = "Apache-2.0"` and a current description; AGENTS.md, README, SETUP.md and DIAGNOSTICS.md describe the new scripts. | `bash scripts/check.sh` | Pass. Default tests: 85 library + 1 CLI (2 ignored). All features: 120 + 1 (3 ignored: two vector suites and the GPGX cheat differential). 15 libretro tests, the C smoke test (25 symbols) and the RA client check (45 frames) pass; rcheevos was **skipped** (no `local-media/`). No warnings in default, `player`, `libretro` or no-default-feature builds. |

T3, T5 and T6 were **not run**: `retropal_test_roms` has no Sega ROMs yet.
Whether Android and iOS play the native 53,267 Hz and 44,744 Hz rates
correctly is checked in T5 (M14m otherwise).

**Next action at this checkpoint:** see the newer M14 handoff above.

### 2026-12-03 · Blastcore rename, macOS setup and local-media provisioning

Scope: project naming, documentation, host portability of the scripts, and two
lint fixes. Emulation behavior is unchanged. Host: macOS 27.2 on Apple silicon
(arm64), Rust/Cargo 1.100.1, Apple clang 21.0.0, Flutter 3.50.1, Xcode 27.2.

| Change | Check | Observed result and remaining limitation |
| --- | --- | --- |
| Renamed the project from `sega_machine` to **blastcore**: crate and library (`libblastcore`), CLI usage, libretro `library_name` `Blastcore` and `packaging/blastcore_libretro.info`, the Flutter plugin `flutter/blastcore` (package, `BlastcorePlugin` in Kotlin and Swift, JNI symbols, method channel `blastcore`, `Blastcore.xcframework`, podspec, example ids `com.yourmateapps.sega.blastcore*`) and `BLASTCORE_LIB_DIR`. The C API (`smp_*`, `sega_ra_*`, `sega_player.h`, `libsega_host`) and the Dart classes (`SegaPlayer`, `SegaView`, `SegaButtons`) keep their names. The podspec homepage now points at the project repository. | `bash scripts/check.sh`; `bash scripts/check-flutter.sh --ios` | Both pass (rows below). RetroArch will list the core as "Blastcore", and its per-core config and state folders follow the new name. The Android APK was rebuilt with the identifier change (next row). |
| Removed the previous hosted-agent handoff and every reference to it: its provisioning document is replaced by `docs/SETUP.md` (macOS and Linux setup, optional tools, media/credential/licensing rules). `AGENTS.md`, README, `docs/DIAGNOSTICS.md` and this roadmap were rewritten without it; the section anchor is now `#release-path-and-continuation-point`. The stale 2026-12-02 entry is condensed below. | Case-insensitive `grep` for the former handoff name outside `target/` and `.git/` | No matches. |
| Made the scripts run on macOS as well as Linux. `scripts/env.sh` chooses `.so` or `.dylib` and falls back to `gtimeout`; every check, GPGX, sweep and RetroArch script uses it. `check.sh` no longer refuses macOS (its target dir is now `target/check`). `build-roms.sh` accepts Homebrew `m68k-elf-` binutils and no longer needs GNU `stat`. The Dart loader opens the `BLASTCORE_LIB_DIR` libraries on a macOS host (iOS apps still use the process image). `check-flutter.sh` gains `--ios`. | `bash -n scripts/*.sh`; `bash scripts/check.sh` | macOS: formatting, Clippy, default tests (83 library + 1 CLI, 2 ignored vector tests), all-feature tests (105 + 1, 2 ignored), release build, both CLI signatures, 8 libretro tests, the C smoke test (25 symbols) and the RA client check (46 and 58 frames in two runs; the count follows wall-clock time) pass; rcheevos **skipped** (no `local-media/`). The Linux baseline was **not re-run** after these script changes. |
| Line endings: 227 text files had CRLF, which made `check-ra-client.sh` fail under bash (`set: pipefail: invalid option name`). Normalized to LF and added `.gitattributes` (`eol=lf`, binary ROMs/PNGs) and a root `.gitignore` (`target/`, `local-media/`, `games/`, plugin native outputs), which was missing. | `grep -rlI $'\r'` outside `target/` and `.git/` | 0 files. |
| App identifiers are now `com.yourmateapps.sega`: the Kotlin packages (`com.yourmateapps.sega.blastcore`, example `…blastcore_example`), the Gradle namespaces, `applicationId`, the pubspec plugin package, the JNI symbols in `sega_android.c` (`Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_*`) and the iOS bundle ids (`com.yourmateapps.sega.blastcoreExample`). `flutter/blastcore/LICENSE` is now the project's Apache-2.0 text; its previous header naming another repository is gone, and the rcheevos (MIT) pointer moved to the plugin README. | `bash scripts/check-flutter.sh --android --ios`; JNI exports of `libsega_host.so` compared with the Kotlin `external fun` declarations | Dart tests pass (6). `--android` built the example debug APK (Gradle installed the pinned NDK 27.2.12479018); its package is `com.yourmateapps.sega.blastcore_example`, `libblastcore.so` has SONAME `libblastcore.so`, and the 6 `Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_*` exports of `libsega_host.so` match the 6 Kotlin `external fun` declarations. `--ios` rebuilt the xcframework and the simulator app. Neither app was run on an emulator, simulator or device. |
| Removed the plugin's example app (`flutter/blastcore/example`): the plugin is integrated into the RetroPal app, which owns app builds and on-device runs. `check-flutter.sh --android` now builds the Rust library for every ABI and links the JNI glue for arm64 as the plugin's CMakeLists does, then checks that it exports every Kotlin `external fun`. `--ios` builds the xcframework only. | `bash scripts/check-flutter.sh --android --ios` | `flutter analyze`: no issues. 6 Dart tests pass. Android libraries built and JNI exports match. `Blastcore.xcframework` built. The plugin's Swift code and Gradle/CMake integration are now compiled only by a host app; neither was built here. |
| Added `.github/workflows/ci.yml`: `bash scripts/check.sh` on `ubuntu-latest` and `macos-latest`, after fetching rcheevos and libretro-common with `setup-local-media.sh` so the offline RA check runs. | Hosted run | **Not run** (needs a push). |
| Clippy 1.100 `needless_range_loop` in `M68000::load` and netplay `on_input`. Behavior is unchanged: netplay still consumes every acknowledgement in a packet. | `cargo clippy --all-targets --all-features -- -D warnings` | Pass; netplay and state tests pass. |
| Added `scripts/setup-local-media.sh`, which fetches pinned revisions into `local-media/`: rcheevos `5a109c7` (the vendored copy's commit; upstream master after tag v12.5.0), libretro-common `ae22deb`, Genesis Plus GX `51348f6` (built, plus an untouched `gpgx_ref` copy), retrobrews `md-games` `6979985` and `sms-games` `81fb3d1`, z80emu `1c418fa` and, with `all`, SingleStepTests/m68000 `64b2531`. | `bash scripts/setup-local-media.sh all` | **Not run**: this session's permission policy blocked the downloads. The rcheevos check, the GPGX sweeps, zexdoc/zexall and the 68000 vectors were therefore **not run** on macOS. |
| Flutter plugin on macOS. | `bash scripts/check-flutter.sh --ios` | `flutter analyze`: 1 info (`material.dart` deprecated in the example). 6 Dart tests pass: player, netplay over UDP and relay, RA against the mock server. `--ios` built `Blastcore.xcframework` (device arm64, simulator arm64 and x86_64) and the example app for the iOS simulator; the example now carries the generated `Podfile` and `Podfile.lock`. Not run on a simulator or device. Flutter warns that the plugin lacks Swift Package Manager support, which "will become an error in a future version of Flutter". |

**Next unblocked action:** run `bash scripts/setup-local-media.sh`, re-measure
both sweeps on this host as described at the continuation point, then continue
with item 1 (rendering-only Mega Drive differences).

### 2026-12-02 · Earlier handoff preparation (superseded)

This entry added `scripts/check.sh` as the single baseline, media ignore rules,
and a handoff document since replaced by `docs/SETUP.md`. It passed on Ubuntu
x86-64 under WSL with Rust 1.99.1 and GCC 15.2.0, at a time when the suites held
32 and 41 library tests. Its status text and next action (resume at M2f) predate
M2g–M13 and are superseded by the log above. The GitHub Actions workflow and
`.gitignore` it recorded were not present in this checkout.
