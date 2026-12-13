// Runs against desktop builds of the native libraries:
//   bash scripts/check-flutter.sh   (sets BLASTCORE_LIB_DIR)
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:blastcore/blastcore.dart';

final rom = '${Directory.current.path}/../../tests/roms/genesis_smoke.bin';

Future<void> until(bool Function() done) async {
  final end = DateTime.now().add(const Duration(seconds: 20));
  while (!done() && DateTime.now().isBefore(end)) {
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

void main() {
  late Directory dir;
  setUp(() => dir = Directory.systemTemp.createTempSync('sega_net'));
  tearDown(() => dir.deleteSync(recursive: true));

  test('a guest can retry after a failed battery save', () async {
    final guest = SegaPlayer.open(rom, systemDir: dir.path, saveDir: dir.path)!;
    addTearDown(guest.close);
    final blocker = Directory('${dir.path}/genesis_smoke.srm.tmp')..createSync();
    expect(guest.joinNetplay('127.0.0.1:7845'), isFalse);
    expect(() => guest.relayNetplay(host: false, send: (_, _) {}), throwsStateError);
    expect(guest.netplay.state, SegaNetState.idle);

    blocker.deleteSync();
    final pump = guest.relayNetplay(host: false, send: (_, _) {});
    addTearDown(pump.cancel);
    expect(guest.netplay.state, SegaNetState.connecting);
    expect(File('${dir.path}/genesis_smoke.srm').existsSync(), isTrue);
  });

  test('two players stay in sync over UDP', () async {
    final host = SegaPlayer.open(rom, systemDir: dir.path)!;
    final guest = SegaPlayer.open(rom, systemDir: dir.path)!;
    final port = host.hostNetplay(port: 0, delay: 1)!;
    expect(guest.joinNetplay('127.0.0.1:$port'), isTrue);
    host.setButtons(0, SegaButtons.start);
    guest.setButtons(1, SegaButtons.a);
    host.start();
    guest.start();
    await until(() => host.frameCount >= 180 && guest.frameCount >= 180);
    final h = host.netplay, g = guest.netplay;
    expect(h.state, SegaNetState.running, reason: '$h');
    expect(g.state, SegaNetState.running, reason: '$g');
    expect((h.users, g.users, g.peer, g.firstUser), (1, 2, 1, 1));
    expect(h.desyncs + g.desyncs, 0);
    await until(() => host.netplay.syncChecks > 0);
    expect(host.netplay.syncChecks, greaterThan(0));
    guest.stopNetplay();
    await until(() => host.netplay.state == SegaNetState.ended);
    expect(host.netplay.endReason, SegaNetEndReason.peerLeft);
    await host.close();
    await guest.close();
  });

  test('a rejected guest learns why', () async {
    final sms = '${Directory.current.path}/../../tests/roms/sms_smoke.bin';
    for (final (game, users, why) in [
      (sms, 0, SegaNetRejection.game),
      (rom, 1, SegaNetRejection.players),
    ]) {
      final host = SegaPlayer.open(rom, systemDir: dir.path)!;
      final guest = SegaPlayer.open(game, systemDir: dir.path)!;
      final port = host.hostNetplay(port: 0)!;
      expect(guest.joinNetplay('127.0.0.1:$port', users: users), isTrue);
      host.start();
      guest.start();
      await until(() => guest.netplay.state == SegaNetState.ended);
      final g = guest.netplay;
      expect((g.endReason, g.rejection), (SegaNetEndReason.rejected, why), reason: '$g');
      expect(host.netplay.state, SegaNetState.connecting);
      expect(host.netplay.rejection, isNull);
      await host.close();
      await guest.close();
    }
  });

  test('relayed packets carry a session', () async {
    final host = SegaPlayer.open(rom, systemDir: dir.path)!;
    final guest = SegaPlayer.open(rom, systemDir: dir.path)!;
    final pumps = [
      host.relayNetplay(host: true, send: (ep, p) => guest.receive(0, p)),
      guest.relayNetplay(host: false, send: (ep, p) => host.receive(7, p)),
    ];
    host.start();
    guest.start();
    await until(() => guest.frameCount >= 60 && host.frameCount >= 60);
    expect(guest.netplay.state, SegaNetState.running, reason: '${guest.netplay}');
    expect(guest.netplay.port, 0);
    for (final t in pumps) {
      t.cancel();
    }
    await host.close();
    await guest.close();
  });
}
