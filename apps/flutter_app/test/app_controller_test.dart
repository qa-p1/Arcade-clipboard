import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:arcade_clipboard/models.dart';
import 'package:arcade_clipboard/platform/desktop_adapter.dart';
import 'package:arcade_clipboard/services/app_controller.dart';
import 'package:arcade_clipboard/services/keyring_help.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'test_fakes/fake_core_api.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('failed startup blocks setup until retry succeeds', () async {
    final directory =
        await Directory.systemTemp.createTemp('arcade-start-test-');
    final core = FakeCoreApi(hasMesh: false);
    core.failures['initialize'] = Exception('Secure identity unavailable');
    final desktop = _TestDesktopAdapter();
    final controller = AppController(
      core: core,
      desktop: desktop,
      dataDirectory: directory,
      startInBackground: true,
    );
    addTearDown(() async {
      controller.dispose();
      await directory.delete(recursive: true);
    });
    await controller.start();
    final startupError = controller.error;
    expect(controller.ready, isFalse);
    // Even after a --background start: the error needs the user, and a second
    // launch or --quit must still reach this instance.
    expect(desktop.shown, 1);
    expect(desktop.listening, isTrue);
    await controller.createMesh('Laptop');
    await controller.joinMesh(invite: 'invite', deviceName: 'Laptop');
    expect(
        core.calls.where((call) =>
            call.operation == 'create_mesh' || call.operation == 'join'),
        isEmpty);
    expect(controller.error, startupError);
    core.failures.remove('initialize');
    await controller.start();
    expect(controller.ready, isTrue);
    await controller.createMesh('Laptop');
    expect(controller.hasMesh, isTrue);
  });

  test('onboarding validates a name, then creates and loads a mesh', () async {
    final fixture = await _Fixture.create();
    addTearDown(fixture.dispose);

    expect(fixture.controller.ready, isTrue);
    expect(fixture.controller.hasMesh, isFalse);

    await fixture.controller.createMesh('   ');
    expect(fixture.controller.error, 'Add a name for this device.');
    expect(fixture.core.calls.where((call) => call.operation == 'create_mesh'),
        isEmpty);

    await fixture.controller.createMesh('Studio laptop');
    expect(fixture.controller.hasMesh, isTrue);
    expect(fixture.controller.status?.deviceName, 'Studio laptop');
    expect(fixture.controller.error, isNull);
  });

  test('desktop capture defaults on but stays idle without session support',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);

    expect(fixture.controller.automaticDesktopCapture, isTrue);
    expect(fixture.controller.error, isNull);
    expect(fixture.core.calls.where((call) => call.operation == 'capture'),
        isEmpty);
  });

  test('device models preserve the owner role from the core API', () {
    final owner = MeshDevice.fromJson({
      'device_id': 'owner-id',
      'device_name': 'Owner',
      'platform': 'Device',
      'state': 'online',
      'is_owner': true,
    });
    final member = MeshDevice.fromJson({
      'device_id': 'member-id',
      'device_name': 'Phone',
      'platform': 'Device',
      'state': 'offline',
      'is_owner': false,
    });

    expect(owner.isOwner, isTrue);
    expect(member.isOwner, isFalse);
  });

  test('the local owner manages peers without being counted as a paired device',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);

    expect(fixture.controller.canManageDevices, isTrue);
    expect(fixture.controller.devices, isEmpty);
  });

  test(
      'pairing requests arrive through revision changes and expired requests are hidden',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);

    final now = DateTime.now().millisecondsSinceEpoch;
    fixture.core.setPendingPairings([
      {
        'session_id': 'active-session',
        'peer_name': 'Phone',
        'verification_code': '123 456',
        'expires_at': now + 60 * 1000,
        'direction': 'inbound',
        'state': 'awaiting_confirmation',
      },
      {
        'session_id': 'expired-session',
        'peer_name': 'Old phone',
        'verification_code': '000 000',
        'expires_at': now - 1,
        'direction': 'inbound',
        'state': 'awaiting_confirmation',
      },
    ]);
    fixture.core.signalChange(revision: 2);
    await Future<void>.delayed(Duration.zero);

    expect(fixture.controller.pairings.map((pairing) => pairing.sessionId),
        ['active-session']);
  });

  test(
      'outbound verification follows pending pairing status and clears when it ends',
      () async {
    final fixture = await _Fixture.create();
    addTearDown(fixture.dispose);

    await fixture.controller
        .joinMesh(invite: 'test-invite', deviceName: 'Phone');
    expect(fixture.controller.currentJoin?.sessionId, 'outbound-session');

    fixture.core.setPendingPairings([]);
    await fixture.controller.refreshStatus();

    expect(fixture.controller.currentJoin, isNull);
    expect(fixture.controller.notice, contains('request ended'));
  });

  test('later history searches win when an older request completes last',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final slow = Completer<Map<String, dynamic>>();
    final fast = Completer<Map<String, dynamic>>();
    fixture.core.historyReplies['slow'] = () => slow.future;
    fixture.core.historyReplies['fast'] = () => fast.future;

    final slowRequest = fixture.controller.refreshHistory(query: 'slow');
    final fastRequest = fixture.controller.refreshHistory(query: 'fast');
    fast.complete({
      'items': [_historyItem('fast', 'fast result')]
    });
    await fastRequest;
    slow.complete({
      'items': [_historyItem('slow', 'stale result')]
    });
    await slowRequest;

    expect(fixture.controller.query, 'fast');
    expect(fixture.controller.items.map((item) => item.id), ['fast']);
    expect(fixture.controller.historyLoading, isFalse);
  });

  test('core failures stay visible and can be cleared by a successful action',
      () async {
    final fixture = await _Fixture.create();
    addTearDown(fixture.dispose);
    fixture.core.failures['create_mesh'] =
        StateError('secure keyring is locked');

    await fixture.controller.createMesh('Laptop');
    expect(
        fixture.controller.error,
        keyStoreHelp('secure keyring is locked',
            os: Platform.operatingSystem,
            desktop: Platform.environment['XDG_CURRENT_DESKTOP']));
    expect(fixture.controller.hasMesh, isFalse);

    fixture.core.failures.remove('create_mesh');
    await fixture.controller.createMesh('Laptop');
    expect(fixture.controller.hasMesh, isTrue);
    expect(fixture.controller.error, isNull);
  });

  test('a dropped device connection is explained, not shown as a socket error',
      () async {
    final fixture = await _Fixture.create();
    addTearDown(fixture.dispose);
    fixture.core.failures['join'] =
        Exception('Device connection closed while reading a frame: early eof');

    await fixture.controller
        .joinMesh(invite: 'test-invite', deviceName: 'Phone');

    final error = fixture.controller.error!;
    expect(error, isNot(contains('frame')));
    expect(error, contains('new invite'));
  });

  test('settings update privacy, retention, and appearance state', () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);

    await fixture.controller.setPrivatePause(true);
    expect(fixture.controller.status?.paused, isTrue);

    await fixture.controller.setRetentionHours(168);
    expect(fixture.controller.retentionHours, 168);

    await fixture.controller.setRetentionHours(0);
    expect(fixture.controller.retentionHours, 0, reason: 'Forever');

    await fixture.controller.setRetentionHours(5);
    expect(fixture.controller.retentionHours, 0);
    expect(fixture.controller.error,
        'Choose a supported history retention period.');

    await fixture.controller.setMaxStorageMb(1024);
    expect(fixture.controller.maxStorageMb, 1024);

    await fixture.controller.setThemeMode(ThemeMode.dark);
    expect(fixture.controller.themeMode, ThemeMode.dark);
  });

  test('history and keyboard payloads honor Unix-millisecond expiry', () {
    final now = DateTime.now();
    final expiresAt = now.add(const Duration(minutes: 2));
    final item = ClipboardItem.fromJson({
      'id': 'clip-1',
      'origin_device': 'device-1',
      'source_name': 'Laptop',
      'created_at': now.millisecondsSinceEpoch,
      'expires_at': expiresAt.millisecondsSinceEpoch,
      'text': 'hello',
      'kind': 'text',
      'pinned': false,
    });

    expect(item.expiresAt,
        DateTime.fromMillisecondsSinceEpoch(expiresAt.millisecondsSinceEpoch));
    expect(item.isExpiredAt(now), isFalse);
    expect(
        item.toKeyboardJson()['expires_at'], expiresAt.millisecondsSinceEpoch);
    expect(
      ClipboardItem.fromJson({
        'id': 'clip-2',
        'created_at': now.millisecondsSinceEpoch,
        'expires_at': (now.millisecondsSinceEpoch - 1).toString(),
        'text': 'stale',
        'kind': 'text',
        'pinned': false,
      }).isExpiredAt(now),
      isTrue,
    );
  });

  test('manual capture adds history and private mode blocks the next capture',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);

    await fixture.controller.addText('A clip to share');
    expect(fixture.controller.items.single.text, 'A clip to share');
    await fixture.controller.setPrivatePause(true);
    await fixture.controller.addText('Keep this private');

    expect(fixture.controller.items, hasLength(1));
    expect(fixture.controller.error, contains('Resume sharing'));
    expect(fixture.core.calls.where((call) => call.operation == 'capture'),
        hasLength(1));
  });

  test('image payloads survive history and payload loading without text',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final bytes = Uint8List.fromList([137, 80, 78, 71]);

    await fixture.controller.addRepresentations(
      representations: [
        ClipRepresentation(
            mimeType: 'image/png', name: 'Screenshot.png', bytes: bytes)
      ],
      kind: 'image',
    );
    final item = fixture.controller.items.single;
    final payload = await fixture.controller.loadPayload(item);

    expect(item.kind, 'image');
    expect(item.canInsertText, isFalse);
    expect(payload.representations.single.bytes, bytes);
    expect(payload.representations.single.name, 'Screenshot.png');
  });

  test(
      'the picker puts pinned clips first, then the newest, and a pasted clip moves up',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final now = DateTime.now().millisecondsSinceEpoch;
    fixture.core.historyItems.addAll([
      {
        ..._historyItem('pinned', 'Old pinned'),
        'created_at': now - 60000,
        'pinned': true
      },
      {..._historyItem('older', 'Older'), 'created_at': now - 20000},
      {..._historyItem('new', 'Newest'), 'created_at': now - 10000},
    ]);

    await fixture.controller.refreshHistory();
    await fixture.controller.searchOverlay('');
    expect(fixture.controller.overlayItems.map((item) => item.id),
        ['pinned', 'new', 'older']);

    await fixture.controller.openOverlay();
    final older = fixture.controller.overlayItems
        .firstWhere((item) => item.id == 'older');
    await fixture.controller.selectOverlayItem(older);
    await fixture.controller.searchOverlay('');
    expect(fixture.controller.overlayItems.map((item) => item.id),
        ['pinned', 'older', 'new']);
    // The main history stays in the order clips were copied.
    expect(fixture.controller.items.map((item) => item.id),
        ['pinned', 'new', 'older']);
  });

  test('sound choices are kept, cleaned and sent to the core', () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    Map<String, Object?> lastSent() => fixture.core.calls
        .lastWhere((call) => call.operation == 'sound_setting')
        .arguments['values'] as Map<String, Object?>;

    // A fresh start follows all Arcade apps.
    expect(fixture.controller.soundEnabled, 'same');
    expect(lastSent(), isEmpty);

    await fixture.controller.setSoundChoice('sound_volume', '50');
    await fixture.controller.setSoundChoice('sound_enabled', 'false');
    expect(lastSent(), {'enabled': false, 'volume': 50});

    await fixture.controller.setSoundChoice('sound_frequent', 'true');
    expect(lastSent(), {'enabled': false, 'volume': 50, 'frequent': true});

    // A value the settings don't offer goes back to following the suite.
    await fixture.controller.setSoundChoice('sound_volume', '250');
    expect(fixture.controller.soundVolume, 'same');
    expect(lastSent(), {'enabled': false, 'frequent': true});

    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('sound_enabled'), 'false');
    expect(prefs.getString('sound_volume'), 'same');
  });

  test('a sound setting the core turns down never stops the start', () async {
    final directory =
        await Directory.systemTemp.createTemp('arcade-sound-start-test-');
    final core = FakeCoreApi(hasMesh: true);
    core.failures['sound_setting'] = Exception('No sound output');
    final controller = AppController(
      core: core,
      desktop: _TestDesktopAdapter(),
      dataDirectory: directory,
    );
    addTearDown(() async {
      controller.dispose();
      await directory.delete(recursive: true);
    });
    await controller.start();
    expect(controller.ready, isTrue);
    expect(controller.error, isNull);
  });

  test('a saved sound choice that is not offered reads as the suite', () {
    expect(soundChoice('sound_enabled', 'true'), 'true');
    expect(soundChoice('sound_enabled', 'loud'), 'same');
    expect(soundChoice('sound_volume', '75'), '75');
    expect(soundChoice('sound_volume', '60'), 'same');
    expect(soundChoice('sound_frequent', null), 'same');
  });

  test('a paste from the picker plays the paste sound; a copy does not',
      () async {
    final directory =
        await Directory.systemTemp.createTemp('arcade-sound-paste-test-');
    final core = FakeCoreApi(hasMesh: true);
    final desktop = _TestDesktopAdapter()..canPaste = true;
    final controller = AppController(
      core: core,
      desktop: desktop,
      dataDirectory: directory,
    );
    addTearDown(() async {
      controller.dispose();
      await directory.delete(recursive: true);
    });
    await controller.start();
    core.historyItems.add({
      ..._historyItem('a', 'Alpha'),
      'created_at': DateTime.now().millisecondsSinceEpoch - 10000
    });
    await controller.refreshHistory();
    Iterable<CoreCall> pasteSounds() => core.calls.where((call) =>
        call.operation == 'sound' && call.arguments['event'] == 'paste');

    await controller.copyLocally(controller.items.single);
    expect(pasteSounds(), isEmpty);

    await controller.openOverlay();
    final alpha = controller.overlayItems.firstWhere((item) => item.id == 'a');
    await controller.selectOverlayItem(alpha);
    expect(desktop.pasted, ['Alpha']);
    expect(pasteSounds(), hasLength(1));
  });

  test('picker ranking stays on this device and can be cleared', () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final now = DateTime.now().millisecondsSinceEpoch;
    fixture.core.historyItems.addAll([
      {..._historyItem('a', 'Alpha'), 'created_at': now - 20000},
      {..._historyItem('b', 'Beta'), 'created_at': now - 10000},
    ]);
    await fixture.controller.refreshHistory();
    await fixture.controller.openOverlay();
    final alpha =
        fixture.controller.overlayItems.firstWhere((item) => item.id == 'a');
    final callsBefore = fixture.core.calls.length;
    await fixture.controller.selectOverlayItem(alpha);
    // Nothing about the paste count reaches the core, so nothing syncs.
    final newCalls = fixture.core.calls
        .skip(callsBefore)
        .map((call) => '${call.operation} ${call.arguments}')
        .join('\n');
    expect(newCalls, isNot(contains('rank')));
    expect(fixture.controller.ranking.usesOf('a'), 1);
    final file = File('${fixture.directory.path}/picker-ranking.json');
    // The paste is recorded without waiting for the write; give a slow disk time.
    for (var i = 0; i < 40 && !await file.exists(); i++) {
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
    expect(await file.exists(), isTrue);
    expect(await file.readAsString(), isNot(contains('Alpha')));

    await fixture.controller.clearPickerRanking();
    expect(fixture.controller.ranking.isEmpty, isTrue);
    await fixture.controller.searchOverlay('');
    expect(fixture.controller.overlayItems.map((item) => item.id), ['b', 'a']);
  });

  test('clearing history preserves pinned clips across an active search',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    fixture.core.historyItems.addAll([
      {..._historyItem('pin', 'Keep'), 'pinned': true},
      _historyItem('delete-1', 'Current result'),
      _historyItem('delete-2', 'Outside the search'),
    ]);
    await fixture.controller.refreshHistory(query: 'Current');

    await fixture.controller.clearHistory();

    expect(fixture.core.historyItems.map((item) => item['id']), ['pin']);
    expect(fixture.controller.items, isEmpty);
  });

  test('CB-2: a copied folder becomes a clip and a mixed list keeps both',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final folder = Directory('${fixture.directory.path}/Projects')
      ..createSync();
    final file = File('${fixture.directory.path}/a.txt')
      ..writeAsStringSync('a');

    await fixture.desktop.richCapture!({
      'files': [file.path, folder.path]
    }, initial: false);
    final stored =
        fixture.core.calls.where((call) => call.operation == 'capture');
    expect(stored, hasLength(1));
    final names = (stored.single.arguments['representations'] as List)
        .map((value) => (value as Map)['name'])
        .toList();
    expect(names, ['a.txt', 'Projects']);

    await fixture.desktop.richCapture!({
      'files': [folder.path]
    }, initial: false);
    expect(fixture.core.calls.where((call) => call.operation == 'capture'),
        hasLength(2));
  });

  test('CB-7: an HTML-only copy is stored with a plain-text rendering',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    await fixture.desktop.richCapture!({
      'formats': [
        {
          'mimeType': 'text/html',
          'bytes': Uint8List.fromList(
              utf8.encode('<p>Hello <b>bold</b> &amp; more</p><p>Two</p>'))
        }
      ]
    }, initial: false);
    final stored = fixture.core.calls
        .singleWhere((call) => call.operation == 'capture')
        .arguments;
    expect(stored['text'], 'Hello bold & more\nTwo');
    expect(stored['kind'], 'rich_text');
    final mimes = (stored['representations'] as List)
        .map((value) => (value as Map)['mime_type'] ?? (value)['mimeType']);
    expect(mimes, contains('text/html'));
  });

  test('a copy marked sensitive by a password manager is never stored',
      () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    await fixture.desktop.richCapture!({
      'sensitive': true,
      'formats': [
        {
          'mimeType': 'text/plain',
          'bytes': Uint8List.fromList(utf8.encode('hunter2'))
        }
      ],
      'files': <Object?>[],
    }, initial: false);
    expect(fixture.core.calls.where((call) => call.operation == 'capture'),
        isEmpty);
  });

  test('CB-2: an oversize copy shows a notice instead of vanishing', () async {
    final fixture = await _Fixture.create(hasMesh: true);
    addTearDown(fixture.dispose);
    final big = File('${fixture.directory.path}/big.bin')
      ..writeAsBytesSync(List.filled(17 * 1024 * 1024, 1));

    await fixture.desktop.richCapture!({
      'files': [big.path]
    }, initial: false);
    expect(fixture.controller.notice, contains('big.bin'));
    expect(fixture.controller.notice, contains('16 MB'));
    expect(fixture.core.calls.where((call) => call.operation == 'capture'),
        isEmpty);
  });
}

