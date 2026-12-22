part of '../app.dart';

/// Settings in the standard order (STANDARD §6): General, Shortcuts, then
/// Clipboard's own Privacy and Sync, Connected apps and About.
class _SettingsPage extends StatefulWidget {
  const _SettingsPage({required this.controller});

  final AppController controller;

  @override
  State<_SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<_SettingsPage> {
  late final TextEditingController _relay =
      TextEditingController(text: widget.controller.relayUrl);
  final FocusNode _relayFocus = FocusNode();
  String? _relayError;
  Future<AboutInfo>? _about;
  final GlobalKey _aboutKey = GlobalKey();

  @override
  void initState() {
    super.initState();
    widget.controller.aboutRequested.addListener(_showAbout);
    _showAbout();
    _relayFocus.addListener(() {
      if (!_relayFocus.hasFocus) _applyRelay();
    });
    _about = widget.controller.loadAbout();
  }

  /// Scrolls to About when the tray asked for it, once the page is laid out.
  void _showAbout() {
    if (!widget.controller.aboutRequested.value) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final about = _aboutKey.currentContext;
      if (!mounted || about == null) return;
      widget.controller.aboutRequested.value = false;
      Scrollable.ensureVisible(about,
          duration: const Duration(milliseconds: 180), curve: Curves.easeOut);
    });
  }

  @override
  void dispose() {
    widget.controller.aboutRequested.removeListener(_showAbout);
    _relay.dispose();
    _relayFocus.dispose();
    super.dispose();
  }

  /// Applies the relay address on Enter or when the field loses focus, with
  /// inline validation instead of a Save button.
  Future<void> _applyRelay() async {
    final value = _relay.text.trim();
    if (value == widget.controller.relayUrl) {
      setState(() => _relayError = null);
      return;
    }
    final uri = Uri.tryParse(value);
    if (value.isNotEmpty &&
        (uri == null ||
            !(uri.scheme == 'wss' || uri.scheme == 'ws') ||
            uri.host.isEmpty)) {
      setState(() => _relayError =
          'Enter a relay address such as wss://relay.example.com, or leave it empty.');
      return;
    }
    setState(() => _relayError = null);
    await widget.controller.setRelayUrl(value);
  }

  Future<void> _clearHistory() async {
    final confirmed = await confirmArcadeDestroy(
      context,
      title: 'Clear unpinned history?',
      message:
          'Unpinned clips are deleted here and on your paired devices when they reconnect. Pinned clips stay.',
      confirmLabel: 'Clear history',
    );
    if (confirmed) await widget.controller.clearHistory();
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    final c = arcadeColors(context);
    final desktop = controller.desktopAvailable;
    final working = controller.working;
    return _PageFrame(children: [
      const ArcadePageHead(title: 'Settings'),
      _Messages(controller: controller),

      // 1. General
      ArcadeListSection(title: 'General', children: [
        ArcadeRow(
          title: 'Appearance',
          trailing: ArcadeSegmented<ThemeMode>(
            options: const [
              (ThemeMode.system, 'System'),
              (ThemeMode.light, 'Light'),
              (ThemeMode.dark, 'Dark')
            ],
            value: controller.themeMode,
            onChanged: controller.setThemeMode,
          ),
        ),
        if (desktop) ...[
          ArcadeSwitchRow(
            title: 'Start at login',
            subtitle: 'Starts in the background when you sign in.',
            value: controller.launchAtLogin,
            onChanged: working ? null : controller.setLaunchAtLogin,
          ),
          ArcadeSwitchRow(
            title: 'Keep running when the window is closed',
            subtitle:
                'Your devices stay in sync. Open Arcade Clipboard again from the tray.',
            value: controller.backgroundEnabled,
            onChanged: working ? null : controller.setBackgroundEnabled,
          ),
          ArcadeRow(
            title: 'Sounds',
            trailing: _Choice<String>(
              value: controller.soundEnabled,
              options: _soundSwitch,
              onChanged: working
                  ? null
                  : (value) =>
                      controller.setSoundChoice('sound_enabled', value),
            ),
          ),
          ArcadeRow(
            title: 'Volume',
            trailing: _Choice<String>(
              value: controller.soundVolume,
              options: const [
                ('same', _sameAsSuite),
                ('25', '25%'),
                ('50', '50%'),
                ('75', '75%'),
                ('100', '100%'),
              ],
              onChanged: working
                  ? null
                  : (value) => controller.setSoundChoice('sound_volume', value),
            ),
          ),
          ArcadeRow(
            title: 'Frequent sounds',
            subtitleMaxLines: 8,
            subtitle: 'The tick each time you copy.',
            trailing: _Choice<String>(
              value: controller.soundFrequent,
              options: _soundSwitch,
              onChanged: working
                  ? null
                  : (value) =>
                      controller.setSoundChoice('sound_frequent', value),
            ),
          ),
          if (Platform.isMacOS &&
              controller.desktopCapabilities?.paste == false)
            ArcadeRow(
              title: 'Paste into other apps',
              subtitleMaxLines: 8,
              subtitle:
                  'macOS needs Accessibility access to paste into the app you were using.',
              trailing: ArcadeButton(
                  label: 'Allow access',
                  small: true,
                  onPressed: controller.requestPasteAccess),
            ),
        ],
      ]),
      _sectionGap,

      // 2. Shortcuts
      ArcadeListSection(title: 'Shortcuts', children: [
        if (desktop && controller.desktopCapabilities?.globalShortcut == true)
          ArcadeRow(
            title: 'Open the quick picker',
            subtitleMaxLines: 8,
            subtitle: 'Shows your clips over the app you are using.',
            extra: _ShortcutRecorder(controller: controller),
          )
        else if (desktop)
          const ArcadeRow(
            title: 'Open the quick picker',
            subtitleMaxLines: 8,
            subtitle:
                'This desktop doesn’t let apps register a global shortcut. Bind `arcade-clipboard --overlay` in your desktop’s keyboard settings.',
          )
        else
          ArcadeRow(
            title: 'Clipboard keyboard',
            subtitleMaxLines: 8,
            subtitle: Platform.isIOS
                ? 'Turn on Arcade Clipboard in Settings › General › Keyboard › Keyboards, then switch to it with the globe key to insert shared text.'
                : 'Turn on Arcade Clipboard in your keyboard settings, then switch to it to insert shared text.',
            trailing: ArcadeButton(
                label: 'Keyboard settings',
                small: true,
                onPressed: controller.openKeyboardSettings),
          ),
        if (desktop)
          ArcadeRow(
            title: 'In the quick picker',
            extra: Wrap(
                spacing: ArcadeTokens.space16,
                runSpacing: ArcadeTokens.space8,
                children: [
                  for (final (keys, label) in <(List<String>, String)>[
                    (['↑', '↓'], 'Move'),
                    (['↵'], 'Paste'),
                    (
                      [Platform.isMacOS ? '⌘' : 'Ctrl', '↵'],
                      'Paste as plain text'
                    ),
                    (['Tab'], 'Next filter'),
                    (
                      [Platform.isMacOS ? '⌘' : 'Ctrl', '1–5'],
                      'Choose a filter'
                    ),
                    (['Space'], 'Preview in Arcade Look'),
                    (['Esc'], 'Close'),
                  ])
                    Row(mainAxisSize: MainAxisSize.min, children: [
                      ArcadeKeyCombo(keys),
                      const SizedBox(width: ArcadeTokens.space6),
                      Flexible(
                          child: Text(label,
                              style: ArcadeTokens.textSmall
                                  .copyWith(color: c.muted))),
                    ]),
                ]),
          ),
      ]),
      _sectionGap,

      // 3. Privacy
      ArcadeListSection(title: 'Privacy', children: [
        ArcadeSwitchRow(
          title: 'Private mode',
          subtitle:
              'Nothing you copy is saved or shared until you turn it off.',
          value: controller.status?.paused ?? false,
          onChanged: working ? null : controller.setPrivatePause,
        ),
        if (desktop)
          ArcadeSwitchRow(
            title: 'Add what you copy on this computer',
            subtitle:
                'Text, images and files you copy are added and synced. Use Private mode for anything you don’t want shared.',
            value: controller.automaticDesktopCapture,
            onChanged: working ? null : controller.setAutomaticDesktopCapture,
          )
        else
          const ArcadeRow(
            title: 'Share to your devices',
            subtitleMaxLines: 8,
            subtitle:
                'In another app, open Share and choose Arcade Clipboard. Open Arcade Clipboard to sync items waiting in your inbox.',
          ),
        ArcadeRow(
          title: 'Keep history',
          subtitleMaxLines: 8,
          subtitle:
              'Unpinned clips are deleted after this time. Pinned clips stay until you unpin or delete them.',
          trailing: _Choice<int>(
            value: controller.retentionHours,
            options: [
              for (final hours in _withCurrent(
                  const [0, 1, 24, 168, 720, 2160, 8760],
                  controller.retentionHours))
                (hours, _retentionLabel(hours))
            ],
            onChanged: working ? null : controller.setRetentionHours,
          ),
        ),
        ArcadeRow(
          title: 'Storage budget',
          subtitleMaxLines: 8,
          subtitle:
              '${formatSize(controller.storageUsedBytes)} used of ${_budgetLabel(controller.maxStorageMb)}. When history is over the budget, the oldest unpinned clips are deleted. Pinned clips are never deleted automatically.',
          trailing: _Choice<int>(
            value: controller.maxStorageMb,
            options: [
              for (final megabytes in _withCurrent(
                  const [64, 256, 1024, 4096], controller.maxStorageMb))
                (megabytes, _budgetLabel(megabytes))
            ],
            onChanged: working ? null : controller.setMaxStorageMb,
          ),
        ),
        ArcadeRow(
          title: 'Clear unpinned history',
          subtitleMaxLines: 8,
          subtitle: 'Deletes unpinned clips here and on your paired devices.',
          trailing: ArcadeButton(
              label: 'Clear unpinned history…',
              small: true,
              variant: ArcadeButtonVariant.danger,
              onPressed: working ? null : _clearHistory),
        ),
        if (desktop)
          ArcadeRow(
            title: 'Picker ranking',
            subtitleMaxLines: 8,
            subtitle:
                'Clips you paste often rise in the quick picker. What you paste is counted on this computer only and is never synced.',
            trailing: ArcadeButton(
                label: 'Clear',
                small: true,
                onPressed: controller.ranking.isEmpty
                    ? null
                    : controller.clearPickerRanking),
          ),
      ]),
      _sectionGap,

      // 4. Sync
      Builder(builder: (context) {
        final (label, tone) = _syncState(controller);
        return ArcadeListSection(title: 'Sync', children: [
          ArcadeRow(
            title: 'Status',
            subtitleMaxLines: 8,
            subtitle: controller.status?.diagnostic.isNotEmpty == true
                ? controller.status!.diagnostic
                : 'Clips are encrypted on this device before they sync.',
            trailing: Row(mainAxisSize: MainAxisSize.min, children: [
              ArcadeBadge(label, tone: tone, dot: tone == ArcadeTone.ok),
              const SizedBox(width: ArcadeTokens.space4),
              ArcadeButton(
                  label: 'Check again',
                  icon: 'refresh',
                  iconOnly: true,
                  small: true,
                  variant: ArcadeButtonVariant.ghost,
                  onPressed: controller.refreshAll),
            ]),
          ),
          ArcadeRow(
            title: 'Remote relay',
            subtitleMaxLines: 8,
            subtitle:
                'Connects devices on different networks. Clips stay end-to-end encrypted. Leave it empty to sync on your local network only.',
            extra: TextField(
              controller: _relay,
              focusNode: _relayFocus,
              keyboardType: TextInputType.url,
              autocorrect: false,
              onSubmitted: (_) => _applyRelay(),
              style: ArcadeTokens.textBody.copyWith(color: c.text),
              decoration: InputDecoration(
                  hintText: 'wss://relay.example.com',
                  errorText: _relayError,
                  errorMaxLines: 2),
            ),
          ),
        ]);
      }),
      if (desktop) ...[
        _sectionGap,
        // 5. Connected apps
        ConnectedAppsSection(controller: controller),
      ],
      _sectionGap,

      // 6. About
      FutureBuilder<AboutInfo>(
        key: _aboutKey,
        future: _about,
        builder: (context, snapshot) {
          final about = snapshot.data;
          final version = about?.version.isNotEmpty == true
              ? about!.version
              : controller.appVersion ?? '';
          return ArcadeListSection(title: 'About', children: [
            ArcadeRow(
              title: 'Arcade Clipboard',
              subtitleMaxLines: 8,
              subtitle: version.isEmpty
                  ? null
                  : 'Version $version · ${about?.channel ?? 'stable'}',
              leading: ArcadeGlyphTile(
                  color: c.accent,
                  child: ArcadeIcon('clipboard', color: c.accentText)),
            ),
            if (desktop)
              ArcadeRow(
                title: about?.toolsInstalled == true
                    ? 'Updates are managed by Arcade Tools'
                    : 'Updates',
                subtitleMaxLines: 8,
                subtitle: about?.toolsInstalled == true
                    ? 'Arcade Tools installs new versions of Arcade Clipboard.'
                    : 'Install Arcade Tools to keep Arcade Clipboard up to date, or download new versions from the releases page.',
                trailing: about?.toolsInstalled == true
                    ? null
                    : ArcadeButton(
                        label: 'Releases',
                        icon: 'external',
                        small: true,
                        onPressed: () => controller.openUrl(
                            'https://github.com/qa-p1/Arcade-clipboard/releases')),
              ),
            ArcadeRow(
              title: 'User guide',
              trailing: ArcadeButton(
                  label: 'Open user guide',
                  icon: 'book',
                  small: true,
                  onPressed: controller.openUserGuide),
            ),
            if (desktop)
              ArcadeRow(
                title: 'Logs',
                subtitleMaxLines: 8,
                subtitle: controller.logsFolder,
                trailing: ArcadeButton(
                    label: 'Open logs folder',
                    icon: 'folder',
                    small: true,
                    onPressed: controller.openLogsFolder),
              ),
            ArcadeRow(
              title: 'Diagnostics',
              subtitleMaxLines: 8,
              subtitle:
                  'Version, platform and connection details for a bug report. Never your clips or keys.',
              trailing: ArcadeButton(
                  label: 'Copy diagnostics',
                  icon: 'copy',
                  small: true,
                  onPressed: controller.copyDiagnostics),
            ),
            ArcadeRow(
              title: 'Licences',
              trailing: ArcadeButton(
                label: 'View licences',
                small: true,
                onPressed: () => showLicensePage(
                    context: context,
                    applicationName: 'Arcade Clipboard',
                    applicationVersion: version),
              ),
            ),
          ]);
        },
      ),
    ]);
  }

  /// The presets, plus the current value when it came from elsewhere (an
  /// imported settings file, Arcade Tools) so Settings shows what applies.
  static List<int> _withCurrent(List<int> presets, int current) =>
      presets.contains(current) || current <= 0
          ? presets
          : ([...presets, current]..sort());

  static String _budgetLabel(int megabytes) =>
      megabytes >= 1024 && megabytes % 1024 == 0
          ? '${megabytes ~/ 1024} GB'
          : '$megabytes MB';

  static String _retentionLabel(int hours) => switch (hours) {
        0 => 'Forever',
        2160 => '90 days',
        8760 => '1 year',
        1 => '1 hour',
        24 => '1 day',
        168 => '7 days',
        720 => '30 days',
        _ => formatDuration(hours * 3600.0, DurationStyle.job),
      };
}

