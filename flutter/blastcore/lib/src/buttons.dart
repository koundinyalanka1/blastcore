import 'package:flutter/services.dart';

/// Genesis pad bits for [SegaPlayer.setButtons]. Master System, Game Gear and
/// SG-1000 read [b] as button 1, [c] as button 2 and [start] as Pause/Start.
abstract final class SegaButtons {
  static const up = 0x001, down = 0x002, left = 0x004, right = 0x008;
  static const b = 0x010, c = 0x020, a = 0x040, start = 0x080;
  static const z = 0x100, y = 0x200, x = 0x400, mode = 0x800;

  /// Gamepad (Android/iOS game controllers), Android TV remote and keyboard.
  static final Map<LogicalKeyboardKey, int> keyMap = {
    LogicalKeyboardKey.arrowUp: up,
    LogicalKeyboardKey.arrowDown: down,
    LogicalKeyboardKey.arrowLeft: left,
    LogicalKeyboardKey.arrowRight: right,
    LogicalKeyboardKey.gameButtonX: a,
    LogicalKeyboardKey.gameButtonA: b,
    LogicalKeyboardKey.gameButtonB: c,
    LogicalKeyboardKey.gameButtonLeft1: x,
    LogicalKeyboardKey.gameButtonY: y,
    LogicalKeyboardKey.gameButtonRight1: z,
    LogicalKeyboardKey.gameButtonStart: start,
    LogicalKeyboardKey.gameButtonSelect: mode,
    // TV remote centre button and media keys.
    LogicalKeyboardKey.select: b,
    LogicalKeyboardKey.mediaPlayPause: start,
    // Keyboard.
    LogicalKeyboardKey.keyA: a,
    LogicalKeyboardKey.keyS: b,
    LogicalKeyboardKey.keyD: c,
    LogicalKeyboardKey.keyQ: x,
    LogicalKeyboardKey.keyW: y,
    LogicalKeyboardKey.keyE: z,
    LogicalKeyboardKey.enter: start,
    LogicalKeyboardKey.shiftRight: mode,
  };
}
