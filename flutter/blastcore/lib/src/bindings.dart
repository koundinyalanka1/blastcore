import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';

typedef Handle = Pointer<Void>;

/// Native entry points of the player (`libblastcore`) and the
/// RetroAchievements glue (`libsega_host`).
class Native {
  Native._(DynamicLibrary player, DynamicLibrary host)
    : open = player.lookupFunction<
        Handle Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>),
        Handle Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>)
      >('smp_open'),
      close = player.lookupFunction<Void Function(Handle), void Function(Handle)>('smp_close'),
      start = player.lookupFunction<Void Function(Handle), void Function(Handle)>('smp_start'),
      reset = player.lookupFunction<Void Function(Handle), void Function(Handle)>('smp_reset'),
      setPaused = player.lookupFunction<Void Function(Handle, Bool), void Function(Handle, bool)>(
        'smp_set_paused',
      ),
      setFastForward = player
          .lookupFunction<Void Function(Handle, Bool), void Function(Handle, bool)>(
            'smp_set_fast_forward',
          ),
      setFrameskip = player
          .lookupFunction<Void Function(Handle, Uint32), void Function(Handle, int)>(
            'smp_set_frameskip',
          ),
      setButtons = player
          .lookupFunction<
            Void Function(Handle, Uint32, Uint32),
            void Function(Handle, int, int)
          >('smp_set_buttons'),
      setPortDevice = player
          .lookupFunction<
            Bool Function(Handle, Uint32, Uint32),
            bool Function(Handle, int, int)
          >('smp_set_port_device'),
      userCount = player.lookupFunction<Uint32 Function(Handle), int Function(Handle)>(
        'smp_user_count',
      ),
      setPointer = player
          .lookupFunction<
            Void Function(Handle, Int16, Int16, Bool),
            void Function(Handle, int, int, bool)
          >('smp_set_pointer'),
      videoSize = player
          .lookupFunction<
            Void Function(Handle, Pointer<Uint32>, Pointer<Uint32>),
            void Function(Handle, Pointer<Uint32>, Pointer<Uint32>)
          >('smp_video_size'),
      copyFrame = player
          .lookupFunction<
            Uint64 Function(Handle, Pointer<Uint8>, Size, Size, Uint32),
            int Function(Handle, Pointer<Uint8>, int, int, int)
          >('smp_copy_frame'),
      setAudioRate = player
          .lookupFunction<Void Function(Handle, Uint32), void Function(Handle, int)>(
            'smp_set_audio_rate',
          ),
      readAudio = player
          .lookupFunction<
            Size Function(Handle, Pointer<Int16>, Size),
            int Function(Handle, Pointer<Int16>, int)
          >('smp_read_audio'),
      saveState = player
          .lookupFunction<Bool Function(Handle, Pointer<Utf8>), bool Function(Handle, Pointer<Utf8>)>(
            'smp_save_state',
          ),
      loadState = player
          .lookupFunction<Bool Function(Handle, Pointer<Utf8>), bool Function(Handle, Pointer<Utf8>)>(
            'smp_load_state',
          ),
      saveSram = player.lookupFunction<Bool Function(Handle), bool Function(Handle)>('smp_save_sram'),
      consoleId = player.lookupFunction<Uint32 Function(Handle), int Function(Handle)>(
        'smp_console_id',
      ),
      readMemory = player
          .lookupFunction<
            Uint32 Function(Handle, Uint32, Pointer<Uint8>, Uint32),
            int Function(Handle, int, Pointer<Uint8>, int)
          >('smp_read_memory'),
      frameCount = player.lookupFunction<Uint64 Function(Handle), int Function(Handle)>(
        'smp_frame_count',
      ),
      fps = player.lookupFunction<Double Function(Handle), double Function(Handle)>('smp_fps'),
      load = player.lookupFunction<Double Function(Handle), double Function(Handle)>('smp_load'),
      netHost = player
          .lookupFunction<
            Uint32 Function(Handle, Uint16, Uint32, Uint32, Uint32),
            int Function(Handle, int, int, int, int)
          >('smp_net_host'),
      netJoin = player
          .lookupFunction<
            Bool Function(Handle, Pointer<Utf8>, Uint32),
            bool Function(Handle, Pointer<Utf8>, int)
          >('smp_net_join'),
      netRelay = player
          .lookupFunction<
            Void Function(Handle, Bool, Uint32, Uint32, Uint32),
            void Function(Handle, bool, int, int, int)
          >('smp_net_relay'),
      netReceive = player
          .lookupFunction<
            Void Function(Handle, Uint32, Pointer<Uint8>, Size),
            void Function(Handle, int, Pointer<Uint8>, int)
          >('smp_net_receive'),
      netNextPacket = player
          .lookupFunction<
            Size Function(Handle, Pointer<Uint32>, Pointer<Uint8>, Size),
            int Function(Handle, Pointer<Uint32>, Pointer<Uint8>, int)
          >('smp_net_next_packet'),
      netStop = player.lookupFunction<Void Function(Handle), void Function(Handle)>('smp_net_stop'),
      netStatus = player
          .lookupFunction<
            Uint32 Function(Handle, Pointer<NetStatusStruct>),
            int Function(Handle, Pointer<NetStatusStruct>)
          >('smp_net_status'),
      raCreate = host
          .lookupFunction<
            Handle Function(Pointer<NativeFunction<Void Function()>>),
            Handle Function(Pointer<NativeFunction<Void Function()>>)
          >('sega_ra_create'),
      raDestroy = host.lookupFunction<Void Function(Handle), void Function(Handle)>(
        'sega_ra_destroy',
      ),
      raPoll = host.lookupFunction<Pointer<Utf8> Function(Handle), Pointer<Utf8> Function(Handle)>(
        'sega_ra_poll',
      ),
      raFree = host.lookupFunction<Void Function(Pointer<Utf8>), void Function(Pointer<Utf8>)>(
        'sega_ra_free',
      ),
      raHttpResponse = host
          .lookupFunction<
            Void Function(Handle, Int64, Int32, Pointer<Uint8>, Size),
            void Function(Handle, int, int, Pointer<Uint8>, int)
          >('sega_ra_http_response'),
      raSetHost = host
          .lookupFunction<Void Function(Handle, Pointer<Utf8>), void Function(Handle, Pointer<Utf8>)>(
            'sega_ra_set_host',
          ),
      raUserAgent = host
          .lookupFunction<
            Size Function(Handle, Pointer<Utf8>, Size),
            int Function(Handle, Pointer<Utf8>, int)
          >('sega_ra_user_agent'),
      raSetHardcore = host
          .lookupFunction<Void Function(Handle, Bool), void Function(Handle, bool)>(
            'sega_ra_set_hardcore',
          ),
      raHardcore = host.lookupFunction<Bool Function(Handle), bool Function(Handle)>(
        'sega_ra_hardcore',
      ),
      raLoginPassword = host
          .lookupFunction<
            Void Function(Handle, Pointer<Utf8>, Pointer<Utf8>),
            void Function(Handle, Pointer<Utf8>, Pointer<Utf8>)
          >('sega_ra_login_password'),
      raLoginToken = host
          .lookupFunction<
            Void Function(Handle, Pointer<Utf8>, Pointer<Utf8>),
            void Function(Handle, Pointer<Utf8>, Pointer<Utf8>)
          >('sega_ra_login_token'),
      raLogout = host.lookupFunction<Void Function(Handle), void Function(Handle)>(
        'sega_ra_logout',
      ),
      raUser = host.lookupFunction<Pointer<Utf8> Function(Handle), Pointer<Utf8> Function(Handle)>(
        'sega_ra_user',
      ),
      raLoadGame = host
          .lookupFunction<
            Void Function(Handle, Handle, Pointer<Utf8>),
            void Function(Handle, Handle, Pointer<Utf8>)
          >('sega_ra_load_game'),
      raUnloadGame = host.lookupFunction<Void Function(Handle), void Function(Handle)>(
        'sega_ra_unload_game',
      ),
      raGame = host.lookupFunction<Pointer<Utf8> Function(Handle), Pointer<Utf8> Function(Handle)>(
        'sega_ra_game',
      ),
      raIdle = host.lookupFunction<Void Function(Handle), void Function(Handle)>('sega_ra_idle'),
      raReset = host.lookupFunction<Void Function(Handle), void Function(Handle)>('sega_ra_reset'),
      raProgressSize = host.lookupFunction<Size Function(Handle), int Function(Handle)>(
        'sega_ra_progress_size',
      ),
      raSaveProgress = host
          .lookupFunction<
            Bool Function(Handle, Pointer<Uint8>, Size),
            bool Function(Handle, Pointer<Uint8>, int)
          >('sega_ra_save_progress'),
      raLoadProgress = host
          .lookupFunction<
            Bool Function(Handle, Pointer<Uint8>, Size),
            bool Function(Handle, Pointer<Uint8>, int)
          >('sega_ra_load_progress');

  /// Directory holding `libblastcore` and `libsega_host` on desktop hosts
  /// (used by tests); mobile platforms load the bundled libraries.
  static String? libraryDirectory = Platform.environment['BLASTCORE_LIB_DIR'];

  static Native? _instance;
  static Native get instance => _instance ??= _load();

  static Native _load() {
    final dir = libraryDirectory;
    // iOS links the xcframework statically; a macOS host loads the test
    // libraries from BLASTCORE_LIB_DIR.
    if (Platform.isIOS || (Platform.isMacOS && dir == null)) {
      return Native._(DynamicLibrary.process(), DynamicLibrary.process());
    }
    final ext = Platform.isMacOS ? 'dylib' : 'so';
    String path(String name) => dir == null ? 'lib$name.$ext' : '$dir/lib$name.$ext';
    return Native._(DynamicLibrary.open(path('blastcore')), DynamicLibrary.open(path('sega_host')));
  }

  final Handle Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>) open;
  final int Function(Handle, int, int, int, int) netHost;
  final bool Function(Handle, Pointer<Utf8>, int) netJoin;
  final void Function(Handle, bool, int, int, int) netRelay;
  final void Function(Handle, int, Pointer<Uint8>, int) netReceive;
  final int Function(Handle, Pointer<Uint32>, Pointer<Uint8>, int) netNextPacket;
  final void Function(Handle) netStop;
  final int Function(Handle, Pointer<NetStatusStruct>) netStatus;
  final void Function(Handle) close, start, reset;
  final void Function(Handle, bool) setPaused, setFastForward;
  final void Function(Handle, int) setFrameskip, setAudioRate;
  final void Function(Handle, int, int) setButtons;
  final bool Function(Handle, int, int) setPortDevice;
  final int Function(Handle) userCount;
  final void Function(Handle, int, int, bool) setPointer;
  final void Function(Handle, Pointer<Uint32>, Pointer<Uint32>) videoSize;
  final int Function(Handle, Pointer<Uint8>, int, int, int) copyFrame;
  final int Function(Handle, Pointer<Int16>, int) readAudio;
  final bool Function(Handle, Pointer<Utf8>) saveState, loadState;
  final bool Function(Handle) saveSram;
  final int Function(Handle) consoleId, frameCount;
  final int Function(Handle, int, Pointer<Uint8>, int) readMemory;
  final double Function(Handle) fps, load;

  final Handle Function(Pointer<NativeFunction<Void Function()>>) raCreate;
  final void Function(Handle) raDestroy, raLogout, raUnloadGame, raIdle, raReset;
  final Pointer<Utf8> Function(Handle) raPoll, raUser, raGame;
  final void Function(Pointer<Utf8>) raFree;
  final void Function(Handle, int, int, Pointer<Uint8>, int) raHttpResponse;
  final void Function(Handle, Pointer<Utf8>) raSetHost;
  final int Function(Handle, Pointer<Utf8>, int) raUserAgent;
  final void Function(Handle, bool) raSetHardcore;
  final bool Function(Handle) raHardcore;
  final void Function(Handle, Pointer<Utf8>, Pointer<Utf8>) raLoginPassword, raLoginToken;
  final void Function(Handle, Handle, Pointer<Utf8>) raLoadGame;
  final int Function(Handle) raProgressSize;
  final bool Function(Handle, Pointer<Uint8>, int) raSaveProgress, raLoadProgress;

  /// Calls [f] with native copies of [strings], freeing them afterwards.
  static T withStrings<T>(List<String?> strings, T Function(List<Pointer<Utf8>>) f) {
    final ptrs = [for (final s in strings) s == null ? nullptr.cast<Utf8>() : s.toNativeUtf8()];
    try {
      return f(ptrs);
    } finally {
      for (final p in ptrs) {
        if (p != nullptr) malloc.free(p);
      }
    }
  }
}

/// `smp_net_info` (include/sega_player.h).
final class NetStatusStruct extends Struct {
  @Uint32()
  external int state, peer, peers, users, delay, reason;
  @Uint64()
  external int frame, rollbacks, rollbackFrames, stalls;
  @Uint32()
  external int syncs, desyncs, rttMs, port, reject;
}
