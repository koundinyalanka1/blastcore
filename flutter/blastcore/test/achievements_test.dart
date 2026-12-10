// RetroAchievements end to end against a local mock server over real HTTP.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:blastcore/blastcore.dart';

final rom = '${Directory.current.path}/../../tests/roms/genesis_smoke.bin';

const patch = {
  'Success': true,
  'GameId': 1234,
  'Title': 'Smoke Test',
  'ConsoleId': 1,
  'ImageIconUrl': 'http://server/Images/1.png',
  'RichPresenceGameId': 1234,
  'RichPresencePatch': '',
  'Sets': [
    {
      'AchievementSetId': 1,
      'GameId': 1234,
      'Title': null,
      'Type': 'core',
      'ImageIconUrl': 'http://server/Images/1.png',
      'Achievements': [
        {
          'ID': 5501,
          'Title': 'Thirty frames',
          'Description': 'VBlank counter reaches 30',
          'Flags': 3,
          'Points': 5,
          'MemAddr': '0xH0000>=30',
          'Author': 'test',
          'BadgeName': '00001',
          'Created': 1,
          'Modified': 1,
        },
      ],
      'Leaderboards': [],
    },
  ],
};

/// A mock RetroAchievements server; [requests] collects each request's `r`.
Future<HttpServer> mockServer(List<String> requests, {void Function(String? agent)? onAgent}) async {
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
  server.listen((req) async {
    final body = await utf8.decoder.bind(req).join();
    onAgent?.call(req.headers.value(HttpHeaders.userAgentHeader));
    final r = Uri.splitQueryString(body)['r'];
    requests.add(r ?? '');
    final Object res = switch (r) {
      'login2' => {
        'Success': true,
        'User': 'Tester',
        'Token': 'T0K3N',
        'Score': 10,
        'SoftcoreScore': 5,
        'Messages': 0,
        'Permissions': 1,
        'AccountType': 'Registered',
      },
      'achievementsets' => patch,
      'startsession' => {'Success': true, 'Unlocks': [], 'HardcoreUnlocks': [], 'ServerNow': 1700000000},
      'awardachievement' => {
        'Success': true,
        'Score': 10,
        'SoftcoreScore': 10,
        'AchievementID': 5501,
        'AchievementsRemaining': 0,
      },
      _ => {'Success': true},
    };
    req.response
      ..headers.contentType = ContentType.json
      ..write(jsonEncode(res));
    await req.response.close();
  });
  return server;
}

void main() {
  test('login, identify, unlock and award through the Dart HTTP bridge', () async {
    final requests = <String>[];
    String? agent;
    final server = await mockServer(requests, onAgent: (a) => agent = a);

    final ra = RetroAchievements(userAgent: 'BlastcoreTest/1.0', host: 'http://127.0.0.1:${server.port}');
    ra.hardcore = false;
    final user = await ra.loginWithPassword('Tester', 'pa\$\$word');
    expect(user.token, 'T0K3N');
    expect(agent, startsWith('BlastcoreTest/1.0 rcheevos/'));

    final dir = Directory.systemTemp.createTempSync('sega_ra');
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    final unlocked = ra.events.firstWhere((e) => e.type == RaEventType.achievementTriggered);
    final game = await ra.loadGame(p, rom);
    expect(game.title, 'Smoke Test');
    expect(game.achievements.single.unlocked, isFalse);
    p.fastForward = true;
    p.start();
    final e = await unlocked.timeout(const Duration(seconds: 20));
    expect(e.id, 5501);
    expect(e.points, 5);
    for (var i = 0; i < 200 && !requests.contains('awardachievement'); i++) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    expect(requests, containsAllInOrder(['login2', 'achievementsets', 'startsession', 'awardachievement']));
    expect(ra.game!.achievements.single.unlocked, isTrue);
    expect(ra.saveProgress(), isNotEmpty);
    ra.unloadGame();
    await p.close();
    ra.dispose();
    await server.close(force: true);
    dir.deleteSync(recursive: true);
  });

  test('closing the player unloads its game first', () async {
    final server = await mockServer([]);
    final ra = RetroAchievements(userAgent: 'BlastcoreTest/1.0', host: 'http://127.0.0.1:${server.port}');
    ra.hardcore = false;
    await ra.loginWithPassword('Tester', 'secret');
    final dir = Directory.systemTemp.createTempSync('sega_ra');
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    await ra.loadGame(p, rom);
    p.fastForward = true;
    p.start();
    await Future<void>.delayed(const Duration(milliseconds: 100));
    // No unloadGame: the frame callback must be gone before the player is freed.
    await p.close();
    expect(ra.game, isNull);
    expect(() => ra.loadGame(p, rom), throwsStateError);
    ra.dispose();
    await server.close(force: true);
    dir.deleteSync(recursive: true);
  });
}
