import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import '../models.dart';

/// How often and when each clip was pasted from the picker, used to put the
/// clip you want in the top three.
///
/// The record is this device's alone: it is kept in `picker-ranking.json` in
/// the private data folder, never handed to the core and so never synced or
/// shared with paired devices. It holds clip ids and counts, no content.
class ClipRanking {
  ClipRanking({File? file, DateTime Function()? clock})
      : _file = file,
        _clock = clock ?? DateTime.now;

  /// The most clips remembered; the least recently pasted are forgotten first.
  static const int maxEntries = 500;

  /// A paste counts as a fresh copy: the clip moves up as a re-copy would.
  /// Pasting it again lifts it by [boostMinutesPerStep] for each doubling of
  /// the count (2, 4, 8, 16 pastes), [maxBoostSteps] steps at most, so a clip
  /// in daily use stays above the ones copied shortly after it.
  static const int boostMinutesPerStep = 30;
  static const int maxBoostSteps = 4;

  File? _file;
  final DateTime Function() _clock;
  final Map<String, ({int uses, int lastUsed})> _entries = {};
  Future<void> _writes = Future<void>.value();

  bool get isEmpty => _entries.isEmpty;
  int usesOf(String id) => _entries[id]?.uses ?? 0;

  /// Reads the record from [file]. A missing or damaged file starts empty.
  Future<void> load(File file) async {
    _file = file;
    try {
      if (!await file.exists()) return;
      final decoded = jsonDecode(await file.readAsString());
      if (decoded is! Map || decoded['clips'] is! Map) return;
      _entries.clear();
      (decoded['clips'] as Map).forEach((key, value) {
        if (key is String && value is List && value.length == 2) {
          final uses = value[0];
          final last = value[1];
          if (uses is int && last is int && uses > 0) {
            _entries[key] = (uses: uses, lastUsed: last);
          }
        }
      });
    } on Object {
      _entries.clear();
    }
  }

  /// Counts a paste of [id] now.
  Future<void> record(String id) {
    final previous = _entries[id];
    _entries[id] = (
      uses: (previous?.uses ?? 0) + 1,
      lastUsed: _clock().millisecondsSinceEpoch,
    );
    _trim();
    return _save();
  }

  /// Forgets every paste.
  Future<void> clear() {
    _entries.clear();
    return _save();
  }

  /// The order the picker shows: pinned clips first, then by when each clip
  /// was copied or last pasted, lifted by how often it was pasted. Ties keep
  /// the order given (newest first).
  List<ClipboardItem> rank(Iterable<ClipboardItem> items) {
    final scored = [
      for (final (index, item) in items.indexed)
        (item: item, score: score(item), index: index)
    ]..sort((a, b) {
        if (a.item.pinned != b.item.pinned) return a.item.pinned ? -1 : 1;
        final byScore = b.score.compareTo(a.score);
        return byScore != 0 ? byScore : a.index.compareTo(b.index);
      });
    return [for (final entry in scored) entry.item];
  }

  /// Milliseconds: the later of copy and last paste, plus the paste lift.
  int score(ClipboardItem item) {
    final created = item.createdAt.millisecondsSinceEpoch;
    final entry = _entries[item.id];
    if (entry == null) return created;
    final steps =
        math.min(math.log(entry.uses) / math.ln2, maxBoostSteps.toDouble());
    final boost =
        (steps * boostMinutesPerStep * Duration.millisecondsPerMinute).round();
    return math.max(created, entry.lastUsed) + boost;
  }

  void _trim() {
    if (_entries.length <= maxEntries) return;
    final oldest = _entries.entries.toList()
      ..sort((a, b) => a.value.lastUsed.compareTo(b.value.lastUsed));
    for (final entry in oldest.take(_entries.length - maxEntries)) {
      _entries.remove(entry.key);
    }
  }

  Future<void> _save() {
    final file = _file;
    if (file == null) return Future<void>.value();
    final body = jsonEncode({
      'version': 1,
      'clips': {
        for (final MapEntry(:key, :value) in _entries.entries)
          key: [value.uses, value.lastUsed],
      },
    });
    return _writes = _writes.then((_) async {
      try {
        final temporary = File('${file.path}.tmp');
        await temporary.writeAsString(body, flush: true);
        await temporary.rename(file.path);
      } on Object {
        // Ranking is a convenience; a failed write keeps the record in memory.
      }
    });
  }
}