Map<String, dynamic> _historyItem(String id, String text) => {
      'id': id,
      'origin_device': 'device-1',
      'source_name': 'Laptop',
      'created_at': DateTime.now().millisecondsSinceEpoch,
      'expires_at':
          DateTime.now().add(const Duration(days: 1)).millisecondsSinceEpoch,
      'text': text,
      'kind': 'text',
      'pinned': false,
    };

class _Fixture {
  _Fixture(this.controller, this.core, this.directory, this.desktop);

  final _TestDesktopAdapter desktop;

  final AppController controller;
  final FakeCoreApi core;
  final Directory directory;

  static Future<_Fixture> create({bool hasMesh = false}) async {
    final directory =
        await Directory.systemTemp.createTemp('arcade-controller-test-');
    final core = FakeCoreApi(hasMesh: hasMesh);
    final desktop = _TestDesktopAdapter();
    final controller = AppController(
      core: core,
      desktop: desktop,
      dataDirectory: directory,
    );
    await controller.start();
    return _Fixture(controller, core, directory, desktop);
  }

  Future<void> dispose() async {
    controller.dispose();
    await directory.delete(recursive: true);
  }
}

class _TestDesktopAdapter extends DesktopAdapter {
  var shown = 0;
  var listening = false;
  var canPaste = false;
  final pasted = <String>[];

  @override
  Future<void> pasteText(String text) async => pasted.add(text);

  @override
  Future<void> showMainWindow() async => shown++;

  @override
  void listenForRelaunches() => listening = true;

  Future<void> Function(Map<String, Object?>, {required bool initial})?
      richCapture;

  @override
  void setRichCaptureHandler(
          Future<void> Function(Map<String, Object?> clipboard,
                  {required bool initial})
              handler) =>
      richCapture = handler;

  @override
  Future<DesktopCapabilities> initialize({
    required Future<void> Function(String text) onTextCaptured,
    required Future<void> Function() onOverlayRequested,
  }) async =>
      DesktopCapabilities(
        platform: 'test',
        clipboardCapture: false,
        globalShortcut: false,
        overlay: true,
        paste: canPaste,
        copyFallback: true,
        detail: 'Test desktop adapter.',
      );

  @override
  Future<void> dispose() async {}
}
