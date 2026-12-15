import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import '../models.dart';
import '../platform/desktop_adapter.dart';
import '../platform/mobile_share_bridge.dart';
import 'app_settings.dart';
import 'clip_capture.dart';
import 'clip_ranking.dart';
import 'core_api.dart';
import 'diagnostics.dart';
import 'keyring_help.dart';
import 'link_service.dart';

class AppController extends ChangeNotifier with WidgetsBindingObserver {
  AppController({
    CoreApi? core,
    DesktopAdapter? desktop,
    MobileShareBridge? mobile,
    Directory? dataDirectory,
    bool startInBackground = false,
    bool openOverlayOnStart = false,
    bool openSettingsOnStart = false,
  })  : _core = core ?? RustCoreApi(),
        _desktop = desktop ?? DesktopAdapter(),
        _mobile = mobile ?? MobileShareBridge(),
        _dataDirectoryOverride = dataDirectory,
        _startInBackground = startInBackground,
        _openOverlayOnStart = openOverlayOnStart,
        _openSettingsOnStart = openSettingsOnStart;

  final CoreApi _core;
  final DesktopAdapter _desktop;

  /// The Private mode state last shown on the tray menu.
  bool _trayPrivateMode = false;

  @override
  void notifyListeners() {
    final paused = _status?.paused == true;
    if (paused != _trayPrivateMode && desktopAvailable) {
      _trayPrivateMode = paused;
      unawaited(_desktop.setPrivateMode(paused));
    }
    super.notifyListeners();
  }

  /// Bumped when the tray asks for the Settings page.
  final ValueNotifier<int> settingsRequests = ValueNotifier(0);

  /// Settings should scroll to About once it is shown (tray › Troubleshooting › About).
  final ValueNotifier<bool> aboutRequested = ValueNotifier(false);

  /// Whether the picker's window is on screen, so its entrance plays where
  /// it can be seen.
  final ValueNotifier<bool> overlayOnScreen = ValueNotifier(false);

  /// Pastes from the picker, kept on this device only (never synced).
  final ClipRanking ranking = ClipRanking();
  late final LinkService _link =
      LinkService(_core, startedInBackground: _startInBackground);
  final MobileShareBridge _mobile;
  final Directory? _dataDirectoryOverride;
  final bool _startInBackground;
  final bool _openOverlayOnStart;
  final bool _openSettingsOnStart;

  MeshStatus? _status;
  List<ClipboardItem> _items = const [];
  List<ClipboardItem> _keyboardItems = const [];
  List<ClipboardItem> _overlayItems = const [];
  List<MeshDevice> _devices = const [];
  List<PairingRequest> _pairings = const [];
  PairingInvite? _invite;
  PairingRequest? _currentJoin;
  String? _query;
  final Map<String, String> _errors = {};
  final Map<String, int> _errorOrder = {};
  int _errorSerial = 0;
  String? _notice;
  String _shortcut = '';
  String _relayUrl = '';
  String? _mobileDiscoveryConfig;
  bool _backgroundEnabled = true;
  // Clipboard's own Sounds choices ('same' follows all Arcade apps).
  String _soundEnabled = 'same';
  String _soundVolume = 'same';
  String _soundFrequent = 'same';
  bool _launchAtLogin = false;
  Directory? _supportDirectory;
  int _retentionHours = 0; // 0 is Forever
  int _maxItems = 10000;
  int _maxStorageMb = 256;
  int _storageUsedBytes = 0;
  int _historyTotal = 0;
  int _historyLimit = 250;
  bool _hasMoreHistory = false;
  ThemeMode _themeMode = ThemeMode.system;
  bool _ready = false;
  bool _loading = true;
  bool _historyLoading = false;
  bool _devicesLoading = false;
  bool _overlayOpen = false;
  bool _working = false;
  bool _overlayBusy = false;
  bool _overlaySearchLoading = false;
  bool _desktopReady = false;
  bool _desktopCaptureEnabled = false;
  bool _automaticDesktopCapture = false;
  bool _disposed = false;
  bool _observerAdded = false;
  bool _watchRunning = false;
  bool _drainingSharedInbox = false;
  bool _drainSharedInboxAgain = false;
  Future<void>? _startFuture;
  int _statusGeneration = 0;
  int _historyGeneration = 0;
  int _overlayHistoryGeneration = 0;
  int _devicesGeneration = 0;
  int _revision = 0;
  Future<void> _keyboardPublishQueue = Future<void>.value();
  String? _overlayQuery;

  /// An open `clipboard.pick` request from another Arcade app: the picker
  /// returns the chosen clip to it instead of pasting.
  int? _linkPick;
  String? _linkPickFor;
  DesktopCapabilities? _desktopCapabilities;

  MeshStatus? get status => _status;
  List<ClipboardItem> get items => _items;
  List<ClipboardItem> get overlayItems => _overlayItems;
  List<MeshDevice> get devices => _devices
      .where((device) => device.id != _status?.deviceId)
      .toList(growable: false);
  bool get canManageDevices => _devices.any(
        (device) => device.id == _status?.deviceId && device.isOwner,
      );
  List<PairingRequest> get pairings => _pairings;
  PairingInvite? get invite => _invite;
  PairingRequest? get currentJoin => _currentJoin;
  String? get query => _query;
  String? get error {
    if (_errors.isEmpty) return null;
    final source =
        _errorOrder.entries.reduce((a, b) => a.value > b.value ? a : b).key;
    return _errors[source];
  }

  String? get notice => _notice;
  String get shortcut => _shortcut;

  /// "0.3.0", from the Rust core; null until it answers.
  String? get appVersion => _appVersion;

  /// The card after an update, once per minor version; a new profile skips it.
  static const whatsNew = (
    minor: '1.3',
    points: [
      'The picker learns the clips you pick and has quick filters.',
      'Space previews a clip in Arcade Look.',
      'Your clips can show up in Arcade Find (never in Private mode, never passwords or keys).',
      'Tray › Troubleshooting holds Restart and About.',
    ],
  );
  bool get whatsNewVisible => _whatsNewVisible;
  bool _whatsNewVisible = false;

  Future<void> dismissWhatsNew() async {
    _whatsNewVisible = false;
    notifyListeners();
    final prefs = await AppSettings.instance();
    await prefs.setString('whats_new_seen', whatsNew.minor);
  }

  String? _appVersion;
  String get relayUrl => _relayUrl;
  bool get backgroundEnabled => _backgroundEnabled;
  String get soundEnabled => _soundEnabled;
  String get soundVolume => _soundVolume;
  String get soundFrequent => _soundFrequent;
  bool get launchAtLogin => _launchAtLogin;
  int get retentionHours => _retentionHours;
  int get maxStorageMb => _maxStorageMb;
  int get storageUsedBytes => _storageUsedBytes;

  /// Every clip in the history; a search narrows [items], not this (CB-6).
  int get historyTotal => _historyTotal;
  bool get hasMoreHistory => _hasMoreHistory;
  ThemeMode get themeMode => _themeMode;
  bool get ready => _ready;
  bool get loading => _loading;
  bool get historyLoading => _historyLoading;
  bool get devicesLoading => _devicesLoading;
  bool get overlayOpen => _overlayOpen;

  /// The compositor animates the picker's window itself (Hyprland with its
  /// animations on), so the picker skips its own entrance.
  bool get compositorAnimatesPicker =>
      _desktopReady && _desktop.compositorAnimatesPicker;

  /// The app waiting for a clip from the picker, if any.
  String? get linkPickFor => _linkPickFor;
  bool get working => _working;
  bool get overlaySearchLoading => _overlaySearchLoading;
  bool get automaticDesktopCapture => _automaticDesktopCapture;
  DesktopCapabilities? get desktopCapabilities => _desktopCapabilities;
  bool get desktopAvailable =>
      Platform.isWindows || Platform.isMacOS || Platform.isLinux;
  LinkService get link => _link;
  ClipboardItem? get waitingPhoto => _waitingPhoto;
  ClipboardItem? _waitingPhoto;
  int? _photoStage;
  Map<String, Object?>? _photoInput;

  List<LinkItemAction> linkActions(ClipboardItem item) =>
      _link.actionsFor(item, private: _status?.paused == true);

  Future<void> invokeItemAction(
      ClipboardItem item, LinkItemAction action) async {
    if (!action.enabled || _link.busy) return;
    try {
      final waiting = item.id == _waitingPhoto?.id;
      final event = await _link.invoke(action,
          itemId: waiting ? null : item.id,
          stage: waiting ? _photoStage : null,
          input: waiting ? _photoInput : null);
      if (waiting) {
        _waitingPhoto = null;
        _photoStage = null;
        _photoInput = null;
      }
      if (event['error'] != null) {
        throw AppActionException(event['message'] as String? ?? 'Cancelled.');
      }
      final result = event['result'] as Map<String, dynamic>? ?? const {};
      final outputs = result['outputs'] as List? ?? const [];
      _notice = action.importsResult
          ? outputs.any((o) =>
                  o is Map &&
                  ((o['type'] as String? ?? '').startsWith('text/') ||
                      (o['type'] as String? ?? '').startsWith('file/')))
              ? '${action.title}: added a new clip.'
              : 'No text found.'
          : result['message'] as String? ?? action.title;
      _clearError('link-action');
      await refreshHistory(query: _query);
      if (_overlayOpen) await searchOverlay(_overlayQuery ?? '');
    } catch (error) {
      _setError(error, source: 'link-action');
    }
    _notifyListeners();
  }

