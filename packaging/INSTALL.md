# Installing Blastcore

Choose the archive for the architecture of your frontend. Verify its SHA-256
against SHA256SUMS in the GitHub release. Each archive contains the source
commit in REVISION and the Apache 2.0 license. Supply your own games and BIOS.

## RetroArch

1. Close RetroArch. Extract the archive. Copy `blastcore_libretro.dll` (Windows),
   `blastcore_libretro.so` (Linux) or `blastcore_libretro.dylib` (macOS) to the
   **Cores** folder shown under **Settings → Directory**.
2. Copy `blastcore_libretro.info` to **Core Info**. Keep both filenames intact.
   This file enables discovery of supported content and save states.
3. Restart RetroArch, choose **Load Core → Blastcore**, then **Load Content**.
   Try a save and reload before replacing any older saves.

The macOS core is universal and signed ad hoc. It has no Apple notarization.
On Android, a frontend must permit local core installation. Use the library
for the frontend ABI, named `blastcore_libretro_android.so` for RetroArch.
Some store builds restrict sideloading. Follow the frontend's installation policy.

Cartridges use bin, md, gen, smd, sms, gg, sg or sc. Keep the system-specific
extension for 8-bit games. Pico is detected from its cartridge header.
For Sega CD put the appropriate bios_CD_U.bin, bios_CD_E.bin or bios_CD_J.bin
in the system directory. Open the CUE, ISO or M3U and keep relative paths intact.
CHD and 32X are unsupported.

## RetroPal and app developers

RetroPal pins the source commit and builds its own signed app packages.
Use its core builder for the native notices and revision checks. The Android
archive mirrors the three jniLibs directories (API 24+, 16 KB alignment).
Keep the `lib` prefix for RetroPal. The iOS 15+ XCFramework contains arm64
device and arm64 simulator slices. Embed and sign at app build time.
These are development artifacts. They do not install an app or update one
on a phone. Do not download executable cores into a store app at runtime.

Back up battery saves and states first. Blastcore uses its own saves.
Genesis Plus GX states are incompatible. Older Blastcore versions may
not read new states. All netplay peers should use the same build.
