import 'dart:async';
import 'dart:ffi';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'bindings.dart';
import 'player.dart';

/// Netplay session state.
enum SegaNetState { idle, connecting, syncing, running, ended }

/// Why a session ended.
enum SegaNetEndReason { none, timeout, peerLeft, rejected, stopped }

/// Why a session ended with [SegaNetEndReason.rejected].
enum SegaNetRejection {
  /// The host gave no reason (a build from before reasons were sent).
  unknown,

  /// The host's build speaks another netplay protocol version.
  version,

  /// The host plays another game, or the same game as another console.
  game,

  /// The host's session already has all its devices.
  full,

  /// The players asked for are taken, or no player is free.
  players,

  /// A state did not load: the host's, when joining, or a saved frame that a
  /// rollback needed.
  state,
}

/// Snapshot of a netplay session.
class SegaNetStatus {
  SegaNetStatus._(NetStatusStruct s)
    : state = SegaNetState.values[s.state.clamp(0, 4)],
      peer = s.peer,
      devices = s.peers,
      users = s.users,
      delay = s.delay,
      endReason = SegaNetEndReason.values[s.reason.clamp(0, 4)],
      rejection = s.reason == SegaNetEndReason.rejected.index
          ? SegaNetRejection.values[s.reject < SegaNetRejection.values.length ? s.reject : 0]
          : null,
      frame = s.frame,
      rollbacks = s.rollbacks,
      rollbackFrames = s.rollbackFrames,
      stalls = s.stalls,
      syncChecks = s.syncs,
      desyncs = s.desyncs,
      rttMs = s.rttMs,
      port = s.port;

  final SegaNetState state;

  /// This device's index (0 = host) and the number of devices.
  final int peer, devices;

  /// Player mask this device controls (bit n = player n + 1).
  final int users;
  final int delay;
  final SegaNetEndReason endReason;

  /// Why the session was rejected; null unless [endReason] is
  /// [SegaNetEndReason.rejected].
  final SegaNetRejection? rejection;
  final int frame, rollbacks, rollbackFrames, stalls;

  /// State-hash comparisons that matched / did not match.
  final int syncChecks, desyncs;
  final int rttMs;

  /// Local UDP port (0 when relayed).
  final int port;

  /// First player this device controls, for [SegaPlayer.bindControllers].
  int get firstUser => users == 0 ? 0 : (users & -users).bitLength - 1;

  @override
  String toString() => 'SegaNetStatus($state, peer $peer/$devices, users $users, frame $frame, '
      'rollbacks $rollbacks, desyncs $desyncs, rtt ${rttMs}ms, $endReason'
      '${rejection == null ? '' : ' ($rejection)'})';
}

/// Rollback netplay for 2-4 devices (up to 8 players with multitaps). Every
/// device runs the game; remote input is predicted and frames are re-run
/// when it arrives. Guests connect to the host, which forwards inputs and
/// sends its state (including SRAM and port devices) before the first frame.
/// A guest saves its own SRAM when it joins and does not write the host's
/// over it afterwards ([SegaPlayer.saveSram] and [SegaPlayer.close] skip the
/// write until a local state is loaded). Guest snapshots keep the host's
/// battery RAM isolated when reloaded. The host rejects a guest
/// ([SegaNetEndReason.rejected]) whose game differs, compared as loaded (the
/// whole ROM, or a Sega CD's BIOS and a sample of its disc), whose Blastcore
/// build speaks another netplay protocol version, that comes once the session
/// has all its devices, or that asks for a player already taken; the guest's
/// [SegaNetStatus.rejection] says which.
/// RetroAchievements hardcore mode is switched off while connected.
extension SegaNetplay on SegaPlayer {
  static const defaultPort = 7845;

  /// Hosts over UDP (IPv6 and IPv4) for [devices] devices on [port] (0 picks
  /// a free port).
  /// [users] is the host's player mask (0 = player 1). [delay] frames of
  /// input delay (0-8) trade latency for fewer rollbacks. Returns the bound
  /// port, or null if the socket could not be opened.
  int? hostNetplay({int port = defaultPort, int devices = 2, int users = 0, int delay = 2}) {
    final p = Native.instance.netHost(handle, port, devices, users, delay);
    return p == 0 ? null : p;
  }

  /// Joins `host`, `host:port` or `[ipv6]:port` over UDP, as [users] (0 =
  /// next free player). Returns false if saving local progress fails.
  bool joinNetplay(String address, {int users = 0}) =>
      Native.withStrings([address], (s) => Native.instance.netJoin(handle, s[0], users));

  /// Netplay whose packets [send] carries (for example through a relay
  /// server); feed packets received for this session to [receive]. A guest's
  /// host is endpoint 0. Returns a pump that must be cancelled on leaving.
  /// Throws [StateError] if a guest cannot save its local progress.
  Timer relayNetplay({
    required bool host,
    required void Function(int endpoint, Uint8List packet) send,
    int devices = 2,
    int users = 0,
    int delay = 2,
  }) {
    final native = Native.instance;
    native.netRelay(handle, host, devices, users, delay);
    if (!host && netplay.state == SegaNetState.idle) {
      throw StateError('Could not start relay netplay. Check the local battery save.');
    }
    return Timer.periodic(const Duration(milliseconds: 2), (t) {
      if (isClosed) return t.cancel();
      final ep = calloc<Uint32>();
      final buf = malloc<Uint8>(1280);
      try {
        for (var n = native.netNextPacket(handle, ep, buf, 1280); n > 0; n = native.netNextPacket(handle, ep, buf, 1280)) {
          send(ep.value, Uint8List.fromList(buf.asTypedList(n)));
        }
      } finally {
        calloc.free(ep);
        malloc.free(buf);
      }
    });
  }

  /// Delivers a relayed packet from [endpoint].
  void receive(int endpoint, Uint8List packet) {
    final buf = malloc<Uint8>(packet.length);
    try {
      buf.asTypedList(packet.length).setAll(0, packet);
      Native.instance.netReceive(handle, endpoint, buf, packet.length);
    } finally {
      malloc.free(buf);
    }
  }

  /// Leaves the session; the game keeps running locally.
  void stopNetplay() => Native.instance.netStop(handle);

  SegaNetStatus get netplay {
    final s = calloc<NetStatusStruct>();
    try {
      Native.instance.netStatus(handle, s);
      return SegaNetStatus._(s.ref);
    } finally {
      calloc.free(s);
    }
  }
}