  Future<void> setLinkEnabled(bool value) =>
      _perform(() => _link.setEnabled(value, _shortcut));
  Future<void> setLinkPeerEnabled(String peer, bool value) =>
      _perform(() => _link.setPeerEnabled(peer, value, _shortcut));
  Future<void> getArcadeApp(String peer) => _perform(() => _link.getApp(peer));

  Future<void> dismissWaitingPhoto() async {
    final stage = _photoStage;
    _waitingPhoto = null;
    _photoStage = null;
    _photoInput = null;
    if (stage != null) await _link.discardStage(stage);
    _notifyListeners();
  }

  bool get _isMobilePlatform => Platform.isIOS || Platform.isAndroid;
  bool get hasMesh => _status?.hasMesh ?? false;
  Future<void> requestPasteAccess() => _perform(() async {
        _desktopCapabilities = await _desktop.requestPasteAccess();
      });

  /// A new attempt (recording another shortcut) clears the last action's
  /// error, such as an app that didn't give up a shortcut.
  void clearActionError() {
    _clearError('action');
    _notifyListeners();
  }

  void dismissNotice() {
    final dismissed = _notice;
    _notice = null;
    _notifyListeners();
    if (dismissed != null && dismissed == _startupNotice) {
      unawaited(AppSettings.instance().then(
          (prefs) => prefs.setString(_dismissedStartupNoticeKey, dismissed)));
    }
  }

  static const _dismissedStartupNoticeKey = 'dismissed_startup_notice';
  String? _startupNotice;

  Future<void> openKeyboardSettings() => _perform(_mobile.openKeyboardSettings);
  Future<void> exportMobileFile(
          {required String name, required Uint8List bytes}) =>
      _mobile.exportFile(name: name, bytes: bytes);

  Future<void> start() {
    if (_disposed || _ready) return Future<void>.value();
    final existing = _startFuture;
    if (existing != null) return existing;
    final task = _start();
    _startFuture = task;
    return task.whenComplete(() {
      if (identical(_startFuture, task)) _startFuture = null;
    });
  }

  Future<void> _start() async {
    if (!_observerAdded) {
      WidgetsBinding.instance.addObserver(this);
      _observerAdded = true;
    }
    _clearError('startup');
    _loading = true;
    _notifyListeners();
    try {
      await _core.initializeBridge();
      try {
        _appVersion = (await _core.invoke('version'))['version'] as String?;
      } catch (exception) {
        Diagnostics.log('startup', 'version unavailable: $exception');
      }
      final runtimeDataDir = Platform.environment['ARCADE_DATA_DIR']?.trim();
      final buildDataDir =
          const String.fromEnvironment('ARCADE_DATA_DIR').trim();
      final configuredDataDir =
          runtimeDataDir?.isNotEmpty == true ? runtimeDataDir! : buildDataDir;
      // Desktop: Link's arcade/clipboard folders, moving older ones first.
      final folders = _dataDirectoryOverride != null
          ? null
          : await useArcadeFolders(() => _core.invoke('app_dirs'),
              override: configuredDataDir);
      final prefs = await AppSettings.instance();
      final support = _dataDirectoryOverride ??
          folders?.data ??
          (configuredDataDir.isNotEmpty
              ? Directory(configuredDataDir)
              : await getApplicationSupportDirectory());
      await support.create(recursive: true);
      // History, settings and logs: headers, device names and the relay
      // address are not encrypted, so the folder is the user's alone.
      await _makePrivate(support);
      _supportDirectory = support;
      unawaited(ranking.load(File('${support.path}/picker-ranking.json')));
      // Recent diagnostics lines for Tools' "Report a problem" (manifest `logs`).
      unawaited(Diagnostics.configure(support).then((_) {
        for (final moved in folders?.moved ?? const <String>[]) {
          Diagnostics.log('folders', 'moved $moved');
        }
        for (final kept in folders?.kept ?? const <String>[]) {
          Diagnostics.log('folders', "couldn't move $kept");
        }
      }).catchError((Object _) {}));
      if (_disposed) return;
      // A profile from before 0.3.0 keeps the shortcut it had then, even if
      // it never saved one; new profiles get the shared default.
      final existingProfile = prefs.containsKey('device_name');
      final seen = prefs.getString('whats_new_seen');
      if (!existingProfile) {
        await prefs.setString('whats_new_seen', whatsNew.minor);
      } else if (seen != whatsNew.minor) {
        _whatsNewVisible = true;
      }
      final deviceName = prefs.getString('device_name') ?? _defaultDeviceName();
      await prefs.setString('device_name', deviceName);
      var savedShortcut = prefs.getString('mesh_shortcut');
      if (savedShortcut == null) {
        // A new profile keeps the default it started with, so a later default
        // (macOS ⌥⌘V) changes only new installs; before, its second start
        // looked like a pre-0.3 profile and switched to the old default.
        savedShortcut = existingProfile
            ? DesktopAdapter.previousDefaultShortcut
            : DesktopAdapter.defaultShortcut;
        await prefs.setString('mesh_shortcut', savedShortcut);
      }
      _shortcut = savedShortcut;
      _themeMode = switch (prefs.getString('appearance_mode')) {
        'light' => ThemeMode.light,
        'dark' => ThemeMode.dark,
        _ => ThemeMode.system,
      };
      // Desktop copies join the mesh by default; Private mode pauses it.
      _automaticDesktopCapture =
          prefs.getBool('automatic_desktop_capture') ?? desktopAvailable;
      _backgroundEnabled = prefs.getBool('background_enabled') ?? true;
      _soundEnabled =
          soundChoice('sound_enabled', prefs.getString('sound_enabled'));
      _soundVolume =
          soundChoice('sound_volume', prefs.getString('sound_volume'));
      _soundFrequent =
          soundChoice('sound_frequent', prefs.getString('sound_frequent'));
      if (desktopAvailable && LinkService.supported) await _link.load();
      _link.onChanged = _notifyListeners;
      Map<String, dynamic>? initialized;
      for (var attempt = 0; initialized == null; attempt++) {
        try {
          initialized = await _core.invoke('initialize', {
            'data_dir': support.path,
            'device_name': deviceName,
            if (desktopAvailable && LinkService.supported)
              'link': _link.settings(_shortcut),
          });
        } catch (exception) {
          // A previous instance may still be releasing the profile (quick
          // relaunch, login autostart races). Wait for it briefly.
          if (attempt >= 8 || !'$exception'.contains('already open')) rethrow;
          await Future<void>.delayed(const Duration(milliseconds: 500));
        }
      }
      _status = MeshStatus.fromJson(initialized);
      _revision = _status!.revision;
      if (desktopAvailable) {
        // Sounds are never worth a failed start.
        await _applySoundSetting().catchError((Object _) {});
      }
      await _loadSettings();
      await refreshStatus();
      if (_status?.hasMesh == true) {
        await Future.wait([refreshHistory(), refreshDevices()]);
      }
      _ready = true;
      if (Platform.isIOS) {
        _mobile.setDiscoveryHandler((Map<String, dynamic> data) async {
          try {
            await _core.invoke('discovery_candidates', data);
            _clearError('discovery');
          } catch (exception) {
            _setError(exception, source: 'discovery');
          }
        });
        await _configureMobileDiscovery();
      }
      if (desktopAvailable &&
          Platform.isMacOS &&
          await _offerMoveToApplications()) {
        return;
      }
      if (desktopAvailable) {
        try {
          _desktopCapabilities = await _desktop.initialize(
            onTextCaptured: _captureFromDesktop,
            onOverlayRequested: openOverlay,
          );
          _desktopReady = true;
          _desktop.setRichCaptureHandler(_captureRichFromDesktop);
          _desktop.onQuit = shutdown;
          _desktop.onOpenSettings = () => settingsRequests.value++;
          _desktop.onOverlayDismiss = dismissOverlay;
          _desktop.onOpenAbout = () {
            aboutRequested.value = true;
            settingsRequests.value++;
          };
          _link.onQuit = _desktop.quit;
          _link.onShow = _desktop.showMainWindow;
          _link.onOverlay = openOverlay;
          _link.onHide = _desktop.hideMainWindow;
          _link.onToggle = _desktop.toggleMainWindow;
          _link.onPick = _openLinkPick;
          _link.onPickCancelled = _cancelLinkPick;
          _link.onTrayHost = _desktop.setTrayHosted;
          _link.onSettings = () async {
            await _desktop.showMainWindow();
            settingsRequests.value++;
          };
          _link.onRestart = _desktop.restart;
          _link.onShortcutSet = _setShortcutFromLink;
          _link.onSearchRun = _runSearchPick;
          _desktop.onShortcutUsed =
              () => unawaited(_link.shortcutUsed('picker'));
          _desktop.beforeOverlayShows = _paintBeforeShow;
          _desktop.onTogglePrivateMode =
              () => setPrivatePause(_status?.paused != true, cause: 'tray');
          _link.listen();
          try {
            // Wait for Tools' first tray-host answer (300 ms cap) so a hosted
            // icon never flashes; without Tools the answer is immediate.
            await _link.firstTrayAnswer
                .timeout(const Duration(milliseconds: 300), onTimeout: () {});
            await _desktop.setBackgroundEnabled(_backgroundEnabled);
            _launchAtLogin = await _readLaunchAtLogin();
            if (_startInBackground && _backgroundEnabled) {
              await _desktop.hideMainWindow();
            }
          } on MissingPluginException {
            _backgroundEnabled = false;
          } on PlatformException {
            _backgroundEnabled = false;
          }
          // Without a tray there is no way back to a hidden window.
          if (_startInBackground && !_backgroundEnabled) {
            await _desktop.showMainWindow();
          }
          await _syncDesktopCaptureEnabled();
          if (_desktopCapabilities?.globalShortcut == true) {
            // An empty shortcut was cleared (SPEC 8.5); nothing to register.
            if (_shortcut.isNotEmpty) {
              await _desktop.configureShortcut(_shortcut);
            }
          } else {
            final notice = _desktopCapabilities?.detail.isNotEmpty == true
                ? _desktopCapabilities!.detail
                : 'Global shortcuts are not available in this desktop session.';
            // Once dismissed, the same startup notice stays dismissed (CB-8).
            final prefs = await AppSettings.instance();
            if (prefs.getString(_dismissedStartupNoticeKey) != notice) {
              _notice = notice;
              _startupNotice = notice;
            }
          }
        } catch (exception) {
          _setError(exception, source: 'desktop');
        }
      }
      await _drainSharedInbox();
      unawaited(_watchChanges());
      if (_openOverlayOnStart && _desktopReady) unawaited(openOverlay());
      // The launcher's "Open Settings" action (`--settings`).
      if (_openSettingsOnStart) settingsRequests.value++;
    } catch (exception) {
      _setError(exception, source: 'startup');
      if (desktopAvailable && !_desktopReady) {
        // The profile did not open (most often a locked or missing keyring),
        // so there is no tray and no Link. The error needs the user (unlock,
        // then Try again): show it even after a --background start, and keep
        // a second launch and --quit working.
        _desktop.listenForRelaunches();
        try {
          await _desktop.showMainWindow();
        } catch (_) {
          // No window manager plugin (tests); the page still shows the error.
        }
      }
    } finally {
      _loading = false;
      _notifyListeners();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && _ready) {
      unawaited(_resumeMobile().then((_) => refreshAll()));
    }
  }