const _sameAsSuite = 'Same as all Arcade apps';
const _soundSwitch = [('same', _sameAsSuite), ('true', 'On'), ('false', 'Off')];

/// A compact select for a settings row (more than four options).
class _Choice<T> extends StatelessWidget {
  const _Choice(
      {required this.value, required this.options, required this.onChanged});

  final T value;
  final List<(T, String)> options;
  final ValueChanged<T>? onChanged;

  @override
  Widget build(BuildContext context) {
    final c = arcadeColors(context);
    // As wide as its longest option, and no wider than the row: a narrow
    // window cuts a long option ("Same as all Arcade apps") with an ellipsis.
    return IntrinsicWidth(
        child: Container(
      height: ArcadeTokens.controlSm,
      padding: const EdgeInsets.only(
          left: ArcadeTokens.space10, right: ArcadeTokens.space4),
      decoration: BoxDecoration(
        color: c.panel,
        borderRadius:
            const BorderRadius.all(Radius.circular(ArcadeTokens.radiusSm)),
        border: Border.all(color: c.lineStrong),
      ),
      child: DropdownButtonHideUnderline(
        child: DropdownButton<T>(
          value: value,
          isDense: true,
          isExpanded: true,
          style: ArcadeTokens.textControl.copyWith(color: c.text),
          icon: ArcadeIcon('chevronDown', color: c.muted),
          borderRadius:
              const BorderRadius.all(Radius.circular(ArcadeTokens.radiusMd)),
          dropdownColor: c.panel,
          items: [
            for (final (option, label) in options)
              DropdownMenuItem(
                  value: option,
                  child:
                      Text(label, maxLines: 1, overflow: TextOverflow.ellipsis))
          ],
          onChanged: onChanged == null
              ? null
              : (selected) {
                  if (selected != null) onChanged!(selected);
                },
        ),
      ),
    ));
  }
}

