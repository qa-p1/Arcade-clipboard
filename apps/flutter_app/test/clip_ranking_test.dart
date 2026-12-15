import 'dart:io';

import 'package:arcade_clipboard/models.dart';
import 'package:arcade_clipboard/services/clip_ranking.dart';
import 'package:flutter_test/flutter_test.dart';

ClipboardItem _clip(String id, DateTime created,
        {bool pinned = false, String kind = 'text', String text = ''}) =>
    ClipboardItem(
      id: id,
      originDevice: 'device-1',
      sourceName: 'Laptop',
      createdAt: created,
      text: text,
      kind: kind,
      pinned: pinned,
    );

void main() {
  final start = DateTime.utc(2026, 12, 11, 12);
  var now = start;
  DateTime clock() => now;

  setUp(() => now = start);

  group('ClipRanking', () {
    test('without pastes: pinned first, then newest first', () {
      final ranking = ClipRanking(clock: clock);
      final items = [
        _clip('new', start.subtract(const Duration(minutes: 1))),
        _clip('pin', start.subtract(const Duration(days: 3)), pinned: true),
        _clip('old', start.subtract(const Duration(hours: 1))),
      ];
      expect(ranking.rank(items).map((c) => c.id), ['pin', 'new', 'old']);
    });

    test('one paste moves a clip up as a re-copy would', () async {
      final ranking = ClipRanking(clock: clock);
      final old = _clip('old', start.subtract(const Duration(days: 2)));
      final mid = _clip('mid', start.subtract(const Duration(hours: 1)));
      await ranking.record('old');
      now = start.add(const Duration(minutes: 5));
      final fresh = _clip('fresh', now);
      // A clip copied after the paste is still newer.
      expect(ranking.rank([fresh, mid, old]).map((c) => c.id),
          ['fresh', 'old', 'mid']);
    });

    test('repeated pastes keep a clip above ones copied shortly after',
        () async {
      final ranking = ClipRanking(clock: clock);
      for (var i = 0; i < 4; i++) {
        await ranking.record('daily');
      }
      final daily = _clip('daily', start.subtract(const Duration(days: 5)));
      final soon = _clip('soon', start.add(const Duration(minutes: 30)));
      final later = _clip('later', start.add(const Duration(hours: 3)));
      // 4 pastes lift by an hour: above a copy 30 min later, below one 3 h later.
      expect(ranking.rank([later, soon, daily]).map((c) => c.id),
          ['later', 'daily', 'soon']);
      expect(ranking.usesOf('daily'), 4);
    });

    test('the lift stops growing at 16 pastes', () async {
      final ranking = ClipRanking(clock: clock);
      for (var i = 0; i < 200; i++) {
        await ranking.record('a');
      }
      final a = _clip('a', start.subtract(const Duration(days: 1)));
      expect(ranking.score(a) - start.millisecondsSinceEpoch,
          const Duration(hours: 2).inMilliseconds);
    });

    test('is saved without clip content, reloaded, and cleared', () async {
      final dir = await Directory.systemTemp.createTemp('ranking-test-');
      addTearDown(() => dir.delete(recursive: true));
      final file = File('${dir.path}/picker-ranking.json');
      final ranking = ClipRanking(clock: clock);
      await ranking.load(file);
      await ranking.record('clip-1');
      await ranking.record('clip-1');
      final reloaded = ClipRanking(clock: clock);
      await reloaded.load(file);
      expect(reloaded.usesOf('clip-1'), 2);
      await reloaded.clear();
      final cleared = ClipRanking(clock: clock);
      await cleared.load(file);
      expect(cleared.isEmpty, isTrue);
    });

    test('a damaged file starts empty', () async {
      final dir = await Directory.systemTemp.createTemp('ranking-test-');
      addTearDown(() => dir.delete(recursive: true));
      final file = File('${dir.path}/picker-ranking.json')
        ..writeAsStringSync('{not json');
      final ranking = ClipRanking(clock: clock);
      await ranking.load(file);
      expect(ranking.isEmpty, isTrue);
      await ranking.record('x');
      expect(ranking.usesOf('x'), 1);
    });

    test('remembers at most 500 clips, forgetting the least recent', () async {
      final ranking = ClipRanking(clock: clock);
      for (var i = 0; i < ClipRanking.maxEntries + 10; i++) {
        now = start.add(Duration(seconds: i));
        await ranking.record('clip-$i');
      }
      expect(ranking.usesOf('clip-0'), 0);
      expect(ranking.usesOf('clip-${ClipRanking.maxEntries + 9}'), 1);
    });
  });

  group('PickerFilter', () {
    ClipboardItem of(String kind, [String text = '']) =>
        _clip('x', start, kind: kind, text: text);

    test('sorts kinds into links, images and files', () {
      expect(PickerFilter.links.matches(of('url', 'https://a.b')), isTrue);
      expect(PickerFilter.links.matches(of('text', 'hello')), isFalse);
      expect(PickerFilter.images.matches(of('image')), isTrue);
      expect(PickerFilter.files.matches(of('file')), isTrue);
      expect(PickerFilter.files.matches(of('files')), isTrue);
      expect(PickerFilter.code.matches(of('image')), isFalse);
      expect(PickerFilter.all.matches(of('image')), isTrue);
    });
  });

  group('looksLikeCode', () {
    for (final code in [
      'git push origin main',
      'sudo pacman -Syu',
      r'$ cargo test -p core',
      "import 'package:flutter/material.dart';",
      'const x = compute();',
      'fn main() {\n    println!("hi");\n}',
      'def add(a, b):\n    return a + b',
      'SELECT id, name FROM users WHERE id = 1;',
      '{\n  "name": "arcade",\n  "version": "1.3.0"\n}',
      'if (ready) {\n  start();\n}',
      '<div class="row">\n  <span>Hi</span>\n</div>',
    ]) {
      test('code: ${code.split('\n').first}', () {
        expect(looksLikeCode(code), isTrue);
      });
    }
    for (final prose in [
      'Lunch at noon tomorrow?',
      'Thanks, see you on Monday.',
      'Roses are red,\nViolets are blue,\nSugar is sweet,\nAnd so are you.',
      'Let me know if this works for you.',
      'https://example.com/path?a=1',
      '221B Baker Street, London',
      'Meeting notes:\n- ship 1.3\n- check Windows',
      '',
    ]) {
      test('not code: ${prose.split('\n').first}', () {
        expect(looksLikeCode(prose), isFalse);
      });
    }
  });
}