  /// A suspended mobile app may come back with dead sockets and a stopped
  /// Bonjour announcement; reconnect and republish immediately.
  Future<void> _resumeMobile() async {
    if (!_isMobilePlatform || !hasMesh) return;
    try {
      await _core.invoke('resume');
    } catch (exception) {
      Diagnostics.log('lifecycle', 'resume failed: $exception');
    }
    if (Platform.isIOS) {
      _mobileDiscoveryConfig = null;
      await _configureMobileDiscovery();
    }
  }

  /// Shows the iOS Local Network prompt while the user scans a pairing code,
  /// so the first pairing connection is not refused.
  Future<void> prepareToJoin() async {
    if (!Platform.isIOS) return;
    try {
      await _mobile.primeLocalNetwork();
    } catch (_) {
      // The join itself reports reachability problems.
    }
  }

  Future<void> refreshAll() async {
    await refreshStatus();
    if (hasMesh) {
      await Future.wait([refreshHistory(), refreshDevices()]);
    }
    await _drainSharedInbox();
  }

  Future<void> _watchChanges() async {
    if (_watchRunning || _disposed) return;
    _watchRunning = true;
    var delaySeconds = 1;
    try {
      while (!_disposed && _ready) {
        final afterRevision = _revision;
        try {
          final result = await _core
              .invoke('wait_for_change', {'after_revision': afterRevision});
          if (_disposed) break;
          final revision = _latestInt(
            _intValue(result['revision']),
            _intValue(result['status_revision']),
          );
          if (revision != null && revision > afterRevision) {
            if (revision > _revision) _revision = revision;
            await refreshStatus();
            if (hasMesh) {
              await Future.wait([
                refreshHistory(query: _query),
                refreshDevices(),
              ]);
            }
            await _drainSharedInbox();
          } else {
            // A timed-out long poll may return the same revision. Keep that
            // path from becoming a tight loop if a core implementation or
            // transient bridge error returns immediately.
            await Future<void>.delayed(const Duration(milliseconds: 200));
          }
          _clearError('watch');
          delaySeconds = 1;
        } catch (exception) {
          if (!_disposed) _setError(exception, source: 'watch');
          await Future<void>.delayed(Duration(seconds: delaySeconds));
          delaySeconds = (delaySeconds * 2).clamp(1, 15);
          _notifyListeners();
        }
      }
    } finally {
      _watchRunning = false;
    }
  }

  Future<void> refreshStatus() async {
    final generation = ++_statusGeneration;
    try {
      final data = await _core.invoke('status');
      if (_disposed || generation != _statusGeneration) return;
      final status = MeshStatus.fromJson(data);
      _status = status;
      _revision = status.revision > _revision ? status.revision : _revision;
      final now = DateTime.now();
      _pairings = status.pendingPairings
          .where((pairing) =>
              pairing.expiresAt == null || pairing.expiresAt!.isAfter(now))
          .toList(growable: false);
      if (!status.hasMesh) {
        _items = const [];
        _keyboardItems = const [];
        _overlayItems = const [];
        _historyLoading = false;
        _overlaySearchLoading = false;
        _overlayQuery = null;
        _historyGeneration++;
        _overlayHistoryGeneration++;
      }
      if (_currentJoin != null) {
        final matching = _pairings
            .where((entry) => entry.sessionId == _currentJoin!.sessionId);
        if (matching.isNotEmpty) {
          _currentJoin = matching.first;
        } else if (status.hasMesh) {
          _currentJoin = null;
        } else {
          final expired = _currentJoin!.expiresAt != null &&
              !_currentJoin!.expiresAt!.isAfter(now);
          _currentJoin = null;
          _notice = expired
              ? 'The pairing request expired. Ask for a new invite and try again.'
              : 'The pairing request ended. Ask for a new invite and try again.';
        }
      }
      await _syncDesktopCaptureEnabled();
      _clearError('status');
      if (_ready && Platform.isIOS) await _configureMobileDiscovery();
      await _publishKeyboardHistory();
    } catch (exception) {
      if (!_disposed && generation == _statusGeneration) {
        _setError(exception, source: 'status');
      }
    }
    _notifyListeners();
  }

  Future<void> refreshHistory(
      {String? query, bool publishKeyboard = true}) async {
    if (query != null && query != _query) {
      _query = query;
      _items = const [];
      _historyLimit = 250;
    }
    final generation = ++_historyGeneration;
    _historyLoading = true;
    _notifyListeners();
    if (!hasMesh) {
      _items = const [];
      _keyboardItems = const [];
      _overlayItems = const [];
      _overlayQuery = null;
      _overlaySearchLoading = false;
      _historyLoading = false;
      _clearError('history');
      if (publishKeyboard) await _publishKeyboardHistory();
      _notifyListeners();
      return;
    }
    final activeQuery = _query ?? '';
    var errorSource = 'history';
    try {
      // A search typed on stops the native scan of an older one.
      final data = await _core.invoke('history', {
        'query': activeQuery,
        'limit': _historyLimit,
        if (activeQuery.isNotEmpty) 'latest_only': true,
      });
      if (generation != _historyGeneration ||
          _disposed ||
          data['superseded'] == true) {
        return;
      }
      final result = _parseHistory(data);
      _items = _sortedItems(result);
      _historyTotal = (data['total'] as num?)?.toInt() ?? _items.length;
      _hasMoreHistory =
          result.length >= _historyLimit && _historyLimit < _maxItems;
      _clearError('history');
      if (publishKeyboard && _isMobilePlatform) {
        // The platform keyboard has its own independent cache. Always source
        // it from unfiltered recent history so an app search cannot shrink it.
        errorSource = 'keyboard-history';
        final allData = activeQuery.isEmpty
            ? data
            : await _core.invoke('history', {'query': '', 'limit': 250});
        if (generation == _historyGeneration && !_disposed) {
          _keyboardItems = _recentItems(_parseHistory(allData), limit: 40);
          _clearError('keyboard-history');
        }
      } else if (activeQuery.isEmpty && _isMobilePlatform) {
        _keyboardItems = _recentItems(result, limit: 40);
      }
      if (publishKeyboard && generation == _historyGeneration && !_disposed) {
        await _publishKeyboardHistory();
      }
    } catch (exception) {
      if (generation == _historyGeneration && !_disposed) {
        _setError(exception, source: errorSource);
      }
    } finally {
      if (generation == _historyGeneration) _historyLoading = false;
    }
    _notifyListeners();
  }

