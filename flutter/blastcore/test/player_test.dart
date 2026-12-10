// Runs against desktop builds of the native libraries:
//   bash scripts/check-flutter.sh   (sets BLASTCORE_LIB_DIR)
import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:blastcore/blastcore.dart';

final rom = '${Directory.current.path}/../../tests/roms/genesis_smoke.bin';

Future<void> waitFrames(SegaPlayer p, int n) async {
  final end = DateTime.now().add(const Duration(seconds: 20));
  while (p.frameCount < n && DateTime.now().isBefore(end)) {
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

void main() {
  late Directory dir;
  setUp(() => dir = Directory.systemTemp.createTempSync('sega_test'));
  tearDown(() => dir.deleteSync(recursive: true));

  test('runs frames on the native thread and exposes video, memory and states', () async {
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    expect(p.consoleId, 1);
    p.fastForward = true;
    p.start();
    await waitFrames(p, 60);
    expect(p.frameCount, greaterThanOrEqualTo(60));
    expect(p.videoSize, (320, 224));
    final frame = p.copyFrame()!;
    expect(frame.length, 320 * 224 * 4);
    final pixels = frame.buffer.asUint32List();
    expect(pixels.any((px) => px != pixels.first), isTrue, reason: 'tiles and sprite drawn');
    expect(p.readMemory(0, 16).length, 16);
    final state = '${dir.path}/s.state';
    expect(p.saveState(state), isTrue);
    expect(p.loadState(state), isTrue);
    expect(p.readAudio(256, rate: 48000).length, 512);
    await p.close();
    expect(p.isClosed, isTrue);
  });

  // Platform code runs channel calls later, on its own thread: a detach
  // processed after the native player is freed would use freed memory.
  const channel = MethodChannel('blastcore');

  testWidgets('close waits for a view that is still detaching', (tester) async {
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    final calls = <String>[];
    final busy = Completer<void>(); // the platform thread is busy until this completes
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'detach') await busy.future;
      calls.add(p.isClosed ? '${call.method} after close' : call.method);
      return call.method == 'attach' ? 7 : null;
    });
    await tester.pumpWidget(SegaView(player: p));
    await tester.pump();
    await tester.pumpWidget(const SizedBox());
    final closing = p.close();
    await tester.pump();
    busy.complete();
    await closing;
    expect(calls, ['attach', 'detach']);
    expect(p.isClosed, isTrue);
  });

  testWidgets('close detaches a view still showing the player', (tester) async {
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    final calls = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(p.isClosed ? '${call.method} after close' : call.method);
      return call.method == 'attach' ? 7 : null;
    });
    await tester.pumpWidget(SegaView(player: p));
    await tester.pump();
    await p.close();
    await tester.pumpWidget(const SizedBox());
    expect(calls, ['attach', 'detach']);
  });

  testWidgets('a view writes battery saves when the app is paused', (tester) async {
    final p = SegaPlayer.open(rom, systemDir: dir.path, saveDir: dir.path)!;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      channel,
      (call) async => call.method == 'attach' ? 7 : null,
    );
    await tester.pumpWidget(SegaView(player: p));
    await tester.pump();
    final srm = File('${dir.path}/genesis_smoke.srm');
    expect(srm.existsSync(), isFalse);
    const away = [AppLifecycleState.inactive, AppLifecycleState.hidden, AppLifecycleState.paused];
    away.forEach(tester.binding.handleAppLifecycleStateChanged);
    expect(srm.existsSync(), isTrue);
    away.reversed.skip(1).followedBy([AppLifecycleState.resumed]).forEach(tester.binding.handleAppLifecycleStateChanged);
    await tester.pumpWidget(const SizedBox());
    await p.close();
  });

  test('local multiplayer: Team Player gives four players', () async {
    final p = SegaPlayer.open(rom, systemDir: dir.path)!;
    expect(p.userCount, 2);
    expect(p.setPortDevice(0, SegaPortDevice.teamPlayer), isTrue);
    expect(p.userCount, 5);
    expect(p.setPortDevice(1, SegaPortDevice.teamPlayer), isTrue);
    expect(p.userCount, 8);
    expect(p.setPortDevice(0, SegaPortDevice.masterTap), isFalse);
    for (var u = 0; u < 8; u++) {
      p.setButtons(u, SegaButtons.start);
    }
    p.fastForward = true;
    p.start();
    await waitFrames(p, 10);
    await p.close();
  });

  test('rejects missing content', () {
    expect(SegaPlayer.open('${dir.path}/missing.md', systemDir: dir.path), isNull);
  });
}