/// The picker's quick filters, in their Ctrl+1…5 order.
enum PickerFilter {
  all('All'),
  links('Links'),
  code('Code'),
  images('Images'),
  files('Files');

  const PickerFilter(this.label);

  final String label;

  bool matches(ClipboardItem item) => switch (this) {
        PickerFilter.all => true,
        PickerFilter.links => item.kind == 'url',
        PickerFilter.code => isCodeClip(item),
        PickerFilter.images => item.kind == 'image',
        PickerFilter.files => item.kind == 'file' || item.kind == 'files',
      };
}

final Expando<bool> _codeCache = Expando<bool>('code');

/// Whether a text clip reads as code or a command. Cached per item.
bool isCodeClip(ClipboardItem item) {
  if (item.kind != 'text' && item.kind != 'rich_text' && item.kind != 'html') {
    return false;
  }
  return _codeCache[item] ??= looksLikeCode(item.text);
}

final RegExp _keywordLine = RegExp(r'^(?:(?:import|export|from|package|using|'
    r'namespace|def|class|struct|enum|interface|impl|fn|func|function|const|let|'
    r'var|val|pub|use|return|async|await|static|public|private|protected|SELECT|'
    r'INSERT INTO|UPDATE|DELETE FROM|CREATE TABLE|CREATE INDEX)\b|#include|'
    r'#define|#!|@\w+|(?:if|for|while|switch)\s*\(|<\?php|<!DOCTYPE|<!doctype|'
    r'<(?:div|span|html|template|script|style)\b)');

final RegExp _commandLine = RegExp(
    r'^(\$ |sudo |git |npm |npx |pnpm |yarn |cargo |rustup |flutter |dart |pip3? |python3? |uv |docker |kubectl |cd |ls |cat |grep |rg |chmod |chown |curl |wget |ssh |scp |rsync |systemctl |journalctl |pacman |paru |yay |apt(-get)? |dnf |brew |winget |choco |cmake |hyprctl )');

final RegExp _codeEnding =
    RegExp(r'[;{\[(]\s*$|^\s*[})\]];?,?\s*$|^\s*"[^"]+"\s*:\s');
final RegExp _statementEnd = RegExp(r'[;{]\s*$');
final RegExp _codeTokens =
    RegExp(r'=>|->|::|!=|==|&&|\|\||\+\+|\w\(\)|\w\.\w+\(|</\w+>|\$\{');

/// A conservative guess: prose and addresses stay out, snippets and shell
/// commands get in.
bool looksLikeCode(String text) {
  final sample = text.length > 4000 ? text.substring(0, 4000) : text;
  final lines = sample
      .split('\n')
      .map((line) => line.trimRight())
      .where((line) => line.trim().isNotEmpty)
      .take(80)
      .toList(growable: false);
  if (lines.isEmpty) return false;
  final whole = sample.trim();
  if ((whole.startsWith('{') && whole.endsWith('}')) ||
      (whole.startsWith('[{') && whole.endsWith('}]'))) {
    return true;
  }
  if (lines.length == 1) {
    final line = lines.single.trim();
    if (line.startsWith('http://') || line.startsWith('https://')) {
      return false;
    }
    return _commandLine.hasMatch(line) ||
        (_keywordLine.hasMatch(line) &&
            (_codeTokens.hasMatch(line) || _statementEnd.hasMatch(line))) ||
        (_codeTokens.allMatches(line).length >= 2 && !line.endsWith('.'));
  }
  var signals = 0;
  for (final line in lines) {
    final trimmed = line.trimLeft();
    if (_keywordLine.hasMatch(trimmed) || _commandLine.hasMatch(trimmed)) {
      signals += 2;
    }
    if (_codeEnding.hasMatch(line)) signals += 2;
    if (_codeTokens.hasMatch(line)) signals += 1;
    if (line.startsWith('    ') || line.startsWith('\t')) signals += 1;
    if (trimmed.startsWith('//') ||
        trimmed.startsWith('# ') ||
        trimmed.startsWith('/*')) {
      signals += 1;
    }
  }
  return signals >= lines.length * 2;
}