  List<ClipboardItem> _parseHistory(Map<String, dynamic> data) {
    final rows =
        (data['items'] ?? data['history'] ?? data['rows']) as List<dynamic>? ??
            const [];
    return rows
        .whereType<Map<String, dynamic>>()
        .map(ClipboardItem.fromJson)
        .where(
            (item) => item.id.isNotEmpty && !item.isExpiredAt(DateTime.now()))
        .toList(growable: false);
  }

  List<ClipboardItem> _sortedItems(List<ClipboardItem> items) =>
      [...items]..sort((a, b) {
          if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
          return b.createdAt.compareTo(a.createdAt);
        });

  /// The picker's order (see [ClipRanking.rank]): the newest 250 clips,
  /// pinned first, then by recency lifted by how often each was pasted.
  List<ClipboardItem> _rankedItems(List<ClipboardItem> items,
      {required int limit}) {
    final ranked = ranking.rank(_recentItems(items, limit: limit));
    return ranked.length > limit ? ranked.sublist(0, limit) : ranked;
  }

  List<ClipboardItem> _recentItems(List<ClipboardItem> items,
          {required int limit}) =>
      [...items]
        ..sort((a, b) => b.createdAt.compareTo(a.createdAt))
        ..removeRange(
            limit < items.length ? limit : items.length, items.length);

  Future<void> refreshDevices() async {
    final generation = ++_devicesGeneration;
    _devicesLoading = true;
    _notifyListeners();
    if (!hasMesh) {
      _devices = const [];
      _devicesLoading = false;
      _clearError('devices');
      _notifyListeners();
      return;
    }
    try {
      final data = await _core.invoke('devices');
      if (generation != _devicesGeneration || _disposed) return;
      final rows =
          (data['devices'] ?? data['items']) as List<dynamic>? ?? const [];
      _devices = rows
          .whereType<Map<String, dynamic>>()
          .map(MeshDevice.fromJson)
          .where((device) => device.id.isNotEmpty)
          .toList(growable: false);
      _clearError('devices');
    } catch (exception) {
      if (generation == _devicesGeneration && !_disposed) {
        _setError(exception, source: 'devices');
      }
    } finally {
      if (generation == _devicesGeneration) _devicesLoading = false;
    }
    _notifyListeners();
  }

  Future<void> searchOverlay(String query) async {
    final generation = ++_overlayHistoryGeneration;
    final cleanedQuery = query.trim();
    if (_overlayQuery != null && _overlayQuery != cleanedQuery) {
      _overlayItems = const [];
    }
    _overlayQuery = cleanedQuery;
    _overlaySearchLoading = true;
    _notifyListeners();
    if (!hasMesh) {
      _overlayItems = const [];
      _overlaySearchLoading = false;
      _clearError('overlay-history');
      _notifyListeners();
      return;
    }
    try {
      final data =
          await _core.invoke('history', {'query': cleanedQuery, 'limit': 250});
      if (generation != _overlayHistoryGeneration || _disposed) return;
      _overlayItems = _rankedItems(_parseHistory(data), limit: 250);
      _clearError('overlay-history');
    } catch (exception) {
      if (generation == _overlayHistoryGeneration && !_disposed) {
        _setError(exception, source: 'overlay-history');
      }
    } finally {
      if (generation == _overlayHistoryGeneration) {
        _overlaySearchLoading = false;
        _notifyListeners();
      }
    }
  }

  Future<void> createMesh(String deviceName) async => _perform(() async {
        final name = deviceName.trim();
        if (name.isEmpty) {
          throw const AppActionException('Add a name for this device.');
        }
        final prefs = await AppSettings.instance();
        await prefs.setString('device_name', name);
        await _core.invoke('create_mesh', {'device_name': name});
        await refreshStatus();
        await Future.wait([refreshHistory(), refreshDevices()]);
      }, requireReady: true);

  Future<void> createInvite() async => _perform(() async {
        if (!canManageDevices) {
          throw const AppActionException(
              'Only the mesh owner can add devices.');
        }
        _invite = null;
        final response = await _core.invoke('create_invite');
        final invite = PairingInvite.fromJson(response);
        if (invite.invite.isEmpty) {
          throw const AppActionException(
              'The pairing service did not return an invite.');
        }
        _invite = invite;
        _notice = null;
      });

  Future<void> joinMesh(
          {required String invite, required String deviceName}) async =>
      _perform(() async {
        if (invite.trim().isEmpty) {
          throw const AppActionException('Paste the pairing code first.');
        }
        if (deviceName.trim().isEmpty) {
          throw const AppActionException('Add a name for this device.');
        }
        final prefs = await AppSettings.instance();
        await prefs.setString('device_name', deviceName.trim());
        final joinData = await _core.invoke('join', {
          'invite': invite.trim(),
          'device_name': deviceName.trim(),
        });
        final pairingData = joinData['pairing'] is Map<String, dynamic>
            ? joinData['pairing'] as Map<String, dynamic>
            : joinData;
        final pairing = PairingRequest.fromJoinResponse(pairingData);
        if (pairing.sessionId.isNotEmpty) _currentJoin = pairing;
        await refreshStatus();
        if (_currentJoin == null) {
          final outbound =
              _pairings.where((entry) => entry.direction == 'outbound');
          if (outbound.isNotEmpty) _currentJoin = outbound.first;
        }
        await refreshDevices();
        _notice =
            'Compare the verification code on both devices before approving.';
      }, requireReady: true);

  Future<void> confirmPairing(String sessionId, {required bool accept}) async =>
      _perform(() async {
        if (sessionId.isEmpty) {
          throw const AppActionException(
              'This pairing request has expired. Ask for a new invite.');
        }
        await _core.invoke(
            'confirm_pairing', {'session_id': sessionId, 'accept': accept});
        if (!accept && _currentJoin?.sessionId == sessionId) {
          _currentJoin = null;
        }
        await refreshStatus();
        await refreshDevices();
        if (accept) {
          _notice =
              'Pairing approval sent. This device will appear when both sides approve.';
        }
        if (!accept) _notice = 'Pairing request declined.';
      });

  Future<void> revokeDevice(MeshDevice device) async => _perform(() async {
        if (!canManageDevices) {
          throw const AppActionException(
              'Only the mesh owner can remove devices.');
        }
        if (device.id == _status?.deviceId || device.isOwner) {
          throw const AppActionException('The mesh owner cannot be removed.');
        }
        await _core.invoke('revoke', {'device_id': device.id});
        await refreshDevices();
      });

  Future<void> deleteItem(ClipboardItem item) async => _perform(() async {
        await _core.invoke('delete', {'id': item.id});
        await _removeFileExports(only: item);
        await refreshHistory(query: _query);
      });

  Future<void> setPinned(ClipboardItem item, bool pinned) async =>
      _perform(() async {
        await _core.invoke('pin', {'id': item.id, 'pinned': pinned});
        await refreshHistory(query: _query);
      });

  Future<void> setPrivatePause(bool paused,
          {String cause = 'settings'}) async =>
      _perform(() async {
        Diagnostics.log(
            'private', 'Private mode ${paused ? 'on' : 'off'} (cause: $cause)');
        await _core.invoke('settings', {
          'values': {'paused': paused, 'cause': cause}
        });
        await refreshStatus();
      });

  Future<void> setRetentionHours(int hours) async => _perform(() async {
        if (!const {0, 1, 24, 168, 720, 2160, 8760}.contains(hours)) {
          throw const AppActionException(
              'Choose a supported history retention period.');
        }
        await _core.invoke('settings', {
          'values': {'retention_hours': hours}
        });
        await _loadSettings();
      });

  Future<void> setMaxStorageMb(int megabytes) => _perform(() async {
        if (!const {64, 256, 1024, 4096}.contains(megabytes)) {
          throw const AppActionException('Choose a supported storage budget.');
        }
        await _core.invoke('settings', {
          'values': {'max_storage_mb': megabytes}
        });
        await _loadSettings();
        await refreshHistory(query: _query);
      });

  Future<void> loadMoreHistory() async {
    if (_historyLoading || !_hasMoreHistory) return;
    _historyLimit = (_historyLimit + 250).clamp(250, _maxItems);
    await refreshHistory(query: _query);
  }

  Future<void> setRelayUrl(String url) async => _perform(() async {
        final cleaned = url.trim();
        await _core.invoke('settings', {
          'values': {'relay_url': cleaned}
        });
        await _loadSettings();
        await refreshStatus();
        _notice = cleaned.isEmpty
            ? 'Remote relay disconnected.'
            : 'Relay settings saved.';
      });

  /// Changes one of Clipboard's own Sounds choices ('sound_enabled',
  /// 'sound_volume' or 'sound_frequent'); 'same' follows all Arcade apps.
  Future<void> setSoundChoice(String key, String value) async =>
      _perform(() async {
        final choice = soundChoice(key, value);
        final prefs = await AppSettings.instance();
        await prefs.setString(key, choice);
        switch (key) {
          case 'sound_enabled':
            _soundEnabled = choice;
          case 'sound_volume':
            _soundVolume = choice;
          case 'sound_frequent':
            _soundFrequent = choice;
        }
        await _applySoundSetting();
      });

