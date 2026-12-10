/// What [SegaPlayer.close] finishes before it frees the native player.
/// Package-internal: `blastcore.dart` does not export it.
library;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'player.dart';

/// Platform calls still in flight for a player, textures still attached to
/// it, and RetroAchievements games still loaded on it. Platform code runs a
/// channel call later, on its own thread, so a `detach` sent just before
/// [SegaPlayer.close] would otherwise reach a freed player.
class PlayerLinks {
  PlayerLinks._();

  static const _channel = MethodChannel('blastcore');
  static final _links = Expando<PlayerLinks>('blastcore player links');

  static PlayerLinks of(SegaPlayer player) => _links[player] ??= PlayerLinks._();

  final _pending = <Future<void>>{};
  final _textures = <int>{};
  final _beforeClose = <void Function()>{};
  AppLifecycleListener? _lifecycle;

  /// Set when [SegaPlayer.close] starts; nothing new may attach afterwards.
  bool closing = false;

  /// Keeps the player open until [call] completes.
  Future<T> track<T>(Future<T> call) {
    final done = call.then<void>((_) {}, onError: (Object _) {});
    _pending.add(done);
    done.whenComplete(() => _pending.remove(done));
    return call;
  }

  /// Attaches a GPU texture to [player]; returns its id. While a view is
  /// attached, battery saves are written when the app is paused: mobile
  /// systems can end a backgrounded app without it closing the player.
  Future<int?> attach(SegaPlayer player, int width, int height) {
    _lifecycle ??= AppLifecycleListener(
      onPause: () {
        if (!player.isClosed && !closing) player.saveSram();
      },
    );
    final args = {'player': player.handle.address, 'width': width, 'height': height};
    return track(
      _channel.invokeMethod<int>('attach', args).then((id) {
        // Registered before the tracked call completes, so close sees it.
        if (id != null) _textures.add(id);
        return id;
      }),
    );
  }

  /// Detaches texture [id] unless close already did.
  Future<void> detach(int id) =>
      _textures.remove(id) ? track(_channel.invokeMethod<void>('detach', {'texture': id})) : Future.value();

  /// Runs [f] when close starts, before anything is freed.
  void onClose(void Function() f) => _beforeClose.add(f);

  void cancelOnClose(void Function() f) => _beforeClose.remove(f);

  /// Runs the close callbacks, detaches the remaining textures and waits for
  /// every platform call in flight.
  Future<void> drain() async {
    closing = true;
    _lifecycle?.dispose();
    _lifecycle = null;
    for (final f in _beforeClose.toList()) {
      f();
    }
    _beforeClose.clear();
    while (_textures.isNotEmpty || _pending.isNotEmpty) {
      _textures.toList().forEach(detach);
      await Future.wait(_pending.toList());
    }
  }
}