/// The shortcut recorder (STANDARD §5.1): the combo as key chips; click or
/// Enter records ("Press keys…"), Esc cancels; a modifier is required except
/// for F1–F24; a conflict shows "Used by …" with "Use anyway" / "Choose
/// another"; a valid combo applies at once; "Reset to default" beside it.
class _ShortcutRecorder extends StatefulWidget {
  const _ShortcutRecorder({required this.controller});

  final AppController controller;

  @override
  State<_ShortcutRecorder> createState() => _ShortcutRecorderState();
}

class _ShortcutRecorderState extends State<_ShortcutRecorder> {
  final FocusNode _focus = FocusNode();
  bool _recording = false;
  // Windows' low-level hook records (Link 1.4): it hears Win combinations and
  // chords other programs hold, which Flutter's key events never see.
  bool _hooked = false;
  String? _held;
  String? _draft;
  String? _error;
  Map<String, dynamic>? _conflict;

  @override
  void dispose() {
    if (_recording) _stopHook();
    _focus.dispose();
    super.dispose();
  }

  void _start() {
    setState(() {
      _recording = true;
      _hooked = false;
      _held = null;
      _draft = null;
      _error = null;
      _conflict = null;
    });
    widget.controller.clearActionError();
    _focus.requestFocus();
    final link = widget.controller.link;
    link.onShortcutRecord = _onRecord;
    link.recordShortcut(true).then((hooked) {
      if (mounted && _recording) setState(() => _hooked = hooked);
    });
  }