  Future<void> _applySoundSetting() async {
    bool? flag(String value) => value == 'same' ? null : value == 'true';
    await _core.invoke('sound_setting', {
      'values': {
        if (flag(_soundEnabled) != null) 'enabled': flag(_soundEnabled),
        if (_soundVolume != 'same') 'volume': int.parse(_soundVolume),
        if (flag(_soundFrequent) != null) 'frequent': flag(_soundFrequent),
      }
    });
  }

  /// A paste from history makes its sound; a sound that can't play never
  /// stops the paste.
  void _pasteSound() {
    unawaited(_core.invoke('sound', {'event': 'paste'}).then((_) {},
        onError: (Object _) {}));
  }

  Future<void> setBackgroundEnabled(bool enabled) async => _perform(() async {
        await _desktop.setBackgroundEnabled(enabled);
        final prefs = await AppSettings.instance();
        await prefs.setBool('background_enabled', enabled);
        _backgroundEnabled = enabled;
      });

  Future<void> setLaunchAtLogin(bool enabled) async => _perform(() async {
        if (await _windowsInstalled()) {
          // Remove the portable Run value first so the installer's Startup
          // shortcut and the Run value never both start Clipboard.
          await _desktop.setLaunchAtLogin(false);
          await _core.invoke('windows_login_set', {'enabled': enabled});
        } else {
          final previous = await _desktop.launchAtLoginEnabled();
          await _desktop.setLaunchAtLogin(enabled);
          if (Platform.isLinux) {
            try {
              await _core.invoke('linux_login_record', {'enabled': enabled});
            } catch (_) {
              await _desktop.setLaunchAtLogin(previous);
              rethrow;
            }
          }
        }
        _launchAtLogin = await _readLaunchAtLogin();
      });

  /// On Windows an installation receipt selects the installer's Startup
  /// shortcut; portable copies keep the bridge's Run value.
  Future<bool> _windowsInstalled() async =>
      Platform.isWindows &&
      (await _core.invoke('windows_login_status'))['installed'] == true;

  Future<bool> _readLaunchAtLogin() async {
    if (Platform.isWindows) {
      final login = await _core.invoke('windows_login_status');
      if (login['installed'] == true) return login['enabled'] == true;
    }
    return _desktop.launchAtLoginEnabled();
  }

  Future<void> addText(String text) async => _perform(() async {
        if (!hasMesh) {
          throw const AppActionException('Create or join a mesh first.');
        }
        if (_status?.paused == true) {
          throw const AppActionException(
              'Resume sharing before adding a clip.');
        }
        if (text.trim().isEmpty) {
          throw const AppActionException('Enter something to share.');
        }
        await _core.invoke('capture', {'text': text});
        await refreshHistory(query: _query);
        _notice = 'Clip added.';
      });

  Future<void> addRepresentations(
          {required List<ClipRepresentation> representations,
          String text = '',
          required String kind}) =>
      _perform(() async {
        if (!hasMesh) {
          throw const AppActionException('Create or join a mesh first.');
        }
        if (_status?.paused == true) {
          throw const AppActionException(
              'Resume sharing before adding a clip.');
        }
        final size = representations.fold<int>(
            0, (sum, item) => sum + (item.bytes?.length ?? 0));
        if (representations.isEmpty || size == 0) {
          throw const AppActionException('Choose a file to share.');
        }
        if (size > 16 * 1024 * 1024) {
          throw const AppActionException('Choose files under 16 MB in total.');
        }
        await _core.invoke('capture', {
          'text': text,
          'kind': kind,
          'representations':
              representations.map((value) => value.toJson()).toList()
        });
        await refreshHistory(query: _query);
        _notice = 'Clip added.';
      });

  Future<ClipboardPayload> loadPayload(ClipboardItem item) async {
    if (item.representations.isEmpty) {
      return ClipboardPayload(
          text: item.text, kind: item.kind, representations: const []);
    }
    return ClipboardPayload.fromJson(
        await _core.invoke('payload', {'id': item.id}));
  }

  Future<void> resendItem(ClipboardItem item) => _perform(() async {
        if (_status?.paused == true) {
          throw const AppActionException(
              'Resume sharing before sharing a clip again.');
        }
        await _core.invoke('resend', {'id': item.id});
        await refreshHistory(query: _query);
        _notice = 'Clip shared again.';
      });

  Future<void> clearHistory({bool includePinned = false}) => _perform(() async {
        await _core.invoke('clear_history', {'include_pinned': includePinned});
        if (includePinned) {
          await _removeFileExports();
          await ranking.clear();
        }
        await refreshHistory(query: _query);
        _notice =
            includePinned ? 'History cleared.' : 'Unpinned history cleared.';
      });

  /// Forgets which clips were pasted from the picker; it goes back to
  /// newest first, pinned clips on top.
  Future<void> clearPickerRanking() async {
    await ranking.clear();
    _notice = 'Picker ranking cleared.';
    _notifyListeners();
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    try {
      final prefs = await AppSettings.instance();
      await prefs.setString(
          'appearance_mode',
          switch (mode) {
            ThemeMode.light => 'light',
            ThemeMode.dark => 'dark',
            ThemeMode.system => 'system',
          });
      if (_disposed) return;
      _themeMode = mode;
      _clearError('settings');
    } catch (exception) {
      _setError(exception, source: 'settings');
    }
    _notifyListeners();
  }

  Future<void> setAutomaticDesktopCapture(bool enabled) async =>
      _perform(() async {
        if (!desktopAvailable) {
          throw const AppActionException(
              'Automatic clipboard capture is available on desktop.');
        }
        if (!_desktopReady) {
          throw const AppActionException(
              'Desktop clipboard monitoring is not available in this session.');
        }
        final effective = enabled && hasMesh && _status?.paused != true;
        await _desktop.setCaptureEnabled(effective);
        _desktopCaptureEnabled = effective;
        final prefs = await AppSettings.instance();
        await prefs.setBool('automatic_desktop_capture', enabled);
        _automaticDesktopCapture = enabled;
        _notice = enabled
            ? 'Desktop clipboard capture is on. Copied text can contain sensitive information; the app cannot identify or exclude passwords.'
            : 'Desktop clipboard capture is off.';
      });

  /// Saves and registers the picker shortcut; an empty one clears it (the
  /// picker stays in the tray menu and `arcade-clipboard --overlay`).
  Future<void> configureShortcut(String shortcut) async =>
      _perform(() => _applyShortcut(shortcut.trim()));

  /// "Take it from `App`" (Link 1.4): the other app lets go of the chord
  /// first, so registering it here doesn't meet it still held.
  Future<void> takeShortcut(
          String shortcut, String appId, String shortcutId) async =>
      _perform(() async {
        final refused = await _link.releaseShortcut(appId, shortcutId);
        if (refused != null) {
          throw AppActionException(
              "$refused didn't give up the shortcut. Change it in $refused, or choose another.");
        }
        await _applyShortcut(shortcut.trim());
      });

  Future<void> _applyShortcut(String cleaned) async {
    if (!_desktopReady || _desktopCapabilities?.globalShortcut != true) {
      throw AppActionException(
        _desktopCapabilities?.detail.isNotEmpty == true
            ? _desktopCapabilities!.detail
            : 'Global shortcuts are available on desktop.',
      );
    }
    if (cleaned.isEmpty) {
      await _desktop.clearShortcut();
    } else {
      await _desktop.configureShortcut(cleaned);
    }
    final prefs = await AppSettings.instance();
    await prefs.setString('mesh_shortcut', cleaned);
    _shortcut = cleaned;
    unawaited(_link.configure(cleaned).catchError((Object _) {}));
    _notice = cleaned.isEmpty ? 'Shortcut cleared.' : 'Shortcut updated.';
  }

  /// macOS first run from a disk image or Downloads: offer the move to
  /// Applications. `true` when this copy is relaunching from Applications.
  Future<bool> _offerMoveToApplications() async {
    try {
      final check = await _core.invoke('install_check', {
        'args': [if (_startInBackground) '--background']
      });
      if (check['prompt'] != true) return false;
      final buttons = (check['buttons'] as List).cast<String>();
      final choice = await _desktop.askMoveToApplications(
          check['title'] as String, check['body'] as String? ?? '', buttons);
      if (choice['button'] != 0) {
        await _core.invoke('install_dismiss');
        return false;
      }
      final moved = await _core.invoke(
          'install_move', {'install_cli': choice['installCli'] == true});
      await _desktop.relaunch(moved['launch'] as String);
      return true;
    } catch (exception) {
      Diagnostics.log('install', 'move to Applications: $exception');
      return false;
    }
  }

  /// `app.shortcuts.set` from Arcade Tools: the same path as Settings, with
  /// the Link result shape. Errors surface to Tools, not as an app notice.
  Future<Map<String, Object?>> _setShortcutFromLink(String accelerator) async {
    if (!_desktopReady || _desktopCapabilities?.globalShortcut != true) {
      return {
        'applied': false,
        'via': 'manual',
        'hint':
            'Bind `arcade-clipboard --overlay` in your desktop\'s keyboard settings.',
      };
    }
    // An empty accelerator clears the binding (SPEC 8.5: another app took it).
    if (accelerator.isEmpty) {
      await _desktop.clearShortcut();
    } else {
      await _desktop.configureShortcut(accelerator);
    }
    final prefs = await AppSettings.instance();
    await prefs.setString('mesh_shortcut', accelerator);
    _shortcut = accelerator;
    await _link.configure(accelerator);
    _notifyListeners();
    return {
      'applied': true,
      'via': _desktop.shortcutsViaHyprland ? 'hyprland-runtime' : 'native',
    };
  }

