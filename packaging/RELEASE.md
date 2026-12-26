## Blastcore for RetroArch and RetroPal

This is the first public release candidate. It includes the revised YM2612
and YM2413 sound models, cartridge compatibility fixes and support for hacks
that stop on a stale checksum. The separate diagnostic parity mode is disabled.

- **RetroArch** — choose Windows x86-64, Linux x86-64 or arm64, or universal
  macOS. Install both the library and the supplied core info file.
- **Mobile developers** — Android libraries cover arm64-v8a, armeabi-v7a and
  x86_64. The iOS XCFramework targets arm64 devices and simulators on iOS 15+.
  RetroPal builds its signed packages from a pinned source revision.
- **Upgrades** — back up saves before updating. Mega Drive states now use
  format 20 and Master System states use format 14. Older builds cannot read
  the new formats. Use the same core build on every netplay peer.

See INSTALL.md in each archive for setup and SHA256SUMS for integrity checks.
Supply your own games. Sega CD requires a BIOS. CHD and 32X are unsupported.

**Qualification limits** — real cartridge coverage includes Mega Drive, Master
System, Game Gear and SG-1000. Pico and Sega CD were exercised with project
fixtures. Offline RetroAchievements checks do not establish a live award.
Physical phone and TV qualification and live achievements remain open.

## Qualification results

[Full test report and compatibility matrix](https://github.com/koundinyalanka1/blastcore/blob/81760a9931d2af0e197e6c0b9e4f424468383617/docs/RELEASE-0.2.0-rc.1.md)

- RetroArch 1.20.0 passed 12 save/load cases. RetroPal's native host verified save, rewind and replay across 200 real cartridges. All 200 older saves from f84b280 loaded and replayed.
- Across 200 games on Linux ARM64, Blastcore was faster than GPGX in both load orders with no missed frame budgets or audio delivery failures. The Linux x86-64 pass was ahead on 191 games. These are hosted measurements. They do not establish physical phone performance or full GPGX parity.
- Linux archives require glibc 2.34 or newer. The Windows archive requires the x64 Visual C++ runtime.

All six archives are the original tag builds. The Windows REVISION text file uses CRLF. The corrected verifier accepts LF or CRLF and checked the full commit ID in every archive.
