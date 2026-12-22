import 'dart:convert';
import 'dart:io';

import 'package:arcade_clipboard/app.dart';
import 'package:arcade_clipboard/clipboard_widgets.dart';
import 'package:arcade_clipboard/design/arcade_widgets.dart';
import 'package:arcade_clipboard/platform/desktop_adapter.dart';
import 'package:arcade_clipboard/services/app_controller.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'test_fakes/fake_core_api.dart';

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets(
      'standalone item menu keeps only the existing actions and reads no peers',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1180, 800));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await fixture.controller.addText('Standalone synthetic clip');
    await tester.pumpAndSettle();
    final before = fixture.core.calls.length;
    await tester.tap(find.byTooltip('Clip actions'));
    await tester.pumpAndSettle();
    expect(find.text('Inspect clip'), findsOneWidget);
    expect(find.text('Pin clip'), findsOneWidget);
    expect(find.text('Share again'), findsOneWidget);
    expect(find.text('Delete clip'), findsOneWidget);
    expect(find.byType(PopupMenuItem<String>), findsNWidgets(4));
    expect(fixture.core.calls.length, before);
    expect(find.textContaining('Quick Look'), findsNothing);
    expect(tester.takeException(), isNull);
  });

  group('a long history', () {
    Map<String, dynamic> clip(String id, int age,
            {String kind = 'text', List<int>? image}) =>
        {
          'id': id,
          'origin_device': 'device-1',
          'source_name': 'Work laptop',
          'created_at': DateTime.now().millisecondsSinceEpoch - age * 60000,
          'text': image == null ? 'clip $id' : '',
          if (image != null) 'preview': id,
          'kind': kind,
          'pinned': false,
          if (image != null)
            'representations': [
              {'mime_type': 'image/png', 'data_base64': base64Encode(image)}
            ],
        };

    /// Like the core: at most `limit` clips, newest first.
    void answerPages(FakeCoreApi core) =>
        core.replies['history'] = (arguments) async => {
              'items': core.historyItems
                  .take(arguments['limit'] as int? ?? 250)
                  .toList(),
              'total': core.historyItems.length,
            };

    testWidgets(
        'builds only the rows on screen, and filters look past page one',
        (tester) async {
      await tester.binding.setSurfaceSize(const Size(1180, 800));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      final fixture =
          (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
      addTearDown(fixture.dispose);
      fixture.core.historyItems.addAll([
        for (var i = 0; i < 480; i++)
          clip('$i', i, kind: i == 420 ? 'url' : 'text'),
      ]);
      answerPages(fixture.core);
      await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
      await fixture.controller.refreshHistory();
      await tester.pumpAndSettle();
      expect(fixture.controller.items, hasLength(250));
      expect(find.text('clip 0'), findsOneWidget);
      expect(find.byTooltip('Clip actions').evaluate().length, lessThan(40));

      await tester.tap(find.text('Links'));
      await tester.pumpAndSettle();
      expect(find.text('clip 420'), findsOneWidget);
      expect(find.text('No matching clips'), findsNothing);
      expect(tester.takeException(), isNull);
    });

    testWidgets('a new image leaves every row with its own thumbnail',
        (tester) async {
      await tester.binding.setSurfaceSize(const Size(1180, 800));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      final fixture =
          (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
      addTearDown(fixture.dispose);
      fixture.core.historyItems.addAll([
        clip('second', 2, kind: 'image', image: [2]),
        clip('first', 3, kind: 'image', image: [1]),
      ]);
      await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
      await fixture.controller.refreshHistory();
      await tester.pumpAndSettle();
      fixture.core.historyItems
          .insert(0, clip('third', 1, kind: 'image', image: [3]));
      await fixture.controller.refreshHistory();
      await tester.pumpAndSettle();
      List<int> shown(String id) => tester
          .widgetList<Image>(find.descendant(
              of: find.byKey(ValueKey(id)).first, matching: find.byType(Image)))
          .map((image) => image.image)
          .map((image) => image is ResizeImage ? image.imageProvider : image)
          .whereType<MemoryImage>()
          .single
          .bytes;
      expect(shown('third'), [3]);
      expect(shown('second'), [2]);
      expect(shown('first'), [1]);
    });
  });

  testWidgets(
      'Connected apps labels, cached shortcut warning and picker actions fit a narrow window',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(430, 700));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    fixture.core.linkPeers = [
      {
        'id': 'arcade.box',
        'name': 'Arcade Box',
        'state': 'Running',
        'version': '1.0.0',
        'enabled': true,
        'link_enabled': true
      },
      {
        'id': 'arcade.look',
        'name': 'Arcade Look',
        'state': 'Not installed',
        'version': '',
        'pitch': 'Preview a clip.'
      },
    ];
    fixture.core.linkShortcuts = [
      {'name': 'Arcade Box', 'accelerator': 'Alt+Control+Space'}
    ];
    fixture.core.linkOffers = {
      'text': [
        {
          'peer': 'arcade.box',
          'action': 'box:arcade.text.clean#clean',
          'title': 'Clean text',
          'shortcut': 'T',
          'available': true,
          'import': true
        },
      ]
    };
    await fixture.controller.link.refresh();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Settings').last);
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(
        find.text('Connect with other Arcade apps'), 250,
        scrollable: find.byType(Scrollable).first);
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('Use Arcade Box with Arcade Clipboard'),
        findsOneWidget);
    expect(find.text('Version 1.0.0'), findsOneWidget);
    expect(find.text('Connected'), findsOneWidget);
    expect(find.text('Install'), findsOneWidget);
    expect(tester.takeException(), isNull);
    final recorder = find.bySemanticsLabel(RegExp(r'^Shortcut '));
    await tester.scrollUntilVisible(recorder, -250,
        scrollable: find.byType(Scrollable).first);
    await tester.pumpAndSettle();
    await tester.tap(recorder);
    await tester.pump();
    expect(find.text('Press keys…'), findsOneWidget);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pumpAndSettle();
    expect(
        find.text('Arcade Box already uses CTRL+ALT+SPACE.'), findsOneWidget);
    expect(find.text('Take it from Arcade Box'), findsOneWidget);
    expect(fixture.controller.shortcut, isNot('CTRL+ALT+SPACE'));
    await fixture.controller.addText('A synthetic text clip');
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    expect(find.text('Clean text'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('the shortcut recorder takes Super as Linux reports it',
      (tester) async {
    // GTK names Super `superKey`, not `metaLeft`, so isMetaPressed stays
    // false: Super+Alt+K used to be saved as Alt+K.
    await tester.binding.setSurfaceSize(const Size(1180, 800));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Settings').last);
    await tester.pumpAndSettle();
    final recorder = find.bySemanticsLabel(RegExp(r'^Shortcut '));
    await tester.scrollUntilVisible(recorder, 250,
        scrollable: find.byType(Scrollable).first);
    await tester.pumpAndSettle();
    await tester.tap(recorder);
    await tester.pump();
    _superKey(down: true);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    _superKey(down: false);
    await tester.pumpAndSettle();
    expect(find.text("That key can't be a shortcut."), findsNothing);
    expect(fixture.controller.shortcut,
        Platform.isMacOS ? 'CMD+ALT+K' : 'ALT+SUPER+K');
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'create a mesh, add a clip, inspect it, and filter pinned history',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1180, 800));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture = (await tester.runAsync(() => _Fixture.create()))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();

    expect(find.text('Set up Arcade Clipboard'), findsOneWidget);
    await tester.tap(find.text('Start on this device'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Start on this device').last);
    await tester.pumpAndSettle();
    expect(find.text('Copy something and it shows up here'), findsOneWidget);

    await tester.tap(find.text('Add clip').first);
    await tester.pumpAndSettle();
    await tester.enterText(
        find.byType(TextField).last, 'Meeting notes for tomorrow');
    await tester.tap(find.text('Add clip').last);
    await tester.pumpAndSettle();
    expect(find.text('Meeting notes for tomorrow'), findsOneWidget);

    await tester.tap(find.text('Meeting notes for tomorrow'));
    await tester.pumpAndSettle();
    expect(find.byType(SelectableText), findsOneWidget);
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Pinned'));
    await tester.pumpAndSettle();
    expect(find.text('No matching clips'), findsOneWidget);
    await tester.tap(find.text('Clear filters'));
    await tester.pumpAndSettle();
    expect(find.text('Meeting notes for tomorrow'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'settings and clipboard remain usable on a narrow window in both themes',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(390, 780));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Settings').last);
    await tester.pumpAndSettle();
    expect(find.text('Private mode'), findsOneWidget);
    expect(tester.takeException(), isNull);
    await fixture.controller.setThemeMode(ThemeMode.dark);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);

    await tester.scrollUntilVisible(find.text('Appearance'), -250,
        scrollable: find.byType(Scrollable).first);
    await tester.pumpAndSettle();
    expect(find.text('System'), findsOneWidget);
    expect(find.text('Dark'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'owner can approve a pairing request without closing its QR dialog',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1180, 900));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Devices').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Invite a device').first);
    await tester.pumpAndSettle();

    fixture.core.setPendingPairings([
      {
        'session_id': 'phone-session',
        'peer_name': 'Phone',
        'verification_code': '628 140',
        'expires_at': DateTime.now()
            .add(const Duration(minutes: 2))
            .millisecondsSinceEpoch,
        'direction': 'inbound',
        'state': 'awaiting_confirmation',
      }
    ]);
    await fixture.controller.refreshStatus();
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('Verification code 628 140'), findsWidgets);
    expect(find.text('628'), findsWidgets);
    await tester.tap(find.text('Allow').last);
    await tester.pumpAndSettle();
    expect(
        fixture.core.calls.any((call) =>
            call.operation == 'confirm_pairing' &&
            call.arguments['session_id'] == 'phone-session' &&
            call.arguments['accept'] == true),
        isTrue);
    expect(tester.takeException(), isNull);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
  });

  testWidgets(
      'the invite shows the firewall command that lets phones in, with Copy',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1180, 900));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    fixture.core.replies['create_invite'] = (_) async => {
          'invite': '{"version":1,"mesh_id":"mesh-1"}',
          'expires_at': DateTime.now()
              .add(const Duration(minutes: 2))
              .millisecondsSinceEpoch,
          'firewall': {
            'tool': 'ufw',
            'port': 47123,
            'command': "sudo ufw allow 47123/tcp comment 'Arcade Clipboard'",
          },
        };
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Devices').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Invite a device').first);
    await tester.pumpAndSettle();

    expect(find.textContaining('ufw'), findsWidgets);
    expect(find.text("sudo ufw allow 47123/tcp comment 'Arcade Clipboard'"),
        findsOneWidget);
    expect(find.text('Copy command'), findsOneWidget);
    expect(tester.takeException(), isNull);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
  });

  testWidgets('the invite shows no firewall note when none is on',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1180, 900));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Devices').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Invite a device').first);
    await tester.pumpAndSettle();
    expect(find.text('Copy command'), findsNothing);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
  });

  test('a dismissed startup notice stays dismissed after a restart (CB-8)',
      () async {
    final directory = await Directory.systemTemp.createTemp('arcade-cb8-');
    addTearDown(() => directory.delete(recursive: true));
    final first = AppController(
        core: FakeCoreApi(hasMesh: true),
        desktop: _NoShortcutDesktop(),
        dataDirectory: directory);
    await first.start();
    expect(first.notice, 'No global shortcuts on this test desktop.');
    first.dismissNotice();
    await Future<void>.delayed(const Duration(milliseconds: 50));
    final second = AppController(
        core: FakeCoreApi(hasMesh: true),
        desktop: _NoShortcutDesktop(),
        dataDirectory: directory);
    await second.start();
    expect(second.notice, isNull);
  });

  testWidgets('an empty Add clip shows its message once, until typing (CB-9)',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(900, 700));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ArcadeButton, 'Add clip').first);
    await tester.pumpAndSettle();
    final dialog = find.byType(AddClipDialog);
    await tester.tap(find.descendant(
        of: dialog, matching: find.widgetWithText(ArcadeButton, 'Add clip')));
    await tester.pumpAndSettle();
    expect(find.text('Enter something to share.'), findsOneWidget);
    await tester.enterText(
        find.descendant(of: dialog, matching: find.byType(TextField)), 'h');
    await tester.pumpAndSettle();
    expect(find.text('Enter something to share.'), findsNothing);
  });

  testWidgets('a search narrows the list, not the header count or Clear (CB-6)',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(900, 700));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await fixture.controller.addText('First clip');
    await fixture.controller.addText('Second clip');
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    expect(find.textContaining('2 clips ·'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, 'zzzz');
    await tester.pumpAndSettle(const Duration(seconds: 1));
    expect(find.textContaining('2 clips ·'), findsOneWidget);
    final clear = tester.widget<ArcadeButton>(
        find.widgetWithText(ArcadeButton, 'Clear history…'));
    expect(clear.onPressed, isNotNull);
  });

  testWidgets(
      'Private mode is visible in History and the picker, and turns off',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(900, 700));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await fixture.controller.addText('A clip');
    await fixture.controller.setPrivatePause(true, cause: 'test');
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();
    expect(find.text('Private mode'), findsWidgets);
    expect(find.text('Turn off'), findsOneWidget);

    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    expect(find.text('Private mode is on'), findsOneWidget);
    await tester.tap(find.text('Turn off').last);
    await tester.pumpAndSettle();
    expect(fixture.controller.status?.paused, isFalse);
    expect(find.text('Private mode is on'), findsNothing);
  });

  testWidgets(
      'overlay supports arrow, Home, End, Enter, and Escape while search has focus',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(430, 510));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    await fixture.controller.addText('First clip');
    await fixture.controller.addText('Second clip');
    final now = DateTime.now().millisecondsSinceEpoch;
    fixture.core.historyItems[0]['created_at'] = now - 1000;
    fixture.core.historyItems[1]['created_at'] = now;
    await fixture.controller.refreshHistory();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();

    expect(find.text('Search clips'), findsOneWidget);
    expect(find.text('Paste as plain text'), findsOneWidget);
    await tester.sendKeyEvent(LogicalKeyboardKey.end);
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(fixture.desktop.pasted, 'First clip');
    expect(fixture.controller.overlayOpen, isFalse);

    // The clip just pasted moves to the top, as a re-copied clip does.
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.home);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(fixture.desktop.pasted, 'Second clip');

    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(fixture.controller.overlayOpen, isFalse);

    // C0: losing focus (or the pointer leaving) never closes the picker.
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    expect(fixture.controller.overlayOpen, isTrue);
    fixture.desktop.onWindowBlur();
    await tester.pumpAndSettle(const Duration(seconds: 1));
    expect(fixture.controller.overlayOpen, isTrue,
        reason: 'a focus change must not close the picker');

    // The shortcut again closes it.
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();
    expect(fixture.controller.overlayOpen, isFalse);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'picker quick filters: Tab and Ctrl+1…5 switch without moving the list',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(430, 510));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    _addClips(fixture.core, [
      ('t', 'text', 'Lunch at noon tomorrow?'),
      ('u', 'url', 'https://example.com/docs'),
      ('c', 'text', 'git push origin main'),
    ]);
    await fixture.controller.refreshHistory();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();

    for (final label in ['All', 'Links', 'Code', 'Images', 'Files']) {
      expect(find.text(label), findsOneWidget);
    }
    expect(find.text('Lunch at noon tomorrow?'), findsOneWidget);
    final listTop = tester.getTopLeft(find.byType(ListView));

    await _sendWithControl(tester, LogicalKeyboardKey.digit2);
    expect(find.text('https://example.com/docs'), findsOneWidget);
    expect(find.text('Lunch at noon tomorrow?'), findsNothing);
    expect(tester.getTopLeft(find.byType(ListView)), listTop);

    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.pumpAndSettle();
    expect(find.text('git push origin main'), findsOneWidget);
    expect(find.text('https://example.com/docs'), findsNothing);

    await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await tester.pumpAndSettle();
    expect(find.text('https://example.com/docs'), findsOneWidget);

    await tester.tap(find.text('Images'));
    await tester.pumpAndSettle();
    expect(find.text('No images in recent clips'), findsOneWidget);

    await _sendWithControl(tester, LogicalKeyboardKey.digit1);
    expect(find.text('Lunch at noon tomorrow?'), findsOneWidget);
    expect(find.text('git push origin main'), findsOneWidget);
    // The search field keeps focus: Enter still pastes the selection.
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(fixture.desktop.pasted, 'git push origin main');
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'Space previews the selected clip in Arcade Look when Look offers it',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(430, 510));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    fixture.core.linkOffers = {
      'url': [
        {
          'peer': 'arcade.look',
          'action': 'look.preview',
          'title': 'Quick Look',
          'shortcut': 'Q',
          'available': true,
        },
      ]
    };
    final invoked = <Map<String, Object?>>[];
    fixture.core.replies['link_invoke'] = (arguments) async {
      invoked.add(arguments);
      throw StateError('Look is not running in this test');
    };
    await tester.runAsync(() => fixture.controller.link.refresh());
    _addClips(fixture.core, [
      ('t', 'text', 'Plain words'),
      ('u', 'url', 'https://example.com/a.png'),
    ]);
    await fixture.controller.refreshHistory();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();

    // The link is newest, so it is selected; Look takes links.
    expect(find.text('Preview'), findsOneWidget);
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.pumpAndSettle();
    expect(invoked.single['peer'], 'arcade.look');
    expect(invoked.single['action'], 'look.preview');
    expect(invoked.single['item_id'], 'u');
    expect(fixture.controller.overlayOpen, isTrue);

    // Look doesn't take plain text: nothing happens.
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.pumpAndSettle();
    expect(find.text('Preview'), findsNothing);
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.pumpAndSettle();
    expect(invoked, hasLength(1));
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'many Arcade actions stay on one row and never push clips out of the picker',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(600, 650));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    // A full suite offers a dozen text actions (Box, Lens, Shelf, ...).
    fixture.core.linkOffers = {
      'text': [
        for (final (index, letter) in 'CFMLINDTHSAB'.split('').indexed)
          {
            'peer': 'arcade.box',
            'action': 'box.tool$index',
            'title': 'Text tool number $index',
            'shortcut': letter,
            'available': true,
          },
      ]
    };
    await tester.runAsync(() => fixture.controller.link.refresh());
    _addClips(fixture.core, [
      ('a', 'text', 'First clip'),
      ('b', 'text', 'Second clip'),
    ]);
    await fixture.controller.refreshHistory();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await fixture.controller.openOverlay();
    await tester.pumpAndSettle();

    expect(find.text('First clip'), findsOneWidget);
    expect(find.text('Second clip'), findsOneWidget);
    final bar = tester
        .getSize(find.byKey(const ValueKey('picker-link-actions')))
        .height;
    expect(bar, lessThan(60));
    expect(tester.takeException(), isNull);
  });

  testWidgets('the picker enters in 160 ms and not at all with reduced motion',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(430, 510));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final fixture =
        (await tester.runAsync(() => _Fixture.create(hasMesh: true)))!;
    addTearDown(fixture.dispose);
    _addClips(fixture.core, [('t', 'text', 'A clip')]);
    await fixture.controller.refreshHistory();
    await tester.pumpWidget(ArcadeApp(controller: fixture.controller));
    await tester.pumpAndSettle();

    double opacity() => tester
        .widget<FadeTransition>(find
            .descendant(
                of: find.byType(MeshOverlay),
                matching: find.byType(FadeTransition))
            .first)
        .opacity
        .value;

    await fixture.controller.openOverlay();
    await tester.pump();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 40));
    expect(opacity(), inExclusiveRange(0, 1));
    await tester.pump(const Duration(milliseconds: 160));
    expect(opacity(), 1);
    await fixture.controller.dismissOverlay();
    await tester.pumpAndSettle();

    tester.platformDispatcher.accessibilityFeaturesTestValue =
        const FakeAccessibilityFeatures(disableAnimations: true);
    addTearDown(tester.platformDispatcher.clearAccessibilityFeaturesTestValue);
    await tester.pump();
    await fixture.controller.openOverlay();
    await tester.pump();
    expect(opacity(), 1);
    expect(tester.takeException(), isNull);
  });
}