  /// Settings › About: {version, channel, toolsInstalled, diagnostics}.
  Future<AboutInfo> loadAbout() async {
    try {
      final about = await _core.invoke('about');
      return AboutInfo(
        version: about['version'] as String? ?? _appVersion ?? '',
        channel: about['channel'] as String? ?? 'stable',
        toolsInstalled: about['toolsInstalled'] == true,
        diagnosticsHeader: about['diagnostics'] as String? ?? '',
      );
    } catch (exception) {
      Diagnostics.log('about', 'details unavailable: $exception');
      return AboutInfo(
          version: _appVersion ?? '',
          channel: 'stable',
          toolsInstalled: false,
          diagnosticsHeader: '');
    }
  }

  /// The diagnostics header, then Clipboard's own lines: mesh state and the
  /// recent lifecycle log. Never clip content, device keys or the relay token.
  Future<String> diagnosticsText() async {
    final about = await loadAbout();
    final status = _status;
    final lines = StringBuffer(about.diagnosticsHeader.isEmpty
        ? 'Arcade Clipboard ${about.version}\nChannel: ${about.channel}\n'
        : about.diagnosticsHeader);
    if (!lines.toString().endsWith('\n')) lines.writeln();
    lines
      ..writeln(
          'OS: ${Platform.operatingSystem} ${Platform.operatingSystemVersion}')
      ..writeln(
          'Mesh: ${hasMesh ? 'set up' : 'not set up'}, ${_devices.length} other devices, '
          '${_pairings.length} pairing requests')
      ..writeln(
          'Connection: ${status?.connection ?? 'unknown'}${status?.transport == null ? '' : ' (${status!.transport})'}')
      ..writeln('Relay: ${_relayUrl.isEmpty ? 'none' : 'configured'}')
      ..writeln('Private mode: ${status?.paused == true ? 'on' : 'off'}')
      ..writeln(
          'History: ${_items.length} clips loaded, keep $_retentionHours h, limit $_maxItems')
      ..writeln()
      ..writeln('Recent events:');
    for (final entry
        in Diagnostics.entries.reversed.take(60).toList().reversed) {
      lines.writeln(entry);
    }
    return lines.toString();
  }

  Future<void> copyDiagnostics() async {
    try {
      final text = await diagnosticsText();
      if (desktopAvailable) {
        await _desktop.copyText(text);
      } else {
        await Clipboard.setData(ClipboardData(text: text));
      }
      _clearError('action');
      _notice = 'Diagnostics copied.';
    } catch (exception) {
      _setError(exception, source: 'action');
    }
    _notifyListeners();
  }

  /// The logs folder (Diagnostics writes diagnostics.log there).
  String? get logsFolder => _supportDirectory == null
      ? null
      : '${_supportDirectory!.path}${Platform.pathSeparator}logs';

  Future<void> openLogsFolder() async {
    final folder = logsFolder;
    if (folder == null) return;
    await Directory(folder).create(recursive: true);
    await _openExternally(folder);
  }

  static const userGuideUrl =
      'https://github.com/qa-p1/Arcade-clipboard/tree/main/docs/user';

  Future<void> openUserGuide() => _openExternally(userGuideUrl);

  Future<void> openUrl(String url) => _openExternally(url);

  Future<void> _openExternally(String target) async {
    try {
      final (command, arguments) = Platform.isWindows
          ? ('explorer', <String>[target])
          : Platform.isMacOS
              ? ('open', <String>[target])
              : ('xdg-open', <String>[target]);
      await Process.start(command, arguments, mode: ProcessStartMode.detached);
    } catch (exception) {
      _setError("Couldn't open $target. $exception", source: 'action');
      _notifyListeners();
    }
  }

  Future<void> copyLocally(ClipboardItem item) async {
    try {
      await _copyOrPaste(item, paste: false);
      _clearError('action');
      _notice = 'Copied to this device’s clipboard.';
    } catch (exception) {
      _setError(exception, source: 'action');
    }
    _notifyListeners();
  }

  Future<void> openOverlay() async {
    if (!_desktopReady ||
        _desktopCapabilities?.overlay == false ||
        _overlayBusy ||
        _disposed) {
      return;
    }
    if (!hasMesh) {
      // Before first-run setup is complete, bring up the onboarding window so
      // pressing the global shortcut or running --overlay gives visible feedback.
      if (_linkPick == null) {
        await _desktop.showMainWindow();
      }
      return;
    }
    if (_overlayOpen) {
      // The shortcut again closes the picker (it never closes on its own).
      await dismissOverlay();
      return;
    }
    final shown = Stopwatch()..start();
    _overlayBusy = true;
    _notifyListeners();
    try {
      _overlayOpen = true;
      _overlayQuery = null;
      // Show the already loaded history on the first frame; the query below
      // only refreshes it.
      if ((_query ?? '').isEmpty && _items.isNotEmpty) {
        _overlayItems = _rankedItems(_items, limit: 250);
      }
      unawaited(searchOverlay(''));
      _notifyListeners();
      await _desktop.showOverlay(paste: _linkPick == null);
      overlayOnScreen.value = true;
      unawaited(_reportFirstFrame(shown));
    } catch (exception) {
      _overlayOpen = false;
      overlayOnScreen.value = false;
      _setError(exception, source: 'overlay');
    } finally {
      _overlayBusy = false;
      _notifyListeners();
    }
  }

  /// Whether a frame arrives while the window is hidden. Some platforms
  /// pause frames for hidden windows; after one wait runs out the picker is
  /// shown at once, as before.
  bool _hiddenFramesArrive = true;

  /// PERF-3: the picker's content is built and painted in the hidden window
  /// first, so its window shows with that frame instead of a blank one. Waits
  /// at most 40 ms, once per session if frames don't come.
  Future<void> _paintBeforeShow() async {
    if (!_hiddenFramesArrive || _disposed) return;
    var painted = false;
    await Future.any([
      WidgetsBinding.instance.endOfFrame.then((_) => painted = true),
      Future<void>.delayed(const Duration(milliseconds: 40)),
    ]);
    if (!painted) _hiddenFramesArrive = false;
  }

  /// PERF-3: records the time from the shortcut to the first frame painted
  /// after the picker's window is shown (`status.firstFrameMs`).
  Future<void> _reportFirstFrame(Stopwatch shown) async {
    try {
      await WidgetsBinding.instance.endOfFrame
          .timeout(const Duration(seconds: 2));
    } on TimeoutException {
      return;
    }
    shown.stop();
    lastFirstFrameMs = shown.elapsedMilliseconds;
    await _link.recordFirstFrame(shown.elapsedMilliseconds);
  }

  /// The last picker show's shortcut-to-first-frame time, in ms.
  int? lastFirstFrameMs;

  /// Arcade Find ran one of Clipboard's rows (`search.run`). The core has
  /// already read the clip again and checked it may be used. Paste goes to
  /// the window that has focus once Find's own window is gone; when that
  /// can't work, the clip is copied instead.
  Future<void> _runSearchPick(String id, String action) async {
    if (!_desktopReady || _disposed) return;
    try {
      final payload =
          ClipboardPayload.fromJson(await _core.invoke('payload', {'id': id}));
      final item = ClipboardItem(
          id: id,
          originDevice: '',
          sourceName: '',
          createdAt: DateTime.now(),
          text: payload.text,
          kind: payload.kind,
          pinned: false);
      if (action == 'paste' && _desktopCapabilities?.paste != false) {
        unawaited(ranking.record(id));
        // Find hides its window first; paste into what has focus then.
        await Future<void>.delayed(const Duration(milliseconds: 150));
        try {
          await _desktop.rememberFocusedTarget();
          await _copyOrPaste(item, paste: true, preloaded: payload);
          return;
        } catch (exception) {
          Diagnostics.log('link', 'search paste fell back to copy: $exception');
        }
      }
      await _copyOrPaste(item, paste: false, preloaded: payload);
    } catch (exception) {
      Diagnostics.log('link', 'search.run failed: $exception');
    }
  }

  Future<void> _openLinkPick(int request, String caller) async {
    _linkPick = request;
    _linkPickFor = caller;
    if (!hasMesh) {
      await _answerLinkPick(error: 'no devices are set up yet');
      return;
    }
    if (_overlayOpen) {
      _notifyListeners();
      return;
    }
    await openOverlay();
    if (!_overlayOpen) {
      await _answerLinkPick(error: 'the picker can\'t open here');
    }
  }

  Future<void> _answerLinkPick({String? itemId, String? error}) async {
    final request = _linkPick;
    if (request == null) return;
    _linkPick = null;
    _linkPickFor = null;
    try {
      await _link.answerPick(request, itemId: itemId, error: error);
    } catch (exception) {
      Diagnostics.log('link', 'pick answer failed: $exception');
    }
  }

