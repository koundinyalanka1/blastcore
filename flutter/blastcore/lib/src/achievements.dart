import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'bindings.dart';
import 'lifecycle.dart';
import 'player.dart';

/// Event types from rcheevos (`RC_CLIENT_EVENT_*`).
abstract final class RaEventType {
  static const achievementTriggered = 1;
  static const leaderboardStarted = 2;
  static const leaderboardFailed = 3;
  static const leaderboardSubmitted = 4;
  static const challengeIndicatorShow = 5;
  static const challengeIndicatorHide = 6;
  static const progressIndicatorShow = 7;
  static const progressIndicatorHide = 8;
  static const progressIndicatorUpdate = 9;
  static const leaderboardTrackerShow = 10;
  static const leaderboardTrackerHide = 11;
  static const leaderboardTrackerUpdate = 12;
  static const reset = 13;
  static const gameCompleted = 14;
  static const serverError = 15;
  static const disconnected = 16;
  static const reconnected = 17;
  static const subsetCompleted = 18;
}

class RaEvent {
  RaEvent(this.json);
  final Map<String, dynamic> json;
  int get type => json['type'] as int;
  int? get id => json['id'] as int?;
  String? get title => json['title'] as String?;
  String? get description => json['description'] as String?;
  int? get points => json['points'] as int?;
  String? get badgeUrl => json['badge'] as String?;
  @override
  String toString() => 'RaEvent($json)';
}

class RaUser {
  RaUser(Map<String, dynamic> j)
    : username = j['user'] as String,
      displayName = j['display'] as String?,
      token = j['token'] as String,
      score = j['score'] as int;
  final String username;
  final String? displayName;

  /// Store this (securely) to log in later with [RetroAchievements.loginWithToken].
  final String token;
  final int score;
}

class RaAchievement {
  RaAchievement(Map<String, dynamic> j)
    : id = j['id'] as int,
      title = j['title'] as String? ?? '',
      description = j['description'] as String? ?? '',
      points = j['points'] as int,
      unlocked = j['unlocked'] as bool,
      badgeUrl = j['badge'] as String?;
  final int id;
  final String title, description;
  final int points;
  final bool unlocked;
  final String? badgeUrl;
}

class RaGame {
  RaGame(Map<String, dynamic> j)
    : id = j['id'] as int,
      title = j['title'] as String? ?? '',
      badgeUrl = j['badge'] as String?,
      achievements = [for (final a in j['achievements'] as List) RaAchievement(a as Map<String, dynamic>)];
  final int id;
  final String title;
  final String? badgeUrl;
  final List<RaAchievement> achievements;
}

class RaException implements Exception {
  RaException(this.message);
  final String message;
  @override
  String toString() => 'RaException: $message';
}

/// RetroAchievements through the official rcheevos client. Achievements are
/// evaluated natively on the emulation thread after every frame; this class
/// performs rcheevos' HTTP requests and surfaces its results and [events].
class RetroAchievements {
  /// [userAgent] should name your app and version (`MyApp/1.2`); the
  /// rcheevos clause is appended. [host] overrides retroachievements.org.
  RetroAchievements({required String userAgent, String? host, HttpClient? httpClient})
    : _native = Native.instance,
      _http = httpClient ?? HttpClient() {
    _notify = NativeCallable<Void Function()>.listener(_drain);
    _ra = _native.raCreate(_notify.nativeFunction);
    if (host != null) Native.withStrings([host], (p) => _native.raSetHost(_ra, p[0]));
    final buf = malloc<Uint8>(256).cast<Utf8>();
    try {
      final n = _native.raUserAgent(_ra, buf, 256);
      _userAgent = '$userAgent ${buf.toDartString(length: n)}';
    } finally {
      malloc.free(buf);
    }
  }

  final Native _native;
  final HttpClient _http;
  late final NativeCallable<Void Function()> _notify;
  late final Handle _ra;
  late final String _userAgent;
  final _events = StreamController<RaEvent>.broadcast();
  Completer<void>? _login, _game;
  SegaPlayer? _player;
  bool _disposed = false;

  /// Unlocks, leaderboard, progress and server events; show them as
  /// notifications.
  Stream<RaEvent> get events => _events.stream;

  bool get hardcore => _native.raHardcore(_ra);

  /// Hardcore mode (on by default) forbids state loads, cheats and slow
  /// motion; the app must enforce that while it is on.
  set hardcore(bool on) => _native.raSetHardcore(_ra, on);