  void _stopHook() {
    final link = widget.controller.link;
    if (link.onShortcutRecord == _onRecord) link.onShortcutRecord = null;
    unawaited(link.recordShortcut(false));
  }

  void _stop() {
    _stopHook();
    if (mounted) {
      setState(() {
        _recording = false;
        _hooked = false;
        _held = null;
      });
    }
  }

  void _onRecord(String kind, String value) {
    if (!mounted || !_recording) return;
    switch (kind) {
      case 'held':
        setState(() => _held = value);
      case 'invalid':
        setState(() => _error = value);
      case 'chord':
        _stop();
        unawaited(_propose(value));
      case 'cancel':
        _stop();
      case 'clear':
        _stop();
        _save('');
    }
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (!_recording) {
      if (event is KeyDownEvent &&
          (event.logicalKey == LogicalKeyboardKey.enter ||
              event.logicalKey == LogicalKeyboardKey.space)) {
        _start();
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }
    // The hook reports the keys; Flutter's copy of them is swallowed.
    if (_hooked) return KeyEventResult.handled;
    if (event is! KeyDownEvent) return KeyEventResult.handled;
    final keyboard = HardwareKeyboard.instance;
    final meta = _metaPressed(keyboard);
    final bare = !keyboard.isControlPressed &&
        !keyboard.isAltPressed &&
        !keyboard.isShiftPressed &&
        !meta;
    if (event.logicalKey == LogicalKeyboardKey.escape && bare) {
      _stop();
      return KeyEventResult.handled;
    }
    if ((event.logicalKey == LogicalKeyboardKey.backspace ||
            event.logicalKey == LogicalKeyboardKey.delete) &&
        bare) {
      _stop();
      _save('');
      return KeyEventResult.handled;
    }
    if (_isModifier(event.logicalKey)) return KeyEventResult.handled;
    final key = _keyName(event.logicalKey);
    if (key.isEmpty) {
      setState(() => _error = "That key can't be a shortcut.");
      return KeyEventResult.handled;
    }
    final parts = <String>[
      if (Platform.isMacOS && meta) 'CMD',
      if (keyboard.isControlPressed) 'CTRL',
      if (keyboard.isAltPressed) 'ALT',
      if (keyboard.isShiftPressed) 'SHIFT',
      if (!Platform.isMacOS && meta) 'SUPER',
    ];
    if (parts.isEmpty) {
      setState(() => _error = Platform.isMacOS
          ? 'Include Control, Option or Command.'
          : 'Include Ctrl, Alt or ${Platform.isWindows ? 'Win' : 'Super'}.');
      return KeyEventResult.handled;
    }
    _stop();
    unawaited(_propose([...parts, key].join('+')));
    return KeyEventResult.handled;
  }

  /// Checks a recorded chord with Link 1.4 (other Arcade apps, the OS's own
  /// shortcuts, chords other programs hold) and saves it when it's free.
  Future<void> _propose(String shortcut) async {
    setState(() {
      _draft = shortcut;
      _error = null;
      _conflict = null;
    });
    Map<String, dynamic>? conflict;
    try {
      conflict = await widget.controller.link
          .shortcutConflict(shortcut, widget.controller.shortcut);
    } catch (exception) {
      if (!mounted) return;
      setState(() {
        _draft = null;
        _error = '$exception'.replaceFirst(RegExp(r'^\w*Exception: '), '');
      });
      return;
    }
    if (!mounted) return;
    if (conflict == null) {
      _save(shortcut);
    } else {
      setState(() => _conflict = conflict);
    }
  }

  void _overwrite() {
    final conflict = _conflict;
    final draft = _draft;
    if (conflict == null || draft == null) return;
    setState(() => _conflict = null);
    final appId = conflict['appId'] as String?;
    final shortcutId = conflict['shortcutId'] as String?;
    final done = appId != null && shortcutId != null
        ? widget.controller.takeShortcut(draft, appId, shortcutId)
        : widget.controller.configureShortcut(draft);
    done.then((_) {
      if (mounted) setState(() => _draft = null);
    });
  }

  void _save(String shortcut) {
    setState(() {
      _conflict = null;
      _error = null;
    });
    widget.controller.configureShortcut(shortcut).then((_) {
      if (mounted) setState(() => _draft = null);
    });
  }

  /// Command on macOS, Super or Windows elsewhere. On Linux, GTK names the
  /// Super key `superKey` rather than `metaLeft`, so `isMetaPressed` stays
  /// false while it is held: the physical Meta keys answer for it.
  static bool _metaPressed(HardwareKeyboard keyboard) =>
      keyboard.isMetaPressed ||
      keyboard.logicalKeysPressed.contains(LogicalKeyboardKey.superKey) ||
      keyboard.physicalKeysPressed.contains(PhysicalKeyboardKey.metaLeft) ||
      keyboard.physicalKeysPressed.contains(PhysicalKeyboardKey.metaRight);

  static final _modifiers = <LogicalKeyboardKey>{
    LogicalKeyboardKey.controlLeft,
    LogicalKeyboardKey.controlRight,
    LogicalKeyboardKey.shiftLeft,
    LogicalKeyboardKey.shiftRight,
    LogicalKeyboardKey.altLeft,
    LogicalKeyboardKey.altRight,
    LogicalKeyboardKey.metaLeft,
    LogicalKeyboardKey.metaRight,
    LogicalKeyboardKey.superKey,
  };

  static bool _isModifier(LogicalKeyboardKey key) => _modifiers.contains(key);

  static final _namedKeys = <LogicalKeyboardKey, String>{
    LogicalKeyboardKey.delete: 'DELETE',
    LogicalKeyboardKey.insert: 'INSERT',
    LogicalKeyboardKey.home: 'HOME',
    LogicalKeyboardKey.end: 'END',
    LogicalKeyboardKey.pageUp: 'PAGEUP',
    LogicalKeyboardKey.pageDown: 'PAGEDOWN',
    LogicalKeyboardKey.arrowUp: 'UP',
    LogicalKeyboardKey.arrowDown: 'DOWN',
    LogicalKeyboardKey.arrowLeft: 'LEFT',
    LogicalKeyboardKey.arrowRight: 'RIGHT',
    LogicalKeyboardKey.minus: 'MINUS',
    LogicalKeyboardKey.equal: 'EQUAL',
    LogicalKeyboardKey.bracketLeft: 'BRACKETLEFT',
    LogicalKeyboardKey.bracketRight: 'BRACKETRIGHT',
    LogicalKeyboardKey.backslash: 'BACKSLASH',
    LogicalKeyboardKey.semicolon: 'SEMICOLON',
    LogicalKeyboardKey.quote: 'QUOTE',
    LogicalKeyboardKey.backquote: 'BACKQUOTE',
    LogicalKeyboardKey.comma: 'COMMA',
    LogicalKeyboardKey.period: 'PERIOD',
    LogicalKeyboardKey.slash: 'SLASH',
  };

  static String _keyName(LogicalKeyboardKey key) {
    if (key == LogicalKeyboardKey.space) return 'SPACE';
    if (key == LogicalKeyboardKey.enter) return 'ENTER';
    if (key == LogicalKeyboardKey.tab) return 'TAB';
    if (key == LogicalKeyboardKey.backspace) return 'BACKSPACE';
    final named = _namedKeys[key];
    if (named != null) return named;
    final label = key.keyLabel.toUpperCase();
    if (RegExp(r'^[A-Z0-9]$').hasMatch(label) ||
        RegExp(r'^F\d{1,2}$').hasMatch(label)) {
      return label;
    }
    return '';
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    final c = arcadeColors(context);
    final current = _draft ?? controller.shortcut;
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Wrap(
          spacing: ArcadeTokens.space8,
          runSpacing: ArcadeTokens.space8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Focus(
              focusNode: _focus,
              onKeyEvent: _onKey,
              onFocusChange: (focused) {
                if (!focused && _recording) setState(() => _recording = false);
              },
              child: Semantics(
                button: true,
                label: _recording
                    ? 'Recording a shortcut. Press keys, or Esc to cancel.'
                    : 'Shortcut ${_shortcutKeys(current).join(' ')}. Press Enter to change it.',
                child: InkWell(
                  onTap: controller.working ? null : _start,
                  borderRadius: const BorderRadius.all(
                      Radius.circular(ArcadeTokens.radiusSm)),
                  child: AnimatedContainer(
                    duration: ArcadeTokens.fast,
                    constraints: const BoxConstraints(
                        minHeight: ArcadeTokens.control, minWidth: 140),
                    padding: const EdgeInsets.symmetric(
                        horizontal: ArcadeTokens.space8,
                        vertical: ArcadeTokens.space4),
                    decoration: BoxDecoration(
                      color: c.panel,
                      borderRadius: const BorderRadius.all(
                          Radius.circular(ArcadeTokens.radiusSm)),
                      border: Border.all(
                          color: _recording ? c.accent : c.lineStrong,
                          width: _recording ? 2 : 1),
                    ),
                    child: _recording
                        ? Text(
                            _held == null || _held!.isEmpty
                                ? 'Press keys…'
                                : '$_held+…',
                            style: ArcadeTokens.textControl
                                .copyWith(color: c.accentInk))
                        : current.isEmpty
                            ? Text('No shortcut',
                                style: ArcadeTokens.textControl
                                    .copyWith(color: c.muted))
                            : ExcludeSemantics(
                                child: ArcadeKeyCombo(_shortcutKeys(current))),
                  ),
                ),
              ),
            ),
            if (controller.shortcut != DesktopAdapter.defaultShortcut)
              ArcadeButton(
                label: 'Reset to default',
                small: true,
                variant: ArcadeButtonVariant.ghost,
                onPressed: controller.working
                    ? null
                    : () => _save(DesktopAdapter.defaultShortcut),
              ),
          ]),
      if (_recording) ...[
        const SizedBox(height: ArcadeTokens.space4),
        Text(
            'Esc cancels. ${Platform.isMacOS ? 'Delete' : 'Backspace'} clears the shortcut.',
            style: ArcadeTokens.textCaption.copyWith(color: c.muted)),
      ],
      if (_error != null) ...[
        const SizedBox(height: ArcadeTokens.space8),
        ArcadeNotice(_error!, tone: ArcadeTone.warn),
      ],
      if (_conflict != null) ...[
        const SizedBox(height: ArcadeTokens.space8),
        ArcadeNotice(
          _conflict!['message'] as String? ?? 'That shortcut is in use.',
          tone: ArcadeTone.warn,
          action: Wrap(spacing: ArcadeTokens.space8, children: [
            ArcadeButton(
                label: 'Choose another', small: true, onPressed: _start),
            if (_conflict!['canOverwrite'] == true)
              ArcadeButton(
                  label:
                      _conflict!['overwriteLabel'] as String? ?? 'Use anyway',
                  small: true,
                  onPressed: controller.working ? null : _overwrite),
          ]),
        ),
      ],
    ]);
  }
}