  Future<void> _cancelLinkPick(int request) async {
    if (_linkPick != request) return;
    _linkPick = null;
    _linkPickFor = null;
    await dismissOverlay();
  }

  /// Names the window after the page it shows.
  Future<void> setPageTitle(String? page) async {
    if (_desktopReady) await _desktop.setPageTitle(page);
  }

  Future<void> dismissOverlay() async {
    unawaited(_answerLinkPick());
    if (!_overlayOpen) return;
    _overlayHistoryGeneration++;
    _overlaySearchLoading = false;
    _overlayOpen = false;
    overlayOnScreen.value = false;
    _notifyListeners();
    try {
      await _desktop.hideOverlay();
    } catch (exception) {
      _setError(exception, source: 'overlay');
    }
  }

  /// Pastes [item] into the app that had focus. [plainText] pastes only its
  /// text, dropping HTML and other formats.
  Future<void> selectOverlayItem(ClipboardItem item,
      {bool plainText = false}) async {
    _overlayHistoryGeneration++;
    _overlaySearchLoading = false;
    _overlayOpen = false;
    overlayOnScreen.value = false;
    _notifyListeners();
    if (_linkPick != null) {
      // Picking for another Arcade app: the clip goes back to it.
      try {
        await _desktop.hideOverlay();
      } catch (exception) {
        _setError(exception, source: 'overlay');
      }
      await _answerLinkPick(itemId: item.id);
      return;
    }
    unawaited(ranking.record(item.id));
    try {
      await _desktop.hideOverlay();
      if (_desktopCapabilities?.paste != false) {
        await _copyOrPaste(item, paste: true, plainText: plainText);
        _notice = null;
      } else {
        await _copyOrPaste(item, paste: false, plainText: plainText);
        _notice =
            'This desktop cannot paste into other apps here. The clip is ready; press Ctrl+V to paste.';
      }
      _clearError('overlay');
    } catch (exception) {
      try {
        await _copyOrPaste(item, paste: false, plainText: plainText);
        _notice =
            'Automatic paste was unavailable. The clip is on your clipboard; press Ctrl+V to paste.';
      } catch (_) {
        _setError(exception, source: 'overlay');
      }
    }
    _notifyListeners();
  }

  /// Removes the clear copies of exported file clips: [only]'s, or all.
  Future<void> _removeFileExports({ClipboardItem? only}) async {
    final support = _supportDirectory;
    if (support == null) return;
    final root = '${support.path}/clipboard-files';
    final target = Directory(only == null
        ? root
        : '$root/${only.id.replaceAll(RegExp(r'[^a-zA-Z0-9_-]'), '_')}');
    try {
      if (await target.exists()) await target.delete(recursive: true);
    } on FileSystemException {
      // In use by an app still reading a paste; removed with the next export.
    }
  }

  /// The folder a file clip is written to so the system clipboard can offer
  /// it as files. Only the clip copied last is kept there in the clear: the
  /// clipboard holds one copy at a time, so earlier exports are removed, and
  /// the folder is private to the user (0700, [_makePrivate]).
  Future<Directory> _fileExportDirectory(ClipboardItem item) async {
    final root = Directory('${_supportDirectory!.path}/clipboard-files');
    final id = item.id.replaceAll(RegExp(r'[^a-zA-Z0-9_-]'), '_');
    await root.create(recursive: true);
    await _makePrivate(root);
    await for (final entry in root.list(followLinks: false)) {
      if (entry.uri.pathSegments.lastWhere((s) => s.isNotEmpty) == id) continue;
      try {
        await entry.delete(recursive: true);
      } on FileSystemException {
        // In use by an app still reading an earlier paste; removed next time.
      }
    }
    return Directory('${root.path}/$id').create();
  }

  Future<void> _copyOrPaste(ClipboardItem item,
      {required bool paste,
      bool plainText = false,
      ClipboardPayload? preloaded}) async {
    final payload = preloaded ?? await loadPayload(item);
    if (payload.representations.isEmpty ||
        (plainText && payload.text.isNotEmpty)) {
      if (_desktopReady) {
        if (paste) {
          await _desktop.pasteText(payload.text);
          _pasteSound();
        } else {
          await _desktop.copyText(payload.text);
        }
      } else {
        await Clipboard.setData(ClipboardData(text: payload.text));
      }
      return;
    }
    final formats = <Map<String, Object?>>[];
    final files = <String>[];
    final names = <String>{};
    final isFiles = payload.kind == 'file' || payload.kind == 'files';
    final directory = isFiles ? await _fileExportDirectory(item) : null;
    for (final representation in payload.representations) {
      final bytes = representation.bytes;
      if (bytes == null) continue;
      if (directory != null) {
        var name = (representation.name ?? 'Shared file')
            .replaceAll(RegExp(r'[/\\<>:"|?*\x00-\x1f]'), '_')
            .replaceAll(RegExp(r'[. ]+$'), '');
        if (name.isEmpty || name == '.' || name == '..') name = 'Shared file';
        while (utf8.encode(name).length > 200) {
          name = name.characters.skipLast(1).string;
        }
        if (RegExp(r'^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)',
                caseSensitive: false)
            .hasMatch(name)) {
          name = '_$name';
        }
        final baseName = name;
        var suffix = 2;
        while (!names.add(name.toLowerCase())) {
          name = '${suffix++}_$baseName';
        }
        final file = File('${directory.path}/$name');
        await file.writeAsBytes(bytes, flush: true);
        files.add(file.path);
      } else {
        formats.add({'mimeType': representation.mimeType, 'bytes': bytes});
      }
    }
    if (payload.text.isNotEmpty &&
        !formats.any((format) => format['mimeType'] == 'text/plain') &&
        files.isEmpty) {
      formats.add({
        'mimeType': 'text/plain',
        'bytes': Uint8List.fromList(utf8.encode(payload.text))
      });
    }
    if (_desktopReady) {
      if (paste) {
        await _desktop.pasteContent(formats: formats, files: files);
        _pasteSound();
      } else {
        await _desktop.copyContent(formats: formats, files: files);
      }
    } else if (files.isNotEmpty) {
      throw const AppActionException(
          'Use Save to keep a shared file on this device.');
    } else if (payload.kind == 'image') {
      await _mobile.writeClipboard(formats: formats);
    } else {
      await Clipboard.setData(ClipboardData(text: payload.text));
    }
  }

  Future<void> _captureRichFromDesktop(Map<String, Object?> clipboard,
      {bool initial = false}) async {
    Diagnostics.log('capture',
        'handler: auto=$_automaticDesktopCapture mesh=$hasMesh paused=${_status?.paused}');
    if (!_automaticDesktopCapture ||
        !hasMesh ||
        _status?.paused == true ||
        clipboard['sensitive'] == true) {
      return;
    }
    try {
      switch (await captureCopy(clipboard)) {
        case NothingToCapture():
          return;
        case CopyTooLarge(:final name):
          _noticeTooLarge(name);
          return;
        case LargePhoto(:final bytes, :final mime, :final path, :final size):
          await _offerLargePhoto(
              bytes: bytes, mime: mime, path: path, size: size);
          return;
        case ClipToCapture clip:
          await _core.invoke('capture', clip.request(initial: initial));
          Diagnostics.log('capture', 'stored ${clip.kind} clip');
      }
      await refreshHistory(query: _query);
      _clearError('capture');
    } catch (exception) {
      Diagnostics.log('capture', 'core rejected clip: $exception');
      _setError(exception, source: 'capture');
    }
  }

  void _noticeTooLarge(String? name) {
    _notice = name == null
        ? 'Couldn\'t add the copied content (over 16 MB).'
        : 'Couldn\'t add $name (over 16 MB).';
    _notifyListeners();
  }

  Future<void> _offerLargePhoto(
      {Uint8List? bytes, String? mime, String? path, int? size}) async {
    final count = size ?? bytes!.length;
    if (count > 32 * 1024 * 1024) {
      return; // Native clipboard reads have the same cap.
    }
    final photo = ClipboardItem(
        id: waitingPhotoId,
        originDevice: _status?.deviceId ?? '',
        sourceName: 'This device',
        createdAt: DateTime.now(),
        text: '',
        kind: 'image',
        pinned: false,
        size: count,
        previewText: 'Image too large to sync');
    final compress = linkActions(photo).where((a) => a.enabled);
    if (compress.isEmpty) {
      return; // Standalone capture retains its existing limit.
    }
    await dismissWaitingPhoto();
    if (bytes != null) {
      _photoStage = await _link.stageImage(bytes, mime!);
    } else {
      _photoInput = {'type': 'file/image', 'path': path, 'size': count};
    }
    _waitingPhoto = photo;
    _notice = 'Too large to send to your devices (limit 16 MB).';
    _notifyListeners();
  }

  Future<void> _captureFromDesktop(String text) async {
    if (!_automaticDesktopCapture ||
        !hasMesh ||
        text.trim().isEmpty ||
        _status?.paused == true) {
      return;
    }
    try {
      await _core.invoke('capture', {'text': text});
      await refreshHistory(query: _query);
      _notice = null;
    } catch (exception) {
      _setError(exception, source: 'capture');
    }
    _notifyListeners();
  }

