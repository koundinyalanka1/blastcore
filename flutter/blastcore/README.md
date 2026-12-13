# blastcore

Flutter plugin (Android, Android TV, iOS) for the repository's emulator:
Mega Drive/Genesis, Sega CD, Pico, Master System, Game Gear and SG-1000.

- **Threads:** emulation, frame presentation and audio each run natively on their own thread.
- **Video:** frames go to a Flutter `Texture`, which the GPU composites and scales. Android uses a SurfaceProducer `ANativeWindow`; iOS uses IOSurface-backed `CVPixelBuffer`s rendered by Metal. `SegaPlayer.copyFrame` is the CPU fallback.
- **Audio:** AAudio low-latency stream (Android) or AVAudioEngine (iOS). Emulation follows the audio clock. Output resumes after device and route changes, and on iOS after interruptions such as calls.
- **Multiplayer:** up to 8 local players with `setPortDevice` (Team Player, EA 4-Way Play, Master Tap). `bindControllers()` gives each gamepad or TV remote its own player on the native input path.
- **Online netplay:** rollback netplay for 2-4 devices (up to 8 players with multitaps) over UDP (`hostNetplay`/`joinNetplay`), or through your own relay server (`relayNetplay` + `receive`). Remote input is predicted and frames are re-run when it arrives; devices compare state hashes every 60 frames (`netplay.desyncs`). The host listens on IPv6 and IPv4, and rejects a guest whose game differs (compared as loaded: the whole ROM, or a Sega CD's BIOS and a sample of its disc) or whose build speaks another netplay protocol version; the guest's `netplay.rejection` says why it was turned away. Hardcore RetroAchievements is switched off while connected.
- **RetroAchievements:** official rcheevos `rc_client`. Dart performs the HTTP requests (`RetroAchievements`), and achievements are evaluated on the emulation thread every frame.

```dart
final player = SegaPlayer.open(path, systemDir: biosDir, saveDir: savesDir)!;
player.start();
await player.startAudio();
await player.bindControllers();
// In the widget tree:
SegaView(player: player);

final ra = RetroAchievements(userAgent: 'MyApp/1.0');
final user = await ra.loginWithPassword(name, password); // store user.token
await ra.loadGame(player, path);
ra.events.listen(showToast);

// Netplay: the host waits for the guest, then both start from the host's state.
final port = host.hostNetplay(devices: 2, delay: 2);   // UDP 7845 by default
if (!guest.joinNetplay('192.168.1.20:$port')) {
  throw StateError('Check the host address and battery save directory.');
}
await guest.bindControllers(firstUser: guest.netplay.firstUser);

// Close detaches the views still showing the player and unloads its
// RetroAchievements game first, then writes battery saves.
await player.close();
```

Battery saves are written when the player closes, and by `saveSram()`. While a `SegaView` shows a player it also writes them when the app is paused, because Android and iOS can end a backgrounded app without closing the player; without a view, call `saveSram()` on `AppLifecycleState.paused` yourself. Saves go through a temporary file and a rename, so an interrupted write keeps the previous save.

A guest saves local progress before starting a session. On a failed save,
`joinNetplay` returns false and `relayNetplay` throws `StateError`. Fix the
save location and retry. After receiving host battery RAM, the guest skips
battery writes until a local snapshot is loaded or the game is reopened.
New guest snapshots keep that protection after a reload. Use a matching
player build to load them. Old snapshots lack an ownership marker, so avoid
loading an old guest snapshot over local progress.

## Building native code

- **Android:** Gradle runs `tool/build_android.sh` (cargo + NDK r27) when `jniLibs` is missing, then CMake builds the rcheevos glue.
- **iOS (macOS only):** run `tool/build_ios.sh` before `pod install` to produce `ios/Frameworks/Blastcore.xcframework`.

## Tests

`bash scripts/check-flutter.sh` (from the repository root) builds host (Linux or macOS) copies of the native libraries and runs `flutter analyze` plus the Dart tests. The tests cover the player over FFI, multiplayer routing, teardown order (views and RetroAchievements against a closing player), and RetroAchievements against a local mock HTTP server. The Android audio glue also runs on the host against a fake AAudio under AddressSanitizer (`test/native`). `--android` also builds the Rust library for every Android ABI and checks that the JNI glue exports every Kotlin `external fun`; `--ios` (macOS) builds the xcframework and type-checks the plugin's Swift against the iOS simulator SDK and the Flutter engine. The repository's CI runs the check with `--android` on Linux and `--ios` on macOS. App builds and on-device runs happen in an app that depends on this plugin. RetroPal does not: it loads the `blastcore_libretro` core through its own frontend.

## License

Apache License 2.0 (see `LICENSE`). The vendored rcheevos sources in `third_party/rcheevos` are MIT-licensed; see `third_party/rcheevos/LICENSE`.