  Future<RaUser> loginWithPassword(String username, String password) {
    final done = _login = Completer<void>();
    Native.withStrings([username, password], (p) => _native.raLoginPassword(_ra, p[0], p[1]));
    return done.future.then((_) => user!);
  }

  Future<RaUser> loginWithToken(String username, String token) {
    final done = _login = Completer<void>();
    Native.withStrings([username, token], (p) => _native.raLoginToken(_ra, p[0], p[1]));
    return done.future.then((_) => user!);
  }

  void logout() => _native.raLogout(_ra);

  RaUser? get user => _json(_native.raUser(_ra), RaUser.new);

  /// Identifies [content] by its RetroAchievements hash and starts tracking
  /// its achievements on [player]. Call before or after [SegaPlayer.start].
  /// Closing the player unloads the game.
  Future<RaGame> loadGame(SegaPlayer player, String content) {
    final links = PlayerLinks.of(player);
    if (player.isClosed || links.closing) throw StateError('the player is closed');
    final done = _game = Completer<void>();
    _forgetPlayer();
    _player = player;
    links.onClose(unloadGame);
    Native.withStrings([content], (p) => _native.raLoadGame(_ra, player.handle, p[0]));
    return done.future.then((_) => game!);
  }

  void unloadGame() {
    _native.raUnloadGame(_ra);
    _forgetPlayer();
  }

  void _forgetPlayer() {
    final p = _player;
    if (p != null) PlayerLinks.of(p).cancelOnClose(unloadGame);
    _player = null;
  }

  RaGame? get game => _json(_native.raGame(_ra), RaGame.new);

  /// Call about once a second while the game is paused (keeps the session alive).
  void idle() => _native.raIdle(_ra);

  /// Call after [SegaPlayer.reset].
  void reset() => _native.raReset(_ra);

  /// Achievement progress to keep with a save state.
  Uint8List saveProgress() {
    final n = _native.raProgressSize(_ra);
    final buf = malloc<Uint8>(n);
    try {
      return _native.raSaveProgress(_ra, buf, n) ? Uint8List.fromList(buf.asTypedList(n)) : Uint8List(0);
    } finally {
      malloc.free(buf);
    }
  }

  bool loadProgress(Uint8List data) {
    final buf = malloc<Uint8>(data.length);
    try {
      buf.asTypedList(data.length).setAll(0, data);
      return _native.raLoadProgress(_ra, buf, data.length);
    } finally {
      malloc.free(buf);
    }
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    if (_player != null) unloadGame();
    _native.raDestroy(_ra);
    _notify.close();
    _events.close();
    _http.close(force: true);
  }

  T? _json<T>(Pointer<Utf8> p, T Function(Map<String, dynamic>) make) {
    if (p == nullptr) return null;
    try {
      return make(jsonDecode(p.toDartString()) as Map<String, dynamic>);
    } finally {
      _native.raFree(p);
    }
  }

  void _drain() {
    if (_disposed) return;
    for (var p = _native.raPoll(_ra); p != nullptr; p = _native.raPoll(_ra)) {
      final m = _json(p, (j) => j)!;
      switch (m['kind']) {
        case 'http':
          _request(m['id'] as int, m['url'] as String, m['post'] as String?, m['type'] as String?);
        case 'login':
          _complete(_login, m);
        case 'game':
          _complete(_game, m);
        case 'event':
          _events.add(RaEvent(m));
      }
    }
  }

  void _complete(Completer<void>? c, Map<String, dynamic> m) {
    if (c == null || c.isCompleted) return;
    if (m['ok'] == true) {
      c.complete();
    } else {
      c.completeError(RaException(m['error'] as String? ?? 'failed'));
    }
  }

  Future<void> _request(int id, String url, String? post, String? type) async {
    int status;
    List<int> body;
    try {
      final req = post == null ? await _http.getUrl(Uri.parse(url)) : await _http.postUrl(Uri.parse(url));
      req.headers.set(HttpHeaders.userAgentHeader, _userAgent);
      if (post != null) {
        req.headers.set(HttpHeaders.contentTypeHeader, type ?? 'application/x-www-form-urlencoded');
        req.add(utf8.encode(post));
      }
      final res = await req.close();
      status = res.statusCode;
      body = await res.fold<List<int>>([], (a, b) => a..addAll(b));
    } catch (_) {
      status = -2; // RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR
      body = const [];
    }
    if (_disposed) return;
    final buf = malloc<Uint8>(body.length + 1);
    try {
      buf.asTypedList(body.length).setAll(0, body);
      buf[body.length] = 0;
      _native.raHttpResponse(_ra, id, status, buf, body.length);
    } finally {
      malloc.free(buf);
    }
  }
}