  Future<void> _drainSharedInbox() async {
    if (!_isMobilePlatform) return;
    if (_drainingSharedInbox) {
      // A share can land while a drain is reading the inbox (the share sheet
      // opens the app right after saving). Read it again when this one ends.
      _drainSharedInboxAgain = true;
      return;
    }
    if (_status?.paused == true || !hasMesh) return;
    _drainingSharedInbox = true;
    try {
      final clips = await _mobile.drainSharedInbox();
      final acknowledged = <String>[];
      var captureFailed = false;
      for (final clip in clips) {
        try {
          await _core.invoke('capture', {
            'id': clip.id,
            'text': clip.text,
            'kind': clip.kind,
            if (clip.representations.isNotEmpty)
              'representations':
                  clip.representations.map((value) => value.toJson()).toList(),
          });
          acknowledged.add(clip.id);
        } catch (exception) {
          captureFailed = true;
          _setError(exception, source: 'mobile-share');
        }
      }
      await _mobile.acknowledgeSharedInbox(acknowledged);
      if (acknowledged.isNotEmpty) await refreshHistory(query: _query);
      if (!captureFailed) {
        _clearError('mobile-share');
        _notifyListeners();
      }
    } catch (exception) {
      _setError(exception, source: 'mobile-share');
    } finally {
      _drainingSharedInbox = false;
    }
    if (_drainSharedInboxAgain && !_disposed) {
      _drainSharedInboxAgain = false;
      await _drainSharedInbox();
    }
  }

  Future<void> _publishKeyboardHistory() async {
    if (!_isMobilePlatform || _disposed) return;
    final items = _keyboardItems
        .where((item) => item.canInsertText)
        .take(40)
        .map((item) => item.toKeyboardJson())
        .toList(growable: false);
    final paused = _status?.paused ?? false;
    _keyboardPublishQueue = _keyboardPublishQueue.then((_) async {
      if (_disposed) return;
      try {
        await _mobile.publishKeyboardHistory(items: items, paused: paused);
      } on MissingPluginException {
        // The keyboard cache is optional when a mobile extension is not installed.
      } catch (_) {
        // Keep the primary mesh path usable if a platform keyboard cache is unavailable.
      }
    });
    await _keyboardPublishQueue;
  }

  Future<void> _loadSettings() async {
    final result = await _core.invoke('settings');
    _retentionHours = (result['retention_hours'] as num?)?.toInt() ?? 0;
    _maxItems = (result['max_items'] as num?)?.toInt() ?? 10000;
    _maxStorageMb = (result['max_storage_mb'] as num?)?.toInt() ?? 256;
    _storageUsedBytes = (result['storage_used_bytes'] as num?)?.toInt() ?? 0;
    _relayUrl = result['relay_url'] as String? ?? '';
    if (result.containsKey('paused') && _status != null) {
      _status = MeshStatus(
        initialized: _status!.initialized,
        meshId: _status!.meshId,
        deviceId: _status!.deviceId,
        deviceName: _status!.deviceName,
        paused: result['paused'] == true,
        connection: _status!.connection,
        diagnostic: _status!.diagnostic,
        transport: _status!.transport,
        revision: _status!.revision,
        pendingPairings: _status!.pendingPairings,
      );
    }
  }

  Future<void> _configureMobileDiscovery() async {
    if (_disposed || !Platform.isIOS) return;
    try {
      final config = await _core.invoke('discovery_config');
      final encoded = jsonEncode(config);
      if (encoded == _mobileDiscoveryConfig) return;
      await _mobile.configureDiscovery(config);
      _mobileDiscoveryConfig = encoded;
      _clearError('discovery');
    } catch (exception) {
      _setError(exception, source: 'discovery');
    }
  }

  Future<void> _syncDesktopCaptureEnabled() async {
    if (!_desktopReady || _disposed) return;
    // Capture is on by default; sessions that cannot watch the clipboard
    // keep it off quietly and Settings explains why.
    final enabled = _automaticDesktopCapture &&
        _desktopCapabilities?.clipboardCapture == true &&
        hasMesh &&
        _status?.paused != true;
    if (enabled == _desktopCaptureEnabled) return;
    try {
      await _desktop.setCaptureEnabled(enabled);
      _desktopCaptureEnabled = enabled;
    } catch (exception) {
      _setError(exception, source: 'desktop');
    }
  }

  Future<void> _perform(Future<void> Function() operation,
      {bool requireReady = false}) async {
    if (_working || _disposed || (requireReady && !_ready)) return;
    _working = true;
    _clearError('action');
    _notice = null;
    _notifyListeners();
    try {
      await operation();
      _clearError('action');
    } catch (exception) {
      _setError(exception, source: 'action');
    } finally {
      _working = false;
      _notifyListeners();
    }
  }

  void _setError(Object exception, {String source = 'action'}) {
    if (_disposed) return;
    Diagnostics.log(source, 'error: $exception');
    _errors[source] = _friendlyError(exception);
    _errorOrder[source] = ++_errorSerial;
    _notifyListeners();
  }

  void _clearError([String? source]) {
    if (source == null) {
      _errors.clear();
      _errorOrder.clear();
      return;
    }
    _errors.remove(source);
    _errorOrder.remove(source);
  }

  void _notifyListeners() {
    if (!_disposed) notifyListeners();
  }

  String _friendlyError(Object exception) {
    if (exception is AppActionException) return exception.message;
    final message =
        exception.toString().replaceFirst(RegExp(r'^Exception: '), '').trim();
    final normalized = message.toLowerCase();
    if (isKeyStoreError(normalized)) {
      return keyStoreHelp(message,
          os: Platform.operatingSystem,
          desktop: Platform.environment['XDG_CURRENT_DESKTOP']);
    }
    if (Platform.isIOS &&
        (normalized.contains('could not reach the mesh owner') ||
            normalized.startsWith("couldn't reach "))) {
      return '$message Also check that Local Network access is on for Arcade '
          'Clipboard in Settings › Privacy & Security › Local Network.';
    }
    // A socket that closed mid-pairing (older cores report it raw): the other
    // device hung up, which it does for an expired or already used invite.
    if (normalized.startsWith('device connection closed') ||
        normalized.startsWith('could not write a device frame') ||
        normalized.startsWith('could not flush a device frame')) {
      return 'Your other device ended the connection. If you were pairing, '
          'the invite may have expired or already been used: show a new invite '
          'and scan it again.';
    }
    if (normalized.contains('shortcut') && normalized.contains('conflict')) {
      return 'That shortcut is already in use. Choose another key combination.';
    }
    return message.isEmpty ? 'Something went wrong. Try again.' : message;
  }

  String _defaultDeviceName() {
    final host = Platform.localHostname.trim();
    return host.isEmpty ? 'My ${_platformName()}' : host;
  }

  String _platformName() => switch (Platform.operatingSystem) {
        'windows' => 'PC',
        'macos' => 'Mac',
        'linux' => 'Linux device',
        'ios' => 'iPhone',
        'android' => 'Android device',
        _ => 'device',
      };

  /// Orderly shutdown used by the tray Quit action and termination signals.
  Future<void> shutdown() async {
    if (_disposed) return;
    _disposed = true;
    _link.close();
    await _desktop.dispose();
    if (_ready) {
      try {
        await _core.invoke('shutdown');
      } catch (_) {
        // The process is exiting.
      }
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _link.close();
    if (Platform.isIOS) {
      _mobile.setDiscoveryHandler(null);
      unawaited(_mobile.stopDiscovery().catchError((Object _) {}));
    }
    if (_observerAdded) WidgetsBinding.instance.removeObserver(this);
    if (_ready) {
      unawaited(_core.invoke('shutdown').then<void>((_) {}).catchError((_) {}));
    }
    unawaited(_desktop.dispose());
    super.dispose();
  }
}

class AppActionException implements Exception {
  const AppActionException(this.message);

  final String message;

  @override
  String toString() => message;
}

int? _intValue(Object? value) {
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value);
  return null;
}

int? _latestInt(int? first, int? second) {
  if (first == null) return second;
  if (second == null) return first;
  return first > second ? first : second;
}

/// Mode 0700 on [directory] where the system has modes (Linux, macOS); the
/// Windows and mobile app folders are per-user already.
Future<void> _makePrivate(Directory directory) async {
  if (!Platform.isLinux && !Platform.isMacOS) return;
  try {
    final result = await Process.run('chmod', ['700', directory.path]);
    if (result.exitCode != 0) {
      Diagnostics.log('folders', 'could not make a folder private');
    }
  } on ProcessException {
    Diagnostics.log('folders', 'could not make a folder private');
  }
}

/// A saved Sounds choice, or 'same' (follow all Arcade apps) when it is
/// missing or not one the settings offer.
String soundChoice(String key, String? value) {
  const flags = {'same', 'true', 'false'};
  const volumes = {'same', '25', '50', '75', '100'};
  final allowed = key == 'sound_volume' ? volumes : flags;
  return value != null && allowed.contains(value) ? value : 'same';
}