class _Fixture {
  _Fixture(this.controller, this.core, this.desktop, this.directory);
  final AppController controller;
  final FakeCoreApi core;
  final _Desktop desktop;
  final Directory directory;

  static Future<_Fixture> create({bool hasMesh = false}) async {
    final directory = await Directory.systemTemp.createTemp('arcade-ui-test-');
    final core = FakeCoreApi(hasMesh: hasMesh);
    final desktop = _Desktop();
    final controller =
        AppController(core: core, desktop: desktop, dataDirectory: directory);
    await controller.start();
    return _Fixture(controller, core, desktop, directory);
  }

  Future<void> dispose() async => directory.delete(recursive: true);
}

class _NoShortcutDesktop extends _Desktop {
  @override
  Future<DesktopCapabilities> initialize(
          {required Future<void> Function(String text) onTextCaptured,
          required Future<void> Function() onOverlayRequested}) async =>
      DesktopCapabilities(
          platform: 'test',
          clipboardCapture: true,
          globalShortcut: false,
          overlay: true,
          paste: true,
          copyFallback: true,
          detail: 'No global shortcuts on this test desktop.');
}

class _Desktop extends DesktopAdapter {
  String? pasted;
  @override
  Future<DesktopCapabilities> initialize(
          {required Future<void> Function(String text) onTextCaptured,
          required Future<void> Function() onOverlayRequested}) async =>
      DesktopCapabilities(
          platform: 'test',
          clipboardCapture: true,
          globalShortcut: true,
          overlay: true,
          paste: true,
          copyFallback: true,
          detail: '');
  @override
  Future<void> configureShortcut(String shortcut) async {}
  @override
  Future<void> setCaptureEnabled(bool enabled) async {}
  @override
  Future<void> setBackgroundEnabled(bool enabled) async {}
  @override
  Future<bool> launchAtLoginEnabled() async => false;
  @override
  Future<void> showOverlay({bool paste = true}) async {}
  @override
  Future<void> hideOverlay() async {}
  @override
  Future<void> pasteText(String text) async {
    pasted = text;
  }

