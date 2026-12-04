/// Sega Mega Drive/Genesis, Sega CD, Pico, Master System, Game Gear and
/// SG-1000 emulation for Flutter, with RetroAchievements.
///
/// Emulation, presentation and audio run on native threads. Video is drawn
/// into a GPU-composited Flutter [Texture] by [SegaView]; audio plays through
/// AAudio (Android) or AVAudioEngine (iOS).
library;

export 'src/achievements.dart';
export 'src/buttons.dart';
export 'src/netplay.dart';
export 'src/player.dart';
export 'src/view.dart';
