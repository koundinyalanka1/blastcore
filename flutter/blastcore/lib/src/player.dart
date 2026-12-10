import 'dart:ffi';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';
import 'package:flutter/services.dart';

import 'bindings.dart';
import 'lifecycle.dart';

/// Pixel formats for [SegaPlayer.copyFrame].
enum SegaPixelFormat { rgba8888, bgra8888, rgb565 }

/// Controllers per console port, for local multiplayer.
enum SegaPortDevice {
  /// Six-button pad on Genesis, standard pad elsewhere.
  pad,

  /// Three-button Genesis pad (for games that misdetect six-button pads).
  pad3,

  /// Sega Team Player: four Genesis pads on this port.
  teamPlayer,

  /// EA 4-Way Play: four Genesis pads across both ports (set on port 0).
  wayPlay,

  /// Master Tap: four Master System/SG-1000 pads on this port.
  masterTap,
}

/// One emulated console. Emulation runs on a native thread once [start]ed;
/// all methods are safe to call from the UI isolate.
class SegaPlayer {
  SegaPlayer._(this._native, this._handle);

  static const _channel = MethodChannel('blastcore');

  /// Opens cartridge (`.md`, `.bin`, `.gen`, `.smd`, `.sms`, `.gg`, `.sg`,
  /// `.pico`) or Sega CD (`.cue`, `.iso`) content. Sega CD needs
  /// `bios_CD_U.bin`, `bios_CD_E.bin` or `bios_CD_J.bin` in [systemDir].
  /// Battery saves are read from and written to [saveDir].
  static SegaPlayer? open(String content, {required String systemDir, String? saveDir}) {
    final native = Native.instance;
    final handle = Native.withStrings([content, systemDir, saveDir], (p) => native.open(p[0], p[1], p[2]));
    return handle == nullptr ? null : SegaPlayer._(native, handle);
  }

  final Native _native;
  Handle _handle;
  bool _audio = false;
  bool _bound = false;

  /// Native player address (for platform code and RetroAchievements).
  Handle get handle => _handle;

  bool get isClosed => _handle == nullptr;

  void start() => _native.start(_handle);
  set paused(bool value) => _native.setPaused(_handle, value);
  set fastForward(bool value) => _native.setFastForward(_handle, value);

  /// Skip publishing `n` of every `n + 1` frames (emulation still runs every
  /// frame) to save presentation work on slow devices.
  set frameskip(int n) => _native.setFrameskip(_handle, n);
  void reset() => _native.reset(_handle);

  /// [buttons] is a mask of [SegaButtons] for player [user] (0-7): direct
  /// ports first, then multitap pads in order.
  void setButtons(int user, int buttons) => _native.setButtons(_handle, user, buttons);

  /// Plugs a pad or multitap into [port] (0 or 1). Two Team Players give
  /// eight players. Returns false if this console has no such device.
  bool setPortDevice(int port, SegaPortDevice device) => _native.setPortDevice(_handle, port, device.index);

  /// Players the current port devices accept.
  int get userCount => _native.userCount(_handle);

  /// Routes native game controllers straight to players on the input
  /// thread: each newly used gamepad (or TV remote) takes the next free
  /// player slot. Events from bound controllers no longer reach Flutter, so
  /// call [unbindControllers] to use them for menus.
  Future<void> bindControllers({int firstUser = 0}) async {
    _bound = true;
    await _channel.invokeMethod('bindInput', {'player': _handle.address, 'first': firstUser});
  }

  Future<void> unbindControllers() async {
    if (!_bound) return;
    _bound = false;
    await _channel.invokeMethod('unbindInput', {'player': _handle.address});
  }

  /// Controllers currently assigned, as player index to device name.
  Future<Map<int, String>> controllers() async {
    final m = await _channel.invokeMapMethod<int, String>('controllers', {'player': _handle.address});
    return m ?? const {};
  }

  /// Pointer for the Pico pen and tablets, in -0x7fff..0x7fff on both axes.
  void setPointer(int x, int y, bool pressed) => _native.setPointer(_handle, x, y, pressed);

  int get frameCount => _native.frameCount(_handle);
  double get fps => _native.fps(_handle);

  /// Emulation time per frame period (1.0 = fully busy).
  double get load => _native.load(_handle);

  /// RetroAchievements console id (1 Mega Drive, 9 Sega CD, 11 Master System,
  /// 15 Game Gear, 33 SG-1000, 68 Pico).
  int get consoleId => _native.consoleId(_handle);

  (int, int) get videoSize {
    final w = calloc<Uint32>(2);
    try {
      _native.videoSize(_handle, w, w + 1);
      return (w[0], w[1]);
    } finally {
      calloc.free(w);
    }
  }

  /// Latest frame as tightly packed pixels (software fallback, screenshots).
  Uint8List? copyFrame({SegaPixelFormat format = SegaPixelFormat.rgba8888}) {
    final (w, h) = videoSize;
    final bpp = format == SegaPixelFormat.rgb565 ? 2 : 4;
    if (w == 0 || h == 0) return null;
    final buf = malloc<Uint8>(w * h * bpp);
    try {
      if (_native.copyFrame(_handle, buf, w * h * bpp, w * bpp, format.index) == 0) return null;
      return Uint8List.fromList(buf.asTypedList(w * h * bpp));
    } finally {
      malloc.free(buf);
    }
  }

  /// Pulls interleaved stereo PCM resampled to [rate] (for custom audio
  /// backends; [startAudio] uses the platform's audio path instead).
  Int16List readAudio(int frames, {required int rate}) {
    _native.setAudioRate(_handle, rate);
    final buf = malloc<Int16>(frames * 2);
    try {
      _native.readAudio(_handle, buf, frames);
      return Int16List.fromList(buf.asTypedList(frames * 2));
    } finally {
      malloc.free(buf);
    }
  }

  /// Reads RetroAchievements memory (same addresses as rcheevos).
  Uint8List readMemory(int address, int length) {
    final buf = malloc<Uint8>(length);
    try {
      final n = _native.readMemory(_handle, address, buf, length);
      return Uint8List.fromList(buf.asTypedList(n));
    } finally {
      malloc.free(buf);
    }
  }

  bool saveState(String path) => Native.withStrings([path], (p) => _native.saveState(_handle, p[0]));
  bool loadState(String path) => Native.withStrings([path], (p) => _native.loadState(_handle, p[0]));
  bool saveSram() => _native.saveSram(_handle);

  /// Plays audio through AAudio (Android) or AVAudioEngine (iOS). Emulation
  /// then paces itself to the audio device clock.
  Future<void> startAudio() async {
    if (_audio) return;
    _audio = true;
    await _channel.invokeMethod('audioStart', {'player': _handle.address});
  }

  Future<void> stopAudio() async {
    if (!_audio) return;
    _audio = false;
    await _channel.invokeMethod('audioStop', {'player': _handle.address});
  }

  /// Stops emulation, writes battery saves and frees the player. A
  /// RetroAchievements game on it is unloaded and [SegaView]s still showing
  /// it are detached first; close waits for their platform calls.
  Future<void> close() => _closed ??= _close();

  Future<void>? _closed;

  Future<void> _close() async {
    if (isClosed) return;
    await PlayerLinks.of(this).drain();
    await stopAudio();
    await unbindControllers();
    final h = _handle;
    _handle = nullptr;
    _native.close(h);
  }
}