  @override
  Future<void> dispose() async {}
}

void _addClips(FakeCoreApi core, List<(String, String, String)> clips) {
  final now = DateTime.now().millisecondsSinceEpoch;
  for (final (index, (id, kind, text)) in clips.indexed) {
    core.historyItems.add({
      'id': id,
      'origin_device': 'device-1',
      'source_name': 'Laptop',
      'created_at': now - (clips.length - index) * 1000,
      'expires_at': now + 86400000,
      'text': text,
      'kind': kind,
      'pinned': false,
    });
  }
}

Future<void> _sendWithControl(
    WidgetTester tester, LogicalKeyboardKey key) async {
  final modifier = Platform.isMacOS
      ? LogicalKeyboardKey.metaLeft
      : LogicalKeyboardKey.controlLeft;
  await tester.sendKeyDownEvent(modifier);
  await tester.sendKeyEvent(key);
  await tester.sendKeyUpEvent(modifier);
  await tester.pumpAndSettle();
}

/// Super as Flutter's Linux embedder reports it: the physical Meta key with
/// the logical `superKey`. The test simulators have no keycode for it.
void _superKey({required bool down}) {
  const physical = PhysicalKeyboardKey.metaLeft;
  const logical = LogicalKeyboardKey.superKey;
  HardwareKeyboard.instance.handleKeyEvent(down
      ? const KeyDownEvent(
          physicalKey: physical, logicalKey: logical, timeStamp: Duration.zero)
      : const KeyUpEvent(
          physicalKey: physical,
          logicalKey: logical,
          timeStamp: Duration.zero));
}
